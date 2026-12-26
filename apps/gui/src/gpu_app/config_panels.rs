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

use gpui::{
    div, px, AnyElement, AppContext as _, ClickEvent, Context, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use gpui_kit::base::input::{InputEvent as BaseInputEvent, InputState};

use dotterm_logging::{HighlightMatchMode, HighlightRule, HighlightStyle};
use dotterm_protocol::PluginQuickCommandItem;

use super::icons::icon;
use super::settings_widgets::{
    input_box, page_title, primary_button, secondary_button, section_title, toggle_switch,
    FormRow,
};
use super::util::{to_gpui, Palette};
use super::GuiApp;
use crate::i18n::{t, t_args};
use crate::quick_commands::{QuickCommandGroup, QuickCommandsFile, DEFAULT_GROUP_ID};
use crate::settings_config::{
    parse_logging_form, patch_logging_form, render_highlight_groups_yaml,
    render_highlight_rules_yaml, validate_logging_form, LoggingForm,
};

const PANEL_CONTROL_WIDTH: f32 = 340.0;

/// State for the three config panels, stored inside `SettingsUi`.
#[derive(Default)]
pub(super) struct ConfigPanelsUi {
    /// Single-line inputs keyed by a stable field id.
    pub inputs: std::collections::HashMap<String, gpui::Entity<InputState>>,
    /// Latest text values keyed the same way.
    pub values: std::collections::HashMap<String, String>,
    /// Working copy of `global.logging`.
    pub logging: LoggingForm,
    pub logging_error: Option<String>,
    /// Highlight group being viewed (`""` = default group).
    pub hl_group: String,
    /// Dialog for adding/editing a highlight rule (None = closed).
    pub hl_rule_dialog: Option<HlRuleDialog>,
    /// Dialog for adding/renaming a highlight group.
    pub hl_group_dialog: Option<GroupDialog>,
    /// Command group being viewed.
    pub cmd_group: String,
    /// Dialog for adding/editing a quick command.
    pub cmd_dialog: Option<CmdDialog>,
    /// Dialog for adding/renaming a command group.
    pub cmd_group_dialog: Option<GroupDialog>,
}

#[derive(Default, Clone)]
pub(super) struct HlRuleDialog {
    pub edit_id: Option<String>,
    pub id: String,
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
    pub id: String,
    pub name: String,
    pub sessions: Vec<String>,
    pub error: Option<String>,
}

#[derive(Default, Clone)]
pub(super) struct CmdDialog {
    pub edit_id: Option<String>,
    pub id: String,
    pub name: String,
    pub command: String,
    pub error: Option<String>,
}

impl ConfigPanelsUi {
    pub fn new() -> Self {
        Self {
            logging: LoggingForm::default(),
            hl_group: String::new(),
            cmd_group: DEFAULT_GROUP_ID.to_string(),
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
                cx.notify();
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
        width: f32,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = self.config_input(key, initial, reset, window, cx);
        input_box(p, Some(entity), width, false)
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
        panels.logging_error = None;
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
        .width(PANEL_CONTROL_WIDTH)
        .control(control)
        .render(p)
}

fn pill_button(
    p: &Palette,
    id: impl Into<SharedString>,
    label: String,
    selected: bool,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    div()
        .id(id.into())
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_selected(selected)
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(30.))
        .px(px(12.))
        .rounded(px(6.))
        .bg(if selected { p.accent } else { p.bg_surface })
        .border_1()
        .border_color(if selected { p.accent } else { p.border_default })
        .text_size(px(13.))
        .text_color(if selected { p.text_inverse } else { p.text_primary })
        .cursor_pointer()
        .hover(|s| if selected { s.opacity(0.92) } else { s.bg(p.bg_hover) })
        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| on_click(this, cx)))
        .child(SharedString::from(label))
        .into_any_element()
}

fn icon_action_button(
    p: &Palette,
    id: impl Into<SharedString>,
    icon_name: &'static str,
    aria: String,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    div()
        .id(id.into())
        .role(Role::Button)
        .aria_label(aria)
        .flex()
        .items_center()
        .justify_center()
        .w(px(28.))
        .h(px(28.))
        .rounded(px(4.))
        .text_color(p.text_secondary)
        .cursor_pointer()
        .hover(|s| s.bg(p.bg_hover).text_color(p.text_primary))
        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| on_click(this, cx)))
        .child(icon(icon_name, 14.0, p.text_secondary))
        .into_any_element()
}

fn session_binding_pills(
    p: &Palette,
    id_prefix: &str,
    sessions: &[(String, String)],
    bindings: &[String],
    cx: &mut Context<GuiApp>,
    on_toggle: impl Fn(&mut GuiApp, String, &mut Context<GuiApp>) + Clone + 'static,
) -> AnyElement {
    if sessions.is_empty() {
        return div()
            .text_size(px(12.))
            .text_color(p.text_muted)
            .child(SharedString::from(t("settings.highlights.no_sessions")))
            .into_any_element();
    }
    let mut pills: Vec<AnyElement> = Vec::with_capacity(sessions.len());
    for (sid, name) in sessions {
        let selected = bindings.iter().any(|b| b == sid);
        let label = if name == sid {
            name.clone()
        } else {
            format!("{name} ({sid})")
        };
        let toggle_sid = sid.clone();
        let toggle = on_toggle.clone();
        pills.push(pill_button(
            p,
            SharedString::from(format!("{id_prefix}-{sid}")),
            label,
            selected,
            cx,
            move |this, cx| toggle(this, toggle_sid.clone(), cx),
        ));
    }
    div()
        .flex()
        .flex_wrap()
        .gap(px(8.))
        .w_full()
        .children(pills)
        .into_any_element()
}

