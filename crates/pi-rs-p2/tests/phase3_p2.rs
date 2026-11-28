//! Phase 3 Workstream 3.3 behavior tests for `pi-rs-p2` and `pi-rs-p2-tui`.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use pi_rs_ai::{
    faux::{FauxModelDefinition, FauxOptions, faux_provider},
    registry::Models,
};
use pi_rs_chord::{
    context::Context,
    host::{Caller, HostError, HostOptions, Members, ServeOptions, create_host, define_facet},
    json::JsonValue,
    sync::{Body, RefusalReason},
};
use pi_rs_p2::{
    api::v1::{
        FacetKind, GrantMode, PluginRegistry, Principal,
        p2_contracts::lookup,
        server::{WORKER_INIT_CONTRIBUTORS_SERVICE, WorkerInitContributors, install_service},
    },
    hosts::{
        plugins::PluginSources,
        server::{
            P2Server, PROTOCOL_ERROR_LOG_MS, ProtocolErrorLog, ServerOptions, host_error_text,
            is_owner_notice, start_server,
        },
    },
    plugins::{
        backup::radius_remote::{
            PutBatchResult, RadiusSyncAccess, RadiusSyncRemote, is_terminal_sync_error,
        },
        projects::{COORDINATOR_INIT, COORDINATOR_TITLE},
        radius::relay::{
            RELAY_GUEST_HEADER, RELAY_ORIGIN_HEADER, RELAY_SECRET_HEADER, RELAY_SHELL_HEADER,
            RELAY_USER_HEADER, RelayAccess, RelayGuest, RelayUser, encode_relay_guest,
            encode_relay_user,
        },
        register_builtins,
        rollups::runner::{RollupFacts, input_of},
        shard_a::sharing::{
            InviteLink, ShareInviter,
            durations::{
                DEFAULT_INVITE_SECONDS, INVITE_DURATIONS, MAX_INVITE_SECONDS, parse_rfc3339_ms,
                valid_until,
            },
            get_or_install_share_inviters,
        },
    },
    runtime::harness_models::{CONFIGURATION_WAIT_MS, ModelConfigurationSource, PluginLoad},
};
use serde_json::{Value, json};
use tempfile::TempDir;

type TestResult<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn owner_caller(incarnation: &str) -> Caller {
    Caller {
        principal: Some(json!({"kind": "owner", "access": "local"})),
        incarnation: incarnation.into(),
    }
}

fn worker_caller(session: &str, generation: u64, incarnation: &str) -> Caller {
    Caller {
        principal: Some(json!({
            "kind": "worker",
            "session": session,
            "generation": generation,
        })),
        incarnation: incarnation.into(),
    }
}

fn guest_caller(id: &str, session: &str, mode: GrantMode, incarnation: &str) -> Caller {
    Caller {
        principal: Some(json!({
            "kind": "guest",
            "id": id,
            "name": "Guest",
            "home": session,
            "sessions": { session: mode },
            "revision": 1,
        })),
        incarnation: incarnation.into(),
    }
}

