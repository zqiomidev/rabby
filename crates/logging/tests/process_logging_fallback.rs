//! Thin-client logging must never block startup when the log path is invalid
//! (docs/08 §1): degrade to stderr-only and keep re-initialization harmless.

use std::{fs, time::Duration};

use rabby_logging::{
    init_process_logging, ProcessLoggingOptions, PROCESS_LOG_GUI, PROCESS_LOG_MCP,
};

#[test]
fn process_logging_degrades_to_stderr_when_log_file_cannot_open_and_ignores_reinit() {
    let tmp = tempfile::tempdir().unwrap();
    // RABBY_LOG_DIR pointing at a regular file makes directory creation fail.
    let blocker = tmp.path().join("not-a-directory");
    fs::write(&blocker, b"x").unwrap();
    std::env::set_var("RABBY_LOG_DIR", &blocker);

    let logging =
        init_process_logging(ProcessLoggingOptions::new(PROCESS_LOG_GUI).with_filter("info"));
    assert!(
        !logging.file_enabled(),
        "unwritable log directory must degrade to stderr-only logging"
    );
    tracing::warn!("stderr fallback line");
    assert!(logging.flush(Duration::from_secs(1)));

    // Re-initialization in the same process keeps the stderr subscriber and
    // never panics or tries to write another file.
    let second = init_process_logging(ProcessLoggingOptions::new(PROCESS_LOG_MCP));
    assert!(!second.file_enabled());
    assert!(logging.shutdown(Duration::from_secs(1)));
    assert!(!blocker.join("rabby-mcp.log").exists());
    std::env::remove_var("RABBY_LOG_DIR");
}
