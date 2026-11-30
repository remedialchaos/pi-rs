//! Built-in plugin side panels for Wave 1.6c:
//! `login`, `devices`, `discord`, `envs`, `ports`, `logs`, `telemetry`,
//! `subagents`, `chat-mode`, `familiar`, `prompt`, `history`, `scope-prompt`.

use crate::browser_plugins::{
    ChatModeView, DevicesView, DiscordLinkPolicy, DiscordView, EnvSaveConfig, EnvsView,
    FamiliarView, LoginView, LogsView, PortsView, PromptResourcesView, SandboxMountView,
    SubagentsView, TracesView, compute_waterfall_bars, parse_trace_attribute_filters,
};
use leptos::prelude::*;

/// Formats a picked DOM element descriptor chain into an upstream `<scope>` block.
pub fn format_scope_block(
    tag: &str,
    id: Option<&str>,
    role: Option<&str>,
    testid: Option<&str>,
    excerpt: &str,
) -> String {
    let mut attrs = Vec::new();
    attrs.push(format!("tag=\"{}\"", tag.to_ascii_lowercase()));
    if let Some(id) = id.filter(|s| !s.trim().is_empty()) {
        attrs.push(format!("id=\"{}\"", id.trim()));
    }
    if let Some(role) = role.filter(|s| !s.trim().is_empty()) {
        attrs.push(format!("role=\"{}\"", role.trim()));
    }
    if let Some(tid) = testid.filter(|s| !s.trim().is_empty()) {
        attrs.push(format!("testid=\"{}\"", tid.trim()));
    }
    let clean_excerpt: String = excerpt
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(200)
        .collect();
    if clean_excerpt.is_empty() {
        format!("<scope {} />", attrs.join(" "))
    } else {
        format!("<scope {}>\n{}\n</scope>", attrs.join(" "), clean_excerpt)
    }
}

/// Parses multiline `host:guest[:ro]` mount lines for Gondolin sandbox configuration.
pub fn parse_sandbox_mounts(input: &str) -> Vec<SandboxMountView> {
    input
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            let mut parts = trimmed.split(':');
            let host = parts.next()?.trim();
            let guest = parts.next()?.trim();
            let readonly = parts
                .next()
                .is_some_and(|mode| mode.trim().eq_ignore_ascii_case("ro"));
            if host.is_empty() || guest.is_empty() {
                return None;
            }
            Some(SandboxMountView {
                host: host.to_owned(),
                guest: guest.to_owned(),
                readonly,
            })
        })
        .collect()
}

#[component]
pub fn LoginPanel(
    view_state: LoginView,
    err: Option<String>,
    on_close: Callback<()>,
    on_start: Callback<(String, String)>,
    on_answer: Callback<(String, String, String)>,
    on_cancel: Callback<String>,
    on_dismiss: Callback<String>,
    on_logout: Callback<String>,
    on_refresh: Callback<String>,
) -> impl IntoView {
    let prompt_val = RwSignal::new(String::new());
    view! {
        <div class="sheet" role="dialog" aria-label="Provider Login" data-testid="panel-login">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"Provider Login ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Unavailable: {e}")}</p> })}
            {view_state.active.map(|attempt| {
                let id_ans = attempt.attempt_id.clone();
                let id_can = attempt.attempt_id.clone();
                let id_dis = attempt.attempt_id.clone();
                let prompt_id = attempt.prompt_id.clone();
                let prompt_lbl = attempt.prompt_label.clone().unwrap_or_else(|| "Enter response".into());
                view! {
                    <div class="login-attempt">
                        <p class="small">{format!("{} [{}]: {}", attempt.provider_id, attempt.status, attempt.message)}</p>
                        {prompt_id.map(|pid| view! {
                            <div class="panel-form">
                                <input
                                    type="text"
                                    placeholder=prompt_lbl
                                    prop:value=move || prompt_val.get()
                                    on:input=move |ev| prompt_val.set(event_target_value(&ev))
                                />
                                <button
                                    type="button"
                                    class="button small"
                                    on:click=move |_| {
                                        on_answer.run((id_ans.clone(), pid.clone(), prompt_val.get_untracked()));
                                        prompt_val.set(String::new());
                                    }
                                >"Submit"</button>
                            </div>
                        })}
                        <div class="row-actions">
                            <button type="button" class="button small" on:click=move |_| on_cancel.run(id_can.clone())>"Cancel"</button>
                            <button type="button" class="button small" on:click=move |_| on_dismiss.run(id_dis.clone())>"Dismiss"</button>
                        </div>
                    </div>
                }
            })}
            <ul class="plugin-list">
                {view_state.providers.into_iter().map(|p| {
                    let pid_out = p.id.clone();
                    let pid_ref = p.id.clone();
                    let signed = p.signed_in.clone();
                    view! {
                        <li class="provider-row">
                            <div>
                                <strong>{p.name}</strong>
                                {signed.as_ref().map(|s| view! { <span class="muted small">{format!(" ({s})")}</span> })}
                            </div>
                            <div class="row-actions">
                                {p.methods.into_iter().map(|m| {
                                    let pid = p.id.clone();
                                    let auth = m.auth_type.clone();
                                    view! {
                                        <button type="button" class="button small" on:click=move |_| on_start.run((pid.clone(), auth.clone()))>
                                            {m.label}
                                        </button>
                                    }
                                }).collect_view()}
                                {signed.is_some().then(|| view! {
                                    <button type="button" class="button small" on:click=move |_| on_refresh.run(pid_ref.clone())>"Refresh"</button>
                                })}
                                {signed.is_some().then(|| view! {
                                    <button type="button" class="button small" on:click=move |_| on_logout.run(pid_out.clone())>"Logout"</button>
                                })}
                            </div>
                        </li>
                    }
                }).collect_view()}
            </ul>
        </div>
    }
}

#[component]
pub fn DevicesPanel(
    view_state: DevicesView,
    err: Option<String>,
    on_close: Callback<()>,
    on_mint_token: Callback<()>,
) -> impl IntoView {
    view! {
        <div class="sheet" role="dialog" aria-label="Devices" data-testid="panel-devices">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"Devices ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Unavailable: {e}")}</p> })}
            <p class="muted small">
                {if view_state.can_mint { "Mint a one-time pairing token for another browser or CLI." } else { "Device pairing is owner-only." }}
            </p>
            <button
                type="button"
                class="button small"
                disabled=!view_state.can_mint
                data-testid="devices-mint-btn"
                on:click=move |_| on_mint_token.run(())
            >"Mint Pairing Token"</button>
            {view_state.minted_token.map(|tok| view! {
                <pre class="device-token" data-testid="devices-token-output">{tok}</pre>
            })}
            {view_state.minted_url.map(|url| view! {
                <p class="small">{url}</p>
            })}
        </div>
    }
}

