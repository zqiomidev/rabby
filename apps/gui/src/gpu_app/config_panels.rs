//! Three GUI configuration panels built on real Core / Profile data:
//!
//! - **Logging** (`global.logging`): timestamp switch, format, directory,
//!   rotation size/schedule/retention, app/session toggles, highlight master
//!   switch (docs/08 §4).
//! - **Highlights** (`global.logging.highlights` + `highlight_groups`): multiple
//!   named groups bound to non-builtin sessions, each owning rules with `regex`
//!   / `literal` match modes, color/style, scope, priority and an enabled switch.
//! - **Quick commands** (`quick_commands.json` v2): multiple named command
//!   groups bound to non-builtin sessions, a default group, and per-group
//!   commands.
//!
//! All controls write back to `global.yaml` (comment-preserving via
//! `settings_apply_patch`) or the command-bar plugin's `quick_commands.json`
//! and hot-reload immediately. All strings are localized through `t()`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dotterm_theme::MetricsKey;
use gpui::{
    anchored, deferred, div, point, px, Anchor, AnyElement, AppContext as _, Bounds, ClickEvent,
    Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton, ParentElement,
    PathPromptOptions, Pixels, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window,
};
use gpui_kit::base::input::{InputEvent as BaseInputEvent, InputState};
use gpui_kit::TestSupportExt as _;

use dotterm_logging::{HighlightMatchMode, HighlightRule, HighlightStyle};

use super::icons::ui_icon_inline;
use super::settings_widgets::{
    anchored_select, badge, button, checkbox, dropdown_panel, icon_button, input_box,
    input_box_styled, primary_button, readonly_field, secondary_button, section_card,
    segmented_control, tab_strip, toggle_switch, ButtonOptions, ButtonVariant, Dialog, DialogWidth,
    DropdownItem, FormRow, IconButtonOptions, InputBoxStyle, PageShell, TabStripItem,
};
use super::util::{mono_font, rp, to_gpui, Palette};
use super::GuiApp;
use crate::i18n::{t, t_args};
use crate::quick_commands::{QuickCommandGroup, QuickCommandsFile, DEFAULT_GROUP_ID};
use crate::settings_config::{
    parse_logging_form, patch_logging_form, render_highlight_groups_yaml,
    render_highlight_rules_yaml, unique_id_from_name, validate_logging_form, LoggingForm,
};

/// Tabs on the session-logging page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum LogTab {
    #[default]
    Record,
    Rotate,
    Groups,
}

impl LogTab {
    pub const ALL: [LogTab; 3] = [LogTab::Record, LogTab::Rotate, LogTab::Groups];
    pub fn id(self) -> &'static str {
        match self {
            Self::Record => "record",
            Self::Rotate => "rotate",
            Self::Groups => "groups",
        }
    }
    pub fn title_key(self) -> &'static str {
        match self {
            Self::Record => "settings.logging.tab.record",
            Self::Rotate => "settings.logging.tab.rotate",
            Self::Groups => "settings.logging.tab.groups",
        }
    }
}

/// Tabs on the highlights page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum HighlightTab {
    #[default]
    Groups,
    Binding,
}

impl HighlightTab {
    pub const ALL: [HighlightTab; 2] = [HighlightTab::Groups, HighlightTab::Binding];
    pub fn id(self) -> &'static str {
        match self {
            Self::Groups => "groups",
            Self::Binding => "binding",
        }
    }
    pub fn title_key(self) -> &'static str {
        match self {
            Self::Groups => "settings.highlights.tab.groups",
            Self::Binding => "settings.highlights.tab.binding",
        }
    }
}

/// Tabs on the quick-commands page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum CommandTab {
    #[default]
    Groups,
    Binding,
}

impl CommandTab {
    pub const ALL: [CommandTab; 2] = [CommandTab::Groups, CommandTab::Binding];
    pub fn id(self) -> &'static str {
        match self {
            Self::Groups => "groups",
            Self::Binding => "binding",
        }
    }
    pub fn title_key(self) -> &'static str {
        match self {
            Self::Groups => "settings.quick_commands.tab.groups",
            Self::Binding => "settings.quick_commands.tab.binding",
        }
    }
}

/// Dropdown key for config-panel selects (binding tables / logging fields).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum PanelDropdown {
    LogFormat,
    LogTimezone,
    LogSchedule,
    LogLevel,
    HlGroup(String),
    HlSession(String),
    CmdGroup(String),
    CmdSession(String),
}

/// Copy anchor key for panel dropdown triggers (the shared `anchored_select`
/// requires `K: Copy`; `PanelDropdown` carries row ids).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct PanelAnchorKey(u64);

impl PanelAnchorKey {
    fn from_kind(kind: &PanelDropdown) -> Self {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        kind.hash(&mut hasher);
        Self(hasher.finish())
    }
}

/// One user profile group shown in the binding tables.
#[derive(Debug, Clone)]
pub(super) struct PanelGroup {
    pub id: String,
    pub name: String,
    pub color: String,
}

/// State for the three config panels, stored inside `SettingsUi`.
#[derive(Default)]
pub(super) struct ConfigPanelsUi {
    /// Single-line inputs keyed by a stable field id.
    pub inputs: std::collections::HashMap<String, gpui::Entity<InputState>>,
    /// Latest text values keyed the same way.
    pub values: std::collections::HashMap<String, String>,
    /// Working copy of `global.logging`.
    pub logging: LoggingForm,
    /// Highlight group being viewed (`""` = default group).
    pub hl_group: String,
    /// Dialog for adding/editing a highlight rule (None = closed).
    pub hl_rule_dialog: Option<HlRuleDialog>,
    /// Dialog for adding/renaming a highlight group.
    pub hl_group_dialog: Option<GroupDialog>,
    /// Command group being viewed.
    pub cmd_group: String,
    /// Dialog for adding/renaming a command group.
    pub cmd_group_dialog: Option<GroupDialog>,
    pub log_tab: LogTab,
    pub hl_tab: HighlightTab,
    pub cmd_tab: CommandTab,
    pub dropdown: Option<PanelDropdown>,
    pub dropdown_anchors: Rc<RefCell<HashMap<PanelAnchorKey, Bounds<Pixels>>>>,
    /// Collapsed profile-group cards in the shared session-binding lists,
    /// keyed by `"<panel>:<profile-group-id>"`.
    pub binding_collapsed: HashSet<String>,
}

#[derive(Default, Clone)]
pub(super) struct HlRuleDialog {
    pub edit_id: Option<String>,
    pub name: String,
    pub pattern: String,
    pub match_mode: HighlightMatchMode,
    pub scope: String,
    pub priority: String,
    pub fg: String,
    pub bg: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub enabled: bool,
    pub error: Option<String>,
}

#[derive(Default, Clone)]
pub(super) struct GroupDialog {
    pub edit_id: Option<String>,
    pub name: String,
    pub error: Option<String>,
}

impl ConfigPanelsUi {
    pub fn new() -> Self {
        Self {
            logging: LoggingForm::default(),
            hl_group: String::new(),
            cmd_group: DEFAULT_GROUP_ID.to_string(),
            log_tab: LogTab::Record,
            hl_tab: HighlightTab::Groups,
            cmd_tab: CommandTab::Groups,
            dropdown: None,
            dropdown_anchors: Rc::new(RefCell::new(HashMap::new())),
            ..Default::default()
        }
    }

}

// ---------------------------------------------------------------------------
// Input entity management
// ---------------------------------------------------------------------------

impl GuiApp {
    /// Return a persistent single-line input for a config-panel field,
    /// creating + subscribing on first use. `initial` seeds the entity when
    /// `reset` is true (e.g. when a dialog opens).
    pub(super) fn config_input(
        &mut self,
        key: &str,
        initial: &str,
        reset: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Entity<InputState> {
        if reset {
            self.settings_ui.config_panels.values.insert(key.to_string(), initial.to_string());
            self.settings_ui.config_panels.inputs.remove(key);
        }
        if let Some(entity) = self.settings_ui.config_panels.inputs.get(key).cloned() {
            return entity;
        }
        let value = self
            .settings_ui
            .config_panels
            .values
            .get(key)
            .cloned()
            .unwrap_or_else(|| initial.to_string());
        let entity = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(value.clone(), window, cx);
            state
        });
        let k = key.to_string();
        let subscription = cx.subscribe_in(&entity, window, move |this, input, event, _window, cx| {
            if matches!(event, BaseInputEvent::Change) {
                let v = input.read(cx).value().to_string();
                this.settings_ui.config_panels.values.insert(k.clone(), v);
                match k.as_str() {
                    "log-sess-size" | "log-sess-files" | "log-sess-age" => {
                        this.on_logging_numeric_input(&k, cx);
                    }
                    _ => cx.notify(),
                }
            }
        });
        self.subscriptions.push(subscription);
        self.settings_ui
            .config_panels
            .inputs
            .insert(key.to_string(), entity.clone());
        entity
    }

    fn config_field_box(
        &mut self,
        key: &str,
        initial: &str,
        reset: bool,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = self.config_input(key, initial, reset, window, cx);
        input_box_styled(
            p,
            Some(entity),
            InputBoxStyle {
                invalid: false,
                ..Default::default()
            },
        )
    }

    fn clear_config_panel_inputs(&mut self, keys: &[&str]) {
        for key in keys {
            self.settings_ui.config_panels.values.remove(*key);
            self.settings_ui.config_panels.inputs.remove(*key);
        }
    }

    /// True when `profile_id` is a user/non-builtin session eligible for
    /// highlight / quick-command group bindings.
    pub(super) fn profile_is_bindable_session(&self, profile_id: &str) -> bool {
        if profile_id.trim().is_empty() {
            return false;
        }
        if let Some(summary) = self.profile_summaries.iter().find(|s| s.id == profile_id) {
            if summary.auto {
                return false;
            }
        }
        !self
            .profile_meta
            .get(profile_id)
            .and_then(|m| m.path.as_deref())
            .is_some_and(|p| p.starts_with("builtin://") || p.starts_with("auto://"))
    }

    /// Non-builtin sessions (Profile id + display name) eligible for group
    /// bindings. Built-in / auto-detected profiles are excluded.
    pub(super) fn bindable_sessions(&self) -> Vec<(String, String)> {
        self.profile_summaries
            .iter()
            .filter(|s| self.profile_is_bindable_session(&s.id))
            .map(|s| (s.id.clone(), self.profile_display_name(&s.id)))
            .collect()
    }

    /// Sync config-panel state from the freshly loaded `global.yaml` + command
    /// groups (called when entering the page or after an external reload).
    pub(super) fn sync_config_panels(&mut self, yaml: &str, cx: &mut Context<Self>) {
        let panels = &mut self.settings_ui.config_panels;
        panels.logging = parse_logging_form(yaml);
        if !panels.hl_group.is_empty()
            && panels.hl_group != DEFAULT_GROUP_ID
            && !self.settings.highlight_groups.contains_key(&panels.hl_group)
        {
            panels.hl_group.clear();
        }
        let file = self.quick_commands_store.quick_commands_file();
        if !file.groups.iter().any(|g| g.id == panels.cmd_group) {
            panels.cmd_group = file.default_group.clone();
        }
        cx.notify();
    }
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

fn panel_line(
    p: &Palette,
    title: String,
    desc: Option<String>,
    control: impl gpui::IntoElement,
) -> AnyElement {
    FormRow::new(title)
        .description(desc.unwrap_or_default())
        .control(control)
        .render(p)
}

fn icon_action_button_window(
    p: &Palette,
    id: impl Into<SharedString>,
    icon_name: &'static str,
    aria: String,
    danger: bool,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let id: SharedString = id.into();
    icon_button(
        p,
        id,
        icon_name,
        IconButtonOptions {
            width: p.metric(MetricsKey::IconButtonSizeSmall),
            height: p.metric(MetricsKey::IconButtonSizeSmall),
            tooltip: Some(aria.clone()),
            aria_label: Some(aria),
            close_hover: danger,
            ..Default::default()
        },
        cx,
        on_click,
    )
}

fn icon_action_button(
    p: &Palette,
    id: impl Into<SharedString>,
    icon_name: &'static str,
    aria: String,
    danger: bool,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    icon_action_button_window(p, id, icon_name, aria, danger, cx, move |this, _window, cx| {
        on_click(this, cx)
    })
}

fn swatch_box(p: &Palette, color: &str) -> AnyElement {
    let color = color.trim();
    let bg = match color.parse::<dotterm_theme::Color>() {
        Ok(c) => to_gpui(c),
        Err(_) => p.bg_active,
    };
    div()
        .w(p.metric_rem(MetricsKey::SpaceLg))
        .h(p.metric_rem(MetricsKey::SpaceLg))
        .rounded(p.metric_rem(MetricsKey::RadiusSm))
        .bg(bg)
        .border(p.metric_rem(MetricsKey::BorderWidth))
        .border_color(p.border_default)
        .flex_shrink_0()
        .into_any_element()
}

fn apply_highlight_style_flags(style: &mut HighlightStyle, dialog: &HlRuleDialog) {
    style.bold = if dialog.bold { Some(true) } else { None };
    style.italic = if dialog.italic { Some(true) } else { None };
    style.underline = if dialog.underline { Some(true) } else { None };
}

