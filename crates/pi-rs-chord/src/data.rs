//! Chord errors, principal identity and compiled schema checks.
use crate::{Error, Result, json::JsonValue};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub mod args;
pub use crate::contracts::message::{MessageData, MessageParam, message_schema};

pub const PROTOCOL_VERSION: u32 = 2;
pub const ERROR_CODES: [&str; 9] = [
    "invalid",
    "contract_mismatch",
    "forbidden",
    "gone",
    "not_ready",
    "released",
    "too_large",
    "unavailable",
    "aborted",
];
pub fn error_reasons(code: &str) -> Option<&'static [&'static str]> {
    Some(match code {
        "invalid" => &[
            "args",
            "params",
            "member",
            "host_address",
            "reentrant",
            "read_after_bulk",
            "cycle",
        ],
        "contract_mismatch" => &["updating"],
        "forbidden" => &["revoked"],
        "gone" | "not_ready" | "aborted" => &[],
        "released" => &["ended", "closed", "settled", "version", "discarded"],
        "too_large" => &["part"],
        "unavailable" => &[
            "locked",
            "park_timeout",
            "busy",
            "storage_failed",
            "undeclared",
            "version",
            "reload_cycle",
        ],
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("{message}")]
#[serde(deny_unknown_fields)]
pub struct ChordError {
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}
impl ChordError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            reason: None,
            message: message.into(),
            details: None,
        }
    }
    pub fn invalid(
        reason: impl Into<String>,
        message: impl Into<String>,
        details: Option<Value>,
    ) -> Self {
        Self {
            code: "invalid".into(),
            reason: Some(reason.into()),
            message: message.into(),
            details,
        }
    }
    pub fn from_json(value: Value) -> Result<Self> {
        let invalid =
            |problem: String| Error::Invalid(format!("Invalid ChordError JSON: {problem}"));
        let object = value
            .as_object()
            .ok_or_else(|| invalid("not an object".into()))?;
        for key in object.keys() {
            if !["code", "reason", "message", "details"].contains(&key.as_str()) {
                return Err(invalid(format!("unknown key {key:?}")));
            }
        }
        let code = object
            .get("code")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("unknown code".into()))?;
        let reasons = error_reasons(code).ok_or_else(|| invalid("unknown code".into()))?;
        let reason = object.get("reason");
        if reason.map_or(code == "invalid", |r| {
            r.as_str().is_none_or(|r| !reasons.contains(&r))
        }) {
            return Err(invalid(format!("reason not allowed for {code}")));
        }
        if !object.get("message").is_some_and(Value::is_string) {
            return Err(invalid("message is not a string".into()));
        }
        Ok(serde_json::from_value(value)?)
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("{message}")]
pub struct PluginError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FailureKind {
    Transient,
    Broken,
    Waiting,
    Denied,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FailureCause {
    pub kind: FailureKind,
    pub error: ChordError,
}

pub fn waiting_for(blocker: &str, error: &ChordError) -> FailureCause {
    let mut root = error.message.as_str();
    while let Some(after) = root.strip_prefix("waiting for ") {
        if let Some((_, rest)) = after.split_once(": ") {
            root = rest;
        } else {
            break;
        }
    }
    let mut root: Vec<u16> = root.encode_utf16().collect();
    let mut label: Vec<u16> = blocker.encode_utf16().collect();
    let room = 500 - "waiting for ".len() - ": ".len();
    if label.len() + root.len() > room {
        let root_room = 320.max(room.saturating_sub(label.len()));
        if root.len() > root_room {
            root.truncate(root_room - 1);
            root.push(0x2026);
        }
        if label.len() + root.len() > room {
            label.truncate(room - root.len() - 1);
            label.push(0x2026);
        }
    }
    let version = error.code == "contract_mismatch"
        || (error.code == "unavailable" && error.reason.as_deref() == Some("version"));
    FailureCause {
        kind: FailureKind::Waiting,
        error: ChordError {
            code: "unavailable".into(),
            reason: version.then(|| "version".into()),
            message: format!(
                "waiting for {}: {}",
                String::from_utf16_lossy(&label),
                String::from_utf16_lossy(&root)
            ),
            details: None,
        },
    }
}
pub fn same_json(left: &Value, right: &Value, skip: Option<&str>) -> bool {
    match (left, right) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Number(a), Value::Number(b)) => match (a.as_f64(), b.as_f64()) {
            (Some(x), Some(y)) => x == y,
            _ => a == b,
        },
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same_json(x, y, None))
        }
        (Value::Object(a), Value::Object(b)) => {
            let mut count = 0usize;
            for (k, v) in a {
                if skip == Some(k.as_str()) {
                    continue;
                }
                let Some(other) = b.get(k) else {
                    return false;
                };
                if !same_json(v, other, None) {
                    return false;
                }
                count += 1;
            }
            let expected = b.keys().filter(|k| skip != Some(k.as_str())).count();
            count == expected
        }
        _ => false,
    }
}
pub fn same_json_value(left: &JsonValue, right: &JsonValue, skip: Option<&str>) -> bool {
    match (left, right) {
        (JsonValue::Null, JsonValue::Null) => true,
        (JsonValue::Bool(a), JsonValue::Bool(b)) => a == b,
        (JsonValue::String(a), JsonValue::String(b)) => a == b,
        (JsonValue::Number(a), JsonValue::Number(b)) => a == b,
        (JsonValue::Array(a), JsonValue::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same_json_value(x, y, None))
        }
        (JsonValue::Object(a), JsonValue::Object(b)) => {
            let skip_key = skip.map(crate::json::JsonString::from);
            let mut count = 0usize;
            for (k, v) in a {
                if skip_key.as_ref() == Some(k) {
                    continue;
                }
                let Some(other) = b.get(k) else {
                    return false;
                };
                if !same_json_value(v, other, None) {
                    return false;
                }
                count += 1;
            }
            let expected = b.keys().filter(|k| skip_key.as_ref() != Some(*k)).count();
            count == expected
        }
        _ => false,
    }
}
pub fn same_cause(a: &FailureCause, b: &FailureCause) -> bool {
    a.kind == b.kind
        && a.error.code == b.error.code
        && a.error.reason == b.error.reason
        && a.error.message == b.error.message
        && match (&a.error.details, &b.error.details) {
            (None, None) => true,
            (Some(x), Some(y)) => same_json(x, y, None),
            _ => false,
        }
}

