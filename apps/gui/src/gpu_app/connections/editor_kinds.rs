//! Serial/Telnet/Local/WSL modal row builders and environment editor.


use rabby_theme::MetricsKey;
use gpui::{
    div, AnyElement, Context, IntoElement,
    ParentElement, PathPromptOptions, SharedString, Styled as _,
};

use super::super::widgets::*;
use super::super::util::{rp, Palette};
use super::super::GuiApp;
use crate::i18n::t;

use gpui::InteractiveElement as _;
use super::*;

impl GuiApp {
    pub(in crate::gpu_app) fn ui_serial_general_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = vec![div()
            .flex()
            .items_start()
            .gap(p.metric_rem(MetricsKey::SpaceMd))
            .w_full()
            .child(
                div().flex_1().min_w(gpui::rems(0.0)).child(modal_field(
                    p,
                    t("connections_ui.serial_options.device"),
                    self.ui_text_input(p, "modal.device", false),
                )),
            )
            .child(
                div().flex_1().min_w(gpui::rems(0.0)).child(modal_field(
                    p,
                    t("connections_ui.serial_options.baud"),
                    self.ui_text_input(p, "modal.baud", false),
                )),
            )
            .into_any_element()];
        rows.extend(self.ui_stream_processing_rows(modal, p, cx));
        rows
    }

    pub(in crate::gpu_app) fn ui_stream_processing_rows(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let input_mode = self.ui_select_control(
            p,
            "ui-select-InputMode",
            t(modal.input_mode.label_key()),
            p.metric(MetricsKey::SelectWidth),
            DropdownKind::InputMode,
            false,
            cx,
        );
        let input_newlines = self.ui_select_control(
            p,
            "ui-select-InputNewlines",
            newline_label(modal.input_newlines),
            p.metric(MetricsKey::SelectWidth),
            DropdownKind::InputNewlines,
            false,
            cx,
        );
        let output_mode = self.ui_select_control(
            p,
            "ui-select-OutputMode",
            t(modal.output_mode.label_key()),
            p.metric(MetricsKey::SelectWidth),
            DropdownKind::OutputMode,
            false,
            cx,
        );
        let output_newlines = self.ui_select_control(
            p,
            "ui-select-OutputNewlines",
            newline_label(modal.output_newlines),
            p.metric(MetricsKey::SelectWidth),
            DropdownKind::OutputNewlines,
            false,
            cx,
        );
        vec![
            FormRow::new(t("connections_ui.serial_options.input_mode"))
                .width(p.metric(MetricsKey::SelectWidth))
                .control(input_mode)
                .render(p),
            FormRow::new(t("connections_ui.serial_options.input_newlines"))
                .width(p.metric(MetricsKey::SelectWidth))
                .control(input_newlines)
                .render(p),
            FormRow::new(t("connections_ui.serial_options.output_mode"))
                .width(p.metric(MetricsKey::SelectWidth))
                .control(output_mode)
                .render(p),
            FormRow::new(t("connections_ui.serial_options.output_newlines"))
                .width(p.metric(MetricsKey::SelectWidth))
                .control(output_newlines)
                .render(p),
        ]
    }

    pub(in crate::gpu_app) fn ui_serial_advanced_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let parity_label = t(modal.parity.label_key());
        let parity_select = self.ui_select_control(
            p,
            "ui-select-Parity",
            parity_label,
            p.metric(MetricsKey::SelectWidth),
            DropdownKind::Parity,
            false,
            cx,
        );
        vec![
            FormRow::new(t("connections_ui.serial_options.data_bits"))
                .width(p.metric(MetricsKey::SelectWidth))
                .control(self.ui_text_input(p, "modal.data_bits", false))
                .render(p),
            FormRow::new(t("connections_ui.serial_options.stop_bits"))
                .width(p.metric(MetricsKey::SelectWidth))
                .control(self.ui_text_input(p, "modal.stop_bits", false))
                .render(p),
            FormRow::new(t("connections_ui.serial_options.parity"))
                .width(p.metric(MetricsKey::SelectWidth))
                .control(parity_select)
                .render(p),
            FormRow::new(t("connections_ui.serial_options.rtscts"))
                .width(p.metric(MetricsKey::SelectWidth))
                .control(ui_toggle_modal(
                    p,
                    "ui-serial-rtscts",
                    modal.rtscts,
                    |m| {
                        m.rtscts = !m.rtscts;
                        if m.rtscts {
                            m.xon = false;
                        }
                    },
                    cx,
                ))
                .render(p),
            FormRow::new(t("connections_ui.serial_options.xon"))
                .width(p.metric(MetricsKey::SelectWidth))
                .control(ui_toggle_modal(
                    p,
                    "ui-serial-xon",
                    modal.xon,
                    |m| {
                        m.xon = !m.xon;
                        if m.xon {
                            m.rtscts = false;
                        }
                    },
                    cx,
                ))
                .render(p),
            FormRow::new(t("connections_ui.serial_options.xoff"))
                .width(p.metric(MetricsKey::SelectWidth))
                .control(ui_toggle_modal(
                    p,
                    "ui-serial-xoff",
                    modal.xoff,
                    |m| {
                        m.xoff = !m.xoff;
                    },
                    cx,
                ))
                .render(p),
            FormRow::new(t("connections_ui.serial_options.xany"))
                .width(p.metric(MetricsKey::SelectWidth))
                .control(ui_toggle_modal(
                    p,
                    "ui-serial-xany",
                    modal.xany,
                    |m| {
                        m.xany = !m.xany;
                    },
                    cx,
                ))
                .render(p),
            FormRow::new(t("connections_ui.serial_options.slow_feed"))
                .description(t("connections_ui.serial_options.slow_feed_desc"))
                .width(p.metric(MetricsKey::SelectWidth))
                .control(ui_toggle_modal(
                    p,
                    "ui-serial-slow-feed",
                    modal.slow_feed,
                    |m| {
                        m.slow_feed = !m.slow_feed;
                    },
                    cx,
                ))
                .render(p),
        ]
    }

    pub(in crate::gpu_app) fn ui_telnet_general_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = vec![
            modal_field(
                p,
                t("connections_ui.ssh_options.host"),
                self.ui_text_input(p, "modal.host", false),
            )
            .into_any_element(),
            modal_field(
                p,
                t("connections_ui.ssh_options.port"),
                self.ui_text_input(p, "modal.port", false),
            )
            .into_any_element(),
        ];
        rows.extend(self.ui_stream_processing_rows(modal, p, cx));
        rows
    }

    pub(in crate::gpu_app) fn ui_env_editor_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut rows = div().flex().flex_col().gap(p.metric_rem(MetricsKey::SpaceSm)).w_full();
        for (idx, _) in modal.env.iter().enumerate() {
            let key_field = format!("modal.env.{idx}.key");
            let value_field = format!("modal.env.{idx}.value");
            rows = rows.child(
                div()
                    .id(SharedString::from(format!("ui-env-row-{idx}")))
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .w_full()
                    .child(
                        div()
                            .w(rp(p.metric(MetricsKey::SpaceXl) * 4.0))
                            .flex_shrink_0()
                            .child(self.ui_text_input(p, &key_field, true)),
                    )
                    .child(
                        div()
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .text_color(p.text_muted)
                            .child(SharedString::from("=")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(gpui::rems(0.0))
                            .child(self.ui_text_input(p, &value_field, true)),
                    )
                    .child(icon_button(
                        p,
                        SharedString::from(format!("ui-env-del-{idx}")),
                        "trash",
                        IconButtonOptions {
                            outlined: true,
                            tooltip: Some(t("connections_ui.delete")),
                            aria_label: Some(t("connections_ui.delete")),
                            ..Default::default()
                        },
                        cx,
                        move |this, _window, cx| {
                            if let Some(m) = this.connections_ui.modal.as_mut() {
                                if idx < m.env.len() {
                                    m.env.remove(idx);
                                }
                            }
                            this.connections_ui.sync_inputs = true;
                            cx.notify();
                        },
                    )),
            );
        }
        let add_row = div()
            .flex()
            .items_center()
            .justify_between()
            .w_full()
            .pt(p.metric_rem(MetricsKey::SpaceSm))
            .child(div().flex().child(secondary_button(
                p,
                "ui-env-add",
                t("connections_ui.local.add"),
                Some("plus"),
                cx,
                |this, _, cx| {
                    if let Some(m) = this.connections_ui.modal.as_mut() {
                        m.env.push((String::new(), String::new()));
                    }
                    this.connections_ui.sync_inputs = true;
                    cx.notify();
                },
            )))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceXs))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("connections_ui.local.substitutions")))
                    .child(SharedString::from(t("connections_ui.local.example")))
                    .child(
                        div()
                            .text_color(p.text_muted)
                            .child(SharedString::from(t("connections_ui.local.extend_path"))),
                    ),
            );
        rows.child(add_row).into_any_element()
    }

    pub(in crate::gpu_app) fn ui_local_general_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        if !modal.local_argv_mode {
            let prefix = icon_button(
                p,
                "ui-local-switch-argv",
                "caret-right",
                IconButtonOptions {
                    outlined: true,
                    aria_label: Some("argv".to_string()),
                    ..Default::default()
                },
                cx,
                |this, _window, cx| {
                    this.ui_collect_inputs_into_modal(cx);
                    if let Some(m) = this.connections_ui.modal.as_mut() {
                        let tokens = split_command_line(m.local_command.trim());
                        if !tokens.is_empty() {
                            m.local_program = tokens[0].clone();
                            m.local_args = tokens[1..].to_vec();
                        }
                        m.local_argv_mode = true;
                    }
                    this.connections_ui.sync_inputs = true;
                    cx.notify();
                },
            );
            rows.push(
                modal_field(
                    p,
                    t("connections_ui.local.command_line"),
                    div()
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .w_full()
                        .child(prefix)
                        .child(
                            div()
                                .flex_1()
                                .min_w(gpui::rems(0.0))
                                .child(self.ui_text_input(p, "modal.local_command", true)),
                        ),
                )
                .into_any_element(),
            );
        } else {
            let prefix = icon_button(
                p,
                "ui-local-switch-command",
                "caret-down",
                IconButtonOptions {
                    outlined: true,
                    aria_label: Some("command".to_string()),
                    ..Default::default()
                },
                cx,
                |this, _window, cx| {
                    this.ui_collect_inputs_into_modal(cx);
                    if let Some(m) = this.connections_ui.modal.as_mut() {
                        m.local_command = join_command_line(&m.local_program, &m.local_args);
                        m.local_argv_mode = false;
                    }
                    this.connections_ui.sync_inputs = true;
                    cx.notify();
                },
            );
            rows.push(
                modal_field(
                    p,
                    t("connections_ui.local.program"),
                    div()
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .w_full()
                        .child(prefix)
                        .child(
                            div()
                                .flex_1()
                                .min_w(gpui::rems(0.0))
                                .child(self.ui_text_input(p, "modal.local_program", true)),
                        ),
                )
                .into_any_element(),
            );
            let mut args_col = div()
                .flex()
                .flex_col()
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .w_full()
                .child(field_label(t("connections_ui.local.arguments"), p));
            for (idx, _) in modal.local_args.iter().enumerate() {
                let key = format!("modal.local_arg.{idx}");
                args_col = args_col.child(
                    div()
                        .id(SharedString::from(format!("ui-local-arg-{idx}")))
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .w_full()
                        .child(
                            div()
                                .flex_1()
                                .min_w(gpui::rems(0.0))
                                .child(self.ui_text_input(p, &key, true)),
                        )
                        .child(icon_button(
                            p,
                            SharedString::from(format!("ui-local-arg-del-{idx}")),
                            "trash",
                            IconButtonOptions {
                                outlined: true,
                                aria_label: Some(t("connections_ui.delete")),
                                ..Default::default()
                            },
                            cx,
                            move |this, _window, cx| {
                                if let Some(m) = this.connections_ui.modal.as_mut() {
                                    if idx < m.local_args.len() {
                                        m.local_args.remove(idx);
                                    }
                                }
                                this.connections_ui.sync_inputs = true;
                                cx.notify();
                            },
                        )),
                );
            }
            args_col = args_col.child(div().flex().child(secondary_button(
                p,
                "ui-local-arg-add",
                t("connections_ui.local.add"),
                Some("plus"),
                cx,
                |this, _, cx| {
                    if let Some(m) = this.connections_ui.modal.as_mut() {
                        m.local_args.push(String::new());
                    }
                    this.connections_ui.sync_inputs = true;
                    cx.notify();
                },
            )));
            rows.push(args_col.into_any_element());
        }
        rows.push(
            FormRow::new(t("connections_ui.local.run_as_admin"))
                .width(p.metric(MetricsKey::SelectWidth))
                .control(ui_toggle_modal(
                    p,
                    "ui-local-run-admin",
                    modal.run_as_admin,
                    |m| {
                        m.run_as_admin = !m.run_as_admin;
                    },
                    cx,
                ))
                .render(p),
        );
        let cwd_input = div()
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w(gpui::rems(0.0))
                    .child(self.ui_text_input(p, "modal.cwd", false)),
            )
            .child(icon_button(
                p,
                "ui-local-cwd-browse",
                super::super::icons::FOLDER_CHOOSE_ICON,
                IconButtonOptions {
                    outlined: true,
                    tooltip: Some(t("connections_ui.local.browse")),
                    aria_label: Some(t("connections_ui.local.browse")),
                    ..Default::default()
                },
                cx,
                |this, _window, cx| this.ui_choose_modal_cwd(cx),
            ));
        rows.push(
            modal_field(p, t("connections_ui.local.cwd"), cwd_input).into_any_element(),
        );
        let env_control = self.ui_env_editor_real(modal, p, cx);
        rows.push(modal_field(p, t("connections_ui.local.env"), env_control).into_any_element());
        rows
    }

    pub(in crate::gpu_app) fn ui_choose_modal_cwd(&mut self, cx: &mut Context<Self>) {
        self.ui_collect_inputs_into_modal(cx);
        let options = PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(SharedString::from(t("connections_ui.local.cwd_placeholder"))),
        };
        let receiver = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let dir = dir.to_string_lossy().to_string();
            let _ = this.update(cx, |this, cx| {
                if let Some(modal) = this.connections_ui.modal.as_mut() {
                    modal.cwd = dir;
                }
                this.connections_ui.sync_inputs = true;
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::gpu_app) fn ui_wsl_general_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let shell_label = if modal.wsl_shell.trim().is_empty() {
            t("connections_ui.wsl.shell_auto")
        } else if modal.wsl_shell == "auto" {
            t("connections_ui.wsl.shell_auto")
        } else {
            modal.wsl_shell.clone()
        };
        let shell_control = self.ui_select_control(
            p,
            "ui-select-WslShell",
            shell_label,
            p.metric(MetricsKey::SelectWidth),
            DropdownKind::WslShell,
            false,
            cx,
        );
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(
            modal_field(
                p,
                t("connections_ui.wsl.distro"),
                self.ui_text_input(p, "modal.wsl_distro", false),
            )
            .into_any_element(),
        );
        rows.push(
            modal_field(
                p,
                t("connections_ui.wsl.username"),
                self.ui_text_input(p, "modal.wsl_user", false),
            )
            .into_any_element(),
        );
        rows.push(
            modal_field(p, t("connections_ui.wsl.shell_preset"), shell_control).into_any_element(),
        );
        rows.push(
            modal_field(
                p,
                t("connections_ui.wsl.shell_program"),
                self.ui_text_input(p, "modal.wsl_program", true),
            )
            .into_any_element(),
        );
        rows.push(
            modal_field(
                p,
                t("connections_ui.wsl.shell_args"),
                self.ui_text_input(p, "modal.wsl_args", true),
            )
            .into_any_element(),
        );
        rows.push(
            modal_field(
                p,
                t("connections_ui.wsl.cwd"),
                self.ui_text_input(p, "modal.cwd", false),
            )
            .into_any_element(),
        );
        let env_control = self.ui_env_editor_real(modal, p, cx);
        rows.push(modal_field(p, t("connections_ui.wsl.env"), env_control).into_any_element());
        rows
    }
}
