//! Interactive side panels for Wave 1.6b (`Settings`, `Models`, `Mcp`, `Sharing`, `Tree`, `Artifacts`).

use crate::browser_plugins::{
    ArtifactsView, DEFAULT_INVITE_SECONDS, INVITE_DURATIONS, McpServersView, ModelsView,
    SettingsSection, SettingsView, SharingView, TreeView, build_tree_graph, format_valid_until_utc,
};
use crate::markdown::{render_diff_html, render_html};
use crate::state::artifact_kinds::{ArtifactBridgeMessage, ArtifactTextCache};
#[cfg(target_arch = "wasm32")]
use crate::state::artifact_kinds::{
    BlockSnapshot, ReadingPlace, capture_reading_place, compute_scroll_delta,
    is_allowed_artifact_origin, is_heading_tag, parse_artifact_bridge_message,
};
use leptos::prelude::*;

/// Interactive Settings panel (`p2.settings` `update` mutations) with structured sections
/// (`Appearance`, `Detail`, `Models`, `Backup`, `Voice`, `Devices`, `Shortcuts`, `Advanced`).
#[component]
pub fn SettingsPanel(
    view_state: SettingsView,
    err: Option<String>,
    on_close: Callback<()>,
    on_update: Callback<(String, String)>,
    on_unset: Callback<String>,
    #[prop(optional)] theme_label: Option<Signal<&'static str>>,
    #[prop(optional)] on_cycle_theme: Option<Callback<()>>,
    #[prop(optional)] on_open_section_panel: Option<Callback<&'static str>>,
) -> impl IntoView {
    let active_section = RwSignal::new(SettingsSection::Appearance);
    let new_key = RwSignal::new(String::new());
    let new_val = RwSignal::new(String::new());
    let owner_name = RwSignal::new(
        view_state
            .get_str("ownerName")
            .unwrap_or_default()
            .to_owned(),
    );
    let detail_val = RwSignal::new(view_state.detail_level().to_string());
    let thinking_val = RwSignal::new(view_state.thinking_level().to_owned());
    let default_model_val = RwSignal::new(
        view_state
            .get_str("defaultModel")
            .unwrap_or_default()
            .to_owned(),
    );
    let compaction_val = RwSignal::new(
        view_state
            .get_str("compaction")
            .unwrap_or_default()
            .to_owned(),
    );
    let voice_engine_val = RwSignal::new(
        view_state
            .get_str("voiceEngine")
            .unwrap_or_default()
            .to_owned(),
    );
    let entries_clone = view_state.entries.clone();

    view! {
        <div class="sheet settings-window" role="dialog" aria-label="Settings" data-testid="panel-settings">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"Settings ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Status: {e}")}</p> })}
            <nav class="settings-nav" aria-label="Settings sections" data-testid="settings-sections">
                {SettingsSection::ALL.iter().copied().map(|sec| {
                    let is_active = move || active_section.get() == sec;
                    view! {
                        <button
                            type="button"
                            class="settings-nav-item"
                            data-section=sec.label()
                            aria-current=move || is_active().then_some("page")
                            on:click=move |_| active_section.set(sec)
                        >{sec.label()}</button>
                    }
                }).collect_view()}
            </nav>
            <div class="settings-pane">
                {move || {
                    let entries_for_adv = entries_clone.clone();
                    match active_section.get() {
                        SettingsSection::Appearance => view! {
                            <section class="settings-section" data-testid="settings-section-appearance">
                                <p class="muted small">"Appearance and identity settings."</p>
                                <div class="settings-row">
                                    <span>"Theme"</span>
                                    <button
                                        type="button"
                                        class="button small"
                                        data-testid="settings-theme-btn"
                                        on:click=move |_| {
                                            if let Some(cb) = on_cycle_theme {
                                                cb.run(());
                                            } else {
                                                on_update.run(("theme".into(), "toggle".into()));
                                            }
                                        }
                                    >
                                        {move || theme_label.map_or("System / Light / Dark", |s| s.get())}
                                    </button>
                                </div>
                                <div class="settings-row">
                                    <label class="field">
                                        <span class="small muted">"Your name on messages"</span>
                                        <input
                                            type="text"
                                            placeholder="Owner"
                                            data-testid="settings-owner-name"
                                            prop:value=move || owner_name.get()
                                            on:input=move |ev| owner_name.set(event_target_value(&ev))
                                        />
                                    </label>
                                    <button
                                        type="button"
                                        class="button small"
                                        on:click=move |_| {
                                            let v = owner_name.get_untracked().trim().to_owned();
                                            if v.is_empty() {
                                                on_unset.run("ownerName".into());
                                            } else {
                                                on_update.run(("ownerName".into(), v));
                                            }
                                        }
                                    >"Save"</button>
                                </div>
                            </section>
                        }.into_any(),
                        SettingsSection::Detail => view! {
                            <section class="settings-section" data-testid="settings-section-detail">
                                <label class="field">
                                    <span class="small muted">"Chat detail level"</span>
                                    <select
                                        class="input"
                                        data-testid="settings-detail-select"
                                        prop:value=move || detail_val.get()
                                        on:change=move |ev| {
                                            let v = event_target_value(&ev);
                                            detail_val.set(v.clone());
                                            on_update.run(("detail".into(), v));
                                        }
                                    >
                                        <option value="1">"1: only the answer, the rest on one wheel"</option>
                                        <option value="2">"2: texts, thinking and calls on wheels"</option>
                                        <option value="3">"3: thinking too (collapsed), calls on wheels"</option>
                                        <option value="4">"4: everything, each call as a row"</option>
                                    </select>
                                </label>
                            </section>
                        }.into_any(),
                        SettingsSection::Models => view! {
                            <section class="settings-section" data-testid="settings-section-models">
                                <label class="field">
                                    <span class="small muted">"Thinking level"</span>
                                    <select
                                        class="input"
                                        data-testid="settings-thinking-select"
                                        prop:value=move || thinking_val.get()
                                        on:change=move |ev| {
                                            let v = event_target_value(&ev);
                                            thinking_val.set(v.clone());
                                            on_update.run(("thinkingLevel".into(), v));
                                        }
                                    >
                                        <option value="off">"off"</option>
                                        <option value="minimal">"minimal"</option>
                                        <option value="low">"low"</option>
                                        <option value="medium">"medium"</option>
                                        <option value="high">"high"</option>
                                        <option value="xhigh">"xhigh"</option>
                                        <option value="max">"max"</option>
                                    </select>
                                </label>
                                <div class="settings-row">
                                    <input
                                        type="text"
                                        placeholder="Default model JSON or provider/model"
                                        prop:value=move || default_model_val.get()
                                        on:input=move |ev| default_model_val.set(event_target_value(&ev))
                                    />
                                    <button
                                        type="button"
                                        class="button small"
                                        on:click=move |_| {
                                            let v = default_model_val.get_untracked().trim().to_owned();
                                            if v.is_empty() {
                                                on_unset.run("defaultModel".into());
                                            } else {
                                                on_update.run(("defaultModel".into(), v));
                                            }
                                        }
                                    >"Save"</button>
                                </div>
                                {on_open_section_panel.map(|cb| view! {
                                    <button type="button" class="button small" on:click=move |_| cb.run("models")>
                                        "Open Model Picker"
                                    </button>
                                })}
                            </section>
                        }.into_any(),
                        SettingsSection::Backup => view! {
                            <section class="settings-section" data-testid="settings-section-backup">
                                <p class="muted small">"Compaction and session persistence preferences."</p>
                                <div class="settings-row">
                                    <input
                                        type="text"
                                        placeholder="Compaction config JSON"
                                        prop:value=move || compaction_val.get()
                                        on:input=move |ev| compaction_val.set(event_target_value(&ev))
                                    />
                                    <button
                                        type="button"
                                        class="button small"
                                        on:click=move |_| {
                                            let v = compaction_val.get_untracked().trim().to_owned();
                                            if v.is_empty() {
                                                on_unset.run("compaction".into());
                                            } else {
                                                on_update.run(("compaction".into(), v));
                                            }
                                        }
                                    >"Save"</button>
                                </div>
                            </section>
                        }.into_any(),
                        SettingsSection::Voice => view! {
                            <section class="settings-section" data-testid="settings-section-voice">
                                <p class="muted small">"Voice engine and hands-free capture settings."</p>
                                <div class="settings-row">
                                    <input
                                        type="text"
                                        placeholder="Voice engine preference"
                                        prop:value=move || voice_engine_val.get()
                                        on:input=move |ev| voice_engine_val.set(event_target_value(&ev))
                                    />
                                    <button
                                        type="button"
                                        class="button small"
                                        on:click=move |_| {
                                            let v = voice_engine_val.get_untracked().trim().to_owned();
                                            if v.is_empty() {
                                                on_unset.run("voiceEngine".into());
                                            } else {
                                                on_update.run(("voiceEngine".into(), v));
                                            }
                                        }
                                    >"Save"</button>
                                </div>
                                {on_open_section_panel.map(|cb| view! {
                                    <button type="button" class="button small" on:click=move |_| cb.run("voice")>
                                        "Open Voice Controls"
                                    </button>
                                })}
                            </section>
                        }.into_any(),
                        SettingsSection::Devices => view! {
                            <section class="settings-section" data-testid="settings-section-devices">
                                <p class="muted small">"Pair another browser, mobile device, or CLI host."</p>
                                {on_open_section_panel.map(|cb| view! {
                                    <button type="button" class="button small" on:click=move |_| cb.run("devices")>
                                        "Manage Paired Devices"
                                    </button>
                                })}
                            </section>
                        }.into_any(),
                        SettingsSection::Shortcuts => view! {
                            <section class="settings-section" data-testid="settings-section-shortcuts">
                                <dl class="settings-shortcuts">
                                    <div class="settings-row"><dt>"⌘K / Ctrl+K"</dt><dd>"Command Menu"</dd></div>
                                    <div class="settings-row"><dt>"⌘B / Ctrl+B"</dt><dd>"Toggle Sidebar"</dd></div>
                                    <div class="settings-row"><dt>"⌘J / Ctrl+J"</dt><dd>"Toggle Terminal"</dd></div>
                                    <div class="settings-row"><dt>"⌘. / Double ⌘"</dt><dd>"Scope Prompt Picker"</dd></div>
                                    <div class="settings-row"><dt>"Esc"</dt><dd>"Close Panel / Stop"</dd></div>
                                </dl>
                            </section>
                        }.into_any(),
                        SettingsSection::Advanced => view! {
                            <section class="settings-section" data-testid="settings-section-advanced">
                                <form
                                    class="panel-form"
                                    on:submit=move |ev| {
                                        ev.prevent_default();
                                        let k = new_key.get_untracked().trim().to_owned();
                                        let v = new_val.get_untracked();
                                        if !k.is_empty() {
                                            on_update.run((k, v));
                                            new_key.set(String::new());
                                            new_val.set(String::new());
                                        }
                                    }
                                >
                                    <input
                                        type="text"
                                        placeholder="Setting key (e.g. detail)"
                                        data-testid="settings-key-input"
                                        prop:value=move || new_key.get()
                                        on:input=move |ev| new_key.set(event_target_value(&ev))
                                    />
                                    <input
                                        type="text"
                                        placeholder="JSON or string value"
                                        data-testid="settings-val-input"
                                        prop:value=move || new_val.get()
                                        on:input=move |ev| new_val.set(event_target_value(&ev))
                                    />
                                    <button type="submit" class="button small" data-testid="settings-save-btn">"Save"</button>
                                </form>
                                <dl class="settings-list">
                                    {entries_for_adv.into_iter().map(|(k, v)| {
                                        let key_edit = k.clone();
                                        let key_del = k.clone();
                                        let val_sig = RwSignal::new(v);
                                        view! {
                                            <div class="settings-row">
                                                <dt>{k}</dt>
                                                <dd class="settings-edit-row">
                                                    <input
                                                        type="text"
                                                        prop:value=move || val_sig.get()
                                                        on:input=move |ev| val_sig.set(event_target_value(&ev))
                                                    />
                                                    <button
                                                        type="button"
                                                        class="button small"
                                                        on:click=move |_| on_update.run((key_edit.clone(), val_sig.get_untracked()))
                                                    >"Apply"</button>
                                                    <button
                                                        type="button"
                                                        class="button small"
                                                        on:click=move |_| on_unset.run(key_del.clone())
                                                    >"Reset"</button>
                                                </dd>
                                            </div>
                                        }
                                    }).collect_view()}
                                </dl>
                            </section>
                        }.into_any(),
                    }
                }}
            </div>
        </div>
    }
}

