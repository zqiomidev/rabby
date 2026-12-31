//! Terminal output keyword highlighting pipeline (issue #32 feature 3).
//!
//! `TerminalHighlighter` is mounted at the end of the session middleware
//! chain. It observes the terminal display output stream, tokenizes ANSI
//! control sequences and UTF-8 text, matches enabled highlight rules only
//! against text segments, and injects SGR sequences around matches:
//! `highlight SGR -> matched text -> ESC[0m -> exact restore of original SGR`.
//! Output without any match (and without pending carry) is forwarded
//! byte-for-byte without re-encoding.

mod ansi;
mod sgr;

pub use ansi::{is_control_byte, parse_escape, EscapeParse};
pub use sgr::{apply_control_sequence, SgrColor, SgrState, UnderlineStyle};

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rabby_logging::{
    HighlightColor, HighlightRuleSet, HighlightStyle, ResolvedHighlightColor,
    HIGHLIGHT_LITERAL_CONTEXT_CHARS, MAX_HIGHLIGHT_SEGMENT_CHARS,
};
use unicode_segmentation::UnicodeSegmentation;

/// Carry cap (bytes) for incomplete escapes / trailing text runs.
pub const HIGHLIGHT_CARRY_MAX_BYTES: usize = 8 * 1024;
/// Trailing text run fallback flush interval.
pub const HIGHLIGHT_TEXT_FLUSH_MS: u64 = 16;
/// Incomplete escape sequence fallback flush interval.
pub const HIGHLIGHT_ESCAPE_FLUSH_MS: u64 = 50;
/// Single-feed processing budget before degraded passthrough.
pub const HIGHLIGHT_BUDGET_MS: u64 = 8;
/// Degraded passthrough duration after exceeding the processing budget.
pub const HIGHLIGHT_BYPASS_MS: u64 = 2_000;
/// Max bytes kept from an incomplete escape while in passthrough mode.
const PASSTHROUGH_ESCAPE_CAP: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum CarryKind {
    #[default]
    None,
    Text,
    Escape,
}

#[derive(Debug, Clone, Default)]
struct HighlightPlan {
    /// Precomputed highlight start SGR sequence per compiled rule index.
    styles: Vec<Option<Vec<u8>>>,
}

impl HighlightPlan {
    fn from_rule_set(rules: &HighlightRuleSet) -> Self {
        Self {
            styles: rules
                .rules()
                .iter()
                .map(|rule| highlight_sgr(&rule.style))
                .collect(),
        }
    }
}

fn highlight_sgr(style: &HighlightStyle) -> Option<Vec<u8>> {
    let mut params: Vec<String> = Vec::new();
    if let Some(fg) = &style.fg {
        if let Ok(ResolvedHighlightColor::Rgb(r, g, b)) = fg.resolve() {
            params.push(format!("38;2;{r};{g};{b}"));
        }
    }
    if let Some(bg) = &style.bg {
        if let Ok(ResolvedHighlightColor::Rgb(r, g, b)) = bg.resolve() {
            params.push(format!("48;2;{r};{g};{b}"));
        }
    }
    if style.bold == Some(true) {
        params.push("1".into());
    }
    if style.italic == Some(true) {
        params.push("3".into());
    }
    if style.underline == Some(true) {
        params.push("4".into());
    }
    if style.strikethrough == Some(true) {
        params.push("9".into());
    }
    if style.invert == Some(true) {
        params.push("7".into());
    }
    if params.is_empty() {
        None
    } else {
        Some(format!("\x1b[{}m", params.join(";")).into_bytes())
    }
}

/// Stream highlighter state for one session.
#[derive(Debug, Clone)]
pub struct TerminalHighlighter {
    rules: Option<Arc<HighlightRuleSet>>,
    plan: Arc<HighlightPlan>,
    sgr: SgrState,
    alt_screen: bool,
    carry: Vec<u8>,
    carry_kind: CarryKind,
    carry_deadline: Option<Instant>,
    bypass_until: Option<Instant>,
    /// Incomplete escape buffered only for SGR/alt-screen tracking while in
    /// passthrough mode (bytes themselves are forwarded immediately).
    state_escape_buf: Vec<u8>,
}

