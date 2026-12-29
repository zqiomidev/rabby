//! Settings view rendering — general (basic startup/system + About & Help tab).

use super::*;

impl GuiApp {
    pub(super) fn render_settings_general(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let active_tab = self.settings_ui.general_tab;
        let tabs = tab_strip(
            p,
            GeneralTab::ALL
                .into_iter()
                .map(|tab| {
                    TabStripItem::new(
                        format!("settings-general-tab-{}", tab.id()),
                        t(tab.title_key()),
                        active_tab == tab,
                        move |this, window, cx| this.set_general_tab(tab, window, cx),
                    )
                })
                .collect(),
            cx,
        );
        let body = match active_tab {
            GeneralTab::Basic => self.render_general_basic_tab(p, cx),
            GeneralTab::About => self.render_settings_about(p, cx),
        };
        PageShell::new(t("settings.nav.general"))
            .child(div().mb(p.metric_rem(MetricsKey::SpaceLg)).child(tabs))
            .child(body)
            .render(p)
    }

    /// General → Basic: language, Windows shell/autostart integration, startup
    /// session restore and the destructive "restore default settings" action.
    pub(super) fn render_general_basic_tab(
        &mut self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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

        let mut integration_rows = vec![language_row];
        if crate::tray::is_supported() {
            let close_behavior = self.close_behavior;
            let close_open = self
                .settings_ui
                .dropdown
                .is_some_and(|dd| dd.kind == SettingsDropdownKind::CloseBehavior);
            let close_select = self.select_dropdown(
                p,
                "settings-general-close-behavior",
                close_behavior_label(close_behavior),
                SettingsDropdownKind::CloseBehavior,
                close_open,
                false,
                cx,
            );
            integration_rows.push(
                FormRow::new(t("settings.general.close_behavior"))
                    .description(t("settings.general.close_behavior_desc"))
                    .width(p.metric(MetricsKey::SelectWidth))
                    .control(close_select)
                    .render(p),
            );
        }
        let exit_daemon = self.exit_daemon_on_gui_close;
        integration_rows.push(
            FormRow::new(t("settings.general.exit_daemon_on_gui_close"))
                .description(t("settings.general.exit_daemon_on_gui_close_desc"))
                .control(toggle_switch(
                    "settings-general-exit-daemon",
                    p,
                    exit_daemon,
                    cx,
                    move |this, cx| this.set_exit_daemon_on_gui_close(!exit_daemon, cx),
                ))
                .render(p),
        );
        if crate::shell_integration::is_supported() {
            let installed = self.shell_integration_installed;
            integration_rows.push(
                FormRow::new(t("settings.shell_integration"))
                    .description(t("settings.shell_integration_desc"))
                    .control(toggle_switch(
                        "settings-shell-integration",
                        p,
                        installed,
                        cx,
                        move |this, cx| this.set_shell_integration(!installed, cx),
                    ))
                    .render(p),
            );
            let autostart = self.autostart_enabled;
            integration_rows.push(
                FormRow::new(t("settings.general.autostart"))
                    .description(t("settings.general.autostart_desc"))
                    .control(toggle_switch(
                        "settings-general-autostart",
                        p,
                        autostart,
                        cx,
                        move |this, cx| this.set_autostart(!autostart, cx),
                    ))
                    .render(p),
            );
        }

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
        let restore_sessions = self.settings.restore_sessions;
        let restore_sessions_row = FormRow::new(t("settings.general.restore_sessions"))
            .description(t("settings.general.restore_sessions_desc"))
            .control(toggle_switch(
                "settings-general-restore-sessions",
                p,
                restore_sessions,
                cx,
                move |this, cx| this.set_restore_sessions(!restore_sessions, cx),
            ))
            .render(p);

        let reset_button = danger_button(
            p,
            "settings-general-reset",
            t("settings.general.reset_defaults"),
            cx,
            |this, _window, cx| this.open_reset_defaults_dialog(cx),
        );
        let reset_row = FormRow::new(t("settings.general.reset_defaults"))
            .description(t("settings.general.reset_defaults_desc"))
            .control(reset_button)
            .render(p);

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(section_card(
                p,
                Some(&t("settings.general.section.integration")),
                integration_rows,
            ))
            .child(section_card(
                p,
                Some(&t("settings.general.section.startup")),
                vec![restore_row, restore_sessions_row],
            ))
            .child(section_card(
                p,
                Some(&t("settings.general.section.reset")),
                vec![reset_row],
            ))
            .into_any_element()
    }
}

impl GuiApp {
    /// Confirmation dialog for "restore default settings". Shared `Dialog`
    /// with fixed header/footer and scrollable body; explicitly enumerates
    /// what is reset and what is preserved.
    pub(in crate::gpu_app) fn render_reset_defaults_dialog(
        &mut self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (vw, vh) = self.viewport;
        let body = div()
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextBody))
                    .line_height(p.text_metric(MetricsKey::LineHeightBody))
                    .text_color(p.text_primary)
                    .child(SharedString::from(t("settings.general.reset_dialog_desc"))),
            )
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(t("settings.general.reset_dialog_keep"))),
            );
        let cancel = secondary_button(
            p,
            "settings-general-reset-cancel",
            t("common.cancel"),
            None,
            cx,
            |this, _window, cx| this.cancel_reset_defaults(cx),
        );
        let confirm = danger_button(
            p,
            "settings-general-reset-confirm",
            t("settings.general.reset_defaults"),
            cx,
            |this, _window, cx| this.confirm_reset_defaults(cx),
        );
        Dialog::new("settings-general-reset-dialog")
            .title(t("settings.general.reset_defaults"))
            .width(DialogWidth::Medium)
            .body(body)
            .footer_items([cancel, confirm])
            .on_close(|this, _window, cx| this.cancel_reset_defaults(cx))
            .render(p, vw, vh, cx)
    }
}
