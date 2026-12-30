//! Integration tests for thin-client process logging (docs/08 §1).

use std::{fs, time::Duration};

use rabby_logging::{
    init_process_logging, sanitize_prefix, ProcessLoggingOptions, PROCESS_LOG_CLI,
    PROCESS_LOG_GUI, PROCESS_LOG_MCP,
};

#[test]
fn process_logging_writes_isolated_cli_file_and_format() {
    let tmp = tempfile::tempdir().unwrap();
    let log_dir = tmp.path().join("logs");
    // Isolate from the real user data directory.
    std::env::set_var("RABBY_LOG_DIR", &log_dir);

    let logging =
        init_process_logging(ProcessLoggingOptions::new(PROCESS_LOG_CLI).with_filter("info"));
    assert!(
        logging.file_enabled(),
        "file layer must be active with a temp RABBY_LOG_DIR"
    );
    let resolved_dir = logging
        .guard()
        .and_then(|guard| guard.app_log())
        .expect("resolved app log")
        .dir
        .clone();
    assert_eq!(
        resolved_dir, log_dir,
        "RABBY_LOG_DIR must isolate test log output from the user data directory"
    );

    // Each process role uses an independent file prefix (never Core's file).
    for (role, expected) in [
        (PROCESS_LOG_CLI, "rabby-cli.log"),
        (PROCESS_LOG_GUI, "rabby-gui.log"),
        (PROCESS_LOG_MCP, "rabby-mcp.log"),
    ] {
        assert_eq!(format!("{}.log", sanitize_prefix(role)), expected);
    }

    tracing::info!(session_id = "s-1", answer = 42, "hello client log");
    tracing::debug!("filtered out");
    tracing::warn!("second line");
    assert!(logging.shutdown(Duration::from_secs(2)));

    let mut files: Vec<String> = fs::read_dir(&log_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    files.sort();
    assert_eq!(files, vec!["rabby-cli.log".to_string()]);

    let content = fs::read_to_string(log_dir.join("rabby-cli.log")).unwrap();
    let lines: Vec<&str> = content.lines().collect();
    assert_eq!(lines.len(), 2, "{content:?}");
    let mut parts = lines[0].splitn(4, ' ');
    let ts = parts.next().unwrap();
    assert!(
        ts.ends_with('Z') || ts.contains('+') || ts.contains('-'),
        "timestamp: {ts}"
    );
    assert_eq!(parts.next().unwrap(), "INFO");
    assert_eq!(parts.next().unwrap(), "process_logging");
    assert_eq!(
        parts.next().unwrap(),
        "hello client log session_id=s-1 answer=42"
    );
    assert!(lines[1].contains(" WARN process_logging second line"));
    assert!(!content.contains("filtered out"));

    // A second initialization keeps the existing subscriber and must not panic
    // or create another role's log file.
    let second = init_process_logging(ProcessLoggingOptions::new(PROCESS_LOG_GUI));
    assert!(!second.file_enabled());
    assert!(!log_dir.join("rabby-gui.log").exists());
    std::env::remove_var("RABBY_LOG_DIR");
}