#[tokio::test]
async fn grantable_contracts_enforce_member_projection_and_admission() -> TestResult {
    let mut registry = PluginRegistry::new();
    register_builtins(&mut registry)?;
    let facets = registry.facets(FacetKind::Server, &["rollups".into(), "sessions".into()]);
    let dir = TempDir::new()?;
    let db = pi_rs_chord::sqlite::SqliteDatabase::open(
        dir.path().join("store.sqlite"),
        pi_rs_chord::sqlite::Options::default(),
    )
    .await?;
    let store = pi_rs_chord::store::StoreEngine::open(db).await?;
    let host = create_host(HostOptions {
        principal: Some(json!({"kind": "server"})),
        address: Some(JsonValue::from_serde(
            json!({"kind": "server", "key": "server", "params": {}}),
        )),
        principal_policy: Some(Principal::POLICY),
        store: Some(store.clone()),
        ..Default::default()
    })?;

    // Minimal server/hosts/projects/familiar/search/status fixtures so rollups & sessions load.
    let ctx = Context::background();
    let server_c = Arc::new(lookup("p2.server")?);
    let hosts_c = Arc::new(lookup("p2.hosts")?);
    let fam_c = Arc::new(lookup("p2.familiar-store")?);
    let search_c = Arc::new(lookup("p2.search-index")?);
    let status_c = Arc::new(lookup("p2.status-store")?);
    let projects_c = Arc::new(lookup("p2.project-service")?);
    let mut extra = vec![pi_rs_chord::host::PluginFacet::new(
        "fixtures",
        define_facet(move |f| {
            f.serve(
                server_c.clone(),
                |_, _, o| {
                    let mut m = Members::new();
                    m.state("info", o.writable(JsonValue::from_serde(json!({
                        "app": "p2", "dataDir": "/tmp", "fake": true, "allowedHosts": [], "port": 8788
                    })))?)?;
                    m.method("revokeOwners", |_, _| Box::pin(async { Ok(JsonValue::Null) }))?;
                    m.method("revokeGuests", |_, _| Box::pin(async { Ok(JsonValue::Null) }))?;
                    Ok(m)
                },
                ServeOptions::default(),
            )?;
            f.serve(
                hosts_c.clone(),
                |_, _, o| {
                    let mut m = Members::new();
                    m.state(
                        "workers",
                        o.writable(JsonValue::from_serde(json!({
                            "fam": { "running": true, "generation": 1 }
                        })))?,
                    )?;
                    m.method("stop", |_, _| Box::pin(async { Ok(JsonValue::Null) }))?;
                    Ok(m)
                },
                ServeOptions::default(),
            )?;
            f.serve(
                fam_c.clone(),
                |_, _, o| {
                    let mut m = Members::new();
                    m.state("session", o.writable(JsonValue::from_serde(json!("fam")))?)?;
                    m.method("open", |_, _| {
                        Box::pin(async { Ok(JsonValue::from_serde(json!({"id": "fam"}))) })
                    })?;
                    Ok(m)
                },
                ServeOptions::default(),
            )?;
            f.serve(
                search_c.clone(),
                |_, _, o| {
                    let mut m = Members::new();
                    m.state("answers", o.writable(JsonValue::from_serde(json!({})))?)?;
                    m.state("reads", o.writable(JsonValue::from_serde(json!({})))?)?;
                    m.state("rebuilds", o.writable(JsonValue::from_serde(json!([])))?)?;
                    for method in [
                        "cursor", "index", "reset", "markRead", "history", "messages", "mentions",
                        "rebuild",
                    ] {
                        m.method(method, |_, _| Box::pin(async { Ok(JsonValue::Null) }))?;
                    }
                    Ok(m)
                },
                ServeOptions::default(),
            )?;
            f.serve(
                status_c.clone(),
                |_, _, o| {
                    let mut m = Members::new();
                    m.state("statuses", o.writable(JsonValue::from_serde(json!({})))?)?;
                    m.method("report", |_, _| Box::pin(async { Ok(JsonValue::Null) }))?;
                    Ok(m)
                },
                ServeOptions::default(),
            )?;
            f.serve(
                projects_c.clone(),
                |_, _, o| {
                    let mut m = Members::new();
                    m.state("projects", o.writable(JsonValue::from_serde(json!([])))?)?;
                    m.state("archived", o.writable(JsonValue::from_serde(json!([])))?)?;
                    m.state("sessions", o.writable(JsonValue::from_serde(json!({})))?)?;
                    m.state(
                        "coordinators",
                        o.writable(JsonValue::from_serde(json!({})))?,
                    )?;
                    for method in [
                        "assign", "copy", "create", "rename", "locate", "move", "archive",
                        "restore", "remove", "open",
                    ] {
                        m.method(method, |_, _| Box::pin(async { Ok(JsonValue::Null) }))?;
                    }
                    Ok(m)
                },
                ServeOptions::default(),
            )
        }),
    )];
    extra.extend(facets);
    host.load(extra, &ctx).await?;

    // Owner on p2.sidebar-rollups receives `rollups` grantable, not `list`.
    let rollups_contract = Arc::new(lookup("p2.sidebar-rollups")?);
    let owner_rollups = host.hold_as(
        rollups_contract.clone(),
        JsonValue::from_serde(json!({})),
        owner_caller(host.incarnation()),
        &ctx,
    )?;
    owner_rollups.wait(&ctx).await?;
    assert!(owner_rollups.granted()?.contains("rollups"));
    assert!(!owner_rollups.granted()?.contains("list"));
    owner_rollups.release();

    // Familiar worker on p2.sidebar-rollups receives `list` grantable, not `rollups`.
    let fam_rollups = host.hold_as(
        rollups_contract.clone(),
        JsonValue::from_serde(json!({})),
        worker_caller("fam", 1, host.incarnation()),
        &ctx,
    )?;
    fam_rollups.wait(&ctx).await?;
    assert!(fam_rollups.granted()?.contains("list"));
    assert!(!fam_rollups.granted()?.contains("rollups"));
    let listed = fam_rollups.call("list", JsonValue::Null, &ctx).await?;
    assert!(listed.to_serde()?.is_array());
    fam_rollups.release();

    // Guest is forbidden on p2.sidebar-rollups.
    let guest_rollups = host.hold_as(
        rollups_contract,
        JsonValue::from_serde(json!({})),
        guest_caller("g1", "s1", GrantMode::Full, host.incarnation()),
        &ctx,
    )?;
    assert!(matches!(
        guest_rollups.wait(&ctx).await,
        Err(pi_rs_chord::Error::Chord(err)) if err.code == "forbidden"
    ));

    host.close(&ctx).await?;
    store.database().close().await?;
    Ok(())
}

#[test]
fn host_error_classification_and_protocol_error_dedup_window() {
    let hb = HostError {
        kind: "link_closed".into(),
        plugin: None,
        object: None,
        error: "heartbeat (parent)".into(),
    };
    assert_eq!(
        host_error_text(&hb),
        "a parent link closed: its peer stayed silent (heartbeat)"
    );
    assert!(!is_owner_notice(&hb));

    let resolve_failed = HostError {
        kind: "resolve_failed".into(),
        plugin: Some("p".into()),
        object: None,
        error: "gone".into(),
    };
    assert!(!is_owner_notice(&resolve_failed));

    let forbidden_err = HostError {
        kind: "factory_failed".into(),
        plugin: None,
        object: None,
        error: "[forbidden] nope".into(),
    };
    assert!(!is_owner_notice(&forbidden_err));

    let real_err = HostError {
        kind: "routine_failed".into(),
        plugin: Some("chat".into()),
        object: Some("server".into()),
        error: "disk full".into(),
    };
    assert!(is_owner_notice(&real_err));
    assert!(host_error_text(&real_err).contains("routine_failed"));

    let proto = HostError {
        kind: "protocol_error".into(),
        plugin: None,
        object: None,
        error: "peer protocol 1 != 2".into(),
    };
    assert!(!is_owner_notice(&proto));
    let log = ProtocolErrorLog::default();
    let t0 = Instant::now();
    assert!(log.log_at(&proto, t0));
    assert!(!log.log_at(&proto, t0 + Duration::from_secs(10)));
    assert!(log.log_at(
        &proto,
        t0 + Duration::from_millis(PROTOCOL_ERROR_LOG_MS + 1)
    ));
}

