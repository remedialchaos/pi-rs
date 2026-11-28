//! Workspace hierarchy walk, inheritance, hiding/switches, `Stacking::All` vs `Stacking::Nearest`,
//! `@open` withhold, `@make:<kind>` / `@make:*`, and admission (`admit_thing`, `admit_workspace`).

use std::collections::BTreeSet;

use pi_rs_chord::host::Admission;
use serde_json::json;

use super::{
    contract::{Caller, Item, MAKE_ANY, OPEN, Party, make_tick, party_key},
    kind::{KindInfo, Stacking},
    store::ThingsStore,
};

/// Evaluates which ticks a `caller` has on `thing` in `workspace`.
///
/// Returns `None` if `@open` is explicitly withheld (blocking all routes) or the thing is hidden
/// from the caller's workspace view; otherwise returns the set of granted ticks.
pub fn effective_ticks(
    store: &ThingsStore,
    kind: &KindInfo,
    workspace: &str,
    thing: &str,
    caller: &Caller,
    caller_groups: &[String],
) -> Option<BTreeSet<String>> {
    // Walk workspace chain from `workspace` up to root.
    let mut chain = Vec::new();
    let mut cur = Some(workspace.to_string());
    let mut visited = BTreeSet::new();
    while let Some(ws_id) = cur {
        if !visited.insert(ws_id.clone()) {
            break;
        }
        let Some(ws) = store.get_workspace(&ws_id) else {
            break;
        };
        chain.push(ws.clone());
        cur = ws.parent;
    }
    if chain.is_empty() {
        return None;
    }

    // Check if the thing is explicitly hidden in the target workspace.
    if store.get_switch(
        workspace,
        &Item::Thing {
            thing: thing.into(),
        },
    ) == Some(false)
    {
        return None;
    }

    let party_keys = caller_party_keys(caller, caller_groups);

    // Collect grants across the workspace chain (nearest first).
    let mut granted = BTreeSet::new();
    let mut withheld = BTreeSet::new();

    for (depth, ws) in chain.iter().enumerate() {
        if depth > 0 && !ws.shows_things {
            break;
        }
        let grants = store.grants_for(&ws.id, Some(thing));
        for pk in &party_keys {
            for ((g_pk, tick), give) in &grants {
                if g_pk == pk {
                    if *give {
                        if !withheld.contains(tick) {
                            granted.insert(tick.clone());
                        }
                    } else {
                        withheld.insert(tick.clone());
                        granted.remove(tick);
                    }
                }
            }
        }
        if kind.stacking == Stacking::Nearest && (!granted.is_empty() || !withheld.is_empty()) {
            break;
        }
    }

    if withheld.contains(OPEN) {
        return None;
    }

    Some(granted)
}

/// Evaluates whether `caller` may make a thing of `kind_name` in `workspace`.
pub fn can_make(
    store: &ThingsStore,
    workspace: &str,
    kind_name: &str,
    caller: &Caller,
    caller_groups: &[String],
) -> bool {
    let party_keys = caller_party_keys(caller, caller_groups);
    let grants = store.grants_for(workspace, None);
    let specific = make_tick(kind_name);
    for pk in &party_keys {
        if grants.get(&(pk.clone(), specific.clone())) == Some(&true)
            || grants.get(&(pk.clone(), MAKE_ANY.to_string())) == Some(&true)
        {
            return true;
        }
    }
    false
}

/// Admission check for opening a thing in `workspace`.
pub fn admit_thing(
    store: &ThingsStore,
    kind: &KindInfo,
    workspace: &str,
    thing: &str,
    caller: &Caller,
    caller_groups: &[String],
) -> Admission<serde_json::Value> {
    match effective_ticks(store, kind, workspace, thing, caller, caller_groups) {
        None => Admission::Deny {
            reason: "forbidden".into(),
            message: Some(pi_rs_chord::json::JsonValue::String(
                "thing is not accessible".into(),
            )),
        },
        Some(ticks) => {
            let tick_list: Vec<String> = ticks.into_iter().collect();
            let granted = kind.expand(&tick_list).into_iter().collect();
            Admission::Allow {
                value: json!({ "caller": caller }),
                granted,
            }
        }
    }
}

fn caller_party_keys(caller: &Caller, groups: &[String]) -> Vec<String> {
    let mut keys = Vec::new();
    match caller {
        Caller::Person { person } => {
            keys.push(party_key(&Party::Everyone));
            keys.push(party_key(&Party::Person {
                person: person.clone(),
            }));
            for g in groups {
                keys.push(party_key(&Party::Group { group: g.clone() }));
            }
        }
        Caller::Agent { session } => {
            keys.push(party_key(&Party::Agents));
            keys.push(party_key(&Party::Agent {
                session: session.clone(),
            }));
        }
        Caller::Server => {
            keys.push(party_key(&Party::Everyone));
        }
    }
    keys
}
