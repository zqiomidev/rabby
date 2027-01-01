//! Terminal mouse/keyboard interaction, selection/clipboard and search.

use super::super::*;

use gpui::{
    div, px, AnyElement, Context, InteractiveElement as _, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, ScrollEvent, SharedString,
    Styled as _, Window,
};
use rabby_protocol::{SessionState, Target};
use rabby_terminal_input::{
    encode_paste, paste_line_count, paste_preview, prepare_paste_text,
};
use rabby_terminal_render::{selected_text, CellPos, Selection};
use rabby_theme::MetricsKey;

use super::super::util::Palette;
use super::super::widgets::{
    border_w, primary_button, secondary_button, Dialog, DialogWidth,
};
use crate::i18n::{t, t_args};
use crate::ime_composition::is_text_input_key;
use crate::ipc_client::ConnectionStatus;
use crate::keymap::{
    map_keystroke, ModifierState,
};
use crate::terminal_layout::cell_at;
use crate::settings_config::RightClickMode;

/// Preview length cap shown in the multiline paste confirmation dialog
/// (matches Tabby's 1000-character detail cap).
const PASTE_PREVIEW_CHARS: usize = 1000;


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
                    // Tabby clears the selection after right-click copy.
                    self.notice_success(t("notices.copy_done"), cx);
                    if let Some(session_id) = self.active_session_id() {
                        if let Some(session) = self.sessions.get_mut(&session_id) {
                            session.selection = None;
                        }
                    }
                    cx.notify();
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
            self.notify_with_reason("selection", cx);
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
        self.notify_with_reason("scroll", cx);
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
        let local_history = session.grid.history_len();
        let history = session.core_history_len.max(local_history);
        if history == 0 {
            return;
        }
        let fraction = ((y - track_top) / track_height).clamp(0.0, 1.0);
        let offset = ((1.0 - fraction) * history as f32).round() as usize;
        if offset > local_history {
            // Core retains more history than the local grid currently holds;
            // remember the target and fetch the complete history, applying it
            // once the response replaces the local scrollback.
            session.pending_scroll_offset = Some(offset);
            session.grid.set_scroll_offset(local_history);
        } else {
            session.pending_scroll_offset = None;
            session.grid.set_scroll_offset(offset);
        }
        if self.active_session_id().as_deref() == Some(session_id) {
            self.refresh_term_search_keep_query();
            self.refresh_scrollback_if_stale(session_id);
            // No history refresh will arrive (e.g. frame-budget truncated
            // history already loaded): drop a target we cannot reach.
            if let Some(session) = self.sessions.get_mut(session_id) {
                if session.pending_scroll_offset.is_some()
                    && !session.history_in_flight
                    && session.pending_history.is_none()
                {
                    session.pending_scroll_offset = None;
                }
            }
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
        // Closed SSH/Serial/Telnet terminal: any key reconnects (and keys are
        // swallowed while a reconnect is in progress).
        if self.maybe_reconnect_on_any_key(window, cx) {
            cx.stop_propagation();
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

    /// Copy the active terminal selection. Returns `Some(true)` on success,
    /// `Some(false)` when the selection has no text, and `None` when there is
    /// no non-empty selection. `clear_selection` mirrors Tabby: the copy
    /// shortcut / intelligent Ctrl+C clear the selection, while context-menu
    /// copy and copy-on-select leave it visible.
    pub(crate) fn copy_active_selection(
        &mut self,
        clear_selection: bool,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let session_id = self.active_session_id()?;
        let session = self.sessions.get(&session_id)?;
        let selection = session.selection.filter(|s| !s.is_empty())?;
        let frame = session.grid.frame();
        let text = selected_text(&frame, &selection);
        if text.is_empty() {
            return Some(false);
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        if clear_selection {
            if let Some(session) = self.sessions.get_mut(&session_id) {
                session.selection = None;
            }
        }
        Some(true)
    }

    pub(crate) fn copy_terminal_selection(&mut self, cx: &mut Context<Self>) -> bool {
        self.copy_terminal_selection_with_clear(true, cx)
    }

    /// Shared copy action for shortcuts and the terminal context menu.
    /// `clear_selection` is `true` for keyboard copy (Tabby clears selection)
    /// and `false` for the context-menu Copy item (Tabby keeps it).
    pub(crate) fn copy_terminal_selection_with_clear(
        &mut self,
        clear_selection: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        match self.copy_active_selection(clear_selection, cx) {
            Some(true) => {
                self.notice_success(t("notices.copy_done"), cx);
                cx.notify();
                true
            }
            Some(false) => {
                self.notice_info(t("notices.copy_empty"), cx);
                false
            }
            None => {
                self.notice_info(t("notices.copy_no_selection"), cx);
                false
            }
        }
    }

    /// Validate the active paste target (session exists, is connected, not a
    /// placeholder, and Core is online). Emits the same user-facing notices as
    /// the existing clipboard paste path.
    fn paste_target_ready(&mut self, session_id: Option<String>, cx: &mut Context<Self>) -> Option<String> {
        let Some(session_id) = session_id else {
            self.notice_warning(t("notices.no_active_session_paste"), cx);
            return None;
        };
        let Some(session) = self.sessions.get(&session_id) else {
            self.notice_warning(t("notices.no_active_session_paste"), cx);
            return None;
        };
        if session.pending_open {
            return None;
        }
        if !matches!(session.info.state, SessionState::Connected) {
            self.notice_warning(t("notices.no_active_session_paste"), cx);
            return None;
        }
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.daemon_offline_paste"), cx);
            return None;
        }
        Some(session_id)
    }

    /// Read the clipboard and route it through the single clipboard-paste
    /// pipeline (newline normalization, trim, multiline confirmation, bracketed
    /// paste). Used by shortcuts, mouse buttons, right-click modes and the
    /// context menu.
    pub(crate) fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        if self.paste_confirm.is_some() {
            return;
        }
        let Some(item) = cx.read_from_clipboard() else {
            self.notice_info(t("notices.clipboard_empty"), cx);
            return;
        };
        let Some(text) = item.text() else {
            self.notice_info(t("notices.clipboard_no_text"), cx);
            return;
        };
        self.request_clipboard_paste_text(text, cx);
    }

    /// Single clipboard paste entry point for both the clipboard reader and
    /// GPUI's native `EntityInputHandler::paste` item.
    pub(crate) fn request_clipboard_paste_text(
        &mut self,
        text: String,
        cx: &mut Context<Self>,
    ) {
        if text.is_empty() || self.paste_confirm.is_some() {
            return;
        }
        let Some(session_id) = self.paste_target_ready(self.active_session_id(), cx) else {
            return;
        };
        let prep = prepare_paste_text(
            &text,
            self.terminal_ui.warn_on_multiline_paste,
            self.terminal_ui.trim_whitespace_on_paste,
        );
        if prep.text.is_empty() {
            return;
        }
        if prep.needs_confirm {
            let preview = paste_preview(&prep.text, PASTE_PREVIEW_CHARS);
            let line_count = paste_line_count(&prep.text);
            self.paste_confirm = Some(PasteConfirm {
                session_id,
                text: prep.text,
                preview,
                line_count,
            });
            cx.notify();
            return;
        }
        self.send_paste_to_session(&session_id, &prep.text, cx);
    }

    /// Encode and send prepared paste text to the session. Re-validates the
    /// target before sending (important after the confirmation dialog) and
    /// applies bracketed paste only when both the user config and the
    /// terminal's actual DECSET 2004 mode are enabled.
    fn send_paste_to_session(
        &mut self,
        session_id: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.sessions.get(session_id) else {
            self.notice_warning(t("notices.no_active_session_paste"), cx);
            return false;
        };
        if session.pending_open {
            return false;
        }
        if !matches!(session.info.state, SessionState::Connected) {
            self.notice_warning(t("notices.no_active_session_paste"), cx);
            return false;
        }
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.daemon_offline_paste"), cx);
            return false;
        }
        let bracketed = self.terminal_ui.bracketed_paste && session.grid.bracketed_paste();
        if self.terminal_ui.scroll_on_input {
            if let Some(session) = self.sessions.get_mut(session_id) {
                session.grid.scroll_to_bottom();
            }
        }
        let bytes = encode_paste(text, bracketed);
        let rid = self.ipc.session_input(session_id, Target::Active, &bytes);
        self.track(
            rid,
            Pending::SessionInput {
                session_id: session_id.to_string(),
            },
        );
        true
    }

    pub(crate) fn cancel_paste_confirm(&mut self, cx: &mut Context<Self>) {
        if self.paste_confirm.take().is_some() {
            cx.notify();
        }
    }

    /// Confirm the pending multiline paste: re-check that the target session is
    /// still valid/online, then send the stored normalized text.
    pub(crate) fn confirm_paste_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.paste_confirm.take() else {
            return;
        };
        if self.paste_target_ready(Some(pending.session_id.clone()), cx).is_some() {
            self.send_paste_to_session(&pending.session_id, &pending.text, cx);
        }
        cx.notify();
    }

    /// Shared `Dialog` confirmation for multiline clipboard pastes.
    pub(crate) fn render_paste_confirm_dialog(
        &mut self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pending = self.paste_confirm.clone()?;
        let (vw, vh) = self.viewport;
        let body = div()
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextBody))
                    .line_height(p.text_metric(MetricsKey::LineHeightBody))
                    .text_color(p.text_primary)
                    .child(SharedString::from(t_args(
                        "paste.confirm_desc",
                        &[("lines", pending.line_count.to_string())],
                    ))),
            )
            .child(
                div()
                    .id("paste-confirm-preview")
                    .w_full()
                    .rounded(p.metric_rem(MetricsKey::RadiusSm))
                    .bg(p.bg_surface)
                    .border(border_w(p))
                    .border_color(p.border_subtle)
                    .px(p.metric_rem(MetricsKey::SpaceSm))
                    .py(p.metric_rem(MetricsKey::SpaceXs))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(pending.preview)),
            );
        let cancel = secondary_button(
            p,
            "paste-confirm-cancel",
            t("common.cancel"),
            None,
            cx,
            |this, _window, cx| this.cancel_paste_confirm(cx),
        );
        let confirm = primary_button(
            p,
            "paste-confirm-confirm",
            t("paste.confirm_action"),
            None,
            true,
            cx,
            |this, _window, cx| this.confirm_paste_confirm(cx),
        );
        Some(
            Dialog::new("paste-confirm-dialog")
                .title(t("paste.confirm_title"))
                .width(DialogWidth::Medium)
                .body(body)
                .footer_items([cancel, confirm])
                .on_close(|this, _window, cx| this.cancel_paste_confirm(cx))
                .render(p, vw, vh, cx),
        )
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiline_paste_confirm_state_uses_bounded_preview_and_line_count() {
        let prep = prepare_paste_text("first\nsecond\n", true, true);
        assert!(prep.needs_confirm);
        let pending = PasteConfirm {
            session_id: "s1".into(),
            preview: paste_preview(&prep.text, PASTE_PREVIEW_CHARS),
            line_count: paste_line_count(&prep.text),
            text: prep.text,
        };
        assert_eq!(pending.line_count, 3);
        assert_eq!(pending.preview, "first\nsecond\n");
        assert!(pending.text.contains('\r'));

        // Single-line paste (including a lone trailing newline) never asks.
        let single = prepare_paste_text("ls -la\n", true, true);
        assert!(!single.needs_confirm);
        assert_eq!(single.text, "ls -la");

        // Preview is truncated at PASTE_PREVIEW_CHARS with an ellipsis.
        let large = "x".repeat(PASTE_PREVIEW_CHARS + 10);
        let preview = paste_preview(&large, PASTE_PREVIEW_CHARS);
        assert_eq!(preview.chars().count(), PASTE_PREVIEW_CHARS + 1);
        assert!(preview.ends_with('…'));
    }
}
