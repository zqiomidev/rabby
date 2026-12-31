//! Tabby-style session middleware: stream processing (input/output modes
//! and newline translation), input backspace mapping and login scripts.
//!
//! The middleware is intentionally pure/synchronous: the Terminal Actor feeds
//! it session output and client input bytes and performs any resulting session
//! writes and terminal echoes. With an empty/default configuration every
//! transform is an identity operation and [`SessionMiddleware::is_noop`]
//! returns `true`, keeping the unconfigured session path byte-for-byte
//! identical to the plain actor path.

use std::time::Instant;

use rabby_profile::model::{
    BackspaceMode, ConnectionConfig, LoginScriptConfig, NewlineMode, Profile, StreamInputMode,
    StreamOutputMode,
};
use regex::{Regex, RegexSet};

use crate::highlight::TerminalHighlighter;

mod highlight;

/// Maximum bytes buffered for one readline input line (bounds long-session
/// memory for `StreamInputMode::Readline` / `ReadlineHex`).
const MAX_READLINE_BYTES: usize = 64 * 1024;

/// Resolved session middleware settings (from a Profile's connection config).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionMiddlewareConfig {
    pub input_mode: StreamInputMode,
    pub input_newlines: NewlineMode,
    pub output_mode: StreamOutputMode,
    pub output_newlines: NewlineMode,
    pub backspace: BackspaceMode,
    pub scripts: Vec<LoginScriptConfig>,
}

impl SessionMiddlewareConfig {
    /// Extract middleware settings from a Profile. Only SSH, Serial and Telnet
    /// connections carry Tabby stream/login-script options; all other kinds
    /// resolve to a no-op configuration.
    pub fn from_profile(profile: &Profile) -> Self {
        let Some(connection) = profile.connection.as_ref() else {
            return Self::default();
        };
        match connection {
            // SSH carries login scripts and input post-processing only (Tabby
            // SSH shell has no stream processor).
            ConnectionConfig::Ssh {
                scripts, input, ..
            } => Self {
                backspace: input.as_ref().map(|i| i.backspace).unwrap_or_default(),
                scripts: scripts.clone(),
                ..Self::default()
            },
            ConnectionConfig::Serial {
                input_mode,
                input_newlines,
                output_mode,
                output_newlines,
                scripts,
                input,
                ..
            } => Self {
                input_mode: input_mode.unwrap_or_default(),
                input_newlines: input_newlines.unwrap_or_default(),
                output_mode: output_mode.unwrap_or_default(),
                output_newlines: output_newlines.unwrap_or_default(),
                backspace: input.as_ref().map(|i| i.backspace).unwrap_or_default(),
                scripts: scripts.clone(),
            },
            // Telnet matches Tabby/GUI defaults: local-echo input and CRLF
            // output when the Profile leaves the stream fields omitted.
            ConnectionConfig::Telnet {
                input_mode,
                input_newlines,
                output_mode,
                output_newlines,
                scripts,
                input,
                ..
            } => Self {
                input_mode: input_mode.unwrap_or(StreamInputMode::LocalEcho),
                input_newlines: input_newlines.unwrap_or_default(),
                output_mode: output_mode.unwrap_or_default(),
                output_newlines: output_newlines.unwrap_or(NewlineMode::Crlf),
                backspace: input.as_ref().map(|i| i.backspace).unwrap_or_default(),
                scripts: scripts.clone(),
            },
            _ => Self::default(),
        }
    }
}

/// Transformed session output headed to the terminal display plus any login
/// script payloads that must be written back to the session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionOutput {
    pub display: Vec<u8>,
    pub sends: Vec<Vec<u8>>,
}

/// Transformed terminal input headed to the session plus any echo bytes that
/// must be fed to the terminal display (local-echo / readline modes).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerminalInput {
    pub sends: Vec<u8>,
    pub echo: Vec<u8>,
}

struct PreparedScript {
    /// Stable index assigned at construction, used to map `RegexSet` matches
    /// back to scripts as `scripts` is consumed via `remove(idx)`.
    slot: usize,
    expect: String,
    send: String,
    is_regex: bool,
    optional: bool,
}

impl std::fmt::Debug for PreparedScript {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never include `send`: login scripts may carry credentials.
        f.debug_struct("PreparedScript")
            .field("has_expect", &!self.expect.is_empty())
            .field("is_regex", &self.is_regex)
            .field("optional", &self.optional)
            .finish()
    }
}

/// Precompiled batch matcher for all pending login scripts. One `RegexSet`
/// scan per output chunk replaces per-script regex/contains passes while
/// preserving the exact match order and optional-script semantics.
#[derive(Debug)]
struct ScriptMatcher {
    set: RegexSet,
    /// `set` match index -> stable `PreparedScript::slot`.
    slots: Vec<usize>,
}

