//! Core-native automation engine (triggers).
//!
//! One [`AutomationEngine`] instance lives inside each Terminal Actor and owns
//! the compiled continuous triggers for that session. It is fed the **raw**
//! output byte stream at `ActorState::ingest`, shares the same cross-chunk line
//! buffering and ANSI stripping with login scripts (`middleware.rs`), and
//! returns the bytes to write back to the session on a match.
//!
//! Design invariants:
//! - Pure / synchronous / allocation-bounded: no I/O, no async, no plugin Hook
//!   involvement, no secret resolution. The actor performs the actual writes.
//! - Declarative actions only: a trigger executes its owning quick command's
//!   precomputed bytes (`send_input` / `send_raw`), never a script.
//! - Anti-loop: an origin suppression window marks output produced by the
//!   engine's own writes so it cannot immediately re-trigger; plus per-rule
//!   `cooldown_ms`, `max_fires`, `scope` and a global chain-depth / fire cap.
//! - Login scripts (`sequence` rules) remain in `SessionMiddleware`, but reuse
//!   the cross-chunk line assembler here so long outputs split across chunks no
//!   longer miss a match.

use std::borrow::Cow;
use std::time::{Duration, Instant};

use rabby_profile::model::{TriggerMatchMode, TriggerScope};
use regex::Regex;

/// Maximum bytes buffered for a single unterminated line (matches the session
/// log line buffer, `crates/logging/src/session.rs`).
pub const MAX_LINE_BUFFER_BYTES: usize = 64 * 1024;
/// Maximum bytes of one output chunk passed to pattern matching. Large bursts
/// are still line-buffered incrementally; this caps a single `from_utf8_lossy`
/// conversion.
pub const MAX_MATCH_CHUNK_BYTES: usize = 256 * 1024;
/// Output window after an engine-originated write during which matching is
/// suppressed to prevent self-trigger loops (mirrors `HOOK` `ORIGIN_TTL_MS`).
pub const ORIGIN_SUPPRESS_MS: u64 = 1_000;
/// Global cap on consecutive trigger fires within one output burst, independent
/// of per-rule `max_fires`.
pub const MAX_FIRES_PER_BURST: usize = 8;
/// Maximum length of the origin echo signature compared against incoming bytes.
const MAX_ORIGIN_ECHO_LEN: usize = 64;

/// A compiled matching pattern (linear-time `regex` engine, no backtracking).
#[derive(Debug, Clone)]
pub struct CompiledPattern {
    regex: Option<Regex>,
    literal: Option<String>,
    /// Pre-lowercased literal for case-insensitive matching, cached at compile
    /// time so the hot path never reallocates `needle.to_lowercase()`.
    literal_lower: Option<String>,
}

impl CompiledPattern {
    pub fn new(pattern: &str, mode: TriggerMatchMode, case_sensitive: bool) -> Option<Self> {
        match mode {
            TriggerMatchMode::Literal => Some(Self {
                regex: None,
                literal: Some(pattern.to_string()),
                literal_lower: (!case_sensitive).then(|| pattern.to_lowercase()),
            }),
            TriggerMatchMode::Regex => {
                let expr = if case_sensitive {
                    pattern.to_string()
                } else {
                    format!("(?i){pattern}")
                };
                match Regex::new(&expr) {
                    Ok(re) => Some(Self {
                        regex: Some(re),
                        literal: None,
                        literal_lower: None,
                    }),
                    Err(e) => {
                        tracing::warn!("invalid trigger regex: {e}");
                        None
                    }
                }
            }
        }
    }

    /// Match against a string using the stored case-sensitivity rule.
    pub fn matches(&self, text: &str, case_sensitive: bool) -> bool {
        if let Some(re) = &self.regex {
            return re.is_match(text);
        }
        let Some(needle) = &self.literal else {
            return false;
        };
        if case_sensitive {
            text.contains(needle)
        } else if let Some(lower) = &self.literal_lower {
            text.to_lowercase().contains(lower)
        } else {
            // Defensive fallback for a manually constructed literal pattern.
            text.to_lowercase().contains(&needle.to_lowercase())
        }
    }
}

