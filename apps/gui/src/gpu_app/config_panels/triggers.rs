//! Config panel — standalone triggers settings page (`kind: triggers`).

use super::*;

use gpui::Entity;
use gpui_kit::base::input::TextareaState;
use rabby_profile::model::{
    TriggerMatchStart, TriggerMatchType, TriggerRule, MAX_TRIGGER_DELAY_MS,
    MAX_TRIGGER_PATTERN_CHARS,
};
use rabby_trigger::TriggerCompileError;

use crate::triggers::{match_preview, rule_display_name, send_preview, TriggersProfile};

/// Tabs on the triggers page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::gpu_app) enum TriggerTab {
    #[default]
    Rules,
    Binding,
}

impl TriggerTab {
    pub const ALL: [TriggerTab; 2] = [TriggerTab::Rules, TriggerTab::Binding];

    pub fn id(self) -> &'static str {
        match self {
            Self::Rules => "rules",
            Self::Binding => "binding",
        }
    }

    pub fn title_key(self) -> &'static str {
        match self {
            Self::Rules => "settings.triggers.tab.rules",
            Self::Binding => "settings.triggers.tab.binding",
        }
    }
}

/// Trigger rule editor dialog state.
#[derive(Clone)]
pub(in crate::gpu_app) struct TriggerRuleDialog {
    pub edit_id: Option<String>,
    pub name: String,
    pub match_type: TriggerMatchType,
    pub pattern: String,
    pub match_start: TriggerMatchStart,
    pub case_sensitive: bool,
    pub whole_line: bool,
    pub once_per_session: bool,
    pub send: String,
    pub delay_secs: String,
    pub test_input: String,
    pub selected_preset: Option<String>,
    pub error: Option<String>,
    pub busy: bool,
}

impl Default for TriggerRuleDialog {
    fn default() -> Self {
        Self {
            edit_id: None,
            name: String::new(),
            match_type: TriggerMatchType::Text,
            pattern: String::new(),
            match_start: TriggerMatchStart::LineStart,
            case_sensitive: false,
            whole_line: false,
            once_per_session: false,
            send: String::new(),
            delay_secs: "0".into(),
            test_input: String::new(),
            selected_preset: None,
            error: None,
            busy: false,
        }
    }
}

impl TriggerRuleDialog {
    pub fn from_rule(rule: &TriggerRule) -> Self {
        Self {
            edit_id: Some(rule.id.clone()),
            name: rule.name.clone(),
            match_type: rule.match_type,
            pattern: rule.pattern.clone(),
            match_start: rule.match_start,
            case_sensitive: rule.case_sensitive,
            whole_line: rule.whole_line,
            once_per_session: rule.once_per_session,
            send: rule.send.clone(),
            delay_secs: format_delay_secs(rule.delay_ms),
            test_input: String::new(),
            selected_preset: None,
            error: None,
            busy: false,
        }
    }

    /// Build a rule value from the current dialog fields (dummy id for tests).
    pub fn as_rule(&self) -> TriggerRule {
        TriggerRule {
            id: self.edit_id.clone().unwrap_or_else(|| "preview".into()),
            name: self.name.clone(),
            enabled: true,
            match_type: self.match_type,
            pattern: self.pattern.clone(),
            match_start: self.match_start,
            case_sensitive: self.case_sensitive,
            whole_line: self.whole_line,
            once_per_session: self.once_per_session,
            delay_ms: parse_delay_secs(&self.delay_secs).unwrap_or(0),
            send: self.send.clone(),
        }
    }
}

/// State owned by the triggers config panel.
#[derive(Default)]
pub(in crate::gpu_app) struct TriggerPanelUi {
    pub tab: TriggerTab,
    pub rule_dialog: Option<TriggerRuleDialog>,
    pub binding_filter: String,
    pub filter_input: Option<Entity<InputState>>,
    pub pattern_input: Option<Entity<TextareaState>>,
    pub send_input: Option<Entity<TextareaState>>,
    pub test_input: Option<Entity<TextareaState>>,
}

