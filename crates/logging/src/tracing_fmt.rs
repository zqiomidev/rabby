//! `tracing` integration for the debug / application log (docs/08 §1-§2).
//!
//! Installs a global subscriber with:
//! - an optional stderr layer (preserving interactive/debug output), and
//! - an optional rolling-file layer writing `text` (`<ts> <LEVEL> <component> <message>`)
//!   or `jsonl` (`ts`/`level`/`component`/`session_id`/`message`) records through
//!   the non-blocking [`AsyncLogWriter`].

use std::{
    fmt,
    io,
    sync::Arc,
    time::Duration,
};

use tracing::{Event, Subscriber};
use tracing_subscriber::{
    fmt::{
        format::{FormatEvent, FormatFields, Writer as FmtWriter},
        FmtContext, MakeWriter,
    },
    layer::SubscriberExt,
    registry::LookupSpan,
    util::SubscriberInitExt,
    EnvFilter, Layer,
};

use crate::{
    async_writer::AsyncLogWriter,
    config::{AppLogFormat, LoggingConfig, ResolvedAppLog, Timezone, DEFAULT_QUEUE_CAPACITY},
    rotation::RollingWriter,
    stats::{WriterStats, WriterStatsSnapshot},
    time::{Clock, SystemClock, TimestampFormatter},
    LogError,
};

/// Timeout used when finalizing the app log writer in [`LoggingGuard`] drop.
pub const LOGGING_GUARD_TIMEOUT: Duration = Duration::from_millis(500);

/// Independent app-log file prefixes for thin-client processes (docs/08 §1).
///
/// Core owns the shared daemon log file; CLI / GUI / MCP stdio each write
/// their own `<prefix>.log` so multiple processes never race on one rolling
/// file.
pub const PROCESS_LOG_CLI: &str = "rabby-cli";
pub const PROCESS_LOG_GUI: &str = "rabby-gui";
pub const PROCESS_LOG_MCP: &str = "rabby-mcp";

/// Options for [`init_app_logging`].
#[derive(Clone)]
pub struct AppLoggingOptions {
    /// `tracing` env-filter expression (e.g. `info` or `app=debug`).
    pub filter: String,
    /// Also write tracing events to stderr.
    pub stderr: bool,
    /// Bounded queue capacity for the file writer (0 -> default).
    pub queue_capacity: usize,
    /// File prefix identifying this process (default `rabby`; e.g. `rabby`, `cli`,
    /// `gui`, `mcp-server`).
    pub app_name: String,
    /// Injectable clock (tests).
    pub clock: Option<Arc<dyn Clock>>,
}

impl Default for AppLoggingOptions {
    fn default() -> Self {
        Self {
            filter: "info".into(),
            stderr: true,
            queue_capacity: DEFAULT_QUEUE_CAPACITY,
            app_name: rabby_brand::SLUG.into(),
            clock: None,
        }
    }
}

/// Formats tracing events as log lines. `component` is the event target.
pub struct AppEventFormatter {
    format: AppLogFormat,
    formatter: TimestampFormatter,
    clock: Arc<dyn Clock>,
}

impl AppEventFormatter {
    pub fn new(format: AppLogFormat, timezone: Timezone, clock: Arc<dyn Clock>) -> Self {
        Self {
            format,
            formatter: TimestampFormatter::new(timezone),
            clock,
        }
    }
}

#[derive(Default)]
struct EventFieldVisitor {
    message: String,
    session_id: Option<String>,
    fields: Vec<(String, String)>,
}

impl EventFieldVisitor {
    fn push(&mut self, name: &str, value: String) {
        if name == "message" {
            self.message = value;
        } else if name == "session_id" {
            self.session_id = Some(value);
        } else {
            self.fields.push((name.to_string(), value));
        }
    }
}

impl tracing::field::Visit for EventFieldVisitor {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.push(field.name(), value.to_string());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn fmt::Debug) {
        self.push(field.name(), format!("{value:?}"));
    }
}

