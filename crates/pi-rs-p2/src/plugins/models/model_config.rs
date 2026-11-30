//! Immutable, credential-blind `models.json` parser and validator.
//!
//! Port of `apps/p2/plugins/models/model-config.ts`.

use std::path::Path;

use indexmap::IndexMap;
use pi_rs_ai::{
    ModelCost, ModelCostTier, ModelInputLimits, ModelInputModality, ModelPromptCache,
    SamplingParams, ThinkingLevel,
};
use serde::Deserialize;
use serde_json::{Map, Value};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsJsonCostOverride {
    pub input: Option<f64>,
    pub output: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    pub tiers: Option<Vec<ModelCostTier>>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsJsonModel {
    pub id: String,
    pub name: Option<String>,
    pub api: Option<String>,
    pub base_url: Option<String>,
    pub reasoning: Option<bool>,
    pub thinking_level_map: Option<IndexMap<ThinkingLevel, Option<String>>>,
    pub input: Option<Vec<ModelInputModality>>,
    pub input_limits: Option<ModelInputLimits>,
    pub cost: Option<ModelCost>,
    pub prompt_cache: Option<ModelPromptCache>,
    pub context_window: Option<u64>,
    pub max_tokens: Option<u64>,
    pub sampling_params: Option<SamplingParams>,
    pub headers: Option<IndexMap<String, String>>,
    pub compat: Option<Map<String, Value>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsJsonModelOverride {
    pub name: Option<String>,
    pub reasoning: Option<bool>,
    pub thinking_level_map: Option<IndexMap<ThinkingLevel, Option<String>>>,
    pub input: Option<Vec<ModelInputModality>>,
    pub input_limits: Option<ModelInputLimits>,
    pub cost: Option<ModelsJsonCostOverride>,
    pub prompt_cache: Option<ModelPromptCache>,
    pub context_window: Option<u64>,
    pub max_tokens: Option<u64>,
    pub sampling_params: Option<SamplingParams>,
    pub headers: Option<IndexMap<String, String>>,
    pub compat: Option<Map<String, Value>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsJsonProvider {
    pub name: Option<String>,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub api: Option<String>,
    pub oauth: Option<String>,
    pub headers: Option<IndexMap<String, String>>,
    pub compat: Option<Map<String, Value>>,
    pub auth_header: Option<bool>,
    pub models: Option<Vec<ModelsJsonModel>>,
    pub model_overrides: Option<IndexMap<String, ModelsJsonModelOverride>>,
}

#[derive(Clone, Debug, Deserialize)]
struct ModelsJsonRoot {
    providers: IndexMap<String, ModelsJsonProvider>,
}

/// One immutable load of `<dataDir>/models.json`.
#[derive(Clone, Debug, Default)]
pub struct ModelConfig {
    providers: IndexMap<String, ModelsJsonProvider>,
    error: Option<String>,
}

impl ModelConfig {
    pub async fn load(path: &Path) -> Self {
        let raw = match tokio::fs::read_to_string(path).await {
            Ok(content) => content,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(err) => {
                return Self {
                    providers: IndexMap::new(),
                    error: Some(format!(
                        "Failed to load models.json: {err}\n\nFile: {}",
                        path.display()
                    )),
                };
            }
        };
        Self::parse(&raw, path)
    }

    pub fn parse(raw: &str, path: &Path) -> Self {
        let stripped = strip_json_comments(raw.strip_prefix('\u{feff}').unwrap_or(raw));
        let value: Value = match serde_json::from_str(&stripped) {
            Ok(val) => val,
            Err(_) => {
                return Self {
                    providers: IndexMap::new(),
                    error: Some(format!(
                        "Invalid models.json syntax. File: {}",
                        path.display()
                    )),
                };
            }
        };
        if !value.is_object() {
            return Self {
                providers: IndexMap::new(),
                error: Some(format!(
                    "Invalid models.json schema: root must be an object. File: {}",
                    path.display()
                )),
            };
        }
        let parsed: ModelsJsonRoot = match serde_json::from_value(value) {
            Ok(root) => root,
            Err(err) => {
                return Self {
                    providers: IndexMap::new(),
                    error: Some(format!(
                        "Invalid models.json schema: {err}\n\nFile: {}",
                        path.display()
                    )),
                };
            }
        };

        for (provider_id, provider) in &parsed.providers {
            if let Some(ref oauth) = provider.oauth
                && oauth != "radius"
            {
                return Self {
                    providers: IndexMap::new(),
                    error: Some(format!(
                        "Invalid models.json schema: providers.{provider_id}.oauth must be \"radius\""
                    )),
                };
            }
            if provider.name.as_deref().is_some_and(str::is_empty)
                || provider.base_url.as_deref().is_some_and(str::is_empty)
                || provider.api_key.as_deref().is_some_and(str::is_empty)
                || provider.api.as_deref().is_some_and(str::is_empty)
            {
                return Self {
                    providers: IndexMap::new(),
                    error: Some(format!(
                        "Invalid models.json schema: providers.{provider_id} has an empty string field"
                    )),
                };
            }
            if let Some(models) = &provider.models {
                for (idx, model) in models.iter().enumerate() {
                    if model.id.is_empty()
                        || model.name.as_deref().is_some_and(str::is_empty)
                        || model.api.as_deref().is_some_and(str::is_empty)
                        || model.base_url.as_deref().is_some_and(str::is_empty)
                    {
                        return Self {
                            providers: IndexMap::new(),
                            error: Some(format!(
                                "Invalid models.json schema: providers.{provider_id}.models.{idx} has an empty string field"
                            )),
                        };
                    }
                }
            }
        }

        Self {
            providers: parsed.providers,
            error: None,
        }
    }

    pub fn provider_ids(&self) -> impl Iterator<Item = &str> {
        self.providers.keys().map(String::as_str)
    }

    pub fn get_provider(&self, id: &str) -> Option<&ModelsJsonProvider> {
        self.providers.get(id)
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

/// Strips JSONC `//` line comments and `/* ... */` block comments outside of string literals.
fn strip_json_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;

    while let Some(ch) = chars.next() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }

        if ch == '"' {
            in_string = true;
            out.push(ch);
            continue;
        }

        if ch == '/' {
            match chars.peek() {
                Some('/') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if c == '\n' {
                            out.push('\n');
                            break;
                        }
                    }
                    continue;
                }
                Some('*') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '*' && chars.peek() == Some(&'/') {
                            chars.next();
                            break;
                        }
                        if c == '\n' {
                            out.push('\n');
                        }
                    }
                    continue;
                }
                _ => {}
            }
        }

        out.push(ch);
    }

    out
}
