//! Tabby-style settings surface: left category navigation + right content pane. Every control maps to a real configuration
//! field persisted in Core's `global` Profile; unsupported Tabby options are
//! intentionally cropped instead of rendered as inert switches.

use std::collections::HashMap;
use gpui::{
    anchored, deferred, div, point, px, AnyElement, Anchor, ClickEvent, Context, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use dotterm_theme::{ThemeMode, TokenKey};

use super::icons::icon;
use super::settings::{
    ColorSchemeTab, McpTab, SaveStatus, SettingsDropdownKind, SettingsField, SettingsPage,
};
use super::settings_widgets::*;
use super::util::{mono_font, tip, to_gpui, Palette};
use super::GuiApp;
use crate::i18n::{t, t_args};
use crate::keymap::parse_key_combo;
use crate::settings_config::{
    hotkey_action_label, McpIssue, RightClickMode, ThemeModePref, UiDensity, HOTKEY_ACTIONS,
};
use crate::workspace_config::GuiSettings;

/// Fixed MCP tab geometry: 5 tabs × 104px, 40px strip, 64px form rows.
/// Keep in sync with `scripts/e2e/gui-e2e/modules/mcp.ps1`.
const MCP_TAB_WIDTH: f32 = 104.0;
const MCP_TAB_HEIGHT: f32 = 40.0;
const MCP_ROW_HEIGHT: f32 = 64.0;
const MCP_BODY_MIN_HEIGHT: f32 = 332.0;
impl GuiApp {
    pub(super) fn render_settings_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::from_theme(&self.theme);
        let density = self.density;
        let page = self.settings_ui.page;
        let nav = self.render_settings_nav(&p, density, cx);
        let right = if page == SettingsPage::Connections {
            div()
                .id("settings-content")
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.))
                .min_h(px(0.))
                .child(self.render_connections_page(window, cx))
                .into_any_element()
        } else {
            let content = match page {
                SettingsPage::Application => self.render_settings_application(&p, density, cx),
                SettingsPage::Appearance => self.render_settings_appearance(&p, density, cx),
                SettingsPage::Connections => unreachable!("handled above"),
                SettingsPage::Terminal => self.render_settings_terminal(&p, density, cx),
                SettingsPage::ColorScheme => self.render_settings_colors(&p, density, cx),
                SettingsPage::ConfigSync => self.render_settings_config_sync(&p, density, cx),
                SettingsPage::Hotkeys => self.render_settings_hotkeys(&p, density, cx),
                SettingsPage::Mcp => self.render_settings_mcp(&p, density, cx),
                SettingsPage::Plugins => self.render_settings_plugins(&p, density, cx),
                SettingsPage::Window => self.render_settings_window(&p, density, cx),
                SettingsPage::ConfigFile => self.render_settings_config_file(&p, density, cx),
            };
            div()
                .id("settings-content-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.))
                .min_h(px(0.))
                .overflow_y_scroll()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .max_w(px(CONTENT_MAX_WIDTH))
                        .px(px(CONTENT_PADDING_X))
                        .pt(px(20.))
                        .pb(px(40.))
                        .child(content),
                )
                .into_any_element()
        };
        div()
            .id("settings-view")
            .flex()
            .flex_1()
            .w_full()
            .min_w(px(0.))
            .min_h(px(0.))
            .bg(p.bg_canvas)
            .child(nav)
            .child(right)
            .into_any_element()
    }

    fn render_settings_nav(
        &mut self,
        p: &Palette,
        density: UiDensity,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut items: Vec<AnyElement> = Vec::new();
        for page in SettingsPage::ALL {
            let active = self.settings_ui.page == page;
            let title = t(page.title_key());
            let icon_color = if active { p.text_inverse } else { p.text_secondary };
            let row = div()
                .id(SharedString::from(format!("settings-nav-{}", page.id())))
                .role(Role::Button)
                .aria_label(title.clone())
                .aria_selected(active)
                .flex()
                .items_center()
                .gap(px(10.))
                .w_full()
                .h(px(density.nav_item_height()))
                .px(px(12.))
                .flex_shrink_0()
                .rounded(px(6.))
                .cursor_pointer()
                .text_size(px(14.))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active { p.text_inverse } else { p.text_secondary })
                .bg(if active { p.accent } else { p.bg_canvas })
                .hover(|style| {
                    if active {
                        style.bg(p.accent)
                    } else {
                        style.bg(p.bg_hover).text_color(p.text_primary)
                    }
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.set_settings_page(page, window, cx);
                }))
                .child(icon(page.icon(), 16.0, icon_color))
                .child(SharedString::from(title));
            items.push(row.into_any_element());
        }
        div()
            .id("settings-nav")
            .flex()
            .flex_col()
            .gap(px(1.))
            .w(px(222.))
            .h_full()
            .flex_shrink_0()
            .py(px(20.))
            .px(px(10.))
            .overflow_y_scroll()
            .children(items)
            .into_any_element()
    }

    // ------------------------------------------------------------------
    // Application
    // ------------------------------------------------------------------

    fn render_settings_application(
        &mut self,
        p: &Palette,
        _density: UiDensity,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let version = env!("CARGO_PKG_VERSION");
        let repo_url = env!("CARGO_PKG_REPOSITORY");
        let issues_url = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues");

        let logo = div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(6.))
            .w(px(240.))
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(58.))
                    .h(px(58.))
                    .rounded(px(14.))
                    .bg(p.accent)
                    .child(icon("terminal", 34.0, p.text_inverse)),
            )
            .child(
                div()
                    .text_size(px(28.))
                    .line_height(px(34.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from("Dotterm")),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(version.to_string())),
            );

        let links = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .max_w(px(400.))
            .child(link_card(
                p,
                "settings-link-github",
                "github",
                t("settings.app.link_github"),
                t("settings.app.link_github_desc"),
                cx,
                move |this, cx| this.open_external_url(repo_url, cx),
            ))
            .child(link_card(
                p,
                "settings-link-issues",
                "bug",
                t("settings.app.link_issues"),
                t("settings.app.link_issues_desc"),
                cx,
                move |this, cx| this.open_external_url(issues_url, cx),
            ))
            .child(link_card(
                p,
                "settings-link-folder",
                "folder",
                t("settings.app.link_folder"),
                t("settings.app.link_folder_desc"),
                cx,
                |this, cx| this.open_profiles_folder(cx),
            ));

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
            .width(CONTROL_WIDTH)
            .control(language_select)
            .render(p);

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(page_title(&t("settings.nav.application"), p))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(32.))
                    .w_full()
                    .mb(px(16.))
                    .child(logo)
                    .child(links),
            )
            .child(language_row)
            .into_any_element()
    }

    // ------------------------------------------------------------------
    // Appearance
    // ------------------------------------------------------------------

    fn render_settings_appearance(
        &mut self,
        p: &Palette,
        _density: UiDensity,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let font_input = self.settings_input(SettingsField::FontFamily);
        let size_input = self.settings_input(SettingsField::FontSize);
        let fallback_input = self.settings_input(SettingsField::FontFallback);
        let line_height_input = self.settings_input(SettingsField::LineHeight);
        let font_error = self.settings_field_error("font_family");
        let size_error = self.settings_field_error("font_size");
        let fallback_error = self.settings_field_error("font_fallback");
        let line_error = self.settings_field_error("line_height");

        let font_row = FormRow::new(t("settings.appearance.font"))
            .width(WIDE_CONTROL_WIDTH)
            .control(text_input_control(
                p,
                font_input,
                WIDE_CONTROL_WIDTH,
                font_error,
            ))
            .render(p);
        let size_row = FormRow::new(t("settings.appearance.font_size"))
            .width(WIDE_CONTROL_WIDTH)
            .control(text_input_control(
                p,
                size_input,
                WIDE_CONTROL_WIDTH,
                size_error,
            ))
            .render(p);

        let ligatures = self.settings.ligatures;
        let ligature_toggle = toggle_switch(
            "settings-appearance-ligatures",
            p,
            ligatures,
            cx,
            move |this, cx| this.set_font_ligatures(!ligatures, cx),
        );
        let ligature_row = FormRow::new(t("settings.appearance.ligatures"))
            .control(ligature_toggle)
            .render(p);

        let fallback_row = FormRow::new(t("settings.appearance.fallback"))
            .description(t("settings.appearance.fallback_desc"))
            .width(WIDE_CONTROL_WIDTH)
            .control(text_input_control(
                p,
                fallback_input,
                WIDE_CONTROL_WIDTH,
                fallback_error,
            ))
            .render(p);
        let line_row = FormRow::new(t("settings.appearance.line_height"))
            .description(t("settings.appearance.line_height_desc"))
            .width(CONTROL_WIDTH)
            .control(text_input_control(
                p,
                line_height_input,
                CONTROL_WIDTH,
                line_error,
            ))
            .render(p);

        let preview = render_font_preview(self.settings.clone(), &self.theme, p);

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(page_title(&t("settings.nav.appearance"), p))
            .child(font_row)
            .child(size_row)
            .child(ligature_row)
            .child(fallback_row)
            .child(line_row)
            .child(section_title(&t("settings.appearance.preview"), p))
            .child(
                div()
                    .w_full()
                    .max_w(px(560.))
                    .child(preview),
            )
            .into_any_element()
    }

    // ------------------------------------------------------------------
    // Terminal
    // ------------------------------------------------------------------

    fn render_settings_terminal(
        &mut self,
        p: &Palette,
        _density: UiDensity,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scroll = self.terminal_ui.scroll_on_input;
        let scroll_toggle = toggle_switch(
            "settings-terminal-scroll-on-input",
            p,
            scroll,
            cx,
            move |this, cx| this.set_terminal_scroll_on_input(!scroll, cx),
        );
        let scroll_row = FormRow::new(t("settings.terminal.scroll_on_input"))
            .description(t("settings.terminal.scroll_on_input_desc"))
            .control(scroll_toggle)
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
            .control(right_click_select)
            .render(p);

        let middle = self.terminal_ui.paste_on_middle_click;
        let middle_toggle = toggle_switch(
            "settings-terminal-middle-paste",
            p,
            middle,
            cx,
            move |this, cx| this.set_terminal_paste_on_middle_click(!middle, cx),
        );
        let middle_row = FormRow::new(t("settings.terminal.paste_on_middle_click"))
            .control(middle_toggle)
            .render(p);

        let cos = self.terminal_ui.copy_on_select;
        let cos_toggle = toggle_switch(
            "settings-terminal-copy-on-select",
            p,
            cos,
            cx,
            move |this, cx| this.set_terminal_copy_on_select(!cos, cx),
        );
        let cos_row = FormRow::new(t("settings.terminal.copy_on_select"))
            .control(cos_toggle)
            .render(p);

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(page_title(&t("settings.nav.terminal"), p))
            .child(section_title(&t("settings.terminal.group.keyboard"), p))
            .child(scroll_row)
            .child(section_title(&t("settings.terminal.group.mouse"), p))
            .child(right_click_row)
            .child(middle_row)
            .child(section_title(&t("settings.terminal.group.clipboard"), p))
            .child(cos_row)
            .into_any_element()
    }

    // ------------------------------------------------------------------
    // Color schemes
    // ------------------------------------------------------------------

    fn render_settings_colors(
        &mut self,
        p: &Palette,
        _density: UiDensity,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
            .width(WIDE_CONTROL_WIDTH)
            .control(mode_control)
            .render(p);

        // Current scheme card.
        let current_name = self
            .theme_registry
            .resolve(&base_id)
            .map(|theme| theme.name)
            .unwrap_or_else(|_| base_id.clone());
        let current_preview = self
            .theme_registry
            .resolve(&base_id)
            .ok()
            .map(|resolved| render_theme_preview(&resolved, &self.settings, p))
            .unwrap_or_else(|| div().into_any_element());
        let current_card = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .w_full()
            .max_w(px(600.))
            .mb(px(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(SharedString::from(t("settings.colors.current"))),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.text_secondary)
                            .child(SharedString::from(current_name)),
                    ),
            )
            .child(current_preview);

        let tab = self.settings_ui.color_tab;
        let tab_strip = tab_strip(
            p,
            vec![
                TabStripItem {
                    id: "settings-colors-tab-dark",
                    label: t("settings.colors.tab.dark"),
                    active: tab == ColorSchemeTab::Dark,
                    on_click: Box::new(|this, cx| {
                        this.toggle_color_tab(ColorSchemeTab::Dark, cx)
                    }),
                },
                TabStripItem {
                    id: "settings-colors-tab-light",
                    label: t("settings.colors.tab.light"),
                    active: tab == ColorSchemeTab::Light,
                    on_click: Box::new(|this, cx| {
                        this.toggle_color_tab(ColorSchemeTab::Light, cx)
                    }),
                },
            ],
            cx,
        );

        let search_entity = self.settings_input(SettingsField::ColorSearch);
        let search_box = search_input_box(p, search_entity);

        let query = self.settings_ui.color_search.trim().to_ascii_lowercase();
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
            if !query.is_empty()
                && !name.to_ascii_lowercase().contains(&query)
                && !id.to_ascii_lowercase().contains(&query)
            {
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
                .map(|theme| render_theme_preview(theme, &self.settings, p))
                .unwrap_or_else(|| div().into_any_element());
            let swatches = resolved
                .as_ref()
                .map(render_theme_swatches)
                .unwrap_or_else(|| div().into_any_element());
            let click_id = id.clone();
            let card = div()
                .id(SharedString::from(format!("settings-theme-{}", id)))
                .role(Role::Button)
                .aria_label(name.clone())
                .aria_selected(selected)
                .flex()
                .flex_col()
                .gap(px(6.))
                .w_full()
                .max_w(px(600.))
                .p(px(12.))
                .rounded(px(8.))
                .bg(p.bg_surface)
                .border_1()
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
                        .gap(px(10.))
                        .w_full()
                        .child(
                            div()
                                .text_size(px(14.))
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
                    .py(px(16.))
                    .text_size(px(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("settings.colors.no_matches")))
                    .into_any_element(),
            );
        }

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(page_title(&t("settings.nav.color_scheme"), p))
            .child(mode_row)
            .child(current_card)
            .child(tab_strip)
            .child(div().w_full().max_w(px(600.)).mb(px(12.)).child(search_box))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .w_full()
                    .children(rows),
            )
            .into_any_element()
    }

    // ------------------------------------------------------------------
    // Hotkeys
    // ------------------------------------------------------------------

    fn render_settings_hotkeys(
        &mut self,
        p: &Palette,
        _density: UiDensity,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let search_entity = self.settings_input(SettingsField::HotkeySearch);
        let search_box = search_input_box(p, search_entity);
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
                chips.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .h(px(28.))
                        .pl(px(8.))
                        .pr(px(3.))
                        .rounded(px(4.))
                        .bg(p.bg_surface)
                        .border_1()
                        .border_color(p.accent)
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(p.text_primary)
                                .child(SharedString::from(keys.clone())),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "hotkey-remove-{}-{}",
                                    spec.action, keys
                                )))
                                .role(Role::Button)
                                .aria_label(t("settings.hotkeys.remove"))
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(18.))
                                .h(px(18.))
                                .rounded(px(3.))
                                .cursor_pointer()
                                .hover(|style| style.bg(p.bg_hover).text_color(p.danger))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                    this.remove_hotkey_binding(&action, &keys_value, cx);
                                }))
                                .child(icon("close", 11.0, p.text_muted)),
                        )
                        .into_any_element(),
                );
            }
            for (idx, default_key) in defaults.iter().enumerate() {
                let configured_has_same = configured.iter().any(|keys| {
                    parse_key_combo(keys).is_some()
                        && parse_key_combo(keys) == parse_key_combo(default_key)
                });
                if configured_has_same {
                    continue;
                }
                let chip = div()
                    .id(SharedString::from(format!(
                        "hotkey-default-{}-{idx}",
                        spec.action
                    )))
                    .flex()
                    .items_center()
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(4.))
                    .bg(p.bg_surface)
                    .border_1()
                    .border_color(p.border_subtle)
                    .text_size(px(13.))
                    .text_color(p.text_secondary)
                    .child(SharedString::from((*default_key).to_string()));
                chips.push(tip(chip, t("settings.hotkeys.default_hint"), p).into_any_element());
            }
            if capture_action.as_deref() == Some(spec.action) {
                chips.push(
                    div()
                        .id(SharedString::from(format!("hotkey-capture-{}", spec.action)))
                        .role(Role::Button)
                        .aria_label(t("settings.hotkeys.capture_hint"))
                        .flex()
                        .items_center()
                        .h(px(28.))
                        .px(px(10.))
                        .rounded(px(4.))
                        .bg(p.accent_tint)
                        .border_1()
                        .border_color(p.accent)
                        .text_size(px(13.))
                        .text_color(p.accent)
                        .cursor_pointer()
                        .hover(|style| style.bg(p.bg_hover))
                        .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                            this.cancel_hotkey_capture(cx);
                        }))
                        .child(SharedString::from(t("settings.hotkeys.capture_hint")))
                        .into_any_element(),
                );
            } else {
                let action = spec.action.to_string();
                chips.push(
                    div()
                        .id(SharedString::from(format!("hotkey-add-{}", spec.action)))
                        .role(Role::Button)
                        .aria_label(t("settings.hotkeys.add"))
                        .flex()
                        .items_center()
                        .h(px(28.))
                        .px(px(6.))
                        .rounded(px(4.))
                        .text_size(px(13.))
                        .text_color(p.text_muted)
                        .cursor_pointer()
                        .hover(|style| style.bg(p.bg_hover).text_color(p.text_primary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            this.begin_hotkey_capture(&action, cx);
                        }))
                        .child(SharedString::from(t("settings.hotkeys.add")))
                        .into_any_element(),
                );
            }
            let chips_box = div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(6.))
                .w_full()
                .children(chips);
            let row = div()
                .w_full()
                .border_b_1()
                .border_color(p.border_subtle)
                .child(
                    FormRow::new(label)
                        .width(WIDE_CONTROL_WIDTH)
                        .control(chips_box)
                        .render(p),
                );
            rows.push(row.into_any_element());
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .py(px(20.))
                    .text_size(px(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("settings.hotkeys.no_matches")))
                    .into_any_element(),
            );
        }

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(page_title(&t("settings.nav.hotkeys"), p))
            .child(div().w_full().max_w(px(600.)).child(search_box))
            .children(capture_error.map(|message| {
                div()
                    .mt(px(8.))
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .text_color(p.danger)
                    .child(SharedString::from(message))
            }))
            .child(div().flex().flex_col().w_full().mt(px(12.)).children(rows))
            .into_any_element()
    }

    // ------------------------------------------------------------------
    // MCP Server
    // ------------------------------------------------------------------

    fn render_settings_mcp(
        &mut self,
        p: &Palette,
        _density: UiDensity,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let form = self.settings_ui.mcp_form.clone();
        let active_tab = self.settings_ui.mcp_tab;
        let (inline_errors, unmapped_diagnostics) = mcp_inline_errors(
            &self.settings_ui.mcp_issues,
            &self.settings_ui.diagnostics,
        );
        let mut issue_tabs = [false; 5];
        for field in inline_errors.keys() {
            let tab_id = crate::settings_config::mcp_tab_for_issue_field(field);
            if let Some(idx) = McpTab::ALL.iter().position(|tab| tab.id() == tab_id) {
                issue_tabs[idx] = true;
            }
        }

        let mut rows: Vec<AnyElement> = Vec::new();
        match active_tab {
            McpTab::Basic => {
                let enabled = form.enabled;
                let enabled_toggle = toggle_switch(
                    "settings-mcp-enabled",
                    p,
                    enabled,
                    cx,
                    move |this, cx| this.set_mcp_form_bool(move |f| f.enabled = !enabled, cx),
                );
                rows.push(mcp_form_row(
                    p,
                    t("settings.mcp.enabled"),
                    Some(t("settings.mcp.enabled_desc")),
                    enabled_toggle,
                    mcp_errors_for(&inline_errors, "enabled"),
                ));

                let stdio = form.stdio;
                let stdio_toggle = toggle_switch(
                    "settings-mcp-stdio",
                    p,
                    stdio,
                    cx,
                    move |this, cx| this.set_mcp_form_bool(move |f| f.stdio = !stdio, cx),
                );
                rows.push(mcp_form_row(
                    p,
                    t("settings.mcp.transport.stdio"),
                    Some(t("settings.mcp.transport.stdio_desc")),
                    stdio_toggle,
                    Vec::new(),
                ));

                let http = form.streamable_http;
                let http_toggle = toggle_switch(
                    "settings-mcp-http",
                    p,
                    http,
                    cx,
                    move |this, cx| {
                        this.set_mcp_form_bool(move |f| f.streamable_http = !http, cx)
                    },
                );
                rows.push(mcp_form_row(
                    p,
                    t("settings.mcp.transport.http"),
                    Some(t("settings.mcp.transport.http_desc")),
                    http_toggle,
                    mcp_errors_for(&inline_errors, "transports"),
                ));

                let auto_start = form.auto_start;
                let auto_toggle = toggle_switch(
                    "settings-mcp-auto-start",
                    p,
                    auto_start,
                    cx,
                    move |this, cx| {
                        this.set_mcp_form_bool(move |f| f.auto_start = !auto_start, cx)
                    },
                );
                rows.push(mcp_form_row(
                    p,
                    t("settings.mcp.auto_start"),
                    Some(t("settings.mcp.auto_start_desc")),
                    auto_toggle,
                    mcp_errors_for(&inline_errors, "auto_start"),
                ));
            }
            McpTab::ListenAuth => {
                let bind_errors = mcp_errors_for(&inline_errors, "bind");
                let bind_invalid = mcp_has_error(&bind_errors);
                rows.push(mcp_form_row(
                    p,
                    t("settings.mcp.bind"),
                    Some(t("settings.mcp.bind_desc")),
                    input_box(
                        p,
                        self.settings_input(SettingsField::McpBind),
                        WIDE_CONTROL_WIDTH,
                        bind_invalid,
                    ),
                    bind_errors,
                ));

                let allow_non_loopback = form.allow_non_loopback;
                let non_loopback_toggle = toggle_switch(
                    "settings-mcp-allow-non-loopback",
                    p,
                    allow_non_loopback,
                    cx,
                    move |this, cx| {
                        this.set_mcp_form_bool(
                            move |f| f.allow_non_loopback = !allow_non_loopback,
                            cx,
                        )
                    },
                );
                rows.push(mcp_form_row(
                    p,
                    t("settings.mcp.allow_non_loopback"),
                    Some(t("settings.mcp.allow_non_loopback_desc")),
                    non_loopback_toggle,
                    mcp_errors_for(&inline_errors, "allow_non_loopback"),
                ));

                let token_errors = mcp_errors_for(&inline_errors, "token_secret");
                let token_invalid = mcp_has_error(&token_errors);
                rows.push(mcp_form_row(
                    p,
                    t("settings.mcp.token_secret"),
                    Some(t("settings.mcp.token_secret_desc")),
                    input_box(
                        p,
                        self.settings_input(SettingsField::McpTokenSecret),
                        WIDE_CONTROL_WIDTH,
                        token_invalid,
                    ),
                    token_errors,
                ));
            }
            McpTab::Access => {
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
                    rows.push(mcp_form_row(
                        p,
                        t(title_key),
                        Some(t(desc_key)),
                        input_box(
                            p,
                            self.settings_input(settings_field),
                            WIDE_CONTROL_WIDTH,
                            invalid,
                        ),
                        errors,
                    ));
                }
            }
            McpTab::Limits => {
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
                    rows.push(mcp_form_row(
                        p,
                        t(title_key),
                        Some(t(desc_key)),
                        input_box(
                            p,
                            self.settings_input(settings_field),
                            WIDE_CONTROL_WIDTH,
                            invalid,
                        ),
                        errors,
                    ));
                }
            }
            McpTab::Permissions => {
                let deny_default = form.permissions_default_deny;
                let default_control = segmented_control(
                    p,
                    "settings-mcp-default-policy",
                    vec![
                        (t("settings.mcp.permissions.allow"), !deny_default),
                        (t("settings.mcp.permissions.deny"), deny_default),
                    ],
                    cx,
                    move |this, idx, cx| {
                        this.set_mcp_form_bool(
                            move |f| f.permissions_default_deny = idx == 1,
                            cx,
                        );
                    },
                );
                rows.push(mcp_form_row(
                    p,
                    t("settings.mcp.permissions.default"),
                    Some(t("settings.mcp.permissions.default_desc")),
                    default_control,
                    mcp_errors_for(&inline_errors, "permissions.default"),
                ));
                for (field, settings_field, title_key, desc_key) in [
                    (
                        "permissions.tools_allow",
                        SettingsField::McpToolsAllow,
                        "settings.mcp.permissions.tools_allow",
                        "settings.mcp.permissions.tools_allow_desc",
                    ),
                    (
                        "permissions.tools_deny",
                        SettingsField::McpToolsDeny,
                        "settings.mcp.permissions.tools_deny",
                        "settings.mcp.permissions.tools_deny_desc",
                    ),
                ] {
                    let errors = mcp_errors_for(&inline_errors, field);
                    let invalid = mcp_has_error(&errors);
                    rows.push(mcp_form_row(
                        p,
                        t(title_key),
                        Some(t(desc_key)),
                        input_box(
                            p,
                            self.settings_input(settings_field),
                            WIDE_CONTROL_WIDTH,
                            invalid,
                        ),
                        errors,
                    ));
                }
            }
        }

        let status = render_save_status(
            p,
            self.settings_ui.save_status,
            self.settings_ui.save_error.as_deref(),
        );
        let save_button = primary_button(
            p,
            "settings-mcp-save",
            t("settings.mcp.save"),
            "check",
            self.settings_ui.save_status != SaveStatus::Saving,
            cx,
            |this, window, cx| this.save_mcp_form(window, cx),
        );
        let reset_button = secondary_button(
            p,
            "settings-mcp-reset",
            t("settings.reset"),
            "rotate",
            cx,
            |this, _window, cx| this.reset_mcp_form(cx),
        );

        let mut diagnostic_rows: Vec<AnyElement> = Vec::new();
        for (message, is_error) in unmapped_diagnostics {
            diagnostic_rows.push(
                div()
                    .text_size(px(13.))
                    .text_color(if is_error { p.danger } else { p.warning })
                    .child(SharedString::from(message))
                    .into_any_element(),
            );
        }

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(
                div()
                    .h(px(36.))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(SharedString::from(t("settings.nav.mcp"))),
                    ),
            )
            .child(
                div()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.text_muted)
                            .child(SharedString::from(t("settings.mcp.description"))),
                    ),
            )
            .child(
                div()
                    .mt(px(10.))
                    .child(mcp_tab_strip(p, active_tab, issue_tabs, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_h(px(MCP_BODY_MIN_HEIGHT))
                    .pt(px(12.))
                    .children(rows),
            )
            .children((!diagnostic_rows.is_empty()).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .w_full()
                    .mt(px(8.))
                    .children(diagnostic_rows)
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(10.))
                    .w_full()
                    .mt(px(16.))
                    .h(px(52.))
                    .border_t_1()
                    .border_color(p.border_subtle)
                    .children(status)
                    .child(reset_button)
                    .child(save_button),
            )
            .into_any_element()
    }

    // ------------------------------------------------------------------
    // Plugins
    // ------------------------------------------------------------------

    fn render_settings_plugins(
        &mut self,
        p: &Palette,
        _density: UiDensity,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let plugins = self.plugin_host.plugin_page_rows(&self.plugins);
        let folder_button = secondary_button(
            p,
            "settings-plugins-folder",
            t("settings.plugins.folder"),
            "folder",
            cx,
            |this, _window, cx| this.open_plugins_folder(cx),
        );
        // Fixed 60px header (title 32 + description 20) keeps row geometry
        // stable for the plugins e2e module.
        let header = div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(24.))
            .w_full()
            .h(px(60.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .h(px(32.))
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(24.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(SharedString::from(t("settings.nav.plugins"))),
                            ),
                    )
                    .child(
                        div()
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(p.text_muted)
                                    .child(SharedString::from(t("settings.plugins.description"))),
                            ),
                    ),
            )
            .child(folder_button);

        let body: AnyElement = if plugins.is_empty() {
            info_card(
                p,
                "puzzle",
                t("settings.plugins.empty_title"),
                t("settings.plugins.empty_desc"),
                None,
            )
        } else {
            let mut rows: Vec<AnyElement> = Vec::new();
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
                let kind_label = if plugin.kind == dotterm_protocol::PluginKind::Builtin {
                    t("settings.plugins.kind.builtin")
                } else {
                    t("settings.plugins.kind.external")
                };
                let targets: Vec<&str> =
                    plugin.targets.iter().map(|target| target.as_str()).collect();
                let targets_line = if targets.is_empty() {
                    String::new()
                } else {
                    t_args(
                        "settings.plugins.targets",
                        &[("targets", targets.join(", "))],
                    )
                };
                let contrib_summary = {
                    let contributions = if plugin.kind == dotterm_protocol::PluginKind::Builtin
                        && plugin.contributions.command_bar.is_none()
                        && plugin.contributions.status_bar.is_empty()
                        && plugin.contributions.toolbar.is_empty()
                        && plugin.contributions.actions.is_empty()
                        && plugin.contributions.cli_commands.is_empty()
                        && plugin.contributions.quick_commands.is_empty()
                    {
                        // Disabled builtin rows carry empty contributions from
                        // Core; show what the embedded manifest declares.
                        dotterm_builtin_plugins::manifest_for(&plugin.id)
                            .map(|manifest| manifest.wire_contributions())
                            .unwrap_or_default()
                    } else {
                        plugin.contributions.clone()
                    };
                    plugin_contributions_summary(&contributions)
                };
                let contrib_line = if contrib_summary.is_empty() {
                    t_args(
                        "settings.plugins.contributions",
                        &[("summary", t("settings.plugins.contrib.none"))],
                    )
                } else {
                    t_args(
                        "settings.plugins.contributions",
                        &[("summary", contrib_summary.join(", "))],
                    )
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

                let mut meta = div().flex().items_center().gap(px(12.)).child(
                    div()
                        .text_size(px(13.))
                        .text_color(p.text_secondary)
                        .child(SharedString::from(contrib_line)),
                );
                if !targets_line.is_empty() {
                    meta = meta.child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.text_muted)
                            .child(SharedString::from(targets_line)),
                    );
                }
                let mut info = div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(SharedString::from(plugin.name.clone())),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(p.text_muted)
                                    .child(SharedString::from(plugin.version.clone())),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(p.text_secondary)
                                    .child(SharedString::from(kind_label)),
                            ),
                    )
                    .children(plugin.description.clone().map(|desc| {
                        div()
                            .text_size(px(13.))
                            .text_color(p.text_muted)
                            .child(SharedString::from(desc))
                    }))
                    .child(meta);
                for (message, is_error) in diagnostics {
                    info = info.child(
                        div()
                            .text_size(px(13.))
                            .text_color(if is_error { p.danger } else { p.warning })
                            .child(SharedString::from(message)),
                    );
                }
                if let Some(error) = plugin.last_error.clone() {
                    info = info.child(
                        div()
                            .text_size(px(13.))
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
                    .gap(px(12.))
                    .w_full()
                    .min_h(px(92.))
                    .px(px(14.))
                    .py(px(12.))
                    .rounded(px(8.))
                    .bg(p.bg_surface)
                    .border_1()
                    .border_color(p.border_subtle)
                    .child(icon("puzzle", 18.0, p.text_secondary))
                    .child(info)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .gap(px(6.))
                            .w(px(96.))
                            .flex_shrink_0()
                            .child(toggle)
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(state_color)
                                    .child(SharedString::from(state_label)),
                            ),
                    );
                rows.push(row.into_any_element());
            }
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .w_full()
                .children(rows)
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(header)
            .child(div().w_full().mt(px(12.)).child(body))
            .into_any_element()
    }

    fn render_settings_config_sync(
        &mut self,
        p: &Palette,
        _density: UiDensity,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let folder_button = secondary_button(
            p,
            "settings-config-sync-folder",
            t("settings.app.link_folder"),
            "folder",
            cx,
            |this, _window, cx| this.open_profiles_folder(cx),
        );
        div()
            .flex()
            .flex_col()
            .w_full()
            .child(page_title(&t("settings.nav.config_sync"), p))
            .child(info_card(
                p,
                "cloud",
                t("settings.config_sync.title"),
                t("settings.config_sync.desc"),
                Some(folder_button),
            ))
            .into_any_element()
    }

    // ------------------------------------------------------------------
    // Window
    // ------------------------------------------------------------------

    fn render_settings_window(
        &mut self,
        p: &Palette,
        _density: UiDensity,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui_font_input = self.settings_input(SettingsField::UiFont);
        let ui_size_input = self.settings_input(SettingsField::UiSize);
        let ui_font_error = self.settings_field_error("ui_font");
        let ui_size_error = self.settings_field_error("ui_size");
        let density = self.density;
        let density_control = segmented_control(
            p,
            "settings-window-density",
            vec![
                (t("settings.window.density_option.compact"), density == UiDensity::Compact),
                (t("settings.window.density_option.cozy"), density == UiDensity::Cozy),
                (
                    t("settings.window.density_option.comfortable"),
                    density == UiDensity::Comfortable,
                ),
            ],
            cx,
            |this, idx, cx| {
                let next = match idx {
                    0 => UiDensity::Compact,
                    1 => UiDensity::Cozy,
                    _ => UiDensity::Comfortable,
                };
                this.set_density(next, cx);
            },
        );
        let restore = self.settings.restore_layout;
        let restore_toggle = toggle_switch(
            "settings-window-restore-layout",
            p,
            restore,
            cx,
            move |this, cx| this.set_restore_layout(!restore, cx),
        );

        let density_row = FormRow::new(t("settings.window.density"))
            .description(t("settings.window.density_desc"))
            .width(WIDE_CONTROL_WIDTH)
            .control(density_control)
            .render(p);
        let ui_font_row = FormRow::new(t("settings.window.ui_font"))
            .description(t("settings.window.ui_font_desc"))
            .width(WIDE_CONTROL_WIDTH)
            .control(text_input_control(
                p,
                ui_font_input,
                WIDE_CONTROL_WIDTH,
                ui_font_error,
            ))
            .render(p);
        let ui_size_row = FormRow::new(t("settings.window.ui_size"))
            .description(t("settings.window.ui_size_desc"))
            .width(CONTROL_WIDTH)
            .control(text_input_control(
                p,
                ui_size_input,
                CONTROL_WIDTH,
                ui_size_error,
            ))
            .render(p);
        let restore_row = FormRow::new(t("settings.window.restore_layout"))
            .description(t("settings.window.restore_layout_desc"))
            .control(restore_toggle)
            .render(p);

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(page_title(&t("settings.nav.window"), p))
            .child(density_row)
            .child(ui_font_row)
            .child(ui_size_row)
            .child(restore_row)
            .into_any_element()
    }

    // ------------------------------------------------------------------
    // Raw config file
    // ------------------------------------------------------------------

    fn render_settings_config_file(
        &mut self,
        p: &Palette,
        _density: UiDensity,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text = self.settings_ui.config_text.clone();
        let valid = crate::settings_config::config_text_is_valid(&text);
        let config_input = self.settings_ui.config_input.clone();
        let defaults_input = self.settings_ui.config_defaults_input.clone();
        let show_defaults = self.settings_ui.show_config_defaults;
        let status = render_save_status(
            p,
            self.settings_ui.save_status,
            self.settings_ui.save_error.as_deref(),
        );
        let diagnostics: Vec<(String, String)> = self
            .settings_ui
            .diagnostics
            .iter()
            .filter(|d| d.severity == "error" || d.severity == "warning")
            .map(|d| (d.severity.clone(), d.message.clone()))
            .collect();

        let editor_box = div()
            .id("settings-config-editor")
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .h(px(480.))
            .rounded(px(4.))
            .bg(p.bg_surface)
            .border_1()
            .border_color(if valid { p.border_default } else { p.danger })
            .p(px(10.))
            .overflow_hidden()
            .font_family(mono_font())
            .text_size(px(13.))
            .text_color(p.text_primary)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .items_start()
                    .children(config_input.map(|input| super::util::textarea_widget(&input))),
            );

        let mut columns: Vec<AnyElement> = vec![editor_box.into_any_element()];
        if show_defaults {
            let defaults_box = div()
                .id("settings-config-defaults")
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.))
                .h(px(480.))
                .rounded(px(4.))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.border_subtle)
                .p(px(10.))
                .overflow_hidden()
                .font_family(mono_font())
                .text_size(px(13.))
                .text_color(p.text_secondary)
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h(px(0.))
                        .items_start()
                        .children(defaults_input.map(|input| super::util::textarea_widget(&input))),
                );
            columns.push(defaults_box.into_any_element());
        }

        let save_button = if valid {
            primary_button(
                p,
                "settings-config-save",
                t("settings.config_file.save"),
                "check",
                self.settings_ui.save_status != SaveStatus::Saving,
                cx,
                |this, _window, cx| this.save_config_text(cx),
            )
        } else {
            primary_button(
                p,
                "settings-config-save",
                t("settings.config_file.invalid_syntax"),
                "alert",
                false,
                cx,
                |_, _, _| {},
            )
        };
        let defaults_toggle_label = if show_defaults {
            t("settings.config_file.hide_defaults")
        } else {
            t("settings.config_file.show_defaults")
        };
        let defaults_button = secondary_button(
            p,
            "settings-config-show-defaults",
            defaults_toggle_label,
            "book",
            cx,
            |this, _window, cx| this.toggle_config_defaults(cx),
        );
        let open_button = secondary_button(
            p,
            "settings-config-open-file",
            t("settings.config_file.show_file"),
            "external-link",
            cx,
            |this, _window, cx| this.open_global_in_editor(cx),
        );

        let mut diagnostic_rows: Vec<AnyElement> = Vec::new();
        for (severity, message) in diagnostics {
            let color = if severity == "warning" { p.warning } else { p.danger };
            diagnostic_rows.push(
                div()
                    .text_size(px(13.))
                    .text_color(color)
                    .child(SharedString::from(message))
                    .into_any_element(),
            );
        }

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(page_title(&t("settings.nav.config_file"), p))
            .child(page_description(&t("settings.config_file.description"), p))
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .w_full()
                    .children(columns),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .w_full()
                    .mt(px(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .min_w(px(0.))
                            .children(status),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .justify_end()
                            .gap(px(8.))
                            .flex_shrink_0()
                            .child(defaults_button)
                            .child(open_button)
                            .child(save_button),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .w_full()
                    .mt(px(8.))
                    .children(diagnostic_rows),
            )
            .into_any_element()
    }

    // ------------------------------------------------------------------
    // Anchored dropdown overlay (language / right click)
    // ------------------------------------------------------------------

    pub(super) fn render_settings_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.settings_ui.open {
            return None;
        }
        let dd = self.settings_ui.dropdown?;
        let p = Palette::from_theme(&self.theme);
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
            .unwrap_or(CONTROL_WIDTH)
            .clamp(160.0, 520.0);
        let panel = self.select_dropdown_panel(&p, dd.kind, width, options, dd.highlighted, cx);
        let menu = match anchor {
            Some(target) => deferred(
                anchored()
                    .attach(target, Anchor::BottomLeft)
                    .anchor(Anchor::TopLeft)
                    .offset(point(px(0.), px(DROPDOWN_OFFSET_Y)))
                    .snap_to_window_with_margin(px(8.))
                    .child(panel),
            )
            .with_priority(10)
            .into_any_element(),
            None => deferred(
                anchored()
                    .position(point(px(254.), px(120.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(panel),
            )
            .with_priority(10)
            .into_any_element(),
        };
        let close_dropdown = |this: &mut GuiApp, _event: &gpui::MouseDownEvent, _window: &mut Window, cx: &mut Context<GuiApp>| {
            this.settings_ui.dropdown = None;
            cx.notify();
        };
        Some(
            div()
                .id("settings-dropdown-backdrop")
                .absolute()
                .left(px(0.))
                .top(px(0.))
                .w(px(vw))
                .h(px(vh))
                .on_mouse_down(MouseButton::Left, cx.listener(close_dropdown))
                .on_mouse_down(MouseButton::Right, cx.listener(close_dropdown))
                .child(menu)
                .into_any_element(),
        )
    }
}

// ---------------------------------------------------------------------------
// Shared widget helpers
// ---------------------------------------------------------------------------

fn plugin_contributions_summary(
    contributions: &dotterm_protocol::PluginContributions,
) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    if contributions.command_bar.is_some() {
        parts.push(t("settings.plugins.contrib.command_bar"));
    }
    if contributions.command_bar.as_ref().is_some_and(|cb| !cb.quick_commands.is_empty()) {
        let count = contributions
            .command_bar
            .as_ref()
            .map(|cb| cb.quick_commands.len())
            .unwrap_or(0);
        parts.push(format!("{} {}", t("settings.plugins.contrib.quick_commands"), count));
    }
    if !contributions.status_bar.is_empty() {
        parts.push(format!(
            "{} {}",
            t("settings.plugins.contrib.status_bar"),
            contributions.status_bar.len()
        ));
    }
    if !contributions.toolbar.is_empty() {
        parts.push(format!(
            "{} {}",
            t("settings.plugins.contrib.toolbar"),
            contributions.toolbar.len()
        ));
    }
    if !contributions.actions.is_empty() {
        parts.push(format!(
            "{} {}",
            t("settings.plugins.contrib.actions"),
            contributions.actions.len()
        ));
    }
    if !contributions.cli_commands.is_empty() {
        parts.push(format!(
            "{} {}",
            t("settings.plugins.contrib.cli_commands"),
            contributions.cli_commands.len()
        ));
    }
    if contributions.command_bar.is_none() && !contributions.quick_commands.is_empty() {
        parts.push(format!(
            "{} {}",
            t("settings.plugins.contrib.quick_commands"),
            contributions.quick_commands.len()
        ));
    }
    parts
}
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
    issue_tabs: [bool; 5],
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let mut tabs: Vec<AnyElement> = Vec::new();
    for (idx, tab) in McpTab::ALL.into_iter().enumerate() {
        let selected = tab == active;
        let title = t(tab.title_key());
        let has_error = issue_tabs[idx];
        tabs.push(
            div()
                .id(SharedString::from(format!("settings-mcp-tab-{}", tab.id())))
                .role(Role::Button)
                .aria_label(title.clone())
                .aria_selected(selected)
                .flex()
                .flex_col()
                .items_center()
                .w(px(MCP_TAB_WIDTH))
                .h_full()
                .flex_shrink_0()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.set_mcp_tab(tab, window, cx);
                }))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(if selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(if selected {
                                    p.text_primary
                                } else {
                                    p.text_secondary
                                })
                                .child(SharedString::from(title)),
                        )
                        .children(has_error.then(|| {
                            div()
                                .w(px(6.))
                                .h(px(6.))
                                .rounded_full()
                                .bg(p.danger)
                        })),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(2.))
                        .bg(if selected { p.accent } else { p.bg_canvas }),
                )
                .into_any_element(),
        );
    }
    div()
        .flex()
        .items_end()
        .w_full()
        .h(px(MCP_TAB_HEIGHT))
        .border_b_1()
        .border_color(p.border_subtle)
        .children(tabs)
        .into_any_element()
}

