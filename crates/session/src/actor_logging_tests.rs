//! Terminal Actor + session log sink integration tests (docs/08 §1-§4).

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use rabby_logging::{
    ManualClock, ResolvedRotation, ResolvedSessionLog, RotationSchedule, SessionLogFormat,
    SessionLogSink, SessionLogTarget, Timezone,
};
use rabby_protocol::ConnectionType;

use crate::{
    actor::{spawn_actor_with_options_and_log, MockIo},
    supervisor::SessionSupervisor,
};

/// 2026-12-23T13:30:00Z
const TEST_EPOCH_SECS: i64 = 1_798_032_600;

fn clock() -> Arc<ManualClock> {
    Arc::new(ManualClock::from_unix_seconds(TEST_EPOCH_SECS))
}

fn rot(max_size_mb: u64, max_files: u32) -> ResolvedRotation {
    ResolvedRotation {
        schedule: RotationSchedule::None,
        max_size_mb,
        max_files,
        max_age_days: 0,
        compress: false,
        max_duration_hours: 0,
        max_lines: 0,
    }
}

fn cfg(
    dir: &Path,
    format: SessionLogFormat,
    input: bool,
    output: bool,
    rotation: ResolvedRotation,
) -> ResolvedSessionLog {
    ResolvedSessionLog {
        enabled: true,
        input,
        output,
        format,
        timestamps: true,
        timestamp_template: rabby_logging::DEFAULT_TIMESTAMP_TEMPLATE.to_string(),
        filename_template: rabby_logging::DEFAULT_FILENAME_TEMPLATE.to_string(),
        skip_empty_lines: false,
        strip_ansi: true,
        group_dirs: false,
        profile_group: None,
        dir: Some(dir.to_string_lossy().into_owned()),
        timezone: Timezone::Utc,
        rotation,
    }
}

fn list_files(dir: &Path) -> Vec<PathBuf> {
    match fs::read_dir(dir) {
        Ok(rd) => {
            let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            v.sort();
            v
        }
        Err(_) => Vec::new(),
    }
}