/// Interactive Models panel (`setDefault`, per-session `p2.chat.configure`, `setEnabledModels`).
#[component]
pub fn ModelsPanel(
    view_state: ModelsView,
    err: Option<String>,
    on_close: Callback<()>,
    on_set_default: Callback<(String, String, String)>,
    on_set_session_model: Callback<(String, String, String)>,
    on_set_enabled: Callback<Vec<String>>,
) -> impl IntoView {
    let default_thinking = view_state
        .default_thinking
        .clone()
        .unwrap_or_else(|| "medium".to_owned());
    let thinking = RwSignal::new(default_thinking);
    let enabled_set = RwSignal::new(view_state.enabled_models.clone());

    view! {
        <div class="sheet" role="dialog" aria-label="Models" data-testid="panel-models">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"Models ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Unavailable: {e}")}</p> })}
            {view_state.default_model_id.as_ref().map(|m| view! {
                <p class="muted small">{format!("Default: {m}")}</p>
            })}
            <label class="panel-inline-field">
                <span class="small muted">"Thinking:"</span>
                <select
                    data-testid="models-thinking-select"
                    prop:value=move || thinking.get()
                    on:change=move |ev| thinking.set(event_target_value(&ev))
                >
                    <option value="off">"off"</option>
                    <option value="minimal">"minimal"</option>
                    <option value="low">"low"</option>
                    <option value="medium">"medium"</option>
                    <option value="high">"high"</option>
                    <option value="xhigh">"xhigh"</option>
                </select>
            </label>
            <ul class="plugin-list">
                {view_state.models.into_iter().map(|m| {
                    let full_id = format!("{}/{}", m.provider, m.model_id);
                    let full_toggle = full_id.clone();
                    let prov_def = m.provider.clone();
                    let mid_def = m.model_id.clone();
                    let prov_sess = m.provider.clone();
                    let mid_sess = m.model_id.clone();
                    let is_enabled = move || {
                        let list = enabled_set.get();
                        list.is_empty() || list.iter().any(|p| p == &full_toggle || p == "*")
                    };
                    view! {
                        <li class="model-item">
                            <label class="model-toggle">
                                <input
                                    type="checkbox"
                                    prop:checked=is_enabled
                                    on:change=move |_| {
                                        let mut next = enabled_set.get_untracked();
                                        let id = format!("{}/{}", m.provider, m.model_id);
                                        if let Some(pos) = next.iter().position(|x| x == &id) {
                                            next.remove(pos);
                                        } else {
                                            next.push(id);
                                        }
                                        enabled_set.set(next.clone());
                                        on_set_enabled.run(next);
                                    }
                                />
                                <span>{full_id}</span>
                            </label>
                            <div class="model-actions">
                                <button
                                    type="button"
                                    class="button small"
                                    on:click=move |_| on_set_default.run((prov_def.clone(), mid_def.clone(), thinking.get_untracked()))
                                >"Default"</button>
                                <button
                                    type="button"
                                    class="button small"
                                    on:click=move |_| on_set_session_model.run((prov_sess.clone(), mid_sess.clone(), thinking.get_untracked()))
                                >"Use here"</button>
                            </div>
                        </li>
                    }
                }).collect_view()}
            </ul>
        </div>
    }
}

