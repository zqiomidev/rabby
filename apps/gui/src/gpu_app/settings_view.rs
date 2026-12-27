//! Tabby-style settings surface: left category navigation + centered scheme A
//! content pages (`PageShell` + `section_card`). Every control maps to a real
//! configuration field persisted in Core's `global` Profile; unsupported Tabby
//! options are intentionally cropped instead of rendered as inert switches.

use std::collections::HashMap;
use dotterm_theme::{MetricsKey, ThemeMode, TokenKey};
use gpui::{
    anchored, deferred, div, point, px, AnyElement, Anchor, ClickEvent, Context, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use gpui_kit::TestSupportExt as _;

use super::config_panels::{
    panel_binding_list, panel_binding_setting_row, panel_group_dot, panel_section_header,
    PanelBindingChild, PanelBindingGroup,
};
use super::icons::{ui_icon_inline, ui_icon_nav};
use super::settings::{
    cursor_shape_label, density_label, pixel_label, ui_font_label, ui_scale_label, AppearanceTab,
    ColorSchemeTab, McpTab, SaveStatus, SettingsDropdownKind, SettingsField, SettingsPage,
};
use super::settings_widgets::*;
use super::util::{mono_font, rp, tip, to_gpui, Palette};
use super::GuiApp;
use crate::i18n::{t, t_args};
use crate::keymap::parse_key_combo;
use crate::settings_config::{
    format_float, hotkey_action_label, masked_mcp_token, CursorShapePref, McpIssue, RightClickMode,
    ThemeModePref, HOTKEY_ACTIONS,
};
use crate::terminal_layout::cursor_rect;
use crate::workspace_config::GuiSettings;

impl GuiApp {
    pub(super) fn render_settings_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette();
        let page = self.settings_ui.page;
        let nav = self.render_settings_nav(&p, cx);
        let right = if page == SettingsPage::Connections {
            // Connections page: Agent C owns the centered PageShell layout
            // inside render_connections_ui_page (the previous Core-backed
            // render_connections_page in connections.rs stays compiled for the
            // follow-up logic phase).
            div()
                .id("settings-content")
                .flex()
                .flex_col()
                .flex_1()
                .min_w(rp(0.0))
                .min_h(rp(0.0))
                .child(self.render_connections_ui_page(window, cx))
                .into_any_element()
        } else {
            let content = match page {
                SettingsPage::General => self.render_settings_general(&p, cx),
                SettingsPage::Appearance => self.render_settings_appearance(&p, cx),
                SettingsPage::Connections => unreachable!("handled above"),
                SettingsPage::Terminal => self.render_settings_terminal(&p, cx),
                SettingsPage::ConfigSync => self.render_settings_config_sync(&p, cx),
                SettingsPage::Hotkeys => self.render_settings_hotkeys(&p, cx),
                SettingsPage::Mcp => self.render_settings_mcp(&p, cx),
                SettingsPage::Plugins => self.render_settings_plugins(&p, cx),
                SettingsPage::ConfigFile => self.render_settings_config_file(&p, cx),
                SettingsPage::Logging => self.render_config_logging(&p, window, cx),
                SettingsPage::Highlights => self.render_config_highlights(&p, window, cx),
                SettingsPage::QuickCommands => self.render_config_quick_commands(&p, window, cx),
                SettingsPage::About => self.render_settings_about(&p, cx),
            };
            div()
                .id("settings-content")
                .flex()
                .flex_col()
                .flex_1()
                .min_w(rp(0.0))
                .min_h(rp(0.0))
                .child(content)
                .into_any_element()
        };
        div()
            .id("settings-view")
            .flex()
            .flex_1()
            .w_full()
            .min_w(rp(0.0))
            .min_h(rp(0.0))
            .overflow_hidden()
            .bg(p.bg_canvas)
            .child(nav)
            .child(right)
            .into_any_element()
    }

    fn render_settings_nav(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut items: Vec<AnyElement> = Vec::new();
        for page in SettingsPage::ALL {
            if page == SettingsPage::Logging {
                items.push(
                    div()
                        .h(p.metric_rem(MetricsKey::SpaceLg))
                        .w_full()
                        .flex_shrink_0()
                        .into_any_element(),
                );
            } else if page == SettingsPage::About {
                items.push(
                    div()
                        .flex_1()
                        .min_h(p.metric_rem(MetricsKey::SpaceSm))
                        .w_full()
                        .into_any_element(),
                );
            }
            let active = self.settings_ui.page == page;
            let title = t(page.title_key());
            let icon_color = if active {
                p.text_primary
            } else {
                p.text_secondary
            };
            let nav_id = SharedString::from(format!("settings-nav-{}", page.id()));
            let row = div()
                .id(nav_id.clone())
                .accessibility_id(nav_id)
                .test_support()
                .role(Role::Button)
                .aria_label(title.clone())
                .aria_selected(active)
                .flex()
                .items_center()
                .gap(p.metric_rem(MetricsKey::SpaceMd))
                .w_full()
                .h(p.metric_rem(MetricsKey::NavItemHeight))
                .px(p.metric_rem(MetricsKey::NavPaddingX))
                .flex_shrink_0()
                .rounded(p.metric_rem(MetricsKey::RadiusMd))
                .cursor_pointer()
                .text_size(p.text_metric(MetricsKey::TextBody))
                .line_height(p.text_metric(MetricsKey::LineHeightBody))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active {
                    p.text_primary
                } else {
                    p.text_secondary
                })
                .bg(if active { p.bg_active } else { p.bg_surface })
                .hover(|style| {
                    if active {
                        style.bg(p.bg_active)
                    } else {
                        style.bg(p.bg_hover).text_color(p.text_primary)
                    }
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.set_settings_page(page, window, cx);
                }))
                .child(ui_icon_nav(page.icon(), p, icon_color))
                .child(SharedString::from(title));
            items.push(row.into_any_element());
        }
        div()
            .id("settings-nav")
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::NavGap))
            .w(p.metric_rem(MetricsKey::NavWidth))
            .h_full()
            .flex_shrink_0()
            .py(p.metric_rem(MetricsKey::SpaceMd))
            .px(p.metric_rem(MetricsKey::SpaceSm))
            .bg(p.bg_surface)
            .border_r(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_subtle)
            .overflow_hidden()
            .children(items)
            .into_any_element()
    }

    // ------------------------------------------------------------------
    // General (former Application + Window pages)
    // ------------------------------------------------------------------

    fn render_settings_general(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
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

    fn render_settings_appearance(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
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

    fn render_appearance_font_tab(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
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

    fn render_settings_terminal(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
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
                vec![cos_row],
            ))
            .render(p)
    }

    // ------------------------------------------------------------------
    // Appearance -> Color scheme tab
    // ------------------------------------------------------------------

    fn render_color_scheme_tab(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let base_id = self.resolve_base_theme_id();
        let base_mode = self
            .theme_registry
            .get(&base_id)
            .map(|def| def.mode)
            .unwrap_or(ThemeMode::Dark);
        let active_mode_idx = match self.theme_mode {
            ThemeModePref::Auto => 0,
            ThemeModePref::Dark => 1,
            ThemeModePref::Light => 2,
            ThemeModePref::Unset => {
                if base_mode == ThemeMode::Light {
                    2
                } else {
                    1
                }
            }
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
            .map(|resolved| render_theme_preview(&resolved, &self.settings, cursor_shape, p))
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
                    |this, _window, cx| this.toggle_color_tab(ColorSchemeTab::Dark, cx),
                ),
                TabStripItem::new(
                    "settings-colors-tab-light",
                    t("settings.colors.tab.light"),
                    tab == ColorSchemeTab::Light,
                    |this, _window, cx| this.toggle_color_tab(ColorSchemeTab::Light, cx),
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
                .map(|theme| render_theme_preview(theme, &self.settings, cursor_shape, p))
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

    fn render_settings_hotkeys(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let search_entity = self.settings_input(SettingsField::HotkeySearch);
        let search_box = search_input_box_with_id(p, "settings-hotkeys-search", search_entity);
        let filter = self.settings_ui.hotkey_filter.trim().to_ascii_lowercase();
        let capture_action = self.settings_ui.hotkey_capture.clone();
        let capture_error = self.settings_ui.hotkey_capture_error.clone();

        let mut rows: Vec<AnyElement> = Vec::new();
        for spec in HOTKEY_ACTIONS {
            let label = hotkey_action_label(spec);
            let configured = self.configured_bindings_for(spec.action);
            let defaults = spec.default_keys;
            if !filter.is_empty() {
                let mut haystack = format!("{} {} {}", label, spec.action, configured.join(" "));
                haystack.push(' ');
                haystack.push_str(&defaults.join(" "));
                if !haystack.to_ascii_lowercase().contains(&filter) {
                    continue;
                }
            }
            let mut chips: Vec<AnyElement> = Vec::new();
            for keys in &configured {
                let action = spec.action.to_string();
                let keys_value = keys.clone();
                let remove_id = SharedString::from(format!(
                    "hotkey-remove-{}-{}",
                    spec.action, keys
                ));
                let remove = icon_button(
                    p,
                    remove_id,
                    "close",
                    IconButtonOptions {
                        width: p.metric(MetricsKey::IconButtonSizeSmall),
                        height: p.metric(MetricsKey::IconButtonSizeSmall),
                        tooltip: Some(t("settings.hotkeys.remove")),
                        aria_label: Some(t("settings.hotkeys.remove")),
                        close_hover: true,
                        ..Default::default()
                    },
                    cx,
                    move |this, _window, cx| {
                        this.remove_hotkey_binding(&action, &keys_value, cx);
                    },
                );
                chips.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceXxs))
                        .child(key_badge(p, keys.clone(), None))
                        .child(remove)
                        .into_any_element(),
                );
            }
            for (idx, default_key) in defaults.iter().enumerate() {
                let configured_has_same = configured.iter().any(|keys| {
                    parse_key_combo(keys).is_some()
                        && parse_key_combo(keys) == parse_key_combo(default_key)
                });
                if configured_has_same
                    || self.default_binding_disabled_for(spec.action, default_key)
                {
                    continue;
                }
                let default_action = spec.action.to_string();
                let default_keys = (*default_key).to_string();
                let default_id = SharedString::from(format!(
                    "hotkey-remove-default-{}-{}",
                    spec.action, idx
                ));
                let remove = icon_button(
                    p,
                    default_id,
                    "close",
                    IconButtonOptions {
                        width: p.metric(MetricsKey::IconButtonSizeSmall),
                        height: p.metric(MetricsKey::IconButtonSizeSmall),
                        tooltip: Some(t("settings.hotkeys.remove")),
                        aria_label: Some(t("settings.hotkeys.remove")),
                        close_hover: true,
                        ..Default::default()
                    },
                    cx,
                    move |this, _window, cx| {
                        this.disable_default_hotkey(&default_action, &default_keys, cx);
                    },
                );
                let badge = div()
                    .id(SharedString::from(format!(
                        "hotkey-default-{}-{idx}",
                        spec.action
                    )))
                    .accessibility_id(format!("hotkey-default-{}-{idx}", spec.action))
                    .flex()
                    .items_center()
                    .child(key_badge(p, (*default_key).to_string(), None));
                chips.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceXxs))
                        .child(tip(badge, t("settings.hotkeys.default_hint"), p))
                        .child(remove)
                        .into_any_element(),
                );
            }
            if capture_action.as_deref() == Some(spec.action) {
                chips.push(button(
                    p,
                    format!("hotkey-capture-{}", spec.action),
                    t("settings.hotkeys.capture_hint"),
                    ButtonOptions {
                        variant: ButtonVariant::Secondary,
                        tooltip: Some(t("settings.hotkeys.capture_hint")),
                        ..Default::default()
                    },
                    cx,
                    |this, _window, cx| {
                        this.cancel_hotkey_capture(cx);
                    },
                ));
            } else {
                let action = spec.action.to_string();
                chips.push(button(
                    p,
                    format!("hotkey-add-{}", spec.action),
                    t("settings.hotkeys.add"),
                    ButtonOptions {
                        variant: ButtonVariant::Secondary,
                        ..Default::default()
                    },
                    cx,
                    move |this, _window, cx| {
                        this.begin_hotkey_capture(&action, cx);
                    },
                ));
            }
            let chips_box = div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .w_full()
                .children(chips);
            rows.push(
                FormRow::new(label)
                    .width(p.metric(MetricsKey::ControlWidthWide))
                    .control(chips_box)
                    .render(p),
            );
        }
        let list = if rows.is_empty() {
            section_card(
                p,
                None,
                vec![div()
                    .py(p.metric_rem(MetricsKey::SpaceMd))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("settings.hotkeys.no_matches")))
                    .into_any_element()],
            )
        } else {
            section_card(p, None, rows)
        };

        let mut shell = PageShell::new(t("settings.nav.hotkeys"));
        shell = shell.child(
            div()
                .mb(p.metric_rem(MetricsKey::SpaceMd))
                .w_full()
                .child(search_box),
        );
        if let Some(message) = capture_error {
            shell = shell.child(
                div()
                    .mb(p.metric_rem(MetricsKey::SpaceSm))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.danger)
                    .child(SharedString::from(message)),
            );
        }
        shell.child(list).render(p)
    }

    // ------------------------------------------------------------------
    // MCP Server
    // ------------------------------------------------------------------

    fn render_settings_mcp(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let form = self.settings_ui.mcp_form.clone();
        let active_tab = self.settings_ui.mcp_tab;
        let token_revealed = self.settings_ui.mcp_token_revealed;
        let binding_collapsed = self.settings_ui.config_panels.binding_collapsed.clone();
        let (inline_errors, unmapped_diagnostics) = mcp_inline_errors(
            &self.settings_ui.mcp_issues,
            &self.settings_ui.diagnostics,
        );
        let mut issue_tabs = [false; McpTab::ALL.len()];
        for field in inline_errors.keys() {
            let tab_id = crate::settings_config::mcp_tab_for_issue_field(field);
            if let Some(idx) = McpTab::ALL.iter().position(|tab| tab.id() == tab_id) {
                issue_tabs[idx] = true;
            }
        }

        let mut rows: Vec<AnyElement> = Vec::new();
        match active_tab {
            McpTab::Basic => {
                // ---- 服务状态 ----
                let mcp_status = self.settings_ui.mcp_status.clone();
                let state = mcp_status
                    .as_ref()
                    .map(|s| s.state)
                    .unwrap_or(dotterm_protocol::McpState::Stopped);
                let connected = state == dotterm_protocol::McpState::Connected;
                let failed = state == dotterm_protocol::McpState::Failed;
                let disabled = state == dotterm_protocol::McpState::Disabled;
                let (badge_label, badge_color) = match state {
                    dotterm_protocol::McpState::Connected => {
                        (t("settings.mcp.state.running"), p.success)
                    }
                    dotterm_protocol::McpState::Starting => {
                        (t("settings.mcp.state.starting"), p.warning)
                    }
                    dotterm_protocol::McpState::Failed => {
                        (t("settings.mcp.state.failed"), p.danger)
                    }
                    dotterm_protocol::McpState::Disabled => {
                        (t("settings.mcp.state.disabled"), p.text_muted)
                    }
                    _ => (t("settings.mcp.state.stopped"), p.text_secondary),
                };
                let status_badge = badge(badge_label, p.bg_active, badge_color, p);
                let bind_display = mcp_status
                    .as_ref()
                    .and_then(|s| s.bind.clone())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| {
                        if form.bind.trim().is_empty() {
                            "127.0.0.1:8787".to_string()
                        } else {
                            form.bind.clone()
                        }
                    });
                let endpoint = format!("http://{bind_display}/mcp");
                let busy = self.settings_ui.mcp_control_in_flight;
                let mut action_row = div().flex().items_center().gap(p.metric_rem(MetricsKey::SpaceSm));
                if connected {
                    action_row = action_row
                        .child(button(
                            p,
                            "settings-mcp-service-restart",
                            t("settings.mcp.control.restart"),
                            ButtonOptions {
                                variant: ButtonVariant::Secondary,
                                icon: Some("refresh"),
                                enabled: !busy,
                                ..Default::default()
                            },
                            cx,
                            |this, _window, cx| this.control_mcp_service("restart", cx),
                        ))
                        .child(button(
                            p,
                            "settings-mcp-service-stop",
                            t("settings.mcp.control.stop"),
                            ButtonOptions {
                                variant: ButtonVariant::Danger,
                                icon: Some("pause"),
                                enabled: !busy,
                                ..Default::default()
                            },
                            cx,
                            |this, _window, cx| this.control_mcp_service("stop", cx),
                        ));
                } else {
                    action_row = action_row.child(button(
                        p,
                        "settings-mcp-service-start",
                        t("settings.mcp.control.start"),
                        ButtonOptions {
                            variant: ButtonVariant::Primary,
                            icon: Some("play"),
                            enabled: !busy && !disabled,
                            ..Default::default()
                        },
                        cx,
                        |this, _window, cx| this.control_mcp_service("start", cx),
                    ));
                }
                let conn_count = mcp_status
                    .as_ref()
                    .map(|s| s.connections.len())
                    .unwrap_or(0);
                let connections_button = button(
                    p,
                    "settings-mcp-connections",
                    t_args(
                        "settings.mcp.connections.button",
                        &[("count", conn_count.to_string())],
                    ),
                    ButtonOptions {
                        variant: ButtonVariant::Secondary,
                        icon: Some("list"),
                        ..Default::default()
                    },
                    cx,
                    |this, _window, cx| {
                        this.settings_ui.mcp_connections_open = true;
                        this.request_mcp_status();
                        cx.notify();
                    },
                );
                let status_stack = div()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .flex_shrink_0()
                    .child(status_badge)
                    .child(action_row);
                let mut service_body = div()
                    .flex()
                    .flex_col()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .w_full()
                    .py(p.metric_rem(MetricsKey::RowPaddingY))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(p.metric_rem(MetricsKey::SpaceLg))
                            .w_full()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                                    .flex_1()
                                    .min_w(rp(0.0))
                                    .child(
                                        div()
                                            .font_family(mono_font())
                                            .text_size(p.text_metric(MetricsKey::TextDesc))
                                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                                            .text_color(p.text_secondary)
                                            .child(SharedString::from(endpoint)),
                                    )
                                    .child(connections_button),
                            )
                            .child(status_stack),
                    );
                if failed
                    || state == dotterm_protocol::McpState::Stopped
                        && mcp_status.as_ref().and_then(|s| s.error.as_ref()).is_some()
                {
                    let raw = mcp_status
                        .as_ref()
                        .and_then(|s| s.error.clone())
                        .unwrap_or_default();
                    if !raw.is_empty() {
                        service_body = service_body.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(p.metric_rem(MetricsKey::SpaceSm))
                                .w_full()
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                                .text_color(p.danger)
                                .child(ui_icon_inline("alert", p, p.danger))
                                .child(SharedString::from(mcp_service_error_text(&raw))),
                        );
                    }
                }
                rows.push(section_card(
                    p,
                    Some(&t("settings.mcp.section.service")),
                    vec![service_body.into_any_element()],
                ));

                // ---- 服务选项（即时写回） ----
                let enabled = form.enabled;
                let stdio = form.stdio;
                let http = form.streamable_http;
                let auto_start = form.auto_start;
                let option_rows = vec![
                    mcp_form_row(
                        p,
                        t("settings.mcp.enabled"),
                        Some(t("settings.mcp.enabled_desc")),
                        toggle_switch(
                            "settings-mcp-enabled",
                            p,
                            enabled,
                            cx,
                            move |this, cx| this.set_mcp_bool_field("enabled", !enabled, cx),
                        ),
                        mcp_errors_for(&inline_errors, "enabled"),
                    ),
                    mcp_form_row(
                        p,
                        t("settings.mcp.transport.stdio"),
                        Some(t("settings.mcp.transport.stdio_desc")),
                        toggle_switch(
                            "settings-mcp-stdio",
                            p,
                            stdio,
                            cx,
                            move |this, cx| this.set_mcp_bool_field("stdio", !stdio, cx),
                        ),
                        Vec::new(),
                    ),
                    mcp_form_row(
                        p,
                        t("settings.mcp.transport.http"),
                        Some(t("settings.mcp.transport.http_desc")),
                        toggle_switch(
                            "settings-mcp-http",
                            p,
                            http,
                            cx,
                            move |this, cx| {
                                this.set_mcp_bool_field("streamable_http", !http, cx)
                            },
                        ),
                        mcp_errors_for(&inline_errors, "transports"),
                    ),
                    mcp_form_row(
                        p,
                        t("settings.mcp.auto_start"),
                        Some(t("settings.mcp.auto_start_desc")),
                        toggle_switch(
                            "settings-mcp-auto-start",
                            p,
                            auto_start,
                            cx,
                            move |this, cx| this.set_mcp_bool_field("auto_start", !auto_start, cx),
                        ),
                        mcp_errors_for(&inline_errors, "auto_start"),
                    ),
                ];
                rows.push(section_card(
                    p,
                    Some(&t("settings.mcp.section.options")),
                    option_rows,
                ));

                // ---- 监听与认证（成组校验后一次性生效） ----
                let bind_errors = mcp_errors_for(&inline_errors, "bind");
                let bind_invalid = mcp_has_error(&bind_errors);
                let allow_non_loopback = form.allow_non_loopback;
                let token_errors = mcp_errors_for(&inline_errors, "token_secret");
                let token_invalid = mcp_has_error(&token_errors);

                let token_eye = icon_button(
                    p,
                    "settings-mcp-token-eye",
                    if token_revealed { "eye-off" } else { "eye" },
                    IconButtonOptions {
                        tooltip: Some(t("settings.mcp.token.eye")),
                        aria_label: Some(t("settings.mcp.token.eye")),
                        ..Default::default()
                    },
                    cx,
                    |this, _window, cx| this.toggle_mcp_token_reveal(cx),
                );
                let token_field: AnyElement = if token_revealed {
                    input_box_styled(
                        p,
                        self.settings_input(SettingsField::McpTokenSecret),
                        InputBoxStyle {
                            invalid: token_invalid,
                            end_slot: Some(token_eye),
                            ..Default::default()
                        },
                    )
                } else {
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .w_full()
                        .min_w(rp(0.0))
                        .h(p.metric_rem(MetricsKey::ControlHeight))
                        .pl(p.metric_rem(MetricsKey::InputPaddingX))
                        .pr(p.metric_rem(MetricsKey::SpaceXs))
                        .rounded(p.metric_rem(MetricsKey::RadiusSm))
                        .bg(p.bg_surface)
                        .border(p.metric_rem(MetricsKey::BorderWidth))
                        .border_color(if token_invalid {
                            p.danger
                        } else {
                            p.border_default
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w(rp(0.0))
                                .overflow_hidden()
                                .font_family(mono_font())
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .text_color(p.text_primary)
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(SharedString::from(masked_mcp_token(&form.token_secret))),
                        )
                        .child(token_eye)
                        .into_any_element()
                };
                let token_generate = secondary_button(
                    p,
                    "settings-mcp-token-generate",
                    t("settings.mcp.token.generate"),
                    Some("refresh"),
                    cx,
                    |this, window, cx| this.generate_mcp_token(window, cx),
                );
                let token_control = div()
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .w_full()
                    .child(div().flex_1().min_w(rp(0.0)).child(token_field))
                    .child(token_generate)
                    .into_any_element();
                let save_button = primary_button(
                    p,
                    "settings-mcp-save",
                    t("settings.mcp.save"),
                    Some("check"),
                    self.settings_ui.save_status != SaveStatus::Saving,
                    cx,
                    |this, window, cx| this.save_mcp_form(window, cx),
                );
                let listen_rows = vec![
                    FormRow::new(t("settings.mcp.bind_ip"))
                        .description(t("settings.mcp.bind_ip_desc"))
                        .width(p.metric(MetricsKey::ControlWidth))
                        .control(input_box(
                            p,
                            self.settings_input(SettingsField::McpBind),
                            p.metric(MetricsKey::ControlWidth),
                            bind_invalid,
                        ))
                        .errors(bind_errors)
                        .render(p),
                    FormRow::new(t("settings.mcp.bind_port"))
                        .width(p.metric(MetricsKey::ControlWidth))
                        .control(input_box(
                            p,
                            self.settings_input(SettingsField::McpBindPort),
                            p.metric(MetricsKey::ControlWidth),
                            false,
                        ))
                        .render(p),
                    mcp_form_row(
                        p,
                        t("settings.mcp.allow_non_loopback"),
                        Some(t("settings.mcp.allow_non_loopback_desc")),
                        toggle_switch(
                            "settings-mcp-allow-non-loopback",
                            p,
                            allow_non_loopback,
                            cx,
                            move |this, cx| {
                                this.set_mcp_allow_non_loopback(!allow_non_loopback, cx)
                            },
                        ),
                        Vec::new(),
                    ),
                    FormRow::new(t("settings.mcp.token_secret"))
                        .description(t("settings.mcp.token.desc"))
                        .width(p.metric(MetricsKey::ControlWidth))
                        .align_start()
                        .control(token_control)
                        .errors(token_errors)
                        .render(p),
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .w_full()
                        .py(p.metric_rem(MetricsKey::SpaceSm))
                        .child(save_button)
                        .into_any_element(),
                ];
                rows.push(section_card(
                    p,
                    Some(&t("settings.mcp.section.listen_auth")),
                    listen_rows,
                ));

                // ---- 客户端接入（常驻 JSON 配置） ----
                let preview = self.mcp_install_preview();
                let mut preview_lines = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .font_family(mono_font())
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_secondary)
                    .overflow_hidden();
                for line in preview.lines() {
                    preview_lines = preview_lines.child(
                        div()
                            .whitespace_nowrap()
                            .child(SharedString::from(line.to_string())),
                    );
                }
                let preview_box = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .p(p.metric_rem(MetricsKey::SpaceMd))
                    .rounded(p.metric_rem(MetricsKey::RadiusMd))
                    .bg(p.bg_canvas)
                    .border(p.metric_rem(MetricsKey::BorderWidth))
                    .border_color(p.border_subtle)
                    .child(preview_lines);
                let copy_button = secondary_button(
                    p,
                    "settings-mcp-install-prompt",
                    t("settings.mcp.install_prompt_button"),
                    Some("copy"),
                    cx,
                    |this, _window, cx| this.copy_mcp_install_prompt(cx),
                );
                let client_body = div()
                    .flex()
                    .flex_col()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .w_full()
                    .py(p.metric_rem(MetricsKey::RowPaddingY))
                    .child(preview_box)
                    .child(div().flex().justify_end().child(copy_button))
                    .into_any_element();
                rows.push(section_card(
                    p,
                    Some(&t("settings.mcp.section.client_access")),
                    vec![client_body],
                ));
            }
            McpTab::Access => {
                let mut access_rows = Vec::new();
                for (field, settings_field, title_key, desc_key) in [
                    (
                        "access.allow",
                        SettingsField::McpAccessAllow,
                        "settings.mcp.access.allow",
                        "settings.mcp.access.allow_desc",
                    ),
                    (
                        "access.deny",
                        SettingsField::McpAccessDeny,
                        "settings.mcp.access.deny",
                        "settings.mcp.access.deny_desc",
                    ),
                    (
                        "access.allowed_hosts",
                        SettingsField::McpAllowedHosts,
                        "settings.mcp.access.allowed_hosts",
                        "settings.mcp.access.allowed_hosts_desc",
                    ),
                    (
                        "access.allowed_origins",
                        SettingsField::McpAllowedOrigins,
                        "settings.mcp.access.allowed_origins",
                        "settings.mcp.access.allowed_origins_desc",
                    ),
                    (
                        "access.trusted_proxies",
                        SettingsField::McpTrustedProxies,
                        "settings.mcp.access.trusted_proxies",
                        "settings.mcp.access.trusted_proxies_desc",
                    ),
                ] {
                    let errors = mcp_errors_for(&inline_errors, field);
                    let invalid = mcp_has_error(&errors);
                    access_rows.push(mcp_form_row(
                        p,
                        t(title_key),
                        Some(t(desc_key)),
                        input_box(
                            p,
                            self.settings_input(settings_field),
                            p.metric(MetricsKey::ControlWidth),
                            invalid,
                        ),
                        errors,
                    ));
                }
                rows.push(section_card(
                    p,
                    Some(&t("settings.mcp.section.access")),
                    access_rows,
                ));

                let mut tool_rows = Vec::new();
                for (idx, group) in crate::settings_config::MCP_TOOL_GROUPS
                    .iter()
                    .enumerate()
                {
                    let on = form.tool_groups.get(idx).copied().unwrap_or(true);
                    let toggle = toggle_switch(
                        SharedString::from(format!("settings-mcp-group-{}", group.id)),
                        p,
                        on,
                        cx,
                        move |this, cx| this.set_mcp_tool_group(idx, cx),
                    );
                    tool_rows.push(mcp_form_row(
                        p,
                        t(group.label_key),
                        Some(t(group.desc_key)),
                        toggle,
                        Vec::new(),
                    ));
                }
                rows.push(section_card(
                    p,
                    Some(&t("settings.mcp.section.tools")),
                    tool_rows,
                ));

                let mut limit_rows = Vec::new();
                for (field, settings_field, title_key, desc_key) in [
                    (
                        "limits.max_body_bytes",
                        SettingsField::McpMaxBodyBytes,
                        "settings.mcp.limits.max_body_bytes",
                        "settings.mcp.limits.max_body_bytes_desc",
                    ),
                    (
                        "limits.max_concurrent_requests",
                        SettingsField::McpMaxConcurrent,
                        "settings.mcp.limits.max_concurrent",
                        "settings.mcp.limits.max_concurrent_desc",
                    ),
                    (
                        "limits.request_timeout_ms",
                        SettingsField::McpRequestTimeout,
                        "settings.mcp.limits.request_timeout",
                        "settings.mcp.limits.request_timeout_desc",
                    ),
                    (
                        "limits.rate_limit_per_minute",
                        SettingsField::McpRateLimit,
                        "settings.mcp.limits.rate_limit",
                        "settings.mcp.limits.rate_limit_desc",
                    ),
                ] {
                    let errors = mcp_errors_for(&inline_errors, field);
                    let invalid = mcp_has_error(&errors);
                    let input = input_box(
                        p,
                        self.settings_input(settings_field),
                        p.metric(MetricsKey::ControlWidthNumeric),
                        invalid,
                    );
                    limit_rows.push(mcp_form_row(
                        p,
                        t(title_key),
                        Some(t(desc_key)),
                        input,
                        errors,
                    ));
                }
                rows.push(section_card(
                    p,
                    Some(&t("settings.mcp.section.limits")),
                    limit_rows,
                ));
            }
            McpTab::Sessions => {
                let groups = self.panel_profile_groups();
                let ungrouped = self.panel_group_sessions(None);
                let mut binding_groups: Vec<PanelBindingGroup> = Vec::new();
                for group in groups {
                    let group_allowed = form.session_groups.get(&group.id).copied().unwrap_or(true);
                    let group_id = group.id.clone();
                    let group_toggle = toggle_switch(
                        SharedString::from(format!("settings-mcp-session-group-{}", group.id)),
                        p,
                        group_allowed,
                        cx,
                        move |this, cx| {
                            this.set_mcp_session_group(group_id.clone(), !group_allowed, cx);
                        },
                    );
                    let mut children = Vec::new();
                    let sessions = self.panel_group_sessions(Some(&group.id));
                    for (id, name) in sessions {
                        let inherited = form
                            .session_groups
                            .get(&group.id)
                            .copied()
                            .unwrap_or(true);
                        let allowed = form
                            .session_profiles
                            .get(&id)
                            .copied()
                            .unwrap_or(inherited);
                        let profile_id = id.clone();
                        let toggle = toggle_switch(
                            SharedString::from(format!("settings-mcp-session-profile-{id}")),
                            p,
                            allowed,
                            cx,
                            move |this, cx| {
                                this.set_mcp_session_profile(profile_id.clone(), !allowed, cx);
                            },
                        );
                        children.push(PanelBindingChild {
                            name,
                            control: toggle,
                        });
                    }
                    binding_groups.push(PanelBindingGroup {
                        key: group.id.clone(),
                        dot: Some(panel_group_dot(p, &group.color)),
                        name: group.name.clone(),
                        control: Some(group_toggle),
                        children,
                    });
                }
                if !ungrouped.is_empty() {
                    let mut children = Vec::new();
                    for (id, name) in ungrouped {
                        let allowed = form
                            .session_profiles
                            .get(&id)
                            .copied()
                            .unwrap_or(form.allow_temporary_sessions);
                        let profile_id = id.clone();
                        let toggle = toggle_switch(
                            SharedString::from(format!("settings-mcp-session-profile-{id}")),
                            p,
                            allowed,
                            cx,
                            move |this, cx| {
                                this.set_mcp_session_profile(profile_id.clone(), !allowed, cx);
                            },
                        );
                        children.push(PanelBindingChild {
                            name,
                            control: toggle,
                        });
                    }
                    binding_groups.push(PanelBindingGroup {
                        key: "__ungrouped".to_string(),
                        dot: None,
                        name: t("settings.common.ungrouped"),
                        control: None,
                        children,
                    });
                }
                rows.push(panel_binding_list(
                    p,
                    "mcp",
                    t("settings.mcp.column.access"),
                    binding_groups,
                    &binding_collapsed,
                    Some(t("settings.mcp.empty_sessions")),
                    cx,
                ));
                let allow_temp = form.allow_temporary_sessions;
                rows.push(panel_binding_setting_row(
                    p,
                    t("settings.mcp.allow_temporary_sessions"),
                    Some(t("settings.mcp.allow_temporary_sessions_desc")),
                    toggle_switch(
                        "settings-mcp-allow-temporary",
                        p,
                        allow_temp,
                        cx,
                        move |this, cx| {
                            this.set_mcp_allow_temporary_sessions(!allow_temp, cx)
                        },
                    ),
                    mcp_errors_for(&inline_errors, "session_access.allow_temporary"),
                ));
            }
        }

        let mut diagnostic_rows: Vec<AnyElement> = Vec::new();
        for (message, is_error) in unmapped_diagnostics {
            diagnostic_rows.push(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(if is_error { p.danger } else { p.warning })
                    .child(SharedString::from(message))
                    .into_any_element(),
            );
        }

        let mut shell = PageShell::new(t("settings.nav.mcp"))
            .description(t("settings.mcp.description"))
            .child(
                div()
                    .mb(p.metric_rem(MetricsKey::SpaceMd))
                    .w_full()
                    .child(mcp_tab_strip(p, active_tab, issue_tabs, cx)),
            )
            .children(rows);
        if !diagnostic_rows.is_empty() {
            shell = shell.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(p.metric_rem(MetricsKey::SpaceXs))
                    .w_full()
                    .mb(p.metric_rem(MetricsKey::SpaceMd))
                    .children(diagnostic_rows),
            );
        }
        shell.render(p)
    }

    // ------------------------------------------------------------------
    // Plugins
    // ------------------------------------------------------------------

    fn render_settings_plugins(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let plugins = self.plugins.clone();
        let folder_button = secondary_button(
            p,
            "settings-plugins-folder",
            t("settings.plugins.folder"),
            Some("folder"),
            cx,
            |this, _window, cx| this.open_plugins_folder(cx),
        );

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
            .child(panel_section_header(
                p,
                t("settings.plugins.installed"),
                None,
                false,
            ))
            .child(plugin_rows)
            .into_any_element();

        PageShell::new(t("settings.nav.plugins"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .w_full()
                    .mb(p.metric_rem(MetricsKey::SpaceMd))
                    .child(folder_button),
            )
            .child(wasm_section)
            .child(installed_section)
            .render(p)
    }

    fn render_settings_config_sync(&mut self, p: &Palette, _cx: &mut Context<Self>) -> AnyElement {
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

    fn render_settings_config_file(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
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
                    .children(config_input.map(|input| super::util::textarea_widget(&input))),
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
        let open_folder_button = secondary_button(
            p,
            "settings-config-open-folder",
            t("settings.config_file.show_folder"),
            Some("folder"),
            cx,
            |this, _window, cx| this.open_profiles_folder(cx),
        );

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
                            .justify_end()
                            .gap(p.metric_rem(MetricsKey::SpaceSm))
                            .w_full()
                            .mt(p.metric_rem(MetricsKey::SpaceMd))
                            .flex_shrink_0()
                            .child(open_folder_button)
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

    /// Modal popup listing authenticated MCP clients from Core's embedded
    /// Streamable HTTP listener (never contains tokens or request bodies).
    pub(super) fn render_mcp_connections_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.settings_ui.open || !self.settings_ui.mcp_connections_open {
            return None;
        }
        let p = self.palette();
        let (vw, vh) = self.viewport;
        let status = self.settings_ui.mcp_status.clone();
        let connections = status
            .as_ref()
            .map(|s| s.connections.clone())
            .unwrap_or_default();

        let refresh = icon_button(
            &p,
            "settings-mcp-connections-refresh",
            "refresh",
            IconButtonOptions {
                tooltip: Some(t("settings.mcp.connections.refresh")),
                aria_label: Some(t("settings.mcp.connections.refresh")),
                ..Default::default()
            },
            cx,
            |this, _window, cx| {
                this.request_mcp_status();
                cx.notify();
            },
        );

        let remote_w = p.metric(MetricsKey::ControlWidthNumeric);
        let duration_w =
            p.metric(MetricsKey::SpaceXl) + p.metric(MetricsKey::SpaceXl) + p.metric(MetricsKey::SpaceMd);
        let activity_w = duration_w;
        let requests_w = p.metric(MetricsKey::SpaceXl) + p.metric(MetricsKey::SpaceSm);

        let col_header = div()
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .h(p.metric_rem(MetricsKey::ListGroupHeight))
            .px(p.metric_rem(MetricsKey::ListRowPaddingX))
            .bg(p.bg_canvas)
            .border_b(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_subtle)
            .text_size(p.text_metric(MetricsKey::TextDesc))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.text_muted)
            .child(div().flex_1().child(SharedString::from(t("settings.mcp.connections.client"))))
            .child(
                div()
                    .w(rp(remote_w))
                    .flex_shrink_0()
                    .child(SharedString::from(t("settings.mcp.connections.remote"))),
            )
            .child(
                div()
                    .w(rp(duration_w))
                    .flex_shrink_0()
                    .child(SharedString::from(t("settings.mcp.connections.duration"))),
            )
            .child(
                div()
                    .w(rp(activity_w))
                    .flex_shrink_0()
                    .child(SharedString::from(t("settings.mcp.connections.last_activity"))),
            )
            .child(
                div()
                    .w(rp(requests_w))
                    .flex_shrink_0()
                    .child(SharedString::from(t("settings.mcp.connections.requests"))),
            );

        let mut body = div()
            .id("mcp-connections-list")
            .flex()
            .flex_col()
            .w_full();
        if connections.is_empty() {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w_full()
                    .py(p.metric_rem(MetricsKey::EmptyStatePaddingY))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("settings.mcp.connections.empty"))),
            );
        } else {
            for conn in connections {
                let client = if conn.user_agent.trim().is_empty() {
                    t("settings.mcp.connections.unknown_client")
                } else {
                    conn.user_agent.clone()
                };
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .w_full()
                        .min_h(p.metric_rem(MetricsKey::ListRowHeight))
                        .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                        .border_b(p.metric_rem(MetricsKey::BorderWidth))
                        .border_color(p.border_subtle)
                        .child(
                            div()
                                .flex_1()
                                .min_w(rp(0.0))
                                .truncate()
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .text_color(p.text_primary)
                                .child(SharedString::from(client)),
                        )
                        .child(
                            div()
                                .w(rp(remote_w))
                                .flex_shrink_0()
                                .truncate()
                                .font_family(mono_font())
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .text_color(p.text_secondary)
                                .child(SharedString::from(conn.remote_addr)),
                        )
                        .child(
                            div()
                                .w(rp(duration_w))
                                .flex_shrink_0()
                                .font_family(mono_font())
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .text_color(p.text_secondary)
                                .child(SharedString::from(format_mcp_duration(
                                    conn.duration_seconds,
                                ))),
                        )
                        .child(
                            div()
                                .w(rp(activity_w))
                                .flex_shrink_0()
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .text_color(p.text_secondary)
                                .child(SharedString::from(format_mcp_idle(conn.idle_seconds))),
                        )
                        .child(
                            div()
                                .w(rp(requests_w))
                                .flex_shrink_0()
                                .font_family(mono_font())
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .text_color(p.text_secondary)
                                .child(SharedString::from(conn.requests.to_string())),
                        ),
                );
            }
        }
        let table = div()
            .flex()
            .flex_col()
            .w_full()
            .rounded(p.metric_rem(MetricsKey::RadiusMd))
            .border(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_subtle)
            .overflow_hidden()
            .child(col_header)
            .child(body);

        Some(
            Dialog::new("mcp-connections-dialog")
                .title(t("settings.mcp.connections.title"))
                .width(DialogWidth::Large)
                .body(table)
                .footer_items([refresh])
                .on_close(|this, _window, cx| {
                    this.settings_ui.mcp_connections_open = false;
                    cx.notify();
                })
                .render(&p, vw, vh, cx),
        )
    }

    pub(super) fn render_settings_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.settings_ui.open {
            return None;
        }
        let dd = self.settings_ui.dropdown?;
        let p = self.palette();
        let (vw, vh) = self.viewport;
        let options = self.settings_dropdown_options(dd.kind);
        let anchor = self
            .settings_ui
            .dropdown_anchors
            .borrow()
            .get(&dd.kind)
            .copied();
        let width = anchor
            .map(|bounds| f32::from(bounds.size.width))
            .unwrap_or(p.metric(MetricsKey::SelectWidth))
            .clamp(
                p.metric(MetricsKey::SelectWidth),
                p.metric(MetricsKey::OverlayWidth),
            );
        let panel = self.select_dropdown_panel(&p, dd.kind, width, options, dd.highlighted, cx);
        let offset_y = p.metric(MetricsKey::DropdownOffsetY);
        let snap_margin = p.metric(MetricsKey::SpaceSm);
        let fallback_left = p.metric(MetricsKey::NavWidth) + p.metric(MetricsKey::SpaceSm);
        let fallback_top = self.top_bar_height() + p.metric(MetricsKey::SpaceMd);
        let menu = match anchor {
            Some(target) => deferred(
                anchored()
                    .attach(target, Anchor::BottomLeft)
                    .anchor(Anchor::TopLeft)
                    .offset(point(px(0.), px(offset_y)))
                    .snap_to_window_with_margin(px(snap_margin))
                    .child(panel),
            )
            .with_priority(10)
            .into_any_element(),
            None => deferred(
                anchored()
                    .position(point(px(fallback_left), px(fallback_top)))
                    .snap_to_window_with_margin(px(snap_margin))
                    .child(panel),
            )
            .with_priority(10)
            .into_any_element(),
        };
        let anchors = self.settings_ui.dropdown_anchors.clone();
        let kind = dd.kind;
        let close_left = move |this: &mut GuiApp,
                               event: &gpui::MouseDownEvent,
                               _window: &mut Window,
                               cx: &mut Context<GuiApp>| {
            // Clicking the open trigger must let its own click handler toggle
            // the panel closed; closing on mouse-down here would make the
            // click immediately reopen the panel ("refresh").
            let on_trigger = anchors.borrow().get(&kind).is_some_and(|bounds| {
                let pos = event.position;
                pos.x >= bounds.origin.x
                    && pos.x <= bounds.origin.x + bounds.size.width
                    && pos.y >= bounds.origin.y
                    && pos.y <= bounds.origin.y + bounds.size.height
            });
            if !on_trigger {
                this.settings_ui.dropdown = None;
                cx.notify();
            }
        };
        let close_right = |this: &mut GuiApp,
                           _event: &gpui::MouseDownEvent,
                           _window: &mut Window,
                           cx: &mut Context<GuiApp>| {
            this.settings_ui.dropdown = None;
            cx.notify();
        };
        Some(
            div()
                .id("settings-dropdown-backdrop")
                .absolute()
                .left(rp(0.0))
                .top(rp(0.0))
                .w(px(vw))
                .h(px(vh))
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(close_left))
                .on_mouse_down(MouseButton::Right, cx.listener(close_right))
                .child(menu)
                .into_any_element(),
        )
    }
}

