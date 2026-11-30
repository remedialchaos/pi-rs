//! `models.json` provider/model composition over `pi_rs_ai::registry::Models`.
//!
//! Port of `apps/p2/plugins/models/provider-config.ts`.

use std::sync::{Arc, RwLock};

use futures_util::future::BoxFuture;
use indexmap::IndexMap;
use pi_rs_ai::{
    AnyModel, Api, BaseModel, Model, ModelImageInputLimits, ModelImageResizeOptions,
    ModelInputLimits, ModelInputModality, ModelPromptCache, Provider,
    auth::{AuthContext, ProviderAuth, SystemAuthContext},
    providers::{env_api_key_auth, keyless_auth},
    registry::Models,
};
use serde_json::{Map, Value};

use super::{
    config_value::{resolve_config_value_uncached, resolve_headers_or_err},
    model_config::{ModelConfig, ModelsJsonModel, ModelsJsonModelOverride, ModelsJsonProvider},
};

const SYNTHETIC_KEY_PREFIX: &str = "__p2_models_json_api_key__:";

/// Dynamic `AuthContext` that resolves configured `models.json` `apiKey` values (including `!cmd`,
/// `$ENV`, `${VAR}`, and literals) when `pi-rs-ai` resolves a custom provider's API key, while
/// delegating all ordinary environment variables to `SystemAuthContext`.
#[derive(Default)]
pub struct ModelsAuthContext {
    configured_keys: RwLock<IndexMap<String, String>>,
}

impl ModelsAuthContext {
    pub fn set_configured_keys(&self, keys: IndexMap<String, String>) {
        *self
            .configured_keys
            .write()
            .unwrap_or_else(|e| e.into_inner()) = keys;
    }

    fn resolve_synthetic(&self, name: &str) -> Option<String> {
        let provider_id = name.strip_prefix(SYNTHETIC_KEY_PREFIX)?;
        let raw = self
            .configured_keys
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(provider_id)?
            .clone();
        resolve_config_value_uncached(&raw, None)
    }
}

impl AuthContext for ModelsAuthContext {
    fn env<'life0, 'life1, 'async_trait>(
        &'life0 self,
        name: &'life1 str,
    ) -> BoxFuture<'async_trait, Option<String>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        let synthetic = self.resolve_synthetic(name);
        let name_owned = name.to_owned();
        Box::pin(async move {
            if synthetic.is_some() {
                return synthetic;
            }
            SystemAuthContext.env(&name_owned).await
        })
    }

    fn file_exists<'life0, 'life1, 'async_trait>(
        &'life0 self,
        path: &'life1 str,
    ) -> BoxFuture<'async_trait, bool>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        let path_owned = path.to_owned();
        Box::pin(async move { SystemAuthContext.file_exists(&path_owned).await })
    }
}

fn synthetic_key_name(provider_id: &str) -> String {
    format!("{SYNTHETIC_KEY_PREFIX}{provider_id}")
}

fn merge_headers(
    sources: &[Option<&IndexMap<String, String>>],
) -> Option<IndexMap<String, String>> {
    let mut by_lower: IndexMap<String, (String, String)> = IndexMap::new();
    for source in sources.iter().flatten() {
        for (name, value) in *source {
            by_lower.insert(name.to_ascii_lowercase(), (name.clone(), value.clone()));
        }
    }
    if by_lower.is_empty() {
        None
    } else {
        Some(by_lower.into_values().collect())
    }
}

fn merge_compat(
    base: Option<&Map<String, Value>>,
    override_compat: Option<&Map<String, Value>>,
) -> Option<Map<String, Value>> {
    let Some(override_compat) = override_compat else {
        return base.cloned();
    };
    let mut merged = base.cloned().unwrap_or_default();
    for (k, v) in override_compat {
        merged.insert(k.clone(), v.clone());
    }
    for key in [
        "openRouterRouting",
        "vercelGatewayRouting",
        "chatTemplateKwargs",
        "chatTemplateArgs",
    ] {
        let base_val = base.and_then(|b| b.get(key));
        let over_val = override_compat.get(key);
        if base_val.is_some_and(Value::is_object) || over_val.is_some_and(Value::is_object) {
            let mut nested = base_val
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            if let Some(over_obj) = over_val.and_then(Value::as_object) {
                for (nk, nv) in over_obj {
                    nested.insert(nk.clone(), nv.clone());
                }
            }
            merged.insert(key.to_owned(), Value::Object(nested));
        }
    }
    Some(merged)
}