/// Tabby form row for the MCP form: fixed 320px control column aligned across
/// all five tabs, with inline 13px validation messages under the control.
fn mcp_form_row(
    p: &Palette,
    title: String,
    description: Option<String>,
    control: AnyElement,
    errors: Vec<(String, bool)>,
) -> AnyElement {
    let mut row = div().flex().items_start().gap(px(24.)).w_full().py(px(7.));
    row = if errors.is_empty() {
        row.h(px(MCP_ROW_HEIGHT))
    } else {
        row.min_h(px(MCP_ROW_HEIGHT))
    };
    row.child(
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .flex_1()
            .min_w(px(0.))
            .pt(px(6.))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(SharedString::from(title)),
            )
            .children(description.map(|desc| {
                div()
                    .text_size(px(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(desc))
            })),
    )
    .child(
        div()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(4.))
            .w(px(WIDE_CONTROL_WIDTH))
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .w_full()
                    .h(px(34.))
                    .child(control),
            )
            .children(errors.into_iter().map(|(message, is_error)| {
                div()
                    .text_size(px(13.))
                    .text_color(if is_error { p.danger } else { p.warning })
                    .child(SharedString::from(message))
            })),
    )
    .into_any_element()
}

// ---------------------------------------------------------------------------
// Terminal previews / theme swatches
// ---------------------------------------------------------------------------