#[component]
pub fn DiscordPanel(
    view_state: DiscordView,
    active_session: Option<String>,
    err: Option<String>,
    on_close: Callback<()>,
    on_add_bot: Callback<String>,
    on_remove_bot: Callback<String>,
    on_link: Callback<(String, String, String, String, DiscordLinkPolicy)>,
    on_unlink: Callback<String>,
    #[prop(optional)] on_load_server: Option<Callback<(String, String)>>,
    #[prop(optional)] on_update_link: Option<Callback<(String, DiscordLinkPolicy)>>,
) -> impl IntoView {
    let token = RwSignal::new(String::new());
    let default_bot = view_state
        .bots
        .first()
        .map(|b| b.id.clone())
        .unwrap_or_default();
    let bot_id = RwSignal::new(default_bot);
    let guild_id = RwSignal::new(String::new());
    let channel_id = RwSignal::new(String::new());
    let lock_policy = RwSignal::new(false);
    let sandbox_policy = RwSignal::new(false);
    let wake_mode = RwSignal::new("mentions".to_owned());

    let bots_for_picker = view_state.bots.clone();
    let server_channels = view_state.server_channels.clone();

    view! {
        <div class="sheet discord-sheet" role="dialog" aria-label="Discord" data-testid="panel-discord">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"Discord ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Unavailable: {e}")}</p> })}
            <form
                class="panel-form"
                on:submit=move |ev| {
                    ev.prevent_default();
                    let t = token.get_untracked().trim().to_owned();
                    if !t.is_empty() {
                        on_add_bot.run(t);
                        token.set(String::new());
                    }
                }
            >
                <input
                    type="password"
                    placeholder="Discord bot token"
                    prop:value=move || token.get()
                    on:input=move |ev| token.set(event_target_value(&ev))
                />
                <button type="submit" class="button small">"Add Bot"</button>
            </form>
            <ul class="plugin-list" data-testid="discord-bots">
                {view_state.bots.into_iter().map(|b| {
                    let bid = b.id.clone();
                    let guild_count = b.guilds.len();
                    let avatar_src = b.avatar_url.as_ref().map(|url| {
                        format!("/discord/avatar?bot={}&v={}", b.id, url)
                    });
                    view! {
                        <li class="discord-bot-card">
                            <div class="discord-identity row-actions">
                                {avatar_src.map(|src| view! {
                                    <img class="discord-avatar" src=src alt=b.label.clone() />
                                })}
                                <span>
                                    <strong>{b.label}</strong>
                                    <small class="muted">{format!(" [{} · {} server{}]", b.status, guild_count, if guild_count == 1 { "" } else { "s" })}</small>
                                </span>
                                <button type="button" class="button small" on:click=move |_| on_remove_bot.run(bid.clone())>"Remove"</button>
                            </div>
                            {b.permissions.map(|perms| view! {
                                <p class="small muted">{format!("Permissions: {perms}")}</p>
                            })}
                            {b.invite_url.map(|inv| view! {
                                <div class="discord-invite row-actions">
                                    <input class="input mono small" readonly=true value=inv.clone() aria-label="Bot invite link" />
                                    <a class="button small" href=inv target="_blank" rel="noreferrer">"Invite"</a>
                                </div>
                            })}
                        </li>
                    }
                }).collect_view()}
            </ul>
            {active_session.map(|sid| {
                let bots_p = bots_for_picker.clone();
                let bots_g = bots_for_picker.clone();
                let bots_c = bots_for_picker.clone();
                let srv_chans = server_channels.clone();
                view! {
                    <form
                        class="panel-form discord-link-form"
                        data-testid="discord-link-form"
                        on:submit=move |ev| {
                            ev.prevent_default();
                            let policy = DiscordLinkPolicy {
                                lock: lock_policy.get_untracked(),
                                sandbox: sandbox_policy.get_untracked(),
                                wake: wake_mode.get_untracked(),
                            };
                            on_link.run((
                                sid.clone(),
                                bot_id.get_untracked(),
                                guild_id.get_untracked(),
                                channel_id.get_untracked(),
                                policy,
                            ));
                        }
                    >
                        {if !bots_p.is_empty() {
                            view! {
                                <select
                                    data-testid="discord-bot-select"
                                    prop:value=move || bot_id.get()
                                    on:change=move |ev| {
                                        bot_id.set(event_target_value(&ev));
                                        guild_id.set(String::new());
                                        channel_id.set(String::new());
                                    }
                                >
                                    <option value="">"-- select bot --"</option>
                                    {bots_p.into_iter().map(|b| {
                                        let id = b.id.clone();
                                        view! { <option value=id>{b.label}</option> }
                                    }).collect_view()}
                                </select>
                            }.into_any()
                        } else {
                            view! {
                                <input type="text" placeholder="Bot ID" prop:value=move || bot_id.get() on:input=move |ev| bot_id.set(event_target_value(&ev)) />
                            }.into_any()
                        }}
                        {move || {
                            let selected_bot = bot_id.get();
                            let guilds: Vec<_> = bots_g
                                .iter()
                                .find(|b| b.id == selected_bot)
                                .map(|b| b.guilds.clone())
                                .unwrap_or_default();
                            if !guilds.is_empty() {
                                view! {
                                    <select
                                        data-testid="discord-guild-select"
                                        prop:value=move || guild_id.get()
                                        on:change=move |ev| {
                                            let g = event_target_value(&ev);
                                            guild_id.set(g.clone());
                                            channel_id.set(String::new());
                                            if !g.is_empty() && let Some(cb) = on_load_server {
                                                cb.run((bot_id.get_untracked(), g));
                                            }
                                        }
                                    >
                                        <option value="">"-- select guild --"</option>
                                        {guilds.into_iter().map(|g| {
                                            let gid = g.id.clone();
                                            view! { <option value=gid>{g.name}</option> }
                                        }).collect_view()}
                                    </select>
                                }.into_any()
                            } else {
                                view! {
                                    <input type="text" placeholder="Guild ID" prop:value=move || guild_id.get() on:input=move |ev| guild_id.set(event_target_value(&ev)) />
                                }.into_any()
                            }
                        }}
                        {move || {
                            let selected_bot = bot_id.get();
                            let selected_guild = guild_id.get();
                            let mut chans: Vec<_> = bots_c
                                .iter()
                                .find(|b| b.id == selected_bot)
                                .and_then(|b| b.guilds.iter().find(|g| g.id == selected_guild))
                                .map(|g| g.channels.clone())
                                .unwrap_or_default();
                            if chans.is_empty() {
                                chans = srv_chans.clone();
                            }
                            if !chans.is_empty() {
                                view! {
                                    <select
                                        data-testid="discord-channel-select"
                                        prop:value=move || channel_id.get()
                                        on:change=move |ev| channel_id.set(event_target_value(&ev))
                                    >
                                        <option value="">"-- select channel --"</option>
                                        {chans.into_iter().map(|c| {
                                            let cid = c.id.clone();
                                            view! { <option value=cid>{format!("#{}", c.name)}</option> }
                                        }).collect_view()}
                                    </select>
                                }.into_any()
                            } else {
                                view! {
                                    <input type="text" placeholder="Channel ID" prop:value=move || channel_id.get() on:input=move |ev| channel_id.set(event_target_value(&ev)) />
                                }.into_any()
                            }
                        }}
                        <div class="discord-policy-controls" data-testid="discord-policy-controls">
                            <label class="check small">
                                <input
                                    type="checkbox"
                                    data-testid="discord-lock-toggle"
                                    prop:checked=move || lock_policy.get()
                                    on:change=move |ev| lock_policy.set(event_target_checked(&ev))
                                />
                                "Lock session"
                            </label>
                            <label class="check small">
                                <input
                                    type="checkbox"
                                    data-testid="discord-sandbox-toggle"
                                    prop:checked=move || sandbox_policy.get()
                                    on:change=move |ev| sandbox_policy.set(event_target_checked(&ev))
                                />
                                "Require sandbox"
                            </label>
                            <label class="field small">
                                <span>"Wake mode"</span>
                                <select
                                    data-testid="discord-wake-select"
                                    prop:value=move || wake_mode.get()
                                    on:change=move |ev| wake_mode.set(event_target_value(&ev))
                                >
                                    <option value="mentions">"Mentions"</option>
                                    <option value="anyone">"Anyone in channel"</option>
                                    <option value="roles">"Allowed roles / users"</option>
                                </select>
                            </label>
                        </div>
                        <button type="submit" class="button small primary">"Link Session"</button>
                    </form>
                }
            })}
            <ul class="plugin-list">
                {view_state.bindings.into_iter().map(|b| {
                    let sid_unlink = b.session.clone();
                    let sid_upd = b.session.clone();
                    let g_disp = b.guild_name.unwrap_or(b.guild);
                    let c_disp = b.channel_name.unwrap_or(b.channel);
                    let cur_lock = b.lock;
                    let cur_sandbox = b.sandbox;
                    let cur_wake = b.wake.clone();
                    view! {
                        <li class="row-actions">
                            <span class="small">
                                {format!("{} -> {}:#{} [wake={}, lock={}, sandbox={}]", b.session, g_disp, c_disp, b.wake, cur_lock, cur_sandbox)}
                            </span>
                            {on_update_link.map(|cb| {
                                let next_wake = if cur_wake == "anyone" { "mentions" } else { "anyone" }.to_owned();
                                view! {
                                    <button
                                        type="button"
                                        class="button small"
                                        on:click=move |_| cb.run((
                                            sid_upd.clone(),
                                            DiscordLinkPolicy {
                                                lock: !cur_lock,
                                                sandbox: cur_sandbox,
                                                wake: next_wake.clone(),
                                            },
                                        ))
                                    >"Toggle Lock"</button>
                                }
                            })}
                            <button type="button" class="button small" on:click=move |_| on_unlink.run(sid_unlink.clone())>"Unlink"</button>
                        </li>
                    }
                }).collect_view()}
            </ul>
        </div>
    }
}

