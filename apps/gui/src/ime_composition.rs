//! Terminal IME composition state (docs/03 §6, docs/PROGRESS P3).
//!
//! Tracks the in-flight preedit text between the platform IME and the terminal
//! while leaving byte injection to the committed-text path. Pure logic so the
//! composition lifecycle is unit-testable without a window or IME runtime.

use std::ops::Range;

/// Result of committing a composition or committed text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImeCommit {
    /// Nothing to send (empty commit / cancelled composition).
    Empty,
    /// UTF-8 bytes that should be written to the terminal session.
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerminalImeState {
    preedit: String,
}

impl TerminalImeState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Current in-flight composition (empty when not composing).
    pub fn preedit(&self) -> &str {
        &self.preedit
    }

    pub fn is_composing(&self) -> bool {
        !self.preedit.is_empty()
    }

    /// Platform reported a new composition string (`replace_and_mark_text_in_range`).
    /// Text is only displayed as preedit, never sent to the session yet.
    pub fn accept_composition(&mut self, new_text: &str) {
        self.preedit = new_text.to_string();
    }

    /// Composition ended without committing (`unmark_text` / cancel).
    pub fn unmark(&mut self) {
        self.preedit.clear();
    }

    /// Commit `text` (from `replace_text_in_range`), ending any composition.
    /// Returns the bytes to inject; newlines/characters are passed through as
    /// UTF-8 without shell reinterpretation.
    pub fn commit(&mut self, text: &str) -> ImeCommit {
        self.preedit.clear();
        if text.is_empty() {
            ImeCommit::Empty
        } else {
            ImeCommit::Bytes(text.as_bytes().to_vec())
        }
    }

    /// UTF-16 length of the current preedit (platform text APIs use UTF-16).
    pub fn preedit_utf16_len(&self) -> usize {
        self.preedit.encode_utf16().count()
    }

    /// Marked (composition) range in UTF-16 code units, `None` when idle.
    pub fn marked_range_utf16(&self) -> Option<Range<usize>> {
        if self.preedit.is_empty() {
            None
        } else {
            Some(0..self.preedit_utf16_len())
        }
    }

    /// Slice of the preedit for a UTF-16 range (clamped to the preedit).
    pub fn text_for_range(&self, range: Range<usize>) -> String {
        let units: Vec<u16> = self.preedit.encode_utf16().collect();
        let start = range.start.min(units.len());
        let end = range.end.min(units.len()).max(start);
        String::from_utf16_lossy(&units[start..end])
    }
}

/// True for printable single-character keystrokes that should be produced by
/// the platform text-input path (`TranslateMessage` -> `WM_CHAR` ->
/// `replace_text_in_range`) instead of being encoded from the keydown event.
///
/// This keeps IME composition/commit authoritative (raw pinyin letters are not
/// forwarded twice) while named keys (`enter`, `tab`, `space`, arrows, ...)
/// stay on the terminal keydown path — Windows emits them with
/// `key_char == None` because control characters are stripped.
pub fn is_text_input_key(
    key: &str,
    ctrl: bool,
    alt: bool,
    platform: bool,
) -> bool {
    !ctrl && !alt && !platform && key.chars().count() == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_input_key_filter_keeps_named_keys_on_keydown_path() {
        assert!(is_text_input_key("a", false, false, false));
        assert!(is_text_input_key("=", false, false, false));
        for key in ["enter", "return", "tab", "space", "backspace", "up", "escape"] {
            assert!(
                !is_text_input_key(key, false, false, false),
                "named key '{key}' must stay on the keydown path"
            );
        }
        assert!(!is_text_input_key("c", true, false, false));
        assert!(!is_text_input_key("a", false, true, false));
        assert!(!is_text_input_key("a", false, false, true));
        assert!(!is_text_input_key("", false, false, false));
    }

    #[test]
    fn composition_displays_without_injecting_and_commit_sends_utf8() {
        let mut ime = TerminalImeState::new();
        assert!(!ime.is_composing());
        assert_eq!(ime.marked_range_utf16(), None);

        ime.accept_composition("nihao");
        assert!(ime.is_composing());
        assert_eq!(ime.preedit(), "nihao");
        assert_eq!(ime.marked_range_utf16(), Some(0..5));

        // Candidate selection updates the preedit (multi-byte UTF-8).
        ime.accept_composition("你好");
        assert_eq!(ime.preedit(), "你好");
        assert_eq!(ime.preedit_utf16_len(), 2);
        assert_eq!(ime.text_for_range(0..1), "你");
        assert_eq!(ime.text_for_range(1..2), "好");
        assert_eq!(ime.text_for_range(0..99), "你好");

        // Commit clears the preedit and yields raw UTF-8 bytes.
        match ime.commit("你好") {
            ImeCommit::Bytes(bytes) => assert_eq!(bytes, "你好".as_bytes()),
            other => panic!("unexpected: {other:?}"),
        }
        assert!(!ime.is_composing());
        assert_eq!(ime.marked_range_utf16(), None);

        // Empty commit (e.g. IME cancel) sends nothing.
        ime.accept_composition("abc");
        assert_eq!(ime.commit(""), ImeCommit::Empty);
        assert!(!ime.is_composing());

        // unmark_text cancels without sending.
        ime.accept_composition("xyz");
        ime.unmark();
        assert_eq!(ime.preedit(), "");
    }

    #[test]
    fn ascii_commit_preserves_single_bytes_and_clamps_ranges() {
        let mut ime = TerminalImeState::new();
        ime.accept_composition("ab");
        assert_eq!(ime.text_for_range(5..9), "");
        assert_eq!(ime.text_for_range(1..99), "b");
        assert_eq!(ime.commit("a"), ImeCommit::Bytes(vec![b'a']));
    }
}