fn parse_color(raw: &str) -> Result<Option<dotterm_logging::HighlightColor>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let value = serde_yaml::from_str::<serde_yaml::Value>(raw)
        .map_err(|_| t("settings.highlights.invalid_color"))?;
    let color = serde_yaml::from_value::<dotterm_logging::HighlightColor>(value)
        .map_err(|_| t("settings.highlights.invalid_color"))?;
    let _ = color.resolve().map_err(|_| t("settings.highlights.invalid_color"))?;
    Ok(Some(color))
}

// ---------------------------------------------------------------------------
// State helpers (called from render + handlers)
// ---------------------------------------------------------------------------

impl GuiApp {
    fn current_highlight_rules(&self) -> Vec<HighlightRule> {
        let group = &self.settings_ui.config_panels.hl_group;
        if group.is_empty() {
            self.settings.highlights.clone()
        } else {
            self.settings
                .highlight_groups
                .get(group)
                .map(|g| g.rules.clone())
                .unwrap_or_default()
        }
    }

    /// Persist the default highlight rules + named groups to `global.yaml`.
    fn commit_highlights(&mut self, cx: &mut Context<Self>) {
        let default_rules = self.settings.highlights.clone();
        let groups = self.settings.highlight_groups.clone();
        let enabled = self.settings.highlights_enabled;
        let disabled_groups = self.settings.highlight_disabled_groups.clone();
        let disabled_sessions = self.settings.highlight_disabled_sessions.clone();
        let default_yaml = render_highlight_rules_yaml(&default_rules);
        let groups_yaml = render_highlight_groups_yaml(&groups);
        self.settings_apply_patch(cx, true, move |yaml| {
            let mut out = crate::settings_config::patch_yaml_path(
                yaml,
                &["logging", "highlights"],
                crate::settings_config::PatchValue::Yaml(default_yaml.clone()),
            );
            out = crate::settings_config::patch_yaml_path(
                &out,
                &["logging", "highlight_groups"],
                crate::settings_config::PatchValue::Yaml(groups_yaml.clone()),
            );
            out = crate::settings_config::patch_yaml_path(
                &out,
                &["logging", "highlights_enabled"],
                crate::settings_config::PatchValue::Bool(enabled),
            );
            out = crate::settings_config::patch_yaml_path(
                &out,
                &["logging", "highlight_disabled_groups"],
                crate::settings_config::PatchValue::List(disabled_groups.clone()),
            );
            out = crate::settings_config::patch_yaml_path(
                &out,
                &["logging", "highlight_disabled_sessions"],
                crate::settings_config::PatchValue::List(disabled_sessions.clone()),
            );
            out
        });
        self.notice_success(t("settings.highlights.saved"), cx);
    }

