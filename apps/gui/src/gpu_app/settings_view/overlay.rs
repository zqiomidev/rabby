//! Settings view rendering — overlay.

use super::*;

impl GuiApp {
    pub(in crate::gpu_app) fn render_settings_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.settings_ui.open {
            return None;
        }
        if self.settings_ui.theme_import.is_some() {
            let p = self.palette();
            return Some(self.render_theme_import_dialog(&p, cx));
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
        let close_left = |this: &mut GuiApp,
                           _event: &gpui::MouseDownEvent,
                           _window: &mut Window,
                           cx: &mut Context<GuiApp>| {
            // The full-window backdrop occludes (`BlockMouse`) the trigger
            // underneath, so a click on the open trigger reaches this handler
            // instead of the trigger's own click listener. Close on mouse-down
            // in every case (including inside the trigger bounds): closing here
            // cannot be followed by a trigger click that reopens the panel.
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

