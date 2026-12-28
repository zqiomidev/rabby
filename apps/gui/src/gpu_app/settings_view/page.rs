//! Settings view rendering — page.

use super::*;

impl GuiApp {
    pub(in crate::gpu_app) fn render_settings_view(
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
            // Scheme B: the settings surface insets the nav panel and the
            // content column with a small canvas gutter; the nav renders as
            // an independent rounded card instead of a flush edge column.
            .p(p.metric_rem(MetricsKey::SpaceSm))
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .child(nav)
            .child(right)
            .into_any_element()
    }

}

/// Fallback x offset (base logical px) for settings dropdown panels when no
/// measured trigger anchor is available: outer gutter + embedded nav card +
/// gap + a small visual inset.
pub(in crate::gpu_app) fn settings_dropdown_fallback_left(p: &Palette) -> f32 {
    p.metric(MetricsKey::SpaceSm) * 3.0 + p.metric(MetricsKey::NavWidth)
}
impl GuiApp {
    pub(super) fn render_settings_nav(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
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
                    this.select_settings_page(page, window, cx);
                }))
                .child(ui_icon_nav_item(page.icon(), p, icon_color))
                .child(SharedString::from(title));
            items.push(row.into_any_element());
        }
        div()
            .id("settings-nav")
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::NavGap))
            .w(p.metric_rem(MetricsKey::NavWidth))
            .flex_shrink_0()
            .py(p.metric_rem(MetricsKey::SpaceMd))
            .px(p.metric_rem(MetricsKey::SpaceSm))
            .rounded(p.metric_rem(MetricsKey::RadiusLg))
            .bg(p.bg_surface)
            .border(border_w(p))
            .border_color(p.border_subtle)
            .overflow_hidden()
            .children(items)
            .into_any_element()
    }
}

impl GuiApp {
    /// Nav click entry point: drop transient config-panel dropdown state and
    /// hidden focus before switching pages, then focus the new page root.
    pub(in crate::gpu_app) fn select_settings_page(
        &mut self,
        page: SettingsPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_ui.page != page {
            self.settings_ui.config_panels.dropdown = None;
        }
        self.set_settings_page(page, window, cx);
        self.focus_root(window, cx);
        cx.notify();
    }

    // ------------------------------------------------------------------
    // General (former Application + Window pages)
    // ------------------------------------------------------------------

}

