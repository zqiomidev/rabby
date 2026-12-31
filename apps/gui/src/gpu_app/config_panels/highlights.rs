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
                let default_edit = row_icon_button(
                    p,
                    "hl-group-edit-default",
                    "edit",
                    t("common.edit"),
                    false,
                    cx,
                    move |this, _window, cx| {
                        let name = this.settings.highlight_default_name.clone();
                        this.set_group_dialog(
                            GroupDialogKind::HighlightDefault,
                            Some(GroupDialog {
                                edit_id: None,
                                name,
                                error: None,
                            }),
                            cx,
                        );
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
                        name_editor: None,
                        description: default_desc,
                        first: true,
                        is_default: named_default.is_none(),
                        star_id: "hl-group-star-default".to_string(),
                        default_label: t("settings.common.default_group"),
                        set_default_label: t("settings.common.set_default_group"),
                        active_color: p.warning,
                        on_select: Box::new(|this, cx| {
                            this.settings_ui.config_panels.hl_group.clear();
                            this.clear_config_panel_inputs(&["hl-scheme-name"]);
                            cx.notify();
                        }),
                        on_set_default: Box::new(|this, cx| {
                            this.set_default_highlight_group("", cx);
                        }),
                        actions: vec![default_copy, default_edit],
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
                    let gid_edit = gid.clone();
                    let gid_delete = gid.clone();
                    let edit = row_icon_button(
                        p,
                        SharedString::from(format!("hl-group-edit-{idx}")),
                        "edit",
                        t("common.edit"),
                        false,
                        cx,
                        move |this, _window, cx| {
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
                            name_editor: None,
                            description,
                            first: false,
                            is_default,
                            star_id: format!("hl-group-star-{gid}"),
                            default_label: t("settings.common.default_group"),
                            set_default_label: t("settings.common.set_default_group"),
                            active_color: p.warning,
                            on_select: Box::new(move |this, cx| {
                                this.settings_ui.config_panels.hl_group = gid_click.clone();
                                this.clear_config_panel_inputs(&["hl-scheme-name"]);
                                cx.notify();
                            }),
                            on_set_default: Box::new(move |this, cx| {
                                this.set_default_highlight_group(&gid_default, cx);
                            }),
                            actions: vec![copy, edit, delete],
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
                let scheme_name_input =
                    self.config_field_box("hl-scheme-name", &group_label, false, p, window, cx);
                let scheme_name_card = section_card(
                    p,
                    None,
                    vec![FormRow::new(t("settings.highlights.field.scheme_name"))
                        .control(scheme_name_input)
                        .render(p)],
                );
                body.push(
                    div()
                        .mb(p.metric_rem(MetricsKey::CardGap))
                        .child(scheme_name_card)
                        .into_any_element(),
                );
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
                let rules = self.current_highlight_rules();
                let rule_count = rules.len();
                let mut rule_card = list_card(p);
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
                        let preview = div()
                            .px(p.metric_rem(MetricsKey::SpaceXs))
                            .py(p.metric_rem(MetricsKey::SpaceXxs))
                            .rounded(p.metric_rem(MetricsKey::RadiusSm))
                            .border(p.metric_rem(MetricsKey::BorderWidth))
                            .border_color(p.border_default)
                            .bg(rule_bg)
                            .flex_shrink_0()
                            .child(preview_text)
                            .into_any_element();
                        let mut leading = vec![preview];
                        if let Some(reason) = compile_error.clone() {
                            let warning = div()
                                .id(SharedString::from(format!("hl-rule-warn-{idx}")))
                                .child(ui_icon_inline("alert", p, p.danger));
                            leading.push(tip(warning, reason, p).into_any_element());
                        }
                        let badge_el = (rule.match_mode == HighlightMatchMode::Regex)
                            .then(|| badge(".*", p.bg_active, p.text_secondary, p));
                        let description = pattern_preview.clone();
                        let cur_group_toggle = group.clone();
                        let cur_group_edit = group.clone();
                        let cur_group_delete = group.clone();
                        let cur_group_up = group.clone();
                        let cur_group_down = group.clone();
                        let rid_toggle = rule_id.clone();
                        let rid_edit = rule_id.clone();
                        let rid_delete = rule_id.clone();
                        let rid_up = rule_id.clone();
                        let rid_down = rule_id.clone();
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
                        let move_up = (idx > 0).then(|| {
                            row_icon_button(
                                p,
                                SharedString::from(format!("hl-rule-up-{idx}")),
                                "chevron-up",
                                t("settings.highlights.move_up"),
                                false,
                                cx,
                                move |this, _window, cx| {
                                    this.move_highlight_rule(&cur_group_up, &rid_up, -1, cx);
                                },
                            )
                        });
                        let move_down = (idx + 1 < rule_count).then(|| {
                            row_icon_button(
                                p,
                                SharedString::from(format!("hl-rule-down-{idx}")),
                                "chevron-down",
                                t("settings.highlights.move_down"),
                                false,
                                cx,
                                move |this, _window, cx| {
                                    this.move_highlight_rule(&cur_group_down, &rid_down, 1, cx);
                                },
                            )
                        });
                        let mut actions = Vec::new();
                        if let Some(up) = move_up {
                            actions.push(up);
                        }
                        if let Some(down) = move_down {
                            actions.push(down);
                        }
                        actions.push(edit);
                        actions.push(delete);
                        let row = panel_item_row(
                            p,
                            PanelItemRow {
                                row_id: format!("hl-rule-row-{idx}"),
                                first: idx == 0,
                                leading,
                                name,
                                name_muted: !rule_enabled,
                                badge: badge_el,
                                description,
                                description_mono: true,
                                toggle: Some(PanelItemToggle {
                                    id: SharedString::from(format!("hl-rule-toggle-{idx}")),
                                    checked: rule_enabled,
                                    on_toggle: Box::new(move |this, cx| {
                                        this.update_highlight_rule(
                                            &cur_group_toggle,
                                            &rid_toggle,
                                            |rule| {
                                                rule.enabled = !rule.enabled;
                                            },
                                            cx,
                                        );
                                    }),
                                }),
                                actions,
                            },
                            cx,
                        );
                        rule_card = rule_card.child(row);
                    }
                }
                body.push(rule_card.into_any_element());
            }
            HighlightTab::Binding => {
                let search_field = self.config_field_box("hl-bind-search", "", false, p, window, cx);
                let search_card = section_card(
                    p,
                    None,
                    vec![FormRow::new(t("settings.highlights.search_profiles"))
                        .control(search_field)
                        .render(p)],
                );
                body.push(
                    div()
                        .mb(p.metric_rem(MetricsKey::CardGap))
                        .child(search_card)
                        .into_any_element(),
                );
                let search = self
                    .settings_ui
                    .config_panels
                    .values
                    .get("hl-bind-search")
                    .cloned()
                    .unwrap_or_default()
                    .trim()
                    .to_lowercase();
                let matches = |id: &str, name: &str| {
                    search.is_empty()
                        || name.to_lowercase().contains(&search)
                        || id.to_lowercase().contains(&search)
                };
                let groups = self.panel_profile_groups();
                let group_rows: Vec<(PanelGroup, Vec<(String, String)>)> = groups
                    .into_iter()
                    .map(|group| {
                        let sessions = self
                            .panel_group_sessions(Some(&group.id))
                            .into_iter()
                            .filter(|(id, name)| matches(id, name))
                            .collect();
                        (group, sessions)
                    })
                    .collect();
                let ungrouped: Vec<(String, String)> = self
                    .panel_group_sessions(None)
                    .into_iter()
                    .filter(|(id, name)| matches(id, name))
                    .collect();
                let mut binding_groups: Vec<PanelBindingGroup> = Vec::new();
                for (group, sessions) in group_rows {
                    if sessions.is_empty() && !search.is_empty() {
                        continue;
                    }
                    let mut children = Vec::new();
                    for (id, name) in sessions {
                        let control = self.highlight_binding_control(p, &id, &open_kind, cx);
                        children.push(PanelBindingChild { name, control });
                    }
                    if children.is_empty() {
                        continue;
                    }
                    binding_groups.push(PanelBindingGroup {
                        key: group.id.clone(),
                        dot: Some(panel_group_dot(p, &group.color)),
                        name: group.name,
                        control: None,
                        children,
                    });
                }
                let mut ungrouped_children = Vec::new();
                for (id, name) in ungrouped {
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
                    Some(t("settings.highlights.no_bound_profiles")),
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

impl GuiApp {
    pub(super) fn duplicate_highlight_scheme(&mut self, group: &str, cx: &mut Context<Self>) {
        let fallback = self.highlight_default_group_name();
        let suffix = t("settings.highlights.copy_suffix");
        if let Some(new_id) = duplicate_highlight_group(&mut self.settings, group, &fallback, &suffix)
        {
            self.settings_ui.config_panels.hl_group = new_id;
            self.clear_config_panel_inputs(&["hl-scheme-name"]);
            self.commit_highlights(cx);
            self.notice_success(t("settings.highlights.copied"), cx);
        }
    }

    pub(super) fn move_highlight_rule(
        &mut self,
        group: &str,
        rule_id: &str,
        delta: i32,
        cx: &mut Context<Self>,
    ) {
        if move_highlight_rule_in_group(&mut self.settings, group, rule_id, delta) {
            self.commit_highlights(cx);
        }
    }

    pub(super) fn apply_highlight_scheme_name_input(
        &mut self,
        name: &str,
        cx: &mut Context<Self>,
    ) {
        let group = self.settings_ui.config_panels.hl_group.clone();
        let trimmed = name.trim().to_string();
        if group.is_empty() || group == rabby_logging::DEFAULT_HIGHLIGHT_GROUP {
            if self.settings.highlight_default_name != trimmed {
                self.settings.highlight_default_name = trimmed;
                self.commit_highlights_debounced(cx);
            }
        } else if let Some(cfg) = self.settings.highlight_groups.get_mut(&group) {
            if cfg.name != trimmed {
                cfg.name = trimmed;
                self.commit_highlights_debounced(cx);
            }
        }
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
        let label = match bound.as_deref().and_then(|id| {
            self.settings.highlight_groups.get(id).map(|cfg| {
                if cfg.name.trim().is_empty() {
                    id.to_string()
                } else {
                    cfg.name.clone()
                }
            })
        }) {
            Some(name) => name,
            None => t_args(
                "settings.highlights.default_scheme_option",
                &[("name", self.highlight_default_group_name())],
            ),
        };
        let kind = PanelDropdown::HlSession(profile_id.to_string());
        let select = self.panel_select_state(
            p,
            format!("hl-bind-session-{profile_id}"),
            label,
            kind.clone(),
            open_kind.as_ref() == Some(&kind),
            !enabled,
            Some(p.metric(MetricsKey::ControlWidthNumeric)),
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
}

// ---------------------------------------------------------------------------
// Quick commands page
// ---------------------------------------------------------------------------

