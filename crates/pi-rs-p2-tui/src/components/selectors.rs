use crate::render_context::RenderContext;
use pi_rs_tui::{Component, Focusable};

pub trait SelectorKeys {
    fn matches(&self, data: &str, id: &str) -> bool;
}

#[derive(Clone)]
pub struct SelectorContext {
    pub theme: std::rc::Rc<dyn RenderContext>,
    pub keys: std::rc::Rc<dyn SelectorKeys>,
}

impl SelectorContext {
    pub fn new(theme: Box<dyn RenderContext>, keys: Box<dyn SelectorKeys>) -> Self {
        Self {
            theme: theme.into(),
            keys: keys.into(),
        }
    }
}

pub struct DynamicBorder {
    ctx: Box<dyn RenderContext>,
    token: BorderToken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderToken {
    Border,
    BorderAccent,
    BorderMuted,
}

impl DynamicBorder {
    pub fn new(ctx: Box<dyn RenderContext>, token: BorderToken) -> Self {
        Self { ctx, token }
    }
}

impl Component for DynamicBorder {
    fn render(&self, width: usize) -> Vec<String> {
        let theme = self.ctx.theme().current();
        let color = match self.token {
            BorderToken::Border => "border",
            BorderToken::BorderAccent => "borderAccent",
            BorderToken::BorderMuted => "borderMuted",
        };
        vec![theme.fg(color, &"─".repeat(width.max(1)))]
    }
    fn invalidate(&mut self) {}
}

#[derive(Debug, Clone)]
pub struct SelectorModel {
    pub provider: String,
    pub model_id: String,
    pub name: String,
}

type ModelRef = (String, String);

fn search_text(model: &SelectorModel) -> String {
    format!(
        "{} {}/{} {} {} {}",
        model.provider, model.provider, model.model_id, model.provider, model.model_id, model.name
    )
}

pub struct ModelSelectorComponent {
    ctx: SelectorContext,
    models: Vec<SelectorModel>,
    enabled: Vec<ModelRef>,
    current: Option<ModelRef>,
    default: Option<ModelRef>,
    search: String,
    selected: usize,
    focused: bool,
}

impl ModelSelectorComponent {
    pub fn new(
        ctx: SelectorContext,
        models: Vec<SelectorModel>,
        enabled: Vec<ModelRef>,
        current: Option<ModelRef>,
        default: Option<ModelRef>,
    ) -> Self {
        Self {
            ctx,
            models,
            enabled,
            current,
            default,
            search: String::new(),
            selected: 0,
            focused: false,
        }
    }
}

impl Component for ModelSelectorComponent {
    fn render(&self, _width: usize) -> Vec<String> {
        let theme = self.ctx.theme.theme().current();
        let mut lines = vec![theme.bold("Model Selector")];
        for (i, model) in self
            .models
            .iter()
            .filter(|m| pi_rs_tui::fuzzy_match(&self.search, &search_text(m)).matches)
            .enumerate()
            .skip(self.selected.saturating_sub(9))
            .take(10)
        {
            let prefix = if i == self.selected { "→ " } else { "  " };
            let enabled = self
                .enabled
                .contains(&(model.provider.clone(), model.model_id.clone()));
            let id = Some((model.provider.clone(), model.model_id.clone()));
            let marker = if id == self.current {
                "current"
            } else if id == self.default {
                "default"
            } else if enabled {
                "✓"
            } else {
                " "
            };
            lines.push(format!(
                "{} {} {} [{}]",
                prefix, model.provider, model.model_id, marker
            ));
        }
        lines
    }

    fn handle_input(&mut self, data: &str) {
        let keys = &self.ctx.keys;
        if keys.matches(data, "tui.select.up") {
            if self.selected > 0 {
                self.selected -= 1;
            }
        } else if keys.matches(data, "tui.select.down") {
            if self.selected < self.models.len().saturating_sub(1) {
                self.selected += 1;
            }
        } else if keys.matches(data, "tui.select.confirm") {
            if let Some(model) = self
                .models
                .iter()
                .filter(|m| pi_rs_tui::fuzzy_match(&self.search, &search_text(m)).matches)
                .nth(self.selected)
            {
                let id = (model.provider.clone(), model.model_id.clone());
                if let Some(i) = self.enabled.iter().position(|v| v == &id) {
                    self.enabled.remove(i);
                } else {
                    self.enabled.push(id);
                }
            }
        } else if data == "\x7f" {
            self.search.pop();
            self.selected = 0;
        } else if data.chars().count() == 1 && !data.chars().any(char::is_control) {
            self.search.push_str(data);
            self.selected = 0;
        }
    }