/// Per-session middleware state. One instance lives inside each Terminal Actor.
#[derive(Debug)]
pub struct SessionMiddleware {
    config: SessionMiddlewareConfig,
    scripts: Vec<PreparedScript>,
    matcher: Option<ScriptMatcher>,
    readline: Vec<u8>,
    readline_last_was_cr: bool,
    /// Rolling text window for login-script `expect` matching across chunks.
    script_window: crate::triggers::MatchWindow,
    /// Terminal output keyword highlighter mounted at the end of the chain
    /// (issue #32 feature 3). `None` means highlighting is disabled/unmounted.
    highlights: Option<TerminalHighlighter>,
}

impl Default for SessionMiddleware {
    fn default() -> Self {
        Self::new(SessionMiddlewareConfig::default())
    }
}

impl SessionMiddleware {
    pub fn new(config: SessionMiddlewareConfig) -> Self {
        let scripts: Vec<PreparedScript> = config
            .scripts
            .iter()
            .enumerate()
            .map(|(idx, script)| prepare_script(idx, script))
            .collect();
        let matcher = build_script_matcher(&scripts);
        Self {
            config,
            scripts,
            matcher,
            readline: Vec::new(),
            readline_last_was_cr: false,
            script_window: crate::triggers::MatchWindow::new(),
            highlights: None,
        }
    }

    pub fn from_profile(profile: &Profile) -> Self {
        Self::new(SessionMiddlewareConfig::from_profile(profile))
    }

    /// True when no transform can change input/output and no login script is
    /// pending. The actor bypasses the middleware entirely in that case.
    pub fn is_noop(&self) -> bool {
        self.config.input_mode == StreamInputMode::Normal
            && self.config.input_newlines == NewlineMode::Keep
            && self.config.output_mode == StreamOutputMode::Normal
            && self.config.output_newlines == NewlineMode::Keep
            && self.config.backspace == BackspaceMode::Backspace
            && self.scripts.is_empty()
            && self.readline.is_empty()
            && self.highlights.is_none()
    }

    /// Session start hook: send leading unconditional scripts (`expect == ""`)
    /// immediately, in order, until the first conditional script.
    pub fn start(&mut self) -> Vec<Vec<u8>> {
        let mut sends = Vec::new();
        while self
            .scripts
            .first()
            .map(|script| script.expect.is_empty())
            .unwrap_or(false)
        {
            let script = self.scripts.remove(0);
            sends.push(script_payload(&script.send));
        }
        sends
    }

    /// Process one chunk of raw session output: run login-script matching on
    /// the raw bytes, then apply `outputNewlines` and `outputMode=hex` for the
    /// terminal display.
    pub fn on_session_output(&mut self, data: &[u8]) -> SessionOutput {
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
        // Terminal highlight middleware sits at the end of the display chain.
        if let Some(highlighter) = self.highlights.as_mut() {
            display = highlighter.feed(&display, Instant::now());
        }
        SessionOutput { display, sends }
    }

    /// Process one chunk of terminal input from a client: map backspace, then
    /// apply the configured `inputMode` (pass-through, local-echo, readline or
    /// readline-hex) and `inputNewlines`.
    pub fn on_terminal_input(&mut self, data: &[u8]) -> TerminalInput {
        let processed = map_backspace(data, self.config.backspace);
        match self.config.input_mode {
            StreamInputMode::Normal => TerminalInput {
                sends: replace_newlines(&processed, self.config.input_newlines),
                echo: Vec::new(),
            },
            StreamInputMode::LocalEcho => TerminalInput {
                echo: replace_newlines(&processed, NewlineMode::Crlf),
                sends: replace_newlines(&processed, self.config.input_newlines),
            },
            StreamInputMode::Readline | StreamInputMode::ReadlineHex => {
                self.feed_readline(&processed)
            }
        }
    }

    fn feed_readline(&mut self, data: &[u8]) -> TerminalInput {
        let mut sends = Vec::new();
        let mut echo = Vec::new();
        for &byte in data {
            if byte == b'\r' || byte == b'\n' {
                if byte == b'\n' && self.readline_last_was_cr {
                    self.readline_last_was_cr = false;
                    continue;
                }
                self.readline_last_was_cr = byte == b'\r';
                echo.extend_from_slice(b"\r\n");
                let line = std::mem::take(&mut self.readline);
                let mut out = if self.config.input_mode == StreamInputMode::ReadlineHex {
                    let text = String::from_utf8_lossy(&line);
                    decode_hex_tokens(&text)
                } else {
                    let mut line = line;
                    line.push(b'\n');
                    line
                };
                out = replace_newlines(&out, self.config.input_newlines);
                sends.extend_from_slice(&out);
                continue;
            }
            self.readline_last_was_cr = false;
            if byte == 0x7f || byte == 0x08 {
                if pop_last_utf8_char(&mut self.readline) {
                    echo.extend_from_slice(b"\x08 \x08");
                }
                continue;
            }
            if self.readline.len() >= MAX_READLINE_BYTES {
                // Bound the line buffer on pathological long lines: drop the
                // oldest quarter (aligned to a UTF-8 boundary) so appending
                // stays amortized O(1) while new input is still echoed/sent.
                let mut drop = MAX_READLINE_BYTES / 4;
                while drop < self.readline.len() && (self.readline[drop] & 0xC0) == 0x80 {
                    drop += 1;
                }
                self.readline.drain(..drop);
            }
            self.readline.push(byte);
            echo.push(byte);
        }
        TerminalInput { sends, echo }
    }

