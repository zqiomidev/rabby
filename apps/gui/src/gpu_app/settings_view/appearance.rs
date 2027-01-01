//! Settings view rendering — appearance.

use super::*;

/// Appearance → Terminal renders the preview card pinned below the tab strip
/// while the three settings cards scroll independently in the remaining area.
struct TerminalTabParts {
    preview: AnyElement,
    controls: AnyElement,
}

impl GuiApp {
    pub(super) fn render_settings_appearance(
        &mut self,
        window: &mut Window,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active_tab = self.settings_ui.appearance_tab;
        let tabs = div().mb(p.metric_rem(MetricsKey::SpaceLg)).child(tab_strip(
            p,
            AppearanceTab::ALL
                .into_iter()
                .map(|tab| {
                    TabStripItem::new(
                        format!("settings-appearance-tab-{}", tab.id()),
                        t(tab.title_key()),
                        active_tab == tab,
                        move |this, window, cx| this.set_appearance_tab(tab, window, cx),
                    )
                })
                .collect(),
            cx,
        ));
        let mut shell = PageShell::new(t("settings.nav.appearance"));
        if active_tab == AppearanceTab::Colors {
            shell = shell.action(secondary_button(
                p,
                "settings-theme-import",
                t("settings.appearance.theme_import.button"),
                Some(crate::gpu_app::icons::IMPORT_ICON),
                cx,
                |this, window, cx| this.choose_theme_import_file(window, cx),
            ));
        }
        if active_tab == AppearanceTab::Terminal {
            let parts = self.render_appearance_terminal_tab(window, p, cx);
            return shell
                .pinned(tabs)
                .pinned(parts.preview)
                .child(parts.controls)
                .render(p);
        }
        let body = match active_tab {
            AppearanceTab::Interface => self.render_appearance_interface_tab(p, cx),
            AppearanceTab::Terminal => unreachable!("handled above"),
            AppearanceTab::Colors => self.render_color_scheme_tab(window, p, cx),
        };
        shell.child(tabs).child(body).render(p)
    }
}

impl GuiApp {
    /// Appearance → Interface: window/UI chrome settings moved from General.
    pub(super) fn render_appearance_interface_tab(
        &mut self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui_font_error = self.settings_field_error("ui_font");
        let ui_size_error = self.settings_field_error("ui_size");
        let open_kind = self.settings_ui.dropdown.map(|dd| dd.kind);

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

        let show_fps = self.show_fps;
        let show_fps_row = FormRow::new(t("settings.appearance.show_fps"))
            .description(t("settings.appearance.show_fps_desc"))
            .control(toggle_switch(
                "settings-appearance-show-fps",
                p,
                show_fps,
                cx,
                move |this, cx| this.set_show_fps(!show_fps, cx),
            ))
            .render(p);

        let show_tab_icons = self.show_tab_icons;
        let show_tab_icons_row = FormRow::new(t("settings.appearance.show_tab_icons"))
            .description(t("settings.appearance.show_tab_icons_desc"))
            .control(toggle_switch(
                "settings-appearance-show-tab-icons",
                p,
                show_tab_icons,
                cx,
                move |this, cx| this.set_show_tab_icons(!show_tab_icons, cx),
            ))
            .render(p);

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(section_card(
                p,
                Some(&t("settings.appearance.section.interface")),
                vec![
                    ui_font_row,
                    ui_size_row,
                    ui_scale_row,
                    density_row,
                    show_fps_row,
                    show_tab_icons_row,
                ],
            ))
            .into_any_element()
    }