    fn commit_command_groups(&mut self, file: QuickCommandsFile, cx: &mut Context<Self>) {
        match self.quick_commands_store.save_quick_commands_file(&file) {
            Ok(()) => {
                self.quick_bar.set_chips(Vec::new());
                self.applied_chip = None;
                self.notice_success(t("settings.quick_commands.saved"), cx);
            }
            Err(message) => {
                self.notice_error(
                    t_args("settings.quick_commands.save_failed", &[("message", message)]),
                    cx,
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Shared config-panel helpers (tabs, profile groups, binding tables, selects)
// ---------------------------------------------------------------------------

impl GuiApp {
    pub(super) fn set_log_tab(&mut self, tab: LogTab, cx: &mut Context<Self>) {
        self.settings_ui.config_panels.log_tab = tab;
        self.settings_ui.config_panels.dropdown = None;
        cx.notify();
    }

    pub(super) fn set_hl_tab(&mut self, tab: HighlightTab, cx: &mut Context<Self>) {
        self.settings_ui.config_panels.hl_tab = tab;
        self.settings_ui.config_panels.dropdown = None;
        cx.notify();
    }

    pub(super) fn set_cmd_tab(&mut self, tab: CommandTab, cx: &mut Context<Self>) {
        self.settings_ui.config_panels.cmd_tab = tab;
        self.settings_ui.config_panels.dropdown = None;
        cx.notify();
    }

    pub(super) fn toggle_panel_dropdown(&mut self, kind: PanelDropdown, cx: &mut Context<Self>) {
        let panels = &mut self.settings_ui.config_panels;
        panels.dropdown = if panels.dropdown.as_ref() == Some(&kind) {
            None
        } else {
            Some(kind)
        };
        cx.notify();
    }

    /// User profile groups from the current global document (`profiles.groups`).
    pub(super) fn panel_profile_groups(&self) -> Vec<PanelGroup> {
        let yaml = self.ui_global_yaml();
        let Ok(value) = serde_yaml::from_str::<serde_yaml::Value>(&yaml) else {
            return Vec::new();
        };
        let Some(groups) = value
            .get("profiles")
            .and_then(|profiles| profiles.get("groups"))
            .and_then(|groups| groups.as_mapping())
        else {
            return Vec::new();
        };
        let mut out: Vec<PanelGroup> = groups
            .iter()
            .filter_map(|(key, group)| {
                let id = key.as_str()?.trim();
                if id.is_empty() {
                    return None;
                }
                let name = group
                    .get("name")
                    .and_then(|name| name.as_str())
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .unwrap_or(id)
                    .to_string();
                let color = group
                    .get("color")
                    .and_then(|color| color.as_str())
                    .unwrap_or("")
                    .to_string();
                Some(PanelGroup {
                    id: id.to_string(),
                    name,
                    color,
                })
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        out
    }

    pub(super) fn panel_session_group(&self, profile_id: &str) -> Option<String> {
        self.profile_meta
            .get(profile_id)
            .and_then(|meta| meta.group.as_deref())
            .map(str::trim)
            .filter(|group| !group.is_empty())
            .map(str::to_string)
    }

    /// Bindable sessions whose Profile belongs to `group_id` (`None` = ungrouped).
    pub(super) fn panel_group_sessions(&self, group_id: Option<&str>) -> Vec<(String, String)> {
        self.bindable_sessions()
            .into_iter()
            .filter(|(id, _)| self.panel_session_group(id).as_deref() == group_id)
            .collect()
    }

    fn panel_dropdown_options(&self, kind: &PanelDropdown) -> Vec<DropdownItem> {
        let item = |label: String, selected: bool| DropdownItem {
            label,
            description: None,
            selected,
            header: false,
        };
        match kind {
            PanelDropdown::LogFormat => {
                let current = self.settings_ui.config_panels.logging.sessions_format.as_str();
                ["raw", "text", "jsonl"]
                    .into_iter()
                    .map(|value| item(t_o(value), value == current))
                    .collect()
            }
            PanelDropdown::LogTimezone => {
                let current = self.settings_ui.config_panels.logging.timezone.as_str();
                ["local", "utc"]
                    .into_iter()
                    .map(|value| item(t_o(value), value == current))
                    .collect()
            }
            PanelDropdown::LogSchedule => {
                let current = self
                    .settings_ui
                    .config_panels
                    .logging
                    .sessions_schedule
                    .as_str();
                ["hourly", "daily", "weekly", "none"]
                    .into_iter()
                    .map(|value| item(t_o(value), value == current))
                    .collect()
            }
            PanelDropdown::LogLevel => {
                let current = self.settings_ui.config_panels.logging.level.as_str();
                ["trace", "debug", "info", "warn", "error"]
                    .into_iter()
                    .map(|value| item(t_o(value), value == current))
                    .collect()
            }
            PanelDropdown::HlGroup(group_id) => {
                let bound = self
                    .settings
                    .highlight_groups
                    .iter()
                    .find(|(_, group)| group.groups.iter().any(|id| id == group_id))
                    .map(|(id, _)| id.clone());
                let off = self
                    .settings
                    .highlight_disabled_groups
                    .iter()
                    .any(|id| id == group_id);
                let mut out = vec![item(
                    t("settings.common.default_group"),
                    bound.is_none() && !off,
                )];
                for (id, group) in &self.settings.highlight_groups {
                    let name = if group.name.trim().is_empty() {
                        id.clone()
                    } else {
                        group.name.clone()
                    };
                    out.push(item(name, bound.as_deref() == Some(id.as_str())));
                }
                out.push(item(t("settings.common.highlight_off"), off));
                out
            }
            PanelDropdown::HlSession(profile_id) => {
                let bound = self
                    .settings
                    .highlight_groups
                    .iter()
                    .find(|(_, group)| group.sessions.iter().any(|id| id == profile_id))
                    .map(|(id, _)| id.clone());
                let off = self
                    .settings
                    .highlight_disabled_sessions
                    .iter()
                    .any(|id| id == profile_id);
                let fallback = if self.panel_session_group(profile_id).is_some() {
                    t("settings.common.follow_group")
                } else {
                    t("settings.common.default_group")
                };
                let mut out = vec![item(fallback, bound.is_none() && !off)];
                for (id, group) in &self.settings.highlight_groups {
                    let name = if group.name.trim().is_empty() {
                        id.clone()
                    } else {
                        group.name.clone()
                    };
                    out.push(item(name, bound.as_deref() == Some(id.as_str())));
                }
                out.push(item(t("settings.common.highlight_off"), off));
                out
            }
            PanelDropdown::CmdGroup(group_id) => {
                let file = self.quick_commands_store.quick_commands_file();
                let bound = file
                    .groups
                    .iter()
                    .find(|group| group.groups.iter().any(|id| id == group_id))
                    .map(|group| group.id.clone());
                let mut out = vec![item(
                    t("settings.common.default_group"),
                    bound.is_none() || bound.as_deref() == Some(file.default_group.as_str()),
                )];
                for group in &file.groups {
                    if group.id == file.default_group {
                        continue;
                    }
                    out.push(item(
                        group.name.clone(),
                        bound.as_deref() == Some(group.id.as_str()),
                    ));
                }
                out
            }
            PanelDropdown::CmdSession(profile_id) => {
                let file = self.quick_commands_store.quick_commands_file();
                let bound = file
                    .groups
                    .iter()
                    .find(|group| group.sessions.iter().any(|id| id == profile_id))
                    .map(|group| group.id.clone());
                let fallback = if self.panel_session_group(profile_id).is_some() {
                    t("settings.common.follow_group")
                } else {
                    t("settings.common.default_group")
                };
                let mut out = vec![item(fallback, bound.is_none())];
                for group in &file.groups {
                    out.push(item(
                        group.name.clone(),
                        bound.as_deref() == Some(group.id.as_str()),
                    ));
                }
                out
            }
        }
    }

    fn apply_panel_dropdown_choice(
        &mut self,
        kind: &PanelDropdown,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui.config_panels.dropdown = None;
        match kind {
            PanelDropdown::LogFormat => {
                const VALUES: [&str; 3] = ["raw", "text", "jsonl"];
                if let Some(value) = VALUES.get(index) {
                    self.settings_ui.config_panels.logging.sessions_format =
                        (*value).to_string();
                }
                self.commit_logging(cx);
            }
            PanelDropdown::LogTimezone => {
                const VALUES: [&str; 2] = ["local", "utc"];
                if let Some(value) = VALUES.get(index) {
                    self.settings_ui.config_panels.logging.timezone = (*value).to_string();
                }
                self.commit_logging(cx);
            }
            PanelDropdown::LogSchedule => {
                const VALUES: [&str; 4] = ["hourly", "daily", "weekly", "none"];
                if let Some(value) = VALUES.get(index) {
                    self.settings_ui.config_panels.logging.sessions_schedule =
                        (*value).to_string();
                }
                self.commit_logging(cx);
            }
            PanelDropdown::LogLevel => {
                const VALUES: [&str; 5] = ["trace", "debug", "info", "warn", "error"];
                if let Some(value) = VALUES.get(index) {
                    self.settings_ui.config_panels.logging.level = (*value).to_string();
                }
                self.commit_logging(cx);
            }
            PanelDropdown::HlGroup(group_id) => {
                let ids: Vec<String> = self.settings.highlight_groups.keys().cloned().collect();
                for group in self.settings.highlight_groups.values_mut() {
                    group.groups.retain(|id| id != group_id);
                }
                self.settings
                    .highlight_disabled_groups
                    .retain(|id| id != group_id);
                if index >= 1 && index <= ids.len() {
                    if let Some(group) = self.settings.highlight_groups.get_mut(&ids[index - 1]) {
                        group.groups.push(group_id.clone());
                    }
                } else if index == ids.len() + 1 {
                    self.settings
                        .highlight_disabled_groups
                        .push(group_id.clone());
                }
                self.commit_highlights(cx);
            }
            PanelDropdown::HlSession(profile_id) => {
                let ids: Vec<String> = self.settings.highlight_groups.keys().cloned().collect();
                for group in self.settings.highlight_groups.values_mut() {
                    group.sessions.retain(|id| id != profile_id);
                }
                self.settings
                    .highlight_disabled_sessions
                    .retain(|id| id != profile_id);
                if index >= 1 && index <= ids.len() {
                    if let Some(group) = self.settings.highlight_groups.get_mut(&ids[index - 1]) {
                        group.sessions.push(profile_id.clone());
                    }
                } else if index == ids.len() + 1 {
                    self.settings
                        .highlight_disabled_sessions
                        .push(profile_id.clone());
                }
                self.commit_highlights(cx);
            }
            PanelDropdown::CmdGroup(group_id) => {
                let mut file = self.quick_commands_store.quick_commands_file();
                let ids: Vec<String> = file
                    .groups
                    .iter()
                    .filter(|group| group.id != file.default_group)
                    .map(|group| group.id.clone())
                    .collect();
                for group in &mut file.groups {
                    group.groups.retain(|id| id != group_id);
                }
                if index >= 1 && index <= ids.len() {
                    if let Some(group) = file.groups.iter_mut().find(|g| g.id == ids[index - 1]) {
                        group.groups.push(group_id.clone());
                    }
                }
                self.commit_command_groups(file, cx);
            }
            PanelDropdown::CmdSession(profile_id) => {
                let mut file = self.quick_commands_store.quick_commands_file();
                let ids: Vec<String> = file.groups.iter().map(|group| group.id.clone()).collect();
                for group in &mut file.groups {
                    group.sessions.retain(|id| id != profile_id);
                }
                if index >= 1 && index <= ids.len() {
                    if let Some(group) = file.groups.iter_mut().find(|g| g.id == ids[index - 1]) {
                        group.sessions.push(profile_id.clone());
                    }
                }
                self.commit_command_groups(file, cx);
            }
        }
        cx.notify();
    }

    /// Anchored dropdown overlay for binding-table selects (rendered at root).
    pub(super) fn render_config_panel_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.settings_ui.open {
            return None;
        }
        let kind = self.settings_ui.config_panels.dropdown.clone()?;
        let p = self.palette();
        let (vw, vh) = self.viewport;
        let options = self.panel_dropdown_options(&kind);
        let anchor = self
            .settings_ui
            .config_panels
            .dropdown_anchors
            .borrow()
            .get(&PanelAnchorKey::from_kind(&kind))
            .copied();
        let width = anchor
            .map(|bounds| f32::from(bounds.size.width))
            .unwrap_or(p.metric(MetricsKey::SelectWidth))
            .max(p.metric(MetricsKey::ControlWidthNumeric));
        let select_kind = kind.clone();
        let panel = dropdown_panel(
            &p,
            "config-panel-dropdown",
            "config-panel-dropdown-row",
            width,
            p.metric(MetricsKey::DropdownMaxHeight),
            options,
            None,
            cx,
            move |this, idx, _label, _window, cx| {
                this.apply_panel_dropdown_choice(&select_kind, idx, cx);
            },
        );
        let offset_y = p.metric(MetricsKey::DropdownOffsetY);
        let snap_margin = p.metric(MetricsKey::SpaceSm);
        let fallback_left = p.metric(MetricsKey::NavWidth) + p.metric(MetricsKey::SpaceSm);
        let fallback_top = self.top_bar_height() + p.metric(MetricsKey::SpaceMd);
        let menu = match anchor {
            Some(target) => deferred(
                anchored()
                    .attach(target, Anchor::BottomLeft)
                    .anchor(Anchor::TopLeft)
                    .offset(point(px(0.), px(offset_y)))
                    .snap_to_window_with_margin(px(snap_margin))
                    .child(panel),
            )
            .with_priority(10)
            .into_any_element(),
            None => deferred(
                anchored()
                    .position(point(px(fallback_left), px(fallback_top)))
                    .snap_to_window_with_margin(px(snap_margin))
                    .child(panel),
            )
            .with_priority(10)
            .into_any_element(),
        };
        let anchors = self.settings_ui.config_panels.dropdown_anchors.clone();
        let close_kind = kind.clone();
        let close_left = move |this: &mut GuiApp,
                               event: &gpui::MouseDownEvent,
                               _window: &mut Window,
                               cx: &mut Context<GuiApp>| {
            let key = PanelAnchorKey::from_kind(&close_kind);
            let on_trigger = anchors.borrow().get(&key).is_some_and(|bounds| {
                let pos = event.position;
                pos.x >= bounds.origin.x
                    && pos.x <= bounds.origin.x + bounds.size.width
                    && pos.y >= bounds.origin.y
                    && pos.y <= bounds.origin.y + bounds.size.height
            });
            if !on_trigger {
                this.settings_ui.config_panels.dropdown = None;
                cx.notify();
            }
        };
        let close_right = |this: &mut GuiApp,
                           _event: &gpui::MouseDownEvent,
                           _window: &mut Window,
                           cx: &mut Context<GuiApp>| {
            this.settings_ui.config_panels.dropdown = None;
            cx.notify();
        };
        Some(
            div()
                .id("config-panel-dropdown-backdrop")
                .absolute()
                .left(rp(0.0))
                .top(rp(0.0))
                .w(px(vw))
                .h(px(vh))
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(close_left))
                .on_mouse_down(MouseButton::Right, cx.listener(close_right))
                .child(menu)
                .into_any_element(),
        )
    }

    pub(super) fn panel_select(
        &self,
        p: &Palette,
        id: impl Into<SharedString>,
        label: String,
        kind: PanelDropdown,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let anchors = self.settings_ui.config_panels.dropdown_anchors.clone();
        let key = PanelAnchorKey::from_kind(&kind);
        anchored_select(
            p,
            id,
            label,
            Some(p.metric(MetricsKey::SelectWidth)),
            open,
            false,
            false,
            key,
            anchors,
            cx,
            move |this, cx| this.toggle_panel_dropdown(kind.clone(), cx),
        )
    }
}

fn panel_tabs(
    p: &Palette,
    prefix: &str,
    active: &str,
    entries: Vec<(
        &'static str,
        String,
        Box<dyn Fn(&mut GuiApp, &mut Context<GuiApp>)>,
    )>,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let items = entries
        .into_iter()
        .map(|(id, label, on_click)| {
            TabStripItem::new(
                format!("config-tab-{prefix}-{id}"),
                label,
                id == active,
                move |this, _window, cx| on_click(this, cx),
            )
        })
        .collect();
    tab_strip(p, items, cx)
}

pub(super) fn panel_section_header(
    p: &Palette,
    title: String,
    action: Option<AnyElement>,
    _first: bool,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .w_full()
        .mb(p.metric_rem(MetricsKey::SpaceSm))
        .child(
            div()
                .text_size(p.text_metric(MetricsKey::TextBody))
                .line_height(p.text_metric(MetricsKey::LineHeightBody))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text_primary)
                .child(SharedString::from(title)),
        )
        .children(action)
        .into_any_element()
}

/// List card chrome (rows carry their own list padding; `bg.card` + subtle
/// border + `radius.lg` per scheme A).
pub(super) fn panel_card(p: &Palette) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .rounded(p.metric_rem(MetricsKey::RadiusLg))
        .bg(p.bg_card)
        .border(p.metric_rem(MetricsKey::BorderWidth))
        .border_color(p.border_subtle)
        .overflow_hidden()
}

pub(super) fn panel_row_container(p: &Palette, first: bool) -> gpui::Div {
    let mut row = div()
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .w_full()
        .min_h(p.metric_rem(MetricsKey::ListRowHeight))
        .px(p.metric_rem(MetricsKey::ListRowPaddingX))
        .py(p.metric_rem(MetricsKey::SpaceXs));
    if !first {
        row = row
            .border_t(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_subtle);
    }
    row
}

fn panel_control_col(p: &Palette, control: AnyElement) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_end()
        .w(p.metric_rem(MetricsKey::SelectWidth))
        .flex_shrink_0()
        .child(control)
        .into_any_element()
}

pub(super) struct PanelBindingChild {
    pub name: String,
    pub control: AnyElement,
}

pub(super) struct PanelBindingGroup {
    /// Stable key within the panel (`profile group id` or `__ungrouped`).
    pub key: String,
    pub dot: Option<gpui::Rgba>,
    pub name: String,
    pub control: Option<AnyElement>,
    pub children: Vec<PanelBindingChild>,
}

/// Unified "scope → binding/permission" list used by session logging, highlight
/// binding, quick-command binding and MCP session access. A subtle right-hand
/// column label sits above one rounded card per profile group: tinted,
/// collapsible group header (chevron + color dot + semibold name + right
/// control), indented child session rows sharing the same control column, and a
/// separate card for ungrouped sessions. Stable row ids are required so GPUI
/// repaints hover feedback immediately when the pointer leaves a row.
pub(super) fn panel_binding_list(
    p: &Palette,
    panel_key: &'static str,
    right_header: String,
    groups: Vec<PanelBindingGroup>,
    collapsed: &HashSet<String>,
    empty_text: Option<String>,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let dot_size = p.metric_rem(MetricsKey::SpaceSm);
    let child_pl = rp(
        p.metric(MetricsKey::ListRowPaddingX)
            + p.metric(MetricsKey::IconSizeInline)
            + p.metric(MetricsKey::SpaceSm) * 3.0,
    );
    let header = div()
        .flex()
        .items_center()
        .justify_end()
        .w_full()
        .h(p.metric_rem(MetricsKey::SpaceLg))
        .px(p.metric_rem(MetricsKey::SpaceXs))
        .text_size(p.text_metric(MetricsKey::TextDesc))
        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text_muted)
        .child(
            div()
                .w(p.metric_rem(MetricsKey::SelectWidth))
                .flex_shrink_0()
                .flex()
                .justify_end()
                .child(SharedString::from(right_header)),
        );

    let mut list = div()
        .flex()
        .flex_col()
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .w_full();
    if groups.is_empty() {
        if let Some(text) = empty_text {
            list = list.child(
                panel_card(p).child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w_full()
                        .min_h(p.metric_rem(MetricsKey::RowMinHeight))
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .text_color(p.text_muted)
                        .child(SharedString::from(text)),
                ),
            );
        }
    }
    for (group_idx, group) in groups.into_iter().enumerate() {
        let collapse_key = format!("{panel_key}:{}", group.key);
        let is_collapsed = collapsed.contains(&collapse_key);
        let key_for_click = collapse_key.clone();
        let toggle_click = cx.listener(move |this: &mut GuiApp, _: &ClickEvent, _window, cx| {
            let set = &mut this.settings_ui.config_panels.binding_collapsed;
            if !set.remove(&key_for_click) {
                set.insert(key_for_click.clone());
            }
            cx.notify();
        });
        let mut card = panel_card(p);
        let dot = match group.dot {
            Some(color) => div()
                .w(dot_size)
                .h(dot_size)
                .rounded_full()
                .flex_shrink_0()
                .bg(color)
                .border(p.metric_rem(MetricsKey::BorderWidth))
                .border_color(p.border_strong)
                .into_any_element(),
            None => div()
                .w(dot_size)
                .h(dot_size)
                .rounded_full()
                .flex_shrink_0()
                .bg(p.bg_active)
                .border(p.metric_rem(MetricsKey::BorderWidth))
                .border_color(p.border_default)
                .into_any_element(),
        };
        let group_name = group.name.clone();
        let mut head = div()
            .id(SharedString::from(format!(
                "binding-group-row-{panel_key}-{group_idx}"
            )))
            .flex()
            .items_center()
            .w_full()
            .h(p.metric_rem(MetricsKey::ListGroupHeight))
            .px(p.metric_rem(MetricsKey::ListRowPaddingX))
            .bg(p.bg_canvas)
            .hover(|style| style.bg(p.bg_hover))
            .child(
                div()
                    .id(SharedString::from(format!(
                        "binding-group-toggle-{panel_key}-{group_idx}"
                    )))
                    .accessibility_id(format!(
                        "binding-group-toggle-{panel_key}-{group_idx}"
                    ))
                    .test_support()
                    .role(Role::Button)
                    .aria_label(group_name)
                    .aria_expanded(!is_collapsed)
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .flex_1()
                    .min_w(rp(0.0))
                    .h_full()
                    .cursor_pointer()
                    .on_click(toggle_click)
                    .child(ui_icon_inline(
                        if is_collapsed { "chevron-right" } else { "chevron-down" },
                        p,
                        p.text_muted,
                    ))
                    .child(dot)
                    .child(
                        div()
                            .flex_1()
                            .min_w(rp(0.0))
                            .text_size(p.text_metric(MetricsKey::TextBody))
                            .line_height(p.text_metric(MetricsKey::LineHeightBody))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(SharedString::from(group.name)),
                    ),
            );
        if let Some(control) = group.control {
            head = head.child(panel_control_col(p, control));
        } else {
            head = head.child(div().w(p.metric_rem(MetricsKey::SelectWidth)).flex_shrink_0());
        }
        card = card.child(head);
        if !is_collapsed {
            for (child_idx, child) in group.children.into_iter().enumerate() {
                card = card.child(
                    div()
                        .id(SharedString::from(format!(
                            "binding-child-{panel_key}-{group_idx}-{child_idx}"
                        )))
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .w_full()
                        .min_h(p.metric_rem(MetricsKey::ListRowHeight))
                        .pl(child_pl)
                        .pr(p.metric_rem(MetricsKey::ListRowPaddingX))
                        .py(p.metric_rem(MetricsKey::SpaceXs))
                        .border_t(p.metric_rem(MetricsKey::BorderWidth))
                        .border_color(p.border_subtle)
                        .bg(p.bg_card)
                        .hover(|style| style.bg(p.bg_hover))
                        .child(
                            div()
                                .flex_1()
                                .min_w(rp(0.0))
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                                .text_color(p.text_primary)
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(SharedString::from(child.name)),
                        )
                        .child(panel_control_col(p, child.control)),
                );
            }
        }
        list = list.child(card.into_any_element());
    }
    div()
        .flex()
        .flex_col()
        .gap(p.metric_rem(MetricsKey::SpaceXs))
        .w_full()
        .child(header)
        .child(list)
        .into_any_element()
}