/// Cross-chunk line assembler shared with login scripts.
///
/// Buffers raw bytes until a `\r` or `\n` terminator, swallows the LF of a
/// CRLF pair, and yields complete lines as lossy UTF-8 strings. An
/// unterminated tail is flushed with `drain_line()` (e.g. when `line_buffered`
/// is false or on session close).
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
                // Emit the oversized line to keep memory bounded.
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
///
/// Accumulates raw output bytes across chunks so a pattern split by a chunk
/// boundary is still matched (fixes `SessionMiddleware::match_scripts`'), caps
/// at [`MAX_LINE_BUFFER_BYTES`] to stay memory-bounded, and lets the owner
/// `clear()` the window after consuming a script to avoid re-matching old bytes.
#[derive(Debug, Default)]
pub struct MatchWindow {
    buf: Vec<u8>,
}

impl MatchWindow {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append a raw chunk and return the current window as lossy UTF-8 text.
    /// Returns a borrowed `Cow` when the bytes are valid UTF-8 (the common
    /// case), avoiding a per-chunk allocation.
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

/// Strip ANSI / VT control sequences from raw output for pattern matching.
///
/// Handles CSI (`ESC [ ... final`), OSC (`ESC ] ... BEL | ESC \`), and 2-byte
/// `ESC` sequences. Control bytes (`\r`, `\n`, `\t`, `\x08`) are preserved so
/// line buffering still works. Linear-time, bounded by the input length.
pub fn strip_ansi(bytes: &[u8]) -> Vec<u8> {
    #[cfg(test)]
    STRIP_ANSI_CALLS.fetch_add(1, Ordering::Relaxed);
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != 0x1b {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        // ESC
        i += 1;
        if i >= bytes.len() {
            break;
        }
        match bytes[i] {
            b'[' => {
                // CSI: parameters/intermediates 0x20..=0x3F, final 0x40..=0x7E
                i += 1;
                while i < bytes.len() && (0x20..=0x3f).contains(&bytes[i]) {
                    i += 1;
                }
                if i < bytes.len() && (0x40..=0x7e).contains(&bytes[i]) {
                    i += 1;
                }
            }
            b']' => {
                // OSC: terminated by BEL (0x07) or ST (ESC \)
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
                // ESC + intermediate + single final byte (charset / etc.)
                i += 1;
                if i < bytes.len() {
                    i += 1;
                }
            }
            _ => {
                // Single 2-byte ESC sequence, skip the final byte.
                i += 1;
            }
        }
    }
    out
}

/// Strip ANSI lazily: when the input has no `ESC` byte, return a borrowed
/// `Cow<str>` with zero allocation instead of copying into a fresh `Vec<u8>`.
fn strip_ansi_cow(bytes: &[u8]) -> Cow<'_, str> {
    if !bytes.contains(&0x1b) {
        return String::from_utf8_lossy(bytes);
    }
    let cleaned = strip_ansi(bytes);
    // Reuse the cleaned Vec's allocation when the stripped bytes are valid
    // UTF-8; only fall back to lossy conversion on invalid sequences.
    match String::from_utf8(cleaned) {
        Ok(text) => Cow::Owned(text),
        Err(err) => Cow::Owned(String::from_utf8_lossy(err.as_bytes()).into_owned()),
    }
}

