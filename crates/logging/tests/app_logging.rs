//! Integration tests for tracing → rolling file output.

use std::{
    fs,
    io::Write as _,
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::{TimeZone as _, Utc};
use dotterm_logging::{
    init_app_logging, AppEventFormatter, AppLogFormat, AppLoggingOptions, LoggingConfig,
    ManualClock, Timezone,
};
use tracing_subscriber::{fmt, layer::SubscriberExt};

#[derive(Clone)]
struct SharedWriter(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn init_app_logging_writes_text_file_and_respects_level_filter() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("logs");
    let cfg: LoggingConfig = serde_json::from_value(serde_json::json!({
        "level": "info",
        "timezone": "utc",
        "app": {
            "enabled": true,
            "dir": dir.to_string_lossy(),
            "format": "text",
            "rotation": {"schedule": "none", "max_size_mb": 5, "max_files": 3, "max_age_days": 0, "compress": false}
        }
    }))
    .unwrap();
    let guard = init_app_logging(
        &cfg,
        AppLoggingOptions {
            filter: "info".into(),
            stderr: false,
            queue_capacity: 256,
            app_name: "core".into(),
            clock: None,
        },
    )
    .expect("global subscriber init");
    assert!(guard.app_log_enabled());
    tracing::info!(session_id = "s-1", answer = 42, "hello file");
    tracing::debug!("filtered out");
    tracing::warn!("second line");
    assert!(guard.flush(Duration::from_secs(2)));
    assert!(guard.shutdown(Duration::from_secs(2)));
    let content = fs::read_to_string(dir.join("core.log")).unwrap();
    let lines: Vec<&str> = content.lines().collect();
    assert_eq!(lines.len(), 2, "{content:?}");
    // `<timestamp> <LEVEL> <component> <message> [fields...]`
    let first = lines[0];
    let mut parts = first.splitn(4, ' ');
    let ts = parts.next().unwrap();
    assert!(ts.ends_with('Z') && ts.contains('T') && ts.contains('.'), "timestamp: {ts}");
    assert_eq!(parts.next().unwrap(), "INFO");
    assert_eq!(parts.next().unwrap(), "app_logging");
    assert_eq!(parts.next().unwrap(), "hello file session_id=s-1 answer=42");
    assert!(lines[1].contains(" WARN app_logging second line"));
    assert!(!content.contains("filtered out"));
    let snap = guard.stats_snapshot().unwrap();
    assert_eq!(snap.records_written, 2);
    assert_eq!(snap.errors, 0);
    assert_eq!(snap.dropped_records, 0);
}

#[test]
fn jsonl_formatter_emits_required_fields() {
    let clock = Arc::new(ManualClock::new(
        Utc.with_ymd_and_hms(2026, 12, 23, 13, 30, 0).unwrap(),
    ));
    let buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let writer_buf = Arc::clone(&buf);
    let subscriber = tracing_subscriber::registry().with(
        fmt::layer()
            .with_ansi(false)
            .with_writer(move || SharedWriter(Arc::clone(&writer_buf)))
            .event_format(AppEventFormatter::new(
                AppLogFormat::Jsonl,
                Timezone::Utc,
                clock.clone(),
            )),
    );
    tracing::subscriber::with_default(subscriber, || {
        tracing::info!(session_id = "s-9", byte_len = 12, "session.input audit");
        tracing::warn!("plain warning");
    });
    let raw = String::from_utf8(buf.lock().unwrap().clone()).unwrap();
    let rows: Vec<serde_json::Value> = raw.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(rows.len(), 2, "{raw}");
    assert_eq!(rows[0]["ts"], "2026-12-23T13:30:00.000Z");
    assert_eq!(rows[0]["level"], "info");
    assert_eq!(rows[0]["component"], "app_logging");
    assert_eq!(rows[0]["session_id"], "s-9");
    assert_eq!(rows[0]["message"], "session.input audit");
    assert_eq!(rows[0]["byte_len"], "12");
    assert_eq!(rows[1]["level"], "warn");
    assert_eq!(rows[1]["session_id"], serde_json::Value::Null);
    assert_eq!(rows[1]["message"], "plain warning");
    let _ = std::io::sink().flush();
}
