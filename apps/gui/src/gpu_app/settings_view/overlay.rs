//! Settings view rendering — overlay.

use super::*;

impl GuiApp {
    pub(in crate::gpu_app) fn render_settings_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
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