fn level_upper(level: &tracing::Level) -> &'static str {
    match *level {
        tracing::Level::TRACE => "TRACE",
        tracing::Level::DEBUG => "DEBUG",
        tracing::Level::INFO => "INFO",
        tracing::Level::WARN => "WARN",
        tracing::Level::ERROR => "ERROR",
    }
}

fn level_lower(level: &tracing::Level) -> &'static str {
    match *level {
        tracing::Level::TRACE => "trace",
        tracing::Level::DEBUG => "debug",
        tracing::Level::INFO => "info",
        tracing::Level::WARN => "warn",
        tracing::Level::ERROR => "error",
    }
}

impl<S, N> FormatEvent<S, N> for AppEventFormatter
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        _ctx: &FmtContext<'_, S, N>,
        mut writer: FmtWriter<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        let meta = event.metadata();
        let mut visitor = EventFieldVisitor::default();
        event.record(&mut visitor);
        let ts = self.formatter.rfc3339(self.clock.now());
        let component = meta.target();
        match self.format {
            AppLogFormat::Text => {
                write!(
                    &mut writer,
                    "{ts} {} {component} {}",
                    level_upper(meta.level()),
                    visitor.message
                )?;
                if let Some(sid) = &visitor.session_id {
                    write!(&mut writer, " session_id={sid}")?;
                }
                for (k, v) in &visitor.fields {
                    write!(&mut writer, " {k}={v}")?;
                }
                writeln!(&mut writer)?;
            }
            AppLogFormat::Jsonl => {
                let mut obj = serde_json::Map::new();
                obj.insert("ts".into(), serde_json::Value::String(ts));
                obj.insert(
                    "level".into(),
                    serde_json::Value::String(level_lower(meta.level()).into()),
                );
                obj.insert(
                    "component".into(),
                    serde_json::Value::String(component.to_string()),
                );
                obj.insert(
                    "session_id".into(),
                    match &visitor.session_id {
                        Some(sid) => serde_json::Value::String(sid.clone()),
                        None => serde_json::Value::Null,
                    },
                );
                obj.insert(
                    "message".into(),
                    serde_json::Value::String(visitor.message.clone()),
                );
                for (k, v) in &visitor.fields {
                    obj.entry(k.clone())
                        .or_insert_with(|| serde_json::Value::String(v.clone()));
                }
                let line = serde_json::to_string(&serde_json::Value::Object(obj))
                    .map_err(|_| fmt::Error)?;
                writeln!(&mut writer, "{line}")?;
            }
        }
        Ok(())
    }
}

/// `MakeWriter` handing out per-event buffers that enqueue into the async writer
/// when the event finishes (flush or drop).
#[derive(Clone)]
pub struct AsyncLogMakeWriter {
    writer: Arc<AsyncLogWriter>,
}

impl AsyncLogMakeWriter {
    pub fn new(writer: Arc<AsyncLogWriter>) -> Self {
        Self { writer }
    }
}

pub struct EventBufWriter {
    writer: Arc<AsyncLogWriter>,
    buf: Vec<u8>,
}

impl io::Write for EventBufWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.buf.is_empty() {
            let data = std::mem::take(&mut self.buf);
            self.writer.enqueue(data);
        }
        Ok(())
    }
}

impl Drop for EventBufWriter {
    fn drop(&mut self) {
        let _ = io::Write::flush(self);
    }
}

impl<'a> MakeWriter<'a> for AsyncLogMakeWriter {
    type Writer = EventBufWriter;

    fn make_writer(&'a self) -> Self::Writer {
        EventBufWriter {
            writer: Arc::clone(&self.writer),
            buf: Vec::with_capacity(256),
        }
    }
}

/// Keeps the app log writer alive; shutting it down (Drop or explicit
/// [`Self::shutdown`]) flushes pending records with a bounded timeout.
pub struct LoggingGuard {
    writer: Option<Arc<AsyncLogWriter>>,
    app_log: Option<ResolvedAppLog>,
}

