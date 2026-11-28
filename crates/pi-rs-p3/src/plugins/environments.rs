//! The `environments` plugin: local and SSH execution environments backed by `pi-rs-env`.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum EnvironmentKind {
    Local,
    Ssh { target: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentInfo {
    pub id: String,
    pub name: String,
    pub kind: EnvironmentKind,
}

/// Returns the default local execution environment backed by `pi-rs-env`.
pub fn local_environment_info() -> EnvironmentInfo {
    EnvironmentInfo {
        id: "local".into(),
        name: "This machine".into(),
        kind: EnvironmentKind::Local,
    }
}