fn swatch_box(p: &Palette, color: &str) -> AnyElement {
    let color = color.trim();
    let bg = match color.parse::<dotterm_theme::Color>() {
        Ok(c) => to_gpui(c),
        Err(_) => p.bg_active,
    };
    div()
        .w(px(20.))
        .h(px(20.))
        .rounded(px(4.))
        .bg(bg)
        .border_1()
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
// Logging page
// ---------------------------------------------------------------------------

impl GuiApp {
    pub(super) fn render_config_logging(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let errors = validate_logging_form(&self.settings_ui.config_panels.logging);
        let err_map: std::collections::HashMap<&str, String> =
            errors.into_iter().map(|(k, v)| (k, v)).collect();
        let form = self.settings_ui.config_panels.logging.clone();
        let error = self.settings_ui.config_panels.logging_error.clone();
        let field_err = |key: &str| err_map.get(key).cloned();
        let field_input = |this: &mut Self,
                           key: &'static str,
                           val: &str,
                           window: &mut Window,
                           cx: &mut Context<Self>| {
            let e = this.config_input(key, val, false, window, cx);
            input_box(p, Some(e), PANEL_CONTROL_WIDTH, field_err(key).is_some())
        };
        let toggle = |id: &'static str, checked: bool, cx: &mut Context<Self>,
                      update: fn(&mut GuiApp, &mut Context<GuiApp>)| {
            toggle_switch(id, p, checked, cx, move |this, cx| update(this, cx))
        };
        let segmented = |id: &'static str,
                         options: &'static [&'static str],
                         current: &str,
                         cx: &mut Context<Self>,
                         update: fn(&mut GuiApp, usize, &mut Context<GuiApp>)| {
            let opts = options
                .iter()
                .map(|o| (t_o(o), *o == current))
                .collect();
            super::settings_widgets::segmented_control(p, id, opts, cx, update)
        };

        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(panel_line(
            p,
            t("settings.logging.level"),
            Some(t("settings.logging.level_desc")),
            segmented("log-level", &["trace", "debug", "info", "warn", "error"], &form.level, cx, |this, idx, cx| {
                const V: [&str; 5] = ["trace", "debug", "info", "warn", "error"];
                this.settings_ui.config_panels.logging.level = V[idx].into();
                this.commit_logging(cx);
            }),
        ));
        rows.push(panel_line(
            p,
            t("settings.logging.timezone"),
            Some(t("settings.logging.timezone_desc")),
            segmented("log-tz", &["local", "utc"], &form.timezone, cx, |this, idx, cx| {
                this.settings_ui.config_panels.logging.timezone = if idx == 0 { "local" } else { "utc" }.into();
                this.commit_logging(cx);
            }),
        ));
        rows.push(panel_line(
            p,
            t("settings.logging.terminal_input"),
            Some(t("settings.logging.terminal_input_desc")),
            toggle("log-terminal-input", form.terminal_input, cx, |this, cx| {
                this.settings_ui.config_panels.logging.terminal_input = !this.settings_ui.config_panels.logging.terminal_input;
                this.commit_logging(cx);
            }),
        ));
        rows.push(panel_line(
            p,
            t("settings.logging.environment"),
            Some(t("settings.logging.environment_desc")),
            toggle("log-environment", form.environment, cx, |this, cx| {
                this.settings_ui.config_panels.logging.environment = !this.settings_ui.config_panels.logging.environment;
                this.commit_logging(cx);
            }),
        ));
        rows.push(panel_line(
            p,
            t("settings.logging.highlights_enabled"),
            Some(t("settings.logging.highlights_enabled_desc")),
            toggle("log-highlights-enabled", form.highlights_enabled, cx, |this, cx| {
                this.settings_ui.config_panels.logging.highlights_enabled = !this.settings_ui.config_panels.logging.highlights_enabled;
                this.commit_logging(cx);
            }),
        ));

        let app_key = "settings.logging.section.app";
        let sess_key = "settings.logging.section.sessions";
        let app_toggle = toggle("log-app-enabled", form.app_enabled, cx, |this, cx| {
            this.settings_ui.config_panels.logging.app_enabled = !this.settings_ui.config_panels.logging.app_enabled;
            this.commit_logging(cx);
        });
        let sess_toggle = toggle("log-sess-enabled", form.sessions_enabled, cx, |this, cx| {
            this.settings_ui.config_panels.logging.sessions_enabled = !this.settings_ui.config_panels.logging.sessions_enabled;
            this.commit_logging(cx);
        });
        let ts_toggle = toggle("log-sess-timestamps", form.sessions_timestamps, cx, |this, cx| {
            this.settings_ui.config_panels.logging.sessions_timestamps = !this.settings_ui.config_panels.logging.sessions_timestamps;
            this.commit_logging(cx);
        });

        let app_rows = [
            panel_line(p, t("settings.logging.enabled"), None, app_toggle),
            panel_line(
                p,
                t("settings.logging.format"),
                None,
                segmented("log-app-format", &["text", "jsonl"], &form.app_format, cx, |this, idx, cx| {
                    this.settings_ui.config_panels.logging.app_format = if idx == 0 { "text" } else { "jsonl" }.into();
                    this.commit_logging(cx);
                }),
            ),
            panel_line(p, t("settings.logging.dir"), None, field_input(self, "log-app-dir", &form.app_dir, window, cx)),
            panel_line(
                p,
                t("settings.logging.rotation_schedule"),
                None,
                segmented("log-app-sched", &["hourly", "daily", "weekly", "none"], &form.app_schedule, cx, |this, idx, cx| {
                    const V: [&str; 4] = ["hourly", "daily", "weekly", "none"];
                    this.settings_ui.config_panels.logging.app_schedule = V[idx].into();
                    this.commit_logging(cx);
                }),
            ),
            panel_line(p, t("settings.logging.max_size_mb"), None, field_input(self, "log-app-size", &form.app_max_size_mb, window, cx)),
            panel_line(p, t("settings.logging.max_files"), None, field_input(self, "log-app-files", &form.app_max_files, window, cx)),
            panel_line(p, t("settings.logging.max_age_days"), None, field_input(self, "log-app-age", &form.app_max_age_days, window, cx)),
            panel_line(
                p,
                t("settings.logging.compress"),
                None,
                toggle("log-app-compress", form.app_compress, cx, |this, cx| {
                    this.settings_ui.config_panels.logging.app_compress = !this.settings_ui.config_panels.logging.app_compress;
                    this.commit_logging(cx);
                }),
            ),
        ];
        let sess_rows = [
            panel_line(p, t("settings.logging.enabled"), None, sess_toggle),
            panel_line(
                p,
                t("settings.logging.format"),
                None,
                segmented("log-sess-format", &["raw", "text", "jsonl"], &form.sessions_format, cx, |this, idx, cx| {
                    const V: [&str; 3] = ["raw", "text", "jsonl"];
                    this.settings_ui.config_panels.logging.sessions_format = V[idx].into();
                    this.commit_logging(cx);
                }),
            ),
            panel_line(p, t("settings.logging.timestamps"), None, ts_toggle),
            panel_line(p, t("settings.logging.dir"), None, field_input(self, "log-sess-dir", &form.sessions_dir, window, cx)),
            panel_line(
                p,
                t("settings.logging.rotation_schedule"),
                None,
                segmented("log-sess-sched", &["hourly", "daily", "weekly", "none"], &form.sessions_schedule, cx, |this, idx, cx| {
                    const V: [&str; 4] = ["hourly", "daily", "weekly", "none"];
                    this.settings_ui.config_panels.logging.sessions_schedule = V[idx].into();
                    this.commit_logging(cx);
                }),
            ),
            panel_line(p, t("settings.logging.max_size_mb"), None, field_input(self, "log-sess-size", &form.sessions_max_size_mb, window, cx)),
            panel_line(p, t("settings.logging.max_files"), None, field_input(self, "log-sess-files", &form.sessions_max_files, window, cx)),
            panel_line(p, t("settings.logging.max_age_days"), None, field_input(self, "log-sess-age", &form.sessions_max_age_days, window, cx)),
            panel_line(
                p,
                t("settings.logging.compress"),
                None,
                toggle("log-sess-compress", form.sessions_compress, cx, |this, cx| {
                    this.settings_ui.config_panels.logging.sessions_compress = !this.settings_ui.config_panels.logging.sessions_compress;
                    this.commit_logging(cx);
                }),
            ),
        ];

        let save_btn = primary_button(
            p,
            "settings-logging-save",
            t("settings.logging.save"),
            Some("check"),
            true,
            cx,
            |this, _window, cx| this.commit_logging(cx),
        );
        let first_err = err_map.values().next().cloned().or(error).map(|msg| {
            div()
                .text_size(px(13.))
                .text_color(p.danger)
                .whitespace_nowrap()
                .child(SharedString::from(msg))
                .into_any_element()
        });

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(page_title(&t("settings.nav.logging"), p))
            .child(div().flex().flex_col().gap(px(2.)).children(rows))
            .child(section_title(&t(app_key), p))
            .child(div().flex().flex_col().gap(px(2.)).children(app_rows))
            .child(section_title(&t(sess_key), p))
            .child(div().flex().flex_col().gap(px(2.)).children(sess_rows))
            .children(first_err)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .mt(px(12.))
                    .child(save_btn),
            )
            .into_any_element()
    }

    fn commit_logging(&mut self, cx: &mut Context<Self>) {
        // Pull latest text-field values into the form before validation.
        self.sync_logging_form_from_inputs();
        let form = self.settings_ui.config_panels.logging.clone();
        let errors = validate_logging_form(&form);
        if !errors.is_empty() {
            self.settings_ui.config_panels.logging_error =
                Some(t_args("settings.logging.range_hint", &[("range", errors[0].1.clone())]));
            cx.notify();
            return;
        }
        self.settings_ui.config_panels.logging_error = None;
        self.settings_apply_patch(cx, true, move |yaml| patch_logging_form(yaml, &form));
        self.notice_success(t("settings.logging.saved"), cx);
    }

    fn sync_logging_form_from_inputs(&mut self) {
        let v = &self.settings_ui.config_panels.values;
        let get = |k: &str, fallback: &str| v.get(k).cloned().unwrap_or_else(|| fallback.to_string());
        let f = &mut self.settings_ui.config_panels.logging;
        f.app_dir = get("log-app-dir", &f.app_dir);
        f.sessions_dir = get("log-sess-dir", &f.sessions_dir);
        f.app_max_size_mb = get("log-app-size", &f.app_max_size_mb);
        f.app_max_files = get("log-app-files", &f.app_max_files);
        f.app_max_age_days = get("log-app-age", &f.app_max_age_days);
        f.sessions_max_size_mb = get("log-sess-size", &f.sessions_max_size_mb);
        f.sessions_max_files = get("log-sess-files", &f.sessions_max_files);
        f.sessions_max_age_days = get("log-sess-age", &f.sessions_max_age_days);
    }
}

