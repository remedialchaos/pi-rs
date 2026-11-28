//! The things plugin's contract data: typed values its tables hold, canonical key encoders,
//! and reserved tick constants (`@open`, `@make:<kind>`, `@make:*`).

use serde::{Deserialize, Serialize};

/// Prefix of reserved tick names: a kind's own tick names cannot start with it.
pub const RESERVED: &str = "@";

/// Reserved tick that lets a party open a thing with no ticks (given), or keeps it from opening
/// it by every route (withheld).
pub const OPEN: &str = "@open";

/// Prefix of a Make tick: `@make:<kind name>` lets its party make things of that kind.
const MAKE: &str = "@make:";

/// Make tick for every kind, including kinds registered later.
pub const MAKE_ANY: &str = "@make:*";

/// Returns `@make:<kind>`.
pub fn make_tick(kind: &str) -> String {
    format!("{MAKE}{kind}")
}

/// Whether `tick` is reserved (`@open` or `@make:...`).
pub fn is_reserved(tick: &str) -> bool {
    tick.starts_with(RESERVED)
}

/// The kind a Make tick names (`*` for `MAKE_ANY`), or `None` for any other tick.
pub fn kind_of_make_tick(tick: &str) -> Option<&str> {
    tick.strip_prefix(MAKE)
}

/// Who wrote something.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Source {
    Person { person: String },
    Agent { session: String },
    Thing { thing: String },
    Identity { provider: String },
    Plugin { plugin: String },
}

/// Whom a grant names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Party {
    Everyone,
    Agents,
    Person { person: String },
    Group { group: String },
    Agent { session: String },
}

/// What a switch is about: a thing, or a party, from above.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Item {
    Thing { thing: String },
    Party { party: Party },
}

/// Who changes a group's members.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ManagedBy {
    People,
    Thing { thing: String },
    Identity { provider: String },
    Plugin { plugin: String },
    Workspace { workspace: String },
}

/// Who calls a thing's object, as data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Caller {
    Person { person: String },
    Agent { session: String },
    Server,
}

/// Canonical table key for a `Party`.
pub fn party_key(party: &Party) -> String {
    match party {
        Party::Everyone => "everyone".to_string(),
        Party::Agents => "agents".to_string(),
        Party::Person { person } => format!("person/{person}"),
        Party::Group { group } => format!("group/{group}"),
        Party::Agent { session } => format!("agent/{session}"),
    }
}

/// Canonical table key for an `Item`.
pub fn item_key(item: &Item) -> String {
    match item {
        Item::Thing { thing } => format!("thing/{thing}"),
        Item::Party { party } => format!("party/{}", party_key(party)),
    }
}
