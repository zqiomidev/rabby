//! Per-session streaming trigger scanner.
//!
//! The scanner only observes output. It strips ANSI/VT sequences (temporarily
//! tracking alternate-screen switches), decodes UTF-8 across chunk boundaries,
//! normalizes CR/CRLF to newline and keeps the most recent 8 KiB of clean
//! text. Rules are evaluated with the same compiled regex used by the editor's
//! test-match panel.

use std::collections::BTreeMap;
use std::fmt;
use std::panic::AssertUnwindSafe;

use crate::pattern::{CompileError, CompiledPattern};
use crate::send::SendTemplate;

/// Rolling clean-text window retained per session.
pub const MAX_BUFFER_BYTES: usize = 8 * 1024;
/// Maximum pre-send / `\sNNN` delay accepted by rules.
pub const MAX_DELAY_MS: u64 = 60_000;

/// Runtime rule definition handed from Core to a session scanner.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TriggerRuleSpec {
    pub id: String,
    pub name: String,
    pub pattern: String,
    pub is_regex: bool,
    pub line_start: bool,
    pub case_sensitive: bool,
    pub whole_line: bool,
    pub once_per_session: bool,
    pub delay_ms: u64,
    pub send: String,
}

impl TriggerRuleSpec {
    /// Human-readable name used in logs (`name` when set, otherwise `id`).
    pub fn display_name(&self) -> &str {
        let name = self.name.trim();
        if name.is_empty() {
            &self.id
        } else {
            name
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriggerCompileError {
    EmptyPattern,
    PatternTooLong,
    InvalidRegex(String),
    DelayOutOfRange,
}

impl TriggerCompileError {
    /// Stable machine code for GUI localization.
    pub fn code(&self) -> &'static str {
        match self {
            Self::EmptyPattern => "empty_pattern",
            Self::PatternTooLong => "pattern_too_long",
            Self::InvalidRegex(_) => "invalid_regex",
            Self::DelayOutOfRange => "delay_out_of_range",
        }
    }
}

impl fmt::Display for TriggerCompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPattern => write!(f, "pattern must not be empty"),
            Self::PatternTooLong => write!(
                f,
                "pattern exceeds {} characters",
                crate::pattern::MAX_PATTERN_CHARS
            ),
            Self::InvalidRegex(message) => write!(f, "invalid regular expression: {message}"),
            Self::DelayOutOfRange => write!(f, "delay exceeds {MAX_DELAY_MS} ms"),
        }
    }
}

impl std::error::Error for TriggerCompileError {}

impl From<CompileError> for TriggerCompileError {
    fn from(value: CompileError) -> Self {
        match value {
            CompileError::EmptyPattern => Self::EmptyPattern,
            CompileError::PatternTooLong => Self::PatternTooLong,
            CompileError::InvalidRegex(message) => Self::InvalidRegex(message),
        }
    }
}

/// Validate a rule spec without running it (used by the editor and runtime
/// compile filter). Invalid rules are skipped without affecting other rules.
pub fn validate_rule_spec(spec: &TriggerRuleSpec) -> Result<(), TriggerCompileError> {
    if spec.delay_ms > MAX_DELAY_MS {
        return Err(TriggerCompileError::DelayOutOfRange);
    }
    CompiledPattern::compile(
        &spec.pattern,
        spec.is_regex,
        spec.line_start,
        spec.case_sensitive,
    )?;
    Ok(())
}

/// Capture-group values for one match. Variable names accepted by `${...}`:
/// `0` (whole match), positive integers (positional groups) and named groups.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TriggerCaptures {
    full: String,
    groups: Vec<Option<String>>,
    names: BTreeMap<String, String>,
    ordered: Vec<CaptureEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureEntry {
    pub variable: String,
    pub value: String,
}

impl TriggerCaptures {
    pub fn from_entries(entries: Vec<CaptureEntry>) -> Self {
        let mut full = String::new();
        let mut groups: Vec<Option<String>> = Vec::new();
        let mut names = BTreeMap::new();
        for entry in &entries {
            if entry.variable == "0" {
                full = entry.value.clone();
            } else if let Ok(index) = entry.variable.parse::<usize>() {
                if index >= 1 {
                    if groups.len() < index {
                        groups.resize(index, None);
                    }
                    groups[index - 1] = Some(entry.value.clone());
                }
            } else {
                names.insert(entry.variable.clone(), entry.value.clone());
            }
        }
        Self {
            full,
            groups,
            names,
            ordered: entries,
        }
    }

