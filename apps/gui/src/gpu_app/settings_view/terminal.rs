//! Settings view rendering — terminal.

use super::*;

impl GuiApp {
    /// Color-scheme tab switch: release hidden input/dropdown/capture state and
    /// move focus to the page root before changing the active color tab.
    pub(super) fn switch_color_scheme_tab(
        &mut self,
        tab: ColorSchemeTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.release_settings_transient_focus(window, cx);
        self.toggle_color_tab(tab, cx);
    }
}

impl GuiApp {
    pub(super) fn render_settings_terminal(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let scroll = self.terminal_ui.scroll_on_input;
        let scroll_row = FormRow::new(t("settings.terminal.scroll_on_input"))
            .description(t("settings.terminal.scroll_on_input_desc"))
            .control(toggle_switch(
                "settings-terminal-scroll-on-input",
                p,
                scroll,
                cx,
                move |this, cx| this.set_terminal_scroll_on_input(!scroll, cx),
            ))
            .render(p);

        let scroll_output = self.terminal_ui.scroll_on_output;
        let scroll_output_row = FormRow::new(t("settings.terminal.scroll_on_output"))
            .description(t("settings.terminal.scroll_on_output_desc"))
            .control(toggle_switch(
                "settings-terminal-scroll-on-output",
                p,
                scroll_output,
                cx,
                move |this, cx| this.set_terminal_scroll_on_output(!scroll_output, cx),
            ))
            .render(p);

        let right_click = self.terminal_ui.right_click;
        let right_click_label = match right_click {
            RightClickMode::Off => t("settings.terminal.right_click.off"),
            RightClickMode::Menu => t("settings.terminal.right_click.menu"),
            RightClickMode::Paste => t("settings.terminal.right_click.paste"),
            RightClickMode::Clipboard => t("settings.terminal.right_click.clipboard"),
        };
        let right_click_open = self
            .settings_ui
            .dropdown
            .is_some_and(|dd| dd.kind == SettingsDropdownKind::RightClick);
        let right_click_select = self.select_dropdown(
            p,
            "settings-terminal-right-click",
            right_click_label,
            SettingsDropdownKind::RightClick,
            right_click_open,
            false,
            cx,
        );
        let right_click_row = FormRow::new(t("settings.terminal.right_click_label"))
            .width(p.metric(MetricsKey::SelectWidth))
            .control(right_click_select)
            .render(p);

        let middle = self.terminal_ui.paste_on_middle_click;
        let middle_row = FormRow::new(t("settings.terminal.paste_on_middle_click"))
            .control(toggle_switch(
                "settings-terminal-middle-paste",
                p,
                middle,
                cx,
                move |this, cx| this.set_terminal_paste_on_middle_click(!middle, cx),
            ))
            .render(p);

        let cos = self.terminal_ui.copy_on_select;
        let cos_row = FormRow::new(t("settings.terminal.copy_on_select"))
            .control(toggle_switch(
                "settings-terminal-copy-on-select",
                p,
                cos,
                cx,
                move |this, cx| this.set_terminal_copy_on_select(!cos, cx),
            ))
            .render(p);

        let warn_multiline = self.terminal_ui.warn_on_multiline_paste;
        let warn_multiline_row = FormRow::new(t("settings.terminal.warn_on_multiline_paste"))
            .description(t("settings.terminal.warn_on_multiline_paste_desc"))
            .control(toggle_switch(
                "settings-terminal-warn-multiline-paste",
                p,
                warn_multiline,
                cx,
                move |this, cx| this.set_terminal_warn_on_multiline_paste(!warn_multiline, cx),
            ))
            .render(p);

        let trim_paste = self.terminal_ui.trim_whitespace_on_paste;
        let trim_paste_row = FormRow::new(t("settings.terminal.trim_whitespace_on_paste"))
            .description(t("settings.terminal.trim_whitespace_on_paste_desc"))
            .control(toggle_switch(
                "settings-terminal-trim-paste-whitespace",
                p,
                trim_paste,
                cx,
                move |this, cx| this.set_terminal_trim_whitespace_on_paste(!trim_paste, cx),
            ))
            .render(p);

        let bracketed_paste = self.terminal_ui.bracketed_paste;
        let bracketed_paste_row = FormRow::new(t("settings.terminal.bracketed_paste"))
            .description(t("settings.terminal.bracketed_paste_desc"))
            .control(toggle_switch(
                "settings-terminal-bracketed-paste",
                p,
                bracketed_paste,
                cx,
                move |this, cx| this.set_terminal_bracketed_paste(!bracketed_paste, cx),
            ))
            .render(p);

        let scrollback_error = self.settings_field_error("scrollback_lines");
        let scrollback_invalid = scrollback_error.is_some();
        let numeric_width = p.metric(MetricsKey::ControlWidthNumeric);
        let scrollback_input = input_box_styled(
            p,
            self.settings_input(SettingsField::ScrollbackLines),
            InputBoxStyle {
                id: Some(SharedString::from("settings-terminal-scrollback")),
                width: Some(numeric_width),
                invalid: scrollback_invalid,
                ..Default::default()
            },
        );
        let scrollback_row = FormRow::new(t("settings.terminal.scrollback_lines"))
            .description(t("settings.terminal.scrollback_lines_desc"))
            .width(numeric_width)
            .control(scrollback_input)
            .errors(
                scrollback_error
                    .map(|msg| vec![(msg, true)])
                    .unwrap_or_default(),
            )
            .render(p);

        PageShell::new(t("settings.nav.terminal"))
            .child(section_card(
                p,
                Some(&t("settings.terminal.group.keyboard")),
                vec![scroll_row, scroll_output_row],
            ))
            .child(section_card(
                p,
                Some(&t("settings.terminal.group.mouse")),
                vec![right_click_row, middle_row],
            ))
            .child(section_card(
                p,
                Some(&t("settings.terminal.group.clipboard")),
                vec![cos_row, warn_multiline_row, trim_paste_row, bracketed_paste_row],
            ))
            .child(section_card(
                p,
                Some(&t("settings.terminal.group.scrollback")),
                vec![scrollback_row],
            ))
            .render(p)
    }

