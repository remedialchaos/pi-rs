//! The `harness` plugin: wired to `pi-rs-durable` (`MemoryStorage`, `create_session`) and
//! `pi-rs-ai`, with `HarnessSession.location`, `ThingHarnessParts` + `HeldThings`, and subagents.

use std::sync::{Arc, Mutex};

use pi_rs_durable::{MemoryStorage, Session, create_session};
use serde::{Deserialize, Serialize};

use super::things::HeldThings;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    pub environment: String,
    pub folder: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessSession {
    pub session: String,
    pub location: Location,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentEntry {
    pub id: String,
    pub parent_session: String,
    pub title: String,
}

/// Runtime wrapper around `pi-rs-durable` for a `p3` session worker.
pub struct HarnessRuntime {
    pub info: HarnessSession,
    pub durable: Session,
    subagents: Mutex<Vec<SubagentEntry>>,
}

impl HarnessRuntime {
    /// Creates a new Durable-backed harness runtime for `session` at `location`.
    pub async fn new(
        session: impl Into<String>,
        location: Location,
    ) -> Result<Arc<Self>, pi_rs_durable::SessionError> {
        let storage = Arc::new(MemoryStorage::new());
        let durable = create_session(storage, pi_rs_durable::session::SessionOptions::default());
        Ok(Arc::new(Self {
            info: HarnessSession {
                session: session.into(),
                location,
            },
            durable,
            subagents: Mutex::new(Vec::new()),
        }))
    }

    pub fn spawn_subagent(&self, id: impl Into<String>, title: impl Into<String>) -> SubagentEntry {
        let entry = SubagentEntry {
            id: id.into(),
            parent_session: self.info.session.clone(),
            title: title.into(),
        };
        self.subagents
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(entry.clone());
        entry
    }

    pub fn subagents(&self) -> Vec<SubagentEntry> {
        self.subagents
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// Collects tool names contributed by held things on the worker.
pub fn held_tool_names(held: &HeldThings) -> Vec<String> {
    held.list().into_iter().map(|p| p.kind).collect()
}
