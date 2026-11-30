//! `packages/mcp/test/client.test.ts`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::FutureExt;
use serde_json::{Value, json};

use pi_rs_mcp::{
    ClientState, InMemoryTransport, JsonRpcId, JsonRpcMessage, LATEST_PROTOCOL_VERSION, McpClient,
    McpClientError, McpClientOptions, McpError, McpRequestOptions, McpTransport,
    ProgressNotification, Roots, create_in_memory_transport_pair,
};

/// The server side of a client test: what it saw and how it answers.
struct TestServer {
    transport: Arc<InMemoryTransport>,
    messages: Arc<Mutex<Vec<Value>>>,
    handlers: Arc<Mutex<std::collections::HashMap<String, Handler>>>,
}

type Handler = Arc<
    dyn Fn(Value) -> futures_util::future::BoxFuture<'static, Result<Value, McpError>>
        + Send
        + Sync,
>;

async fn create_server() -> (Arc<InMemoryTransport>, Arc<TestServer>) {
    let pair = create_in_memory_transport_pair();
    let handlers: Arc<Mutex<std::collections::HashMap<String, Handler>>> =
        Arc::new(Mutex::new(std::collections::HashMap::new()));
    let messages: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    {
        let transport = pair.server.clone();
        let handlers = handlers.clone();
        let messages = messages.clone();
        let listener_transport = transport.clone();
        listener_transport.on_message(Arc::new(move |message: &JsonRpcMessage| {
			messages.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(message.to_json());
			let Some(request) = message_request(message) else { return };
			let method = request.get("method").and_then(Value::as_str).unwrap_or_default().to_string();
			let id = request.get("id").cloned().unwrap_or(Value::Null);
			let handler = handlers
				.lock()
				.unwrap_or_else(|poisoned| poisoned.into_inner())
				.get(&method)
				.cloned();
			let transport = transport.clone();
			tokio::spawn(async move {
				let reply = match handler {
					None => Err(McpError::new(-32601, format!("Method not found: {method}"))),
					Some(handler) => handler(request.clone()).await,
				};
				let response = match reply {
					Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
					Err(error) => json!({
						"jsonrpc": "2.0",
						"id": id,
						"error": { "code": error.code, "message": error.message, "data": error.data },
					}),
				};
				let _ = transport
					.send(
						&parse_message(&response),
						&pi_rs_mcp::McpTransportSendOptions::default(),
					)
					.await;
			});
		}));
    }
    let _ = pair.server.start().await;
    let server = Arc::new(TestServer {
        transport: pair.server.clone(),
        messages: messages.clone(),
        handlers: handlers.clone(),
    });
    set_handler(
        &server,
        "initialize",
        Arc::new(|_request| {
            async {
                Ok(json!({
                    "protocolVersion": LATEST_PROTOCOL_VERSION,
                    "capabilities": { "tools": { "listChanged": true } },
                    "serverInfo": { "name": "test-server", "version": "1.0.0" },
                    "instructions": "Use test tools.",
                }))
            }
            .boxed()
        }),
    );
    (pair.client, server)
}

fn parse_message(value: &Value) -> JsonRpcMessage {
    pi_rs_mcp::parse_json_rpc_message(value).unwrap_or(JsonRpcMessage::Notification(
        pi_rs_mcp::JsonRpcNotification {
            jsonrpc: pi_rs_mcp::JsonRpcVersion,
            method: String::new(),
            params: None,
            extra: Default::default(),
        },
    ))
}

fn message_request(message: &JsonRpcMessage) -> Option<Value> {
    match message {
        JsonRpcMessage::Request(request) => Some(json!({
            "jsonrpc": "2.0",
            "id": request.id.to_json(),
            "method": request.method,
            "params": request.params.clone().unwrap_or(Value::Null),
        })),
        _ => None,
    }
}

fn set_handler(server: &TestServer, method: &str, handler: Handler) {
    server
        .handlers
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(method.to_string(), handler);
}

async fn connect() -> (McpClient, Arc<TestServer>) {
    let (client_transport, server) = create_server().await;
    let client = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "2.0.0".to_string(),
        ..McpClientOptions::default()
    });
    client.connect(client_transport).await.expect("connect");
    (client, server)
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(10)).await;
}

#[tokio::test]
async fn initializes_the_connection_before_exposing_server_information() {
    let (client, server) = connect().await;
    assert_eq!(client.connection_state(), ClientState::Connected);
    assert_eq!(
        client.protocol_version().as_deref(),
        Some(LATEST_PROTOCOL_VERSION)
    );
    assert_eq!(
        client
            .server_info()
            .map(|info| serde_json::to_value(info).unwrap_or_default()),
        Some(json!({ "name": "test-server", "version": "1.0.0" }))
    );
    assert_eq!(
        client
            .server_capabilities()
            .map(|capabilities| serde_json::to_value(capabilities).unwrap_or_default()),
        Some(json!({ "tools": { "listChanged": true } }))
    );
    assert_eq!(client.instructions().as_deref(), Some("Use test tools."));
    settle().await;
    let messages = server
        .messages
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    assert_eq!(
        messages,
        vec![
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": LATEST_PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": { "name": "test-client", "version": "2.0.0" },
                },
            }),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        ]
    );
    client.close().await;
}

#[tokio::test]
async fn paginates_tools_and_preserves_protocol_tool_definitions() {
    let (client, server) = connect().await;
    set_handler(
        &server,
        "tools/list",
        Arc::new(|request| {
            async move {
				let cursor = request
					.pointer("/params/cursor")
					.and_then(Value::as_str)
					.map(str::to_string);
				match cursor {
					None => Ok(json!({
						"tools": [{ "name": "search", "description": "Search", "inputSchema": { "type": "object" } }],
						"nextCursor": "page-2",
					})),
					Some(_) => Ok(json!({
						"tools": [{
							"name": "read",
							"inputSchema": { "type": "object" },
							"outputSchema": { "type": "object" },
							"annotations": { "readOnlyHint": true },
						}],
						// Some servers end pagination with an empty cursor instead of omitting it.
						"nextCursor": "",
					})),
				}
			}
			.boxed()
        }),
    );
    let tools = client
        .list_tools(&McpRequestOptions::default())
        .await
        .expect("listTools");
    let as_json: Vec<Value> = tools
        .iter()
        .map(|tool| serde_json::to_value(tool).unwrap_or_default())
        .collect();
    assert_eq!(
        as_json,
        vec![
            json!({ "name": "search", "description": "Search", "inputSchema": { "type": "object" } }),
            json!({
                "name": "read",
                "inputSchema": { "type": "object" },
                "outputSchema": { "type": "object" },
                "annotations": { "readOnlyHint": true },
            }),
        ]
    );
    client.close().await;
}

