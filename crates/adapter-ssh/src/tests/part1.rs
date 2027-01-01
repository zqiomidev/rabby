use super::*;


#[tokio::test]
async fn handler_enforces_policies() {
    let dir = tempfile::tempdir().unwrap();

    // strict: accepted only when the key matches.
    let matches = format!("example.com {}\n", key_a_text());
    let path = dir.path().join("known_match");
    let mut h = handler(KnownHostsPolicy::Strict, path.clone(), &matches);
    assert!(h
        .check_server_key(&PublicKeyOrCertificate::from(key_a()))
        .await
        .unwrap());
    let mut h = handler(KnownHostsPolicy::Strict, path.clone(), &matches);
    let err = h
        .check_server_key(&PublicKeyOrCertificate::from(key_b()))
        .await
        .unwrap_err();
    assert_eq!(AdapterError::from(err).code(), "ssh_host_key_mismatch");

    // strict: unknown host is rejected.
    let mut h = handler(KnownHostsPolicy::Strict, path, &format!("other.com {}\n", key_a_text()));
    let err = h
        .check_server_key(&PublicKeyOrCertificate::from(key_a()))
        .await
        .unwrap_err();
    assert_eq!(AdapterError::from(err).code(), "ssh_host_key_unknown");

    // accept-new: unknown key is learned, then a change is rejected.
    let path = dir.path().join("known_learn");
    let mut h = handler(KnownHostsPolicy::AcceptNew, path.clone(), "");
    assert!(h
        .check_server_key(&PublicKeyOrCertificate::from(key_a()))
        .await
        .unwrap());
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text, format!("example.com {}\n", key_a_text()));
    let entries = known_hosts::load(&path).unwrap();
    let mut h = ClientHandler {
        host: "example.com".into(),
        port: 22,
        known_hosts_path: path,
        policy: KnownHostsPolicy::AcceptNew,
        entries,
        remote_forwards: Arc::new(Mutex::new(HashMap::new())),
        agent_forward: false,
        x11: None,
        progress: None,
    };
    assert!(h
        .check_server_key(&PublicKeyOrCertificate::from(key_a()))
        .await
        .unwrap());
    let err = h
        .check_server_key(&PublicKeyOrCertificate::from(key_b()))
        .await
        .unwrap_err();
    assert_eq!(AdapterError::from(err).code(), "ssh_host_key_mismatch");

    // ask: unknown key is never trusted automatically.
    let path = dir.path().join("known_ask");
    let mut h = handler(KnownHostsPolicy::Ask, path.clone(), "");
    let err = h
        .check_server_key(&PublicKeyOrCertificate::from(key_a()))
        .await
        .unwrap_err();
    assert_eq!(AdapterError::from(err).code(), "ssh_host_key_confirmation_required");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "", "ask policy must not write known_hosts");

    // @revoked: rejected even under accept-new.
    let path = dir.path().join("known_revoked");
    let mut h = handler(
        KnownHostsPolicy::AcceptNew,
        path,
        &format!("@revoked * {}\n", key_a_text()),
    );
    let err = h
        .check_server_key(&PublicKeyOrCertificate::from(key_a()))
        .await
        .unwrap_err();
    assert_eq!(AdapterError::from(err).code(), "ssh_host_key_revoked");
}


#[tokio::test]
async fn corrupt_known_hosts_file_fails_before_connecting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("known_hosts");
    std::fs::write(&path, "# comment\ngarbage_line_without_key_fields\n").unwrap();
    let profile = ssh_profile(&format!(
        "  auth:\n    method: agent\n  known_hosts:\n    policy: strict\n    path: '{}'\n",
        path.display()
    ));
    let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    let err = match SshAdapter::connect(&spec).await {
        Ok(_) => panic!("expected known_hosts error"),
        Err(e) => e,
    };
    assert_eq!(err.code(), "ssh_known_hosts_error");
}


#[tokio::test]
async fn missing_keychain_secret_fails_before_connecting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("known_hosts");
    std::fs::write(&path, "").unwrap();
    let profile = ssh_profile(&format!(
        "  auth:\n    method: password\n    password_secret: secret://ssh/pt-test-missing/password\n  known_hosts:\n    policy: accept-new\n    path: '{}'\n",
        path.display()
    ));
    let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    let err = match SshAdapter::connect(&spec).await {
        Ok(_) => panic!("expected secret error"),
        Err(e) => e,
    };
    assert_eq!(err.code(), "ssh_secret_error");
    assert!(!err.to_string().contains("password_secret"));
}


