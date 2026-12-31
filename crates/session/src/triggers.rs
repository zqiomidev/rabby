//! Session-side raw-output helpers shared with login scripts.
//!
//! The standalone trigger engine lives in the `rabby-trigger` crate; this
//! module keeps the cross-chunk line assembler, rolling match window and ANSI
//! stripper used by [`crate::middleware::SessionMiddleware`]. Terminal-output
//! triggers no longer execute quick commands and no longer couple to
//! `QuickCommandTrigger`.

use std::borrow::Cow;

pub use rabby_trigger::{
    SendStep, TriggerCaptures, TriggerHit, TriggerRuleSpec, TriggerScanner,
};

/// Maximum bytes buffered for a single unterminated line (matches the session
/// log line buffer, `crates/logging/src/session.rs`).
pub const MAX_LINE_BUFFER_BYTES: usize = 64 * 1024;

/// Cross-chunk line assembler shared with login scripts.
///
/// Buffers raw bytes until a `\r` or `\n` terminator, swallows the LF of a
/// CRLF pair, and yields complete lines as lossy UTF-8 strings. An
/// unterminated tail is flushed with `drain_line()`.
#[derive(Debug, Default)]
pub struct LineAssembler {
    buf: Vec<u8>,
    skip_lf_after_cr: bool,
}

impl LineAssembler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed raw bytes, returning all complete lines (without CR/LF).
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut lines = Vec::new();
        for &byte in bytes {
            if self.buf.len() >= MAX_LINE_BUFFER_BYTES {
                lines.push(String::from_utf8_lossy(&self.buf).into_owned());
                self.buf.clear();
            }
            if byte == b'\n' && self.skip_lf_after_cr {
                self.skip_lf_after_cr = false;
                continue;
            }
            self.skip_lf_after_cr = false;
            if byte == b'\r' || byte == b'\n' {
                lines.push(String::from_utf8_lossy(&self.buf).into_owned());
                self.buf.clear();
                if byte == b'\r' {
                    self.skip_lf_after_cr = true;
                }
            } else {
                self.buf.push(byte);
            }
        }
        lines
    }

    /// Return the current unterminated tail as a line, clearing the buffer.
    pub fn drain_line(&mut self) -> Option<String> {
        if self.buf.is_empty() {
            return None;
        }
        let text = String::from_utf8_lossy(&self.buf).into_owned();
        self.buf.clear();
        self.skip_lf_after_cr = false;
        Some(text)
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
}

/// Bounded rolling text window for substring patterns that do not require a
/// line terminator (login-script `expect` like `login:` / `Password: `).
#[derive(Debug, Default)]
pub struct MatchWindow {
    buf: Vec<u8>,
}

impl MatchWindow {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append a raw chunk and return the current window as lossy UTF-8 text.
    pub fn push(&mut self, bytes: &[u8]) -> Cow<'_, str> {
        if self.buf.len() >= MAX_LINE_BUFFER_BYTES {
            let drop = self.buf.len() + bytes.len() - MAX_LINE_BUFFER_BYTES;
            let drop = drop.min(self.buf.len());
            self.buf.drain(..drop);
        }
        self.buf.extend_from_slice(bytes);
        if self.buf.len() > MAX_LINE_BUFFER_BYTES {
            let drop = self.buf.len() - MAX_LINE_BUFFER_BYTES;
            self.buf.drain(..drop);
        }
        String::from_utf8_lossy(&self.buf)
    }

    pub fn clear(&mut self) {
        self.buf.clear();
    }
}

/// Strip ANSI / VT control sequences from raw output for login-script matching.
/// Handles CSI, OSC and 2-byte ESC sequences; control bytes are preserved.
pub fn strip_ansi(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != 0x1b {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        i += 1;
        if i >= bytes.len() {
            break;
        }
        match bytes[i] {
            b'[' => {
                i += 1;
                while i < bytes.len() && (0x20..=0x3f).contains(&bytes[i]) {
                    i += 1;
                }
                if i < bytes.len() && (0x40..=0x7e).contains(&bytes[i]) {
                    i += 1;
                }
            }
            b']' => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == 0x07 {
                        i += 1;
                        break;
                    }
                    if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
            }
            b'(' | b')' | b'#' | b'%' | b'*' | b'+' | b'$' | b' ' => {
                i += 1;
                if i < bytes.len() {
                    i += 1;
                }
            }
            _ => {
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_window_joins_split_substring_and_bounds_memory() {
        let mut w = MatchWindow::new();
        assert!(w.push(b"log").contains("log"));
        assert!(w.push(b"in: ").contains("login: "));
        w.clear();
        assert_eq!(w.push(b"fresh"), "fresh");
        let big = vec![b'x'; MAX_LINE_BUFFER_BYTES + 512];
        let text = w.push(&big);
        assert_eq!(text.len(), MAX_LINE_BUFFER_BYTES);
    }

    #[test]
    fn line_assembler_handles_cross_chunk_crlf() {
        let mut asm = LineAssembler::new();
        assert!(asm.feed(b"panic: fa").is_empty());
        assert_eq!(
            asm.feed(b"tal\r\nCall Trace:\r"),
            vec!["panic: fatal", "Call Trace:"]
        );
        assert!(asm.feed(b"\nnext").is_empty());
        assert_eq!(asm.feed(b" line\n"), vec!["next line"]);
    }

    #[test]
    fn strip_ansi_removes_csi_and_osc() {
        let raw = b"\x1b[31mERROR\x1b[0m \x1b]0;title\x07panic: oops";
        assert_eq!(strip_ansi(raw), b"ERROR panic: oops");
    }
}