/// Interactive MCP Servers panel (`signIn`, `paste`, `cancelSignIn`, `signOut`, `restart`).
#[component]
pub fn McpPanel(
    view_state: McpServersView,
    err: Option<String>,
    on_close: Callback<()>,
    on_restart: Callback<String>,
    on_sign_in: Callback<String>,
    on_sign_out: Callback<String>,
    on_paste_redirect: Callback<(String, String)>,
    on_cancel_sign_in: Callback<String>,
) -> impl IntoView {
    let redirect_url = RwSignal::new(String::new());

    view! {
        <div class="sheet" role="dialog" aria-label="MCP Servers" data-testid="panel-mcp">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"MCP Servers ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Unavailable: {e}")}</p> })}
            {view_state.can_manage.then(|| (!view_state.sign_ins.is_empty()).then(|| view! {
                <div class="mcp-sign-ins">
                    <p class="small muted">"Pending OAuth sign-ins:"</p>
                    <input
                        type="url"
                        placeholder="Paste redirect URL..."
                        data-testid="mcp-redirect-input"
                        prop:value=move || redirect_url.get()
                        on:input=move |ev| redirect_url.set(event_target_value(&ev))
                    />
                    {view_state.sign_ins.into_iter().map(|sid| {
                        let sid_paste = sid.clone();
                        let sid_cancel = sid.clone();
                        view! {
                            <div class="mcp-signin-row">
                                <span>{sid}</span>
                                <button
                                    type="button"
                                    class="button small"
                                    on:click=move |_| {
                                        let url = redirect_url.get_untracked();
                                        if !url.trim().is_empty() {
                                            on_paste_redirect.run((sid_paste.clone(), url));
                                            redirect_url.set(String::new());
                                        }
                                    }
                                >"Submit URL"</button>
                                <button
                                    type="button"
                                    class="button small"
                                    on:click=move |_| on_cancel_sign_in.run(sid_cancel.clone())
                                >"Cancel"</button>
                            </div>
                        }
                    }).collect_view()}
                </div>
            }))}
            <ul class="plugin-list">
                {view_state.instances.into_iter().map(|inst| {
                    let id_restart = inst.id.clone();
                    let srv_in = inst.server.clone();
                    let srv_out = inst.server.clone();
                    let can_manage = view_state.can_manage;
                    view! {
                        <li class="mcp-row">
                            <span>{format!("{} [{}] ({} tools)", inst.server, inst.status, inst.tool_count)}</span>
                            {can_manage.then(|| view! {
                                <div class="mcp-actions">
                                    <button type="button" class="button small" on:click=move |_| on_restart.run(id_restart.clone())>"Restart"</button>
                                    <button type="button" class="button small" on:click=move |_| on_sign_in.run(srv_in.clone())>"Sign In"</button>
                                    <button type="button" class="button small" on:click=move |_| on_sign_out.run(srv_out.clone())>"Sign Out"</button>
                                </div>
                            })}
                        </li>
                    }
                }).collect_view()}
            </ul>
        </div>
    }
}