impl LoggingGuard {
    pub fn app_log(&self) -> Option<&ResolvedAppLog> {
        self.app_log.as_ref()
    }

    pub fn app_log_enabled(&self) -> bool {
        self.writer.is_some()
    }

    pub fn stats_snapshot(&self) -> Option<WriterStatsSnapshot> {
        self.writer.as_ref().map(|w| w.stats_snapshot())
    }

    /// Flush pending log records, bounded by `timeout`.
    pub fn flush(&self, timeout: Duration) -> bool {
        self.writer
            .as_ref()
            .map(|w| w.flush(timeout))
            .unwrap_or(true)
    }

    /// Flush and stop the background writer thread, bounded by `timeout`.
    pub fn shutdown(&self, timeout: Duration) -> bool {
        self.writer
            .as_ref()
            .map(|w| w.shutdown(timeout))
            .unwrap_or(true)
    }
}

impl Drop for LoggingGuard {
    fn drop(&mut self) {
        if let Some(writer) = &self.writer {
            let _ = writer.shutdown(LOGGING_GUARD_TIMEOUT);
        }
    }
}

/// Initialize the global `tracing` subscriber from `global.logging`:
/// rolling app log file (when `logging.app.enabled`) + optional stderr layer.
///
/// Idempotence: like `tracing_subscriber::init`, this must only be called once
/// per process and returns [`LogError::Init`] if a global subscriber already
/// exists.
pub fn init_app_logging(
    cfg: &LoggingConfig,
    options: AppLoggingOptions,
) -> Result<LoggingGuard, LogError> {
    let clock: Arc<dyn Clock> = options
        .clock
        .clone()
        .unwrap_or_else(|| Arc::new(SystemClock));
    let filter_spec = if options.filter.trim().is_empty() {
        "info".to_string()
    } else {
        options.filter.clone()
    };
    let make_filter = || EnvFilter::try_new(&filter_spec).unwrap_or_else(|_| EnvFilter::new("info"));

    let resolved = cfg.resolve_app_log();
    let mut writer_handle: Option<Arc<AsyncLogWriter>> = None;
    let file_layer = if resolved.enabled {
        let formatter = TimestampFormatter::new(resolved.timezone);
        let stats = Arc::new(WriterStats::default());
        let prefix = crate::config::sanitize_prefix(&options.app_name);
        let rolling = RollingWriter::open(
            resolved.dir.clone(),
            prefix,
            formatter,
            resolved.rotation,
            Arc::clone(&clock),
            Arc::clone(&stats),
            false, // keep the active app log file open on shutdown
        )?;
        let writer = Arc::new(AsyncLogWriter::spawn_boxed_with_stats(
            Box::new(rolling),
            options.queue_capacity.max(1),
            stats,
        )?);
        let layer = tracing_subscriber::fmt::layer()
            .with_writer(AsyncLogMakeWriter::new(Arc::clone(&writer)))
            .with_ansi(false)
            .event_format(AppEventFormatter::new(
                resolved.format,
                resolved.timezone,
                Arc::clone(&clock),
            ))
            .with_filter(make_filter());
        writer_handle = Some(writer);
        Some(layer)
    } else {
        None
    };

    let stderr_layer = if options.stderr {
        Some(
            tracing_subscriber::fmt::layer()
                .with_writer(io::stderr)
                .with_ansi(false)
                .with_filter(make_filter()),
        )
    } else {
        None
    };

    tracing_subscriber::registry()
        .with(stderr_layer)
        .with(file_layer)
        .try_init()
        .map_err(|e| LogError::Init(e.to_string()))?;

    Ok(LoggingGuard {
        writer: writer_handle,
        app_log: Some(resolved),
    })
}