#[tokio::test]
async fn lists_and_reads_resources() {
    let (client, server) = connect().await;
    set_handler(
        &server,
        "resources/list",
        Arc::new(|request| {
            async move {
				match request.pointer("/params/cursor").and_then(Value::as_str) {
					None => Ok(json!({
						"resources": [{ "uri": "file:///a", "name": "a", "mimeType": "text/plain" }],
						"nextCursor": "2",
					})),
					Some(_) => Ok(json!({ "resources": [{ "uri": "file:///b" }] })),
				}
			}
			.boxed()
        }),
    );
    set_handler(
        &server,
        "resources/templates/list",
        Arc::new(|_request| {
            async {
				Ok(json!({ "resourceTemplates": [{ "uriTemplate": "repo://{owner}/{repo}", "name": "repo" }] }))
			}
			.boxed()
        }),
    );
    set_handler(
        &server,
        "resources/read",
        Arc::new(|request| {
            async move {
                let uri = request
                    .pointer("/params/uri")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                Ok(json!({ "contents": [{ "uri": uri, "text": "hello" }] }))
            }
            .boxed()
        }),
    );
    // A missing name falls back to the URI.
    let resources = client
        .list_resources(&McpRequestOptions::default())
        .await
        .expect("listResources");
    let as_json: Vec<Value> = resources
        .iter()
        .map(|resource| serde_json::to_value(resource).unwrap_or_default())
        .collect();
    assert_eq!(
        as_json,
        vec![
            json!({ "uri": "file:///a", "name": "a", "mimeType": "text/plain" }),
            json!({ "uri": "file:///b", "name": "file:///b" }),
        ]
    );
    let templates = client
        .list_resource_templates(&McpRequestOptions::default())
        .await
        .expect("listResourceTemplates");
    assert_eq!(
        templates
            .iter()
            .map(|t| serde_json::to_value(t).unwrap_or_default())
            .collect::<Vec<_>>(),
        vec![json!({ "uriTemplate": "repo://{owner}/{repo}", "name": "repo" })]
    );
    // Single pages pass the cursor through.
    let page = client
        .list_resources_page(None, &McpRequestOptions::default())
        .await
        .expect("page");
    assert_eq!(page.next_cursor.as_deref(), Some("2"));
    assert_eq!(
        page.resources
            .iter()
            .map(|r| serde_json::to_value(r).unwrap_or_default())
            .collect::<Vec<_>>(),
        vec![json!({ "uri": "file:///a", "name": "a", "mimeType": "text/plain" })]
    );
    let page = client
        .list_resources_page(Some("2"), &McpRequestOptions::default())
        .await
        .expect("page");
    assert_eq!(page.next_cursor, None);
    assert_eq!(
        page.resources
            .iter()
            .map(|r| serde_json::to_value(r).unwrap_or_default())
            .collect::<Vec<_>>(),
        vec![json!({ "uri": "file:///b", "name": "file:///b" })]
    );
    let read = client
        .read_resource("file:///a", &McpRequestOptions::default())
        .await
        .expect("readResource");
    assert_eq!(
        serde_json::to_value(read).unwrap_or_default(),
        json!({ "contents": [{ "uri": "file:///a", "text": "hello" }] })
    );

    set_handler(
        &server,
        "resources/read",
        Arc::new(|_request| async { Ok(json!({ "contents": [{ "uri": "file:///a" }] })) }.boxed()),
    );
    let error = client
        .read_resource("file:///a", &McpRequestOptions::default())
        .await
        .expect_err("invalid contents");
    assert!(
        error
            .to_string()
            .contains("Invalid contents in MCP resources/read result")
    );
    set_handler(
        &server,
        "resources/list",
        Arc::new(|_request| async { Ok(json!({ "resources": [{ "name": "no uri" }] })) }.boxed()),
    );
    let error = client
        .list_resources(&McpRequestOptions::default())
        .await
        .expect_err("invalid entry");
    assert!(
        error
            .to_string()
            .contains("Invalid entry in MCP resources/list result")
    );
    client.close().await;
}

#[tokio::test]
async fn returns_structured_tool_content_and_surfaces_json_rpc_errors() {
    let (client, server) = connect().await;
    set_handler(
        &server,
        "tools/call",
        Arc::new(|request| {
            async move {
				let name = request.pointer("/params/name").and_then(Value::as_str).unwrap_or_default();
				if name == "fail" {
					return Err(McpError::with_data(1234, "tool failed", Some(json!({ "retryable": false }))));
				}
				Ok(json!({
					"content": [{ "type": "text", "text": "ok" }],
					"structuredContent": { "count": request.pointer("/params/arguments/count").cloned().unwrap_or(Value::Null) },
				}))
			}
			.boxed()
        }),
    );
    let result = client
        .call_tool(
            "count",
            Some(json!({ "count": 3 })),
            &McpRequestOptions::default(),
        )
        .await
        .expect("callTool");
    assert_eq!(
        serde_json::to_value(&result).unwrap_or_default(),
        json!({ "content": [{ "type": "text", "text": "ok" }], "structuredContent": { "count": 3 } })
    );
    let error = client
        .call_tool("fail", None, &McpRequestOptions::default())
        .await
        .expect_err("tool failure");
    assert_eq!(
        error,
        McpClientError::Mcp {
            code: 1234,
            message: "tool failed".to_string(),
            data: Some(json!({ "retryable": false }))
        }
    );
    client.close().await;
}

#[tokio::test]
async fn renews_the_timeout_on_progress() {
    let (client, server) = connect().await;
    {
        let transport = server.transport.clone();
        set_handler(
            &server,
            "tools/call",
            Arc::new(move |request| {
                let transport = transport.clone();
                async move {
                    let token = request
                        .pointer("/params/_meta/progressToken")
                        .cloned()
                        .unwrap_or(Value::Null);
                    let transport = transport.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(40)).await;
                        let notification = json!({
                            "jsonrpc": "2.0",
                            "method": "notifications/progress",
                            "params": { "progressToken": token, "progress": 1, "total": 2 },
                        });
                        let _ = transport
                            .send(
                                &parse_message(&notification),
                                &pi_rs_mcp::McpTransportSendOptions::default(),
                            )
                            .await;
                    });
                    tokio::time::sleep(Duration::from_millis(80)).await;
                    Ok(json!({ "content": [{ "type": "text", "text": "done" }] }))
                }
                .boxed()
            }),
        );
    }
    let progress: Arc<Mutex<Vec<ProgressNotification>>> = Arc::new(Mutex::new(Vec::new()));
    let options = McpRequestOptions {
        timeout_ms: Some(50),
        on_progress: Some(Arc::new({
            let progress = progress.clone();
            move |notification: &ProgressNotification| {
                progress
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push(notification.clone());
            }
        })),
        ..McpRequestOptions::default()
    };
    let result = client
        .call_tool("slow", Some(json!({})), &options)
        .await
        .expect("callTool");
    assert_eq!(
        serde_json::to_value(&result).unwrap_or_default(),
        json!({ "content": [{ "type": "text", "text": "done" }] })
    );
    let recorded = progress
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].progress_token, JsonRpcId::number(2));
    assert_eq!(recorded[0].progress, 1.0);
    assert_eq!(recorded[0].total, Some(2.0));
    client.close().await;
}

#[tokio::test]
async fn cancels_aborted_and_timed_out_requests() {
    let (client, server) = connect().await;
    set_handler(
        &server,
        "tools/call",
        Arc::new(|_request| {
            async { std::future::pending::<Result<Value, McpError>>().await }.boxed()
        }),
    );
    let controller = pi_rs_mcp::AbortController::new();
    let task_client = client.clone();
    let task_signal = controller.signal();
    let aborted = tokio::spawn(async move {
        task_client
            .call_tool(
                "wait",
                Some(json!({})),
                &McpRequestOptions {
                    signal: Some(task_signal),
                    ..McpRequestOptions::default()
                },
            )
            .await
    });
    // Upstream's call is synchronous up to its first await; the spawned task gives the Rust
    // future that beat, so the request leaves before the abort stops it.
    settle().await;
    controller.abort(Some("stop"));
    let error = aborted
        .await
        .expect("join aborted call")
        .expect_err("aborted");
    assert!(matches!(error, McpClientError::Aborted));
    settle().await;
    let messages = server
        .messages
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    assert!(messages.contains(&json!({
        "jsonrpc": "2.0",
        "method": "notifications/cancelled",
        "params": { "requestId": 2, "reason": "stop" },
    })));

    let error = client
        .call_tool(
            "wait",
            Some(json!({})),
            &McpRequestOptions {
                timeout_ms: Some(5),
                ..McpRequestOptions::default()
            },
        )
        .await
        .expect_err("timeout");
    assert!(matches!(error, McpClientError::Timeout { timeout_ms: 5 }));
    client.close().await;
}

#[tokio::test]
async fn reports_transport_errors_without_failing_pending_requests() {
    let (client_transport, server) = create_server().await;
    let client = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "1.0.0".to_string(),
        ..McpClientOptions::default()
    });
    client
        .connect(client_transport.clone())
        .await
        .expect("connect");
    let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    client.on_error(Arc::new({
        let errors = errors.clone();
        move |error: &pi_rs_mcp::McpErrorEvent| {
            errors
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(error.message.clone());
        }
    }));
    let release: Arc<Mutex<Option<Arc<tokio::sync::Notify>>>> = Arc::new(Mutex::new(None));
    let gate = Arc::new(tokio::sync::Notify::new());
    set_handler(
        &server,
        "tools/call",
        Arc::new({
            let release = release.clone();
            let gate = gate.clone();
            move |_request| {
                {
                    let release = release.clone();
                    let gate = gate.clone();
                    async move {
                        gate.notify_waiters();
                        let notified = release
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .take();
                        match notified {
                            Some(notified) => notified.notified().await,
                            None => std::future::pending::<()>().await,
                        }
                        Ok(json!({ "content": [] }))
                    }
                }
                .boxed()
            }
        }),
    );
    let wait_options = McpRequestOptions::default();
    let call = client.call_tool("wait", None, &wait_options);
    settle().await;
    client_transport.emit_error(pi_rs_mcp::McpErrorEvent::message("stray log line"));
    let notified = Arc::new(tokio::sync::Notify::new());
    {
        let mut release_guard = release
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *release_guard = Some(notified.clone());
    }
    notified.notify_one();
    let result = call.await.expect("callTool");
    assert_eq!(
        serde_json::to_value(&result).unwrap_or_default(),
        json!({ "content": [] })
    );
    assert_eq!(
        errors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone(),
        vec!["stray log line".to_string()]
    );
    client.close().await;
}

