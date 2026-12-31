//! Session / terminal log sink (docs/08 §1, §2, §4).
//!
//! The Terminal Actor calls [`SessionLogSink::log_output`] /
//! [`SessionLogSink::log_input`] synchronously; both only format and enqueue
//! into the bounded queue of [`AsyncLogWriter`], so a slow disk or full queue
//! can never block the actor. Logging errors are counted in the shared
//! [`WriterStats`] and never panic.
//!
//! Security note: session logs may contain sensitive program output. Input
//! logging (`terminal_input` / `runtime.logging.input`) is **off by default**
//! and, when enabled, records keystrokes as sent — including passwords typed
//! at interactive prompts (e.g. `sudo` or SSH keyboard-interactive prompts).
//! Callers/profiles enabling it are responsible for that risk; the Profile
//! validator emits a warning diagnostic when it is enabled.

use std::{
    io,
    sync::Arc,
    time::Duration,
};

use crate::{
    ansi::AnsiStripper,
    async_writer::AsyncLogWriter,
    config::{
        render_filename_template, render_timestamp_template, FilenameTemplateContext,
        ResolvedSessionLog, SessionLogFormat, DEFAULT_QUEUE_CAPACITY,
    },
    rotation::RollingWriter,
    stats::{WriterStats, WriterStatsSnapshot},
    time::{Clock, SystemClock, TimestampFormatter},
};

/// Timeout used for explicit flush/shutdown requested by the actor on close/EOF.
pub const SESSION_CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, thiserror::Error)]
pub enum LogError {
    #[error("log I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("logging initialization failed: {0}")]
    Init(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stream {
    Output,
    Input,
}

impl Stream {
    fn component(self) -> &'static str {
        match self {
            Self::Output => "output",
            Self::Input => "input",
        }
    }
}

/// Maximum characters buffered for a single line without a terminator before
/// it is emitted as its own record (prevents unbounded memory growth).
const MAX_BUFFERED_LINE_BYTES: usize = 64 * 1024;

#[derive(Default)]
struct StreamState {
    /// Incomplete UTF-8 tail carried between chunks for this stream.
    carry: Vec<u8>,
    /// ANSI/control-sequence stripper state carried between chunks.
    stripper: AnsiStripper,
    /// Current unterminated line for text/jsonl modes.
    line: String,
    /// True right after a `\r` terminator so a following `\n` is swallowed.
    skip_lf_after_cr: bool,
}

/// Handle owned by the Terminal Actor for one session's log.
pub struct SessionLogSink {
    writer: AsyncLogWriter,
    stats: Arc<WriterStats>,
    config: ResolvedSessionLog,
    formatter: TimestampFormatter,
    clock: Arc<dyn Clock>,
    session_id: String,
    output_state: StreamState,
    input_state: StreamState,
}

/// Object-safe session log sink contract handed to the Terminal Actor.
///
/// The actor only buffers output/input and calls these non-blocking methods;
/// the concrete writer is supplied by the active session-log extension point
/// (the builtin logging Core plugin wraps [`SessionLogSink`]).
pub trait SessionLogTarget: Send {
    fn log_output(&mut self, bytes: &[u8]);
    fn log_input(&mut self, bytes: &[u8]);
    fn flush(&self, timeout: Duration) -> bool;
    fn shutdown(&mut self, timeout: Duration) -> bool;
}

impl SessionLogTarget for SessionLogSink {
    fn log_output(&mut self, bytes: &[u8]) {
        SessionLogSink::log_output(self, bytes);
    }

    fn log_input(&mut self, bytes: &[u8]) {
        SessionLogSink::log_input(self, bytes);
    }

    fn flush(&self, timeout: Duration) -> bool {
        SessionLogSink::flush(self, timeout)
    }

    fn shutdown(&mut self, timeout: Duration) -> bool {
        SessionLogSink::shutdown(self, timeout)
    }
}

impl SessionLogSink {
    /// Open the session log using the system clock and default queue capacity.
    pub fn new(
        session_id: &str,
        profile_id: &str,
        config: ResolvedSessionLog,
    ) -> Result<Self, LogError> {
        Self::with_clock(
            session_id,
            profile_id,
            config,
            Arc::new(SystemClock),
            DEFAULT_QUEUE_CAPACITY,
        )
    }