impl TriggerPanelUi {
    pub fn on_profile_changed(&mut self, profile: &TriggersProfile) {
        if let Some(dialog) = &self.rule_dialog {
            if let Some(edit_id) = &dialog.edit_id {
                if !profile.rules.iter().any(|rule| &rule.id == edit_id) {
                    self.rule_dialog = None;
                }
            }
        }
    }

    pub fn rule_saved(&mut self, _rule_id: &str) {
        self.rule_dialog = None;
    }

    pub fn set_dialog_error(&mut self, message: Option<String>) {
        if let Some(dialog) = self.rule_dialog.as_mut() {
            dialog.busy = false;
            dialog.error = message;
        }
    }
}

/// Parse the delay input (seconds, 0–60) into milliseconds.
pub fn parse_delay_secs(raw: &str) -> Result<u64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }
    let secs: f64 = trimmed
        .parse()
        .map_err(|_| t("settings.triggers.invalid_delay"))?;
    if !secs.is_finite() || secs < 0.0 || secs > 60.0 {
        return Err(t("settings.triggers.invalid_delay"));
    }
    let ms = (secs * 1000.0).round() as u64;
    if ms > MAX_TRIGGER_DELAY_MS {
        return Err(t("settings.triggers.invalid_delay"));
    }
    Ok(ms)
}

