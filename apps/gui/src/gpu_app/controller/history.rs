//! Core scrollback (`session.history`) synchronization: initial history load,
//! gap recovery for fast output and pending-response seq alignment.

use super::super::*;

use rabby_protocol::{TerminalHistory, TerminalSnapshot};
use rabby_terminal_render::TerminalGrid;

impl GuiApp {
    /// Request the complete Core-retained scrollback for a session (bounded by
    /// the IPC frame budget). `max_lines: 0` asks for the actor's full
    /// configured scrollback instead of the old hardcoded 1000-line limit.
    pub(crate) fn request_session_history(&mut self, session_id: &str) {
        let can_request = match self.sessions.get_mut(session_id) {
            Some(session) if !session.history_in_flight => {
                session.history_in_flight = true;
                session.history_requested_at = Some(Instant::now());
                true
            }
            _ => false,
        };
        if !can_request {
            return;
        }
        let rid = self.ipc.session_history(session_id, 0);
        self.track(rid, Pending::SessionHistory { session_id: session_id.to_string() });
    }

    /// Refresh the complete scrollback from Core when output was applied since
    /// the last history snapshot and the user starts scrolling up.
    pub(crate) fn refresh_scrollback_if_stale(&mut self, session_id: &str) {
        let should = self.sessions.get(session_id).is_some_and(|session| {
            session.history_dirty && !session.history_in_flight && session.pending_history.is_none()
        });
        if should {
            self.request_session_history(session_id);
        }
    }

    pub(crate) fn apply_snapshot(&mut self, snapshot: &TerminalSnapshot) {
        let mut applied = false;
        let mut need_history = false;
        if let Some(session) = self.sessions.get_mut(&snapshot.session_id) {
            // Preserve local scrollback across reconnect/resizes: only after
            // the new grid accepted the snapshot, carry the previous history
            // over (at the session's configured capacity). Core history is
            // fetched once when the local history is still empty (e.g. after
            // GUI/Core restart).
            let mut grid = TerminalGrid::new(snapshot.cols.max(1), snapshot.rows.max(1));
            if grid.apply_snapshot(snapshot).is_ok() {
                grid.set_max_history(session.scrollback_lines.max(1));
                let old_history = session.grid.take_history();
                if !old_history.is_empty() {
                    grid.set_history(old_history);
                }
                session.grid = grid;
                session.shape_generation = session.shape_generation.wrapping_add(1);
                session.has_snapshot = true;
                if session.pending_history.take().is_some() {
                    // A snapshot moved the grid past the pending history seq;
                    // fetch fresh history on the next upward scroll.
                    session.history_in_flight = false;
                    session.history_dirty = true;
                }
                applied = true;
                if !session.history_loaded
                    && !session.history_in_flight
                    && session.grid.history_len() == 0
                {
                    session.history_in_flight = true;
                    need_history = true;
                }
            }
        }
        if applied {
            self.ipc.observe_delta(&snapshot.session_id, snapshot.seq);
            if need_history {
                // `max_lines: 0` requests the full Core-configured scrollback;
                // Core caps it to the capacity and IPC frame budget.
                let rid = self.ipc.session_history(&snapshot.session_id, 0);
                self.track(
                    rid,
                    Pending::SessionHistory {
                        session_id: snapshot.session_id.clone(),
                    },
                );
            }
            if self.active_session_id().as_deref() == Some(snapshot.session_id.as_str()) {
                // Snapshot replaced the grid; drop out-of-range selection.
                if let Some(session) = self.sessions.get_mut(&snapshot.session_id) {
                    session.selection = None;
                }
                self.refresh_term_search_keep_query();
            }
        }
    }

    /// Accept a Core `session.history` response. When the grid is exactly at
    /// `history.seq`, the complete Core history replaces the local heuristic
    /// scrollback (filling gaps from fast output). When the grid is behind,
    /// keep the response pending until deltas catch up; when the grid is
    /// already ahead, retry on the next upward scroll / search refresh.
    pub(crate) fn apply_history(&mut self, history: TerminalHistory) {
        let session_id = history.session_id.clone();
        let mut refresh_search = false;
        if let Some(session) = self.sessions.get_mut(&session_id) {
            match session.grid.seq().cmp(&history.seq) {
                std::cmp::Ordering::Equal => {
                    session.history_loaded = true;
                    if history.lines.is_empty() {
                        session.history_truncated =
                            history.truncated || history.lines.len() < history.total_lines;
                        session.core_history_len = history.total_lines;
                        if history.total_lines == 0 {
                            // Core retains no scrollback (e.g. after Clear):
                            // drop any stale local heuristic history.
                            session.grid.clear_history();
                        }
                        session.history_in_flight = false;
                        session.history_dirty = false;
                        refresh_search = true;
                    } else {
                        apply_history_snapshot(session, history);
                        refresh_search = true;
                    }
                }
                std::cmp::Ordering::Less => {
                    // Still in flight until the matching seq arrives; do not
                    // mark the history as loaded yet.
                    session.pending_history = Some(history);
                    refresh_search = true;
                }
                std::cmp::Ordering::Greater => {
                    // Grid moved ahead while the response was in flight; the
                    // snapshot is stale. Mark dirty so search/scroll retries.
                    session.history_in_flight = false;
                    session.history_dirty = true;
                    refresh_search = true;
                }
            }
        }
        if refresh_search
            && self.active_session_id().as_deref() == Some(session_id.as_str())
        {
            // Recompute full-buffer search status/matches after every history
            // response (applied, pending or stale) so loading never concludes
            // results from an incomplete scrollback.
            self.refresh_term_search_keep_query();
        }
    }
}

/// Replace a session's local scrollback with a complete Core history snapshot
/// captured at the grid's current seq. The grid keeps at least as many lines
/// as Core returned (and never fewer than the session's configured capacity).
pub(super) fn apply_history_snapshot(session: &mut SessionView, history: TerminalHistory) {
    session.history_in_flight = false;
    session.history_loaded = true;
    session.history_dirty = false;
    session.history_truncated =
        history.truncated || history.lines.len() < history.total_lines;
    session.pending_history = None;
    session.core_history_len = history.total_lines;
    if history.lines.is_empty() {
        if history.total_lines == 0 {
            session.grid.clear_history();
        }
        session.pending_scroll_offset = None;
        return;
    }
    let previous_offset = session.grid.scroll_offset();
    let target_offset = session
        .pending_scroll_offset
        .take()
        .unwrap_or(previous_offset);
    let capacity = session.scrollback_lines.max(history.lines.len()).max(1);
    session.grid.set_max_history(capacity);
    // Drop the previous scrollback before building the new draw lines so the
    // replacement peak does not hold both generations at once (PERF-06).
    session.grid.clear_history();
    let _ = session.grid.seed_history(&history);
    if session.grid.history_len() < history.total_lines {
        // Local capacity/byte budget could not hold every retained line.
        session.history_truncated = true;
    }
    // Keep the viewer anchored where it was (or at the scrollbar seek target)
    // after the complete Core history replaces the local scrollback.
    let max_offset = session.grid.history_len();
    session.grid.set_scroll_offset(target_offset.min(max_offset));
}