/// Input tuple for saving a sandbox secret: `(sandbox, name, value, hosts)`.
pub type SandboxSecretInput = (String, String, String, Vec<String>);

#[component]
pub fn EnvsPanel(
    view_state: EnvsView,
    err: Option<String>,
    on_close: Callback<()>,
    on_save: Callback<EnvSaveConfig>,
    on_test: Callback<String>,
    on_delete: Callback<String>,
    on_generate_key: Callback<String>,
    on_sandbox_start: Callback<String>,
    on_sandbox_stop: Callback<String>,
    #[prop(optional)] on_sandbox_reset_disk: Option<Callback<String>>,
    #[prop(optional)] on_list_directory: Option<Callback<(String, String)>>,
    #[prop(optional)] on_list_secrets: Option<Callback<String>>,
    #[prop(optional)] on_set_secret: Option<Callback<SandboxSecretInput>>,
    #[prop(optional)] on_delete_secret: Option<Callback<(String, String)>>,
) -> impl IntoView {
    let env_kind = RwSignal::new("ssh".to_owned());
    let env_name = RwSignal::new(String::new());
    let env_host = RwSignal::new(String::new());
    let env_port = RwSignal::new("22".to_owned());
    let env_user = RwSignal::new(String::new());
    let env_key = RwSignal::new(String::new());
    let env_proxy = RwSignal::new(String::new());
    let sb_image = RwSignal::new(String::new());
    let sb_mounts = RwSignal::new(String::new());
    let sb_allow_hosts = RwSignal::new(String::new());
    let sb_cpus = RwSignal::new("2".to_owned());
    let sb_memory_mb = RwSignal::new("2048".to_owned());
    let sb_disk_gb = RwSignal::new("32".to_owned());

    let sec_name = RwSignal::new(String::new());
    let sec_val = RwSignal::new(String::new());
    let sec_hosts = RwSignal::new(String::new());

    let dir_env = view_state.dir_env.clone();
    let dir_path = view_state.dir_path.clone();
    let dir_entries = view_state.dir_entries.clone();
    let secrets_sandbox = view_state.secrets_sandbox.clone();
    let secrets = view_state.secrets.clone();

    view! {
        <div class="sheet env-sheet" role="dialog" aria-label="Environments" data-testid="panel-envs">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"Environments ×"</button>
            {err.or(view_state.failure).map(|e| view! { <p class="muted small">{format!("Status: {e}")}</p> })}
            {view_state.last_result.map(|res| view! { <p class="small">{res}</p> })}
            <form
                class="panel-form env-form"
                data-testid="envs-form"
                on:submit=move |ev| {
                    ev.prevent_default();
                    let name = env_name.get_untracked().trim().to_owned();
                    let host = env_host.get_untracked().trim().to_owned();
                    if name.is_empty() || host.is_empty() {
                        return;
                    }
                    let kind = env_kind.get_untracked();
                    let cfg = EnvSaveConfig {
                        name,
                        kind: kind.clone(),
                        host,
                        port: env_port.get_untracked().trim().parse::<u16>().ok(),
                        user: Some(env_user.get_untracked()).filter(|s| !s.trim().is_empty()),
                        identity_file: Some(env_key.get_untracked()).filter(|s| !s.trim().is_empty()),
                        proxy: Some(env_proxy.get_untracked()).filter(|s| !s.trim().is_empty()),
                        image: Some(sb_image.get_untracked()).filter(|s| !s.trim().is_empty()),
                        mounts: parse_sandbox_mounts(&sb_mounts.get_untracked()),
                        allow_hosts: sb_allow_hosts
                            .get_untracked()
                            .split(|c: char| c.is_whitespace() || c == ',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .collect(),
                        cpus: sb_cpus.get_untracked().trim().parse::<u32>().ok(),
                        memory_mb: sb_memory_mb.get_untracked().trim().parse::<u32>().ok(),
                        disk_gb: sb_disk_gb.get_untracked().trim().parse::<u32>().ok(),
                    };
                    on_save.run(cfg);
                    env_name.set(String::new());
                    env_host.set(String::new());
                }
            >
                <select
                    data-testid="env-kind-select"
                    prop:value=move || env_kind.get()
                    on:change=move |ev| env_kind.set(event_target_value(&ev))
                >
                    <option value="ssh">"SSH Host"</option>
                    <option value="gondolin">"Gondolin Sandbox"</option>
                </select>
                <input type="text" placeholder="Env name" data-testid="env-name-input" prop:value=move || env_name.get() on:input=move |ev| env_name.set(event_target_value(&ev)) />
                <input
                    type="text"
                    placeholder=move || if env_kind.get() == "gondolin" { "Host SSH env name" } else { "SSH hostname" }
                    data-testid="env-host-input"
                    prop:value=move || env_host.get()
                    on:input=move |ev| env_host.set(event_target_value(&ev))
                />
                {move || {
                    if env_kind.get() == "gondolin" {
                        view! {
                            <div class="env-sandbox-fields" data-testid="env-gondolin-fields">
                                <input type="text" placeholder="Sandbox image (optional)" prop:value=move || sb_image.get() on:input=move |ev| sb_image.set(event_target_value(&ev)) />
                                <textarea rows="2" placeholder="Mounts (host:guest[:ro] per line)" prop:value=move || sb_mounts.get() on:input=move |ev| sb_mounts.set(event_target_value(&ev))></textarea>
                                <textarea rows="2" placeholder="Allowed hosts (one per line)" prop:value=move || sb_allow_hosts.get() on:input=move |ev| sb_allow_hosts.set(event_target_value(&ev))></textarea>
                                <div class="row-actions">
                                    <input type="number" min="1" max="64" placeholder="CPUs" prop:value=move || sb_cpus.get() on:input=move |ev| sb_cpus.set(event_target_value(&ev)) />
                                    <input type="number" min="256" placeholder="Memory MB" prop:value=move || sb_memory_mb.get() on:input=move |ev| sb_memory_mb.set(event_target_value(&ev)) />
                                    <input type="number" min="1" placeholder="Disk GB" prop:value=move || sb_disk_gb.get() on:input=move |ev| sb_disk_gb.set(event_target_value(&ev)) />
                                </div>
                            </div>
                        }.into_any()
                    } else {
                        view! {
                            <div class="env-ssh-fields" data-testid="env-ssh-fields">
                                <input type="number" min="1" max="65535" placeholder="Port (22)" prop:value=move || env_port.get() on:input=move |ev| env_port.set(event_target_value(&ev)) />
                                <input type="text" placeholder="SSH user" prop:value=move || env_user.get() on:input=move |ev| env_user.set(event_target_value(&ev)) />
                                <input type="text" placeholder="Identity key path" prop:value=move || env_key.get() on:input=move |ev| env_key.set(event_target_value(&ev)) />
                                <input type="text" placeholder="Proxy / Jump host (optional)" prop:value=move || env_proxy.get() on:input=move |ev| env_proxy.set(event_target_value(&ev)) />
                            </div>
                        }.into_any()
                    }
                }}
                <button type="submit" class="button small primary">"Save Env"</button>
            </form>
            <ul class="plugin-list">
                {view_state.envs.into_iter().map(|e| {
                    let is_sb = e.kind == "gondolin";
                    let n_test = e.name.clone();
                    let n_key = e.name.clone();
                    let n_del = e.name.clone();
                    let n_start = e.name.clone();
                    let n_stop = e.name.clone();
                    let n_reset = e.name.clone();
                    let n_dir = e.name.clone();
                    let n_sec = e.name.clone();
                    let detail = if is_sb {
                        format!(
                            "{} (gondolin on {} · {}cpu/{}MB/{}GB) {}",
                            e.name,
                            e.host.as_deref().unwrap_or(""),
                            e.cpus.unwrap_or(2),
                            e.memory_mb.unwrap_or(2048),
                            e.disk_gb.unwrap_or(32),
                            e.status.as_deref().unwrap_or("")
                        )
                    } else {
                        format!(
                            "{} (ssh {}@{}:{}) {}",
                            e.name,
                            e.user.as_deref().unwrap_or("user"),
                            e.host.as_deref().unwrap_or(""),
                            e.port.unwrap_or(22),
                            e.status.as_deref().unwrap_or("")
                        )
                    };
                    view! {
                        <li class="env-row">
                            <span class="small">{detail}</span>
                            <div class="row-actions">
                                <button type="button" class="button small" on:click=move |_| on_test.run(n_test.clone())>"Test"</button>
                                <button type="button" class="button small" on:click=move |_| on_generate_key.run(n_key.clone())>"Key"</button>
                                {on_list_directory.map(|cb| view! {
                                    <button type="button" class="button small" on:click=move |_| cb.run((n_dir.clone(), "~".to_owned()))>"Browse Dir"</button>
                                })}
                                {is_sb.then(|| view! {
                                    <>
                                        <button type="button" class="button small" on:click=move |_| on_sandbox_start.run(n_start.clone())>"Start"</button>
                                        <button type="button" class="button small" on:click=move |_| on_sandbox_stop.run(n_stop.clone())>"Stop"</button>
                                        {on_sandbox_reset_disk.map(|cb| view! {
                                            <button type="button" class="button small" on:click=move |_| cb.run(n_reset.clone())>"Reset Disk"</button>
                                        })}
                                        {on_list_secrets.map(|cb| view! {
                                            <button type="button" class="button small" on:click=move |_| cb.run(n_sec.clone())>"Secrets"</button>
                                        })}
                                    </>
                                })}
                                <button type="button" class="button small" on:click=move |_| on_delete.run(n_del.clone())>"Delete"</button>
                            </div>
                        </li>
                    }
                }).collect_view()}
            </ul>
            {dir_env.map(|env| {
                let env_up = env.clone();
                let parent_path = dir_path
                    .rsplit_once('/')
                    .map(|(p, _)| if p.is_empty() { "/".to_owned() } else { p.to_owned() })
                    .unwrap_or_else(|| "~".to_owned());
                view! {
                    <div class="env-dir-picker" data-testid="env-dir-picker">
                        <p class="small muted">{format!("Remote directory ({env}): {dir_path}")}</p>
                        {on_list_directory.map(|cb| view! {
                            <button type="button" class="button small" on:click=move |_| cb.run((env_up.clone(), parent_path.clone()))>".. Up"</button>
                        })}
                        <ul class="plugin-list">
                            {dir_entries.into_iter().map(|(entry, is_dir)| {
                                let env_c = env.clone();
                                let next_path = if dir_path.is_empty() || dir_path == "~" {
                                    entry.clone()
                                } else {
                                    format!("{}/{}", dir_path.trim_end_matches('/'), entry)
                                };
                                view! {
                                    <li>
                                        <button
                                            type="button"
                                            disabled=!is_dir
                                            on:click=move |_| {
                                                if let Some(cb) = on_list_directory {
                                                    cb.run((env_c.clone(), next_path.clone()));
                                                }
                                            }
                                        >{if is_dir { format!("{entry}/") } else { entry }}</button>
                                    </li>
                                }
                            }).collect_view()}
                        </ul>
                    </div>
                }
            })}
            {secrets_sandbox.map(|sb| {
                let sb_save = sb.clone();
                view! {
                    <div class="sandbox-secrets" data-testid="env-sandbox-secrets">
                        <p class="small muted">{format!("Sandbox secrets for {sb} (p2.sandbox-secrets)")}</p>
                        <ul class="plugin-list">
                            {secrets.into_iter().map(|s| {
                                let sb_del = sb.clone();
                                let sname = s.name.clone();
                                view! {
                                    <li class="row-actions">
                                        <span class="mono small">{format!("{} → {}", s.name, s.hosts.join(", "))}</span>
                                        {on_delete_secret.map(|cb| view! {
                                            <button type="button" class="button small" on:click=move |_| cb.run((sb_del.clone(), sname.clone()))>"Delete"</button>
                                        })}
                                    </li>
                                }
                            }).collect_view()}
                        </ul>
                        {on_set_secret.map(|cb| view! {
                            <form
                                class="panel-form"
                                on:submit=move |ev| {
                                    ev.prevent_default();
                                    let name = sec_name.get_untracked().trim().to_ascii_uppercase();
                                    let val = sec_val.get_untracked();
                                    let hosts: Vec<String> = sec_hosts
                                        .get_untracked()
                                        .split(|c: char| c.is_whitespace() || c == ',')
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .map(str::to_owned)
                                        .collect();
                                    if !name.is_empty() && !hosts.is_empty() {
                                        cb.run((sb_save.clone(), name, val, hosts));
                                        sec_name.set(String::new());
                                        sec_val.set(String::new());
                                        sec_hosts.set(String::new());
                                    }
                                }
                            >
                                <input type="text" placeholder="SECRET_NAME" prop:value=move || sec_name.get() on:input=move |ev| sec_name.set(event_target_value(&ev)) />
                                <input type="password" placeholder="Secret value" prop:value=move || sec_val.get() on:input=move |ev| sec_val.set(event_target_value(&ev)) />
                                <input type="text" placeholder="Allowed hosts (comma-separated)" prop:value=move || sec_hosts.get() on:input=move |ev| sec_hosts.set(event_target_value(&ev)) />
                                <button type="submit" class="button small">"Save Secret"</button>
                            </form>
                        })}
                    </div>
                }
            })}
        </div>
    }
}

#[component]
pub fn PortsPanel(
    view_state: PortsView,
    err: Option<String>,
    on_close: Callback<()>,
    on_add: Callback<(u16, String, bool)>,
    on_set_public: Callback<(String, bool)>,
    on_remove: Callback<String>,
) -> impl IntoView {
    let port_input = RwSignal::new(String::new());
    let name_input = RwSignal::new(String::new());

    view! {
        <div class="sheet" role="dialog" aria-label="Ports" data-testid="panel-ports">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"Ports ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Unavailable: {e}")}</p> })}
            <form
                class="panel-form"
                on:submit=move |ev| {
                    ev.prevent_default();
                    if let Ok(port) = port_input.get_untracked().trim().parse::<u16>() {
                        on_add.run((port, name_input.get_untracked().trim().to_owned(), false));
                        port_input.set(String::new());
                        name_input.set(String::new());
                    }
                }
            >
                <input type="number" placeholder="Port (e.g. 3000)" prop:value=move || port_input.get() on:input=move |ev| port_input.set(event_target_value(&ev)) />
                <input type="text" placeholder="Label" prop:value=move || name_input.get() on:input=move |ev| name_input.set(event_target_value(&ev)) />
                <button type="submit" class="button small">"Forward Port"</button>
            </form>
            <ul class="plugin-list">
                {view_state.forwards.into_iter().map(|f| {
                    let id_pub = f.id.clone();
                    let id_rm = f.id.clone();
                    let next_pub = !f.public;
                    view! {
                        <li class="port-row">
                            <span>{format!(":{} {}", f.port, f.name)}</span>
                            <div class="row-actions">
                                <button type="button" class="button small" on:click=move |_| on_set_public.run((id_pub.clone(), next_pub))>
                                    {if f.public { "Make Private" } else { "Make Public" }}
                                </button>
                                <button type="button" class="button small" on:click=move |_| on_remove.run(id_rm.clone())>"Remove"</button>
                            </div>
                        </li>
                    }
                }).collect_view()}
            </ul>
        </div>
    }
}

