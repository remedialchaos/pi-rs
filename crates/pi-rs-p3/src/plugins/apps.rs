//! The `apps` plugin: app catalog, chrome mode, and app admission.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppChrome {
    Bar,
    Button,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfo {
    pub id: String,
    pub title: String,
    pub chrome: AppChrome,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppAdmission {
    pub kind: String,
    pub id: String,
    pub owner: bool,
    pub groups: Vec<String>,
}
