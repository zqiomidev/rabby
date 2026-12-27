//! Compact terminal right-click context menu (Tabby-style): copy (when a
//! selection exists), paste, select all, find, clear local screen, reconnect
//! (when disconnected/failed). Click outside or Esc closes; positioned to stay
//! inside the window. No permanent buttons are added to the chrome.

use gpui::{
    div, px, AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window,
};
use dotterm_protocol::SessionState;
use dotterm_theme::MetricsKey;

use super::icons::ui_icon_inline;
use super::settings_widgets::elevated_panel;
use super::util::{rp, tip, Palette};
use super::GuiApp;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TermMenuAction {
    Copy,
    Paste,
    SelectAll,
    Search,
    Clear,
    Reconnect,
}

fn action_row(
    action: TermMenuAction,
    id: &'static str,
    icon_name: &'static str,
    label: &'static str,
    p: &Palette,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let row = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .h(p.metric_rem(MetricsKey::DropdownRowHeight))
        .px(p.metric_rem(MetricsKey::DropdownRowPaddingX))
        .rounded(p.metric_rem(MetricsKey::RadiusSm))
        .text_size(p.text_metric(MetricsKey::TextBody))
        .text_color(p.text_primary)
        .cursor_pointer()
        .hover(|s| s.bg(p.bg_hover))
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.on_term_menu_action(action, window, cx);
        }))
        .child(ui_icon_inline(icon_name, p, p.text_secondary))
        .child(SharedString::from(label));
    tip(row, label, p).into_any_element()
}

impl GuiApp {
    pub(super) fn render_term_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let anchor = self.term_menu?;
        let session_id = self.active_session_id()?;
        let session = self.sessions.get(&session_id)?;
        let has_selection = session.selection.is_some_and(|s| !s.is_empty());
        let can_reconnect = matches!(
            session.info.state,
            SessionState::Disconnected | SessionState::Failed
        );
        let p = self.palette();

        let mut actions: Vec<TermMenuAction> = Vec::new();
        if has_selection {
            actions.push(TermMenuAction::Copy);
        }
        actions.push(TermMenuAction::Paste);
        actions.push(TermMenuAction::SelectAll);
        actions.push(TermMenuAction::Search);
        actions.push(TermMenuAction::Clear);
        if can_reconnect {
            actions.push(TermMenuAction::Reconnect);
        }

        let menu_w = p.metric(MetricsKey::NavWidth);
        let row_h = p.metric(MetricsKey::DropdownRowHeight);
        let gap_px = p.metric(MetricsKey::SpaceXxs);
        let menu_height = p.metric(MetricsKey::DropdownPadding) * 2.0
            + actions.len() as f32 * row_h
            + actions.len().saturating_sub(1) as f32 * gap_px;
        let mut rows: Vec<AnyElement> = Vec::with_capacity(actions.len());
        for action in actions {
            let (id, icon_name, label) = match action {
                TermMenuAction::Copy => ("term-menu-copy", "copy", "复制"),
                TermMenuAction::Paste => ("term-menu-paste", "paste", "粘贴"),
                TermMenuAction::SelectAll => ("term-menu-select-all", "select-all", "全选"),
                TermMenuAction::Search => ("term-menu-search", "search", "查找"),
                TermMenuAction::Clear => ("term-menu-clear", "clear", "清屏"),
                TermMenuAction::Reconnect => ("term-menu-reconnect", "rotate", "重新连接"),
            };
            rows.push(action_row(action, id, icon_name, label, &p, cx));
        }

        let vw = self.viewport.0;
        let vh = self.viewport.1;
        let margin = p.metric(MetricsKey::SpaceXs);
        let left = anchor.x.min(vw - menu_w - margin).max(margin);
        let top = anchor.y.min(vh - menu_height - margin).max(margin);
        Some(
            div()
                .id("term-menu-backdrop")
                .absolute()
                .left(rp(0.0))
                .top(rp(0.0))
                .w(px(vw))
                .h(px(vh))
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                        this.term_menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                        this.term_menu = None;
                        cx.notify();
                    }),
                )
                .child(
                    elevated_panel(&p)
                        .id("term-menu")
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(menu_w))
                        .p(p.metric_rem(MetricsKey::DropdownPadding))
                        .gap(p.metric_rem(MetricsKey::SpaceXxs))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .children(rows),
                )
                .into_any_element(),
        )
    }

    fn on_term_menu_action(
        &mut self,
        action: TermMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.term_menu = None;
        match action {
            TermMenuAction::Copy => {
                self.copy_terminal_selection(cx);
                self.focus_terminal(window, cx);
            }
            TermMenuAction::Paste => {
                self.paste_clipboard(cx);
                self.focus_terminal(window, cx);
            }
            TermMenuAction::SelectAll => {
                if let Some(session_id) = self.active_session_id() {
                    if let Some(session) = self.sessions.get_mut(&session_id) {
                        let rows = session.grid.rows().max(1);
                        let cols = session.grid.cols().max(1);
                        session.grid.scroll_to_bottom();
                        session.selection = Some(dotterm_terminal_render::Selection::new(
                            dotterm_terminal_render::CellPos::new(0, 0),
                            dotterm_terminal_render::CellPos::new(rows - 1, cols - 1),
                        ));
                        session.selecting = false;
                    }
                    self.refresh_term_search_keep_query();
                    self.focus_terminal(window, cx);
                    cx.notify();
                }
            }
            TermMenuAction::Search => {
                self.open_terminal_search(window, cx);
            }
            TermMenuAction::Clear => {
                // Local-only clear: clears the visible grid + local scrollback
                // without sending input or modifying Core's session model.
                if let Some(session_id) = self.active_session_id() {
                    if let Some(session) = self.sessions.get_mut(&session_id) {
                        session.grid.clear_screen_local();
                        session.selection = None;
                        session.selecting = false;
                    }
                    self.refresh_term_search_keep_query();
                    self.focus_terminal(window, cx);
                    cx.notify();
                }
            }
            TermMenuAction::Reconnect => {
                if let Some(session_id) = self.active_session_id() {
                    self.reconnect_session(&session_id, cx);
                }
                self.focus_terminal(window, cx);
            }
        }
    }
}
