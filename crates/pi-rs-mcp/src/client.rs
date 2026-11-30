//! The MCP client (`packages/mcp/src/client.ts`): a transport-neutral JSON-RPC client that owns
//! request correlation, initialization, timeouts, cancellation, server requests, and the
//! protocol-level helpers over any [`McpTransport`].

use std::future::Future;
use std::pin::Pin;
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, AtomicI64, Ordering as AtomicOrdering},
};
use std::time::Duration;

use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use tokio::sync::{Notify, oneshot, watch};

use crate::abort::{AbortController, AbortSignal};
use crate::protocol::{
    CallToolResult, ClientCapabilities, HEADER_MISMATCH_ERROR_CODE, Implementation,
    InitializeResult, InputRequest, JsonRpcId, JsonRpcMessage, JsonRpcRequest, JsonRpcResponse,
    LATEST_PROTOCOL_VERSION, LoggingLevel, McpError, McpErrorEvent, McpProtocolMode,
    McpTransportError, ProgressNotification, ReadResourceResult, Resource, ResourceTemplate, Root,
    STATELESS_ERROR_CODES, STATELESS_PROTOCOL_VERSION, ServerCapabilities, StatelessRequestMeta,
    StatelessResult, SubscriptionFilter, Tool, ToolHeaderBinding, ToolHeaderBindings,
    is_json_rpc_id, is_object, is_supported_protocol_version, json_rpc_error_codes,
    normalize_own_request_id, read_stateless_result, read_subscription_filter, subscription_id_of,
    tool_header_bindings, tool_param_headers, validate_discover_result, with_stateless_meta,
};
use crate::transports::{McpTransport, McpTransportSendOptions, json_rpc_error_in};

const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 30_000;
const MAX_LIST_PAGES: u32 = 1_000;
/// Bounds `server/discover` after a rejected `initialize`. The server already answered once, so a
/// stateless server answers quickly; a legacy server that ignores the request must not hold up the
/// error.
const DISCOVER_AFTER_INITIALIZE_TIMEOUT_MS: u64 = 10_000;
/// Rounds of input a server may ask for before one request completes. Servers may ask again until
/// they have what they need; this bounds a server that never does.
const MAX_INPUT_ROUNDS: usize = 16;

fn is_input_method(method: &str) -> bool {
    matches!(method, "tools/call" | "resources/read" | "prompts/get")
}

/// The connection's lifecycle state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClientState {
    #[default]
    Idle,
    Connecting,
    Connected,
    Closed,
}

impl ClientState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Connecting => "connecting",
            Self::Connected => "connected",
            Self::Closed => "closed",
        }
    }
}

/// Options of [`McpClient`].
#[derive(Clone, Default)]
pub struct McpClientOptions {
    pub name: String,
    pub version: String,
    pub title: Option<String>,
    /// Declared in `initialize`; extended with `roots` when `roots` are given.
    pub capabilities: Option<ClientCapabilities>,
    /// Version the `initialize` handshake asks for. Default: [`LATEST_PROTOCOL_VERSION`].
    pub protocol_version: Option<String>,
    /// How the protocol is picked (see [`McpProtocolMode`]). Default: `Auto`.
    pub protocol: Option<McpProtocolMode>,
    /// Servers on the stateless revision send log messages (`notifications/message`) only for
    /// requests that name a level, so every such request names this one. Without it, they send
    /// none.
    pub log_level: Option<LoggingLevel>,
    /// Per-request timeout in milliseconds. Default: 30000.
    pub request_timeout_ms: Option<u64>,
    /// Timeout of the request that opens the connection (`initialize` or `server/discover`).
    /// Default: `request_timeout_ms`.
    pub connect_timeout_ms: Option<u64>,
    /// The roots this client reports to `roots/list` requests: a fixed list, or a provider that
    /// may answer differently each time.
    pub roots: Option<Roots>,
}

/// A provider that may answer a `roots/list` request differently each time.
type RootsProvider = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Vec<Root>> + Send>> + Send + Sync>;

/// The roots a client serves: fixed, or provided on demand.
#[derive(Clone)]
pub enum Roots {
    Fixed(Vec<Root>),
    Provider(RootsProvider),
}

/// The continuation state an [`McpExtensionResultHandler`] returns for sending the request again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpExtensionResultResponse {
    pub request_state: String,
}

/// Answers a result whose `resultType` an MCP extension defines (`upload_required`, say) and
/// returns the `requestState` to send the request again with. Returning an error fails the request
/// without sending it again.
pub type McpExtensionResultHandler = Arc<
    dyn Fn(
            Map<String, Value>,
            AbortSignal,
        ) -> Pin<
            Box<dyn Future<Output = Result<McpExtensionResultResponse, McpClientError>> + Send>,
        > + Send
        + Sync,
>;

/// Options of one request: cancellation, timeout, progress, and extension result handling.
#[derive(Clone, Default)]
pub struct McpRequestOptions {
    pub signal: Option<AbortSignal>,
    pub timeout_ms: Option<u64>,
    pub on_progress: Option<ProgressCallback>,
    pub on_extension_result: Option<McpExtensionResultHandler>,
}

/// Options of [`McpClient::listen`].
#[derive(Clone, Default)]
pub struct McpListenOptions {
    pub signal: Option<AbortSignal>,
}

/// An open `subscriptions/listen` stream of a server on the stateless revision.
pub struct McpSubscription {
    /// The notification types the server agreed to send.
    pub notifications: SubscriptionFilter,
    controller: AbortController,
    closed: watch::Receiver<Option<Result<(), McpClientError>>>,
}

impl McpSubscription {
    /// Settles when the subscription ends: returns `Ok(())` when the server ended it or
    /// [`close`](Self::close) was called, `Err` when the connection or the stream failed.
    pub async fn closed(&self) -> Result<(), McpClientError> {
        let mut rx = self.closed.clone();
        wait_subscription_closed(&mut rx).await
    }

    /// Ends the subscription.
    pub fn close(&self) {
        self.controller.abort(None);
    }
}

/// `connect()` failed after the server rejected `initialize`: `server/discover` on the same
/// connection failed too. Some stdio servers that only speak the stateless revision exit after
/// rejecting `initialize`, or refuse it on a process that saw `initialize`; a new process
/// connected with `protocol: Some(McpProtocolMode::Stateless20260728)` may still work.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct McpInitializeRejectedError {
    pub message: String,
    /// The server's answer to `initialize`.
    pub rejection: Box<McpClientError>,
    /// Why `server/discover` failed.
    pub discover_error: Box<McpClientError>,
}

/// Receives `notifications/progress` updates of a request.
pub type ProgressCallback = Arc<dyn Fn(&ProgressNotification) + Send + Sync>;
/// Receives notifications by method, with the notification's `params` (`None` when absent).
pub type NotificationListener = Arc<dyn Fn(Option<&Value>) + Send + Sync>;
/// Receives client errors, like upstream's `onError` listeners.
pub type ErrorListener = Arc<dyn Fn(&McpErrorEvent) + Send + Sync>;
/// Called once when the connection closes, however it closed.
pub type CloseListener = Arc<dyn Fn() + Send + Sync>;

/// Serves a server request: the `params`, and the signal that aborts when the server cancels.
/// Returns the response's `result`, or the error to answer with.
pub type RequestHandler = Arc<
    dyn Fn(
            Option<Value>,
            AbortSignal,
        ) -> Pin<Box<dyn Future<Output = Result<Value, RequestHandlerError>> + Send>>
        + Send
        + Sync,
>;

/// The error a request handler answers with: a JSON-RPC error, or any other failure, which the
/// client answers as `internalError` with the failure's message.
#[derive(Debug, Clone)]
pub enum RequestHandlerError {
    Mcp(McpError),
    Message(String),
}

/// The failure a request or the connection setup reports, mirroring the error classes upstream
/// rejects with.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum McpClientError {
    /// `McpError`: the server or the protocol rejected the request.
    #[error("{message}")]
    Mcp {
        code: i64,
        message: String,
        data: Option<Value>,
    },
    /// `McpTimeoutError`.
    #[error("MCP request timed out after {timeout_ms}ms")]
    Timeout { timeout_ms: u64 },
    /// `McpAbortError`.
    #[error("MCP request aborted")]
    Aborted,
    /// `McpConnectionClosedError`.
    #[error("{0}")]
    ConnectionClosed(String),
    /// `McpInitializeRejectedError`: `initialize` was rejected and `server/discover` failed too.
    #[error("{0}")]
    InitializeRejected(Box<McpInitializeRejectedError>),
    /// A transport error: HTTP failures, authorization, session expiry, or a plain message.
    #[error("{0}")]
    Transport(#[from] McpTransportError),
    /// A plain `Error`, by its message.
    #[error("{0}")]
    Other(String),
}