    /// Appearance → Terminal: terminal font, style, cursor and live preview.
    fn render_appearance_terminal_tab(
        &mut self,
        window: &mut Window,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> TerminalTabParts {
        let font_error = self.settings_field_error("font_family");
        let size_error = self.settings_field_error("font_size");
        let line_error = self.settings_field_error("line_height");

        let open_kind = self.settings_ui.dropdown.map(|dd| dd.kind);
        let font_label = self.settings.mono_font.clone();
        let size_label = pixel_label(self.settings.mono_size);
        let line_label = format_float(self.settings.line_height);

        let font_select = self.select_dropdown(
            p,
            "settings-appearance-font",
            font_label,
            SettingsDropdownKind::FontFamily,
            open_kind == Some(SettingsDropdownKind::FontFamily),
            false,
            cx,
        );
        let font_row = FormRow::new(t("settings.appearance.font"))
            .width(p.metric(MetricsKey::SelectWidth))
            .control(font_select)
            .errors(font_error.map(|msg| vec![(msg, true)]).unwrap_or_default())
            .render(p);

        let size_select = self.select_dropdown(
            p,
            "settings-appearance-font-size",
            size_label,
            SettingsDropdownKind::FontSize,
            open_kind == Some(SettingsDropdownKind::FontSize),
            false,
            cx,
        );
        let size_row = FormRow::new(t("settings.appearance.font_size"))
            .width(p.metric(MetricsKey::SelectWidth))
            .control(size_select)
            .errors(size_error.map(|msg| vec![(msg, true)]).unwrap_or_default())
            .render(p);

        let line_select = self.select_dropdown(
            p,
            "settings-appearance-line-height",
            line_label,
            SettingsDropdownKind::LineHeight,
            open_kind == Some(SettingsDropdownKind::LineHeight),
            false,
            cx,
        );
        let line_row = FormRow::new(t("settings.appearance.line_height"))
            .description(t("settings.appearance.line_height_desc"))
            .width(p.metric(MetricsKey::SelectWidth))
            .control(line_select)
            .errors(line_error.map(|msg| vec![(msg, true)]).unwrap_or_default())
            .render(p);

        let ligatures = self.settings.ligatures;
        let ligature_row = FormRow::new(t("settings.appearance.ligatures"))
            .control(toggle_switch(
                "settings-appearance-ligatures",
                p,
                ligatures,
                cx,
                move |this, cx| this.set_font_ligatures(!ligatures, cx),
            ))
            .render(p);

        let weight_label = self.settings.font_weight.clamp(100, 900).to_string();
        let weight_select = self.select_dropdown(
            p,
            "settings-appearance-font-weight",
            weight_label,
            SettingsDropdownKind::FontWeight,
            open_kind == Some(SettingsDropdownKind::FontWeight),
            false,
            cx,
        );
        let weight_row = FormRow::new(t("settings.appearance.font_weight"))
            .width(p.metric(MetricsKey::SelectWidth))
            .control(weight_select)
            .render(p);

        let bold_weight_label = self.settings.font_weight_bold.clamp(100, 900).to_string();
        let bold_weight_select = self.select_dropdown(
            p,
            "settings-appearance-font-weight-bold",
            bold_weight_label,
            SettingsDropdownKind::FontWeightBold,
            open_kind == Some(SettingsDropdownKind::FontWeightBold),
            false,
            cx,
        );
        let bold_weight_row = FormRow::new(t("settings.appearance.font_weight_bold"))
            .width(p.metric(MetricsKey::SelectWidth))
            .control(bold_weight_select)
            .render(p);

        let cursor_shape = self.terminal_ui.cursor_shape;
        let cursor_shape_select = self.select_dropdown(
            p,
            "settings-appearance-cursor-shape",
            cursor_shape_label(cursor_shape),
            SettingsDropdownKind::CursorShape,
            open_kind == Some(SettingsDropdownKind::CursorShape),
            false,
            cx,
        );
        let cursor_shape_row = FormRow::new(t("settings.appearance.cursor_shape"))
            .width(p.metric(MetricsKey::SelectWidth))
            .control(cursor_shape_select)
            .render(p);

        let cursor_blink = self.terminal_ui.cursor_blink;
        let cursor_blink_row = FormRow::new(t("settings.appearance.cursor_blink"))
            .control(toggle_switch(
                "settings-appearance-cursor-blink",
                p,
                cursor_blink,
                cx,
                move |this, cx| this.set_terminal_cursor_blink(!cursor_blink, cx),
            ))
            .render(p);

        let preview = {
            let appearance = self.active_appearance();
            render_font_preview(
                &self.settings,
                appearance.as_ref(),
                cursor_shape,
                cursor_blink,
                self.cursor_blink_visible,
                &self.theme,
                window,
                p,
            )
        };
        let preview_card = section_card(
            p,
            Some(&t("settings.appearance.preview")),
            vec![preview],
        );
        let controls = div()
            .flex()
            .flex_col()
            .w_full()
            .child(section_card(
                p,
                Some(&t("settings.appearance.section.terminal_font")),
                vec![font_row, size_row, line_row],
            ))
            .child(section_card(
                p,
                Some(&t("settings.appearance.section.style")),
                vec![ligature_row, weight_row, bold_weight_row],
            ))
            .child(section_card(
                p,
                Some(&t("settings.appearance.section.cursor")),
                vec![cursor_shape_row, cursor_blink_row],
            ))
            .into_any_element();
        TerminalTabParts { preview: preview_card, controls }
    }
}