    fn match_scripts(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        let mut sends = Vec::new();
        if self.scripts.is_empty() {
            return sends;
        }
        // Match against a bounded rolling window so an `expect` split across
        // two output chunks is not missed. The window is cleared once a script
        // consumes matching text, preventing stale bytes from re-triggering the
        // next script.
        let text = self.script_window.push(data);
        // One RegexSet scan per chunk resolves all pending expects, then the
        // ordered loop applies optional/matched consumption semantics. Slots
        // are stable across `scripts.remove(idx)`, so a `HashSet` is safe even
        // after earlier scripts have been consumed.
        let matched: std::collections::HashSet<usize> = match &self.matcher {
            Some(m) => m
                .set
                .matches(text.as_ref())
                .into_iter()
                .filter_map(|set_idx| m.slots.get(set_idx).copied())
                .collect(),
            None => std::collections::HashSet::new(),
        };
        let mut idx = 0;
        let mut fired = false;
        while idx < self.scripts.len() {
            let script = &self.scripts[idx];
            if script.expect.is_empty() {
                idx += 1;
                continue;
            }
            if matched.contains(&script.slot) {
                let script = self.scripts.remove(idx);
                sends.push(script_payload(&script.send));
                fired = true;
                tracing::debug!(script_index = idx, "login script matched");
                // The next script shifted into `idx`; evaluate it too.
            } else if self.scripts[idx].optional {
                self.scripts.remove(idx);
                tracing::debug!(script_index = idx, "optional login script skipped");
            } else {
                break;
            }
        }
        if fired {
            self.script_window.clear();
        }
        sends
    }
}

fn build_script_matcher(scripts: &[PreparedScript]) -> Option<ScriptMatcher> {
    let mut patterns = Vec::new();
    let mut slots = Vec::new();
    for script in scripts {
        if script.expect.is_empty() {
            continue;
        }
        // Literals are regex-escaped so `RegexSet` covers both modes with a
        // single linear scan; invalid regex scripts never match (as before).
        let expr = if script.is_regex {
            script.expect.clone()
        } else {
            regex::escape(&script.expect)
        };
        if Regex::new(&expr).is_err() {
            if script.is_regex {
                tracing::warn!(
                    script_index = script.slot,
                    "invalid login script regex; script will never match"
                );
            }
            continue;
        }
        patterns.push(expr);
        slots.push(script.slot);
    }
    if patterns.is_empty() {
        return None;
    }
    RegexSet::new(&patterns).ok().map(|set| ScriptMatcher { set, slots })
}

fn prepare_script(idx: usize, script: &LoginScriptConfig) -> PreparedScript {
    PreparedScript {
        slot: idx,
        expect: if script.is_regex {
            script.expect.clone()
        } else {
            unescape_tabby(&script.expect)
        },
        send: unescape_tabby(&script.send),
        is_regex: script.is_regex,
        optional: script.optional,
    }
}

fn script_payload(send: &str) -> Vec<u8> {
    let mut payload = Vec::with_capacity(send.len() + 1);
    payload.extend_from_slice(send.as_bytes());
    payload.push(b'\n');
    payload
}

/// Replace newlines according to a Tabby [`NewlineMode`].
///
/// `ImplicitCr` replaces each LF with CRLF and `ImplicitLf` replaces each CR
/// with CRLF (matching Tabby's `buffer-replace` calls). All other modes first
/// normalise CRLF -> LF and CR -> LF (CRLF before CR so a pair is not counted
/// twice), then replace each LF with the mode's replacement.
pub fn replace_newlines(data: &[u8], mode: NewlineMode) -> Vec<u8> {
    match mode {
        NewlineMode::Keep => data.to_vec(),
        NewlineMode::ImplicitCr => replace_byte(data, b'\n', b"\r\n"),
        NewlineMode::ImplicitLf => replace_byte(data, b'\r', b"\r\n"),
        NewlineMode::Strip | NewlineMode::Cr | NewlineMode::Lf | NewlineMode::Crlf => {
            let mut normalized = Vec::with_capacity(data.len());
            let mut i = 0;
            while i < data.len() {
                match data[i] {
                    b'\r' => {
                        if i + 1 < data.len() && data[i + 1] == b'\n' {
                            i += 2;
                        } else {
                            i += 1;
                        }
                        normalized.push(b'\n');
                    }
                    byte => {
                        normalized.push(byte);
                        i += 1;
                    }
                }
            }
            let replacement: &[u8] = match mode {
                NewlineMode::Strip => b"",
                NewlineMode::Cr => b"\r",
                NewlineMode::Lf => b"\n",
                NewlineMode::Crlf => b"\r\n",
                _ => unreachable!("handled above"),
            };
            replace_byte(&normalized, b'\n', replacement)
        }
    }
}