#[tokio::test]
async fn accepts_servers_that_answer_with_an_older_protocol_version() {
    let (client_transport, server) = create_server().await;
    set_handler(
        &server,
        "initialize",
        Arc::new(|_request| {
            async {
                Ok(json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "serverInfo": { "name": "old-server", "version": "0.1.0" },
                }))
            }
            .boxed()
        }),
    );
    let client = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "1.0.0".to_string(),
        ..McpClientOptions::default()
    });
    client.connect(client_transport).await.expect("connect");
    assert_eq!(client.protocol_version().as_deref(), Some("2024-11-05"));
    client.close().await;

    let (client_transport, server) = create_server().await;
    set_handler(
        &server,
        "initialize",
        Arc::new(|_request| {
            async {
                Ok(json!({
                    "protocolVersion": "1999-01-01",
                    "capabilities": {},
                    "serverInfo": { "name": "ancient-server", "version": "0.1.0" },
                }))
            }
            .boxed()
        }),
    );
    let rejected = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "1.0.0".to_string(),
        ..McpClientOptions::default()
    });
    let error = rejected
        .connect(client_transport)
        .await
        .expect_err("unsupported version");
    assert!(error.to_string().contains("unsupported protocol version"));
    assert_eq!(rejected.connection_state(), ClientState::Closed);
}

#[tokio::test]
async fn defaults_missing_tool_result_content_to_an_empty_list() {
    let (client, server) = connect().await;
    set_handler(
        &server,
        "tools/call",
        Arc::new(|_request| async { Ok(json!({ "structuredContent": { "ok": true } })) }.boxed()),
    );
    let result = client
        .call_tool("structured", None, &McpRequestOptions::default())
        .await
        .expect("callTool");
    assert_eq!(
        serde_json::to_value(&result).unwrap_or_default(),
        json!({ "content": [], "structuredContent": { "ok": true } })
    );
    set_handler(
        &server,
        "tools/call",
        Arc::new(|_request| async { Ok(json!({ "content": "not a list" })) }.boxed()),
    );
    let error = client
        .call_tool("broken", None, &McpRequestOptions::default())
        .await
        .expect_err("invalid result");
    assert!(error.to_string().contains("Invalid MCP tools/call result"));
    client.close().await;
}

// #10416: MCP 2026-07-28 allows any JSON value as structured content.
#[tokio::test]
async fn accepts_structured_content_that_is_not_an_object() {
    let (client, server) = connect().await;
    for structured_content in [
        json!([{ "id": 1 }, { "id": 2 }]),
        serde_json::Value::Null,
        json!("text"),
        json!(3),
        json!(false),
    ] {
        let structured = structured_content.clone();
        set_handler(
            &server,
            "tools/call",
            Arc::new(move |_request| {
                let structured = structured.clone();
                async move { Ok(json!({ "content": [], "structuredContent": structured })) }.boxed()
            }),
        );
        let result = client
            .call_tool("structured", None, &McpRequestOptions::default())
            .await
            .expect("callTool");
        assert_eq!(
            serde_json::to_value(&result).unwrap_or_default(),
            json!({ "content": [], "structuredContent": structured_content })
        );
    }
    client.close().await;
}

#[tokio::test]
async fn does_not_send_cancelled_for_a_timed_out_initialize() {
    let (client_transport, server) = create_server().await;
    set_handler(
        &server,
        "initialize",
        Arc::new(|_request| {
            async { std::future::pending::<Result<Value, McpError>>().await }.boxed()
        }),
    );
    let client = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "1.0.0".to_string(),
        request_timeout_ms: Some(5),
        ..McpClientOptions::default()
    });
    let error = client.connect(client_transport).await.expect_err("timeout");
    assert!(matches!(error, McpClientError::Timeout { .. }));
    settle().await;
    let messages = server
        .messages
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    assert!(
        !messages
            .iter()
            .any(|message| message.get("method").and_then(Value::as_str)
                == Some("notifications/cancelled"))
    );
}

#[tokio::test]
async fn notifies_close_listeners_once_when_the_transport_drops() {
    let (client, server) = connect().await;
    let closed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    client.on_close(Arc::new({
        let closed = closed.clone();
        move || {
            closed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }));
    set_handler(
        &server,
        "tools/call",
        Arc::new(|_request| {
            async { std::future::pending::<Result<Value, McpError>>().await }.boxed()
        }),
    );
    let _wait_options = McpRequestOptions::default();
    let pending = tokio::spawn({
        let client = client.clone();
        async move {
            client
                .call_tool("wait", None, &McpRequestOptions::default())
                .await
        }
    });
    settle().await;
    server.transport.close().await;
    let error = pending.await.expect("join pending").expect_err("closed");
    assert!(error.to_string().contains("MCP connection closed"));
    assert_eq!(client.connection_state(), ClientState::Closed);
    client.close().await;
    assert_eq!(closed.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn answers_roots_list_and_dispatches_notifications() {
    let (client_transport, server) = create_server().await;
    let client = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "1.0.0".to_string(),
        roots: Some(Roots::Fixed(vec![pi_rs_mcp::Root {
            uri: "file:///workspace".to_string(),
            name: Some("workspace".to_string()),
            extra: Default::default(),
        }])),
        ..McpClientOptions::default()
    });
    client.connect(client_transport).await.expect("connect");
    let changed: Arc<Mutex<Vec<Option<Value>>>> = Arc::new(Mutex::new(Vec::new()));
    client.on_notification(
        "notifications/tools/list_changed",
        Arc::new({
            let changed = changed.clone();
            move |params: Option<&Value>| {
                changed
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push(params.cloned());
            }
        }),
    );
    server
        .transport
        .send(
            &parse_message(&json!({ "jsonrpc": "2.0", "id": "roots", "method": "roots/list" })),
            &Default::default(),
        )
        .await
        .expect("send");
    settle().await;
    let messages = server
        .messages
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    assert!(messages.contains(&json!({
        "jsonrpc": "2.0",
        "id": "roots",
        "result": { "roots": [{ "uri": "file:///workspace", "name": "workspace" }] },
    })));
    server
        .transport
        .send(
            &parse_message(
                &json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" }),
            ),
            &Default::default(),
        )
        .await
        .expect("send");
    settle().await;
    let changed = changed
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    assert_eq!(changed, vec![None]);
    client.close().await;
}

#[tokio::test]
async fn matches_string_echoed_response_ids_and_progress_tokens() {
    let pair = create_in_memory_transport_pair();
    let seen_progress = Arc::new(Mutex::new(Vec::<ProgressNotification>::new()));
    let server_transport = pair.server.clone();
    pair.server
        .on_message(Arc::new(move |message: &JsonRpcMessage| {
            let Some(request) = message_request(message) else {
                return;
            };
            let method = request
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let id = request.get("id").cloned().unwrap_or(Value::Null);
            let id_str = match &id {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            let progress_token = request
                .pointer("/params/_meta/progressToken")
                .and_then(|value| match value {
                    Value::String(text) => Some(text.clone()),
                    Value::Number(number) => Some(number.to_string()),
                    _ => None,
                });
            let transport = server_transport.clone();
            tokio::spawn(async move {
                let reply = if method == "initialize" {
                    json!({
                        "jsonrpc": "2.0",
                        "id": id_str,
                        "result": {
                            "protocolVersion": LATEST_PROTOCOL_VERSION,
                            "capabilities": { "tools": {} },
                            "serverInfo": { "name": "string-id-server", "version": "1.0.0" },
                        },
                    })
                } else {
                    if let Some(token) = progress_token {
                        tokio::time::sleep(Duration::from_millis(18)).await;
                        let _ = transport
                            .send(
                                &parse_message(&json!({
                                    "jsonrpc": "2.0",
                                    "method": "notifications/progress",
                                    "params": {
                                        "progressToken": token,
                                        "progress": 1,
                                        "total": 2,
                                    },
                                })),
                                &Default::default(),
                            )
                            .await;
                        tokio::time::sleep(Duration::from_millis(18)).await;
                    }
                    json!({
                        "jsonrpc": "2.0",
                        "id": id_str,
                        "result": { "content": [{ "type": "text", "text": "ok" }] },
                    })
                };
                let _ = transport
                    .send(&parse_message(&reply), &Default::default())
                    .await;
            });
        }));
    let _ = pair.server.start().await;

    let client = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "2.0.0".to_string(),
        ..McpClientOptions::default()
    });
    let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let recorded_errors = errors.clone();
    client.on_error(Arc::new(move |error| {
        recorded_errors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(error.message.clone());
    }));
    client.connect(pair.client).await.expect("connect");

    let captured_progress = seen_progress.clone();
    let result = client
        .call_tool(
            "slow",
            None,
            &McpRequestOptions {
                timeout_ms: Some(30),
                on_progress: Some(Arc::new(move |notification| {
                    captured_progress
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .push(notification.clone());
                })),
                ..Default::default()
            },
        )
        .await
        .expect("call_tool resolves when progress renews timeout");
    assert_eq!(result.content.len(), 1);
    let progress = seen_progress
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    assert_eq!(progress.len(), 1);
    assert_eq!(progress[0].progress, 1.0);
    assert!(
        errors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_empty()
    );
    client.close().await;
}