/// Standalone card row using the same control column as [`panel_binding_list`],
/// for global/binding-wide switches such as MCP ungrouped/temporary sessions.
pub(super) fn panel_binding_setting_row(
    p: &Palette,
    title: String,
    desc: Option<String>,
    control: AnyElement,
    errors: Vec<(String, bool)>,
) -> AnyElement {
    let mut left = div()
        .flex()
        .flex_col()
        .gap(p.metric_rem(MetricsKey::SpaceXxs))
        .flex_1()
        .min_w(rp(0.0))
        .child(
            div()
                .text_size(p.text_metric(MetricsKey::TextBody))
                .line_height(p.text_metric(MetricsKey::LineHeightBody))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text_primary)
                .child(SharedString::from(title)),
        );
    if let Some(desc) = desc {
        left = left.child(
            div()
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                .text_color(p.text_muted)
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(SharedString::from(desc)),
        );
    }
    for (message, is_error) in errors {
        left = left.child(
            div()
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                .text_color(if is_error { p.danger } else { p.warning })
                .child(SharedString::from(message)),
        );
    }
    panel_card(p)
        .mt(p.metric_rem(MetricsKey::SpaceSm))
        .child(
            div()
                .flex()
                .items_center()
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .w_full()
                .min_h(p.metric_rem(MetricsKey::ListRowHeight))
                .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                .py(p.metric_rem(MetricsKey::SpaceSm))
                .child(left)
                .child(panel_control_col(p, control)),
        )
        .into_any_element()
}

pub(super) fn panel_group_dot(p: &Palette, raw: &str) -> gpui::Rgba {
    let raw = raw.trim();
    if raw.is_empty() {
        return p.text_muted;
    }
    raw.parse::<dotterm_theme::Color>()
        .map(to_gpui)
        .unwrap_or(p.text_muted)
}

// ---------------------------------------------------------------------------
// Logging page (session logging; app diagnostics live on the About page)
// ---------------------------------------------------------------------------

fn logging_field_errors(form: &LoggingForm) -> HashMap<&'static str, String> {
    validate_logging_form(form)
        .into_iter()
        .map(|(field, detail)| {
            let message = if field == "dir" {
                t("settings.logging.dir_invalid")
            } else {
                t_args("settings.logging.range_hint", &[("range", detail)])
            };
            (field, message)
        })
        .collect()
}

impl GuiApp {
    pub(super) fn render_config_logging(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let form = self.settings_ui.config_panels.logging.clone();
        let err_map = logging_field_errors(&form);
        let active_tab = self.settings_ui.config_panels.log_tab;
        let open_kind = self.settings_ui.config_panels.dropdown.clone();
        let binding_collapsed = self.settings_ui.config_panels.binding_collapsed.clone();
        let field_err = |key: &str| err_map.get(key).cloned();
        let numeric_width = p.metric(MetricsKey::ControlWidthNumeric);
        let select_width = p.metric(MetricsKey::SelectWidth);

        let tabs = panel_tabs(
            p,
            "log",
            active_tab.id(),
            LogTab::ALL
                .iter()
                .map(|tab| {
                    (
                        tab.id(),
                        t(tab.title_key()),
                        Box::new(move |this: &mut GuiApp, cx: &mut Context<GuiApp>| {
                            this.set_log_tab(*tab, cx);
                        }) as Box<dyn Fn(&mut GuiApp, &mut Context<GuiApp>)>,
                    )
                })
                .collect(),
            cx,
        );

        let mut body: Vec<AnyElement> = Vec::new();
        match active_tab {
            LogTab::Record => {
                let defaults_rows = vec![
                    FormRow::new(t("settings.logging.default_enabled"))
                        .description(t("settings.logging.default_enabled_desc"))
                        .control(toggle_switch(
                            "log-sess-enabled",
                            p,
                            form.sessions_enabled,
                            cx,
                            move |this, cx| {
                                this.settings_ui.config_panels.logging.sessions_enabled =
                                    !form.sessions_enabled;
                                this.commit_logging(cx);
                            },
                        ))
                        .render(p),
                    FormRow::new(t("settings.logging.timestamps"))
                        .control(toggle_switch(
                            "log-sess-timestamps",
                            p,
                            form.sessions_timestamps,
                            cx,
                            move |this, cx| {
                                this.settings_ui.config_panels.logging.sessions_timestamps =
                                    !form.sessions_timestamps;
                                this.commit_logging(cx);
                            },
                        ))
                        .render(p),
                    FormRow::new(t("settings.logging.format"))
                        .width(select_width)
                        .control({
                            let kind = PanelDropdown::LogFormat;
                            self.panel_select(
                                p,
                                "log-sess-format",
                                t_o(&form.sessions_format),
                                kind.clone(),
                                open_kind.as_ref() == Some(&kind),
                                cx,
                            )
                        })
                        .render(p),
                    FormRow::new(t("settings.logging.timezone"))
                        .width(select_width)
                        .control({
                            let kind = PanelDropdown::LogTimezone;
                            self.panel_select(
                                p,
                                "log-tz",
                                t_o(&form.timezone),
                                kind.clone(),
                                open_kind.as_ref() == Some(&kind),
                                cx,
                            )
                        })
                        .render(p),
                ];
                body.push(section_card(
                    p,
                    Some(&t("settings.logging.section.defaults")),
                    defaults_rows,
                ));

                let content_rows = vec![
                    FormRow::new(t("settings.logging.terminal_input"))
                        .description(t("settings.logging.terminal_input_desc"))
                        .control(toggle_switch(
                            "log-terminal-input",
                            p,
                            form.terminal_input,
                            cx,
                            move |this, cx| {
                                this.settings_ui.config_panels.logging.terminal_input =
                                    !form.terminal_input;
                                this.commit_logging(cx);
                            },
                        ))
                        .render(p),
                    FormRow::new(t("settings.logging.environment"))
                        .control(toggle_switch(
                            "log-environment",
                            p,
                            form.environment,
                            cx,
                            move |this, cx| {
                                this.settings_ui.config_panels.logging.environment =
                                    !form.environment;
                                this.commit_logging(cx);
                            },
                        ))
                        .render(p),
                ];
                body.push(section_card(
                    p,
                    Some(&t("settings.logging.section.content")),
                    content_rows,
                ));
            }
            LogTab::Rotate => {
                let default_dir = dotterm_logging::default_log_root()
                    .join("sessions")
                    .to_string_lossy()
                    .to_string();
                let dir_value = form.sessions_dir.trim().to_string();
                let dir_error = field_err("dir");
                let dir_invalid = dir_error.is_some();
                let dir_box = readonly_field(
                    p,
                    &dir_value,
                    &default_dir,
                    None,
                    0.0,
                    dir_invalid,
                    true,
                );
                let choose_dir = icon_button(
                    p,
                    "log-sess-dir-choose",
                    "folder",
                    IconButtonOptions {
                        tooltip: Some(t("settings.logging.dir_choose")),
                        aria_label: Some(t("settings.logging.dir_choose")),
                        ..Default::default()
                    },
                    cx,
                    |this, _window, cx| this.choose_logging_dir(cx),
                );
                let dir_control = div()
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceXs))
                    .w_full()
                    .child(div().flex_1().min_w(rp(0.0)).child(dir_box))
                    .child(choose_dir)
                    .into_any_element();
                let storage_rows = vec![FormRow::new(t("settings.logging.dir"))
                    .description(t("settings.logging.dir_desc"))
                    .width(p.metric(MetricsKey::ControlWidth))
                    .control(dir_control)
                    .errors(dir_error.map(|msg| vec![(msg, true)]).unwrap_or_default())
                    .render(p)];
                body.push(section_card(
                    p,
                    Some(&t("settings.logging.section.storage")),
                    storage_rows,
                ));

                let size_error = field_err("sessions_max_size_mb");
                let files_error = field_err("sessions_max_files");
                let age_error = field_err("sessions_max_age_days");
                let size_input = {
                    let e = self.config_input(
                        "log-sess-size",
                        &form.sessions_max_size_mb,
                        false,
                        window,
                        cx,
                    );
                    input_box(p, Some(e), numeric_width, size_error.is_some())
                };
                let files_input = {
                    let e = self.config_input(
                        "log-sess-files",
                        &form.sessions_max_files,
                        false,
                        window,
                        cx,
                    );
                    input_box(p, Some(e), numeric_width, files_error.is_some())
                };
                let age_input = {
                    let e = self.config_input(
                        "log-sess-age",
                        &form.sessions_max_age_days,
                        false,
                        window,
                        cx,
                    );
                    input_box(p, Some(e), numeric_width, age_error.is_some())
                };
                let rotation_rows = vec![
                    FormRow::new(t("settings.logging.rotation_schedule"))
                        .width(select_width)
                        .control({
                            let kind = PanelDropdown::LogSchedule;
                            self.panel_select(
                                p,
                                "log-sess-sched",
                                t_o(&form.sessions_schedule),
                                kind.clone(),
                                open_kind.as_ref() == Some(&kind),
                                cx,
                            )
                        })
                        .render(p),
                    FormRow::new(t("settings.logging.max_size_mb"))
                        .width(numeric_width)
                        .control(size_input)
                        .errors(size_error.map(|msg| vec![(msg, true)]).unwrap_or_default())
                        .render(p),
                    FormRow::new(t("settings.logging.max_files"))
                        .width(numeric_width)
                        .control(files_input)
                        .errors(files_error.map(|msg| vec![(msg, true)]).unwrap_or_default())
                        .render(p),
                    FormRow::new(t("settings.logging.max_age_days"))
                        .description(t("settings.logging.max_age_desc"))
                        .width(numeric_width)
                        .control(age_input)
                        .errors(age_error.map(|msg| vec![(msg, true)]).unwrap_or_default())
                        .render(p),
                    FormRow::new(t("settings.logging.compress"))
                        .control(toggle_switch(
                            "log-sess-compress",
                            p,
                            form.sessions_compress,
                            cx,
                            move |this, cx| {
                                this.settings_ui.config_panels.logging.sessions_compress =
                                    !form.sessions_compress;
                                this.commit_logging(cx);
                            },
                        ))
                        .render(p),
                ];
                body.push(section_card(
                    p,
                    Some(&t("settings.logging.section.rotation")),
                    rotation_rows,
                ));
            }
            LogTab::Groups => {
                let groups = self.panel_profile_groups();
                let group_sessions: Vec<(PanelGroup, Vec<(String, String)>)> = groups
                    .into_iter()
                    .map(|group| {
                        let sessions = self.panel_group_sessions(Some(&group.id));
                        (group, sessions)
                    })
                    .collect();
                let ungrouped = self.panel_group_sessions(None);
                let mut binding_groups: Vec<PanelBindingGroup> = Vec::new();
                for (group, sessions) in group_sessions {
                    let group_enabled = form
                        .sessions_group_defaults
                        .get(&group.id)
                        .copied()
                        .unwrap_or(form.sessions_enabled);
                    let gid = group.id.clone();
                    let group_toggle = toggle_switch(
                        SharedString::from(format!("log-group-enabled-{}", group.id)),
                        p,
                        group_enabled,
                        cx,
                        move |this, cx| {
                            this.set_logging_group_default(&gid, !group_enabled, cx);
                        },
                    );
                    let mut children = Vec::new();
                    for (id, name) in sessions {
                        let inherited = form
                            .sessions_group_defaults
                            .get(&group.id)
                            .copied()
                            .unwrap_or(form.sessions_enabled);
                        let enabled = form
                            .sessions_profile_defaults
                            .get(&id)
                            .copied()
                            .unwrap_or(inherited);
                        let pid = id.clone();
                        let toggle = toggle_switch(
                            SharedString::from(format!("log-profile-enabled-{id}")),
                            p,
                            enabled,
                            cx,
                            move |this, cx| {
                                this.set_logging_profile_default(&pid, !enabled, cx);
                            },
                        );
                        children.push(PanelBindingChild {
                            name,
                            control: toggle,
                        });
                    }
                    binding_groups.push(PanelBindingGroup {
                        key: group.id.clone(),
                        dot: Some(panel_group_dot(p, &group.color)),
                        name: group.name,
                        control: Some(group_toggle),
                        children,
                    });
                }
                let mut ungrouped_children = Vec::new();
                for (id, name) in ungrouped {
                    let enabled = form
                        .sessions_profile_defaults
                        .get(&id)
                        .copied()
                        .unwrap_or(form.sessions_enabled);
                    let pid = id.clone();
                    let toggle = toggle_switch(
                        SharedString::from(format!("log-profile-enabled-{id}")),
                        p,
                        enabled,
                        cx,
                        move |this, cx| {
                            this.set_logging_profile_default(&pid, !enabled, cx);
                        },
                    );
                    ungrouped_children.push(PanelBindingChild {
                        name,
                        control: toggle,
                    });
                }
                if !ungrouped_children.is_empty() {
                    binding_groups.push(PanelBindingGroup {
                        key: "__ungrouped".to_string(),
                        dot: None,
                        name: t("settings.common.ungrouped"),
                        control: None,
                        children: ungrouped_children,
                    });
                }
                body.push(panel_binding_list(
                    p,
                    "log",
                    t("settings.logging.column.default_record"),
                    binding_groups,
                    &binding_collapsed,
                    None,
                    cx,
                ));
            }
        }

        PageShell::new(t("settings.nav.logging"))
            .description(t("settings.logging.description"))
            .child(div().mb(p.metric_rem(MetricsKey::SpaceMd)).child(tabs))
            .children(body)
            .render(p)
    }

    pub(super) fn commit_logging(&mut self, cx: &mut Context<Self>) {
        self.sync_logging_form_from_inputs();
        let form = self.settings_ui.config_panels.logging.clone();
        if !validate_logging_form(&form).is_empty() {
            cx.notify();
            return;
        }
        self.settings_apply_patch(cx, true, move |yaml| patch_logging_form(yaml, &form));
        self.notice_success(t("settings.logging.saved"), cx);
    }

    /// Numeric logging inputs apply immediately with a short debounce; invalid
    /// values stay inline and are not persisted.
    pub(super) fn on_logging_numeric_input(&mut self, _key: &str, cx: &mut Context<Self>) {
        self.sync_logging_form_from_inputs();
        let form = self.settings_ui.config_panels.logging.clone();
        if !validate_logging_form(&form).is_empty() {
            cx.notify();
            return;
        }
        self.settings_apply_patch(cx, false, move |yaml| patch_logging_form(yaml, &form));
        cx.notify();
    }

    pub(super) fn set_logging_group_default(
        &mut self,
        group_id: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui
            .config_panels
            .logging
            .sessions_group_defaults
            .insert(group_id.to_string(), enabled);
        self.commit_logging(cx);
    }

    pub(super) fn set_logging_profile_default(
        &mut self,
        profile_id: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui
            .config_panels
            .logging
            .sessions_profile_defaults
            .insert(profile_id.to_string(), enabled);
        self.commit_logging(cx);
    }

    pub(super) fn choose_logging_dir(&mut self, cx: &mut Context<Self>) {
        let options = PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(SharedString::from(t("settings.logging.dir_choose_prompt"))),
        };
        let receiver = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let dir = dir.to_string_lossy().to_string();
            let _ = this.update(cx, |this, cx| {
                this.settings_ui.config_panels.logging.sessions_dir = dir;
                this.commit_logging(cx);
            });
        })
        .detach();
    }

    fn sync_logging_form_from_inputs(&mut self) {
        let v = &self.settings_ui.config_panels.values;
        let get = |k: &str, fallback: &str| {
            v.get(k)
                .cloned()
                .unwrap_or_else(|| fallback.to_string())
        };
        let f = &mut self.settings_ui.config_panels.logging;
        f.sessions_max_size_mb = get("log-sess-size", &f.sessions_max_size_mb);
        f.sessions_max_files = get("log-sess-files", &f.sessions_max_files);
        f.sessions_max_age_days = get("log-sess-age", &f.sessions_max_age_days);
    }
}