fn replace_byte(data: &[u8], needle: u8, replacement: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 8);
    for &byte in data {
        if byte == needle {
            out.extend_from_slice(replacement);
        } else {
            out.push(byte);
        }
    }
    out
}

/// Map a single-byte DEL (`0x7f`, sent by most backspace keys) according to
/// the configured [`BackspaceMode`]. Non-single-byte or non-DEL chunks pass
/// through unchanged.
pub fn map_backspace(data: &[u8], mode: BackspaceMode) -> Vec<u8> {
    if data.len() == 1 && data[0] == 0x7f {
        match mode {
            BackspaceMode::CtrlH => vec![0x08],
            BackspaceMode::CtrlQ => vec![0x7f],
            BackspaceMode::Delete => b"\x1b[3~".to_vec(),
            BackspaceMode::Backspace => vec![0x7f],
        }
    } else {
        data.to_vec()
    }
}

/// Decode whitespace-separated hexadecimal tokens (optionally `0x`-prefixed,
/// case-insensitive) into raw bytes. Malformed tokens are ignored.
pub fn decode_hex_tokens(input: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for raw_token in input.split_whitespace() {
        let token = raw_token
            .strip_prefix("0x")
            .or_else(|| raw_token.strip_prefix("0X"))
            .unwrap_or(raw_token);
        if token.is_empty()
            || token.len() % 2 != 0
            || !token.bytes().all(|b| b.is_ascii_hexdigit())
        {
            continue;
        }
        for pair in token.as_bytes().chunks(2) {
            let pair = std::str::from_utf8(pair).unwrap_or("");
            if let Ok(byte) = u8::from_str_radix(pair, 16) {
                out.push(byte);
            }
        }
    }
    out
}

/// Render bytes as a readable hex dump: one line per 16 bytes, each line with
/// an 8-digit hex offset, hex bytes and an ASCII gutter. Lines are separated
/// by CRLF (no trailing CRLF).
pub fn hex_dump(data: &[u8]) -> String {
    const BYTES_PER_LINE: usize = 16;
    let mut out = String::new();
    for (line_idx, chunk) in data.chunks(BYTES_PER_LINE).enumerate() {
        if line_idx > 0 {
            out.push_str("\r\n");
        }
        out.push_str(&format!("{:08x}  ", line_idx * BYTES_PER_LINE));
        for i in 0..BYTES_PER_LINE {
            if let Some(byte) = chunk.get(i) {
                out.push_str(&format!("{byte:02x} "));
            } else {
                out.push_str("   ");
            }
        }
        out.push_str(" |");
        for &byte in chunk {
            if (0x20..=0x7e).contains(&byte) {
                out.push(byte as char);
            } else {
                out.push('.');
            }
        }
        out.push('|');
    }
    out
}

/// Unescape Tabby login-script escapes: `\n \r \t \a \b \e \f \v`, `\xNN`
/// (two hex digits), `\uNNNN` (four hex digits) and `\<other>` (the literal
/// character, so `\\` yields a single backslash).
pub fn unescape_tabby(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '\\' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        if i + 1 >= chars.len() {
            out.push('\\');
            break;
        }
        let next = chars[i + 1];
        match next {
            'x' if i + 3 < chars.len() => {
                let hex: String = chars[i + 2..i + 4].iter().collect();
                if hex.chars().all(|c| c.is_ascii_hexdigit()) {
                    if let Ok(value) = u32::from_str_radix(&hex, 16) {
                        if let Some(c) = char::from_u32(value) {
                            out.push(c);
                            i += 4;
                            continue;
                        }
                    }
                }
                // Match Tabby's fallback for a non-matching `\x`: drop the
                // backslash and keep the `x`.
                out.push('x');
                i += 2;
            }
            'u' if i + 5 < chars.len() => {
                let hex: String = chars[i + 2..i + 6].iter().collect();
                if hex.chars().all(|c| c.is_ascii_hexdigit()) {
                    if let Ok(value) = u32::from_str_radix(&hex, 16) {
                        if let Some(c) = char::from_u32(value) {
                            out.push(c);
                            i += 6;
                            continue;
                        }
                    }
                }
                out.push('u');
                i += 2;
            }
            'a' => {
                out.push('\x07');
                i += 2;
            }
            'b' => {
                out.push('\x08');
                i += 2;
            }
            'e' => {
                out.push('\x1b');
                i += 2;
            }
            'f' => {
                out.push('\x0c');
                i += 2;
            }
            'n' => {
                out.push('\n');
                i += 2;
            }
            'r' => {
                out.push('\r');
                i += 2;
            }
            't' => {
                out.push('\t');
                i += 2;
            }
            'v' => {
                out.push('\x0b');
                i += 2;
            }
            other => {
                out.push(other);
                i += 2;
            }
        }
    }
    out
}