#[tokio::test]
async fn encrypted_private_key_passphrase_handling() {
    const ENCRYPTED_ED25519: &str = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAACmFlczI1Ni1jYmMAAAAGYmNyeXB0AAAAGAAAABDLGyfA39\nJ2FcJygtYqi5ISAAAAEAAAAAEAAAAzAAAAC3NzaC1lZDI1NTE5AAAAIN+Wjn4+4Fcvl2Jl\nKpggT+wCRxpSvtqqpVrQrKN1/A22AAAAkOHDLnYZvYS6H9Q3S3Nk4ri3R2jAZlQlBbUos5\nFkHpYgNw65KCWCTXtP7ye2czMC3zjn2r98pJLobsLYQgRiHIv/CUdAdsqbvMPECB+wl/UQ\ne+JpiSq66Z6GIt0801skPh20jxOO3F52SoX1IeO5D5PXfZrfSZlw6S8c7bwyp2FHxDewRx\n7/wNsnDM0T7nLv/Q==\n-----END OPENSSH PRIVATE KEY-----\n";
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("id_encrypted");
    std::fs::write(&key_path, ENCRYPTED_ED25519).unwrap();

    // No passphrase configured: explicit "encrypted" error, no network access.
    let profile = ssh_profile(&format!(
        "  auth:\n    method: private_key\n    private_keys:\n      - '{}'\n  known_hosts:\n    policy: accept-new\n    path: '{}'\n",
        key_path.display(),
        dir.path().join("known_hosts").display()
    ));
    let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    let err = match SshAdapter::connect(&spec).await {
        Ok(_) => panic!("expected passphrase error"),
        Err(e) => e,
    };
    assert_eq!(err.code(), "ssh_config_error");
    assert!(err.to_string().contains("encrypted"));

    // Helper-level checks for the passphrase paths used by resolve_auth.
    assert!(load_private_key(&key_path, None).is_err());
    let wrong = load_private_key(&key_path, Some("wrong-passphrase-xyz")).unwrap_err();
    assert_eq!(wrong.code(), "ssh_config_error");
    assert!(!wrong.to_string().contains("wrong-passphrase-xyz"));
    assert!(load_private_key(&key_path, Some("blabla")).is_ok());
}


#[tokio::test]
async fn refused_or_non_ssh_endpoint_maps_to_connect_failed() {
    // Local TCP listener that is not an SSH server: handshake fails fast.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            use tokio::io::AsyncWriteExt;
            let _ = socket.write_all(b"NOT-SSH\r\n").await;
            let _ = socket.shutdown().await;
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let known = dir.path().join("known_hosts");
    std::fs::write(&known, "").unwrap();
    let yaml = format!(
        "schema_version: 1\nid: ssh-test\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  port: {}\n  username: dev\n  connect_timeout_seconds: 5\n  auth:\n    method: agent\n  known_hosts:\n    policy: strict\n    path: '{}'\n",
        addr.port(),
        known.display()
    );
    let parsed = rabby_profile::parse::parse(&yaml, rabby_profile::Format::Yaml, "ssh-test.yaml").unwrap();
    let profile = rabby_profile::from_value(parsed.value).unwrap();
    let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    let err = match SshAdapter::connect(&spec).await {
        Ok(_) => panic!("expected connect error"),
        Err(e) => e,
    };
    assert_eq!(err.code(), "ssh_connect_failed");
    assert!(err.to_string().contains(&addr.port().to_string()));
    let _ = server.await;
}


#[tokio::test]
async fn connect_to_closed_port_reports_connect_failed_with_host_and_port() {
    // Bind and drop a listener to obtain a local port that refuses connections.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let dir = tempfile::tempdir().unwrap();
    let known = dir.path().join("known_hosts");
    std::fs::write(&known, "").unwrap();
    let yaml = format!(
        "schema_version: 1\nid: ssh-test\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  port: {port}\n  username: dev\n  connect_timeout_seconds: 1\n  auth:\n    method: agent\n  known_hosts:\n    policy: strict\n    path: '{}'\n",
        known.display()
    );
    let parsed = rabby_profile::parse::parse(&yaml, rabby_profile::Format::Yaml, "ssh-test.yaml").unwrap();
    let profile = rabby_profile::from_value(parsed.value).unwrap();
    let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    let err = match SshAdapter::connect(&spec).await {
        Ok(_) => panic!("expected connect error"),
        Err(e) => e,
    };
    assert_eq!(err.code(), "ssh_connect_failed");
    let message = err.to_string();
    assert!(message.contains("127.0.0.1"));
    assert!(message.contains(&port.to_string()));
}


