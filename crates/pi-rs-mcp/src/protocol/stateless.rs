//! Wire rules of the stateless MCP revision (`2026-07-28`): request metadata, result types, and
//! the `server/discover` result.

use indexmap::IndexMap;
use serde_json::{Map, Value};

use crate::protocol::jsonrpc::{McpError, is_object};
use crate::protocol::types::{
    ClientCapabilities, DiscoverResult, Implementation, InputRequest, LoggingLevel,
    SubscriptionFilter,
};

/// Error code of a request whose `Mcp-*` headers do not match its body (MCP 2026-07-28).
pub const HEADER_MISMATCH_ERROR_CODE: i64 = -32020;

/// Error codes MCP 2026-07-28 reserves: header mismatch, missing required client capability, and
/// unsupported protocol version. Only servers of that revision send them.
pub const STATELESS_ERROR_CODES: [i64; 3] = [HEADER_MISMATCH_ERROR_CODE, -32021, -32022];

/// What every stateless request declares about the client in its `_meta`.
#[derive(Clone, Debug, PartialEq)]
pub struct StatelessRequestMeta {
    pub protocol_version: String,
    pub client_info: Implementation,
    pub client_capabilities: ClientCapabilities,
    pub log_level: Option<LoggingLevel>,
}

/// `params` with the stateless request metadata added to its `_meta`, keeping the `_meta` keys it
/// has.
pub fn with_stateless_meta(params: Option<&Value>, meta: &StatelessRequestMeta) -> Value {
    let mut base = params
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut meta_object = base
        .get("_meta")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    meta_object.insert(
        "io.modelcontextprotocol/protocolVersion".to_string(),
        Value::String(meta.protocol_version.clone()),
    );
    meta_object.insert(
        "io.modelcontextprotocol/clientInfo".to_string(),
        serde_json::to_value(&meta.client_info).unwrap_or(Value::Null),
    );
    meta_object.insert(
        "io.modelcontextprotocol/clientCapabilities".to_string(),
        serde_json::to_value(&meta.client_capabilities).unwrap_or(Value::Null),
    );
    if let Some(level) = meta.log_level {
        meta_object.insert(
            "io.modelcontextprotocol/logLevel".to_string(),
            Value::String(level.as_str().to_string()),
        );
    }
    base.insert("_meta".to_string(), Value::Object(meta_object));
    Value::Object(base)
}

/// A result of a stateless request, by `resultType`.
#[derive(Clone, Debug, PartialEq)]
pub enum StatelessResult {
    Complete(Value),
    InputRequired {
        input_requests: IndexMap<String, InputRequest>,
        request_state: Option<String>,
    },
    /// A result type an MCP extension defines (`upload_required`, say); the whole result, unchecked.
    Extension {
        result_type: String,
        result: Map<String, Value>,
    },
}

/// Read the `resultType` of a stateless result (wire input). A result without one is complete;
/// other result types than the base protocol's are left to the caller, which knows the extensions
/// it supports.
pub fn read_stateless_result(method: &str, value: &Value) -> Result<StatelessResult, McpError> {
    let Some(object) = value.as_object() else {
        return Err(McpError::invalid(format!("Invalid MCP {method} result")));
    };
    match object.get("resultType") {
        None => return Ok(StatelessResult::Complete(value.clone())),
        Some(Value::String(kind)) if kind == "complete" => {
            return Ok(StatelessResult::Complete(value.clone()));
        }
        Some(Value::String(kind)) if kind != "input_required" => {
            return Ok(StatelessResult::Extension {
                result_type: kind.clone(),
                result: object.clone(),
            });
        }
        Some(Value::String(_)) => {}
        Some(other) => {
            return Err(McpError::invalid(format!(
                "Unsupported MCP {method} result type: {other}"
            )));
        }
    }

    let input_requests = match object.get("inputRequests") {
        None => None,
        Some(raw) => Some(parse_input_requests(raw).ok_or_else(|| {
            McpError::invalid(format!("Invalid input requests in MCP {method} result"))
        })?),
    };
    let request_state = match object.get("requestState") {
        None => None,
        Some(Value::String(state)) => Some(state.clone()),
        Some(_) => {
            return Err(McpError::invalid(format!(
                "Invalid request state in MCP {method} result"
            )));
        }
    };
    if input_requests.is_none() && request_state.is_none() {
        return Err(McpError::invalid(format!(
            "MCP {method} result requires input but names neither input requests nor request state"
        )));
    }
    Ok(StatelessResult::InputRequired {
        input_requests: input_requests.unwrap_or_default(),
        request_state,
    })
}