// --- Stateless revision (2026-07-28) ---

fn stateless_meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": pi_rs_mcp::STATELESS_PROTOCOL_VERSION,
        "io.modelcontextprotocol/clientInfo": { "name": "test-client", "version": "1.0.0" },
        "io.modelcontextprotocol/clientCapabilities": { "roots": {} },
    })
}

async fn create_stateless_server() -> (Arc<InMemoryTransport>, Arc<TestServer>) {
    let (client_transport, server) = create_server().await;
    set_handler(
        &server,
        "initialize",
        Arc::new(|_| {
            async {
                Err(McpError::with_data(
                    -32022,
                    "Unsupported protocol version: 2025-11-25",
                    Some(json!({
                        "supported": ["2026-07-28"],
                        "requested": "2025-11-25",
                    })),
                ))
            }
            .boxed()
        }),
    );
    set_handler(
        &server,
        "server/discover",
        Arc::new(|_| {
            async {
                Ok(json!({
                    "supportedVersions": ["2026-07-28"],
                    "capabilities": { "tools": {} },
                    "instructions": "Stateless tools.",
                    "resultType": "complete",
                    "_meta": {
                        "io.modelcontextprotocol/serverInfo": {
                            "name": "stateless-server",
                            "version": "3.0.0"
                        }
                    }
                }))
            }
            .boxed()
        }),
    );
    (client_transport, server)
}

fn requests_of(server: &TestServer) -> Vec<Value> {
    server
        .messages
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .filter(|message| message.get("method").is_some() && message.get("id").is_some())
        .cloned()
        .collect()
}

fn request_methods(server: &TestServer) -> Vec<String> {
    requests_of(server)
        .iter()
        .filter_map(|req| {
            req.get("method")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
struct RecordedSend {
    method: String,
    headers: Option<indexmap::IndexMap<String, String>>,
}

struct HeaderRecordingTransport {
    inner: Arc<InMemoryTransport>,
    sends_headers: bool,
    sent: Arc<Mutex<Vec<RecordedSend>>>,
}

#[async_trait::async_trait]
impl McpTransport for HeaderRecordingTransport {
    async fn start(&self) -> Result<(), pi_rs_mcp::McpTransportError> {
        self.inner.start().await
    }

    async fn send(
        &self,
        message: &JsonRpcMessage,
        options: &pi_rs_mcp::McpTransportSendOptions,
    ) -> Result<(), pi_rs_mcp::McpTransportError> {
        let method = match message {
            JsonRpcMessage::Request(req) => Some(req.method.clone()),
            JsonRpcMessage::Notification(notif) => Some(notif.method.clone()),
            JsonRpcMessage::Response(_) => None,
        };
        if let Some(method) = method {
            self.sent
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(RecordedSend {
                    method,
                    headers: options.headers.clone(),
                });
        }
        self.inner.send(message, options).await
    }

    async fn close(&self) {
        self.inner.close().await;
    }

    fn on_message(
        &self,
        listener: pi_rs_mcp::McpTransportMessageListener,
    ) -> pi_rs_mcp::Subscription {
        self.inner.on_message(listener)
    }

    fn on_error(&self, listener: pi_rs_mcp::McpTransportErrorListener) -> pi_rs_mcp::Subscription {
        self.inner.on_error(listener)
    }

    fn on_close(&self, listener: pi_rs_mcp::McpTransportCloseListener) -> pi_rs_mcp::Subscription {
        self.inner.on_close(listener)
    }

    fn sends_headers(&self) -> bool {
        self.sends_headers
    }
}

#[derive(Default)]
struct StatelessConnectOptions {
    protocol: Option<pi_rs_mcp::McpProtocolMode>,
    log_level: Option<pi_rs_mcp::LoggingLevel>,
    sends_headers: Option<bool>,
    capabilities: Option<pi_rs_mcp::ClientCapabilities>,
}

async fn connect_stateless(
    options: StatelessConnectOptions,
) -> (McpClient, Arc<TestServer>, Arc<Mutex<Vec<RecordedSend>>>) {
    let (client_transport, server) = create_stateless_server().await;
    let sent = Arc::new(Mutex::new(Vec::new()));
    let transport: Arc<dyn McpTransport> = Arc::new(HeaderRecordingTransport {
        inner: client_transport,
        sends_headers: options.sends_headers.unwrap_or(true),
        sent: sent.clone(),
    });
    let client = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "1.0.0".to_string(),
        roots: Some(Roots::Fixed(vec![pi_rs_mcp::Root {
            uri: "file:///workspace".to_string(),
            name: Some("workspace".to_string()),
            extra: Default::default(),
        }])),
        protocol: options.protocol,
        log_level: options.log_level,
        capabilities: options.capabilities,
        ..McpClientOptions::default()
    });
    client.connect(transport).await.expect("connect stateless");
    (client, server, sent)
}

#[tokio::test]
async fn stateless_asks_with_server_discover_only_when_server_rejects_initialize() {
    let (client, server, _sent) = connect_stateless(StatelessConnectOptions {
        log_level: Some(pi_rs_mcp::LoggingLevel::Info),
        ..Default::default()
    })
    .await;
    assert_eq!(client.protocol_version().as_deref(), Some("2026-07-28"));
    let info = client.server_info().expect("server info");
    assert_eq!(info.name, "stateless-server");
    assert_eq!(info.version, "3.0.0");
    assert!(client.server_capabilities().and_then(|c| c.tools).is_some());
    assert_eq!(client.instructions().as_deref(), Some("Stateless tools."));

    set_handler(
        &server,
        "tools/list",
        Arc::new(|_| async { Ok(json!({ "tools": [] })) }.boxed()),
    );
    client
        .list_tools(&McpRequestOptions::default())
        .await
        .expect("list_tools");

    let requests = requests_of(&server);
    assert_eq!(
        request_methods(&server),
        vec!["initialize", "server/discover", "tools/list"]
    );
    // No handshake notification; every request names the version, the client, and the log level.
    assert_eq!(
        server
            .messages
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len(),
        requests.len()
    );
    let mut expected_meta = stateless_meta();
    expected_meta["io.modelcontextprotocol/logLevel"] = json!("info");
    assert_eq!(requests[1]["params"], json!({ "_meta": expected_meta }));
    assert_eq!(requests[2]["params"], json!({ "_meta": expected_meta }));
    client.close().await;
}

#[tokio::test]
async fn stateless_speaks_only_stateless_revision_when_pinned() {
    let (client, server, _sent) = connect_stateless(StatelessConnectOptions {
        protocol: Some(pi_rs_mcp::McpProtocolMode::Stateless20260728),
        ..Default::default()
    })
    .await;
    assert_eq!(client.protocol_version().as_deref(), Some("2026-07-28"));
    assert_eq!(request_methods(&server), vec!["server/discover"]);
    client.close().await;

    let (legacy_transport, legacy_server) = create_server().await;
    let pinned = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "1.0.0".to_string(),
        protocol: Some(pi_rs_mcp::McpProtocolMode::Stateless20260728),
        ..McpClientOptions::default()
    });
    let error = pinned
        .connect(legacy_transport)
        .await
        .expect_err("pinned stateless fails on legacy");
    assert!(
        error
            .to_string()
            .contains("Method not found: server/discover")
    );
    assert_eq!(request_methods(&legacy_server), vec!["server/discover"]);
}