#[tokio::test]
async fn connect_timeout_covers_auth_and_session_setup_not_just_handshake() {
    let (port, server_task) = start_hanging_server().await;
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("id_ed25519");
    std::fs::write(&key_path, CLIENT_KEY_PEM).unwrap();
    let known = dir.path().join("known_hosts");
    std::fs::write(
        &known,
        format!("[127.0.0.1]:{port} ssh-ed25519 {SERVER_PUB_B64}\n"),
    )
    .unwrap();
    let yaml = format!(
        "schema_version: 1\nid: ssh-timeout\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  port: {port}\n  username: dev\n  connect_timeout_seconds: 1\n  auth:\n    method: private_key\n    private_keys:\n      - '{}'\n  known_hosts:\n    policy: strict\n    path: '{}'\n",
        key_path.display(),
        known.display()
    );
    let parsed = rabby_profile::parse::parse(&yaml, rabby_profile::Format::Yaml, "ssh-timeout.yaml").unwrap();
    let profile = rabby_profile::from_value(parsed.value).unwrap();
    let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    let started = std::time::Instant::now();
    let err = match SshAdapter::connect(&spec).await {
        Ok(_) => panic!("expected connect setup timeout"),
        Err(e) => e,
    };
    let elapsed = started.elapsed();
    assert_eq!(err.code(), "ssh_connect_failed");
    assert!(err.to_string().contains("timed out"), "unexpected error: {err}");
    assert!(
        elapsed >= Duration::from_millis(800),
        "timed out too early: {elapsed:?}"
    );
    assert!(elapsed < Duration::from_secs(5), "timeout took too long: {elapsed:?}");
    server_task.abort();
}


#[tokio::test]
async fn in_process_server_private_key_pty_shell_echo_resize_close() {
    let (port, state, server_task) = start_test_server().await;
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("id_ed25519");
    std::fs::write(&key_path, CLIENT_KEY_PEM).unwrap();
    let known = dir.path().join("known_hosts");
    std::fs::write(
        &known,
        format!("[127.0.0.1]:{port} ssh-ed25519 {SERVER_PUB_B64}\n"),
    )
    .unwrap();
    let profile = it_profile(port, "dev", &key_path, &known, "strict", Some("/srv/app"));
    let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    let mut adapter = SshAdapter::connect(&spec).await.unwrap();
    assert_eq!(adapter.status(), TransportStatus::Connected);

    // shell banner arrives through read_bytes
    let out = read_until(&mut adapter, b"welcome").await;
    assert!(String::from_utf8_lossy(&out).contains("welcome"));

    // PTY request carried the spawn size and terminal type
    wait_for(
        || {
            state.pty.lock().unwrap().as_ref()
                == Some(&("xterm-256color".to_string(), 80, 24))
        },
        "pty request",
    )
    .await;

    // initial cwd command was sent after the shell started
    wait_for(
        || {
            String::from_utf8_lossy(&state.received.lock().unwrap())
                .contains("cd -- '/srv/app'\r")
        },
        "cwd command",
    )
    .await;

    // write_bytes -> remote input -> echoed through Data
    adapter.write_bytes(b"echo hi\r").await.unwrap();
    let echoed = read_until(&mut adapter, b"echo hi").await;
    assert!(String::from_utf8_lossy(&echoed).contains("echo hi"));

    // resize -> WindowChange request on the server
    adapter.resize(120, 40, 640, 400).await.unwrap();
    wait_for(
        || state.resizes.lock().unwrap().iter().any(|r| *r == (120, 40, 640, 400)),
        "window change",
    )
    .await;

    // close is idempotent and rejects further writes
    adapter.close().await.unwrap();
    adapter.close().await.unwrap();
    assert_eq!(adapter.status(), TransportStatus::Closed);
    assert!(adapter.write_bytes(b"x").await.is_err());
    assert!(adapter.resize(10, 10, 0, 0).await.is_ok());
    server_task.abort();
}


#[tokio::test]
async fn in_process_server_rejects_changed_host_key() {
    let (port, _state, server_task) = start_test_server().await;
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("id_ed25519");
    std::fs::write(&key_path, CLIENT_KEY_PEM).unwrap();
    let known = dir.path().join("known_hosts");
    // A valid ed25519 key that is NOT the server's host key.
    std::fs::write(
        &known,
        format!("[127.0.0.1]:{port} {}\n", key_a_text()),
    )
    .unwrap();
    let profile = it_profile(port, "dev", &key_path, &known, "strict", None);
    let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    let err = match SshAdapter::connect(&spec).await {
        Ok(_) => panic!("expected host key mismatch"),
        Err(e) => e,
    };
    assert_eq!(err.code(), "ssh_host_key_mismatch");
    assert!(err.to_string().contains("SHA256:"));
    server_task.abort();
}


