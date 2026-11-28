use indexmap::IndexMap;
use pi_rs_chord::{
    Error, Result,
    context::Context,
    contracts::{schema::*, *},
    data::args::Provider,
    delta::diff_shared,
    host::*,
    json::{JsonString, JsonValue},
    link::{
        Body, Channel, ChannelHandler, ChannelOptions, Codec, LinkCloseReason, Message,
        memory_link_pair,
    },
    node::{surfaces::Surface, workers::clear_stale_lock},
    remote::{RemoteOptions, RemotePeer},
    sqlite::{Options as SqliteOptions, SqliteDatabase},
    state::{Batch, NativeSource},
    store::{
        Bindings, ColumnRecord, ColumnType, LiveShape, Projection, Query, ReadPlan, ReadRange,
        StoreEngine, TableDefinition, WhereNode,
        shared_read::{ReadOutcome, SharedReads},
    },
    surfaces::{LoadedFacets, ScriptEntry, ScriptSet, SetEntry, live_grant},
    sync::{
        AsyncRemote, MemorySyncState, PutBatchResult, RefusalReason, RemoteListing, SyncClient,
        SyncFuture, UploadResult,
    },
    tui::TuiScope,
    web::{PageEffect, PageScripts},
};
use serde_json::json;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

fn j(text: &str) -> Result<JsonValue> {
    JsonValue::parse(text)
}

fn server_kind(params: &JsonValue) -> Result<Address> {
    let _ = params;
    HostKind::new("server", read_params(&[], "server")?)?
        .address(JsonValue::Object(IndexMap::new()))
}

#[test]
fn contracts_grantable_flags_messages_admission_query_args_and_evolution() -> Result<()> {
    let flag_label = MessageData::new(
        "app",
        "can_export",
        vec![
            MessageParam::String("csv".into()),
            MessageParam::Number(2.0),
        ],
    );
    let contract = Contract::remote(
        "doc",
        1,
        vec![],
        IndexMap::from([
            ("title".into(), Member::State(str())),
            ("secret".into(), grantable(Member::State(str()))),
            ("run".into(), grantable(method(Some(int()), Some(str())))),
        ]),
        IndexMap::from([("export".into(), flag_label.clone())]),
        Arc::new(server_kind),
    )?
    .with_admission(obj([("role", required(str()))]))?;

    assert_eq!(contract.current().grantable.as_slice(), &["secret", "run"]);
    assert_eq!(
        contract.current().grants.as_slice(),
        &["export", "run", "secret"]
    );
    assert_eq!(contract.flags().get("export"), Some(&flag_label));

    // Admission schema must be an object and forbid `granted`.
    assert!(contract.clone().with_admission(str()).is_err());
    assert!(
        contract
            .clone()
            .with_admission(obj([("granted", required(str()))]))
            .is_err()
    );

    // Non-finite floats in message params fail conversion cleanly.
    let bad_param = MessageParam::Number(f64::NAN);
    assert!(bad_param.to_json_value().is_err());

    // query_arguments rejects `bytes`.
    assert!(query_arguments(&bytes(), "q.args").is_err());
    assert!(query_arguments(&obj([("limit", required(int()))]), "q.args").is_ok());

    // Flag colliding with member or reserved name is rejected.
    assert!(
        Contract::remote(
            "bad.flag",
            1,
            vec![],
            IndexMap::from([("title".into(), Member::State(str()))]),
            IndexMap::from([("title".into(), flag_label.clone())]),
            Arc::new(server_kind),
        )
        .is_err()
    );
    assert!(
        Contract::remote(
            "bad.reserved",
            1,
            vec![],
            IndexMap::new(),
            IndexMap::from([("granted".into(), flag_label)]),
            Arc::new(server_kind),
        )
        .is_err()
    );

    // Grantability is immutable across evolution: removing and re-adding must match original grantability.
    let removed = contract.evolve(|e| {
        e.remove("secret", MemberKind::State)?;
        Ok(())
    })?;
    assert!(
        removed
            .evolve(|e| {
                e.put("secret", Member::State(str()), true)?;
                Ok(())
            })
            .is_err()
    );

    // Older-version accepts mapping and static refusal bind cleanly.
    let evolved = contract.evolve(|e| {
        e.put("title", Member::State(int()), false)?;
        e.remove_method("run")?;
        Ok(())
    })?;
    let table = IndexMap::from([(
        1,
        VersionMappings {
            state: IndexMap::from([(
                "title".into(),
                ValueMapping::Map(Arc::new(|v| {
                    Ok(pi_rs_schema::Value::String(format!("{v:?}")))
                })),
            )]),
            methods: IndexMap::from([("run".into(), MethodMapping::Refuse)]),
            ..Default::default()
        },
    )]);
    let accepted = check_accepts(&evolved, &table)?;
    assert_eq!(accepted.len(), 1);
    assert_eq!(accepted[0].fingerprint, contract.fingerprint());

    let provider = Provider::bind(evolved, table)?;
    let err = provider
        .check_args("run", pi_rs_schema::Value::Number(1.0), 1)
        .err()
        .ok_or_else(|| Error::Invalid("refused method succeeded".into()))?;
    assert!(matches!(err, Error::Chord(c) if c.code == "contract_mismatch"));
    Ok(())
}