#[component]
pub fn LogsPanel(
    view_state: LogsView,
    err: Option<String>,
    on_close: Callback<()>,
    on_select_source: Callback<String>,
) -> impl IntoView {
    let filter = RwSignal::new(String::new());
    view! {
        <div class="sheet" role="dialog" aria-label="Logs" data-testid="panel-logs">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"Logs ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Unavailable: {e}")}</p> })}
            <div class="panel-form">
                <select
                    prop:value=view_state.source.clone()
                    on:change=move |ev| on_select_source.run(event_target_value(&ev))
                >
                    {view_state.sources.into_iter().map(|s| {
                        let val = s.clone();
                        view! {
                            <option value=val>{s}</option>
                        }
                    }).collect_view()}
                </select>
                <input
                    type="search"
                    placeholder="Filter logs..."
                    prop:value=move || filter.get()
                    on:input=move |ev| filter.set(event_target_value(&ev))
                />
            </div>
            <pre class="logs-output">
                {move || {
                    let q = filter.get().to_ascii_lowercase();
                    view_state
                        .lines
                        .iter()
                        .filter(|l| q.is_empty() || l.message.to_ascii_lowercase().contains(&q))
                        .map(|l| format!("[{}] {}", l.level, l.message))
                        .collect::<Vec<_>>()
                        .join("\n")
                }}
            </pre>
        </div>
    }
}