// ---------------------------------------------------------------------------
// Shared widget helpers
// ---------------------------------------------------------------------------

fn mcp_issue_message(issue: &McpIssue) -> String {
    let key = format!("settings.mcp.error.{}", issue.code);
    if issue.detail.is_empty() {
        t(&key)
    } else {
        t_args(&key, &[("detail", issue.detail.clone())])
    }
}

fn mcp_errors_for(
    map: &HashMap<&'static str, Vec<(String, bool)>>,
    field: &'static str,
) -> Vec<(String, bool)> {
    map.get(field).cloned().unwrap_or_default()
}

fn mcp_has_error(errors: &[(String, bool)]) -> bool {
    errors.iter().any(|(_, is_error)| *is_error)
}

fn mcp_inline_errors(
    issues: &[McpIssue],
    diagnostics: &[dotterm_protocol::Diagnostic],
) -> (
    HashMap<&'static str, Vec<(String, bool)>>,
    Vec<(String, bool)>,
) {
    let mut map: HashMap<&'static str, Vec<(String, bool)>> = HashMap::new();
    for issue in issues {
        map.entry(issue.field)
            .or_default()
            .push((mcp_issue_message(issue), true));
    }
    let mut unmapped: Vec<(String, bool)> = Vec::new();
    for diag in diagnostics {
        let is_mcp = diag.pointer.starts_with("/mcp_server")
            || diag.code.contains("mcp")
            || diag.message.contains("mcp_server");
        if !is_mcp || (diag.severity != "error" && diag.severity != "warning") {
            continue;
        }
        let is_error = diag.severity == "error";
        match crate::settings_config::mcp_issue_field_for_pointer(&diag.pointer) {
            Some(field) => map
                .entry(field)
                .or_default()
                .push((diag.message.clone(), is_error)),
            None => unmapped.push((diag.message.clone(), is_error)),
        }
    }
    (map, unmapped)
}

