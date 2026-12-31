//! ANSI escape-sequence tokenizer helpers for the terminal highlighter.
//!
//! Only control sequences are recognized here; text segments are handled by
//! the caller using UTF-8 boundaries so multi-byte characters and emoji are
//! never split.

/// Result of scanning one escape sequence starting at an ESC byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscapeParse {
    /// Complete control sequence ending at `end` (exclusive).
    Complete { end: usize },
    /// Sequence is not complete yet; keep the bytes as carry.
    Incomplete,
}

/// Parse the ANSI control sequence starting at `start` (which must be ESC).
/// Handles CSI, OSC, DCS/PM/APC and two-byte/intermediate ESC sequences.
pub fn parse_escape(bytes: &[u8], start: usize) -> EscapeParse {
    let len = bytes.len();
    if start >= len || bytes[start] != 0x1b {
        return EscapeParse::Complete { end: start };
    }
    let Some(&second) = bytes.get(start + 1) else {
        return EscapeParse::Incomplete;
    };
    match second {
        b'[' => {
            let mut i = start + 2;
            while i < len && (0x20..=0x3f).contains(&bytes[i]) {
                i += 1;
            }
            if i >= len {
                return EscapeParse::Incomplete;
            }
            if (0x40..=0x7e).contains(&bytes[i]) {
                EscapeParse::Complete { end: i + 1 }
            } else {
                // Malformed CSI byte; treat ESC + '[' + byte as complete to
                // avoid stalling the stream forever.
                EscapeParse::Complete { end: i + 1 }
            }
        }
        b']' | b'P' | b'^' | b'_' => {
            let allow_bel = second == b']';
            let mut i = start + 2;
            while i < len {
                let b = bytes[i];
                if allow_bel && b == 0x07 {
                    return EscapeParse::Complete { end: i + 1 };
                }
                if b == 0x9c {
                    return EscapeParse::Complete { end: i + 1 };
                }
                if b == 0x1b {
                    if i + 1 >= len {
                        return EscapeParse::Incomplete;
                    }
                    if bytes[i + 1] == b'\\' {
                        return EscapeParse::Complete { end: i + 2 };
                    }
                }
                i += 1;
            }
            EscapeParse::Incomplete
        }
        _ => {
            let mut i = start + 1;
            while i < len && (0x20..=0x2f).contains(&bytes[i]) {
                i += 1;
            }
            if i >= len {
                return EscapeParse::Incomplete;
            }
            if (0x30..=0x7e).contains(&bytes[i]) {
                EscapeParse::Complete { end: i + 1 }
            } else {
                EscapeParse::Complete { end: start + 2 }
            }
        }
    }
}

/// Whether a raw byte terminates/flushes the current text run immediately
/// (`\n`, `\r`, other C0 controls and DEL). ESC is handled separately.
pub fn is_control_byte(byte: u8) -> bool {
    byte < 0x20 || byte == 0x7f
}

/// Split incomplete trailing UTF-8 bytes: returns `(prefix_len, has_partial)`
/// where `prefix_len` is the valid UTF-8 prefix length. Malformed bytes are
/// treated as complete (decoded lossily by the caller) rather than carried.
pub fn complete_utf8_prefix(bytes: &[u8]) -> (usize, bool) {
    match std::str::from_utf8(bytes) {
        Ok(_) => (bytes.len(), false),
        Err(err) if err.error_len().is_none() => (err.valid_up_to(), true),
        Err(_) => (bytes.len(), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_csi_osc_and_incomplete_sequences() {
        assert_eq!(
            parse_escape(b"\x1b[38;2;1;2;3mrest", 0),
            EscapeParse::Complete { end: 13 }
        );
        assert_eq!(parse_escape(b"\x1b[31", 0), EscapeParse::Incomplete);
        assert_eq!(parse_escape(b"\x1b]0;title\x07x", 0), EscapeParse::Complete { end: 10 });
        assert_eq!(parse_escape(b"\x1b]0;title\x1b", 0), EscapeParse::Incomplete);
        assert_eq!(parse_escape(b"\x1b]0;title\x1b\\x", 0), EscapeParse::Complete { end: 11 });
        assert_eq!(parse_escape(b"\x1bM", 0), EscapeParse::Complete { end: 2 });
        assert_eq!(parse_escape(b"\x1b", 0), EscapeParse::Incomplete);
        assert_eq!(parse_escape(b"\x1b(", 0), EscapeParse::Incomplete);
        assert_eq!(parse_escape(b"\x1b(Bx", 0), EscapeParse::Complete { end: 3 });
    }

    #[test]
    fn detects_control_bytes_and_partial_utf8() {
        assert!(is_control_byte(b'\n'));
        assert!(is_control_byte(b'\r'));
        assert!(is_control_byte(0x01));
        assert!(!is_control_byte(b'a'));
        assert!(!is_control_byte(0xc3));
        let emoji = "😀".as_bytes();
        assert_eq!(complete_utf8_prefix(&emoji[..3]), (0, true));
        assert_eq!(complete_utf8_prefix(&emoji), (4, false));
        assert_eq!(complete_utf8_prefix(b"ab"), (2, false));
        assert_eq!(complete_utf8_prefix(&[0xff]), (1, false));
    }
}