struct PreviewStyle {
    font_family: String,
    font_size: f32,
    line_height: f32,
    ligatures: bool,
    bg: gpui::Rgba,
    fg: gpui::Rgba,
    prompt: gpui::Rgba,
    green: gpui::Rgba,
    yellow: gpui::Rgba,
    cyan: gpui::Rgba,
    magenta: gpui::Rgba,
}

fn render_preview(style: &PreviewStyle) -> AnyElement {
    let line_h = (style.font_size * style.line_height).max(style.font_size + 3.0);
    let mut container = div()
        .flex()
        .flex_col()
        .w_full()
        .rounded(px(6.))
        .p(px(10.))
        .bg(style.bg)
        .font_family(style.font_family.clone())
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
                    .font_weight(if bold {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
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
        .child(line(vec![
            ("> ".to_string(), style.prompt, true),
            ("█".to_string(), style.prompt, false),
        ]))
        .into_any_element()
}

fn render_font_preview(settings: GuiSettings, theme: &dotterm_theme::ResolvedTheme, p: &Palette) -> AnyElement {
    let _ = p;
    let style = PreviewStyle {
        font_family: settings.mono_font,
        font_size: settings.mono_size,
        line_height: settings.line_height,
        ligatures: settings.ligatures,
        bg: to_gpui(theme.token(TokenKey::BgTerminal)),
        fg: to_gpui(theme.token(TokenKey::TextPrimary)),
        prompt: to_gpui(theme.token(TokenKey::AccentPrimary)),
        green: to_gpui(theme.ansi.green),
        yellow: to_gpui(theme.ansi.yellow),
        cyan: to_gpui(theme.ansi.cyan),
        magenta: to_gpui(theme.ansi.magenta),
    };
    render_preview(&style)
}

fn render_theme_preview(
    theme: &dotterm_theme::ResolvedTheme,
    settings: &GuiSettings,
    _p: &Palette,
) -> AnyElement {
    let style = PreviewStyle {
        font_family: settings.mono_font.clone(),
        font_size: settings.mono_size.clamp(11.0, 16.0),
        line_height: settings.line_height.clamp(1.1, 1.6),
        ligatures: settings.ligatures,
        bg: to_gpui(theme.token(TokenKey::BgTerminal)),
        fg: to_gpui(theme.token(TokenKey::TextPrimary)),
        prompt: to_gpui(theme.token(TokenKey::AccentPrimary)),
        green: to_gpui(theme.ansi.green),
        yellow: to_gpui(theme.ansi.yellow),
        cyan: to_gpui(theme.ansi.cyan),
        magenta: to_gpui(theme.ansi.magenta),
    };
    render_preview(&style)
}

fn render_theme_swatches(theme: &dotterm_theme::ResolvedTheme) -> AnyElement {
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
        .gap(px(3.))
        .w(px(118.))
        .children(colors.into_iter().map(|color| {
            div()
                .w(px(9.))
                .h(px(9.))
                .rounded_full()
                .bg(to_gpui(color))
                .into_any_element()
        }))
        .into_any_element()
}