    pub fn from_regex_captures(
        regex: &regex::Regex,
        captures: &regex::Captures<'_>,
    ) -> Self {
        let names: Vec<Option<&str>> = regex.capture_names().collect();
        let mut full = String::new();
        let mut groups: Vec<Option<String>> = Vec::new();
        let mut name_map = BTreeMap::new();
        let mut ordered = Vec::new();
        for index in 0..captures.len() {
            let value = captures.get(index).map(|m| m.as_str().to_string());
            if index == 0 {
                full = value.unwrap_or_default();
                ordered.push(CaptureEntry {
                    variable: "0".into(),
                    value: full.clone(),
                });
                continue;
            }
            let text = value.clone().unwrap_or_default();
            groups.push(value.filter(|v| !v.is_empty()));
            ordered.push(CaptureEntry {
                variable: index.to_string(),
                value: text.clone(),
            });
            if let Some(Some(name)) = names.get(index) {
                if !text.is_empty() {
                    name_map.insert((*name).to_string(), text.clone());
                }
                ordered.push(CaptureEntry {
                    variable: (*name).to_string(),
                    value: text,
                });
            }
        }
        Self {
            full,
            groups,
            names: name_map,
            ordered,
        }
    }

    /// Resolve a variable name; unknown variables expand to an empty string.
    pub fn value(&self, name: &str) -> String {
        if name == "0" {
            return self.full.clone();
        }
        if let Ok(index) = name.parse::<usize>() {
            if index >= 1 {
                return self
                    .groups
                    .get(index - 1)
                    .and_then(|value| value.clone())
                    .unwrap_or_default();
            }
        }
        self.names.get(name).cloned().unwrap_or_default()
    }

    pub fn entries(&self) -> &[CaptureEntry] {
        &self.ordered
    }

    pub fn full(&self) -> &str {
        &self.full
    }
}

#[derive(Debug, Clone)]
pub struct TriggerHit {
    pub rule_id: String,
    pub rule_name: String,
    pub matched: String,
    pub captures: TriggerCaptures,
    pub delay_ms: u64,
    pub send: SendTemplate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestMatch {
    pub matched: String,
    pub captures: Vec<CaptureEntry>,
}

#[derive(Debug, Clone)]
struct CompiledRule {
    id: String,
    name: String,
    pattern: CompiledPattern,
    whole_line: bool,
    once_per_session: bool,
    delay_ms: u64,
    send: SendTemplate,
    consumed: usize,
    fired: bool,
}

impl CompiledRule {
    fn compile(spec: &TriggerRuleSpec) -> Result<Self, TriggerCompileError> {
        if spec.delay_ms > MAX_DELAY_MS {
            return Err(TriggerCompileError::DelayOutOfRange);
        }
        let pattern = CompiledPattern::compile(
            &spec.pattern,
            spec.is_regex,
            spec.line_start,
            spec.case_sensitive,
        )?;
        Ok(Self {
            id: spec.id.clone(),
            name: spec.display_name().to_string(),
            pattern,
            whole_line: spec.whole_line,
            once_per_session: spec.once_per_session,
            delay_ms: spec.delay_ms,
            send: SendTemplate::parse(&spec.send),
            consumed: 0,
            fired: false,
        })
    }
}

/// Per-session scanner. Create one per session; feed raw output chunks via
/// [`TriggerScanner::scan`]. The scanner never mutates the output stream.
#[derive(Debug)]
pub struct TriggerScanner {
    specs: Vec<TriggerRuleSpec>,
    rules: Vec<CompiledRule>,
    normalizer: AnsiStream,
    utf8: Utf8Decoder,
    text: String,
    starts_at_line_start: bool,
    alt_screen: bool,
}

impl Default for TriggerScanner {
    fn default() -> Self {
        Self {
            specs: Vec::new(),
            rules: Vec::new(),
            normalizer: AnsiStream::default(),
            utf8: Utf8Decoder::default(),
            text: String::new(),
            starts_at_line_start: true,
            alt_screen: false,
        }
    }
}

impl TriggerScanner {
    pub fn new(specs: Vec<TriggerRuleSpec>) -> Self {
        let mut scanner = Self {
            specs,
            ..Self::default()
        };
        scanner.compile_rules();
        scanner
    }

