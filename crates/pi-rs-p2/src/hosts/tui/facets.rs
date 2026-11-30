//! Interactive facet helpers and `PanelAction` dispatch queue shared across the ~20 built-in plugin facets.

use super::view::View;
use pi_rs_p2_tui::{
    ThemeRef, builtin_keybindings,
    components::{
        PanelContent, RenderDiffOptions, ScopedModelsSelectorComponent, SecretInput,
        SelectorContext, SelectorKeys, SelectorModel, TreeRole, TreeSelectorComponent,
        TreeSelectorNode, UserMessageItem, UserMessageSelectorComponent, render_diff,
    },
    line_text,
};
use pi_rs_tui::{Component, Focusable, keys::matches_key_data, truncate_to_width};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::Rc,
    sync::{Arc, Mutex},
};

#[derive(Debug, Clone)]
pub(super) enum PanelAction {
    SwitchSession(String),
    ArchiveSession(String),
    RestoreSession(String),
    PinSession {
        id: String,
        pinned: bool,
    },
    RenameSession {
        id: String,
        title: String,
    },
    RelocateSession {
        session: String,
        env: Option<String>,
        cwd: String,
    },
    ConfigureChat(Value),
    SetDefaultModel {
        provider: String,
        model_id: String,
    },
    SetEnabledModels(Vec<String>),
    TreeNavigate(u64),
    TreeRename {
        conversation: u64,
        label: String,
    },
    AttachLocalFile(String),
    SetReplyTo {
        entry_id: u64,
        name: String,
    },
    OpenLoginPrompt,
    SubmitLoginAnswer {
        attempt_id: String,
        prompt_id: String,
        value: String,
        secret: bool,
    },
    DevRestart,
    CallContract {
        contract: String,
        method: String,
        args: Value,
    },
    SwitchTheme(String),
    OpenTextOverlay {
        title: String,
        lines: Vec<String>,
    },
    OpenDiffOverlay {
        title: String,
        path: String,
        diff: String,
    },
    OpenBrowser(String),
    CopyText(String),
    Flash(String),
    CloseOverlay,
}

pub(super) type ActionQueue = std::sync::Arc<std::sync::Mutex<VecDeque<PanelAction>>>;

pub(super) fn push_action(queue: &ActionQueue, action: PanelAction) {
    queue
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push_back(action);
}

pub(super) struct PanelKeys;
impl SelectorKeys for PanelKeys {
    fn matches(&self, data: &str, id: &str) -> bool {
        if pi_rs_tui::get_keybindings().matches(data, id) {
            return true;
        }
        match id {
            "app.session.toggleArchived" => return matches_key_data(data, "ctrl+a"),
            "p2.session.pin" => return matches_key_data(data, "alt+p"),
            _ => {}
        }
        let builtins = builtin_keybindings(super::wsl::current_key_platform());
        builtins.get(id).is_some_and(|def| {
            def.default_keys
                .as_slice()
                .iter()
                .any(|k| matches_key_data(data, k))
        })
    }
}

pub(super) struct PanelRenderCtx(pub(super) ThemeRef);
impl pi_rs_p2_tui::RenderContext for PanelRenderCtx {
    fn theme(&self) -> &ThemeRef {
        &self.0
    }
    fn key_text(&self, id: &str) -> String {
        match id {
            "p2.panel.focus" => "F2".into(),
            "tui.select.cancel" => "Esc".into(),
            "tui.select.confirm" | "tui.input.submit" => "Enter".into(),
            "app.tools.expand" => "ctrl+o".into(),
            "app.message.copy" => "ctrl+x".into(),
            "app.models.save" | "app.session.toggleSort" => "ctrl+s".into(),
            "app.tree.editLabel" => "shift+l".into(),
            "app.session.toggleNamedFilter" => "ctrl+n".into(),
            "app.session.toggleArchived" => "ctrl+a".into(),
            "app.session.togglePath" => "ctrl+p".into(),
            "app.session.rename" => "ctrl+r".into(),
            "app.session.delete" => "ctrl+d".into(),
            "p2.session.pin" => "alt+p".into(),
            _ => String::new(),
        }
    }
    fn request_render(&self) {}
}

pub(super) fn selector_ctx(theme: &ThemeRef) -> SelectorContext {
    SelectorContext::new(Box::new(PanelRenderCtx(theme.clone())), Box::new(PanelKeys))
}

#[derive(Clone)]
pub(super) struct InteractiveRow {
    pub(super) display: String,
    pub(super) on_enter: Option<PanelAction>,
    pub(super) shortcuts: Vec<(String, PanelAction)>,
}

/// Interactive list `PanelContent` supporting `j`/`k` (and `n`/`p`), `Enter`, and custom shortcut keys.
pub(super) struct InteractiveListPanel {
    header: Vec<String>,
    rows: Vec<InteractiveRow>,
    footer: Vec<String>,
    selected: Rc<RefCell<usize>>,
    actions: ActionQueue,
    theme: ThemeRef,
}

impl InteractiveListPanel {
    pub(super) fn new(
        header: Vec<String>,
        rows: Vec<InteractiveRow>,
        footer: Vec<String>,
        selected: Rc<RefCell<usize>>,
        actions: ActionQueue,
        theme: ThemeRef,
    ) -> Self {
        let clamped = (*selected.borrow()).min(rows.len().saturating_sub(1));
        *selected.borrow_mut() = clamped;
        Self {
            header,
            rows,
            footer,
            selected,
            actions,
            theme,
        }
    }
}

impl Component for InteractiveListPanel {
    fn render(&self, width: usize) -> Vec<String> {
        let theme = self.theme.current();
        let mut out = Vec::new();
        for line in &self.header {
            out.push(truncate_to_width(line, width, true));
        }
        let sel = *self.selected.borrow();
        for (idx, row) in self.rows.iter().enumerate() {
            let prefix = if idx == sel && row.on_enter.is_some() {
                theme.fg("accent", "› ")
            } else {
                "  ".to_string()
            };
            out.push(truncate_to_width(
                &format!("{prefix}{}", row.display),
                width,
                true,
            ));
        }
        for line in &self.footer {
            out.push(truncate_to_width(line, width, true));
        }
        out
    }

    fn handle_input(&mut self, data: &str) {
        let keys = pi_rs_tui::get_keybindings();
        let matches = |k: &str| pi_rs_tui::keys::matches_key_data(data, k);
        if data == "j" || data == "n" || matches("tab") {
            let len = self.rows.len();
            if len > 0 {
                let mut sel = self.selected.borrow_mut();
                *sel = (*sel + 1) % len;
            }
            return;
        }
        if data == "k" || data == "p" || matches("shift+tab") {
            let len = self.rows.len();
            if len > 0 {
                let mut sel = self.selected.borrow_mut();
                *sel = if *sel == 0 { len - 1 } else { *sel - 1 };
            }
            return;
        }
        let sel = *self.selected.borrow();
        let Some(row) = self.rows.get(sel) else {
            return;
        };
        if keys.matches(data, "tui.select.confirm") {
            if let Some(action) = &row.on_enter {
                push_action(&self.actions, action.clone());
            }
            return;
        }
        for (key, action) in &row.shortcuts {
            if matches(key) {
                push_action(&self.actions, action.clone());
                return;
            }
        }
    }
}