fn mcp_tab_strip(
    p: &Palette,
    active: McpTab,
    issue_tabs: [bool; McpTab::ALL.len()],
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let items = McpTab::ALL
        .into_iter()
        .enumerate()
        .map(|(idx, tab)| {
            TabStripItem::new(
                format!("settings-mcp-tab-{}", tab.id()),
                t(tab.title_key()),
                tab == active,
                move |this, window, cx| {
                    this.set_mcp_tab(tab, window, cx);
                },
            )
            .error(issue_tabs[idx])
        })
        .collect();
    tab_strip(p, items, cx)
}

/// Form row for the MCP form: fixed control column aligned across all tabs,
/// with inline validation messages under the control.
fn mcp_form_row(
    p: &Palette,
    title: String,
    description: Option<String>,
    control: AnyElement,
    errors: Vec<(String, bool)>,
) -> AnyElement {
    let align_start = !errors.is_empty();
    let mut row = FormRow::new(title)
        .description(description.unwrap_or_default())
        .width(p.metric(MetricsKey::ControlWidth))
        .control(control)
        .errors(errors);
    if align_start {
        row = row.align_start();
    }
    row.render(p)
}

/// Translate raw Core MCP listener errors into concise, actionable UI text.
pub(super) fn mcp_service_error_text(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if raw.contains("mcp_transport_disabled") {
        return t("settings.mcp.error.transport_disabled");
    }
    if raw.contains("mcp_server_disabled") {
        return t("settings.mcp.error.server_disabled");
    }
    if raw.contains("http_bind_failed") && (lower.contains("in use") || lower.contains("10048")) {
        return t("settings.mcp.error.port_in_use");
    }
    if raw.contains("mcp_http_token_unavailable") {
        return t("settings.mcp.error.token_unavailable");
    }
    if raw.contains("mcp_http_non_loopback_not_allowed") {
        return t("settings.mcp.error.non_loopback");
    }
    raw.strip_prefix("http_bind_failed: ")
        .unwrap_or(raw)
        .to_string()
}

