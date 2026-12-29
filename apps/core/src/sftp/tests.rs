//! Unit tests for Core SFTP manager error paths, lifecycle cleanup and path safety.

use tokio::sync::broadcast;

use super::{model::*, SftpManager};

#[tokio::test]
async fn missing_session_returns_stable_unavailable_error() {
    let dir = tempfile::tempdir().unwrap();
    let (tx, _rx) = broadcast::channel(64);
    let manager = SftpManager::with_staging_root(tx, dir.path().to_path_buf());

    let err = manager
        .list("s-999", "/home")
        .await
        .expect_err("missing session must fail");
    assert_eq!(err.code, "sftp_unavailable");
    assert!(!err.message.contains("secret"));
    assert_eq!(manager.active_transfers("s-999").len(), 0);
    assert!(manager.cancel("s-999", "t-1").is_err());
    manager.close_session("s-999").await;
    manager.close_session("s-999").await;
}

#[tokio::test]
async fn close_session_clears_staging_directory() {
    let dir = tempfile::tempdir().unwrap();
    let (tx, _rx) = broadcast::channel(64);
    let manager = SftpManager::with_staging_root(tx, dir.path().to_path_buf());
    let staging = dir.path().join(format!("s-{}", path_hash("s-7")));
    tokio::fs::create_dir_all(&staging).await.unwrap();
    tokio::fs::write(staging.join("a.txt"), b"data").await.unwrap();

    manager.close_session("s-7").await;
    assert!(!staging.exists(), "staging directory must be removed on session close");
}