/// Options for [`init_process_logging`].
#[derive(Clone, Debug)]
pub struct ProcessLoggingOptions {
    /// Independent per-process log file prefix (e.g. `rabby-cli`).
    pub app_name: String,
    /// Explicit `tracing` filter; empty/`None` uses `RUST_LOG`, then `info`.
    pub filter: Option<String>,
    /// Mirror tracing events to stderr (default `true`).
    pub stderr: bool,
}

impl ProcessLoggingOptions {
    pub fn new(app_name: impl Into<String>) -> Self {
        Self {
            app_name: app_name.into(),
            filter: None,
            stderr: true,
        }
    }

    pub fn with_filter(mut self, filter: impl Into<String>) -> Self {
        self.filter = Some(filter.into());
        self
    }
}

/// Handle for thin-client process logging installed by
/// [`init_process_logging`].
pub struct ProcessLogging {
    guard: Option<LoggingGuard>,
}

impl ProcessLogging {
    /// Whether the independent rolling file layer is active.
    pub fn file_enabled(&self) -> bool {
        self.guard
            .as_ref()
            .is_some_and(|guard| guard.app_log_enabled())
    }

    pub fn guard(&self) -> Option<&LoggingGuard> {
        self.guard.as_ref()
    }

    /// Flush pending file records, bounded by `timeout`.
    pub fn flush(&self, timeout: Duration) -> bool {
        self.guard
            .as_ref()
            .map(|guard| guard.flush(timeout))
            .unwrap_or(true)
    }

    /// Flush and stop the background writer, bounded by `timeout`. Call before
    /// `std::process::exit` (which skips destructors).
    pub fn shutdown(&self, timeout: Duration) -> bool {
        self.guard
            .as_ref()
            .map(|guard| guard.shutdown(timeout))
            .unwrap_or(true)
    }

    /// Flush pending records (bounded) then terminate the process.
    pub fn exit(&self, code: i32) -> ! {
        self.shutdown(Duration::from_millis(500));
        std::process::exit(code)
    }
}

/// Install the global `tracing` subscriber for a thin-client process (CLI /
/// GUI / MCP stdio; docs/08 §1).
///
/// Events are formatted with the default app-log policy (`<timestamp> <LEVEL>
/// <component> <message>`, text, 5 × 1 MiB fixed rotation), mirrored to stderr
/// and written to an independent rolling file `<log-dir>/<app_name>.log` under
/// the default directory resolution (`RABBY_LOG_DIR`, else `<data-root>/logs`).
/// Client processes never load `global.yaml` and never share Core's rolling
/// file, so concurrent processes do not race on rotation.
///
/// Best-effort and non-panicking: when the log file cannot be opened/written
/// (invalid path/permissions) logging degrades to stderr only; when a global
/// subscriber is already installed it is kept and the returned handle is
/// inactive.
pub fn init_process_logging(options: ProcessLoggingOptions) -> ProcessLogging {
    if tracing::dispatcher::has_been_set() {
        return ProcessLogging { guard: None };
    }
    let filter = options
        .filter
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            std::env::var("RUST_LOG")
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
        .unwrap_or_else(|| "info".to_string());
    let cfg = LoggingConfig::default();
    let app_options = |stderr: bool| AppLoggingOptions {
        filter: filter.clone(),
        stderr,
        queue_capacity: DEFAULT_QUEUE_CAPACITY,
        app_name: options.app_name.clone(),
        clock: None,
    };
    match init_app_logging(&cfg, app_options(options.stderr)) {
        Ok(guard) => ProcessLogging { guard: Some(guard) },
        Err(LogError::Io(_)) => {
            // Log file setup failed (permissions/path): degrade to stderr so a
            // bad log location never blocks client startup.
            let mut fallback = cfg;
            fallback.app.enabled = false;
            let guard = init_app_logging(&fallback, app_options(true)).ok();
            ProcessLogging { guard }
        }
        // A global subscriber appeared concurrently or initialization failed;
        // keep whatever subscriber is active instead of panicking.
        Err(LogError::Init(_)) => ProcessLogging { guard: None },
    }
}