#[tokio::test]
async fn backup_streaming_body_upload_and_refused_reason() -> TestResult {
    use axum::{Router, extract::State, http::StatusCode, response::IntoResponse, routing::put};

    type MockSyncState = (Arc<Mutex<Vec<Vec<u8>>>>, Arc<Mutex<u16>>);
    let received = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let app_state = received.clone();
    let mode = Arc::new(Mutex::new(0u16));
    let mode_ref = mode.clone();

    let app = Router::new()
        .route(
            "/v1/servers/srv-1/sync/sessions/{id}/batches/{after}",
            put(
                |State((buf, mode)): State<MockSyncState>,
                 body: axum::body::Bytes| async move {
                    let current_mode = *mode.lock().unwrap_or_else(|e| e.into_inner());
                    if current_mode == 413 {
                        return (
                            StatusCode::PAYLOAD_TOO_LARGE,
                            axum::Json(json!({ "error": "batch too big" })),
                        )
                            .into_response();
                    }
                    if current_mode == 409 {
                        return (
                            StatusCode::CONFLICT,
                            axum::Json(json!({ "error": { "code": "protocol_too_old", "message": "upgrade" } })),
                        )
                            .into_response();
                    }
                    buf.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(body.to_vec());
                    (StatusCode::CREATED, axum::Json(json!({}))).into_response()
                },
            ),
        )
        .with_state((app_state, mode_ref));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let gateway = format!("http://{addr}");
    let remote = RadiusSyncRemote::new(Arc::new(move || {
        let gateway = gateway.clone();
        Box::pin(async move {
            Ok(RadiusSyncAccess {
                gateway,
                server_id: "srv-1".into(),
                token: "tok".into(),
            })
        })
    }));
    let ctx = Context::background();
    let payload = b"streamed-backup-chunk-data".to_vec();
    let body = Body::from_reader(std::io::Cursor::new(payload.clone()));
    let ok_res = remote.put_batch_body("s1", 0, 5, body, false, &ctx).await?;
    assert_eq!(ok_res, PutBatchResult::Created);
    assert_eq!(
        received
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_slice(),
        &[payload]
    );

    *mode.lock().unwrap_or_else(|e| e.into_inner()) = 413;
    let body2 = Body::from_reader(std::io::Cursor::new(b"too-large".to_vec()));
    let err_413 = remote
        .put_batch_body("s1", 5, 6, body2, false, &ctx)
        .await
        .err()
        .ok_or("expected 413 error")?;
    assert_eq!(err_413.status, 413);
    assert!(is_terminal_sync_error(&err_413));

    *mode.lock().unwrap_or_else(|e| e.into_inner()) = 409;
    let body3 = Body::from_reader(std::io::Cursor::new(b"old-proto".to_vec()));
    let err_409 = remote
        .put_batch_body("s1", 6, 7, body3, false, &ctx)
        .await
        .err()
        .ok_or("expected 409 error")?;
    assert_eq!(err_409.status, 409);
    assert!(is_terminal_sync_error(&err_409));

    let refused = PutBatchResult::Refused {
        reason: RefusalReason::ContentMismatch,
    };
    let refused_json = serde_json::to_value(&refused)?;
    assert_eq!(refused_json["type"], "refused");
    let backup_remote = lookup("p2.backup-remote")?;
    let validator = pi_rs_chord::data::Validator::compile(
        &backup_remote.current().members.methods["finish"]
            .result
            .schema
            .to_serde()?,
    )?;
    validator.check(
        &json!({ "type": "refused", "reason": "content_mismatch" }),
        "result",
    )?;
    server.abort();
    Ok(())
}

