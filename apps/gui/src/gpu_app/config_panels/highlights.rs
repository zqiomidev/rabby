//! Config panels — highlights.

use super::*;

impl GuiApp {
    pub(in crate::gpu_app) fn toggle_highlights_enabled(&mut self, cx: &mut Context<Self>) {
        self.settings.highlights_enabled = !self.settings.highlights_enabled;
        self.settings_ui.config_panels.logging.highlights_enabled = self.settings.highlights_enabled;
        self.commit_highlights(cx);
    }

    pub(in crate::gpu_app) fn render_config_highlights(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active_tab = self.settings_ui.config_panels.hl_tab;
        let group = self.settings_ui.config_panels.hl_group.clone();
        let renaming_group = self.settings_ui.config_panels.hl_rename_group.clone();
        let enabled = self.settings.highlights_enabled;
        let open_kind = self.settings_ui.config_panels.dropdown.clone();
        let binding_collapsed = self.settings_ui.config_panels.binding_collapsed.clone();
        let master_card = feature_master_switch(
            p,
            "settings-highlights-enabled",
            t("settings.highlights.enabled"),
            t("settings.highlights.master_desc"),
            enabled,
            Vec::new(),
            cx,
            |this, cx| this.toggle_highlights_enabled(cx),
        );
        if !enabled {
            // Master switch off: terminal highlighting is inactive and the
            // groups/binding configuration is hidden (retained in config).
            return PageShell::new(t("settings.nav.highlights"))
                .child(master_card)
                .render(p);
        }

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
                let named_default = self
                    .settings
                    .named_default_highlight_group()
                    .map(str::to_string);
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
                let restore_builtin = secondary_button(
                    p,
                    "settings-highlights-restore-builtin",
                    t("settings.highlights.restore_builtin"),
                    Some("refresh"),
                    cx,
                    |this, _window, cx| this.restore_builtin_highlight_defaults(cx),
                );
                let group_actions = div()
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .child(restore_builtin)
                    .child(add_group)
                    .into_any_element();
                body.push(section_header_row(
                    p,
                    t("settings.highlights.groups"),
                    Some(group_actions),
                ));
                let default_desc = t_args(
                    "settings.highlights.rules_count",
                    &[("count", self.settings.highlights.len().to_string())],
                );
                let default_name = self.highlight_default_group_name();
                let default_renaming = renaming_group.as_deref() == Some("");
                let default_name_editor = if default_renaming {
                    Some(self.config_field_box(
                        "hl-g-name-default",
                        &default_name,
                        false,
                        p,
                        window,
                        cx,
                    ))
                } else {
                    None
                };
                let default_edit_label = if default_renaming {
                    t("settings.highlights.finish_rename")
                } else {
                    t("settings.highlights.rename_group")
                };
                let default_edit = row_icon_button(
                    p,
                    "hl-group-edit-default",
                    if default_renaming { "check" } else { "edit" },
                    default_edit_label,
                    false,
                    cx,
                    move |this, window, cx| {
                        if this.settings_ui.config_panels.hl_rename_group.as_deref() == Some("") {
                            this.finish_highlight_group_inline_rename(cx);
                        } else {
                            this.start_highlight_group_inline_rename("", window, cx);
                        }
                    },
                );
                let default_copy = row_icon_button(
                    p,
                    "hl-group-copy-default",
                    "copy",
                    t("settings.highlights.copy_group"),
                    false,
                    cx,
                    move |this, _window, cx| this.duplicate_highlight_scheme("", cx),
                );
                let default_row = panel_group_row(
                    p,
                    PanelGroupRow {
                        row_id: "hl-group-default".to_string(),
                        aria_label: default_name.clone(),
                        selected: default_selected,
                        dot: if default_selected {
                            p.accent
                        } else {
                            p.text_secondary
                        },
                        name: default_name.clone(),
                        name_editor: default_name_editor,
                        description: default_desc,
                        first: true,
                        is_default: named_default.is_none(),
                        star_id: "hl-group-star-default".to_string(),
                        default_label: t("settings.common.default_group"),
                        set_default_label: t("settings.common.set_default_group"),
                        active_color: p.warning,
                        on_select: Box::new(|this, cx| {
                            this.settings_ui.config_panels.hl_group.clear();
                            cx.notify();
                        }),
                        on_set_default: Box::new(|this, cx| {
                            this.set_default_highlight_group("", cx);
                        }),
                        actions: vec![default_edit, default_copy],
                    },
                    cx,
                );
                let mut group_card = list_card(p).child(default_row);
                for (idx, (gid, name)) in group_entries.iter().enumerate() {
                    let selected = group == *gid;
                    let is_default = named_default.as_deref() == Some(gid.as_str());
                    let (rules_count, groups_count, sessions_count) = self
                        .settings
                        .highlight_groups
                        .get(gid)
                        .map(|cfg| (cfg.rules.len(), cfg.groups.len(), cfg.sessions.len()))
                        .unwrap_or_default();
                    let rules_summary = t_args(
                        "settings.highlights.rules_count",
                        &[("count", rules_count.to_string())],
                    );
                    let bindings_summary = if groups_count > 0 || sessions_count > 0 {
                        t_args(
                            "settings.highlights.bindings_summary",
                            &[
                                ("groups", groups_count.to_string()),
                                ("sessions", sessions_count.to_string()),
                            ],
                        )
                    } else {
                        String::new()
                    };
                    let description = if bindings_summary.is_empty() {
                        rules_summary
                    } else {
                        format!("{rules_summary} · {bindings_summary}")
                    };
                    let gid_click = gid.clone();
                    let gid_default = gid.clone();
                    let gid_rename = gid.clone();
                    let gid_delete = gid.clone();
                    let is_renaming = renaming_group.as_deref() == Some(gid.as_str());
                    let name_editor = if is_renaming {
                        let key = highlight_inline_rename_key(gid);
                        Some(self.config_field_box(&key, name, false, p, window, cx))
                    } else {
                        None
                    };
                    let edit_label = if is_renaming {
                        t("settings.highlights.finish_rename")
                    } else {
                        t("settings.highlights.rename_group")
                    };
                    let edit = row_icon_button(
                        p,
                        SharedString::from(format!("hl-group-edit-{idx}")),
                        if is_renaming { "check" } else { "edit" },
                        edit_label,
                        false,
                        cx,
                        move |this, window, cx| {
                            if this.settings_ui.config_panels.hl_rename_group.as_deref()
                                == Some(gid_rename.as_str())
                            {
                                this.finish_highlight_group_inline_rename(cx);
                            } else {
                                this.start_highlight_group_inline_rename(
                                    &gid_rename, window, cx,
                                );
                            }
                        },
                    );
                    let delete = row_icon_button(
                        p,
                        SharedString::from(format!("hl-group-delete-{idx}")),
                        "trash",
                        t("common.delete"),
                        true,
                        cx,
                        move |this, _window, cx| {
                            this.request_delete_highlight_group(&gid_delete, cx);
                        },
                    );
                    let gid_copy = gid.clone();
                    let copy = row_icon_button(
                        p,
                        SharedString::from(format!("hl-group-copy-{idx}")),
                        "copy",
                        t("settings.highlights.copy_group"),
                        false,
                        cx,
                        move |this, _window, cx| {
                            this.duplicate_highlight_scheme(&gid_copy, cx);
                        },
                    );
                    let row = panel_group_row(
                        p,
                        PanelGroupRow {
                            row_id: format!("hl-group-{gid}"),
                            aria_label: name.clone(),
                            selected,
                            dot: if selected { p.accent } else { p.text_secondary },
                            name: name.clone(),
                            name_editor,
                            description,
                            first: false,
                            is_default,
                            star_id: format!("hl-group-star-{gid}"),
                            default_label: t("settings.common.default_group"),
                            set_default_label: t("settings.common.set_default_group"),
                            active_color: p.warning,
                            on_select: Box::new(move |this, cx| {
                                this.settings_ui.config_panels.hl_group = gid_click.clone();
                                cx.notify();
                            }),
                            on_set_default: Box::new(move |this, cx| {
                                this.set_default_highlight_group(&gid_default, cx);
                            }),
                            actions: vec![edit, copy, delete],
                        },
                        cx,
                    );
                    group_card = group_card.child(row);
                }
                body.push(
                    group_card
                        .mb(p.metric_rem(MetricsKey::CardGap))
                        .into_any_element(),
                );

                let group_label = if group.is_empty() {
                    default_name.clone()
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
                body.push(section_header_row(
                    p,
                    format!("{} · {group_label}", t("settings.highlights.rules_title")),
                    Some(add_rule),
                ));
                let columns = [
                    PanelTableColumn::Leading,
                    PanelTableColumn::Name,
                    PanelTableColumn::Content,
                    PanelTableColumn::Toggle,
                    PanelTableColumn::Actions(2),
                ];
                let labels = [
                    t("settings.common.column.example"),
                    t("settings.common.column.name"),
                    t("settings.common.column.match"),
                    t("settings.common.column.enabled"),
                    t("settings.common.column.actions"),
                ];
                let rules = self.current_highlight_rules();
                let mut rule_card =
                    list_card(p).child(panel_table_header(p, &columns, &labels));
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
                        let pattern_preview = rule.pattern.replace(['\r', '\n'], " ");
                        let name = if let Some(name) = rule
                            .name
                            .as_deref()
                            .map(str::trim)
                            .filter(|name| !name.is_empty())
                        {
                            name.to_string()
                        } else {
                            let auto: String = rule.pattern.chars().take(30).collect();
                            auto.trim().to_string()
                        };
                        let name = if name.is_empty() { rule.id.clone() } else { name };
                        let compile_error = rabby_logging::compile_highlight_rule_pattern(rule)
                            .err()
                            .map(|err| match err {
                                rabby_logging::HighlightPatternError::Unsafe(_) => {
                                    t("settings.highlights.invalid_unsafe_regex")
                                }
                                _ => t("settings.highlights.invalid_regex"),
                            });
                        let rule_fg = rule
                            .style
                            .fg
                            .as_ref()
                            .and_then(|c| c.as_raw().trim().parse::<rabby_theme::Color>().ok())
                            .map(to_gpui)
                            .unwrap_or(p.text_primary);
                        let rule_bg = rule
                            .style
                            .bg
                            .as_ref()
                            .and_then(|c| c.as_raw().trim().parse::<rabby_theme::Color>().ok())
                            .map(to_gpui)
                            .unwrap_or(p.bg_active);
                        let mut preview_text = div()
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                            .font_family(mono_font())
                            .text_color(rule_fg)
                            .child(SharedString::from("Aa"));
                        if rule.style.bold == Some(true) {
                            preview_text = preview_text.font_weight(FontWeight::BOLD);
                        }
                        if rule.style.underline == Some(true) {
                            preview_text = preview_text
                                .border_b(p.metric_rem(MetricsKey::BorderWidth))
                                .border_color(rule_fg);
                        }
                        let mut leading_children = vec![div()
                            .px(p.metric_rem(MetricsKey::SpaceXs))
                            .py(p.metric_rem(MetricsKey::SpaceXxs))
                            .rounded(p.metric_rem(MetricsKey::RadiusSm))
                            .border(p.metric_rem(MetricsKey::BorderWidth))
                            .border_color(p.border_default)
                            .bg(rule_bg)
                            .flex_shrink_0()
                            .child(preview_text)
                            .into_any_element()];
                        if let Some(reason) = compile_error {
                            let warning = div()
                                .id(SharedString::from(format!("hl-rule-warn-{idx}")))
                                .child(ui_icon_inline("alert", p, p.danger));
                            leading_children.push(tip(warning, reason, p).into_any_element());
                        }
                        let leading = div()
                            .flex()
                            .items_center()
                            .gap(p.metric_rem(MetricsKey::SpaceXxs))
                            .children(leading_children)
                            .into_any_element();
                        let name_cell = panel_table_text(
                            p,
                            format!("hl-rule-name-{idx}"),
                            name.clone(),
                            name,
                            false,
                            !rule_enabled,
                            true,
                        );
                        let mut content = div()
                            .flex()
                            .items_center()
                            .gap(p.metric_rem(MetricsKey::SpaceXxs))
                            .min_w(rp(0.0))
                            .w_full()
                            .child(panel_table_text(
                                p,
                                format!("hl-rule-match-{idx}"),
                                pattern_preview,
                                rule.pattern.clone(),
                                true,
                                true,
                                false,
                            ));
                        if rule.match_mode == HighlightMatchMode::Regex {
                            content = content.child(badge(
                                ".*",
                                p.bg_active,
                                p.text_secondary,
                                p,
                            ));
                        }
                        let cur_group_toggle = group.clone();
                        let cur_group_edit = group.clone();
                        let cur_group_delete = group.clone();
                        let rid_toggle = rule_id.clone();
                        let rid_edit = rule_id.clone();
                        let rid_delete = rule_id.clone();
                        let edit = row_icon_button(
                            p,
                            SharedString::from(format!("hl-rule-edit-{idx}")),
                            "edit",
                            t("common.edit"),
                            false,
                            cx,
                            move |this, _window, cx| {
                                this.open_highlight_rule_dialog(
                                    &cur_group_edit,
                                    Some(&rid_edit),
                                    cx,
                                );
                            },
                        );
                        let delete = row_icon_button(
                            p,
                            SharedString::from(format!("hl-rule-del-{idx}")),
                            "trash",
                            t("common.delete"),
                            true,
                            cx,
                            move |this, _window, cx| {
                                this.request_delete_highlight_rule(
                                    &cur_group_delete,
                                    &rid_delete,
                                    cx,
                                );
                            },
                        );
                        let toggle_id =
                            SharedString::from(format!("hl-rule-toggle-{idx}"));
                        let toggle = toggle_switch(
                            toggle_id,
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
                        );
                        let actions = panel_table_actions(p, vec![edit, delete]);
                        let row = panel_table_row(
                            p,
                            format!("hl-rule-row-{idx}"),
                            idx == 0,
                            &columns,
                            vec![
                                leading,
                                name_cell,
                                content.into_any_element(),
                                toggle,
                                actions,
                            ],
                        );
                        rule_card = rule_card.child(row);
                    }
                }
                body.push(rule_card.into_any_element());
            }
            HighlightTab::Binding => {
                let groups = self.panel_profile_groups();
                let mut binding_groups: Vec<PanelBindingGroup> = Vec::new();
                for group in groups {
                    let sessions = self.panel_group_sessions(Some(&group.id));
                    if sessions.is_empty() {
                        continue;
                    }
                    let profile_ids: Vec<String> =
                        sessions.iter().map(|(id, _)| id.clone()).collect();
                    let mut children = Vec::new();
                    for (id, name) in &sessions {
                        let control = self.highlight_binding_control(p, id, &open_kind, cx);
                        children.push(PanelBindingChild {
                            name: name.clone(),
                            control,
                        });
                    }
                    let group_control = self.highlight_binding_group_control(
                        p,
                        &group.id,
                        &profile_ids,
                        &open_kind,
                        cx,
                    );
                    binding_groups.push(PanelBindingGroup {
                        key: group.id.clone(),
                        dot: Some(panel_group_dot(p, &group.color)),
                        name: group.name,
                        control: Some(group_control),
                        children,
                    });
                }
                let mut ungrouped_children = Vec::new();
                for (id, name) in self.panel_group_sessions(None) {
                    let control = self.highlight_binding_control(p, &id, &open_kind, cx);
                    ungrouped_children.push(PanelBindingChild { name, control });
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
                    t("settings.highlights.binding_column"),
                    binding_groups,
                    &binding_collapsed,
                    None,
                    cx,
                ));
            }
        }

        PageShell::new(t("settings.nav.highlights"))
            .child(master_card)
            .child(div().mb(p.metric_rem(MetricsKey::SpaceMd)).child(tabs))
            .children(body)
            .render(p)
    }
}

