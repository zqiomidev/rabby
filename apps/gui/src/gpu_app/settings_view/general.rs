//! Settings view rendering — general.

use super::*;

impl GuiApp {
    pub(super) fn render_settings_general(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let locale_label = match self.settings.locale.as_deref() {
            None => t("settings.language.auto"),
            Some(locale) => match crate::i18n::normalize_locale(locale) {
                Some("en-US") => "English".to_string(),
                _ => "中文（简体）".to_string(),
            },
        };
        let language_open = self
            .settings_ui
            .dropdown
            .is_some_and(|dd| dd.kind == SettingsDropdownKind::Language);
        let language_select = self.select_dropdown(
            p,
            "settings-language",
            locale_label,
            SettingsDropdownKind::Language,
            language_open,
            false,
            cx,
        );
        let language_row = FormRow::new(t("settings.language.title"))
            .description(t("settings.language.description"))
            .width(p.metric(MetricsKey::SelectWidth))
            .control(language_select)
            .render(p);

        let shell_integration_row = if crate::shell_integration::is_supported() {
            let installed = self.shell_integration_installed;
            let toggle = toggle_switch(
                "settings-shell-integration",
                p,
                installed,
                cx,
                move |this, cx| this.set_shell_integration(!installed, cx),
            );
            Some(
                FormRow::new(t("settings.shell_integration"))
                    .description(t("settings.shell_integration_desc"))
                    .control(toggle)
                    .render(p),
            )
        } else {
            None
        };

        let ui_font_error = self.settings_field_error("ui_font");
        let ui_size_error = self.settings_field_error("ui_size");
        let open_kind = self.settings_ui.dropdown.map(|dd| dd.kind);

        let density_select = self.select_dropdown(
            p,
            "settings-window-density",
            density_label(self.density),
            SettingsDropdownKind::Density,
            open_kind == Some(SettingsDropdownKind::Density),
            false,
            cx,
        );
        let density_row = FormRow::new(t("settings.window.density"))
            .description(t("settings.window.density_desc"))
            .width(p.metric(MetricsKey::SelectWidth))
            .control(density_select)
            .render(p);

        let ui_font_select = self.select_dropdown(
            p,
            "settings-window-ui-font",
            ui_font_label(&self.settings.ui_font),
            SettingsDropdownKind::UiFont,
            open_kind == Some(SettingsDropdownKind::UiFont),
            false,
            cx,
        );
        let ui_font_row = FormRow::new(t("settings.window.ui_font"))
            .description(t("settings.window.ui_font_desc"))
            .width(p.metric(MetricsKey::SelectWidth))
            .control(ui_font_select)
            .errors(ui_font_error.map(|msg| vec![(msg, true)]).unwrap_or_default())
            .render(p);

        let ui_size_select = self.select_dropdown(
            p,
            "settings-window-ui-size",
            pixel_label(self.settings.ui_size),
            SettingsDropdownKind::UiSize,
            open_kind == Some(SettingsDropdownKind::UiSize),
            false,
            cx,
        );
        let ui_size_row = FormRow::new(t("settings.window.ui_size"))
            .description(t("settings.window.ui_size_desc"))
            .width(p.metric(MetricsKey::SelectWidth))
            .control(ui_size_select)
            .errors(ui_size_error.map(|msg| vec![(msg, true)]).unwrap_or_default())
            .render(p);

        let ui_scale = self.ui_scale.clamp(1.0, 1.5);
        let ui_scale_select = self.select_dropdown(
            p,
            "settings-window-ui-scale",
            ui_scale_label(ui_scale),
            SettingsDropdownKind::UiScale,
            open_kind == Some(SettingsDropdownKind::UiScale),
            false,
            cx,
        );
        let ui_scale_row = FormRow::new(t("settings.window.ui_scale"))
            .description(t("settings.window.ui_scale_desc"))
            .width(p.metric(MetricsKey::SelectWidth))
            .control(ui_scale_select)
            .render(p);

        let restore = self.settings.restore_layout;
        let restore_row = FormRow::new(t("settings.window.restore_layout"))
            .description(t("settings.window.restore_layout_desc"))
            .control(toggle_switch(
                "settings-window-restore-layout",
                p,
                restore,
                cx,
                move |this, cx| this.set_restore_layout(!restore, cx),
            ))
            .render(p);

        let mut integration_rows = vec![language_row];
        if let Some(row) = shell_integration_row {
            integration_rows.push(row);
        }
        PageShell::new(t("settings.nav.general"))
            .child(section_card(
                p,
                Some(&t("settings.general.section.integration")),
                integration_rows,
            ))
            .child(section_card(
                p,
                Some(&t("settings.general.section.appearance")),
                vec![density_row, ui_font_row, ui_size_row, ui_scale_row],
            ))
            .child(section_card(
                p,
                Some(&t("settings.general.section.window")),
                vec![restore_row],
            ))
            .render(p)
    }

    // ------------------------------------------------------------------
    // Appearance
    // ------------------------------------------------------------------

}