/// Interactive Sharing panel (`link`, `share`, `remove`, and Radius `ShareInvite`).
#[component]
pub fn SharingPanel(
    view_state: SharingView,
    err: Option<String>,
    on_close: Callback<()>,
    on_create_link: Callback<(String, bool)>,
    on_create_invite: Callback<(String, u64)>,
    on_reset_link: Callback<String>,
    on_share_email: Callback<(String, String)>,
    on_remove_guest: Callback<String>,
) -> impl IntoView {
    let email = RwSignal::new(String::new());
    let mode = RwSignal::new("view".to_owned());
    let valid_for = RwSignal::new(DEFAULT_INVITE_SECONDS);
    let invites_on = view_state.invites_enabled;
    #[cfg(target_arch = "wasm32")]
    let now_ms = js_sys::Date::now().max(0.0) as u64;
    #[cfg(not(target_arch = "wasm32"))]
    let now_ms = 0u64;

    view! {
        <div class="sheet" role="dialog" aria-label="Sharing" data-testid="panel-sharing">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"Sharing ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Unavailable: {e}")}</p> })}
            {invites_on.then(|| view! {
                <p class="muted small" data-testid="share-invites-note">
                    "Through Radius every copied link is a new invite: anyone with it can join until it expires. Guests stay while their page is open; Reset ends the link and all its invites."
                </p>
            })}
            {invites_on.then(|| view! {
                <div class="share-row">
                    <span>"Valid for"</span>
                    <select
                        class="input"
                        aria-label="Valid for"
                        data-testid="share-invite-duration"
                        prop:value=move || valid_for.get().to_string()
                        on:change=move |ev| {
                            if let Ok(sec) = event_target_value(&ev).parse::<u64>() {
                                valid_for.set(sec);
                            }
                        }
                    >
                        {INVITE_DURATIONS.iter().map(|(seconds, label)| {
                            let val = seconds.to_string();
                            view! {
                                <option value=val>{*label}</option>
                            }
                        }).collect_view()}
                    </select>
                </div>
            })}
            <div class="sharing-actions">
                <button
                    type="button"
                    class="button small"
                    data-testid="share-link-view-btn"
                    on:click=move |_| {
                        if invites_on {
                            on_create_invite.run(("view".into(), valid_for.get_untracked()));
                        } else {
                            on_create_link.run(("view".into(), false));
                        }
                    }
                >{if invites_on { "Copy View Invite" } else { "Create View Link" }}</button>
                <button
                    type="button"
                    class="button small"
                    data-testid="share-link-full-btn"
                    on:click=move |_| {
                        if invites_on {
                            on_create_invite.run(("full".into(), valid_for.get_untracked()));
                        } else {
                            on_create_link.run(("full".into(), false));
                        }
                    }
                >{if invites_on { "Copy Full Invite" } else { "Create Full Link" }}</button>
            </div>
            {["view", "full"].into_iter().filter_map(|m| {
                let exp = view_state.invite_expires_at.get(m).copied();
                let exists = view_state.links.iter().any(|l| l.mode == m);
                (exp.is_some() || exists).then(|| {
                    let mode_reset = m.to_owned();
                    view! {
                        <div class="share-row">
                            <span>
                                {if m == "view" { "Read-only" } else { "Read/write" }}
                                {exp.map(|ts| view! {
                                    <small class="muted">{format!(" · copied, valid until {}", format_valid_until_utc(ts, now_ms))}</small>
                                })}
                            </span>
                            {exists.then(|| view! {
                                <button
                                    type="button"
                                    class="button small"
                                    data-testid=format!("share-reset-{m}-btn")
                                    on:click=move |_| on_reset_link.run(mode_reset.clone())
                                >"Reset"</button>
                            })}
                        </div>
                    }
                })
            }).collect_view()}
            {view_state.last_copied_url.map(|(m, u)| view! {
                <p class="muted small" data-testid="share-last-copied">{format!("Copied {m}: {u}")}</p>
            })}
            <form
                class="panel-form"
                on:submit=move |ev| {
                    ev.prevent_default();
                    let addr = email.get_untracked().trim().to_owned();
                    if !addr.is_empty() {
                        on_share_email.run((addr, mode.get_untracked()));
                        email.set(String::new());
                    }
                }
            >
                <input
                    type="email"
                    placeholder="Invite by email"
                    data-testid="share-email-input"
                    prop:value=move || email.get()
                    on:input=move |ev| email.set(event_target_value(&ev))
                />
                <select prop:value=move || mode.get() on:change=move |ev| mode.set(event_target_value(&ev))>
                    <option value="view">"view"</option>
                    <option value="full">"full"</option>
                </select>
                <button type="submit" class="button small">"Share"</button>
            </form>
            <ul class="plugin-list">
                {view_state.links.into_iter().map(|l| view! {
                    <li>{format!("{}: {}", l.mode, l.url)}</li>
                }).collect_view()}
                {view_state.guests.into_iter().map(|g| {
                    let gid = g.id.clone();
                    view! {
                        <li class="guest-row">
                            <span>{format!("{} ({})", g.name, g.mode)}</span>
                            <button
                                type="button"
                                class="button small"
                                on:click=move |_| on_remove_guest.run(gid.clone())
                            >"Remove"</button>
                        </li>
                    }
                }).collect_view()}
            </ul>
        </div>
    }
}