#[component]
pub fn TelemetryPanel(
    view_state: TracesView,
    err: Option<String>,
    on_close: Callback<()>,
    on_find_traces: Callback<(String, String, bool)>,
    on_get_trace: Callback<String>,
    #[prop(optional)] on_find_metrics: Option<Callback<String>>,
) -> impl IntoView {
    let tab = RwSignal::new("traces");
    let query = RwSignal::new(String::new());
    let attr_filter = RwSignal::new(String::new());
    let errors_only = RwSignal::new(false);
    let filter_err = RwSignal::new(Option::<String>::None);
    let expanded_span = RwSignal::new(Option::<String>::None);
    let metric_query = RwSignal::new(String::new());

    let detail = view_state.selected_detail.clone();
    let fallback_raw = view_state.selected_trace.clone();
    let metrics = view_state.metrics.clone();

    view! {
        <div class="sheet traces-shell" role="dialog" aria-label="Telemetry" data-testid="panel-telemetry">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"Telemetry ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Unavailable: {e}")}</p> })}
            <div class="row-actions" role="tablist">
                <button
                    type="button"
                    role="tab"
                    class="button small"
                    aria-selected=move || (tab.get() == "traces").to_string()
                    on:click=move |_| tab.set("traces")
                >"Traces"</button>
                <button
                    type="button"
                    role="tab"
                    class="button small"
                    data-testid="telemetry-metrics-tab"
                    aria-selected=move || (tab.get() == "metrics").to_string()
                    on:click=move |_| {
                        tab.set("metrics");
                        if let Some(cb) = on_find_metrics {
                            cb.run(metric_query.get_untracked());
                        }
                    }
                >"Metrics"</button>
            </div>
            {move || {
                if tab.get() == "metrics" {
                    let metrics_list = metrics.clone();
                    view! {
                        <div class="telemetry-metrics" data-testid="telemetry-metrics">
                            <form
                                class="panel-form"
                                on:submit=move |ev| {
                                    ev.prevent_default();
                                    if let Some(cb) = on_find_metrics {
                                        cb.run(metric_query.get_untracked());
                                    }
                                }
                            >
                                <input
                                    type="search"
                                    placeholder="Metric name filter"
                                    prop:value=move || metric_query.get()
                                    on:input=move |ev| metric_query.set(event_target_value(&ev))
                                />
                                <button type="submit" class="button small">"Load Metrics"</button>
                            </form>
                            {if metrics_list.is_empty() {
                                view! { <p class="small muted">"No metrics recorded."</p> }.into_any()
                            } else {
                                view! {
                                    <ul class="plugin-list">
                                        {metrics_list.into_iter().map(|m| {
                                            let labels = m
                                                .labels
                                                .into_iter()
                                                .map(|(k, v)| format!("{k}={v}"))
                                                .collect::<Vec<_>>()
                                                .join(", ");
                                            view! {
                                                <li class="metric-row">
                                                    <strong>{m.name}</strong>
                                                    <span class="mono small">{format!(" {:.2}{}", m.value, m.unit)}</span>
                                                    {(!labels.is_empty()).then(|| view! {
                                                        <span class="muted small">{format!(" ({labels})")}</span>
                                                    })}
                                                </li>
                                            }
                                        }).collect_view()}
                                    </ul>
                                }.into_any()
                            }}
                        </div>
                    }.into_any()
                } else {
                    let traces_list = view_state.traces.clone();
                    let detail_c = detail.clone();
                    let raw_c = fallback_raw.clone();
                    view! {
                        <div class="traces">
                            <form
                                class="panel-form traces-form"
                                on:submit=move |ev| {
                                    ev.prevent_default();
                                    let attrs = attr_filter.get_untracked();
                                    if let Err(msg) = parse_trace_attribute_filters(&attrs) {
                                        filter_err.set(Some(msg));
                                        return;
                                    }
                                    filter_err.set(None);
                                    on_find_traces.run((
                                        query.get_untracked(),
                                        attrs,
                                        errors_only.get_untracked(),
                                    ));
                                }
                            >
                                <input
                                    type="search"
                                    placeholder="Span name filter (chord.hold, pi.durable…)"
                                    data-testid="telemetry-name-input"
                                    prop:value=move || query.get()
                                    on:input=move |ev| query.set(event_target_value(&ev))
                                />
                                <input
                                    type="text"
                                    placeholder="Attributes: key=value, …"
                                    data-testid="telemetry-attr-input"
                                    prop:value=move || attr_filter.get()
                                    on:input=move |ev| attr_filter.set(event_target_value(&ev))
                                />
                                <div class="traces-form-row">
                                    <label class="traces-errors small">
                                        <input
                                            type="checkbox"
                                            prop:checked=move || errors_only.get()
                                            on:change=move |ev| errors_only.set(event_target_checked(&ev))
                                        />
                                        "Errors only"
                                    </label>
                                    <button type="submit" class="button small">"Find Traces"</button>
                                </div>
                            </form>
                            {move || filter_err.get().map(|m| view! { <p class="notice error small">{m}</p> })}
                            <ul class="plugin-list traces-list">
                                {traces_list.into_iter().map(|t| {
                                    let tid = t.trace_id.clone();
                                    let failed = t.errors > 0 || t.status == "error";
                                    view! {
                                        <li>
                                            <button type="button" class="traces-row" on:click=move |_| on_get_trace.run(tid.clone())>
                                                <span class="traces-row-name">
                                                    {failed.then(|| view! { <span class="traces-failed">"Failed "</span> })}
                                                    {t.name}
                                                </span>
                                                <span class="traces-row-meta small muted">
                                                    {format!("{}ms · {} spans · {}", t.duration_ms, t.spans, t.status)}
                                                </span>
                                            </button>
                                        </li>
                                    }
                                }).collect_view()}
                            </ul>
                            {if let Some(trace) = detail_c {
                                let bars = compute_waterfall_bars(&trace);
                                view! {
                                    <div class="traces-detail" data-testid="telemetry-waterfall">
                                        <p class="traces-summary small muted">
                                            {format!("Trace {} · {} spans{}", trace.trace_id, trace.spans.len(), if trace.truncated { " (truncated)" } else { "" })}
                                        </p>
                                        <ul class="traces-tree">
                                            {bars.into_iter().map(|bar| {
                                                let sid = bar.span.id.clone();
                                                let sid_toggle = sid.clone();
                                                let sid_open = sid.clone();
                                                let failed = bar.span.status == "error";
                                                let indent_style = format!("padding-left: {}px", bar.span.depth.min(8) * 12);
                                                let bar_style = format!(
                                                    "margin-left: {:.2}%; width: {:.2}%",
                                                    bar.offset_pct, bar.width_pct
                                                );
                                                let attrs = bar.span.attributes.clone();
                                                view! {
                                                    <li class="traces-span-row" data-span-id=sid>
                                                        <button
                                                            type="button"
                                                            class="traces-span-head"
                                                            style=indent_style
                                                            on:click=move |_| {
                                                                expanded_span.update(|cur| {
                                                                    if cur.as_deref() == Some(sid_toggle.as_str()) {
                                                                        *cur = None;
                                                                    } else {
                                                                        *cur = Some(sid_toggle.clone());
                                                                    }
                                                                });
                                                            }
                                                        >
                                                            <span class="small">{bar.span.name}</span>
                                                            <span class="muted small">{format!(" ({}ms)", bar.duration_ms)}</span>
                                                        </button>
                                                        <div class="traces-bar-track">
                                                            <div
                                                                class=if failed { "traces-bar error" } else { "traces-bar" }
                                                                style=bar_style
                                                            ></div>
                                                        </div>
                                                        {move || {
                                                            let is_open = expanded_span.get().as_deref() == Some(sid_open.as_str());
                                                            let attrs_list = attrs.clone();
                                                            (is_open && !attrs_list.is_empty()).then(|| view! {
                                                                <dl class="traces-attrs small">
                                                                    {attrs_list.into_iter().map(|(k, v)| view! {
                                                                        <div class="traces-attr-row">
                                                                            <dt class="mono">{k}</dt>
                                                                            <dd class="mono muted">{v}</dd>
                                                                        </div>
                                                                    }).collect_view()}
                                                                </dl>
                                                            })
                                                        }}
                                                    </li>
                                                }
                                            }).collect_view()}
                                        </ul>
                                    </div>
                                }.into_any()
                            } else if let Some(detail_str) = raw_c {
                                view! { <pre class="trace-detail">{detail_str}</pre> }.into_any()
                            } else {
                                ().into_any()
                            }}
                        </div>
                    }.into_any()
                }
            }}
        </div>
    }
}

