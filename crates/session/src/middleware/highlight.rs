//! Terminal highlight middleware integration methods for SessionMiddleware.

use std::sync::Arc;
use std::time::Instant;

use rabby_logging::HighlightRuleSet;

use super::SessionMiddleware;
#[cfg(test)]
use super::{hex_dump, replace_newlines, NewlineMode, SessionOutput, StreamOutputMode};
use crate::highlight::TerminalHighlighter;

impl SessionMiddleware {
    /// Mount terminal highlighting for a new session (initial rules). No-op
    /// when a highlighter is already mounted; use [`Self::update_highlights`]
    /// for hot replacement.
    pub fn mount_highlights(&mut self, rules: Arc<HighlightRuleSet>) {
        if self.highlights.is_none() {
            self.highlights = Some(TerminalHighlighter::new(rules));
        } else {
            self.update_highlights(Some(rules), Instant::now());
        }
    }

    /// Hot-replace or unmount the terminal highlight rules.
    ///
    /// - `Some(rules)`: replace compiled rules, preserving stream state (SGR,
    ///   alt-screen, carry, deadlines) when already mounted; mount fresh when
    ///   previously unmounted.
    /// - `None`: flush the carry tail first, then remove the middleware.
    ///
    /// Returns bytes that must still be fed to the terminal (tail flush on
    /// unmount), empty otherwise.
    pub fn update_highlights(
        &mut self,
        rules: Option<Arc<HighlightRuleSet>>,
        now: Instant,
    ) -> Vec<u8> {
        match (rules, self.highlights.as_mut()) {
            (Some(rules), Some(active)) => {
                active.replace_rules(rules);
                Vec::new()
            }
            (Some(rules), None) => {
                self.highlights = Some(TerminalHighlighter::new(rules));
                Vec::new()
            }
            (None, Some(active)) => {
                let tail = active.unmount(now);
                self.highlights = None;
                tail
            }
            (None, None) => Vec::new(),
        }
    }

    /// Flush highlight carry whose fallback deadline elapsed (16ms text /
    /// 50ms incomplete escape).
    pub fn flush_highlights(&mut self, now: Instant) -> Vec<u8> {
        self.highlights
            .as_mut()
            .map(|h| h.flush_due(now))
            .unwrap_or_default()
    }

    /// Force-flush the highlight carry tail regardless of deadline.
    pub fn force_flush_highlights(&mut self, now: Instant) -> Vec<u8> {
        self.highlights
            .as_mut()
            .map(|h| h.flush_all(now))
            .unwrap_or_default()
    }

    /// Next highlight flush deadline, if any carry is pending.
    pub fn next_highlight_deadline(&self) -> Option<Instant> {
        self.highlights.as_ref().and_then(|h| h.next_deadline())
    }

    /// Reset highlight stream state (new transport after reconnect) while
    /// keeping the mounted rules.
    pub fn reset_highlight_stream(&mut self) {
        if let Some(highlighter) = self.highlights.as_mut() {
            highlighter.reset_stream_state();
        }
    }

    pub fn has_active_highlights(&self) -> bool {
        self.highlights.as_ref().is_some_and(|h| h.is_active())
    }

    pub fn has_pending_highlights(&self) -> bool {
        self.highlights.as_ref().is_some_and(|h| h.has_pending())
    }

    /// Test/deterministic variant of [`Self::on_session_output`] using an
    /// explicit clock instant for highlight carry deadlines.
    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn on_session_output_at(&mut self, data: &[u8], now: Instant) -> SessionOutput {
        let sends = self.match_scripts(data);
        let converted = if self.config.output_newlines == NewlineMode::Keep {
            data.to_vec()
        } else {
            replace_newlines(data, self.config.output_newlines)
        };
        let mut display = if self.config.output_mode == StreamOutputMode::Hex {
            let mut out = Vec::with_capacity(converted.len() * 4 + 16);
            out.extend_from_slice(b"\r\n");
            out.extend_from_slice(hex_dump(&converted).as_bytes());
            out.extend_from_slice(b"\r\n\n");
            out
        } else {
            converted
        };
        if let Some(highlighter) = self.highlights.as_mut() {
            display = highlighter.feed(&display, now);
        }
        SessionOutput { display, sends }
    }

}
