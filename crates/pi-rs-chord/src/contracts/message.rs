//! Portable message descriptors for flag labels and user-facing denials.
use crate::{
    Error, Result,
    contracts::schema::{arr, nul, num, obj, required, str, union},
    json::{JsonString, JsonValue},
};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MessageParam {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
}
impl MessageParam {
    pub fn to_json_value(&self) -> Result<JsonValue> {
        Ok(match self {
            Self::Null => JsonValue::Null,
            Self::Bool(b) => JsonValue::Bool(*b),
            Self::Number(n) => {
                if !n.is_finite() {
                    return Err(Error::Invalid(
                        "a message's parameter must be a finite number".into(),
                    ));
                }
                JsonValue::Number(*n)
            }
            Self::String(s) => JsonValue::String(JsonString::from(s.as_str())),
        })
    }
    pub fn from_json_value(value: &JsonValue) -> Result<Self> {
        match value {
            JsonValue::Null => Ok(Self::Null),
            JsonValue::Bool(b) => Ok(Self::Bool(*b)),
            JsonValue::Number(n) if n.is_finite() => Ok(Self::Number(*n)),
            JsonValue::String(s) => Ok(Self::String(s.to_utf8()?)),
            _ => Err(Error::Invalid(
                "expected a message parameter (string, finite number, boolean, or null)".into(),
            )),
        }
    }
}
impl From<&str> for MessageParam {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}
impl From<String> for MessageParam {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}
impl From<bool> for MessageParam {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}
impl From<f64> for MessageParam {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}
impl From<i64> for MessageParam {
    fn from(value: i64) -> Self {
        Self::Number(value as f64)
    }
}
impl From<u64> for MessageParam {
    fn from(value: u64) -> Self {
        Self::Number(value as f64)
    }
}
impl From<i32> for MessageParam {
    fn from(value: i32) -> Self {
        Self::Number(f64::from(value))
    }
}
impl From<u32> for MessageParam {
    fn from(value: u32) -> Self {
        Self::Number(f64::from(value))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MessageData {
    pub namespace: String,
    pub key: String,
    pub params: Vec<MessageParam>,
}
impl MessageData {
    pub fn new(
        namespace: impl Into<String>,
        key: impl Into<String>,
        params: Vec<MessageParam>,
    ) -> Self {
        Self {
            namespace: namespace.into(),
            key: key.into(),
            params,
        }
    }
    pub fn to_json_value(&self) -> Result<JsonValue> {
        let params = self
            .params
            .iter()
            .map(MessageParam::to_json_value)
            .collect::<Result<Vec<_>>>()?;
        Ok(JsonValue::Object(IndexMap::from([
            (
                "namespace".into(),
                JsonValue::String(self.namespace.as_str().into()),
            ),
            ("key".into(), JsonValue::String(self.key.as_str().into())),
            ("params".into(), JsonValue::Array(params)),
        ])))
    }
    pub fn from_json_value(value: &JsonValue) -> Result<Self> {
        if !is_message_data(value) {
            return Err(Error::Invalid(
                "expected its label as a message ({ namespace, key, params })".into(),
            ));
        }
        let Some(JsonValue::String(ns)) = value.get("namespace") else {
            return Err(Error::Invalid("missing message namespace".into()));
        };
        let Some(JsonValue::String(key)) = value.get("key") else {
            return Err(Error::Invalid("missing message key".into()));
        };
        let Some(JsonValue::Array(params)) = value.get("params") else {
            return Err(Error::Invalid("missing message params".into()));
        };
        Ok(Self {
            namespace: ns.to_utf8()?,
            key: key.to_utf8()?,
            params: params
                .iter()
                .map(MessageParam::from_json_value)
                .collect::<Result<Vec<_>>>()?,
        })
    }
}

pub fn message_schema() -> JsonValue {
    obj([
        ("namespace", required(str())),
        ("key", required(str())),
        (
            "params",
            required(arr(union([str(), num(), super::schema::bool(), nul()]))),
        ),
    ])
}

pub fn is_message_data(value: &JsonValue) -> bool {
    let JsonValue::Object(map) = value else {
        return false;
    };
    if map.len() != 3 {
        return false;
    }
    let Some(JsonValue::String(_)) = map.get(&JsonString::from("namespace")) else {
        return false;
    };
    let Some(JsonValue::String(_)) = map.get(&JsonString::from("key")) else {
        return false;
    };
    let Some(JsonValue::Array(params)) = map.get(&JsonString::from("params")) else {
        return false;
    };
    params.iter().all(|item| {
        matches!(
            item,
            JsonValue::Null | JsonValue::Bool(_) | JsonValue::String(_)
        ) || matches!(item, JsonValue::Number(n) if n.is_finite())
    })
}

pub fn is_message_data_serde(value: &serde_json::Value) -> bool {
    let Some(map) = value.as_object() else {
        return false;
    };
    if map.len() != 3 {
        return false;
    }
    if !map
        .get("namespace")
        .is_some_and(serde_json::Value::is_string)
        || !map.get("key").is_some_and(serde_json::Value::is_string)
    {
        return false;
    }
    let Some(params) = map.get("params").and_then(serde_json::Value::as_array) else {
        return false;
    };
    params.iter().all(|item| {
        matches!(
            item,
            serde_json::Value::Null
                | serde_json::Value::Bool(_)
                | serde_json::Value::String(_)
                | serde_json::Value::Number(_)
        )
    })
}
