//! Settings view rendering — overlay.

use super::*;

impl GuiApp {
    pub(in crate::gpu_app) fn render_settings_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.settings_ui.is_open() {
            return None;
        }
        if self.settings_ui.reset_defaults_dialog {
            let p = self.palette();
            return Some(self.render_reset_defaults_dialog(&p, cx));
        }
        if self.settings_ui.theme_import.is_some() {
            let p = self.palette();
            return Some(self.render_theme_import_dialog(window, &p, cx));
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
        let fallback_left = settings_dropdown_fallback_left(&p);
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
        let close_left = |this: &mut GuiApp,
                           _event: &gpui::MouseDownEvent,
                           _window: &mut Window,
                           cx: &mut Context<GuiApp>| {
            // Single-toggle contract: triggers toggle on mouse-down and ignore
            // mouse-up clicks; while open this occluding backdrop owns every
            // press (including the trigger area) and only closes the panel, so
            // one press never closes and reopens the dropdown.
            this.settings_ui.dropdown = None;
            cx.notify();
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

