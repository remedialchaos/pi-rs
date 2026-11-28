//! Worker `PluginLoad` state and waiting `ModelConfigurationSource` for the Harness.
//!
//! When the `models` worker facet restarts (for example during a plugin reload or failure recovery),
//! its model configuration can be temporarily withdrawn while its resources reopen. Calls wait for
//! the configuration (bounded by `CONFIGURATION_WAIT_MS` and caller cancellation) while lookups
//! continue reading the last configuration seen.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use pi_rs_ai::registry::Models;
use pi_rs_chord::{Error, Result, context::Context};
use tokio::sync::watch;

use crate::runtime::logs::{LogLevel, process_logs};

/// How long a model call waits for a withdrawn configuration before it fails: 2 minutes.
pub const CONFIGURATION_WAIT_MS: u64 = 120_000;

/// Records worker plugin load outcomes so `ModelConfigurationSource::diagnose` can explain
/// why a model configuration is absent.
#[derive(Default)]
pub struct PluginLoad {
    failed: Mutex<Option<Vec<String>>>,
}

impl PluginLoad {
    /// Marks the initial worker plugin load as complete with the failed plugin names.
    pub fn mark_loaded(&self, failed: Vec<String>) {
        *self.failed.lock().unwrap_or_else(|e| e.into_inner()) = Some(failed);
    }

    /// Returns the failed plugin names once `mark_loaded` has been called.
    pub fn failed(&self) -> Vec<String> {
        self.failed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_default()
    }

    /// Human-readable description of the worker's plugin load state.
    pub fn describe(&self) -> String {
        let guard = self.failed.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_deref() {
            None => "plugins are still loading".into(),
            Some([]) => "all worker plugins loaded cleanly".into(),
            Some(failed) if failed.iter().any(|name| name == "models") => {
                "models plugin failed to load in this worker".into()
            }
            Some(failed) => format!("failed worker plugins: {}", failed.join(", ")),
        }
    }
}

struct ModelWaitState {
    last: Option<Models>,
    withdrawn_since: Option<Instant>,
}

/// Tracks the worker's live `Models` registry, logging withdrawal and recovery and letting
/// callers wait while the configuration is temporarily absent.
pub struct ModelConfigurationSource {
    tx: watch::Sender<Option<Models>>,
    state: Mutex<ModelWaitState>,
    plugin_load: Arc<PluginLoad>,
}

impl ModelConfigurationSource {
    /// Creates a model source with an optional initial `Models` and shared `PluginLoad` tracker.
    pub fn new(initial: Option<Models>, plugin_load: Arc<PluginLoad>) -> Self {
        let (tx, _) = watch::channel(initial.clone());
        Self {
            tx,
            state: Mutex::new(ModelWaitState {
                last: initial,
                withdrawn_since: None,
            }),
            plugin_load,
        }
    }

    /// Installs a ready `Models` configuration, logging recovery if it was previously withdrawn.
    pub fn install(&self, models: Models) {
        let recovered_ms = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.last = Some(models.clone());
            state
                .withdrawn_since
                .take()
                .map(|since| since.elapsed().as_millis())
        };
        if let Some(ms) = recovered_ms {
            let message = format!("p2 models: model configuration back after {ms} ms");
            eprintln!("{message}");
            process_logs().append("worker", LogLevel::Stderr, &message);
        }
        self.tx.send_replace(Some(models));
    }

    /// Withdraws the current `Models` configuration (for example while the `models` plugin reloads).
    pub fn withdraw(&self) {
        let first_withdrawal = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.withdrawn_since.is_none() {
                state.withdrawn_since = Some(Instant::now());
                true
            } else {
                false
            }
        };
        self.tx.send_replace(None);
        if first_withdrawal {
            let message = format!(
                "p2 models: no model configuration installed (models plugin), model calls wait for it: {}",
                self.diagnose()
            );
            eprintln!("{message}");
            process_logs().append("worker", LogLevel::Stderr, &message);
        }
    }

    /// Returns the live `Models` configuration, or `None` while withdrawn (logging the first absence).
    pub fn current(&self) -> Option<Models> {
        let current = self.tx.borrow().clone();
        if let Some(models) = current {
            let recovered_ms = {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                state.last = Some(models.clone());
                state
                    .withdrawn_since
                    .take()
                    .map(|since| since.elapsed().as_millis())
            };
            if let Some(ms) = recovered_ms {
                let message = format!("p2 models: model configuration back after {ms} ms");
                eprintln!("{message}");
                process_logs().append("worker", LogLevel::Stderr, &message);
            }
            return Some(models);
        }
        let first_withdrawal = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.withdrawn_since.is_none() {
                state.withdrawn_since = Some(Instant::now());
                true
            } else {
                false
            }
        };
        if first_withdrawal {
            let message = format!(
                "p2 models: no model configuration installed (models plugin), model calls wait for it: {}",
                self.diagnose()
            );
            eprintln!("{message}");
            process_logs().append("worker", LogLevel::Stderr, &message);
        }
        None
    }

    /// Synchronous lookup: returns the current `Models` or the last configuration seen.
    pub fn lookup(&self) -> Result<Models> {
        if let Some(models) = self.current() {
            return Ok(models);
        }
        if let Some(last) = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last
            .clone()
        {
            return Ok(last);
        }
        Err(Error::Invalid(format!(
            "No model configuration installed (models plugin): {}",
            self.diagnose()
        )))
    }

    /// Waits up to `wait_ms` for the model configuration to become available, aborting immediately on `ctx`.
    pub async fn wait_ready(&self, wait_ms: u64, ctx: &Context) -> Result<Models> {
        if let Some(models) = self.current() {
            return Ok(models);
        }
        let mut rx = self.tx.subscribe();
        let deadline = tokio::time::sleep(Duration::from_millis(wait_ms));
        tokio::pin!(deadline);
        loop {
            if let Some(models) = rx.borrow_and_update().clone() {
                let recovered_ms = {
                    let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    state.last = Some(models.clone());
                    state
                        .withdrawn_since
                        .take()
                        .map(|since| since.elapsed().as_millis())
                };
                if let Some(ms) = recovered_ms {
                    let message = format!("p2 models: model configuration back after {ms} ms");
                    eprintln!("{message}");
                    process_logs().append("worker", LogLevel::Stderr, &message);
                }
                return Ok(models);
            }
            let changed = ctx.await_with(async {
                tokio::select! {
                    res = rx.changed() => Ok(res),
                    () = &mut deadline => Err(()),
                }
            });
            match changed.await {
                Err(error) => return Err(Error::Invalid(error.to_string())),
                Ok(Err(())) => {
                    return Err(Error::Invalid(format!(
                        "No model configuration installed (models plugin) for {} s: {}",
                        wait_ms.div_ceil(1000),
                        self.diagnose()
                    )));
                }
                Ok(Ok(Err(_))) => return Err(Error::Closed),
                Ok(Ok(Ok(()))) => {}
            }
        }
    }

    /// Explains why no model configuration is installed right now.
    pub fn diagnose(&self) -> String {
        let state = if self.tx.borrow().is_some() {
            "configuration present"
        } else {
            "configuration withdrawn"
        };
        format!("{state}; {}", self.plugin_load.describe())
    }
}