#[tokio::test]
async fn host_lazy_builders_flag_regrant_denial_message_and_admit_rules() -> Result<()> {
    let flag_msg = MessageData::new("perm", "admin_badge", vec![]);
    let contract = Arc::new(
        Contract::remote(
            "panel",
            1,
            vec![],
            IndexMap::from([
                ("public_state".into(), Member::State(int())),
                ("secret_state".into(), grantable(Member::State(str()))),
                ("secret_event".into(), grantable(Member::Event(str()))),
                ("secret_call".into(), grantable(method(None, Some(str())))),
            ]),
            IndexMap::from([("admin".into(), flag_msg.clone())]),
            Arc::new(server_kind),
        )?
        .with_admission(obj([("role", required(str()))]))?,
    );

    // Admitted remote contract refuses jobs, and serving without admit is rejected.
    let no_admit_host = create_host(HostOptions {
        principal: Some(json!("server")),
        address: Some(j(r#"{"kind":"server","params":{}}"#)?),
        ..Default::default()
    })?;
    let c_clone = contract.clone();
    let report = no_admit_host
        .load(
            vec![PluginFacet::new(
                "missing-admit",
                define_facet(move |setup| {
                    setup.serve(
                        c_clone.clone(),
                        |_, _, _| Ok(Members::new()),
                        ServeOptions::default(),
                    )
                }),
            )],
            &Context::background(),
        )
        .await?;
    assert_eq!(report.failed.len(), 1);
    no_admit_host.close(&Context::background()).await?;

    let host = create_host(HostOptions {
        principal: Some(json!("user")),
        address: Some(j(r#"{"kind":"server","params":{}}"#)?),
        ..Default::default()
    })?;
    let factory_calls = Arc::new(AtomicUsize::new(0));
    let secret_builds = Arc::new(AtomicUsize::new(0));
    let event_builds = Arc::new(AtomicUsize::new(0));
    let decision = NativeSource::new(
        host.batch(),
        allow(
            JsonValue::from_serde(json!({"role": "basic"})),
            ["secret_event"],
        ),
        |a, b| a == b,
    );
    let admit_source = decision.clone();
    let ty = contract.clone();
    let fc = factory_calls.clone();
    let sb = secret_builds.clone();
    let eb = event_builds.clone();
    let job_refused = Arc::new(AtomicBool::new(false));
    let jr = job_refused.clone();

    let load_report = host
        .load(
            vec![PluginFacet::new(
                "panel",
                define_facet(move |setup| {
                    let sb = sb.clone();
                    let eb = eb.clone();
                    let fc = fc.clone();
                    let jr = jr.clone();
                    let admit_source = admit_source.clone();
                    setup.serve(
                        ty.clone(),
                        move |_, _, self_| {
                            fc.fetch_add(1, Ordering::SeqCst);
                            let job = pi_rs_chord::jobs::define_job(
                                "forbidden_job",
                                pi_rs_chord::jobs::JobOptions::new(1, nul(), nul()),
                            )?;
                            if self_
                                .job(
                                    job,
                                    pi_rs_chord::jobs::JobImplementation::new(|_, _| {
                                        Box::pin(async { Ok(JsonValue::Null) })
                                    }),
                                )
                                .is_err()
                            {
                                jr.store(true, Ordering::SeqCst);
                            }

                            let mut members = Members::new();
                            let pub_src = self_.writable(JsonValue::Number(7.0))?;
                            members.state("public_state", pub_src)?;
                            let sb_inner = sb.clone();
                            members.grantable_state("secret_state", move |s| {
                                sb_inner.fetch_add(1, Ordering::SeqCst);
                                s.writable(JsonValue::String("classified".into()))
                            })?;
                            let eb_inner = eb.clone();
                            members.grantable_event("secret_event", move |_s| {
                                eb_inner.fetch_add(1, Ordering::SeqCst);
                                Ok(EventChannel::default())
                            })?;
                            members.method("secret_call", |_, _| {
                                Box::pin(async { Ok(JsonValue::String("ok".into())) })
                            })?;
                            Ok(members)
                        },
                        ServeOptions {
                            admit: Some(Arc::new(move |_, _| Ok(admit_source.clone()))),
                            ..Default::default()
                        },
                    )
                }),
            )],
            &Context::background(),
        )
        .await?;
    assert!(load_report.failed.is_empty(), "{:?}", load_report.failed);

    let ctx = Context::background();
    let held = host.hold(contract.clone(), JsonValue::Object(IndexMap::new()), &ctx)?;
    tokio::time::timeout(Duration::from_secs(3), held.wait(&ctx))
        .await
        .map_err(|_| Error::Invalid("wait timed out".into()))??;

    assert!(job_refused.load(Ordering::SeqCst));
    assert_eq!(factory_calls.load(Ordering::SeqCst), 1);
    // Lazy builder: `secret_state` was NOT granted, so its builder never ran; `secret_event` WAS granted.
    assert_eq!(secret_builds.load(Ordering::SeqCst), 0);
    assert_eq!(event_builds.load(Ordering::SeqCst), 1);

    // Calling ungranted grantable method / reading ungranted state gives `forbidden`.
    let call_err = held
        .call("secret_call", JsonValue::Null, &ctx)
        .await
        .err()
        .ok_or_else(|| Error::Invalid("ungranted call succeeded".into()))?;
    assert!(matches!(call_err, Error::Chord(ref c) if c.code == "forbidden"));
    assert!(held.read("secret_state").is_err());

    // Identical decision does NOT trigger factory rebuild.
    decision.set(
        allow(
            JsonValue::from_serde(json!({"role": "basic"})),
            ["secret_event"],
        ),
        &ctx,
    )?;
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(factory_calls.load(Ordering::SeqCst), 1);

    // Flag-only regrant transitions `Loading` -> `Live` and exposes the newly granted flag.
    let states = Arc::new(Mutex::new(Vec::<RefState>::new()));
    let captured = states.clone();
    let _obs = held.state().observe(
        &ctx,
        move |call, _| {
            if let pi_rs_chord::watch::NativeWatchCall::Value { value } = call {
                captured
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(value);
            }
            Ok(())
        },
        |_| {},
    )?;
    decision.set(
        allow(
            JsonValue::from_serde(json!({"role": "basic"})),
            ["secret_event", "admin"],
        ),
        &ctx,
    )?;
    tokio::time::timeout(Duration::from_secs(3), held.wait(&ctx))
        .await
        .map_err(|_| Error::Invalid("flag regrant wait timed out".into()))??;
    assert!(held.granted()?.contains("admin"));
    let seen = states.lock().unwrap_or_else(|e| e.into_inner()).clone();
    assert!(seen.iter().any(|s| matches!(s, RefState::Loading)));
    assert!(matches!(seen.last(), Some(RefState::Live)));

    // Denial with MessageData surfaces `details.message`.
    let deny_msg = MessageData::new(
        "perm",
        "revoked",
        vec![MessageParam::String("panel".into())],
    );
    decision.set(
        deny("revoked access", Some(deny_msg.to_json_value()?)),
        &ctx,
    )?;
    let err = held
        .wait(&ctx)
        .await
        .err()
        .ok_or_else(|| Error::Invalid("denied object succeeded".into()))?;
    let Error::Chord(chord_err) = err else {
        return Err(Error::Invalid("expected ChordError on denial".into()));
    };
    assert_eq!(chord_err.code, "forbidden");
    assert_eq!(
        chord_err
            .details
            .as_ref()
            .and_then(|d| d.get("message"))
            .and_then(|m| m.get("key"))
            .and_then(|k| k.as_str()),
        Some("revoked")
    );

    held.release();
    host.close(&ctx).await?;
    Ok(())
}

#[tokio::test]
async fn link_protocol_v1_rejection_heartbeat_link_closed_and_ungranted_remote_call() -> Result<()>
{
    // 1. Protocol v1 Hello is rejected (protocol 2 required).
    struct Sink;
    impl ChannelHandler for Sink {
        fn opened(&self) {}
        fn message(&self, _m: Message) -> SyncFuture<()> {
            Box::pin(async { Ok(()) })
        }
        fn closed(&self, _reason: LinkCloseReason) {}
    }
    let (a, b) = memory_link_pair();
    let errs_a = Arc::new(Mutex::new(Vec::<String>::new()));
    let ea = errs_a.clone();
    let ch = Channel::start(
        a,
        Arc::new(Sink),
        ChannelOptions {
            codec: Codec::Binary,
            incarnation: [1; 16],
            calls: None,
            report: Arc::new(move |e| {
                ea.lock()
                    .unwrap_or_else(|x| x.into_inner())
                    .push(e.to_string())
            }),
        },
    )?;
    let v1_hello = pi_rs_chord::link::encode(&Message::new(Body::Hello {
        protocol: 1,
        incarnation: [2; 16],
        calls: None,
    }))?;
    b.send(v1_hello)?;
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(ch.closed());
    assert!(
        errs_a
            .lock()
            .unwrap_or_else(|x| x.into_inner())
            .iter()
            .any(|e| e.contains("protocol"))
    );

    // 2. Heartbeat timeout reports `link_closed` + ungranted remote call returns `forbidden`.
    let reported = Arc::new(Mutex::new(Vec::<HostError>::new()));
    let rep = reported.clone();
    let host = create_host(HostOptions {
        principal: Some(json!("server")),
        address: Some(j(r#"{"kind":"server","params":{}}"#)?),
        on_error: Arc::new(move |err| {
            rep.lock().unwrap_or_else(|e| e.into_inner()).push(err);
        }),
        ..Default::default()
    })?;
    let contract = Arc::new(Contract::remote(
        "net.panel",
        1,
        vec![],
        IndexMap::from([
            ("open".into(), Member::State(int())),
            ("restricted".into(), grantable(method(None, Some(str())))),
        ]),
        IndexMap::new(),
        Arc::new(server_kind),
    )?);
    let ty = contract.clone();
    let batch = host.batch();
    host.load(
        vec![PluginFacet::new(
            "net.panel",
            define_facet(move |setup| {
                let batch = batch.clone();
                setup.serve(
                    ty.clone(),
                    |_, _, self_| {
                        let mut m = Members::new();
                        m.state("open", self_.writable(JsonValue::Number(1.0))?)?;
                        m.method("restricted", |_, _| {
                            Box::pin(async { Ok(JsonValue::String("yes".into())) })
                        })?;
                        Ok(m)
                    },
                    ServeOptions {
                        admit: Some(Arc::new(move |_, _| {
                            Ok(NativeSource::new(
                                batch.clone(),
                                allow(JsonValue::Null, std::iter::empty::<&str>()),
                                |a, b| a == b,
                            ))
                        })),
                        ..Default::default()
                    },
                )
            }),
        )],
        &Context::background(),
    )
    .await?;

    let (client_link, server_link) = memory_link_pair();
    let server_peer = host.accept(server_link, RemoteOptions::new(json!("reader")))?;
    let client = RemotePeer::connect(
        client_link,
        RemoteOptions::new(json!("server")),
        Batch::new(|_| {}),
    )?;
    let ctx = Context::background();
    let remote = client.hold(contract, JsonValue::Object(IndexMap::new()), &ctx)?;
    tokio::time::timeout(Duration::from_secs(3), remote.wait(&ctx))
        .await
        .map_err(|_| Error::Invalid("remote wait timeout".into()))??;

    let call_err = remote
        .call("restricted", JsonValue::Null, &ctx)
        .await
        .err()
        .ok_or_else(|| Error::Invalid("ungranted remote call succeeded".into()))?;
    assert!(matches!(call_err, Error::Chord(ref c) if c.code == "forbidden"));

    // Trigger heartbeat expiration on server_peer and confirm `link_closed` is reported.
    tokio::time::sleep(Duration::from_millis(20)).await;
    server_peer.heartbeat(
        Duration::ZERO,
        Duration::from_millis(1),
        Duration::from_millis(5),
    )?;
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(
        reported
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|e| e.kind == "link_closed" && e.error.starts_with("heartbeat"))
    );

    remote.release();
    client.close();
    host.close(&ctx).await?;
    Ok(())
}

#[tokio::test]
async fn store_commit_index_shared_reads_shifted_paged_diff_and_set_outbox() -> Result<()> {
    let db = SqliteDatabase::open(":memory:", SqliteOptions::default()).await?;
    let store = StoreEngine::open_with_outbox(db, true).await?;

    // Runtime `set_outbox` toggle updates `outbox` & `outbox_floor`.
    store.commit(Vec::new()).await?;
    assert_eq!(store.meta().await?.last_seq, 1);
    store.set_outbox(false, &Context::background()).await?;
    let meta = store.meta().await?;
    assert!(!meta.outbox);
    assert_eq!(meta.outbox_floor, 0);
    store.set_outbox(true, &Context::background()).await?;
    let meta = store.meta().await?;
    assert!(meta.outbox);
    assert_eq!(meta.outbox_floor, 1);

    let table = TableDefinition::new(
        "items",
        1,
        IndexMap::from([
            ("id".into(), ColumnRecord::new(ColumnType::Str)),
            ("bucket".into(), ColumnRecord::new(ColumnType::Str)),
            ("rank".into(), ColumnRecord::new(ColumnType::Int)),
        ]),
        vec!["id".into()],
        IndexMap::from([("by_bucket".into(), vec!["bucket".into(), "rank".into()])]),
    )?;
    store.commit(table.declaration("app")?).await?;
    store
        .commit(vec![
            table.put("app", json!({"id":"a","bucket":"alpha","rank":1}))?,
            table.put("app", json!({"id":"b","bucket":"alpha","rank":2}))?,
            table.put("app", json!({"id":"c","bucket":"alpha","rank":3}))?,
            table.put("app", json!({"id":"d","bucket":"beta","rank":1}))?,
        ])
        .await?;

    // 1. Commit index skips bucketed live query when unrelated bucket is written.
    let q_alpha = Query::new("app", table.clone())?.filter(WhereNode::Eq((
        "bucket".into(),
        serde_json::Value::String("alpha".into()),
    )))?;
    let plan_alpha = ReadPlan::new(
        q_alpha,
        None,
        Projection::default(),
        false,
        Bindings::default(),
    )?;
    let live_alpha = store.live_query(LiveShape::Rows {
        range: ReadRange {
            after: None,
            through: None,
            limit: 10,
        },
        paged: true,
    })?;
    let decodes = Arc::new(AtomicUsize::new(0));
    let dc = decodes.clone();
    live_alpha
        .read_mapped(&store, plan_alpha, Context::background(), move |row, _| {
            dc.fetch_add(1, Ordering::SeqCst);
            Ok(JsonValue::String(
                row.get("id")
                    .and_then(|v| match v {
                        rusqlite::types::Value::Text(s) => Some(s.clone()),
                        _ => None,
                    })
                    .unwrap_or_default()
                    .into(),
            ))
        })
        .await?;
    assert_eq!(decodes.load(Ordering::SeqCst), 3);

    // Paged object preserves row Arc identity across window shifts & diffs via `Differ::shifted`.
    let before_rev = live_alpha.value()?;
    let before_rows = before_rev
        .at(&[pi_rs_chord::delta::Segment::Key(JsonString::from("rows"))])?
        .elements()
        .ok_or_else(|| Error::Invalid("expected rows array".into()))?
        .to_vec();

    // Writing to bucket="beta" is skipped by the commit index + skip test (0 new decodes!).
    store
        .commit(vec![
            table.put("app", json!({"id":"e","bucket":"beta","rank":2}))?,
        ])
        .await?;
    assert_eq!(decodes.load(Ordering::SeqCst), 3);

    // Delete "a" from bucket="alpha" and add "f" to bucket="alpha": unchanged rows ("b", "c") keep Arc identity!
    store
        .commit(vec![
            pi_rs_chord::store::StoreWrite::Delete {
                table: "app:items".into(),
                key: IndexMap::from([("id".into(), serde_json::Value::String("a".into()))]),
                count: None,
            },
            table.put("app", json!({"id":"f","bucket":"alpha","rank":4}))?,
        ])
        .await?;
    let after_rev = live_alpha.value()?;
    let after_rows = after_rev
        .at(&[pi_rs_chord::delta::Segment::Key(JsonString::from("rows"))])?
        .elements()
        .ok_or_else(|| Error::Invalid("expected rows array".into()))?
        .to_vec();
    assert!(before_rows[1].ptr_eq(&after_rows[0]));
    assert!(before_rows[2].ptr_eq(&after_rows[1]));
    let diff_ops = diff_shared(&before_rev, &after_rev);
    assert!(!diff_ops.is_empty());

    // 2. Empty `inArray` does not crash and correctly updates when matching condition cannot be bucketed.
    let q_empty = Query::new("app", table.clone())?
        .filter(WhereNode::InArray(("bucket".into(), Vec::new())))?;
    let plan_empty = ReadPlan::new(
        q_empty,
        None,
        Projection::default(),
        false,
        Bindings::default(),
    )?;
    let live_empty = store.live_query(LiveShape::Rows {
        range: ReadRange {
            after: None,
            through: None,
            limit: 5,
        },
        paged: false,
    })?;
    live_empty
        .read(&store, plan_empty, Context::background())
        .await?;
    assert_eq!(live_empty.value()?.to_json(), JsonValue::Array(Vec::new()));

    // 3. SharedReads deduplicates identical args (with key order normalization), rejects non-JSON args, and closes on last unsubscribe.
    let shared = SharedReads::new(store.clone());
    let shared_loads = Arc::new(AtomicUsize::new(0));
    let sl = shared_loads.clone();
    let shape = LiveShape::Rows {
        range: ReadRange {
            after: None,
            through: None,
            limit: 10,
        },
        paged: false,
    };
    let build = |plan: ReadPlan| {
        let sl = sl.clone();
        move || {
            sl.fetch_add(1, Ordering::SeqCst);
            let decode: pi_rs_chord::store::shared_read::DecodeRow = Arc::new(|row, _| {
                Ok(JsonValue::String(
                    row.get("id")
                        .and_then(|v| match v {
                            rusqlite::types::Value::Text(s) => Some(s.clone()),
                            _ => None,
                        })
                        .unwrap_or_default()
                        .into(),
                ))
            });
            Ok((plan, decode))
        }
    };
    let q_plan = ReadPlan::new(
        Query::new("app", table.clone())?,
        None,
        Projection::default(),
        false,
        Bindings::default(),
    )?;
    let r1 = shared.get_or_open(
        &j(r#"{"a":1,"b":2}"#)?,
        shape.clone(),
        build(q_plan.clone()),
    )?;
    let r2 = shared.get_or_open(&j(r#"{"b":2,"a":1}"#)?, shape.clone(), build(q_plan))?;
    assert!(Arc::ptr_eq(&r1, &r2));
    assert_eq!(shared_loads.load(Ordering::SeqCst), 1);
    assert_eq!(shared.active_count(), 1);

    let got = Arc::new(AtomicUsize::new(0));
    let g1 = got.clone();
    let mut sub1 = r1.subscribe(
        move |o, _| {
            if matches!(o, ReadOutcome::Value(_)) {
                g1.fetch_add(1, Ordering::SeqCst);
            }
        },
        &Context::background(),
    )?;
    let sub2 = r2.subscribe(|_, _| {}, &Context::background())?;
    sub1.settled().await;
    assert!(got.load(Ordering::SeqCst) >= 1);
    drop(sub1);
    assert!(!r1.is_closed());
    drop(sub2);
    assert!(r1.is_closed());
    assert_eq!(shared.active_count(), 0);

    // Non-JSON f64 is rejected when opening shared read.
    let nan_args = JsonValue::Object(IndexMap::from([(
        JsonString::from("bad"),
        JsonValue::Number(f64::NAN),
    )]));
    assert!(
        shared
            .get_or_open(&nan_args, LiveShape::Count, || {
                Err(Error::Invalid("should fail before build".into()))
            })
            .is_err()
    );

    store.database().close().await?;
    Ok(())
}

#[tokio::test]
async fn sync_refused_surface_empty_base_and_dedup_apply_cancel_lock_and_tui_live() -> Result<()> {
    // 1. Sync UploadResult::Refused across RefusalReason variants.
    struct RefusingRemote(RefusalReason);
    impl AsyncRemote for RefusingRemote {
        fn list(&self, _id: String) -> SyncFuture<RemoteListing> {
            Box::pin(async { Ok(RemoteListing::default()) })
        }
        fn put_batch(
            &self,
            _id: String,
            _batch: pi_rs_chord::sync::BatchInfo,
            _body: pi_rs_chord::sync::Body,
        ) -> SyncFuture<PutBatchResult> {
            let reason = self.0;
            Box::pin(async move { Ok(PutBatchResult::Refused { reason }) })
        }
        fn get_batch(
            &self,
            _id: String,
            _after: u64,
        ) -> SyncFuture<Option<pi_rs_chord::sync::Body>> {
            Box::pin(async { Ok(None) })
        }
        fn get_snapshot(
            &self,
            _id: String,
            _to: u64,
        ) -> SyncFuture<Option<pi_rs_chord::sync::Body>> {
            Box::pin(async { Ok(None) })
        }
    }
    let db = SqliteDatabase::open(":memory:", SqliteOptions::default()).await?;
    let store = StoreEngine::open_with_outbox(db, true).await?;
    store.commit(Vec::new()).await?;
    for reason in [
        RefusalReason::ContentMismatch,
        RefusalReason::NextIdRegression,
        RefusalReason::ProtocolTooOld,
    ] {
        let client = SyncClient::new(
            Arc::new(RefusingRemote(reason)),
            Arc::new(MemorySyncState::default()),
            "dev",
        );
        let res = client.upload("session-1", &store).await?;
        assert_eq!(res, UploadResult::Refused { reason });
    }
    store.database().close().await?;

    // 2. PageScripts::update skips empty `base` (f86677f79) and Surface::publish deduplicates unchanged inputs.
    let page_scripts = PageScripts::new("abc", Vec::new());
    let empty_base_set = ScriptSet {
        base: String::new(),
        combined: String::new(),
        plugins: vec![],
    };
    assert!(page_scripts.update(&empty_base_set).is_empty());
    let changed_base_set = ScriptSet {
        base: "xyz".into(),
        combined: String::new(),
        plugins: vec![ScriptEntry {
            name: "p".into(),
            digest: "d".into(),
            url: "/u.js".into(),
            css: None,
        }],
    };
    assert_eq!(
        page_scripts.update(&changed_base_set),
        vec![PageEffect::Outdated]
    );

    let surface = Surface::new("web", Vec::new())?;
    let artifact = pi_rs_chord::node::surfaces::SurfaceArtifact {
        name: "alpha".into(),
        bytes: b"wasm".to_vec(),
        css: None,
        assets: Default::default(),
    };
    surface.publish(
        vec![pi_rs_chord::node::surfaces::SurfaceInput::Built(
            artifact.clone(),
        )],
        &Context::background(),
    )?;
    let first_manifest = surface.manifest();
    surface.publish(
        vec![pi_rs_chord::node::surfaces::SurfaceInput::Built(artifact)],
        &Context::background(),
    )?;
    assert_eq!(surface.manifest(), first_manifest);

    // 3. LoadedFacets::apply cancels queued caller cleanly while waiting on lock.
    let host = create_host(HostOptions::default())?;
    let (loaded, _) =
        LoadedFacets::load(host.clone(), vec![], vec![], &Context::background()).await?;
    let loaded = Arc::new(loaded);
    let staged = loaded.stage_reload(vec![], &Context::background()).await?;
    let prepared_b = Arc::new(AtomicBool::new(false));
    let pb = prepared_b.clone();
    let (cancel_ctx, cancel) = Context::background().with_cancel();
    let l2 = loaded.clone();
    let t2 = tokio::spawn(async move {
        l2.apply(
            vec![SetEntry {
                name: "two".into(),
                digest: Some("d2".into()),
                prepare: Arc::new(move || {
                    pb.store(true, Ordering::SeqCst);
                    Ok(pi_rs_chord::surfaces::PreparedFacet {
                        facet: define_facet(|_| Ok(())),
                        digest: "d2".into(),
                    })
                }),
            }],
            &cancel_ctx,
        )
        .await
    });
    tokio::task::yield_now().await;
    cancel.cancel("caller aborted while queued");
    let t2_res = t2.await.map_err(|e| Error::Invalid(e.to_string()))?;
    assert!(t2_res.is_err());
    assert!(!prepared_b.load(Ordering::SeqCst));
    staged.abort();

    // 4. clear_stale_lock checks abort signal and returns false when free.
    let tmp = tempfile::tempdir()?;
    let lock_path = tmp.path().join("worker.lock");
    assert!(!clear_stale_lock(&lock_path, &Context::background())?);
    let (aborted_ctx, cancel_lock) = Context::background().with_cancel();
    cancel_lock.cancel("aborted");
    assert!(clear_stale_lock(&lock_path, &aborted_ctx).is_err());

    // 5. TuiScope::live and live_grant reflect Live and rebind-Loading transitions.
    let tui_host = create_host(HostOptions {
        principal: Some(json!("user")),
        address: Some(j(r#"{"kind":"server","params":{}}"#)?),
        ..Default::default()
    })?;
    let tui_contract = Arc::new(Contract::remote(
        "tui.item",
        1,
        vec![],
        IndexMap::from([("v".into(), grantable(Member::State(int())))]),
        IndexMap::new(),
        Arc::new(server_kind),
    )?);
    let tui_admit = pi_rs_chord::state::NativeSource::new(
        tui_host.batch(),
        allow(JsonValue::Null, ["v"]),
        |a, b| a == b,
    );
    let tc = tui_contract.clone();
    let ta = tui_admit.clone();
    tui_host
        .load(
            vec![PluginFacet::new(
                "tui.item",
                define_facet(move |setup| {
                    let ta = ta.clone();
                    setup.serve(
                        tc.clone(),
                        |_, _, _self_| {
                            let mut m = Members::new();
                            m.grantable_state("v", |s| s.writable(JsonValue::Number(1.0)))?;
                            Ok(m)
                        },
                        ServeOptions {
                            admit: Some(Arc::new(move |_, _| Ok(ta.clone()))),
                            ..Default::default()
                        },
                    )
                }),
            )],
            &Context::background(),
        )
        .await?;
    let redraws = Arc::new(AtomicUsize::new(0));
    let rd = redraws.clone();
    let scope = TuiScope::new(tui_host.clone(), move || {
        rd.fetch_add(1, Ordering::SeqCst);
    });
    let held_tui = scope.hold(tui_contract, JsonValue::Object(IndexMap::new()))?;
    let read_live = scope.live(held_tui.clone())?;
    let ctx = Context::background();
    tokio::time::timeout(Duration::from_secs(3), held_tui.wait(&ctx))
        .await
        .map_err(|_| Error::Invalid("tui wait timeout".into()))??;
    assert!(read_live().is_some());
    assert!(live_grant(Some(&held_tui)).is_some_and(|g| g.contains("v")));

    // After denial, live_grant returns None.
    tui_admit.set(deny("denied", None), &ctx)?;
    assert!(held_tui.wait(&ctx).await.is_err());
    assert!(read_live().is_none());
    assert!(live_grant(Some(&held_tui)).is_none());

    scope.dispose();
    tui_host.close(&ctx).await?;
    host.close(&ctx).await?;
    Ok(())
}
