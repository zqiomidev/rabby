//! Config panels — commands.

use super::*;
use super::super::icons::IconTier;
use rabby_profile::model::QuickCommandNewline;

/// Localized label for a quick-command newline mode (shared with the
/// newline dropdown so both use the same option keys).
pub(in crate::gpu_app) fn quick_newline_label(mode: QuickCommandNewline) -> String {
    match mode {
        QuickCommandNewline::Auto => t("settings.quick_commands.newline_option.auto"),
        QuickCommandNewline::Cr => t("settings.quick_commands.newline_option.cr"),
        QuickCommandNewline::Crlf => t("settings.quick_commands.newline_option.crlf"),
        QuickCommandNewline::Lf => t("settings.quick_commands.newline_option.lf"),
    }
}

impl GuiApp {
    pub(in crate::gpu_app) fn toggle_quick_commands_enabled(&mut self, cx: &mut Context<Self>) {
        let mut profile = self.quick_commands_store.profile();
        let next = !profile.enabled;
        profile.enabled = next;
        self.commit_quick_commands_profile(
            profile,
            QuickCommandsSaveAction::ToggleEnabled { enabled: next },
            cx,
        );
        cx.notify();
    }

    /// Match a session row against the binding-search query (profile name,
    /// id, connection type, badge or shell).
    fn quick_binding_session_matches(&self, id: &str, name: &str, filter: &str) -> bool {
        let needle = filter.trim().to_lowercase();
        if needle.is_empty() {
            return true;
        }
        if name.to_lowercase().contains(&needle) || id.to_lowercase().contains(&needle) {
            return true;
        }
        let Some(meta) = self.profile_meta.get(id) else {
            return false;
        };
        let mut haystack = String::new();
        if let Some(connection_type) = &meta.connection_type {
            haystack.push_str(connection_type);
            haystack.push(' ');
        }
        if let Some(badge) = meta.badge() {
            haystack.push_str(badge);
            haystack.push(' ');
        }
        if let Some(shell) = &meta.shell {
            haystack.push_str(shell);
            haystack.push(' ');
        }
        if let Some(program) = &meta.shell_program {
            haystack.push_str(program);
        }
        haystack.to_lowercase().contains(&needle)
    }