/// Input key used by highlight scheme/group inline rename rows.
pub(super) fn highlight_inline_rename_key(group_id: &str) -> String {
    if group_id.is_empty() {
        "hl-g-name-default".to_string()
    } else {
        format!("hl-g-name-{group_id}")
    }
}

/// Resolve an inline rename input key back to its scheme/group id (`""` for
/// the built-in default scheme).
pub(super) fn highlight_inline_group_id(key: &str) -> Option<String> {
    let rest = key.strip_prefix("hl-g-name-")?;
    if rest == "default" {
        Some(String::new())
    } else if rest.is_empty() {
        None
    } else {
        Some(rest.to_string())
    }
}

impl GuiApp {
    pub(super) fn duplicate_highlight_scheme(&mut self, group: &str, cx: &mut Context<Self>) {
        let fallback = self.highlight_default_group_name();
        let suffix = t("settings.highlights.copy_suffix");
        if let Some(new_id) = duplicate_highlight_group(&mut self.settings, group, &fallback, &suffix)
        {
            self.finish_highlight_group_inline_rename(cx);
            self.settings_ui.config_panels.hl_group = new_id;
            self.commit_highlights(cx);
            self.notice_success(t("settings.highlights.copied"), cx);
        }
    }

    /// Start inline renaming for a highlight scheme (or the built-in default
    /// scheme when `group_id` is empty) directly in its list row.
    pub(super) fn start_highlight_group_inline_rename(
        &mut self,
        group_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = if group_id.is_empty() {
            self.highlight_default_group_name()
        } else {
            let Some(cfg) = self.settings.highlight_groups.get(group_id) else {
                return;
            };
            if cfg.name.trim().is_empty() {
                group_id.to_string()
            } else {
                cfg.name.clone()
            }
        };
        self.finish_highlight_group_inline_rename(cx);
        self.settings_ui.config_panels.hl_rename_group = Some(group_id.to_string());
        let key = highlight_inline_rename_key(group_id);
        let entity = self.config_input(&key, &name, true, window, cx);
        entity.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    /// Live-update the scheme/group name while typing inline. Invalid/empty
    /// named-scheme values are ignored (the previous name stays persisted);
    /// clearing the default scheme name resets it to the localized fallback.
    pub(super) fn on_highlight_group_inline_input(
        &mut self,
        key: &str,
        value: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(group_id) = highlight_inline_group_id(key) else {
            return;
        };
        let name = value.trim();
        if group_id.is_empty() {
            if rabby_logging::validate_highlight_default_name(name).is_err() {
                return;
            }
            if self.settings.highlight_default_name == name {
                return;
            }
            self.settings.highlight_default_name = name.to_string();
            self.commit_highlights_debounced(cx);
        } else {
            if name.is_empty() || rabby_logging::validate_highlight_default_name(name).is_err() {
                return;
            }
            let Some(cfg) = self.settings.highlight_groups.get_mut(&group_id) else {
                return;
            };
            if cfg.name == name {
                return;
            }
            cfg.name = name.to_string();
            self.commit_highlights_debounced(cx);
        }
    }

    pub(super) fn finish_highlight_group_inline_rename(&mut self, cx: &mut Context<Self>) {
        let Some(group_id) = self.settings_ui.config_panels.hl_rename_group.take() else {
            return;
        };
        let key = highlight_inline_rename_key(&group_id);
        self.settings_ui.config_panels.values.remove(&key);
        self.settings_ui.config_panels.inputs.remove(&key);
        cx.notify();
    }

    pub(super) fn highlight_binding_control(
        &self,
        p: &Palette,
        profile_id: &str,
        open_kind: &Option<PanelDropdown>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let enabled = highlight_profile_enabled(&self.settings, profile_id);
        let bound = self
            .settings
            .highlight_bindings
            .get(profile_id)
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty() && id != rabby_logging::DEFAULT_HIGHLIGHT_GROUP);
        let label = self.highlight_scheme_label(bound.as_deref());
        let kind = PanelDropdown::HlSession(profile_id.to_string());
        let select = self.panel_select_state(
            p,
            format!("hl-bind-session-{profile_id}"),
            label,
            kind.clone(),
            open_kind.as_ref() == Some(&kind),
            !enabled,
            Some(
                p.metric(MetricsKey::SelectWidth)
                    - p.metric(MetricsKey::ToggleWidth)
                    - p.metric(MetricsKey::SpaceXs),
            ),
            cx,
        );
        let pid = profile_id.to_string();
        let toggle = toggle_switch(
            SharedString::from(format!("hl-bind-enable-{profile_id}")),
            p,
            enabled,
            cx,
            move |this, cx| {
                let next = !highlight_profile_enabled(&this.settings, &pid);
                if set_highlight_profile_enabled(&mut this.settings, &pid, next) {
                    this.commit_highlights(cx);
                }
            },
        );
        div()
            .flex()
            .items_center()
            .justify_end()
            .gap(p.metric_rem(MetricsKey::SpaceXs))
            .child(select)
            .child(toggle)
            .into_any_element()
    }

