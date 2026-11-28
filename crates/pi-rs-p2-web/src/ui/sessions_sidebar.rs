//! Rich sessions UI: `/new` session screen, `/list/:page` rollup list screen,
//! search, projects, rollups, and session actions (pin, rename, archive, clone, fork).

use crate::browser_plugins::{ProjectView, ProjectsView, RollupView, SearchHitView};
use indexmap::IndexMap;
use leptos::prelude::*;
use std::collections::HashSet;

/// Minimal session metadata shared with `SessionsSidebar`, `/new`, and `/list/:page`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionSummary {
    pub id: String,
    pub title: String,
    pub main: u64,
    pub pinned: bool,
    pub archived: bool,
    pub badge: Option<String>,
}

/// Returns the coordinator session IDs that stand behind live (non-archived) projects.
/// A coordinator restored while its project is archived is excluded here so it shows in No project (`ac77ee3f6`).
pub fn standing_coordinator_ids(
    projects: &[ProjectView],
    coordinators: &IndexMap<String, String>,
) -> HashSet<String> {
    projects
        .iter()
        .filter(|proj| !proj.archived)
        .filter_map(|proj| coordinators.get(&proj.name).cloned())
        .collect()
}

/// Filters out sessions listed apart (e.g. Familiar) and standing coordinators of live projects.
pub fn filter_rolled_up_sessions(
    sessions: &[SessionSummary],
    projects: &[ProjectView],
    coordinators: &IndexMap<String, String>,
    apart: &HashSet<String>,
) -> Vec<SessionSummary> {
    let standing = standing_coordinator_ids(projects, coordinators);
    sessions
        .iter()
        .filter(|row| !apart.contains(&row.id) && !standing.contains(&row.id))
        .cloned()
        .collect()
}

/// Owner sidebar/lists wait until both projects and coordinators are loaded so coordinators do not flash in rollups.
pub const fn projects_and_coordinators_ready(
    is_owner: bool,
    projects_loaded: bool,
    coordinators_loaded: bool,
) -> bool {
    !is_owner || (projects_loaded && coordinators_loaded)
}

/// Returns a project's coordinator session row when known.
pub fn project_coordinator_row<'a>(
    project_name: &str,
    sessions: &'a [SessionSummary],
    coordinators: &IndexMap<String, String>,
) -> Option<&'a SessionSummary> {
    let id = coordinators.get(project_name)?;
    sessions.iter().find(|s| &s.id == id)
}

/// Formats the Delete project confirmation suffix (`apps/p2/plugins/sessions/project-commands.tsx`).
pub fn delete_project_summary(
    project_name: &str,
    memberships: &[(String, String)],
    sessions: &[SessionSummary],
    coordinators: &IndexMap<String, String>,
) -> String {
    let coordinator = coordinators.get(project_name).map(String::as_str);
    let count = memberships
        .iter()
        .filter(|(session, project)| {
            project == project_name && Some(session.as_str()) != coordinator
        })
        .count();
    let moved = match count {
        0 => "No sessions".to_owned(),
        1 => "1 session moves to No project".to_owned(),
        n => format!("{n} sessions move to No project"),
    };
    let coordinator_live = coordinator
        .and_then(|cid| sessions.iter().find(|row| row.id == cid))
        .is_some_and(|row| !row.archived);
    if coordinator_live {
        format!("{moved}; its coordinator is archived")
    } else {
        moved
    }
}

/// Returns the next visible session in sidebar order, wrapping around from the last to the first.
pub fn next_cycle_session<'a>(
    shown: &'a [SessionSummary],
    active_id: Option<&str>,
) -> Option<&'a SessionSummary> {
    if shown.is_empty() {
        return None;
    }
    let idx = active_id
        .and_then(|id| shown.iter().position(|row| row.id == id))
        .map_or(0, |at| (at + 1) % shown.len());
    shown.get(idx)
}

