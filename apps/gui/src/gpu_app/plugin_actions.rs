//! Declarative plugin toolbar actions (docs/10 §6.4).
//!
//! Plugins only contribute data (`PluginToolbarItem`): Core exposes the list
//! via `plugin.list` and dispatches clicks via `plugin.action` to the plugin
//! process with a bounded timeout. No plugin GUI code is ever loaded here.
//! To keep the session toolbar minimal, plugin buttons live behind a single
//! "more" overflow menu instead of adding buttons to the main toolbar.

use gpui::{div, px, AnyElement, Context, IntoElement, ParentElement, Styled as _};
use rabby_protocol::PluginToolbarItem;
use rabby_theme::MetricsKey;

use super::util::rp;
use super::widgets::{menu_panel, menu_row, status_segment, MenuRow, StatusSegment};
use super::{ConnectionStatus, GuiApp, Pending};
use crate::i18n::t;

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
            self.notice_error(t("notices.daemon_offline_plugin"), cx);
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
        let p = self.palette();
        let open = self.plugin_menu_open;
        let menu_w = p.metric(MetricsKey::MenuWidth);

        let more_button = status_segment(
            &p,
            StatusSegment::new("status-plugin-more", t("statusbar.plugin_more"))
                .icon("chevron-down")
                .color(p.text_secondary)
                .aria_label(t("statusbar.plugin_actions"))
                .tooltip(t("statusbar.plugin_actions"))
                .background(open.then_some(p.bg_hover))
                .on_click(|this, _window, cx| this.toggle_plugin_menu(cx)),
            cx,
        );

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
                let row_id = format!("plugin-action-{}-{}", plugin_id, entry.item.id);
                let row = menu_row(
                    &p,
                    MenuRow::new(row_id, label.clone())
                        .icon(icon_name)
                        .icon_color(p.text_primary)
                        .unrounded()
                        .tooltip(tooltip)
                        .on_click(move |this, _window, cx| {
                            this.invoke_plugin_action(&plugin_id, &action_id, &session, cx);
                        }),
                    cx,
                );
                rows.push(row);
            }
            let popup = menu_panel(&p, "status-plugin-popup")
                .absolute()
                .bottom(rp(p.metric(MetricsKey::StatusBarHeight) + p.metric(MetricsKey::SpaceXxs)))
                .right(rp(0.0))
                .w(px(menu_w))
                .children(rows);
            container = container.child(popup);
        }
        Some(container.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_protocol::{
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
