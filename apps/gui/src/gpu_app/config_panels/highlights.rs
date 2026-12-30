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
        _window: &mut Window,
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
                body.push(section_header_row(
                    p,
                    t("settings.highlights.groups"),
                    Some(add_group),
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
                        actions: vec![default_edit],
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
                    let row = panel_group_row(
                        p,
                        PanelGroupRow {
                            row_id: format!("hl-group-{gid}"),
                            aria_label: name.clone(),
                            selected,
                            dot: if selected { p.accent } else { p.text_secondary },
                            name: name.clone(),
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
                            actions: vec![edit, delete],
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
                let rules = self.current_highlight_rules();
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
                        let name = rule.name.clone().unwrap_or_else(|| rule.id.clone());
                        let fg = rule
                            .style
                            .fg
                            .as_ref()
                            .map(|c| c.as_raw().to_string())
                            .unwrap_or_default();
                        let pattern_preview = rule.pattern.replace(['\r', '\n'], " ");
                        let mode_label = match rule.match_mode {
                            HighlightMatchMode::Regex => t("settings.highlights.match_regex"),
                            HighlightMatchMode::Literal => t("settings.highlights.match_literal"),
                        };
                        let scope_label = match rule.scope.as_str() {
                            "terminal_output" => t("settings.highlights.scope.terminal_output"),
                            "app_log" => t("settings.highlights.scope.app_log"),
                            "both" => t("settings.highlights.scope.both"),
                            other => other.to_string(),
                        };
                        let description = format!(
                            "{pattern_preview} · {mode_label} · {scope_label}"
                        );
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
                        let row = panel_item_row(
                            p,
                            PanelItemRow {
                                row_id: format!("hl-rule-row-{idx}"),
                                first: idx == 0,
                                leading: vec![swatch_box(p, &fg)],
                                name,
                                name_muted: !rule_enabled,
                                badge: None,
                                description,
                                description_mono: false,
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
                                actions: vec![edit, delete],
                            },
                            cx,
                        );
                        rule_card = rule_card.child(row);
                    }
                }
                body.push(rule_card.into_any_element());
            }
            HighlightTab::Binding => {
                let default_name = self.highlight_default_group_name();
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
                        default_name.clone()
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
                        default_name.clone()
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

        PageShell::new(t("settings.nav.highlights"))
            .child(master_card)
            .child(div().mb(p.metric_rem(MetricsKey::SpaceMd)).child(tabs))
            .children(body)
            .render(p)
    }
}

// ---------------------------------------------------------------------------
// Quick commands page
// ---------------------------------------------------------------------------

