//! Compact terminal right-click context menu (Tabby-style): copy (when a
//! selection exists), paste, select all, find, clear local screen, reconnect
//! (when disconnected/failed). Click outside or Esc closes; positioned to stay
//! inside the window. No permanent buttons are added to the chrome.

use gpui::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement,
    Styled as _, Window,
};
use rabby_theme::MetricsKey;

use super::util::{rp, Palette};
use super::widgets::{menu_panel, menu_row, MenuRow};
use super::{GuiApp, Pending};
use crate::i18n::t;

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
    label: String,
    p: &Palette,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let tip_text = label.clone();
    menu_row(
        p,
        MenuRow::new(id, label)
            .icon(icon_name)
            .tooltip(tip_text)
            .on_click(move |this, window, cx| {
                this.on_term_menu_action(action, window, cx);
            }),
        cx,
    )
}

impl GuiApp {
    pub(super) fn render_term_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let anchor = self.term_menu?;
        let session_id = self.active_session_id()?;
        let session = self.sessions.get(&session_id)?;
        let has_selection = session.selection.is_some_and(|s| !s.is_empty());
        // Tabby ConnectableTerminalTab parity: Reconnect is offered whenever
        // the session type is connectable (including while connected — the
        // action disconnects the old transport then rebuilds); local/WSL have
        // no reconnect entry. Reconnecting clicks are coalesced/ignored.
        let can_reconnect = !session.pending_open
            && GuiApp::connection_type_supports_reconnect(session.info.connection_type);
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

        let menu_w = p.metric(MetricsKey::MenuWidth);
        let row_h = p.metric(MetricsKey::MenuRowHeight);
        let gap_px = p.metric(MetricsKey::SpaceXxs);
        let menu_height = p.metric(MetricsKey::MenuPadding) * 2.0
            + actions.len() as f32 * row_h
            + actions.len().saturating_sub(1) as f32 * gap_px;
        let mut rows: Vec<AnyElement> = Vec::with_capacity(actions.len());
        for action in actions {
            let (id, icon_name, label_key) = match action {
                TermMenuAction::Copy => ("term-menu-copy", "copy", "term_menu.copy"),
                TermMenuAction::Paste => ("term-menu-paste", "paste", "term_menu.paste"),
                TermMenuAction::SelectAll => ("term-menu-select-all", "select-all", "term_menu.select_all"),
                TermMenuAction::Search => ("term-menu-search", "search", "term_menu.search"),
                TermMenuAction::Clear => ("term-menu-clear", "clear", "term_menu.clear"),
                TermMenuAction::Reconnect => ("term-menu-reconnect", "rotate", "term_menu.reconnect"),
            };
            rows.push(action_row(action, id, icon_name, t(label_key), &p, cx));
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
                    menu_panel(&p, "term-menu")
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(menu_w))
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
                // Context-menu Copy keeps the selection (Tabby behavior).
                self.copy_terminal_selection_with_clear(false, cx);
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
                        session.selection = Some(rabby_terminal_render::Selection::new(
                            rabby_terminal_render::CellPos::new(0, 0),
                            rabby_terminal_render::CellPos::new(rows - 1, cols - 1),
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
                // Clear both Core's terminal model (viewport + scrollback) and
                // the local mirror so subsequent deltas/snapshots cannot
                // resurrect the old screen on the next Enter/redraw; the
                // shell/transport keeps running.
                if let Some(session_id) = self.active_session_id() {
                    if matches!(
                        self.connection,
                        crate::ipc_client::ConnectionStatus::Online { .. }
                    ) {
                        let rid = self.ipc.session_clear(&session_id);
                        self.track(rid, Pending::Ignore);
                    }
                    if let Some(session) = self.sessions.get_mut(&session_id) {
                        session.grid.clear_screen_local();
                        session.grid.scroll_to_bottom();
                        session.core_history_len = 0;
                        session.pending_scroll_offset = None;
                        session.pending_history = None;
                        session.history_dirty = false;
                        session.history_in_flight = false;
                        session.history_loaded = true;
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