fn snapshot_text(snap: &rabby_protocol::TerminalSnapshot) -> String {
    snap.lines
        .iter()
        .map(rabby_terminal_model::line_text)
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn actor_logs_raw_output_and_archives_on_close() {
    let tmp = tempfile::tempdir().unwrap();
    let clock = clock();
    let sink = SessionLogSink::with_clock(
        "s-1",
        "prof",
        cfg(tmp.path(), SessionLogFormat::Raw, false, true, rot(20, 10)),
        clock,
        64,
    )
    .unwrap();
    let handle = spawn_actor_with_options_and_log(
        "s-1".into(),
        1,
        Box::new(MockIo::new(vec![b"line1\r\n".to_vec(), b"line2\r\n".to_vec()])),
        80,
        24,
        16,
        5,
        Some(Box::new(sink) as Box<dyn SessionLogTarget>),
    );
    let snap = handle.snapshot().await.unwrap();
    let text = snapshot_text(&snap);
    assert!(text.contains("line1") && text.contains("line2"), "{text}");
    // Input is disabled by default; must not be logged.
    handle.input(b"SECRET\r".to_vec()).await.unwrap();
    handle.close().await.unwrap();

    let files = list_files(tmp.path());
    assert_eq!(files.len(), 1, "{files:?}");
    assert_eq!(
        files[0].file_name().unwrap().to_string_lossy(),
        "prof-s-1.2026-12-23T13-30-00.log"
    );
    assert_eq!(fs::read(&files[0]).unwrap(), b"line1\r\nline2\r\n");
}

#[tokio::test]
async fn actor_text_log_has_timestamps_and_respects_input_toggle() {
    // input = true
    let tmp = tempfile::tempdir().unwrap();
    let sink = SessionLogSink::with_clock(
        "s-2",
        "prof",
        cfg(tmp.path(), SessionLogFormat::Text, true, true, rot(20, 10)),
        clock(),
        64,
    )
    .unwrap();
    let handle = spawn_actor_with_options_and_log(
        "s-2".into(),
        1,
        Box::new(MockIo::new(vec![b"hello\r\nworld\n".to_vec()])),
        80,
        24,
        16,
        5,
        Some(Box::new(sink) as Box<dyn SessionLogTarget>),
    );
    // Ensure output is fully ingested before sending input (deterministic order).
    let _ = handle.snapshot().await.unwrap();
    handle.input(b"ls\r".to_vec()).await.unwrap();
    handle.close().await.unwrap();
    let files = list_files(tmp.path());
    assert_eq!(files.len(), 1, "{files:?}");
    let content = fs::read_to_string(&files[0]).unwrap();
    assert_eq!(
        content,
        "2026-12-23T13:30:00.000Z INFO output hello\n\
         2026-12-23T13:30:00.000Z INFO output world\n\
         2026-12-23T13:30:00.000Z INFO input ls\n"
    );

    // input = false
    let tmp2 = tempfile::tempdir().unwrap();
    let sink2 = SessionLogSink::with_clock(
        "s-3",
        "prof",
        cfg(tmp2.path(), SessionLogFormat::Text, false, true, rot(20, 10)),
        clock(),
        64,
    )
    .unwrap();
    let handle2 = spawn_actor_with_options_and_log(
        "s-3".into(),
        1,
        Box::new(MockIo::new(vec![b"out\n".to_vec()])),
        80,
        24,
        16,
        5,
        Some(Box::new(sink2) as Box<dyn SessionLogTarget>),
    );
    let _ = handle2.snapshot().await.unwrap();
    handle2.input(b"TOPSECRET\r".to_vec()).await.unwrap();
    handle2.close().await.unwrap();
    let files2 = list_files(tmp2.path());
    assert_eq!(files2.len(), 1, "{files2:?}");
    let content2 = fs::read_to_string(&files2[0]).unwrap();
    assert!(content2.contains("INFO output out"), "{content2}");
    assert!(!content2.contains("TOPSECRET"), "{content2}");
}

#[tokio::test]
async fn actor_jsonl_log_has_required_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let sink = SessionLogSink::with_clock(
        "s-4",
        "prof",
        cfg(tmp.path(), SessionLogFormat::Jsonl, false, true, rot(20, 10)),
        clock(),
        64,
    )
    .unwrap();
    let handle = spawn_actor_with_options_and_log(
        "s-4".into(),
        1,
        Box::new(MockIo::new(vec![b"line \"x\"\n".to_vec()])),
        80,
        24,
        16,
        5,
        Some(Box::new(sink) as Box<dyn SessionLogTarget>),
    );
    let _ = handle.snapshot().await.unwrap();
    handle.close().await.unwrap();
    let files = list_files(tmp.path());
    assert_eq!(files.len(), 1, "{files:?}");
    let content = fs::read_to_string(&files[0]).unwrap();
    let row: serde_json::Value = serde_json::from_str(content.trim()).unwrap();
    assert_eq!(row["ts"], "2026-12-23T13:30:00.000Z");
    assert_eq!(row["level"], "info");
    assert_eq!(row["component"], "output");
    assert_eq!(row["session_id"], "s-4");
    assert_eq!(row["message"], "line \"x\"");
}

#[tokio::test]
async fn actor_raw_log_rotates_on_size_and_finalizes_on_close() {
    let tmp = tempfile::tempdir().unwrap();
    let sink = SessionLogSink::with_clock(
        "s-size",
        "prof",
        cfg(tmp.path(), SessionLogFormat::Raw, false, true, rot(1, 5)),
        clock(),
        64,
    )
    .unwrap();
    let payload = "0123456789\n".repeat(200_000); // 2,200,000 bytes (~2.1 MiB)
    let handle = spawn_actor_with_options_and_log(
        "s-size".into(),
        1,
        Box::new(MockIo::new(vec![payload.as_bytes().to_vec()])),
        80,
        24,
        16,
        5,
        Some(Box::new(sink) as Box<dyn SessionLogTarget>),
    );
    let _ = handle.snapshot().await.unwrap();
    handle.close().await.unwrap();

    let files = list_files(tmp.path());
    assert!(files.len() >= 3, "expected size rotation archives: {files:?}");
    let mut total_bytes = 0usize;
    let mut total_lines = 0usize;
    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("prof-s-size.2026-12-23T13-30-00"), "{name}");
        assert!(name.ends_with(".log"), "{name}");
        let bytes = fs::read(f).unwrap();
        assert!(bytes.len() <= 1024 * 1024, "{name} exceeded 1 MiB: {}", bytes.len());
        total_bytes += bytes.len();
        let text = String::from_utf8(bytes).unwrap();
        for line in text.lines() {
            assert_eq!(line, "0123456789");
            total_lines += 1;
        }
    }
    assert_eq!(total_bytes, payload.len());
    assert_eq!(total_lines, 200_000);
}