#[tokio::test]
async fn stateless_reports_initialize_error_when_server_discover_fails_too() {
    let (client_transport, server) = create_server().await;
    set_handler(
        &server,
        "initialize",
        Arc::new(|_| async { Err(McpError::new(-32600, "bad initialize")) }.boxed()),
    );
    let client = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "1.0.0".to_string(),
        ..McpClientOptions::default()
    });
    let error = client
        .connect(client_transport)
        .await
        .expect_err("connect should fail");
    assert!(matches!(error, McpClientError::InitializeRejected(_)));
    assert_eq!(error.to_string(), "bad initialize");
    assert_eq!(
        request_methods(&server),
        vec!["initialize", "server/discover"]
    );

    // A server that ignores server/discover does not hold up the error longer than timeout.
    let (silent_transport, silent_server) = create_server().await;
    set_handler(
        &silent_server,
        "initialize",
        Arc::new(|_| async { Err(McpError::new(-32600, "bad initialize")) }.boxed()),
    );
    set_handler(
        &silent_server,
        "server/discover",
        Arc::new(|_| std::future::pending().boxed()),
    );
    let waiting = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "1.0.0".to_string(),
        request_timeout_ms: Some(20),
        ..McpClientOptions::default()
    });
    let error = waiting
        .connect(silent_transport)
        .await
        .expect_err("connect should fail");
    assert_eq!(error.to_string(), "bad initialize");
}

#[tokio::test]
async fn stateless_asks_with_server_discover_when_initialize_answered_with_stateless_revision() {
    let (client_transport, server) = create_stateless_server().await;
    set_handler(
        &server,
        "initialize",
        Arc::new(|_| {
            async {
                Ok(json!({
                    "protocolVersion": "2026-07-28",
                    "capabilities": {},
                    "serverInfo": { "name": "stateless-server", "version": "3.0.0" },
                }))
            }
            .boxed()
        }),
    );
    let client = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "1.0.0".to_string(),
        ..McpClientOptions::default()
    });
    client.connect(client_transport).await.expect("connect");
    assert_eq!(client.protocol_version().as_deref(), Some("2026-07-28"));
    assert_eq!(
        server
            .messages
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .filter_map(|m| m.get("method").and_then(Value::as_str).map(str::to_string))
            .collect::<Vec<_>>(),
        vec!["initialize", "server/discover"]
    );
    client.close().await;
}

#[tokio::test]
async fn stateless_reports_server_discover_error_when_rejection_proved_stateless_server() {
    let (client_transport, server) = create_stateless_server().await;
    set_handler(
        &server,
        "server/discover",
        Arc::new(|_| {
            async {
                Err(McpError::new(
                    -32021,
                    "Missing required client capability: elicitation",
                ))
            }
            .boxed()
        }),
    );
    let client = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "1.0.0".to_string(),
        ..McpClientOptions::default()
    });
    let error = client
        .connect(client_transport)
        .await
        .expect_err("should fail");
    assert_eq!(
        error.to_string(),
        "Missing required client capability: elicitation"
    );
}

#[tokio::test]
async fn stateless_reports_initialize_rejection_when_server_is_gone_after_it() {
    let (client_transport, server) = create_stateless_server().await;
    let close_transport = server.transport.clone();
    set_handler(
        &server,
        "server/discover",
        Arc::new(move |_| {
            let close_transport = close_transport.clone();
            async move {
                close_transport.close().await;
                std::future::pending().await
            }
            .boxed()
        }),
    );
    let client = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "1.0.0".to_string(),
        ..McpClientOptions::default()
    });
    let error = client
        .connect(client_transport)
        .await
        .expect_err("should fail with InitializeRejected");
    match error {
        McpClientError::InitializeRejected(rejected) => {
            assert_eq!(rejected.message, "Unsupported protocol version: 2025-11-25");
            assert!(matches!(
                *rejected.rejection,
                McpClientError::Mcp { code: -32022, .. }
            ));
            assert!(matches!(
                *rejected.discover_error,
                McpClientError::ConnectionClosed(_)
                    | McpClientError::Transport(pi_rs_mcp::McpTransportError::ConnectionClosed(_))
            ));
        }
        other => panic!("expected InitializeRejected, got {other:?}"),
    }
}

#[tokio::test]
async fn stateless_bounds_connect_request_with_connect_timeout_ms() {
    let (client_transport, server) = create_stateless_server().await;
    set_handler(
        &server,
        "server/discover",
        Arc::new(|_| std::future::pending().boxed()),
    );
    let client = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "1.0.0".to_string(),
        protocol: Some(pi_rs_mcp::McpProtocolMode::Stateless20260728),
        request_timeout_ms: Some(60_000),
        connect_timeout_ms: Some(20),
        ..McpClientOptions::default()
    });
    let error = client
        .connect(client_transport)
        .await
        .expect_err("should time out");
    assert_eq!(error.to_string(), "MCP request timed out after 20ms");
}

#[tokio::test]
async fn stateless_does_not_ask_with_server_discover_when_initialize_times_out() {
    let (client_transport, server) = create_server().await;
    set_handler(
        &server,
        "initialize",
        Arc::new(|_| std::future::pending().boxed()),
    );
    let client = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "1.0.0".to_string(),
        request_timeout_ms: Some(15),
        ..McpClientOptions::default()
    });
    let error = client
        .connect(client_transport)
        .await
        .expect_err("should time out");
    assert!(matches!(error, McpClientError::Timeout { .. }));
    assert_eq!(request_methods(&server), vec!["initialize"]);
}

#[tokio::test]
async fn stateless_rejects_discover_result_without_this_clients_version() {
    let (client_transport, server) = create_stateless_server().await;
    set_handler(
        &server,
        "server/discover",
        Arc::new(|_| {
            async { Ok(json!({ "supportedVersions": ["2027-01-01"], "capabilities": {} })) }.boxed()
        }),
    );
    let client = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "1.0.0".to_string(),
        protocol: Some(pi_rs_mcp::McpProtocolMode::Stateless20260728),
        ..McpClientOptions::default()
    });
    let error = client
        .connect(client_transport)
        .await
        .expect_err("unsupported discover version");
    assert_eq!(
        error.to_string(),
        "MCP server supports none of this client's protocol versions: 2027-01-01"
    );
}

#[tokio::test]
async fn stateless_answers_input_requests_and_sends_request_again_until_complete() {
    let (client, server, _sent) = connect_stateless(StatelessConnectOptions::default()).await;
    set_handler(
        &server,
        "tools/call",
        Arc::new(|request| {
            async move {
                let params = request.get("params").cloned().unwrap_or(Value::Null);
                if params.get("requestState").is_none() {
                    return Ok(json!({
                        "resultType": "input_required",
                        "inputRequests": { "roots": { "method": "roots/list" } },
                        "requestState": "state-1",
                    }));
                }
                Ok(json!({
                    "resultType": "complete",
                    "content": [{ "type": "text", "text": serde_json::to_string(&params["inputResponses"]).unwrap_or_default() }],
                }))
            }
            .boxed()
        }),
    );
    let result = client
        .call_tool(
            "needs-roots",
            Some(json!({ "a": 1 })),
            &McpRequestOptions::default(),
        )
        .await
        .expect("call_tool");
    assert_eq!(
        result.content,
        vec![json!({
            "type": "text",
            "text": serde_json::to_string(&json!({
                "roots": { "roots": [{ "uri": "file:///workspace", "name": "workspace" }] }
            }))
            .unwrap_or_default(),
        })]
    );
    let calls: Vec<Value> = requests_of(&server)
        .into_iter()
        .filter(|req| req.get("method").and_then(Value::as_str) == Some("tools/call"))
        .collect();
    assert_eq!(calls.len(), 2);
    assert_eq!(
        calls[0]["params"],
        json!({ "name": "needs-roots", "arguments": { "a": 1 }, "_meta": stateless_meta() })
    );
    assert_eq!(
        calls[1]["params"],
        json!({
            "name": "needs-roots",
            "arguments": { "a": 1 },
            "inputResponses": { "roots": { "roots": [{ "uri": "file:///workspace", "name": "workspace" }] } },
            "requestState": "state-1",
            "_meta": stateless_meta(),
        })
    );
    assert_ne!(calls[0]["id"], calls[1]["id"]);
    client.close().await;
}