    // ------------------------------------------------------------------
    // Appearance -> Color scheme tab
    // ------------------------------------------------------------------

}
impl GuiApp {
    pub(super) fn render_color_scheme_tab(
        &mut self,
        window: &mut Window,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let base_id = self.resolve_base_theme_id();
        let font_spec = self.terminal_font_spec();
        let font_metrics = crate::terminal_element::TerminalMetrics::measure(window, &font_spec);
        let active_mode_idx = match self.theme_mode {
            ThemeModePref::Auto => 0,
            ThemeModePref::Dark => 1,
            ThemeModePref::Light => 2,
        };
        let mode_control = segmented_control(
            p,
            "settings-color-mode",
            vec![
                (t("settings.colors.mode.auto"), active_mode_idx == 0),
                (t("settings.colors.mode.dark"), active_mode_idx == 1),
                (t("settings.colors.mode.light"), active_mode_idx == 2),
            ],
            cx,
            |this, idx, cx| {
                let mode = match idx {
                    0 => ThemeModePref::Auto,
                    1 => ThemeModePref::Dark,
                    _ => ThemeModePref::Light,
                };
                this.set_theme_mode_pref(mode, cx);
            },
        );
        let mode_row = FormRow::new(t("settings.colors.switch"))
            .width(p.metric(MetricsKey::ControlWidthWide))
            .control(mode_control)
            .render(p);
        let mode_card = section_card(
            p,
            Some(&t("settings.colors.section.mode")),
            vec![mode_row],
        );

        // Current scheme preview.
        let current_name = self
            .theme_registry
            .resolve(&base_id)
            .map(|theme| theme.name)
            .unwrap_or_else(|_| base_id.clone());
        let cursor_shape = self.terminal_ui.cursor_shape;
        let current_preview = self
            .theme_registry
            .resolve(&base_id)
            .ok()
            .map(|resolved| render_theme_preview(&font_metrics, &resolved, cursor_shape, p))
            .unwrap_or_else(|| div().into_any_element());
        let current_body = div()
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(current_name)),
            )
            .child(current_preview)
            .into_any_element();
        let current_card = section_card(
            p,
            Some(&t("settings.colors.current")),
            vec![current_body],
        );

        let tab = self.settings_ui.color_tab;
        let tab_strip = tab_strip(
            p,
            vec![
                TabStripItem::new(
                    "settings-colors-tab-dark",
                    t("settings.colors.tab.dark"),
                    tab == ColorSchemeTab::Dark,
                    |this, window, cx| {
                        this.switch_color_scheme_tab(ColorSchemeTab::Dark, window, cx)
                    },
                ),
                TabStripItem::new(
                    "settings-colors-tab-light",
                    t("settings.colors.tab.light"),
                    tab == ColorSchemeTab::Light,
                    |this, window, cx| {
                        this.switch_color_scheme_tab(ColorSchemeTab::Light, window, cx)
                    },
                ),
            ],
            cx,
        );

        let themes = self.theme_list();
        let mut rows: Vec<AnyElement> = Vec::new();
        for (id, name, mode) in themes {
            let mode_matches = matches!(
                (tab, mode),
                (ColorSchemeTab::Dark, ThemeMode::Dark) | (ColorSchemeTab::Light, ThemeMode::Light)
            );
            if !mode_matches {
                continue;
            }
            let selected = match tab {
                ColorSchemeTab::Dark => self
                    .settings
                    .theme
                    .as_deref()
                    .map(|current| current == id)
                    .unwrap_or(id == "graphite-dark"),
                ColorSchemeTab::Light => self
                    .theme_light
                    .as_deref()
                    .map(|current| current == id)
                    .unwrap_or(id == "paper-light"),
            };
            let resolved = self.theme_registry.resolve(&id).ok();
            let preview = resolved
                .as_ref()
                .map(|theme| render_theme_preview(&font_metrics, theme, cursor_shape, p))
                .unwrap_or_else(|| div().into_any_element());
            let swatches = resolved
                .as_ref()
                .map(|theme| render_theme_swatches(theme, p))
                .unwrap_or_else(|| div().into_any_element());
            let click_id = id.clone();
            let card = div()
                .id(SharedString::from(format!("settings-theme-{}", id)))
                .accessibility_id(SharedString::from(format!("settings-theme-{}", id)))
                .test_support()
                .role(Role::Button)
                .aria_label(name.clone())
                .aria_selected(selected)
                .flex()
                .flex_col()
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .w_full()
                .p(p.metric_rem(MetricsKey::SpaceMd))
                .rounded(p.metric_rem(MetricsKey::RadiusLg))
                .bg(p.bg_card)
                .border(p.metric_rem(MetricsKey::BorderWidth))
                .border_color(if selected { p.accent } else { p.border_subtle })
                .cursor_pointer()
                .hover(|style| style.border_color(if selected { p.accent } else { p.border_strong }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.select_color_theme(click_id.clone(), tab, cx);
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .w_full()
                        .child(
                            div()
                                .text_size(p.text_metric(MetricsKey::TextBody))
                                .line_height(p.text_metric(MetricsKey::LineHeightBody))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_primary)
                                .child(SharedString::from(name)),
                        )
                        .child(swatches),
                )
                .child(preview);
            rows.push(card.into_any_element());
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .py(p.metric_rem(MetricsKey::SpaceMd))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("settings.colors.no_matches")))
                    .into_any_element(),
            );
        }

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(mode_card)
            .child(current_card)
            .child(div().mb(p.metric_rem(MetricsKey::SpaceMd)).child(tab_strip))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(p.metric_rem(MetricsKey::SpaceMd))
                    .w_full()
                    .children(rows),
            )
            .into_any_element()
    }

    // ------------------------------------------------------------------
    // Hotkeys
    // ------------------------------------------------------------------

}