impl TerminalHighlighter {
    pub fn new(rules: Arc<HighlightRuleSet>) -> Self {
        let plan = Arc::new(HighlightPlan::from_rule_set(&rules));
        Self {
            rules: Some(rules),
            plan,
            sgr: SgrState::default(),
            alt_screen: false,
            carry: Vec::new(),
            carry_kind: CarryKind::None,
            carry_deadline: None,
            bypass_until: None,
            state_escape_buf: Vec::new(),
        }
    }

    /// Create a detached inactive highlighter (used before mounting rules).
    pub fn empty() -> Self {
        Self {
            rules: None,
            plan: Arc::new(HighlightPlan::default()),
            sgr: SgrState::default(),
            alt_screen: false,
            carry: Vec::new(),
            carry_kind: CarryKind::None,
            carry_deadline: None,
            bypass_until: None,
            state_escape_buf: Vec::new(),
        }
    }

    pub fn is_active(&self) -> bool {
        self.rules.is_some()
    }

    pub fn rules(&self) -> Option<&Arc<HighlightRuleSet>> {
        self.rules.as_ref()
    }

    pub fn is_alt_screen(&self) -> bool {
        self.alt_screen
    }

    pub fn is_bypassed(&self, now: Instant) -> bool {
        self.bypass_until.map(|until| now < until).unwrap_or(false)
    }

    pub fn carry_len(&self) -> usize {
        self.carry.len()
    }

    pub fn has_pending(&self) -> bool {
        !self.carry.is_empty()
    }

    fn is_passthrough(&self, now: Instant) -> bool {
        self.alt_screen || self.is_bypassed(now)
    }

    /// Hot-replace compiled rules while preserving stream state (SGR, alt
    /// screen, carry, deadlines and bypass state).
    pub fn replace_rules(&mut self, rules: Arc<HighlightRuleSet>) {
        self.plan = Arc::new(HighlightPlan::from_rule_set(&rules));
        self.rules = Some(rules);
    }

    /// Flush pending carry and remove the highlight middleware. Returns the
    /// raw/flushed tail bytes that must still be fed to the terminal.
    pub fn unmount(&mut self, now: Instant) -> Vec<u8> {
        let tail = self.flush_all(now);
        self.rules = None;
        self.plan = Arc::new(HighlightPlan::default());
        self.reset_stream_state();
        tail
    }

    /// Reset all stream state (new transport / reconnect) while keeping rules.
    pub fn reset_stream_state(&mut self) {
        self.sgr.reset();
        self.alt_screen = false;
        self.carry.clear();
        self.carry_kind = CarryKind::None;
        self.carry_deadline = None;
        self.bypass_until = None;
        self.state_escape_buf.clear();
    }

    /// Next fallback flush deadline (text 16ms / incomplete escape 50ms).
    pub fn next_deadline(&self) -> Option<Instant> {
        self.carry_deadline
    }

    /// Flush carry if its fallback deadline has elapsed (or clear expired
    /// bypass). Returns bytes to forward; empty when nothing was due.
    pub fn flush_due(&mut self, now: Instant) -> Vec<u8> {
        if let Some(until) = self.bypass_until {
            if now >= until {
                self.bypass_until = None;
            }
        }
        match self.carry_deadline {
            Some(deadline) if now >= deadline => self.flush_carry(now),
            _ => Vec::new(),
        }
    }

    /// Force-flush the carry tail regardless of deadline (unmount / close /
    /// reconnect).
    pub fn flush_all(&mut self, now: Instant) -> Vec<u8> {
        self.flush_carry(now)
    }