#[tokio::test]
async fn stateless_fails_requests_asking_for_unsupported_input_or_never_completing() {
    let (client, server, _sent) = connect_stateless(StatelessConnectOptions::default()).await;
    set_handler(
        &server,
        "tools/call",
        Arc::new(|request| {
            async move {
                let name = request["params"]["name"].as_str().unwrap_or_default();
                if name == "form" {
                    Ok(json!({
                        "resultType": "input_required",
                        "inputRequests": { "form": { "method": "elicitation/create", "params": {} } },
                    }))
                } else {
                    Ok(json!({ "resultType": "input_required", "requestState": "again" }))
                }
            }
            .boxed()
        }),
    );
    let err = client
        .call_tool("form", None, &McpRequestOptions::default())
        .await
        .expect_err("missing handler");
    assert_eq!(
        err.to_string(),
        "MCP server asked for input this client does not provide: elicitation/create"
    );
    let err = client
        .call_tool("loop", None, &McpRequestOptions::default())
        .await
        .expect_err("loop bound");
    assert_eq!(
        err.to_string(),
        "MCP tools/call still asks for input after 16 rounds"
    );

    set_handler(
        &server,
        "tools/list",
        Arc::new(|_| {
            async { Ok(json!({ "resultType": "input_required", "requestState": "x" })) }.boxed()
        }),
    );
    let err = client
        .list_tools(&McpRequestOptions::default())
        .await
        .expect_err("tools/list cannot ask for input");
    assert_eq!(
        err.to_string(),
        "MCP tools/list result asks for input, which it may not"
    );

    set_handler(
        &server,
        "tools/list",
        Arc::new(|_| async { Ok(json!({ "resultType": "task", "tools": [] })) }.boxed()),
    );
    let err = client
        .list_tools(&McpRequestOptions::default())
        .await
        .expect_err("unknown resultType");
    assert_eq!(
        err.to_string(),
        "Unsupported MCP tools/list result type: task"
    );

    set_handler(
        &server,
        "tools/list",
        Arc::new(|_| async { Ok(json!({ "resultType": 1, "tools": [] })) }.boxed()),
    );
    let err = client
        .list_tools(&McpRequestOptions::default())
        .await
        .expect_err("non-string resultType");
    assert_eq!(err.to_string(), "Unsupported MCP tools/list result type: 1");

    set_handler(
        &server,
        "tools/call",
        Arc::new(|_| {
            async {
                Ok(json!({ "resultType": "upload_required", "uploads": [], "requestState": "s" }))
            }
            .boxed()
        }),
    );
    let err = client
        .call_tool("upload", None, &McpRequestOptions::default())
        .await
        .expect_err("unhandled extension resultType");
    assert_eq!(
        err.to_string(),
        "Unsupported MCP tools/call result type: upload_required"
    );
    client.close().await;
}

#[tokio::test]
async fn stateless_declares_extensions_and_reads_servers() {
    let mut extensions = serde_json::Map::new();
    extensions.insert(
        "io.modelcontextprotocol/files".to_string(),
        json!({ "upload": {} }),
    );
    let (client, server, _sent) = connect_stateless(StatelessConnectOptions {
        capabilities: Some(pi_rs_mcp::ClientCapabilities {
            extensions: Some(extensions.clone()),
            ..Default::default()
        }),
        ..Default::default()
    })
    .await;
    set_handler(
        &server,
        "tools/list",
        Arc::new(|_| async { Ok(json!({ "tools": [] })) }.boxed()),
    );
    client
        .list_tools(&McpRequestOptions::default())
        .await
        .expect("list_tools");
    let last = requests_of(&server).pop().expect("last request");
    assert_eq!(
        last["params"]["_meta"]["io.modelcontextprotocol/clientCapabilities"],
        json!({ "extensions": Value::Object(extensions), "roots": {} })
    );
    client.close().await;

    let (client_transport, advertising) = create_stateless_server().await;
    set_handler(
        &advertising,
        "server/discover",
        Arc::new(|_| {
            async {
                Ok(json!({
                    "supportedVersions": ["2026-07-28"],
                    "capabilities": {
                        "tools": {},
                        "extensions": { "io.modelcontextprotocol/files": { "maxInlineBytes": 1024 } }
                    }
                }))
            }
            .boxed()
        }),
    );
    let discovering = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "1.0.0".to_string(),
        protocol: Some(pi_rs_mcp::McpProtocolMode::Stateless20260728),
        ..McpClientOptions::default()
    });
    discovering
        .connect(client_transport)
        .await
        .expect("connect");
    let server_ext = discovering
        .server_capabilities()
        .and_then(|c| c.extensions)
        .expect("server extensions");
    assert_eq!(
        Value::Object(server_ext),
        json!({ "io.modelcontextprotocol/files": { "maxInlineBytes": 1024 } })
    );
    discovering.close().await;
}

#[tokio::test]
async fn stateless_answers_extension_results_with_on_extension_result_and_retries() {
    let (client, server, sent) = connect_stateless(StatelessConnectOptions::default()).await;
    set_handler(
        &server,
        "tools/list",
        Arc::new(|_| {
            async {
                Ok(json!({
                    "tools": [{
                        "name": "save",
                        "inputSchema": {
                            "type": "object",
                            "properties": { "folder": { "type": "string", "x-mcp-header": "Folder" } }
                        }
                    }]
                }))
            }
            .boxed()
        }),
    );
    client
        .list_tools(&McpRequestOptions::default())
        .await
        .expect("list_tools");
    let upload = json!({
        "resultType": "upload_required",
        "uploads": [{ "fileId": "f1" }],
        "requestState": "uploaded",
    });
    let upload_reply = upload.clone();
    set_handler(
        &server,
        "tools/call",
        Arc::new(move |request| {
            let upload_reply = upload_reply.clone();
            async move {
                let state = request["params"]
                    .get("requestState")
                    .and_then(Value::as_str);
                match state {
                    None => Ok(upload_reply),
                    Some("uploaded") => Ok(json!({
                        "resultType": "input_required",
                        "inputRequests": { "roots": { "method": "roots/list" } },
                        "requestState": "r",
                    })),
                    _ => Ok(json!({ "content": [{ "type": "text", "text": "saved" }] })),
                }
            }
            .boxed()
        }),
    );
    let args = json!({
        "folder": "docs",
        "file": { "id": "f1", "mimeType": "text/plain", "size": 3 }
    });
    let seen: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_cb = seen.clone();
    let result = client
        .call_tool(
            "save",
            Some(args.clone()),
            &McpRequestOptions {
                on_extension_result: Some(Arc::new(move |ext, _signal| {
                    let seen_cb = seen_cb.clone();
                    Box::pin(async move {
                        seen_cb
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .push(Value::Object(ext));
                        Ok(pi_rs_mcp::McpExtensionResultResponse {
                            request_state: "uploaded".to_string(),
                        })
                    })
                })),
                ..McpRequestOptions::default()
            },
        )
        .await
        .expect("call_tool with extension result");
    assert_eq!(
        result.content,
        vec![json!({ "type": "text", "text": "saved" })]
    );
    assert_eq!(
        *seen.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
        vec![upload]
    );
    let calls: Vec<Value> = requests_of(&server)
        .into_iter()
        .filter(|req| req.get("method").and_then(Value::as_str) == Some("tools/call"))
        .collect();
    assert_eq!(calls.len(), 3);
    assert_eq!(
        calls[0]["params"],
        json!({ "name": "save", "arguments": args, "_meta": stateless_meta() })
    );
    assert_eq!(
        calls[1]["params"],
        json!({ "name": "save", "arguments": args, "requestState": "uploaded", "_meta": stateless_meta() })
    );
    assert_eq!(
        calls[2]["params"],
        json!({
            "name": "save",
            "arguments": args,
            "inputResponses": { "roots": { "roots": [{ "uri": "file:///workspace", "name": "workspace" }] } },
            "requestState": "r",
            "_meta": stateless_meta(),
        })
    );
    let recorded = sent
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let last_three: Vec<_> = recorded[recorded.len() - 3..]
        .iter()
        .map(|entry| entry.headers.clone())
        .collect();
    let mut expected_header = indexmap::IndexMap::new();
    expected_header.insert("Mcp-Param-Folder".to_string(), "docs".to_string());
    assert_eq!(
        last_three,
        vec![
            Some(expected_header.clone()),
            Some(expected_header.clone()),
            Some(expected_header),
        ]
    );
    client.close().await;
}