/// Object keys use JavaScript's UTF-16 lexical ordering, not UTF-8 byte ordering.
pub fn sorted_copy(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(sorted_copy).collect()),
        Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            Value::Object(
                keys.into_iter()
                    .map(|k| (k.clone(), sorted_copy(&map[k])))
                    .collect(),
            )
        }
        Value::Number(n) if n.as_f64() == Some(0.0) => json!(0),
        other => other.clone(),
    }
}
pub fn canonical_json(value: &Value) -> Result<String> {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            Ok(format!(
                "{{{}}}",
                keys.into_iter()
                    .map(|key| Ok(format!(
                        "{}:{}",
                        crate::json::JsonString::from(key.as_str()).to_json(),
                        canonical_json(&map[key])?
                    )))
                    .collect::<Result<Vec<_>>>()?
                    .join(",")
            ))
        }
        Value::Array(values) => Ok(format!(
            "[{}]",
            values
                .iter()
                .map(canonical_json)
                .collect::<Result<Vec<_>>>()?
                .join(",")
        )),
        primitive => crate::json::stringify(primitive),
    }
}
pub fn canonical_json_only(value: &JsonValue) -> Result<String> {
    let mut out = String::new();
    write_canonical_json_only(value, &mut out)?;
    Ok(out)
}
fn write_canonical_json_only(value: &JsonValue, out: &mut String) -> Result<()> {
    match value {
        JsonValue::Null => out.push_str("null"),
        JsonValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JsonValue::Number(n) => {
            if !n.is_finite() {
                return Err(ChordError::invalid(
                    "args",
                    format!("a query's arguments are JSON only, not {n}"),
                    None,
                )
                .into());
            }
            out.push_str(&crate::json::number_to_string(*n));
        }
        JsonValue::String(s) => out.push_str(&s.to_json()),
        JsonValue::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical_json_only(item, out)?;
            }
            out.push(']');
        }
        JsonValue::Object(map) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&key.to_json());
                out.push(':');
                write_canonical_json_only(&map[key], out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}
pub fn canonical_schema_json_only(value: &pi_rs_schema::Value) -> Result<String> {
    let mut out = String::new();
    write_canonical_schema_json_only(value, &mut out)?;
    Ok(out)
}
fn write_canonical_schema_json_only(value: &pi_rs_schema::Value, out: &mut String) -> Result<()> {
    match value {
        pi_rs_schema::Value::Null => out.push_str("null"),
        pi_rs_schema::Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        pi_rs_schema::Value::Number(n) => {
            if !n.is_finite() {
                return Err(ChordError::invalid(
                    "args",
                    format!("a query's arguments are JSON only, not {n}"),
                    None,
                )
                .into());
            }
            out.push_str(&crate::json::number_to_string(*n));
        }
        pi_rs_schema::Value::String(s) => {
            out.push_str(&crate::json::JsonString::from(s.as_str()).to_json())
        }
        pi_rs_schema::Value::Bytes(_)
        | pi_rs_schema::Value::BigInt(_)
        | pi_rs_schema::Value::Undefined => {
            return Err(ChordError::invalid(
                "args",
                "a query's arguments are JSON only, not bytes",
                None,
            )
            .into());
        }
        pi_rs_schema::Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical_schema_json_only(item, out)?;
            }
            out.push(']');
        }
        pi_rs_schema::Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            out.push('{');
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&crate::json::JsonString::from(key.as_str()).to_json());
                out.push(':');
                write_canonical_schema_json_only(&map[key], out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}
