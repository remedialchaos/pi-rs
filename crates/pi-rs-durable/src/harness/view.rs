pub(super) mod delta;
use delta::key;
use pi_rs_chord::{
    delta::Op,
    json::JsonValue,
    watch::{Watch, WatchCall},
};
use std::collections::HashMap;
type Incarnations = HashMap<String, (crate::DocumentId, u64)>;
use super::{
    AGENT_DOC, Conversation, ConversationView, ConversationWindow, INBOX_DOC, LIVE_DOC,
    PROVIDER_DOC, USAGE_DOC,
};
use crate::{
    EntryQuery, EntryRecord, JsonObject, ScanOrder,
    documents::resolve_address,
    session::{Error, Result, Transaction},
};
use pi_rs_chord::context::Context;
use serde_json::Value;
use std::sync::Arc;

fn wire(view: &ConversationView) -> Result<JsonValue> {
    let mut object = JsonObject::new();
    object.insert(
        "conversation".into(),
        serde_json::to_value(view.conversation.as_ref())?,
    );
    let entries = view
        .entries
        .iter()
        .map(|entry| serde_json::to_value(entry.as_ref()))
        .collect::<serde_json::Result<Vec<_>>>()?;
    object.insert("entries".into(), Value::Array(entries));
    if let Some(before) = view.before {
        object.insert("before".into(), before.into());
    }
    object.insert("docs".into(), Value::Object((*view.docs).clone()));
    Ok(Value::Object(object).into())
}

async fn scan_window(
    tx: &Transaction<'_>,
    query: EntryQuery,
    limit: usize,
) -> Result<Vec<Arc<EntryRecord>>> {
    let mut result = Vec::new();
    let mut cursor = None;
    while result.len() < limit {
        let page = tx
            .scan_entries(&query, 256.min(limit - result.len()), cursor.as_ref())
            .await?;
        result.extend(page.items.into_iter().map(Arc::new));
        cursor = page.next;
        if cursor.is_none() {
            break;
        }
    }
    Ok(result)
}
impl Conversation {
    pub async fn view(
        &self,
        window: &ConversationWindow,
        ctx: &Context,
    ) -> Result<ConversationView> {
        self.attach_view(window, ctx, |view, _| Ok(view)).await
    }

    async fn attach_view<T>(
        &self,
        window: &ConversationWindow,
        ctx: &Context,
        attach: impl FnOnce(ConversationView, Incarnations) -> Result<T>,
    ) -> Result<T> {
        let min = window.min.unwrap_or(50);
        let max = window.max.unwrap_or_else(|| min.saturating_mul(2));
        if min == 0 || min as u64 > crate::MAX_SAFE_ID {
            return Err(Error::invalid(format!(
                "Window min must be an integer >= 1, got {min}"
            )));
        }
        if max < min || max as u64 > crate::MAX_SAFE_ID {
            return Err(Error::invalid(format!(
                "Window max must be an integer >= min ({min}), got {max}"
            )));
        }
        if window.from.is_some_and(|id| id > crate::MAX_SAFE_ID) {
            return Err(Error::invalid("Window from must be an entry ID"));
        }
        self.session
            .commit(
                async |tx| {
                    let conversation = tx.conversation(self.id).await?.ok_or_else(|| {
                        Error::invalid(format!("Conversation {} does not exist", self.id))
                    })?;
                    let mut incarnations = Incarnations::new();
                    let mut docs = JsonObject::new();
                    for token in [
                        &*AGENT_DOC,
                        &*LIVE_DOC,
                        &*INBOX_DOC,
                        &*PROVIDER_DOC,
                        &*USAGE_DOC,
                    ] {
                        let address = resolve_address(token, Some(self.id), None)?;
                        if let Some((id, version, value)) =
                            tx.document_snapshot(token, &address).await?
                        {
                            incarnations.insert(token.kind.clone(), (id, version));
                            docs.insert(token.kind.clone(), Value::Object((*value).clone()));
                        }
                    }
                    let docs = Arc::new(docs);
                    let query = EntryQuery {
                        conversation_id: self.id,
                        ..Default::default()
                    };
                    if let Some(from) = window.from {
                        let entries = scan_window(
                            tx,
                            EntryQuery {
                                min_entry_id: Some(from),
                                order: Some(ScanOrder::Ascending),
                                ..query.clone()
                            },
                            max + 1,
                        )
                        .await?;
                        if entries.len() <= max {
                            let before = if let Some(upper) = from.checked_sub(1) {
                                tx.scan_entries(
                                    &EntryQuery {
                                        max_entry_id: Some(upper),
                                        order: Some(ScanOrder::Descending),
                                        ..query
                                    },
                                    1,
                                    None,
                                )
                                .await?
                                .items
                                .first()
                                .map(|e| e.id)
                            } else {
                                None
                            };
                            return attach(
                                ConversationView {
                                    conversation,
                                    docs,
                                    entries,
                                    before,
                                },
                                incarnations,
                            );
                        }
                    }
                    let mut entries = scan_window(
                        tx,
                        EntryQuery {
                            order: Some(ScanOrder::Descending),
                            ..query
                        },
                        min + 1,
                    )
                    .await?;
                    let before = if entries.len() > min {
                        entries.pop().map(|e| e.id)
                    } else {
                        None
                    };
                    entries.reverse();
                    attach(
                        ConversationView {
                            conversation,
                            docs,
                            entries,
                            before,
                        },
                        incarnations,
                    )
                },
                ctx,
            )
            .await
    }
}

