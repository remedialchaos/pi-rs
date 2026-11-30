//! Focused behavioral tests for Wave 1B-3 (`pi-rs-p2`):
//! (a) `ports` worker facet registers `ports` tool on worker and queries `p2.ports`
//! (b) `search` worker facet indexes commits to `p2.search-feed` and serves `p2.search-index-scan`
//! (c) `telemetry` worker facet installs tools backed by remote `p2.traces` when `TELEMETRY_STORE_SERVICE` is absent
//! (d) `models` loads custom providers/models from `models.json`, resolves `!cmd`/`$ENV`, shares `model_store` with `LoginResources`, and watches files
//! (e) `pending_work` ignores kept `Queued` submissions for stopped/archived subagents while blocking active tasks
//! (f) `hosts/tui/wsl.rs` `/proc/version` detection + `windows_keys` + `builtin_keybindings` + clipboard WSL path

use std::{
    collections::BTreeMap,
    error::Error as StdError,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use pi_rs_ai::{
    AssistantMessage, StopReason,
    auth::{AuthOverrides, LoginOptions},
    faux::{faux_assistant_message, faux_provider, faux_text, faux_tool_call},
    models_store::{ModelsStore, ModelsStoreEntry},
    registry::Models,
};
use pi_rs_chord::{
    context::Context,
    host::{Host, HostOptions, Members, PluginFacet, ServeOptions, create_host, define_facet},
    json::JsonValue,
    link::memory_link_pair,
    node::workers::{Control, Frame, WorkerSession, write_frame},
    remote::{RemoteOptions, RemotePeer},
    state::Batch,
};
use pi_rs_durable::{
    HarnessInspection, SubmissionKind, SubmissionRecord, SubmissionStatus, TaskInspection,
    TaskRecord, TaskState,
};
use pi_rs_p2::{
    api::v1::{
        FacetKind, PluginRegistry, Principal,
        p2_contracts::lookup,
        server::{install_service, service_of},
        session_address,
        worker::pending_work,
    },
    hosts::{
        tui::{
            clipboard::{clipboard_copy_commands_with_wsl, copy_to_clipboard_with},
            launcher_capabilities,
            wsl::{
                is_wsl_with_proc_version, key_platform_with_proc_version,
                windows_keys_with_proc_version,
            },
        },
        worker::start_session_worker_configured,
    },
    plugins::{
        models::{self, ModelResources},
        shard_a::{LoginResources, MODEL_RESOURCES},
        shard_b, shard_c, telemetry,
    },
};
use pi_rs_p2_tui::builtin_keybindings;
use pi_rs_telemetry::{
    SpanOptions, TelemetryContext, TelemetryStore, TraceQuery, memory::InMemoryTelemetryContext,
};
use serde_json::{Value, json};
use tempfile::TempDir;

type TestResult<T = ()> = Result<T, Box<dyn StdError + Send + Sync>>;
const TIMEOUT: Duration = Duration::from_secs(10);

async fn handshake(directory: &Path) -> TestResult<(WorkerSession, tokio::io::DuplexStream)> {
    let (mut parent, child) = tokio::io::duplex(16 * 1024);
    let (read, write) = tokio::io::split(child);
    write_frame(
        &mut parent,
        &Frame::Control(Control::Start {
            address: session_address("sample"),
            start: json!({
                "app": directory,
                "dataDir": directory,
                "fake": true,
                "telemetry": false,
                "generation": 1,
                "values": { "session": {
                    "id": "sample",
                    "cwd": directory,
                    "model": { "provider": "faux", "modelId": "faux-1" },
                    "thinkingLevel": "off",
                    "resume": true,
                } },
            }),
            scripts: Vec::new(),
            lock: directory.join("worker.lock"),
        }),
    )
    .await?;
    Ok((WorkerSession::start(read, write).await?, parent))
}

fn connect_worker_peer(server_host: &Host, session_id: &str) -> TestResult<Arc<RemotePeer>> {
    let (server_link, worker_link) = memory_link_pair();
    server_host.accept(
        server_link,
        RemoteOptions::new(json!({
            "kind": "worker",
            "session": session_id,
            "generation": 1,
        })),
    )?;
    let peer = RemotePeer::connect(
        worker_link,
        RemoteOptions::new(json!({"kind": "host"})),
        Batch::new(|_| {}),
    )?;
    Ok(Arc::new(peer))
}

fn server_peer_override_facet(peer: Arc<RemotePeer>) -> PluginFacet {
    PluginFacet::new(
        "@test/server-peer",
        define_facet(move |host| install_service(&host.host(), "p2.server-peer", &peer)),
    )
}

fn test_server_host() -> TestResult<Host> {
    Ok(create_host(HostOptions {
        principal: Some(json!({"kind": "host"})),
        address: Some(JsonValue::from_serde(json!({"kind": "host"}))),
        principal_policy: Some(Principal::POLICY),
        ..Default::default()
    })?)
}

fn stub_server_info_facet(data_dir: &Path, fake: bool) -> TestResult<PluginFacet> {
    let server = Arc::new(lookup("p2.server")?);
    let info = json!({
        "app": "",
        "dataDir": data_dir.to_string_lossy(),
        "fake": fake,
        "allowedHosts": [],
        "port": 0,
    });
    Ok(PluginFacet::new(
        "@p2/core",
        define_facet(move |host| {
            let info = info.clone();
            host.serve(
                server.clone(),
                move |_, _, object| {
                    let mut members = Members::new();
                    members.state(
                        "info",
                        object.writable(JsonValue::from_serde(info.clone()))?,
                    )?;
                    members.method("revokeOwners", |_, _| {
                        Box::pin(async { Ok(JsonValue::Null) })
                    })?;
                    members.method("revokeGuests", |_, _| {
                        Box::pin(async { Ok(JsonValue::Null) })
                    })?;
                    Ok(members)
                },
                ServeOptions::default(),
            )
        }),
    ))
}

// ---------------------------------------------------------------------------
// (a) `ports` worker facet registers `ports` tool on worker
// ---------------------------------------------------------------------------

#[tokio::test]
async fn ports_worker_facet_registers_tool_and_queries_remote_ports() -> TestResult {
    let dir = TempDir::new()?;
    let ctx = Context::background();

    // Server host serving a mock `p2.ports` that records worker queries.
    let server_host = test_server_host()?;
    let recorded_queries: Arc<Mutex<Vec<Value>>> = Arc::default();
    let queries_slot = recorded_queries.clone();
    let ports_contract = Arc::new(lookup("p2.ports")?);
    let server_ready = server_host
        .load(
            vec![PluginFacet::new(
                "ports-stub",
                define_facet(move |host| {
                    let queries_slot = queries_slot.clone();
                    host.serve(
                        ports_contract.clone(),
                        move |_, _, _| {
                            let queries_slot = queries_slot.clone();
                            let mut members = Members::new();
                            members.method("query", move |args, _| {
                                let queries_slot = queries_slot.clone();
                                Box::pin(async move {
                                    let val = args.to_serde()?;
                                    queries_slot
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .push(val);
                                    Ok(JsonValue::from_serde(json!({
                                        "addressesKnown": true,
                                        "forwards": [
                                            {
                                                "id": "abc123",
                                                "port": 3000,
                                                "name": "web",
                                                "public": false,
                                                "session": "sample",
                                                "url": "https://fwd--demo--abc123.radius.pi.dev/"
                                            }
                                        ]
                                    })))
                                })
                            })?;
                            Ok(members)
                        },
                        ServeOptions {
                            admit: Some(Arc::new({
                                let batch = host.host().batch();
                                move |_, _| {
                                    Ok(pi_rs_chord::state::NativeSource::new(
                                        batch.clone(),
                                        pi_rs_chord::host::allow(JsonValue::Null, ["query"]),
                                        PartialEq::eq,
                                    ))
                                }
                            })),
                            ..Default::default()
                        },
                    )
                }),
            )],
            &ctx,
        )
        .await?;
    assert!(server_ready.failed.is_empty());

    let peer = connect_worker_peer(&server_host, "sample")?;
    let (session, _parent) = handshake(dir.path()).await?;

    let fake = faux_provider(Default::default());
    fake.append_responses([
        AssistantMessage {
            stop_reason: StopReason::ToolUse,
            ..faux_assistant_message(vec![faux_tool_call(
                "ports",
                serde_json::from_value(json!({"action": "list"}))?,
                None,
            )])
        }
        .into(),
        faux_assistant_message(vec![faux_text("listed ports")]).into(),
    ]);
    let models = Models::default();
    models.set_provider(fake.provider.clone());

    let mut registry = PluginRegistry::new();
    shard_b::register(&mut registry)?;

    let worker = start_session_worker_configured(
        session,
        &registry,
        Some(&["ports".into()]),
        models,
        move |_| Ok(vec![server_peer_override_facet(peer.clone())]),
    )
    .await?;

    // Verify `ports` tool is installed in worker extensions.
    let snapshot = worker.process.registries.extensions.snapshot();
    assert!(
        snapshot.tools().any(|(_, t)| t.declaration.name == "ports"),
        "expected ports tool to be installed by ports worker facet"
    );

    // Execute a turn that invokes `ports` tool and verify it queried `p2.ports`.
    let harness = worker.process.harness()?;
    let root = harness.durable.root(&ctx).await?;
    let sub = root
        .submit(
            serde_json::from_value(json!({"type": "input", "content": "list my ports"}))?,
            &ctx,
        )
        .await?;
    let settled = tokio::time::timeout(TIMEOUT, sub.wait(&ctx)).await??;
    assert_eq!(settled.status, SubmissionStatus::Done);

    let queries = recorded_queries
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    assert_eq!(queries.len(), 1);
    assert_eq!(queries[0]["conversation"], json!(1));
    assert_eq!(queries[0]["query"], json!({"action": "list"}));

    worker.close().await?;
    server_host.close(&ctx).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// (b) `search` worker facet indexes commits to `p2.search-feed` and serves `p2.search-index-scan`
// ---------------------------------------------------------------------------

#[tokio::test]
async fn search_worker_facet_indexes_commits_and_serves_index_scan() -> TestResult {
    let dir = TempDir::new()?;
    let ctx = Context::background();

    // Real server host with the `search` server facet.
    let server_host = test_server_host()?;
    let mut server_registry = PluginRegistry::new();
    shard_c::register(&mut server_registry)?;
    let mut server_facets = server_registry.facets(FacetKind::Server, &["search".into()]);
    server_facets.push(stub_server_info_facet(dir.path(), true)?);
    let ready = server_host.load(server_facets, &ctx).await?;
    assert!(
        ready.failed.is_empty(),
        "server load failed: {:?}",
        ready.failed
    );

    let peer = connect_worker_peer(&server_host, "sample")?;
    let (session, _parent) = handshake(dir.path()).await?;

    let fake = faux_provider(Default::default());
    fake.append_responses([
        faux_assistant_message(vec![faux_text("answer mentioning zephyr")]).into(),
    ]);
    let models = Models::default();
    models.set_provider(fake.provider.clone());

    let mut worker_registry = PluginRegistry::new();
    shard_c::register(&mut worker_registry)?;

    let worker = start_session_worker_configured(
        session,
        &worker_registry,
        Some(&["search".into()]),
        models,
        move |_| Ok(vec![server_peer_override_facet(peer.clone())]),
    )
    .await?;

    // Connect a server-principal peer to the worker to call `p2.search-index-scan`.
    let (worker_side, server_side) = memory_link_pair();
    worker
        .host
        .accept(worker_side, RemoteOptions::new(json!({"kind": "server"})))?;
    let server_to_worker = RemotePeer::connect(
        server_side,
        RemoteOptions::new(json!({"kind": "host"})),
        Batch::new(|_| {}),
    )?;

    // Also verify non-server principals are rejected on `p2.search-index-scan`.
    let (worker_guest_side, guest_side) = memory_link_pair();
    worker.host.accept(
        worker_guest_side,
        RemoteOptions::new(json!({"kind": "owner", "access": "local"})),
    )?;
    let owner_to_worker = RemotePeer::connect(
        guest_side,
        RemoteOptions::new(json!({"kind": "host"})),
        Batch::new(|_| {}),
    )?;
    let scan_contract = Arc::new(lookup("p2.search-index-scan")?);
    let denied = owner_to_worker.hold(
        scan_contract.clone(),
        JsonValue::from_serde(json!({"session": "sample"})),
        &ctx,
    )?;
    assert!(
        tokio::time::timeout(TIMEOUT, denied.wait(&ctx))
            .await?
            .is_err(),
        "p2.search-index-scan must reject non-server principals"
    );
    owner_to_worker.close();

    // Wait for initial scan via `p2.search-index-scan.scanned`.
    let scan = server_to_worker.hold(
        scan_contract,
        JsonValue::from_serde(json!({"session": "sample"})),
        &ctx,
    )?;
    tokio::time::timeout(TIMEOUT, scan.wait(&ctx)).await??;
    tokio::time::timeout(TIMEOUT, scan.call("scanned", JsonValue::Null, &ctx)).await??;

    // Submit a real turn on the worker; the commit watcher must index it into `p2.search-index`.
    let harness = worker.process.harness()?;
    let root = harness.durable.root(&ctx).await?;
    let sub = root
        .submit(
            serde_json::from_value(json!({
                "type": "input",
                "content": "please check [design.md](attachment:file_1) about quasar"
            }))?,
            &ctx,
        )
        .await?;
    let settled = tokio::time::timeout(TIMEOUT, sub.wait(&ctx)).await??;
    assert_eq!(settled.status, SubmissionStatus::Done);

    // Poll `p2.search-index` on the server until both user and assistant messages appear.
    let index = server_host.hold(
        Arc::new(lookup("p2.search-index")?),
        JsonValue::from_serde(json!({})),
        &ctx,
    )?;
    tokio::time::timeout(TIMEOUT, index.wait(&ctx)).await??;

    let deadline = std::time::Instant::now() + TIMEOUT;
    let found = loop {
        let res = index
            .call(
                "history",
                JsonValue::from_serde(json!({
                    "session": "sample",
                    "query": "zephyr",
                    "conversation": 1,
                    "limit": 10
                })),
                &ctx,
            )
            .await?
            .to_serde()?;
        if res["hits"].as_array().is_some_and(|h| !h.is_empty()) {
            break res;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "search worker facet never indexed committed assistant message into server search index"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    assert_eq!(found["hits"][0]["role"], json!("assistant"));

    let user_hits = index
        .call(
            "history",
            JsonValue::from_serde(json!({
                "session": "sample",
                "query": "quasar",
                "conversation": 1,
                "limit": 10
            })),
            &ctx,
        )
        .await?
        .to_serde()?;
    assert_eq!(user_hits["hits"].as_array().map(Vec::len), Some(1));
    assert_eq!(user_hits["hits"][0]["role"], json!("user"));

    scan.release();
    server_to_worker.close();
    index.release();
    worker.close().await?;
    server_host.close(&ctx).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// (c) `telemetry` worker facet installs remote `p2.traces` backend when local store is absent
// ---------------------------------------------------------------------------

#[tokio::test]
async fn telemetry_worker_facet_uses_remote_traces_when_local_store_absent() -> TestResult {
    let dir = TempDir::new()?;
    let ctx = Context::background();

    // Server host with telemetry server facet and an in-memory trace store.
    let server_host = test_server_host()?;
    let mem_telemetry = InMemoryTelemetryContext::default();
    let _ = mem_telemetry
        .start_span(SpanOptions::new("remote.op"), |_| async {
            Ok::<(), ()>(())
        })
        .await;
    let recorded_trace_id = mem_telemetry
        .find_traces(TraceQuery::default())
        .await?
        .traces
        .first()
        .ok_or("expected recorded trace")?
        .trace_id
        .clone();

    let backend: Arc<dyn telemetry::TelemetryBackend> =
        Arc::new(telemetry::InMemoryTelemetryBackend(mem_telemetry.clone()));
    let backend_slot = Arc::new(backend);
    install_service(
        &server_host,
        telemetry::TELEMETRY_STORE_SERVICE,
        &backend_slot,
    )?;

    let mut registry = PluginRegistry::new();
    telemetry::register(&mut registry)?;
    let server_facets = registry.facets(FacetKind::Server, &["telemetry".into()]);
    let ready = server_host.load(server_facets, &ctx).await?;
    assert!(ready.failed.is_empty());

    // Start a worker host WITHOUT `TELEMETRY_STORE_SERVICE`, connected only via `p2.server-peer`.
    let peer = connect_worker_peer(&server_host, "sample")?;
    let (session, _parent) = handshake(dir.path()).await?;

    let fake = faux_provider(Default::default());
    let models = Models::default();
    models.set_provider(fake.provider.clone());

    let found_output: Arc<Mutex<Option<Value>>> = Arc::default();
    let get_output: Arc<Mutex<Option<Value>>> = Arc::default();
    let found_slot = found_output.clone();
    let get_slot = get_output.clone();
    let probe_trace_id = recorded_trace_id.clone();

    let worker = start_session_worker_configured(
        session,
        &registry,
        Some(&["telemetry".into()]),
        models,
        move |process| {
            let found_slot = found_slot.clone();
            let get_slot = get_slot.clone();
            let probe_trace_id = probe_trace_id.clone();
            process
                .registries
                .extensions
                .install(pi_rs_durable::harness::Extension {
                    name: "telemetry-probe".into(),
                    tools: vec![pi_rs_durable::harness::ToolRegistration {
                        declaration: serde_json::from_value(json!({
                            "name": "probe_telemetry",
                            "description": "Probe remote telemetry tools",
                            "parameters": {"type": "object"}
                        }))
                        .map_err(|e| pi_rs_chord::Error::Invalid(e.to_string()))?,
                        sequential: false,
                        prepare_arguments: None,
                        cancel: None,
                        structured_output_schema: None,
                        output_limits: None,
                        replay_safe: true,
                        callers: Some(vec!["model".into()]),
                        deferred: false,
                        execute: Arc::new(move |_, inv, c| {
                            let found_slot = found_slot.clone();
                            let get_slot = get_slot.clone();
                            let probe_trace_id = probe_trace_id.clone();
                            Box::pin(async move {
                                let snapshot = inv.harness().registry.snapshot();
                                let find_tool = snapshot
                                    .tools()
                                    .find(|(_, t)| t.declaration.name == "telemetry_find_traces")
                                    .map(|(_, t)| t.clone())
                                    .ok_or_else(|| {
                                        pi_rs_durable::session::Error::invalid(
                                            "missing telemetry_find_traces",
                                        )
                                    })?;
                                let get_tool = snapshot
                                    .tools()
                                    .find(|(_, t)| t.declaration.name == "telemetry_get_trace")
                                    .map(|(_, t)| t.clone())
                                    .ok_or_else(|| {
                                        pi_rs_durable::session::Error::invalid(
                                            "missing telemetry_get_trace",
                                        )
                                    })?;
                                let metrics_tool = snapshot
                                    .tools()
                                    .find(|(_, t)| t.declaration.name == "telemetry_find_metrics")
                                    .map(|(_, t)| t.clone())
                                    .ok_or_else(|| {
                                        pi_rs_durable::session::Error::invalid(
                                            "missing telemetry_find_metrics",
                                        )
                                    })?;
                                let pi_rs_durable::harness::ToolExecution::Result(found_res) =
                                    (find_tool.execute)(json!({"limit": 5}), inv, c).await?
                                else {
                                    return Err(pi_rs_durable::session::Error::invalid(
                                        "unexpected park",
                                    ));
                                };
                                let pi_rs_durable::harness::ToolExecution::Result(got_res) =
                                    (get_tool.execute)(json!({"traceId": probe_trace_id}), inv, c)
                                        .await?
                                else {
                                    return Err(pi_rs_durable::session::Error::invalid(
                                        "unexpected park",
                                    ));
                                };
                                let pi_rs_durable::harness::ToolExecution::Result(metrics_res) =
                                    (metrics_tool.execute)(json!({"name": "test.metric"}), inv, c)
                                        .await?
                                else {
                                    return Err(pi_rs_durable::session::Error::invalid(
                                        "unexpected park",
                                    ));
                                };
                                *found_slot.lock().unwrap_or_else(|e| e.into_inner()) =
                                    Some(json!({
                                        "isError": found_res.is_error,
                                        "structuredOutput": found_res.structured_output,
                                        "metricsError": metrics_res.is_error,
                                        "metricsCount": metrics_res.structured_output
                                            .as_ref()
                                            .and_then(|v| v["metrics"].as_array())
                                            .map(Vec::len),
                                    }));
                                *get_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(json!({
                                    "isError": got_res.is_error,
                                    "structuredOutput": got_res.structured_output,
                                }));
                                Ok(pi_rs_durable::tools::ToolResult {
                                    output: Some(vec![pi_rs_ai::InputContent::Text(
                                        "probed".into(),
                                    )]),
                                    ..Default::default()
                                }
                                .into())
                            })
                        }),
                    }],
                    ..Default::default()
                })?;
            Ok(vec![server_peer_override_facet(peer.clone())])
        },
    )
    .await?;

    // Confirm local `TELEMETRY_STORE_SERVICE` is indeed absent on the worker host.
    assert!(
        service_of::<Arc<dyn telemetry::TelemetryBackend>>(
            &worker.host,
            telemetry::TELEMETRY_STORE_SERVICE,
        )
        .is_err()
    );

    // All three telemetry tools must still be installed on the worker!
    let snapshot = worker.process.registries.extensions.snapshot();
    let tool_names: Vec<&str> = snapshot
        .tools()
        .map(|(_, t)| t.declaration.name.as_str())
        .collect();
    assert!(tool_names.contains(&"telemetry_find_traces"));
    assert!(tool_names.contains(&"telemetry_get_trace"));
    assert!(tool_names.contains(&"telemetry_find_metrics"));

    fake.append_responses([
        AssistantMessage {
            stop_reason: StopReason::ToolUse,
            ..faux_assistant_message(vec![faux_tool_call(
                "probe_telemetry",
                Default::default(),
                None,
            )])
        }
        .into(),
        faux_assistant_message(vec![faux_text("done")]).into(),
    ]);

    let harness = worker.process.harness()?;
    let root = harness.durable.root(&ctx).await?;
    let sub = root
        .submit(
            serde_json::from_value(json!({"type": "input", "content": "check telemetry"}))?,
            &ctx,
        )
        .await?;
    let settled = tokio::time::timeout(TIMEOUT, sub.wait(&ctx)).await??;
    assert_eq!(settled.status, SubmissionStatus::Done);

    let found_val = found_output
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or("probe_telemetry did not run")?;
    assert_eq!(
        found_val["structuredOutput"]["traces"][0]["traceId"],
        json!(recorded_trace_id),
        "found_val was: {found_val}"
    );
    assert_eq!(found_val["metricsError"], Value::Null);
    assert_eq!(found_val["metricsCount"], json!(0));
    let got_val = get_output
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or("get_trace did not run")?;
    assert_eq!(
        got_val["structuredOutput"]["found"],
        json!(true),
        "got_val was: {got_val}"
    );
    assert_eq!(
        got_val["structuredOutput"]["trace"]["traceId"],
        json!(recorded_trace_id)
    );

    worker.close().await?;
    server_host.close(&ctx).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// (d) `models` loads custom providers/models from `models.json`, resolves `!cmd`/`$ENV`,
//     shares `model_store` with `LoginResources`, and watches files on disk
// ---------------------------------------------------------------------------

#[tokio::test]
async fn models_loads_custom_providers_from_models_json_shares_store_and_watches_disk() -> TestResult
{
    let dir = TempDir::new()?;
    let ctx = Context::background();

    // Write `models.json` with a custom provider using a `!cmd` API key and a custom model.
    let models_json = json!({
        "providers": {
            "local-custom": {
                "name": "Local Custom",
                "baseUrl": "http://127.0.0.1:11434/v1",
                "api": "openai-completions",
                "apiKey": "!printf custom-secret-token",
                "headers": {
                    "X-Custom-Header": "static-val"
                },
                "models": [
                    {
                        "id": "custom-model-1",
                        "name": "Custom Model One",
                        "reasoning": true,
                        "contextWindow": 64000,
                        "maxTokens": 4096
                    }
                ]
            }
        }
    });
    std::fs::write(
        dir.path().join("models.json"),
        serde_json::to_string_pretty(&models_json)?,
    )?;

    // Open `ModelResources` in real (non-fake) mode and verify custom provider + model + `!cmd` key.
    let res = ModelResources::open(dir.path().to_path_buf(), false).await?;
    let custom_model = res
        .models
        .get_model("local-custom", "custom-model-1")
        .ok_or("expected custom-model-1 from models.json")?;
    assert_eq!(custom_model.base.name, "Custom Model One");
    assert_eq!(custom_model.context_window, 64_000);
    assert!(custom_model.reasoning);

    let auth = res
        .models
        .get_auth("local-custom", &AuthOverrides::default())
        .await?
        .ok_or("expected resolved auth for !cmd apiKey")?;
    assert_eq!(auth.auth.api_key.as_deref(), Some("custom-secret-token"));

    // Verify invalid edit keeps last valid state and records an error.
    let mut sub = res.subscribe();
    std::fs::write(dir.path().join("models.json"), "{ invalid json")?;
    tokio::time::timeout(Duration::from_secs(3), sub.changed()).await??;
    let snap = res.snapshot();
    assert!(
        snap.errors.iter().any(|e| e.resource == "models"),
        "expected models error on invalid models.json"
    );
    assert!(
        res.models
            .get_model("local-custom", "custom-model-1")
            .is_some(),
        "invalid models.json must keep last valid model state"
    );

    // Fix models.json on disk with an added model; the file watcher must auto-reload it!
    let updated_json = json!({
        "providers": {
            "local-custom": {
                "name": "Local Custom",
                "baseUrl": "http://127.0.0.1:11434/v1",
                "api": "openai-completions",
                "apiKey": "!printf custom-secret-token",
                "models": [
                    { "id": "custom-model-1", "name": "Custom Model One" },
                    { "id": "custom-model-2", "name": "Custom Model Two" }
                ]
            }
        }
    });
    std::fs::write(
        dir.path().join("models.json"),
        serde_json::to_string_pretty(&updated_json)?,
    )?;
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        if res
            .models
            .get_model("local-custom", "custom-model-2")
            .is_some()
            && res.snapshot().errors.is_empty()
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "file watcher did not reload updated models.json"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // Verify `models-store.json` persistence through `model_store` + `persist_model_store`.
    let signal = LoginOptions::default().signal;
    res.model_store
        .write(
            "local-custom",
            ModelsStoreEntry {
                models: vec![pi_rs_ai::AnyModel::Chat(custom_model.clone())],
                last_modified: Some(123),
                checked_at: Some(456),
                etag: Some("etag-1".into()),
            },
            &signal,
        )
        .await?;
    res.persist_model_store().await?;
    assert!(dir.path().join("models-store.json").exists());
    res.close();

    // Verify server facet shares the exact same `model_store` with `LoginResources`.
    let server_host = test_server_host()?;
    let mut registry = PluginRegistry::new();
    models::register(&mut registry)?;
    let mut facets = registry.facets(FacetKind::Server, &["models".into()]);
    facets.push(stub_server_info_facet(dir.path(), false)?);
    let ready = server_host.load(facets, &ctx).await?;
    assert!(ready.failed.is_empty());

    let model_cfg = server_host.hold(
        Arc::new(lookup("p2.model-config")?),
        JsonValue::from_serde(json!({})),
        &ctx,
    )?;
    tokio::time::timeout(TIMEOUT, model_cfg.wait(&ctx)).await??;

    let res_svc = service_of::<ModelResources>(&server_host, models::MODEL_RESOURCES_SERVICE)?;
    let login_svc = service_of::<LoginResources>(&server_host, MODEL_RESOURCES)?;

    // Write via `LoginResources.model_store` and confirm it is immediately visible via
    // `ModelResources.model_store` (proving they share the same `ModelsStore` instance!).
    login_svc
        .model_store
        .write(
            "shared-check-provider",
            ModelsStoreEntry {
                models: Vec::new(),
                last_modified: Some(999),
                checked_at: None,
                etag: None,
            },
            &signal,
        )
        .await?;
    let observed = res_svc
        .model_store
        .read("shared-check-provider", &signal)
        .await?
        .ok_or("ModelResources and LoginResources do not share the same model_store")?;
    assert_eq!(observed.last_modified, Some(999));

    model_cfg.release();
    server_host.close(&ctx).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// (e) `pending_work` ignores kept submissions for stopped/archived subagents
// ---------------------------------------------------------------------------

#[test]
fn pending_work_ignores_kept_queued_submissions_for_idle_subagents() {
    let make_submission =
        |id: u64, conversation_id: u64, status: SubmissionStatus| SubmissionRecord {
            trace: None,
            id,
            conversation_id,
            request_id: None,
            notify: None,
            kind: SubmissionKind::Input,
            status,
            entry: None,
            answer: None,
            reason: None,
            detail: None,
        };
    let make_task = |id: u64, conversation_id: u64| TaskInspection {
        record: TaskRecord {
            trace: None,
            links: None,
            id,
            conversation_id,
            kind: "pi.turn".into(),
            version: 1,
            input: Value::Null,
            owner: None,
            background: false,
            abort_requested: false,
            abort_reason: None,
            abandon_on_restart: None,
            started_at: Some(0),
            ended_at: None,
            restarts: None,
            state: TaskState::Running {
                checkpoint: Value::Null,
                wake: None,
            },
            memos: None,
        },
        state: Value::Null,
    };

    // Case 1: Archived/stopped subagent (conversation 2) has a kept Queued submission,
    // and no task is running -> pending_work MUST be 0 so relocation proceeds.
    let idle_with_kept = HarnessInspection {
        scheduling: "running",
        tasks: Vec::new(),
        submissions: vec![make_submission(10, 2, SubmissionStatus::Queued)],
    };
    assert_eq!(pending_work(&idle_with_kept), 0);

    // Case 2: Active task on conversation 1 + queued submission on conversation 1
    // + kept queued submission on idle conversation 2 -> counts task (1) + conv 1 queued (1) = 2.
    let active_plus_kept = HarnessInspection {
        scheduling: "running",
        tasks: vec![make_task(1, 1)],
        submissions: vec![
            make_submission(11, 1, SubmissionStatus::Queued),
            make_submission(12, 2, SubmissionStatus::Queued),
        ],
    };
    assert_eq!(pending_work(&active_plus_kept), 2);

    // Case 3: A Placed submission without an active task still counts as pending work (1).
    let placed_only = HarnessInspection {
        scheduling: "running",
        tasks: Vec::new(),
        submissions: vec![make_submission(13, 1, SubmissionStatus::Placed)],
    };
    assert_eq!(pending_work(&placed_only), 1);
}

// ---------------------------------------------------------------------------
// (f) Unified WSL detection (`/proc/version`), `windows_keys`, `builtin_keybindings`, clipboard
// ---------------------------------------------------------------------------

#[test]
fn wsl_detection_keybindings_and_clipboard_fallback_agree() {
    let empty = BTreeMap::new();

    // 1. Each WSL env var alone marks Linux as WSL.
    for (k, v) in [
        ("WSL_DISTRO_NAME", "Ubuntu"),
        ("WSL_INTEROP", "/run/WSL/123_interop"),
        ("WSLENV", "WT_SESSION/u"),
    ] {
        let env = BTreeMap::from([(k.to_owned(), v.to_owned())]);
        assert!(is_wsl_with_proc_version("linux", &env, || None));
        assert!(windows_keys_with_proc_version("linux", &env, || None));
    }

    // 2. Systemd user service inside WSL (no WSL_* env vars): `/proc/version` fallback detects WSL.
    assert!(is_wsl_with_proc_version("linux", &empty, || Some(
        "Linux version 5.15.167.4-Microsoft-standard-WSL2".into()
    )));
    assert!(is_wsl_with_proc_version("linux", &empty, || Some(
        "Linux version 6.6.0-custom-wSl".into()
    )));
    assert!(!is_wsl_with_proc_version("linux", &empty, || Some(
        "Linux version 6.8.0-generic (Ubuntu)".into()
    )));
    assert!(!is_wsl_with_proc_version("linux", &empty, || None));

    // 3. Non-Linux platforms are never WSL even with WSL env vars set.
    let wsl_env = BTreeMap::from([("WSLENV".into(), "WT_SESSION/u".into())]);
    assert!(!is_wsl_with_proc_version("win32", &wsl_env, || Some(
        "Microsoft".into()
    )));
    assert!(!is_wsl_with_proc_version("darwin", &wsl_env, || Some(
        "Microsoft".into()
    )));

    // 4. `launcher_capabilities` and `builtin_keybindings` apply Windows/WSL defaults.
    assert!(launcher_capabilities(&empty, "win32").windows_keys);
    assert!(launcher_capabilities(&wsl_env, "linux").windows_keys);
    assert!(!launcher_capabilities(&wsl_env, "darwin").windows_keys);

    let wsl_kp = key_platform_with_proc_version("linux", &empty, || {
        Some("Linux version 5.15.167.4-microsoft-standard-WSL2".into())
    });
    assert!(wsl_kp.windows_keys);
    let bindings = builtin_keybindings(wsl_kp);
    let paste = bindings
        .get("app.clipboard.pasteImage")
        .map(|d| d.default_keys.as_slice().to_vec())
        .unwrap_or_default();
    assert_eq!(paste, vec!["alt+v", "ctrl+v"]);

    let plain_kp = key_platform_with_proc_version("linux", &empty, || {
        Some("Linux version 6.8.0-generic".into())
    });
    assert!(!plain_kp.windows_keys);
    let plain_bindings = builtin_keybindings(plain_kp);
    let plain_paste = plain_bindings
        .get("app.clipboard.pasteImage")
        .map(|d| d.default_keys.as_slice().to_vec())
        .unwrap_or_default();
    assert_eq!(plain_paste, vec!["ctrl+v"]);

    // 5. Clipboard WSL path: `clip.exe` when no `WT_SESSION`, OSC 52 when `WT_SESSION` is set.
    let cmds = clipboard_copy_commands_with_wsl(&empty, "linux", true);
    assert_eq!(cmds.last().map(|c| c.program.as_str()), Some("clip.exe"));

    let wt_env = BTreeMap::from([("WT_SESSION".into(), "wt-1".into())]);
    let mut osc = String::new();
    let mut ran = Vec::new();
    copy_to_clipboard_with(
        "hello",
        &wt_env,
        "linux",
        true,
        |s| osc.push_str(s),
        |c, _| {
            ran.push(c.program.clone());
            true
        },
    );
    assert_eq!(osc, "\x1b]52;c;aGVsbG8=\x1b\\");
    assert!(ran.is_empty());
}