/// `/new` screen allowing custom cwd, env, model, and title before creating a session.
#[component]
pub fn NewSessionView(
    default_cwd: Signal<String>,
    default_env: Signal<Option<String>>,
    can_create: Signal<bool>,
    on_create_with: Callback<(String, Option<String>, Option<String>)>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    let cwd = RwSignal::new(String::new());
    let env_name = RwSignal::new(String::new());
    let title = RwSignal::new(String::new());

    view! {
        <section class="new-session-screen" data-testid="new-session-screen">
            <h2>"New Session"</h2>
            <form
                class="panel-form"
                on:submit=move |ev| {
                    ev.prevent_default();
                    let chosen_cwd = {
                        let val = cwd.get_untracked().trim().to_owned();
                        if val.is_empty() { default_cwd.get_untracked() } else { val }
                    };
                    let chosen_env = {
                        let val = env_name.get_untracked().trim().to_owned();
                        if val.is_empty() { default_env.get_untracked() } else { Some(val) }
                    };
                    let chosen_title = {
                        let val = title.get_untracked().trim().to_owned();
                        (!val.is_empty()).then_some(val)
                    };
                    on_create_with.run((chosen_cwd, chosen_env, chosen_title));
                }
            >
                <label>
                    <span class="small muted">"Working directory"</span>
                    <input
                        type="text"
                        placeholder=move || default_cwd.get()
                        prop:value=move || cwd.get()
                        on:input=move |ev| cwd.set(event_target_value(&ev))
                    />
                </label>
                <label>
                    <span class="small muted">"Environment (optional)"</span>
                    <input
                        type="text"
                        placeholder=move || default_env.get().unwrap_or_else(|| "local".into())
                        prop:value=move || env_name.get()
                        on:input=move |ev| env_name.set(event_target_value(&ev))
                    />
                </label>
                <label>
                    <span class="small muted">"Title (optional)"</span>
                    <input
                        type="text"
                        placeholder="Session title"
                        prop:value=move || title.get()
                        on:input=move |ev| title.set(event_target_value(&ev))
                    />
                </label>
                <div class="row-actions">
                    <button type="submit" class="button" disabled=move || !can_create.get() data-testid="new-session-submit">"Create"</button>
                    <button type="button" class="button" on:click=move |_| on_cancel.run(())>"Cancel"</button>
                </div>
            </form>
        </section>
    }
}

/// `/list/:page` rollup/filter list view in the main area.
#[component]
pub fn ListPageView(
    page: Signal<String>,
    sessions: Signal<Vec<SessionSummary>>,
    rollups: Signal<Vec<RollupView>>,
    on_open_session: Callback<(String, u64)>,
    on_back: Callback<()>,
) -> impl IntoView {
    let filter = RwSignal::new(String::new());
    view! {
        <section class="list-page" data-testid="list-page">
            <header class="list-page-head">
                <button type="button" class="button small" on:click=move |_| on_back.run(())>"Back"</button>
                <h2>{move || format!("List: {}", page.get())}</h2>
                <input
                    type="search"
                    placeholder="Filter list..."
                    prop:value=move || filter.get()
                    on:input=move |ev| filter.set(event_target_value(&ev))
                />
            </header>
            <ul class="plugin-list">
                {move || {
                    let key = page.get();
                    let q = filter.get().to_ascii_lowercase();
                    let all = sessions.get();
                    let rollup_ids = rollups
                        .get()
                        .into_iter()
                        .find(|r| r.key == key)
                        .map(|r| r.session_ids);
                    all.into_iter()
                        .filter(|s| {
                            let in_page = match key.as_str() {
                                "pinned" => s.pinned && !s.archived,
                                "archived" => s.archived,
                                _ => rollup_ids.as_ref().is_none_or(|ids| ids.contains(&s.id)),
                            };
                            in_page && (q.is_empty() || s.title.to_ascii_lowercase().contains(&q))
                        })
                        .map(|s| {
                            let id = s.id.clone();
                            let main = s.main;
                            view! {
                                <li>
                                    <button type="button" on:click=move |_| on_open_session.run((id.clone(), main))>
                                        {s.title}
                                    </button>
                                </li>
                            }
                        })
                        .collect_view()
                }}
            </ul>
        </section>
    }
}

