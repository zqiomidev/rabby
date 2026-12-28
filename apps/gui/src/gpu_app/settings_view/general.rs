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
        // Window/UI appearance controls live in Appearance → Interface; the
        // General page keeps language, shell integration and layout restore.
        PageShell::new(t("settings.nav.general"))
            .child(section_card(
                p,
                Some(&t("settings.general.section.integration")),
                integration_rows,
            ))
            .child(section_card(
                p,
                Some(&t("settings.general.section.window")),
                vec![restore_row],
            ))
            .render(p)
    }
}
