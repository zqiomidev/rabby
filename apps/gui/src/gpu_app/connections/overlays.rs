//! Overlay layers (modals/picker/menus/dropdowns) and connection-UI keyboard handling.


use dotterm_theme::{Color, MetricsKey};
use gpui::{
    anchored, deferred, div, point, px, Anchor, AnyElement, Context, IntoElement, MouseButton,
    ParentElement, Rgba, SharedString,
    Styled as _, Window,
};

use super::super::widgets::*;
use super::super::util::{to_gpui, Palette};
use super::super::GuiApp;
use crate::config_file_edit::FieldPatch;
use crate::i18n::{t, t_args};

use gpui::InteractiveElement as _;
use super::*;

impl GuiApp {
    pub(in crate::gpu_app) fn ui_close_modal(&mut self, cx: &mut Context<Self>) {
        self.connections_ui.modal = None;
        self.connections_ui.dropdown = None;
        // Drop the password input entity so an unsubmitted secret is not
        // retained in memory or restored when another modal opens.
        self.connections_ui.inputs.remove("modal.password");
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    pub(in crate::gpu_app) fn ui_close_picker(&mut self, cx: &mut Context<Self>) {
        self.connections_ui.picker_open = false;
        self.connections_ui.picker_selected = 0;
        self.connections_ui.picker_query.clear();
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    pub(in crate::gpu_app) fn ui_dropdown_select(
        &mut self,
        kind: DropdownKind,
        idx: usize,
        label: &str,
        cx: &mut Context<Self>,
    ) {
        match kind {
            DropdownKind::ConnectionMode => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.connection_mode = match idx {
                        0 => UiConnMode::Direct,
                        1 => UiConnMode::ProxyCommand,
                        2 => UiConnMode::JumpHost,
                        3 => UiConnMode::Socks,
                        _ => UiConnMode::Http,
                    };
                }
            }
            DropdownKind::InputMode => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.input_mode = match idx {
                        0 => UiInputMode::Normal,
                        1 => UiInputMode::LocalEcho,
                        2 => UiInputMode::Readline,
                        _ => UiInputMode::Hex,
                    };
                }
            }
            DropdownKind::OutputMode => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.output_mode = match idx {
                        0 => UiOutputMode::Normal,
                        _ => UiOutputMode::Hex,
                    };
                }
            }
            DropdownKind::InputNewlines => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.input_newlines = newline_by_index(idx);
                }
            }
            DropdownKind::OutputNewlines => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.output_newlines = newline_by_index(idx);
                }
            }
            DropdownKind::Backspace => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.backspace = match idx {
                        0 => UiBackspace::PassThrough,
                        1 => UiBackspace::CtrlH,
                        2 => UiBackspace::CtrlQ,
                        _ => UiBackspace::Delete,
                    };
                }
            }
            DropdownKind::Theme => {
                let id = if idx == 0 {
                    String::new()
                } else {
                    let mut themes = self.theme_list();
                    themes.sort_by(|a, b| a.1.to_ascii_lowercase().cmp(&b.1.to_ascii_lowercase()));
                    themes
                        .into_iter()
                        .nth(idx - 1)
                        .map(|(id, _, _)| id)
                        .unwrap_or_default()
                };
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.theme = id;
                }
            }
            DropdownKind::ScriptMenu(idx_script) => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    if let Some(script) = modal.scripts.get_mut(idx_script) {
                        match idx {
                            0 => script.is_regex = false,
                            1 => script.is_regex = true,
                            _ => script.optional = !script.optional,
                        }
                    }
                }
            }
            DropdownKind::SessionEnd => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    let connectable = modal.connectable;
                    modal.session_end = match (idx, connectable) {
                        (0, _) => UiSessionEnd::Auto,
                        (1, _) => UiSessionEnd::Keep,
                        (2, true) => UiSessionEnd::Reconnect,
                        _ => UiSessionEnd::Close,
                    };
                }
            }
            DropdownKind::Parity => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.parity = parity_values()
                        .get(idx)
                        .copied()
                        .unwrap_or(UiParity::None);
                }
            }
            DropdownKind::ProfileGroup => {
                let _ = label;
                let group_id = self
                    .ui_groups_map()
                    .values()
                    .nth(idx.saturating_sub(1))
                    .filter(|_| idx > 0)
                    .map(|g| g.id.clone())
                    .unwrap_or_default();
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.group = group_id;
                }
            }
            DropdownKind::ParentGroup => {
                let _ = label;
                let groups = self.ui_groups_map();
                let editing = self
                    .connections_ui
                    .group_modal
                    .as_ref()
                    .and_then(|g| g.editing_id.clone())
                    .unwrap_or_default();
                let group_id = if idx == 0 {
                    String::new()
                } else {
                    let visible: Vec<&UiGroupDef> = groups
                        .values()
                        .filter(|g| !self.ui_group_has_cycle(&groups, &editing, &g.id))
                        .collect();
                    visible
                        .get(idx - 1)
                        .map(|g| g.id.clone())
                        .unwrap_or_default()
                };
                if let Some(group) = self.connections_ui.group_modal.as_mut() {
                    group.parent = group_id;
                }
            }
            DropdownKind::JumpHost => {
                let _ = label;
                let own_id = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.profile_id.clone())
                    .unwrap_or_default();
                let jump_id = if idx == 0 {
                    String::new()
                } else {
                    self.profile_summaries
                        .iter()
                        .filter(|s| s.id != own_id)
                        .filter(|s| {
                            self.profile_meta
                                .get(&s.id)
                                .and_then(|m| m.connection_type.as_deref())
                                == Some("ssh")
                        })
                        .nth(idx - 1)
                        .map(|s| s.id.clone())
                        .unwrap_or_default()
                };
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.jump_host_id = jump_id;
                }
            }
            DropdownKind::DefaultProfile => {
                let _ = label;
                // Option layout: 0 = custom header, 1..=custom_count = custom
                // profiles, custom_count+1 = builtin header, custom_count+2..
                // = auto/builtin profiles. Keep this in sync with
                // `dropdown_options(DefaultProfile)`.
                let custom_count = self
                    .profile_summaries
                    .iter()
                    .filter(|s| !s.auto && !super::super::is_platform_duplicate_bash(&s.id))
                    .count();
                let id = if idx >= 1 && idx <= custom_count {
                    self.profile_summaries
                        .iter()
                        .filter(|s| !s.auto && !super::super::is_platform_duplicate_bash(&s.id))
                        .nth(idx - 1)
                        .map(|p| p.id.clone())
                } else if idx >= custom_count + 2 {
                    self.profile_summaries
                        .iter()
                        .filter(|s| s.auto && !super::super::is_platform_duplicate_bash(&s.id))
                        .nth(idx - custom_count - 2)
                        .map(|p| p.id.clone())
                } else {
                    None
                };
                if let Some(id) = id {
                    self.set_default_profile(&id, cx);
                }
            }
            DropdownKind::TerminalId => {
                let value = if idx == 0 { "wt" } else { "cygwin" };
                self.ui_patch_global(
                    cx,
                    vec![FieldPatch::scalar(
                        "profiles.terminal_identification",
                        value,
                    )],
                    true,
                );
            }
            DropdownKind::QuickConnect => {
                let value = match idx {
                    0 => "ssh",
                    1 => "telnet",
                    _ => "serial",
                };
                self.ui_patch_global(
                    cx,
                    vec![FieldPatch::scalar(
                        "profiles.default_quick_connect",
                        value,
                    )],
                    true,
                );
                self.refresh_quick_picker_items();
            }
            DropdownKind::WslShell => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.wsl_shell = match idx {
                        0 => "auto",
                        1 => "bash",
                        2 => "zsh",
                        _ => "fish",
                    }
                    .to_string();
                }
            }
        }
        self.connections_ui.dropdown = None;
        cx.notify();
    }

    pub(in crate::gpu_app) fn connections_ui_overlay_key(
        &mut self,
        key: &str,
        _ctrl: bool,
        _shift: bool,
        _alt: bool,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        if self.connections_ui.dropdown.is_some() {
            if key == "escape" {
                self.connections_ui.dropdown = None;
                cx.notify();
                return Some(true);
            }
            return Some(false);
        }
        if self.connections_ui.delete_profile.is_some()
            || self.connections_ui.delete_group.is_some()
        {
            if key == "escape" {
                self.connections_ui.delete_profile = None;
                self.connections_ui.delete_group = None;
                cx.notify();
                return Some(true);
            }
            return Some(false);
        }
        if self.connections_ui.modal.is_some() {
            if key == "escape" {
                let edited_password = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .is_some_and(|m| m.password_editor_open);
                if edited_password {
                    if let Some(modal) = self.connections_ui.modal.as_mut() {
                        modal.password_editor_open = false;
                    }
                    self.connections_ui.inputs.remove("modal.password");
                    self.connections_ui.sync_inputs = true;
                    cx.notify();
                    return Some(true);
                }
                self.ui_close_modal(cx);
                return Some(true);
            }
            return Some(false);
        }
        if self.connections_ui.group_modal.is_some() {
            if key == "escape" {
                self.ui_cancel_group_modal(cx);
                return Some(true);
            }
            return Some(false);
        }
        if self.connections_ui.picker_open {
            let count = self.ui_picker_filtered_entries().len();
            match key {
                "escape" => {
                    self.ui_close_picker(cx);
                    return Some(true);
                }
                "up" => {
                    if self.connections_ui.picker_selected > 0 {
                        self.connections_ui.picker_selected -= 1;
                    }
                    cx.notify();
                    return Some(true);
                }
                "down" => {
                    if count > 0 && self.connections_ui.picker_selected + 1 < count {
                        self.connections_ui.picker_selected += 1;
                    }
                    cx.notify();
                    return Some(true);
                }
                "enter" => {
                    let idx = self.connections_ui.picker_selected;
                    self.ui_picker_confirm(idx, cx);
                    return Some(true);
                }
                _ => return Some(false),
            }
        }
        if self.connections_ui.new_menu_open {
            if key == "escape" {
                self.connections_ui.new_menu_open = false;
                cx.notify();
                return Some(true);
            }
            return Some(false);
        }
        None
    }

    /// Returns overlay layers in back-to-front paint order. A dropdown is a
    /// sibling layer on top of the modal/picker/menu underneath instead of
    /// replacing it, so opening a select inside a dialog keeps the dialog
    /// visible (`docs/12-ui-design.md` §3.1).
    pub(in crate::gpu_app) fn render_connections_ui_overlays(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        self.ui_inputs_prepare(window, cx);
        let p = self.palette();
        let (vw, vh) = self.viewport;
        let mut layers: Vec<AnyElement> = Vec::new();

        // Bottom-to-top: group modal (kept alive under a defaults modal), edit
        // modal, delete confirmations, picker, new menu, then the dropdown
        // panel above everything.
        if let Some(group) = self.connections_ui.group_modal.clone() {
            layers.push(self.render_ui_group_modal_layer(&group, &p, vw, vh, cx));
        }
        if let Some(modal) = self.connections_ui.modal.clone() {
            layers.push(self.render_ui_edit_modal_layer(&modal, &p, vw, vh, cx));
        }
        if let Some(confirm) = self.connections_ui.delete_group.clone() {
            layers.push(self.render_ui_delete_group_layer(&confirm, &p, vw, vh, cx));
        }
        if let Some(confirm) = self.connections_ui.delete_profile.clone() {
            layers.push(self.render_ui_delete_profile_layer(&confirm, &p, vw, vh, cx));
        }
        if self.connections_ui.picker_open {
            layers.push(self.render_ui_picker_layer_real(&p, vw, vh, cx));
        }
        if self.connections_ui.new_menu_open {
            layers.push(self.render_ui_new_menu_layer(&p, vw, vh, cx));
        }
        if self.connections_ui.dropdown.is_some() {
            layers.push(self.render_ui_dropdown_layer(&p, vw, vh, cx));
        }
        layers
    }

    pub(in crate::gpu_app) fn render_ui_new_menu_layer(
        &mut self,
        p: &Palette,
        vw: f32,
        vh: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = *self.connections_ui.new_button_bounds.borrow();
        let panel = menu_panel(p, "connections-new-menu")
            .w(p.metric_rem(MetricsKey::SelectWidth))
            .child(menu_row(
                p,
                MenuRow::new(
                    "connections-new-profile",
                    t("connections_ui.new_config"),
                )
                .icon("plus")
                .rounded_md()
                .on_click(|this, _window, cx| {
                    this.connections_ui.new_menu_open = false;
                    this.connections_ui.picker_open = true;
                    this.connections_ui.picker_query.clear();
                    this.connections_ui.picker_selected = 0;
                    this.connections_ui.sync_inputs = true;
                    cx.notify();
                }),
                cx,
            ))
            .child(menu_row(
                p,
                MenuRow::new("connections-new-group", t("connections_ui.new_group"))
                    .icon("plus")
                    .rounded_md()
                    .on_click(|this, _window, cx| {
                        this.connections_ui.new_menu_open = false;
                        this.ui_open_group_modal(None, cx);
                    }),
                cx,
            ))
            .into_any_element();

        let offset_y = p.metric(MetricsKey::DropdownOffsetY);
        let snap_margin = p.metric(MetricsKey::SpaceSm);
        let menu = match target {
            Some(bounds) => deferred(
                anchored()
                    .attach(bounds, Anchor::BottomRight)
                    .anchor(Anchor::TopRight)
                    .offset(point(px(0.), px(offset_y)))
                    .snap_to_window_with_margin(px(snap_margin))
                    .child(panel),
            )
            .with_priority(20)
            .into_any_element(),
            None => deferred(
                anchored()
                    .position(point(px(vw * 0.55), px(vh * 0.16)))
                    .snap_to_window_with_margin(px(snap_margin))
                    .child(panel),
            )
            .with_priority(20)
            .into_any_element(),
        };

        let trigger = target;
        let close_left = move |this: &mut GuiApp,
                               event: &gpui::MouseDownEvent,
                               _window: &mut gpui::Window,
                               cx: &mut Context<GuiApp>| {
            let on_trigger = trigger.is_some_and(|bounds| {
                let pos = event.position;
                pos.x >= bounds.origin.x
                    && pos.x <= bounds.origin.x + bounds.size.width
                    && pos.y >= bounds.origin.y
                    && pos.y <= bounds.origin.y + bounds.size.height
            });
            // The backdrop occludes the trigger, so a repeat click on the open
            // trigger hits this handler instead of the trigger click listener.
            // Close unconditionally (including `on_trigger`) so it collapses
            // rather than staying open or reopening after mouse-down.
            let _ = on_trigger;
            this.connections_ui.new_menu_open = false;
            cx.notify();
        };
        overlay_backdrop(vw, vh, false)
            .id("connections-new-menu-backdrop")
            .on_mouse_down(MouseButton::Left, cx.listener(close_left))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.connections_ui.new_menu_open = false;
                    cx.notify();
                }),
            )
            .child(menu)
            .into_any_element()
    }

    pub(in crate::gpu_app) fn render_ui_delete_profile_layer(
        &mut self,
        confirm: &UiDeleteProfile,
        p: &Palette,
        vw: f32,
        vh: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = t_args("connections_ui.remove.title", &[("name", confirm.name.clone())]);
        let body = div()
            .text_size(p.text_metric(MetricsKey::TextDesc))
            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
            .text_color(p.text_secondary)
            .child(SharedString::from(t("connections_ui.remove.hint")));
        let footer = vec![
            secondary_button(
                p,
                "connection-delete-cancel",
                t("connections_ui.remove.keep"),
                None,
                cx,
                |this, _, cx| {
                    this.connections_ui.delete_profile = None;
                    cx.notify();
                },
            ),
            danger_button(
                p,
                "connection-delete-confirm",
                t("connections_ui.remove.delete"),
                cx,
                |this, _, cx| this.ui_confirm_delete_profile(cx),
            ),
        ];
        Dialog::new("connection-delete-dialog")
            .title(title)
            .width(DialogWidth::Small)
            .body(body)
            .footer_items(footer)
            .on_close(|this, _window, cx| {
                this.connections_ui.delete_profile = None;
                cx.notify();
            })
            .render(p, vw, vh, cx)
    }

    pub(in crate::gpu_app) fn render_ui_delete_group_layer(
        &mut self,
        confirm: &UiDeleteGroup,
        p: &Palette,
        vw: f32,
        vh: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = t_args(
            "connections_ui.remove.group_title",
            &[("name", confirm.name.clone())],
        );
        let mut body = div()
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(t("connections_ui.remove.group_hint"))),
            );
        if confirm.has_profiles {
            body = body.child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(t("connections_ui.remove.group_nonempty"))),
            );
        }
        let has_profiles = confirm.has_profiles;
        let mut footer = vec![secondary_button(
            p,
            "group-delete-keep",
            t("connections_ui.remove.keep"),
            None,
            cx,
            |this, _, cx| {
                this.connections_ui.delete_group = None;
                cx.notify();
            },
        )];
        if has_profiles {
            footer.push(primary_button(
                p,
                "group-delete-move",
                t("connections_ui.remove.move_ungrouped"),
                None,
                true,
                cx,
                |this, _, cx| {
                    this.ui_confirm_delete_group(true, cx);
                },
            ));
        }
        footer.push(danger_button(
            p,
            "group-delete-confirm",
            t("connections_ui.remove.delete"),
            cx,
            |this, _, cx| {
                this.ui_confirm_delete_group(false, cx);
            },
        ));
        Dialog::new("group-delete-dialog")
            .title(title)
            .width(DialogWidth::Small)
            .body(body)
            .footer_items(footer)
            .on_close(|this, _window, cx| {
                this.connections_ui.delete_group = None;
                cx.notify();
            })
            .render(p, vw, vh, cx)
    }

    pub(in crate::gpu_app) fn dropdown_options(&self, kind: DropdownKind) -> Vec<DropdownItem> {
        match kind {
            DropdownKind::ConnectionMode => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.connection_mode)
                    .unwrap_or(UiConnMode::Direct);
                [UiConnMode::Direct, UiConnMode::ProxyCommand, UiConnMode::JumpHost, UiConnMode::Socks, UiConnMode::Http]
                .into_iter()
                .map(|mode| DropdownItem {
                    label: t(mode.label_key()),
                    description: if mode.desc_key().is_empty() {
                        None
                    } else {
                        Some(t(mode.desc_key()))
                    },
                    selected: mode == current,
                    header: false,
                })
                .collect()
            }
            DropdownKind::Theme => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.theme.clone())
                    .unwrap_or_default();
                let mut options = vec![DropdownItem {
                    label: t("connections_ui.colors.default"),
                    description: None,
                    selected: current.trim().is_empty(),
                    header: false,
                }];
                let mut themes = self.theme_list();
                themes.sort_by(|a, b| a.1.to_ascii_lowercase().cmp(&b.1.to_ascii_lowercase()));
                for (id, name, _mode) in themes {
                    options.push(DropdownItem {
                        label: name,
                        description: Some(id.clone()),
                        selected: current == id,
                        header: false,
                    });
                }
                options
            }
            DropdownKind::SessionEnd => {
                let modal = self.connections_ui.modal.as_ref();
                let current = modal.map(|m| m.session_end).unwrap_or(UiSessionEnd::Auto);
                let connectable = modal.map(|m| m.connectable).unwrap_or(true);
                let mut values = vec![UiSessionEnd::Auto, UiSessionEnd::Keep];
                if connectable {
                    values.push(UiSessionEnd::Reconnect);
                }
                values.push(UiSessionEnd::Close);
                values
                    .into_iter()
                    .map(|v| DropdownItem {
                        label: t(v.label_key()),
                        description: None,
                        selected: v == current,
                        header: false,
                    })
                    .collect()
            }
            DropdownKind::InputMode => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.input_mode)
                    .unwrap_or(UiInputMode::Normal);
                [
                    UiInputMode::Normal,
                    UiInputMode::LocalEcho,
                    UiInputMode::Readline,
                    UiInputMode::Hex,
                ]
                .into_iter()
                .map(|mode| DropdownItem {
                    label: t(mode.label_key()),
                    description: Some(t(mode.desc_key())),
                    selected: mode == current,
                    header: false,
                })
                .collect()
            }
            DropdownKind::OutputMode => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.output_mode)
                    .unwrap_or(UiOutputMode::Normal);
                [UiOutputMode::Normal, UiOutputMode::Hex]
                    .into_iter()
                    .map(|mode| DropdownItem {
                        label: t(mode.label_key()),
                        description: Some(t(mode.desc_key())),
                        selected: mode == current,
                        header: false,
                    })
                    .collect()
            }
            DropdownKind::InputNewlines => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.input_newlines)
                    .unwrap_or(UiNewline::Keep);
                newline_options()
                    .into_iter()
                    .enumerate()
                    .map(|(i, mut o)| {
                        o.selected = newline_by_index(i) == current;
                        o
                    })
                    .collect()
            }
            DropdownKind::OutputNewlines => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.output_newlines)
                    .unwrap_or(UiNewline::Keep);
                newline_options()
                    .into_iter()
                    .enumerate()
                    .map(|(i, mut o)| {
                        o.selected = newline_by_index(i) == current;
                        o
                    })
                    .collect()
            }
            DropdownKind::Parity => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.parity)
                    .unwrap_or(UiParity::None);
                parity_values()
                    .into_iter()
                    .map(|v| DropdownItem {
                        label: t(v.label_key()),
                        description: None,
                        selected: v == current,
                        header: false,
                    })
                    .collect()
            }
            DropdownKind::Backspace => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.backspace)
                    .unwrap_or(UiBackspace::PassThrough);
                [
                    UiBackspace::PassThrough,
                    UiBackspace::CtrlH,
                    UiBackspace::CtrlQ,
                    UiBackspace::Delete,
                ]
                .into_iter()
                .map(|v| DropdownItem {
                    label: t(v.label_key()),
                    description: None,
                    selected: v == current,
                    header: false,
                })
                .collect()
            }
            DropdownKind::ProfileGroup => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.group.clone())
                    .unwrap_or_default();
                let mut options = vec![DropdownItem {
                    label: t("connections.group_ungrouped"),
                    description: None,
                    selected: current.is_empty(),
                    header: false,
                }];
                for group in self.ui_groups_map().values() {
                    options.push(DropdownItem {
                        label: group.name.clone(),
                        description: None,
                        selected: current == group.id,
                        header: false,
                    });
                }
                options
            }
            DropdownKind::ParentGroup => {
                let modal = self.connections_ui.group_modal.as_ref();
                let current = modal.map(|g| g.parent.clone()).unwrap_or_default();
                let editing = modal.and_then(|g| g.editing_id.clone()).unwrap_or_default();
                let groups = self.ui_groups_map();
                let mut options = vec![DropdownItem {
                    label: t("connections.group_ungrouped"),
                    description: None,
                    selected: current.is_empty(),
                    header: false,
                }];
                for group in groups.values() {
                    if self.ui_group_has_cycle(&groups, &editing, &group.id) {
                        continue;
                    }
                    options.push(DropdownItem {
                        label: group.name.clone(),
                        description: None,
                        selected: current == group.id,
                        header: false,
                    });
                }
                options
            }
            DropdownKind::JumpHost => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.jump_host_id.clone())
                    .unwrap_or_default();
                let own_id = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.profile_id.clone())
                    .unwrap_or_default();
                let mut options = vec![DropdownItem {
                    label: t("connections_ui.ssh_options.select"),
                    description: None,
                    selected: current.is_empty(),
                    header: false,
                }];
                for summary in &self.profile_summaries {
                    if summary.id == own_id {
                        continue;
                    }
                    let Some(meta) = self.profile_meta.get(&summary.id) else {
                        continue;
                    };
                    if meta.connection_type.as_deref() != Some("ssh") {
                        continue;
                    }
                    options.push(DropdownItem {
                        label: summary.name.clone(),
                        description: Some(summary.id.clone()),
                        selected: current == summary.id,
                        header: false,
                    });
                }
                options
            }
            DropdownKind::DefaultProfile => {
                let current = self
                    .settings
                    .layout
                    .default_profile
                    .clone()
                    .filter(|id| !super::super::is_platform_duplicate_bash(id))
                    .or_else(|| self.resolve_default_profile())
                    .unwrap_or_default();
                let mut options = vec![DropdownItem {
                    label: t("connections_ui.custom_configs"),
                    description: None,
                    selected: false,
                    header: true,
                }];
                for summary in self
                    .profile_summaries
                    .iter()
                    .filter(|s| !s.auto && !super::super::is_platform_duplicate_bash(&s.id))
                {
                    options.push(DropdownItem {
                        label: summary.name.clone(),
                        description: None,
                        selected: summary.id == current,
                        header: false,
                    });
                }
                options.push(DropdownItem {
                    label: t("connections_ui.builtin_configs"),
                    description: None,
                    selected: false,
                    header: true,
                });
                for summary in self
                    .profile_summaries
                    .iter()
                    .filter(|s| s.auto && !super::super::is_platform_duplicate_bash(&s.id))
                {
                    options.push(DropdownItem {
                        label: summary.name.clone(),
                        description: None,
                        selected: summary.id == current,
                        header: false,
                    });
                }
                options
            }
            DropdownKind::TerminalId => {
                let current = self
                    .ui_global_profiles_ui()
                    .terminal_identification
                    .unwrap_or_else(|| "wt".to_string());
                [("wt", "connections_ui.ident_wt"), ("cygwin", "connections_ui.ident_cygwin")]
                    .into_iter()
                    .map(|(value, key)| DropdownItem {
                        label: t(key),
                        description: None,
                        selected: current == value,
                        header: false,
                    })
                    .collect()
            }
            DropdownKind::QuickConnect => {
                let current = self
                    .ui_global_profiles_ui()
                    .default_quick_connect
                    .unwrap_or_else(|| "ssh".to_string());
                [("ssh", "connections.badge.ssh"), ("telnet", "connections.badge.telnet"), ("serial", "connections.badge.serial")]
                    .into_iter()
                    .map(|(value, key)| DropdownItem {
                        label: t(key),
                        description: None,
                        selected: current == value,
                        header: false,
                    })
                    .collect()
            }
            DropdownKind::WslShell => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.wsl_shell.clone())
                    .unwrap_or_else(|| "auto".to_string());
                [("auto", "connections_ui.wsl.shell_auto"), ("bash", "connections.badge.ssh"), ("zsh", "connections.badge.ssh"), ("fish", "connections.badge.ssh")]
                    .into_iter()
                    .map(|(value, _key)| DropdownItem {
                        label: match value {
                            "auto" => t("connections_ui.wsl.shell_auto"),
                            other => other.to_string(),
                        },
                        description: None,
                        selected: current == value,
                        header: false,
                    })
                    .collect()
            }
            DropdownKind::ScriptMenu(idx) => {
                let script = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .and_then(|m| m.scripts.get(idx));
                vec![
                    DropdownItem {
                        label: t("connections_ui.scripts.exact"),
                        description: None,
                        selected: script.is_some_and(|s| !s.is_regex),
                        header: false,
                    },
                    DropdownItem {
                        label: t("connections_ui.scripts.regex"),
                        description: None,
                        selected: script.is_some_and(|s| s.is_regex),
                        header: false,
                    },
                    DropdownItem {
                        label: t("connections_ui.scripts.optional"),
                        description: None,
                        selected: script.is_some_and(|s| s.optional),
                        header: false,
                    },
                ]
            }
        }
    }

    pub(in crate::gpu_app) fn render_ui_dropdown_layer(
        &mut self,
        p: &Palette,
        vw: f32,
        vh: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(kind) = self.connections_ui.dropdown else {
            return div().into_any_element();
        };
        let anchor = self.connections_ui.anchors.borrow().get(&kind).copied();
        let options = self.dropdown_options(kind);
        let min_width = match kind {
            DropdownKind::ConnectionMode | DropdownKind::Theme => {
                p.metric(MetricsKey::ControlWidth)
            }
            _ => p.metric(MetricsKey::SelectWidth),
        };
        let max_width = p.metric(MetricsKey::ControlWidthWide);
        let width = anchor
            .map(|b| f32::from(b.size.width))
            .unwrap_or(p.metric(MetricsKey::SelectWidth))
            .clamp(min_width, max_width);
        let offset_y = p.metric(MetricsKey::DropdownOffsetY);
        let snap_margin = p.metric(MetricsKey::SpaceSm);

        let panel = dropdown_panel(
            p,
            "connections-ui-dropdown",
            "ui-dropdown-row",
            width,
            0.0,
            options,
            None,
            cx,
            move |this, idx, label, _window, cx| {
                this.ui_dropdown_select(kind, idx, label, cx);
            },
        );

        let menu = match anchor {
            Some(target) => deferred(
                anchored()
                    .attach(target, Anchor::BottomLeft)
                    .anchor(Anchor::TopLeft)
                    .offset(point(px(0.), px(offset_y)))
                    .snap_to_window_with_margin(px(snap_margin))
                    .child(panel),
            )
            .with_priority(30)
            .into_any_element(),
            None => deferred(
                anchored()
                    .position(point(px(vw * 0.3), px(vh * 0.25)))
                    .snap_to_window_with_margin(px(snap_margin))
                    .child(panel),
            )
            .with_priority(30)
            .into_any_element(),
        };

        let anchors = self.connections_ui.anchors.clone();
        let close_left = move |this: &mut GuiApp,
                               event: &gpui::MouseDownEvent,
                               _window: &mut gpui::Window,
                               cx: &mut Context<GuiApp>| {
            // The backdrop occludes the trigger, so a repeat click on the open
            // trigger hits this handler instead of the trigger click listener.
            // Close unconditionally (including `on_trigger`) so it collapses
            // rather than staying open or reopening after mouse-down.
            let on_trigger = anchors.borrow().get(&kind).is_some_and(|bounds| {
                let pos = event.position;
                pos.x >= bounds.origin.x
                    && pos.x <= bounds.origin.x + bounds.size.width
                    && pos.y >= bounds.origin.y
                    && pos.y <= bounds.origin.y + bounds.size.height
            });
            let _ = on_trigger;
            this.connections_ui.dropdown = None;
            cx.notify();
        };
        let close_right = |this: &mut GuiApp,
                           _event: &gpui::MouseDownEvent,
                           _window: &mut gpui::Window,
                           cx: &mut Context<GuiApp>| {
            this.connections_ui.dropdown = None;
            cx.notify();
        };
        overlay_backdrop(vw, vh, false)
            .id("connections-ui-dropdown-backdrop")
            .on_mouse_down(MouseButton::Left, cx.listener(close_left))
            .on_mouse_down(MouseButton::Right, cx.listener(close_right))
            .child(menu)
            .into_any_element()
    }
}

pub(in crate::gpu_app) fn hex_color_str(raw: &str) -> Option<Rgba> {
    raw.trim().parse::<Color>().ok().map(to_gpui)
}

pub(in crate::gpu_app) fn newline_label(value: UiNewline) -> String {
    t(value.label_key())
}

pub(in crate::gpu_app) fn newline_options() -> Vec<DropdownItem> {
    [
        UiNewline::Keep,
        UiNewline::Strip,
        UiNewline::Cr,
        UiNewline::Lf,
        UiNewline::Crlf,
        UiNewline::ImplicitCr,
        UiNewline::ImplicitLf,
    ]
    .into_iter()
    .map(|n| DropdownItem {
        label: t(n.label_key()),
        description: None,
        selected: false,
        header: false,
    })
    .collect()
}