fn merge_input_limits(
    base: Option<&ModelInputLimits>,
    override_limits: Option<&ModelInputLimits>,
) -> Option<ModelInputLimits> {
    let Some(over) = override_limits else {
        return base.cloned();
    };
    let images = match (&over.images, base.and_then(|b| b.images.as_ref())) {
        (Some(over_img), base_img) => {
            let resize = match (&over_img.resize, base_img.and_then(|b| b.resize.as_ref())) {
                (Some(or), Some(br)) => Some(ModelImageResizeOptions {
                    max_width: or.max_width.or(br.max_width),
                    max_height: or.max_height.or(br.max_height),
                    max_bytes: or.max_bytes.or(br.max_bytes),
                    jpeg_quality: or.jpeg_quality.or(br.jpeg_quality),
                }),
                (Some(or), None) => Some(or.clone()),
                (None, br) => br.cloned(),
            };
            Some(ModelImageInputLimits {
                resize,
                max_per_message: over_img
                    .max_per_message
                    .or_else(|| base_img.and_then(|b| b.max_per_message)),
                max_per_request: over_img
                    .max_per_request
                    .or_else(|| base_img.and_then(|b| b.max_per_request)),
            })
        }
        (None, base_img) => base_img.cloned(),
    };
    Some(ModelInputLimits {
        max_request_bytes: over
            .max_request_bytes
            .or_else(|| base.and_then(|b| b.max_request_bytes)),
        images,
    })
}

fn apply_model_override(
    mut model: Model,
    override_cfg: &ModelsJsonModelOverride,
) -> Result<Model, String> {
    if let Some(ref name) = override_cfg.name {
        model.base.name.clone_from(name);
    }
    if let Some(reasoning) = override_cfg.reasoning {
        model.reasoning = reasoning;
    }
    if let Some(ref map) = override_cfg.thinking_level_map {
        let mut next = model.thinking_level_map.unwrap_or_default();
        for (k, v) in map {
            next.insert(*k, v.clone());
        }
        model.thinking_level_map = Some(next);
    }
    if let Some(ref input) = override_cfg.input {
        model.base.input.clone_from(input);
    }
    model.base.input_limits = merge_input_limits(
        model.base.input_limits.as_ref(),
        override_cfg.input_limits.as_ref(),
    );
    if let Some(ref cost) = override_cfg.cost {
        if let Some(input) = cost.input {
            model.base.cost.rates.input = input;
        }
        if let Some(output) = cost.output {
            model.base.cost.rates.output = output;
        }
        if let Some(cache_read) = cost.cache_read {
            model.base.cost.rates.cache_read = cache_read;
        }
        if let Some(cache_write) = cost.cache_write {
            model.base.cost.rates.cache_write = cache_write;
        }
        if let Some(ref tiers) = cost.tiers {
            model.base.cost.tiers.clone_from(tiers);
        }
    }
    if let Some(ref pc) = override_cfg.prompt_cache {
        let prev = model.prompt_cache.unwrap_or_default();
        model.prompt_cache = Some(ModelPromptCache {
            short: pc.short.or(prev.short),
            long: pc.long.or(prev.long),
        });
    }
    if let Some(context_window) = override_cfg.context_window {
        if context_window == 0 {
            return Err(format!(
                "Provider {}, model {}: invalid contextWindow",
                model.base.provider, model.base.id
            ));
        }
        model.context_window = context_window;
    }
    if let Some(max_tokens) = override_cfg.max_tokens {
        if max_tokens == 0 {
            return Err(format!(
                "Provider {}, model {}: invalid maxTokens",
                model.base.provider, model.base.id
            ));
        }
        model.max_tokens = max_tokens;
    }
    if let Some(ref sp) = override_cfg.sampling_params {
        let mut next = model.sampling_params.unwrap_or_default();
        for (k, v) in sp {
            next.insert(k.clone(), v.clone());
        }
        model.sampling_params = Some(next);
    }
    if let Some(ref raw_headers) = override_cfg.headers {
        let resolved = resolve_headers_or_err(Some(raw_headers), "configured model", None)?;
        model.base.headers = merge_headers(&[model.base.headers.as_ref(), resolved.as_ref()]);
    }
    model.compat = merge_compat(model.compat.as_ref(), override_cfg.compat.as_ref());
    Ok(model)
}

fn find_model_defaults<'a>(
    models: &'a [AnyModel],
    model_id: &str,
    api: Option<&str>,
) -> Option<&'a Model> {
    let chat_models: Vec<&Model> = models
        .iter()
        .filter_map(|m| match m {
            AnyModel::Chat(chat) => Some(chat),
            _ => None,
        })
        .collect();
    chat_models
        .iter()
        .copied()
        .find(|m| m.base.id == model_id)
        .or_else(|| {
            api.and_then(|wanted| {
                chat_models
                    .iter()
                    .copied()
                    .find(|m| m.base.api.as_str() == wanted)
            })
        })
        .or_else(|| {
            chat_models
                .iter()
                .copied()
                .find(|m| m.base.api == Api::OpenAiCompletions)
        })
        .or_else(|| chat_models.first().copied())
}

