//! Bottom command bar: a flat, edge-to-edge panel with a fixed button row on
//! top (group switcher, quick-command buttons, add/manage/send actions) and an
//! optional resizable one-shot command input below. The expanded state and the
//! input height are remembered per terminal Profile in the quick-commands
//! Profile (`ui.expanded_profiles` / `ui.send_input_expanded_profiles` /
//! `ui.input_heights`). Quick commands send through the shared parsed send
//! path; there is no persistent key-hint strip. The quiet notice toast lives
//! here too.

use gpui::{
    anchored, deferred, div, point, px, Anchor, AnyElement, AppContext as _, ClickEvent, Context,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use rabby_theme::MetricsKey;
use rabby_ui_kit::layout;

use super::icons::ui_icon_inline;
use super::widgets::*;
use super::util::{mono_font, rp, status_dot, tip, DragGhost};
use super::{DragKind, GuiApp, NoticeKind, QuickCommandsSaveAction};
use crate::i18n::{t, t_args};
use crate::quickbar_logic::{draft_args_hint, DockAnchor, DockDropdown};

impl GuiApp {
    pub(super) fn toggle_bottom_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.quick_commands_enabled() {
            // Feature master switch off: keep per-profile state untouched and
            // never reveal a hidden dock.
            return;
        }
        let Some(active_id) = self.active_session_id() else {
            return;
        };
        let visible = !self.bottom_bar_visible();
        self.set_session_bottom_bar_visible(&active_id, visible, cx);
        self.bottom_menu_open = false;
        self.dock_dropdown = None;
        self.sync_command_rows(cx);
        if visible && self.bottom_input_expanded() {
            self.focus_command_input(window, cx);
        } else {
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }

    /// Expand/collapse the one-shot "send command" input area for the active
    /// Profile (persisted per profile). Expanding focuses the input; collapsing
    /// returns focus to the terminal.
    pub(super) fn toggle_send_input_area(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.quick_commands_enabled() {
            return;
        }
        let profile_id = self.quick_profile_id().unwrap_or_default();
        let next = !self.quick_commands_store.send_input_visible_for(&profile_id);
        self.quick_commands_store
            .set_send_input_visible(&profile_id, next);
        self.dock_dropdown = None;
        self.persist_quick_commands_ui_change(cx);
        self.sync_command_rows(cx);
        if next {
            self.focus_command_input(window, cx);
        } else {
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }

    /// Bind the active Profile to a command group selected from the command
    /// bar's group switcher (persisted in `groups[].sessions`).
    fn select_dock_group_by_index(&mut self, idx: usize, cx: &mut Context<Self>) {
        let profile_id = self.quick_profile_id().unwrap_or_default();
        let mut file = self.quick_commands_store.profile();
        self.dock_dropdown = None;
        let Some(group_id) = file.groups.get(idx).map(|group| group.id.clone()) else {
            cx.notify();
            return;
        };
        if profile_id.is_empty() {
            cx.notify();
            return;
        }
        for group in &mut file.groups {
            group.sessions.retain(|id| id != &profile_id);
        }
        if let Some(group) = file.groups.iter_mut().find(|group| group.id == group_id) {
            group.sessions.push(profile_id);
        }
        self.commit_quick_commands_profile(file, QuickCommandsSaveAction::UiState, cx);
    }

    pub(super) fn render_bottom_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette();
        let profile_id = self.quick_profile_id().unwrap_or_default();
        let input_expanded = self.bottom_input_expanded();
        let input_height = self.bottom_input_height();
        let total_height = layout::QUICK_COMMANDS_ROW_HEIGHT as f32
            + if input_expanded {
                layout::BOTTOM_BAR_RESIZER_HEIGHT as f32 + input_height as f32
            } else {
                0.0
            };
        let draft = self
            .command_input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_else(|| self.quick_bar.draft.clone());

        // Resolve the active command group once from the immutable Profile
        // snapshot and derive chips directly (no group + command double clone
        // per frame).
        let file = self.quick_commands_store.profile_arc();
        let active_group = if self.profile_is_bindable_session(&profile_id) {
            let profile_group = self.profile_binding_group(&profile_id);
            file.resolve_group_for(&profile_id, profile_group.as_deref())
        } else {
            file.groups
                .iter()
                .find(|group| group.id == file.default_group)
                .or_else(|| file.groups.first())
        };
        let group_id = active_group
            .map(|group| group.id.clone())
            .unwrap_or_default();
        let group_label = active_group
            .map(|group| {
                if group.name.trim().is_empty() {
                    group.id.clone()
                } else {
                    group.name.clone()
                }
            })
            .unwrap_or_else(|| t("settings.quick_commands.groups"));

        // Command group switcher (shared anchored select; opens above the dock).
        let group_open = self.dock_dropdown == Some(DockDropdown::Group);
        let group_anchors = self.dock_anchors.clone();
        let group_select = anchored_select(
            &p,
            "dock-group-select",
            group_label,
            Some(p.metric(MetricsKey::ControlWidthNumeric)),
            group_open,
            false,
            false,
            DockAnchor::Group,
            group_anchors,
            cx,
            |this, cx| {
                this.dock_dropdown = if this.dock_dropdown == Some(DockDropdown::Group) {
                    None
                } else {
                    Some(DockDropdown::Group)
                };
                cx.notify();
            },
        );

        let chips: Vec<rabby_ui_kit::QuickChip> = active_group
            .map(|group| {
                group
                    .commands
                    .iter()
                    .filter(|item| item.enabled)
                    .map(|item| rabby_ui_kit::QuickChip {
                        id: item.id.clone(),
                        label: item.name.clone().unwrap_or_else(|| item.id.clone()),
                        template: item.command.clone(),
                        needs_args: item.command.contains("${"),
                        confirm: item
                            .extra
                            .get("confirm")
                            .and_then(serde_yaml::Value::as_bool)
                            .unwrap_or(false),
                        target: None,
                        auto_newline: item.auto_newline,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut chip_elements: Vec<AnyElement> = Vec::new();
        if self.quick_manage_mode {
            for (idx, chip) in chips.iter().enumerate() {
                let safe_id = chip.id.replace(':', "-");
                let label = chip.label.clone();
                let edit_id = chip.id.clone();
                let delete_id = chip.id.clone();
                let delete_group = group_id.clone();
                let edit = row_icon_button(
                    &p,
                    format!("dock-manage-edit-{safe_id}-{idx}"),
                    "edit",
                    t("common.edit"),
                    false,
                    cx,
                    move |this, window, cx| {
                        this.open_quick_edit_dialog(&edit_id, window, cx);
                    },
                );
                let delete = row_icon_button(
                    &p,
                    format!("dock-manage-delete-{safe_id}-{idx}"),
                    "trash",
                    t("common.delete"),
                    true,
                    cx,
                    move |this, _window, cx| {
                        this.request_delete_quick_command(&delete_group, &delete_id, cx);
                    },
                );
                chip_elements.push(
                    div()
                        .id(SharedString::from(format!("dock-manage-item-{safe_id}")))
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceXxs))
                        .h(p.metric_rem(MetricsKey::IconButtonSizeSmall))
                        .px(p.metric_rem(MetricsKey::SpaceSm))
                        .flex_shrink_0()
                        .rounded(p.metric_rem(MetricsKey::RadiusMd))
                        .border(p.metric_rem(MetricsKey::BorderWidth))
                        .border_color(p.border_default)
                        .bg(p.bg_elevated)
                        .child(
                            div()
                                .max_w(p.metric_rem(MetricsKey::ControlWidthNumeric))
                                .truncate()
                                .font_family(mono_font())
                                .text_size(p.text_metric(MetricsKey::ChipFontSize))
                                .text_color(p.text_primary)
                                .child(SharedString::from(label)),
                        )
                        .child(edit)
                        .child(delete)
                        .into_any_element(),
                );
            }
            if chips.is_empty() {
                chip_elements.push(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .text_color(p.text_muted)
                        .child(SharedString::from(t("bottom.empty")))
                        .into_any_element(),
                );
            }
        } else if chips.is_empty() {
            chip_elements.push(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("bottom.empty")))
                    .into_any_element(),
            );
        } else {
            for (chip_id, label, needs_args, confirm, template) in chips
                .into_iter()
                .map(|chip| (chip.id, chip.label, chip.needs_args, chip.confirm, chip.template))
            {
                let click_id = chip_id.clone();
                let edit_id = chip_id.clone();
                let applied = self.applied_chip.as_deref() == Some(chip_id.as_str());
                let direct = !needs_args && !confirm && !template.contains("${");
                let action_hint = if direct {
                    t_args("bottom.click_send", &[("cmd", template.clone())])
                } else {
                    t_args("bottom.click_fill", &[("cmd", template.clone())])
                };
                let mut tooltip = template.clone();
                tooltip.push('\n');
                tooltip.push_str(&action_hint);
                if needs_args || template.contains("${") {
                    tooltip.push_str(&t("bottom.needs_args"));
                }
                if confirm {
                    tooltip.push_str(&t("bottom.needs_confirm"));
                }
                tooltip.push_str(&t("bottom.right_click_edit"));
                let safe_id = chip_id.replace(':', "-");
                chip_elements.push(chip(
                    &p,
                    format!("chip-{safe_id}"),
                    label,
                    applied,
                    Some(tooltip),
                    cx,
                    move |this, window, cx| {
                        this.on_chip_click(click_id.clone(), window, cx);
                    },
                    Some(Box::new(move |this, window, cx| {
                        this.open_quick_edit_dialog(&edit_id, window, cx);
                    })),
                ));
            }
        }

        // Parameter hints for `${arg}` placeholders (only while relevant).
        let params: Vec<String> = self
            .active_profile_id()
            .and_then(|id| self.profile_meta.get(&id))
            .map(|meta| {
                let mut all: Vec<String> = Vec::new();
                for chip in &meta.quick_commands {
                    for name in meta.params_for(&chip.id) {
                        if !all.contains(name) {
                            all.push(name.clone());
                        }
                    }
                }
                all
            })
            .unwrap_or_default();
        let args_hint = draft_args_hint(&draft, &params);

        let add_button = compact_button(
            &p,
            "quick-add",
            t("bottom.add_command"),
            Some("plus"),
            false,
            true,
            Some(t("bottom.add_command_tip")),
            cx,
            |this, window, cx| {
                if this.quick_dialog.is_some() {
                    this.close_quick_dialog(window, cx);
                } else {
                    this.open_quick_add_command_dialog(window, cx);
                }
            },
        );
        let manage_label = if self.quick_manage_mode {
            t("bottom.manage_done")
        } else {
            t("bottom.manage")
        };
        let manage_button = compact_button(
            &p,
            "quick-manage",
            manage_label,
            Some("gear"),
            self.quick_manage_mode,
            true,
            Some(t("bottom.manage_tip")),
            cx,
            |this, _window, cx| {
                this.quick_manage_mode = !this.quick_manage_mode;
                cx.notify();
            },
        );
        let send_button = compact_button(
            &p,
            "quick-send-toggle",
            t("bottom.send_command"),
            Some("send"),
            input_expanded,
            true,
            Some(t("bottom.send_command_tip")),
            cx,
            |this, window, cx| this.toggle_send_input_area(window, cx),
        );

        let quick_row = div()
            .h(rp(layout::QUICK_COMMANDS_ROW_HEIGHT as f32))
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .px(p.metric_rem(MetricsKey::ListRowPaddingX))
            .flex_shrink_0()
            .border_b(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_subtle)
            .child(group_select)
            .child(
                div()
                    .id("dock-chips")
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .flex_1()
                    .min_w(rp(0.0))
                    .overflow_x_scroll()
                    .children(chip_elements),
            )
            .children(args_hint.map(|hint| {
                div()
                    .flex_shrink_0()
                    .px(p.metric_rem(MetricsKey::BadgePaddingX))
                    .py(p.metric_rem(MetricsKey::SpaceXxs))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .font_family(mono_font())
                    .text_color(p.warning)
                    .child(SharedString::from(hint))
            }))
            .child(add_button)
            .child(manage_button)
            .child(send_button);

        let resizer = input_expanded.then(|| {
            let profile_reset = profile_id.clone();
            div()
                .id("bottom-resizer")
                .key_context("CommandBar")
                .flex()
                .items_center()
                .justify_center()
                .h(rp(layout::BOTTOM_BAR_RESIZER_HEIGHT as f32))
                .w_full()
                .flex_shrink_0()
                .cursor_row_resize()
                .hover(|s| s.bg(p.accent))
                .on_drag(DragKind::BottomBarResize, move |_drag, _offset, _window, cx| {
                    cx.new(|_| DragGhost::resize(&p))
                })
                .on_click(cx.listener(move |this, ev: &ClickEvent, _window, cx| {
                    if ev.click_count() >= 2 {
                        this.quick_commands_store.set_input_height(
                            &profile_reset,
                            crate::quick_commands::DEFAULT_INPUT_HEIGHT,
                        );
                        this.persist_quick_commands_ui_change(cx);
                        this.sync_command_rows(cx);
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .w(p.metric_rem(MetricsKey::IconButtonSize))
                        .h(p.metric_rem(MetricsKey::SpaceXxs))
                        .rounded_full()
                        .bg(p.border_subtle),
                )
        });

        let command_input = self.command_input.clone();
        let input_row = div()
            .flex()
            .flex_1()
            .min_h(rp(0.0))
            .items_start()
            .px(p.metric_rem(MetricsKey::InputPaddingX))
            .py(p.metric_rem(MetricsKey::InputPaddingY))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.bottom_menu_open = true;
                    this.term_menu = None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(rp(0.0))
                    .h_full()
                    .overflow_hidden()
                    .text_size(p.text_metric(MetricsKey::TextBody))
                    .text_color(p.text_primary)
                    .children(command_input.map(|input| super::util::textarea_widget(&input))),
            );

        // Flat dock flush to the main column/status bar (tmux-style); the
        // segmented status bar below owns identity, traffic and session actions.
        div()
            .id("bottom-shell")
            .w_full()
            .flex_shrink_0()
            .child(
                div()
                    .id("bottom-bar")
                    .key_context("CommandBar")
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .h(rp(total_height))
                    .bg(p.bg_surface)
                    .border_t(p.metric_rem(MetricsKey::BorderWidth))
                    .border_color(p.border_subtle)
                    .overflow_hidden()
                    .children(resizer)
                    .child(quick_row)
                    .children(input_expanded.then_some(input_row)),
            )
            .into_any_element()
    }

    /// Group switcher dropdown rendered at the root (opens above the dock).
    pub(super) fn render_bottom_group_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.dock_dropdown != Some(DockDropdown::Group)
            || self.settings_ui.is_open()
            || !self.bottom_bar_visible()
        {
            return None;
        }
        let p = self.palette();
        let (vw, vh) = self.viewport;
        let file = self.quick_commands_store.profile_arc();
        let active_group_id = self.active_command_group().map(|group| group.id).unwrap_or_default();
        let options: Vec<DropdownItem> = file
            .groups
            .iter()
            .map(|group| DropdownItem {
                label: group.name.clone(),
                description: (group.id == file.default_group)
                    .then(|| t("settings.quick_commands.default_badge")),
                selected: group.id == active_group_id,
                header: false,
            })
            .collect();
        let anchor = self.dock_anchors.borrow().get(&DockAnchor::Group).copied();
        let width = anchor
            .map(|bounds| f32::from(bounds.size.width))
            .unwrap_or(p.metric(MetricsKey::ControlWidthNumeric));
        let panel = dropdown_panel(
            &p,
            "dock-group-dropdown",
            "dock-group-dropdown-row",
            width,
            p.metric(MetricsKey::DropdownMaxHeight),
            options,
            None,
            cx,
            move |this, idx, _label, _window, cx| {
                this.select_dock_group_by_index(idx, cx);
            },
        );
        let snap_margin = p.metric(MetricsKey::SpaceSm);
        let offset = p.metric(MetricsKey::DropdownOffsetY);
        let menu = match anchor {
            Some(target) => deferred(
                anchored()
                    .attach(target, Anchor::TopLeft)
                    .anchor(Anchor::BottomLeft)
                    .offset(point(px(0.), px(-offset)))
                    .snap_to_window_with_margin(px(snap_margin))
                    .child(panel),
            )
            .with_priority(10)
            .into_any_element(),
            None => deferred(
                anchored()
                    .position(point(
                        px(p.metric(MetricsKey::SpaceMd)),
                        px((vh - p.metric(MetricsKey::SpaceXl)).max(0.0)),
                    ))
                    .snap_to_window_with_margin(px(snap_margin))
                    .child(panel),
            )
            .with_priority(10)
            .into_any_element(),
        };
        let close_left = |this: &mut GuiApp,
                          _event: &gpui::MouseDownEvent,
                          _window: &mut Window,
                          cx: &mut Context<GuiApp>| {
            this.dock_dropdown = None;
            cx.notify();
        };
        let close_right = |this: &mut GuiApp,
                           _event: &gpui::MouseDownEvent,
                           _window: &mut Window,
                           cx: &mut Context<GuiApp>| {
            this.dock_dropdown = None;
            cx.notify();
        };
        Some(
            div()
                .id("bottom-group-dropdown-backdrop")
                .absolute()
                .left(rp(0.0))
                .top(rp(0.0))
                .w(px(vw))
                .h(px(vh))
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(close_left))
                .on_mouse_down(MouseButton::Right, cx.listener(close_right))
                .child(menu)
                .into_any_element(),
        )
    }

    pub(super) fn render_quick_dialog_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.quick_dialog.clone()?;
        let p = self.palette();
        let (vw, vh) = self.viewport;
        let title = if dialog.edit_id.is_some() {
            t("bottom.dialog_edit_title")
        } else {
            t("bottom.dialog_add_title")
        };
        let can_save = !dialog.busy
            && !dialog.name.trim().is_empty()
            && !dialog.command.trim().is_empty();
        let error = dialog.error.clone();
        let name_input = self.quick_name_input.clone();
        let command_input = self.quick_command_input.clone();
        let auto_newline = dialog.auto_newline;

        let mut body = div()
            .flex()
            .flex_col()
            .w_full()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(p.metric_rem(MetricsKey::SpaceXs))
                    .child(field_label(t("settings.quick_commands.field.name"), &p))
                    .child(input_box_styled(
                        &p,
                        name_input,
                        InputBoxStyle {
                            id: Some("quick-dialog-name".into()),
                            ..Default::default()
                        },
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(p.metric_rem(MetricsKey::SpaceXs))
                    .child(field_label(t("settings.quick_commands.field.command"), &p))
                    .child(textarea_box(
                        &p,
                        command_input,
                        InputBoxStyle {
                            id: Some("quick-dialog-command".into()),
                            ..Default::default()
                        },
                    ))
                    .child(
                        div()
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                            .text_color(p.text_muted)
                            .child(SharedString::from(t("settings.quick_commands.escape_hint"))),
                    ),
            )
            .child(checkbox(
                &p,
                "quick-dialog-auto-newline",
                t("settings.quick_commands.field.auto_newline"),
                auto_newline,
                cx,
                |this, _window, cx| {
                    if let Some(d) = this.quick_dialog.as_mut() {
                        d.auto_newline = !d.auto_newline;
                    }
                    cx.notify();
                },
            ));
        if let Some(message) = error {
            body = body.child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.danger)
                    .child(SharedString::from(message)),
            );
        }
        Some(
            Dialog::new("quick-dialog")
                .title(title)
                .width(DialogWidth::Medium)
                .body(body)
                .footer_items([
                    secondary_button(
                        &p,
                        "quick-dialog-cancel",
                        t("bottom.cancel"),
                        None,
                        cx,
                        |this, window, cx| this.close_quick_dialog(window, cx),
                    ),
                    primary_button(
                        &p,
                        "quick-dialog-save",
                        t("bottom.save"),
                        None,
                        can_save,
                        cx,
                        |this, window, cx| this.submit_quick_dialog(window, cx),
                    ),
                ])
                .on_close(|this, window, cx| this.close_quick_dialog(window, cx))
                .render(&p, vw, vh, cx),
        )
    }

    pub(super) fn render_bottom_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.bottom_menu_open {
            return None;
        }
        let p = self.palette();
        let (vw, vh) = self.viewport;
        let bottom_h = self.bottom_chrome_height();
        let menu_w = p.metric(MetricsKey::MenuWidth);
        let menu_h = p.metric(MetricsKey::MenuRowHeight)
            + p.metric(MetricsKey::MenuPadding) * 2.0;
        let margin = p.metric(MetricsKey::SpaceSm);
        let left = (vw - menu_w - margin).max(margin);
        let top = (vh - bottom_h - menu_h - margin).max(margin);
        let draft_empty = self
            .command_input
            .as_ref()
            .map(|input| input.read(cx).value().trim().is_empty())
            .unwrap_or_else(|| self.quick_bar.draft.trim().is_empty());
        Some(
            div()
                .id("bottom-menu-backdrop")
                .absolute()
                .left(rp(0.0))
                .top(rp(0.0))
                .w(px(vw))
                .h(px(vh))
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                        this.bottom_menu_open = false;
                        this.term_menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                        this.bottom_menu_open = false;
                        this.term_menu = None;
                        cx.notify();
                    }),
                )
                .child(
                    menu_panel(&p, "bottom-menu")
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(menu_w))
                        .child(menu_row(
                            &p,
                            MenuRow::new(
                                "bottom-menu-save-quick",
                                t("bottom.save_as_quick"),
                            )
                            .muted(draft_empty)
                            .on_click(|this, window, cx| {
                                this.bottom_menu_open = false;
                                this.open_quick_add_dialog(window, cx);
                            }),
                            cx,
                        )),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_notice_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let notice = self.notice.as_ref()?;
        let p = self.palette();
        let (color, icon_name) = match notice.kind {
            NoticeKind::Info => (p.info, None),
            NoticeKind::Success => (p.success, Some("check")),
            NoticeKind::Warning => (p.warning, Some("alert")),
            NoticeKind::Error => (p.danger, Some("alert")),
        };
        let text = notice.text.clone();
        // Sits just above the tmux-style status bar in the bottom-right corner.
        let bottom_offset = self.bottom_chrome_height() + p.metric(MetricsKey::SpaceSm);
        let lead = match icon_name {
            Some(name) => ui_icon_inline(name, &p, color).into_any_element(),
            None => status_dot(color, p.metric(MetricsKey::TabDot)).into_any_element(),
        };
        let close_hit = p.metric(MetricsKey::IconButtonSizeSmall);
        let toast = toast_surface(&p, "notice-toast")
            .absolute()
            .right(p.metric_rem(MetricsKey::ListRowPaddingX))
            .bottom(px(bottom_offset))
            .child(lead)
            .child(
                div()
                    .flex_1()
                    .min_w(rp(0.0))
                    .truncate()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .text_color(p.text_primary)
                    .child(SharedString::from(text.clone())),
            )
            .child(icon_button(
                &p,
                "notice-close",
                "close",
                IconButtonOptions {
                    width: close_hit,
                    height: close_hit,
                    ..Default::default()
                },
                cx,
                |this, _window, cx| this.clear_notice(cx),
            ));
        Some(tip(toast, text, &p).into_any_element())
    }
}