pub(super) fn t_o(key: &str) -> String {
    match key {
        "trace" => t("settings.logging.opt.trace"),
        "debug" => t("settings.logging.opt.debug"),
        "info" => t("settings.logging.opt.info"),
        "warn" => t("settings.logging.opt.warn"),
        "error" => t("settings.logging.opt.error"),
        "local" => t("settings.logging.opt.local"),
        "utc" => t("settings.logging.opt.utc"),
        "hourly" => t("settings.logging.opt.hourly"),
        "daily" => t("settings.logging.opt.daily"),
        "weekly" => t("settings.logging.opt.weekly"),
        "none" => t("settings.logging.opt.none"),
        "text" => t("settings.logging.opt.text"),
        "jsonl" => t("settings.logging.opt.jsonl"),
        "raw" => t("settings.logging.opt.raw"),
        _ => key.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Highlights page (tabs: groups / session binding)
// ---------------------------------------------------------------------------

impl GuiApp {
    pub(super) fn toggle_highlights_enabled(&mut self, cx: &mut Context<Self>) {
        self.settings.highlights_enabled = !self.settings.highlights_enabled;
        self.settings_ui.config_panels.logging.highlights_enabled = self.settings.highlights_enabled;
        self.commit_highlights(cx);
    }

    pub(super) fn render_config_highlights(
        &mut self,
        p: &Palette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active_tab = self.settings_ui.config_panels.hl_tab;
        let group = self.settings_ui.config_panels.hl_group.clone();
        let enabled = self.settings.highlights_enabled;
        let open_kind = self.settings_ui.config_panels.dropdown.clone();
        let binding_collapsed = self.settings_ui.config_panels.binding_collapsed.clone();

        let tabs = panel_tabs(
            p,
            "hl",
            active_tab.id(),
            HighlightTab::ALL
                .iter()
                .map(|tab| {
                    (
                        tab.id(),
                        t(tab.title_key()),
                        Box::new(move |this: &mut GuiApp, cx: &mut Context<GuiApp>| {
                            this.set_hl_tab(*tab, cx);
                        }) as Box<dyn Fn(&mut GuiApp, &mut Context<GuiApp>)>,
                    )
                })
                .collect(),
            cx,
        );

        let mut body: Vec<AnyElement> = Vec::new();
        match active_tab {
            HighlightTab::Groups => {
                let group_entries: Vec<(String, String)> = self
                    .settings
                    .highlight_groups
                    .iter()
                    .map(|(id, cfg)| {
                        let name = if cfg.name.trim().is_empty() {
                            id.clone()
                        } else {
                            cfg.name.clone()
                        };
                        (id.clone(), name)
                    })
                    .collect();
                let default_selected = group.is_empty();
                let add_group = secondary_button(
                    p,
                    "settings-highlights-add-group",
                    t("settings.highlights.add_group"),
                    Some("plus"),
                    cx,
                    |this, _window, cx| {
                        this.set_group_dialog(
                            GroupDialogKind::Highlight,
                            Some(GroupDialog::default()),
                            cx,
                        );
                    },
                );
                body.push(panel_section_header(
                    p,
                    t("settings.highlights.groups"),
                    Some(add_group),
                    true,
                ));
                let dot = p.metric_rem(MetricsKey::SpaceSm);
                let dot_color = |selected: bool| {
                    if selected {
                        p.accent
                    } else {
                        p.text_secondary
                    }
                };
                let default_row = div()
                    .id("hl-group-default")
                    .accessibility_id("hl-group-default")
                    .test_support()
                    .role(Role::Button)
                    .aria_label(t("settings.highlights.default_group"))
                    .aria_selected(default_selected)
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .w_full()
                    .min_h(p.metric_rem(MetricsKey::ListRowHeight))
                    .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                    .cursor_pointer()
                    .bg(if default_selected { p.bg_active } else { p.bg_card })
                    .hover(|style| style.bg(p.bg_hover))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.settings_ui.config_panels.hl_group.clear();
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(dot)
                            .h(dot)
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(dot_color(default_selected)),
                    )
                    .child(
                        div()
                            .text_size(p.text_metric(MetricsKey::TextBody))
                            .line_height(p.text_metric(MetricsKey::LineHeightBody))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_primary)
                            .child(SharedString::from(t("settings.highlights.default_group"))),
                    );
                let mut group_card = panel_card(p).child(default_row);
                for (idx, (gid, name)) in group_entries.iter().enumerate() {
                    let selected = group == *gid;
                    let gid_click = gid.clone();
                    let gid_edit = gid.clone();
                    let gid_delete = gid.clone();
                    let row = div()
                        .id(SharedString::from(format!("hl-group-{gid}")))
                        .accessibility_id(format!("hl-group-{gid}"))
                        .test_support()
                        .role(Role::Button)
                        .aria_label(name.clone())
                        .aria_selected(selected)
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .w_full()
                        .min_h(p.metric_rem(MetricsKey::ListRowHeight))
                        .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                        .border_t(p.metric_rem(MetricsKey::BorderWidth))
                        .border_color(p.border_subtle)
                        .cursor_pointer()
                        .bg(if selected { p.bg_active } else { p.bg_card })
                        .hover(|style| style.bg(p.bg_hover))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            this.settings_ui.config_panels.hl_group = gid_click.clone();
                            cx.notify();
                        }))
                        .child(
                            div()
                                .w(dot)
                                .h(dot)
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(dot_color(selected)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(rp(0.0))
                                .text_size(p.text_metric(MetricsKey::TextBody))
                                .line_height(p.text_metric(MetricsKey::LineHeightBody))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_primary)
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(SharedString::from(name.clone())),
                        )
                        .child(icon_action_button(
                            p,
                            SharedString::from(format!("hl-group-edit-{idx}")),
                            "edit",
                            t("common.edit"),
                            false,
                            cx,
                            move |this, cx| {
                                let existing = this
                                    .settings
                                    .highlight_groups
                                    .get(&gid_edit)
                                    .cloned();
                                if let Some(cfg) = existing {
                                    let dialog = GroupDialog {
                                        edit_id: Some(gid_edit.clone()),
                                        name: cfg.name.clone(),
                                        error: None,
                                    };
                                    this.set_group_dialog(
                                        GroupDialogKind::Highlight,
                                        Some(dialog),
                                        cx,
                                    );
                                }
                            },
                        ))
                        .child(icon_action_button(
                            p,
                            SharedString::from(format!("hl-group-delete-{idx}")),
                            "trash",
                            t("common.delete"),
                            true,
                            cx,
                            move |this, cx| {
                                this.delete_highlight_group(&gid_delete, cx);
                            },
                        ));
                    group_card = group_card.child(row);
                }
                body.push(
                    group_card
                        .mb(p.metric_rem(MetricsKey::CardGap))
                        .into_any_element(),
                );

                let group_label = if group.is_empty() {
                    t("settings.highlights.default_group")
                } else {
                    self.settings
                        .highlight_groups
                        .get(&group)
                        .map(|cfg| {
                            if cfg.name.trim().is_empty() {
                                group.clone()
                            } else {
                                cfg.name.clone()
                            }
                        })
                        .unwrap_or_else(|| t("settings.highlights.default_group"))
                };
                let add_rule = primary_button(
                    p,
                    "settings-highlights-add-rule",
                    t("settings.highlights.add_rule"),
                    Some("plus"),
                    true,
                    cx,
                    |this, _window, cx| {
                        let group = this.settings_ui.config_panels.hl_group.clone();
                        this.open_highlight_rule_dialog(&group, None, cx);
                    },
                );
                body.push(panel_section_header(
                    p,
                    format!("{} · {group_label}", t("settings.highlights.rules_title")),
                    Some(add_rule),
                    false,
                ));
                let rules = self.current_highlight_rules();
                let mut rule_card = panel_card(p);
                if rules.is_empty() {
                    rule_card = rule_card.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w_full()
                            .min_h(p.metric_rem(MetricsKey::RowMinHeight))
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .text_color(p.text_muted)
                            .child(SharedString::from(t("settings.highlights.no_rules"))),
                    );
                } else {
                    for (idx, rule) in rules.iter().enumerate() {
                        let rule_id = rule.id.clone();
                        let rule_enabled = rule.enabled;
                        let name = rule.name.clone().unwrap_or_else(|| rule.id.clone());
                        let fg = rule
                            .style
                            .fg
                            .as_ref()
                            .map(|c| c.as_raw().to_string())
                            .unwrap_or_default();
                        let cur_group_toggle = group.clone();
                        let cur_group_edit = group.clone();
                        let cur_group_delete = group.clone();
                        let rid_toggle = rule_id.clone();
                        let rid_edit = rule_id.clone();
                        let rid_delete = rule_id.clone();
                        let mut row = div()
                            .id(SharedString::from(format!("hl-rule-row-{idx}")))
                            .flex()
                            .items_center()
                            .gap(p.metric_rem(MetricsKey::SpaceSm))
                            .w_full()
                            .min_h(p.metric_rem(MetricsKey::ListRowHeight))
                            .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                            .hover(|style| style.bg(p.bg_hover));
                        if idx > 0 {
                            row = row
                                .border_t(p.metric_rem(MetricsKey::BorderWidth))
                                .border_color(p.border_subtle);
                        }
                        let row = row
                            .child(toggle_switch(
                                SharedString::from(format!("hl-rule-toggle-{idx}")),
                                p,
                                rule_enabled,
                                cx,
                                move |this, cx| {
                                    this.update_highlight_rule(
                                        &cur_group_toggle,
                                        &rid_toggle,
                                        |rule| {
                                            rule.enabled = !rule.enabled;
                                        },
                                        cx,
                                    );
                                },
                            ))
                            .child(swatch_box(p, &fg))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(rp(0.0))
                                    .text_size(p.text_metric(MetricsKey::TextBody))
                                    .line_height(p.text_metric(MetricsKey::LineHeightBody))
                                    .text_color(if rule_enabled {
                                        p.text_primary
                                    } else {
                                        p.text_muted
                                    })
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(SharedString::from(name)),
                            )
                            .child(icon_action_button(
                                p,
                                SharedString::from(format!("hl-rule-edit-{idx}")),
                                "edit",
                                t("common.edit"),
                                false,
                                cx,
                                move |this, cx| {
                                    this.open_highlight_rule_dialog(
                                        &cur_group_edit,
                                        Some(&rid_edit),
                                        cx,
                                    );
                                },
                            ))
                            .child(icon_action_button(
                                p,
                                SharedString::from(format!("hl-rule-del-{idx}")),
                                "trash",
                                t("common.delete"),
                                true,
                                cx,
                                move |this, cx| {
                                    this.delete_highlight_rule(
                                        &cur_group_delete,
                                        &rid_delete,
                                        cx,
                                    );
                                },
                            ));
                        rule_card = rule_card.child(row);
                    }
                }
                body.push(rule_card.into_any_element());
            }
            HighlightTab::Binding => {
                let groups = self.panel_profile_groups();
                let group_rows: Vec<(PanelGroup, Vec<(String, String)>)> = groups
                    .into_iter()
                    .map(|group| {
                        let sessions = self.panel_group_sessions(Some(&group.id));
                        (group, sessions)
                    })
                    .collect();
                let ungrouped = self.panel_group_sessions(None);
                let mut binding_groups: Vec<PanelBindingGroup> = Vec::new();
                for (group, sessions) in group_rows {
                    let label = if let Some((id, cfg)) = self
                        .settings
                        .highlight_groups
                        .iter()
                        .find(|(_, cfg)| cfg.groups.iter().any(|id| id == &group.id))
                    {
                        if cfg.name.trim().is_empty() {
                            id.clone()
                        } else {
                            cfg.name.clone()
                        }
                    } else if self
                        .settings
                        .highlight_disabled_groups
                        .iter()
                        .any(|id| id == &group.id)
                    {
                        t("settings.common.highlight_off")
                    } else {
                        t("settings.common.default_group")
                    };
                    let kind = PanelDropdown::HlGroup(group.id.clone());
                    let select = self.panel_select(
                        p,
                        format!("hl-bind-group-{}", group.id),
                        label,
                        kind.clone(),
                        open_kind.as_ref() == Some(&kind),
                        cx,
                    );
                    let mut children = Vec::new();
                    for (id, name) in sessions {
                        let label = if let Some((gid, cfg)) = self
                            .settings
                            .highlight_groups
                            .iter()
                            .find(|(_, cfg)| cfg.sessions.iter().any(|sid| sid == &id))
                        {
                            if cfg.name.trim().is_empty() {
                                gid.clone()
                            } else {
                                cfg.name.clone()
                            }
                        } else if self
                            .settings
                            .highlight_disabled_sessions
                            .iter()
                            .any(|sid| sid == &id)
                        {
                            t("settings.common.highlight_off")
                        } else {
                            t("settings.common.follow_group")
                        };
                        let kind = PanelDropdown::HlSession(id.clone());
                        let select = self.panel_select(
                            p,
                            format!("hl-bind-session-{id}"),
                            label,
                            kind.clone(),
                            open_kind.as_ref() == Some(&kind),
                            cx,
                        );
                        children.push(PanelBindingChild {
                            name,
                            control: select,
                        });
                    }
                    binding_groups.push(PanelBindingGroup {
                        key: group.id.clone(),
                        dot: Some(panel_group_dot(p, &group.color)),
                        name: group.name,
                        control: Some(select),
                        children,
                    });
                }
                let mut ungrouped_children = Vec::new();
                for (id, name) in ungrouped {
                    let label = if let Some((gid, cfg)) = self
                        .settings
                        .highlight_groups
                        .iter()
                        .find(|(_, cfg)| cfg.sessions.iter().any(|sid| sid == &id))
                    {
                        if cfg.name.trim().is_empty() {
                            gid.clone()
                        } else {
                            cfg.name.clone()
                        }
                    } else if self
                        .settings
                        .highlight_disabled_sessions
                        .iter()
                        .any(|sid| sid == &id)
                    {
                        t("settings.common.highlight_off")
                    } else {
                        t("settings.common.default_group")
                    };
                    let kind = PanelDropdown::HlSession(id.clone());
                    let select = self.panel_select(
                        p,
                        format!("hl-bind-session-{id}"),
                        label,
                        kind.clone(),
                        open_kind.as_ref() == Some(&kind),
                        cx,
                    );
                    ungrouped_children.push(PanelBindingChild {
                        name,
                        control: select,
                    });
                }
                if !ungrouped_children.is_empty() {
                    binding_groups.push(PanelBindingGroup {
                        key: "__ungrouped".to_string(),
                        dot: None,
                        name: t("settings.common.ungrouped"),
                        control: None,
                        children: ungrouped_children,
                    });
                }
                body.push(panel_binding_list(
                    p,
                    "hl",
                    t("settings.highlights.column.group"),
                    binding_groups,
                    &binding_collapsed,
                    None,
                    cx,
                ));
            }
        }

        let master_row = FormRow::new(t("settings.highlights.enabled"))
            .description(t("settings.highlights.master_desc"))
            .control(toggle_switch(
                "settings-highlights-enabled",
                p,
                enabled,
                cx,
                |this, cx| this.toggle_highlights_enabled(cx),
            ))
            .render(p);
        PageShell::new(t("settings.nav.highlights"))
            .child(div().mb(p.metric_rem(MetricsKey::SpaceMd)).child(tabs))
            .child(section_card(p, None, vec![master_row]))
            .children(body)
            .render(p)
    }
}