#[tokio::test]
async fn project_coordinators_lifecycle_conversations_and_rollups() -> TestResult {
    let dir = TempDir::new()?;
    let mut registry = PluginRegistry::new();
    register_builtins(&mut registry)?;

    let sessions_state: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(vec![json!({
        "id": "other-1",
        "title": "Other session",
        "cwd": "/tmp/other",
        "env": null,
        "createdAt": 100,
        "updatedAt": 100,
        "archivedAt": null,
        "pinned": false,
        "main": 1,
        "branches": [],
        "model": { "provider": "faux", "modelId": "faux-1" },
        "thinkingLevel": "off"
    })]));
    let statuses_state = Arc::new(Mutex::new(json!({})));
    let s_ref = sessions_state.clone();
    let st_ref = statuses_state.clone();
    let dir_path = dir.path().display().to_string();

    let server_c = Arc::new(lookup("p2.server")?);
    let catalog_c = Arc::new(lookup("p2.catalog")?);
    let ops_c = Arc::new(lookup("p2.session-operations")?);
    let status_c = Arc::new(lookup("p2.status-store")?);
    let models_c = Arc::new(lookup("p2.model-config")?);
    let hosts_c = Arc::new(lookup("p2.hosts")?);
    let peer_c = Arc::new(lookup("p2.peer-conversation")?);

    // Override with fixture mocks for catalog/ops/server/hosts/peer while using real projects + conversations!
    let host = create_host(HostOptions {
        principal: Some(json!({"kind": "server"})),
        address: Some(JsonValue::from_serde(
            json!({"kind": "server", "key": "server", "params": {}}),
        )),
        principal_policy: Some(Principal::POLICY),
        ..Default::default()
    })?;
    let contributors = Arc::new(WorkerInitContributors::default());
    install_service(&host, WORKER_INIT_CONTRIBUTORS_SERVICE, &contributors)?;

    let ctx = Context::background();
    let sent_to: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let sent_ref = sent_to.clone();
    let fixtures = pi_rs_chord::host::PluginFacet::new(
        "coord-fixtures",
        define_facet(move |f| {
            let s_ref = s_ref.clone();
            let st_ref = st_ref.clone();
            let dir_path = dir_path.clone();
            let sent_ref = sent_ref.clone();
            f.serve(
                server_c.clone(),
                move |_, _, o| {
                    let mut m = Members::new();
                    m.state("info", o.writable(JsonValue::from_serde(json!({
                        "app": "p2", "dataDir": dir_path, "fake": true, "allowedHosts": [], "port": 8788
                    })))?)?;
                    m.method("revokeOwners", |_, _| Box::pin(async { Ok(JsonValue::Null) }))?;
                    m.method("revokeGuests", |_, _| Box::pin(async { Ok(JsonValue::Null) }))?;
                    Ok(m)
                },
                ServeOptions::default(),
            )?;
            let cat_src_holder: Arc<Mutex<Option<pi_rs_chord::state::Source>>> =
                Arc::new(Mutex::default());
            let cat_for_ops = cat_src_holder.clone();
            let rows_for_cat = s_ref.clone();
            let cat_src_for_get = s_ref.clone();
            f.serve(
                catalog_c.clone(),
                move |_, _, o| {
                    let rows = rows_for_cat
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let src = o.writable(JsonValue::from_serde(Value::Array(rows)))?;
                    *cat_for_ops.lock().unwrap_or_else(|e| e.into_inner()) = Some(src.clone());
                    let mut m = Members::new();
                    m.state("sessions", src)?;
                    let get_rows = cat_src_for_get.clone();
                    m.method("get", move |args, _| {
                        let get_rows = get_rows.clone();
                        Box::pin(async move {
                            let id = args.to_serde()?["id"].clone();
                            let found = get_rows
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .iter()
                                .find(|r| r["id"] == id)
                                .cloned()
                                .ok_or_else(|| {
                                    pi_rs_chord::Error::Invalid("missing session".into())
                                })?;
                            Ok(JsonValue::from_serde(found))
                        })
                    })?;
                    for method in ["create", "activity", "update"] {
                        m.method(method, |_, _| Box::pin(async { Ok(JsonValue::Null) }))?;
                    }
                    Ok(m)
                },
                ServeOptions::default(),
            )?;
            let rows_for_ops = s_ref.clone();
            let ops_src = cat_src_holder;
            f.serve(
                ops_c.clone(),
                move |_, _, o| {
                    let mut m = Members::new();
                    m.state("operations", o.writable(JsonValue::from_serde(json!([])))?)?;
                    let rows_create = rows_for_ops.clone();
                    let src_create = ops_src.clone();
                    m.method("create", move |args, ctx| {
                        let rows_create = rows_create.clone();
                        let src_create = src_create.clone();
                        Box::pin(async move {
                            let v = args.to_serde()?;
                            let id = v["id"].as_str().unwrap_or("gen").to_owned();
                            let row = json!({
                                "id": id,
                                "title": v["title"].as_str().unwrap_or("New session"),
                                "cwd": v["cwd"].as_str().unwrap_or("/"),
                                "env": v["env"],
                                "createdAt": 101,
                                "updatedAt": 101,
                                "archivedAt": Value::Null,
                                "pinned": false,
                                "main": 1,
                                "branches": [],
                                "model": { "provider": "faux", "modelId": "faux-1" },
                                "thinkingLevel": "off"
                            });
                            let snapshot = {
                                let mut guard =
                                    rows_create.lock().unwrap_or_else(|e| e.into_inner());
                                guard.push(row.clone());
                                guard.clone()
                            };
                            if let Some(src) = src_create
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .as_ref()
                            {
                                let _ = src.set(
                                    JsonValue::from_serde(Value::Array(snapshot)),
                                    &ctx.context,
                                );
                            }
                            Ok(JsonValue::from_serde(row))
                        })
                    })?;
                    for op in ["archive", "restore"] {
                        let rows_op = rows_for_ops.clone();
                        let src_op = ops_src.clone();
                        let is_archive = op == "archive";
                        m.method(op, move |args, ctx| {
                            let rows_op = rows_op.clone();
                            let src_op = src_op.clone();
                            Box::pin(async move {
                                let id = args.to_serde()?["id"]
                                    .as_str()
                                    .unwrap_or_default()
                                    .to_owned();
                                let snapshot = {
                                    let mut guard =
                                        rows_op.lock().unwrap_or_else(|e| e.into_inner());
                                    for r in guard.iter_mut() {
                                        if r["id"] == id {
                                            r["archivedAt"] =
                                                if is_archive { json!(999) } else { Value::Null };
                                        }
                                    }
                                    guard.clone()
                                };
                                if let Some(src) =
                                    src_op.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
                                {
                                    let _ = src.set(
                                        JsonValue::from_serde(Value::Array(snapshot)),
                                        &ctx.context,
                                    );
                                }
                                Ok(JsonValue::Null)
                            })
                        })?;
                    }
                    for other in ["move", "relocate", "clone", "fork", "dismiss"] {
                        m.method(other, |_, _| Box::pin(async { Ok(JsonValue::Null) }))?;
                    }
                    Ok(m)
                },
                ServeOptions::default(),
            )?;
            f.serve(
                status_c.clone(),
                move |_, _, o| {
                    let st = st_ref.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    let mut m = Members::new();
                    m.state("statuses", o.writable(JsonValue::from_serde(st))?)?;
                    m.method("report", |_, _| Box::pin(async { Ok(JsonValue::Null) }))?;
                    Ok(m)
                },
                ServeOptions::default(),
            )?;
            f.serve(
                models_c.clone(),
                |_, _, o| {
                    let mut m = Members::new();
                    m.state(
                        "summary",
                        o.writable(JsonValue::from_serde(
                            json!({"models": [], "providers": []}),
                        ))?,
                    )?;
                    m.state("catalogs", o.writable(JsonValue::from_serde(json!([])))?)?;
                    m.method("refresh", |_, _| Box::pin(async { Ok(JsonValue::Null) }))?;
                    Ok(m)
                },
                ServeOptions::default(),
            )?;
            f.serve(
                hosts_c.clone(),
                |_, _, o| {
                    let mut m = Members::new();
                    m.state(
                        "workers",
                        o.writable(JsonValue::from_serde(json!({
                            "live-coord": { "running": true, "generation": 7 }
                        })))?,
                    )?;
                    m.method("stop", |_, _| Box::pin(async { Ok(JsonValue::Null) }))?;
                    Ok(m)
                },
                ServeOptions::default(),
            )?;
            f.serve(
                peer_c.clone(),
                move |p, _, _| {
                    let target_id = p.to_serde()?["session"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned();
                    let mut m = Members::new();
                    let sent_send = sent_ref.clone();
                    let target_send = target_id.clone();
                    m.method("send", move |args, _| {
                        let sent_send = sent_send.clone();
                        let target_send = target_send.clone();
                        Box::pin(async move {
                            let msg = args.to_serde()?["message"]
                                .as_str()
                                .unwrap_or_default()
                                .to_owned();
                            sent_send
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .push((target_send, msg));
                            Ok(JsonValue::from_serde(json!({"submissionId": 1})))
                        })
                    })?;
                    m.method("answer", |_, _| {
                        Box::pin(async {
                            Ok(JsonValue::from_serde(
                                json!({"busy": false, "truncated": false, "limited": false}),
                            ))
                        })
                    })?;
                    m.method("stop", |_, _| {
                        Box::pin(async { Ok(JsonValue::from_serde(json!({"stopped": false}))) })
                    })?;
                    Ok(m)
                },
                ServeOptions::default(),
            )
        }),
    );

    let mut facets = vec![fixtures];
    facets.extend(registry.facets(
        FacetKind::Server,
        &["projects".into(), "conversations".into()],
    ));
    host.load(facets, &ctx).await?;

    let projects_held = host.hold_as(
        Arc::new(lookup("p2.projects")?),
        JsonValue::from_serde(json!({})),
        owner_caller(host.incarnation()),
        &ctx,
    )?;
    projects_held.wait(&ctx).await?;
    projects_held
        .call(
            "create",
            JsonValue::from_serde(
                json!({"name": "Alpha", "place": {"env": null, "path": "/tmp/alpha"}}),
            ),
            &ctx,
        )
        .await?;

    let coords_held = host.hold_as(
        Arc::new(lookup("p2.project-coordinators")?),
        JsonValue::from_serde(json!({})),
        owner_caller(host.incarnation()),
        &ctx,
    )?;
    coords_held.wait(&ctx).await?;
    let opened1 = coords_held
        .call(
            "open",
            JsonValue::from_serde(json!({"name": "Alpha"})),
            &ctx,
        )
        .await?
        .to_serde()?;
    let opened2 = coords_held
        .call(
            "open",
            JsonValue::from_serde(json!({"name": "Alpha"})),
            &ctx,
        )
        .await?
        .to_serde()?;
    assert_eq!(opened1["id"], opened2["id"]);
    let coord_id = opened1["id"].as_str().ok_or("missing coord id")?.to_owned();

    // Created catalog row has COORDINATOR_TITLE and WorkerInitValues marks it as coordinator.
    {
        let rows = sessions_state.lock().unwrap_or_else(|e| e.into_inner());
        let coord_row = rows
            .iter()
            .find(|r| r["id"] == coord_id)
            .ok_or("missing coord row")?;
        assert_eq!(coord_row["title"], COORDINATOR_TITLE);
        assert_eq!(coord_row["cwd"], "/tmp/alpha");
    }
    let init_vals = contributors.collect(&coord_id, &ctx).await?;
    assert_eq!(init_vals.get(COORDINATOR_INIT), Some(&Value::Bool(true)));
    let non_coord_vals = contributors.collect("other-1", &ctx).await?;
    assert_eq!(
        non_coord_vals.get(COORDINATOR_INIT),
        Some(&Value::Bool(false))
    );

    // Coordinator cannot be reassigned or removed from its project.
    let assign_err = projects_held
        .call(
            "assign",
            JsonValue::from_serde(json!({"session": coord_id, "project": Value::Null})),
            &ctx,
        )
        .await;
    assert!(assign_err.is_err());

    // Conversations `create` from coordinator without `project`/`cwd` uses project's default place and assigns child!
    let broker = host
        .get(
            Arc::new(lookup("p2.conversation-broker")?),
            JsonValue::from_serde(json!({})),
            &ctx,
        )
        .await?;
    let created = broker
        .call(
            "query",
            JsonValue::from_serde(json!({
                "source": coord_id,
                "requestId": "req-1",
                "query": { "action": "create", "message": "build it", "title": "Child" }
            })),
            &ctx,
        )
        .await?
        .to_serde()?;
    let child_id = created["to"].as_str().ok_or("missing child id")?.to_owned();
    assert_eq!(created["cwd"], "/tmp/alpha");
    let memberships = projects_held
        .member("sessions")?
        .value()?
        .to_json()
        .to_serde()?;
    assert_eq!(memberships[&child_id], "Alpha");

    // Coordinator `list` returns own project's sessions before others.
    let listed = broker
        .call(
            "query",
            JsonValue::from_serde(json!({
                "source": coord_id,
                "requestId": "req-list",
                "query": { "action": "list" }
            })),
            &ctx,
        )
        .await?
        .to_serde()?;
    let peers = listed["peers"].as_array().ok_or("missing peers")?;
    assert_eq!(peers[0]["project"], "Alpha");
    assert_eq!(
        peers.last().ok_or("empty")?.get("id"),
        Some(&json!("other-1"))
    );

    // Rollups exclude project coordinators.
    let mut coords_map = BTreeMap::new();
    coords_map.insert("Alpha".into(), coord_id.clone());
    let rollup_in = input_of(
        &RollupFacts {
            sessions: sessions_state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            statuses: json!({}),
            answers: json!({}),
            reads: json!({}),
            projects: vec![],
            memberships: json!({}),
            familiar: None,
            coordinators: coords_map,
        },
        1000,
    );
    assert!(!rollup_in.sessions.iter().any(|s| s.id == coord_id));
    assert!(rollup_in.sessions.iter().any(|s| s.id == child_id));

    // Rename carries coordinator over.
    projects_held
        .call(
            "rename",
            JsonValue::from_serde(json!({"name": "Alpha", "to": "Beta"})),
            &ctx,
        )
        .await?;
    let coords_state = coords_held
        .member("sessions")?
        .value()?
        .to_json()
        .to_serde()?;
    assert_eq!(coords_state["Beta"], coord_id);
    assert!(coords_state.get("Alpha").is_none());

    // Archive project -> restore coordinator alone -> ac77ee3f6 archived-project error on default create!
    projects_held
        .call(
            "archive",
            JsonValue::from_serde(json!({"name": "Beta"})),
            &ctx,
        )
        .await?;
    broker
        .call(
            "query",
            JsonValue::from_serde(json!({
                "source": "other-1",
                "requestId": "req-restore",
                "query": { "action": "restore", "to": coord_id }
            })),
            &ctx,
        )
        .await?;
    let archived_coord_create = broker
        .call(
            "query",
            JsonValue::from_serde(json!({
                "source": coord_id,
                "requestId": "req-archived-create",
                "query": { "action": "create", "message": "should fail" }
            })),
            &ctx,
        )
        .await;
    assert!(
        matches!(&archived_coord_create, Err(err) if err.to_string().contains("is archived; create needs either a project or a cwd"))
    );

    // Restoring project restores coordinator, removing project archives coordinator and clears mapping.
    projects_held
        .call(
            "restore",
            JsonValue::from_serde(json!({"name": "Beta"})),
            &ctx,
        )
        .await?;
    projects_held
        .call(
            "remove",
            JsonValue::from_serde(json!({"name": "Beta"})),
            &ctx,
        )
        .await?;
    let coords_after_remove = coords_held
        .member("sessions")?
        .value()?
        .to_json()
        .to_serde()?;
    assert!(
        coords_after_remove
            .as_object()
            .is_some_and(|m| m.is_empty())
    );
    {
        let rows = sessions_state.lock().unwrap_or_else(|e| e.into_inner());
        let coord_row = rows
            .iter()
            .find(|r| r["id"] == coord_id)
            .ok_or("missing coord row")?;
        assert!(!coord_row["archivedAt"].is_null());
    }

    // `p2.coordinated-project` returns null for stale worker generation.
    let stale = host.hold_as(
        Arc::new(lookup("p2.coordinated-project")?),
        JsonValue::from_serde(json!({})),
        worker_caller("live-coord", 6, host.incarnation()),
        &ctx,
    )?;
    stale.wait(&ctx).await?;
    assert_eq!(
        stale.member("project")?.value()?.to_json().to_serde()?,
        Value::Null
    );
    stale.release();

    coords_held.release();
    projects_held.release();
    broker.release();
    host.close(&ctx).await?;
    Ok(())
}