/// Rich sidebar session browser: search, projects, rollups, and per-session actions.
#[component]
pub fn RichSessionsControls(
    projects: Signal<ProjectsView>,
    rollups: Signal<Vec<RollupView>>,
    search_hits: Signal<Vec<SearchHitView>>,
    show_archived: RwSignal<bool>,
    active_session: Signal<Option<String>>,
    on_search: Callback<(String, bool)>,
    on_open_list: Callback<String>,
    on_open_session: Callback<(String, u64)>,
    on_open_coordinator: Callback<String>,
) -> impl IntoView {
    let query = RwSignal::new(String::new());
    view! {
        <div class="rich-sessions-controls" data-testid="rich-sessions-controls">
            <form
                class="sidebar-search-form"
                on:submit=move |ev| {
                    ev.prevent_default();
                    let q = query.get_untracked();
                    if !q.trim().is_empty() {
                        on_search.run((q, show_archived.get_untracked()));
                    }
                }
            >
                <input
                    type="search"
                    placeholder="Search sessions..."
                    data-testid="sidebar-search-input"
                    prop:value=move || query.get()
                    on:input=move |ev| query.set(event_target_value(&ev))
                />
                <label class="small muted">
                    <input
                        type="checkbox"
                        prop:checked=move || show_archived.get()
                        on:change=move |_| show_archived.update(|v| *v = !*v)
                    />
                    " Archived"
                </label>
            </form>
            {move || {
                let hits = search_hits.get();
                (!hits.is_empty()).then(|| view! {
                    <ul class="sidebar-search-hits">
                        {hits.into_iter().map(|h| {
                            let sid = h.session_id.clone();
                            view! {
                                <li>
                                    <button type="button" on:click=move |_| on_open_session.run((sid.clone(), 1))>
                                        {format!("{} — {}", h.title, h.snippet)}
                                    </button>
                                </li>
                            }
                        }).collect_view()}
                    </ul>
                })
            }}
            <div class="sidebar-rollups">
                <button type="button" class="button small" on:click=move |_| on_open_list.run("pinned".into())>"Pinned"</button>
                <button type="button" class="button small" on:click=move |_| on_open_list.run("archived".into())>"Archived"</button>
                {move || rollups.get().into_iter().map(|r| {
                    let key = r.key.clone();
                    view! {
                        <button type="button" class="button small" on:click=move |_| on_open_list.run(key.clone())>
                            {r.name}
                        </button>
                    }
                }).collect_view()}
            </div>
            {move || {
                let p = projects.get();
                let active = active_session.get();
                let live_projects: Vec<_> = p.projects.into_iter().filter(|proj| !proj.archived).collect();
                (!live_projects.is_empty()).then(|| view! {
                    <div class="sidebar-projects small muted">
                        {live_projects.into_iter().map(|proj| {
                            let pname = proj.name.clone();
                            let pname_click = proj.name.clone();
                            let opening = p.opening_coordinators.contains(&pname);
                            let coord_id = p.coordinators.get(&pname);
                            let selected = coord_id.is_some() && active.as_ref() == coord_id;
                            let testid = format!("project-coordinator-{pname}");
                            let title = if opening { "Opening…".to_owned() } else { proj.path.unwrap_or_else(|| pname.clone()) };
                            view! {
                                <button
                                    type="button"
                                    class="project-pill"
                                    data-testid=testid
                                    data-selected=selected.to_string()
                                    title=title
                                    on:click=move |_| on_open_coordinator.run(pname_click.clone())
                                >
                                    {pname}
                                </button>
                            }
                        }).collect_view()}
                    </div>
                })
            }}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sess(id: &str) -> SessionSummary {
        SessionSummary {
            id: id.into(),
            title: id.into(),
            main: 1,
            pinned: false,
            archived: false,
            badge: None,
        }
    }

    #[test]
    fn next_cycle_session_wraps_and_handles_missing_active() {
        assert!(next_cycle_session(&[], Some("a")).is_none());
        let list = vec![sess("a"), sess("b"), sess("c")];
        assert_eq!(
            next_cycle_session(&list, Some("a")).map(|s| s.id.as_str()),
            Some("b")
        );
        assert_eq!(
            next_cycle_session(&list, Some("c")).map(|s| s.id.as_str()),
            Some("a")
        );
        assert_eq!(
            next_cycle_session(&list, Some("missing")).map(|s| s.id.as_str()),
            Some("a")
        );
    }

    #[test]
    fn standing_coordinator_hidden_for_live_project_and_shown_when_project_archived() {
        let projects = vec![
            ProjectView {
                id: "alpha".into(),
                name: "alpha".into(),
                path: Some("/tmp/alpha".into()),
                archived: false,
            },
            ProjectView {
                id: "beta".into(),
                name: "beta".into(),
                path: Some("/tmp/beta".into()),
                archived: true,
            },
        ];
        let mut coordinators = IndexMap::new();
        coordinators.insert("alpha".into(), "coord-alpha".into());
        coordinators.insert("beta".into(), "coord-beta".into());

        let sessions = vec![sess("coord-alpha"), sess("coord-beta"), sess("normal-1")];
        let apart = HashSet::new();
        let rolled_up = filter_rolled_up_sessions(&sessions, &projects, &coordinators, &apart);
        let ids: Vec<&str> = rolled_up.iter().map(|s| s.id.as_str()).collect();
        // Live project's coordinator is hidden behind its project row; archived project's restored coordinator shows.
        assert_eq!(ids, vec!["coord-beta", "normal-1"]);

        assert_eq!(
            project_coordinator_row("alpha", &sessions, &coordinators).map(|s| s.id.as_str()),
            Some("coord-alpha")
        );
    }

    #[test]
    fn projects_and_coordinators_ready_waits_for_both_for_owner() {
        assert!(projects_and_coordinators_ready(false, false, false));
        assert!(!projects_and_coordinators_ready(true, true, false));
        assert!(!projects_and_coordinators_ready(true, false, true));
        assert!(projects_and_coordinators_ready(true, true, true));
    }

    #[test]
    fn delete_project_summary_excludes_coordinator_and_notes_live_coordinator_archived() {
        let mut coordinators = IndexMap::new();
        coordinators.insert("alpha".into(), "coord-alpha".into());
        let memberships = vec![
            ("coord-alpha".into(), "alpha".into()),
            ("s1".into(), "alpha".into()),
            ("s2".into(), "beta".into()),
        ];
        let sessions = vec![sess("coord-alpha"), sess("s1")];
        assert_eq!(
            delete_project_summary("alpha", &memberships, &sessions, &coordinators),
            "1 session moves to No project; its coordinator is archived"
        );

        let mut archived_coord = sess("coord-alpha");
        archived_coord.archived = true;
        assert_eq!(
            delete_project_summary("alpha", &[], &[archived_coord], &coordinators),
            "No sessions"
        );
    }
}
