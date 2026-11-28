//! Provider loading helpers for `p3` plugins over `pi-rs-ai`.

use pi_rs_ai::Model;

/// Looks up built-in models for `provider` from `pi-rs-ai`.
pub fn load_provider_models(provider: &str) -> Vec<Model> {
    pi_rs_ai::compat::get_models(provider)
        .map(|list| list.into_iter().cloned().collect())
        .unwrap_or_default()
}

/// Lists all built-in provider identifiers known to `pi-rs-ai`.
pub fn builtin_provider_ids() -> Vec<String> {
    pi_rs_ai::compat::get_providers()
        .map(|list| list.into_iter().map(str::to_owned).collect())
        .unwrap_or_default()
}