fn model_from_json(
    provider_id: &str,
    definition: &ModelsJsonModel,
    provider_config: &ModelsJsonProvider,
    defaults: Option<&Model>,
) -> Result<Model, String> {
    let api_str = definition
        .api
        .as_deref()
        .or(provider_config.api.as_deref())
        .or_else(|| defaults.map(|m| m.base.api.as_str()))
        .ok_or_else(|| {
            format!(
                "Provider {provider_id}, model {}: no \"api\" specified. Set at provider or model level.",
                definition.id
            )
        })?;
    let base_url = definition
        .base_url
        .as_deref()
        .or(provider_config.base_url.as_deref())
        .or_else(|| defaults.map(|m| m.base.base_url.as_str()))
        .ok_or_else(|| {
            format!("Provider {provider_id}: \"baseUrl\" is required when defining custom models.")
        })?;
    if definition.context_window == Some(0) {
        return Err(format!(
            "Provider {provider_id}, model {}: invalid contextWindow",
            definition.id
        ));
    }
    if definition.max_tokens == Some(0) {
        return Err(format!(
            "Provider {provider_id}, model {}: invalid maxTokens",
            definition.id
        ));
    }
    let resolved_headers = match definition.headers.as_ref() {
        Some(raw) => resolve_headers_or_err(Some(raw), "configured model", None)?,
        None => None,
    };

    Ok(Model {
        base: BaseModel {
            id: definition.id.clone(),
            name: definition
                .name
                .clone()
                .unwrap_or_else(|| definition.id.clone()),
            api: Api::from(api_str),
            provider: provider_id.to_owned(),
            base_url: base_url.to_owned(),
            input: definition
                .input
                .clone()
                .unwrap_or_else(|| vec![ModelInputModality::Text]),
            input_limits: definition.input_limits.clone(),
            cost: definition.cost.clone().unwrap_or_default(),
            headers: resolved_headers,
        },
        kind: None,
        reasoning: definition.reasoning.unwrap_or(false),
        thinking_level_map: definition.thinking_level_map.clone(),
        prompt_cache: definition.prompt_cache,
        context_window: definition.context_window.unwrap_or(128_000),
        max_tokens: definition.max_tokens.unwrap_or(16_384),
        sampling_params: definition.sampling_params.clone(),
        sampling_params_by_thinking_level: None,
        compat: merge_compat(provider_config.compat.as_ref(), definition.compat.as_ref()),
    })
}

fn is_supported_custom_api(api: &Api) -> bool {
    matches!(
        api,
        Api::OpenAiCompletions
            | Api::OpenAiResponses
            | Api::AnthropicMessages
            | Api::GoogleGenerativeAi
    )
}

fn apply_models_json(
    provider_id: &str,
    base_models: &[AnyModel],
    config: &ModelsJsonProvider,
) -> Result<Vec<AnyModel>, String> {
    if config.oauth.is_some() && config.base_url.is_none() {
        return Err(format!(
            "Provider {provider_id}: \"baseUrl\" is required when \"oauth\" is set."
        ));
    }
    let has_overrides = config
        .model_overrides
        .as_ref()
        .is_some_and(|map| !map.is_empty());
    let has_models = config.models.as_ref().is_some_and(|list| !list.is_empty());
    if !has_models
        && config.base_url.is_none()
        && config.headers.is_none()
        && config.compat.is_none()
        && !has_overrides
        && config.api_key.is_none()
        && config.oauth.is_none()
        && config.auth_header.is_none()
    {
        return Err(format!(
            "Provider {provider_id}: must specify \"baseUrl\", \"headers\", \"compat\", \"modelOverrides\", or \"models\"."
        ));
    }

    let mut models: Vec<AnyModel> = base_models
        .iter()
        .cloned()
        .map(|model| match model {
            AnyModel::Chat(mut chat) => {
                if config.oauth.as_deref() != Some("radius")
                    && let Some(ref url) = config.base_url
                {
                    chat.base.base_url.clone_from(url);
                }
                chat.compat = merge_compat(chat.compat.as_ref(), config.compat.as_ref());
                AnyModel::Chat(chat)
            }
            AnyModel::Image(mut img) => {
                if config.oauth.as_deref() != Some("radius")
                    && let Some(ref url) = config.base_url
                {
                    img.base.base_url.clone_from(url);
                }
                AnyModel::Image(img)
            }
            AnyModel::Classifier(mut cls) => {
                if config.oauth.as_deref() != Some("radius")
                    && let Some(ref url) = config.base_url
                {
                    cls.base.base_url.clone_from(url);
                }
                AnyModel::Classifier(cls)
            }
        })
        .collect();

    for definition in config.models.as_deref().unwrap_or(&[]) {
        let existing_index = models
            .iter()
            .position(|m| matches!(m, AnyModel::Chat(chat) if chat.base.id == definition.id));
        let defaults = find_model_defaults(
            &models,
            &definition.id,
            definition.api.as_deref().or(config.api.as_deref()),
        );
        let model = model_from_json(provider_id, definition, config, defaults)?;
        if let Some(idx) = existing_index {
            models[idx] = AnyModel::Chat(model);
        } else {
            models.push(AnyModel::Chat(model));
        }
    }

    if let Some(ref overrides) = config.model_overrides {
        for model in &mut models {
            if let AnyModel::Chat(chat) = model
                && let Some(override_cfg) = overrides.get(&chat.base.id)
            {
                let updated = apply_model_override(chat.clone(), override_cfg)?;
                *chat = updated;
            }
        }
    }

    Ok(models)
}

