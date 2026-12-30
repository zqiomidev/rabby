//! Pure state machine that strips ANSI/VT escape sequences and control
//! sequences from terminal text (docs/08 §2).
//!
//! Session logs in `text` / `jsonl` formats can optionally remove ANSI escape
//! sequences (`logging.sessions.strip_ansi`, default `true`); `raw` logs always
//! keep the exact bytes and never call this module.
//!
//! Supported sequences (ECMA-48 / VT):
//! - CSI (`ESC [` ... final byte 0x40–0x7E) and C1 CSI (`U+009B`);
//! - OSC (`ESC ]` ... terminated by BEL or ST) and C1 OSC (`U+009D`);
//! - DCS (`ESC P`), SOS (`ESC X`), PM (`ESC ^`), APC (`ESC _`) terminated by ST;
//! - two-byte ESC sequences and ESC intermediate sequences (e.g. charset
//!   designation `ESC ( B`);
//! - C1 ST (`U+009C`) and other stray C1 controls.
//!
//! State is kept across calls to [`AnsiStripper::push`], so a sequence split
//! across terminal output chunks is still stripped correctly. Ordinary text,
//! newlines, tabs and non-ANSI Unicode characters are preserved verbatim.

/// Parser state for ANSI escape/control sequences.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum State {
    #[default]
    Ground,
    /// Saw `ESC`; waiting for the sequence introducer/final byte.
    Escape,
    /// Saw `ESC` followed by intermediate bytes (0x20–0x2F).
    EscapeIntermediate,
    /// Inside a CSI parameter/intermediate/final sequence.
    Csi,
    /// Inside an OSC string (BEL or ST terminated).
    Osc,
    /// Inside a DCS string (ST terminated).
    Dcs,
    /// Inside an SOS string (ST terminated).
    Sos,
    /// Inside a PM string (ST terminated).
    Pm,
    /// Inside an APC string (ST terminated).
    Apc,
    /// Saw `ESC` inside one of the string states; a following `\` ends it.
    StringEscape,
}

/// Stateful ANSI/control-sequence stripper. Feed text chunks in order and
/// concatenate the non-empty return values.
#[derive(Debug, Clone, Default)]
pub struct AnsiStripper {
    state: State,
    /// String state to return to when `StringEscape` was not `ESC \` (ST).
    string_return: State,
}

impl AnsiStripper {
    pub fn new() -> Self {
        Self::default()
    }

    /// True when no escape sequence is currently pending across chunks.
    pub fn is_ground(&self) -> bool {
        self.state == State::Ground
    }

    /// Strip ANSI/control sequences from `input`, carrying parser state across
    /// calls. Normal text is returned unchanged.
    pub fn push(&mut self, input: &str) -> String {
        if matches!(
            self.state,
            State::Ground
        ) && !input.chars().any(is_control_or_esc)
        {
            return input.to_string();
        }
        let mut out = String::with_capacity(input.len());
        for ch in input.chars() {
            let (next_state, emit) = self.step(ch);
            self.state = next_state;
            if let Some(text) = emit {
                out.push(text);
            }
        }
        out
    }

    /// Transition for one character; returns `(next_state, emitted_char)`.
    fn step(&mut self, ch: char) -> (State, Option<char>) {
        match self.state {
            State::Ground => {
                if ch == '\u{1b}' {
                    (State::Escape, None)
                } else {
                    match ch {
                        '\u{009b}' => (State::Csi, None),
                        '\u{009d}' => (State::Osc, None),
                        '\u{0090}' => (State::Dcs, None),
                        '\u{0098}' => (State::Sos, None),
                        '\u{009e}' => (State::Pm, None),
                        '\u{009f}' => (State::Apc, None),
                        // Stray C1 control characters are control sequences
                        // rather than printable text.
                        c if ('\u{0080}'..='\u{009f}').contains(&c) => (State::Ground, None),
                        c => (State::Ground, Some(c)),
                    }
                }
            }
            State::Escape => match ch {
                '[' => (State::Csi, None),
                ']' => (State::Osc, None),
                'P' => (State::Dcs, None),
                'X' => (State::Sos, None),
                '^' => (State::Pm, None),
                '_' => (State::Apc, None),
                '\u{1b}' => (State::Escape, None),
                '\u{009c}' => (State::Ground, None),
                '\u{0020}'..='\u{002f}' => (State::EscapeIntermediate, None),
                '\u{0030}'..='\u{007e}' => (State::Ground, None),
                // Malformed ESC before a control/whitespace character: abort
                // the escape and keep the character as ordinary text.
                c => (State::Ground, Some(c)),
            },
            State::EscapeIntermediate => match ch {
                '\u{0020}'..='\u{002f}' => (State::EscapeIntermediate, None),
                '\u{0030}'..='\u{007e}' => (State::Ground, None),
                '\u{1b}' => (State::Escape, None),
                c => (State::Ground, Some(c)),
            },
            State::Csi => match ch {
                '\u{0040}'..='\u{007e}' => (State::Ground, None),
                '\u{1b}' => (State::Escape, None),
                '\u{009c}' => (State::Ground, None),
                _ => (State::Csi, None),
            },
            State::Osc => self.step_string(ch, true),
            State::Dcs => self.step_string(ch, false),
            State::Sos => self.step_string(ch, false),
            State::Pm => self.step_string(ch, false),
            State::Apc => self.step_string(ch, false),
            State::StringEscape => match ch {
                '\\' => (State::Ground, None),
                '\u{1b}' => (State::StringEscape, None),
                '\u{009c}' => (State::Ground, None),
                '\u{0007}' if self.string_return == State::Osc => (State::Ground, None),
                // Not an ST: stay inside the enclosing string.
                _ => (self.string_return, None),
            },
        }
    }