// ---------------------------------------------------------------------------
// Quick commands page
// ---------------------------------------------------------------------------

impl GuiApp {
    pub(super) fn render_config_quick_commands(
        &mut self,
        p: &Palette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let file = self.quick_commands_store.quick_commands_file();
        let selected = self.settings_ui.config_panels.cmd_group.clone();
        let selected = if file.groups.iter().any(|g| g.id == selected) {
            selected
        } else {
            file.default_group.clone()
        };
        let group = file
            .groups
            .iter()
            .find(|g| g.id == selected)
            .cloned()
            .unwrap_or_else(QuickCommandGroup::default);
        let active_tab = self.settings_ui.config_panels.cmd_tab;
        let open_kind = self.settings_ui.config_panels.dropdown.clone();
        let binding_collapsed = self.settings_ui.config_panels.binding_collapsed.clone();
        let file_groups: Vec<(String, String, bool, Vec<String>, Vec<String>)> = file
            .groups
            .iter()
            .map(|g| {
                (
                    g.id.clone(),
                    g.name.clone(),
                    g.id == file.default_group,
                    g.groups.clone(),
                    g.sessions.clone(),
                )
            })
            .collect();

        let tabs = panel_tabs(
            p,
            "qcmd",
            active_tab.id(),
            CommandTab::ALL
                .iter()
                .map(|tab| {
                    (
                        tab.id(),
                        t(tab.title_key()),
                        Box::new(move |this: &mut GuiApp, cx: &mut Context<GuiApp>| {
                            this.set_cmd_tab(*tab, cx);
                        }) as Box<dyn Fn(&mut GuiApp, &mut Context<GuiApp>)>,
                    )
                })
                .collect(),
            cx,
        );

        let mut body: Vec<AnyElement> = Vec::new();
        match active_tab {
            CommandTab::Groups => {
                let add_group = secondary_button(
                    p,
                    "settings-quick-commands-add-group",
                    t("settings.quick_commands.add_group"),
                    Some("plus"),
                    cx,
                    |this, _window, cx| {
                        this.set_group_dialog(
                            GroupDialogKind::Command,
                            Some(GroupDialog::default()),
                            cx,
                        );
                    },
                );
                body.push(panel_section_header(
                    p,
                    t("settings.quick_commands.groups"),
                    Some(add_group),
                    true,
                ));
                let mut group_card = panel_card(p);
                for (idx, (gid, gname, is_default, _, _)) in file_groups.iter().enumerate() {
                    let selected_row = *gid == selected;
                    let gid_click = gid.clone();
                    let gid_default = gid.clone();
                    let gid_rename = gid.clone();
                    let gid_delete = gid.clone();
                    let mut row = div()
                        .id(SharedString::from(format!("cmd-group-row-{gid}")))
                        .accessibility_id(format!("cmd-group-row-{gid}"))
                        .test_support()
                        .role(Role::Button)
                        .aria_label(gname.clone())
                        .aria_selected(selected_row)
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .w_full()
                        .min_h(p.metric_rem(MetricsKey::ListRowHeight))
                        .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                        .cursor_pointer()
                        .bg(if selected_row { p.bg_active } else { p.bg_card })
                        .hover(|style| style.bg(p.bg_hover))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            this.settings_ui.config_panels.cmd_group = gid_click.clone();
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w(rp(0.0))
                                .flex()
                                .items_center()
                                .gap(p.metric_rem(MetricsKey::SpaceSm))
                                .child(
                                    div()
                                        .text_size(p.text_metric(MetricsKey::TextBody))
                                        .line_height(p.text_metric(MetricsKey::LineHeightBody))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.text_primary)
                                        .whitespace_nowrap()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .child(SharedString::from(gname.clone())),
                                )
                                .children((*is_default).then(|| {
                                    badge(
                                        t("settings.quick_commands.default_badge"),
                                        p.warning_tint,
                                        p.warning,
                                        p,
                                    )
                                })),
                        );
                    if !*is_default {
                        row = row.child(button(
                            p,
                            format!("cmd-group-default-{idx}"),
                            t("settings.quick_commands.set_default"),
                            ButtonOptions {
                                variant: ButtonVariant::Secondary,
                                icon: Some("star"),
                                ..Default::default()
                            },
                            cx,
                            move |this, _window, cx| {
                                this.set_default_command_group(&gid_default, cx);
                            },
                        ));
                    }
                    row = row.child(icon_action_button(
                        p,
                        SharedString::from(format!("cmd-group-rename-{idx}")),
                        "edit",
                        t("settings.highlights.rename_group"),
                        false,
                        cx,
                        move |this, cx| {
                            let existing = this
                                .quick_commands_store
                                .quick_commands_file()
                                .groups
                                .into_iter()
                                .find(|g| g.id == gid_rename);
                            let dialog = GroupDialog {
                                edit_id: Some(gid_rename.clone()),
                                name: existing
                                    .as_ref()
                                    .map(|g| g.name.clone())
                                    .unwrap_or_default(),
                                error: None,
                            };
                            this.set_group_dialog(
                                GroupDialogKind::Command,
                                Some(dialog),
                                cx,
                            );
                        },
                    ));
                    if !*is_default {
                        row = row.child(icon_action_button(
                            p,
                            SharedString::from(format!("cmd-group-delete-{idx}")),
                            "trash",
                            t("settings.highlights.delete_group"),
                            true,
                            cx,
                            move |this, cx| {
                                this.delete_command_group(&gid_delete, cx);
                            },
                        ));
                    }
                    if idx > 0 {
                        row = row
                            .border_t(p.metric_rem(MetricsKey::BorderWidth))
                            .border_color(p.border_subtle);
                    }
                    group_card = group_card.child(row);
                }
                body.push(
                    group_card
                        .mb(p.metric_rem(MetricsKey::CardGap))
                        .into_any_element(),
                );

                let group_name = if group.name.trim().is_empty() {
                    group.id.clone()
                } else {
                    group.name.clone()
                };
                let add_cmd_group = group.id.clone();
                let add_cmd = primary_button(
                    p,
                    "settings-quick-commands-add",
                    t("settings.quick_commands.add_command"),
                    Some("plus"),
                    true,
                    cx,
                    move |this, window, cx| {
                        this.open_command_dialog(&add_cmd_group, None, window, cx);
                    },
                );
                body.push(panel_section_header(
                    p,
                    format!("{} · {group_name}", t("settings.quick_commands.commands")),
                    Some(add_cmd),
                    false,
                ));
                let mut cmd_card = panel_card(p);
                if group.commands.is_empty() {
                    cmd_card = cmd_card.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w_full()
                            .min_h(p.metric_rem(MetricsKey::RowMinHeight))
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .text_color(p.text_muted)
                            .child(SharedString::from(t("settings.quick_commands.no_commands"))),
                    );
                } else {
                    for (idx, cmd) in group.commands.iter().enumerate() {
                        let cid = cmd.id.clone();
                        let name = cmd.name.clone().unwrap_or_else(|| cmd.id.clone());
                        let template = cmd.command.clone();
                        let sel = group.id.clone();
                        let sel_del = group.id.clone();
                        let cid_edit = cid.clone();
                        let cid_del = cid.clone();
                        let row = panel_row_container(p, idx == 0)
                            .id(SharedString::from(format!("cmd-row-{}", cmd.id)))
                            .hover(|style| style.bg(p.bg_hover))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                                    .flex_1()
                                    .min_w(rp(0.0))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .max_w(p.metric_rem(MetricsKey::SelectWidth))
                                            .text_size(p.text_metric(MetricsKey::TextBody))
                                            .line_height(p.text_metric(MetricsKey::LineHeightBody))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text_primary)
                                            .whitespace_nowrap()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(SharedString::from(name)),
                                    )
                                    .child(
                                        div()
                                            .w(p.metric_rem(MetricsKey::BorderWidth))
                                            .h(p.metric_rem(MetricsKey::SpaceMd))
                                            .flex_shrink_0()
                                            .bg(p.border_subtle),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(rp(0.0))
                                            .font_family(mono_font())
                                            .text_size(p.text_metric(MetricsKey::TextDesc))
                                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                                            .text_color(p.text_muted)
                                            .whitespace_nowrap()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(SharedString::from(template)),
                                    ),
                            )
                            .child(icon_action_button_window(
                                p,
                                SharedString::from(format!("cmd-edit-{idx}")),
                                "edit",
                                t("common.edit"),
                                false,
                                cx,
                                move |this, window, cx| {
                                    this.open_command_dialog(&sel, Some(&cid_edit), window, cx);
                                },
                            ))
                            .child(icon_action_button(
                                p,
                                SharedString::from(format!("cmd-del-{idx}")),
                                "trash",
                                t("common.delete"),
                                true,
                                cx,
                                move |this, cx| {
                                    this.delete_quick_command(&sel_del, &cid_del, cx);
                                },
                            ));
                        cmd_card = cmd_card.child(row);
                    }
                }
                body.push(cmd_card.into_any_element());
            }
            CommandTab::Binding => {
                let groups = self.panel_profile_groups();
                let group_rows: Vec<(PanelGroup, Vec<(String, String)>)> = groups
                    .into_iter()
                    .map(|group| {
                        let sessions = self.panel_group_sessions(Some(&group.id));
                        (group, sessions)
                    })
                    .collect();
                let ungrouped = self.panel_group_sessions(None);
                let mut binding_groups: Vec<PanelBindingGroup> = Vec::new();
                for (group, sessions) in group_rows {
                    let label = file_groups
                        .iter()
                        .find(|(_, _, _, bound_groups, _)| {
                            bound_groups.iter().any(|id| id == &group.id)
                        })
                        .map(|(_, name, _, _, _)| name.clone())
                        .unwrap_or_else(|| t("settings.common.default_group"));
                    let kind = PanelDropdown::CmdGroup(group.id.clone());
                    let select = self.panel_select(
                        p,
                        format!("cmd-bind-group-{}", group.id),
                        label,
                        kind.clone(),
                        open_kind.as_ref() == Some(&kind),
                        cx,
                    );
                    let mut children = Vec::new();
                    for (id, name) in sessions {
                        let label = file_groups
                            .iter()
                            .find(|(_, _, _, _, bound_sessions)| {
                                bound_sessions.iter().any(|sid| sid == &id)
                            })
                            .map(|(_, name, _, _, _)| name.clone())
                            .unwrap_or_else(|| t("settings.common.follow_group"));
                        let kind = PanelDropdown::CmdSession(id.clone());
                        let select = self.panel_select(
                            p,
                            format!("cmd-bind-session-{id}"),
                            label,
                            kind.clone(),
                            open_kind.as_ref() == Some(&kind),
                            cx,
                        );
                        children.push(PanelBindingChild {
                            name,
                            control: select,
                        });
                    }
                    binding_groups.push(PanelBindingGroup {
                        key: group.id.clone(),
                        dot: Some(panel_group_dot(p, &group.color)),
                        name: group.name,
                        control: Some(select),
                        children,
                    });
                }
                let mut ungrouped_children = Vec::new();
                for (id, name) in ungrouped {
                    let label = file_groups
                        .iter()
                        .find(|(_, _, _, _, bound_sessions)| {
                            bound_sessions.iter().any(|sid| sid == &id)
                        })
                        .map(|(_, name, _, _, _)| name.clone())
                        .unwrap_or_else(|| t("settings.common.default_group"));
                    let kind = PanelDropdown::CmdSession(id.clone());
                    let select = self.panel_select(
                        p,
                        format!("cmd-bind-session-{id}"),
                        label,
                        kind.clone(),
                        open_kind.as_ref() == Some(&kind),
                        cx,
                    );
                    ungrouped_children.push(PanelBindingChild {
                        name,
                        control: select,
                    });
                }
                if !ungrouped_children.is_empty() {
                    binding_groups.push(PanelBindingGroup {
                        key: "__ungrouped".to_string(),
                        dot: None,
                        name: t("settings.common.ungrouped"),
                        control: None,
                        children: ungrouped_children,
                    });
                }
                body.push(panel_binding_list(
                    p,
                    "cmd",
                    t("settings.quick_commands.column.group"),
                    binding_groups,
                    &binding_collapsed,
                    None,
                    cx,
                ));
            }
        }

        PageShell::new(t("settings.nav.quick_commands"))
            .child(div().mb(p.metric_rem(MetricsKey::SpaceMd)).child(tabs))
            .children(body)
            .render(p)
    }
}

