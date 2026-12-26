//! Declarative plugin toolbar actions (docs/10 §6.4).
//!
//! Plugins only contribute data (`PluginToolbarItem`): Core exposes the list
//! via `plugin.list` and dispatches clicks via `plugin.action` to the plugin
//! process with a bounded timeout. No plugin GUI code is ever loaded here.
//! To keep the session toolbar minimal, plugin buttons live behind a single
//! "more" overflow menu instead of adding buttons to the main toolbar.

use gpui::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _,
};
use dotterm_protocol::PluginToolbarItem;

use super::icons::icon;
use super::util::{mono_font, tip, Palette, RADIUS_LG, RADIUS_MD};
use super::{ConnectionStatus, GuiApp, Pending};
use crate::i18n::t;

const MENU_ROW_HEIGHT: f32 = 34.0;
const MENU_WIDTH: f32 = 240.0;

/// One declared toolbar action together with its owning plugin id.
#[derive(Debug, Clone)]
pub(super) struct PluginToolbarAction {
    pub plugin_id: String,
    pub item: PluginToolbarItem,
}

impl GuiApp {
    /// Declarative session-toolbar items from enabled, valid plugins. Invalid
    /// or disabled plugins expose no buttons; unknown locations are ignored.
    pub(super) fn plugin_toolbar_items(&self) -> Vec<PluginToolbarAction> {
        let mut out = Vec::new();
        for plugin in &self.plugins {
            if !plugin.enabled || !plugin.valid {
                continue;
            }
            for item in &plugin.contributions.toolbar {
                if item.location != "session_toolbar_more" {
                    continue;
                }
                // Toolbar items must reference a declared action.
                if !plugin
                    .contributions
                    .actions
                    .iter()
                    .any(|a| a.id == item.action)
                {
                    continue;
                }
                out.push(PluginToolbarAction {
                    plugin_id: plugin.id.clone(),
                    item: item.clone(),
                });
            }
        }
        out.sort_by(|a, b| {
            a.plugin_id
                .cmp(&b.plugin_id)
                .then_with(|| a.item.id.cmp(&b.item.id))
        });
        out
    }

    pub(super) fn toggle_plugin_menu(&mut self, cx: &mut Context<Self>) {
        if self.plugin_toolbar_items().is_empty() {
            self.plugin_menu_open = false;
            return;
        }
        self.plugin_menu_open = !self.plugin_menu_open;
        cx.notify();
    }