fn compose_provider(
    id: &str,
    base: Option<Provider>,
    config: &ModelsJsonProvider,
    configured_keys: &mut IndexMap<String, String>,
) -> Result<Provider, String> {
    if config.oauth.is_some() {
        return Err(
            "Custom OAuth catalogs are not supported; use a built-in OAuth provider".to_owned(),
        );
    }
    let base_models: Vec<AnyModel> = base.as_ref().map(|p| p.models.to_vec()).unwrap_or_default();
    let models = apply_models_json(id, &base_models, config)?;

    let mut provider = base.unwrap_or_else(|| Provider::new(id, id));
    if let Some(ref name) = config.name {
        provider.name.clone_from(name);
    }
    if let Some(ref base_url) = config.base_url {
        provider.base_url = Some(base_url.clone());
    }

    for model in &models {
        if let AnyModel::Chat(chat) = model
            && !provider.chat_apis.contains(&chat.base.api)
        {
            if !is_supported_custom_api(&chat.base.api) {
                return Err("Unsupported custom model API".to_owned());
            }
            provider.chat_apis.insert(chat.base.api.clone());
        }
    }

    let resolved_provider_headers = match config.headers.as_ref() {
        Some(raw) => resolve_headers_or_err(Some(raw), "configured provider", None)?,
        None => None,
    };
    let mut merged_headers = merge_headers(&[
        provider.headers.as_ref(),
        resolved_provider_headers.as_ref(),
    ]);

    if let Some(ref api_key_raw) = config.api_key {
        configured_keys.insert(id.to_owned(), api_key_raw.clone());
        let label = provider
            .auth
            .api_key
            .as_ref()
            .map(|a| a.name().to_owned())
            .unwrap_or_else(|| "API key".to_owned());
        provider.auth.api_key = Some(env_api_key_auth(label, [synthetic_key_name(id)]));
        if config.auth_header == Some(true)
            && let Some(resolved_key) = resolve_config_value_uncached(api_key_raw, None)
        {
            let auth_hdr =
                IndexMap::from([("Authorization".to_owned(), format!("Bearer {resolved_key}"))]);
            merged_headers = merge_headers(&[merged_headers.as_ref(), Some(&auth_hdr)]);
        }
    } else if provider.auth.api_key.is_none() && provider.auth.oauth.is_none() {
        provider.auth = ProviderAuth {
            api_key: Some(keyless_auth()),
            oauth: None,
        };
    }

    provider.headers = merged_headers;
    provider.models = models.into();
    Ok(provider)
}

/// Validates and applies `config` onto `models`, returning the map of provider ID -> raw `apiKey`
/// config values for `ModelsAuthContext`.
pub fn apply_model_config(
    models: &Models,
    config: &ModelConfig,
) -> Result<IndexMap<String, String>, String> {
    let mut composed = Vec::new();
    let mut configured_keys = IndexMap::new();
    for id in config.provider_ids() {
        if let Some(provider_cfg) = config.get_provider(id) {
            let base = models.get_provider(id);
            let next = compose_provider(id, base, provider_cfg, &mut configured_keys)?;
            composed.push(next);
        }
    }
    for provider in composed {
        models.set_provider(provider);
    }
    Ok(configured_keys)
}

pub fn new_auth_context() -> Arc<ModelsAuthContext> {
    Arc::new(ModelsAuthContext::default())
}
