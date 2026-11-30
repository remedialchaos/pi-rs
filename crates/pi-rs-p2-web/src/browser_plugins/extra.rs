//! Extended built-in plugin contracts, UTF-16 member indexes, and state decoders
//! for Wave 1.6c (`login`, `devices`, `discord`, `envs`, `ports`, `logs`, `telemetry`,
//! `workspace`, `views`, `scope-prompt`, `subagents`, `chat-mode`, `familiar`, `prompt`,
//! `history`, `sessions`, `projects`, `search`, `file-index`, `session-metrics`).

use super::{ContractAddressKind, ContractSpec};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

pub const P2_PROVIDER_LOGIN: ContractSpec = ContractSpec {
    name: "p2.provider-login",
    version: 2,
    fingerprint: 0x8bc9216cebc50e31,
    address_kind: ContractAddressKind::Server,
    state: &["login", "providers"],
    methods: &["answer", "cancel", "dismiss", "logout", "refresh", "start"],
    grantable: &[],
    flags: &[],
};

pub const P2_DEVICES: ContractSpec = ContractSpec {
    name: "p2.devices",
    version: 2,
    fingerprint: 0x070306282cbe1b33,
    address_kind: ContractAddressKind::Server,
    state: &["canMint"],
    methods: &["token"],
    grantable: &[],
    flags: &[],
};

pub const P2_DISCORD: ContractSpec = ContractSpec {
    name: "p2.discord",
    version: 4,
    fingerprint: 0x35609c82f0f658e3,
    address_kind: ContractAddressKind::Server,
    state: &["bindings", "bots"],
    methods: &[
        "addBot",
        "link",
        "mcpServers",
        "removeBot",
        "server",
        "setBotToken",
        "unlink",
        "updateLink",
    ],
    grantable: &[],
    flags: &[],
};

pub const P2_ENVS: ContractSpec = ContractSpec {
    name: "p2.envs",
    version: 4,
    fingerprint: 0x93026b372b4fb68e,
    address_kind: ContractAddressKind::Server,
    state: &["envs", "failure"],
    methods: &[
        "acceptHostKey",
        "delete",
        "forgetHostKey",
        "generateKey",
        "list",
        "listDirectory",
        "publicKey",
        "sandboxResetDisk",
        "sandboxStart",
        "sandboxStatus",
        "sandboxStop",
        "save",
        "test",
        "uploadKey",
        "warm",
    ],
    grantable: &[],
    flags: &[],
};

pub const P2_SANDBOX_SECRETS: ContractSpec = ContractSpec {
    name: "p2.sandbox-secrets",
    version: 2,
    fingerprint: 0x896b29fd2a25603e,
    address_kind: ContractAddressKind::Server,
    state: &[],
    methods: &["delete", "list", "set"],
    grantable: &[],
    flags: &[],
};

pub const P2_PORTS: ContractSpec = ContractSpec {
    name: "p2.ports",
    version: 3,
    fingerprint: 0x8af450d23b96cd4d,
    address_kind: ContractAddressKind::Server,
    state: &["forwards", "radiusOrigin"],
    methods: &["add", "query", "remove", "setPublic"],
    grantable: &[
        "add",
        "forwards",
        "query",
        "radiusOrigin",
        "remove",
        "setPublic",
    ],
    flags: &[],
};

pub const P2_LOGS: ContractSpec = ContractSpec {
    name: "p2.logs",
    version: 2,
    fingerprint: 0xe2cdebf0d5e2f613,
    address_kind: ContractAddressKind::Server,
    state: &["lines", "sources"],
    methods: &[],
    grantable: &[],
    flags: &[],
};

pub const P2_LOG_NOTICES: ContractSpec = ContractSpec {
    name: "p2.log-notices",
    version: 2,
    fingerprint: 0xea96d5a54c49cfd0,
    address_kind: ContractAddressKind::Server,
    state: &["notices"],
    methods: &["dismiss"],
    grantable: &[],
    flags: &[],
};

pub const P2_TRACES: ContractSpec = ContractSpec {
    name: "p2.traces",
    version: 2,
    fingerprint: 0x6ec3ae1aeed16d49,
    address_kind: ContractAddressKind::Server,
    state: &[],
    methods: &["findMetrics", "findTraces", "getTrace"],
    grantable: &[],
    flags: &[],
};

pub const P2_WORKSPACE: ContractSpec = ContractSpec {
    name: "p2.workspace",
    version: 2,
    fingerprint: 0xa4d6d7a98748ed14,
    address_kind: ContractAddressKind::Session,
    state: &["changes"],
    methods: &["query"],
    grantable: &[],
    flags: &[],
};

pub const P2_VIEWS: ContractSpec = ContractSpec {
    name: "p2.views",
    version: 5,
    fingerprint: 0x2f760f3287f6c62f,
    address_kind: ContractAddressKind::Session,
    state: &["annotations", "arrangement", "inline", "views"],
    methods: &[
        "annotate",
        "close",
        "discard",
        "open",
        "select",
        "selectInline",
        "unannotate",
    ],
    grantable: &[
        "annotate",
        "close",
        "discard",
        "open",
        "select",
        "selectInline",
        "unannotate",
    ],
    flags: &[],
};

pub const P2_SCOPE_STAGE: ContractSpec = ContractSpec {
    name: "p2.scope-stage",
    version: 2,
    fingerprint: 0xd784c6b7a500e498,
    address_kind: ContractAddressKind::Session,
    state: &[],
    methods: &["stage"],
    grantable: &[],
    flags: &[],
};

pub const P2_SUBAGENTS: ContractSpec = ContractSpec {
    name: "p2.subagents",
    version: 4,
    fingerprint: 0x7a7cc764607ba06d,
    address_kind: ContractAddressKind::Server,
    state: &["children"],
    methods: &["report"],
    grantable: &["children", "report"],
    flags: &[],
};

pub const P2_SUBAGENT_CONTROL: ContractSpec = ContractSpec {
    name: "p2.subagent-control",
    version: 2,
    fingerprint: 0xdcedcd7b2fe40692,
    address_kind: ContractAddressKind::Session,
    state: &[],
    methods: &["archive"],
    grantable: &[],
    flags: &[],
};

pub const P2_CHAT_MODE: ContractSpec = ContractSpec {
    name: "p2.chat-mode",
    version: 3,
    fingerprint: 0x183ded2db6c2e120,
    address_kind: ContractAddressKind::Session,
    state: &["enabled", "name", "waiting"],
    methods: &["rename", "set"],
    grantable: &["rename", "set"],
    flags: &[],
};

pub const P2_FAMILIAR: ContractSpec = ContractSpec {
    name: "p2.familiar",
    version: 2,
    fingerprint: 0xc7384bae48c02ed5,
    address_kind: ContractAddressKind::Server,
    state: &["session"],
    methods: &["open"],
    grantable: &[],
    flags: &[],
};

pub const P2_PROMPT_RESOURCES: ContractSpec = ContractSpec {
    name: "p2.prompt-resources",
    version: 3,
    fingerprint: 0x4e2b8be1e4bb781e,
    address_kind: ContractAddressKind::Session,
    state: &["skills", "templates"],
    methods: &["expand"],
    grantable: &[],
    flags: &[],
};

pub const P2_PROJECTS: ContractSpec = ContractSpec {
    name: "p2.projects",
    version: 4,
    fingerprint: 0x99cb836dc9a9c240,
    address_kind: ContractAddressKind::Server,
    state: &["archived", "local", "projects", "sessions"],
    methods: &[
        "archive", "assign", "create", "locate", "move", "remove", "rename", "restore",
    ],
    grantable: &[],
    flags: &[],
};

pub const P2_PROJECT_COORDINATORS: ContractSpec = ContractSpec {
    name: "p2.project-coordinators",
    version: 1,
    fingerprint: 0x6d2600426bc82f59,
    address_kind: ContractAddressKind::Server,
    state: &["sessions"],
    methods: &["open"],
    grantable: &[],
    flags: &[],
};

pub const P2_SIDEBAR_ROLLUPS: ContractSpec = ContractSpec {
    name: "p2.sidebar-rollups",
    version: 2,
    fingerprint: 0xfdeb1af946b5c670,
    address_kind: ContractAddressKind::Server,
    state: &["rollups"],
    methods: &["list", "preview", "refresh", "remove", "save"],
    grantable: &["list", "rollups"],
    flags: &[],
};

pub const P2_SIDEBAR_SETTINGS: ContractSpec = ContractSpec {
    name: "p2.sidebar-settings",
    version: 2,
    fingerprint: 0x796e6094176548d1,
    address_kind: ContractAddressKind::Server,
    state: &["collapsed", "order", "windows"],
    methods: &["setCollapsed", "setOrder", "setWindow"],
    grantable: &[],
    flags: &[],
};

