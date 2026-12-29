//! Terminal mouse/keyboard interaction, selection/clipboard and search.

use super::super::*;

use gpui::{
    px, Context, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ScrollEvent, Window,
};
use rabby_protocol::Target;
use rabby_terminal_input::encode_paste;
use rabby_terminal_render::{selected_text, CellPos, Selection};

use crate::i18n::t;
use crate::ime_composition::is_text_input_key;
use crate::ipc_client::ConnectionStatus;
use crate::keymap::{
    map_keystroke, ModifierState,
};
use crate::terminal_layout::cell_at;
use crate::settings_config::RightClickMode;


impl GuiApp {
    pub(crate) fn cell_for_position(&self, x: f32, y: f32) -> CellPos {
        let geom = &self.term_geometry;
        cell_at(
            x - geom.origin_x,
            y - geom.origin_y,
            geom.cell_width,
            geom.line_height,
            geom.cols.max(1),
            geom.rows.max(1),
        )
    }

    pub(crate) fn on_terminal_right_click(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_session_id().is_none() {
            return;
        }
        self.focus_terminal(window, cx);
        match self.terminal_ui.right_click {
            RightClickMode::Off => {
                cx.stop_propagation();
                return;
            }
            RightClickMode::Menu => {
                // Right-click opens the terminal context menu without touching
                // the existing selection (selection copy/paste keeps working).
                self.term_menu = Some(TermContextMenu {
                    x: f32::from(event.position.x),
                    y: f32::from(event.position.y),
                });
                self.bottom_menu_open = false;
                cx.stop_propagation();
                cx.notify();
                return;
            }
            RightClickMode::Paste => {
                self.paste_clipboard(cx);
                cx.stop_propagation();
                return;
            }
            RightClickMode::Clipboard => {
                if self.copy_selection_silent(cx) {
                    cx.stop_propagation();
                    return;
                }
                self.paste_clipboard(cx);
                cx.stop_propagation();
                return;
            }
        }
    }

    /// Middle mouse button on the terminal surface: optional paste.
    pub(crate) fn on_terminal_middle_click(
        &mut self,
        _event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.terminal_ui.paste_on_middle_click {
            return;
        }
        if self.active_session_id().is_none() {
            return;
        }
        self.focus_terminal(window, cx);
        self.paste_clipboard(cx);
        cx.stop_propagation();
    }