#[tokio::test]
async fn in_process_server_accept_new_learns_host_key_then_matches() {
    let (port, _state, server_task) = start_test_server().await;
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("id_ed25519");
    std::fs::write(&key_path, CLIENT_KEY_PEM).unwrap();
    let known = dir.path().join("known_hosts");
    let profile = it_profile(port, "dev", &key_path, &known, "accept-new", None);
    let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    let mut adapter = SshAdapter::connect(&spec).await.unwrap();
    assert_eq!(adapter.status(), TransportStatus::Connected);
    let learned = std::fs::read_to_string(&known).unwrap();
    assert_eq!(
        learned,
        format!("[127.0.0.1]:{port} ssh-ed25519 {SERVER_PUB_B64}\n")
    );
    adapter.close().await.unwrap();
    server_task.abort();
    // The learned entry now verifies as a strict match.
    let entries = known_hosts::load(&known).unwrap();
    let server_key =
        PublicKey::from_openssh(&format!("ssh-ed25519 {SERVER_PUB_B64}")).unwrap();
    assert_eq!(
        known_hosts::evaluate(&entries, "127.0.0.1", port, &server_key).unwrap(),
        HostKeyStatus::Match
    );
}


#[tokio::test]
async fn in_process_server_auth_rejection_maps_to_auth_failed() {
    let (port, _state, server_task) = start_test_server().await;
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("id_ed25519");
    std::fs::write(&key_path, CLIENT_KEY_PEM).unwrap();
    let known = dir.path().join("known_hosts");
    std::fs::write(
        &known,
        format!("[127.0.0.1]:{port} ssh-ed25519 {SERVER_PUB_B64}\n"),
    )
    .unwrap();
    // The test server only accepts user "dev".
    let profile = it_profile(port, "intruder", &key_path, &known, "strict", None);
    let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    let err = match SshAdapter::connect(&spec).await {
        Ok(_) => panic!("expected auth failure"),
        Err(e) => e,
    };
    assert_eq!(err.code(), "ssh_auth_failed");
    assert!(err.to_string().contains("intruder"));
    server_task.abort();
}


#[test]
fn error_codes_are_stable() {
    assert_eq!(AdapterError::NotSsh.code(), "ssh_config_error");
    assert_eq!(AdapterError::Config("x".into()).code(), "ssh_config_error");
    assert_eq!(AdapterError::KnownHosts("x".into()).code(), "ssh_known_hosts_error");
    assert_eq!(
        AdapterError::Connect { host: "h".into(), port: 22, detail: "d".into() }.code(),
        "ssh_connect_failed"
    );
    assert_eq!(
        AdapterError::HostKeyMismatch { host: "h".into(), port: 22, fingerprint: "f".into() }.code(),
        "ssh_host_key_mismatch"
    );
    assert_eq!(
        AdapterError::HostKeyRevoked { host: "h".into(), port: 22, fingerprint: "f".into() }.code(),
        "ssh_host_key_revoked"
    );
    assert_eq!(
        AdapterError::HostKeyUnknown { host: "h".into(), port: 22, fingerprint: "f".into() }.code(),
        "ssh_host_key_unknown"
    );
    assert_eq!(
        AdapterError::HostKeyConfirmationRequired {
            host: "h".into(),
            port: 22,
            fingerprint: "f".into(),
            known_hosts_path: "known_hosts".into(),
            key_type: "ssh-ed25519".into(),
            key_base64: "AAAA".into(),
        }
        .code(),
        "ssh_host_key_confirmation_required"
    );
    assert_eq!(
        AdapterError::HostKeyCertificateRejected {
            host: "h".into(),
            port: 22,
            fingerprint: "f".into(),
            reason: "r".into(),
        }
        .code(),
        "ssh_host_key_certificate_rejected"
    );
    assert_eq!(
        AdapterError::Jump { id: "j".into(), detail: "d".into() }.code(),
        "ssh_jump_failed"
    );
    assert_eq!(
        AdapterError::Forward { detail: "d".into() }.code(),
        "ssh_forward_failed"
    );
    assert_eq!(
        AdapterError::HostKeyCertificateUnsupported { host: "h".into(), port: 22 }.code(),
        "ssh_host_key_unsupported"
    );
    assert_eq!(
        AdapterError::Secret { reference: "secret://a/b/c".into(), detail: "d".into() }.code(),
        "ssh_secret_error"
    );
    assert_eq!(
        AdapterError::Auth { username: "u".into(), host: "h".into(), port: 22, method: "password", detail: "d".into() }.code(),
        "ssh_auth_failed"
    );
    assert_eq!(AdapterError::SessionSetup("x".into()).code(), "ssh_session_failed");
    assert_eq!(AdapterError::Io(io::Error::other("x")).code(), "ssh_io_error");
    assert_eq!(
        AdapterError::SftpUnsupported {
            host: "h".into(),
            port: 22
        }
        .code(),
        "sftp_unsupported"
    );
    assert_eq!(
        AdapterError::SftpConnect {
            host: "h".into(),
            port: 22,
            detail: "d".into()
        }
        .code(),
        "sftp_connect_failed"
    );
}