fn t_o(key: &str) -> String {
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
// Highlights page
// ---------------------------------------------------------------------------

impl GuiApp {
    pub(super) fn render_config_highlights(
        &mut self,
        p: &Palette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = self.settings_ui.config_panels.hl_group.clone();
        let enabled = self.settings.highlights_enabled;
        let rules = self.current_highlight_rules();
        let group_names: Vec<(String, String)> = self
            .settings
            .highlight_groups
            .iter()
            .map(|(id, g)| (id.clone(), g.name.clone()))
            .collect();

        let mut pills: Vec<AnyElement> = Vec::new();
        let default_group = group.clone();
        pills.push(pill_button(
            p,
            "hl-group-default",
            t("settings.highlights.default_group"),
            default_group.is_empty(),
            cx,
            move |this, cx| {
                this.settings_ui.config_panels.hl_group.clear();
                cx.notify();
            },
        ));
        for (id, name) in group_names {
            let label = name;
            let selected = group == id;
            let sel_id = id.clone();
            pills.push(pill_button(
                p,
                SharedString::from(format!("hl-group-{id}")),
                label,
                selected,
                cx,
                move |this, cx| {
                    this.settings_ui.config_panels.hl_group = sel_id.clone();
                    cx.notify();
                },
            ));
        }
        pills.push(pill_button(
            p,
            "hl-group-add",
            format!("+ {}", t("settings.highlights.add_group")),
            false,
            cx,
            |this, cx| {
                this.set_group_dialog(GroupDialogKind::Highlight, Some(GroupDialog::default()), cx);
            },
        ));

        let master_toggle = toggle_switch(
            "settings-highlights-enabled",
            p,
            enabled,
            cx,
            |this, cx| {
                this.settings_ui.config_panels.logging.highlights_enabled =
                    !this.settings.highlights_enabled;
                this.commit_logging(cx);
            },
        );

        let mut rule_rows: Vec<AnyElement> = Vec::new();
        for (idx, rule) in rules.iter().enumerate() {
            let rule_id = rule.id.clone();
            let toggle_id = SharedString::from(format!("hl-rule-toggle-{idx}"));
            let edit_id = SharedString::from(format!("hl-rule-edit-{idx}"));
            let del_id = SharedString::from(format!("hl-rule-del-{idx}"));
            let rule_enabled = rule.enabled;
            let toggle_cx_id = toggle_id.clone();
            let name = rule.name.clone().unwrap_or_else(|| rule.id.clone());
            let pattern = rule.pattern.clone();
            let mode = if rule.match_mode == HighlightMatchMode::Literal {
                t("settings.highlights.match_literal")
            } else {
                t("settings.highlights.match_regex")
            };
            let fg = rule.style.fg.as_ref().map(|c| c.as_raw().to_string()).unwrap_or_default();
            let bg = rule.style.bg.as_ref().map(|c| c.as_raw().to_string()).unwrap_or_default();
            let cur_group = group.clone();
            let rid_for_toggle = rule_id.clone();
            let row = div()
                .flex()
                .items_center()
                .gap(px(10.))
                .w_full()
                .min_h(px(44.))
                .px(px(10.))
                .rounded(px(6.))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.border_default)
                .child(toggle_switch(
                    toggle_cx_id,
                    p,
                    rule_enabled,
                    cx,
                    move |this, cx| {
                        this.update_highlight_rule(&cur_group, &rid_for_toggle, |r| {
                            r.enabled = !r.enabled;
                        }, cx);
                    },
                ))
                .child(swatch_box(p, &fg))
                .child(swatch_box(p, &bg))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(0.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if rule_enabled { p.text_primary } else { p.text_muted })
                                .whitespace_nowrap()
                                .child(SharedString::from(name)),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.text_muted)
                                .whitespace_nowrap()
                                .child(SharedString::from(format!("{mode} · {pattern}"))),
                        ),
                )
                .child(icon_action_button(p, edit_id, "edit", t("common.edit"), cx, {
                    let cur_group = group.clone();
                    let rid = rule_id.clone();
                    move |this, cx| {
                        this.open_highlight_rule_dialog(&cur_group, Some(&rid), cx);
                    }
                }))
                .child(icon_action_button(p, del_id, "trash", t("common.delete"), cx, {
                    let cur_group = group.clone();
                    let rid = rule_id.clone();
                    move |this, cx| {
                        this.delete_highlight_rule(&cur_group, &rid, cx);
                    }
                }));
            rule_rows.push(row.into_any_element());
        }
        if rule_rows.is_empty() {
            rule_rows.push(
                div()
                    .w_full()
                    .py(px(10.))
                    .text_size(px(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("settings.highlights.empty")))
                    .into_any_element(),
            );
        }

        let add_rule = primary_button(
            p,
            "settings-highlights-add-rule",
            t("settings.highlights.add_rule"),
            Some("plus"),
            true,
            cx,
            |this, _window, cx| this.open_highlight_rule_dialog(&this.settings_ui.config_panels.hl_group.clone(), None, cx),
        );

        let group_controls: Vec<AnyElement> = if group.is_empty() {
            Vec::new()
        } else {
            let cur_group = group.clone();
            let rename_group = cur_group.clone();
            let delete_group = cur_group.clone();
            let toggle_group = group.clone();
            let sessions = self.bindable_sessions();
            let bindings = self
                .settings
                .highlight_groups
                .get(&group)
                .map(|c| c.sessions.clone())
                .unwrap_or_default();
            let binding_pills = session_binding_pills(
                p,
                &format!("hl-bind-{group}"),
                &sessions,
                &bindings,
                cx,
                move |this, sid, cx| {
                    this.toggle_highlight_group_session_binding(&toggle_group, &sid, cx);
                },
            );
            vec![
                section_title(&t("settings.highlights.group_settings"), p).into_any_element(),
                panel_line(
                    p,
                    t("settings.highlights.bind_sessions"),
                    Some(t("settings.highlights.bind_sessions_desc")),
                    binding_pills,
                ),
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .mt(px(6.))
                    .child(secondary_button(
                        p,
                        "hl-group-rename",
                        t("settings.highlights.rename_group"),
                        Some("edit"),
                        cx,
                        move |this, _window, cx| {
                            let dialog = GroupDialog {
                                edit_id: Some(rename_group.clone()),
                                id: rename_group.clone(),
                                name: this
                                    .settings
                                    .highlight_groups
                                    .get(&rename_group)
                                    .map(|c| c.name.clone())
                                    .unwrap_or_default(),
                                sessions: this
                                    .settings
                                    .highlight_groups
                                    .get(&rename_group)
                                    .map(|c| c.sessions.clone())
                                    .unwrap_or_default(),
                                error: None,
                            };
                            this.set_group_dialog(GroupDialogKind::Highlight, Some(dialog), cx);
                        },
                    ))
                    .child(secondary_button(
                        p,
                        "hl-group-delete",
                        t("settings.highlights.delete_group"),
                        Some("trash"),
                        cx,
                        move |this, _window, cx| {
                            this.delete_highlight_group(&delete_group, cx);
                        },
                    ))
                    .into_any_element(),
            ]
        };

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(page_title(&t("settings.nav.highlights"), p))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(p.text_muted)
                    .whitespace_nowrap()
                    .child(SharedString::from(t("settings.highlights.description"))),
            )
            .child(panel_line(
                p,
                t("settings.logging.highlights_enabled"),
                Some(t("settings.highlights.master_desc")),
                master_toggle,
            ))
            .child(section_title(&t("settings.highlights.groups"), p))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .w_full()
                    .children(pills),
            )
            .children(group_controls)
            .child(section_title(&t("settings.highlights.rules"), p))
            .child(div().flex().flex_col().gap(px(6.)).w_full().children(rule_rows))
            .child(div().flex().justify_end().mt(px(12.)).child(add_rule))
            .into_any_element()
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

        let mut pills: Vec<AnyElement> = Vec::new();
        for g in &file.groups {
            let id = g.id.clone();
            let name = if g.id == file.default_group {
                format!("{} ★", g.name)
            } else {
                g.name.clone()
            };
            let is_sel = g.id == selected;
            pills.push(pill_button(
                p,
                SharedString::from(format!("cmd-group-{id}")),
                name,
                is_sel,
                cx,
                move |this, cx| {
                    this.settings_ui.config_panels.cmd_group = id.clone();
                    cx.notify();
                },
            ));
        }
        pills.push(pill_button(
            p,
            "cmd-group-add",
            format!("+ {}", t("settings.quick_commands.add_group")),
            false,
            cx,
            |this, cx| {
                this.set_group_dialog(GroupDialogKind::Command, Some(GroupDialog::default()), cx);
            },
        ));

        let bindable = self.bindable_sessions();
        let binding_pills = session_binding_pills(
            p,
            &format!("cmd-bind-{}", group.id),
            &bindable,
            &group.sessions,
            cx,
            {
                let toggle_group = group.id.clone();
                move |this, sid, cx| {
                    this.toggle_command_group_session_binding(&toggle_group, &sid, cx);
                }
            },
        );

        let mut cmd_rows: Vec<AnyElement> = Vec::new();
        for (idx, cmd) in group.commands.iter().enumerate() {
            let cid = cmd.id.clone();
            let edit_id = SharedString::from(format!("cmd-edit-{idx}"));
            let del_id = SharedString::from(format!("cmd-del-{idx}"));
            let name = cmd.name.clone().unwrap_or_else(|| cmd.id.clone());
            let template = cmd.command.clone();
            let sel = group.id.clone();
            let row = div()
                .flex()
                .items_center()
                .gap(px(10.))
                .w_full()
                .min_h(px(44.))
                .px(px(10.))
                .rounded(px(6.))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.border_default)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(0.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_primary)
                                .whitespace_nowrap()
                                .child(SharedString::from(name)),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.text_muted)
                                .whitespace_nowrap()
                                .child(SharedString::from(template)),
                        ),
                )
                .child(icon_action_button(p, edit_id, "edit", t("common.edit"), cx, {
                    let sel = sel.clone();
                    let cid = cid.clone();
                    move |this, cx| this.open_command_dialog(&sel, Some(&cid), cx)
                }))
                .child(icon_action_button(p, del_id, "trash", t("common.delete"), cx, {
                    let sel = sel.clone();
                    let cid = cid.clone();
                    move |this, cx| this.delete_quick_command(&sel, &cid, cx)
                }));
            cmd_rows.push(row.into_any_element());
        }
        if cmd_rows.is_empty() {
            cmd_rows.push(
                div()
                    .w_full()
                    .py(px(10.))
                    .text_size(px(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("settings.quick_commands.empty")))
                    .into_any_element(),
            );
        }

        let mut group_actions: Vec<AnyElement> = Vec::new();
        if group.id != file.default_group {
            let del = group.id.clone();
            let delete_del = del.clone();
            let rename_del = del.clone();
            group_actions.push(secondary_button(
                p,
                "cmd-set-default",
                t("settings.quick_commands.set_default"),
                Some("check"),
                cx,
                move |this, _window, cx| this.set_default_command_group(&del, cx),
            ));
            group_actions.push(secondary_button(
                p,
                "cmd-group-rename",
                t("settings.highlights.rename_group"),
                Some("edit"),
                cx,
                move |this, _window, cx| {
                    let existing = this
                        .quick_commands_store
                        .quick_commands_file()
                        .groups
                        .into_iter()
                        .find(|g| g.id == rename_del);
                    let dialog = GroupDialog {
                        edit_id: Some(rename_del.clone()),
                        id: rename_del.clone(),
                        name: existing.as_ref().map(|g| g.name.clone()).unwrap_or_default(),
                        sessions: existing.map(|g| g.sessions).unwrap_or_default(),
                        error: None,
                    };
                    this.set_group_dialog(GroupDialogKind::Command, Some(dialog), cx);
                },
            ));
            group_actions.push(secondary_button(
                p,
                "cmd-group-delete",
                t("settings.highlights.delete_group"),
                Some("trash"),
                cx,
                move |this, _window, cx| this.delete_command_group(&delete_del, cx),
            ));
        }

        let add_cmd_group = group.id.clone();
        let add_cmd = primary_button(
            p,
            "settings-quick-commands-add",
            t("settings.quick_commands.add_command"),
            Some("plus"),
            true,
            cx,
            move |this, _window, cx| this.open_command_dialog(&add_cmd_group, None, cx),
        );

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(page_title(&t("settings.nav.quick_commands"), p))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(p.text_muted)
                    .whitespace_nowrap()
                    .child(SharedString::from(t("settings.quick_commands.description"))),
            )
            .child(section_title(&t("settings.quick_commands.groups"), p))
            .child(div().flex().flex_wrap().gap(px(8.)).w_full().children(pills))
            .child(section_title(&t("settings.highlights.group_settings"), p))
            .child(panel_line(
                p,
                t("settings.highlights.bind_sessions"),
                Some(t("settings.highlights.bind_sessions_desc")),
                binding_pills,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .mt(px(6.))
                    .children(group_actions),
            )
            .child(section_title(&t("settings.quick_commands.commands"), p))
            .child(div().flex().flex_col().gap(px(6.)).w_full().children(cmd_rows))
            .child(div().flex().justify_end().mt(px(12.)).child(add_cmd))
            .into_any_element()
    }
}

