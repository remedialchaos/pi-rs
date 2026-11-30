//! Resource observer for `settings.json`, `models.json`, `models-store.json`, and `auth.json`.

use std::{
    collections::HashSet,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};

use indexmap::IndexMap;
use pi_rs_ai::{
    auth::{CredentialInfo, CredentialStore, FileCredentialStore, LoginOptions},
    models_store::{InMemoryModelsStore, ModelsStore, ModelsStoreEntry},
    registry::{Models, ModelsOptions, RefreshOptions},
};
use pi_rs_chord::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use super::{
    model_config::ModelConfig,
    provider_config::{ModelsAuthContext, apply_model_config, new_auth_context},
};

/// Native service key under which `ModelResources` is published via `install_service`.
pub const MODEL_RESOURCES_SERVICE: &str = "p2.model-resources-state";

const WATCH_POLL_INTERVAL: Duration = Duration::from_millis(200);
const WATCHED_FILES: [&str; 4] = [
    "settings.json",
    "models.json",
    "models-store.json",
    "auth.json",
];

type FileStamp = Option<(SystemTime, u64)>;
type WatchedStamps = [FileStamp; 4];

fn file_stamp(path: &Path) -> FileStamp {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    Some((modified, meta.len()))
}

fn directory_stamps(directory: &Path) -> WatchedStamps {
    [
        file_stamp(&directory.join(WATCHED_FILES[0])),
        file_stamp(&directory.join(WATCHED_FILES[1])),
        file_stamp(&directory.join(WATCHED_FILES[2])),
        file_stamp(&directory.join(WATCHED_FILES[3])),
    ]
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub provider: String,
    pub model_id: String,
    pub name: String,
    pub thinking_levels: Vec<String>,
    pub context_window: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelChoice {
    pub provider: String,
    pub model_id: String,
    pub thinking_level: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceError {
    pub resource: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginMethodInfo {
    #[serde(rename = "type")]
    pub kind: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSummary {
    pub id: String,
    pub name: String,
    pub auth_methods: Vec<String>,
    pub login_methods: Vec<LoginMethodInfo>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceSnapshot {
    pub version: u64,
    pub settings: Value,
    pub credentials: Vec<CredentialInfo>,
    pub providers: Vec<ProviderSummary>,
    pub models: Vec<ModelInfo>,
    pub errors: Vec<ResourceError>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelSummary {
    pub models: Vec<ModelInfo>,
    pub default_model: Option<ModelChoice>,
    pub errors: Vec<String>,
}

pub struct ModelResources {
    pub directory: PathBuf,
    pub fake: bool,
    pub default_model_override: Option<(String, String)>,
    pub credentials: FileCredentialStore,
    pub model_store: Arc<InMemoryModelsStore>,
    pub models: Models,
    auth_context: Arc<ModelsAuthContext>,
    known_store_providers: tokio::sync::Mutex<HashSet<String>>,
    settings: RwLock<Value>,
    credentials_cache: RwLock<Vec<CredentialInfo>>,
    errors: RwLock<Vec<ResourceError>>,
    revision: AtomicU64,
    changes: watch::Sender<u64>,
    last_stamps: Mutex<WatchedStamps>,
    watcher: Mutex<Option<tokio::task::AbortHandle>>,
    closed: AtomicBool,
}

impl Drop for ModelResources {
    fn drop(&mut self) {
        self.close();
    }
}

impl ModelResources {
    pub async fn open(directory: PathBuf, fake: bool) -> Result<Arc<Self>> {
        Self::open_with_default(directory, fake, None).await
    }

    pub async fn open_with_default(
        directory: PathBuf,
        fake: bool,
        default_model_override: Option<(String, String)>,
    ) -> Result<Arc<Self>> {
        let credentials = FileCredentialStore::new(directory.join("auth.json"));
        let model_store = Arc::new(InMemoryModelsStore::default());
        let auth_context = new_auth_context();
        let models = if fake {
            crate::hosts::worker::fake_models()
        } else {
            Models::builtin(ModelsOptions {
                credentials: Arc::new(credentials.clone()),
                store: model_store.clone(),
                auth_context: auth_context.clone(),
                ..Default::default()
            })
            .map_err(|e| Error::Invalid(e.to_string()))?
        };
        let (changes, _) = watch::channel(0u64);
        let initial_stamps = directory_stamps(&directory);
        let resources = Arc::new(Self {
            directory,
            fake,
            default_model_override,
            credentials,
            model_store,
            models,
            auth_context,
            known_store_providers: tokio::sync::Mutex::new(HashSet::new()),
            settings: RwLock::new(json!({})),
            credentials_cache: RwLock::new(Vec::new()),
            errors: RwLock::new(Vec::new()),
            revision: AtomicU64::new(0),
            changes,
            last_stamps: Mutex::new(initial_stamps),
            watcher: Mutex::new(None),
            closed: AtomicBool::new(false),
        });
        resources.reload().await?;
        resources.start_watcher();
        Ok(resources)
    }

    fn start_watcher(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let handle = tokio::spawn(async move {
            let mut interval = tokio::time::interval(WATCH_POLL_INTERVAL);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            // Skip immediate first tick since `open_with_default` just reloaded.
            interval.tick().await;
            loop {
                interval.tick().await;
                let Some(res) = weak.upgrade() else {
                    break;
                };
                if res.closed.load(Ordering::Acquire) {
                    break;
                }
                let next_stamps = directory_stamps(&res.directory);
                let changed = {
                    let guard = res.last_stamps.lock().unwrap_or_else(|e| e.into_inner());
                    *guard != next_stamps
                };
                if changed {
                    let _ = res.reload().await;
                }
            }
        })
        .abort_handle();
        let mut slot = self.watcher.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(prev) = slot.replace(handle) {
            prev.abort();
        }
    }

    /// Stops the background file watcher cleanly.
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        if let Some(handle) = self
            .watcher
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            handle.abort();
        }
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    pub fn settings(&self) -> Value {
        self.settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    async fn sync_model_store_from_disk(&self) -> std::result::Result<(), String> {
        let store_path = self.directory.join("models-store.json");
        let parsed: IndexMap<String, ModelsStoreEntry> =
            match tokio::fs::read_to_string(&store_path).await {
                Ok(raw) => {
                    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
                    serde_json::from_str(trimmed).map_err(|_| {
                        "Could not load models resources; keeping last valid state".to_owned()
                    })?
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => IndexMap::new(),
                Err(_) => {
                    return Err(
                        "Could not load models resources; keeping last valid state".to_owned()
                    );
                }
            };

        let signal = LoginOptions::default().signal;
        let mut known = self.known_store_providers.lock().await;
        let next_keys: HashSet<String> = parsed.keys().cloned().collect();
        for old in known.difference(&next_keys) {
            let _ = self.model_store.delete(old, &signal).await;
        }
        for (provider_id, entry) in parsed {
            self.model_store
                .write(&provider_id, entry, &signal)
                .await
                .map_err(|_| {
                    "Could not load models resources; keeping last valid state".to_owned()
                })?;
        }
        *known = next_keys;
        Ok(())
    }

    /// Persists cached provider catalogs from the shared `model_store` to `<dataDir>/models-store.json`.
    pub async fn persist_model_store(&self) -> Result<()> {
        let signal = LoginOptions::default().signal;
        let mut provider_ids: HashSet<String> = self
            .models
            .get_providers()
            .into_iter()
            .map(|p| p.id)
            .collect();
        {
            let known = self.known_store_providers.lock().await;
            provider_ids.extend(known.iter().cloned());
        }

        let mut sorted_ids: Vec<String> = provider_ids.into_iter().collect();
        sorted_ids.sort();
        let mut catalogs: IndexMap<String, ModelsStoreEntry> = IndexMap::new();
        for id in sorted_ids {
            if let Ok(Some(entry)) = self.model_store.read(&id, &signal).await {
                catalogs.insert(id, entry);
            }
        }

        {
            let mut known = self.known_store_providers.lock().await;
            *known = catalogs.keys().cloned().collect();
        }

        let store_path = self.directory.join("models-store.json");
        if catalogs.is_empty() && !tokio::fs::try_exists(&store_path).await.unwrap_or(false) {
            return Ok(());
        }
        tokio::fs::create_dir_all(&self.directory).await?;
        let dir = self.directory.clone();
        let bytes = serde_json::to_vec_pretty(&catalogs)?;
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
            tmp.write_all(&bytes)?;
            tmp.write_all(b"\n")?;
            tmp.persist(&store_path).map_err(|e| e.error)?;
            Ok(())
        })
        .await
        .map_err(|e| Error::Invalid(e.to_string()))??;

        let stamps = directory_stamps(&self.directory);
        *self.last_stamps.lock().unwrap_or_else(|e| e.into_inner()) = stamps;
        Ok(())
    }

    async fn reload_models_config(&self) -> std::result::Result<(), String> {
        if self.fake {
            let models_path = self.directory.join("models.json");
            if tokio::fs::try_exists(&models_path).await.unwrap_or(false) {
                let config = ModelConfig::load(&models_path).await;
                if config.error().is_some() {
                    return Err(
                        "Could not load models resources; keeping last valid state".to_owned()
                    );
                }
            }
            return Ok(());
        }

        self.sync_model_store_from_disk().await?;

        let models_path = self.directory.join("models.json");
        let config = ModelConfig::load(&models_path).await;
        if config.error().is_some() {
            return Err("Could not load models resources; keeping last valid state".to_owned());
        }

        let next = Models::builtin(ModelsOptions {
            credentials: Arc::new(self.credentials.clone()),
            store: self.model_store.clone(),
            auth_context: self.auth_context.clone(),
            ..Default::default()
        })
        .map_err(|_| "Could not load models resources; keeping last valid state".to_owned())?;

        let restored = next
            .refresh(RefreshOptions {
                providers: None,
                allow_network: false,
                signal: LoginOptions::default().signal,
            })
            .await;
        if !restored.errors.is_empty() {
            return Err("Could not load models resources; keeping last valid state".to_owned());
        }

        let configured_keys = apply_model_config(&next, &config)
            .map_err(|_| "Could not load models resources; keeping last valid state".to_owned())?;

        // Build final providers with restored cached catalogs baked in, then swap onto `self.models`.
        let next_providers: Vec<pi_rs_ai::Provider> = next
            .get_providers()
            .into_iter()
            .map(|mut provider| {
                let catalog = next.get_all_models(Some(&provider.id));
                if !catalog.is_empty() {
                    provider.models = catalog.into();
                }
                provider
            })
            .collect();

        let next_ids: HashSet<String> = next_providers.iter().map(|p| p.id.clone()).collect();
        self.auth_context.set_configured_keys(configured_keys);

        let existing_ids: Vec<String> = self
            .models
            .get_providers()
            .into_iter()
            .map(|p| p.id)
            .collect();
        for id in existing_ids {
            if !next_ids.contains(&id) {
                self.models.delete_provider(&id);
            }
        }
        for provider in next_providers {
            self.models.set_provider(provider);
        }

        Ok(())
    }

    pub async fn reload(&self) -> Result<()> {
        let stamps = directory_stamps(&self.directory);
        *self.last_stamps.lock().unwrap_or_else(|e| e.into_inner()) = stamps;

        let mut errors = Vec::new();

        match read_json_object(&self.directory.join("settings.json")).await {
            Ok(val) => {
                *self.settings.write().unwrap_or_else(|e| e.into_inner()) = val;
            }
            Err(msg) => {
                errors.push(ResourceError {
                    resource: "settings".into(),
                    message: msg,
                });
            }
        }

        if let Err(msg) = self.reload_models_config().await {
            errors.push(ResourceError {
                resource: "models".into(),
                message: msg,
            });
        }

        match self.credentials.list(&LoginOptions::default().signal).await {
            Ok(list) => {
                *self
                    .credentials_cache
                    .write()
                    .unwrap_or_else(|e| e.into_inner()) = list;
            }
            Err(_) => {
                errors.push(ResourceError {
                    resource: "credentials".into(),
                    message: "Could not load credentials resources; keeping last valid state"
                        .into(),
                });
            }
        }

        *self.errors.write().unwrap_or_else(|e| e.into_inner()) = errors;
        self.publish();
        Ok(())
    }

    pub fn publish(&self) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        let next = self.revision.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.changes.send(next);
    }

    pub async fn save_settings(&self, value: Value) -> Result<()> {
        if !value.is_object() {
            return Err(Error::Invalid("settings must be a JSON object".into()));
        }
        tokio::fs::create_dir_all(&self.directory).await?;
        let path = self.directory.join("settings.json");
        let dir = self.directory.clone();
        let bytes = serde_json::to_vec_pretty(&value)?;
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
            tmp.write_all(&bytes)?;
            tmp.write_all(b"\n")?;
            tmp.persist(&path).map_err(|e| e.error)?;
            Ok(())
        })
        .await
        .map_err(|e| Error::Invalid(e.to_string()))??;
        self.reload().await
    }

    pub fn snapshot(&self) -> ResourceSnapshot {
        let settings = self.settings();
        let credentials = self
            .credentials_cache
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let errors = self
            .errors
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let providers = self
            .models
            .get_providers()
            .into_iter()
            .map(|p| {
                let mut auth_methods = Vec::new();
                let mut login_methods = Vec::new();
                if let Some(api_key) = &p.auth.api_key {
                    auth_methods.push("api_key".to_owned());
                    if api_key.interactive() {
                        login_methods.push(LoginMethodInfo {
                            kind: "api_key".to_owned(),
                            label: api_key.name().to_owned(),
                        });
                    }
                }
                if let Some(oauth) = &p.auth.oauth {
                    auth_methods.push("oauth".to_owned());
                    login_methods.push(LoginMethodInfo {
                        kind: "oauth".to_owned(),
                        label: oauth
                            .login_label()
                            .unwrap_or_else(|| oauth.name())
                            .to_owned(),
                    });
                }
                ProviderSummary {
                    id: p.id,
                    name: p.name,
                    auth_methods,
                    login_methods,
                }
            })
            .collect();
        let models = self
            .models
            .get_models(None)
            .into_iter()
            .map(|m| {
                let thinking_levels = m
                    .supported_thinking_levels()
                    .map(|l| l.as_str().to_owned())
                    .collect();
                ModelInfo {
                    provider: m.base.provider,
                    model_id: m.base.id,
                    name: m.base.name,
                    thinking_levels,
                    context_window: m.context_window,
                }
            })
            .collect();

        ResourceSnapshot {
            version: self.revision.load(Ordering::Acquire),
            settings,
            credentials,
            providers,
            models,
            errors,
        }
    }

    pub fn summary(&self) -> ModelSummary {
        let snapshot = self.snapshot();
        let mut signed_in: HashSet<&str> = snapshot
            .credentials
            .iter()
            .map(|c| c.provider_id.as_str())
            .collect();
        if self.fake {
            signed_in.insert("faux");
        }
        let models: Vec<ModelInfo> = snapshot
            .models
            .iter()
            .filter(|m| signed_in.contains(m.provider.as_str()))
            .cloned()
            .collect();

        let configured = snapshot
            .settings
            .get("defaultModel")
            .and_then(|v| {
                let provider = v.get("provider")?.as_str()?.to_owned();
                let model_id = v.get("modelId")?.as_str()?.to_owned();
                Some((provider, model_id))
            })
            .or_else(|| self.default_model_override.clone())
            .or_else(env_default_model);

        let wanted = snapshot
            .settings
            .get("thinkingLevel")
            .and_then(Value::as_str)
            .unwrap_or("high");

        let clamp_level = |levels: Option<&[String]>| -> String {
            match levels {
                Some(levels) if !levels.is_empty() => {
                    if levels.iter().any(|l| l == wanted) {
                        wanted.to_owned()
                    } else {
                        levels.last().cloned().unwrap_or_else(|| wanted.to_owned())
                    }
                }
                _ => wanted.to_owned(),
            }
        };

        let fallback = if let Some((ref prov, ref id)) = configured {
            snapshot
                .models
                .iter()
                .find(|m| m.provider == *prov && m.model_id == *id)
        } else {
            models.first()
        };

        let default_model = if let Some((provider, model_id)) = configured {
            Some(ModelChoice {
                provider,
                model_id,
                thinking_level: clamp_level(fallback.map(|m| m.thinking_levels.as_slice())),
            })
        } else {
            fallback.map(|m| ModelChoice {
                provider: m.provider.clone(),
                model_id: m.model_id.clone(),
                thinking_level: clamp_level(Some(m.thinking_levels.as_slice())),
            })
        };

        let errors = snapshot.errors.into_iter().map(|e| e.message).collect();
        ModelSummary {
            models,
            default_model,
            errors,
        }
    }
}

pub fn env_default_model() -> Option<(String, String)> {
    for (p_key, m_key) in [
        ("P2_PROVIDER", "P2_MODEL"),
        ("PI_MOBILE_PROVIDER", "PI_MOBILE_MODEL"),
        ("PI_DEFAULT_PROVIDER", "PI_DEFAULT_MODEL"),
    ] {
        if let (Some(provider), Some(model)) = (
            std::env::var(p_key).ok().filter(|s| !s.is_empty()),
            std::env::var(m_key).ok().filter(|s| !s.is_empty()),
        ) {
            return Some((provider, model));
        }
    }
    None
}

async fn read_json_object(path: &Path) -> std::result::Result<Value, String> {
    let raw = match tokio::fs::read_to_string(path).await {
        Ok(s) => s,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(json!({})),
        Err(_) => {
            return Err(format!(
                "Could not load {} resources; keeping last valid state",
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("config")
            ));
        }
    };
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let parsed: Value = serde_json::from_str(trimmed).map_err(|_| {
        format!(
            "Could not load {} resources; keeping last valid state",
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("config")
        )
    })?;
    if !parsed.is_object() {
        return Err(format!(
            "Could not load {} resources; keeping last valid state",
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("config")
        ));
    }
    Ok(parsed)
}