    /// Group-level highlight binding control: scheme select + enable toggle
    /// applied to every profile in a profile group.
    pub(super) fn highlight_binding_group_control(
        &self,
        p: &Palette,
        group_key: &str,
        profile_ids: &[String],
        open_kind: &Option<PanelDropdown>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let common = highlight_common_binding_scheme(&self.settings, profile_ids);
        let label = self.highlight_scheme_label(common.as_deref());
        let kind = PanelDropdown::HlGroup(group_key.to_string());
        let select = self.panel_select_state(
            p,
            format!("hl-bind-group-scheme-{group_key}"),
            label,
            kind.clone(),
            open_kind.as_ref() == Some(&kind),
            false,
            Some(
                p.metric(MetricsKey::SelectWidth)
                    - p.metric(MetricsKey::ToggleWidth)
                    - p.metric(MetricsKey::SpaceXs),
            ),
            cx,
        );
        let enabled = !profile_ids.is_empty()
            && profile_ids
                .iter()
                .all(|id| highlight_profile_enabled(&self.settings, id));
        let ids = profile_ids.to_vec();
        let toggle = toggle_switch(
            SharedString::from(format!("hl-bind-group-enable-{group_key}")),
            p,
            enabled,
            cx,
            move |this, cx| {
                let next = !enabled;
                let mut changed = false;
                for id in &ids {
                    changed |= set_highlight_profile_enabled(&mut this.settings, id, next);
                }
                if changed {
                    this.commit_highlights(cx);
                }
            },
        );
        div()
            .flex()
            .items_center()
            .justify_end()
            .gap(p.metric_rem(MetricsKey::SpaceXs))
            .child(select)
            .child(toggle)
            .into_any_element()
    }
}

/// Common scheme binding shared by all profiles in a group (`None` = default
/// scheme or mixed bindings).
pub(super) fn highlight_common_binding_scheme(
    settings: &crate::workspace_config::GuiSettings,
    profile_ids: &[String],
) -> Option<String> {
    let values: Vec<Option<String>> = profile_ids
        .iter()
        .map(|id| {
            settings
                .highlight_bindings
                .get(id)
                .map(|value| value.trim().to_string())
                .filter(|value| {
                    !value.is_empty() && value != rabby_logging::DEFAULT_HIGHLIGHT_GROUP
                })
        })
        .collect();
    let first = values.first()?.clone();
    if values.iter().all(|value| value == &first) {
        first
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Quick commands page
// ---------------------------------------------------------------------------