fn parse_input_requests(value: &Value) -> Option<IndexMap<String, InputRequest>> {
    let object = value.as_object()?;
    let mut requests = IndexMap::with_capacity(object.len());
    for (key, item) in object {
        let request = item.as_object()?;
        let method = request.get("method")?.as_str()?.to_string();
        let params = match request.get("params") {
            None => None,
            Some(Value::Object(map)) => Some(map.clone()),
            Some(_) => return None,
        };
        requests.insert(key.clone(), InputRequest { method, params });
    }
    Some(requests)
}

/// Validate a `server/discover` result (wire input), with the server's name and version from its
/// `_meta`.
pub fn validate_discover_result(
    value: &Value,
) -> Result<(DiscoverResult, Option<Implementation>), McpError> {
    let valid = is_object(value)
        && value
            .get("supportedVersions")
            .and_then(Value::as_array)
            .is_some_and(|versions| versions.iter().all(Value::is_string))
        && value.get("capabilities").is_some_and(is_object)
        && value
            .get("instructions")
            .is_none_or(|instructions| instructions.is_string());
    if !valid {
        return Err(McpError::invalid("Invalid MCP server/discover result"));
    }
    let result: DiscoverResult = serde_json::from_value(value.clone())
        .map_err(|_| McpError::invalid("Invalid MCP server/discover result"))?;
    // Servers SHOULD name themselves, but need not.
    let server_info = value
        .get("_meta")
        .and_then(Value::as_object)
        .and_then(|meta| meta.get("io.modelcontextprotocol/serverInfo"))
        .and_then(Value::as_object)
        .and_then(|info| {
            let name = info.get("name")?.as_str()?.to_string();
            let version = info.get("version")?.as_str()?.to_string();
            let title = info
                .get("title")
                .and_then(Value::as_str)
                .map(str::to_string);
            Some(Implementation {
                name,
                version,
                title,
                extra: Map::new(),
            })
        });
    Ok((result, server_info))
}

/// The subscription a notification belongs to (`_meta`), by the id of its `subscriptions/listen`
/// request.
pub fn subscription_id_of(params: Option<&Value>) -> Option<&Value> {
    params
        .and_then(Value::as_object)
        .and_then(|object| object.get("_meta"))
        .and_then(Value::as_object)
        .and_then(|meta| meta.get("io.modelcontextprotocol/subscriptionId"))
}

/// The notification types a `notifications/subscriptions/acknowledged` agrees to (wire input);
/// others are left out.
pub fn read_subscription_filter(params: Option<&Value>) -> SubscriptionFilter {
    let Some(value) = params
        .and_then(Value::as_object)
        .and_then(|object| object.get("notifications"))
        .and_then(Value::as_object)
    else {
        return SubscriptionFilter::default();
    };
    let resource_subscriptions = value
        .get("resourceSubscriptions")
        .and_then(Value::as_array)
        .and_then(|uris| {
            uris.iter()
                .map(|uri| uri.as_str().map(str::to_string))
                .collect::<Option<Vec<String>>>()
        });
    SubscriptionFilter {
        tools_list_changed: value.get("toolsListChanged").and_then(Value::as_bool),
        prompts_list_changed: value.get("promptsListChanged").and_then(Value::as_bool),
        resources_list_changed: value.get("resourcesListChanged").and_then(Value::as_bool),
        resource_subscriptions,
    }
}
