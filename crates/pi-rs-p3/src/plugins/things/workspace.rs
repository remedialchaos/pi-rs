//! Workspace contract types (`Origin`, `DefaultsChoice`, `PartyInfo`, `WorkspaceInfo`, `InviteUses`).

use serde::{Deserialize, Serialize};

use super::contract::Party;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Origin {
    Here,
    Above { workspace: String, name: String },
    AboveUnnamed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefaultsChoice {
    pub everyone: Vec<String>,
    pub agents: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartyInfo {
    pub party: Party,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceInfo {
    pub workspace: String,
    pub name: String,
    pub kind: String,
    pub view: Option<String>,
    pub shows_things: bool,
    pub shows_people: bool,
    pub parent: Option<WorkspaceParent>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceParent {
    pub workspace: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InviteUses {
    One,
    Several,
}