/// Format stored milliseconds as a compact seconds string for the editor.
pub fn format_delay_secs(ms: u64) -> String {
    if ms % 1000 == 0 {
        (ms / 1000).to_string()
    } else {
        let text = format!("{:.3}", ms as f64 / 1000.0);
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

pub(super) fn compile_error_text(err: &TriggerCompileError) -> String {
    match err.code() {
        "empty_pattern" | "pattern_too_long" => t_args(
            "settings.triggers.invalid_pattern",
            &[("max", MAX_TRIGGER_PATTERN_CHARS.to_string())],
        ),
        "delay_out_of_range" => t("settings.triggers.invalid_delay"),
        _ => t_args(
            "settings.triggers.invalid_regex",
            &[("message", err.to_string())],
        ),
    }
}

pub(super) fn preset_label(id: &str) -> String {
    match id {
        "ipv4" => t("settings.triggers.preset.ipv4"),
        "ip_port" => t("settings.triggers.preset.ip_port"),
        "version" => t("settings.triggers.preset.version"),
        "filename" => t("settings.triggers.preset.filename"),
        "filepath" => t("settings.triggers.preset.filepath"),
        "password_prompt" => t("settings.triggers.preset.password_prompt"),
        "login_prompt" => t("settings.triggers.preset.login_prompt"),
        "shell_prompt" => t("settings.triggers.preset.shell_prompt"),
        "error_line" => t("settings.triggers.preset.error_line"),
        "warn_line" => t("settings.triggers.preset.warn_line"),
        "mac_address" => t("settings.triggers.preset.mac_address"),
        "hex_address" => t("settings.triggers.preset.hex_address"),
        "percentage" => t("settings.triggers.preset.percentage"),
        "boot_complete" => t("settings.triggers.preset.boot_complete"),
        "multiline_login_password" => t("settings.triggers.preset.multiline_login_password"),
        "multiline_error_trace" => t("settings.triggers.preset.multiline_error_trace"),
        other => other.to_string(),
    }
}

pub(super) fn control_key_label(id: &str) -> String {
    match id {
        "ctrl_c" => t("settings.triggers.key.ctrl_c"),
        "ctrl_d" => t("settings.triggers.key.ctrl_d"),
        "ctrl_z" => t("settings.triggers.key.ctrl_z"),
        "ctrl_backslash" => t("settings.triggers.key.ctrl_backslash"),
        "ctrl_bracket" => t("settings.triggers.key.ctrl_bracket"),
        "esc" => t("settings.triggers.key.esc"),
        "tab" => t("settings.triggers.key.tab"),
        "enter" => t("settings.triggers.key.enter"),
        "del" => t("settings.triggers.key.del"),
        other => other.to_string(),
    }
}

impl GuiApp {
    pub(in crate::gpu_app) fn set_trigger_tab(
        &mut self,
        tab: TriggerTab,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui.config_panels.triggers.tab = tab;
        self.settings_ui.config_panels.dropdown = None;
        cx.notify();
    }

    pub(in crate::gpu_app) fn toggle_trigger_master(&mut self, cx: &mut Context<Self>) {
        let mut profile = self.triggers_store.profile();
        let next = !profile.enabled;
        profile.enabled = next;
        if !next {
            self.settings_ui.config_panels.triggers.rule_dialog = None;
            self.settings_ui.config_panels.dropdown = None;
            self.clear_config_panel_inputs(&["trg-d-name", "trg-d-delay"]);
        }
        self.commit_triggers_profile(
            profile,
            TriggersSaveAction::ToggleEnabled { enabled: next },
            cx,
        );
        cx.notify();
    }

    pub(in crate::gpu_app) fn toggle_trigger_rule_enabled(
        &mut self,
        rule_id: &str,
        cx: &mut Context<Self>,
    ) {
        let mut profile = self.triggers_store.profile();
        let Some(rule) = profile.rules.iter_mut().find(|rule| rule.id == rule_id) else {
            return;
        };
        rule.enabled = !rule.enabled;
        self.commit_triggers_profile(profile, TriggersSaveAction::Commit, cx);
    }

    pub(in crate::gpu_app) fn toggle_trigger_session(
        &mut self,
        profile_id: &str,
        cx: &mut Context<Self>,
    ) {
        let mut profile = self.triggers_store.profile();
        let next = !profile.session_enabled(profile_id);
        profile.set_session_enabled(profile_id, next);
        self.commit_triggers_profile(
            profile,
            TriggersSaveAction::ToggleSession {
                profile_id: profile_id.to_string(),
                enabled: next,
            },
            cx,
        );
    }

    pub(in crate::gpu_app) fn move_trigger_rule(
        &mut self,
        index: usize,
        up: bool,
        cx: &mut Context<Self>,
    ) {
        let mut profile = self.triggers_store.profile();
        if crate::triggers::move_rule(&mut profile.rules, index, up) {
            self.commit_triggers_profile(profile, TriggersSaveAction::Commit, cx);
        }
    }

    pub(in crate::gpu_app) fn delete_trigger_rule(
        &mut self,
        rule_id: &str,
        cx: &mut Context<Self>,
    ) {
        let mut profile = self.triggers_store.profile();
        if apply_trigger_rule_delete(&mut profile, rule_id) {
            if self
                .settings_ui
                .config_panels
                .triggers
                .rule_dialog
                .as_ref()
                .and_then(|dialog| dialog.edit_id.as_deref())
                == Some(rule_id)
            {
                self.settings_ui.config_panels.triggers.rule_dialog = None;
                self.clear_config_panel_inputs(&["trg-d-name", "trg-d-delay"]);
            }
            self.commit_triggers_profile(profile, TriggersSaveAction::Commit, cx);
        }
    }

    pub(in crate::gpu_app) fn render_config_triggers(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let file = self.triggers_store.profile_arc();
        let enabled = file.enabled;
        let master_card = feature_master_switch(
            p,
            "settings-triggers-enabled",
            t("settings.triggers.enabled"),
            t("settings.triggers.enabled_desc"),
            enabled,
            Vec::new(),
            cx,
            |this, cx| this.toggle_trigger_master(cx),
        );
        if !enabled {
            return PageShell::new(t("settings.nav.triggers"))
                .child(master_card)
                .render(p);
        }

        let active_tab = self.settings_ui.config_panels.triggers.tab;
        let tabs = panel_tabs(
            p,
            "trg",
            active_tab.id(),
            TriggerTab::ALL
                .iter()
                .map(|tab| {
                    (
                        tab.id(),
                        t(tab.title_key()),
                        Box::new(move |this: &mut GuiApp, cx: &mut Context<GuiApp>| {
                            this.set_trigger_tab(*tab, cx);
                        }) as Box<dyn Fn(&mut GuiApp, &mut Context<GuiApp>)>,
                    )
                })
                .collect(),
            cx,
        );
        let mut body: Vec<AnyElement> = Vec::new();
        match active_tab {
            TriggerTab::Rules => body.push(self.render_trigger_rules_tab(p, &file, window, cx)),
            TriggerTab::Binding => {
                self.ensure_trigger_filter_input(window, cx);
                body.push(self.render_trigger_binding_tab(p, &file, cx));
            }
        }
        PageShell::new(t("settings.nav.triggers"))
            .child(master_card)
            .child(div().mb(p.metric_rem(MetricsKey::SpaceMd)).child(tabs))
            .children(body)
            .render(p)
    }

    fn render_trigger_rules_tab(
        &mut self,
        p: &Palette,
        file: &TriggersProfile,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let add = primary_button(
            p,
            "settings-triggers-add",
            t("settings.triggers.add_rule"),
            Some("plus"),
            true,
            cx,
            |this, window, cx| this.open_trigger_rule_dialog(None, window, cx),
        );
        let mut body = vec![section_header_row(
            p,
            t("settings.triggers.rules"),
            Some(add),
        )];
        let header = div()
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .px(p.metric_rem(MetricsKey::ListRowPaddingX))
            .text_size(p.text_metric(MetricsKey::TextDesc))
            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.text_muted)
            .child(
                div()
                    .w(p.metric_rem(MetricsKey::SelectWidth))
                    .flex_shrink_0()
                    .child(SharedString::from(t("settings.triggers.column.name"))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(rp(0.0))
                    .child(SharedString::from(t("settings.triggers.column.match"))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(rp(0.0))
                    .child(SharedString::from(t("settings.triggers.column.send"))),
            )
            .child(
                div()
                    .w(p.metric_rem(MetricsKey::ToggleWidth))
                    .flex_shrink_0()
                    .child(SharedString::from(t("settings.triggers.column.enabled"))),
            )
            .child(
                div()
                    .w(p.metric_rem(MetricsKey::ListActionSize) * 4.0)
                    .flex_shrink_0()
                    .child(SharedString::from(t("settings.triggers.column.actions"))),
            );
        let mut card = list_card(p).child(header);
        if file.rules.is_empty() {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w_full()
                    .min_h(p.metric_rem(MetricsKey::RowMinHeight))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("settings.triggers.no_rules"))),
            );
        } else {
            for (index, rule) in file.rules.iter().enumerate() {
                let rule_id_toggle = rule.id.clone();
                let rule_id_edit = rule.id.clone();
                let rule_id_delete = rule.id.clone();
                let name = rule_display_name(rule);
                let match_text = match_preview(&rule.pattern);
                let send_text = send_preview(&rule.send, 64);
                let enabled = rule.enabled;
                let row_id = format!("trigger-row-{}", rule.id);
                let up = row_icon_button(
                    p,
                    SharedString::from(format!("trg-up-{index}")),
                    "chevron-up",
                    t("settings.triggers.move_up"),
                    false,
                    cx,
                    move |this, _window, cx| this.move_trigger_rule(index, true, cx),
                );
                let down = row_icon_button(
                    p,
                    SharedString::from(format!("trg-down-{index}")),
                    "chevron-down",
                    t("settings.triggers.move_down"),
                    false,
                    cx,
                    move |this, _window, cx| this.move_trigger_rule(index, false, cx),
                );
                let edit = row_icon_button(
                    p,
                    SharedString::from(format!("trg-edit-{index}")),
                    "edit",
                    t("common.edit"),
                    false,
                    cx,
                    move |this, window, cx| {
                        this.open_trigger_rule_dialog(Some(&rule_id_edit), window, cx);
                    },
                );
                let delete = row_icon_button(
                    p,
                    SharedString::from(format!("trg-del-{index}")),
                    "trash",
                    t("common.delete"),
                    true,
                    cx,
                    move |this, _window, cx| {
                        this.request_delete_trigger_rule(&rule_id_delete, cx);
                    },
                );
                let toggle = toggle_switch(
                    SharedString::from(format!("trg-toggle-{index}")),
                    p,
                    enabled,
                    cx,
                    move |this, cx| {
                        this.toggle_trigger_rule_enabled(&rule_id_toggle, cx);
                    },
                );
                let row = panel_row_container(p, index == 0)
                    .id(SharedString::from(row_id))
                    .hover(|style| style.bg(p.bg_hover))
                    .child(
                        div()
                            .w(p.metric_rem(MetricsKey::SelectWidth))
                            .flex_shrink_0()
                            .text_size(p.text_metric(MetricsKey::TextBody))
                            .line_height(p.text_metric(MetricsKey::LineHeightBody))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if enabled { p.text_primary } else { p.text_muted })
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(SharedString::from(name)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(rp(0.0))
                            .font_family(mono_font())
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                            .text_color(p.text_secondary)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(SharedString::from(match_text)),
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
                            .child(SharedString::from(send_text)),
                    )
                    .child(
                        div()
                            .w(p.metric_rem(MetricsKey::ToggleWidth))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .child(toggle),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.metric_rem(MetricsKey::SpaceXxs))
                            .flex_shrink_0()
                            .child(up)
                            .child(down)
                            .child(edit)
                            .child(delete),
                    )
                    .into_any_element();
                card = card.child(row);
            }
        }
        body.push(card.into_any_element());
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .children(body)
            .into_any_element()
    }

    fn render_trigger_binding_tab(
        &mut self,
        p: &Palette,
        file: &TriggersProfile,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let filter_input = self
            .settings_ui
            .config_panels
            .triggers
            .filter_input
            .clone();
        let search = search_input_box_with_id(p, "trg-bind-search", filter_input);
        let query = self
            .settings_ui
            .config_panels
            .triggers
            .binding_filter
            .trim()
            .to_lowercase();
        let matches = |id: &str, name: &str| {
            query.is_empty()
                || id.to_lowercase().contains(&query)
                || name.to_lowercase().contains(&query)
        };
        let mut binding_groups: Vec<PanelBindingGroup> = Vec::new();
        let groups = self.panel_profile_groups();
        let push_group = |key: String,
                              name: String,
                              dot: Option<gpui::Rgba>,
                              sessions: Vec<(String, String)>,
                              binding_groups: &mut Vec<PanelBindingGroup>,
                              cx: &mut Context<GuiApp>| {
            let mut children = Vec::new();
            for (id, label) in sessions {
                if !matches(&id, &label) {
                    continue;
                }
                let enabled = file.session_enabled(&id);
                let id_for_toggle = id.clone();
                let control = toggle_switch(
                    SharedString::from(format!("trg-bind-toggle-{id}")),
                    p,
                    enabled,
                    cx,
                    move |this, cx| {
                        this.toggle_trigger_session(&id_for_toggle, cx);
                    },
                );
                children.push(PanelBindingChild {
                    name: label,
                    control,
                });
            }
            if !children.is_empty() {
                binding_groups.push(PanelBindingGroup {
                    key,
                    dot,
                    name,
                    control: None,
                    children,
                });
            }
        };
        for group in groups {
            let sessions = self.panel_group_sessions(Some(&group.id));
            push_group(
                group.id.clone(),
                group.name,
                Some(panel_group_dot(p, &group.color)),
                sessions,
                &mut binding_groups,
                cx,
            );
        }
        let ungrouped = self.panel_group_sessions(None);
        push_group(
            "__ungrouped".to_string(),
            t("settings.common.ungrouped"),
            None,
            ungrouped,
            &mut binding_groups,
            cx,
        );
        let collapsed = self.settings_ui.config_panels.binding_collapsed.clone();
        let list = panel_binding_list(
            p,
            "trg",
            t("settings.triggers.column.enabled"),
            binding_groups,
            &collapsed,
            Some(t("settings.triggers.no_matching_sessions")),
            cx,
        );
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .child(search)
            .child(list)
            .into_any_element()
    }
}