#[tokio::test]
async fn handler_accepts_and_rejects_host_certificates() {
    use russh::keys::ssh_key::certificate::CertType;
    let dir = tempfile::tempdir().unwrap();
    let ca_line = openssh_pub_line(CLIENT_KEY_PEM);
    let subject_line = openssh_pub_line(SERVER_KEY_PEM);
    let now = now_unix();

    // Trusted CA on example.com, host certificate valid now.
    let known = dir.path().join("known_ca");
    let contents = format!("@cert-authority example.com {ca_line}\n");
    let cert = build_host_cert(
        CLIENT_KEY_PEM,
        SERVER_KEY_PEM,
        CertType::Host,
        &["example.com"],
        now - 60,
        now + 3600,
    );
    let mut h = handler(KnownHostsPolicy::Strict, known, &contents);
    assert!(h
        .check_server_key(&PublicKeyOrCertificate::Certificate(cert.clone()))
        .await
        .unwrap());

    // Wildcard / syntax principal match.
    let cert_wild = build_host_cert(
        CLIENT_KEY_PEM,
        SERVER_KEY_PEM,
        CertType::Host,
        &["exampl?.com"],
        now - 60,
        now + 3600,
    );
    let path = dir.path().join("known_ca_wild");
    let mut h = handler(
        KnownHostsPolicy::Strict,
        path,
        &format!("@cert-authority example.com {ca_line}\n"),
    );
    assert!(h
        .check_server_key(&PublicKeyOrCertificate::Certificate(cert_wild))
        .await
        .unwrap());

    // Expired certificate is rejected.
    let expired = build_host_cert(
        CLIENT_KEY_PEM,
        SERVER_KEY_PEM,
        CertType::Host,
        &["example.com"],
        now - 3600,
        now - 10,
    );
    let path = dir.path().join("known_ca_expired");
    let mut h = handler(
        KnownHostsPolicy::Strict,
        path,
        &format!("@cert-authority example.com {ca_line}\n"),
    );
    let err = h
        .check_server_key(&PublicKeyOrCertificate::Certificate(expired))
        .await
        .unwrap_err();
    let err = AdapterError::from(err);
    assert_eq!(err.code(), "ssh_host_key_certificate_rejected");
    assert!(err.to_string().contains("validity"), "unexpected: {err}");

    // Wrong principal is rejected.
    let wrong_principal = build_host_cert(
        CLIENT_KEY_PEM,
        SERVER_KEY_PEM,
        CertType::Host,
        &["other.example"],
        now - 60,
        now + 3600,
    );
    let path = dir.path().join("known_ca_principal");
    let mut h = handler(
        KnownHostsPolicy::Strict,
        path,
        &format!("@cert-authority example.com {ca_line}\n"),
    );
    let err = AdapterError::from(
        h.check_server_key(&PublicKeyOrCertificate::Certificate(wrong_principal))
            .await
            .unwrap_err(),
    );
    assert_eq!(err.code(), "ssh_host_key_certificate_rejected");
    assert!(err.to_string().contains("principal"), "unexpected: {err}");

    // A user certificate (not host type) is rejected.
    let user_cert = build_host_cert(
        CLIENT_KEY_PEM,
        SERVER_KEY_PEM,
        CertType::User,
        &["example.com"],
        now - 60,
        now + 3600,
    );
    let path = dir.path().join("known_ca_user");
    let mut h = handler(
        KnownHostsPolicy::Strict,
        path,
        &format!("@cert-authority example.com {ca_line}\n"),
    );
    let err = AdapterError::from(
        h.check_server_key(&PublicKeyOrCertificate::Certificate(user_cert))
            .await
            .unwrap_err(),
    );
    assert_eq!(err.code(), "ssh_host_key_certificate_rejected");

    // Signed by an untrusted CA: the @cert-authority key does not match.
    let untrusted = build_host_cert(
        SERVER_KEY_PEM,
        CLIENT_KEY_PEM,
        CertType::Host,
        &["example.com"],
        now - 60,
        now + 3600,
    );
    let path = dir.path().join("known_ca_untrusted");
    let mut h = handler(
        KnownHostsPolicy::Strict,
        path,
        &format!("@cert-authority example.com {ca_line}\n"),
    );
    let err = AdapterError::from(
        h.check_server_key(&PublicKeyOrCertificate::Certificate(untrusted))
            .await
            .unwrap_err(),
    );
    assert_eq!(err.code(), "ssh_host_key_certificate_rejected");

    // CA entry for another host does not authorize example.com.
    let path = dir.path().join("known_ca_other_host");
    let mut h = handler(
        KnownHostsPolicy::Strict,
        path,
        &format!("@cert-authority other.example {ca_line}\n"),
    );
    let err = AdapterError::from(
        h.check_server_key(&PublicKeyOrCertificate::Certificate(cert.clone()))
            .await
            .unwrap_err(),
    );
    assert_eq!(err.code(), "ssh_host_key_certificate_rejected");
    assert!(err.to_string().contains("@cert-authority"));

    // @revoked on the certified key rejects even with a trusted CA.
    let path = dir.path().join("known_ca_revoked");
    let contents = format!(
        "@cert-authority example.com {ca_line}\n@revoked * {subject_line}\n"
    );
    let mut h = handler(KnownHostsPolicy::AcceptNew, path, &contents);
    let err = AdapterError::from(
        h.check_server_key(&PublicKeyOrCertificate::Certificate(cert))
            .await
            .unwrap_err(),
    );
    assert_eq!(err.code(), "ssh_host_key_revoked");
}