    /// Open the session log with an injected clock and queue capacity (tests).
    pub fn with_clock(
        session_id: &str,
        profile_id: &str,
        config: ResolvedSessionLog,
        clock: Arc<dyn Clock>,
        queue_capacity: usize,
    ) -> Result<Self, LogError> {
        let dir = config.resolve_dir();
        let formatter = TimestampFormatter::new(config.timezone);
        let now = clock.now();
        let date = formatter.date(now);
        let time = formatter.safe_time(now);
        let timestamp = formatter.file_stamp(now);
        let ctx = FilenameTemplateContext {
            profile_id,
            session_id,
            group: config.profile_group.as_deref(),
            date: &date,
            time: &time,
            timestamp: &timestamp,
        };
        let rendered = render_filename_template(&config.filename_template, &ctx)
            .map_err(|e| LogError::Init(format!("invalid session log filename template: {e}")))?;
        let prefix = unique_log_prefix(&dir, &rendered);
        let stats = Arc::new(WriterStats::default());
        let rolling = RollingWriter::open(
            dir,
            prefix,
            formatter,
            config.rotation,
            Arc::clone(&clock),
            Arc::clone(&stats),
            true, // archive the active file when the session closes
        )?;
        let writer = AsyncLogWriter::spawn_boxed_with_stats(
            Box::new(rolling),
            queue_capacity,
            Arc::clone(&stats),
        )?;
        Ok(Self {
            writer,
            stats,
            config,
            formatter,
            clock,
            session_id: session_id.to_string(),
            output_state: StreamState::default(),
            input_state: StreamState::default(),
        })
    }

    /// Record a chunk of session output bytes.
    pub fn log_output(&mut self, bytes: &[u8]) {
        if self.config.output {
            self.record(Stream::Output, bytes);
        }
    }

    /// Record input bytes that were sent to the session. Only active when the
    /// effective config enables `input` (default off; see module docs).
    pub fn log_input(&mut self, bytes: &[u8]) {
        if self.config.input {
            self.record(Stream::Input, bytes);
        }
    }

    pub fn config(&self) -> &ResolvedSessionLog {
        &self.config
    }

    pub fn stats_snapshot(&self) -> WriterStatsSnapshot {
        self.stats.snapshot()
    }

    /// Flush queued records, bounded by `timeout`.
    pub fn flush(&self, timeout: Duration) -> bool {
        self.writer.flush(timeout)
    }

    /// Flush remaining data and finalize/archive the log file, bounded by
    /// `timeout`. Idempotent.
    pub fn shutdown(&mut self, timeout: Duration) -> bool {
        self.flush_tail();
        self.writer.shutdown(timeout)
    }

    fn stream_state(&mut self, stream: Stream) -> &mut StreamState {
        match stream {
            Stream::Output => &mut self.output_state,
            Stream::Input => &mut self.input_state,
        }
    }

    fn record(&mut self, stream: Stream, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        match self.config.format {
            SessionLogFormat::Raw => self.writer.enqueue(bytes.to_vec()),
            SessionLogFormat::Text | SessionLogFormat::Jsonl => {
                let text = decode_chunk(&mut self.stream_state(stream).carry, bytes);
                let text = if self.config.strip_ansi {
                    self.stream_state(stream).stripper.push(&text)
                } else {
                    text
                };
                if text.is_empty() {
                    return;
                }
                let ts = if self.config.timestamps {
                    Some(self.render_timestamp())
                } else {
                    None
                };
                let (mut line, mut skip_lf) = {
                    let state = self.stream_state(stream);
                    (
                        std::mem::take(&mut state.line),
                        std::mem::replace(&mut state.skip_lf_after_cr, false),
                    )
                };
                let mut out = String::new();
                // `\r`/`\n` are ASCII and can never appear inside a UTF-8
                // multi-byte sequence, so scan bytes for terminators and copy
                // whole non-newline segments in one `push_str` instead of
                // iterating character by character on the Actor thread.
                let bytes = text.as_bytes();
                let mut i = 0;
                while i < bytes.len() {
                    if skip_lf {
                        skip_lf = false;
                        if bytes[i] == b'\n' {
                            i += 1;
                            continue;
                        }
                    }
                    let start = i;
                    while i < bytes.len() && bytes[i] != b'\r' && bytes[i] != b'\n' {
                        i += 1;
                    }
                    if i > start {
                        self.append_line_segment(
                            &mut out,
                            &mut line,
                            &text[start..i],
                            stream,
                            ts.as_deref(),
                        );
                    }
                    if i < bytes.len() {
                        let ch = bytes[i];
                        self.format_line(&mut out, stream, &line, ts.as_deref());
                        line.clear();
                        if ch == b'\r' {
                            // Swallow the LF of a CRLF pair even if it arrives
                            // in the next chunk.
                            skip_lf = true;
                        }
                        i += 1;
                    }
                }
                let state = self.stream_state(stream);
                state.line = line;
                state.skip_lf_after_cr = skip_lf;
                if !out.is_empty() {
                    self.writer.enqueue(out.into_bytes());
                }
            }
        }
    }