    fn flush_carry(&mut self, _now: Instant) -> Vec<u8> {
        self.carry_deadline = None;
        if self.carry.is_empty() {
            self.carry_kind = CarryKind::None;
            return Vec::new();
        }
        let kind = std::mem::take(&mut self.carry_kind);
        let bytes = std::mem::take(&mut self.carry);
        match kind {
            CarryKind::Escape | CarryKind::None => bytes,
            CarryKind::Text => {
                let rules = match &self.rules {
                    Some(rules) => rules.clone(),
                    None => return bytes,
                };
                let plan = self.plan.clone();
                let mut out = Vec::with_capacity(bytes.len() + 16);
                emit_text_run(&rules, &plan, &self.sgr, &bytes, &mut out);
                out
            }
        }
    }

    /// Feed one output chunk. Returns bytes to feed to the terminal model.
    pub fn feed(&mut self, data: &[u8], now: Instant) -> Vec<u8> {
        let pending = if self.carry.is_empty() {
            Vec::new()
        } else {
            self.carry.clone()
        };
        match catch_unwind(AssertUnwindSafe(|| self.feed_inner(data, now))) {
            Ok(out) => out,
            Err(_) => {
                // Fault tolerance: reset stream state and forward pending carry
                // plus the original bytes unchanged so output is never lost.
                self.reset_stream_state();
                let mut out = pending;
                out.extend_from_slice(data);
                out
            }
        }
    }

