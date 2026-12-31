//! Config panels — dialogs.

use super::*;

pub(super) const HL_RULE_INPUT_KEYS: &[&str] = &[
    "hl-d-name",
    "hl-d-pattern",
    "hl-d-priority",
    "hl-d-fg",
    "hl-d-bg",
];

fn clear_rule_color_button(
    p: &Palette,
    key: &'static str,
    dialog_clear: fn(&mut HlRuleDialog),
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    row_icon_button(
        p,
        key,
        "clear",
        t("settings.highlights.clear_color"),
        false,
        cx,
        move |this, window, cx| {
            if let Some(d) = this.settings_ui.config_panels.hl_rule_dialog.as_mut() {
                dialog_clear(d);
            }
            let field = key.trim_end_matches("-clear");
            this.settings_ui
                .config_panels
                .values
                .insert(field.to_string(), String::new());
            if let Some(input) = this
                .settings_ui
                .config_panels
                .inputs
                .get(field)
                .cloned()
            {
                input.update(cx, |state, cx| {
                    state.set_value(String::new(), window, cx);
                });
            }
            cx.notify();
        },
    )
}

impl GuiApp {
    pub(super) fn update_highlight_rule(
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

    pub(super) fn delete_highlight_rule(&mut self, group: &str, rule_id: &str, cx: &mut Context<Self>) {
        if apply_highlight_rule_delete(&mut self.settings, group, rule_id) {
            self.commit_highlights(cx);
        }
    }

    pub(super) fn open_highlight_rule_dialog(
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
                case_sensitive: r.case_sensitive,
                whole_word: r.whole_word,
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
                case_sensitive: false,
                whole_word: false,
                scope: "both".into(),
                priority: "0".into(),
                ..Default::default()
            },
        };
        self.settings_ui.config_panels.hl_rule_dialog = Some(dialog);
        cx.notify();
    }

    pub(super) fn submit_highlight_rule_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        if pattern.is_empty() || pattern.chars().count() > rabby_logging::MAX_HIGHLIGHT_PATTERN_LEN {
            d.error = Some(t("settings.highlights.invalid_pattern"));
            self.settings_ui.config_panels.hl_rule_dialog = Some(d);
            cx.notify();
            return;
        }
        let probe = HighlightRule {
            id: id.clone(),
            name: None,
            enabled: true,
            match_mode: d.match_mode,
            case_sensitive: d.case_sensitive,
            whole_word: d.match_mode == HighlightMatchMode::Literal && d.whole_word,
            pattern: pattern.clone(),
            scope: rabby_logging::HighlightScope::Both,
            style: HighlightStyle::default(),
            priority: 0,
            action: rabby_logging::HighlightAction::Highlight,
        };
        if let Err(e) = rabby_logging::compile_highlight_rule_pattern(&probe) {
            d.error = Some(match e {
                rabby_logging::HighlightPatternError::Unsafe(_) => {
                    t("settings.highlights.invalid_unsafe_regex")
                }
                _ => t("settings.highlights.invalid_regex"),
            });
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
        let scope = rabby_logging::HighlightScope::parse(&d.scope);
        if !scope.is_valid() {
            d.error = Some(t("settings.highlights.invalid_scope"));
            self.settings_ui.config_panels.hl_rule_dialog = Some(d);
            cx.notify();
            return;
        }
        let priority = d.priority.trim().parse::<i64>().unwrap_or(0);
        let mut style = HighlightStyle { fg, bg, ..Default::default() };
        apply_highlight_style_flags(&mut style, &d);
        let auto_name: String = pattern.chars().take(30).collect();
        let name = if d.name.trim().is_empty() {
            Some(auto_name.trim().to_string()).filter(|n| !n.is_empty())
        } else {
            Some(d.name.trim().to_string())
        };
        let rule = HighlightRule {
            id: id.clone(),
            name,
            enabled: d.enabled,
            match_mode: d.match_mode,
            case_sensitive: d.case_sensitive,
            whole_word: d.match_mode == HighlightMatchMode::Literal && d.whole_word,
            pattern,
            scope,
            style,
            priority,
            action: rabby_logging::HighlightAction::Highlight,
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

    pub(super) fn delete_highlight_group(&mut self, group: &str, cx: &mut Context<Self>) {
        if apply_highlight_group_delete(&mut self.settings, group) {
            if self.settings_ui.config_panels.hl_group == group {
                self.settings_ui.config_panels.hl_group.clear();
            }
            self.commit_highlights(cx);
        }
    }

    /// Set the default highlight group (`""` / `"default"` = implicit default
    /// group `logging.highlights`; otherwise an existing named group id).
    pub(super) fn set_default_highlight_group(&mut self, group: &str, cx: &mut Context<Self>) {
        let target = group.trim();
        let next = if target.is_empty() || target == rabby_logging::DEFAULT_HIGHLIGHT_GROUP {
            rabby_logging::DEFAULT_HIGHLIGHT_GROUP.to_string()
        } else if self.settings.highlight_groups.contains_key(target) {
            target.to_string()
        } else {
            return;
        };
        if self.settings.highlight_default_group == next {
            return;
        }
        self.settings.highlight_default_group = next;
        self.commit_highlights(cx);
    }

    pub(super) fn submit_group_dialog(&mut self, kind: GroupDialogKind, cx: &mut Context<Self>) {
        let d = match kind {
            GroupDialogKind::Highlight => self.settings_ui.config_panels.hl_group_dialog.clone(),
            GroupDialogKind::HighlightDefault => {
                self.settings_ui.config_panels.hl_default_name_dialog.clone()
            }
            GroupDialogKind::Command => self.settings_ui.config_panels.cmd_group_dialog.clone(),
        };
        let Some(mut d) = d else { return };
        let panels = &mut self.settings_ui.config_panels;
        let name_key = match kind {
            GroupDialogKind::Highlight => "hl-g-name",
            GroupDialogKind::HighlightDefault => "hl-def-g-name",
            GroupDialogKind::Command => "cmd-g-name",
        };
        if let Some(v) = panels.values.get(name_key) {
            d.name = v.clone();
        }
        match kind {
            GroupDialogKind::HighlightDefault => {
                if let Err(msg) = rabby_logging::validate_highlight_default_name(&d.name) {
                    d.error = Some(t_args(
                        "settings.highlights.default_name_invalid",
                        &[("message", msg)],
                    ));
                    self.set_group_dialog(kind, Some(d), cx);
                    return;
                }
                self.settings.highlight_default_name = d.name.trim().to_string();
                self.settings_ui.config_panels.hl_default_name_dialog = None;
                self.clear_config_panel_inputs(&["hl-def-g-name"]);
                self.commit_highlights(cx);
            }
            _ => {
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
                        let cfg = rabby_logging::HighlightGroupConfig {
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
                let mut file = self.quick_commands_store.profile();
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
            GroupDialogKind::HighlightDefault => unreachable!(),
        }
            }
        }
    }

    pub(super) fn set_group_dialog(
        &mut self,
        kind: GroupDialogKind,
        dialog: Option<GroupDialog>,
        cx: &mut Context<Self>,
    ) {
        let name_key = match kind {
            GroupDialogKind::Highlight => "hl-g-name",
            GroupDialogKind::HighlightDefault => "hl-def-g-name",
            GroupDialogKind::Command => "cmd-g-name",
        };
        {
            let panels = &mut self.settings_ui.config_panels;
            panels.values.remove(name_key);
            panels.inputs.remove(name_key);
        }
        match kind {
            GroupDialogKind::Highlight => self.settings_ui.config_panels.hl_group_dialog = dialog,
            GroupDialogKind::HighlightDefault => {
                self.settings_ui.config_panels.hl_default_name_dialog = dialog
            }
            GroupDialogKind::Command => self.settings_ui.config_panels.cmd_group_dialog = dialog,
        }
        cx.notify();
    }
}

impl GuiApp {
    pub(super) fn open_command_dialog(
        &mut self,
        group: &str,
        edit_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Reuse the same quick-command window as the bottom command dock.
        self.open_settings_quick_command_dialog(group, edit_id, window, cx);
    }

    pub(super) fn delete_quick_command(&mut self, group: &str, cmd_id: &str, cx: &mut Context<Self>) {
        let mut file = self.quick_commands_store.profile();
        if apply_quick_command_delete(&mut file, group, cmd_id) {
            self.commit_command_groups(file, cx);
        }
    }

    pub(super) fn set_default_command_group(&mut self, group: &str, cx: &mut Context<Self>) {
        let mut file = self.quick_commands_store.profile();
        if file.default_group == group {
            return;
        }
        if file.groups.iter().any(|g| g.id == group) {
            file.default_group = group.to_string();
            self.commit_command_groups(file, cx);
        }
    }

    /// Toggle one quick command between enabled and sleeping. Sleeping keeps
    /// the command persisted in the `quick-commands` Profile while filtering it
    /// out of the bottom command bar chips.
    pub(super) fn toggle_quick_command_sleeping(
        &mut self,
        group: &str,
        command_id: &str,
        cx: &mut Context<Self>,
    ) {
        let mut file = self.quick_commands_store.profile();
        let Some(group_cfg) = file.groups.iter_mut().find(|g| g.id == group) else {
            return;
        };
        let Some(command) = group_cfg.commands.iter_mut().find(|c| c.id == command_id) else {
            return;
        };
        command.enabled = !command.enabled;
        self.commit_command_groups(file, cx);
    }

    pub(super) fn delete_command_group(&mut self, group: &str, cx: &mut Context<Self>) {
        let mut file = self.quick_commands_store.profile();
        if is_default_command_group(&file, group) {
            self.notice_warning(t("settings.quick_commands.cannot_delete_default"), cx);
            return;
        }
        if apply_command_group_delete(&mut file, group) {
            self.settings_ui.config_panels.cmd_group = file.default_group.clone();
            if self.settings_ui.config_panels.cmd_rename_group.as_deref() == Some(group) {
                self.settings_ui.config_panels.cmd_rename_group = None;
            }
            self.commit_command_groups(file, cx);
        }
    }

    /// Start inline editing of a command group name (input in the group row;
    /// changes are persisted with a short debounce).
    pub(super) fn start_command_group_inline_rename(
        &mut self,
        group_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self
            .quick_commands_store
            .profile()
            .groups
            .iter()
            .find(|group| group.id == group_id)
            .map(|group| group.name.clone())
        else {
            return;
        };
        self.settings_ui.config_panels.cmd_rename_group = Some(group_id.to_string());
        let key = format!("cmd-g-name-{group_id}");
        let entity = self.config_input(&key, &name, true, window, cx);
        entity.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    /// Live-update the group name while typing inline (`ui.cmd_rename_group` is
    /// some). Empty names are ignored (the previous name stays persisted).
    pub(super) fn on_command_group_inline_input(
        &mut self,
        key: &str,
        value: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(group_id) = key.strip_prefix("cmd-g-name-") else {
            return;
        };
        let name = value.trim();
        if name.is_empty() || name.chars().count() > crate::quick_commands::MAX_GROUP_NAME_CHARS {
            return;
        }
        let mut file = self.quick_commands_store.profile();
        let Some(group) = file.groups.iter_mut().find(|group| group.id == group_id) else {
            return;
        };
        if group.name == name {
            return;
        }
        group.name = name.to_string();
        if self.quick_commands_store.apply_local(file).is_ok() {
            self.schedule_quick_commands_ui_save(cx);
        }
    }

    pub(super) fn finish_command_group_inline_rename(&mut self, cx: &mut Context<Self>) {
        let Some(group_id) = self.settings_ui.config_panels.cmd_rename_group.take() else {
            return;
        };
        let key = format!("cmd-g-name-{group_id}");
        self.settings_ui.config_panels.values.remove(&key);
        self.settings_ui.config_panels.inputs.remove(&key);
        cx.notify();
    }

    /// Duplicate a command group (commands copied, bindings cleared) directly
    /// after the source group and select it.
    pub(super) fn copy_command_group(&mut self, group_id: &str, cx: &mut Context<Self>) {
        let mut file = self.quick_commands_store.profile();
        let Some(idx) = file.groups.iter().position(|group| group.id == group_id) else {
            return;
        };
        let source = file.groups[idx].clone();
        let base_name = if source.name.trim().is_empty() {
            source.id.clone()
        } else {
            source.name.trim().to_string()
        };
        let copy_name = t_args(
            "settings.quick_commands.copy_group_name",
            &[("name", base_name)],
        );
        let existing_ids: Vec<String> = file.groups.iter().map(|group| group.id.clone()).collect();
        let new_id = unique_id_from_name(&copy_name, "cmd-group", |candidate| {
            existing_ids.iter().any(|id| id == candidate)
        });
        let new_group = QuickCommandGroup {
            id: new_id.clone(),
            name: copy_name,
            sessions: Vec::new(),
            groups: Vec::new(),
            commands: source.commands,
        };
        file.groups.insert(idx + 1, new_group);
        self.settings_ui.config_panels.cmd_group = new_id;
        self.commit_command_groups(file, cx);
    }

    /// Move a command up or down inside its group (order = button order).
    pub(super) fn move_quick_command(
        &mut self,
        group_id: &str,
        idx: usize,
        delta: i32,
        cx: &mut Context<Self>,
    ) {
        let mut file = self.quick_commands_store.profile();
        let Some(group) = file.groups.iter_mut().find(|group| group.id == group_id) else {
            return;
        };
        let len = group.commands.len();
        if idx >= len {
            return;
        }
        let target = idx as isize + delta as isize;
        if target < 0 || target >= len as isize {
            return;
        }
        group.commands.swap(idx, target as usize);
        self.commit_command_groups(file, cx);
    }
}

// ---------------------------------------------------------------------------
// Modal dialog overlay (rendered from the settings view's overlay layer)
// ---------------------------------------------------------------------------

impl GuiApp {
    pub(in crate::gpu_app) fn has_config_panel_dialog(&self) -> bool {
        let p = &self.settings_ui.config_panels;
        p.hl_rule_dialog.is_some()
            || p.hl_group_dialog.is_some()
            || p.hl_default_name_dialog.is_some()
            || p.cmd_group_dialog.is_some()
            || p.triggers.rule_dialog.is_some()
            || p.pending_delete.is_some()
    }

    pub(in crate::gpu_app) fn render_config_panel_dialog(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(pending) = self.settings_ui.config_panels.pending_delete.clone() {
            return self.render_config_panel_delete_dialog(pending, p, cx);
        }
        if self.settings_ui.config_panels.triggers.rule_dialog.is_some() {
            return self.render_trigger_rule_dialog(p, window, cx);
        }
        let hl_rule = self.settings_ui.config_panels.hl_rule_dialog.clone();
        let hl_group = self.settings_ui.config_panels.hl_group_dialog.clone();
        let hl_default = self.settings_ui.config_panels.hl_default_name_dialog.clone();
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
            let case_sensitive = d.case_sensitive;
            let whole_word = d.whole_word;
            let case_toggle = toggle_switch("hl-d-case", p, case_sensitive, cx, move |this, cx| {
                if let Some(d) = this.settings_ui.config_panels.hl_rule_dialog.as_mut() {
                    d.case_sensitive = !d.case_sensitive;
                }
                cx.notify();
            });
            let whole_toggle = toggle_switch("hl-d-whole", p, whole_word, cx, move |this, cx| {
                if let Some(d) = this.settings_ui.config_panels.hl_rule_dialog.as_mut() {
                    d.whole_word = !d.whole_word;
                }
                cx.notify();
            });
            let preview_fg = d
                .fg
                .trim()
                .parse::<rabby_theme::Color>()
                .map(to_gpui)
                .unwrap_or(p.text_primary);
            let preview_bg = d
                .bg
                .trim()
                .parse::<rabby_theme::Color>()
                .map(to_gpui)
                .unwrap_or(p.bg_active);
            let mut preview_text = div()
                .text_size(p.text_metric(MetricsKey::TextBody))
                .line_height(p.text_metric(MetricsKey::LineHeightBody))
                .text_color(preview_fg)
                .child(SharedString::from("Aa 192.168.1.1"));
            if bold {
                preview_text = preview_text.font_weight(FontWeight::BOLD);
            }
            if underline {
                preview_text = preview_text
                    .border_b(p.metric_rem(MetricsKey::BorderWidth))
                    .border_color(preview_fg);
            }
            let mut preview = div()
                .px(p.metric_rem(MetricsKey::SpaceMd))
                .py(p.metric_rem(MetricsKey::SpaceXs))
                .rounded(p.metric_rem(MetricsKey::RadiusSm))
                .border(p.metric_rem(MetricsKey::BorderWidth))
                .border_color(p.border_default)
                .bg(preview_bg)
                .child(preview_text);
            if italic {
                preview = preview.text_color(preview_fg);
            }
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
                .child(panel_line(
                    p,
                    t("settings.highlights.field.case_sensitive"),
                    None,
                    case_toggle,
                ))
                .children((!mode_is_regex).then(|| {
                    panel_line(
                        p,
                        t("settings.highlights.field.whole_word"),
                        Some(t("settings.highlights.field.whole_word_desc")),
                        whole_toggle,
                    )
                }))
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
                        .child(clear_rule_color_button(p, "hl-d-fg-clear", |d| d.fg.clear(), cx))
                }))
                .child(panel_line(p, t("settings.highlights.field.bg"), None, {
                    div()
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .w_full()
                        .child(swatch_box(p, &d.bg))
                        .child(div().flex_1().min_w(rp(0.0)).child(bg))
                        .child(clear_rule_color_button(p, "hl-d-bg-clear", |d| d.bg.clear(), cx))
                }))
                .child(panel_line(
                    p,
                    t("settings.highlights.field.style"),
                    None,
                    style_row,
                ))
                .child(panel_line(
                    p,
                    t("settings.highlights.field.preview"),
                    None,
                    preview.into_any_element(),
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
        } else if let Some(d) = hl_default {
            let cancel = Rc::new(|this: &mut GuiApp, cx: &mut Context<GuiApp>| {
                this.settings_ui.config_panels.hl_default_name_dialog = None;
                this.clear_config_panel_inputs(&["hl-def-g-name"]);
                cx.notify();
            });
            let ok = Box::new(|this: &mut GuiApp, _window: &mut Window, cx: &mut Context<GuiApp>| {
                this.submit_group_dialog(GroupDialogKind::HighlightDefault, cx);
            });
            (
                t("settings.highlights.rename_default_group"),
                self.render_group_dialog_body(p, "hl-def", &d, window, cx),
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

    /// Shared confirm dialog for highlighter / quick-command deletions. The
    /// target stays untouched until the danger button runs
    /// [`GuiApp::confirm_pending_panel_delete`]; cancel, header close, backdrop
    /// click and Esc clear the pending target without touching configuration.
    pub(super) fn render_config_panel_delete_dialog(
        &mut self,
        pending: PendingPanelDelete,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (title, hint) = match &pending {
            PendingPanelDelete::HighlightRule { name, .. } => (
                t_args(
                    "settings.highlights.delete_rule_title",
                    &[("name", name.clone())],
                ),
                t("settings.highlights.delete_rule_hint"),
            ),
            PendingPanelDelete::HighlightGroup { name, .. } => (
                t_args(
                    "settings.highlights.delete_group_title",
                    &[("name", name.clone())],
                ),
                t("settings.highlights.delete_group_hint"),
            ),
            PendingPanelDelete::QuickCommand { name, .. } => (
                t_args(
                    "settings.quick_commands.delete_command_title",
                    &[("name", name.clone())],
                ),
                t("settings.quick_commands.delete_command_hint"),
            ),
            PendingPanelDelete::CommandGroup { name, .. } => (
                t_args(
                    "settings.quick_commands.delete_group_title",
                    &[("name", name.clone())],
                ),
                t("settings.quick_commands.delete_group_hint"),
            ),
            PendingPanelDelete::TriggerRule { name, .. } => (
                t_args(
                    "settings.triggers.delete_rule_title",
                    &[("name", name.clone())],
                ),
                t("settings.triggers.delete_rule_hint"),
            ),
        };
        let body = div()
            .text_size(p.text_metric(MetricsKey::TextDesc))
            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
            .text_color(p.text_secondary)
            .child(SharedString::from(hint));
        let footer = vec![
            secondary_button(
                p,
                "config-delete-cancel",
                t("common.cancel"),
                None,
                cx,
                |this, _window, cx| {
                    this.cancel_pending_panel_delete(cx);
                },
            ),
            danger_button(
                p,
                "config-delete-confirm",
                t("common.delete"),
                cx,
                |this, _window, cx| {
                    this.confirm_pending_panel_delete(cx);
                },
            ),
        ];
        let (vw, vh) = self.viewport;
        Dialog::new("config-delete-dialog")
            .title(title)
            .width(DialogWidth::Small)
            .body(body)
            .footer_items(footer)
            .on_close(|this, _window, cx| {
                this.cancel_pending_panel_delete(cx);
            })
            .render(p, vw, vh, cx)
    }

    pub(super) fn render_group_dialog_body(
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

