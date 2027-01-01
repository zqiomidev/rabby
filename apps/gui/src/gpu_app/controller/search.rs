//! Terminal full-buffer search: complete Core scrollback loading, result
//! recomputation against history + live viewport, viewport navigation and
//! VS Code-style find options (`Aa` / `ab` / `.*`).

use super::super::*;

use std::time::{Duration, Instant};

/// Background history resync cadence while search is open and output streams.
const TERM_SEARCH_HISTORY_REFRESH: Duration = Duration::from_millis(800);

#[derive(Clone, Copy, PartialEq, Eq)]
enum TermSearchPick {
    /// Query/options changed: choose the hit nearest the current viewport.
    NearViewport,
    /// Output/scroll/history refresh: keep the previous current hit if present.
    Preserve,
}

impl GuiApp {
    /// Ensure Core's complete retained scrollback is loaded for full-buffer
    /// search. `force` bypasses the background throttle (open/query/options).
    pub(crate) fn ensure_term_search_history(&mut self, session_id: &str, force: bool) {
        let should_request = match self.sessions.get(session_id) {
            Some(session) => {
                if session.pending_open
                    || session.history_in_flight
                    || session.pending_history.is_some()
                {
                    false
                } else {
                    let incomplete = !session.history_loaded
                        || session.history_dirty
                        || (session.core_history_len > session.grid.history_len()
                            && !session.history_truncated);
                    let throttle_ok = force
                        || session.history_requested_at.is_none_or(|at| {
                            Instant::now().duration_since(at) >= TERM_SEARCH_HISTORY_REFRESH
                        });
                    incomplete && throttle_ok
                }
            }
            None => false,
        };
        if should_request {
            self.request_session_history(session_id);
        }
    }

    /// Re-run the active query against the session's full buffer and update
    /// matches/current/status. `jump` reveals the current match when needed.
    fn recompute_term_search(&mut self, pick: TermSearchPick, jump: bool) {
        let query = self.term_search.query.clone();
        let options = self.term_search.options;
        let Some(session_id) = self.active_session_id() else {
            self.term_search.matches.clear();
            self.term_search.current = None;
            self.term_search.invalid_regex = false;
            self.term_search.loading = false;
            return;
        };
        let (result, loading, top_visible) = match self.sessions.get(&session_id) {
            Some(session) => {
                let loading = !query.is_empty()
                    && (!session.history_loaded
                        || session.history_in_flight
                        || session.pending_history.is_some());
                let result = if query.is_empty() {
                    Ok(Vec::new())
                } else {
                    session.grid.search_buffer(&query, options)
                };
                let history_len = session.grid.history_len();
                let top_visible =
                    history_len.saturating_sub(session.grid.scroll_offset().min(history_len));
                (result, loading, top_visible)
            }
            None => (Ok(Vec::new()), false, 0),
        };
        match result {
            Ok(matches) => {
                self.term_search.apply_matches(
                    matches,
                    pick == TermSearchPick::NearViewport,
                    top_visible,
                );
                self.term_search.loading = loading;
            }
            Err(_) => self.term_search.mark_invalid_regex(),
        }
        if jump {
            self.jump_to_current_match();
        }
    }