pub fn principal_key(principal: &Value) -> Result<String> {
    canonical_json(principal)
}
pub fn principal_json(principal: &Value) -> Result<String> {
    crate::json::stringify(principal)
}
pub fn same_principal(principal: Option<&Value>, other: &Value) -> Result<bool> {
    Ok(match principal {
        Some(principal) => principal_key(principal)? == principal_key(other)?,
        None => false,
    })
}
pub fn join_key(parts: &[String]) -> String {
    if !parts.iter().any(|p| p.contains(['\\', '|'])) {
        return parts.join("|");
    }
    parts
        .iter()
        .map(|p| p.replace('\\', "\\\\").replace('|', "\\|"))
        .collect::<Vec<_>>()
        .join("|")
}

pub struct Validator {
    inner: pi_rs_schema::Validator,
    schema: Value,
}
impl Validator {
    pub fn compile(schema: &Value) -> Result<Self> {
        let inner = pi_rs_schema::compile(schema).map_err(|e| Error::Invalid(e.to_string()))?;
        Ok(Self {
            inner,
            schema: schema.clone(),
        })
    }
    pub fn check(&self, value: &Value, reason: &str) -> Result<()> {
        let value = schema_value_with_bytes(value, &self.schema);
        if self.inner.check(&value) {
            return Ok(());
        }
        let errors = self.inner.errors(&value);
        let first = errors
            .first()
            .ok_or_else(|| Error::Invalid("validator rejected without explanation".into()))?;
        let path = if first.path.is_empty() {
            "/"
        } else {
            &first.path
        };
        Err(ChordError::invalid(
            reason,
            format!(
                "{reason}{}: {}",
                if path == "/" { "" } else { path },
                first.message
            ),
            Some(json!({"path":path})),
        )
        .into())
    }
}

pub(crate) fn schema_value_with_bytes(value: &Value, schema: &Value) -> pi_rs_schema::Value {
    let Some(obj) = schema.as_object() else {
        return pi_rs_schema::Value::from(value);
    };
    if matches!(obj.get("type").and_then(Value::as_str), Some("bytes")) {
        if let Value::Array(items) = value {
            let mut bytes = Vec::with_capacity(items.len());
            let mut all_u8 = true;
            for item in items {
                if let Some(n) = item.as_u64().and_then(|v| u8::try_from(v).ok()) {
                    bytes.push(n);
                } else {
                    all_u8 = false;
                    break;
                }
            }
            if all_u8 {
                return pi_rs_schema::Value::Bytes(bytes);
            }
        }
        return pi_rs_schema::Value::from(value);
    }
    if let Some(branches) = obj.get("anyOf").and_then(Value::as_array) {
        for branch in branches {
            let converted = schema_value_with_bytes(value, branch);
            if pi_rs_schema::compile(branch).is_ok_and(|validator| validator.check(&converted)) {
                return converted;
            }
        }
    }
    match value {
        Value::Object(map) => {
            let props = obj.get("properties").and_then(Value::as_object);
            let additional = obj
                .get("patternProperties")
                .and_then(|patterns| patterns.get("^.*$"))
                .or_else(|| obj.get("additionalProperties"));
            let mut out = Vec::with_capacity(map.len());
            for (k, v) in map {
                let converted = if let Some(prop_schema) = props.and_then(|p| p.get(k)) {
                    schema_value_with_bytes(v, prop_schema)
                } else if let Some(add_schema) = additional {
                    schema_value_with_bytes(v, add_schema)
                } else {
                    pi_rs_schema::Value::from(v)
                };
                out.push((k.clone(), converted));
            }
            pi_rs_schema::Value::Object(out.into_iter().collect())
        }
        Value::Array(items) => {
            if let Some(item_schema) = obj.get("items") {
                pi_rs_schema::Value::Array(
                    items
                        .iter()
                        .map(|v| schema_value_with_bytes(v, item_schema))
                        .collect(),
                )
            } else {
                pi_rs_schema::Value::from(value)
            }
        }
        _ => pi_rs_schema::Value::from(value),
    }
}