#[tokio::test]
async fn radius_share_invites_and_http_admission_flow() -> TestResult {
    // 1. Verify RelayAccess header checks and duration helpers.
    assert_eq!(MAX_INVITE_SECONDS, 7 * 24 * 60 * 60);
    assert_eq!(DEFAULT_INVITE_SECONDS, 3600);
    assert_eq!(INVITE_DURATIONS.len(), 4);
    assert!(parse_rfc3339_ms("2026-11-28T12:00:00Z").is_some());
    assert!(!valid_until(1_764_331_200_000).is_empty());

    let access = RelayAccess::new();
    let guest = RelayGuest {
        admission: "adm-1".into(),
        invite: "inv-1".into(),
    };
    let mut headers = http::HeaderMap::new();
    headers.insert(RELAY_SECRET_HEADER, access.secret().parse()?);
    headers.insert(RELAY_ORIGIN_HEADER, "https://brain.rdtun.com".parse()?);
    headers.insert(RELAY_SHELL_HEADER, "https://radius.example".parse()?);
    headers.insert(RELAY_GUEST_HEADER, encode_relay_guest(&guest).parse()?);
    let verified = access
        .verify("127.0.0.1", &headers)
        .ok_or("expected guest relay")?;
    assert_eq!(verified.guest.as_ref(), Some(&guest));
    assert!(verified.user.is_none());

    // Dual user+guest header is refused; missing shell is refused for guest.
    headers.insert(
        RELAY_USER_HEADER,
        encode_relay_user(&RelayUser {
            id: "u1".into(),
            email: "alice@example.com".into(),
        })
        .parse()?,
    );
    assert!(access.verify("127.0.0.1", &headers).is_none());
    headers.remove(RELAY_USER_HEADER);
    headers.remove(RELAY_SHELL_HEADER);
    assert!(access.verify("127.0.0.1", &headers).is_none());

    // 2. Full server sharing + p2.share-invite + withdrawn invite reset + /join/radius HTTP admission.
    let dir = TempDir::new()?;
    let mut registry = PluginRegistry::new();
    pi_rs_p2::plugins::shard_a::sharing::register(&mut registry)?;
    let catalog_c = Arc::new(lookup("p2.catalog")?);
    registry.register(
        "catalog-fixture",
        FacetKind::Server,
        define_facet(move |f| {
            f.serve(
                catalog_c.clone(),
                |_, _, o| {
                    let row = json!({
                        "id": "s1", "cwd": "/", "title": "Shared Session", "createdAt": 1, "updatedAt": 1,
                        "archivedAt": Value::Null, "pinned": false,
                        "model": { "provider": "fake", "modelId": "faux-1" }, "thinkingLevel": "off",
                        "env": null, "main": 1, "branches": [],
                    });
                    let mut m = Members::new();
                    m.state("sessions", o.writable(JsonValue::from_serde(json!([row])))?)?;
                    m.method("get", move |_, _| {
                        let r = row.clone();
                        Box::pin(async move { Ok(JsonValue::from_serde(r)) })
                    })?;
                    for name in ["create", "activity", "update"] {
                        m.method(name, |_, _| Box::pin(async { Ok(JsonValue::Null) }))?;
                    }
                    Ok(m)
                },
                ServeOptions::default(),
            )
        }),
    )?;

    let mut opts = ServerOptions::new(dir.path().to_path_buf());
    opts.port = 0;
    opts.fake = true;
    opts.registry = registry;
    let server: P2Server = start_server(opts).await?;
    let ctx = Context::background();

    let withdrawn = Arc::new(Mutex::new(Vec::<String>::new()));
    let withdrawn_ref = withdrawn.clone();
    let inviters = get_or_install_share_inviters(&server.host)?;
    inviters.insert(
        "test-radius",
        ShareInviter {
            invite: Arc::new(|link, path, valid_for| {
                Box::pin(async move {
                    Ok(InviteLink {
                        url: format!("https://brain.rdtun.com/__join#{link}:{path}:{valid_for}"),
                        expires_at: Some(9_999_999),
                    })
                })
            }),
            withdraw: Arc::new(move |link| {
                withdrawn_ref
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(link);
                Box::pin(async { Ok(()) })
            }),
        },
    );

    let invite_contract = Arc::new(lookup("p2.share-invite")?);
    let invite_held = server.host.hold_as(
        invite_contract,
        JsonValue::from_serde(json!({"session": "s1"})),
        owner_caller(server.host.incarnation()),
        &ctx,
    )?;
    invite_held.wait(&ctx).await?;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        if invite_held
            .member("invites")?
            .value()?
            .to_json()
            .to_serde()?
            == json!(true)
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for p2.share-invite::invites to reflect registered inviter"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let invited = invite_held
        .call(
            "invite",
            JsonValue::from_serde(json!({"mode": "view", "validFor": 900})),
            &ctx,
        )
        .await?
        .to_serde()?;
    assert_eq!(invited["expiresAt"], 9_999_999);
    let invite_url = invited["url"].as_str().ok_or("missing invite url")?;
    let link_id = invite_url
        .split('#')
        .nth(1)
        .and_then(|rest| rest.split(':').next())
        .ok_or("missing link id")?
        .to_owned();

    // Shares contract exposes invited + joinAdmission + authenticateAdmission.
    let shares_held = server
        .host
        .get(
            Arc::new(lookup("p2.shares")?),
            JsonValue::from_serde(json!({})),
            &ctx,
        )
        .await?;
    shares_held.wait(&ctx).await?;
    let active_invite = shares_held
        .call(
            "invited",
            JsonValue::from_serde(json!({"id": link_id})),
            &ctx,
        )
        .await?
        .to_serde()?;
    assert_eq!(active_invite["session"], "s1");

    let joined = shares_held
        .call(
            "joinAdmission",
            JsonValue::from_serde(
                json!({"link": link_id, "admission": "adm-xyz", "name": "Alice"}),
            ),
            &ctx,
        )
        .await?
        .to_serde()?;
    assert_eq!(joined["session"], "s1");

    let auth = shares_held
        .call(
            "authenticateAdmission",
            JsonValue::from_serde(json!({"admission": "adm-xyz"})),
            &ctx,
        )
        .await?
        .to_serde()?;
    assert_eq!(auth["id"], "adm-xyz");
    assert_eq!(auth["name"], "Alice");

    // Cookie-authenticated join & verify admission collides with another guest kind -> refused.
    let cookie_join = shares_held
        .call(
            "join",
            JsonValue::from_serde(json!({"token": active_invite["token"], "name": "Bob"})),
            &ctx,
        )
        .await?
        .to_serde()?;
    assert!(cookie_join["cookie"].is_string());
    let cookie_id = cookie_join["cookie"]
        .as_str()
        .and_then(|c| c.split('.').next())
        .ok_or("missing cookie id")?
        .to_owned();
    let collision = shares_held
        .call(
            "joinAdmission",
            JsonValue::from_serde(
                json!({"link": link_id, "admission": cookie_id, "name": "Spoof"}),
            ),
            &ctx,
        )
        .await;
    assert!(collision.is_err());

    // Resetting the link withdraws the previous link's invites on registered inviters.
    let sharing_held = server.host.hold_as(
        Arc::new(lookup("p2.sharing")?),
        JsonValue::from_serde(json!({"session": "s1"})),
        owner_caller(server.host.incarnation()),
        &ctx,
    )?;
    sharing_held.wait(&ctx).await?;
    sharing_held
        .call(
            "link",
            JsonValue::from_serde(json!({"mode": "view", "reset": true})),
            &ctx,
        )
        .await?;
    assert_eq!(
        withdrawn
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_slice(),
        &[link_id]
    );

    sharing_held.release();
    shares_held.release();
    invite_held.release();
    server.close().await?;
    Ok(())
}