    pub(crate) fn open_terminal_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.term_search.open();
        if let Some(input) = &self.term_search_entity {
            let query = self.term_search.query.clone();
            input.update(cx, |state, cx| state.set_value(query, window, cx));
        }
        self.term_search_focus_after_open(window, cx);
        if let Some(session_id) = self.active_session_id() {
            self.ensure_term_search_history(&session_id, true);
        }
        self.refresh_term_search_keep_query();
        if self.term_search.loading {
            self.term_search.reveal_on_load = true;
        }
        if !self.term_search.query.is_empty() && self.term_search.current.is_some() {
            self.jump_to_current_match();
        }
        cx.notify();
    }

    pub(crate) fn term_search_focus_after_open(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_term_search(window, cx);
    }

    pub(crate) fn close_terminal_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.term_search.close();
        if !self.restore_closed_layer(super::focus::FocusLayer::TerminalSearch, window, cx) {
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }

    /// Query changed: recompute immediately (near the current viewport) and
    /// reveal the selected match.
    pub(crate) fn refresh_term_search(&mut self, query: &str) {
        self.term_search.query = query.to_string();
        if self.term_search.query.is_empty() {
            self.term_search.matches.clear();
            self.term_search.current = None;
            self.term_search.invalid_regex = false;
            self.term_search.loading = false;
            self.term_search.reveal_on_load = false;
            return;
        }
        if let Some(session_id) = self.active_session_id() {
            self.ensure_term_search_history(&session_id, true);
        }
        self.recompute_term_search(TermSearchPick::NearViewport, true);
        self.term_search.reveal_on_load = self.term_search.loading;
    }

    /// Re-run the active query after output/scroll/history changes without
    /// moving the viewport away from where the user is reading.
    pub(crate) fn refresh_term_search_keep_query(&mut self) {
        if !self.term_search.open || self.term_search.query.is_empty() {
            self.term_search.matches.clear();
            self.term_search.current = None;
            self.term_search.invalid_regex = false;
            self.term_search.loading = false;
            return;
        }
        let Some(session_id) = self.active_session_id() else {
            self.term_search.matches.clear();
            self.term_search.current = None;
            self.term_search.invalid_regex = false;
            self.term_search.loading = false;
            return;
        };
        let was_loading = self.term_search.loading;
        self.ensure_term_search_history(&session_id, false);
        let completed = was_loading
            && self.sessions.get(&session_id).is_some_and(|session| {
                session.history_loaded
                    && !session.history_in_flight
                    && session.pending_history.is_none()
            });
        // Initial search while history was loading: once the complete history
        // arrives, pick the nearest visible match and reveal it. Background
        // resyncs keep the current hit without moving the viewport.
        let reveal = completed && self.term_search.reveal_on_load;
        if completed {
            self.term_search.reveal_on_load = false;
        }
        let pick = if reveal {
            TermSearchPick::NearViewport
        } else {
            TermSearchPick::Preserve
        };
        self.recompute_term_search(pick, reveal);
    }

    /// Scroll the current match into the viewport (centered where possible);
    /// matches already visible keep the current offset.
    pub(crate) fn jump_to_current_match(&mut self) {
        let Some(m) = self.term_search.current_match() else {
            return;
        };
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        if let Some(session) = self.sessions.get_mut(&session_id) {
            session.selection = None;
            if session.grid.visible_row_for_line(m.line).is_none() {
                let offset = session.grid.scroll_offset_for_line(m.line);
                session.pending_scroll_offset = None;
                session.grid.set_scroll_offset(offset);
            }
        }
    }

    pub(crate) fn term_search_next(&mut self, cx: &mut Context<Self>) {
        self.term_search.reveal_on_load = false;
        if self.term_search.next().is_some() {
            self.jump_to_current_match();
        }
        cx.notify();
    }

    pub(crate) fn term_search_prev(&mut self, cx: &mut Context<Self>) {
        self.term_search.reveal_on_load = false;
        if self.term_search.previous().is_some() {
            self.jump_to_current_match();
        }
        cx.notify();
    }

    fn rerun_term_search_options(&mut self, cx: &mut Context<Self>) {
        if let Some(session_id) = self.active_session_id() {
            self.ensure_term_search_history(&session_id, true);
        }
        self.recompute_term_search(TermSearchPick::Preserve, true);
        self.term_search.reveal_on_load = self.term_search.loading;
        cx.notify();
    }

    pub(crate) fn term_search_toggle_case(&mut self, cx: &mut Context<Self>) {
        self.term_search.options.case_sensitive = !self.term_search.options.case_sensitive;
        self.rerun_term_search_options(cx);
    }

    pub(crate) fn term_search_toggle_word(&mut self, cx: &mut Context<Self>) {
        self.term_search.options.whole_word = !self.term_search.options.whole_word;
        self.rerun_term_search_options(cx);
    }

    pub(crate) fn term_search_toggle_regex(&mut self, cx: &mut Context<Self>) {
        self.term_search.options.regex = !self.term_search.options.regex;
        self.rerun_term_search_options(cx);
    }

    /// True while an open search is still waiting for complete Core history
    /// and no request is currently in flight (e.g. a stale seq response).
    pub(crate) fn term_search_needs_history_retry(&self) -> bool {
        self.term_search.open
            && self.term_search.loading
            && !self.term_search.query.is_empty()
            && self
                .active_session_id()
                .and_then(|id| self.sessions.get(&id))
                .is_some_and(|session| {
                    !session.history_in_flight && session.pending_history.is_none()
                })
    }

    /// Retry a stale/failed history fetch for an open search after a short
    /// delay, bypassing the background throttle.
    pub(crate) fn schedule_term_search_history_retry(&mut self, cx: &mut Context<Self>) {
        if self.term_search.history_retry_armed {
            return;
        }
        self.term_search.history_retry_armed = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            this.update(cx, |app, cx| {
                app.term_search.history_retry_armed = false;
                if !app.term_search_needs_history_retry() {
                    return;
                }
                if let Some(session_id) = app.active_session_id() {
                    if let Some(session) = app.sessions.get_mut(&session_id) {
                        session.history_requested_at = None;
                    }
                    app.ensure_term_search_history(&session_id, true);
                }
                app.refresh_term_search_keep_query();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