    pub(crate) fn on_terminal_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left {
            return;
        }
        self.focus_terminal(window, cx);
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        let cell = self.cell_for_position(f32::from(event.position.x), f32::from(event.position.y));
        let rows = self
            .sessions
            .get(&session_id)
            .map(|s| s.grid.rows())
            .unwrap_or(24);
        let cell = CellPos::new(cell.row.min(rows.saturating_sub(1)), cell.col);
        if let Some(session) = self.sessions.get_mut(&session_id) {
            session.grid.scroll_to_bottom();
            if event.click_count >= 2 {
                // Double click: select the whole row.
                session.selection = Some(Selection::new(
                    CellPos::new(cell.row, 0),
                    CellPos::new(cell.row, self.term_geometry.cols.saturating_sub(1)),
                ));
                session.selecting = false;
            } else {
                session.selection = Some(Selection::new(cell, cell));
                session.selecting = true;
            }
        }
        self.refresh_term_search_keep_query();
        cx.notify();
    }

    pub(crate) fn on_terminal_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.dragging() {
            return;
        }
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        let cell = self.cell_for_position(f32::from(event.position.x), f32::from(event.position.y));
        let mut changed = false;
        if let Some(session) = self.sessions.get_mut(&session_id) {
            if session.selecting {
                if let Some(sel) = session.selection {
                    let rows = session.grid.rows();
                    let cell = CellPos::new(cell.row.min(rows.saturating_sub(1)), cell.col);
                    session.selection = Some(sel.with_head(cell));
                    changed = true;
                }
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub(crate) fn on_terminal_mouse_up(
        &mut self,
        _event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        let mut copy_on_select = false;
        if let Some(session) = self.sessions.get_mut(&session_id) {
            session.selecting = false;
            if session.selection.is_some_and(|s| s.is_empty()) {
                session.selection = None;
                cx.notify();
            } else if session.selection.is_some() {
                copy_on_select = true;
            }
        }
        if copy_on_select && self.terminal_ui.copy_on_select {
            self.copy_selection_silent(cx);
        }
    }

    pub(crate) fn on_terminal_scroll_wheel(
        &mut self,
        event: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line_height = self.term_geometry.line_height.max(1.0);
        let delta = event.delta.pixel_delta(px(line_height));
        let lines = (f32::from(delta.y) / line_height).round() as isize;
        if lines != 0 {
            self.scroll_active_terminal(lines, cx);
        }
    }

    pub(crate) fn scroll_active_terminal(&mut self, lines: isize, cx: &mut Context<Self>) {
        if lines == 0 {
            return;
        }
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        let (before, history) = match self.sessions.get(&session_id) {
            Some(session) => (session.grid.scroll_offset(), session.grid.history_len()),
            None => return,
        };
        // New output may have scrolled multiple viewport rows between deltas,
        // so local heuristic capture can have gaps; refresh the complete Core
        // scrollback when the user scrolls up (also pulls history when local
        // capture is still empty).
        if lines > 0 && (before == 0 || history == 0) {
            self.refresh_scrollback_if_stale(&session_id);
        }
        let offset = self
            .sessions
            .get_mut(&session_id)
            .map(|s| s.grid.scroll_lines(lines))
            .unwrap_or(0);
        if lines > 0 && offset >= history && history > 0 {
            self.refresh_scrollback_if_stale(&session_id);
        }
        self.refresh_term_search_keep_query();
        cx.notify();
    }

    /// Set the active terminal scroll offset from a vertical scrollbar pointer
    /// position (`y` in window coordinates).
    pub(crate) fn seek_terminal_scrollbar(
        &mut self,
        session_id: &str,
        y: f32,
        track_top: f32,
        track_height: f32,
        cx: &mut Context<Self>,
    ) {
        if track_height <= 0.0 || !track_height.is_finite() || !track_top.is_finite() {
            return;
        }
        let Some(session) = self.sessions.get_mut(session_id) else {
            return;
        };
        let history = session.grid.history_len();
        if history == 0 {
            return;
        }
        let fraction = ((y - track_top) / track_height).clamp(0.0, 1.0);
        let offset = ((1.0 - fraction) * history as f32).round() as usize;
        session.grid.set_scroll_offset(offset);
        if self.active_session_id().as_deref() == Some(session_id) {
            self.refresh_term_search_keep_query();
            self.refresh_scrollback_if_stale(session_id);
        }
        cx.notify();
    }

    pub(crate) fn on_terminal_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // While the in-terminal search box has focus its own input handles keys.
        if self.term_search.open && self.term_search_focused(window, cx) {
            return;
        }
        self.cursor_blink_visible = true;
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            return;
        }
        let ks = &event.keystroke;
        let mods = ModifierState {
            ctrl: ks.modifiers.control,
            alt: ks.modifiers.alt,
            shift: ks.modifiers.shift,
            platform: ks.modifiers.platform,
        };
        let has_ctrl_alt = mods.ctrl || mods.alt || mods.platform;
        // While an IME composition is active, let the platform IME process all
        // plain keys (candidate navigation/selection/commit); never consume
        // them here and never forward raw pinyin keystrokes.
        if self.terminal_ime.is_composing() && !has_ctrl_alt {
            return;
        }
        // Multi-character key_char (IME commit / composed text) is pasted as-is.
        if let Some(text) = ks.key_char.as_deref() {
            if text.chars().count() > 1 && !has_ctrl_alt {
                let bytes = encode_paste(text, false);
                if self.terminal_ui.scroll_on_input {
                    if let Some(session) = self.sessions.get_mut(&session_id) {
                        session.grid.scroll_to_bottom();
                    }
                }
                let rid = self.ipc.session_input(&session_id, Target::Active, &bytes);
                self.track(rid, Pending::SessionInput { session_id });
                cx.stop_propagation();
                return;
            }
        }
        // Printable single characters are produced by the platform text-input
        // path (TranslateMessage -> WM_CHAR -> replace_text_in_range). Leaving
        // propagation untouched lets IME composition/commit own the text and
        // avoids forwarding raw keys twice (garbled output).
        if is_text_input_key(&ks.key, mods.ctrl, mods.alt, mods.platform) {
            return;
        }
        // Named / modified keys (Enter, Tab, Backspace, arrows, Ctrl+C, ...).
        let Some(key_event) = map_keystroke(&ks.key, ks.key_char.as_deref(), mods) else {
            return;
        };
        let bytes = self.encode_key(key_event);
        if bytes.is_empty() {
            return;
        }
        if self.terminal_ui.scroll_on_input {
            if let Some(session) = self.sessions.get_mut(&session_id) {
                session.grid.scroll_to_bottom();
            }
        }
        let rid = self.ipc.session_input(&session_id, Target::Active, &bytes);
        self.track(rid, Pending::SessionInput { session_id });
        cx.stop_propagation();
    }

    pub(crate) fn copy_terminal_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session_id) = self.active_session_id() else {
            return false;
        };
        let Some(session) = self.sessions.get(&session_id) else {
            return false;
        };
        let Some(selection) = session.selection.filter(|s| !s.is_empty()) else {
            self.notice_info(t("notices.copy_no_selection"), cx);
            return false;
        };
        let frame = session.grid.frame();
        let text = selected_text(&frame, &selection);
        if text.is_empty() {
            self.notice_info(t("notices.copy_empty"), cx);
            return false;
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        true
    }

    pub(crate) fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            self.notice_info(t("notices.clipboard_empty"), cx);
            return;
        };
        let Some(text) = item.text() else {
            self.notice_info(t("notices.clipboard_no_text"), cx);
            return;
        };
        if text.is_empty() {
            return;
        }
        let Some(session_id) = self.active_session_id() else {
            self.notice_warning(t("notices.no_active_session_paste"), cx);
            return;
        };
        if self
            .sessions
            .get(&session_id)
            .is_some_and(|session| session.pending_open)
        {
            return;
        }
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_paste"), cx);
            return;
        }
        if self.terminal_ui.scroll_on_input {
            if let Some(session) = self.sessions.get_mut(&session_id) {
                session.grid.scroll_to_bottom();
            }
        }
        let bytes = encode_paste(&text, false);
        let rid = self.ipc.session_input(&session_id, Target::Active, &bytes);
        self.track(rid, Pending::SessionInput { session_id });
    }

    pub(crate) fn open_terminal_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = self.active_session_id().and_then(|id| self.sessions.get_mut(&id)) {
            session.grid.scroll_to_bottom();
        }
        self.term_search.open();
        if let Some(input) = &self.term_search_entity {
            let query = self.term_search.query.clone();
            input.update(cx, |state, cx| state.set_value(query, window, cx));
        }
        self.term_search_focus_after_open(window, cx);
        self.refresh_term_search_keep_query();
        cx.notify();
    }

    pub(crate) fn term_search_focus_after_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_term_search(window, cx);
    }

    pub(crate) fn close_terminal_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.term_search.close();
        if !self.restore_closed_layer(super::focus::FocusLayer::TerminalSearch, window, cx) {
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn refresh_term_search(&mut self, query: &str) {
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        let Some(session) = self.sessions.get(&session_id) else {
            return;
        };
        let frame = session.grid.frame();
        self.term_search.set_query(&frame, query);
        self.jump_to_current_match();
    }

    pub(crate) fn refresh_term_search_keep_query(&mut self) {
        if self.term_search.query.is_empty() {
            self.term_search.matches.clear();
            self.term_search.current = None;
            return;
        }
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        let Some(session) = self.sessions.get(&session_id) else {
            return;
        };
        let frame = session.grid.frame();
        self.term_search.refresh(&frame);
        self.jump_to_current_match();
    }

    pub(crate) fn jump_to_current_match(&mut self) {
        let Some(m) = self.term_search.current_match() else {
            return;
        };
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        if let Some(session) = self.sessions.get_mut(&session_id) {
            session.selection = None;
            // Bring the hit's row into view if the local scrollback is active.
            let _ = m;
        }
    }

    pub(crate) fn term_search_next(&mut self, cx: &mut Context<Self>) {
        if self.term_search.next().is_some() {
            self.jump_to_current_match();
        }
        cx.notify();
    }

    pub(crate) fn term_search_prev(&mut self, cx: &mut Context<Self>) {
        if self.term_search.previous().is_some() {
            self.jump_to_current_match();
        }
        cx.notify();
    }
}