/// Interactive Session Tree panel (`select`, `navigate`, `branch`, `rename`) with visual branch graph
/// and search/filter input.
#[component]
pub fn TreePanel(
    view_state: TreeView,
    err: Option<String>,
    on_close: Callback<()>,
    on_select_branch: Callback<u64>,
    on_navigate: Callback<u64>,
    on_branch: Callback<u64>,
    on_rename_branch: Callback<(u64, String)>,
) -> impl IntoView {
    let rename_label = RwSignal::new(String::new());
    let search_q = RwSignal::new(String::new());
    let current = view_state.current;
    let tree_for_graph = view_state.clone();

    view! {
        <div class="sheet tree-panel" role="dialog" aria-label="Session Tree" data-testid="panel-tree">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"Session Tree ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Unavailable: {e}")}</p> })}
            <div class="panel-form">
                <input
                    type="search"
                    placeholder="Filter branches or turns..."
                    data-testid="tree-search-input"
                    prop:value=move || search_q.get()
                    on:input=move |ev| search_q.set(event_target_value(&ev))
                />
            </div>
            <div class="tree-rename-row">
                <input
                    type="text"
                    placeholder="Rename active branch..."
                    prop:value=move || rename_label.get()
                    on:input=move |ev| rename_label.set(event_target_value(&ev))
                />
                {current.map(|conv| view! {
                    <button
                        type="button"
                        class="button small"
                        on:click=move |_| {
                            let label = rename_label.get_untracked().trim().to_owned();
                            if !label.is_empty() {
                                on_rename_branch.run((conv, label));
                                rename_label.set(String::new());
                            }
                        }
                    >"Rename"</button>
                })}
            </div>
            <ul class="plugin-list tree-branches" data-testid="tree-branches">
                {view_state.branches.into_iter().map(|b| {
                    let conv = b.conversation;
                    let is_current = current == Some(conv);
                    let label = b.label.unwrap_or_else(|| format!("Branch {conv}"));
                    view! {
                        <li class="tree-branch-row" data-current=is_current.to_string()>
                            <button type="button" on:click=move |_| on_select_branch.run(conv)>
                                <span class=if is_current { "tree-ref main" } else { "tree-ref" }>
                                    {if is_current { format!("● {label}") } else { label }}
                                </span>
                            </button>
                        </li>
                    }
                }).collect_view()}
            </ul>
            {move || {
                let rows = build_tree_graph(&tree_for_graph, &search_q.get());
                (!rows.is_empty()).then(|| view! {
                    <div class="tree-nodes tree-toc">
                        <p class="small muted">"Branch graph"</p>
                        <ul class="plugin-list tree-graph" data-testid="tree-graph">
                            {rows.into_iter().map(|row| {
                                let entry = row.entry;
                                let preview: String = row.text.chars().take(72).collect();
                                let indent_style = format!("padding-left: {}px", row.depth.min(8) * 14);
                                view! {
                                    <li
                                        class=if row.is_current_branch { "tree-node-row current" } else { "tree-node-row inset" }
                                        data-depth=row.depth.to_string()
                                        style=indent_style
                                    >
                                        <span class="tree-connector mono small muted">{row.connector}</span>
                                        <span class="tree-line">
                                            {row.branch_label.map(|lbl| view! {
                                                <span class=if row.is_current_branch { "tree-ref main" } else { "tree-ref" }>{lbl}</span>
                                            })}
                                            <span class="tree-text small" data-role=row.role.clone()>
                                                {format!("#{entry} [{}] {preview}", row.role)}
                                            </span>
                                        </span>
                                        <div class="row-actions">
                                            <button type="button" class="button small" on:click=move |_| on_navigate.run(entry)>"Jump"</button>
                                            <button type="button" class="button small" on:click=move |_| on_branch.run(entry)>"Branch"</button>
                                        </div>
                                    </li>
                                }
                            }).collect_view()}
                        </ul>
                    </div>
                })
            }}
        </div>
    }
}

