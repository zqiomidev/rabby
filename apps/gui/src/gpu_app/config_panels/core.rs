//! Config panels — core.

use super::*;

impl GuiApp {
    /// Return a persistent single-line input for a config-panel field,
    /// creating + subscribing on first use. `initial` seeds the entity when
    /// `reset` is true (e.g. when a dialog opens).
    pub(in crate::gpu_app) fn config_input(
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
            // Reconcile the persistent entity with the latest model value
            // (e.g. after an external `global.yaml` reload refreshed `values`).
            // Equivalent text is left untouched so typing keeps its caret.
            if let Some(target) = self.settings_ui.config_panels.values.get(key).cloned() {
                let current = entity.read(cx).value().to_string();
                if panel_value_needs_sync(&current, &target) {
                    entity.update(cx, |state, cx| state.set_value(target, window, cx));
                }
            }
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
            match event {
                BaseInputEvent::Change => {
                    let v = input.read(cx).value().to_string();
                    this.settings_ui.config_panels.values.insert(k.clone(), v.clone());
                    if k.starts_with("cmd-g-name-") {
                        this.on_command_group_inline_input(&k, &v, cx);
                    } else {
                        match k.as_str() {
                            "log-sess-size"
                            | "log-sess-files"
                            | "log-sess-age"
                            | "log-sess-duration"
                            | "log-sess-lines"
                            | "log-sess-filename"
                            | "log-sess-ts-template" => {
                                this.on_logging_numeric_input(&k, cx);
                            }
                            "hl-scheme-name" => {
                                let value = this
                                    .settings_ui
                                    .config_panels
                                    .values
                                    .get("hl-scheme-name")
                                    .cloned()
                                    .unwrap_or_default();
                                this.apply_highlight_scheme_name_input(&value, cx);
                            }
                            _ => cx.notify(),
                        }
                    }
                }
                BaseInputEvent::PressEnter { .. } if k.starts_with("cmd-g-name-") => {
                    this.finish_command_group_inline_rename(cx);
                }
                _ => {}
            }
        });
        self.subscriptions.push(subscription);
        self.settings_ui
            .config_panels
            .inputs
            .insert(key.to_string(), entity.clone());
        entity
    }

    /// Persistent search input with a placeholder (config-panel filters).
    pub(in crate::gpu_app) fn config_search_input(
        &mut self,
        key: &str,
        placeholder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Entity<InputState> {
        if let Some(entity) = self.settings_ui.config_panels.inputs.get(key).cloned() {
            return entity;
        }
        let value = self
            .settings_ui
            .config_panels
            .values
            .get(key)
            .cloned()
            .unwrap_or_default();
        let entity = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder(placeholder.to_string());
            state.set_value(value, window, cx);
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

    pub(super) fn config_field_box(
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

    pub(in crate::gpu_app) fn clear_config_panel_inputs(&mut self, keys: &[&str]) {
        for key in keys {
            self.settings_ui.config_panels.values.remove(*key);
            self.settings_ui.config_panels.inputs.remove(*key);
        }
    }

    /// True when `profile_id` is a real (non-synthetic) terminal Profile
    /// eligible for highlight / quick-command / logging / MCP session
    /// bindings. Built-in and auto-detected Profiles are included; the four
    /// synthetic builtin templates and platform-duplicate Bash are excluded.
    pub(in crate::gpu_app) fn profile_is_bindable_session(&self, profile_id: &str) -> bool {
        let id = profile_id.trim();
        if id.is_empty() || super::super::is_platform_duplicate_bash(id) {
            return false;
        }
        self.profile_summaries.iter().any(|summary| summary.id == id)
    }

    /// Effective session-binding group for a Profile: explicit user `group`
    /// for user Profiles, or the reserved virtual group key for built-in /
    /// auto-detected (`__builtin__`) and `~/.ssh/config` imports
    /// (`__sshconfig__`) Profiles.
    pub(in crate::gpu_app) fn profile_binding_group(&self, profile_id: &str) -> Option<String> {
        let id = profile_id.trim();
        if id.is_empty() {
            return None;
        }
        let summary = self.profile_summaries.iter().find(|summary| summary.id == id);
        let meta = self.profile_meta.get(id);
        let auto = summary.is_some_and(|summary| summary.auto);
        let path = meta.and_then(|meta| meta.path.as_deref());
        match profile_origin(id, auto, path) {
            ConnectionOrigin::User => meta
                .and_then(|meta| meta.group.as_deref())
                .map(str::trim)
                .filter(|group| !group.is_empty())
                .map(str::to_string),
            ConnectionOrigin::AutoSsh => {
                Some(rabby_profile::VIRTUAL_PROFILE_GROUP_SSHCONFIG.to_string())
            }
            _ => Some(rabby_profile::VIRTUAL_PROFILE_GROUP_BUILTIN.to_string()),
        }
    }

    /// Real terminal sessions (Profile id + display name) eligible for group
    /// bindings, including built-in and auto-detected Profiles.
    pub(in crate::gpu_app) fn bindable_sessions(&self) -> Vec<(String, String)> {
        self.profile_summaries
            .iter()
            .filter(|s| self.profile_is_bindable_session(&s.id))
            .map(|s| (s.id.clone(), self.profile_display_name(&s.id)))
            .collect()
    }

    /// Sync config-panel state from the freshly loaded `global.yaml` + command
    /// groups (called when entering the page or after an external reload).
    pub(in crate::gpu_app) fn sync_config_panels(&mut self, yaml: &str, cx: &mut Context<Self>) {
        let panels = &mut self.settings_ui.config_panels;
        panels.logging = parse_logging_form(yaml);
        sync_logging_numeric_panel_values(panels);
        if !panels.hl_group.is_empty()
            && panels.hl_group != DEFAULT_GROUP_ID
            && !self.settings.highlight_groups.contains_key(&panels.hl_group)
        {
            panels.hl_group.clear();
        }
        let file = self.quick_commands_store.profile();
        if !file.groups.iter().any(|g| g.id == panels.cmd_group) {
            panels.cmd_group = file.default_group.clone();
        }
        cx.notify();
    }
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

pub(super) fn panel_line(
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

/// Shared top-of-page feature master switch row used by the session logging,
/// highlights, quick commands and MCP settings pages: one section card with a
/// FormRow (title + short description on the left, toggle on the right). Pages
/// render this card alone when the switch is off and hide their tabs/content.
pub(in crate::gpu_app) fn feature_master_switch(
    p: &Palette,
    id: &'static str,
    title: impl Into<String>,
    description: impl Into<String>,
    enabled: bool,
    errors: Vec<(String, bool)>,
    cx: &mut Context<GuiApp>,
    on_toggle: impl Fn(&mut GuiApp, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let align_start = !errors.is_empty();
    let mut row = FormRow::new(title)
        .description(description)
        .control(toggle_switch(id, p, enabled, cx, on_toggle))
        .errors(errors);
    if align_start {
        row = row.align_start();
    }
    section_card(p, None, vec![row.render(p)])
}

pub(super) fn swatch_box(p: &Palette, color: &str) -> AnyElement {
    let color = color.trim();
    let bg = match color.parse::<rabby_theme::Color>() {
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

pub(super) fn apply_highlight_style_flags(style: &mut HighlightStyle, dialog: &HlRuleDialog) {
    style.bold = if dialog.bold { Some(true) } else { None };
    style.italic = if dialog.italic { Some(true) } else { None };
    style.underline = if dialog.underline { Some(true) } else { None };
}

pub(super) fn parse_color(raw: &str) -> Result<Option<rabby_logging::HighlightColor>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let value = serde_yaml::from_str::<serde_yaml::Value>(raw)
        .map_err(|_| t("settings.highlights.invalid_color"))?;
    let color = serde_yaml::from_value::<rabby_logging::HighlightColor>(value)
        .map_err(|_| t("settings.highlights.invalid_color"))?;
    let _ = color.resolve().map_err(|_| t("settings.highlights.invalid_color"))?;
    Ok(Some(color))
}

// ---------------------------------------------------------------------------
// State helpers (called from render + handlers)
// ---------------------------------------------------------------------------

impl GuiApp {
    pub(super) fn current_highlight_rules(&self) -> Vec<HighlightRule> {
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

    /// Display name of the implicit default highlight group: the configured
    /// `logging.highlight_default_name` when non-empty, otherwise the
    /// localized "默认组"/"Default group" label.
    pub(super) fn highlight_default_group_name(&self) -> String {
        let custom = self.settings.highlight_default_name.trim();
        if custom.is_empty() {
            t("settings.highlights.default_group")
        } else {
            custom.to_string()
        }
    }

    /// Persist the default highlight rules + named groups to `global.yaml`.
    pub(super) fn commit_highlights(&mut self, cx: &mut Context<Self>) {
        self.commit_highlights_inner(cx, true);
    }

    /// Debounced variant used by inline scheme-name edits (~600ms via the
    /// settings save queue).
    pub(super) fn commit_highlights_debounced(&mut self, cx: &mut Context<Self>) {
        self.commit_highlights_inner(cx, false);
    }

    fn commit_highlights_inner(&mut self, cx: &mut Context<Self>, immediate: bool) {
        let default_rules = self.settings.highlights.clone();
        let groups = self.settings.highlight_groups.clone();
        let enabled = self.settings.highlights_enabled;
        let default_group = self.settings.highlight_default_group.clone();
        let default_name = self.settings.highlight_default_name.trim().to_string();
        let disabled_groups = self.settings.highlight_disabled_groups.clone();
        let disabled_sessions = self.settings.highlight_disabled_sessions.clone();
        let enabled_profiles = self.settings.highlight_enabled_profiles.clone();
        let bindings = self.settings.highlight_bindings.clone();
        let default_yaml = render_highlight_rules_yaml(&default_rules);
        let groups_yaml = render_highlight_groups_yaml(&groups);
        let enabled_yaml = render_string_list_yaml(&enabled_profiles);
        let bindings_yaml = render_string_map_yaml(&bindings);
        self.settings_apply_patch(cx, immediate, move |yaml| {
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
                &["logging", "highlight_default_group"],
                crate::settings_config::PatchValue::Str(default_group.clone()),
            );
            out = crate::settings_config::patch_yaml_path(
                &out,
                &["logging", "highlight_default_name"],
                crate::settings_config::PatchValue::Str(default_name.clone()),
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
            out = crate::settings_config::patch_yaml_path(
                &out,
                &["logging", "highlight_enabled_profiles"],
                crate::settings_config::PatchValue::Yaml(enabled_yaml.clone()),
            );
            out = crate::settings_config::patch_yaml_path(
                &out,
                &["logging", "highlight_bindings"],
                crate::settings_config::PatchValue::Yaml(bindings_yaml.clone()),
            );
            out
        });
        if immediate {
            self.notice_success(t("settings.highlights.saved"), cx);
        }
    }

    /// Restore only the built-in default scheme and its eight rules; user
    /// schemes/rules stay untouched (issue #32 feature 3).
    pub(super) fn restore_builtin_highlight_defaults(&mut self, cx: &mut Context<Self>) {
        self.clear_config_panel_inputs(&["hl-scheme-name"]);
        self.settings.restore_builtin_highlight_defaults();
        self.commit_highlights(cx);
    }

    pub(in crate::gpu_app) fn commit_command_groups(
        &mut self,
        profile: QuickCommandsProfile,
        cx: &mut Context<Self>,
    ) {
        self.commit_quick_commands_profile(
            profile,
            QuickCommandsSaveAction::Commit,
            cx,
        );
    }
}

// ---------------------------------------------------------------------------
// Shared config-panel helpers (tabs, profile groups, binding tables, selects)
// ---------------------------------------------------------------------------


// ---------------------------------------------------------------------------
// Logging page (session logging; app diagnostics live on the About page)
// ---------------------------------------------------------------------------

pub(super) fn logging_field_errors(form: &LoggingForm) -> HashMap<&'static str, String> {
    validate_logging_form(form)
        .into_iter()
        .map(|(field, detail)| {
            let message = match field {
                "dir" => t("settings.logging.dir_invalid"),
                "sessions_filename_template" => {
                    t_args("settings.logging.filename_invalid", &[("message", detail)])
                }
                "sessions_timestamp_template" => {
                    t_args("settings.logging.timestamp_invalid", &[("message", detail)])
                }
                "sessions_scope" => t("settings.logging.scope_invalid"),
                _ => t_args("settings.logging.range_hint", &[("range", detail)]),
            };
            (field, message)
        })
        .collect()
}


pub(in crate::gpu_app) fn t_o(key: &str) -> String {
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
        "output" => t("settings.logging.opt.output"),
        "input" => t("settings.logging.opt.input"),
        "both" => t("settings.logging.opt.both"),
        _ => key.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Highlights page (tabs: groups / session binding)
// ---------------------------------------------------------------------------

