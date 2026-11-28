//! The `transcript` plugin: `Transcript` contract types (`EntriesQuery`, `EntriesPage`, `Send`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const TRANSCRIPT_WRITES: &[&str] = &["send", "stop"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntriesQuery {
    pub before: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EntriesPage {
    pub items: Vec<Value>,
    pub more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Send {
    pub text: String,
    #[serde(rename = "requestId")]
    pub request_id: String,
}