impl From<McpError> for McpClientError {
    fn from(error: McpError) -> Self {
        Self::Mcp {
            code: error.code,
            message: error.message,
            data: error.data,
        }
    }
}

/// A transport-neutral JSON-RPC MCP client (tools, resources, prompts, OAuth-agnostic).
#[derive(Clone)]
pub struct McpClient {
    shared: Arc<ClientShared>,
}

struct ClientShared {
    options: McpClientOptions,
    state: Mutex<ClientState>,
    transport: Mutex<Option<Arc<dyn McpTransport>>>,
    /// The client's own transport subscriptions, disposed on close.
    disposers: Mutex<Vec<crate::transports::Subscription>>,
    next_request_id: AtomicI64,
    inner: Mutex<ClientInner>,
    protocol_version: Mutex<Option<String>>,
    server_info: Mutex<Option<Implementation>>,
    server_capabilities: Mutex<Option<ServerCapabilities>>,
    instructions: Mutex<Option<String>>,
    /// Whether the connection speaks the stateless revision: every request carries `meta`.
    stateless: AtomicBool,
    meta: StatelessRequestMeta,
    /// `Mcp-Param-*` bindings of the tools last listed, for servers on the stateless revision.
    tool_headers: Mutex<IndexMap<String, Vec<ToolHeaderBinding>>>,
    /// The client's own handle, for tasks and listeners it spawns.
    weak: Mutex<Option<Weak<ClientShared>>>,
}

#[derive(Default)]
struct ClientInner {
    pending: IndexMap<JsonRpcId, PendingEntry>,
    progress_requests: IndexMap<JsonRpcId, JsonRpcId>,
    subscriptions: IndexMap<JsonRpcId, SubscriptionEntry>,
    incoming: IndexMap<JsonRpcId, AbortSignal>,
    request_handlers: IndexMap<String, (u64, RequestHandler)>,
    notification_listeners: IndexMap<String, IndexMap<u64, NotificationListener>>,
    error_listeners: IndexMap<u64, ErrorListener>,
    close_listeners: IndexMap<u64, CloseListener>,
    next_listener_id: u64,
}

struct SubscriptionEntry {
    ack_tx: Option<oneshot::Sender<SubscriptionFilter>>,
    ended_by_server: Arc<AtomicBool>,
}

struct PendingEntry {
    resolve: oneshot::Sender<Result<Value, McpClientError>>,
    progress_token: Option<JsonRpcId>,
    on_progress: Option<ProgressCallback>,
    /// Fired when progress renews the timeout.
    renew: Arc<Notify>,
    /// Aborted when the request settles, so the transport does not dispatch (or retry) it
    /// afterwards.
    send_abort: AbortSignal,
}

type OnRequestId = Box<dyn FnOnce(&JsonRpcId) + Send>;

#[derive(Default)]
struct RequestSend {
    headers: Option<IndexMap<String, String>>,
    infinite_timeout: bool,
    on_id: Option<OnRequestId>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RejectionKind {
    Stateless,
    Unknown,
}

enum InitError {
    StatelessAnswer,
    Client(McpClientError),
}

impl McpClient {
    pub fn new(options: McpClientOptions) -> Self {
        let mut capabilities = options.capabilities.clone().unwrap_or_default();
        if options.roots.is_some() && capabilities.roots.is_none() {
            capabilities.roots = Some(crate::protocol::RootsCapability::default());
        }
        let client_info = Implementation {
            name: options.name.clone(),
            version: options.version.clone(),
            title: options.title.clone(),
            extra: Map::new(),
        };
        let meta = StatelessRequestMeta {
            protocol_version: STATELESS_PROTOCOL_VERSION.to_string(),
            client_info,
            client_capabilities: capabilities,
            log_level: options.log_level,
        };
        let shared = Arc::new(ClientShared {
            options: options.clone(),
            state: Mutex::new(ClientState::Idle),
            transport: Mutex::new(None),
            disposers: Mutex::new(Vec::new()),
            next_request_id: AtomicI64::new(1),
            inner: Mutex::new(ClientInner::default()),
            protocol_version: Mutex::new(None),
            server_info: Mutex::new(None),
            server_capabilities: Mutex::new(None),
            instructions: Mutex::new(None),
            stateless: AtomicBool::new(false),
            meta,
            tool_headers: Mutex::new(IndexMap::new()),
            weak: Mutex::new(None),
        });
        {
            let mut inner = shared
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            inner.request_handlers.insert(
                "ping".to_string(),
                (
                    0,
                    Arc::new(|_params, _signal| Box::pin(async { Ok(json!({})) })),
                ),
            );
            if let Some(roots) = &shared.options.roots {
                let roots = roots.clone();
                let roots: Roots = roots;
                inner.request_handlers.insert(
                    "roots/list".to_string(),
                    (
                        0,
                        Arc::new(move |_params, _signal| {
                            let roots = roots.clone();
                            Box::pin(async move {
                                let list = match &roots {
                                    Roots::Fixed(list) => list.clone(),
                                    Roots::Provider(provide) => provide().await,
                                };
                                Ok(json!({ "roots": list }))
                            })
                        }),
                    ),
                );
            }
        }
        *shared
            .weak
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Arc::downgrade(&shared));
        Self { shared }
    }

    fn weak(&self) -> Weak<ClientShared> {
        self.shared
            .weak
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .unwrap_or_default()
    }