    fn feed_inner(&mut self, data: &[u8], now: Instant) -> Vec<u8> {
        let Some(rules) = self.rules.clone() else {
            self.carry.clear();
            return data.to_vec();
        };
        let plan = self.plan.clone();
        let mut out = Vec::with_capacity(data.len() + 32);
        if data.is_empty() {
            return out;
        }
        if let Some(until) = self.bypass_until {
            if now >= until {
                self.bypass_until = None;
            }
        }
        let budget_start = Instant::now();

        // Passthrough mode may have an incomplete escape from the previous
        // chunk buffered for state tracking only (already forwarded raw).
        let mut pending_slice: Option<&[u8]> = None;
        if self.is_passthrough(now) && !self.state_escape_buf.is_empty() {
            let old_len = self.state_escape_buf.len();
            let mut combined = std::mem::take(&mut self.state_escape_buf);
            combined.extend_from_slice(data);
            match parse_escape(&combined, 0) {
                EscapeParse::Incomplete => {
                    self.state_escape_buf = combined;
                    out.extend_from_slice(data);
                    return out;
                }
                EscapeParse::Complete { end } => {
                    let seq_end = end.min(combined.len());
                    apply_control_sequence(
                        &combined[..seq_end],
                        &mut self.sgr,
                        &mut self.alt_screen,
                    );
                    let consumed_new = seq_end.saturating_sub(old_len);
                    if consumed_new > 0 {
                        out.extend_from_slice(&data[..consumed_new]);
                    }
                    if consumed_new < data.len() {
                        pending_slice = Some(&data[consumed_new..]);
                    }
                }
            }
        }
        if self.is_passthrough(now) && self.carry_kind != CarryKind::None {
            // A carry should not survive a transition into passthrough, but
            // never drop it if it does.
            let carry = std::mem::take(&mut self.carry);
            self.carry_kind = CarryKind::None;
            self.carry_deadline = None;
            out.extend_from_slice(&carry);
        }

        // Normal mode joins prior carry with this chunk (cross-chunk keyword
        // and escape reassembly).
        let owned_input: Vec<u8>;
        let input: &[u8] = if let Some(rest) = pending_slice {
            rest
        } else if !self.is_passthrough(now) && !self.carry.is_empty() {
            let mut combined = std::mem::take(&mut self.carry);
            self.carry_kind = CarryKind::None;
            self.carry_deadline = None;
            combined.extend_from_slice(data);
            owned_input = combined;
            &owned_input
        } else {
            data
        };

        let len = input.len();
        let mut i = 0usize;
        while i < len {
            if self.is_passthrough(now) {
                let b = input[i];
                if b == 0x1b {
                    match parse_escape(input, i) {
                        EscapeParse::Complete { end } => {
                            let seq = &input[i..end];
                            apply_control_sequence(seq, &mut self.sgr, &mut self.alt_screen);
                            out.extend_from_slice(seq);
                            i = end;
                        }
                        EscapeParse::Incomplete => {
                            let tail = &input[i..];
                            out.extend_from_slice(tail);
                            if tail.len() <= PASSTHROUGH_ESCAPE_CAP {
                                self.state_escape_buf = tail.to_vec();
                            }
                            i = len;
                        }
                    }
                } else {
                    // Raw passthrough (text and controls) while paused/degraded.
                    out.push(b);
                    i += 1;
                }
                continue;
            }

            // Normal mode: scan a text run until ESC/control/end.
            let start = i;
            while i < len && input[i] != 0x1b && !is_control_byte(input[i]) {
                i += 1;
            }
            if i > start {
                let run = &input[start..i];
                let at_end = i == len;
                if at_end {
                    // Trailing text run: carry it (16ms fallback) so keywords
                    // split across chunks still match. Very long runs keep at
                    // most HIGHLIGHT_CARRY_MAX_BYTES (grapheme-aligned tail).
                    if budget_exceeded(budget_start) {
                        self.bypass_until =
                            Some(now + Duration::from_millis(HIGHLIGHT_BYPASS_MS));
                        out.extend_from_slice(run);
                        i = len;
                        continue;
                    }
                    if run.len() <= HIGHLIGHT_CARRY_MAX_BYTES {
                        self.store_text_carry(run, now);
                    } else {
                        let split = grapheme_tail_split(run, HIGHLIGHT_CARRY_MAX_BYTES);
                        emit_text_run(&rules, &plan, &self.sgr, &run[..split], &mut out);
                        self.store_text_carry(&run[split..], now);
                    }
                    break;
                }
                emit_text_run(&rules, &plan, &self.sgr, run, &mut out);
                if budget_exceeded(budget_start) {
                    self.enter_bypass(now);
                }
                continue;
            }
            if i >= len {
                break;
            }
            let b = input[i];
            if b == 0x1b {
                match parse_escape(input, i) {
                    EscapeParse::Complete { end } => {
                        let seq = &input[i..end];
                        apply_control_sequence(seq, &mut self.sgr, &mut self.alt_screen);
                        if self.alt_screen {
                            // Entering fullscreen: drop any stale carry (there
                            // should be none because text before ESC was flushed).
                            self.carry.clear();
                            self.carry_kind = CarryKind::None;
                            self.carry_deadline = None;
                        }
                        out.extend_from_slice(seq);
                        i = end;
                    }
                    EscapeParse::Incomplete => {
                        let tail = &input[i..];
                        if tail.len() <= HIGHLIGHT_CARRY_MAX_BYTES {
                            self.carry = tail.to_vec();
                            self.carry_kind = CarryKind::Escape;
                            self.carry_deadline =
                                Some(now + Duration::from_millis(HIGHLIGHT_ESCAPE_FLUSH_MS));
                        } else {
                            let cut = tail.len() - HIGHLIGHT_CARRY_MAX_BYTES;
                            out.extend_from_slice(&tail[..cut]);
                            self.carry = tail[cut..].to_vec();
                            self.carry_kind = CarryKind::Escape;
                            self.carry_deadline =
                                Some(now + Duration::from_millis(HIGHLIGHT_ESCAPE_FLUSH_MS));
                        }
                        i = len;
                    }
                }
            } else {
                // Line endings and other control bytes flush the preceding
                // text run immediately and pass through unchanged.
                out.push(b);
                i += 1;
            }
            if budget_exceeded(budget_start) {
                self.enter_bypass(now);
            }
        }
        out
    }

    fn store_text_carry(&mut self, bytes: &[u8], now: Instant) {
        self.carry.clear();
        self.carry.extend_from_slice(bytes);
        self.carry_kind = CarryKind::Text;
        self.carry_deadline = Some(now + Duration::from_millis(HIGHLIGHT_TEXT_FLUSH_MS));
    }