#[component]
pub fn SubagentsPanel(
    view_state: SubagentsView,
    err: Option<String>,
    on_close: Callback<()>,
    on_open_session: Callback<String>,
) -> impl IntoView {
    view! {
        <div class="sheet" role="dialog" aria-label="Subagents" data-testid="panel-subagents">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"Subagents ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Unavailable: {e}")}</p> })}
            <ul class="plugin-list">
                {view_state.children.into_iter().map(|c| {
                    let sid = c.session_id.clone();
                    view! {
                        <li>
                            <button type="button" on:click=move |_| on_open_session.run(sid.clone())>
                                {format!("{} [{}]", c.title, c.status)}
                            </button>
                        </li>
                    }
                }).collect_view()}
            </ul>
        </div>
    }
}

#[component]
pub fn ChatModePanel(
    view_state: ChatModeView,
    err: Option<String>,
    on_close: Callback<()>,
    on_set_enabled: Callback<bool>,
    on_rename: Callback<String>,
) -> impl IntoView {
    let agent_name = RwSignal::new(view_state.name.clone());
    let next_enabled = !view_state.enabled;
    let can_edit = view_state.can_edit;
    view! {
        <div class="sheet" role="dialog" aria-label="Chat Mode" data-testid="panel-chat-mode">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"Chat Mode ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Unavailable: {e}")}</p> })}
            <p class="small muted">{format!("Waiting messages: {}", view_state.waiting)}</p>
            {if can_edit {
                view! {
                    <>
                        <button
                            type="button"
                            class="button small"
                            on:click=move |_| on_set_enabled.run(next_enabled)
                        >
                            {if view_state.enabled { "Disable Chat Mode" } else { "Enable Chat Mode" }}
                        </button>
                        <form
                            class="panel-form"
                            on:submit=move |ev| {
                                ev.prevent_default();
                                let n = agent_name.get_untracked().trim().to_owned();
                                if !n.is_empty() {
                                    on_rename.run(n);
                                }
                            }
                        >
                            <input type="text" prop:value=move || agent_name.get() on:input=move |ev| agent_name.set(event_target_value(&ev)) />
                            <button type="submit" class="button small">"Rename Agent"</button>
                        </form>
                    </>
                }.into_any()
            } else {
                view! {
                    <p class="small muted">
                        {format!("Chat mode: {} (@{})", if view_state.enabled { "on" } else { "off" }, view_state.name)}
                    </p>
                }.into_any()
            }}
        </div>
    }
}