    fn as_focusable(&mut self) -> Option<&mut dyn Focusable> {
        Some(self)
    }

    fn invalidate(&mut self) {}
}

impl Focusable for ModelSelectorComponent {
    fn is_focused(&self) -> bool {
        self.focused
    }
    fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }
}

const LEVEL_DESCRIPTIONS: &[(&str, &str)] = &[
    ("off", "No thinking"),
    ("minimal", "Minimal thinking"),
    ("low", "Low thinking"),
    ("medium", "Medium thinking"),
    ("high", "High thinking"),
    ("xhigh", "Extra high thinking"),
    ("max", "Maximum thinking"),
];

pub struct ThinkingSelectorComponent {
    ctx: SelectorContext,
    levels: Vec<String>,
    current: String,
    selected: usize,
    focused: bool,
}

impl ThinkingSelectorComponent {
    pub fn new(ctx: SelectorContext, levels: Vec<String>, current: String) -> Self {
        let selected = levels.iter().position(|l| l == &current).unwrap_or(0);
        Self {
            ctx,
            levels,
            current,
            selected,
            focused: false,
        }
    }
}

impl Component for ThinkingSelectorComponent {
    fn render(&self, _width: usize) -> Vec<String> {
        let theme = self.ctx.theme.theme().current();
        let mut lines = vec![theme.bold("Thinking Level")];
        for (i, level) in self.levels.iter().enumerate().take(10) {
            let prefix = if i == self.selected { "→ " } else { "  " };
            let desc = LEVEL_DESCRIPTIONS
                .iter()
                .find(|(k, _)| *k == level)
                .map(|(_, d)| *d)
                .unwrap_or("");
            lines.push(format!("{} {}  {}", prefix, level, theme.fg("muted", desc)));
        }
        lines
    }

    fn handle_input(&mut self, data: &str) {
        let keys = &self.ctx.keys;
        if keys.matches(data, "tui.select.up") {
            if self.selected > 0 {
                self.selected -= 1;
            }
        } else if keys.matches(data, "tui.select.down") {
            if self.selected < self.levels.len().saturating_sub(1) {
                self.selected += 1;
            }
        } else if keys.matches(data, "tui.select.confirm")
            && let Some(level) = self.levels.get(self.selected)
        {
            self.current = level.clone();
        }
    }

    fn as_focusable(&mut self) -> Option<&mut dyn Focusable> {
        Some(self)
    }

    fn invalidate(&mut self) {}
}

impl Focusable for ThinkingSelectorComponent {
    fn is_focused(&self) -> bool {
        self.focused
    }
    fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }
}

type PatternsCallback = Box<dyn Fn(Vec<String>) + Send + Sync>;

pub struct ScopedModelsSelectorComponent {
    ctx: SelectorContext,
    models: Vec<SelectorModel>,
    enabled: Vec<ModelRef>,
    search: String,
    selected: usize,
    focused: bool,
    on_save: Option<PatternsCallback>,
    on_change: Option<PatternsCallback>,
    on_cancel: Option<Box<dyn Fn() + Send + Sync>>,
}

impl ScopedModelsSelectorComponent {
    pub fn new(ctx: SelectorContext, models: Vec<SelectorModel>, enabled: Vec<ModelRef>) -> Self {
        Self {
            ctx,
            models,
            enabled,
            search: String::new(),
            selected: 0,
            focused: false,
            on_save: None,
            on_change: None,
            on_cancel: None,
        }
    }

    pub fn with_on_save(mut self, on_save: impl Fn(Vec<String>) + Send + Sync + 'static) -> Self {
        self.on_save = Some(Box::new(on_save));
        self
    }

    pub fn with_on_change(
        mut self,
        on_change: impl Fn(Vec<String>) + Send + Sync + 'static,
    ) -> Self {
        self.on_change = Some(Box::new(on_change));
        self
    }

    pub fn with_on_cancel(mut self, on_cancel: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_cancel = Some(Box::new(on_cancel));
        self
    }