    /// The connection's state.
    pub fn connection_state(&self) -> ClientState {
        *self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The server's `name`/`version` from `initialize`.
    pub fn server_info(&self) -> Option<Implementation> {
        self.shared
            .server_info
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// The capabilities the server declared.
    pub fn server_capabilities(&self) -> Option<ServerCapabilities> {
        self.shared
            .server_capabilities
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// The instructions the server sent in `initialize`.
    pub fn instructions(&self) -> Option<String> {
        self.shared
            .instructions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// The protocol version the server selected.
    pub fn protocol_version(&self) -> Option<String> {
        self.shared
            .protocol_version
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Initializes the connection over `transport` before exposing server information.
    pub async fn connect(
        &self,
        transport: Arc<dyn McpTransport>,
    ) -> Result<InitializeResult, McpClientError> {
        {
            let mut state = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if *state != ClientState::Idle {
                return Err(McpClientError::Other(format!(
                    "Cannot connect MCP client in {} state",
                    state.as_str()
                )));
            }
            *state = ClientState::Connecting;
        }
        *self
            .shared
            .transport
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(transport.clone());

        let weak = self.weak();
        let message_listener: crate::transports::McpTransportMessageListener =
            Arc::new(move |message| {
                if let Some(shared) = weak.upgrade() {
                    handle_message(&shared, message);
                }
            });
        let weak = self.weak();
        let error_listener: crate::transports::McpTransportErrorListener = Arc::new(move |error| {
            if let Some(shared) = weak.upgrade() {
                emit_error(&shared, error.clone());
            }
        });
        let weak = self.weak();
        let close_listener: crate::transports::McpTransportCloseListener = Arc::new(move || {
            if let Some(shared) = weak.upgrade() {
                mark_closed(&shared, "MCP connection closed");
            }
        });
        {
            let mut disposers = self
                .shared
                .disposers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            // Transport errors are reported only. Pending requests fail when the transport closes.
            disposers.push(transport.on_message(message_listener));
            disposers.push(transport.on_error(error_listener));
            disposers.push(transport.on_close(close_listener));
        }

        let result = async {
            transport.start().await.map_err(McpClientError::Transport)?;
            let result = if self.shared.options.protocol == Some(McpProtocolMode::Stateless20260728)
            {
                self.discover(&transport, self.connect_timeout_ms()).await?
            } else {
                self.initialize_or_discover(&transport).await?
            };
            *self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = ClientState::Connected;
            Ok(result)
        }
        .await;

        match result {
            Ok(result) => Ok(result),
            Err(error) => {
                self.close().await;
                Err(error)
            }
        }
    }

    fn is_stateless(&self) -> bool {
        self.shared.stateless.load(AtomicOrdering::SeqCst)
    }

    fn request_timeout_ms(&self) -> u64 {
        self.shared
            .options
            .request_timeout_ms
            .unwrap_or(DEFAULT_REQUEST_TIMEOUT_MS)
    }

    fn connect_timeout_ms(&self) -> u64 {
        self.shared
            .options
            .connect_timeout_ms
            .unwrap_or_else(|| self.request_timeout_ms())
    }

    /// `initialize` first, so servers of every earlier revision see what they always saw. Only a
    /// server that rejects it is asked with `server/discover`. When that fails too, the error is
    /// an [`McpInitializeRejectedError`] with the rejection's message, or with the message of
    /// `server/discover` when the rejection proved a stateless server that is still there. Such a
    /// server failing `server/discover` without answering it (sign-in required, say) fails with
    /// that error.
    async fn initialize_or_discover(
        &self,
        transport: &Arc<dyn McpTransport>,
    ) -> Result<InitializeResult, McpClientError> {
        let (rejection, rejection_error, timeout_ms) = match self.initialize(transport).await {
            Ok(result) => return Ok(result),
            Err(InitError::StatelessAnswer) => (
                RejectionKind::Stateless,
                McpClientError::Other(
                    "MCP server answered initialize with the stateless protocol revision"
                        .to_string(),
                ),
                self.connect_timeout_ms(),
            ),
            Err(InitError::Client(error)) => {
                let Some(rejection) = initialize_rejection(&error) else {
                    return Err(error);
                };
                let timeout_ms = match rejection {
                    RejectionKind::Stateless => self.connect_timeout_ms(),
                    RejectionKind::Unknown => self
                        .connect_timeout_ms()
                        .min(DISCOVER_AFTER_INITIALIZE_TIMEOUT_MS),
                };
                (rejection, error, timeout_ms)
            }
        };
        match self.discover(transport, timeout_ms).await {
            Ok(result) => Ok(result),
            Err(discover_error) => {
                let answered = matches!(discover_error, McpClientError::Mcp { .. });
                if rejection == RejectionKind::Stateless
                    && !answered
                    && !is_connection_lost(&discover_error)
                {
                    return Err(discover_error);
                }
                let message = if rejection == RejectionKind::Stateless && answered {
                    discover_error.to_string()
                } else {
                    rejection_error.to_string()
                };
                Err(McpClientError::InitializeRejected(Box::new(
                    McpInitializeRejectedError {
                        message,
                        rejection: Box::new(rejection_error),
                        discover_error: Box::new(discover_error),
                    },
                )))
            }
        }
    }

    async fn initialize(
        &self,
        transport: &Arc<dyn McpTransport>,
    ) -> Result<InitializeResult, InitError> {
        let params = serde_json::to_value(crate::protocol::InitializeParams {
            protocol_version: self
                .shared
                .options
                .protocol_version
                .clone()
                .unwrap_or_else(|| LATEST_PROTOCOL_VERSION.to_string()),
            capabilities: self.shared.meta.client_capabilities.clone(),
            client_info: self.shared.meta.client_info.clone(),
        })
        .map_err(|error| InitError::Client(McpClientError::Other(error.to_string())))?;
        let options = McpRequestOptions {
            timeout_ms: Some(self.connect_timeout_ms()),
            ..McpRequestOptions::default()
        };
        let initialized = self
            .request_internal(
                "initialize",
                Some(params),
                &options,
                true,
                RequestSend::default(),
            )
            .await
            .map_err(InitError::Client)?;
        let result = validate_initialize_result(&initialized).map_err(InitError::Client)?;
        if result.protocol_version == STATELESS_PROTOCOL_VERSION {
            return Err(InitError::StatelessAnswer);
        }
        if !is_supported_protocol_version(&result.protocol_version) {
            return Err(InitError::Client(McpClientError::Other(format!(
                "MCP server selected unsupported protocol version {}",
                result.protocol_version
            ))));
        }
        *self
            .shared
            .protocol_version
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some(result.protocol_version.clone());
        *self
            .shared
            .server_info
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(result.server_info.clone());
        *self
            .shared
            .server_capabilities
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(result.capabilities.clone());
        *self
            .shared
            .instructions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = result.instructions.clone();
        transport.set_protocol_version(&result.protocol_version);
        self.notify_internal("notifications/initialized", None, true)
            .await
            .map_err(InitError::Client)?;
        Ok(result)
    }

    /// Speak the stateless revision: no handshake, `server/discover` tells what the server offers.
    async fn discover(
        &self,
        transport: &Arc<dyn McpTransport>,
        timeout_ms: u64,
    ) -> Result<InitializeResult, McpClientError> {
        self.shared.stateless.store(true, AtomicOrdering::SeqCst);
        transport.set_protocol_version(STATELESS_PROTOCOL_VERSION);
        let options = McpRequestOptions {
            timeout_ms: Some(timeout_ms),
            ..McpRequestOptions::default()
        };
        let raw = self
            .request_internal(
                "server/discover",
                None,
                &options,
                true,
                RequestSend::default(),
            )
            .await?;
        let (result, server_info) = validate_discover_result(&raw)?;
        if !result
            .supported_versions
            .iter()
            .any(|version| version == STATELESS_PROTOCOL_VERSION)
        {
            return Err(McpClientError::Other(format!(
                "MCP server supports none of this client's protocol versions: {}",
                result.supported_versions.join(",")
            )));
        }
        *self
            .shared
            .protocol_version
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some(STATELESS_PROTOCOL_VERSION.to_string());
        *self
            .shared
            .server_info
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = server_info.clone();
        *self
            .shared
            .server_capabilities
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(result.capabilities.clone());
        *self
            .shared
            .instructions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = result.instructions.clone();
        Ok(InitializeResult {
            protocol_version: STATELESS_PROTOCOL_VERSION.to_string(),
            capabilities: result.capabilities,
            server_info: server_info.unwrap_or_else(|| Implementation::new("", "")),
            instructions: result.instructions,
            extra: Map::new(),
        })
    }

    /// Sends a request and answers with its raw `result`.
    pub async fn request(
        &self,
        method: &str,
        params: Option<Value>,
        options: &McpRequestOptions,
    ) -> Result<Value, McpClientError> {
        self.request_connected(method, params, options, None).await
    }

    /// Sends a notification.
    pub async fn notify(&self, method: &str, params: Option<Value>) -> Result<(), McpClientError> {
        self.notify_internal(method, params, false).await
    }

    /// Serves a server request `method` with `handler`. Dropping the returned subscription removes
    /// it again.
    pub fn set_request_handler(
        &self,
        method: &str,
        handler: RequestHandler,
    ) -> crate::transports::Subscription {
        let mut inner = self
            .shared
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let id = inner.next_listener_id;
        inner.next_listener_id += 1;
        inner
            .request_handlers
            .insert(method.to_string(), (id, handler));
        let method = method.to_string();
        let shared = Arc::downgrade(&self.shared);
        crate::transports::Subscription::new(move || {
            if let Some(shared) = shared.upgrade() {
                let mut inner = shared
                    .inner
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if inner
                    .request_handlers
                    .get(&method)
                    .is_some_and(|(current, _)| *current == id)
                {
                    inner.request_handlers.shift_remove(&method);
                }
            }
        })
    }

    /// Listens for `method` notifications. Dropping the returned subscription removes it again.
    pub fn on_notification(
        &self,
        method: &str,
        listener: NotificationListener,
    ) -> crate::transports::Subscription {
        let mut inner = self
            .shared
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let id = inner.next_listener_id;
        inner.next_listener_id += 1;
        inner
            .notification_listeners
            .entry(method.to_string())
            .or_default()
            .insert(id, listener);
        let method = method.to_string();
        let shared = Arc::downgrade(&self.shared);
        crate::transports::Subscription::new(move || {
            if let Some(shared) = shared.upgrade() {
                let mut inner = shared
                    .inner
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(listeners) = inner.notification_listeners.get_mut(&method) {
                    listeners.shift_remove(&id);
                    if listeners.is_empty() {
                        inner.notification_listeners.shift_remove(&method);
                    }
                }
            }
        })
    }

    /// Listens for client errors. Dropping the returned subscription removes it again.
    pub fn on_error(&self, listener: ErrorListener) -> crate::transports::Subscription {
        let mut inner = self
            .shared
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let id = inner.next_listener_id;
        inner.next_listener_id += 1;
        inner.error_listeners.insert(id, listener);
        let shared = Arc::downgrade(&self.shared);
        crate::transports::Subscription::new(move || {
            if let Some(shared) = shared.upgrade() {
                shared
                    .inner
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .error_listeners
                    .shift_remove(&id);
            }
        })
    }

    /// Called once when the connection closes, whether the transport dropped or `close` was
    /// called. Dropping the returned subscription removes it again.
    pub fn on_close(&self, listener: CloseListener) -> crate::transports::Subscription {
        let mut inner = self
            .shared
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let id = inner.next_listener_id;
        inner.next_listener_id += 1;
        inner.close_listeners.insert(id, listener);
        let shared = Arc::downgrade(&self.shared);
        crate::transports::Subscription::new(move || {
            if let Some(shared) = shared.upgrade() {
                shared
                    .inner
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .close_listeners
                    .shift_remove(&id);
            }
        })
    }

    /// Check that the server answers: `ping`, or `server/discover` on the stateless revision,
    /// which has no `ping`.
    pub async fn ping(&self, options: &McpRequestOptions) -> Result<(), McpClientError> {
        let method = if self.is_stateless() {
            "server/discover"
        } else {
            "ping"
        };
        self.request(method, None, options).await.map(|_| ())
    }

    /// Every tool, following `nextCursor` through all pages. On the stateless revision over HTTP,
    /// tools whose `x-mcp-header` annotations are invalid are left out and reported through
    /// `on_error`.
    pub async fn list_tools(
        &self,
        options: &McpRequestOptions,
    ) -> Result<Vec<Tool>, McpClientError> {
        let items = self
            .list_all("tools/list", "tools", is_tool_entry, options)
            .await?;
        let tools: Vec<Tool> = items
            .into_iter()
            .filter_map(|item| serde_json::from_value(item).ok())
            .collect();
        let sends_headers = self
            .shared
            .transport
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|transport| transport.sends_headers());
        if !self.is_stateless() || !sends_headers {
            return Ok(tools);
        }
        let mut kept = Vec::with_capacity(tools.len());
        let mut headers = IndexMap::new();
        for tool in tools {
            match tool_header_bindings(&tool.input_schema) {
                ToolHeaderBindings::Invalid(reason) => {
                    emit_error(
                        &self.shared,
                        McpErrorEvent::message(format!(
                            "Excluded MCP tool \"{}\": {reason}",
                            tool.name
                        )),
                    );
                }
                ToolHeaderBindings::Valid(bindings) => {
                    if !bindings.is_empty() {
                        headers.insert(tool.name.clone(), bindings);
                    }
                    kept.push(tool);
                }
            }
        }
        *self
            .shared
            .tool_headers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = headers;
        Ok(kept)
    }

    /// Every resource, following `nextCursor` through all pages.
    pub async fn list_resources(
        &self,
        options: &McpRequestOptions,
    ) -> Result<Vec<Resource>, McpClientError> {
        let items = self
            .list_all("resources/list", "resources", is_resource_entry, options)
            .await?;
        Ok(items.iter().filter_map(to_resource).collect())
    }

    /// One page of resources, starting at `cursor`.
    pub async fn list_resources_page(
        &self,
        cursor: Option<&str>,
        options: &McpRequestOptions,
    ) -> Result<crate::protocol::ListResourcesResult, McpClientError> {
        let (items, next_cursor) = self
            .list_page(
                "resources/list",
                "resources",
                is_resource_entry,
                cursor,
                options,
            )
            .await?;
        Ok(crate::protocol::ListResourcesResult {
            resources: items.iter().filter_map(to_resource).collect(),
            next_cursor,
            meta: None,
        })
    }

    /// Every resource template, following `nextCursor` through all pages.
    pub async fn list_resource_templates(
        &self,
        options: &McpRequestOptions,
    ) -> Result<Vec<ResourceTemplate>, McpClientError> {
        let items = self
            .list_all(
                "resources/templates/list",
                "resourceTemplates",
                is_resource_template_entry,
                options,
            )
            .await?;
        Ok(items.iter().filter_map(to_resource_template).collect())
    }

    /// One page of resource templates, starting at `cursor`.
    pub async fn list_resource_templates_page(
        &self,
        cursor: Option<&str>,
        options: &McpRequestOptions,
    ) -> Result<crate::protocol::ListResourceTemplatesResult, McpClientError> {
        let (items, next_cursor) = self
            .list_page(
                "resources/templates/list",
                "resourceTemplates",
                is_resource_template_entry,
                cursor,
                options,
            )
            .await?;
        Ok(crate::protocol::ListResourceTemplatesResult {
            resource_templates: items.iter().filter_map(to_resource_template).collect(),
            next_cursor,
            meta: None,
        })
    }

    /// Reads one resource.
    pub async fn read_resource(
        &self,
        uri: &str,
        options: &McpRequestOptions,
    ) -> Result<ReadResourceResult, McpClientError> {
        let value = self
            .request("resources/read", Some(json!({ "uri": uri })), options)
            .await?;
        validate_read_resource_result(&value)
    }

    /// Call a tool. On the stateless revision, arguments the tool marks with `x-mcp-header` go
    /// into `Mcp-Param-*` headers too; when the server reports that they do not match, the tools
    /// are listed again for their current annotations and the call is sent once more.
    pub async fn call_tool(
        &self,
        name: &str,
        args: Option<Value>,
        options: &McpRequestOptions,
    ) -> Result<CallToolResult, McpClientError> {
        let mut params = json!({ "name": name });
        if let Some(args) = &args {
            params["arguments"] = args.clone();
        }
        let call = || async {
            let bindings = self
                .shared
                .tool_headers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(name)
                .cloned();
            let headers = bindings
                .as_deref()
                .map(|bindings| tool_param_headers(bindings, args.as_ref()));
            let value = self
                .request_connected("tools/call", Some(params.clone()), options, headers)
                .await?;
            validate_call_tool_result(&value)
        };
        match call().await {
            Ok(result) => Ok(result),
            Err(error) => {
                if !(self.is_stateless()
                    && matches!(
                        error,
                        McpClientError::Mcp {
                            code: HEADER_MISMATCH_ERROR_CODE,
                            ..
                        }
                    ))
                {
                    return Err(error);
                }
                let refresh = McpRequestOptions {
                    signal: options.signal.clone(),
                    ..McpRequestOptions::default()
                };
                self.list_tools(&refresh).await?;
                call().await
            }
        }
    }

    /// Open a `subscriptions/listen` stream of a server on the stateless revision, which delivers
    /// the notifications `filter` names to `on_notification` listeners. Resolves once the server
    /// acknowledged it; servers of earlier revisions send their notifications without one.
    pub async fn listen(
        &self,
        filter: SubscriptionFilter,
        options: &McpListenOptions,
    ) -> Result<McpSubscription, McpClientError> {
        if !self.is_stateless() {
            return Err(McpClientError::Other(
                "subscriptions/listen needs a server on the stateless revision".to_string(),
            ));
        }
        let controller = AbortController::new();
        let controller_signal = controller.signal();
        if let Some(outer) = &options.signal {
            if let Some(reason) = outer.reason() {
                controller.abort(Some(&reason));
            } else {
                let outer = outer.clone();
                let inner_signal = controller_signal.clone();
                tokio::spawn(async move {
                    tokio::select! {
                        biased;
                        _ = inner_signal.clone().wait_aborted() => {}
                        reason = outer.wait_aborted() => {
                            inner_signal.abort_with(Some(&reason));
                        }
                    }
                });
            }
        }
        let (ack_tx, mut ack_rx) = oneshot::channel::<SubscriptionFilter>();
        let ended_by_server = Arc::new(AtomicBool::new(false));
        let (closed_tx, mut closed_rx) = watch::channel::<Option<Result<(), McpClientError>>>(None);
        let filter_value = serde_json::to_value(&filter)
            .map_err(|error| McpClientError::Other(error.to_string()))?;
        let client = self.clone();
        let request_signal = controller_signal.clone();
        let recorded_id: Arc<Mutex<Option<JsonRpcId>>> = Arc::new(Mutex::new(None));
        let recorded_id_for_cb = recorded_id.clone();
        let shared_for_cb = self.shared.clone();
        let ended_for_cb = ended_by_server.clone();
        let ended_for_task = ended_by_server.clone();
        let shared_for_task = self.shared.clone();
        tokio::spawn(async move {
            let request_options = McpRequestOptions {
                signal: Some(request_signal.clone()),
                ..McpRequestOptions::default()
            };
            let send = RequestSend {
                headers: None,
                infinite_timeout: true,
                on_id: Some(Box::new(move |request_id| {
                    *recorded_id_for_cb
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()) =
                        Some(request_id.clone());
                    shared_for_cb
                        .inner
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .subscriptions
                        .insert(
                            request_id.clone(),
                            SubscriptionEntry {
                                ack_tx: Some(ack_tx),
                                ended_by_server: ended_for_cb,
                            },
                        );
                })),
            };
            let outcome = client
                .request_internal(
                    "subscriptions/listen",
                    Some(json!({ "notifications": filter_value })),
                    &request_options,
                    false,
                    send,
                )
                .await;
            let closed_result = match outcome {
                Ok(_) => Ok(()),
                Err(_)
                    if ended_for_task.load(AtomicOrdering::SeqCst) || request_signal.aborted() =>
                {
                    Ok(())
                }
                Err(error) => Err(error),
            };
            let _ = closed_tx.send(Some(closed_result));
            if let Some(id) = recorded_id
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take()
            {
                shared_for_task
                    .inner
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .subscriptions
                    .shift_remove(&id);
            }
        });

        let mut ack_closed = false;
        loop {
            tokio::select! {
                biased;
                ack = &mut ack_rx, if !ack_closed => {
                    match ack {
                        Ok(notifications) => {
                            return Ok(McpSubscription {
                                notifications,
                                controller,
                                closed: closed_rx,
                            });
                        }
                        Err(_) => {
                            ack_closed = true;
                        }
                    }
                }
                result = wait_subscription_closed(&mut closed_rx) => {
                    return match result {
                        Ok(()) => Err(McpClientError::Other(
                            "MCP subscription ended before the server acknowledged it".to_string(),
                        )),
                        Err(error) => Err(error),
                    };
                }
            }
        }
    }

    /// Rejects in-flight requests, aborts server requests being served, closes the transport, and
    /// flips the state. Idempotent.
    pub async fn close(&self) {
        let transport = self
            .shared
            .transport
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        let disposers: Vec<_> = std::mem::take(
            &mut *self
                .shared
                .disposers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
        for disposer in disposers {
            disposer.unsubscribe();
        }
        mark_closed(&self.shared, "MCP connection closed");
        if let Some(transport) = transport {
            transport.close().await;
        }
    }

    async fn list_page(
        &self,
        method: &str,
        key: &str,
        is_item: fn(&Value) -> bool,
        cursor: Option<&str>,
        options: &McpRequestOptions,
    ) -> Result<(Vec<Value>, Option<String>), McpClientError> {
        let params = cursor.map(|cursor| json!({ "cursor": cursor }));
        let page = self.request(method, params, options).await?;
        validate_list_page(method, key, &page, is_item)
    }

    /// Every item of a paginated list method.
    async fn list_all(
        &self,
        method: &str,
        key: &str,
        is_item: fn(&Value) -> bool,
        options: &McpRequestOptions,
    ) -> Result<Vec<Value>, McpClientError> {
        let mut items = Vec::new();
        let mut cursors = IndexMap::new();
        let mut cursor: Option<String> = None;
        for _page in 0..MAX_LIST_PAGES {
            let (page_items, next_cursor) = self
                .list_page(method, key, is_item, cursor.as_deref(), options)
                .await?;
            items.extend(page_items);
            let Some(next) = next_cursor else {
                return Ok(items);
            };
            if cursors.contains_key(&next) {
                return Err(McpClientError::Other(format!(
                    "MCP {method} returned duplicate cursor: {next}"
                )));
            }
            cursors.insert(next.clone(), ());
            cursor = Some(next);
        }
        Err(McpClientError::Other(format!(
            "MCP {method} exceeded {MAX_LIST_PAGES} pages"
        )))
    }

    async fn notify_internal(
        &self,
        method: &str,
        params: Option<Value>,
        allow_connecting: bool,
    ) -> Result<(), McpClientError> {
        let transport = self.require_transport(allow_connecting)?;
        let notification = JsonRpcMessage::Notification(crate::protocol::JsonRpcNotification {
            jsonrpc: crate::protocol::JsonRpcVersion,
            method: method.to_string(),
            params,
            extra: IndexMap::new().into_iter().collect(),
        });
        transport
            .send(&notification, &McpTransportSendOptions::default())
            .await
            .map_err(McpClientError::Transport)
    }

    /// A request on the connection. On the stateless revision, a result that asks for input is
    /// answered with the handlers of the input requests' methods, and one of an extension result
    /// type with `on_extension_result`; the request is sent again with the answers until it
    /// completes. Every attempt is a new JSON-RPC request.
    async fn request_connected(
        &self,
        method: &str,
        params: Option<Value>,
        options: &McpRequestOptions,
        headers: Option<IndexMap<String, String>>,
    ) -> Result<Value, McpClientError> {
        if !self.is_stateless() {
            return self
                .request_internal(
                    method,
                    params,
                    options,
                    false,
                    RequestSend {
                        headers,
                        ..RequestSend::default()
                    },
                )
                .await;
        }
        let mut input = Map::new();
        for round in 0.. {
            let merged = merge_params(params.as_ref(), &input);
            let raw = self
                .request_internal(
                    method,
                    merged,
                    options,
                    false,
                    RequestSend {
                        headers: headers.clone(),
                        ..RequestSend::default()
                    },
                )
                .await?;
            match read_stateless_result(method, &raw)? {
                StatelessResult::Complete(result) => return Ok(result),
                other => {
                    if round + 1 >= MAX_INPUT_ROUNDS {
                        return Err(McpClientError::Other(format!(
                            "MCP {method} still asks for input after {MAX_INPUT_ROUNDS} rounds"
                        )));
                    }
                    input = self.answer_result(method, other, options).await?;
                }
            }
        }
        Err(McpClientError::Other(format!(
            "MCP {method} still asks for input after {MAX_INPUT_ROUNDS} rounds"
        )))
    }

    /// The params that answer a result asking for more, which the request is sent again with.
    async fn answer_result(
        &self,
        method: &str,
        result: StatelessResult,
        options: &McpRequestOptions,
    ) -> Result<Map<String, Value>, McpClientError> {
        let signal = options.signal.clone().unwrap_or_default();
        match result {
            StatelessResult::Complete(_) => Ok(Map::new()),
            StatelessResult::Extension {
                result_type,
                result,
            } => {
                let Some(handler) = &options.on_extension_result else {
                    return Err(McpError::invalid(format!(
                        "Unsupported MCP {method} result type: {result_type}"
                    ))
                    .into());
                };
                let response = handler(result, signal).await?;
                let mut out = Map::new();
                out.insert(
                    "requestState".to_string(),
                    Value::String(response.request_state),
                );
                Ok(out)
            }
            StatelessResult::InputRequired {
                input_requests,
                request_state,
            } => {
                if !is_input_method(method) {
                    return Err(McpClientError::Other(format!(
                        "MCP {method} result asks for input, which it may not"
                    )));
                }
                let responses = self.answer_input_requests(input_requests, signal).await?;
                let mut out = Map::new();
                out.insert("inputResponses".to_string(), Value::Object(responses));
                if let Some(state) = request_state {
                    out.insert("requestState".to_string(), Value::String(state));
                }
                Ok(out)
            }
        }
    }

    async fn answer_input_requests(
        &self,
        requests: IndexMap<String, InputRequest>,
        signal: AbortSignal,
    ) -> Result<Map<String, Value>, McpClientError> {
        let mut responses = Map::new();
        for (key, request) in requests {
            let handler = self
                .shared
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .request_handlers
                .get(&request.method)
                .map(|(_, handler)| handler.clone());
            let Some(handler) = handler else {
                return Err(McpClientError::Other(format!(
                    "MCP server asked for input this client does not provide: {}",
                    request.method
                )));
            };
            let result = handler(request.params.map(Value::Object), signal.clone()).await;
            let value = match result {
                Ok(value) => {
                    if value.is_null() {
                        json!({})
                    } else {
                        value
                    }
                }
                Err(RequestHandlerError::Mcp(error)) => return Err(error.into()),
                Err(RequestHandlerError::Message(message)) => {
                    return Err(McpClientError::Other(message));
                }
            };
            responses.insert(key, value);
        }
        Ok(responses)
    }

    async fn request_internal(
        &self,
        method: &str,
        params: Option<Value>,
        options: &McpRequestOptions,
        allow_connecting: bool,
        send_config: RequestSend,
    ) -> Result<Value, McpClientError> {
        let transport = self.require_transport(allow_connecting)?;
        if let Some(signal) = &options.signal
            && signal.aborted()
        {
            return Err(McpClientError::Aborted);
        }
        let id = JsonRpcId::number(
            self.shared
                .next_request_id
                .fetch_add(1, AtomicOrdering::SeqCst),
        );
        if let Some(on_id) = send_config.on_id {
            on_id(&id);
        }
        let progress_token = options.on_progress.as_ref().map(|_| id.clone());
        let meta_params = if self.is_stateless() {
            Some(with_stateless_meta(params.as_ref(), &self.shared.meta))
        } else {
            params
        };
        let request_params = match &progress_token {
            Some(token) => {
                let mut base = meta_params
                    .clone()
                    .filter(is_object)
                    .unwrap_or_else(|| json!({}));
                let mut meta = base
                    .get("_meta")
                    .cloned()
                    .filter(is_object)
                    .unwrap_or_else(|| json!({}));
                if let Value::Object(meta_object) = &mut meta {
                    meta_object.insert("progressToken".to_string(), token.to_json());
                }
                if let Value::Object(base_object) = &mut base {
                    base_object.insert("_meta".to_string(), meta);
                }
                Some(base)
            }
            None => meta_params,
        };
        let message = JsonRpcMessage::Request(JsonRpcRequest {
            jsonrpc: crate::protocol::JsonRpcVersion,
            id: id.clone(),
            method: method.to_string(),
            params: request_params,
            extra: IndexMap::new().into_iter().collect(),
        });

        let timeout_ms = options
            .timeout_ms
            .unwrap_or_else(|| self.request_timeout_ms());
        let (resolve, resolve_rx) = oneshot::channel::<Result<Value, McpClientError>>();
        let renew = Arc::new(Notify::new());
        let send_abort = AbortSignal::default();
        {
            let mut inner = self
                .shared
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            inner.pending.insert(
                id.clone(),
                PendingEntry {
                    resolve,
                    progress_token: progress_token.clone(),
                    on_progress: options.on_progress.clone(),
                    renew: renew.clone(),
                    send_abort: send_abort.clone(),
                },
            );
            if let Some(token) = &progress_token {
                inner.progress_requests.insert(token.clone(), id.clone());
            }
        }

        let send_options = McpTransportSendOptions {
            signal: Some(send_abort),
            headers: send_config.headers,
        };
        let mut send = transport.send(&message, &send_options);
        let mut send_done = false;
        let mut resolve_rx = resolve_rx;
        let timeout = Duration::from_millis(timeout_ms);
        let has_timeout = !send_config.infinite_timeout;
        let mut sleep = Box::pin(tokio::time::sleep(timeout));
        let has_signal = options.signal.is_some();
        let mut signal_wait: Pin<Box<dyn Future<Output = String> + Send>> =
            match options.signal.clone() {
                Some(signal) => Box::pin(signal.wait_aborted()),
                None => Box::pin(std::future::pending::<String>()),
            };
        loop {
            tokio::select! {
                biased;
                resolved = &mut resolve_rx => {
                    return match resolved {
                        Ok(result) => result,
                        // The entry was removed without resolving: the connection closed.
                        Err(_) => Err(McpClientError::ConnectionClosed(
                            "MCP connection closed".to_string(),
                        )),
                    };
                }
                _ = &mut sleep, if has_timeout => {
                    let error = McpClientError::Timeout { timeout_ms };
                    self.cancel_pending(&id, error.clone(), method != "initialize", Some("Request timed out"));
                    return Err(error);
                }
                _ = renew.notified(), if has_timeout => {
                    sleep.as_mut().reset(tokio::time::Instant::now() + timeout);
                }
                reason = &mut signal_wait, if has_signal => {
                    let error = McpClientError::Aborted;
                    self.cancel_pending(&id, error.clone(), method != "initialize", Some(&reason));
                    return Err(error);
                }
                send_result = &mut send, if !send_done => {
                    send_done = true;
                    if let Err(error) = send_result {
                        let error = McpClientError::Transport(error);
                        self.cancel_pending(&id, error.clone(), false, None);
                        return Err(error);
                    }
                }
            }
        }
    }

    fn require_transport(
        &self,
        allow_connecting: bool,
    ) -> Result<Arc<dyn McpTransport>, McpClientError> {
        let state = *self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let transport = self
            .shared
            .transport
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        match transport {
            Some(transport)
                if state == ClientState::Connected
                    || (allow_connecting && state == ClientState::Connecting) =>
            {
                Ok(transport)
            }
            _ => Err(McpClientError::ConnectionClosed(format!(
                "MCP client is {}",
                state.as_str()
            ))),
        }
    }

    fn cancel_pending(
        &self,
        id: &JsonRpcId,
        error: McpClientError,
        notify_server: bool,
        reason: Option<&str>,
    ) {
        cancel_pending_shared(&self.shared, id, error, notify_server, reason);
    }
}

fn cancel_pending_shared(
    shared: &Arc<ClientShared>,
    id: &JsonRpcId,
    error: McpClientError,
    notify_server: bool,
    reason: Option<&str>,
) {
    let (entry, transport) = {
        let mut inner = shared
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = inner.pending.shift_remove(id);
        if let Some(entry) = &entry
            && let Some(token) = &entry.progress_token
        {
            inner.progress_requests.shift_remove(token);
        }
        let transport = shared
            .transport
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        (entry, transport)
    };
    let Some(entry) = entry else { return };
    entry.send_abort.abort_with(None);
    let _ = entry.resolve.send(Err(error));
    if notify_server && let Some(transport) = transport {
        let mut params = json!({ "requestId": id.to_json() });
        if let Some(reason) = reason {
            params["reason"] = json!(reason);
        }
        let notification = JsonRpcMessage::Notification(crate::protocol::JsonRpcNotification {
            jsonrpc: crate::protocol::JsonRpcVersion,
            method: "notifications/cancelled".to_string(),
            params: Some(params),
            extra: IndexMap::new().into_iter().collect(),
        });
        let weak = shared
            .weak
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .unwrap_or_default();
        tokio::spawn(async move {
            if let Err(error) = transport
                .send(&notification, &McpTransportSendOptions::default())
                .await
                && let Some(shared) = weak.upgrade()
            {
                emit_error(&shared, McpErrorEvent::from_transport(&error));
            }
        });
    }
}

fn merge_params(base: Option<&Value>, extra: &Map<String, Value>) -> Option<Value> {
    if extra.is_empty() {
        return base.cloned();
    }
    let mut object = base.and_then(Value::as_object).cloned().unwrap_or_default();
    for (key, value) in extra {
        object.insert(key.clone(), value.clone());
    }
    Some(Value::Object(object))
}

/// What a failed `initialize` tells about the server. Servers that only speak the stateless
/// revision reject it with a JSON-RPC error, over HTTP with a 400: `Stateless` when the error has
/// a code only that revision uses, `Unknown` for other such rejections, and `None` for failures
/// that are no answer (timeouts, closed connections, authorization).
fn initialize_rejection(error: &McpClientError) -> Option<RejectionKind> {
    match error {
        McpClientError::Mcp { code, .. } => {
            if STATELESS_ERROR_CODES.contains(code) {
                Some(RejectionKind::Stateless)
            } else {
                Some(RejectionKind::Unknown)
            }
        }
        McpClientError::Transport(McpTransportError::Http {
            status: 400, body, ..
        }) => {
            if json_rpc_error_in(body).is_some_and(|err| STATELESS_ERROR_CODES.contains(&err.code))
            {
                Some(RejectionKind::Stateless)
            } else {
                Some(RejectionKind::Unknown)
            }
        }
        _ => None,
    }
}

/// The connection closed under a request: the transport closed, or the stdio server was gone when
/// written to.
fn is_connection_lost(error: &McpClientError) -> bool {
    matches!(
        error,
        McpClientError::ConnectionClosed(_)
            | McpClientError::Transport(McpTransportError::ConnectionClosed(_))
    ) || matches!(
        error,
        McpClientError::Transport(McpTransportError::Message(message))
            if message.contains("Broken pipe") || message.contains("EPIPE")
    )
}

async fn wait_subscription_closed(
    rx: &mut watch::Receiver<Option<Result<(), McpClientError>>>,
) -> Result<(), McpClientError> {
    loop {
        if let Some(result) = rx.borrow_and_update().clone() {
            return result;
        }
        if rx.changed().await.is_err() {
            return Ok(());
        }
    }
}

/// The client's own handle over its shared state, for the message pump's spawned tasks.
fn handle_message(shared: &Arc<ClientShared>, message: &JsonRpcMessage) {
    if let JsonRpcMessage::Response(response) = message {
        handle_response(shared, response);
        return;
    }
    if let JsonRpcMessage::Request(request) = message {
        let shared = shared.clone();
        tokio::spawn(handle_request(shared, request.clone()));
        return;
    }
    if let JsonRpcMessage::Notification(notification) = message {
        handle_notification(shared, &notification.method, notification.params.as_ref());
        return;
    }
    emit_error(
        shared,
        McpErrorEvent {
            message: "Received invalid JSON-RPC message".to_string(),
            code: Some(json_rpc_error_codes::INVALID_REQUEST),
            data: None,
        },
    );
}

fn handle_response(shared: &Arc<ClientShared>, response: &JsonRpcResponse) {
    let raw_id = response.id();
    let id = normalize_own_request_id(raw_id);
    let entry = {
        let mut inner = shared
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.pending.shift_remove(&id)
    };
    let Some(entry) = entry else {
        emit_error(
            shared,
            McpErrorEvent::message(format!(
                "Received response for unknown MCP request {}",
                json_rpc_id_string(raw_id)
            )),
        );
        return;
    };
    // Removed before resolving, so the transport stops dispatching (or retrying) it.
    entry.send_abort.abort_with(None);
    if let Some(token) = &entry.progress_token {
        shared
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .progress_requests
            .shift_remove(token);
    }
    match response {
        JsonRpcResponse::Success(success) => {
            let _ = entry.resolve.send(Ok(success.result.clone()));
        }
        JsonRpcResponse::Error(error) => {
            let _ = entry.resolve.send(Err(McpClientError::Mcp {
                code: error.error.code,
                message: error.error.message.clone(),
                data: error.error.data.clone(),
            }));
        }
    }
}

async fn handle_request(shared: Arc<ClientShared>, request: crate::protocol::JsonRpcRequest) {
    let transport = shared
        .transport
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    if transport.is_none() {
        return;
    }
    let handler = shared
        .inner
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .request_handlers
        .get(&request.method)
        .cloned();
    let Some((_handler_id, handler)) = handler else {
        let weak = Arc::downgrade(&shared);
        let method = request.method.clone();
        let id = request.id.clone();
        tokio::spawn(async move {
            let error = crate::protocol::JsonRpcErrorObject {
                code: json_rpc_error_codes::METHOD_NOT_FOUND,
                message: format!("Method not found: {method}"),
                data: None,
            };
            if let Some((transport, shared)) = upgrade_pair(&weak).await {
                let _ = send_error_response(&transport, &shared, id, error).await;
            }
        });
        return;
    };
    let signal = AbortSignal::default();
    shared
        .inner
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .incoming
        .insert(request.id.clone(), signal.clone());
    let result = handler(request.params.clone(), signal.clone()).await;
    let response = match result {
        Ok(value) => {
            let result = if value.is_null() { json!({}) } else { value };
            Ok(result)
        }
        Err(RequestHandlerError::Mcp(error)) => Err(crate::protocol::JsonRpcErrorObject {
            code: error.code,
            message: error.message,
            data: error.data,
        }),
        Err(RequestHandlerError::Message(message)) => Err(crate::protocol::JsonRpcErrorObject {
            code: json_rpc_error_codes::INTERNAL_ERROR,
            message,
            data: None,
        }),
    };
    shared
        .inner
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .incoming
        .shift_remove(&request.id);
    let weak = Arc::downgrade(&shared);
    let id = request.id.clone();
    tokio::spawn(async move {
        let Some((transport, shared)) = upgrade_pair(&weak).await else {
            return;
        };
        let sent = match response {
            Ok(result) => send_result_response(&transport, &shared, id, result).await,
            Err(error) => send_error_response(&transport, &shared, id, error).await,
        };
        if let Err(error) = sent {
            emit_error(&shared, McpErrorEvent::from_transport(&error));
        }
    });
}

/// Upgrades the client handle and reads the transport for a spawned response send.
async fn upgrade_pair(
    weak: &Weak<ClientShared>,
) -> Option<(Arc<dyn McpTransport>, Arc<ClientShared>)> {
    let shared = weak.upgrade()?;
    let transport = shared
        .transport
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()?;
    Some((transport, shared))
}

async fn send_result_response(
    transport: &Arc<dyn McpTransport>,
    _shared: &Arc<ClientShared>,
    id: JsonRpcId,
    result: Value,
) -> Result<(), McpTransportError> {
    let message = JsonRpcMessage::Response(JsonRpcResponse::Success(
        crate::protocol::JsonRpcSuccessResponse {
            jsonrpc: crate::protocol::JsonRpcVersion,
            id,
            result,
            extra: IndexMap::new().into_iter().collect(),
        },
    ));
    transport
        .send(&message, &McpTransportSendOptions::default())
        .await
}

async fn send_error_response(
    transport: &Arc<dyn McpTransport>,
    _shared: &Arc<ClientShared>,
    id: JsonRpcId,
    error: crate::protocol::JsonRpcErrorObject,
) -> Result<(), McpTransportError> {
    let message = JsonRpcMessage::Response(JsonRpcResponse::Error(
        crate::protocol::JsonRpcErrorResponse {
            jsonrpc: crate::protocol::JsonRpcVersion,
            id,
            error,
            extra: IndexMap::new().into_iter().collect(),
        },
    ));
    transport
        .send(&message, &McpTransportSendOptions::default())
        .await
}

fn handle_notification(shared: &Arc<ClientShared>, method: &str, params: Option<&Value>) {
    if method == "notifications/progress" {
        handle_progress(shared, params.unwrap_or(&Value::Null));
    } else if method == "notifications/cancelled" {
        handle_cancelled(shared, params.unwrap_or(&Value::Null));
    } else if method == "notifications/subscriptions/acknowledged" {
        handle_subscription_acknowledged(shared, params);
    }
    let listeners = {
        let inner = shared
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner
            .notification_listeners
            .get(method)
            .map(|listeners| listeners.values().cloned().collect::<Vec<_>>())
            .unwrap_or_default()
    };
    for listener in listeners {
        listener(params);
    }
}

fn handle_subscription_acknowledged(shared: &Arc<ClientShared>, params: Option<&Value>) {
    let Some(id_value) = subscription_id_of(params).filter(|value| is_json_rpc_id(value)) else {
        return;
    };
    let id = normalize_own_request_id(&json_rpc_id(id_value));
    let ack_tx = {
        let mut inner = shared
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner
            .subscriptions
            .get_mut(&id)
            .and_then(|entry| entry.ack_tx.take())
    };
    if let Some(ack_tx) = ack_tx {
        let _ = ack_tx.send(read_subscription_filter(params));
    }
}

fn handle_progress(shared: &Arc<ClientShared>, params: &Value) {
    let token = params.get("progressToken");
    let progress = params.get("progress").and_then(Value::as_f64);
    if !is_object(params) || !token.is_some_and(is_json_rpc_id) {
        return;
    }
    let Some(progress) = progress else { return };
    let Some(token) = token else { return };
    let token_id = json_rpc_id(token);
    let normalized_token = normalize_own_request_id(&token_id);
    let entry = {
        let inner = shared
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        inner
            .progress_requests
            .get(&normalized_token)
            .and_then(|request_id| inner.pending.get(request_id))
            .map(|entry| (entry.renew.clone(), entry.on_progress.clone()))
    };
    let Some((renew, on_progress)) = entry else {
        return;
    };
    renew.notify_one();
    if let Some(on_progress) = on_progress {
        let notification = crate::protocol::ProgressNotification {
            progress_token: token_id,
            progress,
            total: params.get("total").and_then(Value::as_f64),
            message: params
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_string),
            extra: extra_fields(params),
        };
        on_progress(&notification);
    }
}

/// Servers cancel requests they sent, and on the stateless revision end subscriptions this way.
fn handle_cancelled(shared: &Arc<ClientShared>, params: &Value) {
    let request_id = params.get("requestId");
    let reason = params.get("reason").and_then(Value::as_str);
    if !is_object(params) || !request_id.is_some_and(is_json_rpc_id) {
        return;
    }
    let Some(request_id) = request_id else { return };
    let id = json_rpc_id(request_id);
    let own_id = normalize_own_request_id(&id);
    let (signal, ended_subscription) = {
        let inner = shared
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let signal = inner.incoming.get(&id).cloned();
        let ended_subscription = inner
            .subscriptions
            .get(&own_id)
            .map(|entry| entry.ended_by_server.clone());
        (signal, ended_subscription)
    };
    if let Some(signal) = signal {
        signal.abort_with(reason);
    }
    if let Some(ended_by_server) = ended_subscription {
        ended_by_server.store(true, AtomicOrdering::SeqCst);
        cancel_pending_shared(
            shared,
            &own_id,
            McpClientError::ConnectionClosed("MCP subscription ended".to_string()),
            false,
            None,
        );
    }
}

fn mark_closed(shared: &Arc<ClientShared>, message: &str) {
    let was_closed = *shared
        .state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        == ClientState::Closed;
    *shared
        .state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = ClientState::Closed;
    let error = McpClientError::ConnectionClosed(message.to_string());
    let pending: Vec<PendingEntry> = {
        let mut inner = shared
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.progress_requests.clear();
        inner.pending.drain(..).map(|(_, entry)| entry).collect()
    };
    for entry in pending {
        entry.send_abort.abort_with(None);
        let _ = entry.resolve.send(Err(error.clone()));
    }
    let incoming: Vec<AbortSignal> = {
        let mut inner = shared
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.incoming.drain(..).map(|(_, signal)| signal).collect()
    };
    for signal in incoming {
        signal.abort_with(Some(message));
    }
    if was_closed {
        return;
    }
    let listeners = {
        let inner = shared
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.close_listeners.values().cloned().collect::<Vec<_>>()
    };
    for listener in listeners {
        listener();
    }
}

fn emit_error(shared: &Arc<ClientShared>, error: McpErrorEvent) {
    let listeners = {
        let inner = shared
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.error_listeners.values().cloned().collect::<Vec<_>>()
    };
    for listener in listeners {
        listener(&error);
    }
}

/// The fields of a JSON object its consumers do not name.
fn extra_fields(value: &Value) -> serde_json::Map<String, Value> {
    let mut extra = value.as_object().cloned().unwrap_or_default();
    extra.shift_remove("progressToken");
    extra.shift_remove("progress");
    extra.shift_remove("total");
    extra.shift_remove("message");
    extra
}

/// One id as JavaScript's `String(id)` prints it.
fn json_rpc_id_string(id: &JsonRpcId) -> String {
    match id {
        JsonRpcId::Number(number) => match (number.as_i64(), number.as_f64()) {
            (Some(integer), _) => integer.to_string(),
            (None, Some(value)) if value.fract() == 0.0 && value.abs() < 1e15 => {
                format!("{}", value as i64)
            }
            (None, Some(value)) => format!("{value}"),
            (None, None) => String::new(),
        },
        JsonRpcId::String(text) => text.clone(),
    }
}

fn json_rpc_id(value: &Value) -> JsonRpcId {
    match value {
        Value::Number(number) => JsonRpcId::Number(number.clone()),
        Value::String(text) => JsonRpcId::String(text.clone()),
        _ => JsonRpcId::String(String::new()),
    }
}

/// Whether an item is a tool entry: `name` plus an object `inputSchema`.
fn is_tool_entry(item: &Value) -> bool {
    item.get("name").is_some_and(Value::is_string) && item.get("inputSchema").is_some_and(is_object)
}

/// `name` is required by the spec, but some servers omit it; the URI stands in.
fn is_resource_entry(item: &Value) -> bool {
    item.get("uri").is_some_and(Value::is_string)
        && item.get("name").is_none_or(|name| name.is_string())
}

fn is_resource_template_entry(item: &Value) -> bool {
    item.get("uriTemplate").is_some_and(Value::is_string)
        && item.get("name").is_none_or(|name| name.is_string())
}

/// A resource entry with `name` defaulted to its URI, as the list helpers return it.
fn to_resource(item: &Value) -> Option<Resource> {
    let mut object = item.as_object()?.clone();
    match object.get("name") {
        None | Some(Value::Null) => {
            object.insert(
                "name".to_string(),
                Value::String(
                    item.get("uri")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                ),
            );
        }
        _ => {}
    }
    serde_json::from_value(Value::Object(object)).ok()
}

/// A resource template entry with `name` defaulted to its URI template.
fn to_resource_template(item: &Value) -> Option<ResourceTemplate> {
    let mut object = item.as_object()?.clone();
    match object.get("name") {
        None | Some(Value::Null) => {
            object.insert(
                "name".to_string(),
                Value::String(
                    item.get("uriTemplate")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                ),
            );
        }
        _ => {}
    }
    serde_json::from_value(Value::Object(object)).ok()
}

fn validate_initialize_result(value: &Value) -> Result<InitializeResult, McpClientError> {
    let valid = is_object(value)
        && value.get("protocolVersion").is_some_and(Value::is_string)
        && value.get("capabilities").is_some_and(is_object)
        && value.get("serverInfo").is_some_and(is_object)
        && value
            .get("serverInfo")
            .and_then(|server| server.get("name"))
            .is_some_and(Value::is_string)
        && value
            .get("serverInfo")
            .and_then(|server| server.get("version"))
            .is_some_and(Value::is_string)
        && value
            .get("instructions")
            .is_none_or(|instructions| instructions.is_string());
    if !valid {
        return Err(McpError::new(
            json_rpc_error_codes::INVALID_REQUEST,
            "Invalid MCP initialize result",
        )
        .into());
    }
    serde_json::from_value(value.clone()).map_err(|_| {
        McpError::new(
            json_rpc_error_codes::INVALID_REQUEST,
            "Invalid MCP initialize result",
        )
        .into()
    })
}

/// One page of a paginated list: the items under `key`, each checked by `is_item`.
fn validate_list_page(
    method: &str,
    key: &str,
    value: &Value,
    is_item: fn(&Value) -> bool,
) -> Result<(Vec<Value>, Option<String>), McpClientError> {
    let invalid = |message: &str| {
        McpError::new(json_rpc_error_codes::INVALID_REQUEST, message.to_string()).into()
    };
    let Some(items) = value.get(key).and_then(Value::as_array) else {
        return Err(invalid(&format!("Invalid MCP {method} result")));
    };
    for item in items {
        if !is_object(item) || !is_item(item) {
            return Err(invalid(&format!("Invalid entry in MCP {method} result")));
        }
    }
    // Some servers end pagination with `null` or `""` instead of omitting the cursor.
    let next_cursor = match value.get("nextCursor") {
        Some(Value::Null) | None => None,
        Some(Value::String(text)) if text.is_empty() => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(_) => return Err(invalid(&format!("Invalid MCP {method} cursor"))),
    };
    Ok((items.clone(), next_cursor))
}

fn validate_read_resource_result(value: &Value) -> Result<ReadResourceResult, McpClientError> {
    let invalid = |message: &str| {
        McpError::new(json_rpc_error_codes::INVALID_REQUEST, message.to_string()).into()
    };
    let Some(contents) = value.get("contents").and_then(Value::as_array) else {
        return Err(invalid("Invalid MCP resources/read result"));
    };
    for contents in contents {
        let has_text = contents.get("text").is_some_and(Value::is_string);
        let has_blob = contents.get("blob").is_some_and(Value::is_string);
        let valid = is_object(contents)
            && contents.get("uri").is_some_and(Value::is_string)
            && (has_text || has_blob);
        if !valid {
            return Err(invalid("Invalid contents in MCP resources/read result"));
        }
    }
    serde_json::from_value(value.clone()).map_err(|_| invalid("Invalid MCP resources/read result"))
}

/// `content` is required by the spec, but servers that only return `structuredContent` omit it
/// (the SDK defaults it too). `structuredContent` may be any JSON value.
fn validate_call_tool_result(value: &Value) -> Result<CallToolResult, McpClientError> {
    let valid = is_object(value)
        && value
            .get("content")
            .is_none_or(|content| content.is_array());
    if !valid {
        return Err(McpError::new(
            json_rpc_error_codes::INVALID_REQUEST,
            "Invalid MCP tools/call result",
        )
        .into());
    }
    serde_json::from_value(value.clone()).map_err(|_| {
        McpError::new(
            json_rpc_error_codes::INVALID_REQUEST,
            "Invalid MCP tools/call result",
        )
        .into()
    })
}
