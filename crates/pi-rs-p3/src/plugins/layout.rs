//! The `layout` plugin: pure-Rust port of `plugins/layout/tree.ts` (`PaneNode`, `PaneSplit`,
//! `PaneGroup`, `PaneEdge`, `MIN_SHARE = 0.1`, and tidy tree operations).

use serde::{Deserialize, Serialize};

pub const MIN_SHARE: f64 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplitDirection {
    Row,
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaneEdge {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum PaneNode {
    Split {
        direction: SplitDirection,
        children: Vec<PaneNode>,
        sizes: Vec<f64>,
    },
    Group {
        id: String,
        tabs: Vec<String>,
        active: Option<String>,
    },
}

/// A tree of one group holding `panes`, the first active.
pub fn pane_tree(panes: &[&str]) -> PaneNode {
    PaneNode::Group {
        id: "g1".into(),
        tabs: panes.iter().map(|s| (*s).to_string()).collect(),
        active: panes.first().map(|s| (*s).to_string()),
    }
}

/// Every pane of `tree`, in depth-first order.
pub fn panes_of(tree: &PaneNode) -> Vec<String> {
    match tree {
        PaneNode::Group { tabs, .. } => tabs.clone(),
        PaneNode::Split { children, .. } => children.iter().flat_map(panes_of).collect(),
    }
}

/// Every group of `tree`, in depth-first order.
pub fn groups_of(tree: &PaneNode) -> Vec<(String, Vec<String>, Option<String>)> {
    match tree {
        PaneNode::Group { id, tabs, active } => vec![(id.clone(), tabs.clone(), active.clone())],
        PaneNode::Split { children, .. } => children.iter().flat_map(groups_of).collect(),
    }
}

/// The group id holding `pane`, if any.
pub fn group_of(tree: &PaneNode, pane: &str) -> Option<String> {
    groups_of(tree)
        .into_iter()
        .find(|(_, tabs, _)| tabs.iter().any(|t| t == pane))
        .map(|(id, _, _)| id)
}

/// Activates `pane` in its group if present.
pub fn activate_pane(tree: PaneNode, pane: &str) -> PaneNode {
    match tree {
        PaneNode::Group { id, tabs, active } => {
            let next_active = if tabs.iter().any(|t| t == pane) {
                Some(pane.to_string())
            } else {
                active
            };
            PaneNode::Group {
                id,
                tabs,
                active: next_active,
            }
        }
        PaneNode::Split {
            direction,
            children,
            sizes,
        } => PaneNode::Split {
            direction,
            children: children
                .into_iter()
                .map(|c| activate_pane(c, pane))
                .collect(),
            sizes,
        },
    }
}

/// Inserts `pane` as a tab of `group_id` at `index` and activates it.
pub fn insert_tab(tree: PaneNode, group_id: &str, pane: &str, index: usize) -> PaneNode {
    match tree {
        PaneNode::Group {
            id,
            mut tabs,
            active,
        } => {
            if id == group_id {
                tabs.retain(|t| t != pane);
                let pos = index.min(tabs.len());
                tabs.insert(pos, pane.to_string());
                PaneNode::Group {
                    id,
                    tabs,
                    active: Some(pane.to_string()),
                }
            } else {
                PaneNode::Group { id, tabs, active }
            }
        }
        PaneNode::Split {
            direction,
            children,
            sizes,
        } => PaneNode::Split {
            direction,
            children: children
                .into_iter()
                .map(|c| insert_tab(c, group_id, pane, index))
                .collect(),
            sizes,
        },
    }
}

/// Closes `pane` wherever it appears and tidies the tree.
pub fn close_pane(tree: PaneNode, pane: &str) -> Option<PaneNode> {
    fn remove(node: PaneNode, pane: &str) -> Option<PaneNode> {
        match node {
            PaneNode::Group {
                id,
                mut tabs,
                active,
            } => {
                tabs.retain(|t| t != pane);
                if tabs.is_empty() {
                    None
                } else {
                    let next_active = match active {
                        Some(a) if tabs.contains(&a) => Some(a),
                        _ => tabs.first().cloned(),
                    };
                    Some(PaneNode::Group {
                        id,
                        tabs,
                        active: next_active,
                    })
                }
            }
            PaneNode::Split {
                direction,
                children,
                sizes,
            } => {
                let mut next_children = Vec::new();
                let mut next_sizes = Vec::new();
                for (child, size) in children.into_iter().zip(sizes) {
                    if let Some(c) = remove(child, pane) {
                        next_children.push(c);
                        next_sizes.push(size);
                    }
                }
                if next_children.is_empty() {
                    None
                } else {
                    Some(tidy(PaneNode::Split {
                        direction,
                        children: next_children,
                        sizes: next_sizes,
                    }))
                }
            }
        }
    }
    remove(tree, pane)
}

/// Splits `group_id` on `edge` with a new group holding `pane`.
pub fn split_group(tree: PaneNode, group_id: &str, pane: &str, edge: PaneEdge) -> PaneNode {
    let next_id = format!("g{}", groups_of(&tree).len() + 1);
    fn apply(
        node: PaneNode,
        group_id: &str,
        pane: &str,
        edge: PaneEdge,
        next_id: &str,
    ) -> PaneNode {
        match node {
            PaneNode::Group { id, tabs, active } => {
                if id != group_id {
                    return PaneNode::Group { id, tabs, active };
                }
                let existing = PaneNode::Group { id, tabs, active };
                let created = PaneNode::Group {
                    id: next_id.to_string(),
                    tabs: vec![pane.to_string()],
                    active: Some(pane.to_string()),
                };
                let (direction, first, second) = match edge {
                    PaneEdge::Left => (SplitDirection::Row, created, existing),
                    PaneEdge::Right => (SplitDirection::Row, existing, created),
                    PaneEdge::Top => (SplitDirection::Column, created, existing),
                    PaneEdge::Bottom => (SplitDirection::Column, existing, created),
                };
                PaneNode::Split {
                    direction,
                    children: vec![first, second],
                    sizes: vec![0.5, 0.5],
                }
            }
            PaneNode::Split {
                direction,
                children,
                sizes,
            } => tidy(PaneNode::Split {
                direction,
                children: children
                    .into_iter()
                    .map(|c| apply(c, group_id, pane, edge, next_id))
                    .collect(),
                sizes,
            }),
        }
    }
    apply(tree, group_id, pane, edge, &next_id)
}

/// Opens `pane` beside `anchor` (or activates it if already open).
pub fn open_pane(tree: PaneNode, pane: &str, anchor: &str) -> PaneNode {
    if group_of(&tree, pane).is_some() {
        return activate_pane(tree, pane);
    }
    let groups = groups_of(&tree);
    if let Some((beside_id, tabs, _)) = groups
        .iter()
        .find(|(_, tabs, _)| !tabs.iter().any(|t| t == anchor))
    {
        return insert_tab(tree, beside_id, pane, tabs.len());
    }
    if let Some(target_id) =
        group_of(&tree, anchor).or_else(|| groups.first().map(|(id, _, _)| id.clone()))
    {
        return split_group(tree, &target_id, pane, PaneEdge::Right);
    }
    pane_tree(&[pane])
}

/// Moves `pane` to `target_group_id` at `index`.
pub fn move_tab(tree: PaneNode, pane: &str, target_group_id: &str, index: usize) -> PaneNode {
    let without = close_pane(tree, pane).unwrap_or_else(|| pane_tree(&[]));
    insert_tab(without, target_group_id, pane, index)
}

/// Tidies `node`: unwraps 1-child splits, flattens nested same-direction splits, and normalizes
/// `sizes` to sum to 1.0.
pub fn tidy(node: PaneNode) -> PaneNode {
    match node {
        PaneNode::Group { .. } => node,
        PaneNode::Split {
            direction,
            children,
            sizes,
        } => {
            let mut flat_children = Vec::new();
            let mut flat_sizes = Vec::new();
            for (child, size) in children.into_iter().zip(sizes) {
                let tidied = tidy(child);
                match tidied {
                    PaneNode::Split {
                        direction: child_dir,
                        children: sub_children,
                        sizes: sub_sizes,
                    } if child_dir == direction => {
                        for (sc, ss) in sub_children.into_iter().zip(sub_sizes) {
                            flat_children.push(sc);
                            flat_sizes.push(size * ss);
                        }
                    }
                    other => {
                        flat_children.push(other);
                        flat_sizes.push(size);
                    }
                }
            }
            if flat_children.len() == 1 {
                return flat_children
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| pane_tree(&[]));
            }
            let sum: f64 = flat_sizes.iter().sum();
            if sum > 0.0 {
                for s in &mut flat_sizes {
                    *s /= sum;
                }
            }
            PaneNode::Split {
                direction,
                children: flat_children,
                sizes: flat_sizes,
            }
        }
    }
}

/// Resizes the divider between `index` and `index + 1` in a split, clamping each share to
/// `>= MIN_SHARE`.
pub fn resize_split(sizes: &[f64], index: usize, delta: f64) -> Vec<f64> {
    if index + 1 >= sizes.len() {
        return sizes.to_vec();
    }
    let mut out = sizes.to_vec();
    let total = out[index] + out[index + 1];
    let mut a = (out[index] + delta).max(MIN_SHARE);
    let mut b = total - a;
    if b < MIN_SHARE {
        b = MIN_SHARE;
        a = (total - b).max(MIN_SHARE);
    }
    out[index] = a;
    out[index + 1] = b;
    out
}