    pub(super) fn invoke_plugin_action(
        &mut self,
        plugin_id: &str,
        action_id: &str,
        session_id: &str,
        cx: &mut Context<Self>,
    ) {
        self.plugin_menu_open = false;
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_plugin"), cx);
            cx.notify();
            return;
        }
        let rid = self
            .ipc
            .plugin_action(plugin_id, action_id, Some(session_id.to_string()));
        self.track(
            rid,
            Pending::PluginAction {
                plugin_id: plugin_id.to_string(),
                action_id: action_id.to_string(),
            },
        );
        cx.notify();
    }

    /// Render the status-bar plugin segment + popup when at least one plugin
    /// declares a curated toolbar action; otherwise render nothing.
    pub(super) fn render_session_plugin_more(
        &mut self,
        session_id: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let items = self.plugin_toolbar_items();
        if items.is_empty() {
            self.plugin_menu_open = false;
            return None;
        }
        let p = Palette::from_theme(&self.theme);
        let open = self.plugin_menu_open;

        let mut more_button = div()
            .id("status-plugin-more")
            .role(Role::Button)
            .aria_label("插件动作")
            .flex()
            .items_center()
            .justify_center()
            .gap(gpui::rems(5.0 / 13.0))
            .h_full()
            .px(gpui::rems(10.0 / 13.0))
            .flex_shrink_0()
            .border_l_1()
            .border_color(p.border_subtle)
            .cursor_pointer()
            .hover(|s| s.bg(p.bg_hover))
            .on_click(cx.listener(|this, _: &gpui::ClickEvent, _window, cx| {
                this.toggle_plugin_menu(cx);
            }))
            .child(icon("chevron-down", 14.0, p.text_secondary))
            .child(
                div()
                    .text_size(gpui::rems(1.0))
                    .text_color(p.text_secondary)
                    .child(SharedString::from("更多")),
            )
            .font_family(mono_font());
        if open {
            more_button = more_button.bg(p.bg_hover);
        }
        let more_button = tip(more_button, "插件动作", &p);

        let mut container = div().relative().flex().items_center().flex_shrink_0().h_full();
        container = container.child(more_button);

        if open {
            let mut rows: Vec<AnyElement> = Vec::new();
            for entry in items {
                let plugin_id = entry.plugin_id.clone();
                let action_id = entry.item.action.clone();
                let session = session_id.to_string();
                let label = entry.item.label.clone();
                let icon_name = entry.item.icon.clone().unwrap_or_else(|| "terminal".into());
                let tooltip = entry
                    .item
                    .tooltip
                    .clone()
                    .unwrap_or_else(|| label.clone());
                let row_id = SharedString::from(format!(
                    "plugin-action-{}-{}",
                    plugin_id, entry.item.id
                ));
                let row = tip(
                    div()
                        .id(row_id)
                        .role(Role::Button)
                        .aria_label(label.clone())
                        .flex()
                        .items_center()
                        .gap(gpui::rems(8.0 / 13.0))
                        .px(gpui::rems(10.0 / 13.0))
                        .h(px(MENU_ROW_HEIGHT))
                        .rounded(gpui::rems(RADIUS_MD / 13.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(p.bg_hover))
                        .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _window, cx| {
                            this.invoke_plugin_action(&plugin_id, &action_id, &session, cx);
                        }))
                        .child(icon(&icon_name, 15.0, p.text_primary))
                        .child(
                            div()
                                .flex_1()
                                .min_w(gpui::rems(0.0 / 13.0))
                                .truncate()
                                .text_size(gpui::rems(1.0))
                                .text_color(p.text_primary)
                                .child(SharedString::from(label)),
                        ),
                    tooltip,
                    &p,
                );
                rows.push(row.into_any_element());
            }
            let popup = div()
                .id("status-plugin-popup")
                .absolute()
                .bottom(gpui::rems(28.0 / 13.0))
                .right(gpui::rems(0.0 / 13.0))
                .w(px(MENU_WIDTH))
                .p(gpui::rems(4.0 / 13.0))
                .flex()
                .flex_col()
                .gap(gpui::rems(1.0 / 13.0))
                .rounded(gpui::rems(RADIUS_LG / 13.0))
                .bg(p.bg_elevated)
                .border_1()
                .border_color(p.border_default)
                .shadow_md()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .children(rows);
            container = container.child(popup);
        }
        Some(container.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotterm_protocol::{
        PluginActionItem, PluginContributions, PluginKind, PluginRuntimeState, PluginStatus,
        PluginTarget,
    };

    fn plugin(id: &str, enabled: bool, valid: bool, toolbar: Vec<PluginToolbarItem>) -> PluginStatus {
        PluginStatus {
            id: id.into(),
            name: id.into(),
            version: "1.0.0".into(),
            description: None,
            manifest_digest: "d".into(),
            kind: PluginKind::External,
            targets: vec![PluginTarget::Core, PluginTarget::Gui],
            enabled,
            valid,
            state: if enabled { PluginRuntimeState::Running } else { PluginRuntimeState::Disabled },
            declared_operations: vec![],
            declared_events: vec![],
            granted_operations: vec![],
            granted_events: vec![],
            effective_operations: vec![],
            effective_events: vec![],
            diagnostics: vec![],
            contributions: PluginContributions {
                toolbar,
                actions: vec![PluginActionItem {
                    id: "greet".into(),
                    label: Some("Greet".into()),
                    description: None,
                }],
                ..Default::default()
            },
            last_error: None,
            restart_count: 0,
            audit: vec![],
        }
    }

    #[test]
    fn plugin_toolbar_items_filter_enabled_valid_and_location() {
        let mut app = GuiApp::new();
        app.plugins = vec![
            plugin(
                "com.example.good",
                true,
                true,
                vec![
                    PluginToolbarItem {
                        id: "greet".into(),
                        label: "Greet".into(),
                        icon: Some("send".into()),
                        location: "session_toolbar_more".into(),
                        action: "greet".into(),
                        tooltip: None,
                    },
                    PluginToolbarItem {
                        id: "elsewhere".into(),
                        label: "Elsewhere".into(),
                        icon: None,
                        location: "command_palette".into(),
                        action: "greet".into(),
                        tooltip: None,
                    },
                ],
            ),
            plugin(
                "com.example.disabled",
                false,
                true,
                vec![PluginToolbarItem {
                    id: "greet".into(),
                    label: "Greet".into(),
                    icon: None,
                    location: "session_toolbar_more".into(),
                    action: "greet".into(),
                    tooltip: None,
                }],
            ),
            plugin(
                "com.example.invalid",
                true,
                false,
                vec![PluginToolbarItem {
                    id: "greet".into(),
                    label: "Greet".into(),
                    icon: None,
                    location: "session_toolbar_more".into(),
                    action: "greet".into(),
                    tooltip: None,
                }],
            ),
        ];
        let items = app.plugin_toolbar_items();
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0].plugin_id, "com.example.good");
        assert_eq!(items[0].item.action, "greet");
        assert_eq!(items[0].item.location, "session_toolbar_more");
    }
}