pub const P2_SEARCH: ContractSpec = ContractSpec {
    name: "p2.search",
    version: 4,
    fingerprint: 0x2d2775a792a0c62c,
    address_kind: ContractAddressKind::Server,
    state: &["rebuilds"],
    methods: &["rebuildIndex", "search"],
    grantable: &[],
    flags: &[],
};

pub const P2_FILE_INDEX: ContractSpec = ContractSpec {
    name: "p2.file-index",
    version: 2,
    fingerprint: 0x1ae3a3a57a9f04c4,
    address_kind: ContractAddressKind::Session,
    state: &["changes"],
    methods: &["complete", "list"],
    grantable: &[],
    flags: &[],
};

pub const P2_SESSION_METRICS: ContractSpec = ContractSpec {
    name: "p2.session-metrics",
    version: 2,
    fingerprint: 0x2a2e0d3f19d35b60,
    address_kind: ContractAddressKind::Server,
    state: &["clients", "usage"],
    methods: &[],
    grantable: &[],
    flags: &[],
};

pub const P2_SENT_FILES: ContractSpec = ContractSpec {
    name: "p2.sent-files",
    version: 2,
    fingerprint: 0x22f5bbd3751e54d2,
    address_kind: ContractAddressKind::Session,
    state: &[],
    methods: &["preview"],
    grantable: &[],
    flags: &[],
};

/// Exact UTF-16 sorted state & method indexes verified against `p2_contracts/*.json`.
pub mod extra_indexes {
    pub mod provider_login {
        pub const STATE_LOGIN: u64 = 0;
        pub const STATE_PROVIDERS: u64 = 1;
        pub const METHOD_ANSWER: u64 = 0;
        pub const METHOD_CANCEL: u64 = 1;
        pub const METHOD_DISMISS: u64 = 2;
        pub const METHOD_LOGOUT: u64 = 3;
        pub const METHOD_REFRESH: u64 = 4;
        pub const METHOD_START: u64 = 5;
    }

    pub mod devices {
        pub const STATE_CAN_MINT: u64 = 0;
        pub const METHOD_TOKEN: u64 = 0;
    }

    pub mod discord {
        pub const STATE_BINDINGS: u64 = 0;
        pub const STATE_BOTS: u64 = 1;
        pub const METHOD_ADD_BOT: u64 = 0;
        pub const METHOD_LINK: u64 = 1;
        pub const METHOD_MCP_SERVERS: u64 = 2;
        pub const METHOD_REMOVE_BOT: u64 = 3;
        pub const METHOD_SERVER: u64 = 4;
        pub const METHOD_SET_BOT_TOKEN: u64 = 5;
        pub const METHOD_UNLINK: u64 = 6;
        pub const METHOD_UPDATE_LINK: u64 = 7;
    }

    pub mod envs {
        pub const STATE_ENVS: u64 = 0;
        pub const STATE_FAILURE: u64 = 1;
        pub const METHOD_ACCEPT_HOST_KEY: u64 = 0;
        pub const METHOD_DELETE: u64 = 1;
        pub const METHOD_FORGET_HOST_KEY: u64 = 2;
        pub const METHOD_GENERATE_KEY: u64 = 3;
        pub const METHOD_LIST: u64 = 4;
        pub const METHOD_LIST_DIRECTORY: u64 = 5;
        pub const METHOD_PUBLIC_KEY: u64 = 6;
        pub const METHOD_SANDBOX_RESET_DISK: u64 = 7;
        pub const METHOD_SANDBOX_START: u64 = 8;
        pub const METHOD_SANDBOX_STATUS: u64 = 9;
        pub const METHOD_SANDBOX_STOP: u64 = 10;
        pub const METHOD_SAVE: u64 = 11;
        pub const METHOD_TEST: u64 = 12;
        pub const METHOD_UPLOAD_KEY: u64 = 13;
        pub const METHOD_WARM: u64 = 14;
    }

    pub mod sandbox_secrets {
        pub const METHOD_DELETE: u64 = 0;
        pub const METHOD_LIST: u64 = 1;
        pub const METHOD_SET: u64 = 2;
    }

    pub mod ports {
        pub const STATE_FORWARDS: u64 = 0;
        pub const STATE_RADIUS_ORIGIN: u64 = 1;
        pub const METHOD_ADD: u64 = 0;
        pub const METHOD_REMOVE: u64 = 1;
        pub const METHOD_SET_PUBLIC: u64 = 2;
    }

    pub mod logs {
        pub const STATE_LINES: u64 = 0;
        pub const STATE_SOURCES: u64 = 1;
    }

    pub mod log_notices {
        pub const STATE_NOTICES: u64 = 0;
        pub const METHOD_DISMISS: u64 = 0;
    }

    pub mod traces {
        pub const METHOD_FIND_METRICS: u64 = 0;
        pub const METHOD_FIND_TRACES: u64 = 1;
        pub const METHOD_GET_TRACE: u64 = 2;
    }

    pub mod workspace {
        pub const STATE_CHANGES: u64 = 0;
        pub const METHOD_QUERY: u64 = 0;
    }

    pub mod views {
        pub const STATE_ANNOTATIONS: u64 = 0;
        pub const STATE_ARRANGEMENT: u64 = 1;
        pub const STATE_INLINE: u64 = 2;
        pub const STATE_VIEWS: u64 = 3;
        pub const METHOD_ANNOTATE: u64 = 0;
        pub const METHOD_CLOSE: u64 = 1;
        pub const METHOD_DISCARD: u64 = 2;
        pub const METHOD_OPEN: u64 = 3;
        pub const METHOD_SELECT: u64 = 4;
        pub const METHOD_SELECT_INLINE: u64 = 5;
        pub const METHOD_UNANNOTATE: u64 = 6;
    }

    pub mod scope_stage {
        pub const METHOD_STAGE: u64 = 0;
    }

    pub mod subagents {
        pub const STATE_CHILDREN: u64 = 0;
    }

    pub mod subagent_control {
        pub const METHOD_ARCHIVE: u64 = 0;
    }

    pub mod chat_mode {
        pub const STATE_ENABLED: u64 = 0;
        pub const STATE_NAME: u64 = 1;
        pub const STATE_WAITING: u64 = 2;
        pub const METHOD_RENAME: u64 = 0;
        pub const METHOD_SET: u64 = 1;
    }

    pub mod familiar {
        pub const STATE_SESSION: u64 = 0;
        pub const METHOD_OPEN: u64 = 0;
    }

    pub mod prompt_resources {
        pub const STATE_SKILLS: u64 = 0;
        pub const STATE_TEMPLATES: u64 = 1;
        pub const METHOD_EXPAND: u64 = 0;
    }

    pub mod projects {
        pub const STATE_ARCHIVED: u64 = 0;
        pub const STATE_LOCAL: u64 = 1;
        pub const STATE_PROJECTS: u64 = 2;
        pub const STATE_SESSIONS: u64 = 3;
        pub const METHOD_ARCHIVE: u64 = 0;
        pub const METHOD_ASSIGN: u64 = 1;
        pub const METHOD_CREATE: u64 = 2;
        pub const METHOD_LOCATE: u64 = 3;
        pub const METHOD_MOVE: u64 = 4;
        pub const METHOD_REMOVE: u64 = 5;
        pub const METHOD_RENAME: u64 = 6;
        pub const METHOD_RESTORE: u64 = 7;
    }

    pub mod project_coordinators {
        pub const STATE_SESSIONS: u64 = 0;
        pub const METHOD_OPEN: u64 = 0;
    }

    pub mod sidebar_rollups {
        pub const STATE_ROLLUPS: u64 = 0;
        pub const METHOD_PREVIEW: u64 = 0;
        pub const METHOD_REFRESH: u64 = 1;
        pub const METHOD_REMOVE: u64 = 2;
        pub const METHOD_SAVE: u64 = 3;
    }

    pub mod sidebar_settings {
        pub const STATE_COLLAPSED: u64 = 0;
        pub const STATE_ORDER: u64 = 1;
        pub const STATE_WINDOWS: u64 = 2;
        pub const METHOD_SET_COLLAPSED: u64 = 0;
        pub const METHOD_SET_ORDER: u64 = 1;
        pub const METHOD_SET_WINDOW: u64 = 2;
    }

    pub mod search {
        pub const STATE_REBUILDS: u64 = 0;
        pub const METHOD_REBUILD_INDEX: u64 = 0;
        pub const METHOD_SEARCH: u64 = 1;
    }