    fn enter_bypass(&mut self, now: Instant) {
        self.bypass_until = Some(now + Duration::from_millis(HIGHLIGHT_BYPASS_MS));
        self.carry.clear();
        self.carry_kind = CarryKind::None;
        self.carry_deadline = None;
    }

    /// Direct accessor for tests.
    #[cfg(test)]
    pub fn sgr_state(&self) -> &SgrState {
        &self.sgr
    }
}

fn budget_exceeded(start: Instant) -> bool {
    start.elapsed() > Duration::from_millis(HIGHLIGHT_BUDGET_MS)
}

/// Emit one text run, highlighting matched spans with the exact restore
/// sequence. Unmatched (or invalid UTF-8) bytes are copied unchanged.
fn emit_text_run(
    rules: &HighlightRuleSet,
    plan: &HighlightPlan,
    sgr: &SgrState,
    bytes: &[u8],
    out: &mut Vec<u8>,
) {
    let (prefix_len, _partial) = ansi::complete_utf8_prefix(bytes);
    if prefix_len == 0 {
        out.extend_from_slice(bytes);
        return;
    }
    let Ok(text) = std::str::from_utf8(&bytes[..prefix_len]) else {
        out.extend_from_slice(bytes);
        return;
    };
    let spans = rules.match_text(text);
    if spans.is_empty() {
        out.extend_from_slice(bytes);
        return;
    }
    // All matches in one text run share the same original SGR state; build
    // the exact restore sequence once per run instead of per match.
    let restore = sgr.restore_sequence();
    let mut cursor = 0usize;
    for span in spans {
        if span.start < cursor
            || span.start >= span.end
            || span.end > prefix_len
            || !text.is_char_boundary(span.start)
            || !text.is_char_boundary(span.end)
        {
            continue;
        }
        out.extend_from_slice(&bytes[cursor..span.start]);
        match plan.styles.get(span.rule).and_then(|style| style.as_deref()) {
            Some(highlight) => {
                out.extend_from_slice(highlight);
                out.extend_from_slice(&bytes[span.start..span.end]);
                out.extend_from_slice(b"\x1b[0m");
                out.extend_from_slice(&restore);
            }
            None => out.extend_from_slice(&bytes[span.start..span.end]),
        }
        cursor = span.end;
    }
    out.extend_from_slice(&bytes[cursor..]);
}

/// Split `bytes` so that the suffix contains at most `max_tail` bytes and the
/// split point is on a grapheme boundary (never splits emoji/combining marks).
fn grapheme_tail_split(bytes: &[u8], max_tail: usize) -> usize {
    if bytes.len() <= max_tail {
        return 0;
    }
    let limit = bytes.len() - max_tail;
    if let Ok(text) = std::str::from_utf8(bytes) {
        for (idx, _) in text.grapheme_indices(true) {
            if idx >= limit {
                return idx;
            }
        }
        return text.len();
    }
    let mut split = limit.min(bytes.len());
    while split < bytes.len() && (bytes[split] & 0b1100_0000) == 0b1000_0000 {
        split += 1;
    }
    if split >= bytes.len() {
        limit
    } else {
        split
    }
}

/// Validate rule-set sizes used by the stream highlighter; public so tests and
/// documentation can assert the limits stay aligned with issue #32.
pub fn long_segment_limits() -> (usize, usize) {
    (MAX_HIGHLIGHT_SEGMENT_CHARS, HIGHLIGHT_LITERAL_CONTEXT_CHARS)
}

/// Resolve a configured color to a 24-bit RGB pair for injection (returns
/// `None` for theme tokens / invalid colors; the remaining attributes still
/// apply).
pub fn resolve_rgb(color: &HighlightColor) -> Option<(u8, u8, u8)> {
    match color.resolve().ok()? {
        ResolvedHighlightColor::Rgb(r, g, b) => Some((r, g, b)),
        ResolvedHighlightColor::Token(_) => None,
    }
}

#[cfg(test)]
mod tests;
