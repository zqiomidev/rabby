//! Settings view rendering — appearance.

use super::*;

impl GuiApp {
    pub(super) fn render_settings_appearance(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let active_tab = self.settings_ui.appearance_tab;
        let tabs = tab_strip(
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
        );
        let body = match active_tab {
            AppearanceTab::Font => self.render_appearance_font_tab(p, cx),
            AppearanceTab::Colors => self.render_color_scheme_tab(p, cx),
        };
        PageShell::new(t("settings.nav.appearance"))
            .child(div().mb(p.metric_rem(MetricsKey::SpaceLg)).child(tabs))
            .child(body)
            .render(p)
    }

}
impl GuiApp {
    pub(super) fn render_appearance_font_tab(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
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

        let preview = render_font_preview(
            self.settings.clone(),
            cursor_shape,
            cursor_blink,
            self.cursor_blink_visible,
            &self.theme,
            p,
        );

        let mut out = div().flex().flex_col().w_full();
        out = out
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
            .child(section_card(
                p,
                Some(&t("settings.appearance.preview")),
                vec![preview],
            ));
        out.into_any_element()
    }

    // ------------------------------------------------------------------
    // Terminal
    // ------------------------------------------------------------------

}