fn format_mcp_duration(seconds: u64) -> String {
    let h = seconds / 3600;
    let m = (seconds % 3600) / 60;
    let s = seconds % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn format_mcp_idle(seconds: u64) -> String {
    if seconds < 5 {
        t("settings.mcp.connections.just_now")
    } else if seconds < 60 {
        t_args(
            "settings.mcp.connections.seconds_ago",
            &[("n", seconds.to_string())],
        )
    } else if seconds < 3600 {
        t_args(
            "settings.mcp.connections.minutes_ago",
            &[("n", (seconds / 60).to_string())],
        )
    } else {
        t_args(
            "settings.mcp.connections.hours_ago",
            &[("n", (seconds / 3600).to_string())],
        )
    }
}

// ---------------------------------------------------------------------------
// Terminal previews / theme swatches
// ---------------------------------------------------------------------------

struct PreviewStyle {
    font_family: String,
    font_size: f32,
    line_height: f32,
    ligatures: bool,
    font_weight: u32,
    font_weight_bold: u32,
    cursor_shape: CursorShapePref,
    cursor_blink: bool,
    cursor_blink_visible: bool,
    bg: gpui::Rgba,
    fg: gpui::Rgba,
    prompt: gpui::Rgba,
    green: gpui::Rgba,
    yellow: gpui::Rgba,
    cyan: gpui::Rgba,
    magenta: gpui::Rgba,
}

fn render_preview(style: &PreviewStyle, p: &Palette) -> AnyElement {
    let line_h = (style.font_size * style.line_height).max(style.font_size + 3.0);
    let cell_w = (style.font_size * 0.6).max(2.0);
    let (cursor_dx, cursor_dy, cursor_w, cursor_h) =
        cursor_rect(style.cursor_shape, cell_w, line_h);
    let cursor_visible = !style.cursor_blink || style.cursor_blink_visible;
    let cursor = if cursor_visible {
        div()
            .relative()
            .w(px(cell_w))
            .h(px(line_h))
            .flex_shrink_0()
            .child(
                div()
                    .absolute()
                    .left(px(cursor_dx))
                    .top(px(cursor_dy))
                    .w(px(cursor_w))
                    .h(px(cursor_h))
                    .bg(style.prompt)
                    .into_any_element(),
            )
            .into_any_element()
    } else {
        div()
            .w(px(cell_w))
            .h(px(line_h))
            .flex_shrink_0()
            .into_any_element()
    };
    let mut container = div()
        .flex()
        .flex_col()
        .w_full()
        .rounded(p.metric_rem(MetricsKey::RadiusMd))
        .p(p.metric_rem(MetricsKey::PreviewPadding))
        .bg(style.bg)
        .font_family(style.font_family.clone())
        .font_weight(FontWeight(style.font_weight.clamp(100, 900) as f32))
        .text_size(px(style.font_size))
        .text_color(style.fg);
    if !style.ligatures {
        container = container.font_features(gpui::FontFeatures::disable_ligatures());
    }
    let line = |segments: Vec<(String, gpui::Rgba, bool)>| -> AnyElement {
        div()
            .flex()
            .items_center()
            .h(px(line_h))
            .children(segments.into_iter().map(|(text, color, bold)| {
                div()
                    .text_size(px(style.font_size))
                    .text_color(color)
                    .font_weight(FontWeight(if bold {
                        style.font_weight_bold.clamp(100, 900) as f32
                    } else {
                        style.font_weight.clamp(100, 900) as f32
                    }))
                    .child(SharedString::from(text))
                    .into_any_element()
            }))
            .into_any_element()
    };
    container
        .child(line(vec![
            ("john@doe-pc".to_string(), style.green, true),
            ("$ ".to_string(), style.fg, false),
            ("ls".to_string(), style.fg, false),
        ]))
        .child(line(vec![
            ("-rwxr-xr-x 1 root ".to_string(), style.fg, false),
            ("Documents".to_string(), style.yellow, true),
        ]))
        .child(line(vec![
            ("-rwxr-xr-x 1 root ".to_string(), style.fg, false),
            ("Downloads".to_string(), style.green, true),
        ]))
        .child(line(vec![
            ("-rwxr-xr-x 1 root ".to_string(), style.fg, false),
            ("Pictures".to_string(), style.magenta, true),
        ]))
        .child(line(vec![
            ("-rwxr-xr-x 1 root ".to_string(), style.fg, false),
            ("Music".to_string(), style.cyan, true),
        ]))
        .child(
            div()
                .flex()
                .items_center()
                .h(px(line_h))
                .child(
                    div()
                        .text_size(px(style.font_size))
                        .text_color(style.prompt)
                        .font_weight(FontWeight(style.font_weight_bold.clamp(100, 900) as f32))
                        .child(SharedString::from("> ".to_string())),
                )
                .child(cursor),
        )
        .into_any_element()
}

fn render_font_preview(
    settings: GuiSettings,
    cursor_shape: CursorShapePref,
    cursor_blink: bool,
    cursor_blink_visible: bool,
    theme: &dotterm_theme::ResolvedTheme,
    p: &Palette,
) -> AnyElement {
    let style = PreviewStyle {
        font_family: settings.mono_font,
        font_size: settings.mono_size,
        line_height: settings.line_height,
        ligatures: settings.ligatures,
        font_weight: settings.font_weight,
        font_weight_bold: settings.font_weight_bold,
        cursor_shape,
        cursor_blink,
        cursor_blink_visible,
        bg: to_gpui(theme.token(TokenKey::BgTerminal)),
        fg: to_gpui(theme.token(TokenKey::TextPrimary)),
        prompt: to_gpui(theme.token(TokenKey::AccentPrimary)),
        green: to_gpui(theme.ansi.green),
        yellow: to_gpui(theme.ansi.yellow),
        cyan: to_gpui(theme.ansi.cyan),
        magenta: to_gpui(theme.ansi.magenta),
    };
    render_preview(&style, p)
}

fn render_theme_preview(
    theme: &dotterm_theme::ResolvedTheme,
    settings: &GuiSettings,
    cursor_shape: CursorShapePref,
    p: &Palette,
) -> AnyElement {
    let style = PreviewStyle {
        font_family: settings.mono_font.clone(),
        font_size: settings.mono_size.clamp(11.0, 16.0),
        line_height: settings.line_height.clamp(1.1, 1.6),
        ligatures: settings.ligatures,
        font_weight: settings.font_weight,
        font_weight_bold: settings.font_weight_bold,
        cursor_shape,
        cursor_blink: false,
        cursor_blink_visible: true,
        bg: to_gpui(theme.token(TokenKey::BgTerminal)),
        fg: to_gpui(theme.token(TokenKey::TextPrimary)),
        prompt: to_gpui(theme.token(TokenKey::AccentPrimary)),
        green: to_gpui(theme.ansi.green),
        yellow: to_gpui(theme.ansi.yellow),
        cyan: to_gpui(theme.ansi.cyan),
        magenta: to_gpui(theme.ansi.magenta),
    };
    render_preview(&style, p)
}

fn render_theme_swatches(theme: &dotterm_theme::ResolvedTheme, p: &Palette) -> AnyElement {
    let colors = [
        theme.ansi.black,
        theme.ansi.red,
        theme.ansi.green,
        theme.ansi.yellow,
        theme.ansi.blue,
        theme.ansi.magenta,
        theme.ansi.cyan,
        theme.ansi.white,
        theme.ansi.bright_black,
        theme.ansi.bright_red,
        theme.ansi.bright_green,
        theme.ansi.bright_yellow,
        theme.ansi.bright_blue,
        theme.ansi.bright_magenta,
        theme.ansi.bright_cyan,
        theme.ansi.bright_white,
    ];
    div()
        .flex()
        .flex_wrap()
        .gap(p.metric_rem(MetricsKey::SpaceXxs))
        .w(p.metric_rem(MetricsKey::ControlWidthNumeric))
        .children(colors.into_iter().map(|color| {
            div()
                .w(p.metric_rem(MetricsKey::SpaceSm))
                .h(p.metric_rem(MetricsKey::SpaceSm))
                .rounded_full()
                .bg(to_gpui(color))
                .into_any_element()
        }))
        .into_any_element()
}
