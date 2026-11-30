use pi_rs_chord::{
    Result,
    context::Context,
    contracts::schema as s,
    delta::{Op, Segment},
    documents::{Definition, DocumentStore, Documents, KeyedBy, Line, SealToken},
    json::JsonValue,
    state::Batch,
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
fn value(text: &str) -> JsonValue {
    // INFALLIBLE: callers supply authored literal or formatted JSON fixtures.
    serde_json::from_str(text).unwrap_or_else(|e| unreachable!("invalid fixture: {e}"))
}
fn definition(name: &str, keyed: KeyedBy, persist: bool) -> Result<Arc<Definition>> {
    Ok(Arc::new(
        Definition::new(name, s::obj([("n", s::required(s::int()))]), 1, || {
            Ok(value("{\"n\":0}"))
        })?
        .keyed(keyed)
        .persisted(persist, |_, _, _| false),
    ))
}
fn owner(store: Option<DocumentStore>) -> Documents {
    Documents::new("owner", Batch::new(|_| {}), store, |_| {})
}
#[tokio::test]
async fn line_reserves_fifo_before_poll_and_release_is_idempotent() -> Result<()> {
    let line = Line::default();
    let first = line.acquire();
    let second = line.acquire();
    let mut third = Box::pin(line.acquire());
    let a = first.await?;
    std::future::poll_fn(|cx| {
        assert!(third.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    a.release();
    a.release();
    std::future::poll_fn(|cx| {
        assert!(third.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    let b = second.await?;
    b.release();
    let c = third.await?;
    let abandoned = line.acquire();
    let next = line.acquire();
    drop(abandoned);
    c.release();
    next.await?.release();
    Ok(())
}
#[tokio::test]
async fn singleton_activation_atomic_retirement_and_settled_drafts() -> Result<()> {
    let docs = owner(None);
    let ctx = Context::background();
    let attempt = docs.attempt();
    let handle = attempt.declare(definition("list", KeyedBy::Singleton, false)?)?;
    assert!(handle.value().is_err());
    attempt.activate(&ctx).await?;
    let initial = handle.value()?;
    let frames = Arc::new(Mutex::new(Vec::new()));
    let output = frames.clone();
    let source = handle.source()?;
    let _subscription = source.subscribe(
        move |v, _| {
            output
                .lock()
                .map_err(|_| pi_rs_chord::Error::Closed)?
                .push(v);
            Ok(())
        },
        |_| {},
    );
    let h = handle.clone();
    let retained = Arc::new(Mutex::new(None));
    let held = retained.clone();
    docs.transaction(handle.token(), &ctx, move |tx| async move {
        let draft = tx.draft(&h, None).await?;
        draft.set(&[Segment::Key("n".into())], JsonValue::Number(1.0))?;
        *held.lock().map_err(|_| pi_rs_chord::Error::Closed)? = Some(draft);
        Ok(())
    })
    .await?;
    assert_eq!(handle.value()?.to_json(), value("{\"n\":1}"));
    assert!(
        retained
            .lock()
            .map_err(|_| pi_rs_chord::Error::Closed)?
            .as_ref()
            .is_some_and(|d| d.value().is_err())
    );
    let h = handle.clone();
    docs.transaction(handle.token(), &ctx, move |tx| async move {
        tx.retire(&h, None).await?;
        let draft = tx.draft(&h, None).await?;
        draft.set(&[Segment::Key("n".into())], JsonValue::Number(2.0))?;
        Ok(())
    })
    .await?;
    assert!(
        matches!(frames.lock().map_err(|_|pi_rs_chord::Error::Closed)?.last(),Some(pi_rs_chord::watch::WatchCall::Value{retired:true,ops,..})if matches!(ops.as_slice(),[Op::Replace(_)]))
    );
    let h = handle.clone();
    docs.transaction(handle.token(), &ctx, move |tx| async move {
        tx.retire(&h, None).await
    })
    .await?;
    assert!(handle.value()?.ptr_eq(&initial));
    docs.end();
    assert!(handle.value().is_err());
    Ok(())
}
#[tokio::test]
async fn keyed_absence_noop_creation_key_order_and_migration() -> Result<()> {
    let docs = owner(None);
    let ctx = Context::background();
    let a = docs.attempt();
    let h = a.declare(definition("drafts", KeyedBy::String, false)?)?;
    a.activate(&ctx).await?;
    assert!(h.get("a", &ctx).await?.is_none());
    for (key, n) in [("b", 2.0), ("", 1.0), ("a", 0.0)] {
        let handle = h.clone();
        docs.transaction(h.token(), &ctx, move |tx| async move {
            tx.draft(&handle, Some(key.into()))
                .await?
                .set(&[Segment::Key("n".into())], JsonValue::Number(n))
        })
        .await?;
    }
    assert_eq!(h.keys(&ctx).await?, vec!["", "b"]);
    let a = docs.attempt();
    let migrated = Arc::new(
        Definition::new("drafts", s::obj([("n", s::required(s::int()))]), 2, || {
            Ok(value("{\"n\":9}"))
        })?
        .keyed(KeyedBy::String)
        .migrating(|_, from| Ok(value(&format!("{{\"n\":{from}}}")))),
    );
    let h2 = a.declare(migrated)?;
    a.activate(&ctx).await?;
    assert!(h.get("b", &ctx).await.is_err());
    assert_eq!(
        h2.get("b", &ctx).await?.map(|v| v.to_json()),
        Some(value("{\"n\":1}"))
    );
    Ok(())
}
#[tokio::test]
async fn definition_checks_initial_once_migration_always_and_schema_versions() -> Result<()> {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let def = Definition::new(
        "count",
        s::obj([("n", s::required(s::int()))]),
        1,
        move || {
            let n = count.fetch_add(1, Ordering::SeqCst);
            Ok(if n == 0 {
                value("{\"n\":0}")
            } else {
                value("{\"n\":\"unchecked\"}")
            })
        },
    )?;
    assert!(def.initial().is_ok());
    assert!(def.initial().is_ok());
    let bad = Definition::new("bad", s::int(), 1, || Ok(JsonValue::Null))?;
    assert!(bad.initial().is_err());
    assert!(bad.initial().is_err());
    let migration = Definition::new("migrate", s::int(), 2, || Ok(JsonValue::Number(1.0)))?
        .migrating(|_, _| Ok(JsonValue::String("invalid".into())));
    assert!(migration.migrate(JsonValue::Null, 1).is_err());
    assert!(migration.migrate(JsonValue::Null, 1).is_err());
    let docs = owner(None);
    let a = docs.attempt();
    a.declare(Arc::new(def))?;
    a.activate(&Context::background()).await?;
    assert!(
        docs.attempt()
            .declare(Arc::new(Definition::new(
                "count",
                s::obj([("other", s::required(s::int()))]),
                1,
                || Ok(value("{\"other\":1}"))
            )?))
            .is_err()
    );
    Ok(())
}
#[tokio::test]
async fn fence_cuts_unadmitted_transaction_and_releases_line() -> Result<()> {
    let docs = owner(None);
    let ctx = Context::background();
    let a = docs.attempt();
    let h = a.declare(definition("list", KeyedBy::Singleton, false)?)?;
    a.activate(&ctx).await?;
    let (started, ready) = tokio::sync::oneshot::channel();
    let (finish, wait) = tokio::sync::oneshot::channel();
    let d = docs.clone();
    let handle = h.clone();
    let token = handle.token().clone();
    let task = tokio::spawn(async move {
        d.transaction(&token, &Context::background(), move |tx| async move {
            let draft = tx.draft(&handle, None).await?;
            draft.set(&[Segment::Key("n".into())], JsonValue::Number(5.0))?;
            let _ = started.send(());
            let _ = wait.await;
            Ok(())
        })
        .await
    });
    ready.await.map_err(|_| pi_rs_chord::Error::Closed)?;
    docs.fence(h.token());
    docs.settled().await?;
    assert_eq!(h.value()?.to_json(), value("{\"n\":0}"));
    let _ = finish.send(());
    assert!(task.await.map_err(|_| pi_rs_chord::Error::Closed)?.is_err());
    assert!(!SealToken::default().sealed());
    Ok(())
}
#[tokio::test]
async fn persisted_singleton_deltas_checkpoint_and_restart_are_v3_compatible() -> Result<()> {
    let file = tempfile::NamedTempFile::new()?;
    let db = pi_rs_chord::sqlite::SqliteDatabase::open(file.path(), Default::default()).await?;
    pi_rs_chord::store::apply_store_schema(&db).await?;
    let store = DocumentStore::new(db.clone(), "stable.owner");
    let ctx = Context::background();
    let docs = owner(Some(store.clone()));
    let a = docs.attempt();
    let h = a.declare(definition("list", KeyedBy::Singleton, true)?)?;
    a.activate(&ctx).await?;
    for n in [1.0, 2.0] {
        let handle = h.clone();
        docs.transaction(h.token(), &ctx, move |tx| async move {
            tx.draft(&handle, None)
                .await?
                .set(&[Segment::Key("n".into())], JsonValue::Number(n))
        })
        .await?;
    }
    let rows = db
        .call(|c| {
            let mut s =
                c.prepare("SELECT kind,version,content FROM chord_revisions ORDER BY seq")?;
            Ok(s.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?)
        })
        .await?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].0, "base");
    assert_eq!(rows[1].0, "delta");
    docs.end();
    let docs = owner(Some(store));
    let a = docs.attempt();
    let h = a.declare(definition("list", KeyedBy::Singleton, true)?)?;
    a.activate(&ctx).await?;
    assert_eq!(h.value()?.to_json(), value("{\"n\":2}"));
    db.close().await?;
    Ok(())
}

#[tokio::test]
async fn transaction_cancelled_suppresses_only_own_object_end_cancellations() -> Result<()> {
    use pi_rs_chord::{Error, context::AbortSignal, data::ChordError};

    let reports = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = reports.clone();
    let docs = Documents::new("owner", Batch::new(|_| {}), None, move |msg| {
        sink.lock().unwrap_or_else(|e| e.into_inner()).push(msg);
    });
    let attempt = docs.attempt();
    let handle = attempt.declare(definition("list", KeyedBy::Singleton, false)?)?;
    attempt.activate(&Context::background()).await?;

    // 1. Own-end cancellation (abort origin registered on token, error is cut/abort) is silent.
    let (own_sig, own_cancel) = AbortSignal::new();
    let own_ctx = Context::background().with_abort_signal(own_sig.clone());
    handle.token().ends_with(own_sig.clone());
    let (entered, ready) = tokio::sync::oneshot::channel();
    let (release, wait) = tokio::sync::oneshot::channel();
    let d = docs.clone();
    let h = handle.clone();
    let tok = handle.token().clone();
    let ctx1 = own_ctx.clone();
    let task = tokio::spawn(async move {
        d.transaction(&tok, &ctx1, move |tx| async move {
            let draft = tx.draft(&h, None).await?;
            draft.set(&[Segment::Key("n".into())], JsonValue::Number(1.0))?;
            let _ = entered.send(());
            let _ = wait.await;
            Ok(())
        })
        .await
    });
    ready.await.map_err(|_| Error::Closed)?;
    own_cancel.cancel("reloaded");
    let _ = release.send(());
    assert!(task.await.map_err(|_| Error::Closed)?.is_err());
    assert!(reports.lock().unwrap_or_else(|e| e.into_inner()).is_empty());

    // 2. Caller cancellation carrying the exact same reason string ("reloaded") IS reported.
    let (caller_sig, caller_cancel) = AbortSignal::new();
    let (attempt_sig2, _) = AbortSignal::new();
    handle.token().ends_with(attempt_sig2.clone());
    let linked_ctx = Context::background()
        .with_abort_signal(caller_sig)
        .with_abort_signal(attempt_sig2);
    let (entered, ready) = tokio::sync::oneshot::channel();
    let (release, wait) = tokio::sync::oneshot::channel();
    let d = docs.clone();
    let h = handle.clone();
    let tok = handle.token().clone();
    let task = tokio::spawn(async move {
        d.transaction(&tok, &linked_ctx, move |tx| async move {
            let draft = tx.draft(&h, None).await?;
            draft.set(&[Segment::Key("n".into())], JsonValue::Number(2.0))?;
            let _ = entered.send(());
            let _ = wait.await;
            Ok(())
        })
        .await
    });
    ready.await.map_err(|_| Error::Closed)?;
    caller_cancel.cancel("reloaded");
    let _ = release.send(());
    assert!(task.await.map_err(|_| Error::Closed)?.is_err());
    {
        let mut r = reports.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(r.len(), 1);
        assert!(r[0].starts_with("transaction_cancelled"));
        r.clear();
    }

    // 3. Transaction failing with its own unrelated error as its own end fires IS reported.
    let (own_sig3, own_cancel3) = AbortSignal::new();
    let own_ctx3 = Context::background().with_abort_signal(own_sig3.clone());
    handle.token().ends_with(own_sig3);
    let (entered, ready) = tokio::sync::oneshot::channel();
    let (release, wait) = tokio::sync::oneshot::channel();
    let d = docs.clone();
    let h = handle.clone();
    let tok = handle.token().clone();
    let task = tokio::spawn(async move {
        d.transaction(&tok, &own_ctx3, move |tx| async move {
            let _ = tx.draft(&h, None).await?;
            let _ = entered.send(());
            let _ = wait.await;
            Err::<(), _>(Error::Invalid("malformed input".into()))
        })
        .await
    });
    ready.await.map_err(|_| Error::Closed)?;
    own_cancel3.cancel("ended");
    let _ = release.send(());
    let err = task.await.map_err(|_| Error::Closed)?;
    assert!(matches!(err, Err(Error::Invalid(ref m)) if m == "malformed input"));
    {
        let mut r = reports.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(r.len(), 1);
        assert!(r[0].starts_with("transaction_cancelled"));
        r.clear();
    }

    // 4. Cut-at-seal own-end cancellation (fence after own-end signal) is silent.
    let (own_sig4, own_cancel4) = AbortSignal::new();
    let own_ctx4 = Context::background().with_abort_signal(own_sig4.clone());
    handle.token().ends_with(own_sig4);
    let (entered, ready) = tokio::sync::oneshot::channel();
    let (release, wait) = tokio::sync::oneshot::channel();
    let d = docs.clone();
    let h = handle.clone();
    let tok = handle.token().clone();
    let task = tokio::spawn(async move {
        d.transaction(&tok, &own_ctx4, move |tx| async move {
            let draft = tx.draft(&h, None).await?;
            draft.set(&[Segment::Key("n".into())], JsonValue::Number(3.0))?;
            let _ = entered.send(());
            let _ = wait.await;
            // After fence, trying to draft again returns the transaction's cut error.
            tx.draft(&h, None).await.map(|_| ())
        })
        .await
    });
    ready.await.map_err(|_| Error::Closed)?;
    own_cancel4.cancel("ended");
    docs.fence(handle.token());
    let _ = release.send(());
    let err = task.await.map_err(|_| Error::Closed)?;
    assert!(
        matches!(err, Err(Error::Chord(ref c)) if c.code == "released" && c.reason.as_deref() == Some("discarded"))
    );
    assert!(reports.lock().unwrap_or_else(|e| e.into_inner()).is_empty());

    // 5. Aborted ChordError matching own-end reason is also silent on a fresh attempt.
    let attempt2 = docs.attempt();
    let handle2 = attempt2.declare(definition("list", KeyedBy::Singleton, false)?)?;
    attempt2.activate(&Context::background()).await?;
    let (own_sig5, own_cancel5) = AbortSignal::new();
    let own_ctx5 = Context::background().with_abort_signal(own_sig5.clone());
    handle2.token().ends_with(own_sig5);
    own_cancel5.cancel("ended");
    let res = docs
        .transaction(handle2.token(), &own_ctx5, |_| async {
            Err::<(), _>(ChordError::new("aborted", "ended").into())
        })
        .await;
    assert!(res.is_err());
    assert!(reports.lock().unwrap_or_else(|e| e.into_inner()).is_empty());
    Ok(())
}

#[tokio::test]
async fn host_transaction_cancelled_reports_caller_and_own_errors_but_suppresses_own_end()
-> Result<()> {
    use pi_rs_chord::{
        Error,
        contracts::{Contract, Member},
        data::ChordError,
        host::{
            HostError, HostOptions, Members, PluginFacet, ServeOptions, create_host, define_facet,
        },
        jobs::{JobImplementation, JobOptions, define_job},
    };

    let owner_contract = Arc::new(Contract::local(
        "app.owner",
        1,
        vec![("id".into(), s::int())],
        indexmap::IndexMap::from([
            (
                "list".into(),
                Member::State(s::obj([("n", s::required(s::int()))])),
            ),
            ("touch".into(), s::method(None, None)),
        ]),
    )?);

    let caller_contract = Arc::new(Contract::local(
        "app.caller",
        1,
        vec![("id".into(), s::int())],
        indexmap::IndexMap::new(),
    )?);

    let errors = Arc::new(Mutex::new(Vec::<HostError>::new()));
    let sink = errors.clone();
    let host = create_host(HostOptions {
        on_error: Arc::new(move |err| {
            sink.lock().unwrap_or_else(|e| e.into_inner()).push(err);
        }),
        ..HostOptions::default()
    })?;
    let ctx = Context::background();

    let cancelled_errors = || -> Vec<HostError> {
        errors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|e| e.kind == "transaction_cancelled")
            .cloned()
            .collect()
    };

    // Case A: on_live transaction cancelled by reload and object end -> silent.
    let (live_entered_tx, live_entered_rx) = tokio::sync::oneshot::channel();
    let live_entered = Arc::new(Mutex::new(Some(live_entered_tx)));
    let make_owner_facet = |enter: Arc<Mutex<Option<tokio::sync::oneshot::Sender<()>>>>| {
        let c = owner_contract.clone();
        define_facet(move |f| {
            let c = c.clone();
            let enter = enter.clone();
            f.serve(
                c,
                move |_, _, self_| {
                    let doc = self_.state(definition("list", KeyedBy::Singleton, false)?)?;
                    let doc_live = doc.clone();
                    let enter = enter.clone();
                    self_.on_live(move |ctx| {
                        let doc = doc_live.clone();
                        let enter = enter.clone();
                        Box::pin(async move {
                            let inner_ctx = ctx.context.clone();
                            let _ = doc
                                .change(&ctx.context, move |draft| {
                                    let enter = enter.clone();
                                    Box::pin(async move {
                                        draft.set(
                                            &[Segment::Key("n".into())],
                                            JsonValue::Number(1.0),
                                        )?;
                                        if let Some(tx) =
                                            enter.lock().unwrap_or_else(|e| e.into_inner()).take()
                                        {
                                            let _ = tx.send(());
                                        }
                                        let reason = inner_ctx
                                            .abort_signal()
                                            .ok_or(Error::Closed)?
                                            .cancelled()
                                            .await;
                                        Err::<(), _>(ChordError::new("aborted", reason).into())
                                    })
                                })
                                .await;
                            Ok(())
                        })
                    });
                    let doc_method = doc.clone();
                    let mut members = Members::new();
                    members.state("list", doc.source()?)?;
                    members.method("touch", move |_, ctx| {
                        let doc = doc_method.clone();
                        Box::pin(async move {
                            let inner_ctx = ctx.context.clone();
                            doc.change(&ctx.context, move |draft| {
                                Box::pin(async move {
                                    draft
                                        .set(&[Segment::Key("n".into())], JsonValue::Number(2.0))?;
                                    let reason = inner_ctx
                                        .abort_signal()
                                        .ok_or(Error::Closed)?
                                        .cancelled()
                                        .await;
                                    Err::<JsonValue, _>(ChordError::new("aborted", reason).into())
                                })
                            })
                            .await
                        })
                    })?;
                    Ok(members)
                },
                ServeOptions::default(),
            )
        })
    };

    host.load(
        vec![PluginFacet::new("owner", make_owner_facet(live_entered))],
        &ctx,
    )
    .await?;
    let held = host
        .get(owner_contract.clone(), value(r#"{"id":1}"#), &ctx)
        .await?;
    live_entered_rx.await.map_err(|_| Error::Closed)?;

    // Reload stops the routine's transaction -> no transaction_cancelled reported.
    let (live_entered_tx2, live_entered_rx2) = tokio::sync::oneshot::channel();
    let live_entered2 = Arc::new(Mutex::new(Some(live_entered_tx2)));
    host.reload(
        vec![PluginFacet::new("owner", make_owner_facet(live_entered2))],
        &ctx,
    )
    .await?;
    live_entered_rx2.await.map_err(|_| Error::Closed)?;
    assert!(cancelled_errors().is_empty());

    // Method transaction cancelled by caller (even with reason "reloaded") -> reported!
    let (caller_ctx, caller_cancel) = ctx.with_cancel();
    let held_call = held.clone();
    let call_task =
        tokio::spawn(async move { held_call.call("touch", JsonValue::Null, &caller_ctx).await });
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    caller_cancel.cancel("reloaded");
    assert!(call_task.await.map_err(|_| Error::Closed)?.is_err());
    assert_eq!(cancelled_errors().len(), 1);
    assert_eq!(cancelled_errors()[0].error, "reloaded");
    errors.lock().unwrap_or_else(|e| e.into_inner()).clear();

    // Method transaction cancelled by calling object ending -> reported on callee!
    let (caller_started_tx, caller_started_rx) = tokio::sync::oneshot::channel();
    let caller_started = Arc::new(Mutex::new(Some(caller_started_tx)));
    let oc = owner_contract.clone();
    let cc = caller_contract.clone();
    let caller_facet = define_facet(move |f| {
        let oc = oc.clone();
        let cc = cc.clone();
        let caller_started = caller_started.clone();
        f.serve(
            cc,
            move |_, _, self_| {
                let oc = oc.clone();
                let caller_started = caller_started.clone();
                self_.on_live(move |ctx| {
                    let oc = oc.clone();
                    let caller_started = caller_started.clone();
                    Box::pin(async move {
                        let target = ctx.get(oc, value(r#"{"id":1}"#))?;
                        if let Some(tx) = caller_started
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .take()
                        {
                            let _ = tx.send(());
                        }
                        let _ = ctx.call(&target, "touch", JsonValue::Null).await;
                        Ok(())
                    })
                });
                Ok(Members::new())
            },
            ServeOptions::default(),
        )
    });
    host.reload(
        vec![
            PluginFacet::new("owner", make_owner_facet(Arc::new(Mutex::new(None)))),
            PluginFacet::new("caller", caller_facet),
        ],
        &ctx,
    )
    .await?;
    let caller_held = host
        .get(caller_contract.clone(), value(r#"{"id":1}"#), &ctx)
        .await?;
    caller_started_rx.await.map_err(|_| Error::Closed)?;
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    // Ending caller aborts its outbound call on owner -> owner reports transaction_cancelled!
    caller_held.release();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(cancelled_errors().len(), 1);
    errors.lock().unwrap_or_else(|e| e.into_inner()).clear();

    // Ending the owner object itself while on_live + method transactions are open -> silent!
    held.release();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(cancelled_errors().is_empty());

    // Own error inside routine transaction right as object ends -> reported!
    let (err_entered_tx, err_entered_rx) = tokio::sync::oneshot::channel();
    let (err_done_tx, err_done_rx) = tokio::sync::oneshot::channel();
    let (fail_tx, fail_rx) = tokio::sync::oneshot::channel::<()>();
    let err_entered = Arc::new(Mutex::new(Some(err_entered_tx)));
    let err_done = Arc::new(Mutex::new(Some(err_done_tx)));
    let fail_gate = Arc::new(Mutex::new(Some(fail_rx)));
    let oc_err = owner_contract.clone();
    let err_facet = define_facet(move |f| {
        let oc = oc_err.clone();
        let err_entered = err_entered.clone();
        let err_done = err_done.clone();
        let fail_gate = fail_gate.clone();
        f.serve(
            oc,
            move |_, _, self_| {
                let doc = self_.state(definition("list", KeyedBy::Singleton, false)?)?;
                let doc_live = doc.clone();
                let err_entered = err_entered.clone();
                let err_done = err_done.clone();
                let fail_gate = fail_gate.clone();
                self_.on_live(move |ctx| {
                    let doc = doc_live.clone();
                    let err_entered = err_entered.clone();
                    let err_done = err_done.clone();
                    let fail_gate = fail_gate.clone();
                    Box::pin(async move {
                        tokio::spawn(async move {
                            let _ = doc
                                .change(&ctx.context, move |draft| {
                                    let err_entered = err_entered.clone();
                                    let fail_gate = fail_gate.clone();
                                    Box::pin(async move {
                                        draft.set(
                                            &[Segment::Key("n".into())],
                                            JsonValue::Number(1.0),
                                        )?;
                                        if let Some(tx) = err_entered
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .take()
                                        {
                                            let _ = tx.send(());
                                        }
                                        let rx = fail_gate
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .take();
                                        if let Some(rx) = rx {
                                            let _ = rx.await;
                                        }
                                        Err::<(), _>(Error::Invalid("malformed input".into()))
                                    })
                                })
                                .await;
                            if let Some(tx) =
                                err_done.lock().unwrap_or_else(|e| e.into_inner()).take()
                            {
                                let _ = tx.send(());
                            }
                        });
                        Ok(())
                    })
                });
                let mut members = Members::new();
                members.state("list", doc.source()?)?;
                members.method("touch", |_, _| Box::pin(async { Ok(JsonValue::Null) }))?;
                Ok(members)
            },
            ServeOptions::default(),
        )
    });
    host.reload(vec![PluginFacet::new("owner", err_facet)], &ctx)
        .await?;
    let held_err = host
        .get(owner_contract.clone(), value(r#"{"id":2}"#), &ctx)
        .await?;
    err_entered_rx.await.map_err(|_| Error::Closed)?;
    held_err.release();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let _ = fail_tx.send(());
    err_done_rx.await.map_err(|_| Error::Closed)?;
    assert_eq!(cancelled_errors().len(), 1);
    errors.lock().unwrap_or_else(|e| e.into_inner()).clear();

    // Job run cut off by host close -> silent!
    let job_contract = Arc::new(Contract::local(
        "app.worker",
        1,
        vec![],
        indexmap::IndexMap::from([(
            "list".into(),
            Member::State(s::obj([("n", s::required(s::int()))])),
        )]),
    )?);
    let (job_entered_tx, job_entered_rx) = tokio::sync::oneshot::channel();
    let job_entered = Arc::new(Mutex::new(Some(job_entered_tx)));
    let jc = job_contract.clone();
    let job_facet = define_facet(move |f| {
        let jc = jc.clone();
        let job_entered = job_entered.clone();
        f.serve(
            jc,
            move |_, _, self_| {
                let doc = self_.state(definition("list", KeyedBy::Singleton, false)?)?;
                let doc_job = doc.clone();
                let job_entered = job_entered.clone();
                let job = self_.job(
                    define_job("work", JobOptions::new(1, s::nul(), s::nul()))?,
                    JobImplementation::new(move |_, jctx| {
                        let doc = doc_job.clone();
                        let job_entered = job_entered.clone();
                        Box::pin(async move {
                            let inner_ctx = jctx.context.clone();
                            let _ = doc
                                .change(&jctx.context, move |draft| {
                                    let job_entered = job_entered.clone();
                                    Box::pin(async move {
                                        draft.set(
                                            &[Segment::Key("n".into())],
                                            JsonValue::Number(9.0),
                                        )?;
                                        if let Some(tx) = job_entered
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .take()
                                        {
                                            let _ = tx.send(());
                                        }
                                        let reason = inner_ctx
                                            .abort_signal()
                                            .ok_or(Error::Closed)?
                                            .cancelled()
                                            .await;
                                        Err::<(), _>(ChordError::new("aborted", reason).into())
                                    })
                                })
                                .await;
                            Ok(JsonValue::Null)
                        })
                    }),
                )?;
                self_.on_live(move |ctx| {
                    let job = job.clone();
                    Box::pin(async move {
                        let _ = job
                            .get()?
                            .start(JsonValue::Null, None, &ctx.context)
                            .await?;
                        Ok(())
                    })
                });
                let mut members = Members::new();
                members.state("list", doc.source()?)?;
                Ok(members)
            },
            ServeOptions::default(),
        )
    });
    host.reload(vec![PluginFacet::new("worker", job_facet)], &ctx)
        .await?;
    job_entered_rx.await.map_err(|_| Error::Closed)?;
    host.close(&ctx).await?;
    assert!(cancelled_errors().is_empty());
    Ok(())
}