#[tokio::test]
async fn in_process_server_host_certificate_accept_and_reject() {
    use russh::keys::ssh_key::certificate::CertType;
    let now = now_unix();
    let cert = build_host_cert(
        CLIENT_KEY_PEM,
        SERVER_KEY_PEM,
        CertType::Host,
        &["127.0.0.1"],
        now - 60,
        now + 3600,
    );
    let (port, server_task) = start_cert_server(cert.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("id_ed25519");
    std::fs::write(&key_path, CLIENT_KEY_PEM).unwrap();
    let ca_line = openssh_pub_line(CLIENT_KEY_PEM);
    let known = dir.path().join("known_hosts");
    std::fs::write(
        &known,
        format!("@cert-authority [127.0.0.1]:{port} {ca_line}\n"),
    )
    .unwrap();
    let profile = it_profile(port, "dev", &key_path, &known, "strict", None);
    let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    let mut adapter = SshAdapter::connect(&spec).await.unwrap();
    assert_eq!(adapter.status(), TransportStatus::Connected);
    let out = read_until(&mut adapter, b"welcome").await;
    assert!(String::from_utf8_lossy(&out).contains("welcome"));
    adapter.close().await.unwrap();
    server_task.abort();

    // Untrusted CA in known_hosts → certificate rejected, not silently accepted.
    let (port, server_task) = start_cert_server(cert).await;
    let known2 = dir.path().join("known_hosts_untrusted");
    let ca_wrong = openssh_pub_line(SERVER_KEY_PEM);
    std::fs::write(
        &known2,
        format!("@cert-authority [127.0.0.1]:{port} {ca_wrong}\n"),
    )
    .unwrap();
    let profile = it_profile(port, "dev", &key_path, &known2, "strict", None);
    let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    let err = match SshAdapter::connect(&spec).await {
        Ok(_) => panic!("expected certificate rejection"),
        Err(e) => e,
    };
    assert_eq!(err.code(), "ssh_host_key_certificate_rejected");
    server_task.abort();
}


#[tokio::test]
async fn keyboard_interactive_multi_round_success_failure_and_missing_secret() {
    let (port, _state, server_task) = start_test_server().await;
    let mut session = raw_client_session(port).await;
    authenticate_keyboard_interactive(
        &mut session,
        "dev",
        "127.0.0.1",
        port,
        Some(KI_PASSWORD),
    )
    .await
    .unwrap();
    // Authenticated sessions can open a session channel.
    assert!(session.channel_open_session().await.is_ok());
    server_task.abort();

    // Wrong password: second round succeeds? No — first round fails.
    let (port, _state, server_task) = start_test_server().await;
    let mut session = raw_client_session(port).await;
    let err = authenticate_keyboard_interactive(
        &mut session,
        "dev",
        "127.0.0.1",
        port,
        Some("wrong-password"),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "ssh_auth_failed");
    assert!(err.to_string().contains("keyboard-interactive"));
    assert!(!err.to_string().contains("wrong-password"));
    server_task.abort();

    // First round OK, wrong answer in the second round → rejected.
    // The adapter sends the same secret for every prompt of every round,
    // so a wrong secret fails in round 1; verify missing secret error too.
    let (port, _state, server_task) = start_test_server().await;
    let mut session = raw_client_session(port).await;
    let err = authenticate_keyboard_interactive(&mut session, "dev", "127.0.0.1", port, None)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "ssh_auth_failed");
    assert!(err.to_string().contains("no password_secret"), "unexpected: {err}");
    assert!(err.to_string().contains("Password"), "unexpected: {err}");
    server_task.abort();
}