    fn step_string(&mut self, ch: char, bel_terminates: bool) -> (State, Option<char>) {
        let string_state = self.state;
        if ch == '\u{009c}' || (bel_terminates && ch == '\u{0007}') {
            (State::Ground, None)
        } else if ch == '\u{1b}' {
            self.string_return = string_state;
            (State::StringEscape, None)
        } else {
            (string_state, None)
        }
    }
}

fn is_control_or_esc(ch: char) -> bool {
    ch == '\u{1b}' || ('\u{0080}'..='\u{009f}').contains(&ch)
}

/// Convenience wrapper: strip all ANSI/control sequences from a complete
/// string (equivalent to a one-shot [`AnsiStripper`]).
pub fn strip_ansi(input: &str) -> String {
    let mut stripper = AnsiStripper::new();
    stripper.push(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_sgr_and_basic_csi_sequences() {
        assert_eq!(strip_ansi("\x1b[31mred\x1b[0m plain"), "red plain");
        assert_eq!(strip_ansi("a\x1b[1;32mb\x1b[0mc"), "abc");
        assert_eq!(strip_ansi("\x1b[2Kclear\x1b[1A"), "clear");
        // C1 CSI form (U+009B) is also stripped.
        assert_eq!(strip_ansi("\u{009b}31mred"), "red");
    }

    #[test]
    fn strips_osc_dcs_sos_pm_apc_strings() {
        assert_eq!(strip_ansi("\x1b]0;window title\x07visible"), "visible");
        assert_eq!(strip_ansi("\x1b]0;title\x1b\\visible"), "visible");
        assert_eq!(strip_ansi("\x1b]52;c;abc\x07x"), "x");
        assert_eq!(strip_ansi("\x1bPq#0;2;0;0;0\x1b\\ok"), "ok");
        assert_eq!(strip_ansi("\x1bXignored\x1b\\ok"), "ok");
        assert_eq!(strip_ansi("\x1b^ignored\x1b\\ok"), "ok");
        assert_eq!(strip_ansi("\x1b_ignored\x1b\\ok"), "ok");
        assert_eq!(strip_ansi("\u{009d}0;title\u{009c}ok"), "ok");
    }

    #[test]
    fn strips_two_byte_esc_and_charset_sequences() {
        assert_eq!(strip_ansi("\x1b7save\x1b8restore"), "saverestore");
        assert_eq!(strip_ansi("\x1b(Bhello"), "hello");
        assert_eq!(strip_ansi("\x1b)0line"), "line");
        assert_eq!(strip_ansi("\x1bcls"), "ls");
    }

    #[test]
    fn preserves_plain_text_newlines_tabs_and_unicode() {
        let text = "中文 😀\tline\r\nnext\u{0080}end";
        assert_eq!(strip_ansi(text), "中文 😀\tline\r\nnextend");
        assert_eq!(strip_ansi("plain text"), "plain text");
    }

    #[test]
    fn state_carries_across_chunk_boundaries() {
        let full = "pre\x1b[31mred\x1b[0m \x1b]0;title\x07post\x1bPdata\x1b\\end";
        let expected = "prered postend";
        assert_eq!(strip_ansi(full), expected);
        for split in 1..full.len() {
            if !full.is_char_boundary(split) {
                continue;
            }
            let mut stripper = AnsiStripper::new();
            let a = stripper.push(&full[..split]);
            let b = stripper.push(&full[split..]);
            assert_eq!(format!("{a}{b}"), expected, "split at {split}");
        }
        // Single-character feeding also works (including ST terminated OSC).
        let mut stripper = AnsiStripper::new();
        let out: String = full.chars().map(|c| stripper.push(&c.to_string())).collect();
        assert_eq!(out, expected);
    }

    #[test]
    fn incomplete_sequence_at_end_is_dropped_and_next_chunk_resumes() {
        let mut stripper = AnsiStripper::new();
        assert_eq!(stripper.push("text\x1b["), "text");
        assert!(!stripper.is_ground());
        assert_eq!(stripper.push("31mred"), "red");
        assert!(stripper.is_ground());

        // Unterminated OSC consumes the rest of the stream (no leaked title).
        assert_eq!(strip_ansi("a\x1b]0;unterminated"), "a");
    }
}