#[tokio::test]
async fn reload_named_discovers_moved_folder_and_reports_unknown_refusal() -> TestResult {
    let tmp = TempDir::new()?;
    let registry = PluginRegistry::new();
    let mut sources = PluginSources::new(&registry, None, tmp.path(), FacetKind::Server)?;
    let host = create_host(HostOptions {
        principal: Some(json!({"kind": "server"})),
        address: Some(JsonValue::from_serde(
            json!({"kind": "server", "key": "server", "params": {}}),
        )),
        ..Default::default()
    })?;
    let ctx = Context::background();
    let (runtime, _) = sources.load(host.clone(), Vec::new(), &ctx).await?;

    // Place a minimal valid-manifest user plugin under folder "counter-ported" whose package name is "counter".
    let moved = tmp.path().join("counter-ported");
    std::fs::create_dir_all(&moved)?;
    std::fs::write(
        moved.join("package.json"),
        json!({ "name": "counter" }).to_string(),
    )?;
    std::fs::write(moved.join("server.wasm"), b"")?;

    // Discovery judges by manifest name ("counter"), not folder name ("counter-ported").
    let update = sources
        .reload_named(
            &runtime,
            &["counter".into(), "nonexistent-plugin".into()],
            &ctx,
        )
        .await?;
    assert!(
        !update.refused.iter().any(|r| r.plugin == "counter"),
        "counter in renamed folder must not be refused as unknown: {:?}",
        update.refused
    );
    assert!(
        update
            .refused
            .iter()
            .any(|r| r.plugin == "nonexistent-plugin" && r.error == "No such plugin"),
        "missing plugin must report No such plugin: {:?}",
        update.refused
    );
    let _ = runtime;
    host.close(&ctx).await?;
    Ok(())
}

