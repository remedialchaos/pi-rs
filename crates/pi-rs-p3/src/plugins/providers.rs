//! The `providers` plugin: login kind, built-in catalogs via `pi-rs-ai`, and catalog refresh.

use std::sync::{Arc, Mutex};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginInfo {
    pub id: String,
    pub provider: String,
    pub label: String,
}

#[derive(Default)]
pub struct ProvidersStore {
    logins: Mutex<IndexMap<String, LoginInfo>>,
}

impl ProvidersStore {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn put_login(&self, login: LoginInfo) {
        self.logins
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(login.id.clone(), login);
    }

    pub fn list_logins(&self) -> Vec<LoginInfo> {
        self.logins
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .cloned()
            .collect()
    }

    pub fn builtin_providers(&self) -> Vec<String> {
        crate::api::v1::providers::builtin_provider_ids()
    }
}
