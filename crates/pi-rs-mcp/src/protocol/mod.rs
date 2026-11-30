//! The MCP protocol surface: JSON-RPC framing, protocol types, stateless revision rules, HTTP
//! headers, and content blocks.

pub mod content;
pub mod http_headers;
pub mod jsonrpc;
pub mod stateless;
pub mod types;

pub use content::{CallToolResult, LlmContent, to_llm_content};
pub use http_headers::{
    ToolHeaderBinding, ToolHeaderBindings, encode_header_value, standard_request_headers,
    tool_header_bindings, tool_param_headers,
};
pub(crate) use jsonrpc::normalize_own_request_id;
pub use jsonrpc::{
    JsonRpcErrorObject, JsonRpcErrorResponse, JsonRpcId, JsonRpcMessage, JsonRpcNotification,
    JsonRpcRequest, JsonRpcResponse, JsonRpcSuccessResponse, JsonRpcVersion, McpError,
    McpErrorEvent, McpTransportError, is_json_rpc_id, is_json_rpc_notification,
    is_json_rpc_request, is_json_rpc_response, is_object, json_rpc_error_codes, parse_json,
    parse_json_rpc_message,
};
pub use stateless::{
    HEADER_MISMATCH_ERROR_CODE, STATELESS_ERROR_CODES, StatelessRequestMeta, StatelessResult,
    read_stateless_result, read_subscription_filter, subscription_id_of, validate_discover_result,
    with_stateless_meta,
};
pub use types::{
    CancelledNotification, ClientCapabilities, DiscoverResult, Implementation, InitializeParams,
    InitializeResult, InputRequest, LATEST_PROTOCOL_VERSION, ListChangedCapability,
    ListResourceTemplatesResult, ListResourcesResult, ListToolsResult, LoggingLevel,
    McpProtocolMode, ProgressNotification, ReadResourceResult, Resource, ResourceTemplate,
    ResourcesCapability, Root, RootsCapability, STATELESS_PROTOCOL_VERSION,
    SUPPORTED_PROTOCOL_VERSIONS, ServerCapabilities, SubscriptionFilter, Tool,
    is_supported_protocol_version, resource_contents_text,
};