#[component]
pub fn FamiliarPanel(
    view_state: FamiliarView,
    err: Option<String>,
    on_close: Callback<()>,
    on_open_familiar: Callback<()>,
) -> impl IntoView {
    view! {
        <div class="sheet" role="dialog" aria-label="Familiar" data-testid="panel-familiar">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"Familiar ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Unavailable: {e}")}</p> })}
            <p class="small muted">
                {view_state.session_id.map(|s| format!("Session: {s}")).unwrap_or_else(|| "No familiar session active".into())}
            </p>
            <button type="button" class="button small" on:click=move |_| on_open_familiar.run(())>"Open Familiar"</button>
        </div>
    }
}

#[component]
pub fn PromptPanel(
    view_state: PromptResourcesView,
    err: Option<String>,
    on_close: Callback<()>,
    on_expand: Callback<String>,
) -> impl IntoView {
    view! {
        <div class="sheet" role="dialog" aria-label="Prompt Resources" data-testid="panel-prompt">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"Prompt Resources ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Unavailable: {e}")}</p> })}
            <p class="small muted">"Templates"</p>
            <ul class="plugin-list">
                {view_state.templates.into_iter().map(|t| {
                    let cmd = format!("/{}", t.name);
                    view! {
                        <li>
                            <button type="button" on:click=move |_| on_expand.run(cmd.clone())>
                                {format!("/{} — {}", t.name, t.description)}
                            </button>
                        </li>
                    }
                }).collect_view()}
            </ul>
            <p class="small muted">"Skills"</p>
            <ul class="plugin-list">
                {view_state.skills.into_iter().map(|s| view! {
                    <li>{format!("{} — {}", s.name, s.description)}</li>
                }).collect_view()}
            </ul>
        </div>
    }
}

#[component]
pub fn HistoryPanel(
    entries: Vec<(String, String, String)>,
    err: Option<String>,
    on_close: Callback<()>,
    on_load_earlier: Callback<()>,
) -> impl IntoView {
    let filter = RwSignal::new(String::new());
    view! {
        <div class="sheet" role="dialog" aria-label="History" data-testid="panel-history">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| on_close.run(())>"History ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Unavailable: {e}")}</p> })}
            <div class="panel-form">
                <input type="search" placeholder="Filter entries..." prop:value=move || filter.get() on:input=move |ev| filter.set(event_target_value(&ev)) />
                <button type="button" class="button small" on:click=move |_| on_load_earlier.run(())>"Load Earlier"</button>
            </div>
            <ul class="plugin-list">
                {move || {
                    let q = filter.get().to_ascii_lowercase();
                    entries
                        .iter()
                        .filter(|(_, _, text)| q.is_empty() || text.to_ascii_lowercase().contains(&q))
                        .map(|(id, role, text)| {
                            let preview: String = text.chars().take(80).collect();
                            view! { <li>{format!("#{id} [{role}] {preview}")}</li> }
                        })
                        .collect_view()
                }}
            </ul>
        </div>
    }
}

