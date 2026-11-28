//! The `tools` plugin: `CodingToolsKind` (`tools.coding`) with flag ticks `read`, `write`, `edit`, `bash`.

use indexmap::IndexMap;

use super::things::{
    DefaultGrants, KindInfo, Makers, Stacking, TickDeclaration, TickFor, Workspaces,
};

pub const CODING_TOOL_TICKS: &[&str] = &["read", "write", "edit", "bash"];

pub fn coding_tools_kind() -> KindInfo {
    let mut ticks = IndexMap::new();
    for name in CODING_TOOL_TICKS {
        ticks.insert(
            (*name).to_string(),
            TickDeclaration {
                label: (*name).to_string(),
                r#for: TickFor::Agents,
                gives: vec![(*name).to_string()],
                is_flag: true,
            },
        );
    }
    KindInfo {
        name: "tools.coding".into(),
        contract: "tools.coding".into(),
        makers: Makers::Plugin,
        workspaces: Workspaces::One,
        stacking: Stacking::Nearest,
        is_workspace: false,
        ticks,
        default_grants: DefaultGrants {
            everyone: vec![],
            agents: CODING_TOOL_TICKS.iter().map(|s| (*s).to_string()).collect(),
        },
        settings: vec![],
    }
}