    pub(in crate::gpu_app) fn render_config_quick_commands(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Read-only Arc snapshot: no deep Profile clone per render (PERF-10).
        let file = self.quick_commands_store.profile_arc();
        let enabled = file.enabled;
        let master_card = feature_master_switch(
            p,
            "settings-quick-commands-enabled",
            t("settings.quick_commands.enabled"),
            t("settings.quick_commands.enabled_desc"),
            enabled,
            Vec::new(),
            cx,
            |this, cx| this.toggle_quick_commands_enabled(cx),
        );
        if !enabled {
            // Master switch off: the dock and status-bar entry are hidden and
            // command groups stay persisted without being shown here.
            return PageShell::new(t("settings.nav.quick_commands"))
                .child(master_card)
                .render(p);
        }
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
        let renaming_group = self.settings_ui.config_panels.cmd_rename_group.clone();

        // Newline setting card (auto detection / CR / CRLF / LF).
        let newline_kind = PanelDropdown::CmdNewline;
        let newline_select = self.panel_select(
            p,
            "settings-quick-commands-newline",
            quick_newline_label(file.newline),
            newline_kind.clone(),
            open_kind.as_ref() == Some(&newline_kind),
            cx,
        );
        let newline_card = section_card(
            p,
            None,
            vec![panel_line(
                p,
                t("settings.quick_commands.newline"),
                Some(t("settings.quick_commands.newline_desc")),
                newline_select,
            )],
        );

        // Precompute row counts and binding indexes once (O(G + Σ items))
        // instead of rescanning `file.groups` per row and per session.
        struct FileGroupRow {
            id: String,
            name: String,
            is_default: bool,
            total: usize,
            sleeping: usize,
        }
        let mut group_binding: HashMap<&str, &str> = HashMap::new();
        let mut session_binding: HashMap<&str, &str> = HashMap::new();
        let file_groups: Vec<FileGroupRow> = file
            .groups
            .iter()
            .map(|g| {
                for bound in &g.groups {
                    group_binding.entry(bound.as_str()).or_insert(g.name.as_str());
                }
                for bound in &g.sessions {
                    session_binding.entry(bound.as_str()).or_insert(g.name.as_str());
                }
                FileGroupRow {
                    id: g.id.clone(),
                    name: g.name.clone(),
                    is_default: g.id == file.default_group,
                    total: g.commands.len(),
                    sleeping: g.commands.iter().filter(|c| !c.enabled).count(),
                }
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
                body.push(section_header_row(
                    p,
                    t("settings.quick_commands.groups"),
                    Some(add_group),
                ));
                let mut group_card = list_card(p);
                for (idx, row) in file_groups.iter().enumerate() {
                    let (gid, gname, is_default) =
                        (row.id.clone(), row.name.clone(), row.is_default);
                    let selected_row = gid == selected;
                    let (total, sleeping) = (row.total, row.sleeping);
                    let counts = t_args(
                        "settings.quick_commands.commands_summary",
                        &[
                            ("total", total.to_string()),
                            ("sleeping", sleeping.to_string()),
                        ],
                    );
                    let description = if is_default {
                        format!("{} · {counts}", t("settings.quick_commands.default_badge"))
                    } else {
                        counts
                    };
                    let gid_click = gid.clone();
                    let gid_default = gid.clone();
                    let gid_rename = gid.clone();
                    let gid_copy = gid.clone();
                    let gid_delete = gid.clone();
                    let is_renaming = renaming_group.as_deref() == Some(gid.as_str());
                    let name_editor = if is_renaming {
                        let key = format!("cmd-g-name-{gid}");
                        Some(self.config_field_box(&key, &gname, false, p, window, cx))
                    } else {
                        None
                    };
                    let edit_label = if is_renaming {
                        t("settings.quick_commands.finish_rename")
                    } else {
                        t("settings.highlights.rename_group")
                    };
                    let rename = row_icon_button(
                        p,
                        SharedString::from(format!("cmd-group-rename-{idx}")),
                        if is_renaming { "check" } else { "edit" },
                        edit_label,
                        false,
                        cx,
                        move |this, window, cx| {
                            if this.settings_ui.config_panels.cmd_rename_group.as_deref()
                                == Some(gid_rename.as_str())
                            {
                                this.finish_command_group_inline_rename(cx);
                            } else {
                                this.start_command_group_inline_rename(&gid_rename, window, cx);
                            }
                        },
                    );
                    let copy = row_icon_button(
                        p,
                        SharedString::from(format!("cmd-group-copy-{idx}")),
                        "copy",
                        t("settings.quick_commands.copy_group"),
                        false,
                        cx,
                        move |this, _window, cx| {
                            this.copy_command_group(&gid_copy, cx);
                        },
                    );
                    let mut actions = vec![rename, copy];
                    if !is_default {
                        actions.push(row_icon_button(
                            p,
                            SharedString::from(format!("cmd-group-delete-{idx}")),
                            "trash",
                            t("settings.highlights.delete_group"),
                            true,
                            cx,
                            move |this, _window, cx| {
                                this.request_delete_command_group(&gid_delete, cx);
                            },
                        ));
                    }
                    let row = panel_group_row(
                        p,
                        PanelGroupRow {
                            row_id: format!("cmd-group-row-{gid}"),
                            aria_label: gname.clone(),
                            selected: selected_row,
                            dot: if selected_row {
                                p.accent
                            } else {
                                p.text_secondary
                            },
                            name: gname.clone(),
                            name_editor,
                            description,
                            first: idx == 0,
                            is_default,
                            star_id: format!("cmd-group-default-{idx}"),
                            default_label: t("settings.common.default_group"),
                            set_default_label: t("settings.common.set_default_group"),
                            active_color: p.warning,
                            on_select: Box::new(move |this, cx| {
                                this.settings_ui.config_panels.cmd_group = gid_click.clone();
                                cx.notify();
                            }),
                            on_set_default: Box::new(move |this, cx| {
                                this.set_default_command_group(&gid_default, cx);
                            }),
                            actions,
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
                body.push(section_header_row(
                    p,
                    format!("{} · {group_name}", t("settings.quick_commands.commands")),
                    Some(add_cmd),
                ));
                let mut cmd_card = list_card(p);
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
                        let sleeping = !cmd.enabled;
                        let preview = cmd.command.replace(['\r', '\n'], " ");
                        let description = match cmd
                            .description
                            .as_deref()
                            .map(str::trim)
                            .filter(|d| !d.is_empty())
                        {
                            Some(desc) => format!("{preview} · {desc}"),
                            None => preview,
                        };
                        let sel = group.id.clone();
                        let sel_del = group.id.clone();
                        let sel_toggle = group.id.clone();
                        let sel_up = group.id.clone();
                        let sel_down = group.id.clone();
                        let cid_edit = cid.clone();
                        let cid_del = cid.clone();
                        let cid_toggle = cid.clone();
                        let copy_template = template.clone();
                        let copy = row_icon_button(
                            p,
                            SharedString::from(format!("cmd-copy-{idx}")),
                            "copy",
                            t("settings.quick_commands.copy_command"),
                            false,
                            cx,
                            move |this, _window, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    copy_template.clone(),
                                ));
                                this.notice_success(
                                    t("settings.quick_commands.copy_command_done"),
                                    cx,
                                );
                            },
                        );
                        let up = icon_button(
                            p,
                            format!("cmd-move-up-{idx}"),
                            "chevron-up",
                            IconButtonOptions {
                                width: p.metric(MetricsKey::IconButtonSizeSmall),
                                height: p.metric(MetricsKey::IconButtonSizeSmall),
                                tooltip: Some(t("settings.quick_commands.move_up")),
                                aria_label: Some(t("settings.quick_commands.move_up")),
                                disabled: idx == 0,
                                ..Default::default()
                            }
                            .tier(IconTier::Inline),
                            cx,
                            move |this, _window, cx| {
                                this.move_quick_command(&sel_up, idx, -1, cx);
                            },
                        );
                        let down = icon_button(
                            p,
                            format!("cmd-move-down-{idx}"),
                            "chevron-down",
                            IconButtonOptions {
                                width: p.metric(MetricsKey::IconButtonSizeSmall),
                                height: p.metric(MetricsKey::IconButtonSizeSmall),
                                tooltip: Some(t("settings.quick_commands.move_down")),
                                aria_label: Some(t("settings.quick_commands.move_down")),
                                disabled: idx + 1 >= group.commands.len(),
                                ..Default::default()
                            }
                            .tier(IconTier::Inline),
                            cx,
                            move |this, _window, cx| {
                                this.move_quick_command(&sel_down, idx, 1, cx);
                            },
                        );
                        let edit = row_icon_button(
                            p,
                            SharedString::from(format!("cmd-edit-{idx}")),
                            "edit",
                            t("common.edit"),
                            false,
                            cx,
                            move |this, window, cx| {
                                this.open_command_dialog(&sel, Some(&cid_edit), window, cx);
                            },
                        );
                        let delete = row_icon_button(
                            p,
                            SharedString::from(format!("cmd-del-{idx}")),
                            "trash",
                            t("common.delete"),
                            true,
                            cx,
                            move |this, _window, cx| {
                                this.request_delete_quick_command(&sel_del, &cid_del, cx);
                            },
                        );
                        let row = panel_item_row(
                            p,
                            PanelItemRow {
                                row_id: format!("cmd-row-{}", cmd.id),
                                first: idx == 0,
                                leading: Vec::new(),
                                name,
                                name_muted: sleeping,
                                badge: sleeping.then(|| {
                                    badge(
                                        t("settings.quick_commands.sleeping"),
                                        p.bg_active,
                                        p.text_muted,
                                        p,
                                    )
                                }),
                                description,
                                description_mono: true,
                                toggle: Some(PanelItemToggle {
                                    id: SharedString::from(format!("cmd-toggle-{idx}")),
                                    checked: cmd.enabled,
                                    on_toggle: Box::new(move |this, cx| {
                                        this.toggle_quick_command_sleeping(
                                            &sel_toggle,
                                            &cid_toggle,
                                            cx,
                                        );
                                    }),
                                }),
                                actions: vec![up, down, copy, edit, delete],
                            },
                            cx,
                        );
                        cmd_card = cmd_card.child(row);
                    }
                }
                body.push(cmd_card.into_any_element());
            }
            CommandTab::Binding => {
                let search_entity = self.config_search_input(
                    "cmd-bind-filter",
                    &t("settings.quick_commands.search_placeholder"),
                    window,
                    cx,
                );
                body.push(
                    div()
                        .mb(p.metric_rem(MetricsKey::SpaceSm))
                        .w_full()
                        .child(input_box_styled(
                            p,
                            Some(search_entity),
                            InputBoxStyle {
                                id: Some("cmd-bind-search".into()),
                                ..Default::default()
                            },
                        ))
                        .into_any_element(),
                );
                let filter = self
                    .settings_ui
                    .config_panels
                    .values
                    .get("cmd-bind-filter")
                    .cloned()
                    .unwrap_or_default();
                let filter_active = !filter.trim().is_empty();
                let groups = self.panel_profile_groups();
                let mut group_rows: Vec<(PanelGroup, Vec<(String, String)>)> = groups
                    .into_iter()
                    .map(|group| {
                        let sessions = self
                            .panel_group_sessions(Some(&group.id))
                            .into_iter()
                            .filter(|(id, name)| {
                                self.quick_binding_session_matches(id, name, &filter)
                            })
                            .collect();
                        (group, sessions)
                    })
                    .collect();
                if filter_active {
                    group_rows.retain(|(_, sessions)| !sessions.is_empty());
                }
                let ungrouped: Vec<(String, String)> = self
                    .panel_group_sessions(None)
                    .into_iter()
                    .filter(|(id, name)| self.quick_binding_session_matches(id, name, &filter))
                    .collect();
                let mut binding_groups: Vec<PanelBindingGroup> = Vec::new();
                for (group, sessions) in group_rows {
                    let label = group_binding
                        .get(group.id.as_str())
                        .map(|name| (*name).to_string())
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
                        let label = session_binding
                            .get(id.as_str())
                            .map(|name| (*name).to_string())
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
                    let label = session_binding
                        .get(id.as_str())
                        .map(|name| (*name).to_string())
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
                if binding_groups.is_empty() {
                    body.push(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w_full()
                            .min_h(p.metric_rem(MetricsKey::RowMinHeight))
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .text_color(p.text_muted)
                            .child(SharedString::from(t("settings.quick_commands.no_binding_matches")))
                            .into_any_element(),
                    );
                } else {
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
        }

        PageShell::new(t("settings.nav.quick_commands"))
            .child(master_card)
            .child(
                div()
                    .mb(p.metric_rem(MetricsKey::SpaceMd))
                    .child(newline_card),
            )
            .child(div().mb(p.metric_rem(MetricsKey::SpaceMd)).child(tabs))
            .children(body)
            .render(p)
    }
}