    fn compile_rules(&mut self) {
        self.rules.clear();
        for spec in &self.specs {
            match CompiledRule::compile(spec) {
                Ok(rule) => self.rules.push(rule),
                Err(err) => {
                    tracing::warn!(
                        rule = %spec.id,
                        error = %err,
                        "skipping invalid trigger rule"
                    );
                }
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn has_rule(&self, id: &str) -> bool {
        self.rules.iter().any(|rule| rule.id == id)
    }

    pub fn alt_screen_active(&self) -> bool {
        self.alt_screen
    }

    /// Hot-swap rules and reset scanner state.
    pub fn replace_rules(&mut self, specs: Vec<TriggerRuleSpec>) {
        *self = Self::new(specs);
    }

    /// Clear buffered output/stream decoder state while keeping rule fire
    /// state (used when the transport reconnects on the same session).
    pub fn reset_stream(&mut self) {
        self.normalizer = AnsiStream::default();
        self.utf8.clear();
        self.text.clear();
        self.starts_at_line_start = true;
        self.alt_screen = false;
        for rule in &mut self.rules {
            rule.consumed = 0;
        }
    }

    /// Rebuild compiled rules and all state after an unexpected scanner panic.
    fn rebuild_after_panic(&mut self) {
        let specs = std::mem::take(&mut self.specs);
        *self = Self::new(specs);
    }

    fn clear_buffer(&mut self) {
        self.text.clear();
        self.starts_at_line_start = true;
        self.utf8.clear();
        for rule in &mut self.rules {
            rule.consumed = 0;
        }
    }

    fn append_clean(&mut self, clean: &str) {
        if clean.is_empty() {
            return;
        }
        self.text.push_str(clean);
        self.trim_to_limit();
    }

    fn trim_to_limit(&mut self) {
        if self.text.len() <= MAX_BUFFER_BYTES {
            return;
        }
        let mut drop = self.text.len() - MAX_BUFFER_BYTES;
        while drop < self.text.len() && !self.text.is_char_boundary(drop) {
            drop += 1;
        }
        let boundary_line_start = if drop == 0 {
            self.starts_at_line_start
        } else {
            self.text.as_bytes()[drop - 1] == b'\n'
        };
        self.text.drain(..drop);
        self.starts_at_line_start = boundary_line_start;
        for rule in &mut self.rules {
            rule.consumed = rule.consumed.saturating_sub(drop);
        }
        if self.text.is_empty() {
            self.starts_at_line_start = true;
        }
    }

    /// Feed one raw output chunk and return at most one hit per rule.
    ///
    /// A panic inside matching is contained; the scanner is rebuilt and emits
    /// no hit for that chunk so terminal output is never disrupted.
    pub fn scan(&mut self, bytes: &[u8]) -> Vec<TriggerHit> {
        if bytes.is_empty() || self.rules.is_empty() {
            return Vec::new();
        }
        match std::panic::catch_unwind(AssertUnwindSafe(|| self.scan_inner(bytes))) {
            Ok(hits) => hits,
            Err(_) => {
                tracing::error!("trigger scanner failed; rebuilding scanner state");
                self.rebuild_after_panic();
                Vec::new()
            }
        }
    }

    fn scan_inner(&mut self, bytes: &[u8]) -> Vec<TriggerHit> {
        let events = self.normalizer.feed(bytes);
        for event in events {
            match event {
                StreamEvent::Text(raw) => {
                    if self.alt_screen {
                        continue;
                    }
                    let mut clean = String::new();
                    self.utf8.decode(&raw, &mut clean);
                    self.append_clean(&clean);
                }
                StreamEvent::AltScreen(active) => {
                    if active != self.alt_screen {
                        self.alt_screen = active;
                        self.clear_buffer();
                    }
                }
            }
        }
        if self.alt_screen || self.text.is_empty() {
            return Vec::new();
        }

        let starts_at_line_start = self.starts_at_line_start;
        let text = &self.text;
        let mut hits = Vec::new();
        for rule in &mut self.rules {
            if rule.once_per_session && rule.fired {
                continue;
            }
            if rule.consumed > text.len() {
                rule.consumed = 0;
            }
            let mut search_from = rule.consumed;
            while search_from < text.len() {
                let Some(captures) = rule.pattern.regex().captures_at(text, search_from) else {
                    break;
                };
                let Some(whole) = captures.get(0) else {
                    break;
                };
                let start = whole.start();
                let end = whole.end();
                let matched = whole.as_str();
                if start == end {
                    // Ignore zero-length matches to avoid firing on nothing.
                    search_from = next_char_boundary(text, start);
                    continue;
                }
                if rule.pattern.line_start()
                    && !is_line_start_at(text, starts_at_line_start, start)
                {
                    search_from = next_char_boundary(text, start);
                    continue;
                }
                if rule.whole_line && !is_complete_line(text, end, matched) {
                    // The earliest match is in the incomplete tail line; wait
                    // for the next chunk before deciding.
                    break;
                }
                rule.consumed = end;
                if rule.once_per_session {
                    rule.fired = true;
                }
                hits.push(TriggerHit {
                    rule_id: rule.id.clone(),
                    rule_name: rule.name.clone(),
                    matched: matched.to_string(),
                    captures: TriggerCaptures::from_regex_captures(
                        rule.pattern.regex(),
                        &captures,
                    ),
                    delay_ms: rule.delay_ms,
                    send: rule.send.clone(),
                });
                // At most one fire per rule per data block.
                break;
            }
        }
        hits
    }
}

fn next_char_boundary(text: &str, pos: usize) -> usize {
    if pos >= text.len() {
        return text.len();
    }
    let mut next = pos + 1;
    while next < text.len() && !text.is_char_boundary(next) {
        next += 1;
    }
    next
}

fn is_line_start_at(text: &str, starts_at_line_start: bool, pos: usize) -> bool {
    if pos == 0 {
        starts_at_line_start
    } else {
        text.as_bytes().get(pos - 1) == Some(&b'\n')
    }
}

fn is_complete_line(text: &str, end: usize, matched: &str) -> bool {
    if matched.ends_with('\n') {
        return true;
    }
    text.as_bytes().get(end) == Some(&b'\n') || text[end.min(text.len())..].contains('\n')
}

/// Same compile + scanner path used by the editor's test-match panel.
///
/// When `whole_line` is enabled and `input` lacks a trailing newline, one is
/// appended before scanning (matching what a real terminal emits per line).
pub fn test_match(
    spec: &TriggerRuleSpec,
    input: &str,
) -> Result<Option<TestMatch>, TriggerCompileError> {
    validate_rule_spec(spec)?;
    let mut probe = input.to_string();
    if spec.whole_line && !probe.ends_with('\n') {
        probe.push('\n');
    }
    let mut scanner = TriggerScanner::new(vec![spec.clone()]);
    let hits = scanner.scan(probe.as_bytes());
    Ok(hits.into_iter().next().map(|hit| TestMatch {
        matched: hit.matched,
        captures: hit.captures.entries().to_vec(),
    }))
}

// ---------------------------------------------------------------------------
// ANSI/VT stream normalization (chunk-boundary safe)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum StreamEvent {
    Text(Vec<u8>),
    AltScreen(bool),
}

#[derive(Debug, Clone)]
enum AnsiState {
    Ground,
    Esc,
    Csi(Vec<u8>),
    Osc { esc: bool },
    EscIntermediate,
}

#[derive(Debug, Clone)]
struct AnsiStream {
    state: AnsiState,
    skip_lf_after_cr: bool,
    alt_screen: bool,
}

impl Default for AnsiStream {
    fn default() -> Self {
        Self {
            state: AnsiState::Ground,
            skip_lf_after_cr: false,
            alt_screen: false,
        }
    }
}

impl AnsiStream {
    fn feed(&mut self, input: &[u8]) -> Vec<StreamEvent> {
        let mut events: Vec<StreamEvent> = Vec::new();

        fn push_text(events: &mut Vec<StreamEvent>, byte: u8) {
            match events.last_mut() {
                Some(StreamEvent::Text(buf)) => buf.push(byte),
                _ => events.push(StreamEvent::Text(vec![byte])),
            }
        }

        fn set_alt(stream: &mut AnsiStream, events: &mut Vec<StreamEvent>, active: bool) {
            if stream.alt_screen != active {
                stream.alt_screen = active;
                events.push(StreamEvent::AltScreen(active));
            }
        }

        for &byte in input {
            match &mut self.state {
                AnsiState::Ground => {
                    if self.skip_lf_after_cr {
                        self.skip_lf_after_cr = false;
                        if byte == b'\n' {
                            continue;
                        }
                    }
                    match byte {
                        0x1b => self.state = AnsiState::Esc,
                        b'\r' => {
                            push_text(&mut events, b'\n');
                            self.skip_lf_after_cr = true;
                        }
                        _ => push_text(&mut events, byte),
                    }
                }
                AnsiState::Esc => match byte {
                    b'[' => self.state = AnsiState::Csi(Vec::new()),
                    b']' => self.state = AnsiState::Osc { esc: false },
                    b'P' | b'X' | b'^' | b'_' => {
                        // DCS/SOS/PM/APC string: strip through ST.
                        self.state = AnsiState::Osc { esc: false };
                    }
                    b'(' | b')' | b'#' | b'%' | b'*' | b'+' | b'$' | b' ' => {
                        self.state = AnsiState::EscIntermediate;
                    }
                    _ => self.state = AnsiState::Ground,
                },
                AnsiState::Csi(params) => {
                    if byte == 0x1b {
                        self.state = AnsiState::Esc;
                    } else if (0x20..=0x3f).contains(&byte) {
                        if params.len() < 128 {
                            params.push(byte);
                        }
                    } else {
                        if (0x40..=0x7e).contains(&byte) {
                            if byte == b'h' || byte == b'l' {
                                if csi_toggles_alt_screen(params) {
                                    set_alt(self, &mut events, byte == b'h');
                                }
                            }
                        }
                        self.state = AnsiState::Ground;
                    }
                }
                AnsiState::Osc { esc } => {
                    if *esc {
                        if byte == b'\\' {
                            self.state = AnsiState::Ground;
                        } else if byte != 0x1b {
                            *esc = false;
                        }
                    } else if byte == 0x07 {
                        self.state = AnsiState::Ground;
                    } else if byte == 0x1b {
                        *esc = true;
                    }
                }
                AnsiState::EscIntermediate => {
                    self.state = AnsiState::Ground;
                }
            }
        }

        // Drop empty text events (possible after control-only chunks).
        events.retain(|event| !matches!(event, StreamEvent::Text(bytes) if bytes.is_empty()));
        events
    }
}

fn csi_toggles_alt_screen(params: &[u8]) -> bool {
    let Some(rest) = params.strip_prefix(b"?") else {
        return false;
    };
    rest.split(|byte| *byte == b';').any(|part| {
        let part: Vec<u8> = part
            .iter()
            .copied()
            .skip_while(|b| *b == b' ')
            .take_while(|b| b.is_ascii_digit())
            .collect();
        matches!(part.as_slice(), b"1049" | b"1047" | b"47")
    })
}

#[derive(Debug, Default)]
struct Utf8Decoder {
    pending: Vec<u8>,
}

impl Utf8Decoder {
    fn clear(&mut self) {
        self.pending.clear();
    }

    fn decode(&mut self, bytes: &[u8], out: &mut String) {
        self.pending.extend_from_slice(bytes);
        loop {
            match std::str::from_utf8(&self.pending) {
                Ok(valid) => {
                    out.push_str(valid);
                    self.pending.clear();
                    break;
                }
                Err(err) => {
                    let valid_up_to = err.valid_up_to();
                    if valid_up_to > 0 {
                        if let Ok(prefix) = std::str::from_utf8(&self.pending[..valid_up_to]) {
                            out.push_str(prefix);
                        }
                    }
                    match err.error_len() {
                        Some(invalid_len) => {
                            out.push('\u{FFFD}');
                            let drain = valid_up_to + invalid_len;
                            self.pending.drain(..drain);
                            if self.pending.is_empty() {
                                break;
                            }
                        }
                        None => {
                            // Incomplete trailing UTF-8 sequence: keep waiting
                            // for the next chunk.
                            self.pending.drain(..valid_up_to);
                            break;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(pattern: &str, send: &str) -> TriggerRuleSpec {
        TriggerRuleSpec {
            id: "r".into(),
            name: "Rule".into(),
            pattern: pattern.into(),
            is_regex: false,
            line_start: true,
            case_sensitive: false,
            whole_line: false,
            once_per_session: false,
            delay_ms: 0,
            send: send.into(),
        }
    }

    #[test]
    fn strips_ansi_and_handles_split_escape_across_chunks() {
        let mut s = spec("panic:", "dmesg\\r");
        s.line_start = false;
        let mut scanner = TriggerScanner::new(vec![s]);
        assert!(scanner.scan(b"kernel \x1b[31mpa").is_empty());
        let hits = scanner.scan(b"nic:\x1b[0m fatal\r\n");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].matched, "panic:");
    }

    #[test]
    fn strips_osc_sequences_and_normalizes_crlf() {
        let mut scanner = TriggerScanner::new(vec![spec("ready", "ok")]);
        let hits = scanner.scan(b"\x1b]0;title\x07boot\r\nready\r\n");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].matched, "ready");
    }

    #[test]
    fn handles_utf8_split_across_chunks() {
        let mut scanner = TriggerScanner::new(vec![spec("中文", "ok")]);
        let bytes = "中文".as_bytes();
        assert!(scanner.scan(&bytes[..2]).is_empty());
        let hits = scanner.scan(&bytes[2..]);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].matched, "中文");
    }

    #[test]
    fn regex_multiline_and_captures() {
        let mut s = spec(r"(?P<user>[a-z]+)@(?P<host>[a-z0-9.-]+)", "ssh ${user}@${host}\\r");
        s.is_regex = true;
        s.line_start = false;
        let mut scanner = TriggerScanner::new(vec![s]);
        let hits = scanner.scan(b"boot ok\nlogin: alice@host1\r\n");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].captures.value("user"), "alice");
        assert_eq!(hits[0].captures.value("host"), "host1");
        assert_eq!(hits[0].captures.value("0"), "alice@host1");
        assert_eq!(hits[0].captures.value("1"), "alice");
        assert_eq!(hits[0].captures.value("unknown"), "");
    }