use crate::session::{Observation, Observer, Subscription};
use pi_rs_chord::watch::WatchEnd;
use std::sync::atomic::Ordering;
impl Conversation {
    pub async fn watch(&self, window: ConversationWindow, ctx: &Context) -> Result<Watch> {
        let watch = self
            .attach_view(&window, ctx, |initial, incarnations| {
                let holder = Arc::new(std::sync::Mutex::new(None));
                let release = holder.clone();
                let watch = Watch::new(
                    wire(&initial)?,
                    move || {
                        release.lock().unwrap_or_else(|e| e.into_inner()).take();
                    },
                    |_| {},
                );
                let output = watch.clone();
                let ending = watch.clone();
                let observer = Observer::new(
                    move |call: &WatchCall<ConversationView>, context| {
                        if let WatchCall::Value {
                            value,
                            ops,
                            retired,
                        } = call
                        {
                            output.advance(
                                WatchCall::Value {
                                    value: wire(value)?,
                                    ops: ops.clone(),
                                    retired: *retired,
                                },
                                context.clone(),
                            );
                        }
                        Ok(())
                    },
                    move |end| {
                        ending.end(end);
                    },
                );
                *holder.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(self.listen_view(initial, incarnations, &window, observer)?);
                if let Some(signal) = ctx.abort_signal()
                    && let Err(error) = watch.observe_abort(signal)
                {
                    watch.stop();
                    return Err(Error::invalid(error.to_string()));
                }
                Ok(watch)
            })
            .await?;
        if let Err(error) = ctx.check() {
            watch.stop();
            return Err(error.into());
        }
        Ok(watch)
    }

    fn listen_view(
        &self,
        initial: ConversationView,
        incarnations: Incarnations,
        window: &ConversationWindow,
        observer: Observer<WatchCall<ConversationView>>,
    ) -> Result<Subscription> {
        let state = std::sync::Mutex::new((initial, incarnations));
        let observer = Arc::new(observer);
        let listener = observer.clone();
        let active = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let enabled = active.clone();
        let min = window.min.unwrap_or(50);
        let max = window.max.unwrap_or(2 * min);
        let id = self.id;
        let commits = self.session.follow_commits(move |publication, context| {
            use crate::CommitChange;
            use crate::session::ObservedCommit;
            let changes = match publication {
                ObservedCommit::Stored(commit) => &commit.changes,
                ObservedCommit::Memory(changes) => changes,
            };
            if !enabled.load(Ordering::Acquire) {
                return Ok(());
            }
            let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
            let (previous, incarnations) = &mut *state;
            let mut view = previous.clone();
            let mut ops = Vec::new();
            let mut inserted = Vec::new();
            for change in changes {
                match change {
                    CommitChange::Entry { value } if value.conversation_id == id => {
                        view.entries.push(Arc::new(value.clone()));
                        inserted.push(JsonValue::from_serde(serde_json::to_value(value)?));
                    }
                    CommitChange::Document(doc) => {
                        delta::advance_document(id, doc, incarnations, &mut view.docs, &mut ops);
                    }
                    _ => {}
                }
            }
            if !inserted.is_empty() {
                ops.push(Op::Splice(
                    vec![key("entries")],
                    previous.entries.len(),
                    0,
                    inserted,
                ));
            }
            if !ops.is_empty() {
                if view.entries.len() > max {
                    let drop_count = view.entries.len() - min;
                    let before = view.entries[drop_count - 1].id;
                    view.before = Some(before);
                    ops.push(Op::Splice(vec![key("entries")], 0, drop_count, vec![]));
                    ops.push(Op::Set(
                        vec![key("before")],
                        JsonValue::Number(before as f64),
                    ));
                    view.entries.drain(..drop_count);
                }
                *previous = view.clone();
                drop(state);
                (listener.advance)(
                    &WatchCall::Value {
                        value: view,
                        ops,
                        retired: false,
                    },
                    &context.without_abort_signal(),
                )
                .map_err(|e| Error::invalid(e.to_string()))?;
            }
            Ok(())
        })?;
        let session = self.session.clone();
        let closing = active.clone();
        let close = self.session.subscribe_close(move || {
            if closing.swap(false, Ordering::AcqRel) {
                (observer.end)(session.failure().map_or(WatchEnd::Ended, WatchEnd::Failed));
            }
        })?;
        Ok(Subscription::new(move || {
            active.store(false, Ordering::Release);
            drop((commits, close));
        }))
    }
}
impl super::Harness {
    pub async fn observe_conversation(
        &self,
        id: crate::ConversationId,
        window: ConversationWindow,
        observer: Observer<WatchCall<ConversationView>>,
        ctx: &Context,
    ) -> Result<Observation<ConversationView>> {
        let conversation = self.handle(id);
        let session = self.session.clone();
        let observation = conversation
            .attach_view(&window, ctx, |value, incarnations| {
                ctx.check()?;
                let (observer, bind) = host_observer(observer, session);
                let subscription =
                    conversation.listen_view(value.clone(), incarnations, &window, observer)?;
                Ok(Observation {
                    value,
                    subscription: bind(subscription),
                })
            })
            .await?;
        ctx.check()?;
        Ok(observation)
    }
}

