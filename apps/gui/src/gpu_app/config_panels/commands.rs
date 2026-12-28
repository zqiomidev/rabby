//! Config panels — commands.

use super::*;

impl GuiApp {
    pub(in crate::gpu_app) fn toggle_quick_commands_enabled(&mut self, cx: &mut Context<Self>) {
        let next = !self.quick_commands_store.feature_enabled();
        match self.quick_commands_store.set_feature_enabled(next) {
            Ok(()) => {
                if !next {
                    self.bottom_menu_open = false;
                    self.quick_dialog = None;
                }
                self.notice_success(t("settings.quick_commands.saved"), cx);
            }
            Err(message) => {
                self.notice_error(
                    t_args("settings.quick_commands.save_failed", &[("message", message)]),
                    cx,
                );
            }
        }
        cx.notify();
    }

    pub(in crate::gpu_app) fn render_config_quick_commands(
        &mut self,
        p: &Palette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let file = self.quick_commands_store.quick_commands_file();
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
                body.push(section_header_row(
                    p,
                    t("settings.quick_commands.groups"),
                    Some(add_group),
                ));
                let mut group_card = list_card(p);
                for (idx, (gid, gname, is_default, _, _)) in file_groups.iter().enumerate() {
                    let selected_row = *gid == selected;
                    let (total, sleeping) = file
                        .groups
                        .iter()
                        .find(|g| g.id == *gid)
                        .map(|g| {
                            (
                                g.commands.len(),
                                g.commands.iter().filter(|c| !c.enabled).count(),
                            )
                        })
                        .unwrap_or_default();
                    let counts = t_args(
                        "settings.quick_commands.commands_summary",
                        &[
                            ("total", total.to_string()),
                            ("sleeping", sleeping.to_string()),
                        ],
                    );
                    let description = if *is_default {
                        format!("{} · {counts}", t("settings.quick_commands.default_badge"))
                    } else {
                        counts
                    };
                    let gid_click = gid.clone();
                    let gid_default = gid.clone();
                    let gid_rename = gid.clone();
                    let gid_delete = gid.clone();
                    let rename = row_icon_button(
                        p,
                        SharedString::from(format!("cmd-group-rename-{idx}")),
                        "edit",
                        t("settings.highlights.rename_group"),
                        false,
                        cx,
                        move |this, _window, cx| {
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
                    );
                    let mut actions = vec![rename];
                    if !*is_default {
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
                            description,
                            first: idx == 0,
                            is_default: *is_default,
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
                                actions: vec![copy, edit, delete],
                            },
                            cx,
                        );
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
            .child(master_card)
            .child(div().mb(p.metric_rem(MetricsKey::SpaceMd)).child(tabs))
            .children(body)
            .render(p)
    }
}

// ---------------------------------------------------------------------------
// Highlight group / rule handlers
// ---------------------------------------------------------------------------