#[tokio::test]
async fn stateless_does_not_retry_when_extension_handler_errors_or_next_attempt_times_out() {
    let (client, server, _sent) = connect_stateless(StatelessConnectOptions::default()).await;
    set_handler(
        &server,
        "tools/call",
        Arc::new(|request| {
            async move {
                if request["params"].get("requestState").is_none() {
                    Ok(json!({ "resultType": "upload_required", "uploads": [], "requestState": "s" }))
                } else {
                    std::future::pending().await
                }
            }
            .boxed()
        }),
    );
    let count_calls = || {
        requests_of(&server)
            .into_iter()
            .filter(|req| req.get("method").and_then(Value::as_str) == Some("tools/call"))
            .count()
    };
    let err = client
        .call_tool(
            "save",
            Some(json!({})),
            &McpRequestOptions {
                on_extension_result: Some(Arc::new(|_ext, _signal| {
                    Box::pin(async { Err(McpClientError::Other("upload failed".to_string())) })
                })),
                ..McpRequestOptions::default()
            },
        )
        .await
        .expect_err("handler error fails request");
    assert_eq!(err.to_string(), "upload failed");
    assert_eq!(count_calls(), 1);

    let err = client
        .call_tool(
            "save",
            Some(json!({})),
            &McpRequestOptions {
                timeout_ms: Some(25),
                on_extension_result: Some(Arc::new(|_ext, _signal| {
                    Box::pin(async {
                        Ok(pi_rs_mcp::McpExtensionResultResponse {
                            request_state: "s".to_string(),
                        })
                    })
                })),
                ..McpRequestOptions::default()
            },
        )
        .await
        .expect_err("second attempt times out");
    assert!(matches!(err, McpClientError::Timeout { .. }));
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(count_calls(), 3);
    client.close().await;
}

#[tokio::test]
async fn stateless_mirrors_x_mcp_header_arguments_and_excludes_invalid_tools() {
    let (client, server, sent) = connect_stateless(StatelessConnectOptions::default()).await;
    let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let errors_cb = errors.clone();
    client.on_error(Arc::new(move |error| {
        errors_cb
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(error.message.clone());
    }));
    set_handler(
        &server,
        "tools/list",
        Arc::new(|_| {
            async {
                Ok(json!({
                    "tools": [
                        {
                            "name": "deploy",
                            "inputSchema": {
                                "type": "object",
                                "properties": { "region": { "type": "string", "x-mcp-header": "Region" } }
                            }
                        },
                        {
                            "name": "broken",
                            "inputSchema": {
                                "type": "object",
                                "properties": { "data": { "type": "object", "x-mcp-header": "Data" } }
                            }
                        }
                    ]
                }))
            }
            .boxed()
        }),
    );
    let tools = client
        .list_tools(&McpRequestOptions::default())
        .await
        .expect("list_tools");
    assert_eq!(
        tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
        vec!["deploy"]
    );
    assert_eq!(
        *errors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
        vec![
            "Excluded MCP tool \"broken\": x-mcp-header \"Data\" must be on a string, integer, or boolean property"
        ]
    );

    set_handler(
        &server,
        "tools/call",
        Arc::new(|_| async { Ok(json!({ "content": [] })) }.boxed()),
    );
    client
        .call_tool(
            "deploy",
            Some(json!({ "region": "us-west1" })),
            &McpRequestOptions::default(),
        )
        .await
        .expect("call_tool");
    let last = sent
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .last()
        .cloned()
        .expect("recorded send");
    let mut expected_headers = indexmap::IndexMap::new();
    expected_headers.insert("Mcp-Param-Region".to_string(), "us-west1".to_string());
    assert_eq!(
        last,
        RecordedSend {
            method: "tools/call".to_string(),
            headers: Some(expected_headers),
        }
    );
    client.close().await;
}

#[tokio::test]
async fn stateless_keeps_tools_with_invalid_x_mcp_header_on_transports_without_headers() {
    let (client, server, sent) = connect_stateless(StatelessConnectOptions {
        sends_headers: Some(false),
        ..Default::default()
    })
    .await;
    set_handler(
        &server,
        "tools/list",
        Arc::new(|_| {
            async {
                Ok(json!({
                    "tools": [{
                        "name": "broken",
                        "inputSchema": {
                            "type": "object",
                            "properties": { "data": { "type": "object", "x-mcp-header": "Data" } }
                        }
                    }]
                }))
            }
            .boxed()
        }),
    );
    let tools = client
        .list_tools(&McpRequestOptions::default())
        .await
        .expect("list_tools");
    assert_eq!(
        tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
        vec!["broken"]
    );
    set_handler(
        &server,
        "tools/call",
        Arc::new(|_| async { Ok(json!({ "content": [] })) }.boxed()),
    );
    client
        .call_tool(
            "broken",
            Some(json!({ "data": {} })),
            &McpRequestOptions::default(),
        )
        .await
        .expect("call_tool");
    let last = sent
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .last()
        .cloned()
        .expect("recorded send");
    assert_eq!(
        last,
        RecordedSend {
            method: "tools/call".to_string(),
            headers: None,
        }
    );
    client.close().await;
}

#[tokio::test]
async fn stateless_pings_with_server_discover() {
    let (client, server, _sent) = connect_stateless(StatelessConnectOptions::default()).await;
    client
        .ping(&McpRequestOptions::default())
        .await
        .expect("ping");
    assert_eq!(
        request_methods(&server).last().map(String::as_str),
        Some("server/discover")
    );
    client.close().await;
}

#[tokio::test]
async fn stateless_relists_tools_and_retries_once_on_header_mismatch() {
    let (client, server, sent) = connect_stateless(StatelessConnectOptions::default()).await;
    set_handler(
        &server,
        "tools/list",
        Arc::new(|_| {
            async {
                Ok(json!({
                    "tools": [{
                        "name": "deploy",
                        "inputSchema": {
                            "type": "object",
                            "properties": { "region": { "type": "string", "x-mcp-header": "Region" } }
                        }
                    }]
                }))
            }
            .boxed()
        }),
    );
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let calls_cb = calls.clone();
    set_handler(
        &server,
        "tools/call",
        Arc::new(move |_| {
            let calls_cb = calls_cb.clone();
            async move {
                if calls_cb.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    Err(McpError::new(-32020, "Header mismatch: Mcp-Param-Region"))
                } else {
                    Ok(json!({ "content": [{ "type": "text", "text": "ok" }] }))
                }
            }
            .boxed()
        }),
    );
    let result = client
        .call_tool(
            "deploy",
            Some(json!({ "region": "eu" })),
            &McpRequestOptions::default(),
        )
        .await
        .expect("call_tool recovers on -32020");
    assert_eq!(
        result.content,
        vec![json!({ "type": "text", "text": "ok" })]
    );
    let recorded = sent
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let mut expected_headers = indexmap::IndexMap::new();
    expected_headers.insert("Mcp-Param-Region".to_string(), "eu".to_string());
    assert_eq!(
        &recorded[recorded.len() - 3..],
        &[
            RecordedSend {
                method: "tools/call".to_string(),
                headers: None,
            },
            RecordedSend {
                method: "tools/list".to_string(),
                headers: None,
            },
            RecordedSend {
                method: "tools/call".to_string(),
                headers: Some(expected_headers),
            },
        ]
    );

    set_handler(
        &server,
        "tools/call",
        Arc::new(|_| async { Err(McpError::new(-32020, "Header mismatch")) }.boxed()),
    );
    let err = client
        .call_tool(
            "deploy",
            Some(json!({ "region": "eu" })),
            &McpRequestOptions::default(),
        )
        .await
        .expect_err("only retries once");
    assert_eq!(err.to_string(), "Header mismatch");
    client.close().await;
}