struct GuardState<T> {
    observer: Option<Arc<Observer<T>>>,
    subscription: Option<Subscription>,
    detached: bool,
}

pub(super) struct GuardHandle<T> {
    state: std::sync::Mutex<GuardState<T>>,
    session: crate::session::Session,
}

impl<T: 'static> GuardHandle<T> {
    fn release(&self) -> Option<Arc<Observer<T>>> {
        let (observer, subscription) = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.detached = true;
            (guard.observer.take(), guard.subscription.take())
        };
        drop(subscription);
        observer
    }

    pub(super) fn bind(self: Arc<Self>, subscription: Subscription) -> Subscription {
        let drop_now = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.detached {
                Some(subscription)
            } else {
                guard.subscription = Some(subscription);
                None
            }
        };
        drop(drop_now);
        Subscription::new(move || {
            let _ = self.release();
        })
    }
}

/// Adapters reopen a closed session. App watches instead finish normally.
/// When a host observer errors or panics, report it to the session reporter, detach its
/// underlying subscriptions immediately, and deliver `WatchEnd::ListenerError`.
pub(super) fn host_observer<T: Send + Sync + 'static>(
    observer: Observer<T>,
    session: crate::session::Session,
) -> (Observer<T>, impl FnOnce(Subscription) -> Subscription) {
    let guard = Arc::new(GuardHandle {
        state: std::sync::Mutex::new(GuardState {
            observer: Some(Arc::new(observer)),
            subscription: None,
            detached: false,
        }),
        session,
    });
    let advancing = Arc::clone(&guard);
    let ending = Arc::clone(&guard);
    let wrapped = Observer::new(
        move |value, ctx| {
            let target = advancing
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .observer
                .clone();
            if let Some(target) = target {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    (target.advance)(value, ctx)
                }));
                let error = match result {
                    Ok(Ok(())) => return Ok(()),
                    Ok(Err(error)) => error.to_string(),
                    Err(payload) => crate::session::panic_message(&*payload),
                };
                advancing.session.harness_report_in(
                    crate::session::ReportKind::Listener,
                    &error,
                    Some(ctx),
                );
                if let Some(failed) = advancing.release()
                    && let Err(payload) =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            (failed.end)(WatchEnd::ListenerError(error))
                        }))
                {
                    advancing.session.harness_report(
                        crate::session::ReportKind::Listener,
                        &crate::session::panic_message(&*payload),
                    );
                }
            }
            Ok(())
        },
        move |end| {
            if let Some(target) = ending.release() {
                let end = match end {
                    WatchEnd::Ended => WatchEnd::Failed("session closed".into()),
                    other => other,
                };
                if let Err(payload) =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (target.end)(end)))
                {
                    ending.session.harness_report(
                        crate::session::ReportKind::Listener,
                        &crate::session::panic_message(&*payload),
                    );
                }
            }
        },
    );
    (wrapped, move |subscription| guard.bind(subscription))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        EntryDraft, Harness,
        session::{ReportKind, SessionOptions},
        storage::memory::MemoryStorage,
        tasks::TaskDefinition,
    };
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    #[tokio::test]
    async fn host_observer_detaches_and_reports_errors_for_conversation_and_task_graph()
    -> Result<()> {
        let ctx = Context::background();
        let reported: Arc<Mutex<Vec<(ReportKind, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&reported);
        let options = SessionOptions {
            report: Some(Arc::new(move |kind, msg| {
                sink.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push((kind, msg.to_owned()));
            })),
            ..SessionOptions::default()
        };
        let harness = Harness::open(Arc::new(MemoryStorage::new()), options, &ctx).await?;
        let root = harness.root(&ctx).await?;
        let base_counts = harness.session.observer_counts();

        // 1. Conversation observer returning Err detaches follow_commits + subscribe_close and reports.
        let conv_calls = Arc::new(AtomicUsize::new(0));
        let conv_ends = Arc::new(Mutex::new(Vec::new()));
        let calls_ref = Arc::clone(&conv_calls);
        let ends_ref = Arc::clone(&conv_ends);
        let _conv_obs = harness
            .observe_conversation(
                root.id,
                ConversationWindow::default(),
                Observer::new(
                    move |_, _| {
                        calls_ref.fetch_add(1, Ordering::SeqCst);
                        Err("conv boom".into())
                    },
                    move |end| {
                        ends_ref.lock().unwrap_or_else(|e| e.into_inner()).push(end);
                    },
                ),
                &ctx,
            )
            .await?;
        assert_eq!(
            harness.session.observer_counts(),
            (base_counts.0 + 1, base_counts.1 + 1)
        );
        root.commit(
            async |tx| {
                tx.append_entry(
                    root.id,
                    EntryDraft {
                        kind: "note".into(),
                        ..Default::default()
                    },
                )
                .await?;
                Ok(())
            },
            &ctx,
            Default::default(),
        )
        .await?;
        assert_eq!(conv_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            *conv_ends.lock().unwrap_or_else(|e| e.into_inner()),
            vec![WatchEnd::ListenerError("conv boom".into())]
        );
        // Subscriptions must be detached immediately while _conv_obs is still held!
        assert_eq!(harness.session.observer_counts(), base_counts);
        // Subsequent commit does not invoke the failed observer again.
        root.commit(
            async |tx| {
                tx.append_entry(
                    root.id,
                    EntryDraft {
                        kind: "note".into(),
                        ..Default::default()
                    },
                )
                .await?;
                Ok(())
            },
            &ctx,
            Default::default(),
        )
        .await?;
        assert_eq!(conv_calls.load(Ordering::SeqCst), 1);

        // 2. Task graph observer panicking detaches follow_commits + subscribe_close and reports.
        let graph_calls = Arc::new(AtomicUsize::new(0));
        let graph_ends = Arc::new(Mutex::new(Vec::new()));
        let gcalls = Arc::clone(&graph_calls);
        let gends = Arc::clone(&graph_ends);
        let _graph_obs = harness
            .observe_task_graph(
                Observer::new(
                    move |_, _| {
                        gcalls.fetch_add(1, Ordering::SeqCst);
                        panic!("graph kaboom");
                    },
                    move |end| {
                        gends.lock().unwrap_or_else(|e| e.into_inner()).push(end);
                    },
                ),
                &ctx,
            )
            .await?;
        assert_eq!(
            harness.session.observer_counts(),
            (base_counts.0 + 1, base_counts.1 + 1)
        );
        let handler: crate::tasks::PhaseHandler<()> =
            Arc::new(|_, _, _| Box::pin(async { Ok(()) }));
        let dummy = crate::define_task(TaskDefinition::<()> {
            name: "test.dummy".into(),
            version: 1,
            initial: Arc::new(|_| Ok(serde_json::json!({"phase":"work"}))),
            phases: [("work".into(), handler.clone())].into_iter().collect(),
            abort: handler,
            migrate: None,
            hooks: (),
        });
        harness
            .session
            .commit(
                async |tx| {
                    let mut task_options =
                        crate::session::TaskOptions::new(crate::TaskOwnership::Conversation);
                    task_options.conversation_id = Some(root.id);
                    tx.create_task(&dummy, serde_json::json!({}), task_options)
                        .await?;
                    Ok(())
                },
                &ctx,
            )
            .await?;
        assert_eq!(graph_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            *graph_ends.lock().unwrap_or_else(|e| e.into_inner()),
            vec![WatchEnd::ListenerError("graph kaboom".into())]
        );
        // Subscriptions must be detached immediately while _graph_obs is still held!
        assert_eq!(harness.session.observer_counts(), base_counts);

        harness.close(&ctx).await?;
        // Closing must not send a second end event to already-failed observers.
        assert_eq!(conv_ends.lock().unwrap_or_else(|e| e.into_inner()).len(), 1);
        assert_eq!(
            graph_ends.lock().unwrap_or_else(|e| e.into_inner()).len(),
            1
        );
        assert_eq!(
            *reported.lock().unwrap_or_else(|e| e.into_inner()),
            vec![
                (ReportKind::Listener, "conv boom".into()),
                (ReportKind::Listener, "graph kaboom".into()),
            ]
        );
        Ok(())
    }
}