#[tokio::test]
async fn agent_auth_uses_agent_protocol_identities_and_signatures() {
    use russh::keys::agent::client::AgentClient;
    let (port, _state, server_task) = start_test_server().await;

    // In-process mock agent over a duplex stream.
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let listener = Box::pin(futures::stream::once(async move { Ok(server_io) }));
    let agent_server = tokio::spawn(async move {
        let _ = russh::keys::agent::server::serve(listener, ()).await;
    });
    let key = russh::keys::PrivateKey::from_openssh(CLIENT_KEY_PEM).unwrap();
    let mut raw_agent = AgentClient::connect(client_io);
    raw_agent.add_identity(&key, &[]).await.unwrap();
    let mut agent = raw_agent.dynamic();

    let mut session = raw_client_session(port).await;
    authenticate_agent_with(&mut session, "dev", "127.0.0.1", port, &mut agent)
        .await
        .unwrap();
    assert!(session.channel_open_session().await.is_ok());
    agent_server.abort();
    server_task.abort();

    // Empty agent yields a clear error.
    let (port, _state, server_task) = start_test_server().await;
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let listener = Box::pin(futures::stream::once(async move { Ok(server_io) }));
    let agent_server = tokio::spawn(async move {
        let _ = russh::keys::agent::server::serve(listener, ()).await;
    });
    let mut agent = AgentClient::connect(client_io).dynamic();
    let mut session = raw_client_session(port).await;
    let err = authenticate_agent_with(&mut session, "dev", "127.0.0.1", port, &mut agent)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "ssh_auth_failed");
    assert!(err.to_string().contains("no identities"), "unexpected: {err}");
    agent_server.abort();
    server_task.abort();
}


#[tokio::test]
async fn proxy_jump_connects_through_in_process_bastion() {
    let (jump_port, jump_state, jump_task) = start_test_server().await;
    let (target_port, _target_state, target_task) = start_test_server().await;
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("id_ed25519");
    std::fs::write(&key_path, CLIENT_KEY_PEM).unwrap();
    let known = dir.path().join("known_hosts");
    std::fs::write(
        &known,
        format!(
            "[127.0.0.1]:{jump_port} ssh-ed25519 {SERVER_PUB_B64}\n[127.0.0.1]:{target_port} ssh-ed25519 {SERVER_PUB_B64}\n"
        ),
    )
    .unwrap();

    let bastion_yaml = format!(
        "schema_version: 1\nid: bastion\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  port: {jump_port}\n  username: dev\n  connect_timeout_seconds: 5\n  auth:\n    method: private_key\n    private_keys:\n      - '{}'\n  known_hosts:\n    policy: strict\n    path: '{}'\n",
        key_path.display(),
        known.display()
    );
    let bastion = rabby_profile::from_value(
        rabby_profile::parse::parse(&bastion_yaml, rabby_profile::Format::Yaml, "bastion.yaml")
            .unwrap()
            .value,
    )
    .unwrap();
    let target_yaml = format!(
        "schema_version: 1\nid: target\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  port: {target_port}\n  username: dev\n  connect_timeout_seconds: 5\n  jump_hosts:\n    - id: bastion\n  auth:\n    method: private_key\n    private_keys:\n      - '{}'\n  known_hosts:\n    policy: strict\n    path: '{}'\n",
        key_path.display(),
        known.display()
    );
    let target = rabby_profile::from_value(
        rabby_profile::parse::parse(&target_yaml, rabby_profile::Format::Yaml, "target.yaml")
            .unwrap()
            .value,
    )
    .unwrap();
    let resolver = |id: &str| -> Result<Profile, String> {
        if id == "bastion" {
            Ok(bastion.clone())
        } else {
            Err(format!("profile '{id}' not found"))
        }
    };
    let spec = SshSpawnSpec::from_profile_with_resolver(&target, 80, 24, &resolver).unwrap();
    let mut adapter = SshAdapter::connect(&spec).await.unwrap();
    let out = read_until(&mut adapter, b"welcome").await;
    assert!(String::from_utf8_lossy(&out).contains("welcome"));
    // The target TCP connection went through the bastion's direct-tcpip channel.
    wait_for(
        || {
            jump_state
                .direct_tcpip_calls
                .lock()
                .unwrap()
                .iter()
                .any(|(host, port)| host == "127.0.0.1" && *port == u32::from(target_port))
        },
        "bastion direct-tcpip channel",
    )
    .await;
    adapter.write_bytes(b"through-jump\r").await.unwrap();
    let echoed = read_until(&mut adapter, b"through-jump").await;
    assert!(String::from_utf8_lossy(&echoed).contains("through-jump"));
    adapter.close().await.unwrap();
    jump_task.abort();
    target_task.abort();

    // Auth rejected on the bastion maps to ssh_auth_failed with jump host/port.
    let (jump_port, _jump_state, jump_task) = start_test_server().await;
    let (target_port, _target_state, target_task) = start_test_server().await;
    let known = dir.path().join("known_hosts2");
    std::fs::write(
        &known,
        format!(
            "[127.0.0.1]:{jump_port} ssh-ed25519 {SERVER_PUB_B64}\n[127.0.0.1]:{target_port} ssh-ed25519 {SERVER_PUB_B64}\n"
        ),
    )
    .unwrap();
    let bad_bastion_yaml = format!(
        "schema_version: 1\nid: bastion\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  port: {jump_port}\n  username: intruder\n  connect_timeout_seconds: 5\n  auth:\n    method: private_key\n    private_keys:\n      - '{}'\n  known_hosts:\n    policy: strict\n    path: '{}'\n",
        key_path.display(),
        known.display()
    );
    let bad_bastion = rabby_profile::from_value(
        rabby_profile::parse::parse(&bad_bastion_yaml, rabby_profile::Format::Yaml, "bastion.yaml")
            .unwrap()
            .value,
    )
    .unwrap();
    let target_yaml = format!(
        "schema_version: 1\nid: target\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  port: {target_port}\n  username: dev\n  connect_timeout_seconds: 5\n  jump_hosts:\n    - id: bastion\n  auth:\n    method: private_key\n    private_keys:\n      - '{}'\n  known_hosts:\n    policy: strict\n    path: '{}'\n",
        key_path.display(),
        known.display()
    );
    let target = rabby_profile::from_value(
        rabby_profile::parse::parse(&target_yaml, rabby_profile::Format::Yaml, "target.yaml")
            .unwrap()
            .value,
    )
    .unwrap();
    let resolver = move |id: &str| -> Result<Profile, String> {
        if id == "bastion" {
            Ok(bad_bastion.clone())
        } else {
            Err(format!("profile '{id}' not found"))
        }
    };
    let spec = SshSpawnSpec::from_profile_with_resolver(&target, 80, 24, &resolver).unwrap();
    let err = match SshAdapter::connect(&spec).await {
        Ok(_) => panic!("expected jump auth failure"),
        Err(e) => e,
    };
    assert_eq!(err.code(), "ssh_auth_failed");
    assert!(err.to_string().contains("intruder"));
    assert!(err.to_string().contains(&jump_port.to_string()));
    jump_task.abort();
    target_task.abort();
}


