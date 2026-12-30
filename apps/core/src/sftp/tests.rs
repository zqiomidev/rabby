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
async fn unsupported_cache_returns_stable_error_and_resets_on_close() {
    let dir = tempfile::tempdir().unwrap();
    let (tx, _rx) = broadcast::channel(64);
    let manager = SftpManager::with_staging_root(tx, dir.path().to_path_buf());
    let message = "SFTP is not supported by host:22; use `rabby scp` instead";
    manager.mark_unsupported_for_test("s-unsupported", message);

    let open = manager.open("s-unsupported", &dummy_spec(), &rabby_secrets::SecretResolver::default()).await;
    let err = open.expect_err("negative cache must short-circuit open");
    assert_eq!(err.code, "sftp_unsupported");
    assert!(err.message.contains("rabby scp"));

    let list = manager.list("s-unsupported", "/").await.unwrap_err();
    assert_eq!(list.code, "sftp_unsupported");
    assert_eq!(list.message, message);

    // Reconnect / close clears the cache so a later open retries the server.
    manager.close_session("s-unsupported").await;
    let after = manager.list("s-unsupported", "/").await.unwrap_err();
    assert_eq!(after.code, "sftp_unavailable");
}

fn dummy_spec() -> rabby_adapter_ssh::SshSpawnSpec {
    let yaml = "schema_version: 1\nid: ssh-dummy\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  port: 22\n  username: dev\n  auth:\n    method: agent\n  known_hosts:\n    policy: accept-new\n";
    let parsed = rabby_profile::parse::parse(yaml, rabby_profile::Format::Yaml, "ssh-dummy.yaml").unwrap();
    let profile = rabby_profile::from_value(parsed.value).unwrap();
    rabby_adapter_ssh::SshSpawnSpec::from_profile(&profile, 80, 24).unwrap()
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