impl PanelContent for InteractiveListPanel {}

pub(super) struct FramedOverlay {
    title: String,
    inner: Box<dyn Component>,
    theme: ThemeRef,
    focused: bool,
}

impl FramedOverlay {
    pub(super) fn new(
        title: impl Into<String>,
        inner: Box<dyn Component>,
        theme: ThemeRef,
    ) -> Self {
        Self {
            title: title.into(),
            inner,
            theme,
            focused: true,
        }
    }
}

impl Component for FramedOverlay {
    fn render(&self, width: usize) -> Vec<String> {
        let theme = self.theme.current();
        let rule = theme.fg("border", &"─".repeat(width.max(1)));
        let mut out = vec![
            rule.clone(),
            truncate_to_width(&theme.fg("accent", &self.title), width, true),
        ];
        for line in self.inner.render(width) {
            out.push(truncate_to_width(&line, width, true));
        }
        out.push(truncate_to_width(
            &theme.fg("dim", "↑↓ navigate · Enter confirm · Esc close"),
            width,
            true,
        ));
        out.push(rule);
        out
    }

    fn handle_input(&mut self, data: &str) {
        self.inner.handle_input(data);
    }

    fn as_focusable(&mut self) -> Option<&mut dyn Focusable> {
        Some(self)
    }

    fn invalidate(&mut self) {
        self.inner.invalidate();
    }
}

impl Focusable for FramedOverlay {
    fn is_focused(&self) -> bool {
        self.focused
    }
    fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
        if let Some(f) = self.inner.as_focusable() {
            f.set_focused(focused);
        }
    }
}

pub(super) fn make_tree_overlay(
    view: &View,
    theme: &ThemeRef,
    actions: &ActionQueue,
) -> Option<FramedOverlay> {
    let tree = view.tree_data.as_ref()?;
    let current = tree["current"].as_u64().map(|c| c as u32);
    let nodes: Vec<TreeSelectorNode> = tree["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| {
            let entry = n["entry"].as_u64()? as u32;
            let parent = n["parent"].as_u64().map(|p| p as u32);
            let conv = n["conversation"].as_u64().unwrap_or(entry as u64) as u32;
            let role = match n["role"].as_str().unwrap_or("user") {
                "assistant" => TreeRole::Assistant,
                _ => TreeRole::User,
            };
            let text = line_text(n["text"].as_str().unwrap_or(""));
            Some(TreeSelectorNode {
                entry,
                parent,
                conversation: conv,
                role,
                text,
            })
        })
        .collect();
    if nodes.is_empty() {
        return None;
    }
    let mut labels = HashMap::new();
    for branch in tree["branches"].as_array().into_iter().flatten() {
        if let (Some(conv), Some(label)) = (
            branch["conversation"].as_u64(),
            branch["label"].as_str().filter(|s| !s.is_empty()),
        ) {
            labels.insert(conv as u32, label.to_owned());
        }
    }
    let select_q = actions.clone();
    let rename_q = actions.clone();
    let cancel_q = actions.clone();
    let tree_comp = TreeSelectorComponent::new(
        selector_ctx(theme),
        nodes,
        move |entry| {
            push_action(&select_q, PanelAction::TreeNavigate(entry as u64));
            push_action(&select_q, PanelAction::CloseOverlay);
        },
        |_| {},
        move || {
            push_action(&cancel_q, PanelAction::CloseOverlay);
        },
        current,
    )
    .with_labels(labels)
    .with_on_rename_conversation(move |conversation, label| {
        push_action(
            &rename_q,
            PanelAction::TreeRename {
                conversation: conversation as u64,
                label,
            },
        );
    });
    Some(FramedOverlay::new(
        "Conversation Tree (Shift+L rename branch)",
        Box::new(tree_comp),
        theme.clone(),
    ))
}

pub(super) fn make_fork_overlay(
    view: &View,
    theme: &ThemeRef,
    actions: &ActionQueue,
) -> Option<FramedOverlay> {
    let msgs: Vec<UserMessageItem> = view
        .user_messages()
        .into_iter()
        .map(|(id, text)| UserMessageItem { id, text })
        .collect();
    if msgs.is_empty() {
        return None;
    }
    let session = view.destination().map(|(s, _)| s.clone())?;
    let on_select_q = actions.clone();
    let on_cancel_q = actions.clone();
    let comp = UserMessageSelectorComponent::new(
        selector_ctx(theme),
        msgs,
        move |entry_id| {
            push_action(
                &on_select_q,
                PanelAction::CallContract {
                    contract: "p2.sessions".into(),
                    method: "fork".into(),
                    args: json!({ "session": session, "entryId": entry_id }),
                },
            );
            push_action(&on_select_q, PanelAction::CloseOverlay);
        },
        move || {
            push_action(&on_cancel_q, PanelAction::CloseOverlay);
        },
        None,
    );
    Some(FramedOverlay::new(
        "Fork from message",
        Box::new(comp),
        theme.clone(),
    ))
}

pub(super) fn make_diff_overlay(
    title: String,
    path: String,
    diff: &str,
    theme: &ThemeRef,
    actions: ActionQueue,
) -> pi_rs_p2_tui::TextOverlay {
    let rendered = render_diff(
        diff,
        &theme.current(),
        RenderDiffOptions {
            file_path: Some(path),
        },
    );
    let lines: Vec<String> = rendered.lines().map(str::to_owned).collect();
    pi_rs_p2_tui::TextOverlay::new(
        Box::new(PanelRenderCtx(theme.clone())),
        title,
        lines,
        move || {
            push_action(&actions, PanelAction::CloseOverlay);
        },
    )
}

pub(super) fn make_scoped_models_overlay(
    view: &View,
    theme: &ThemeRef,
    actions: &ActionQueue,
) -> FramedOverlay {
    let models: Vec<SelectorModel> = view
        .models_list
        .iter()
        .map(|m| SelectorModel {
            provider: m["provider"].as_str().unwrap_or("unknown").to_string(),
            model_id: m["id"]
                .as_str()
                .or_else(|| m["modelId"].as_str())
                .unwrap_or("unknown")
                .to_string(),
            name: m["name"].as_str().unwrap_or_default().to_string(),
        })
        .collect();
    let mut enabled: Vec<(String, String)> = view
        .scoped_models
        .iter()
        .filter_map(|m| {
            Some((
                m["provider"].as_str()?.to_string(),
                m["modelId"].as_str()?.to_string(),
            ))
        })
        .collect();
    if enabled.is_empty() {
        enabled = view
            .enabled_models
            .iter()
            .filter_map(|m| {
                if let Some(pattern) = m.as_str() {
                    let (p, id) = pattern.split_once('/')?;
                    Some((p.to_owned(), id.to_owned()))
                } else {
                    Some((
                        m["provider"].as_str()?.to_string(),
                        m["modelId"].as_str()?.to_string(),
                    ))
                }
            })
            .collect();
    }
    let save_q = actions.clone();
    let cancel_q = actions.clone();
    let comp = ScopedModelsSelectorComponent::new(selector_ctx(theme), models, enabled)
        .with_on_save(move |patterns| {
            push_action(&save_q, PanelAction::SetEnabledModels(patterns));
            push_action(&save_q, PanelAction::CloseOverlay);
        })
        .with_on_cancel(move || {
            push_action(&cancel_q, PanelAction::CloseOverlay);
        });
    FramedOverlay::new(
        "Scoped Models (Enter/Space toggle · Ctrl+S save)",
        Box::new(comp),
        theme.clone(),
    )
}

