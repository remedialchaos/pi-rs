//! Web plugin API (`@earendil-works/p3/v1/web`): `PageRoot`, `PageConnection`, `Components`,
//! `ComponentToken`, `Route`, `route_of`, `navigate`, and `redirect`.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::marker::PhantomData;

/// Connection state reported by the browser host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionState {
    #[default]
    Connecting,
    Connected,
    Waiting,
}

/// A typed token naming a web component contributed by a plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComponentToken<Props> {
    pub name: &'static str,
    _props: PhantomData<fn(Props) -> Props>,
}

impl<Props> ComponentToken<Props> {
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            _props: PhantomData,
        }
    }
}

/// Defines a component token by name.
pub const fn define_component<Props>(name: &'static str) -> ComponentToken<Props> {
    ComponentToken::new(name)
}

/// One component entry contributed to the `Components` registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComponentEntry {
    pub name: String,
    pub plugin: String,
}

/// Registry of web components keyed by component name (first plugin by name wins).
#[derive(Clone, Debug, Default)]
pub struct Components {
    entries: IndexMap<String, ComponentEntry>,
}

impl Components {
    pub fn register(&mut self, name: impl Into<String>, plugin: impl Into<String>) -> bool {
        let name = name.into();
        if self.entries.contains_key(&name) {
            return false;
        }
        self.entries.insert(
            name.clone(),
            ComponentEntry {
                name,
                plugin: plugin.into(),
            },
        );
        true
    }

    pub fn get(&self, name: &str) -> Option<&ComponentEntry> {
        self.entries.get(name)
    }
}

/// Where the page is: the app (first path segment) and the rest of the path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Route {
    pub app: Option<String>,
    pub rest: Vec<String>,
}

/// Parses a URL pathname into a `Route`.
pub fn route_of(path: &str) -> Route {
    let mut segments = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|s| {
            url::form_urlencoded::parse(s.as_bytes())
                .map(|(k, v)| {
                    if v.is_empty() {
                        k.into_owned()
                    } else {
                        format!("{k}={v}")
                    }
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>();
    if segments.is_empty() {
        Route {
            app: None,
            rest: Vec::new(),
        }
    } else {
        let app = segments.remove(0);
        Route {
            app: Some(app),
            rest: segments,
        }
    }
}

/// Navigates to `path` in the browser (no-op on non-wasm targets).
pub fn navigate(path: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(win) = leptos::web_sys::window() {
            if let Ok(history) = win.history() {
                let _ = history.push_state_with_url(
                    &leptos::wasm_bindgen::JsValue::NULL,
                    "",
                    Some(path),
                );
            }
            if let Ok(ev) = leptos::web_sys::Event::new("p3:navigate") {
                let _ = win.dispatch_event(&ev);
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = path;
    }
}

/// Replaces the current history entry with `path` in the browser (no-op on non-wasm targets).
pub fn redirect(path: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(win) = leptos::web_sys::window() {
            if let Ok(history) = win.history() {
                let _ = history.replace_state_with_url(
                    &leptos::wasm_bindgen::JsValue::NULL,
                    "",
                    Some(path),
                );
            }
            if let Ok(ev) = leptos::web_sys::Event::new("p3:navigate") {
                let _ = win.dispatch_event(&ev);
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = path;
    }
}