    #[test]
    fn line_start_restricts_matches_and_verifies_position() {
        let mut scanner = TriggerScanner::new(vec![spec("Password:", "")]);
        assert!(scanner.scan(b"enter Password: ").is_empty());
        let hits = scanner.scan(b"\nPassword: ");
        assert_eq!(hits.len(), 1);
        // Once consumed, the same text does not fire again.
        assert!(scanner.scan(b"more").is_empty());
    }

    #[test]
    fn anywhere_matches_inside_line() {
        let mut s = spec("Password:", "");
        s.line_start = false;
        let mut scanner = TriggerScanner::new(vec![s]);
        let hits = scanner.scan(b"enter Password: ");
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn whole_line_waits_for_newline() {
        let mut s = spec("Password:", "");
        s.whole_line = true;
        let mut scanner = TriggerScanner::new(vec![s]);
        assert!(scanner.scan(b"Password:").is_empty());
        let hits = scanner.scan(b" \n");
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn whole_line_test_match_appends_missing_newline() {
        let mut s = spec("Password:", "");
        s.whole_line = true;
        let hit = test_match(&s, "Password:").unwrap().expect("match");
        assert_eq!(hit.matched, "Password:");
        assert_eq!(test_match(&s, "x Password:").unwrap().is_none(), true);
    }

    #[test]
    fn test_match_uses_same_captures_and_reports_errors() {
        let mut s = spec(r"size=(\d+)(?P<unit>MB)", "");
        s.is_regex = true;
        s.line_start = false;
        let hit = test_match(&s, "size=12MB").unwrap().unwrap();
        let vars: Vec<(&str, &str)> = hit
            .captures
            .iter()
            .map(|e| (e.variable.as_str(), e.value.as_str()))
            .collect();
        assert_eq!(
            vars,
            vec![("0", "size=12MB"), ("1", "12"), ("2", "MB"), ("unit", "MB")]
        );
        s.pattern = "[unclosed".into();
        assert_eq!(
            test_match(&s, "x").unwrap_err().code(),
            "invalid_regex"
        );
    }

    #[test]
    fn once_per_session_and_consumed_offsets_prevent_repeat() {
        let mut s = spec("ERR", "");
        s.line_start = false;
        s.once_per_session = true;
        let mut once = TriggerScanner::new(vec![s]);
        assert_eq!(once.scan(b"ERR\r\n").len(), 1);
        assert!(once.scan(b"ERR\r\n").is_empty());

        let mut repeated = spec("ERR", "");
        repeated.line_start = false;
        let mut scanner = TriggerScanner::new(vec![repeated]);
        let hits = scanner.scan(b"ERR\r\n");
        assert_eq!(hits.len(), 1);
        // New data block with new match fires again.
        let hits = scanner.scan(b"ERR\r\n");
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn at_most_one_hit_per_rule_per_block() {
        let mut s = spec("ERR", "");
        s.line_start = false;
        let mut scanner = TriggerScanner::new(vec![s]);
        let hits = scanner.scan(b"ERR\r\nERR\r\nERR\r\n");
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn rolling_buffer_keeps_last_8k_and_line_start_crop_is_safe() {
        let mut s = spec("Password:", "");
        s.line_start = true;
        let mut scanner = TriggerScanner::new(vec![s]);
        // Password starts exactly at the trimmed buffer boundary mid-line.
        let mut input = vec![b'x'; 9000];
        input.extend_from_slice(b"Password:");
        input.extend_from_slice(&vec![b'y'; MAX_BUFFER_BYTES - 9]);
        assert!(scanner.scan(&input).is_empty());
        assert_eq!(scanner.text.len(), MAX_BUFFER_BYTES);
        assert!(!scanner.starts_at_line_start);

        // A match on a complete line after a newline is still found.
        let mut line_spec = spec("Password:", "");
        line_spec.line_start = true;
        let mut scanner = TriggerScanner::new(vec![line_spec]);
        let mut input = vec![b'x'; 9000];
        input.extend_from_slice(b"\nPassword:\n");
        let hits = scanner.scan(&input);
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn cross_chunk_multiline_rule_matches() {
        let mut s = spec("login:\\s*\\npassword\\s*:", "");
        s.is_regex = true;
        s.line_start = false;
        let mut scanner = TriggerScanner::new(vec![s]);
        assert!(scanner.scan(b"login: ").is_empty());
        let hits = scanner.scan(b"\nPassword: ");
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn alternate_screen_pauses_clears_and_resumes() {
        let mut scanner = TriggerScanner::new(vec![spec("ERR", "x")]);
        assert_eq!(scanner.scan(b"ERR\r\n").len(), 1);
        // Enter alt screen (split sequence across chunks).
        assert!(scanner.scan(b"\x1b[?10").is_empty());
        let _ = scanner.scan(b"49h");
        assert!(scanner.alt_screen_active());
        assert!(scanner.scan(b"ERR\r\n").is_empty());
        // Exit alt screen and match again.
        let _ = scanner.scan(b"\x1b[?1049l");
        assert!(!scanner.alt_screen_active());
        assert_eq!(scanner.scan(b"ERR\r\n").len(), 1);
    }

    #[test]
    fn invalid_rules_are_skipped_without_affecting_others() {
        let bad = TriggerRuleSpec {
            id: "bad".into(),
            pattern: "[unclosed".into(),
            is_regex: true,
            ..TriggerRuleSpec::default()
        };
        let too_long = TriggerRuleSpec {
            id: "long".into(),
            pattern: "a".repeat(2001),
            ..TriggerRuleSpec::default()
        };
        let good = spec("ok", "x");
        let mut scanner = TriggerScanner::new(vec![bad, too_long, good]);
        let hits = scanner.scan(b"ok\r\n");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rule_id, "r");
    }

    #[test]
    fn send_template_has_no_leading_delay_in_steps_and_delay_is_separate() {
        let mut s = spec("go", "a\\s10b");
        s.delay_ms = 25;
        let mut scanner = TriggerScanner::new(vec![s]);
        let hits = scanner.scan(b"go\r\n");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].delay_ms, 25);
        assert_eq!(
            hits[0].send.tokens(),
            &[
                crate::send::SendToken::Bytes(b"a".to_vec()),
                crate::send::SendToken::Delay(10),
                crate::send::SendToken::Bytes(b"b".to_vec()),
            ]
        );
    }

    #[test]
    fn crlf_cross_chunk_is_single_newline() {
        let mut scanner = TriggerScanner::new(vec![spec("ok", "")]);
        let hits = scanner.scan(b"x\r");
        assert!(hits.is_empty());
        let hits = scanner.scan(b"\nok\r\n");
        assert_eq!(hits.len(), 1);
        assert_eq!(scanner.text, "x\nok\n");
    }

    #[test]
    fn reset_stream_clears_buffer_but_keeps_once_state() {
        let mut s = spec("ERR", "");
        s.line_start = false;
        s.once_per_session = true;
        let mut scanner = TriggerScanner::new(vec![s]);
        assert_eq!(scanner.scan(b"ERR\r\n").len(), 1);
        scanner.reset_stream();
        assert!(scanner.text.is_empty());
        assert!(scanner.scan(b"ERR\r\n").is_empty());
    }
}
