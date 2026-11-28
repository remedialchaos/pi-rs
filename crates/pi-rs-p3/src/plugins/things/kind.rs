//! Kinds of things (`define_thing`, `define_workspace`, `expand`, `KindInfo`, `KindView`).

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// Who a tick applies to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TickFor {
    Agents,
    People,
    All,
}

/// Declaration of one tick on a kind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TickDeclaration {
    pub label: String,
    pub r#for: TickFor,
    /// Member names or flag names granted by this tick.
    pub gives: Vec<String>,
    pub is_flag: bool,
}

/// Who may make things of a kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Makers {
    Anyone,
    People,
    Plugin,
}

/// Where things of a kind may be linked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Workspaces {
    One,
    Many,
}

/// How several links reaching one workspace combine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stacking {
    All,
    Nearest,
}

/// Default grants for a new link.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefaultGrants {
    pub everyone: Vec<String>,
    pub agents: Vec<String>,
}

/// Metadata for a registered kind of thing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KindInfo {
    pub name: String,
    pub contract: String,
    pub makers: Makers,
    pub workspaces: Workspaces,
    pub stacking: Stacking,
    pub is_workspace: bool,
    pub ticks: IndexMap<String, TickDeclaration>,
    pub default_grants: DefaultGrants,
    pub settings: Vec<String>,
}

impl KindInfo {
    /// Expands `ticks` into the deduplicated list of granted member/flag names.
    pub fn expand(&self, ticks: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        for tick in ticks {
            if let Some(decl) = self.ticks.get(tick) {
                for g in &decl.gives {
                    if !out.contains(g) {
                        out.push(g.clone());
                    }
                }
            }
        }
        out
    }
}

/// Standard workspace ticks.
pub const WORKSPACE_TICKS: &[&str] = &["link", "hide", "configure", "managePeople", "manageAccess"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_deduplicates_granted_members_from_ticks() {
        let mut ticks = IndexMap::new();
        ticks.insert(
            "read".into(),
            TickDeclaration {
                label: "Read".into(),
                r#for: TickFor::All,
                gives: vec!["title".into(), "body".into()],
                is_flag: false,
            },
        );
        ticks.insert(
            "write".into(),
            TickDeclaration {
                label: "Write".into(),
                r#for: TickFor::All,
                gives: vec!["body".into(), "edit".into()],
                is_flag: false,
            },
        );
        let kind = KindInfo {
            name: "notes.note".into(),
            contract: "notes.note".into(),
            makers: Makers::Anyone,
            workspaces: Workspaces::Many,
            stacking: Stacking::All,
            is_workspace: false,
            ticks,
            default_grants: DefaultGrants::default(),
            settings: vec![],
        };
        assert_eq!(
            kind.expand(&["read".into(), "write".into()]),
            vec!["title", "body", "edit"]
        );
    }
}