/// Truncate to `max` bytes without splitting a UTF-8 code point.
fn truncate_str(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
static STRIP_ANSI_CALLS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
use std::sync::atomic::Ordering;

#[derive(Debug, Clone)]
struct CompiledTrigger {
    id: String,
    command_id: String,
    pattern: CompiledPattern,
    case_sensitive: bool,
    strip_ansi: bool,
    line_buffered: bool,
    scope: TriggerScope,
    cooldown_ms: u64,
    max_fires: u32,
    window_ms: u64,
    action: Vec<u8>,
    fires: u32,
    last_fire: Option<Instant>,
    window_start: Option<Instant>,
}

/// Definition handed from Core to the Actor when a session opens or its
/// quick-commands Profile changes.
#[derive(Debug, Clone)]
pub struct TriggerRuleSpec {
    pub id: String,
    pub command_id: String,
    pub pattern: String,
    pub match_mode: TriggerMatchMode,
    pub case_sensitive: bool,
    pub strip_ansi: bool,
    pub line_buffered: bool,
    pub scope: TriggerScope,
    pub cooldown_ms: u64,
    pub max_fires: u32,
    pub window_ms: u64,
    /// Precomputed bytes to write back on match (command text or raw bytes).
    pub action: Vec<u8>,
}

/// Per-session continuous trigger engine.
#[derive(Debug, Default)]
pub struct AutomationEngine {
    rules: Vec<CompiledTrigger>,
    line_assembler: LineAssembler,
    /// Echo signature of our last origin write; incoming output containing it
    /// within the suppression window is ignored to break self-trigger loops.
    origin_echo: Vec<u8>,
    origin_until: Option<Instant>,
    total_fires: u32,
}

impl AutomationEngine {
    pub fn new(rules: Vec<TriggerRuleSpec>) -> Self {
        let rules = rules
            .into_iter()
            .filter_map(|spec| {
                let pattern =
                    CompiledPattern::new(&spec.pattern, spec.match_mode, spec.case_sensitive)?;
                Some(CompiledTrigger {
                    id: spec.id,
                    command_id: spec.command_id,
                    pattern,
                    case_sensitive: spec.case_sensitive,
                    strip_ansi: spec.strip_ansi,
                    line_buffered: spec.line_buffered,
                    scope: spec.scope,
                    cooldown_ms: spec.cooldown_ms,
                    max_fires: spec.max_fires,
                    window_ms: spec.window_ms,
                    action: spec.action,
                    fires: 0,
                    last_fire: None,
                    window_start: None,
                })
            })
            .collect();
        Self {
            rules,
            ..Self::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Hot-swap compiled rules without disturbing the line assembler or origin
    /// state; used when the quick-commands Profile is saved.
    pub fn replace_rules(&mut self, rules: Vec<TriggerRuleSpec>) {
        *self = Self::new(rules);
    }

    /// Feed one raw output chunk, returning the concatenated action bytes to
    /// write back to the session (empty when no rule fired).
    pub fn on_output(&mut self, bytes: &[u8], now: Instant) -> Vec<u8> {
        if self.rules.is_empty() || bytes.is_empty() {
            return Vec::new();
        }
        // Self-trigger loop guard: ignore output that echoes our own action.
        if let Some(until) = self.origin_until {
            if now < until
                && !self.origin_echo.is_empty()
                && contains_subsequence(bytes, &self.origin_echo)
            {
                return Vec::new();
            }
            if now >= until {
                self.origin_until = None;
                self.origin_echo.clear();
            }
        }

        let capped = if bytes.len() > MAX_MATCH_CHUNK_BYTES {
            &bytes[..MAX_MATCH_CHUNK_BYTES]
        } else {
            bytes
        };

        let has_line_buffered = self.rules.iter().any(|r| r.line_buffered);
        let has_unbuffered = self.rules.iter().any(|r| !r.line_buffered);
        let mut candidates: Vec<Cow<'_, str>> = Vec::new();
        if has_line_buffered {
            candidates.extend(
                self.line_assembler
                    .feed(capped)
                    .into_iter()
                    .map(Cow::Owned),
            );
        }
        if has_unbuffered {
            candidates.push(String::from_utf8_lossy(capped));
        }

        let mut sends = Vec::new();
        let mut fired = 0usize;
        for text in candidates {
            if fired >= MAX_FIRES_PER_BURST {
                break;
            }
            let text = truncate_str(text.as_ref(), MAX_LINE_BUFFER_BYTES);
            // ANSI stripping and UTF-8 conversion are computed at most once per
            // candidate line and shared across all rules, instead of once per
            // rule per candidate. `cleaned` is populated lazily only when a
            // rule actually requests stripped text.
            let mut cleaned: Option<Cow<'_, str>> = None;
            for rule in &mut self.rules {
                if fired >= MAX_FIRES_PER_BURST {
                    break;
                }
                if !rule_allows(rule, now) {
                    continue;
                }
                let haystack: &str = if rule.strip_ansi {
                    if cleaned.is_none() {
                        cleaned = Some(strip_ansi_cow(text.as_bytes()));
                    }
                    cleaned.as_deref().unwrap_or(text)
                } else {
                    text
                };
                if !rule.pattern.matches(haystack, rule.case_sensitive) {
                    continue;
                }
                mark_fired(rule, now);
                sends.extend_from_slice(&rule.action);
                fired += 1;
                self.total_fires = self.total_fires.saturating_add(1);
                tracing::info!(
                    trigger_id = %rule.id,
                    command_id = %rule.command_id,
                    scope = ?rule.scope,
                    "automation trigger fired"
                );
            }
        }
        if !sends.is_empty() {
            self.origin_echo = sends.iter().take(MAX_ORIGIN_ECHO_LEN).copied().collect();
            self.origin_until = Some(now + Duration::from_millis(ORIGIN_SUPPRESS_MS));
        }
        sends
    }

    #[cfg(test)]
    pub fn total_fires(&self) -> u32 {
        self.total_fires
    }
}

fn rule_allows(rule: &CompiledTrigger, now: Instant) -> bool {
    if rule.max_fires > 0 && rule.fires >= rule.max_fires {
        return false;
    }
    let scope_ok = match rule.scope {
        TriggerScope::OncePerSession => rule.fires == 0,
        TriggerScope::OncePerWindow => {
            if rule.window_ms == 0 {
                false
            } else {
                match rule.window_start {
                    Some(start) => {
                        now.duration_since(start).as_millis() >= rule.window_ms as u128
                    }
                    None => true,
                }
            }
        }
        TriggerScope::Always => true,
    };
    scope_ok
        && rule
            .last_fire
            .map(|at| now.duration_since(at).as_millis() >= rule.cooldown_ms as u128)
            .unwrap_or(true)
}

fn mark_fired(rule: &mut CompiledTrigger, now: Instant) {
    rule.fires = rule.fires.saturating_add(1);
    rule.last_fire = Some(now);
    if rule.scope == TriggerScope::OncePerWindow && rule.window_start.is_none() {
        rule.window_start = Some(now);
    }
}

/// True when `haystack` contains `needle` as a contiguous byte subsequence.
fn contains_subsequence(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(id: &str, pattern: &str, mode: TriggerMatchMode, action: &str) -> TriggerRuleSpec {
        TriggerRuleSpec {
            id: id.into(),
            command_id: id.into(),
            pattern: pattern.into(),
            match_mode: mode,
            case_sensitive: false,
            strip_ansi: true,
            line_buffered: true,
            scope: TriggerScope::Always,
            cooldown_ms: 0,
            max_fires: 0,
            window_ms: 0,
            action: action.as_bytes().to_vec(),
        }
    }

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
        assert_eq!(asm.feed(b"tal\r\nCall Trace:\r"), vec!["panic: fatal", "Call Trace:"]);
        assert!(asm.feed(b"\nnext").is_empty());
        assert_eq!(asm.feed(b" line\n"), vec!["next line"]);
    }

    #[test]
    fn strip_ansi_removes_csi_and_osc() {
        let raw = b"\x1b[31mERROR\x1b[0m \x1b]0;title\x07panic: oops";
        assert_eq!(strip_ansi(raw), b"ERROR panic: oops");
    }

    #[test]
    fn cross_chunk_pattern_match() {
        let mut engine = AutomationEngine::new(vec![spec(
            "panic",
            "panic:",
            TriggerMatchMode::Literal,
            "dmesg\r",
        )]);
        let t = Instant::now();
        assert!(engine.on_output(b"kernel \x1b[31mpa", t).is_empty());
        assert_eq!(engine.on_output(b"nic: fatal error\r\n", t), b"dmesg\r");
    }

    #[test]
    fn regex_case_insensitive_match() {
        let mut engine = AutomationEngine::new(vec![spec(
            "boot",
            "hit any key to stop autoboot",
            TriggerMatchMode::Regex,
            "\x15",
        )]);
        assert_eq!(
            engine.on_output(b"Hit any key to stop autoboot: 3\r\n", Instant::now()),
            b"\x15"
        );
    }

    #[test]
    fn once_per_session_and_cooldown() {
        let mut s = spec("once", "ERR", TriggerMatchMode::Literal, "x");
        s.scope = TriggerScope::OncePerSession;
        let mut engine = AutomationEngine::new(vec![s]);
        let t = Instant::now();
        assert_eq!(engine.on_output(b"ERR\r\n", t), b"x");
        assert!(engine.on_output(b"ERR\r\n", t + Duration::from_secs(10)).is_empty());
    }

    #[test]
    fn cooldown_suppresses_rapid_matches() {
        let mut s = spec("cd", "ERR", TriggerMatchMode::Literal, "x");
        s.cooldown_ms = 5_000;
        let mut engine = AutomationEngine::new(vec![s]);
        let t = Instant::now();
        assert_eq!(engine.on_output(b"ERR\r\n", t), b"x");
        assert!(engine.on_output(b"ERR\r\n", t + Duration::from_secs(1)).is_empty());
        assert_eq!(engine.on_output(b"ERR\r\n", t + Duration::from_secs(6)), b"x");
    }

    #[test]
    fn max_fires_and_burst_cap_prevent_loops() {
        let mut s = spec("cap", "panic", TriggerMatchMode::Literal, "panic\r");
        s.max_fires = 3;
        let mut engine = AutomationEngine::new(vec![s]);
        let t = Instant::now();
        // 20 lines in one burst: max_fires = 3 caps it well below the burst cap.
        let burst = b"panic\r\n".repeat(20);
        assert_eq!(engine.on_output(&burst, t), b"panic\r".repeat(3));

        // With no max_fires, the global burst cap of MAX_FIRES_PER_BURST applies.
        let mut engine = AutomationEngine::new(vec![spec(
            "burst",
            "panic",
            TriggerMatchMode::Literal,
            "x",
        )]);
        let out = engine.on_output(&burst, t);
        assert_eq!(out, b"x".repeat(MAX_FIRES_PER_BURST));
        // Origin suppression blocks immediate echo.
        assert!(engine.on_output(b"x\r\n", t + Duration::from_millis(100)).is_empty());
    }

    #[test]
    fn once_per_window_resets() {
        let mut s = spec("win", "tick", TriggerMatchMode::Literal, "x");
        s.scope = TriggerScope::OncePerWindow;
        s.window_ms = 1_000;
        let mut engine = AutomationEngine::new(vec![s]);
        let t = Instant::now();
        assert_eq!(engine.on_output(b"tick\r\n", t), b"x");
        assert!(engine.on_output(b"tick\r\n", t + Duration::from_millis(500)).is_empty());
        assert_eq!(engine.on_output(b"tick\r\n", t + Duration::from_secs(2)), b"x");
    }

    #[test]
    fn invalid_regex_is_ignored() {
        let engine = AutomationEngine::new(vec![spec("bad", "[unclosed", TriggerMatchMode::Regex, "x")]);
        assert!(engine.is_empty());
    }

    #[test]
    fn compiled_literal_caches_lowercased_needle() {
        let pattern = CompiledPattern::new("PaNiC:", TriggerMatchMode::Literal, false).unwrap();
        assert_eq!(pattern.literal_lower.as_deref(), Some("panic:"));
        assert!(pattern.matches("kernel \x1b[31mpanic: fatal", false));
        assert!(pattern.matches("KERNEL PANIC: fatal", false));
        assert!(!pattern.matches("no match", false));

        let cs = CompiledPattern::new("PaNiC:", TriggerMatchMode::Literal, true).unwrap();
        assert!(cs.literal_lower.is_none());
        assert!(cs.matches("PaNiC:", true));
        assert!(!cs.matches("panic:", true));
    }

    #[test]
    fn strip_ansi_cow_borrows_plain_text_and_owns_escaped_text() {
        let plain = strip_ansi_cow(b"plain utf8 \xe4\xb8\xad");
        assert!(matches!(plain, Cow::Borrowed(_)));
        assert_eq!(plain, "plain utf8 中");
        let escaped = strip_ansi_cow(b"\x1b[31mERROR\x1b[0m \xff");
        assert!(matches!(escaped, Cow::Owned(_)));
        assert_eq!(escaped, "ERROR \u{fffd}");
    }

    #[test]
    fn truncate_str_never_splits_utf8_char() {
        assert_eq!(truncate_str("abc", 10), "abc");
        assert_eq!(truncate_str("a中b", 2), "a");
        assert_eq!(truncate_str("a中b", 4), "a中");
    }

    #[test]
    fn on_output_strips_ansi_once_per_candidate_and_keeps_semantics() {
        // Five rules sharing strip_ansi=true with identical input must trigger
        // strip_ansi once per candidate line, not once per rule per line.
        let specs: Vec<TriggerRuleSpec> = (0..5)
            .map(|i| {
                let mut s = spec(&format!("r{i}"), "panic:", TriggerMatchMode::Literal, "x");
                s.strip_ansi = true;
                s
            })
            .collect();
        let mut engine = AutomationEngine::new(specs);
        let before = STRIP_ANSI_CALLS.load(Ordering::Relaxed);
        let out = engine.on_output(
            b"\x1b[31mpanic:\x1b[0m one\r\n\x1b[31mpanic:\x1b[0m two\r\n",
            Instant::now(),
        );
        let calls = STRIP_ANSI_CALLS.load(Ordering::Relaxed) - before;
        assert_eq!(calls, 2, "one strip per candidate line, shared across rules");
        assert_eq!(out, b"x".repeat(MAX_FIRES_PER_BURST));

        // Mixed strip_ansi=false and strip_ansi=true rules keep independent
        // haystack semantics (ANSI bytes stay visible to the raw rule).
        let mut raw = spec("raw", "\x1b[31m", TriggerMatchMode::Literal, "r");
        raw.strip_ansi = false;
        let mut cleaned = spec("clean", "panic:", TriggerMatchMode::Literal, "c");
        cleaned.strip_ansi = true;
        let mut engine = AutomationEngine::new(vec![raw, cleaned]);
        let out = engine.on_output(b"\x1b[31mpanic:\x1b[0m\r\n", Instant::now());
        assert_eq!(out, b"rc");

        // Plain text (no ESC) takes the borrowed fast path: zero strip calls.
        let mut plain = spec("plain", "ok", TriggerMatchMode::Literal, "x");
        plain.strip_ansi = true;
        let mut engine = AutomationEngine::new(vec![plain]);
        let before = STRIP_ANSI_CALLS.load(Ordering::Relaxed);
        assert_eq!(engine.on_output(b"ok\r\n", Instant::now()), b"x");
        assert_eq!(STRIP_ANSI_CALLS.load(Ordering::Relaxed), before);
    }
}
