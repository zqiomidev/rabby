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
                    row = row.child(row_icon_button(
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
                    ));
                    if !*is_default {
                        row = row.child(row_icon_button(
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
                            .child(row_icon_button(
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
                            .child(row_icon_button(
                                p,
                                SharedString::from(format!("cmd-del-{idx}")),
                                "trash",
                                t("common.delete"),
                                true,
                                cx,
                                move |this, _window, cx| {
                                    this.request_delete_quick_command(&sel_del, &cid_del, cx);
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
            .child(master_card)
            .child(div().mb(p.metric_rem(MetricsKey::SpaceMd)).child(tabs))
            .children(body)
            .render(p)
    }
}

// ---------------------------------------------------------------------------
// Highlight group / rule handlers
// ---------------------------------------------------------------------------

