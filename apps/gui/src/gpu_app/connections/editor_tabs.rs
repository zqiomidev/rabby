//! SSH/stream modal tab rows and modal tab content dispatch.


use dotterm_theme::{MetricsKey, ResolvedTheme};
use gpui::{
    div, AnyElement, ClickEvent,
    Context, FontWeight, IntoElement,
    ParentElement, Role, SharedString,
    Styled as _,
};
use gpui_kit::TestSupportExt as _;

use super::super::icons::ui_icon_inline;
use super::super::widgets::*;
use super::super::util::{rp, Palette};
use super::super::GuiApp;
use crate::i18n::t;

use gpui::{InteractiveElement as _, StatefulInteractiveElement as _};
use super::*;

impl GuiApp {
    pub(in crate::gpu_app) fn ui_modal_content(
        &mut self,
        modal: &UiModal,
        _theme: &ResolvedTheme,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let tab = modal.current_tab();
        match modal.kind {
            UiKind::Ssh => match tab {
                UiModalTab::General => self.ui_ssh_general_rows_real(modal, p, cx),
                UiModalTab::Ports => self.ui_ssh_ports_rows_real(modal, p, cx),
                UiModalTab::Advanced => ui_tight_rows(self.ui_ssh_advanced_rows_real(modal, p, cx)),
                UiModalTab::Ciphers => ui_tight_rows(self.ui_ssh_ciphers_rows_real(modal, p, cx)),
                UiModalTab::Colors => self.ui_colors_rows_real(modal, p, cx),
                UiModalTab::LoginScripts => self.ui_login_scripts_rows_real(modal, p, cx),
                UiModalTab::Input => self.ui_input_rows_real(modal, p, cx),
            },
            UiKind::Serial => match tab {
                UiModalTab::General => self.ui_serial_general_rows_real(modal, p, cx),
                UiModalTab::Advanced => {
                    ui_tight_rows(self.ui_serial_advanced_rows_real(modal, p, cx))
                }
                UiModalTab::Colors => self.ui_colors_rows_real(modal, p, cx),
                UiModalTab::LoginScripts => self.ui_login_scripts_rows_real(modal, p, cx),
                UiModalTab::Input => self.ui_input_rows_real(modal, p, cx),
                _ => Vec::new(),
            },
            UiKind::Telnet => match tab {
                UiModalTab::General => self.ui_telnet_general_rows_real(modal, p, cx),
                UiModalTab::LoginScripts => self.ui_login_scripts_rows_real(modal, p, cx),
                UiModalTab::Input => self.ui_input_rows_real(modal, p, cx),
                _ => Vec::new(),
            },
            UiKind::Local | UiKind::Wsl => match tab {
                UiModalTab::General => {
                    if modal.kind == UiKind::Local {
                        self.ui_local_general_rows_real(modal, p, cx)
                    } else {
                        self.ui_wsl_general_rows_real(modal, p, cx)
                    }
                }
                UiModalTab::Colors => self.ui_colors_rows_real(modal, p, cx),
                _ => Vec::new(),
            },
        }
    }

