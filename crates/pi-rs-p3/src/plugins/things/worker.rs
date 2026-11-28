//! Worker-side holding of things (`ThingHarnessParts`, `HeldThings`).

use std::sync::{Arc, Mutex};

use indexmap::IndexMap;
use serde_json::Value;

/// A part a thing contributes to a session's Durable harness (tools, prompt sections, etc.).
#[derive(Clone, Debug, PartialEq)]
pub struct ThingHarnessPart {
    pub kind: String,
    pub thing: String,
    pub data: Value,
}

/// Registry of held things on a session worker.
#[derive(Default)]
pub struct HeldThings {
    parts: Mutex<IndexMap<String, ThingHarnessPart>>,
}

impl HeldThings {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn put(&self, part: ThingHarnessPart) {
        self.parts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(part.thing.clone(), part);
    }

    pub fn remove(&self, thing: &str) {
        self.parts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .shift_remove(thing);
    }

    pub fn list(&self) -> Vec<ThingHarnessPart> {
        self.parts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .cloned()
            .collect()
    }
}