const PASTE_START: &str = "\x1b[200~";
const PASTE_END: &str = "\x1b[201~";
const MANUAL_CODE_HELP: &str = "Complete sign-in in your browser, then paste the authorization code or final redirect URL here.";

#[derive(Clone, Debug)]
pub(super) struct LoginPromptOption {
    pub(super) id: String,
    pub(super) label: String,
    pub(super) description: Option<String>,
}

#[derive(Clone, Debug)]
pub(super) enum LoginPromptKind {
    Secret,
    Text,
    ManualCode,
    Select(Vec<LoginPromptOption>),
}

#[derive(Clone, Debug)]
pub(super) struct LoginPromptSpec {
    pub(super) provider_name: String,
    pub(super) attempt_id: String,
    pub(super) prompt_id: String,
    pub(super) kind: LoginPromptKind,
    pub(super) message: String,
    pub(super) placeholder: Option<String>,
    pub(super) notices: Vec<String>,
    pub(super) auth_url: Option<String>,
}

pub(super) struct LoginPromptOverlay {
    spec: LoginPromptSpec,
    secret_input: SecretInput,
    plain_value: String,
    pasting: bool,
    selected_option: usize,
    actions: ActionQueue,
    theme: ThemeRef,
    focused: bool,
}

impl LoginPromptOverlay {
    pub(super) fn new(spec: LoginPromptSpec, theme: &ThemeRef, actions: ActionQueue) -> Self {
        let submit_q = actions.clone();
        let attempt_id = spec.attempt_id.clone();
        let prompt_id = spec.prompt_id.clone();
        let secret_input = SecretInput::new(selector_ctx(theme)).with_on_submit(move |value| {
            push_action(
                &submit_q,
                PanelAction::SubmitLoginAnswer {
                    attempt_id: attempt_id.clone(),
                    prompt_id: prompt_id.clone(),
                    value,
                    secret: true,
                },
            );
            push_action(&submit_q, PanelAction::CloseOverlay);
        });
        Self {
            spec,
            secret_input,
            plain_value: String::new(),
            pasting: false,
            selected_option: 0,
            actions,
            theme: theme.clone(),
            focused: true,
        }
    }

    fn append_plain(&mut self, text: &str) {
        for ch in text.chars() {
            if !ch.is_control() && self.plain_value.len() < 16_384 {
                self.plain_value.push(ch);
            }
        }
    }

    fn submit_plain(&mut self, value: String) {
        push_action(
            &self.actions,
            PanelAction::SubmitLoginAnswer {
                attempt_id: self.spec.attempt_id.clone(),
                prompt_id: self.spec.prompt_id.clone(),
                value,
                secret: false,
            },
        );
        push_action(&self.actions, PanelAction::CloseOverlay);
    }
}

impl Component for LoginPromptOverlay {
    fn render(&self, width: usize) -> Vec<String> {
        let theme = self.theme.current();
        let width = width.max(1);
        let rule = theme.fg("border", &"─".repeat(width));
        let mut lines = vec![
            rule.clone(),
            truncate_to_width(
                &theme.fg(
                    "accent",
                    &theme.bold(&format!("Login to {}", line_text(&self.spec.provider_name))),
                ),
                width,
                true,
            ),
            String::new(),
        ];
        for notice in &self.spec.notices {
            lines.push(truncate_to_width(
                &format!(" {}", line_text(notice)),
                width,
                true,
            ));
        }
        if !self.spec.notices.is_empty() {
            lines.push(String::new());
        }
        lines.push(truncate_to_width(
            &format!(" {}", line_text(&self.spec.message)),
            width,
            true,
        ));
        if matches!(self.spec.kind, LoginPromptKind::ManualCode) {
            lines.push(truncate_to_width(
                &theme.fg("dim", &format!(" {MANUAL_CODE_HELP}")),
                width,
                true,
            ));
        }
        if let Some(placeholder) = &self.spec.placeholder {
            lines.push(truncate_to_width(
                &theme.fg("dim", &format!(" e.g., {}", line_text(placeholder))),
                width,
                true,
            ));
        }
        match &self.spec.kind {
            LoginPromptKind::Secret => {
                for l in self.secret_input.render(width.saturating_sub(1).max(1)) {
                    lines.push(truncate_to_width(&format!(" {l}"), width, true));
                }
                lines.push(truncate_to_width(
                    &theme.fg("dim", " Hidden as you type; never shown again"),
                    width,
                    true,
                ));
            }
            LoginPromptKind::Text | LoginPromptKind::ManualCode => {
                lines.push(truncate_to_width(
                    &format!(" > {}", line_text(&self.plain_value)),
                    width,
                    true,
                ));
            }
            LoginPromptKind::Select(options) => {
                for (idx, opt) in options.iter().enumerate() {
                    let prefix = if idx == self.selected_option {
                        theme.fg("accent", " › ")
                    } else {
                        "   ".to_owned()
                    };
                    let desc = opt
                        .description
                        .as_deref()
                        .map(|d| format!("  {}", theme.fg("dim", &line_text(d))))
                        .unwrap_or_default();
                    lines.push(truncate_to_width(
                        &format!("{prefix}{}{desc}", line_text(&opt.label)),
                        width,
                        true,
                    ));
                }
            }
        }
        let mut hints = vec!["Enter submit"];
        if self.spec.auth_url.is_some() {
            hints.push("Ctrl+O open URL");
            hints.push("Ctrl+X copy URL");
        }
        hints.push("Esc cancel");
        lines.push(String::new());
        lines.push(truncate_to_width(
            &theme.fg("dim", &format!(" {}", hints.join(" · "))),
            width,
            true,
        ));
        lines.push(rule);
        lines
    }