// ---------------------------------------------------------------------------
// Highlight group / rule handlers
// ---------------------------------------------------------------------------

const HL_RULE_INPUT_KEYS: &[&str] = &[
    "hl-d-name",
    "hl-d-pattern",
    "hl-d-priority",
    "hl-d-fg",
    "hl-d-bg",
];

impl GuiApp {
    fn update_highlight_rule(
        &mut self,
        group: &str,
        rule_id: &str,
        update: impl FnOnce(&mut HighlightRule),
        cx: &mut Context<Self>,
    ) {
        if group.is_empty() {
            if let Some(rule) = self.settings.highlights.iter_mut().find(|r| r.id == rule_id) {
                update(rule);
            }
        } else if let Some(cfg) = self.settings.highlight_groups.get_mut(group) {
            if let Some(rule) = cfg.rules.iter_mut().find(|r| r.id == rule_id) {
                update(rule);
            }
        }
        self.commit_highlights(cx);
    }

    fn delete_highlight_rule(&mut self, group: &str, rule_id: &str, cx: &mut Context<Self>) {
        if group.is_empty() {
            self.settings.highlights.retain(|r| r.id != rule_id);
        } else if let Some(cfg) = self.settings.highlight_groups.get_mut(group) {
            cfg.rules.retain(|r| r.id != rule_id);
        }
        self.commit_highlights(cx);
    }

    fn open_highlight_rule_dialog(
        &mut self,
        group: &str,
        edit_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.clear_config_panel_inputs(HL_RULE_INPUT_KEYS);
        let existing = edit_id.and_then(|id| {
            let rules: &[HighlightRule] = if group.is_empty() {
                &self.settings.highlights
            } else {
                self.settings
                    .highlight_groups
                    .get(group)
                    .map(|g| g.rules.as_slice())
                    .unwrap_or(&[])
            };
            rules.iter().find(|r| r.id == id).cloned()
        });
        let dialog = match existing {
            Some(r) => HlRuleDialog {
                edit_id: Some(r.id.clone()),
                name: r.name.clone().unwrap_or_default(),
                pattern: r.pattern.clone(),
                match_mode: r.match_mode,
                scope: r.scope.raw_value().unwrap_or("both").to_string(),
                priority: r.priority.to_string(),
                fg: r.style.fg.as_ref().map(|c| c.as_raw().to_string()).unwrap_or_default(),
                bg: r.style.bg.as_ref().map(|c| c.as_raw().to_string()).unwrap_or_default(),
                bold: r.style.bold.unwrap_or(false),
                italic: r.style.italic.unwrap_or(false),
                underline: r.style.underline.unwrap_or(false),
                enabled: r.enabled,
                error: None,
            },
            None => HlRuleDialog {
                enabled: true,
                match_mode: HighlightMatchMode::Regex,
                scope: "both".into(),
                priority: "0".into(),
                ..Default::default()
            },
        };
        self.settings_ui.config_panels.hl_rule_dialog = Some(dialog);
        cx.notify();
    }

    fn submit_highlight_rule_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.settings_ui.config_panels.hl_rule_dialog.clone() else {
            return;
        };
        let panels = &mut self.settings_ui.config_panels;
        let fill = |key: &str, dst: &mut String| {
            if let Some(v) = panels.values.get(key) {
                *dst = v.clone();
            }
        };
        let mut d = dialog;
        fill("hl-d-name", &mut d.name);
        fill("hl-d-pattern", &mut d.pattern);
        fill("hl-d-priority", &mut d.priority);
        fill("hl-d-fg", &mut d.fg);
        fill("hl-d-bg", &mut d.bg);

        let group = self.settings_ui.config_panels.hl_group.clone();
        let existing_ids: Vec<String> = if group.is_empty() {
            self.settings.highlights.iter().map(|r| r.id.clone()).collect()
        } else {
            self.settings
                .highlight_groups
                .get(&group)
                .map(|cfg| cfg.rules.iter().map(|r| r.id.clone()).collect())
                .unwrap_or_default()
        };
        let id = d.edit_id.clone().unwrap_or_else(|| {
            unique_id_from_name(&d.name, "rule", |candidate| {
                existing_ids.iter().any(|id| id == candidate)
            })
        });
        let pattern = d.pattern.clone();
        if pattern.is_empty() || pattern.chars().count() > dotterm_logging::MAX_HIGHLIGHT_PATTERN_LEN {
            d.error = Some(t("settings.highlights.invalid_pattern"));
            self.settings_ui.config_panels.hl_rule_dialog = Some(d);
            cx.notify();
            return;
        }
        if let Err(e) = dotterm_logging::compile_highlight_pattern_for(
            &pattern,
            d.match_mode,
        ) {
            let _ = e;
            d.error = Some(t("settings.highlights.invalid_regex"));
            self.settings_ui.config_panels.hl_rule_dialog = Some(d);
            cx.notify();
            return;
        }
        let fg = match parse_color(&d.fg) {
            Ok(c) => c,
            Err(e) => {
                d.error = Some(e);
                self.settings_ui.config_panels.hl_rule_dialog = Some(d);
                cx.notify();
                return;
            }
        };
        let bg = match parse_color(&d.bg) {
            Ok(c) => c,
            Err(e) => {
                d.error = Some(e);
                self.settings_ui.config_panels.hl_rule_dialog = Some(d);
                cx.notify();
                return;
            }
        };
        let scope = dotterm_logging::HighlightScope::parse(&d.scope);
        if !scope.is_valid() {
            d.error = Some(t("settings.highlights.invalid_scope"));
            self.settings_ui.config_panels.hl_rule_dialog = Some(d);
            cx.notify();
            return;
        }
        let priority = d.priority.trim().parse::<i64>().unwrap_or(0);
        let mut style = HighlightStyle { fg, bg, ..Default::default() };
        apply_highlight_style_flags(&mut style, &d);
        let rule = HighlightRule {
            id: id.clone(),
            name: if d.name.trim().is_empty() { None } else { Some(d.name.trim().to_string()) },
            enabled: d.enabled,
            match_mode: d.match_mode,
            pattern,
            scope,
            style,
            priority,
            action: dotterm_logging::HighlightAction::Highlight,
        };
        if group.is_empty() {
            if let Some(existing) = self.settings.highlights.iter_mut().find(|r| r.id == id) {
                *existing = rule;
            } else {
                self.settings.highlights.push(rule);
            }
        } else if let Some(cfg) = self.settings.highlight_groups.get_mut(&group) {
            if let Some(existing) = cfg.rules.iter_mut().find(|r| r.id == id) {
                *existing = rule;
            } else {
                cfg.rules.push(rule);
            }
        }
        self.settings_ui.config_panels.hl_rule_dialog = None;
        self.clear_config_panel_inputs(HL_RULE_INPUT_KEYS);
        let _ = window;
        self.commit_highlights(cx);
    }

    fn delete_highlight_group(&mut self, group: &str, cx: &mut Context<Self>) {
        self.settings.highlight_groups.remove(group);
        self.settings_ui.config_panels.hl_group.clear();
        self.commit_highlights(cx);
    }

    fn submit_group_dialog(&mut self, kind: GroupDialogKind, cx: &mut Context<Self>) {
        let d = match kind {
            GroupDialogKind::Highlight => self.settings_ui.config_panels.hl_group_dialog.clone(),
            GroupDialogKind::Command => self.settings_ui.config_panels.cmd_group_dialog.clone(),
        };
        let Some(mut d) = d else { return };
        let panels = &mut self.settings_ui.config_panels;
        let name_key = match kind {
            GroupDialogKind::Highlight => "hl-g-name",
            GroupDialogKind::Command => "cmd-g-name",
        };
        if let Some(v) = panels.values.get(name_key) {
            d.name = v.clone();
        }
        let name = d.name.trim().to_string();
        if name.is_empty() {
            d.error = Some(t("settings.highlights.group_name_required"));
            self.set_group_dialog(kind, Some(d), cx);
            return;
        }
        match kind {
            GroupDialogKind::Highlight => {
                let (id, cfg) = match d.edit_id.clone() {
                    Some(old_id) => {
                        let mut cfg = self
                            .settings
                            .highlight_groups
                            .remove(&old_id)
                            .unwrap_or_default();
                        cfg.name = name;
                        (old_id, cfg)
                    }
                    None => {
                        let id = unique_id_from_name(&name, "hl-group", |candidate| {
                            self.settings.highlight_groups.contains_key(candidate)
                        });
                        let cfg = dotterm_logging::HighlightGroupConfig {
                            name: name.clone(),
                            enabled: true,
                            ..Default::default()
                        };
                        (id, cfg)
                    }
                };
                self.settings.highlight_groups.insert(id.clone(), cfg);
                self.settings_ui.config_panels.hl_group = id;
                self.settings_ui.config_panels.hl_group_dialog = None;
                self.clear_config_panel_inputs(&["hl-g-name"]);
                self.commit_highlights(cx);
            }
            GroupDialogKind::Command => {
                let mut file = self.quick_commands_store.quick_commands_file();
                let id = match d.edit_id.clone() {
                    Some(old_id) => {
                        if let Some(g) = file.groups.iter_mut().find(|g| g.id == old_id) {
                            g.name = name;
                        }
                        old_id
                    }
                    None => {
                        let id = unique_id_from_name(&name, "cmd-group", |candidate| {
                            file.groups.iter().any(|g| g.id == candidate)
                        });
                        file.groups.push(QuickCommandGroup {
                            id: id.clone(),
                            name,
                            sessions: Vec::new(),
                            groups: Vec::new(),
                            commands: Vec::new(),
                        });
                        id
                    }
                };
                self.settings_ui.config_panels.cmd_group = id;
                self.settings_ui.config_panels.cmd_group_dialog = None;
                self.clear_config_panel_inputs(&["cmd-g-name"]);
                self.commit_command_groups(file, cx);
            }
        }
    }

    fn set_group_dialog(
        &mut self,
        kind: GroupDialogKind,
        dialog: Option<GroupDialog>,
        cx: &mut Context<Self>,
    ) {
        let name_key = match kind {
            GroupDialogKind::Highlight => "hl-g-name",
            GroupDialogKind::Command => "cmd-g-name",
        };
        {
            let panels = &mut self.settings_ui.config_panels;
            panels.values.remove(name_key);
            panels.inputs.remove(name_key);
        }
        match kind {
            GroupDialogKind::Highlight => self.settings_ui.config_panels.hl_group_dialog = dialog,
            GroupDialogKind::Command => self.settings_ui.config_panels.cmd_group_dialog = dialog,
        }
        cx.notify();
    }
}