#[tokio::test]
async fn local_forward_roundtrip_and_cleanup_on_close() {
    let (port, state, server_task) = start_test_server().await;
    let (echo_port, echo_task) = start_echo_server().await;
    let bind_port = free_port().await;
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("id_ed25519");
    std::fs::write(&key_path, CLIENT_KEY_PEM).unwrap();
    let known = dir.path().join("known_hosts");
    std::fs::write(
        &known,
        format!("[127.0.0.1]:{port} ssh-ed25519 {SERVER_PUB_B64}\n"),
    )
    .unwrap();
    let forwards = format!(
        "  forwards:\n    local:\n      - bind: 127.0.0.1:{bind_port}\n        destination: 127.0.0.1:{echo_port}\n"
    );
    let profile = forward_profile(port, &key_path, &known, &forwards);
    let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    let mut adapter = SshAdapter::connect(&spec).await.unwrap();
    let echoed = tcp_roundtrip(bind_port, b"ping-local").await;
    assert_eq!(echoed, b"ping-local");
    assert!(state
        .direct_tcpip_calls
        .lock()
        .unwrap()
        .iter()
        .any(|(host, p)| host == "127.0.0.1" && *p == u32::from(echo_port)));
    adapter.close().await.unwrap();
    wait_until_connect_fails(bind_port).await;
    server_task.abort();
    echo_task.abort();
}


#[tokio::test]
async fn remote_forward_roundtrip_and_cancel_on_close() {
    let (port, state, server_task) = start_test_server().await;
    let (echo_port, echo_task) = start_echo_server().await;
    let bind_port = free_port().await;
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("id_ed25519");
    std::fs::write(&key_path, CLIENT_KEY_PEM).unwrap();
    let known = dir.path().join("known_hosts");
    std::fs::write(
        &known,
        format!("[127.0.0.1]:{port} ssh-ed25519 {SERVER_PUB_B64}\n"),
    )
    .unwrap();
    let forwards = format!(
        "  forwards:\n    remote:\n      - bind: 127.0.0.1:{bind_port}\n        destination: 127.0.0.1:{echo_port}\n"
    );
    let profile = forward_profile(port, &key_path, &known, &forwards);
    let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    let mut adapter = SshAdapter::connect(&spec).await.unwrap();
    wait_for(
        || {
            state
                .tcpip_forward_calls
                .lock()
                .unwrap()
                .iter()
                .any(|(host, p)| host == "127.0.0.1" && *p == u32::from(bind_port))
        },
        "tcpip-forward request",
    )
    .await;
    let echoed = tcp_roundtrip(bind_port, b"ping-remote").await;
    assert_eq!(echoed, b"ping-remote");
    adapter.close().await.unwrap();
    wait_for(
        || {
            state
                .cancel_tcpip_forward_calls
                .lock()
                .unwrap()
                .iter()
                .any(|(host, p)| host == "127.0.0.1" && *p == u32::from(bind_port))
        },
        "cancel-tcpip-forward request",
    )
    .await;
    wait_until_connect_fails(bind_port).await;
    server_task.abort();
    echo_task.abort();
}
