//! Settings view rendering — config.

use super::*;

impl GuiApp {
    pub(super) fn render_settings_config_sync(&mut self, p: &Palette, _cx: &mut Context<Self>) -> AnyElement {
        // Config sync has no backend yet: keep the info card only. The config
        // folder entry lives in the About page and config-file page.
        PageShell::new(t("settings.nav.config_sync"))
            .child(info_card(
                p,
                "cloud",
                t("settings.config_sync.title"),
                t("settings.config_sync.desc"),
                None,
            ))
            .render(p)
    }

    // ------------------------------------------------------------------
    // Raw config file
    // ------------------------------------------------------------------

}
impl GuiApp {
    pub(super) fn render_settings_config_file(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let text = self.settings_ui.config_text.clone();
        let valid = crate::settings_config::config_text_is_valid(&text);
        let config_input = self.settings_ui.config_input.clone();
        let diagnostics: Vec<(String, String)> = self
            .settings_ui
            .diagnostics
            .iter()
            .filter(|d| d.severity == "error" || d.severity == "warning")
            .map(|d| (d.severity.clone(), d.message.clone()))
            .collect();

        // The editor fills the remaining window height directly: header,
        // status/footer and diagnostics are fixed, the YAML box takes the rest.
        let editor_box = div()
            .id("settings-config-editor")
            .flex()
            .flex_col()
            .flex_1()
            .w_full()
            .min_w(rp(0.0))
            .min_h(rp(0.0))
            .rounded(p.metric_rem(MetricsKey::RadiusSm))
            .bg(p.bg_card)
            .border(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(if valid { p.border_default } else { p.danger })
            .p(p.metric_rem(MetricsKey::InputPaddingX))
            .overflow_hidden()
            .font_family(mono_font())
            .text_size(p.text_metric(MetricsKey::TextDesc))
            .text_color(p.text_primary)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(rp(0.0))
                    .items_start()
                    .children(config_input.map(|input| super::super::util::textarea_widget(&input))),
            );

        let save_button = if valid {
            primary_button(
                p,
                "settings-config-save",
                t("settings.config_file.save"),
                Some("check"),
                self.settings_ui.save_status != SaveStatus::Saving,
                cx,
                |this, _window, cx| this.save_config_text(cx),
            )
        } else {
            primary_button(
                p,
                "settings-config-save",
                t("settings.config_file.invalid_syntax"),
                Some("alert"),
                false,
                cx,
                |_, _, _| {},
            )
        };
        let folder_field = OpenFolderField::new(
            "settings-config-open-folder",
            dotterm_paths::profiles_dir().to_string_lossy().to_string(),
            "",
            t("settings.config_file.show_folder"),
        )
        .render(p, cx, |this, cx| this.open_profiles_folder(cx));

        let mut diagnostic_rows: Vec<AnyElement> = Vec::new();
        for (severity, message) in diagnostics {
            let color = if severity == "warning" { p.warning } else { p.danger };
            diagnostic_rows.push(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(color)
                    .child(SharedString::from(message))
                    .into_any_element(),
            );
        }

        div()
            .flex()
            .flex_col()
            .flex_1()
            .w_full()
            .h_full()
            .min_w(rp(0.0))
            .min_h(rp(0.0))
            .items_center()
            .px(p.metric_rem(MetricsKey::SpaceXl))
            .pt(p.metric_rem(MetricsKey::SpaceXl))
            .pb(p.metric_rem(MetricsKey::SpaceXl))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .w_full()
                    .max_w(p.metric_rem(MetricsKey::ContentMaxWidth))
                    .min_w(rp(0.0))
                    .min_h(rp(0.0))
                    .child(page_title(&t("settings.nav.config_file"), p))
                    .child(editor_box)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(p.metric_rem(MetricsKey::SpaceSm))
                            .w_full()
                            .mt(p.metric_rem(MetricsKey::SpaceMd))
                            .flex_shrink_0()
                            .child(div().flex_1().min_w(rp(0.0)).child(folder_field))
                            .child(save_button),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(p.metric_rem(MetricsKey::SpaceXs))
                            .w_full()
                            .mt(p.metric_rem(MetricsKey::SpaceSm))
                            .flex_shrink_0()
                            .children(diagnostic_rows),
                    ),
            )
            .into_any_element()
    }

    // ------------------------------------------------------------------
    // Anchored dropdown overlay (language / right click)
    // ------------------------------------------------------------------

}