#[tokio::test]
async fn harness_models_wait_on_withdrawal_recover_timeout_and_cancel() -> TestResult {
    assert_eq!(CONFIGURATION_WAIT_MS, 120_000);
    let load = Arc::new(PluginLoad::default());
    assert!(load.describe().contains("loading"));
    load.mark_loaded(vec!["models".into()]);
    assert!(load.describe().contains("models plugin failed"));

    let models = Models::default();
    models.set_provider(
        faux_provider(FauxOptions {
            api: Some("test".into()),
            provider: Some("faux".into()),
            models: vec![FauxModelDefinition {
                id: "faux-1".into(),
                ..Default::default()
            }],
            ..Default::default()
        })
        .provider,
    );
    let source = Arc::new(ModelConfigurationSource::new(Some(models.clone()), load));
    assert!(source.current().is_some());

    // Withdraw -> current() returns None, lookup() returns last seen Models, wait_ready blocks until installed.
    source.withdraw();
    assert!(source.current().is_none());
    assert!(source.lookup().is_ok());

    let src_wait = source.clone();
    let waiter =
        tokio::spawn(async move { src_wait.wait_ready(5_000, &Context::background()).await });
    tokio::time::sleep(Duration::from_millis(25)).await;
    source.install(models.clone());
    assert!(waiter.await??.get_provider("faux").is_some());

    // Timeout while withdrawn surfaces diagnostic error mentioning models plugin.
    source.withdraw();
    let err = source.wait_ready(20, &Context::background()).await;
    let err_msg = err.as_ref().err().map(|e| e.to_string());
    assert!(
        err_msg
            .as_deref()
            .is_some_and(|m| m.contains("models plugin")),
        "unexpected err: {err_msg:?}"
    );

    // Caller abort cancels wait immediately.
    let (ctx, cancel) = Context::background().with_cancel();
    cancel.cancel("aborted");
    let aborted = source.wait_ready(5_000, &ctx).await;
    assert!(aborted.is_err());
    Ok(())
}

#[test]
fn bundled_writing_p2_plugins_skill_uses_grantable_not_variants() {
    let skill = include_str!("../assets/agent-plugins/skills/writing-p2-plugins/SKILL.md");
    let contract = include_str!(
        "../assets/agent-plugins/skills/writing-p2-plugins/example/counter/contract.ts"
    );
    let server =
        include_str!("../assets/agent-plugins/skills/writing-p2-plugins/example/counter/server.ts");
    let web =
        include_str!("../assets/agent-plugins/skills/writing-p2-plugins/example/counter/web.tsx");
    let worker =
        include_str!("../assets/agent-plugins/skills/writing-p2-plugins/example/counter/worker.ts");

    assert!(contract.contains("remote(\"counter.board\""));
    assert!(contract.contains("methods: { add:"));
    assert!(server.contains("defineFacet("));
    assert!(web.contains("live(ref)"));
    assert!(worker.contains("ctx.get(Counter,"));
    assert!(skill.contains("grantable"));
    assert!(skill.contains("grantBy("));
    assert!(skill.contains("liveWith("));

    for file in [skill, contract, server, web, worker] {
        assert!(!file.contains("expectVariant"));
        assert!(!file.contains("inVariant"));
        assert!(!file.contains("variants:"));
    }
}