/// Interactive Artifacts panel with sandboxed `/artifact-frame` iframe + `postMessage` bridge,
/// markdown view with scroll preservation, `v-1` diff toggle, and delete.
#[component]
pub fn ArtifactsPanel(
    view_state: ArtifactsView,
    session_id: Option<String>,
    err: Option<String>,
    on_close: Callback<()>,
    on_read: Callback<String>,
    on_remove: Callback<String>,
    #[prop(optional)] on_bridge_message: Option<Callback<(String, ArtifactBridgeMessage)>>,
) -> impl IntoView {
    let show_diff = RwSignal::new(false);
    let frame_height = RwSignal::new(view_state.frame_height);
    let cached_text = StoredValue::new(ArtifactTextCache::default());
    #[cfg(target_arch = "wasm32")]
    let reading_place = StoredValue::new(ReadingPlace::default());
    #[cfg(target_arch = "wasm32")]
    let md_scroller = NodeRef::<leptos::html::Div>::new();
    #[cfg(target_arch = "wasm32")]
    let iframe_ref = NodeRef::<leptos::html::Iframe>::new();

    let selected_kind = view_state
        .selected_id
        .as_deref()
        .and_then(|id| view_state.items.iter().find(|i| i.id == id))
        .map(|i| i.kind.clone());
    let selected_version = view_state
        .selected_id
        .as_deref()
        .and_then(|id| view_state.items.iter().find(|i| i.id == id))
        .map(|i| i.version)
        .unwrap_or(view_state.selected_version.max(1));

    if let (Some(aid), Some(fresh)) = (
        view_state.selected_id.as_deref(),
        view_state.selected_content.clone(),
    ) {
        cached_text.update_value(|cache| {
            cache.update(aid, selected_version, fresh);
            if selected_version > 1
                && let Some(prev) = view_state.selected_previous_content.clone()
            {
                cache.record_version(aid, selected_version - 1, prev);
            }
        });
    }

    #[cfg(target_arch = "wasm32")]
    {
        let selected_for_listener = view_state.selected_id.clone();
        Effect::new(move |_| {
            use wasm_bindgen::JsCast;
            use wasm_bindgen::closure::Closure;
            let Some(aid) = selected_for_listener.clone() else {
                return;
            };
            let win = window();
            let page_origin = win.location().origin().unwrap_or_default();
            let cb =
                Closure::<dyn Fn(web_sys::MessageEvent)>::new(move |ev: web_sys::MessageEvent| {
                    if !is_allowed_artifact_origin(&ev.origin(), &page_origin) {
                        return;
                    }
                    let Some(frame_el) = iframe_ref.get_untracked() else {
                        return;
                    };
                    let Ok(content_win) = js_sys::Reflect::get(&frame_el, &"contentWindow".into())
                    else {
                        return;
                    };
                    if content_win.is_null() || content_win.is_undefined() {
                        return;
                    }
                    let Ok(ev_source) = js_sys::Reflect::get(&ev, &"source".into()) else {
                        return;
                    };
                    if ev_source != content_win {
                        return;
                    }
                    let Ok(json_str) = js_sys::JSON::stringify(&ev.data()) else {
                        return;
                    };
                    let Some(text) = json_str.as_string() else {
                        return;
                    };
                    let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) else {
                        return;
                    };
                    let Some(msg) = parse_artifact_bridge_message(&val) else {
                        return;
                    };
                    if let ArtifactBridgeMessage::Resize { height } = msg {
                        frame_height.set(Some(height));
                    }
                    if let Some(handler) = on_bridge_message {
                        handler.run((aid.clone(), msg));
                    }
                });
            let _ = win.add_event_listener_with_callback("message", cb.as_ref().unchecked_ref());
            let cb_holder = StoredValue::new_local(cb);
            on_cleanup(move || {
                cb_holder.with_value(|c| {
                    let _ = window()
                        .remove_event_listener_with_callback("message", c.as_ref().unchecked_ref());
                });
            });
        });
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = (&frame_height, &on_bridge_message);

    let bridge_errors = view_state.bridge_errors.clone();
    let bridge_logs = view_state.bridge_logs.clone();
    let prev_from_view = view_state.selected_previous_content.clone();

    view! {
        <div class="sheet" role="dialog" aria-label="Artifacts" data-testid="panel-artifacts">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"Artifacts ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Unavailable: {e}")}</p> })}
            <ul class="plugin-list">
                {view_state.items.into_iter().map(|item| {
                    let id_read = item.id.clone();
                    let id_del = item.id.clone();
                    let can_remove = view_state.can_remove;
                    view! {
                        <li class="artifact-row">
                            <button type="button" on:click=move |_| on_read.run(id_read.clone())>
                                {format!("{} ({} v{})", item.title, item.kind, item.version)}
                            </button>
                            {can_remove.then(|| view! {
                                <button type="button" class="button small" aria-label="Delete artifact" on:click=move |_| on_remove.run(id_del.clone())>"×"</button>
                            })}
                        </li>
                    }
                }).collect_view()}
            </ul>
            {view_state.selected_id.clone().map(|aid| {
                let kind = selected_kind.clone().unwrap_or_else(|| "md".to_owned());
                let is_frame = matches!(kind.as_str(), "html" | "svg" | "react");
                let frame_src = session_id.as_deref().map(|sid| {
                    format!("/artifact-frame?session={sid}&id={aid}&version={selected_version}")
                });
                let content = view_state
                    .selected_content
                    .clone()
                    .or_else(|| {
                        cached_text.with_value(|c| c.visible_for(&aid).map(str::to_owned))
                    })
                    .unwrap_or_default();
                let prev_content = prev_from_view
                    .clone()
                    .or_else(|| {
                        cached_text.with_value(|c| {
                            c.previous_for(&aid, selected_version).map(str::to_owned)
                        })
                    })
                    .unwrap_or_default();
                let diff_label = if selected_version > 1 {
                    format!("Diff v{} → v{}", selected_version - 1, selected_version)
                } else {
                    "Source (v1)".to_owned()
                };
                let errors_for_diag = bridge_errors.clone();
                let logs_for_diag = bridge_logs.clone();
                view! {
                    <div class="artifact-viewer" data-testid="artifact-viewer">
                        <div class="artifact-viewer-toolbar">
                            <button type="button" class="button small" data-testid="artifact-diff-toggle" on:click=move |_| show_diff.update(|d| *d = !*d)>
                                {move || if show_diff.get() { "Preview".to_owned() } else { diff_label.clone() }}
                            </button>
                        </div>
                        {move || {
                            if show_diff.get() {
                                let diff_html = render_diff_html(&prev_content, &content);
                                view! { <div class="artifact-diff" data-testid="artifact-diff" inner_html=diff_html></div> }.into_any()
                            } else if is_frame && let Some(src) = frame_src.clone() {
                                #[cfg(target_arch = "wasm32")]
                                {
                                    view! {
                                        <iframe
                                            node_ref=iframe_ref
                                            class="views-frame artifact-iframe"
                                            data-testid="artifact-iframe"
                                            sandbox="allow-scripts allow-modals allow-pointer-lock"
                                            referrerpolicy="no-referrer"
                                            style=move || frame_height.get().map(|h| format!("height: {h}px")).unwrap_or_default()
                                            src=src
                                        ></iframe>
                                    }.into_any()
                                }
                                #[cfg(not(target_arch = "wasm32"))]
                                {
                                    view! {
                                        <iframe
                                            class="views-frame artifact-iframe"
                                            data-testid="artifact-iframe"
                                            sandbox="allow-scripts allow-modals allow-pointer-lock"
                                            referrerpolicy="no-referrer"
                                            src=src
                                        ></iframe>
                                    }.into_any()
                                }
                            } else if kind == "md" {
                                let html = render_html(&content);
                                #[cfg(target_arch = "wasm32")]
                                {
                                    let aid_effect = aid.clone();
                                    let content_effect = content.clone();
                                    Effect::new(move |_| {
                                        let _ = (&aid_effect, &content_effect);
                                        if let Some(el) = md_scroller.get() {
                                            let elem: &web_sys::Element = &el;
                                            let (pane_top, _) = rect_top_bottom(elem);
                                            let cur_scroll = f64::from(elem.scroll_top());
                                            let blocks = snapshot_markdown_blocks(elem);
                                            let place = reading_place.get_value();
                                            if let Some(delta) = compute_scroll_delta(&place, cur_scroll, pane_top, &blocks) {
                                                elem.set_scroll_top((cur_scroll + delta) as i32);
                                            }
                                            reading_place.set_value(capture_reading_place(
                                                f64::from(elem.scroll_top()),
                                                pane_top,
                                                &blocks,
                                            ));
                                        }
                                    });
                                    view! {
                                        <div
                                            node_ref=md_scroller
                                            class="elanor-markdown artifact-md"
                                            on:scroll=move |_| {
                                                if let Some(el) = md_scroller.get() {
                                                    let elem: &web_sys::Element = &el;
                                                    let (pane_top, _) = rect_top_bottom(elem);
                                                    let blocks = snapshot_markdown_blocks(elem);
                                                    reading_place.set_value(capture_reading_place(
                                                        f64::from(elem.scroll_top()),
                                                        pane_top,
                                                        &blocks,
                                                    ));
                                                }
                                            }
                                            inner_html=html
                                        ></div>
                                    }.into_any()
                                }
                                #[cfg(not(target_arch = "wasm32"))]
                                {
                                    view! { <div class="elanor-markdown artifact-md" inner_html=html></div> }.into_any()
                                }
                            } else {
                                view! { <pre class="artifact-preview">{content.clone()}</pre> }.into_any()
                            }
                        }}
                        {(!errors_for_diag.is_empty() || !logs_for_diag.is_empty()).then(|| view! {
                            <div class="artifact-diagnostics" data-testid="artifact-diagnostics">
                                {(!errors_for_diag.is_empty()).then(|| view! {
                                    <div class="notice error small">
                                        {errors_for_diag.join(" · ")}
                                    </div>
                                })}
                                {(!logs_for_diag.is_empty()).then(|| view! {
                                    <pre class="logs-output small">
                                        {logs_for_diag.iter().map(|(lvl, msg)| format!("[{lvl}] {msg}")).collect::<Vec<_>>().join("\n")}
                                    </pre>
                                })}
                            </div>
                        })}
                    </div>
                }
            })}
        </div>
    }
}