    /// Returns enabled models as `provider/modelId` patterns in catalog order.
    pub fn enabled_patterns(&self) -> Vec<String> {
        let mut out = Vec::new();
        for model in &self.models {
            if self
                .enabled
                .iter()
                .any(|(p, id)| p == &model.provider && id == &model.model_id)
            {
                let pattern = format!("{}/{}", model.provider, model.model_id);
                if !out.contains(&pattern) {
                    out.push(pattern);
                }
            }
        }
        // Preserve any enabled entries not present in the current catalog.
        for (provider, model_id) in &self.enabled {
            let pattern = format!("{provider}/{model_id}");
            if !out.contains(&pattern) {
                out.push(pattern);
            }
        }
        out
    }

    fn filtered_models(&self) -> Vec<&SelectorModel> {
        self.models
            .iter()
            .filter(|m| pi_rs_tui::fuzzy_match(&self.search, &search_text(m)).matches)
            .collect()
    }

    fn emit_change(&self) {
        if let Some(cb) = &self.on_change {
            cb(self.enabled_patterns());
        }
    }
}

impl Component for ScopedModelsSelectorComponent {
    fn render(&self, _width: usize) -> Vec<String> {
        let theme = self.ctx.theme.theme().current();
        let filtered = self.filtered_models();
        let mut lines = vec![theme.bold("Scoped Models")];
        if !self.search.is_empty() {
            lines.push(theme.fg("muted", &format!("Filter: {}", self.search)));
        }
        if filtered.is_empty() {
            lines.push(theme.fg("muted", "  No matching models"));
        } else {
            let selected = self.selected.min(filtered.len().saturating_sub(1));
            for (i, model) in filtered
                .iter()
                .enumerate()
                .skip(selected.saturating_sub(9))
                .take(10)
            {
                let prefix = if i == selected { "→ " } else { "  " };
                let enabled = self
                    .enabled
                    .iter()
                    .any(|(p, id)| p == &model.provider && id == &model.model_id);
                let marker = if enabled { "✓" } else { " " };
                lines.push(format!(
                    "{} {} {} [{}]",
                    prefix, model.provider, model.model_id, marker
                ));
            }
        }
        lines.push(theme.fg(
            "dim",
            &format!(
                "  {} enabled · Enter/Space toggle · Ctrl+S save · Esc cancel",
                self.enabled.len()
            ),
        ));
        lines
    }

    fn handle_input(&mut self, data: &str) {
        let keys = &self.ctx.keys;
        let filtered_len = self.filtered_models().len();
        if keys.matches(data, "tui.select.up") {
            if self.selected > 0 {
                self.selected -= 1;
            }
        } else if keys.matches(data, "tui.select.down") {
            if self.selected + 1 < filtered_len {
                self.selected += 1;
            }
        } else if keys.matches(data, "app.models.save") {
            let patterns = self.enabled_patterns();
            if let Some(cb) = &self.on_save {
                cb(patterns);
            }
        } else if keys.matches(data, "app.models.enableAll") {
            let to_add: Vec<ModelRef> = self
                .filtered_models()
                .into_iter()
                .map(|m| (m.provider.clone(), m.model_id.clone()))
                .collect();
            for id in to_add {
                if !self.enabled.contains(&id) {
                    self.enabled.push(id);
                }
            }
            self.emit_change();
        } else if keys.matches(data, "app.models.clearAll") {
            self.enabled.clear();
            self.emit_change();
        } else if keys.matches(data, "tui.select.cancel") {
            if let Some(cb) = &self.on_cancel {
                cb();
            }
        } else if keys.matches(data, "tui.select.confirm") || data == " " {
            let chosen = self
                .filtered_models()
                .get(self.selected)
                .map(|m| (m.provider.clone(), m.model_id.clone()));
            if let Some(id) = chosen {
                if let Some(i) = self.enabled.iter().position(|v| v == &id) {
                    self.enabled.remove(i);
                } else {
                    self.enabled.push(id);
                }
                self.emit_change();
            }
        } else if data == "\x7f" || data == "\x08" {
            self.search.pop();
            self.selected = 0;
        } else if data.chars().count() == 1 && !data.chars().any(char::is_control) {
            self.search.push_str(data);
            self.selected = 0;
        }
    }

    fn as_focusable(&mut self) -> Option<&mut dyn Focusable> {
        Some(self)
    }

    fn invalidate(&mut self) {}
}

impl Focusable for ScopedModelsSelectorComponent {
    fn is_focused(&self) -> bool {
        self.focused
    }
    fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }
}