fn pop_last_utf8_char(buf: &mut Vec<u8>) -> bool {
    if buf.is_empty() {
        return false;
    }
    let mut start = buf.len() - 1;
    while start > 0 && (buf[start] & 0b1100_0000) == 0b1000_0000 {
        start -= 1;
    }
    buf.truncate(start);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> SessionMiddlewareConfig {
        SessionMiddlewareConfig::default()
    }

    #[test]
    fn default_config_is_noop_pass_through() {
        let mut mw = SessionMiddleware::default();
        assert!(mw.is_noop());
        assert!(mw.start().is_empty());
        let out = mw.on_session_output(b"raw\r\nbytes");
        assert_eq!(out.display, b"raw\r\nbytes");
        assert!(out.sends.is_empty());
        let input = mw.on_terminal_input(b"\x7f");
        assert_eq!(input.sends, b"\x7f");
        assert!(input.echo.is_empty());
        // Multi-byte input passes through unchanged.
        let input = mw.on_terminal_input(b"\x1b[A");
        assert_eq!(input.sends, b"\x1b[A");
        assert!(input.echo.is_empty());
    }

    #[test]
    fn newline_modes_cover_crlf_lf_cr() {
        let mixed = b"a\r\nb\rc\n";
        assert_eq!(replace_newlines(mixed, NewlineMode::Keep), mixed);
        // Implicit modes replace their single byte literally (Tabby semantics).
        assert_eq!(
            replace_newlines(mixed, NewlineMode::ImplicitCr),
            b"a\r\r\nb\rc\r\n"
        );
        assert_eq!(
            replace_newlines(mixed, NewlineMode::ImplicitLf),
            b"a\r\n\nb\r\nc\n"
        );
        // Normalised modes: CRLF before CR.
        assert_eq!(replace_newlines(mixed, NewlineMode::Strip), b"abc");
        assert_eq!(replace_newlines(mixed, NewlineMode::Cr), b"a\rb\rc\r");
        assert_eq!(replace_newlines(mixed, NewlineMode::Lf), b"a\nb\nc\n");
        assert_eq!(replace_newlines(mixed, NewlineMode::Crlf), b"a\r\nb\r\nc\r\n");
        // Bare LF alone under ImplicitCr and bare CR under ImplicitLf.
        assert_eq!(replace_newlines(b"x\ny", NewlineMode::ImplicitCr), b"x\r\ny");
        assert_eq!(replace_newlines(b"x\ry", NewlineMode::ImplicitLf), b"x\r\ny");
    }

    #[test]
    fn backspace_mode_maps_single_byte_del() {
        assert_eq!(map_backspace(b"\x7f", BackspaceMode::CtrlH), b"\x08");
        assert_eq!(map_backspace(b"\x7f", BackspaceMode::CtrlQ), b"\x7f");
        assert_eq!(map_backspace(b"\x7f", BackspaceMode::Delete), b"\x1b[3~");
        assert_eq!(map_backspace(b"\x7f", BackspaceMode::Backspace), b"\x7f");
        // Multi-byte data is never rewritten, even if it contains 0x7f.
        assert_eq!(map_backspace(b"a\x7f", BackspaceMode::CtrlH), b"a\x7f");
        assert_eq!(map_backspace(b"\x08", BackspaceMode::Delete), b"\x08");

        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            backspace: BackspaceMode::CtrlH,
            ..cfg()
        });
        assert_eq!(mw.on_terminal_input(b"\x7f").sends, b"\x08");
    }

    #[test]
    fn hex_input_tokens_decode_with_optional_prefix() {
        assert_eq!(decode_hex_tokens("41 0x42 0X43 44\n"), b"ABCD");
        assert_eq!(decode_hex_tokens("0a 0D"), b"\n\r");
        assert_eq!(decode_hex_tokens(""), b"");
        // Malformed or odd-length tokens are skipped, not fatal.
        assert_eq!(decode_hex_tokens("zz 4 4142"), b"AB");
    }

    #[test]
    fn local_echo_echoes_with_crlf_and_sends_translated_input() {
        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            input_mode: StreamInputMode::LocalEcho,
            ..cfg()
        });
        let out = mw.on_terminal_input(b"ls\r");
        assert_eq!(out.echo, b"ls\r\n");
        assert_eq!(out.sends, b"ls\r");

        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            input_mode: StreamInputMode::LocalEcho,
            input_newlines: NewlineMode::Crlf,
            ..cfg()
        });
        let out = mw.on_terminal_input(b"ls\n");
        assert_eq!(out.echo, b"ls\r\n");
        assert_eq!(out.sends, b"ls\r\n");
    }

    #[test]
    fn readline_buffers_until_enter_with_simple_line_editing() {
        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            input_mode: StreamInputMode::Readline,
            ..cfg()
        });
        assert!(!mw.is_noop());
        // No newline yet: buffered and echoed, nothing sent.
        let out = mw.on_terminal_input(b"ab");
        assert!(out.sends.is_empty());
        assert_eq!(out.echo, b"ab");
        // Backspace edits the buffer and echoes erase sequence.
        let out = mw.on_terminal_input(b"\x7fc");
        assert!(out.sends.is_empty());
        assert_eq!(out.echo, b"\x08 \x08c");
        // Enter flushes line + LF.
        let out = mw.on_terminal_input(b"\r");
        assert_eq!(out.sends, b"ac\n");
        assert_eq!(out.echo, b"\r\n");
        // CRLF in one chunk is a single line ending.
        let out = mw.on_terminal_input(b"x\r\n");
        assert_eq!(out.sends, b"x\n");
        assert_eq!(out.echo, b"x\r\n");
        // inputNewlines applies to the submitted line.
        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            input_mode: StreamInputMode::Readline,
            input_newlines: NewlineMode::Crlf,
            ..cfg()
        });
        let out = mw.on_terminal_input(b"hi\n");
        assert_eq!(out.sends, b"hi\r\n");
    }

    #[test]
    fn readline_hex_decodes_tokens_before_newline_translation() {
        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            input_mode: StreamInputMode::ReadlineHex,
            ..cfg()
        });
        let out = mw.on_terminal_input(b"41 0x42");
        assert!(out.sends.is_empty());
        let out = mw.on_terminal_input(b"\r");
        assert_eq!(out.sends, b"AB");

        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            input_mode: StreamInputMode::ReadlineHex,
            input_newlines: NewlineMode::ImplicitCr,
            ..cfg()
        });
        let out = mw.on_terminal_input(b"0a\r");
        // 0x0a decodes to LF, then ImplicitCr turns it into CRLF.
        assert_eq!(out.sends, b"\r\n");
    }

    #[test]
    fn hex_output_dumps_with_offset_hex_and_ascii() {
        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            output_mode: StreamOutputMode::Hex,
            ..cfg()
        });
        let out = mw.on_session_output(b"hi\r\n");
        assert!(out.sends.is_empty());
        let text = String::from_utf8(out.display).unwrap();
        assert!(text.starts_with("\r\n"), "{text:?}");
        assert!(text.contains("00000000"), "{text:?}");
        assert!(text.contains("68 69 0d 0a"), "{text:?}");
        assert!(text.contains("|hi..|"), "{text:?}");
        assert!(text.ends_with("\r\n\n"), "{text:?}");

        // outputNewlines is applied before the hex dump.
        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            output_mode: StreamOutputMode::Hex,
            output_newlines: NewlineMode::Lf,
            ..cfg()
        });
        let out = mw.on_session_output(b"a\r\nb");
        let text = String::from_utf8(out.display).unwrap();
        assert!(text.contains("61 0a 62"), "{text:?}");
    }

    #[test]
    fn hex_output_multiline_offsets() {
        let data: Vec<u8> = (0u8..20).collect();
        let dump = hex_dump(&data);
        let lines: Vec<&str> = dump.split("\r\n").collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("00000000  "));
        assert!(lines[1].starts_with("00000010  "));
        assert!(lines[0].contains("|................|"));
    }

    #[test]
    fn login_scripts_match_in_order_remove_and_skip_optional() {
        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            scripts: vec![
                LoginScriptConfig {
                    expect: "login:".into(),
                    send: "user".into(),
                    is_regex: false,
                    optional: false,
                },
                LoginScriptConfig {
                    expect: "never".into(),
                    send: "skipme".into(),
                    is_regex: false,
                    optional: true,
                },
                LoginScriptConfig {
                    expect: "pass:".into(),
                    send: "secret".into(),
                    is_regex: false,
                    optional: false,
                },
            ],
            ..cfg()
        });
        assert!(!mw.is_noop());
        // First chunk: script 1 matches, script 2 (optional) is skipped, script
        // 3 does not match so processing stops (it stays pending).
        let out = mw.on_session_output(b"login:");
        assert_eq!(out.sends, vec![b"user\n".to_vec()]);
        assert_eq!(out.display, b"login:");
        let out = mw.on_session_output(b"pass:");
        assert_eq!(out.sends, vec![b"secret\n".to_vec()]);
        // All scripts consumed: later output triggers nothing.
        let out = mw.on_session_output(b"pass:");
        assert!(out.sends.is_empty());
    }

    #[test]
    fn non_optional_mismatch_stops_later_scripts() {
        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            scripts: vec![
                LoginScriptConfig {
                    expect: "first".into(),
                    send: "1".into(),
                    ..Default::default()
                },
                LoginScriptConfig {
                    expect: "second".into(),
                    send: "2".into(),
                    ..Default::default()
                },
            ],
            ..cfg()
        });
        // "second" appears but the earlier non-optional script has not matched.
        assert!(mw.on_session_output(b"second").sends.is_empty());
        // Both markers in one chunk: after "first" matches, "second" also matches.
        let out = mw.on_session_output(b"first second");
        assert_eq!(out.sends, vec![b"1\n".to_vec(), b"2\n".to_vec()]);
    }

    #[test]
    fn unconditional_scripts_run_on_start_in_order() {
        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            scripts: vec![
                LoginScriptConfig {
                    expect: String::new(),
                    send: "init1".into(),
                    ..Default::default()
                },
                LoginScriptConfig {
                    expect: String::new(),
                    send: "init2".into(),
                    ..Default::default()
                },
                LoginScriptConfig {
                    expect: "ready".into(),
                    send: "go".into(),
                    ..Default::default()
                },
            ],
            ..cfg()
        });
        assert_eq!(
            mw.start(),
            vec![b"init1\n".to_vec(), b"init2\n".to_vec()]
        );
        assert!(mw.start().is_empty());
        let out = mw.on_session_output(b"ready");
        assert_eq!(out.sends, vec![b"go\n".to_vec()]);
    }

    #[test]
    fn regex_login_scripts_match_expect() {
        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            scripts: vec![LoginScriptConfig {
                expect: r"hello\s+(\w+)".into(),
                send: "world".into(),
                is_regex: true,
                optional: false,
            }],
            ..cfg()
        });
        assert!(mw.on_session_output(b"nothing here").sends.is_empty());
        let out = mw.on_session_output(b"say hello   rust");
        assert_eq!(out.sends, vec![b"world\n".to_vec()]);
    }

    #[test]
    fn login_script_escapes_unescape_for_expect_and_send() {
        assert_eq!(
            unescape_tabby(r"a\nb\rc\td\ae\bf\eg\fh\vi"),
            "a\nb\rc\td\x07e\x08f\x1bg\x0ch\x0bi"
        );
        assert_eq!(unescape_tabby(r"\x41\x1b"), "A\x1b");
        assert_eq!(unescape_tabby(r"\u0042\u4e2d"), "B中");
        assert_eq!(unescape_tabby(r"\\ \q"), r"\ q");
        assert_eq!(unescape_tabby("trailing\\"), "trailing\\");

        // Non-regex expect is unescaped before matching raw session output.
        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            scripts: vec![LoginScriptConfig {
                expect: r"\x1b[6n".into(),
                send: r"ok\tn\n".into(),
                is_regex: false,
                optional: false,
            }],
            ..cfg()
        });
        assert!(mw.on_session_output(b"\x1b[6").sends.is_empty());
        let out = mw.on_session_output(b"\x1b[6n");
        assert_eq!(out.sends, vec![b"ok\tn\n\n".to_vec()]);
    }

    #[test]
    fn invalid_regex_script_does_not_panic_and_is_skipped_when_optional() {
        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            scripts: vec![
                LoginScriptConfig {
                    expect: "([".into(),
                    send: "bad".into(),
                    is_regex: true,
                    optional: true,
                },
                LoginScriptConfig {
                    expect: "ok".into(),
                    send: "yes".into(),
                    is_regex: false,
                    optional: false,
                },
            ],
            ..cfg()
        });
        let out = mw.on_session_output(b"ok");
        // Optional invalid regex is skipped, so the next script still runs.
        assert_eq!(out.sends, vec![b"yes\n".to_vec()]);
    }

    #[test]
    fn from_profile_extracts_middleware_config_for_supported_connections() {
        use rabby_profile::model::{ConnectionConfig, Profile};
        let mut profile: Profile = serde_json::from_value(serde_json::json!({
            "schema_version": 1,
            "id": "p1",
            "kind": "terminal",
            "name": "Serial",
            "connection": {
                "type": "serial",
                "device": "COM3",
                "baud_rate": 9600,
                "input_mode": "local-echo",
                "input_newlines": "crlf",
                "output_mode": "hex",
                "output_newlines": "implicit_cr",
                "input": { "backspace": "ctrl-h" },
                "scripts": [
                    { "expect": "login:", "send": "root" }
                ]
            }
        }))
        .expect("profile deserialize");
        let config = SessionMiddlewareConfig::from_profile(&profile);
        assert_eq!(config.input_mode, StreamInputMode::LocalEcho);
        assert_eq!(config.input_newlines, NewlineMode::Crlf);
        assert_eq!(config.output_mode, StreamOutputMode::Hex);
        assert_eq!(config.output_newlines, NewlineMode::ImplicitCr);
        assert_eq!(config.backspace, BackspaceMode::CtrlH);
        assert_eq!(config.scripts.len(), 1);
        assert_eq!(config.scripts[0].send, "root");

        // Local profiles have no middleware fields and stay a no-op.
        profile.connection = Some(ConnectionConfig::Local {
            shell: None,
            cwd: None,
            env: Default::default(),
            run_as_administrator: false,
        });
        assert_eq!(SessionMiddlewareConfig::from_profile(&profile), cfg());
    }

    #[test]
    fn telnet_profile_defaults_match_gui_and_serial_stays_noop() {
        let telnet: Profile = serde_json::from_value(serde_json::json!({
            "schema_version": 1,
            "id": "sw",
            "kind": "terminal",
            "name": "Switch",
            "connection": { "type": "telnet", "host": "10.0.0.2" }
        }))
        .unwrap();
        let mw = SessionMiddlewareConfig::from_profile(&telnet);
        assert_eq!(mw.input_mode, StreamInputMode::LocalEcho);
        assert_eq!(mw.output_newlines, NewlineMode::Crlf);
        assert_eq!(mw.input_newlines, NewlineMode::Keep);
        assert_eq!(mw.output_mode, StreamOutputMode::Normal);

        // Explicit Telnet values still win over defaults.
        let explicit: Profile = serde_json::from_value(serde_json::json!({
            "schema_version": 1,
            "id": "sw2",
            "kind": "terminal",
            "name": "Switch",
            "connection": {
                "type": "telnet",
                "host": "10.0.0.2",
                "input_mode": "readline",
                "output_newlines": "lf"
            }
        }))
        .unwrap();
        let mw = SessionMiddlewareConfig::from_profile(&explicit);
        assert_eq!(mw.input_mode, StreamInputMode::Readline);
        assert_eq!(mw.output_newlines, NewlineMode::Lf);

        let serial: Profile = serde_json::from_value(serde_json::json!({
            "schema_version": 1,
            "id": "serial",
            "kind": "terminal",
            "name": "Serial",
            "connection": { "type": "serial", "device": "COM3", "baud_rate": 115200 }
        }))
        .unwrap();
        assert_eq!(SessionMiddlewareConfig::from_profile(&serial), cfg());
    }

    #[test]
    fn serial_newlines_convert_once_and_hex_binary_bytes_survive() {
        // Text input: CR -> CRLF once in middleware; the serial adapter is
        // byte-transparent (no second conversion).
        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            input_newlines: NewlineMode::Crlf,
            ..cfg()
        });
        let out = mw.on_terminal_input(b"help\r");
        assert_eq!(out.sends, b"help\r\n");
        assert_eq!(out.sends, mw_passthrough(b"help\r\n"));

        // readline-hex decodes arbitrary bytes (including 0xFF) which must pass
        // through middleware unchanged when input_newlines is Keep.
        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            input_mode: StreamInputMode::ReadlineHex,
            ..cfg()
        });
        let _ = mw.on_terminal_input(b"ff 00 fe");
        let out = mw.on_terminal_input(b"\r");
        assert_eq!(out.sends, vec![0xff, 0x00, 0xfe]);

        // Hex output dumps raw binary bytes without UTF-8 lossy replacement.
        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            output_mode: StreamOutputMode::Hex,
            ..cfg()
        });
        let out = mw.on_session_output(&[0xff, 0x00, b'\r', b'\n']);
        let text = String::from_utf8(out.display).unwrap();
        assert!(text.contains("ff 00 0d 0a"), "{text:?}");
        assert!(!text.contains('\u{fffd}'));
    }

    fn mw_passthrough(data: &[u8]) -> Vec<u8> {
        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            input_newlines: NewlineMode::Crlf,
            ..cfg()
        });
        // Full chunk already CRLF: middleware normalises once, never doubles.
        mw.on_terminal_input(data).sends
    }

    #[test]
    fn readline_buffer_is_bounded_on_long_lines() {
        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            input_mode: StreamInputMode::Readline,
            ..cfg()
        });
        let long = vec![b'a'; MAX_READLINE_BYTES + 4096];
        let out = mw.on_terminal_input(&long);
        assert_eq!(out.echo.len(), long.len());
        assert!(mw.readline.len() <= MAX_READLINE_BYTES);
        let submitted = mw.on_terminal_input(b"\r");
        assert!(submitted.sends.len() <= MAX_READLINE_BYTES + 1);
        assert_eq!(submitted.sends.last(), Some(&b'\n'));
        assert!(mw.readline.is_empty());
    }

    #[test]
    fn script_matcher_escapes_literal_metachars_and_joins_split_chunks() {
        let mut mw = SessionMiddleware::new(SessionMiddlewareConfig {
            scripts: vec![
                LoginScriptConfig {
                    expect: "login: [user]".into(),
                    send: "alice".into(),
                    is_regex: false,
                    optional: false,
                },
                LoginScriptConfig {
                    expect: r"^pass:\s+\d{5}$".into(),
                    send: "s3cr3t".into(),
                    is_regex: true,
                    optional: false,
                },
            ],
            ..cfg()
        });
        // Literal brackets must be treated verbatim, and split across chunks.
        assert!(mw.on_session_output(b"lo").sends.is_empty());
        assert!(mw.on_session_output(b"gin: [us").sends.is_empty());
        assert_eq!(mw.on_session_output(b"er]").sends, vec![b"alice\n".to_vec()]);
        // Regex expect with anchors/classes still works in one RegexSet scan.
        assert!(mw.on_session_output(b"pass: 12").sends.is_empty());
        assert_eq!(mw.on_session_output(b"345").sends, vec![b"s3cr3t\n".to_vec()]);
    }
}
