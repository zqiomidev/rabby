//! Settings view rendering — plugins.

use super::*;

impl GuiApp {
    pub(super) fn render_settings_plugins(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let plugins = self.plugins.clone();
        let folder_field = OpenFolderField::new(
            "settings-plugins-folder",
            dotterm_paths::plugins_dir().to_string_lossy().to_string(),
            "",
            t("settings.plugins.folder"),
        )
        .width(p.metric(MetricsKey::ControlWidth))
        .render(p, cx, |this, cx| this.open_plugins_folder(cx));

        let mut installed_rows: Vec<AnyElement> = Vec::new();
        for plugin in &plugins {
            let plugin_id = plugin.id.clone();
            let toggle_id = plugin_id.clone();
            let enabled = plugin.enabled;
            let valid = plugin.valid;
            let state_label = if !valid {
                t("settings.plugins.state.invalid")
            } else if enabled {
                t("settings.plugins.state.enabled")
            } else {
                t("settings.plugins.state.disabled")
            };
            let state_color = if !valid {
                p.danger
            } else if enabled {
                p.success
            } else {
                p.text_muted
            };
            let kind_label = if plugin.kind == dotterm_protocol::PluginKind::Wasm {
                t("settings.plugins.kind.wasm")
            } else {
                t("settings.plugins.kind.external")
            };
            let diagnostics: Vec<(String, bool)> = plugin
                .diagnostics
                .iter()
                .filter(|diag| diag.severity == "error" || diag.severity == "warning")
                .map(|diag| {
                    let severity = if diag.severity == "error" {
                        t("settings.plugins.diagnostic.error")
                    } else {
                        t("settings.plugins.diagnostic.warning")
                    };
                    (
                        format!("{severity}  {}: {}", diag.code, diag.message),
                        diag.severity == "error",
                    )
                })
                .collect();
            let toggle = toggle_switch(
                SharedString::from(format!("settings-plugin-toggle-{}", plugin_id)),
                p,
                enabled,
                cx,
                move |this, cx| this.set_plugin_enabled(&toggle_id, !enabled, cx),
            );

            let mut info = div()
                .flex()
                .flex_col()
                .gap(p.metric_rem(MetricsKey::SpaceXxs))
                .flex_1()
                .min_w(rp(0.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .child(
                            div()
                                .text_size(p.text_metric(MetricsKey::TextBody))
                                .line_height(p.text_metric(MetricsKey::LineHeightBody))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(SharedString::from(plugin.name.clone())),
                        )
                        .child(
                            div()
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                                .text_color(p.text_muted)
                                .child(SharedString::from(plugin.version.clone())),
                        )
                        .child(
                            div()
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                                .text_color(p.text_secondary)
                                .child(SharedString::from(kind_label)),
                        ),
                )
                .children(plugin.description.clone().map(|desc| {
                    div()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                        .text_color(p.text_muted)
                        .child(SharedString::from(desc))
                }));
            for (message, is_error) in diagnostics {
                info = info.child(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                        .text_color(if is_error { p.danger } else { p.warning })
                        .child(SharedString::from(message)),
                );
            }
            if let Some(error) = plugin.last_error.clone() {
                info = info.child(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                        .text_color(p.danger)
                        .child(SharedString::from(t_args(
                            "settings.plugins.last_error",
                            &[("message", error)],
                        ))),
                );
            }

            let row = div()
                .flex()
                .items_start()
                .gap(p.metric_rem(MetricsKey::SpaceMd))
                .w_full()
                .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                .py(p.metric_rem(MetricsKey::SpaceSm))
                .rounded(p.metric_rem(MetricsKey::RadiusLg))
                .bg(p.bg_card)
                .border(p.metric_rem(MetricsKey::BorderWidth))
                .border_color(p.border_subtle)
                .child(ui_icon_nav("puzzle", p, p.text_secondary))
                .child(info)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .flex_shrink_0()
                        .child(toggle)
                        .child(
                            div()
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                                .text_color(state_color)
                                .child(SharedString::from(state_label)),
                        ),
                );
            installed_rows.push(row.into_any_element());
        }
        if installed_rows.is_empty() {
            installed_rows.push(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w_full()
                    .py(p.metric_rem(MetricsKey::SpaceMd))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("settings.plugins.empty")))
                    .into_any_element(),
            );
        }
        let plugin_rows = div()
            .id("settings-plugins-installed-list")
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .min_h(p.metric_rem(MetricsKey::RowMinHeight))
            .p(p.metric_rem(MetricsKey::ListCardPadding))
            .rounded(p.metric_rem(MetricsKey::RadiusLg))
            .bg(p.bg_canvas)
            .border(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_default)
            .children(installed_rows)
            .into_any_element();

        let memory_error = self.settings_field_error("wasm_memory");
        let fuel_error = self.settings_field_error("wasm_fuel");
        let timeout_error = self.settings_field_error("wasm_timeout");
        let numeric_width = p.metric(MetricsKey::ControlWidthNumeric);
        let memory_row = FormRow::new(t("settings.plugins.wasm.memory"))
            .description(t("settings.plugins.wasm.memory_desc"))
            .width(numeric_width)
            .control(text_input_control(
                p,
                self.settings_input(SettingsField::WasmDefaultMemory),
                numeric_width,
                memory_error,
            ))
            .render(p);
        let fuel_row = FormRow::new(t("settings.plugins.wasm.fuel"))
            .description(t("settings.plugins.wasm.fuel_desc"))
            .width(numeric_width)
            .control(text_input_control(
                p,
                self.settings_input(SettingsField::WasmDefaultFuel),
                numeric_width,
                fuel_error,
            ))
            .render(p);
        let timeout_row = FormRow::new(t("settings.plugins.wasm.timeout"))
            .description(t("settings.plugins.wasm.timeout_desc"))
            .width(numeric_width)
            .control(text_input_control(
                p,
                self.settings_input(SettingsField::WasmDefaultTimeout),
                numeric_width,
                timeout_error,
            ))
            .render(p);
        let wasm_section = section_card(
            p,
            Some(&t("settings.plugins.wasm.title")),
            vec![memory_row, fuel_row, timeout_row],
        );
        let installed_section = div()
            .flex()
            .flex_col()
            .w_full()
            .mb(p.metric_rem(MetricsKey::CardGap))
            .child(section_header_row(
                p,
                t("settings.plugins.installed"),
                None,
            ))
            .child(plugin_rows)
            .into_any_element();

        PageShell::new(t("settings.nav.plugins"))
            .action(folder_field)
            .child(wasm_section)
            .child(installed_section)
            .render(p)
    }

}