// ---------------------------------------------------------------------------
// Highlight group / rule handlers
// ---------------------------------------------------------------------------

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
                id: r.id.clone(),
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
        fill("hl-d-id", &mut d.id);
        fill("hl-d-name", &mut d.name);
        fill("hl-d-pattern", &mut d.pattern);
        fill("hl-d-priority", &mut d.priority);
        fill("hl-d-fg", &mut d.fg);
        fill("hl-d-bg", &mut d.bg);

        let id = d.id.trim().to_string();
        if id.is_empty() || id.chars().count() > 128 {
            d.error = Some(t("settings.highlights.invalid_id"));
            self.settings_ui.config_panels.hl_rule_dialog = Some(d);
            cx.notify();
            return;
        }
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
        let group = self.settings_ui.config_panels.hl_group.clone();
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
        let _ = window;
        self.commit_highlights(cx);
    }

    fn delete_highlight_group(&mut self, group: &str, cx: &mut Context<Self>) {
        self.settings.highlight_groups.remove(group);
        self.settings_ui.config_panels.hl_group.clear();
        self.commit_highlights(cx);
    }

    fn toggle_highlight_group_session_binding(
        &mut self,
        group: &str,
        session_id: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(cfg) = self.settings.highlight_groups.get_mut(group) {
            if let Some(pos) = cfg.sessions.iter().position(|s| s == session_id) {
                cfg.sessions.remove(pos);
            } else {
                cfg.sessions.push(session_id.to_string());
            }
            self.commit_highlights(cx);
        }
    }

    fn submit_group_dialog(&mut self, kind: GroupDialogKind, cx: &mut Context<Self>) {
        let d = match kind {
            GroupDialogKind::Highlight => self.settings_ui.config_panels.hl_group_dialog.clone(),
            GroupDialogKind::Command => self.settings_ui.config_panels.cmd_group_dialog.clone(),
        };
        let Some(mut d) = d else { return };
        let panels = &mut self.settings_ui.config_panels;
        let fill = |key: &str, dst: &mut String| {
            if let Some(v) = panels.values.get(key) {
                *dst = v.clone();
            }
        };
        let (id_key, name_key) = match kind {
            GroupDialogKind::Highlight => ("hl-g-id", "hl-g-name"),
            GroupDialogKind::Command => ("cmd-g-id", "cmd-g-name"),
        };
        fill(id_key, &mut d.id);
        fill(name_key, &mut d.name);
        let id = d.id.trim().to_string();
        let name = d.name.trim().to_string();
        if id.is_empty() || id.chars().count() > 128 || id == DEFAULT_GROUP_ID {
            d.error = Some(t("settings.highlights.invalid_group_id"));
            self.set_group_dialog(kind, Some(d), cx);
            return;
        }
        let sessions = d.sessions.clone();
        match kind {
            GroupDialogKind::Highlight => {
                if d.edit_id.is_none() && self.settings.highlight_groups.contains_key(&id) {
                    d.error = Some(t("settings.highlights.duplicate_group_id"));
                    self.set_group_dialog(kind, Some(d), cx);
                    return;
                }
                let old_id = d.edit_id.clone().unwrap_or_else(|| id.clone());
                let mut cfg = self
                    .settings
                    .highlight_groups
                    .remove(&old_id)
                    .unwrap_or_default();
                cfg.name = if name.is_empty() { id.clone() } else { name };
                cfg.sessions = sessions;
                self.settings.highlight_groups.insert(id.clone(), cfg);
                self.settings_ui.config_panels.hl_group = id;
                self.settings_ui.config_panels.hl_group_dialog = None;
                self.commit_highlights(cx);
            }
            GroupDialogKind::Command => {
                let mut file = self.quick_commands_store.quick_commands_file();
                if d.edit_id.is_none() && file.groups.iter().any(|g| g.id == id) {
                    d.error = Some(t("settings.highlights.duplicate_group_id"));
                    self.set_group_dialog(kind, Some(d), cx);
                    return;
                }
                let old_id = d.edit_id.clone().unwrap_or_else(|| id.clone());
                if let Some(g) = file.groups.iter_mut().find(|g| g.id == old_id) {
                    g.id = id.clone();
                    g.name = if name.is_empty() { id.clone() } else { name };
                    g.sessions = sessions;
                } else {
                    file.groups.push(QuickCommandGroup {
                        id: id.clone(),
                        name: if name.is_empty() { id.clone() } else { name },
                        sessions,
                        commands: Vec::new(),
                    });
                }
                self.settings_ui.config_panels.cmd_group = id;
                self.settings_ui.config_panels.cmd_group_dialog = None;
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
        let (id_key, name_key) = match kind {
            GroupDialogKind::Highlight => ("hl-g-id", "hl-g-name"),
            GroupDialogKind::Command => ("cmd-g-id", "cmd-g-name"),
        };
        {
            let panels = &mut self.settings_ui.config_panels;
            panels.values.remove(id_key);
            panels.values.remove(name_key);
            panels.inputs.remove(id_key);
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
        cx: &mut Context<Self>,
    ) {
        let existing = edit_id.and_then(|id| {
            self.quick_commands_store
                .quick_commands_file()
                .groups
                .into_iter()
                .find(|g| g.id == group)
                .and_then(|g| g.commands.into_iter().find(|c| c.id == id))
        });
        let dialog = match existing {
            Some(c) => CmdDialog {
                edit_id: Some(c.id.clone()),
                id: c.id.clone(),
                name: c.name.clone().unwrap_or_default(),
                command: c.command.clone(),
                error: None,
            },
            None => CmdDialog::default(),
        };
        self.settings_ui.config_panels.cmd_dialog = Some(dialog);
        cx.notify();
    }

    fn submit_command_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(mut d) = self.settings_ui.config_panels.cmd_dialog.clone() else {
            return;
        };
        let panels = &mut self.settings_ui.config_panels;
        let fill = |key: &str, dst: &mut String| {
            if let Some(v) = panels.values.get(key) {
                *dst = v.clone();
            }
        };
        fill("cmd-d-id", &mut d.id);
        fill("cmd-d-name", &mut d.name);
        fill("cmd-d-command", &mut d.command);
        d.id = d.id.trim().to_string();
        d.name = d.name.trim().to_string();
        d.command = d.command.trim().to_string();
        if d.id.is_empty() || d.id.chars().count() > 128 || d.command.is_empty() {
            d.error = Some(t("settings.quick_commands.invalid_command"));
            self.settings_ui.config_panels.cmd_dialog = Some(d);
            cx.notify();
            return;
        }
        let mut file = self.quick_commands_store.quick_commands_file();
        let group = self.settings_ui.config_panels.cmd_group.clone();
        let item = PluginQuickCommandItem {
            id: d.id.clone(),
            name: if d.name.is_empty() { None } else { Some(d.name.clone()) },
            command: d.command.clone(),
            description: None,
        };
        if let Some(g) = file.groups.iter_mut().find(|g| g.id == group) {
            if let Some(existing) = g.commands.iter_mut().find(|c| c.id == item.id) {
                *existing = item;
            } else if g.commands.iter().any(|c| c.id == item.id) {
                d.error = Some(t("settings.quick_commands.duplicate_command"));
                self.settings_ui.config_panels.cmd_dialog = Some(d);
                cx.notify();
                return;
            } else {
                g.commands.push(item);
            }
        }
        self.settings_ui.config_panels.cmd_dialog = None;
        self.commit_command_groups(file, cx);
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

    fn toggle_command_group_session_binding(
        &mut self,
        group: &str,
        session_id: &str,
        cx: &mut Context<Self>,
    ) {
        let mut file = self.quick_commands_store.quick_commands_file();
        if let Some(g) = file.groups.iter_mut().find(|g| g.id == group) {
            if let Some(pos) = g.sessions.iter().position(|s| s == session_id) {
                g.sessions.remove(pos);
            } else {
                g.sessions.push(session_id.to_string());
            }
            self.commit_command_groups(file, cx);
        }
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
            || p.cmd_dialog.is_some()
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
        let cmd = self.settings_ui.config_panels.cmd_dialog.clone();
        let cmd_group = self.settings_ui.config_panels.cmd_group_dialog.clone();

        let (title, content, cancel, ok): (
            String,
            AnyElement,
            Box<dyn Fn(&mut GuiApp, &mut Context<GuiApp>)>,
            Box<dyn Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>)>,
        ) = if let Some(d) = hl_rule {
            let reset = d.edit_id.is_none();
            let id = self.config_field_box("hl-d-id", &d.id, reset, PANEL_CONTROL_WIDTH, p, window, cx);
            let name = self.config_field_box("hl-d-name", &d.name, reset, PANEL_CONTROL_WIDTH, p, window, cx);
            let pat = self.config_field_box("hl-d-pattern", &d.pattern, reset, PANEL_CONTROL_WIDTH, p, window, cx);
            let pri = self.config_field_box("hl-d-priority", &d.priority, reset, PANEL_CONTROL_WIDTH, p, window, cx);
            let fg = self.config_field_box("hl-d-fg", &d.fg, reset, PANEL_CONTROL_WIDTH, p, window, cx);
            let bg = self.config_field_box("hl-d-bg", &d.bg, reset, PANEL_CONTROL_WIDTH, p, window, cx);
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
            let cancel = Box::new(|this: &mut GuiApp, cx: &mut Context<GuiApp>| {
                this.settings_ui.config_panels.hl_rule_dialog = None;
                cx.notify();
            });
            let ok = Box::new(|this: &mut GuiApp, window: &mut Window, cx: &mut Context<GuiApp>| {
                this.submit_highlight_rule_dialog(window, cx);
            });
            let content = div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(panel_line(p, t("settings.highlights.field.id"), None, id))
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
                    super::settings_widgets::segmented_control(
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
                    div().flex().items_center().gap(px(8.)).child(swatch_box(p, &d.fg)).child(fg)
                }))
                .child(panel_line(p, t("settings.highlights.field.bg"), None, {
                    div().flex().items_center().gap(px(8.)).child(swatch_box(p, &d.bg)).child(bg)
                }))
                .child(panel_line(
                    p,
                    t("settings.highlights.field.style"),
                    None,
                    div().flex().items_center().gap(px(12.)).children([
                        toggle_switch("hl-d-bold", p, bold, cx, |this, cx| {
                            if let Some(d) = this.settings_ui.config_panels.hl_rule_dialog.as_mut() {
                                d.bold = !d.bold;
                            }
                            cx.notify();
                        }),
                        toggle_switch("hl-d-italic", p, italic, cx, |this, cx| {
                            if let Some(d) = this.settings_ui.config_panels.hl_rule_dialog.as_mut() {
                                d.italic = !d.italic;
                            }
                            cx.notify();
                        }),
                        toggle_switch("hl-d-underline", p, underline, cx, |this, cx| {
                            if let Some(d) = this.settings_ui.config_panels.hl_rule_dialog.as_mut() {
                                d.underline = !d.underline;
                            }
                            cx.notify();
                        }),
                    ]),
                ))
                .children(error.map(|msg| {
                    div()
                        .text_size(px(13.))
                        .text_color(p.danger)
                        .child(SharedString::from(msg))
                        .into_any_element()
                }))
                .into_any_element();
            (t("settings.highlights.edit_rule"), content, cancel, ok)
        } else if let Some(d) = hl_group {
            (t("settings.highlights.add_group"), self.render_group_dialog_body(p, "hl", &d, window, cx),
                Box::new(|this, cx| { this.settings_ui.config_panels.hl_group_dialog = None; cx.notify(); }),
                Box::new(|this, _window, cx| this.submit_group_dialog(GroupDialogKind::Highlight, cx)))
        } else if let Some(d) = cmd {
            let reset = d.edit_id.is_none();
            let id = self.config_field_box("cmd-d-id", &d.id, reset, PANEL_CONTROL_WIDTH, p, window, cx);
            let name = self.config_field_box("cmd-d-name", &d.name, reset, PANEL_CONTROL_WIDTH, p, window, cx);
            let command = self.config_field_box("cmd-d-command", &d.command, reset, PANEL_CONTROL_WIDTH, p, window, cx);
            let error = d.error.clone();
            let content = div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(panel_line(p, t("settings.quick_commands.field.id"), None, id))
                .child(panel_line(p, t("settings.quick_commands.field.name"), None, name))
                .child(panel_line(p, t("settings.quick_commands.field.command"), None, command))
                .children(error.map(|msg| {
                    div().text_size(px(13.)).text_color(p.danger)
                        .child(SharedString::from(msg)).into_any_element()
                }))
                .into_any_element();
            (t("settings.quick_commands.add_command"), content,
                Box::new(|this, cx| { this.settings_ui.config_panels.cmd_dialog = None; cx.notify(); }),
                Box::new(|this, _window, cx| this.submit_command_dialog(cx)))
        } else if let Some(d) = cmd_group {
            (t("settings.quick_commands.add_group"), self.render_group_dialog_body(p, "cmd", &d, window, cx),
                Box::new(|this, cx| { this.settings_ui.config_panels.cmd_group_dialog = None; cx.notify(); }),
                Box::new(|this, _window, cx| this.submit_group_dialog(GroupDialogKind::Command, cx)))
        } else {
            return div().into_any_element();
        };

        div()
            .id("config-panel-dialog-backdrop")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.45 })
            .child(
                div()
                    .id("config-panel-dialog")
                    .w(px(500.))
                    .max_h(px(680.))
                    .overflow_y_scroll()
                    .rounded(px(10.))
                    .bg(p.bg_elevated)
                    .border_1()
                    .border_color(p.border_strong)
                    .p(px(20.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_primary).child(SharedString::from(title)))
                    .child(content)
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .mt(px(8.))
                            .child(secondary_button(p, "config-dialog-cancel", t("common.cancel"), Some("close"), cx, move |this, _window, cx| {
                                cancel(this, cx);
                            }))
                            .child(primary_button(p, "config-dialog-ok", t("common.save"), Some("check"), true, cx, move |this, window, cx| {
                                ok(this, window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_group_dialog_body(
        &mut self,
        p: &Palette,
        prefix: &str,
        d: &GroupDialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id_key = format!("{prefix}-g-id");
        let name_key = format!("{prefix}-g-name");
        let id = self.config_field_box(&id_key, &d.id, false, PANEL_CONTROL_WIDTH, p, window, cx);
        let name = self.config_field_box(&name_key, &d.name, false, PANEL_CONTROL_WIDTH, p, window, cx);
        let sessions = self.bindable_sessions();
        let bindings = d.sessions.clone();
        let kind = if prefix == "hl" {
            GroupDialogKind::Highlight
        } else {
            GroupDialogKind::Command
        };
        let binding_pills = session_binding_pills(
            p,
            &format!("{prefix}-g-bind"),
            &sessions,
            &bindings,
            cx,
            move |this, sid, cx| {
                let dialog = match kind {
                    GroupDialogKind::Highlight => {
                        &mut this.settings_ui.config_panels.hl_group_dialog
                    }
                    GroupDialogKind::Command => &mut this.settings_ui.config_panels.cmd_group_dialog,
                };
                if let Some(d) = dialog {
                    if let Some(pos) = d.sessions.iter().position(|s| s == &sid) {
                        d.sessions.remove(pos);
                    } else {
                        d.sessions.push(sid);
                    }
                }
                cx.notify();
            },
        );
        let error = d.error.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(panel_line(p, t("settings.highlights.field.group_id"), None, id))
            .child(panel_line(p, t("settings.highlights.field.group_name"), None, name))
            .child(panel_line(
                p,
                t("settings.highlights.bind_sessions"),
                Some(t("settings.highlights.bind_sessions_desc")),
                binding_pills,
            ))
            .children(error.map(|msg| {
                div().text_size(px(13.)).text_color(p.danger)
                    .child(SharedString::from(msg)).into_any_element()
            }))
            .into_any_element()
    }
}
