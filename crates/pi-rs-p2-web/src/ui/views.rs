//! Live split/tabbed Workbench and visual pane annotation overlay (`p2.views`,
//! upstream `apps/p2/plugins/views/{Workbench.tsx,annotate.tsx}`).

use crate::browser_plugins::{
    ArrangementNode, ViewAnnotationPin, ViewItemDescriptor, ViewsLayoutView,
};
use leptos::prelude::*;

/// Active drag state for a workbench splitter handle.
#[derive(Clone, Debug, PartialEq)]
struct SplitterDrag {
    path: Vec<u8>,
    direction: String,
    start_pos: f64,
    start_ratio: u8,
    span_px: f64,
}

fn title_for_view(id: &str, views: &[ViewItemDescriptor]) -> String {
    if id == "chat" {
        return "Chat".to_owned();
    }
    views
        .iter()
        .find(|v| v.id == id)
        .map(|v| {
            if v.title.is_empty() {
                v.id.clone()
            } else {
                v.title.clone()
            }
        })
        .unwrap_or_else(|| id.to_owned())
}

#[derive(Clone)]
struct RenderCtx {
    views: Vec<ViewItemDescriptor>,
    pins: Vec<ViewAnnotationPin>,
    local_tree: RwSignal<Option<ArrangementNode>>,
    annotate_mode: RwSignal<bool>,
    pending_pin: RwSignal<Option<(String, f64, f64)>>,
    dragging: RwSignal<Option<SplitterDrag>>,
    can_edit: bool,
    on_select: Callback<(String, Option<String>)>,
    on_close_view: Callback<String>,
}

