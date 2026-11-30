//! Shared identical live reads deduplicated by query arguments and shape on an isolated context.

use super::{LiveQuery, LiveShape, ReadPlan, StoreEngine, StoredRead};
use crate::{
    Result,
    context::{Cancel, Context, lock},
    data::canonical_json_only,
    delta::Revision,
    json::JsonValue,
    state::Subscription,
    watch::WatchCall,
};
use indexmap::IndexMap;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::sync::watch;

pub type DecodeRow = Arc<dyn Fn(&StoredRead, &Context) -> Result<JsonValue> + Send + Sync>;

#[derive(Clone, Debug)]
pub enum ReadOutcome {
    Value(Revision),
    Failed(String),
}

pub type OutcomeCallback = Arc<dyn Fn(&ReadOutcome, &Context) + Send + Sync>;

fn canonical_sql_value(value: &rusqlite::types::Value) -> serde_json::Value {
    match value {
        rusqlite::types::Value::Null => serde_json::json!(["n"]),
        rusqlite::types::Value::Integer(n) => serde_json::json!(["i", n.to_string()]),
        rusqlite::types::Value::Real(n) => {
            let bits = if *n == 0.0 {
                0.0_f64.to_bits()
            } else {
                n.to_bits()
            };
            serde_json::json!(["r", bits.to_string()])
        }
        rusqlite::types::Value::Text(s) => serde_json::json!(["t", s]),
        rusqlite::types::Value::Blob(b) => serde_json::json!(["b", b]),
    }
}

pub fn shared_read_key(shape: &LiveShape, args: &JsonValue) -> Result<String> {
    let canonical = canonical_json_only(args)?;
    Ok(match shape {
        LiveShape::Rows { range, paged } => {
            let bounds = serde_json::to_string(&serde_json::json!([
                range
                    .after
                    .as_deref()
                    .map(|values| values.iter().map(canonical_sql_value).collect::<Vec<_>>()),
                range
                    .through
                    .as_deref()
                    .map(|values| values.iter().map(canonical_sql_value).collect::<Vec<_>>()),
            ]))?;
            format!("rows {} {paged} {bounds} {canonical}", range.limit)
        }
        LiveShape::Count => format!("count {canonical}"),
    })
}

#[derive(Default)]
struct SharedReadsInner {
    reads: HashMap<String, Arc<SharedRead>>,
}

/// Collection of active shared reads for a single named query instance.
#[derive(Clone)]
pub struct SharedReads {
    engine: StoreEngine,
    inner: Arc<Mutex<SharedReadsInner>>,
}

impl SharedReads {
    pub fn new(engine: StoreEngine) -> Self {
        Self {
            engine,
            inner: Arc::new(Mutex::new(SharedReadsInner::default())),
        }
    }

    pub fn get_or_open(
        &self,
        args: &JsonValue,
        shape: LiveShape,
        build: impl FnOnce() -> Result<(ReadPlan, DecodeRow)>,
    ) -> Result<Arc<SharedRead>> {
        let key = shared_read_key(&shape, args)?;
        if let Some(existing) = lock(&self.inner).reads.get(&key).cloned() {
            return Ok(existing);
        }
        let (plan, decode) = build()?;
        let read = SharedRead::open(
            self.engine.clone(),
            Some(Arc::downgrade(&self.inner)),
            key.clone(),
            shape,
            plan,
            decode,
        )?;
        let mut inner = lock(&self.inner);
        if let Some(existing) = inner.reads.get(&key).cloned() {
            drop(inner);
            read.close();
            return Ok(existing);
        }
        inner.reads.insert(key, read.clone());
        Ok(read)
    }

    pub fn active_count(&self) -> usize {
        lock(&self.inner).reads.len()
    }
}

struct ReadState {
    subscribers: IndexMap<u64, OutcomeCallback>,
    outcome: Option<ReadOutcome>,
    loading: Option<(crate::context::AbortSignal, Cancel)>,
    closed: bool,
}

pub struct SharedRead {
    engine: StoreEngine,
    registry: Option<std::sync::Weak<Mutex<SharedReadsInner>>>,
    key: String,
    live: LiveQuery,
    state: Mutex<ReadState>,
    settled: watch::Sender<bool>,
    next_sub_id: AtomicU64,
    _subscription: Mutex<Option<Subscription>>,
}

pub struct SharedSubscription {
    read: Arc<SharedRead>,
    id: u64,
    settled: watch::Receiver<bool>,
    active: bool,
}

impl SharedSubscription {
    pub async fn settled(&mut self) {
        if *self.settled.borrow() {
            return;
        }
        while self.settled.changed().await.is_ok() {
            if *self.settled.borrow() {
                break;
            }
        }
    }

    pub fn unsubscribe(mut self) {
        if self.active {
            self.active = false;
            self.read.unsubscribe(self.id);
        }
    }
}

impl Drop for SharedSubscription {
    fn drop(&mut self) {
        if self.active {
            self.active = false;
            self.read.unsubscribe(self.id);
        }
    }
}

