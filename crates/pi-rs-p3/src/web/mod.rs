//! Web plugin API & Leptos CSR browser surface (`src/web/page.tsx` + 9 plugin web surfaces).

use leptos::prelude::*;

use crate::{
    api::v1::web::{Components, ConnectionState, Route, route_of},
    plugins::{
        canvas::{BOARD_HEIGHT, BOARD_WIDTH},
        layout::{PaneNode, panes_of},
    },
};

/// Root Leptos CSR component for `p3` (`chrome.frame` + `apps.page`).
#[component]
pub fn P3App(
    #[prop(optional)] initial_path: Option<String>,
    #[prop(optional)] connection: Option<ConnectionState>,
) -> impl IntoView {
    let route: Route = route_of(initial_path.as_deref().unwrap_or("/"));
    let conn = connection.unwrap_or(ConnectionState::Connecting);
    let app_label = route.app.unwrap_or_else(|| "coding".to_string());
    let conn_label = match conn {
        ConnectionState::Connecting => "connecting",
        ConnectionState::Connected => "connected",
        ConnectionState::Waiting => "waiting",
    };
    let app_label_attr = app_label.clone();
    let app_label_page = app_label.clone();
    view! {
        <div class="p3-chrome-frame" data-connection=conn_label data-app=app_label_attr>
            <header class="p3-top-bar">{app_label}</header>
            <main class="p3-app-boundary">
                <AppsPage app=app_label_page />
            </main>
        </div>
    }
}

/// `apps` web surface: routes to the active app page.
#[component]
pub fn AppsPage(app: String) -> impl IntoView {
    view! { <section class="p3-apps-page" data-app=app><CodingPage /></section> }
}

/// `coding` web surface.
#[component]
pub fn CodingPage() -> impl IntoView {
    view! { <div class="p3-coding-page"></div> }
}

/// `layout` web surface: renders panes from a `PaneNode` tree.
#[component]
pub fn PaneLayout(tree: PaneNode) -> impl IntoView {
    let panes = panes_of(&tree);
    view! {
        <div class="p3-pane-layout">
            {panes.into_iter().map(|p| view! { <div class="p3-pane" data-pane=p></div> }).collect_view()}
        </div>
    }
}

/// `sessions` web surface.
#[component]
pub fn SessionsListView(sessions: Vec<String>) -> impl IntoView {
    view! {
        <ul class="p3-session-list">
            {sessions.into_iter().map(|s| view! { <li>{s}</li> }).collect_view()}
        </ul>
    }
}

/// `transcript` web surface.
#[component]
pub fn TranscriptView(session: String) -> impl IntoView {
    view! { <div class="p3-transcript-pane" data-session=session></div> }
}

/// `notes` web surface.
#[component]
pub fn NotesView(title: String, body: String) -> impl IntoView {
    view! {
        <article class="p3-notes-view">
            <h2>{title}</h2>
            <div class="p3-notes-body">{body}</div>
        </article>
    }
}

/// `checklist` web surface.
#[component]
pub fn ChecklistView(items: Vec<(String, bool)>) -> impl IntoView {
    view! {
        <ul class="p3-checklist-view">
            {items.into_iter().map(|(text, done)| view! { <li data-done=done>{text}</li> }).collect_view()}
        </ul>
    }
}

/// `canvas` web surface (1200x900 SVG board).
#[component]
pub fn BoardView() -> impl IntoView {
    let vb = format!("0 0 {BOARD_WIDTH} {BOARD_HEIGHT}");
    view! { <svg class="p3-board-view" viewBox=vb></svg> }
}

/// Default web component registry populated with the 9 built-in web plugin surfaces.
pub fn default_web_components() -> Components {
    let mut reg = Components::default();
    for (name, plugin) in [
        ("apps.page", "apps"),
        ("canvas.board", "canvas"),
        ("checklist.view", "checklist"),
        ("chrome.frame", "chrome"),
        ("coding.page", "coding"),
        ("layout.panes", "layout"),
        ("notes.view", "notes"),
        ("sessions.list", "sessions"),
        ("transcript.view", "transcript"),
    ] {
        reg.register(name, plugin);
    }
    reg
}
