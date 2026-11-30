//! Leptos `0.8.x` CSR UI components (upstream `apps/p2/src/web/`).
//!
//! Components use fine-grained signals (`RwSignal`, `Memo`) so streaming transcripts and
//! Chord deltas update leaf DOM nodes without a virtual DOM diff. The `mount_app` entry
//! point lives in [`crate::wasm`] and is compiled only for `wasm32`.

pub mod activity_ui;
pub mod app;
pub mod chat;
pub mod command_menu;
pub mod composer;
pub mod cost_ui;
pub mod dynamic_plugin;
pub mod notices;
pub mod panels;
pub mod plugin_panels;
pub mod session_stats;
pub mod sessions_sidebar;
pub mod terminal;
pub mod views;
pub mod workspace;

/// Reads `(left, top, width, height)` of an element via `getBoundingClientRect()` using
/// `js_sys::Reflect`, avoiding a separate `web_sys::DomRect` feature requirement.
#[cfg(target_arch = "wasm32")]
pub(crate) fn element_rect(elem: &web_sys::Element) -> (f64, f64, f64, f64) {
    let Ok(f) = js_sys::Reflect::get(elem, &"getBoundingClientRect".into()) else {
        return (0.0, 0.0, 0.0, 0.0);
    };
    let Ok(func) = wasm_bindgen::JsCast::dyn_into::<js_sys::Function>(f) else {
        return (0.0, 0.0, 0.0, 0.0);
    };
    let Ok(rect) = func.call0(elem) else {
        return (0.0, 0.0, 0.0, 0.0);
    };
    let get = |key: &str| {
        js_sys::Reflect::get(&rect, &key.into())
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
    };
    (get("left"), get("top"), get("width"), get("height"))
}