    fn handle_input(&mut self, data: &str) {
        let keys = PanelKeys;
        if keys.matches(data, "tui.select.cancel") {
            push_action(
                &self.actions,
                PanelAction::CallContract {
                    contract: "p2.provider-login".into(),
                    method: "cancel".into(),
                    args: json!({ "attemptId": self.spec.attempt_id }),
                },
            );
            push_action(&self.actions, PanelAction::CloseOverlay);
            return;
        }
        if keys.matches(data, "app.tools.expand")
            && let Some(url) = &self.spec.auth_url
        {
            push_action(&self.actions, PanelAction::OpenBrowser(url.clone()));
            return;
        }
        if keys.matches(data, "app.message.copy")
            && let Some(url) = &self.spec.auth_url
        {
            push_action(&self.actions, PanelAction::CopyText(url.clone()));
            push_action(
                &self.actions,
                PanelAction::Flash("Copied sign-in URL".into()),
            );
            return;
        }
        match &self.spec.kind {
            LoginPromptKind::Secret => {
                self.secret_input.handle_input(data);
            }
            LoginPromptKind::Select(options) => {
                if keys.matches(data, "tui.select.up") {
                    if self.selected_option > 0 {
                        self.selected_option -= 1;
                    }
                } else if keys.matches(data, "tui.select.down") {
                    if self.selected_option + 1 < options.len() {
                        self.selected_option += 1;
                    }
                } else if (keys.matches(data, "tui.select.confirm") || data == "\r" || data == "\n")
                    && let Some(opt) = options.get(self.selected_option)
                {
                    let id = opt.id.clone();
                    self.submit_plain(id);
                }
            }
            LoginPromptKind::Text | LoginPromptKind::ManualCode => {
                let mut chunk = data.to_owned();
                if chunk.contains(PASTE_START) {
                    self.pasting = true;
                    chunk = chunk.replace(PASTE_START, "");
                }
                if self.pasting {
                    if let Some(end) = chunk.find(PASTE_END) {
                        self.append_plain(&chunk[..end]);
                        self.pasting = false;
                    } else {
                        self.append_plain(&chunk);
                    }
                    return;
                }
                if keys.matches(data, "tui.input.submit") || data == "\r" || data == "\n" {
                    let val = std::mem::take(&mut self.plain_value);
                    self.submit_plain(val);
                } else if keys.matches(data, "tui.editor.deleteCharBackward")
                    || data == "\x7f"
                    || data == "\x08"
                {
                    self.plain_value.pop();
                } else if keys.matches(data, "tui.editor.deleteToLineStart") {
                    self.plain_value.clear();
                } else if !data.starts_with('\x1b') && !data.chars().any(char::is_control) {
                    self.append_plain(data);
                }
            }
        }
    }

    fn as_focusable(&mut self) -> Option<&mut dyn Focusable> {
        Some(self)
    }

    fn invalidate(&mut self) {}
}

impl Focusable for LoginPromptOverlay {
    fn is_focused(&self) -> bool {
        self.focused
    }
    fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
        self.secret_input.set_focused(focused);
    }
}

pub(super) fn extract_login_prompt(view: &View) -> Option<LoginPromptSpec> {
    let login = view.dynamic_state("p2.provider-login", "login")?;
    if login.is_null() || login["status"].as_str() != Some("working") {
        return None;
    }
    let prompt = login.get("prompt").filter(|p| p.is_object())?;
    let attempt_id = login["attemptId"].as_str()?.to_owned();
    let provider_id = login["providerId"].as_str().unwrap_or("provider");
    let provider_name = view
        .dynamic_state("p2.provider-login", "providers")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|p| p["id"].as_str() == Some(provider_id))
                .and_then(|p| p["name"].as_str())
        })
        .unwrap_or(provider_id)
        .to_owned();
    let prompt_id = prompt["id"].as_str()?.to_owned();
    let message = prompt["message"]
        .as_str()
        .unwrap_or("Enter value")
        .to_owned();
    let placeholder = prompt["placeholder"].as_str().map(str::to_owned);
    let kind = match prompt["type"].as_str().unwrap_or("text") {
        "secret" => LoginPromptKind::Secret,
        "manual_code" => LoginPromptKind::ManualCode,
        "select" => {
            let options = prompt["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|o| {
                    Some(LoginPromptOption {
                        id: o["id"].as_str()?.to_owned(),
                        label: o["label"].as_str().unwrap_or("Option").to_owned(),
                        description: o["description"].as_str().map(str::to_owned),
                    })
                })
                .collect();
            LoginPromptKind::Select(options)
        }
        _ => LoginPromptKind::Text,
    };
    let mut notices = Vec::new();
    let mut auth_url = None;
    for entry in login["notices"].as_array().into_iter().flatten() {
        let ev = &entry["event"];
        match ev["type"].as_str() {
            Some("auth_url") => {
                if let Some(url) = ev["url"].as_str() {
                    auth_url = Some(url.to_owned());
                    notices.push(format!("Sign-in URL: {url}"));
                }
                if let Some(inst) = ev["instructions"].as_str() {
                    notices.push(inst.to_owned());
                }
            }
            Some("device_code") => {
                if let Some(uri) = ev["verificationUri"].as_str() {
                    auth_url = Some(uri.to_owned());
                    notices.push(format!("Verification URL: {uri}"));
                }
                if let Some(code) = ev["userCode"].as_str() {
                    notices.push(format!("Enter code: {code}"));
                }
            }
            Some("progress") | Some("info") => {
                if let Some(msg) = ev["message"].as_str() {
                    notices.push(msg.to_owned());
                }
            }
            _ => {}
        }
    }
    Some(LoginPromptSpec {
        provider_name,
        attempt_id,
        prompt_id,
        kind,
        message,
        placeholder,
        notices,
        auth_url,
    })
}