fn render_arrangement(node: ArrangementNode, path: Vec<u8>, ctx: RenderCtx) -> AnyView {
    let RenderCtx {
        views,
        pins,
        local_tree,
        annotate_mode,
        pending_pin,
        dragging,
        can_edit,
        on_select,
        on_close_view,
    } = ctx.clone();
    match node {
        ArrangementNode::Leaf { tabs, active } => {
            let active_id = active
                .clone()
                .filter(|a| tabs.iter().any(|t| t == a))
                .or_else(|| tabs.first().cloned());
            let active_desc = active_id
                .as_deref()
                .and_then(|aid| views.iter().find(|v| v.id == aid))
                .cloned();
            let pane_pins: Vec<ViewAnnotationPin> = active_id
                .as_deref()
                .map(|aid| pins.iter().filter(|p| p.view_id == aid).cloned().collect())
                .unwrap_or_default();
            let active_for_split_h = active_id.clone();
            let active_for_split_v = active_id.clone();
            let active_for_click = active_id.clone();
            let views_for_tabs = views.clone();

            view! {
                <div class="view-leaf views-pane" data-view-pane=active_id.clone().unwrap_or_default()>
                    <div class="view-tab-strip views-tabs" role="tablist">
                        {tabs.into_iter().map(|tid| {
                            let is_active = active_id.as_deref() == Some(tid.as_str());
                            let tid_sel = tid.clone();
                            let tid_cls = tid.clone();
                            let label = title_for_view(&tid, &views_for_tabs);
                            view! {
                                <span
                                    class=if is_active { "view-tab views-tab on" } else { "view-tab views-tab" }
                                    data-active=is_active.to_string()
                                >
                                    <button
                                        type="button"
                                        role="tab"
                                        aria-selected=is_active.to_string()
                                        on:click=move |_| {
                                            local_tree.update(|t| {
                                                if let Some(tree) = t.as_mut() {
                                                    tree.activate_tab(&tid_sel);
                                                }
                                            });
                                            on_select.run((tid_sel.clone(), None));
                                        }
                                    >{label}</button>
                                    {can_edit.then(|| view! {
                                        <button
                                            type="button"
                                            class="views-tab-close"
                                            aria-label="Close view"
                                            on:click=move |_| {
                                                local_tree.update(|t| {
                                                    if let Some(tree) = t.take() {
                                                        *t = tree.remove_tab(&tid_cls);
                                                    }
                                                });
                                                on_close_view.run(tid_cls.clone());
                                            }
                                        >"×"</button>
                                    })}
                                </span>
                            }
                        }).collect_view()}
                        {can_edit.then(|| {
                            let h_id = active_for_split_h.clone();
                            let v_id = active_for_split_v.clone();
                            view! {
                                <span class="view-leaf-actions">
                                    <button
                                        type="button"
                                        class="button small"
                                        title="Split horizontally"
                                        data-testid="views-split-row"
                                        on:click=move |_| {
                                            if let Some(ref aid) = h_id {
                                                let next_tab = format!("{aid}-split");
                                                local_tree.update(|t| {
                                                    if let Some(tree) = t.as_mut() {
                                                        tree.split_with(aid, next_tab, "row");
                                                    }
                                                });
                                            }
                                        }
                                    >"⬌"</button>
                                    <button
                                        type="button"
                                        class="button small"
                                        title="Split vertically"
                                        data-testid="views-split-col"
                                        on:click=move |_| {
                                            if let Some(ref aid) = v_id {
                                                let next_tab = format!("{aid}-split");
                                                local_tree.update(|t| {
                                                    if let Some(tree) = t.as_mut() {
                                                        tree.split_with(aid, next_tab, "column");
                                                    }
                                                });
                                            }
                                        }
                                    >"⬍"</button>
                                </span>
                            }
                        })}
                    </div>
                    <div
                        class="view-pane-surface"
                        data-annotate=move || if annotate_mode.get() { "pin" } else { "off" }
                        on:click=move |ev| {
                            if !annotate_mode.get_untracked() {
                                return;
                            }
                            let Some(ref aid) = active_for_click else {
                                return;
                            };
                            #[cfg(target_arch = "wasm32")]
                            let (x_pct, y_pct) = {
                                use wasm_bindgen::JsCast;
                                if let Some(el) = ev.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
                                    let (left, top, width, height) = crate::ui::element_rect(&el);
                                    let w = width.max(1.0);
                                    let h = height.max(1.0);
                                    let x = ((f64::from(ev.client_x()) - left) / w * 100.0).clamp(2.0, 98.0);
                                    let y = ((f64::from(ev.client_y()) - top) / h * 100.0).clamp(2.0, 98.0);
                                    (x, y)
                                } else {
                                    (50.0, 50.0)
                                }
                            };
                            #[cfg(not(target_arch = "wasm32"))]
                            let (x_pct, y_pct) = {
                                let _ = ev;
                                (50.0, 50.0)
                            };
                            pending_pin.set(Some((aid.clone(), x_pct, y_pct)));
                        }
                    >
                        {if let Some(desc) = active_desc {
                            view! {
                                <div class="view-pane-content">
                                    <div class="small">
                                        <strong>{if desc.title.is_empty() { desc.id.clone() } else { desc.title }}</strong>
                                        <span class="muted">{format!(" ({})", desc.kind)}</span>
                                    </div>
                                    {desc.target.map(|t| view! { <p class="mono small muted">{t}</p> })}
                                </div>
                            }.into_any()
                        } else {
                            view! {
                                <p class="small muted">"Empty pane"</p>
                            }.into_any()
                        }}
                        {(!pane_pins.is_empty()).then(|| view! {
                            <div class="views-pin-layer" data-testid="views-pin-layer">
                                {pane_pins.into_iter().enumerate().map(|(idx, pin)| {
                                    let style = format!("left: {:.1}%; top: {:.1}%", pin.x_pct, pin.y_pct);
                                    view! {
                                        <span
                                            class="views-annotation-pin"
                                            data-pin-id=pin.id
                                            title=pin.text
                                            style=style
                                        >{format!("{}", idx + 1)}</span>
                                    }
                                }).collect_view()}
                            </div>
                        })}
                    </div>
                </div>
            }
            .into_any()
        }
        ArrangementNode::Split {
            direction,
            ratio,
            first,
            second,
        } => {
            let mut first_path = path.clone();
            first_path.push(0);
            let mut second_path = path.clone();
            second_path.push(1);
            let first_view = render_arrangement(*first, first_path, ctx.clone());
            let second_view = render_arrangement(*second, second_path, ctx);
            let dir_for_drag = direction.clone();
            let dir_class = if direction == "column" || direction == "vertical" {
                "views-splitter column"
            } else {
                "views-splitter row"
            };
            let path_for_drag = path.clone();
            view! {
                <div
                    class="view-split"
                    data-direction=direction
                    style=format!("--split-ratio: {ratio}%")
                >
                    <div class="view-split-first" style=format!("flex: 0 0 {ratio}%")>{first_view}</div>
                    <div
                        class=dir_class
                        role="separator"
                        aria-label="Resize split pane"
                        data-testid="views-splitter"
                        on:pointerdown=move |ev| {
                            ev.prevent_default();
                            let start_pos = if dir_for_drag == "column" || dir_for_drag == "vertical" {
                                f64::from(ev.client_y())
                            } else {
                                f64::from(ev.client_x())
                            };
                            #[cfg(target_arch = "wasm32")]
                            let span_px = {
                                use wasm_bindgen::JsCast;
                                ev.current_target()
                                    .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                                    .and_then(|el| el.parent_element())
                                    .map(|p| {
                                        let (_, _, width, height) = crate::ui::element_rect(&p);
                                        if dir_for_drag == "column" || dir_for_drag == "vertical" {
                                            height.max(100.0)
                                        } else {
                                            width.max(100.0)
                                        }
                                    })
                                    .unwrap_or(400.0)
                            };
                            #[cfg(not(target_arch = "wasm32"))]
                            let span_px = 400.0f64;
                            dragging.set(Some(SplitterDrag {
                                path: path_for_drag.clone(),
                                direction: dir_for_drag.clone(),
                                start_pos,
                                start_ratio: ratio,
                                span_px,
                            }));
                        }
                    ></div>
                    <div class="view-split-second" style=format!("flex: 1 1 {}%", 100u8.saturating_sub(ratio))>{second_view}</div>
                </div>
            }
            .into_any()
        }
    }
}

