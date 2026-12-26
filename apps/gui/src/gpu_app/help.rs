//! Top-bar help popover: app icon + version, GitHub repository / issue
//! tracker links and the single "open config folder" entry. Rendered at the
//! window root through an anchored deferred overlay so the top bar never clips
//! it; closes on outside click, Esc (handled before settings/menus) or pressing
//! the help button again.

use gpui::{
    anchored, deferred, div, point, px, AnyElement, Anchor, Context, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement, SharedString,
    Styled as _,
};

use super::icons::icon;
use super::settings_widgets::{elevated_panel, link_card};
use super::util::Palette;
use super::GuiApp;
use crate::i18n::t;

const HELP_PANEL_WIDTH: f32 = 320.0;

impl GuiApp {
    pub(super) fn render_help_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.help_open {
            return None;
        }
        let p = Palette::from_theme(&self.theme);
        let (vw, vh) = self.viewport;
        let version = env!("CARGO_PKG_VERSION");
        let repo_url = env!("CARGO_PKG_REPOSITORY");
        let issues_url = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues");

        let header = div()
            .flex()
            .items_center()
            .gap(gpui::rems(12.0 / 13.0))
            .h(gpui::rems(40.0 / 13.0))
            .mb(gpui::rems(8.0 / 13.0))
            .px(gpui::rems(2.0 / 13.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(gpui::rems(40.0 / 13.0))
                    .h(gpui::rems(40.0 / 13.0))
                    .rounded(gpui::rems(10.0 / 13.0))
                    .bg(p.accent)
                    .flex_shrink_0()
                    .child(icon("terminal", 24.0, p.text_inverse)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(gpui::rems(1.0 / 13.0))
                    .min_w(gpui::rems(0.0 / 13.0))
                    .child(
                        div()
                            .text_size(gpui::rems(16.0 / 13.0))
                            .line_height(gpui::rems(22.0 / 13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(SharedString::from("Dotterm")),
                    )
                    .child(
                        div()
                            .text_size(gpui::rems(1.0))
                            .line_height(gpui::rems(18.0 / 13.0))
                            .text_color(p.text_muted)
                            .child(SharedString::from(version.to_string())),
                    ),
            );

        let panel = elevated_panel(&p, 8.0)
            .id("help-overlay")
            .w(gpui::rems(HELP_PANEL_WIDTH / 13.0))
            .p(gpui::rems(8.0 / 13.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(gpui::rems(2.0 / 13.0))
                    .w_full()
                    .child(link_card(
                        &p,
                        "help-link-github",
                        "github",
                        t("help.github"),
                        t("help.github_desc"),
                        cx,
                        move |this, cx| {
                            this.help_open = false;
                            this.open_external_url(repo_url, cx);
                        },
                    ))
                    .child(link_card(
                        &p,
                        "help-link-issues",
                        "bug",
                        t("help.issues"),
                        t("help.issues_desc"),
                        cx,
                        move |this, cx| {
                            this.help_open = false;
                            this.open_external_url(issues_url, cx);
                        },
                    ))
                    .child(link_card(
                        &p,
                        "help-link-folder",
                        "folder",
                        t("help.folder"),
                        t("help.folder_desc"),
                        cx,
                        |this, cx| {
                            this.help_open = false;
                            this.open_profiles_folder(cx);
                        },
                    )),
            );

        let anchor = *self.help_anchor.borrow();
        let overlay = match anchor {
            Some(target) => deferred(
                anchored()
                    .attach(target, Anchor::BottomRight)
                    .anchor(Anchor::TopRight)
                    .offset(point(px(0.), px(4.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(panel),
            )
            .with_priority(20)
            .into_any_element(),
            None => {
                let left = (vw - HELP_PANEL_WIDTH * self.ui_scale_factor() - 8.0).max(8.0);
                deferred(
                    anchored()
                        .position(point(px(left), px(self.top_bar_height() + 4.0)))
                        .snap_to_window_with_margin(px(8.))
                        .child(panel),
                )
                .with_priority(20)
                .into_any_element()
            }
        };

        let (hx, hy, hw, hh) = self.help_button_rect();
        Some(
            div()
                .id("help-backdrop")
                .absolute()
                .left(gpui::rems(0.0 / 13.0))
                .top(gpui::rems(0.0 / 13.0))
                .w(px(vw))
                .h(px(vh))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                        let pos = event.position;
                        let on_trigger = pos.x >= px(hx)
                            && pos.x <= px(hx + hw)
                            && pos.y >= px(hy)
                            && pos.y <= px(hy + hh);
                        if !on_trigger {
                            this.help_open = false;
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                        this.help_open = false;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(overlay)
                .into_any_element(),
        )
    }
}