#[derive(Clone, Copy)]
enum GroupDialogKind {
    Highlight,
    Command,
}

// ---------------------------------------------------------------------------
// Command group / command handlers
// ---------------------------------------------------------------------------

impl GuiApp {
    fn open_command_dialog(
        &mut self,
        group: &str,
        edit_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Reuse the same quick-command window as the bottom command dock.
        self.open_settings_quick_command_dialog(group, edit_id, window, cx);
    }

    fn delete_quick_command(&mut self, group: &str, cmd_id: &str, cx: &mut Context<Self>) {
        let mut file = self.quick_commands_store.quick_commands_file();
        if let Some(g) = file.groups.iter_mut().find(|g| g.id == group) {
            g.commands.retain(|c| c.id != cmd_id);
        }
        self.commit_command_groups(file, cx);
    }

    fn set_default_command_group(&mut self, group: &str, cx: &mut Context<Self>) {
        let mut file = self.quick_commands_store.quick_commands_file();
        if file.groups.iter().any(|g| g.id == group) {
            file.default_group = group.to_string();
            self.commit_command_groups(file, cx);
        }
    }

    fn delete_command_group(&mut self, group: &str, cx: &mut Context<Self>) {
        let mut file = self.quick_commands_store.quick_commands_file();
        if group == file.default_group {
            self.notice_warning(t("settings.quick_commands.cannot_delete_default"), cx);
            return;
        }
        file.groups.retain(|g| g.id != group);
        self.settings_ui.config_panels.cmd_group = file.default_group.clone();
        self.commit_command_groups(file, cx);
    }
}

// ---------------------------------------------------------------------------
// Modal dialog overlay (rendered from the settings view's overlay layer)
// ---------------------------------------------------------------------------

impl GuiApp {
    pub(super) fn has_config_panel_dialog(&self) -> bool {
        let p = &self.settings_ui.config_panels;
        p.hl_rule_dialog.is_some()
            || p.hl_group_dialog.is_some()
            || p.cmd_group_dialog.is_some()
    }

    pub(super) fn render_config_panel_dialog(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hl_rule = self.settings_ui.config_panels.hl_rule_dialog.clone();
        let hl_group = self.settings_ui.config_panels.hl_group_dialog.clone();
        let cmd_group = self.settings_ui.config_panels.cmd_group_dialog.clone();

        let (title, content, cancel_action, ok_action): (
            String,
            AnyElement,
            Rc<dyn Fn(&mut GuiApp, &mut Context<GuiApp>)>,
            Box<dyn Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>)>,
        ) = if let Some(d) = hl_rule {
            let name = self.config_field_box("hl-d-name", &d.name, false, p, window, cx);
            let pat = self.config_field_box("hl-d-pattern", &d.pattern, false, p, window, cx);
            let pri = self.config_field_box("hl-d-priority", &d.priority, false, p, window, cx);
            let fg = self.config_field_box("hl-d-fg", &d.fg, false, p, window, cx);
            let bg = self.config_field_box("hl-d-bg", &d.bg, false, p, window, cx);
            let mode_is_regex = d.match_mode == HighlightMatchMode::Regex;
            let regex_toggle = toggle_switch(
                "hl-d-regex",
                p,
                mode_is_regex,
                cx,
                move |this, cx| {
                    if let Some(d) = this.settings_ui.config_panels.hl_rule_dialog.as_mut() {
                        d.match_mode = if d.match_mode == HighlightMatchMode::Regex {
                            HighlightMatchMode::Literal
                        } else {
                            HighlightMatchMode::Regex
                        };
                    }
                    cx.notify();
                },
            );
            let bold = d.bold;
            let italic = d.italic;
            let underline = d.underline;
            let error = d.error.clone();
            let cancel = Rc::new(|this: &mut GuiApp, cx: &mut Context<GuiApp>| {
                this.settings_ui.config_panels.hl_rule_dialog = None;
                this.clear_config_panel_inputs(HL_RULE_INPUT_KEYS);
                cx.notify();
            });
            let ok = Box::new(|this: &mut GuiApp, window: &mut Window, cx: &mut Context<GuiApp>| {
                this.submit_highlight_rule_dialog(window, cx);
            });
            let style_row = div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .w_full()
                .child(checkbox(p, "hl-d-bold", t("settings.highlights.style.bold"), bold, cx, |this, _window, cx| {
                    if let Some(d) = this.settings_ui.config_panels.hl_rule_dialog.as_mut() {
                        d.bold = !d.bold;
                    }
                    cx.notify();
                }))
                .child(checkbox(p, "hl-d-italic", t("settings.highlights.style.italic"), italic, cx, |this, _window, cx| {
                    if let Some(d) = this.settings_ui.config_panels.hl_rule_dialog.as_mut() {
                        d.italic = !d.italic;
                    }
                    cx.notify();
                }))
                .child(checkbox(p, "hl-d-underline", t("settings.highlights.style.underline"), underline, cx, |this, _window, cx| {
                    if let Some(d) = this.settings_ui.config_panels.hl_rule_dialog.as_mut() {
                        d.underline = !d.underline;
                    }
                    cx.notify();
                }));
            let content = div()
                .flex()
                .flex_col()
                .gap(p.metric_rem(MetricsKey::SpaceXs))
                .w_full()
                .child(panel_line(p, t("settings.highlights.field.name"), None, name))
                .child(panel_line(p, t("settings.highlights.field.pattern"), None, pat))
                .child(panel_line(
                    p,
                    t("settings.highlights.field.regex"),
                    Some(t("settings.highlights.field.regex_desc")),
                    regex_toggle,
                ))
                .child(panel_line(p, t("settings.highlights.field.scope"), None, {
                    let opts = [
                        ("terminal_output", t("settings.highlights.scope.terminal_output")),
                        ("app_log", t("settings.highlights.scope.app_log")),
                        ("both", t("settings.highlights.scope.both")),
                    ];
                    let cur = if d.scope.is_empty() { "both" } else { &d.scope };
                    segmented_control(
                        p,
                        "hl-d-scope",
                        opts.iter().map(|(k, l)| (l.clone(), *k == cur)).collect(),
                        cx,
                        move |this, idx, cx| {
                            const V: [&str; 3] = ["terminal_output", "app_log", "both"];
                            if let Some(d) = this.settings_ui.config_panels.hl_rule_dialog.as_mut() {
                                d.scope = V[idx].into();
                            }
                            cx.notify();
                        },
                    )
                }))
                .child(panel_line(p, t("settings.highlights.field.priority"), None, pri))
                .child(panel_line(p, t("settings.highlights.field.fg"), None, {
                    div()
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .w_full()
                        .child(swatch_box(p, &d.fg))
                        .child(div().flex_1().min_w(rp(0.0)).child(fg))
                }))
                .child(panel_line(p, t("settings.highlights.field.bg"), None, {
                    div()
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .w_full()
                        .child(swatch_box(p, &d.bg))
                        .child(div().flex_1().min_w(rp(0.0)).child(bg))
                }))
                .child(panel_line(
                    p,
                    t("settings.highlights.field.style"),
                    None,
                    style_row,
                ))
                .children(error.map(|msg| {
                    div()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                        .text_color(p.danger)
                        .child(SharedString::from(msg))
                        .into_any_element()
                }))
                .into_any_element();
            let title = if d.edit_id.is_some() {
                t("settings.highlights.edit_rule")
            } else {
                t("settings.highlights.add_rule")
            };
            (title, content, cancel, ok)
        } else if let Some(d) = hl_group {
            let edit = d.edit_id.is_some();
            let title = if edit {
                t("settings.highlights.rename_group")
            } else {
                t("settings.highlights.add_group")
            };
            let cancel = Rc::new(|this: &mut GuiApp, cx: &mut Context<GuiApp>| {
                this.settings_ui.config_panels.hl_group_dialog = None;
                this.clear_config_panel_inputs(&["hl-g-name"]);
                cx.notify();
            });
            let ok = Box::new(|this: &mut GuiApp, _window: &mut Window, cx: &mut Context<GuiApp>| {
                this.submit_group_dialog(GroupDialogKind::Highlight, cx);
            });
            (
                title,
                self.render_group_dialog_body(p, "hl", &d, window, cx),
                cancel,
                ok,
            )
        } else if let Some(d) = cmd_group {
            let edit = d.edit_id.is_some();
            let title = if edit {
                t("settings.highlights.rename_group")
            } else {
                t("settings.highlights.add_group")
            };
            let cancel = Rc::new(|this: &mut GuiApp, cx: &mut Context<GuiApp>| {
                this.settings_ui.config_panels.cmd_group_dialog = None;
                this.clear_config_panel_inputs(&["cmd-g-name"]);
                cx.notify();
            });
            let ok = Box::new(|this: &mut GuiApp, _window: &mut Window, cx: &mut Context<GuiApp>| {
                this.submit_group_dialog(GroupDialogKind::Command, cx);
            });
            (
                title,
                self.render_group_dialog_body(p, "cmd", &d, window, cx),
                cancel,
                ok,
            )
        } else {
            return div().into_any_element();
        };

        let cancel_button_action = Rc::clone(&cancel_action);
        let cancel_close_action = Rc::clone(&cancel_action);
        let cancel_button = secondary_button(
            p,
            "config-dialog-cancel",
            t("common.cancel"),
            Some("close"),
            cx,
            move |this, _window, cx| {
                cancel_button_action(this, cx);
            },
        );
        let ok_button = primary_button(
            p,
            "config-dialog-ok",
            t("common.save"),
            Some("check"),
            true,
            cx,
            move |this, window, cx| {
                ok_action(this, window, cx);
            },
        );
        let (vw, vh) = self.viewport;
        Dialog::new("config-panel-dialog")
            .title(title)
            .width(DialogWidth::Medium)
            .body(content)
            .footer_items([cancel_button, ok_button])
            .on_close(move |this, _window, cx| {
                cancel_close_action(this, cx);
            })
            .render(p, vw, vh, cx)
    }

    fn render_group_dialog_body(
        &mut self,
        p: &Palette,
        prefix: &str,
        d: &GroupDialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name_key = format!("{prefix}-g-name");
        let name = self.config_field_box(&name_key, &d.name, false, p, window, cx);
        let error = d.error.clone();
        div()
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceXs))
            .w_full()
            .child(panel_line(
                p,
                t("settings.highlights.field.group_name"),
                None,
                name,
            ))
            .children(error.map(|msg| {
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.danger)
                    .child(SharedString::from(msg))
                    .into_any_element()
            }))
            .into_any_element()
    }
}