    fn append_line_segment(
        &self,
        out: &mut String,
        line: &mut String,
        segment: &str,
        stream: Stream,
        ts: Option<&str>,
    ) {
        let sanitize = self.config.strip_ansi
            && segment
                .bytes()
                .any(|b| (b < 0x20 && b != b'\t') || b == 0x7f);
        if !sanitize && line.len() + segment.len() < MAX_BUFFERED_LINE_BYTES {
            line.push_str(segment);
            return;
        }
        for ch in segment.chars() {
            if sanitize {
                match ch {
                    // Terminal line editing: backspace erases the previous character.
                    '\u{8}' => {
                        line.pop();
                        continue;
                    }
                    '\t' => {}
                    c if (c as u32) < 0x20 || c == '\u{7f}' => continue,
                    _ => {}
                }
            }
            line.push(ch);
            if line.len() >= MAX_BUFFERED_LINE_BYTES {
                self.format_line(out, stream, line, ts);
                line.clear();
            }
        }
    }

    fn render_timestamp(&self) -> String {
        let now = self.clock.now();
        render_timestamp_template(&self.config.timestamp_template, &self.formatter, now)
            .unwrap_or_else(|_| self.formatter.rfc3339(now))
    }

    fn format_line(&self, out: &mut String, stream: Stream, line: &str, ts: Option<&str>) {
        if self.config.skip_empty_lines
            && matches!(self.config.format, SessionLogFormat::Text | SessionLogFormat::Jsonl)
            && line.trim().is_empty()
        {
            return;
        }
        match self.config.format {
            SessionLogFormat::Text => {
                if let Some(ts) = ts {
                    out.push_str(ts);
                    out.push(' ');
                }
                out.push_str(line);
                out.push('\n');
            }
            SessionLogFormat::Jsonl => {
                // serde_json::Map's default BTreeMap ordering is
                // component < level < message < session_id < ts. Write the
                // same JSON directly to avoid allocating a Map plus 5 cloned
                // Value::Strings per line on the Actor hot path.
                out.push_str("{\"component\":");
                push_json_string(out, stream.component());
                out.push_str(",\"level\":\"info\",\"message\":");
                push_json_string(out, line);
                out.push_str(",\"session_id\":");
                push_json_string(out, &self.session_id);
                if let Some(ts) = ts {
                    out.push_str(",\"ts\":");
                    push_json_string(out, ts);
                }
                out.push_str("}\n");
            }
            SessionLogFormat::Raw => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }

    /// Emit any buffered partial line / UTF-8 tail before shutdown so a final
    /// unterminated line or partial character is not lost.
    fn flush_tail(&mut self) {
        if self.config.format == SessionLogFormat::Raw {
            return;
        }
        let ts = if self.config.timestamps {
            Some(self.render_timestamp())
        } else {
            None
        };
        for stream in [Stream::Output, Stream::Input] {
            let (mut line, carry) = {
                let state = self.stream_state(stream);
                state.skip_lf_after_cr = false;
                (std::mem::take(&mut state.line), std::mem::take(&mut state.carry))
            };
            if !carry.is_empty() {
                line.push_str(&String::from_utf8_lossy(&carry));
            }
            if line.is_empty() {
                continue;
            }
            let mut out = String::new();
            self.format_line(&mut out, stream, &line, ts.as_deref());
            self.writer.enqueue(out.into_bytes());
        }
    }
}

/// Ensure a new session log never appends to an existing active file when the
/// rendered filename template collides (e.g. a template without `{session}`).
fn unique_log_prefix(dir: &std::path::Path, stem: &str) -> String {
    if !dir.join(format!("{stem}.log")).exists() {
        return stem.to_string();
    }
    for seq in 2u32..=100_000 {
        let candidate = format!("{stem}-{seq}");
        if !dir.join(format!("{candidate}.log")).exists() {
            return candidate;
        }
    }
    stem.to_string()
}

/// Decode bytes to text while carrying an incomplete UTF-8 sequence over to
/// the next chunk; invalid sequences become U+FFFD (lossy).
fn decode_chunk(carry: &mut Vec<u8>, bytes: &[u8]) -> String {
    // Fast path: no carried bytes and valid UTF-8 -> single allocation and
    // no Vec growth/clear on the carry buffer.
    if carry.is_empty() {
        return match std::str::from_utf8(bytes) {
            Ok(s) => s.to_owned(),
            Err(e) if e.error_len().is_none() => {
                let valid = e.valid_up_to();
                carry.extend_from_slice(&bytes[valid..]);
                std::str::from_utf8(&bytes[..valid])
                    .map(str::to_owned)
                    .unwrap_or_default()
            }
            Err(_) => String::from_utf8_lossy(bytes).into_owned(),
        };
    }
    carry.extend_from_slice(bytes);
    match std::str::from_utf8(carry) {
        Ok(s) => {
            let out = s.to_owned();
            carry.clear();
            out
        }
        Err(e) if e.error_len().is_none() => {
            let valid = e.valid_up_to();
            let out = std::str::from_utf8(&carry[..valid])
                .map(str::to_owned)
                .unwrap_or_default();
            // Drain in place so the carry buffer keeps its capacity instead of
            // reallocating a fresh Vec on every split UTF-8 sequence.
            carry.drain(..valid);
            out
        }
        Err(_) => {
            let out = String::from_utf8_lossy(carry).into_owned();
            carry.clear();
            out
        }
    }
}

/// Append a JSON string literal escaping exactly the characters `serde_json`
/// escapes, without building an intermediate `String`.
fn push_json_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

impl Drop for SessionLogSink {
    fn drop(&mut self) {
        self.flush_tail();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{
        ResolvedRotation, RotationSchedule, SessionLogFormat, Timezone,
    };
    use crate::time::ManualClock;
    use chrono::{TimeZone as _, Utc};
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn fmt_utc(
        session_id: &str,
        profile_id: &str,
        format: SessionLogFormat,
        input: bool,
        output: bool,
        timestamps: bool,
        rotation: ResolvedRotation,
        clock: Arc<ManualClock>,
        queue: usize,
    ) -> (SessionLogSink, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "pt-log-sink-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        let config = ResolvedSessionLog {
            enabled: true,
            input,
            output,
            format,
            timestamps,
            timestamp_template: crate::config::DEFAULT_TIMESTAMP_TEMPLATE.to_string(),
            filename_template: crate::config::DEFAULT_FILENAME_TEMPLATE.to_string(),
            skip_empty_lines: false,
            strip_ansi: true,
            group_dirs: false,
            profile_group: None,
            dir: Some(dir.to_string_lossy().into_owned()),
            timezone: Timezone::Utc,
            rotation,
        };
        let sink = SessionLogSink::with_clock(session_id, profile_id, config, clock, queue).unwrap();
        (sink, dir)
    }