#[component]
pub fn ScopePromptPanel(
    err: Option<String>,
    on_close: Callback<()>,
    on_stage: Callback<(String, String)>,
) -> impl IntoView {
    let block = RwSignal::new(String::new());
    let note = RwSignal::new(String::new());
    let picking = RwSignal::new(false);
    let hover_rect = RwSignal::new(Option::<(f64, f64, f64, f64, String)>::None);

    #[cfg(target_arch = "wasm32")]
    {
        Effect::new(move |_| {
            use wasm_bindgen::JsCast;
            use wasm_bindgen::closure::Closure;
            if !picking.get() {
                hover_rect.set(None);
                if let Some(root) = document().document_element() {
                    let _ = root.class_list().remove_1("scope-pointing");
                }
                return;
            }
            if let Some(root) = document().document_element() {
                let _ = root.class_list().add_1("scope-pointing");
            }
            let on_move =
                Closure::<dyn Fn(web_sys::PointerEvent)>::new(move |ev: web_sys::PointerEvent| {
                    let doc = document();
                    let Ok(efp_val) = js_sys::Reflect::get(&doc, &"elementFromPoint".into()) else {
                        return;
                    };
                    let Ok(efp) = efp_val.dyn_into::<js_sys::Function>() else {
                        return;
                    };
                    let Ok(el_val) = efp.call2(
                        &doc,
                        &wasm_bindgen::JsValue::from_f64(f64::from(ev.client_x())),
                        &wasm_bindgen::JsValue::from_f64(f64::from(ev.client_y())),
                    ) else {
                        return;
                    };
                    let Ok(el) = el_val.dyn_into::<web_sys::Element>() else {
                        hover_rect.set(None);
                        return;
                    };
                    if el.closest(".scope-ui").ok().flatten().is_some() {
                        hover_rect.set(None);
                        return;
                    }
                    let (left, top, width, height) = crate::ui::element_rect(&el);
                    let label = el
                        .get_attribute("data-testid")
                        .or_else(|| el.get_attribute("aria-label"))
                        .unwrap_or_else(|| el.tag_name().to_ascii_lowercase());
                    hover_rect.set(Some((left, top, width, height, label)));
                });
            let on_down =
                Closure::<dyn Fn(web_sys::PointerEvent)>::new(move |ev: web_sys::PointerEvent| {
                    let doc = document();
                    let Ok(efp_val) = js_sys::Reflect::get(&doc, &"elementFromPoint".into()) else {
                        return;
                    };
                    let Ok(efp) = efp_val.dyn_into::<js_sys::Function>() else {
                        return;
                    };
                    let Ok(el_val) = efp.call2(
                        &doc,
                        &wasm_bindgen::JsValue::from_f64(f64::from(ev.client_x())),
                        &wasm_bindgen::JsValue::from_f64(f64::from(ev.client_y())),
                    ) else {
                        return;
                    };
                    let Ok(el) = el_val.dyn_into::<web_sys::Element>() else {
                        return;
                    };
                    if el.closest(".scope-ui").ok().flatten().is_some() {
                        return;
                    }
                    ev.prevent_default();
                    ev.stop_propagation();
                    let id_attr = el.id();
                    let role_attr = el.get_attribute("role");
                    let tid_attr = el.get_attribute("data-testid");
                    let text = el.text_content().unwrap_or_default();
                    let formatted = format_scope_block(
                        &el.tag_name(),
                        (!id_attr.is_empty()).then_some(id_attr.as_str()),
                        role_attr.as_deref(),
                        tid_attr.as_deref(),
                        &text,
                    );
                    block.set(formatted);
                    picking.set(false);
                });
            let on_key = Closure::<dyn Fn(web_sys::KeyboardEvent)>::new(
                move |ev: web_sys::KeyboardEvent| {
                    if ev.key() == "Escape" {
                        ev.prevent_default();
                        picking.set(false);
                    }
                },
            );
            let win = window();
            let _ = win.add_event_listener_with_callback_and_bool(
                "pointermove",
                on_move.as_ref().unchecked_ref(),
                true,
            );
            let _ = win.add_event_listener_with_callback_and_bool(
                "pointerdown",
                on_down.as_ref().unchecked_ref(),
                true,
            );
            let _ = win.add_event_listener_with_callback_and_bool(
                "keydown",
                on_key.as_ref().unchecked_ref(),
                true,
            );
            let keep = StoredValue::new_local((on_move, on_down, on_key));
            on_cleanup(move || {
                keep.with_value(|(m, d, k)| {
                    let win = window();
                    let _ = win.remove_event_listener_with_callback_and_bool(
                        "pointermove",
                        m.as_ref().unchecked_ref(),
                        true,
                    );
                    let _ = win.remove_event_listener_with_callback_and_bool(
                        "pointerdown",
                        d.as_ref().unchecked_ref(),
                        true,
                    );
                    let _ = win.remove_event_listener_with_callback_and_bool(
                        "keydown",
                        k.as_ref().unchecked_ref(),
                        true,
                    );
                });
                if let Some(root) = document().document_element() {
                    let _ = root.class_list().remove_1("scope-pointing");
                }
            });
        });
    }

    view! {
        <div class="sheet scope-ui" role="dialog" aria-label="Stage Scope Prompt" data-testid="panel-scope-prompt">
            <button type="button" class="sheet-head" data-testid="side-panel-close" on:click=move |_| {
                picking.set(false);
                on_close.run(());
            }>"Scope Prompt ×"</button>
            {err.map(|e| view! { <p class="muted small">{format!("Unavailable: {e}")}</p> })}
            <div class="row-actions">
                <button
                    type="button"
                    class="button small"
                    data-testid="scope-picker-toggle"
                    aria-pressed=move || picking.get().to_string()
                    on:click=move |_| picking.update(|p| *p = !*p)
                >
                    {move || if picking.get() { "Stop Picking (Esc)" } else { "Pick Element on Page" }}
                </button>
            </div>
            {move || picking.get().then(|| view! {
                <output class="scope-mode scope-ui" data-testid="scope-picker-banner">
                    <span>"Hover and click any element to generate a <scope> block"</span>
                </output>
            })}
            {move || hover_rect.get().map(|(left, top, width, height, label)| view! {
                <div
                    class="scope-outline"
                    data-testid="scope-outline"
                    aria-hidden="true"
                    style=format!("left: {left}px; top: {top}px; width: {width}px; height: {height}px")
                >
                    <span class="scope-outline-label">{label}</span>
                </div>
            })}
            <form
                class="panel-form"
                on:submit=move |ev| {
                    ev.prevent_default();
                    let b = block.get_untracked();
                    let n = note.get_untracked();
                    if !b.trim().is_empty() || !n.trim().is_empty() {
                        on_stage.run((b, n));
                        block.set(String::new());
                        note.set(String::new());
                    }
                }
            >
                <textarea rows="4" placeholder="Scope block..." data-testid="scope-block-input" prop:value=move || block.get() on:input=move |ev| block.set(event_target_value(&ev))></textarea>
                <input type="text" placeholder="Note" data-testid="scope-note-input" prop:value=move || note.get() on:input=move |ev| note.set(event_target_value(&ev)) />
                <button type="submit" class="button small" data-testid="scope-prompt-stage-btn">"Stage"</button>
            </form>
        </div>
    }
}