    pub mod file_index {
        pub const STATE_CHANGES: u64 = 0;
        pub const METHOD_COMPLETE: u64 = 0;
        pub const METHOD_LIST: u64 = 1;
    }

    pub mod session_metrics {
        pub const STATE_CLIENTS: u64 = 0;
        pub const STATE_USAGE: u64 = 1;
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoginMethodView {
    pub auth_type: String,
    pub label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProviderView {
    pub id: String,
    pub name: String,
    pub signed_in: Option<String>,
    pub methods: Vec<LoginMethodView>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActiveLoginAttempt {
    pub attempt_id: String,
    pub provider_id: String,
    pub auth_type: String,
    pub status: String,
    pub message: String,
    pub prompt_id: Option<String>,
    pub prompt_label: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoginView {
    pub providers: Vec<ProviderView>,
    pub active: Option<ActiveLoginAttempt>,
}

pub fn decode_login_view(providers_val: Option<&Value>, login_val: Option<&Value>) -> LoginView {
    let providers = providers_val
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let methods = p["loginMethods"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|m| {
                    Some(LoginMethodView {
                        auth_type: m["type"].as_str()?.to_owned(),
                        label: m["label"].as_str().unwrap_or("").to_owned(),
                    })
                })
                .collect();
            Some(ProviderView {
                id: p["id"].as_str()?.to_owned(),
                name: p["name"].as_str().unwrap_or("").to_owned(),
                signed_in: p["signedIn"].as_str().map(str::to_owned),
                methods,
            })
        })
        .collect();
    let active = login_val.filter(|v| v.is_object()).and_then(|l| {
        Some(ActiveLoginAttempt {
            attempt_id: l["attemptId"].as_str()?.to_owned(),
            provider_id: l["providerId"].as_str()?.to_owned(),
            auth_type: l["authType"].as_str().unwrap_or("oauth").to_owned(),
            status: l["status"].as_str().unwrap_or("working").to_owned(),
            message: l["message"].as_str().unwrap_or("").to_owned(),
            prompt_id: l["prompt"]["id"].as_str().map(str::to_owned),
            prompt_label: l["prompt"]["message"].as_str().map(str::to_owned),
        })
    });
    LoginView { providers, active }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DevicesView {
    pub can_mint: bool,
    pub minted_token: Option<String>,
    pub minted_url: Option<String>,
}

pub fn decode_devices_view(can_mint_val: Option<&Value>) -> DevicesView {
    DevicesView {
        can_mint: can_mint_val.and_then(Value::as_bool).unwrap_or(false),
        minted_token: None,
        minted_url: None,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiscordChannelView {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiscordGuildView {
    pub id: String,
    pub name: String,
    pub channels: Vec<DiscordChannelView>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiscordBotView {
    pub id: String,
    pub label: String,
    pub status: String,
    pub avatar_url: Option<String>,
    pub invite_url: Option<String>,
    pub permissions: Option<String>,
    pub guilds: Vec<DiscordGuildView>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiscordLinkPolicy {
    pub lock: bool,
    pub sandbox: bool,
    pub wake: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiscordBindingView {
    pub session: String,
    pub bot: String,
    pub guild: String,
    pub guild_name: Option<String>,
    pub channel: String,
    pub channel_name: Option<String>,
    pub wake: String,
    pub lock: bool,
    pub sandbox: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiscordView {
    pub bots: Vec<DiscordBotView>,
    pub bindings: Vec<DiscordBindingView>,
    pub server_channels: Vec<DiscordChannelView>,
}

pub fn decode_discord_view(bots_val: Option<&Value>, bindings_val: Option<&Value>) -> DiscordView {
    let bots = bots_val
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|b| {
            let status_obj = b["status"].as_object();
            let status = b["status"]
                .as_str()
                .or_else(|| status_obj.and_then(|o| o.get("state")?.as_str()))
                .unwrap_or("ready")
                .to_owned();
            let label = b["name"]
                .as_str()
                .or_else(|| b["username"].as_str())
                .or_else(|| status_obj.and_then(|o| o.get("user")?.as_str()))
                .unwrap_or("bot")
                .to_owned();
            let avatar_url = b["avatarUrl"]
                .as_str()
                .or_else(|| status_obj.and_then(|o| o.get("avatarUrl")?.as_str()))
                .map(str::to_owned);
            let invite_url = b["inviteUrl"]
                .as_str()
                .or_else(|| status_obj.and_then(|o| o.get("inviteUrl")?.as_str()))
                .map(str::to_owned);
            let permissions = b["permissions"]
                .as_str()
                .or_else(|| status_obj.and_then(|o| o.get("permissions")?.as_str()))
                .map(str::to_owned);
            let guilds = b["guilds"]
                .as_array()
                .or_else(|| status_obj.and_then(|o| o.get("guilds")?.as_array()))
                .into_iter()
                .flatten()
                .filter_map(|g| {
                    let channels = g["channels"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|c| {
                            Some(DiscordChannelView {
                                id: c["id"].as_str()?.to_owned(),
                                name: c["name"].as_str().unwrap_or("").to_owned(),
                            })
                        })
                        .collect();
                    Some(DiscordGuildView {
                        id: g["id"].as_str()?.to_owned(),
                        name: g["name"].as_str().unwrap_or("").to_owned(),
                        channels,
                    })
                })
                .collect();
            Some(DiscordBotView {
                id: b["id"].as_str().or_else(|| b["name"].as_str())?.to_owned(),
                label,
                status,
                avatar_url,
                invite_url,
                permissions,
                guilds,
            })
        })
        .collect();
    let bindings = bindings_val
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|b| {
            let wake = b["wake"].as_str().map(str::to_owned).unwrap_or_else(|| {
                if b["wake"]["anyone"].as_bool() == Some(true) {
                    "anyone".to_owned()
                } else if b["wake"].is_object() {
                    "roles".to_owned()
                } else {
                    "mentions".to_owned()
                }
            });
            Some(DiscordBindingView {
                session: b["session"].as_str()?.to_owned(),
                bot: b["bot"]
                    .as_str()
                    .or_else(|| b["botId"].as_str())
                    .unwrap_or("")
                    .to_owned(),
                guild: b["guild"]
                    .as_str()
                    .or_else(|| b["guildId"].as_str())
                    .unwrap_or("")
                    .to_owned(),
                guild_name: b["guildName"].as_str().map(str::to_owned),
                channel: b["channel"]
                    .as_str()
                    .or_else(|| b["channelId"].as_str())
                    .unwrap_or("")
                    .to_owned(),
                channel_name: b["channelName"].as_str().map(str::to_owned),
                wake,
                lock: b["lock"].as_bool().unwrap_or(b["lock"].is_object()),
                sandbox: b["sandbox"]
                    .as_bool()
                    .unwrap_or(b["sandbox"].as_str().is_some_and(|s| !s.is_empty())),
            })
        })
        .collect();
    DiscordView {
        bots,
        bindings,
        server_channels: Vec::new(),
    }
}

pub fn decode_discord_server_channels(val: &Value) -> Vec<DiscordChannelView> {
    val["channels"]
        .as_array()
        .or_else(|| val.as_array())
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some(DiscordChannelView {
                id: c["id"].as_str()?.to_owned(),
                name: c["name"].as_str().unwrap_or("").to_owned(),
            })
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SandboxMountView {
    pub host: String,
    pub guest: String,
    pub readonly: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SandboxSecretView {
    pub name: String,
    pub hosts: Vec<String>,
    pub preset: Option<String>,
    pub set_at: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnvSummaryView {
    pub name: String,
    pub kind: String,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub identity_file: Option<String>,
    pub proxy: Option<String>,
    pub image: Option<String>,
    pub mounts: Vec<SandboxMountView>,
    pub allow_hosts: Vec<String>,
    pub cpus: Option<u32>,
    pub memory_mb: Option<u32>,
    pub disk_gb: Option<u32>,
    pub status: Option<String>,
}

/// Structured save payload for `p2.envs.save` (SSH or Gondolin sandbox).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnvSaveConfig {
    pub name: String,
    pub kind: String,
    pub host: String,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub identity_file: Option<String>,
    pub proxy: Option<String>,
    pub image: Option<String>,
    pub mounts: Vec<SandboxMountView>,
    pub allow_hosts: Vec<String>,
    pub cpus: Option<u32>,
    pub memory_mb: Option<u32>,
    pub disk_gb: Option<u32>,
}

impl EnvSaveConfig {
    /// Serializes into the canonical `p2.envs.save` `{ name, config }` JSON argument.
    pub fn to_save_args(&self) -> Value {
        let mut cfg = serde_json::Map::new();
        let is_gondolin = self.kind == "gondolin";
        cfg.insert(
            "type".into(),
            Value::String(if is_gondolin { "gondolin" } else { "ssh" }.into()),
        );
        cfg.insert("host".into(), Value::String(self.host.clone()));
        if is_gondolin {
            if let Some(ref img) = self.image
                && !img.trim().is_empty()
            {
                cfg.insert("image".into(), Value::String(img.trim().to_owned()));
            }
            if !self.mounts.is_empty() {
                cfg.insert(
                    "mounts".into(),
                    Value::Array(
                        self.mounts
                            .iter()
                            .map(|m| {
                                serde_json::json!({
                                    "host": m.host,
                                    "guest": m.guest,
                                    "readonly": m.readonly,
                                })
                            })
                            .collect(),
                    ),
                );
            }
            if !self.allow_hosts.is_empty() {
                cfg.insert(
                    "allowHosts".into(),
                    Value::Array(
                        self.allow_hosts
                            .iter()
                            .map(|h| Value::String(h.clone()))
                            .collect(),
                    ),
                );
            }
            if let Some(cpus) = self.cpus {
                cfg.insert("cpus".into(), Value::from(cpus));
            }
            if let Some(mem) = self.memory_mb {
                cfg.insert("memoryMb".into(), Value::from(mem));
            }
            if let Some(disk) = self.disk_gb {
                cfg.insert("diskGb".into(), Value::from(disk));
            }
        } else {
            if let Some(port) = self.port {
                cfg.insert("port".into(), Value::from(port));
            }
            if let Some(ref user) = self.user
                && !user.trim().is_empty()
            {
                cfg.insert("user".into(), Value::String(user.trim().to_owned()));
            }
            if let Some(ref key) = self.identity_file
                && !key.trim().is_empty()
            {
                cfg.insert("identityFile".into(), Value::String(key.trim().to_owned()));
            }
            if let Some(ref proxy) = self.proxy
                && !proxy.trim().is_empty()
            {
                cfg.insert("proxy".into(), Value::String(proxy.trim().to_owned()));
            }
        }
        serde_json::json!({
            "name": self.name,
            "config": Value::Object(cfg),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnvsView {
    pub envs: Vec<EnvSummaryView>,
    pub failure: Option<String>,
    pub last_result: Option<String>,
    pub dir_env: Option<String>,
    pub dir_path: String,
    pub dir_entries: Vec<(String, bool)>,
    pub secrets_sandbox: Option<String>,
    pub secrets: Vec<SandboxSecretView>,
}

pub fn decode_envs_view(envs_val: Option<&Value>, failure_val: Option<&Value>) -> EnvsView {
    let envs = envs_val
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let cfg = e.get("config").unwrap_or(e);
            let mounts = cfg["mounts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|m| {
                    Some(SandboxMountView {
                        host: m["host"].as_str()?.to_owned(),
                        guest: m["guest"].as_str()?.to_owned(),
                        readonly: m["readonly"].as_bool().unwrap_or(false),
                    })
                })
                .collect();
            let allow_hosts = cfg["allowHosts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|h| h.as_str().map(str::to_owned))
                .collect();
            Some(EnvSummaryView {
                name: e["name"].as_str()?.to_owned(),
                kind: cfg["type"]
                    .as_str()
                    .or_else(|| e["kind"].as_str())
                    .or_else(|| e["type"].as_str())
                    .unwrap_or("ssh")
                    .to_owned(),
                host: cfg["host"]
                    .as_str()
                    .or_else(|| e["host"].as_str())
                    .map(str::to_owned),
                port: cfg["port"].as_u64().map(|p| p as u16),
                user: cfg["user"].as_str().map(str::to_owned),
                identity_file: cfg["identityFile"].as_str().map(str::to_owned),
                proxy: cfg["proxy"]
                    .as_str()
                    .or_else(|| cfg["shellPath"].as_str())
                    .map(str::to_owned),
                image: cfg["image"].as_str().map(str::to_owned),
                mounts,
                allow_hosts,
                cpus: cfg["cpus"].as_u64().map(|v| v as u32),
                memory_mb: cfg["memoryMb"].as_u64().map(|v| v as u32),
                disk_gb: cfg["diskGb"].as_u64().map(|v| v as u32),
                status: e["status"].as_str().map(str::to_owned),
            })
        })
        .collect();
    let failure = failure_val.and_then(Value::as_str).map(str::to_owned);
    EnvsView {
        envs,
        failure,
        last_result: None,
        dir_env: None,
        dir_path: String::new(),
        dir_entries: Vec::new(),
        secrets_sandbox: None,
        secrets: Vec::new(),
    }
}

pub fn decode_sandbox_secrets(val: &Value) -> Vec<SandboxSecretView> {
    val.as_array()
        .or_else(|| val["secrets"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|s| {
            Some(SandboxSecretView {
                name: s["name"].as_str()?.to_owned(),
                hosts: s["hosts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|h| h.as_str().map(str::to_owned))
                    .collect(),
                preset: s["preset"].as_str().map(str::to_owned),
                set_at: s["setAt"].as_u64().unwrap_or(0),
            })
        })
        .collect()
}

pub fn decode_env_directory(val: &Value) -> (String, Vec<(String, bool)>) {
    let path = val["path"].as_str().unwrap_or("").to_owned();
    let entries = val["entries"]
        .as_array()
        .or_else(|| val.as_array())
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let name = e["name"]
                .as_str()
                .or_else(|| e["path"].as_str())?
                .to_owned();
            let is_dir = e["isDir"]
                .as_bool()
                .or_else(|| e["kind"].as_str().map(|k| k == "directory"))
                .unwrap_or(true);
            Some((name, is_dir))
        })
        .collect();
    (path, entries)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PortForwardView {
    pub id: String,
    pub port: u16,
    pub name: String,
    pub public: bool,
    pub url: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PortsView {
    pub forwards: Vec<PortForwardView>,
    pub radius_origin: Option<String>,
}

pub fn decode_ports_view(forwards_val: Option<&Value>, origin_val: Option<&Value>) -> PortsView {
    let forwards = forwards_val
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| {
            Some(PortForwardView {
                id: f["id"].as_str()?.to_owned(),
                port: f["port"].as_u64()? as u16,
                name: f["name"].as_str().unwrap_or("").to_owned(),
                public: f["public"].as_bool().unwrap_or(false),
                url: f["url"].as_str().map(str::to_owned),
            })
        })
        .collect();
    let radius_origin = origin_val.and_then(Value::as_str).map(str::to_owned);
    PortsView {
        forwards,
        radius_origin,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogLineView {
    pub time: u64,
    pub level: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogsView {
    pub source: String,
    pub sources: Vec<String>,
    pub lines: Vec<LogLineView>,
}

pub fn decode_logs_view(
    source: &str,
    sources_val: Option<&Value>,
    lines_val: Option<&Value>,
) -> LogsView {
    let sources = sources_val
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_owned))
        .collect();
    let lines = lines_val
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|l| {
            if let Some(text) = l.as_str() {
                return Some(LogLineView {
                    time: 0,
                    level: "info".to_owned(),
                    message: text.to_owned(),
                });
            }
            Some(LogLineView {
                time: l["time"].as_u64().unwrap_or(0),
                level: l["level"].as_str().unwrap_or("info").to_owned(),
                message: l["message"]
                    .as_str()
                    .or_else(|| l["line"].as_str())?
                    .to_owned(),
            })
        })
        .collect();
    LogsView {
        source: source.to_owned(),
        sources,
        lines,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogNoticeView {
    pub id: String,
    pub time: u64,
    pub source: String,
    pub message: String,
}

pub fn decode_log_notices_view(notices_val: Option<&Value>) -> Vec<LogNoticeView> {
    notices_val
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|n| {
            let id = n["id"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| n["id"].as_u64().map(|v| v.to_string()))?;
            Some(LogNoticeView {
                id,
                time: n["time"].as_u64().unwrap_or(0),
                source: n["source"].as_str().unwrap_or("server").to_owned(),
                message: n["message"].as_str()?.to_owned(),
            })
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TraceSummaryView {
    pub trace_id: String,
    pub name: String,
    pub duration_ms: u64,
    pub status: String,
    pub started_ms: u64,
    pub spans: u64,
    pub errors: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TraceSpanView {
    pub id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub started_ms: u64,
    pub ended_ms: u64,
    pub status: String,
    pub attributes: Vec<(String, String)>,
    pub depth: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WaterfallBar {
    pub span: TraceSpanView,
    pub offset_pct: f64,
    pub width_pct: f64,
    pub duration_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TraceDetailView {
    pub trace_id: String,
    pub spans: Vec<TraceSpanView>,
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MetricPointView {
    pub name: String,
    pub value: f64,
    pub unit: String,
    pub labels: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TracesView {
    pub traces: Vec<TraceSummaryView>,
    pub selected_trace: Option<String>,
    pub selected_detail: Option<TraceDetailView>,
    pub metrics: Vec<MetricPointView>,
}

pub fn decode_traces_result(val: &Value) -> Vec<TraceSummaryView> {
    val["traces"]
        .as_array()
        .or_else(|| val.as_array())
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let errors = t["errors"].as_u64().unwrap_or(0);
            let status = t["status"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| if errors > 0 { "error" } else { "ok" }.to_owned());
            Some(TraceSummaryView {
                trace_id: t["traceId"].as_str()?.to_owned(),
                name: t["name"].as_str().unwrap_or("span").to_owned(),
                duration_ms: t["durationMs"].as_u64().unwrap_or(0),
                status,
                started_ms: t["startedMs"].as_u64().unwrap_or(0),
                spans: t["spans"].as_u64().unwrap_or(1),
                errors,
            })
        })
        .collect()
}

/// Decodes a `p2.traces.getTrace` response into a depth-first ordered span waterfall tree.
pub fn decode_trace_detail(trace_id: &str, val: &Value) -> Option<TraceDetailView> {
    let raw_spans = val["spans"].as_array()?;
    let mut parsed: Vec<TraceSpanView> = raw_spans
        .iter()
        .filter_map(|s| {
            let id = s["id"]
                .as_str()
                .or_else(|| s["spanId"].as_str())?
                .to_owned();
            let parent_id = s["parentId"]
                .as_str()
                .or_else(|| s["parentSpanId"].as_str())
                .filter(|p| !p.is_empty())
                .map(str::to_owned);
            let name = s["name"].as_str().unwrap_or("span").to_owned();
            let started_ms = s["startedMs"]
                .as_u64()
                .or_else(|| s["startMs"].as_u64())
                .unwrap_or(0);
            let ended_ms = s["endedMs"]
                .as_u64()
                .or_else(|| s["endMs"].as_u64())
                .unwrap_or_else(|| started_ms + s["durationMs"].as_u64().unwrap_or(0));
            let status = s["status"]["status"]
                .as_str()
                .or_else(|| s["status"].as_str())
                .unwrap_or("ok")
                .to_owned();
            let mut attributes = Vec::new();
            if let Some(attrs) = s["attributes"].as_object() {
                for (k, v) in attrs {
                    let formatted = v
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string());
                    attributes.push((k.clone(), formatted));
                }
            }
            Some(TraceSpanView {
                id,
                parent_id,
                name,
                started_ms,
                ended_ms,
                status,
                attributes,
                depth: 0,
            })
        })
        .collect();
    parsed.sort_by_key(|s| s.started_ms);

    let ids: HashSet<String> = parsed.iter().map(|s| s.id.clone()).collect();
    let mut children: std::collections::HashMap<String, Vec<usize>> =
        std::collections::HashMap::new();
    let mut roots = Vec::new();
    for (idx, span) in parsed.iter().enumerate() {
        if let Some(ref pid) = span.parent_id
            && ids.contains(pid)
        {
            children.entry(pid.clone()).or_default().push(idx);
        } else {
            roots.push(idx);
        }
    }

    fn visit(
        idx: usize,
        depth: usize,
        parsed: &[TraceSpanView],
        children: &std::collections::HashMap<String, Vec<usize>>,
        ordered: &mut Vec<TraceSpanView>,
    ) {
        let mut s = parsed[idx].clone();
        s.depth = depth;
        let id = s.id.clone();
        ordered.push(s);
        if let Some(kids) = children.get(&id) {
            for &kid in kids {
                visit(kid, depth + 1, parsed, children, ordered);
            }
        }
    }

    let mut ordered = Vec::with_capacity(parsed.len());
    for root in roots {
        visit(root, 0, &parsed, &children, &mut ordered);
    }

    Some(TraceDetailView {
        trace_id: val["traceId"].as_str().unwrap_or(trace_id).to_owned(),
        spans: ordered,
        truncated: val["truncated"].as_bool().unwrap_or(false),
    })
}

/// Computes normalized relative `[0..100]%` waterfall timeline bars for a trace's spans.
pub fn compute_waterfall_bars(detail: &TraceDetailView) -> Vec<WaterfallBar> {
    if detail.spans.is_empty() {
        return Vec::new();
    }
    let min_start = detail.spans.iter().map(|s| s.started_ms).min().unwrap_or(0);
    let max_end = detail
        .spans
        .iter()
        .map(|s| s.ended_ms.max(s.started_ms))
        .max()
        .unwrap_or(min_start);
    let total = ((max_end.saturating_sub(min_start)) as f64).max(1.0);
    detail
        .spans
        .iter()
        .map(|span| {
            let duration_ms = span.ended_ms.saturating_sub(span.started_ms);
            let offset_pct = ((span.started_ms.saturating_sub(min_start) as f64) / total * 100.0)
                .clamp(0.0, 100.0);
            let width_pct =
                ((duration_ms as f64) / total * 100.0).clamp(1.0, (100.0 - offset_pct).max(1.0));
            WaterfallBar {
                span: span.clone(),
                offset_pct,
                width_pct,
                duration_ms,
            }
        })
        .collect()
}

/// Parses `key=value, key2=value2` attribute filters (matching upstream `traces.tsx`).
pub fn parse_trace_attribute_filters(input: &str) -> Result<IndexMap<String, String>, String> {
    let mut out = IndexMap::new();
    for part in input.split(',') {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            return Err(format!("Expected key=value in attribute filter: {trimmed}"));
        };
        let key = k.trim();
        let val = v.trim();
        if key.is_empty() || val.is_empty() {
            return Err(format!("Empty key or value in attribute filter: {trimmed}"));
        }
        out.insert(key.to_owned(), val.to_owned());
    }
    Ok(out)
}

pub fn decode_metrics_result(val: &Value) -> Vec<MetricPointView> {
    val["metrics"]
        .as_array()
        .or_else(|| val.as_array())
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let name = m["name"].as_str()?.to_owned();
            let value = m["value"]
                .as_f64()
                .or_else(|| m["sum"].as_f64())
                .or_else(|| m["count"].as_f64())
                .unwrap_or(0.0);
            let unit = m["unit"].as_str().unwrap_or("").to_owned();
            let mut labels = Vec::new();
            if let Some(attrs) = m["attributes"]
                .as_object()
                .or_else(|| m["labels"].as_object())
            {
                for (k, v) in attrs {
                    labels.push((
                        k.clone(),
                        v.as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| v.to_string()),
                    ));
                }
            }
            Some(MetricPointView {
                name,
                value,
                unit,
                labels,
            })
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceChangeView {
    pub path: String,
    pub status: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceSearchMatch {
    pub path: String,
    pub line: u64,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceReviewComment {
    pub id: String,
    pub path: String,
    pub start_line: u64,
    pub end_line: u64,
    pub quote: String,
    pub text: String,
}

/// Formats draft review comments into the upstream `Review comments:` message for the agent.
pub fn format_workspace_review_message(comments: &[WorkspaceReviewComment]) -> String {
    let mut sorted = comments.to_vec();
    sorted.sort_by(|a, b| a.path.cmp(&b.path).then(a.end_line.cmp(&b.end_line)));
    let mut parts = vec!["Review comments:".to_owned()];
    for comment in sorted {
        let range = if comment.start_line == comment.end_line {
            format!("{}", comment.start_line)
        } else {
            format!("{}-{}", comment.start_line, comment.end_line)
        };
        let quote = comment
            .quote
            .lines()
            .map(|l| format!("> {l}"))
            .collect::<Vec<_>>()
            .join("\n");
        parts.push(format!(
            "\n{}:{range}\n{quote}\n{}",
            comment.path,
            comment.text.trim()
        ));
    }
    parts.join("\n")
}

/// Tree node built from flat workspace paths for collapsible directory navigation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceTreeNode {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub children: Vec<WorkspaceTreeNode>,
}

/// Builds a sorted collapsible directory tree (directories before files, alphabetical).
pub fn build_workspace_tree(files: &[(String, bool)]) -> Vec<WorkspaceTreeNode> {
    fn insert(
        nodes: &mut Vec<WorkspaceTreeNode>,
        segments: &[&str],
        full_path: &str,
        is_dir: bool,
    ) {
        let Some((&first, rest)) = segments.split_first() else {
            return;
        };
        let node_is_dir = !rest.is_empty() || is_dir;
        let node_path = if rest.is_empty() {
            full_path.to_owned()
        } else {
            full_path
                .split('/')
                .take(full_path.split('/').count().saturating_sub(rest.len()))
                .collect::<Vec<_>>()
                .join("/")
        };
        if let Some(existing) = nodes
            .iter_mut()
            .find(|n| n.name == first && n.is_dir == node_is_dir)
        {
            insert(&mut existing.children, rest, full_path, is_dir);
            return;
        }
        let mut created = WorkspaceTreeNode {
            name: first.to_owned(),
            path: node_path,
            is_dir: node_is_dir,
            children: Vec::new(),
        };
        insert(&mut created.children, rest, full_path, is_dir);
        nodes.push(created);
    }

    fn sort_tree(nodes: &mut [WorkspaceTreeNode]) {
        nodes.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.cmp(&b.name)));
        for n in nodes {
            sort_tree(&mut n.children);
        }
    }

    let mut roots = Vec::new();
    for (path, is_dir) in files {
        let trimmed = path.trim_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        let segs: Vec<&str> = trimmed.split('/').filter(|s| !s.is_empty()).collect();
        insert(&mut roots, &segs, trimmed, *is_dir);
    }
    sort_tree(&mut roots);
    roots
}

/// Classifies a workspace file path into rich preview kind (`markdown`, `image`, `svg`, or `code`).
pub fn workspace_preview_kind(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".md") || lower.ends_with(".markdown") {
        "markdown"
    } else if lower.ends_with(".svg") {
        "svg"
    } else if lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".gif")
        || lower.ends_with(".webp")
        || lower.ends_with(".avif")
    {
        "image"
    } else {
        "code"
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceView {
    pub changes: Vec<WorkspaceChangeView>,
    pub files: Vec<(String, bool)>,
    pub selected_path: Option<String>,
    pub selected_content: Option<String>,
    pub selected_before: Option<String>,
    pub search_query: String,
    pub search_matches: Vec<WorkspaceSearchMatch>,
    pub search_truncated: bool,
    pub comments: Vec<WorkspaceReviewComment>,
}

pub fn decode_workspace_changes(val: Option<&Value>) -> Vec<WorkspaceChangeView> {
    val.and_then(|v| v["changes"].as_array().or_else(|| v.as_array()))
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some(WorkspaceChangeView {
                path: c["path"].as_str()?.to_owned(),
                status: c["status"].as_str().unwrap_or("modified").to_owned(),
            })
        })
        .collect()
}

pub fn decode_workspace_search_results(val: &Value) -> (Vec<WorkspaceSearchMatch>, bool) {
    let truncated = val["truncated"].as_bool().unwrap_or(false);
    let matches = val["matches"]
        .as_array()
        .or_else(|| val.as_array())
        .into_iter()
        .flatten()
        .filter_map(|m| {
            Some(WorkspaceSearchMatch {
                path: m["path"].as_str()?.to_owned(),
                line: m["line"].as_u64().unwrap_or(1),
                text: m["text"].as_str().unwrap_or("").to_owned(),
            })
        })
        .collect();
    (matches, truncated)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewItemDescriptor {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub target: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewAnnotationPin {
    pub id: String,
    pub view_id: String,
    pub kind: String,
    pub text: String,
    pub quote: Option<String>,
    pub x_pct: f64,
    pub y_pct: f64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ArrangementNode {
    Leaf {
        tabs: Vec<String>,
        active: Option<String>,
    },
    Split {
        direction: String,
        ratio: u8,
        first: Box<ArrangementNode>,
        second: Box<ArrangementNode>,
    },
}

impl ArrangementNode {
    /// Activates `tab_id` inside the leaf containing it.
    pub fn activate_tab(&mut self, tab_id: &str) -> bool {
        match self {
            Self::Leaf { tabs, active } => {
                if tabs.iter().any(|t| t == tab_id) {
                    *active = Some(tab_id.to_owned());
                    true
                } else {
                    false
                }
            }
            Self::Split { first, second, .. } => {
                first.activate_tab(tab_id) || second.activate_tab(tab_id)
            }
        }
    }

    /// Updates the split ratio (clamped to 15..=85%) at a binary path (`0` = first, `1` = second).
    pub fn resize_at_path(&mut self, path: &[u8], ratio: u8) -> bool {
        let clamped = ratio.clamp(15, 85);
        match (self, path.split_first()) {
            (Self::Split { ratio: r, .. }, None) => {
                *r = clamped;
                true
            }
            (Self::Split { first, second, .. }, Some((&dir, rest))) => {
                if dir == 0 {
                    first.resize_at_path(rest, clamped)
                } else {
                    second.resize_at_path(rest, clamped)
                }
            }
            _ => false,
        }
    }

    /// Splits the leaf containing `tab_id` in `direction` (`"row"` or `"column"`), placing `new_tab` in the new pane.
    pub fn split_with(&mut self, target_tab: &str, new_tab: String, direction: &str) -> bool {
        match self {
            Self::Leaf { tabs, active } => {
                if !tabs.iter().any(|t| t == target_tab) {
                    return false;
                }
                let current_leaf = Self::Leaf {
                    tabs: tabs.clone(),
                    active: active.clone(),
                };
                let new_leaf = Self::Leaf {
                    tabs: vec![new_tab.clone()],
                    active: Some(new_tab),
                };
                *self = Self::Split {
                    direction: direction.to_owned(),
                    ratio: 50,
                    first: Box::new(current_leaf),
                    second: Box::new(new_leaf),
                };
                true
            }
            Self::Split { first, second, .. } => {
                first.split_with(target_tab, new_tab.clone(), direction)
                    || second.split_with(target_tab, new_tab, direction)
            }
        }
    }

    /// Removes `tab_id` from the arrangement, collapsing empty splits cleanly.
    pub fn remove_tab(self, tab_id: &str) -> Option<Self> {
        match self {
            Self::Leaf { mut tabs, active } => {
                tabs.retain(|t| t != tab_id);
                if tabs.is_empty() {
                    return None;
                }
                let next_active = active
                    .filter(|a| tabs.iter().any(|t| t == a))
                    .or_else(|| tabs.first().cloned());
                Some(Self::Leaf {
                    tabs,
                    active: next_active,
                })
            }
            Self::Split {
                direction,
                ratio,
                first,
                second,
            } => match (first.remove_tab(tab_id), second.remove_tab(tab_id)) {
                (Some(a), Some(b)) => Some(Self::Split {
                    direction,
                    ratio,
                    first: Box::new(a),
                    second: Box::new(b),
                }),
                (Some(only), None) | (None, Some(only)) => Some(only),
                (None, None) => None,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ViewsLayoutView {
    pub views: Vec<ViewItemDescriptor>,
    pub arrangement: Option<ArrangementNode>,
    pub inline_id: Option<String>,
    pub annotations: Vec<(String, String)>,
    pub annotation_pins: Vec<ViewAnnotationPin>,
    pub can_edit: bool,
}

impl Default for ViewsLayoutView {
    fn default() -> Self {
        Self {
            views: Vec::new(),
            arrangement: None,
            inline_id: None,
            annotations: Vec::new(),
            annotation_pins: Vec::new(),
            can_edit: true,
        }
    }
}

pub fn decode_views_state(
    views_val: Option<&Value>,
    arrangement_val: Option<&Value>,
    inline_val: Option<&Value>,
    annotations_val: Option<&Value>,
) -> ViewsLayoutView {
    let views = views_val
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| {
            Some(ViewItemDescriptor {
                id: v["id"].as_str()?.to_owned(),
                kind: v["kind"].as_str().unwrap_or("panel").to_owned(),
                title: v["title"].as_str().unwrap_or("").to_owned(),
                target: v["target"]
                    .as_str()
                    .or_else(|| v["item"].as_str())
                    .map(str::to_owned),
            })
        })
        .collect();
    let arrangement = arrangement_val.and_then(|v| serde_json::from_value(v.clone()).ok());
    let inline_id = inline_val.and_then(Value::as_str).map(str::to_owned);
    let mut annotations = Vec::new();
    let mut annotation_pins = Vec::new();
    for a in annotations_val
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(id) = a["id"].as_str() else {
            continue;
        };
        let text = a["note"]
            .as_str()
            .or_else(|| a["text"].as_str())
            .or_else(|| a["quote"].as_str())
            .unwrap_or("")
            .to_owned();
        annotations.push((id.to_owned(), text.clone()));
        let x_pct = a["x"]
            .as_f64()
            .or_else(|| a["strokes"][0][0].as_f64().map(|v| v * 100.0))
            .unwrap_or(50.0)
            .clamp(0.0, 100.0);
        let y_pct = a["y"]
            .as_f64()
            .or_else(|| a["strokes"][0][1].as_f64().map(|v| v * 100.0))
            .unwrap_or(50.0)
            .clamp(0.0, 100.0);
        annotation_pins.push(ViewAnnotationPin {
            id: id.to_owned(),
            view_id: a["view"].as_str().unwrap_or("chat").to_owned(),
            kind: a["kind"].as_str().unwrap_or("comment").to_owned(),
            text,
            quote: a["quote"].as_str().map(str::to_owned),
            x_pct,
            y_pct,
        });
    }
    ViewsLayoutView {
        views,
        arrangement,
        inline_id,
        annotations,
        annotation_pins,
        can_edit: true,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubagentChildView {
    pub session_id: String,
    pub conversation_id: u64,
    pub title: String,
    pub parent_session: String,
    pub status: String,
    pub one_shot: bool,
    pub archived: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubagentsView {
    pub children: Vec<SubagentChildView>,
}

pub fn decode_subagents_view(children_val: Option<&Value>) -> SubagentsView {
    let mut children = Vec::new();
    if let Some(obj) = children_val.and_then(Value::as_object) {
        for (parent, list) in obj {
            for item in list.as_array().into_iter().flatten() {
                if let Some(sid) = item["sessionId"].as_str().or_else(|| item["id"].as_str()) {
                    children.push(SubagentChildView {
                        session_id: sid.to_owned(),
                        conversation_id: item["conversationId"].as_u64().unwrap_or(1),
                        title: item["title"].as_str().unwrap_or(sid).to_owned(),
                        parent_session: parent.clone(),
                        status: item["status"].as_str().unwrap_or("active").to_owned(),
                        one_shot: item["oneShot"].as_bool().unwrap_or(false),
                        archived: item["archived"]
                            .as_bool()
                            .unwrap_or(!item["archivedAt"].is_null()),
                    });
                }
            }
        }
    }
    SubagentsView { children }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatModeView {
    pub enabled: bool,
    pub name: String,
    pub waiting: u64,
    pub can_edit: bool,
}

impl Default for ChatModeView {
    fn default() -> Self {
        Self {
            enabled: false,
            name: String::new(),
            waiting: 0,
            can_edit: true,
        }
    }
}

pub fn decode_chat_mode_view(
    enabled_val: Option<&Value>,
    name_val: Option<&Value>,
    waiting_val: Option<&Value>,
) -> ChatModeView {
    ChatModeView {
        enabled: enabled_val.and_then(Value::as_bool).unwrap_or(false),
        name: name_val.and_then(Value::as_str).unwrap_or("Pi").to_owned(),
        waiting: waiting_val.and_then(Value::as_u64).unwrap_or(0),
        can_edit: true,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FamiliarView {
    pub session_id: Option<String>,
}

pub fn decode_familiar_view(session_val: Option<&Value>) -> FamiliarView {
    FamiliarView {
        session_id: session_val
            .and_then(|v| v.as_str().or_else(|| v["id"].as_str()))
            .map(str::to_owned),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PromptResourceItem {
    pub name: String,
    pub description: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PromptResourcesView {
    pub skills: Vec<PromptResourceItem>,
    pub templates: Vec<PromptResourceItem>,
}

pub fn decode_prompt_resources_view(
    skills_val: Option<&Value>,
    templates_val: Option<&Value>,
) -> PromptResourcesView {
    let parse_items = |val: Option<&Value>| -> Vec<PromptResourceItem> {
        val.and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|item| {
                Some(PromptResourceItem {
                    name: item["name"].as_str()?.to_owned(),
                    description: item["description"].as_str().unwrap_or("").to_owned(),
                })
            })
            .collect()
    };
    PromptResourcesView {
        skills: parse_items(skills_val),
        templates: parse_items(templates_val),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectView {
    pub id: String,
    pub name: String,
    pub path: Option<String>,
    pub archived: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectsView {
    pub projects: Vec<ProjectView>,
    pub assignments: Vec<(String, String)>,
    pub coordinators: IndexMap<String, String>,
    pub opening_coordinators: HashSet<String>,
    pub projects_loaded: bool,
    pub coordinators_loaded: bool,
}

pub fn decode_projects_view(
    projects_val: Option<&Value>,
    sessions_val: Option<&Value>,
) -> ProjectsView {
    let projects = projects_val
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let name = p["name"].as_str().or_else(|| p["id"].as_str())?.to_owned();
            let id = p["id"].as_str().unwrap_or(&name).to_owned();
            let path = p["path"]
                .as_str()
                .or_else(|| {
                    p["places"]
                        .as_array()
                        .and_then(|arr| arr.first())
                        .and_then(|place| place["path"].as_str())
                })
                .map(str::to_owned);
            Some(ProjectView {
                id,
                name,
                path,
                archived: !p["archivedAt"].is_null(),
            })
        })
        .collect();
    let mut assignments = Vec::new();
    if let Some(obj) = sessions_val.and_then(Value::as_object) {
        for (sid, pid) in obj {
            if let Some(project) = pid.as_str() {
                assignments.push((sid.clone(), project.to_owned()));
            }
        }
    }
    ProjectsView {
        projects,
        assignments,
        coordinators: IndexMap::new(),
        opening_coordinators: HashSet::new(),
        projects_loaded: projects_val.is_some(),
        coordinators_loaded: false,
    }
}

/// Decodes `p2.project-coordinators` `sessions` state (`record(str())`: project name -> coordinator session ID).
pub fn decode_project_coordinators_view(val: Option<&Value>) -> IndexMap<String, String> {
    let mut out = IndexMap::new();
    if let Some(obj) = val.and_then(Value::as_object) {
        for (project, session) in obj {
            if let Some(sid) = session.as_str() {
                out.insert(project.clone(), sid.to_owned());
            }
        }
    }
    out
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RollupView {
    pub key: String,
    pub name: String,
    pub session_ids: Vec<String>,
}

pub fn decode_rollups_view(val: Option<&Value>) -> Vec<RollupView> {
    val.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| {
            Some(RollupView {
                key: r["key"].as_str()?.to_owned(),
                name: r["name"].as_str().unwrap_or("").to_owned(),
                session_ids: r["sessions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect(),
            })
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionMetricsView {
    pub clients: usize,
    pub total_cost: f64,
    pub context_used: Option<u64>,
    pub context_limit: Option<u64>,
    pub cache_hit_rate: Option<f64>,
}

pub fn decode_session_metrics_view(
    clients_val: Option<&Value>,
    usage_val: Option<&Value>,
) -> SessionMetricsView {
    let clients = clients_val
        .and_then(|v| {
            v.as_u64()
                .map(|n| n as usize)
                .or_else(|| v.as_array().map(Vec::len))
        })
        .unwrap_or(0);
    let total_cost = usage_val
        .and_then(|u| u["cost"]["total"].as_f64().or_else(|| u["cost"].as_f64()))
        .unwrap_or(0.0);
    let context_used = usage_val.and_then(|u| u["contextUsed"].as_u64());
    let context_limit = usage_val.and_then(|u| u["contextLimit"].as_u64());
    let cache_hit_rate = usage_val.and_then(|u| {
        let input = u["input"].as_f64().unwrap_or(0.0);
        let read = u["cacheRead"].as_f64().unwrap_or(0.0);
        let write = u["cacheWrite"].as_f64().unwrap_or(0.0);
        let denom = input + read + write;
        (denom > 0.0).then_some(read / denom)
    });
    SessionMetricsView {
        clients,
        total_cost,
        context_used,
        context_limit,
        cache_hit_rate,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchHitView {
    pub session_id: String,
    pub title: String,
    pub snippet: String,
}

pub fn decode_search_results(val: &Value) -> Vec<SearchHitView> {
    val["results"]
        .as_array()
        .or_else(|| val.as_array())
        .into_iter()
        .flatten()
        .filter_map(|h| {
            Some(SearchHitView {
                session_id: h["sessionId"]
                    .as_str()
                    .or_else(|| h["session"].as_str())?
                    .to_owned(),
                title: h["title"].as_str().unwrap_or("").to_owned(),
                snippet: h["snippet"].as_str().unwrap_or("").to_owned(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn decoders_parse_wave_1_6c_plugin_states() {
        let login = decode_login_view(
            Some(
                &json!([{"id":"anthropic","name":"Anthropic","signedIn":"oauth","loginMethods":[{"type":"oauth","label":"Sign in"}]}]),
            ),
            None,
        );
        assert_eq!(login.providers[0].signed_in.as_deref(), Some("oauth"));

        let ports = decode_ports_view(
            Some(&json!([{"id":"f1","port":3000,"name":"web","public":true,"url":"https://x"}])),
            Some(&json!("https://radius.example")),
        );
        assert_eq!(ports.forwards[0].port, 3000);
        assert!(ports.forwards[0].public);

        let sub = decode_subagents_view(Some(&json!({
            "parent-1": [{"sessionId":"child-1","title":"Worker","status":"running"}]
        })));
        assert_eq!(sub.children.len(), 1);
        assert_eq!(sub.children[0].session_id, "child-1");

        let mode =
            decode_chat_mode_view(Some(&json!(true)), Some(&json!("Clotho")), Some(&json!(2)));
        assert!(mode.enabled);
        assert_eq!(mode.name, "Clotho");
        assert_eq!(mode.waiting, 2);

        let metrics = decode_session_metrics_view(
            Some(&json!(3)),
            Some(
                &json!({"cost":{"total":1.25},"input":100,"cacheRead":300,"cacheWrite":0,"contextUsed":5000,"contextLimit":200000}),
            ),
        );
        assert_eq!(metrics.clients, 3);
        assert!((metrics.total_cost - 1.25).abs() < f64::EPSILON);
        assert_eq!(metrics.cache_hit_rate, Some(0.75));
    }

    #[test]
    fn workspace_tree_search_and_review_comments_work() {
        let tree = build_workspace_tree(&[
            ("README.md".into(), false),
            ("src/ui/views.rs".into(), false),
            ("src/lib.rs".into(), false),
        ]);
        assert_eq!(tree.len(), 2);
        assert!(tree[0].is_dir && tree[0].name == "src");
        assert!(!tree[1].is_dir && tree[1].name == "README.md");
        assert_eq!(tree[0].children[0].name, "ui");
        assert_eq!(tree[0].children[1].name, "lib.rs");

        let (hits, truncated) = decode_workspace_search_results(&json!({
            "matches": [{"path": "src/lib.rs", "line": 42, "text": "pub fn mount()"}],
            "truncated": true
        }));
        assert!(truncated);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "src/lib.rs");
        assert_eq!(hits[0].line, 42);

        let msg = format_workspace_review_message(&[
            WorkspaceReviewComment {
                id: "2".into(),
                path: "b.rs".into(),
                start_line: 10,
                end_line: 12,
                quote: "let x = 1;\nlet y = 2;".into(),
                text: "Combine these".into(),
            },
            WorkspaceReviewComment {
                id: "1".into(),
                path: "a.rs".into(),
                start_line: 4,
                end_line: 4,
                quote: "todo!()".into(),
                text: "Handle error".into(),
            },
        ]);
        assert!(msg.starts_with("Review comments:"));
        let a_pos = msg.find("a.rs:4").unwrap_or(usize::MAX);
        let b_pos = msg.find("b.rs:10-12").unwrap_or(0);
        assert!(a_pos < b_pos);
        assert_eq!(workspace_preview_kind("docs/README.md"), "markdown");
        assert_eq!(workspace_preview_kind("icon.svg"), "svg");
        assert_eq!(workspace_preview_kind("shot.png"), "image");
        assert_eq!(workspace_preview_kind("main.rs"), "code");
    }

    #[test]
    fn views_split_layout_mutations_and_annotation_pins() {
        let mut root = ArrangementNode::Leaf {
            tabs: vec!["chat".into(), "art-1".into()],
            active: Some("chat".into()),
        };
        assert!(root.activate_tab("art-1"));
        assert!(root.split_with("art-1", "term-1".into(), "row"));
        assert!(root.resize_at_path(&[], 95)); // clamped to 85
        match &root {
            ArrangementNode::Split {
                ratio, direction, ..
            } => {
                assert_eq!(*ratio, 85);
                assert_eq!(direction, "row");
            }
            ArrangementNode::Leaf { .. } => unreachable!("expected split"),
        }
        let collapsed = root.remove_tab("term-1");
        assert!(matches!(collapsed, Some(ArrangementNode::Leaf { .. })));

        let decoded = decode_views_state(
            Some(&json!([{"id": "v1", "kind": "html", "title": "Chart", "item": "c1"}])),
            None,
            None,
            Some(
                &json!([{"id": "a1", "view": "v1", "kind": "comment", "note": "Fix axis", "x": 35.0, "y": 60.0}]),
            ),
        );
        assert_eq!(decoded.annotation_pins.len(), 1);
        assert_eq!(decoded.annotation_pins[0].view_id, "v1");
        assert_eq!(decoded.annotation_pins[0].x_pct, 35.0);
        assert_eq!(decoded.annotation_pins[0].y_pct, 60.0);
    }

    #[test]
    fn envs_discord_and_telemetry_structured_decoders() {
        let ssh_cfg = EnvSaveConfig {
            name: "gpu".into(),
            kind: "ssh".into(),
            host: "gpu.internal".into(),
            port: Some(2222),
            user: Some("dev".into()),
            identity_file: Some("~/.ssh/id_ed25519".into()),
            proxy: Some("bastion".into()),
            ..Default::default()
        };
        let ssh_args = ssh_cfg.to_save_args();
        assert_eq!(ssh_args["config"]["type"], "ssh");
        assert_eq!(ssh_args["config"]["port"], 2222);
        assert_eq!(ssh_args["config"]["proxy"], "bastion");

        let sb_cfg = EnvSaveConfig {
            name: "sb1".into(),
            kind: "gondolin".into(),
            host: "gpu".into(),
            image: Some("ubuntu:24".into()),
            mounts: vec![SandboxMountView {
                host: "~/code".into(),
                guest: "/work".into(),
                readonly: true,
            }],
            allow_hosts: vec!["api.github.com".into()],
            cpus: Some(4),
            memory_mb: Some(4096),
            disk_gb: Some(64),
            ..Default::default()
        };
        let sb_args = sb_cfg.to_save_args();
        assert_eq!(sb_args["config"]["type"], "gondolin");
        assert_eq!(sb_args["config"]["cpus"], 4);
        assert_eq!(sb_args["config"]["diskGb"], 64);

        let secrets = decode_sandbox_secrets(&json!([{
            "name": "GH_TOKEN",
            "hosts": ["api.github.com"],
            "setAt": 1700000000
        }]));
        assert_eq!(secrets.len(), 1);
        assert_eq!(secrets[0].name, "GH_TOKEN");

        let (dir_path, dir_entries) = decode_env_directory(&json!({
            "path": "/home/dev",
            "entries": [{"name": "projects", "isDir": true}]
        }));
        assert_eq!(dir_path, "/home/dev");
        assert_eq!(dir_entries, vec![("projects".to_owned(), true)]);

        let discord = decode_discord_view(
            Some(&json!([{
                "id": "b1",
                "status": {
                    "state": "connected",
                    "user": "PiBot",
                    "avatarUrl": "av1",
                    "inviteUrl": "https://discord.com/oauth2/authorize",
                    "guilds": [{"id": "g1", "name": "Ops", "channels": [{"id": "c1", "name": "general"}]}]
                }
            }])),
            Some(&json!([{
                "session": "s1",
                "botId": "b1",
                "guildId": "g1",
                "channelId": "c1",
                "lock": true,
                "sandbox": true,
                "wake": "anyone"
            }])),
        );
        assert_eq!(discord.bots[0].guilds[0].channels[0].name, "general");
        assert!(discord.bots[0].invite_url.is_some());
        assert!(discord.bindings[0].lock && discord.bindings[0].sandbox);
        assert_eq!(discord.bindings[0].wake, "anyone");

        let detail = decode_trace_detail(
            "t1",
            &json!({
                "traceId": "t1",
                "spans": [
                    {"id": "s1", "name": "root", "startedMs": 100, "endedMs": 200, "status": {"status": "ok"}},
                    {"id": "s2", "parentId": "s1", "name": "child", "startedMs": 120, "endedMs": 170, "status": {"status": "error"}}
                ]
            }),
        );
        let detail = detail.as_ref();
        assert!(detail.is_some());
        if let Some(d) = detail {
            let bars = compute_waterfall_bars(d);
            assert_eq!(bars.len(), 2);
            assert_eq!(bars[0].span.depth, 0);
            assert_eq!(bars[1].span.depth, 1);
            assert!((bars[1].offset_pct - 20.0).abs() < 0.01);
            assert!((bars[1].width_pct - 50.0).abs() < 0.01);
        }
        assert!(parse_trace_attribute_filters("host=worker, env=prod").is_ok());
        assert!(parse_trace_attribute_filters("broken_filter").is_err());

        let metrics = decode_metrics_result(&json!({
            "metrics": [{"name": "rpc.latency", "value": 12.5, "unit": "ms"}]
        }));
        assert_eq!(metrics.len(), 1);
        assert_eq!(metrics[0].name, "rpc.latency");
    }
}