impl SharedRead {
    pub fn open_unshared(
        engine: StoreEngine,
        shape: LiveShape,
        plan: ReadPlan,
        decode: DecodeRow,
    ) -> Result<Arc<Self>> {
        Self::open(engine, None, String::new(), shape, plan, decode)
    }

    fn open(
        engine: StoreEngine,
        registry: Option<std::sync::Weak<Mutex<SharedReadsInner>>>,
        key: String,
        shape: LiveShape,
        plan: ReadPlan,
        decode: DecodeRow,
    ) -> Result<Arc<Self>> {
        let live = engine.live_query(shape)?;
        let (settled, _) = watch::channel(false);
        let shared = Arc::new(Self {
            engine: engine.clone(),
            registry,
            key,
            live: live.clone(),
            state: Mutex::new(ReadState {
                subscribers: IndexMap::new(),
                outcome: None,
                loading: None,
                closed: false,
            }),
            settled,
            next_sub_id: AtomicU64::new(1),
            _subscription: Mutex::new(None),
        });
        let weak = Arc::downgrade(&shared);
        let live_sub = live.clone();
        let subscription = live.source().subscribe(
            move |call, context| {
                let Some(shared) = weak.upgrade() else {
                    return Ok(());
                };
                let outcome = match call {
                    WatchCall::Value { .. } => match live_sub.value() {
                        Ok(rev) => ReadOutcome::Value(rev),
                        Err(err) => ReadOutcome::Failed(err.to_string()),
                    },
                    WatchCall::Failed { error } => ReadOutcome::Failed(error),
                };
                shared.on_outcome(outcome, context);
                Ok(())
            },
            |_| {},
        );
        *lock(&shared._subscription) = Some(subscription);
        shared.start_load(plan, decode);
        Ok(shared)
    }

    fn on_outcome(&self, outcome: ReadOutcome, context: &Context) {
        let callbacks: Vec<OutcomeCallback> = {
            let mut state = lock(&self.state);
            if state.closed {
                return;
            }
            state.outcome = Some(outcome.clone());
            state.subscribers.values().cloned().collect()
        };
        for cb in callbacks {
            cb(&outcome, context);
        }
        let _ = self.settled.send_replace(true);
    }

    fn start_load(&self, plan: ReadPlan, decode: DecodeRow) {
        let (load_ctx, cancel) = Context::background().with_cancel();
        let signal = load_ctx
            .abort_signal()
            .into_iter()
            .next()
            // INFALLIBLE: `with_cancel()` always attaches an abort signal
            .unwrap();
        let previous = {
            let mut state = lock(&self.state);
            if state.closed {
                return;
            }
            state.loading.replace((signal, cancel))
        };
        if let Some((_, prev)) = previous {
            prev.cancel("overtaken by newer read load");
        }
        let fut = self
            .live
            .read_mapped(&self.engine, plan, load_ctx, move |row, ctx| {
                decode(row, ctx)
            });
        let settled = self.settled.clone();
        tokio::spawn(async move {
            let _ = fut.await;
            let _ = settled.send_replace(true);
        });
    }

    pub fn rebind(&self, plan: ReadPlan, decode: DecodeRow) {
        self.start_load(plan, decode);
    }

    pub fn subscribe(
        self: &Arc<Self>,
        callback: impl Fn(&ReadOutcome, &Context) + Send + Sync + 'static,
        context: &Context,
    ) -> Result<SharedSubscription> {
        let id = self.next_sub_id.fetch_add(1, Ordering::Relaxed);
        let cb: OutcomeCallback = Arc::new(callback);
        let immediate = {
            let mut state = lock(&self.state);
            state.subscribers.insert(id, cb.clone());
            state.outcome.clone()
        };
        if let Some(outcome) = immediate {
            let ctx = context.clone();
            self.engine.batch().within(context, move || {
                cb(&outcome, &ctx);
                Ok(())
            })?;
        }
        Ok(SharedSubscription {
            read: self.clone(),
            id,
            settled: self.settled.subscribe(),
            active: true,
        })
    }

    pub fn is_closed(&self) -> bool {
        lock(&self.state).closed
    }

    pub fn is_loading(&self) -> bool {
        lock(&self.state)
            .loading
            .as_ref()
            .is_some_and(|(signal, _)| !signal.aborted())
    }

    fn unsubscribe(&self, id: u64) {
        let should_close = {
            let mut state = lock(&self.state);
            state.subscribers.shift_remove(&id);
            state.subscribers.is_empty() && !state.closed
        };
        if should_close {
            self.close();
        }
    }

    pub fn close(&self) {
        let loading = {
            let mut state = lock(&self.state);
            if state.closed {
                return;
            }
            state.closed = true;
            state.subscribers.clear();
            state.loading.take()
        };
        if let Some((_, cancel)) = loading {
            cancel.cancel("shared read closed");
        }
        self.live.close("shared read closed");
        let _ = self.settled.send_replace(true);
        if let Some(reg) = self.registry.as_ref().and_then(|w| w.upgrade()) {
            lock(&reg).reads.remove(&self.key);
        }
    }
}