#[cfg(target_arch = "wasm32")]
fn rect_top_bottom(elem: &web_sys::Element) -> (f64, f64) {
    let Ok(f) = js_sys::Reflect::get(elem, &"getBoundingClientRect".into()) else {
        return (0.0, 0.0);
    };
    let Ok(func) = wasm_bindgen::JsCast::dyn_into::<js_sys::Function>(f) else {
        return (0.0, 0.0);
    };
    let Ok(rect) = func.call0(elem) else {
        return (0.0, 0.0);
    };
    let top = js_sys::Reflect::get(&rect, &"top".into())
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let bottom = js_sys::Reflect::get(&rect, &"bottom".into())
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    (top, bottom)
}

#[cfg(target_arch = "wasm32")]
fn snapshot_markdown_blocks(elem: &web_sys::Element) -> Vec<BlockSnapshot> {
    let selector = "h1,h2,h3,h4,h5,h6,p,li,pre,blockquote,table,hr";
    let Ok(qsa_val) = js_sys::Reflect::get(elem, &"querySelectorAll".into()) else {
        return Vec::new();
    };
    let Ok(qsa_fn) = wasm_bindgen::JsCast::dyn_into::<js_sys::Function>(qsa_val) else {
        return Vec::new();
    };
    let Ok(list_val) = qsa_fn.call1(elem, &selector.into()) else {
        return Vec::new();
    };
    let array = js_sys::Array::from(&list_val);
    let mut out = Vec::with_capacity(array.length() as usize);
    for node in array.iter() {
        if let Some(el) = wasm_bindgen::JsCast::dyn_ref::<web_sys::Element>(&node) {
            let (top, bottom) = rect_top_bottom(el);
            let tag = el.tag_name();
            let _ = is_heading_tag(&tag);
            let text = el.text_content().unwrap_or_default();
            out.push(BlockSnapshot {
                tag,
                text,
                top,
                bottom,
            });
        }
    }
    out
}