#[tokio::test]
async fn actor_flushes_and_archives_on_eof() {
    let tmp = tempfile::tempdir().unwrap();
    let sink = SessionLogSink::with_clock(
        "s-eof",
        "prof",
        cfg(tmp.path(), SessionLogFormat::Raw, false, true, rot(20, 10)),
        clock(),
        64,
    )
    .unwrap();
    let _handle = spawn_actor_with_options_and_log(
        "s-eof".into(),
        1,
        Box::new(MockIo::new(vec![b"bye\r\n".to_vec()]).with_eof()),
        80,
        24,
        16,
        5,
        Some(Box::new(sink) as Box<dyn SessionLogTarget>),
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        // Ignore the empty active file that exists while the session is open;
        // wait for the archived file finalized on EOF.
        let archived: Vec<PathBuf> = list_files(tmp.path())
            .into_iter()
            .filter(|f| f.file_name().unwrap().to_string_lossy().contains(".2026-"))
            .collect();
        if let Some(f) = archived.first() {
            let content = fs::read(f).unwrap();
            assert_eq!(content, b"bye\r\n");
            assert_eq!(
                f.file_name().unwrap().to_string_lossy(),
                "prof-s-eof.2026-12-23T13-30-00.log"
            );
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "session log was not flushed/archived on EOF: {:?}",
            list_files(tmp.path())
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn logging_failure_does_not_prevent_session_or_affect_seq_snapshot() {
    let sup = SessionSupervisor::new();
    // Invalid log directory: a regular file used as a parent directory.
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("not-a-dir");
    fs::write(&file, "x").unwrap();
    let bad_cfg = ResolvedSessionLog {
        enabled: true,
        input: false,
        output: true,
        format: SessionLogFormat::Raw,
        timestamps: true,
        timestamp_template: rabby_logging::DEFAULT_TIMESTAMP_TEMPLATE.to_string(),
        filename_template: rabby_logging::DEFAULT_FILENAME_TEMPLATE.to_string(),
        skip_empty_lines: false,
        strip_ansi: true,
        group_dirs: false,
        profile_group: None,
        dir: Some(file.join("nested").to_string_lossy().into_owned()),
        timezone: Timezone::Utc,
        rotation: rot(20, 10),
    };
    let info = sup
        .create_with_logging(
            "prof",
            ConnectionType::Local,
            1,
            || Ok(Box::new(MockIo::new(vec![b"one\r\n".to_vec(), b"two\r\n".to_vec()]))),
            80,
            24,
            None,
            Some(Box::new(move |sid: &str, profile_id: &str| {
                SessionLogSink::new(sid, profile_id, bad_cfg.clone())
                    .map(|sink| Box::new(sink) as Box<dyn SessionLogTarget>)
                    .map_err(|e| e.to_string())
            })),
        )
        .expect("session must open even when the log cannot be opened");
    let id = info.id.clone();
    let snap = sup.snapshot(&id).await.unwrap();
    let text = snapshot_text(&snap);
    assert!(text.contains("one") && text.contains("two"), "{text}");
    assert!(snap.seq >= 1);
    // Input and deltas still work normally with logging failed.
    sup.input(&id, &rabby_protocol::Target::Session(id.clone()), b"echo ok\r".to_vec(), rabby_protocol::ClientSource::Cli)
        .await
        .unwrap();
    let snap2 = sup.snapshot(&id).await.unwrap();
    assert!(snap2.seq >= snap.seq);
    sup.close(&id).await.unwrap();
    assert_eq!(sup.session_count(), 0);

    // Disabled/no-opener creates no log files at all (Core only supplies an
    // opener when the resolved config is enabled and the logging plugin is on).
    let dir = tempfile::tempdir().unwrap();
    let info = sup
        .create_with_logging(
            "prof",
            ConnectionType::Local,
            1,
            || Ok(Box::new(MockIo::new(vec![b"hidden\r\n".to_vec()]))),
            80,
            24,
            None,
            None,
        )
        .unwrap();
    let _ = sup.snapshot(&info.id).await.unwrap();
    sup.close(&info.id).await.unwrap();
    assert!(list_files(dir.path()).is_empty(), "{:?}", list_files(dir.path()));
}