    pub(in crate::gpu_app) fn ui_ssh_general_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        let mode = modal.connection_mode;
        let mode_label = t(mode.label_key());
        let connection_field = modal_field(
            p,
            t("connections_ui.ssh_options.connection"),
            self.ui_select_control(
                p,
                "ui-select-ConnectionMode",
                mode_label,
                p.metric(MetricsKey::SelectWidth),
                DropdownKind::ConnectionMode,
                false,
                cx,
            ),
        );
        let mut connection_row = div()
            .flex()
            .items_start()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .child(
                div()
                    .w(p.metric_rem(MetricsKey::SelectWidth))
                    .flex_shrink_0()
                    .child(connection_field),
            );
        if mode == UiConnMode::ProxyCommand {
            connection_row = connection_row.child(div().flex_1().min_w(gpui::rems(0.0)).child(modal_field(
                p,
                t("connections_ui.ssh_options.proxy_command"),
                self.ui_text_input(p, "modal.proxy_command", false),
            )));
        } else {
            connection_row = connection_row
                .child(
                    div().flex_1().min_w(gpui::rems(0.0)).child(modal_field(
                        p,
                        t("connections_ui.ssh_options.host"),
                        self.ui_text_input(p, "modal.host", false),
                    )),
                )
                .child(
                    div().w(p.metric_rem(MetricsKey::ControlWidthNumeric)).flex_shrink_0().child(modal_field(
                        p,
                        t("connections_ui.ssh_options.port"),
                        self.ui_text_input(p, "modal.port", false),
                    )),
                );
        }
        rows.push(connection_row.into_any_element());
        if mode == UiConnMode::Socks || mode == UiConnMode::Http {
            let (host_key, host_label, port_key, port_label, placeholder) = if mode == UiConnMode::Socks {
                (
                    "modal.socks_host",
                    t("connections_ui.ssh_options.socks_host"),
                    "modal.socks_port",
                    t("connections_ui.ssh_options.socks_port"),
                    "5000",
                )
            } else {
                (
                    "modal.http_host",
                    t("connections_ui.ssh_options.http_host"),
                    "modal.http_port",
                    t("connections_ui.ssh_options.http_port"),
                    "5000",
                )
            };
            rows.push(
                div()
                    .flex()
                    .items_start()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .w_full()
                    .child(div().flex_1().min_w(gpui::rems(0.0)).child(modal_field(
                        p,
                        host_label,
                        self.ui_text_input(p, host_key, false),
                    )))
                    .child(div().w(p.metric_rem(MetricsKey::ControlWidthNumeric)).flex_shrink_0().child(modal_field(
                        p,
                        port_label,
                        self.ui_text_input(p, port_key, false),
                    )))
                    .into_any_element(),
            );
            let _ = placeholder;
        }
        if mode == UiConnMode::JumpHost {
            let jump_name = self
                .profile_summaries
                .iter()
                .find(|s| s.id == modal.jump_host_id)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| t("connections_ui.ssh_options.select"));
            let jump_control = self.ui_select_control(
                p,
                "ui-select-JumpHost",
                jump_name,
                p.metric(MetricsKey::SelectWidth),
                DropdownKind::JumpHost,
                false,
                cx,
            );
            rows.push(
                modal_field(
                    p,
                    t("connections_ui.ssh_options.jump_host"),
                    jump_control,
                )
                .into_any_element(),
            );
        }
        rows.push(
            modal_field(
                p,
                t("connections_ui.ssh_options.username"),
                self.ui_text_input(p, "modal.username", false),
            )
            .into_any_element(),
        );

        let auth_options = [
            (
                UiAuth::Auto,
                "connections_ui.ssh_options.auth_auto",
                "lightbulb",
                "auto",
            ),
            (
                UiAuth::Password,
                "connections_ui.ssh_options.auth_password",
                "font",
                "password",
            ),
            (
                UiAuth::Key,
                "connections_ui.ssh_options.auth_key",
                "key",
                "key",
            ),
            (
                UiAuth::Agent,
                "connections_ui.ssh_options.auth_agent",
                "user-secret",
                "agent",
            ),
            (
                UiAuth::Interactive,
                "connections_ui.ssh_options.auth_interactive",
                "keyboard",
                "interactive",
            ),
        ];
        let mut auth_group = div()
            .flex()
            .items_center()
            .w_full()
            .h(p.metric_rem(MetricsKey::IconButtonSizeLarge))
            .rounded(p.metric_rem(MetricsKey::RadiusMd))
            .border(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_subtle)
            .overflow_hidden();
        for (idx, (auth, key, icon_name, id)) in auth_options.into_iter().enumerate() {
            let selected = modal.auth == auth;
            let auth_id = SharedString::from(format!("ui-auth-{id}"));
            let mut btn = div()
                .id(auth_id.clone())
                .accessibility_id(auth_id)
                .test_support()
                .role(Role::Button)
                .aria_label(t(key))
                .aria_selected(selected)
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(p.metric_rem(MetricsKey::SpaceXs))
                .flex_1()
                .h_full()
                .bg(if selected { p.bg_active } else { p.bg_surface })
                .cursor_pointer()
                .hover(|s| s.bg(p.bg_active))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    if let Some(m) = this.connections_ui.modal.as_mut() {
                        m.auth = auth;
                        m.password_editor_open = false;
                        m.error = None;
                    }
                    this.connections_ui.inputs.remove("modal.password");
                    this.connections_ui.sync_inputs = true;
                    cx.notify();
                }))
                .child(ui_icon_inline(
                    icon_name,
                    p,
                    if selected { p.text_primary } else { p.text_secondary },
                ))
                .child(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                        .text_color(if selected {
                            p.text_primary
                        } else {
                            p.text_secondary
                        })
                        .child(SharedString::from(t(key))),
                );
            if idx + 1 < auth_options.len() {
                btn = btn.border_r(p.metric_rem(MetricsKey::BorderWidth)).border_color(p.border_subtle);
            }
            auth_group = auth_group.child(btn);
        }
        rows.push(
            div()
                .flex()
                .flex_col()
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .w_full()
                .child(field_label(t("connections_ui.ssh_options.auth_method"), p))
                .child(auth_group)
                .into_any_element(),
        );

        if matches!(modal.auth, UiAuth::Auto | UiAuth::Password) {
            let saved = modal.has_saved_password;
            let label = if saved {
                t("connections_ui.ssh_options.forget")
            } else {
                t("connections_ui.ssh_options.set_password")
            };
            let desc = if saved {
                t("connections_ui.ssh_options.password_saved_hint")
            } else {
                t("connections_ui.ssh_options.password_save_hint")
            };
            let btn = button(
                p,
                "ui-ssh-password-button",
                label,
                ButtonOptions {
                    variant: if saved {
                        ButtonVariant::Danger
                    } else {
                        ButtonVariant::Primary
                    },
                    icon: Some(if saved { "trash" } else { "key" }),
                    ..Default::default()
                },
                cx,
                move |this, _window, cx| {
                    if saved {
                        this.ui_forget_password(cx);
                    } else {
                        this.ui_open_password_editor(cx);
                        this.connections_ui.sync_inputs = true;
                        cx.notify();
                    }
                },
            );
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceMd))
                    .w_full()
                    .py(p.metric_rem(MetricsKey::SpaceXxs))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(p.metric_rem(MetricsKey::SpaceXxs))
                            .flex_1()
                            .min_w(gpui::rems(0.0))
                            .child(
                                div()
                                    .text_size(p.text_metric(MetricsKey::TextBody))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text_primary)
                                    .child(SharedString::from(t(
                                        "connections_ui.ssh_options.password",
                                    ))),
                            )
                            .child(
                                div()
                                    .text_size(p.text_metric(MetricsKey::TextDesc))
                                    .text_color(p.text_muted)
                                    .child(SharedString::from(desc)),
                            ),
                    )
                    .child(btn)
                    .into_any_element(),
            );
            if modal.password_editor_open {
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .w_full()
                        .child(
                            div()
                                .flex_1()
                                .min_w(gpui::rems(0.0))
                                .child(self.ui_text_input(p, "modal.password", false)),
                        )
                        .child(primary_button(
                            p,
                            "ui-ssh-password-save",
                            t("connection.ok"),
                            None,
                            true,
                            cx,
                            |this, window, cx| {
                                this.ui_set_password(window, cx);
                            },
                        ))
                        .child(secondary_button(
                            p,
                            "ui-ssh-password-cancel",
                            t("connection.cancel"),
                            None,
                            cx,
                            |this, window, cx| {
                                if let Some(entity) = this.connections_ui.inputs.get("modal.password") {
                                    entity.update(cx, |state, cx| {
                                        state.set_value(String::new(), window, cx)
                                    });
                                }
                                this.connections_ui.inputs.remove("modal.password");
                                if let Some(m) = this.connections_ui.modal.as_mut() {
                                    m.password_editor_open = false;
                                }
                                this.connections_ui.sync_inputs = true;
                                cx.notify();
                            },
                        ))
                        .into_any_element(),
                );
            }
        }

        if matches!(modal.auth, UiAuth::Auto | UiAuth::Key) {
            let mut col = div()
                .flex()
                .flex_col()
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .w_full()
                .child(field_label(t("connections_ui.ssh_options.private_keys"), p));
            for (idx, _) in modal.private_keys.iter().enumerate() {
                let key = format!("modal.privkey.{idx}");
                col = col.child(
                    div()
                        .id(SharedString::from(format!("ui-private-key-row-{idx}")))
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .w_full()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(p.metric_rem(MetricsKey::IconSizeInline))
                                .child(ui_icon_inline("key", p, p.text_secondary)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(gpui::rems(0.0))
                                .child(self.ui_text_input(p, &key, true)),
                        )
                        .child(icon_button(
                            p,
                            SharedString::from(format!("ui-private-key-del-{idx}")),
                            "trash",
                            IconButtonOptions {
                                tooltip: Some(t("connections_ui.delete")),
                                aria_label: Some(t("connections_ui.delete")),
                                ..Default::default()
                            },
                            cx,
                            move |this, _window, cx| {
                                if let Some(m) = this.connections_ui.modal.as_mut() {
                                    if idx < m.private_keys.len() {
                                        m.private_keys.remove(idx);
                                    }
                                }
                                this.connections_ui.sync_inputs = true;
                                cx.notify();
                            },
                        )),
                );
            }
            col = col.child(div().flex().child(secondary_button(
                p,
                "ui-ssh-add-key",
                t("connections_ui.ssh_options.add_private_key"),
                Some("plus"),
                cx,
                |this, _, cx| {
                    if let Some(m) = this.connections_ui.modal.as_mut() {
                        m.private_keys.push(String::new());
                    }
                    this.connections_ui.sync_inputs = true;
                    cx.notify();
                },
            )));
            rows.push(col.into_any_element());
        }
        rows
    }

    pub(in crate::gpu_app) fn ui_ssh_ports_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        if !modal.forwards.is_empty() {
            let mut list = div().flex().flex_col().gap(p.metric_rem(MetricsKey::SpaceSm)).w_full();
            for (idx, fwd) in modal.forwards.iter().enumerate() {
                let kind_label = t(fwd.kind.label_key());
                let base = format!("modal.forward.{idx}");
                let host_key = format!("{base}.host");
                let port_key = format!("{base}.port");
                let target_host_key = format!("{base}.target_host");
                let target_port_key = format!("{base}.target_port");
                let desc_key = format!("{base}.description");
                let mut line = div()
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceXs))
                    .w_full()
                    .child(
                        div()
                            .w(p.metric_rem(MetricsKey::SpaceXl))
                            .flex_shrink_0()
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(SharedString::from(kind_label)),
                    )
                    .child(
                        div()
                            .w(rp(p.metric(MetricsKey::SpaceXl) * 4.0))
                            .flex_shrink_0()
                            .child(self.ui_text_input(p, &host_key, false)),
                    )
                    .child(
                        div()
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .text_color(p.text_muted)
                            .child(SharedString::from(":")),
                    )
                    .child(
                        div()
                            .w(rp(p.metric(MetricsKey::SpaceXl) * 2.0))
                            .flex_shrink_0()
                            .child(self.ui_text_input(p, &port_key, false)),
                    );
                if fwd.kind == UiForwardType::Dynamic {
                    line = line
                        .child(
                            div()
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .text_color(p.text_muted)
                                .child(SharedString::from("→")),
                        )
                        .child(
                            div()
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .text_color(p.text_primary)
                                .child(SharedString::from(t("connections_ui.ports.socks_proxy"))),
                        );
                } else {
                    line = line
                        .child(
                            div()
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .text_color(p.text_muted)
                                .child(SharedString::from("→")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(gpui::rems(0.0))
                                .child(self.ui_text_input(p, &target_host_key, false)),
                        )
                        .child(
                            div()
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .text_color(p.text_muted)
                                .child(SharedString::from(":")),
                        )
                        .child(
                            div()
                                .w(rp(p.metric(MetricsKey::SpaceXl) * 2.0))
                                .flex_shrink_0()
                                .child(self.ui_text_input(p, &target_port_key, false)),
                        );
                }
                line = line.child(icon_button(
                    p,
                    SharedString::from(format!("ui-forward-del-{idx}")),
                    "trash",
                    IconButtonOptions {
                        tooltip: Some(t("connections_ui.delete")),
                        aria_label: Some(t("connections_ui.delete")),
                        ..Default::default()
                    },
                    cx,
                    move |this, _window, cx| {
                        if let Some(m) = this.connections_ui.modal.as_mut() {
                            if idx < m.forwards.len() {
                                m.forwards.remove(idx);
                            }
                        }
                        this.connections_ui.sync_inputs = true;
                        cx.notify();
                    },
                ));
                list = list
                    .child(line)
                    .child(div().w_full().child(self.ui_text_input(p, &desc_key, false)));
            }
            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .w_full()
                    .p(p.metric_rem(MetricsKey::ListCardPadding))
                    .rounded(p.metric_rem(MetricsKey::RadiusLg))
                    .bg(p.bg_surface)
                    .border(p.metric_rem(MetricsKey::BorderWidth))
                    .border_color(p.border_subtle)
                    .child(list)
                    .into_any_element(),
            );
        }
        rows.push(
            div()
                .text_size(p.text_metric(MetricsKey::TextSection))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text_primary)
                .mt(p.metric_rem(MetricsKey::SpaceXs))
                .child(SharedString::from(t("connections_ui.ports.add_title")))
                .into_any_element(),
        );
        let dynamic = modal.new_forward_type == UiForwardType::Dynamic;
        let mut add_row = div()
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceXs))
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w(gpui::rems(0.0))
                    .child(self.ui_text_input(p, "modal.new_forward.host", false)),
            )
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(":")),
            )
            .child(
                div()
                    .w(rp(p.metric(MetricsKey::SpaceXl) * 2.0))
                    .flex_shrink_0()
                    .child(self.ui_text_input(p, "modal.new_forward.port", false)),
            );
        if dynamic {
            add_row = add_row
                .child(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .text_color(p.text_muted)
                        .child(SharedString::from("→")),
                )
                .child(
                    div().flex_1().min_w(gpui::rems(0.0)).child(readonly_field(
                        p,
                        &t("connections_ui.ports.socks_proxy"),
                        "",
                        None,
                        0.0,
                        false,
                        false,
                    )),
                );
        } else {
            add_row = add_row
                .child(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .text_color(p.text_muted)
                        .child(SharedString::from("→")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(gpui::rems(0.0))
                        .child(self.ui_text_input(p, "modal.new_forward.target_host", false)),
                )
                .child(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .text_color(p.text_muted)
                        .child(SharedString::from(":")),
                )
                .child(
                    div()
                        .w(rp(p.metric(MetricsKey::SpaceXl) * 2.0))
                        .flex_shrink_0()
                        .child(self.ui_text_input(p, "modal.new_forward.target_port", false)),
                );
        }
        rows.push(add_row.into_any_element());
        rows.push(
            div()
                .w_full()
                .child(self.ui_text_input(p, "modal.new_forward.description", false))
                .into_any_element(),
        );
        let seg = segmented_control(
            p,
            "ui-forward-type",
            [
                UiForwardType::Local,
                UiForwardType::Remote,
                UiForwardType::Dynamic,
            ]
            .into_iter()
            .map(|kind| (t(kind.label_key()), modal.new_forward_type == kind))
            .collect(),
            cx,
            |this, idx, cx| {
                let kind = match idx {
                    0 => UiForwardType::Local,
                    1 => UiForwardType::Remote,
                    _ => UiForwardType::Dynamic,
                };
                if let Some(m) = this.connections_ui.modal.as_mut() {
                    m.new_forward_type = kind;
                }
                cx.notify();
            },
        );
        rows.push(
            div()
                .flex()
                .items_center()
                .justify_between()
                .w_full()
                .mt(p.metric_rem(MetricsKey::SpaceXxs))
                .child(div().w(p.metric_rem(MetricsKey::ControlWidth)).child(seg))
                .child(primary_button(
                    p,
                    "ui-forward-add",
                    t("connections_ui.ports.forward"),
                    Some("check"),
                    true,
                    cx,
                    |this, _, cx| this.ui_add_forward(cx),
                ))
                .into_any_element(),
        );
        rows
    }

    pub(in crate::gpu_app) fn ui_ssh_advanced_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        vec![
            modal_toggle_field(
                p,
                t("connections_ui.advanced.x11"),
                None,
                ui_toggle_modal(p, "ui-ssh-x11", modal.x11, |m| {
                    m.x11 = !m.x11;
                }, cx),
            ),
            modal_toggle_field(
                p,
                t("connections_ui.advanced.agent_forward"),
                None,
                ui_toggle_modal(
                    p,
                    "ui-ssh-agent-forward",
                    modal.agent_forward,
                    |m| {
                        m.agent_forward = !m.agent_forward;
                    },
                    cx,
                ),
            ),
            modal_toggle_field(
                p,
                t("connections_ui.advanced.skip_banner"),
                Some(t("connections_ui.advanced.skip_banner_desc")),
                ui_toggle_modal(
                    p,
                    "ui-ssh-skip-banner",
                    modal.skip_banner,
                    |m| {
                        m.skip_banner = !m.skip_banner;
                    },
                    cx,
                ),
            ),
            modal_toggle_field(
                p,
                t("connections_ui.advanced.reuse_session"),
                Some(t("connections_ui.advanced.reuse_session_desc")),
                ui_toggle_modal(
                    p,
                    "ui-ssh-reuse-session",
                    modal.reuse_session,
                    |m| {
                        m.reuse_session = !m.reuse_session;
                    },
                    cx,
                ),
            ),
            modal_toggle_field(
                p,
                t("connections_ui.advanced.remember_cwd"),
                Some(t("connections_ui.advanced.remember_cwd_desc")),
                ui_toggle_modal(
                    p,
                    "ui-ssh-remember-cwd",
                    modal.remember_cwd,
                    |m| {
                        m.remember_cwd = !m.remember_cwd;
                    },
                    cx,
                ),
            ),
            modal_field(
                p,
                t("connections_ui.advanced.terminal_type"),
                self.ui_text_input(p, "modal.term", false),
            )
            .into_any_element(),
            modal_field(
                p,
                t("connections_ui.advanced.keepalive_interval"),
                self.ui_text_input(p, "modal.keepalive_interval", false),
            )
            .into_any_element(),
            modal_field(
                p,
                t("connections_ui.advanced.keepalive_count"),
                self.ui_text_input(p, "modal.keepalive_count", false),
            )
            .into_any_element(),
            modal_field(
                p,
                t("connections_ui.advanced.ready_timeout"),
                self.ui_text_input(p, "modal.ready_timeout", false),
            )
            .into_any_element(),
        ]
    }

    pub(in crate::gpu_app) fn ui_ssh_ciphers_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        for (title_key, all) in [
            ("connections_ui.ciphers.ciphers", CIPHERS),
            ("connections_ui.ciphers.kex", KEX_ALGS),
            ("connections_ui.ciphers.hmac", HMAC_ALGS),
            ("connections_ui.ciphers.host_key", HOSTKEY_ALGS),
            ("connections_ui.ciphers.compression", COMPRESSION_ALGS),
        ] {
            let mut checks = div().flex().flex_col().gap(p.metric_rem(MetricsKey::SpaceXxs)).w_full();
            for alg in all {
                let alg_name = (*alg).to_string();
                let checked = modal.checked_algs.contains(*alg);
                let id = SharedString::from(format!(
                    "ui-alg-{}",
                    alg_name.replace('@', "_").replace('.', "_").replace('-', "_")
                ));
                let toggle = checkbox(
                    p,
                    id,
                    alg_name.clone(),
                    checked,
                    cx,
                    move |this, _window, _cx| {
                        if let Some(m) = this.connections_ui.modal.as_mut() {
                            if m.checked_algs.contains(&alg_name) {
                                m.checked_algs.remove(&alg_name);
                            } else {
                                m.checked_algs.insert(alg_name.clone());
                            }
                        }
                    },
                );
                checks = checks.child(toggle);
            }
            rows.push(
                div()
                    .flex()
                    .items_start()
                    .gap(p.metric_rem(MetricsKey::SpaceMd))
                    .w_full()
                    .py(p.metric_rem(MetricsKey::SpaceXs))
                    .child(
                        div()
                            .w(rp(p.metric(MetricsKey::SpaceXl) * 4.0))
                            .flex_shrink_0()
                            .child(field_label(t(title_key), p)),
                    )
                    .child(div().flex_1().min_w(gpui::rems(0.0)).child(checks))
                    .into_any_element(),
            );
        }
        rows
    }

    pub(in crate::gpu_app) fn ui_colors_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let current = if modal.theme.trim().is_empty() {
            t("connections_ui.colors.default")
        } else {
            self.theme_registry
                .get(modal.theme.trim())
                .map(|def| def.name.clone())
                .unwrap_or_else(|| modal.theme.clone())
        };
        let control = self.ui_select_control(
            p,
            "ui-select-Theme",
            current,
            p.metric(MetricsKey::SelectWidth),
            DropdownKind::Theme,
            false,
            cx,
        );
        vec![
            FormRow::new(t("connections_ui.colors.scheme"))
                .width(p.metric(MetricsKey::SelectWidth))
                .control(control)
                .render(p),
        ]
    }

    pub(in crate::gpu_app) fn ui_login_scripts_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut col = div().flex().flex_col().gap(p.metric_rem(MetricsKey::SpaceSm)).w_full();
        for (idx, script) in modal.scripts.iter().enumerate() {
            let expect_key = format!("modal.script.{idx}.expect");
            let send_key = format!("modal.script.{idx}.send");
            let menu_kind = DropdownKind::ScriptMenu(idx);
            let open = self.connections_ui.dropdown == Some(menu_kind);
            let anchors = self.connections_ui.anchors.clone();
            let cog = div()
                .on_children_prepainted(move |bounds, _window, _cx| {
                    if let Some(b) = bounds.first() {
                        anchors.borrow_mut().insert(menu_kind, *b);
                    }
                })
                .child(icon_button(
                    p,
                    SharedString::from(format!("ui-script-menu-{idx}")),
                    "gear",
                    IconButtonOptions {
                        tooltip: Some(t("connections_ui.scripts.options")),
                        aria_label: Some(t("connections_ui.scripts.options")),
                        outlined: open,
                        toggle_on_press: true,
                        ..Default::default()
                    },
                    cx,
                    move |this, _window, cx| {
                        this.connections_ui.dropdown = if this.connections_ui.dropdown == Some(menu_kind) {
                            None
                        } else {
                            Some(menu_kind)
                        };
                        cx.notify();
                    },
                ));
            let mut row = div()
                .flex()
                .items_center()
                .gap(p.metric_rem(MetricsKey::SpaceXs))
                .w_full()
                .child(
                    div()
                        .flex_1()
                        .min_w(gpui::rems(0.0))
                        .child(self.ui_text_input(p, &expect_key, true)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(gpui::rems(0.0))
                        .child(self.ui_text_input(p, &send_key, true)),
                )
                .child(cog)
                .child(icon_button(
                    p,
                    SharedString::from(format!("ui-script-del-{idx}")),
                    "trash",
                    IconButtonOptions {
                        tooltip: Some(t("connections_ui.delete")),
                        aria_label: Some(t("connections_ui.delete")),
                        ..Default::default()
                    },
                    cx,
                    move |this, _window, cx| {
                        if let Some(m) = this.connections_ui.modal.as_mut() {
                            if idx < m.scripts.len() {
                                m.scripts.remove(idx);
                            }
                        }
                        this.connections_ui.sync_inputs = true;
                        cx.notify();
                    },
                ));
            if script.is_regex || script.optional {
                let mut badges = div().flex().items_center().gap(p.metric_rem(MetricsKey::SpaceXs)).child(
                    div().text_size(p.text_metric(MetricsKey::TextDesc)).text_color(p.text_muted).child(
                        SharedString::from(if script.is_regex {
                            t("connections_ui.scripts.regex")
                        } else {
                            String::new()
                        }),
                    ),
                );
                if script.optional {
                    badges = badges.child(
                        div()
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .text_color(p.text_muted)
                            .child(SharedString::from(t("connections_ui.scripts.optional"))),
                    );
                }
                row = row.child(badges);
            }
            col = col.child(row);
        }
        // Keep the shared add button visually separated from the tab strip
        // when the list is empty (FormRow uses `row.padding_y`, 16) and from
        // the last script row otherwise; the button keeps its own 36px hit
        // area and shared secondary-button padding.
        let add_top = if modal.scripts.is_empty() {
            p.metric_rem(MetricsKey::SpaceMd)
        } else {
            p.metric_rem(MetricsKey::SpaceXs)
        };
        col = col.child(
            div()
                .flex()
                .items_center()
                .w_full()
                .pt(add_top)
                .child(secondary_button(
                    p,
                    "ui-script-add",
                    t("connections_ui.scripts.new_item"),
                    Some("plus"),
                    cx,
                    |this, _, cx| {
                        if let Some(m) = this.connections_ui.modal.as_mut() {
                            m.scripts.push(UiScript {
                                expect: String::new(),
                                send: String::new(),
                                is_regex: false,
                                optional: false,
                            });
                        }
                        this.connections_ui.sync_inputs = true;
                        cx.notify();
                    },
                )),
        );
        rows.push(col.into_any_element());
        rows
    }

    pub(in crate::gpu_app) fn ui_input_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let backspace_label = t(modal.backspace.label_key());
        let backspace_control = self.ui_select_control(
            p,
            "ui-select-Backspace",
            backspace_label,
            p.metric(MetricsKey::SelectWidth),
            DropdownKind::Backspace,
            false,
            cx,
        );
        vec![FormRow::new(t("connections_ui.input.backspace"))
            .width(p.metric(MetricsKey::SelectWidth))
            .control(backspace_control)
            .render(p)]
    }
}