pub(super) fn make_login_prompt_overlay(
    view: &View,
    theme: &ThemeRef,
    actions: &ActionQueue,
) -> Option<LoginPromptOverlay> {
    let spec = extract_login_prompt(view)?;
    Some(LoginPromptOverlay::new(spec, theme, actions.clone()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SessionSortMode {
    Threaded,
    Recent,
    Relevance,
}

impl SessionSortMode {
    fn next(self) -> Self {
        match self {
            Self::Threaded => Self::Recent,
            Self::Recent => Self::Relevance,
            Self::Relevance => Self::Threaded,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Threaded => "Threaded",
            Self::Recent => "Recent",
            Self::Relevance => "Relevance",
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct ResumeSessionItem {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) env: Option<String>,
    pub(super) cwd: String,
    pub(super) pinned: bool,
    pub(super) archived: bool,
    pub(super) updated_at: i64,
    pub(super) parent_id: Option<String>,
}

/// Interactive session picker overlay with sort, pinned/named filter, archived filter,
/// path/ID display, inline rename, pin, and archive/restore toggles.
pub(super) struct ResumeSessionOverlay {
    items: Vec<ResumeSessionItem>,
    current_id: Option<String>,
    filter: String,
    selected: usize,
    sort: SessionSortMode,
    pinned_only: bool,
    archived: bool,
    show_path: bool,
    renaming_id: Option<String>,
    rename_buffer: String,
    actions: ActionQueue,
    theme: ThemeRef,
    focused: bool,
}

impl ResumeSessionOverlay {
    pub(super) fn new(
        items: Vec<ResumeSessionItem>,
        current_id: Option<String>,
        theme: ThemeRef,
        actions: ActionQueue,
    ) -> Self {
        Self {
            items,
            current_id,
            filter: String::new(),
            selected: 0,
            sort: SessionSortMode::Threaded,
            pinned_only: false,
            archived: false,
            show_path: true,
            renaming_id: None,
            rename_buffer: String::new(),
            actions,
            theme,
            focused: true,
        }
    }

    pub(super) fn visible_indices(&self) -> Vec<usize> {
        let query = self.filter.trim();
        let mut candidates: Vec<(usize, i32)> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.archived == self.archived)
            .filter(|(_, item)| !self.pinned_only || item.pinned)
            .filter_map(|(idx, item)| {
                if query.is_empty() {
                    Some((idx, 0))
                } else {
                    let hay = format!(
                        "{} {} {} {}",
                        item.title,
                        item.env.as_deref().unwrap_or(""),
                        item.cwd,
                        item.id
                    );
                    let m = pi_rs_tui::fuzzy_match(query, &hay);
                    m.matches.then_some((idx, m.score as i32))
                }
            })
            .collect();

        match self.sort {
            SessionSortMode::Relevance if !query.is_empty() => {
                candidates.sort_by(|(ia, sa), (ib, sb)| {
                    sb.cmp(sa)
                        .then_with(|| self.items[*ib].pinned.cmp(&self.items[*ia].pinned))
                        .then_with(|| self.items[*ib].updated_at.cmp(&self.items[*ia].updated_at))
                });
            }
            SessionSortMode::Recent | SessionSortMode::Relevance => {
                candidates.sort_by(|(ia, _), (ib, _)| {
                    self.items[*ib]
                        .pinned
                        .cmp(&self.items[*ia].pinned)
                        .then_with(|| self.items[*ib].updated_at.cmp(&self.items[*ia].updated_at))
                });
            }
            SessionSortMode::Threaded => {
                // Sort roots by pinned then updated_at, placing child sessions right beneath their parent.
                candidates.sort_by(|(ia, _), (ib, _)| {
                    self.items[*ib]
                        .pinned
                        .cmp(&self.items[*ia].pinned)
                        .then_with(|| self.items[*ib].updated_at.cmp(&self.items[*ia].updated_at))
                });
                let included: std::collections::HashSet<&str> = candidates
                    .iter()
                    .map(|(idx, _)| self.items[*idx].id.as_str())
                    .collect();
                let mut children_map: HashMap<&str, Vec<usize>> = HashMap::new();
                let mut roots = Vec::new();
                for (idx, _) in &candidates {
                    if let Some(pid) = self.items[*idx].parent_id.as_deref()
                        && included.contains(pid)
                    {
                        children_map.entry(pid).or_default().push(*idx);
                    } else {
                        roots.push(*idx);
                    }
                }
                let mut ordered = Vec::with_capacity(candidates.len());
                for root in roots {
                    ordered.push(root);
                    if let Some(kids) = children_map.get(self.items[root].id.as_str()) {
                        ordered.extend_from_slice(kids);
                    }
                }
                return ordered;
            }
        }
        candidates.into_iter().map(|(idx, _)| idx).collect()
    }

    fn selected_item_index(&self) -> Option<usize> {
        let visible = self.visible_indices();
        if visible.is_empty() {
            None
        } else {
            visible.get(self.selected.min(visible.len() - 1)).copied()
        }
    }
}

impl Component for ResumeSessionOverlay {
    fn render(&self, width: usize) -> Vec<String> {
        let theme = self.theme.current();
        let width = width.max(1);
        let rule = theme.fg("border", &"─".repeat(width));
        let scope_title = if self.archived {
            "Archived Sessions (Enter switch · Ctrl+D restore)"
        } else {
            "Sessions (Enter switch · Ctrl+D archive)"
        };
        let mut lines = vec![
            rule.clone(),
            truncate_to_width(&theme.fg("accent", &theme.bold(scope_title)), width, true),
            truncate_to_width(
                &theme.fg(
                    "dim",
                    &format!(
                        "Sort: {} · Pinned: {} · Scope: {} · Path: {}",
                        self.sort.label(),
                        if self.pinned_only { "Only" } else { "All" },
                        if self.archived { "Archived" } else { "Active" },
                        if self.show_path { "On" } else { "Off" }
                    ),
                ),
                width,
                true,
            ),
        ];

        if self.renaming_id.is_some() {
            lines.push(String::new());
            lines.push(truncate_to_width(
                &theme.fg("accent", &format!("Rename session: {}", self.rename_buffer)),
                width,
                true,
            ));
            lines.push(truncate_to_width(
                &theme.fg("dim", "Enter save · Esc cancel"),
                width,
                true,
            ));
            lines.push(rule);
            return lines;
        }

        lines.push(truncate_to_width(
            &theme.fg("accent", &format!("Filter: {}", self.filter)),
            width,
            true,
        ));
        let visible = self.visible_indices();
        if visible.is_empty() {
            lines.push(theme.fg(
                "muted",
                if self.archived {
                    "  No archived sessions."
                } else if self.pinned_only {
                    "  No pinned sessions."
                } else {
                    "  No matching sessions."
                },
            ));
        } else {
            let sel = self.selected.min(visible.len().saturating_sub(1));
            for (row_idx, &item_idx) in visible
                .iter()
                .enumerate()
                .skip(sel.saturating_sub(9))
                .take(10)
            {
                let item = &self.items[item_idx];
                let cursor = if row_idx == sel { "→ " } else { "  " };
                let current_mark = if self.current_id.as_deref() == Some(item.id.as_str()) {
                    "● "
                } else {
                    ""
                };
                let pin_mark = if item.pinned { "★ " } else { "" };
                let title = line_text(&item.title);
                let detail = if self.show_path {
                    let env_part = item
                        .env
                        .as_deref()
                        .map(|e| format!("{e}:"))
                        .unwrap_or_default();
                    let short_id = &item.id[..item.id.len().min(8)];
                    if item.cwd.is_empty() {
                        format!("  [{short_id}]")
                    } else {
                        format!("  {env_part}{} [{short_id}]", item.cwd)
                    }
                } else {
                    String::new()
                };
                let style =
                    if row_idx == sel || self.current_id.as_deref() == Some(item.id.as_str()) {
                        "accent"
                    } else if item.pinned {
                        "warning"
                    } else {
                        "text"
                    };
                lines.push(truncate_to_width(
                    &format!(
                        "{cursor}{}{}",
                        theme.fg(style, &format!("{current_mark}{pin_mark}{title}")),
                        theme.fg("muted", &detail)
                    ),
                    width,
                    true,
                ));
            }
        }
        lines.push(truncate_to_width(
            &theme.fg(
                "dim",
                "Ctrl+S sort · Ctrl+N pinned · Ctrl+A archived · Ctrl+P path · Ctrl+R rename · Alt+P pin · Esc close",
            ),
            width,
            true,
        ));
        lines.push(rule);
        lines
    }

    fn handle_input(&mut self, data: &str) {
        let keys = PanelKeys;
        if let Some(renaming_id) = self.renaming_id.clone() {
            if keys.matches(data, "tui.select.confirm") || data == "\r" || data == "\n" {
                let title = self.rename_buffer.trim().to_owned();
                if !title.is_empty() {
                    if let Some(item) = self.items.iter_mut().find(|i| i.id == renaming_id) {
                        item.title = title.clone();
                    }
                    push_action(
                        &self.actions,
                        PanelAction::RenameSession {
                            id: renaming_id,
                            title,
                        },
                    );
                }
                self.renaming_id = None;
                self.rename_buffer.clear();
            } else if keys.matches(data, "tui.select.cancel") {
                self.renaming_id = None;
                self.rename_buffer.clear();
            } else if data == "\x7f" || data == "\x08" {
                self.rename_buffer.pop();
            } else if !data.is_empty()
                && !data.starts_with('\x1b')
                && !data.chars().any(char::is_control)
            {
                self.rename_buffer.push_str(data);
            }
            return;
        }

        let visible = self.visible_indices();
        let len = visible.len();
        if keys.matches(data, "tui.select.up") {
            if len > 0 {
                self.selected = if self.selected == 0 {
                    len - 1
                } else {
                    self.selected - 1
                };
            }
        } else if keys.matches(data, "tui.select.down") {
            if len > 0 {
                self.selected = (self.selected + 1) % len;
            }
        } else if keys.matches(data, "tui.select.pageUp") {
            self.selected = self.selected.saturating_sub(10);
        } else if keys.matches(data, "tui.select.pageDown") {
            self.selected = (self.selected + 10).min(len.saturating_sub(1));
        } else if keys.matches(data, "tui.select.confirm") {
            if let Some(idx) = self.selected_item_index() {
                let id = self.items[idx].id.clone();
                push_action(&self.actions, PanelAction::SwitchSession(id));
                push_action(&self.actions, PanelAction::CloseOverlay);
            }
        } else if keys.matches(data, "tui.select.cancel") {
            if !self.filter.is_empty() {
                self.filter.clear();
                self.selected = 0;
            } else {
                push_action(&self.actions, PanelAction::CloseOverlay);
            }
        } else if keys.matches(data, "app.session.toggleSort") {
            self.sort = self.sort.next();
            self.selected = 0;
        } else if keys.matches(data, "app.session.toggleNamedFilter") {
            self.pinned_only = !self.pinned_only;
            self.selected = 0;
        } else if keys.matches(data, "app.session.toggleArchived") {
            self.archived = !self.archived;
            self.selected = 0;
        } else if keys.matches(data, "app.session.togglePath") {
            self.show_path = !self.show_path;
        } else if keys.matches(data, "app.session.rename") {
            if let Some(idx) = self.selected_item_index() {
                let item = &self.items[idx];
                self.renaming_id = Some(item.id.clone());
                self.rename_buffer = item.title.clone();
            }
        } else if keys.matches(data, "p2.session.pin") {
            if let Some(idx) = self.selected_item_index() {
                let next_pinned = !self.items[idx].pinned;
                self.items[idx].pinned = next_pinned;
                let id = self.items[idx].id.clone();
                push_action(
                    &self.actions,
                    PanelAction::PinSession {
                        id,
                        pinned: next_pinned,
                    },
                );
            }
        } else if keys.matches(data, "app.session.delete") {
            if let Some(idx) = self.selected_item_index() {
                let id = self.items[idx].id.clone();
                if self.archived {
                    self.items[idx].archived = false;
                    push_action(&self.actions, PanelAction::RestoreSession(id));
                } else {
                    self.items[idx].archived = true;
                    push_action(&self.actions, PanelAction::ArchiveSession(id));
                }
                self.selected = 0;
            }
        } else if data == "\x7f" || data == "\x08" {
            self.filter.pop();
            self.selected = 0;
        } else if !data.is_empty()
            && !data.starts_with('\x1b')
            && !data.chars().any(char::is_control)
        {
            self.filter.push_str(data);
            self.selected = 0;
        }
    }

    fn as_focusable(&mut self) -> Option<&mut dyn Focusable> {
        Some(self)
    }

    fn invalidate(&mut self) {}
}

impl Focusable for ResumeSessionOverlay {
    fn is_focused(&self) -> bool {
        self.focused
    }
    fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }
}

pub(super) fn make_resume_overlay(
    view: &View,
    theme: &ThemeRef,
    actions: &ActionQueue,
) -> Box<dyn Component> {
    let current_id = view.destination().map(|(id, _)| id.clone());
    let items: Vec<ResumeSessionItem> = view
        .catalog_rows()
        .iter()
        .filter_map(|r| {
            let id = r["id"].as_str()?.to_owned();
            let title = r["title"].as_str().unwrap_or(&id).to_owned();
            let env = r["env"].as_str().map(str::to_owned);
            let cwd = r["cwd"].as_str().unwrap_or("").to_owned();
            let pinned = r["pinned"].as_bool().unwrap_or(false);
            let archived = !r["archivedAt"].is_null();
            let updated_at = r["updatedAt"].as_i64().unwrap_or(0);
            let parent_id = r["parentId"]
                .as_str()
                .or_else(|| r["parent"].as_str())
                .map(str::to_owned);
            Some(ResumeSessionItem {
                id,
                title,
                env,
                cwd,
                pinned,
                archived,
                updated_at,
                parent_id,
            })
        })
        .collect();
    Box::new(ResumeSessionOverlay::new(
        items,
        current_id,
        theme.clone(),
        actions.clone(),
    ))
}

#[derive(Clone, Debug, Default)]
pub(super) struct ProjectCompletionPlace {
    pub(super) env: Option<String>,
    pub(super) path: String,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ProjectCompletionEntry {
    pub(super) name: String,
    pub(super) places: Vec<ProjectCompletionPlace>,
}

/// Shared snapshot of known environments, projects, and session locations for `/new`, `/cd`, and `/move` tab-completion.
#[derive(Clone, Debug, Default)]
pub(super) struct LocationCompletionState {
    pub(super) envs: Vec<String>,
    pub(super) local_label: String,
    pub(super) projects: Vec<ProjectCompletionEntry>,
    pub(super) session_projects: HashMap<String, String>,
    pub(super) session_locations: Vec<(Option<String>, String)>,
    pub(super) active_session_id: Option<String>,
    pub(super) active_env: Option<String>,
    pub(super) active_cwd: String,
}

impl LocationCompletionState {
    pub(super) fn update_from_view(&mut self, view: &View) {
        self.envs = view.known_envs();
        let (local_label, raw_projects, memberships) = view.known_projects();
        self.local_label = local_label;
        self.projects = raw_projects
            .into_iter()
            .filter_map(|p| {
                let name = p["name"].as_str()?.to_owned();
                let places = p["places"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|place| {
                        let path = place["path"].as_str()?.to_owned();
                        let env = place["env"].as_str().map(str::to_owned);
                        Some(ProjectCompletionPlace { env, path })
                    })
                    .collect();
                Some(ProjectCompletionEntry { name, places })
            })
            .collect();
        self.session_projects = memberships;
        self.session_locations.clear();
        for row in view.catalog_rows() {
            if !row["archivedAt"].is_null() {
                continue;
            }
            if let Some(cwd) = row["cwd"].as_str().filter(|s| !s.is_empty()) {
                let loc = (row["env"].as_str().map(str::to_owned), cwd.to_owned());
                if !self.session_locations.contains(&loc) {
                    self.session_locations.push(loc);
                }
            }
        }
        self.active_session_id = view.destination().map(|(id, _)| id.clone());
        self.active_env = view.active_env();
        self.active_cwd = view.active_cwd();
    }

    fn format_location(env: Option<&str>, path: &str) -> String {
        match env {
            Some(name) if !name.is_empty() => format!("{name}:{path}"),
            _ => path.to_owned(),
        }
    }

    fn place_label(&self, env: Option<&str>) -> String {
        match env {
            Some(name) if !name.is_empty() => name.to_owned(),
            _ => {
                if self.local_label.is_empty() {
                    "local".to_owned()
                } else {
                    self.local_label.clone()
                }
            }
        }
    }

    /// Tab-completions for `/new` and `/cd` (`[env:]path`, known project places, session directories, and local subdirectories).
    pub(super) fn complete_location(
        &self,
        prefix: &str,
        include_session_fallback: bool,
    ) -> Option<Vec<pi_rs_tui::AutocompleteItem>> {
        let mut items: Vec<pi_rs_tui::AutocompleteItem> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut push_item = |value: String, label: String, description: Option<String>| {
            if seen.insert(value.clone()) {
                items.push(pi_rs_tui::AutocompleteItem {
                    value,
                    label,
                    description,
                });
            }
        };

        let has_env_prefix = prefix.contains(':');
        if !has_env_prefix && !prefix.contains(['/', '\\', '~']) {
            for env in &self.envs {
                if env.starts_with(prefix) {
                    let val = format!("{env}:");
                    push_item(val.clone(), val, Some("environment".into()));
                }
            }
        }

        // Known project places matching prefix.
        for project in &self.projects {
            for place in &project.places {
                let formatted = Self::format_location(place.env.as_deref(), &place.path);
                if formatted
                    .to_ascii_lowercase()
                    .starts_with(&prefix.to_ascii_lowercase())
                    || project
                        .name
                        .to_ascii_lowercase()
                        .starts_with(&prefix.to_ascii_lowercase())
                {
                    push_item(
                        formatted.clone(),
                        formatted,
                        Some(format!("project {}", project.name)),
                    );
                }
            }
        }

        // Known active session locations matching prefix.
        for (env, cwd) in &self.session_locations {
            let formatted = Self::format_location(env.as_deref(), cwd);
            if formatted
                .to_ascii_lowercase()
                .starts_with(&prefix.to_ascii_lowercase())
            {
                push_item(formatted.clone(), formatted, Some("recent session".into()));
            }
        }

        // Local directory completions when no remote environment prefix is given.
        if !has_env_prefix || prefix.starts_with("local:") {
            let (head, rest) = if let Some(stripped) = prefix.strip_prefix("local:") {
                ("local:", stripped)
            } else {
                ("", prefix)
            };
            let cut = rest.rfind(['/', '\\']);
            let (dir_str, name_prefix) = match cut {
                Some(idx) => (&rest[..=idx], &rest[idx + 1..]),
                None => ("", rest),
            };
            let lookup_dir = if dir_str.is_empty() {
                if include_session_fallback && !self.active_cwd.is_empty() {
                    Some(std::path::PathBuf::from(&self.active_cwd))
                } else {
                    std::env::home_dir()
                }
            } else if dir_str == "~/" {
                std::env::home_dir()
            } else if let Some(rel) = dir_str.strip_prefix("~/") {
                std::env::home_dir().map(|h| h.join(rel))
            } else {
                let candidate = std::path::PathBuf::from(dir_str);
                if candidate.is_absolute() {
                    Some(candidate)
                } else if include_session_fallback && !self.active_cwd.is_empty() {
                    Some(std::path::PathBuf::from(&self.active_cwd).join(candidate))
                } else {
                    std::env::home_dir().map(|h| h.join(candidate))
                }
            };
            if let Some(dir) = lookup_dir
                && let Ok(entries) = std::fs::read_dir(dir)
            {
                let lower_name = name_prefix.to_ascii_lowercase();
                let mut dirs: Vec<String> = entries
                    .flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|entry| {
                        entry.to_ascii_lowercase().starts_with(&lower_name)
                            && (name_prefix.starts_with('.') || !entry.starts_with('.'))
                    })
                    .collect();
                dirs.sort();
                for entry in dirs.into_iter().take(30) {
                    let val = format!("{head}{dir_str}{entry}/");
                    push_item(val, format!("{entry}/"), None);
                }
            }
        }

        (!items.is_empty()).then_some(items)
    }

    /// Tab-completions for `/move <env>`: project places on other machines first,
    /// falling back to configured environments when the session belongs to no project.
    pub(super) fn complete_move(&self, prefix: &str) -> Option<Vec<pi_rs_tui::AutocompleteItem>> {
        let mut items = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let lower_prefix = prefix.to_ascii_lowercase();

        if let Some(sid) = &self.active_session_id
            && let Some(project_name) = self.session_projects.get(sid)
            && let Some(project) = self.projects.iter().find(|p| &p.name == project_name)
        {
            for place in &project.places {
                if place.env.as_deref() == self.active_env.as_deref() {
                    continue;
                }
                let label = self.place_label(place.env.as_deref());
                if label.to_ascii_lowercase().starts_with(&lower_prefix)
                    && seen.insert(label.clone())
                {
                    items.push(pi_rs_tui::AutocompleteItem {
                        value: label.clone(),
                        label,
                        description: Some(format!("{}: {}", project.name, place.path)),
                    });
                }
            }
            return (!items.is_empty()).then_some(items);
        }

        // Fallback when session has no assigned project: offer known environments (+ local if remote).
        if self.active_env.is_some()
            && "local".starts_with(&lower_prefix)
            && seen.insert("local".to_owned())
        {
            items.push(pi_rs_tui::AutocompleteItem {
                value: "local".into(),
                label: "local".into(),
                description: Some("this device".into()),
            });
        }
        for env in &self.envs {
            if self.active_env.as_deref() == Some(env.as_str()) {
                continue;
            }
            if env.to_ascii_lowercase().starts_with(&lower_prefix) && seen.insert(env.clone()) {
                items.push(pi_rs_tui::AutocompleteItem {
                    value: env.clone(),
                    label: env.clone(),
                    description: Some("environment".into()),
                });
            }
        }
        (!items.is_empty()).then_some(items)
    }
}

pub(super) type SharedCompletionState = Arc<Mutex<LocationCompletionState>>;

#[cfg(test)]
mod tests {
    use super::*;
    use pi_rs_p2_tui::Theme;

    fn drain_actions(queue: &ActionQueue) -> Vec<PanelAction> {
        queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect()
    }

    #[test]
    fn login_prompt_overlay_masks_secret_and_handles_oauth_manual_code_paste() {
        let theme = ThemeRef::new(Theme::default());
        let queue: ActionQueue = Arc::new(Mutex::new(VecDeque::new()));
        let mut secret_ov = LoginPromptOverlay::new(
            LoginPromptSpec {
                provider_name: "Anthropic".into(),
                attempt_id: "att-1".into(),
                prompt_id: "prompt-key".into(),
                kind: LoginPromptKind::Secret,
                message: "Enter API key".into(),
                placeholder: None,
                notices: vec![],
                auth_url: None,
            },
            &theme,
            queue.clone(),
        );
        secret_ov.handle_input("\x1b[200~sk-ant-topsecret\x1b[201~");
        let rendered = pi_rs_tui::strip_terminal_sequences(&secret_ov.render(80).join("\n"));
        assert!(rendered.contains("••••"), "{rendered}");
        assert!(!rendered.contains("sk-ant-topsecret"), "{rendered}");
        secret_ov.handle_input("\r");
        let actions = drain_actions(&queue);
        assert!(actions.iter().any(|a| matches!(
            a,
            PanelAction::SubmitLoginAnswer {
                attempt_id,
                prompt_id,
                value,
                secret: true
            } if attempt_id == "att-1" && prompt_id == "prompt-key" && value == "sk-ant-topsecret"
        )));

        let mut oauth_ov = LoginPromptOverlay::new(
            LoginPromptSpec {
                provider_name: "OpenAI".into(),
                attempt_id: "att-2".into(),
                prompt_id: "prompt-code".into(),
                kind: LoginPromptKind::ManualCode,
                message: "Paste redirect URL".into(),
                placeholder: Some("http://localhost:1455/callback?code=...".into()),
                notices: vec!["Sign-in URL: https://auth.example/login".into()],
                auth_url: Some("https://auth.example/login".into()),
            },
            &theme,
            queue.clone(),
        );
        oauth_ov.handle_input("\x1b[200~http://localhost:1455/callback?code=xyz123\x1b[201~");
        oauth_ov.handle_input("\r");
        let actions = drain_actions(&queue);
        assert!(actions.iter().any(|a| matches!(
            a,
            PanelAction::SubmitLoginAnswer {
                attempt_id,
                prompt_id,
                value,
                secret: false
            } if attempt_id == "att-2"
                && prompt_id == "prompt-code"
                && value == "http://localhost:1455/callback?code=xyz123"
        )));
    }

    #[test]
    fn resume_overlay_supports_sort_pinned_archived_path_pin_and_rename_toggles() {
        let theme = ThemeRef::new(Theme::default());
        let queue: ActionQueue = Arc::new(Mutex::new(VecDeque::new()));
        let items = vec![
            ResumeSessionItem {
                id: "s-active".into(),
                title: "Active Work".into(),
                env: Some("gpu".into()),
                cwd: "/work/app".into(),
                pinned: false,
                archived: false,
                updated_at: 200,
                parent_id: None,
            },
            ResumeSessionItem {
                id: "s-pinned".into(),
                title: "Pinned Star".into(),
                env: None,
                cwd: "/home/dev".into(),
                pinned: true,
                archived: false,
                updated_at: 100,
                parent_id: None,
            },
            ResumeSessionItem {
                id: "s-arch".into(),
                title: "Old Archive".into(),
                env: None,
                cwd: "/tmp/old".into(),
                pinned: false,
                archived: true,
                updated_at: 50,
                parent_id: None,
            },
        ];
        let mut ov =
            ResumeSessionOverlay::new(items, Some("s-active".into()), theme, queue.clone());

        // Toggle sort mode (Ctrl+S): Threaded -> Recent
        let before = pi_rs_tui::strip_terminal_sequences(&ov.render(100).join("\n"));
        assert!(before.contains("Sort: Threaded"));
        assert!(before.contains("gpu:/work/app"));
        ov.handle_input("\x13");
        let after_sort = pi_rs_tui::strip_terminal_sequences(&ov.render(100).join("\n"));
        assert!(after_sort.contains("Sort: Recent"));

        // Toggle path display off (Ctrl+P)
        ov.handle_input("\x10");
        let no_path = pi_rs_tui::strip_terminal_sequences(&ov.render(100).join("\n"));
        assert!(no_path.contains("Path: Off"));
        assert!(!no_path.contains("gpu:/work/app"));

        // Toggle pinned-only filter (Ctrl+N)
        ov.handle_input("\x0e");
        let pinned_only = pi_rs_tui::strip_terminal_sequences(&ov.render(100).join("\n"));
        assert!(pinned_only.contains("Pinned: Only"));
        assert!(pinned_only.contains("Pinned Star"));
        assert!(!pinned_only.contains("Active Work"));

        // Alt+P unpins the selected pinned session and emits PinSession
        ov.handle_input("\x1bp");
        let actions = drain_actions(&queue);
        assert!(actions.iter().any(|a| matches!(
            a,
            PanelAction::PinSession { id, pinned: false } if id == "s-pinned"
        )));

        // Turn off pinned-only filter, then Ctrl+R inline rename selected row ("Active Work")
        ov.handle_input("\x0e");
        ov.handle_input("\x12");
        ov.handle_input("!");
        ov.handle_input("\r");
        let actions = drain_actions(&queue);
        assert!(actions.iter().any(|a| matches!(
            a,
            PanelAction::RenameSession { id, title } if id == "s-active" && title == "Active Work!"
        )));

        // Ctrl+A switches to Archived scope, Ctrl+D restores archived session
        ov.handle_input("\x01");
        let arch_screen = pi_rs_tui::strip_terminal_sequences(&ov.render(100).join("\n"));
        assert!(arch_screen.contains("Old Archive"));
        ov.handle_input("\x04");
        let actions = drain_actions(&queue);
        assert!(actions.iter().any(|a| matches!(
            a,
            PanelAction::RestoreSession(id) if id == "s-arch"
        )));
    }

    #[test]
    fn location_completion_completes_new_cd_and_move_against_envs_projects_and_dirs()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        std::fs::create_dir(dir.path().join("alpha-dir"))?;
        std::fs::create_dir(dir.path().join("beta-dir"))?;

        let mut state = LocationCompletionState {
            envs: vec!["gpu-box".into(), "staging".into()],
            local_label: "workstation".into(),
            projects: vec![ProjectCompletionEntry {
                name: "pi-rs".into(),
                places: vec![
                    ProjectCompletionPlace {
                        env: None,
                        path: dir.path().to_string_lossy().into_owned(),
                    },
                    ProjectCompletionPlace {
                        env: Some("gpu-box".into()),
                        path: "/data/pi-rs".into(),
                    },
                ],
            }],
            session_projects: HashMap::from([("s1".into(), "pi-rs".into())]),
            session_locations: vec![(Some("staging".into()), "/srv/app".into())],
            active_session_id: Some("s1".into()),
            active_env: None,
            active_cwd: dir.path().to_string_lossy().into_owned(),
        };

        // /new env prefix completion
        let new_env = state.complete_location("gpu", false).unwrap_or_default();
        assert!(new_env.iter().any(|i| i.value == "gpu-box:"));
        assert!(new_env.iter().any(|i| i.value == "gpu-box:/data/pi-rs"));

        // /cd local subdirectory completion relative to active_cwd
        let cd_sub = state.complete_location("alp", true).unwrap_or_default();
        assert!(cd_sub.iter().any(|i| i.value == "alpha-dir/"));

        // /move completes other project places (gpu-box, excluding current local)
        let move_items = state.complete_move("g").unwrap_or_default();
        assert_eq!(move_items.len(), 1);
        assert_eq!(move_items[0].value, "gpu-box");

        // When session has no project, /move falls back to configured environments
        state.session_projects.clear();
        let fallback_move = state.complete_move("st").unwrap_or_default();
        assert_eq!(fallback_move.len(), 1);
        assert_eq!(fallback_move[0].value, "staging");
        Ok(())
    }
}