async fn listening_stateless(
    agreed: Value,
) -> (McpClient, Arc<TestServer>, Arc<Mutex<Vec<Value>>>) {
    let (client, server, _sent) = connect_stateless(StatelessConnectOptions::default()).await;
    let listens: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let listens_cb = listens.clone();
    let transport = server.transport.clone();
    set_handler(
        &server,
        "subscriptions/listen",
        Arc::new(move |request| {
            let listens_cb = listens_cb.clone();
            let transport = transport.clone();
            let agreed = agreed.clone();
            async move {
                listens_cb
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push(request.clone());
                let ack = json!({
                    "jsonrpc": "2.0",
                    "method": "notifications/subscriptions/acknowledged",
                    "params": {
                        "_meta": { "io.modelcontextprotocol/subscriptionId": request["id"] },
                        "notifications": agreed,
                    }
                });
                let _ = transport
                    .send(
                        &parse_message(&ack),
                        &pi_rs_mcp::McpTransportSendOptions::default(),
                    )
                    .await;
                std::future::pending().await
            }
            .boxed()
        }),
    );
    (client, server, listens)
}

#[tokio::test]
async fn stateless_subscription_opens_delivers_notifications_and_ends_on_close() {
    let (client, server, listens) =
        listening_stateless(json!({ "toolsListChanged": true, "bogus": 1 })).await;
    let changed: Arc<Mutex<Vec<Option<Value>>>> = Arc::new(Mutex::new(Vec::new()));
    let changed_cb = changed.clone();
    client.on_notification(
        "notifications/tools/list_changed",
        Arc::new(move |params| {
            changed_cb
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(params.cloned());
        }),
    );
    let subscription = client
        .listen(
            pi_rs_mcp::SubscriptionFilter {
                tools_list_changed: Some(true),
                prompts_list_changed: Some(true),
                ..Default::default()
            },
            &pi_rs_mcp::McpListenOptions::default(),
        )
        .await
        .expect("listen");
    assert_eq!(
        subscription.notifications,
        pi_rs_mcp::SubscriptionFilter {
            tools_list_changed: Some(true),
            ..Default::default()
        }
    );
    let listen_req = listens
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())[0]
        .clone();
    assert_eq!(
        listen_req["params"],
        json!({
            "notifications": { "toolsListChanged": true, "promptsListChanged": true },
            "_meta": stateless_meta(),
        })
    );

    let meta = json!({ "io.modelcontextprotocol/subscriptionId": listen_req["id"] });
    server
        .transport
        .send(
            &parse_message(&json!({
                "jsonrpc": "2.0",
                "method": "notifications/tools/list_changed",
                "params": { "_meta": meta },
            })),
            &pi_rs_mcp::McpTransportSendOptions::default(),
        )
        .await
        .expect("send notification");
    for _ in 0..50 {
        if !changed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_empty()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(
        *changed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
        vec![Some(json!({ "_meta": meta }))]
    );

    subscription.close();
    subscription
        .closed()
        .await
        .expect("closed resolves cleanly");
    for _ in 0..50 {
        let has_cancel = server
            .messages
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .any(|m| {
                m.get("method").and_then(Value::as_str) == Some("notifications/cancelled")
                    && m.get("params").and_then(|p| p.get("requestId")) == Some(&listen_req["id"])
            });
        if has_cancel {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(
        server
            .messages
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .any(|m| {
                m.get("method").and_then(Value::as_str) == Some("notifications/cancelled")
                    && m.get("params").and_then(|p| p.get("requestId")) == Some(&listen_req["id"])
            })
    );
    client.close().await;
}

#[tokio::test]
async fn stateless_subscription_ends_when_server_ends_with_result_or_cancelled() {
    let (client, server, listens) = listening_stateless(json!({ "toolsListChanged": true })).await;
    let first = client
        .listen(
            pi_rs_mcp::SubscriptionFilter {
                tools_list_changed: Some(true),
                ..Default::default()
            },
            &pi_rs_mcp::McpListenOptions::default(),
        )
        .await
        .expect("first listen");
    let first_id = listens
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())[0]["id"]
        .clone();
    server
        .transport
        .send(
            &parse_message(&json!({
                "jsonrpc": "2.0",
                "id": first_id,
                "result": { "resultType": "complete" }
            })),
            &pi_rs_mcp::McpTransportSendOptions::default(),
        )
        .await
        .expect("send result");
    first.closed().await.expect("first closed cleanly");

    let second = client
        .listen(
            pi_rs_mcp::SubscriptionFilter {
                tools_list_changed: Some(true),
                ..Default::default()
            },
            &pi_rs_mcp::McpListenOptions::default(),
        )
        .await
        .expect("second listen");
    let second_id = listens
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())[1]["id"]
        .clone();
    server
        .transport
        .send(
            &parse_message(&json!({
                "jsonrpc": "2.0",
                "method": "notifications/cancelled",
                "params": { "requestId": second_id, "reason": "shutdown" }
            })),
            &pi_rs_mcp::McpTransportSendOptions::default(),
        )
        .await
        .expect("send cancelled");
    second.closed().await.expect("second closed cleanly");
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert!(
        !server
            .messages
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .any(|m| {
                m.get("method").and_then(Value::as_str) == Some("notifications/cancelled")
                    && m.get("params").and_then(|p| p.get("requestId")) == Some(&second_id)
            })
    );
    client.close().await;
}

#[tokio::test]
async fn stateless_subscription_fails_when_ended_before_ack_or_connection_closes() {
    let (client, server, _sent) = connect_stateless(StatelessConnectOptions::default()).await;
    set_handler(
        &server,
        "subscriptions/listen",
        Arc::new(|_| async { Ok(json!({ "resultType": "complete" })) }.boxed()),
    );
    let err = match client
        .listen(
            pi_rs_mcp::SubscriptionFilter {
                tools_list_changed: Some(true),
                ..Default::default()
            },
            &pi_rs_mcp::McpListenOptions::default(),
        )
        .await
    {
        Ok(_) => panic!("expected early end error"),
        Err(error) => error,
    };
    assert_eq!(
        err.to_string(),
        "MCP subscription ended before the server acknowledged it"
    );
    client.close().await;

    let (open_client, open_server, _listens) =
        listening_stateless(json!({ "toolsListChanged": true })).await;
    let subscription = open_client
        .listen(
            pi_rs_mcp::SubscriptionFilter {
                tools_list_changed: Some(true),
                ..Default::default()
            },
            &pi_rs_mcp::McpListenOptions::default(),
        )
        .await
        .expect("listen");
    open_server.transport.close().await;
    let err = subscription
        .closed()
        .await
        .expect_err("connection close fails closed()");
    assert!(err.to_string().contains("MCP connection closed"));
}

#[tokio::test]
async fn stateless_subscription_is_only_for_stateless_servers() {
    let (client_transport, _server) = create_server().await;
    let client = McpClient::new(McpClientOptions {
        name: "test-client".to_string(),
        version: "1.0.0".to_string(),
        ..McpClientOptions::default()
    });
    client.connect(client_transport).await.expect("connect");
    let err = match client
        .listen(
            pi_rs_mcp::SubscriptionFilter {
                tools_list_changed: Some(true),
                ..Default::default()
            },
            &pi_rs_mcp::McpListenOptions::default(),
        )
        .await
    {
        Ok(_) => panic!("expected legacy rejection"),
        Err(error) => error,
    };
    assert_eq!(
        err.to_string(),
        "subscriptions/listen needs a server on the stateless revision"
    );
    client.close().await;
}