    static NEXT: AtomicUsize = AtomicUsize::new(1);

    fn rot() -> ResolvedRotation {
        ResolvedRotation {
            schedule: RotationSchedule::None,
            max_size_mb: 20,
            max_files: 10,
            max_age_days: 0,
            compress: false,
            max_duration_hours: 0,
            max_lines: 0,
        }
    }

    fn clean(dir: &std::path::Path) {
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn raw_output_preserves_exact_bytes_without_timestamp() {
        let clock = Arc::new(ManualClock::new(Utc.with_ymd_and_hms(2026, 12, 23, 13, 30, 0).unwrap()));
        let (mut sink, dir) = fmt_utc("s-1", "prof", SessionLogFormat::Raw, false, true, true, rot(), clock, 64);
        let bytes = b"\x1b[31mred\x1b[0m\r\nplain\npartial";
        sink.log_output(bytes);
        // Input disabled by default: must not be logged.
        sink.log_input(b"SECRET_INPUT");
        assert!(sink.shutdown(SESSION_CLOSE_TIMEOUT));
        let files: Vec<_> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
        assert_eq!(files.len(), 1, "{files:?}");
        let name = files[0].file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(name, "prof-s-1.2026-12-23T13-30-00.log");
        let content = fs::read(&files[0]).unwrap();
        assert_eq!(content, bytes);
        let snap = sink.stats_snapshot();
        assert_eq!(snap.dropped_records, 0);
        assert_eq!(snap.errors, 0);
        clean(&dir);
    }

    #[test]
    fn text_format_adds_timestamps_per_line_and_supports_input_toggle() {
        let clock = Arc::new(ManualClock::new(Utc.with_ymd_and_hms(2026, 12, 23, 13, 30, 0).unwrap()));
        let (mut sink, dir) = fmt_utc("s-2", "prof", SessionLogFormat::Text, true, true, true, rot(), clock, 64);
        sink.log_output("hello\r\nworld\nno-newline".as_bytes());
        sink.log_input(b"ls\r");
        assert!(sink.shutdown(SESSION_CLOSE_TIMEOUT));
        let content = fs::read_to_string(dir.join("prof-s-2.2026-12-23T13-30-00.log")).unwrap();
        assert_eq!(
            content,
            "2026-12-23T13:30:00.000Z hello\n\
             2026-12-23T13:30:00.000Z world\n\
             2026-12-23T13:30:00.000Z ls\n\
             2026-12-23T13:30:00.000Z no-newline\n"
        );
        clean(&dir);
    }

    #[test]
    fn text_format_sanitizes_backspace_and_control_chars() {
        let clock = Arc::new(ManualClock::new(Utc.with_ymd_and_hms(2026, 12, 23, 13, 30, 0).unwrap()));
        let (mut sink, dir) = fmt_utc("s-ctrl", "prof", SessionLogFormat::Text, false, true, true, rot(), clock, 64);
        sink.log_output(b"abc\x08\x08xy\x07\x1b[31mred\x1b[0m\n");
        assert!(sink.shutdown(SESSION_CLOSE_TIMEOUT));
        let content = fs::read_to_string(dir.join("prof-s-ctrl.2026-12-23T13-30-00.log")).unwrap();
        assert_eq!(content, "2026-12-23T13:30:00.000Z axyred\n");
        clean(&dir);
    }

    #[test]
    fn text_and_jsonl_strip_ansi_by_default_and_can_be_disabled() {
        let clock = Arc::new(ManualClock::new(
            Utc.with_ymd_and_hms(2026, 12, 23, 13, 30, 0).unwrap(),
        ));
        let dir = std::env::temp_dir().join(format!(
            "pt-log-sink-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        let mut config = ResolvedSessionLog {
            enabled: true,
            input: false,
            output: true,
            format: SessionLogFormat::Text,
            timestamps: false,
            timestamp_template: crate::config::DEFAULT_TIMESTAMP_TEMPLATE.to_string(),
            filename_template: crate::config::DEFAULT_FILENAME_TEMPLATE.to_string(),
            skip_empty_lines: false,
            strip_ansi: true,
            group_dirs: false,
            profile_group: None,
            dir: Some(dir.to_string_lossy().into_owned()),
            timezone: Timezone::Utc,
            rotation: rot(),
        };
        let mut sink =
            SessionLogSink::with_clock("s-ansi", "prof", config.clone(), clock.clone(), 64)
                .unwrap();
        sink.log_output(b"[31mred[0m
]0;titlenext
");
        assert!(sink.shutdown(SESSION_CLOSE_TIMEOUT));
        let content =
            fs::read_to_string(dir.join("prof-s-ansi.2026-12-23T13-30-00.log")).unwrap();
        assert_eq!(content, "red
next
");
        clean(&dir);

        // With stripping disabled the same SGR/OSC sequences remain in text.
        config.strip_ansi = false;
        let mut sink =
            SessionLogSink::with_clock("s-ansi", "prof", config, clock, 64).unwrap();
        sink.log_output(b"[31mred[0m
");
        assert!(sink.shutdown(SESSION_CLOSE_TIMEOUT));
        let content =
            fs::read_to_string(dir.join("prof-s-ansi.2026-12-23T13-30-00.log")).unwrap();
        assert!(content.contains("[31mred[0m"), "{content:?}");
        clean(&dir);
    }

    #[test]
    fn input_logging_is_off_by_default_and_respects_output_flag() {
        let clock = Arc::new(ManualClock::new(Utc.with_ymd_and_hms(2026, 12, 23, 13, 30, 0).unwrap()));
        let (mut sink, dir) = fmt_utc("s-3", "prof", SessionLogFormat::Text, false, true, true, rot(), clock, 64);
        sink.log_output(b"out\n");
        sink.log_input(b"echo SECRET\n");
        assert!(sink.shutdown(SESSION_CLOSE_TIMEOUT));
        let content = fs::read_to_string(dir.join("prof-s-3.2026-12-23T13-30-00.log")).unwrap();
        assert!(content.ends_with(" out\n"));
        assert!(!content.contains("SECRET"));
        clean(&dir);

        // output=false suppresses output records entirely; input is still recorded.
        let clock2 = Arc::new(ManualClock::new(Utc.with_ymd_and_hms(2026, 12, 23, 13, 30, 0).unwrap()));
        let (mut sink2, dir2) = fmt_utc("s-4", "prof", SessionLogFormat::Text, true, false, true, rot(), clock2, 64);
        sink2.log_output(b"out\n");
        sink2.log_input(b"in\n");
        assert!(sink2.shutdown(SESSION_CLOSE_TIMEOUT));
        let content2 = fs::read_to_string(dir2.join("prof-s-4.2026-12-23T13-30-00.log")).unwrap();
        assert!(!content2.contains("out"), "{content2:?}");
        assert!(content2.ends_with(" in\n"), "{content2:?}");
        clean(&dir2);
    }

    #[test]
    fn jsonl_format_has_required_fields() {
        let clock = Arc::new(ManualClock::new(Utc.with_ymd_and_hms(2026, 12, 23, 13, 30, 0).unwrap()));
        let (mut sink, dir) = fmt_utc("s-5", "prof", SessionLogFormat::Jsonl, true, true, true, rot(), clock, 64);
        sink.log_output(b"line \"quoted\"\n");
        sink.log_input(b"yes\n");
        assert!(sink.shutdown(SESSION_CLOSE_TIMEOUT));
        let content = fs::read_to_string(dir.join("prof-s-5.2026-12-23T13-30-00.log")).unwrap();
        let rows: Vec<serde_json::Value> = content
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["ts"], "2026-12-23T13:30:00.000Z");
        assert_eq!(rows[0]["level"], "info");
        assert_eq!(rows[0]["component"], "output");
        assert_eq!(rows[0]["session_id"], "s-5");
        assert_eq!(rows[0]["message"], "line \"quoted\"");
        assert_eq!(rows[1]["component"], "input");
        assert_eq!(rows[1]["message"], "yes");
        clean(&dir);
    }

    #[test]
    fn utf8_split_across_chunks_is_reassembled_in_text_mode() {
        let clock = Arc::new(ManualClock::new(Utc.with_ymd_and_hms(2026, 12, 23, 13, 30, 0).unwrap()));
        let (mut sink, dir) = fmt_utc("s-6", "prof", SessionLogFormat::Text, false, true, true, rot(), clock, 64);
        let full = "终端😀ok\n".as_bytes().to_vec();
        // Split at every byte boundary to exercise the carry logic.
        for chunk in full.chunks(2) {
            sink.log_output(chunk);
        }
        assert!(sink.shutdown(SESSION_CLOSE_TIMEOUT));
        let content = fs::read_to_string(dir.join("prof-s-6.2026-12-23T13-30-00.log")).unwrap();
        assert!(content.contains("终端😀ok"), "{content:?}");
        assert!(!content.contains('\u{FFFD}'), "{content:?}");
        clean(&dir);
    }

    #[test]
    fn size_rotation_and_retention_work_through_sink() {
        let clock = Arc::new(ManualClock::new(Utc.with_ymd_and_hms(2026, 12, 23, 13, 30, 0).unwrap()));
        let mut rotation = rot();
        rotation.max_size_mb = 1;
        rotation.max_files = 2;
        let (mut sink, dir) = fmt_utc("s-7", "prof", SessionLogFormat::Raw, false, true, true, rotation, clock, 4096);
        // Each batch is 100 lines (1 KiB); max_size_mb is 1 MiB, so write ~3.7 MiB
        // to force multiple rotations.
        let line = "0123456789\n";
        let batch = line.repeat(100);
        for _ in 0..3_400 {
            sink.log_output(batch.as_bytes());
        }
        assert!(sink.shutdown(Duration::from_secs(10)));
        let snap = sink.stats_snapshot();
        assert!(snap.rotations >= 3, "{snap:?}");
        assert_eq!(snap.dropped_records, 0, "{snap:?}");
        let names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}"); // max_files=2, active archived on close
        let snap = sink.stats_snapshot();
        assert_eq!(snap.errors, 0, "{snap:?}");
        clean(&dir);
    }

    #[test]
    fn custom_templates_group_dirs_and_skip_empty_lines_are_written() {
        let clock = Arc::new(ManualClock::new(
            Utc.with_ymd_and_hms(2026, 12, 23, 13, 30, 0).unwrap(),
        ));
        let dir = std::env::temp_dir().join(format!(
            "pt-log-sink-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        let config = ResolvedSessionLog {
            enabled: true,
            input: false,
            output: true,
            format: SessionLogFormat::Text,
            timestamps: true,
            timestamp_template: "{date} {time} {offset}".into(),
            filename_template: "log-{session}-{group}-{date}".into(),
            skip_empty_lines: true,
            strip_ansi: true,
            group_dirs: true,
            profile_group: Some("work/team 1".into()),
            dir: Some(dir.to_string_lossy().into_owned()),
            timezone: Timezone::Utc,
            rotation: rot(),
        };
        let mut sink =
            SessionLogSink::with_clock("s-9", "prof", config, clock, 64).unwrap();
        sink.log_output(b"hello\n\n   \nworld\n");
        assert!(sink.shutdown(SESSION_CLOSE_TIMEOUT));
        let group_dir = dir.join("work_team_1");
        let files: Vec<_> = fs::read_dir(&group_dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        assert_eq!(files.len(), 1, "{files:?}");
        let name = files[0].file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(
            name,
            "log-s-9-work_team_1-2026-12-23.2026-12-23T13-30-00.log"
        );
        let content = fs::read_to_string(&files[0]).unwrap();
        assert_eq!(
            content,
            "2026-12-23 13:30:00 Z hello\n\
             2026-12-23 13:30:00 Z world\n"
        );
        clean(&dir);
    }

    #[test]
    fn filename_collision_never_overwrites_existing_log() {
        let clock = Arc::new(ManualClock::new(
            Utc.with_ymd_and_hms(2026, 12, 23, 13, 30, 0).unwrap(),
        ));
        let dir = std::env::temp_dir().join(format!(
            "pt-log-sink-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("prof-s-dup.log"), "existing\n").unwrap();
        let config = ResolvedSessionLog {
            enabled: true,
            input: false,
            output: true,
            format: SessionLogFormat::Raw,
            timestamps: true,
            timestamp_template: crate::config::DEFAULT_TIMESTAMP_TEMPLATE.to_string(),
            filename_template: crate::config::DEFAULT_FILENAME_TEMPLATE.to_string(),
            skip_empty_lines: false,
            strip_ansi: true,
            group_dirs: false,
            profile_group: None,
            dir: Some(dir.to_string_lossy().into_owned()),
            timezone: Timezone::Utc,
            rotation: rot(),
        };
        let mut sink =
            SessionLogSink::with_clock("s-dup", "prof", config.clone(), clock.clone(), 64)
                .unwrap();
        sink.log_output(b"new\n");
        assert!(sink.shutdown(SESSION_CLOSE_TIMEOUT));
        assert_eq!(
            fs::read_to_string(dir.join("prof-s-dup.log")).unwrap(),
            "existing\n"
        );
        let files: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(files.len(), 2, "{files:?}");
        let archived = files
            .iter()
            .find(|n| n.starts_with("prof-s-dup-2."))
            .expect("collision suffix used");
        assert_eq!(
            fs::read_to_string(dir.join(archived)).unwrap(),
            "new\n"
        );
        clean(&dir);
    }

    #[test]
    fn invalid_filename_template_is_reported_as_log_error() {
        let clock = Arc::new(ManualClock::new(
            Utc.with_ymd_and_hms(2026, 12, 23, 13, 30, 0).unwrap(),
        ));
        let mut config = ResolvedSessionLog {
            enabled: true,
            input: false,
            output: true,
            format: SessionLogFormat::Raw,
            timestamps: true,
            timestamp_template: crate::config::DEFAULT_TIMESTAMP_TEMPLATE.to_string(),
            filename_template: "../{bad}-{session}".into(),
            skip_empty_lines: false,
            strip_ansi: true,
            group_dirs: false,
            profile_group: None,
            dir: Some(std::env::temp_dir().to_string_lossy().into_owned()),
            timezone: Timezone::Utc,
            rotation: rot(),
        };
        let res = SessionLogSink::with_clock("s-10", "prof", config.clone(), clock, 8);
        assert!(res.is_err());
        let tmp = tempfile::tempdir().unwrap();
        config.filename_template = "{profile}-{session}".into();
        config.dir = Some(tmp.path().to_string_lossy().into_owned());
        assert!(SessionLogSink::with_clock(
            "s-10",
            "prof",
            config,
            Arc::new(ManualClock::new(
                Utc.with_ymd_and_hms(2026, 12, 23, 13, 30, 0).unwrap(),
            )),
            8
        )
        .is_ok());
    }

    #[test]
    fn open_error_is_returned_not_panicking() {
        let clock = Arc::new(ManualClock::new(Utc.with_ymd_and_hms(2026, 12, 23, 13, 30, 0).unwrap()));
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("file");
        fs::write(&file, "x").unwrap();
        let config = ResolvedSessionLog {
            enabled: true,
            input: false,
            output: true,
            format: SessionLogFormat::Raw,
            timestamps: true,
            timestamp_template: crate::config::DEFAULT_TIMESTAMP_TEMPLATE.to_string(),
            filename_template: crate::config::DEFAULT_FILENAME_TEMPLATE.to_string(),
            skip_empty_lines: false,
            strip_ansi: true,
            group_dirs: false,
            profile_group: None,
            dir: Some(file.join("nested").to_string_lossy().into_owned()),
            timezone: Timezone::Utc,
            rotation: rot(),
        };
        let res = SessionLogSink::with_clock("s-8", "prof", config, clock, 8);
        assert!(res.is_err());
    }

    #[test]
    fn push_json_string_matches_serde_json_escaping() {
        let samples = [
            "",
            "plain",
            "quote \" backslash \\ slash /",
            "ctrl \x00 \x01 \x08 \x0c \n \r \t \x1f",
            "unicode 中 \u{1f600} \u{2028}",
        ];
        for sample in samples {
            let mut out = String::new();
            push_json_string(&mut out, sample);
            let expected = serde_json::to_string(sample).unwrap();
            assert_eq!(out, expected, "sample={sample:?}");
        }
    }

    #[test]
    fn decode_chunk_fast_path_and_carry_are_equivalent() {
        // Valid UTF-8 with no carry: no leftover carry bytes.
        let mut carry = Vec::new();
        assert_eq!(decode_chunk(&mut carry, b"hello "), "hello ");
        assert!(carry.is_empty());
        // Split multi-byte UTF-8 across chunks is carried and reassembled.
        let zh = "中".as_bytes();
        assert_eq!(decode_chunk(&mut carry, &zh[..2]), "");
        assert_eq!(carry, &zh[..2]);
        assert_eq!(decode_chunk(&mut carry, &zh[2..]), "中");
        assert!(carry.is_empty());
        // Invalid UTF-8 becomes U+FFFD and does not poison the carry.
        assert_eq!(decode_chunk(&mut carry, b"a\xffb"), "a\u{fffd}b");
        assert!(carry.is_empty());
    }
}