/// Interactive `p2.views` live split/tabbed workbench panel with drag-resize splitters
/// and visual pane annotation pin overlay.
#[component]
pub fn ViewsPanel(
    view_state: ViewsLayoutView,
    err: Option<String>,
    on_close: Callback<()>,
    on_open_view: Callback<()>,
    on_select_view: Callback<(String, Option<String>)>,
    on_close_view: Callback<String>,
    on_unannotate: Callback<Vec<String>>,
    #[prop(optional)] on_annotate: Option<Callback<(String, String, f64, f64)>>,
) -> impl IntoView {
    let can_edit = view_state.can_edit;
    let initial_tree = view_state.arrangement.clone().or_else(|| {
        if view_state.views.is_empty() {
            None
        } else {
            let tabs: Vec<String> = view_state.views.iter().map(|v| v.id.clone()).collect();
            let active = tabs.first().cloned();
            Some(ArrangementNode::Leaf { tabs, active })
        }
    });
    let local_tree = RwSignal::new(initial_tree);
    let annotate_mode = RwSignal::new(false);
    let pending_pin = RwSignal::new(Option::<(String, f64, f64)>::None);
    let pin_note = RwSignal::new(String::new());
    let dragging = RwSignal::new(Option::<SplitterDrag>::None);

    let views_for_tree = view_state.views.clone();
    let pins_for_tree = view_state.annotation_pins.clone();

    view! {
        <div
            class="sheet views-workbench"
            role="dialog"
            aria-label="Views"
            data-testid="panel-views"
            data-annotate=move || if annotate_mode.get() { "pin" } else { "off" }
            on:pointermove=move |ev| {
                if let Some(drag) = dragging.get_untracked() {
                    let cur = if drag.direction == "column" || drag.direction == "vertical" {
                        f64::from(ev.client_y())
                    } else {
                        f64::from(ev.client_x())
                    };
                    let delta_pct = ((cur - drag.start_pos) / drag.span_px.max(1.0)) * 100.0;
                    let next_ratio = (f64::from(drag.start_ratio) + delta_pct).round().clamp(15.0, 85.0) as u8;
                    local_tree.update(|t| {
                        if let Some(tree) = t.as_mut() {
                            tree.resize_at_path(&drag.path, next_ratio);
                        }
                    });
                }
            }
            on:pointerup=move |_| dragging.set(None)
        >
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"Views ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Unavailable: {e}")}</p> })}
            <div class="row-actions views-annotate-bar" role="toolbar" aria-label="Workbench controls">
                {can_edit.then(|| view! {
                    <button type="button" class="button small" on:click=move |_| on_open_view.run(())>"Open View"</button>
                })}
                {can_edit.then(|| view! {
                    <button
                        type="button"
                        class="button small"
                        data-testid="views-annotate-toggle"
                        aria-pressed=move || annotate_mode.get().to_string()
                        on:click=move |_| {
                            annotate_mode.update(|m| *m = !*m);
                            if !annotate_mode.get_untracked() {
                                pending_pin.set(None);
                            }
                        }
                    >
                        {move || if annotate_mode.get() { "Done Annotating" } else { "Annotate Pin" }}
                    </button>
                })}
            </div>
            {move || annotate_mode.get().then(|| view! {
                <p class="views-annotate-hint small muted">"Click any pane surface below to place an annotation pin."</p>
            })}
            {move || pending_pin.get().map(|(view_id, x_pct, y_pct)| {
                let vid_submit = view_id.clone();
                view! {
                    <form
                        class="views-comment panel-form"
                        data-testid="views-pin-form"
                        on:submit=move |ev| {
                            ev.prevent_default();
                            let note = pin_note.get_untracked().trim().to_owned();
                            if !note.is_empty() && let Some(cb) = on_annotate {
                                cb.run((vid_submit.clone(), note, x_pct, y_pct));
                            }
                            pin_note.set(String::new());
                            pending_pin.set(None);
                        }
                    >
                        <span class="small muted">{format!("Pin on {view_id} ({:.0}%, {:.0}%)", x_pct, y_pct)}</span>
                        <input
                            type="text"
                            placeholder="Annotation note..."
                            data-testid="views-pin-note-input"
                            prop:value=move || pin_note.get()
                            on:input=move |ev| pin_note.set(event_target_value(&ev))
                        />
                        <div class="row-actions">
                            <button type="submit" class="button small primary">"Save Pin"</button>
                            <button type="button" class="button small" on:click=move |_| pending_pin.set(None)>"Cancel"</button>
                        </div>
                    </form>
                }
            })}
            <div class="views-arrangement-host" data-testid="views-arrangement">
                {move || local_tree.get().map(|arr| {
                    render_arrangement(
                        arr,
                        Vec::new(),
                        RenderCtx {
                            views: views_for_tree.clone(),
                            pins: pins_for_tree.clone(),
                            local_tree,
                            annotate_mode,
                            pending_pin,
                            dragging,
                            can_edit,
                            on_select: on_select_view,
                            on_close_view,
                        },
                    )
                })}
            </div>
            <ul class="plugin-list">
                {view_state.views.into_iter().map(|v| {
                    let id_sel = v.id.clone();
                    let id_cls = v.id.clone();
                    let target = v.target.clone();
                    view! {
                        <li class="row-actions">
                            <button type="button" on:click=move |_| on_select_view.run((id_sel.clone(), target.clone()))>
                                {format!("{} ({})", if v.title.is_empty() { &v.id } else { &v.title }, v.kind)}
                            </button>
                            {can_edit.then(|| view! {
                                <button type="button" class="button small" on:click=move |_| on_close_view.run(id_cls.clone())>"Close"</button>
                            })}
                        </li>
                    }
                }).collect_view()}
            </ul>
            {(!view_state.annotations.is_empty()).then(|| view! {
                <div class="view-annotations views-notes">
                    <p class="small muted">"Annotations"</p>
                    <ul class="plugin-list">
                        {view_state.annotations.into_iter().map(|(aid, text)| {
                            let id_del = aid.clone();
                            view! {
                                <li class="row-actions">
                                    <span class="small">{text}</span>
                                    {can_edit.then(|| view! {
                                        <button type="button" class="button small" on:click=move |_| on_unannotate.run(vec![id_del.clone()])>"Clear"</button>
                                    })}
                                </li>
                            }
                        }).collect_view()}
                    </ul>
                </div>
            })}
        </div>
    }
}
