use super::*;


#[tokio::test]
async fn session_open_ssh_corrupt_known_hosts_returns_known_hosts_error() {
    let (dir, state) = core_state(&[]);
    let known = dir.path().join("known_hosts");
    std::fs::write(&known, "garbage_without_key_fields\n").unwrap();
    let yaml = ssh_profile_yaml(
        "ssh-bad-known",
        22,
        "    method: agent\n",
        &known.display().to_string(),
        "strict",
    );
    std::fs::write(dir.path().join("ssh-bad-known.yaml"), &yaml).unwrap();
    // Reload to pick up files written after store creation.
    state.store.reload().unwrap();
    let (code, message) = expect_error(call(&state, Request::SessionOpen { profile_id: "ssh-bad-known".into(), background: false }).await);
    assert_eq!(code, "ssh_known_hosts_error");
    assert!(message.to_lowercase().contains("known_hosts"));
}


#[tokio::test]
async fn session_open_ssh_rejects_plaintext_password_reference() {
    let (_dir, state) = core_state(&[(
        "ssh-plain.yaml",
        &ssh_profile_yaml(
            "ssh-plain",
            2222,
            "    method: password\n    password_secret: super-secret-plaintext\n",
            "~/known_hosts_unused",
            "strict",
        ),
    )]);
    let (code, message) = expect_error(call(&state, Request::SessionOpen { profile_id: "ssh-plain".into(), background: false }).await);
    assert_eq!(code, "ssh_config_error");
    assert!(!message.contains("super-secret-plaintext"));
}


#[tokio::test]
async fn session_open_ssh_missing_auth_and_secret_errors() {
    let dir = tempfile::tempdir().unwrap();
    let known = dir.path().join("known_hosts");
    std::fs::write(&known, "").unwrap();
    let no_auth = format!(
        "schema_version: 1\nid: ssh-no-auth\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  username: dev\n  known_hosts:\n    policy: strict\n    path: '{}'\n",
        known.display()
    );
    let missing_secret = ssh_profile_yaml(
        "ssh-missing-secret",
        2222,
        "    method: password\n    password_secret: secret://ssh/pt-test-core-missing/password\n",
        &known.display().to_string(),
        "accept-new",
    );
    let (_guard, state) = core_state(&[
        ("ssh-no-auth.yaml", no_auth.as_str()),
        ("ssh-missing-secret.yaml", missing_secret.as_str()),
    ]);
    let (code, _) = expect_error(call(&state, Request::SessionOpen { profile_id: "ssh-no-auth".into(), background: false }).await);
    assert_eq!(code, "ssh_config_error");
    let (code, message) = expect_error(
        call(&state, Request::SessionOpen { profile_id: "ssh-missing-secret".into(), background: false }).await,
    );
    assert_eq!(code, "ssh_secret_error");
    assert!(message.contains("secret://ssh/pt-test-core-missing/password"));
}


#[tokio::test]
async fn session_open_ssh_handshake_failure_maps_to_connect_failed() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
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
    let yaml = ssh_profile_yaml(
        "ssh-refused",
        port,
        "    method: agent\n",
        &known.display().to_string(),
        "strict",
    );
    let (_guard, state) = core_state(&[("ssh-refused.yaml", yaml.as_str())]);
    let (code, message) = expect_error(call(&state, Request::SessionOpen { profile_id: "ssh-refused".into(), background: false }).await);
    assert_eq!(code, "ssh_connect_failed");
    assert!(message.contains(&port.to_string()));
    let _ = server.await;
    assert_eq!(state.supervisor.session_count(), 0);
}


#[tokio::test]
async fn session_open_directory_falls_back_to_local_shell_and_overrides_cwd() {
    let base = tempfile::tempdir().unwrap();
    let target = base.path().join("folder with space");
    std::fs::create_dir_all(&target).unwrap();
    let target_str = target.display().to_string();
    #[cfg(windows)]
    let (program, args_yaml) = ("cmd.exe", "args: [\"/Q\"]");
    #[cfg(not(windows))]
    let (program, args_yaml) = ("/bin/sh", "args: []");
    let global = "schema_version: 1\nid: global\nkind: global\nworkspace:\n  default_profile: ssh-remote\n";
    let ssh = "schema_version: 1\nid: ssh-remote\nkind: terminal\nname: SSH\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  port: 2222\n  auth:\n    method: agent\n";
    let fallback = format!(
        "schema_version: 1\nid: auto-shell-powershell\nkind: terminal\nname: Local Fallback\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args_yaml}\n  cwd: '{}'\n",
        base.path().display()
    );
    let (_dir, state) = core_state(&[
        ("global.yaml", global),
        ("ssh-remote.yaml", ssh),
        ("auto-shell-powershell.yaml", fallback.as_str()),
    ]);
    // Non-local default (SSH) falls back to the local PowerShell/CMD profile.
    let response = call(
        &state,
        Request::SessionOpenDirectory { directory: target_str.clone() },
    )
    .await;
    let info = match response {
        Response::Session(info) => info,
        other => panic!("expected session, got {other:?}"),
    };
    assert_eq!(info.profile_id, "auto-shell-powershell");
    assert_eq!(info.connection_type, ConnectionType::Local);
    // The session actually starts in the requested directory (override wins
    // over the profile's configured cwd).
    #[cfg(windows)]
    let cmd = "cd\r";
    #[cfg(not(windows))]
    let cmd = "pwd\r";
    match call(
        &state,
        Request::SessionInput {
            session_id: info.id.clone(),
            target: Target::Session(info.id.clone()),
            data_base64: BASE64.encode(cmd.as_bytes()),
            source: ClientSource::Cli,
        },
    )
    .await
    {
        Response::Ok => {}
        other => panic!("unexpected input response: {other:?}"),
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    loop {
        if let Ok(snap) = state.supervisor.snapshot(&info.id).await {
            let text = snapshot_text(&snap);
            if text.contains("folder with space") {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                panic!("requested cwd never appeared in session output: {text}");
            }
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    // Missing/non-directory paths are rejected with a stable error code.
    let (code, _) = expect_error(
        call(
            &state,
            Request::SessionOpenDirectory {
                directory: base.path().join("missing").display().to_string(),
            },
        )
        .await,
    );
    assert_eq!(code, "invalid_argument");
    let _ = state.shutdown(Duration::from_millis(50)).await;
}


#[tokio::test]
async fn session_open_directory_prefers_configured_local_profile() {
    let base = tempfile::tempdir().unwrap();
    let target = base.path().join("target");
    std::fs::create_dir_all(&target).unwrap();
    #[cfg(windows)]
    let (program, args_yaml) = ("cmd.exe", "args: [\"/Q\"]");
    #[cfg(not(windows))]
    let (program, args_yaml) = ("/bin/sh", "args: []");
    let global = "schema_version: 1\nid: global\nkind: global\nworkspace:\n  default_profile: custom-local\n";
    let local = format!(
        "schema_version: 1\nid: custom-local\nkind: terminal\nname: Local\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args_yaml}\n  cwd: '{}'\n",
        base.path().display()
    );
    let (_dir, state) = core_state(&[
        ("global.yaml", global),
        ("custom-local.yaml", local.as_str()),
    ]);
    let response = call(
        &state,
        Request::SessionOpenDirectory {
            directory: target.display().to_string(),
        },
    )
    .await;
    let info = match response {
        Response::Session(info) => info,
        other => panic!("expected session, got {other:?}"),
    };
    assert_eq!(info.profile_id, "custom-local");
    assert_eq!(info.connection_type, ConnectionType::Local);
    let _ = state.shutdown(Duration::from_millis(50)).await;
}


#[tokio::test]
async fn session_open_wsl_invalid_config_returns_wsl_config_error() {
    let (_dir, state) = core_state(&[
        (
            "wsl-bad-distro.yaml",
            "schema_version: 1\nid: wsl-bad-distro\nkind: terminal\nconnection:\n  type: wsl\n  distro: \"Ubuntu; rm -rf /\"\n",
        ),
        (
            "wsl-bad-shell.yaml",
            "schema_version: 1\nid: wsl-bad-shell\nkind: terminal\nconnection:\n  type: wsl\n  shell:\n    preset: powershell\n",
        ),
    ]);
    let (code, message) = expect_error(
        call(&state, Request::SessionOpen { profile_id: "wsl-bad-distro".into(), background: false }).await,
    );
    assert_eq!(code, "wsl_config_error");
    assert!(message.contains("distro"), "unexpected message: {message}");

    let (code, _) = expect_error(
        call(&state, Request::SessionOpen { profile_id: "wsl-bad-shell".into(), background: false }).await,
    );
    assert_eq!(code, "wsl_config_error");
    assert_eq!(state.supervisor.session_count(), 0);
}


#[tokio::test]
async fn session_open_wsl_unknown_distro_or_unavailable_leaves_no_session() {
    let (_dir, state) = core_state(&[(
        "wsl-unknown.yaml",
        "schema_version: 1\nid: wsl-unknown\nkind: terminal\nconnection:\n  type: wsl\n  distro: PtNoSuchDistro-xyz\n",
    )]);
    let (code, _) = expect_error(
        call(&state, Request::SessionOpen { profile_id: "wsl-unknown".into(), background: false }).await,
    );
    #[cfg(windows)]
    assert!(
        matches!(code.as_str(), "wsl_open_failed" | "wsl_unavailable"),
        "unexpected WSL open error code: {code}"
    );
    #[cfg(not(windows))]
    assert_eq!(code, "wsl_unavailable");
    assert_eq!(state.supervisor.session_count(), 0);
}


#[tokio::test]
async fn mcp_http_status_reports_embedded_listener_without_secrets() {
    let (_dir, state) = core_state(&[]);
    let response = call(&state, Request::McpHttpStatus).await;
    match response {
        Response::McpHttpStatus { servers } => {
            assert_eq!(servers.len(), 1);
            let entry = &servers[0];
            assert_eq!(entry.id, "embedded");
            assert_eq!(entry.transport, "streamable-http");
            assert_eq!(entry.auto_start, Some(false));
            assert!(!entry.connected);
            assert!(entry.error.is_none());
            assert_eq!(entry.source_profile.as_deref(), Some("global"));
            let json = serde_json::to_string(entry).unwrap();
            assert!(!json.to_lowercase().contains("token"));
        }
        other => panic!("unexpected mcp.httpStatus response: {other:?}"),
    }
}


#[tokio::test]
async fn system_hello_validates_protocol_and_advertises_sdk_capabilities() {
    let (_dir, state) = core_state(&[]);
    match call(
        &state,
        Request::SystemHello {
            client_name: "rabby-sdk".into(),
            client_source: ClientSource::Sdk,
            protocol_version: rabby_protocol::PROTOCOL_VERSION,
        },
    )
    .await
    {
        Response::Hello { protocol_version, capabilities } => {
            assert_eq!(protocol_version, PROTOCOL_VERSION);
            for cap in [
                "sdk.handshake",
                "sdk.source",
                "session.background",
                "session.focus",
                "session.reconnect",
                "session.subscribe",
            ] {
                assert!(capabilities.iter().any(|c| c == cap), "missing {cap}: {capabilities:?}");
            }
            assert!(!capabilities.iter().any(|c| c.starts_with("mcp.")), "{capabilities:?}");
        }
        other => panic!("unexpected hello response: {other:?}"),
    }

    // Mismatched protocol versions get a structured error, not a panic.
    let (code, message) = expect_error(
        call(
            &state,
            Request::SystemHello {
                client_name: "rabby-sdk".into(),
                client_source: ClientSource::Sdk,
                protocol_version: PROTOCOL_VERSION + 1,
            },
        )
        .await,
    );
    assert_eq!(code, "unsupported_protocol_version");
    assert!(message.contains("protocol version"), "unexpected message: {message}");
}


/// Real WSL acceptance through Core's session.open/input/snapshot/resize/
/// close path. Requires a WSL distribution (`PT_WSL_TEST_DISTRO`, default
/// Ubuntu-24.04) and root access; run scripts/runtime/run-wsl-e2e.sh.
#[cfg(windows)]
#[tokio::test]
#[ignore = "requires WSL (PT_WSL_TEST_DISTRO); run scripts/runtime/run-wsl-e2e.sh"]
async fn session_open_wsl_real_distro_input_snapshot_resize_close() {
    let distro = std::env::var("PT_WSL_TEST_DISTRO").unwrap_or_else(|_| "Ubuntu-24.04".into());
    let yaml = format!(
        "schema_version: 1\nid: wsl-core-real\nkind: terminal\nconnection:\n  type: wsl\n  distro: {distro}\n  username: root\n  shell:\n    program: bash\n    args: [\"-l\"]\n  cwd: \"~\"\n  env:\n    PT_WSL_CORE_ENV: core-wsl-env\n"
    );
    let (_dir, state) = core_state(&[("wsl-core-real.yaml", yaml.as_str())]);
    let response = call(
        &state,
        Request::SessionOpen { profile_id: "wsl-core-real".into(), background: false },
    )
    .await;
    let info = match response {
        Response::Session(info) => info,
        other => panic!("expected WSL session, got {other:?}"),
    };
    assert_eq!(info.connection_type, ConnectionType::Wsl);
    assert_eq!(state.supervisor.session_count(), 1);

    let response = call(
        &state,
        Request::SessionInput {
            session_id: info.id.clone(),
            target: Target::Session(info.id.clone()),
            data_base64: BASE64.encode(b"uname -a; echo \"WSL_CORE_OK $PT_WSL_CORE_ENV\"; pwd\r"),
            source: ClientSource::Cli,
        },
    )
    .await;
    assert!(matches!(response, Response::Ok), "unexpected input response: {response:?}");

    let mut matched = false;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
    while tokio::time::Instant::now() < deadline {
        let snap = state.supervisor.snapshot(&info.id).await.unwrap();
        let text = snapshot_text(&snap);
        if text.contains("WSL_CORE_OK core-wsl-env") && text.contains("Linux") {
            matched = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(matched, "WSL output not rendered in terminal snapshot");

    let response = call(
        &state,
        Request::SessionResize {
            session_id: info.id.clone(),
            cols: 120,
            rows: 40,
            pixel_width: 0,
            pixel_height: 0,
        },
    )
    .await;
    assert!(matches!(response, Response::Ok), "unexpected resize response: {response:?}");
    let snap = state.supervisor.snapshot(&info.id).await.unwrap();
    assert_eq!((snap.cols, snap.rows), (120, 40));

    let response = call(&state, Request::SessionClose { session_id: info.id }).await;
    assert!(matches!(response, Response::Ok), "unexpected close response: {response:?}");
    assert_eq!(state.supervisor.session_count(), 0);
}


#[tokio::test]
async fn session_open_serial_missing_device_and_config_errors() {
    #[cfg(windows)]
    let device = "COM_DOES_NOT_EXIST_999";
    #[cfg(not(windows))]
    let device = "/dev/pt_missing_core_serial";
    let missing = format!(
        "schema_version: 1\nid: serial-missing\nkind: terminal\nconnection:\n  type: serial\n  device: {device}\n  baud_rate: 115200\n"
    );
    let bad_cfg = "schema_version: 1\nid: serial-bad\nkind: terminal\nconnection:\n  type: serial\n  device: COM3\n  baud_rate: 0\n";
    let (_dir, state) = core_state(&[
        ("serial-missing.yaml", missing.as_str()),
        ("serial-bad.yaml", bad_cfg),
    ]);
    let (code, message) = expect_error(
        call(&state, Request::SessionOpen { profile_id: "serial-missing".into(), background: false }).await,
    );
    assert_eq!(code, "serial_open_failed");
    assert!(message.contains(device), "unexpected message: {message}");

    let (code, message) = expect_error(
        call(&state, Request::SessionOpen { profile_id: "serial-bad".into(), background: false }).await,
    );
    assert_eq!(code, "serial_config_error");
    assert!(message.contains("baud_rate"), "unexpected message: {message}");
    assert_eq!(state.supervisor.session_count(), 0);
}


#[test]
fn bounded_serial_open_retry_retries_only_transient_errors() {
    let mut sleeps = Vec::new();
    let mut calls = 0;
    let result: Result<&str, (&str, u32)> = open_with_bounded_retry(
        4,
        |err: &&str| *err == "busy",
        |delay| sleeps.push(delay),
        || {
            calls += 1;
            if calls < 3 {
                Err("busy")
            } else {
                Ok("open")
            }
        },
    );
    assert_eq!(result, Ok("open"));
    assert_eq!(calls, 3);
    assert_eq!(
        sleeps,
        vec![
            Duration::from_millis(SERIAL_OPEN_RETRY_BASE_DELAY_MS),
            Duration::from_millis(SERIAL_OPEN_RETRY_BASE_DELAY_MS * 2),
        ]
    );

    // Permanent errors fail immediately without sleeping.
    let mut sleeps = Vec::new();
    let mut calls = 0;
    let result: Result<&str, (&str, u32)> = open_with_bounded_retry(
        5,
        |err: &&str| *err == "busy",
        |delay| sleeps.push(delay),
        || {
            calls += 1;
            Err("missing")
        },
    );
    assert_eq!(result, Err(("missing", 1)));
    assert_eq!(calls, 1);
    assert!(sleeps.is_empty());

    // Transient failures stop after the attempt budget.
    let mut sleeps = Vec::new();
    let mut calls = 0;
    let result: Result<&str, (&str, u32)> = open_with_bounded_retry(
        5,
        |err: &&str| *err == "busy",
        |delay| sleeps.push(delay),
        || {
            calls += 1;
            Err("busy")
        },
    );
    assert_eq!(result, Err(("busy", 5)));
    assert_eq!(calls, 5);
    assert_eq!(sleeps.len(), 4);
    assert_eq!(sleeps.last().copied(), Some(Duration::from_millis(240)));
}


#[test]
fn serial_reconnect_spec_uses_latest_saved_profile() {
    let yaml = "schema_version: 1\nid: serial-board\nkind: terminal\nconnection:\n  type: serial\n  device: COM3\n  baud_rate: 115200\n";
    let (_dir, state) = core_state(&[("serial-board.yaml", yaml)]);
    let resolved = state.store.resolve("serial-board").unwrap();
    let fallback = SerialSpawnSpec::from_profile(&resolved.profile).unwrap();
    assert_eq!(fallback.baud_rate, 115_200);
    assert_eq!(fallback.encoding, rabby_adapter_serial::SerialEncoding::Utf8);

    let revision = state.store.entry("serial-board").unwrap().revision;
    let updated = yaml.replace("baud_rate: 115200", "baud_rate: 9600");
    state.store.save("serial-board", revision, &updated).unwrap();
    let spec = resolve_serial_reconnect_spec(&state.store, "serial-board", &fallback);
    assert_eq!(spec.baud_rate, 9600);
    assert_eq!(spec.device, "COM3");

    // Missing/malformed Profile falls back to the spec captured at open.
    let fallback_spec = resolve_serial_reconnect_spec(&state.store, "gone", &fallback);
    assert_eq!(fallback_spec.baud_rate, 115_200);
}


#[tokio::test]
async fn session_open_telnet_connect_and_config_errors() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let closed = format!(
        "schema_version: 1\nid: telnet-closed\nkind: terminal\nconnection:\n  type: telnet\n  host: 127.0.0.1\n  port: {port}\n  connect_timeout_seconds: 1\n"
    );
    let bad = "schema_version: 1\nid: telnet-bad\nkind: terminal\nconnection:\n  type: telnet\n  host: 127.0.0.1\n  port: 0\n";
    let (_dir, state) = core_state(&[
        ("telnet-closed.yaml", closed.as_str()),
        ("telnet-bad.yaml", bad),
    ]);
    let (code, message) = expect_error(
        call(&state, Request::SessionOpen { profile_id: "telnet-closed".into(), background: false }).await,
    );
    assert_eq!(code, "telnet_connect_failed");
    assert!(message.contains(&port.to_string()), "unexpected message: {message}");

    let (code, _) = expect_error(
        call(&state, Request::SessionOpen { profile_id: "telnet-bad".into(), background: false }).await,
    );
    assert_eq!(code, "telnet_config_error");
    assert_eq!(state.supervisor.session_count(), 0);
}


#[tokio::test]
async fn session_open_telnet_local_server_input_snapshot_close() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let Ok((mut socket, _)) = listener.accept().await else {
            return;
        };
        // Telnet negotiation (WILL ECHO, DO NAWS) mixed with banner data.
        let banner: &[u8] = &[
            255, 251, 1, b'w', b'e', b'l', b'c', b'o', b'm', b'e', b'\r', b'\n', 255, 253, 31,
        ];
        let _ = socket.write_all(banner).await;
        let mut buf = [0u8; 512];
        loop {
            match socket.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    let got_ping = buf[..n].windows(4).any(|w| w == b"ping");
                    if got_ping {
                        let _ = socket.write_all(b"pong\r\n").await;
                    }
                }
                Err(_) => break,
            }
        }
    });

    let yaml = format!(
        "schema_version: 1\nid: telnet-core-it\nkind: terminal\nconnection:\n  type: telnet\n  host: 127.0.0.1\n  port: {port}\n  connect_timeout_seconds: 5\n"
    );
    let (_dir, state) = core_state(&[("telnet-core-it.yaml", yaml.as_str())]);
    let response = call(
        &state,
        Request::SessionOpen { profile_id: "telnet-core-it".into(), background: false },
    )
    .await;
    let info = match response {
        Response::Session(info) => info,
        other => panic!("expected telnet session, got {other:?}"),
    };
    assert_eq!(info.connection_type, ConnectionType::Telnet);
    assert_eq!(state.supervisor.session_count(), 1);

    // Banner (with IAC bytes stripped) reaches the terminal snapshot.
    let mut saw_welcome = false;
    for _ in 0..100 {
        let snap = state.supervisor.snapshot(&info.id).await.unwrap();
        if snapshot_text(&snap).contains("welcome") {
            saw_welcome = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(saw_welcome, "telnet banner not rendered in terminal snapshot");

    // session.input -> telnet write -> server reply -> snapshot.
    let response = call(
        &state,
        Request::SessionInput {
            session_id: info.id.clone(),
            target: Target::Session(info.id.clone()),
            data_base64: BASE64.encode(b"ping\r"),
            source: ClientSource::Cli,
        },
    )
    .await;
    assert!(matches!(response, Response::Ok), "unexpected input response: {response:?}");

    let mut saw_pong = false;
    for _ in 0..150 {
        let snap = state.supervisor.snapshot(&info.id).await.unwrap();
        if snapshot_text(&snap).contains("pong") {
            saw_pong = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(saw_pong, "telnet reply not rendered in terminal snapshot");

    let response = call(
        &state,
        Request::SessionSnapshot { session_id: info.id.clone() },
    )
    .await;
    match response {
        Response::Snapshot(snap) => assert!(snapshot_text(&snap).contains("pong")),
        other => panic!("expected snapshot, got {other:?}"),
    }

    let response = call(&state, Request::SessionClose { session_id: info.id }).await;
    assert!(matches!(response, Response::Ok), "unexpected close response: {response:?}");
    assert_eq!(state.supervisor.session_count(), 0);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), server).await;
}


#[tokio::test]
async fn telnet_session_reconnects_after_transport_eof_via_core() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        // First connection: send a banner then drop to simulate a link failure.
        if let Ok((mut socket, _)) = listener.accept().await {
            let _ = socket.write_all(b"first-banner\r\n").await;
            let _ = socket.shutdown().await;
            drop(socket);
        }
        // Second connection: stays up, answers ping.
        if let Ok((mut socket, _)) = listener.accept().await {
            if socket.write_all(b"second-banner\r\n").await.is_err() {
                return;
            }
            let mut buf = [0u8; 512];
            loop {
                match socket.read(&mut buf).await {
                    Ok(0) => break,
                    Ok(n) => {
                        if buf[..n].windows(4).any(|w| w == b"ping") {
                            if socket.write_all(b"pong\r\n").await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
        }
    });

    let yaml = format!(
        "schema_version: 1\nid: telnet-reconnect-it\nkind: terminal\nconnection:\n  type: telnet\n  host: 127.0.0.1\n  port: {port}\n  connect_timeout_seconds: 5\nruntime:\n  reconnect:\n    enabled: true\n    max_retries: 3\n    initial_backoff_ms: 30\n    max_backoff_ms: 60\n"
    );
    let (_dir, state) = core_state(&[("telnet-reconnect-it.yaml", yaml.as_str())]);
    let mut events = state.supervisor.subscribe_events();
    let response = call(
        &state,
        Request::SessionOpen { profile_id: "telnet-reconnect-it".into(), background: false },
    )
    .await;
    let info = match response {
        Response::Session(info) => info,
        other => panic!("expected session, got {other:?}"),
    };
    assert_eq!(info.connection_type, ConnectionType::Telnet);

    let mut saw_states = Vec::new();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(6);
    loop {
        match tokio::time::timeout(std::time::Duration::from_millis(100), events.recv()).await {
            Ok(Ok(rabby_session::SupervisorEvent::StateChanged { session_id, state: st }))
                if session_id == info.id =>
            {
                saw_states.push(st);
            }
            _ => {}
        }
        let snap = state.supervisor.snapshot(&info.id).await.unwrap();
        let text = snapshot_text(&snap);
        let cur = state.supervisor.get_info(&info.id).unwrap().state;
        if text.contains("second-banner") && cur == rabby_protocol::SessionState::Connected {
            break;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("telnet session did not reconnect: state={cur:?} text={text:?} states={saw_states:?}");
        }
    }
    assert!(
        saw_states.contains(&rabby_protocol::SessionState::Disconnected),
        "missing Disconnected transition: {saw_states:?}"
    );
    assert!(
        saw_states.contains(&rabby_protocol::SessionState::Reconnecting),
        "missing Reconnecting transition: {saw_states:?}"
    );
    let snap = state.supervisor.snapshot(&info.id).await.unwrap();
    let text = snapshot_text(&snap);
    assert!(text.contains("first-banner"), "history lost after reconnect: {text}");
    assert!(text.contains("second-banner"), "new output missing: {text}");

    // Input works on the rebuilt transport.
    let response = call(
        &state,
        Request::SessionInput {
            session_id: info.id.clone(),
            target: Target::Session(info.id.clone()),
            data_base64: BASE64.encode(b"ping\r"),
            source: ClientSource::Cli,
        },
    )
    .await;
    assert!(matches!(response, Response::Ok), "unexpected input response: {response:?}");
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let snap = state.supervisor.snapshot(&info.id).await.unwrap();
        if snapshot_text(&snap).contains("pong") {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "pong not rendered after reconnect");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    let response = call(&state, Request::SessionClose { session_id: info.id }).await;
    assert!(matches!(response, Response::Ok));
    assert_eq!(state.supervisor.session_count(), 0);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), server).await;
}


#[tokio::test]
async fn local_session_process_exit_disconnects_and_reconnects_in_place() {
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", "args: [\"/Q\"]");
    #[cfg(not(windows))]
    let (program, args) = ("/bin/sh", "args: []");
    let yaml = format!(
        "schema_version: 1\nid: local-exit\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args}\nruntime:\n  reconnect:\n    enabled: true\n    max_retries: 5\n    initial_backoff_ms: 20\n    max_backoff_ms: 40\n"
    );
    let (_dir, state) = core_state(&[("local-exit.yaml", yaml.as_str())]);
    let response = call(&state, Request::SessionOpen { profile_id: "local-exit".into(), background: false }).await;
    let info = match response {
        Response::Session(info) => info,
        other => panic!("expected session, got {other:?}"),
    };
    assert!(!info.recording, "recording is off by default");
    let send = |text: String| {
        let state = Arc::clone(&state);
        let sid = info.id.clone();
        async move {
            match call(
                &state,
                Request::SessionInput {
                    session_id: sid.clone(),
                    target: Target::Session(sid),
                    data_base64: BASE64.encode(text.as_bytes()),
                    source: ClientSource::Cli,
                },
            )
            .await
            {
                Response::Ok => {}
                other => panic!("unexpected input response: {other:?}"),
            }
        }
    };
    let wait_text = |needle: &'static str| {
        let state = Arc::clone(&state);
        let sid = info.id.clone();
        async move {
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
            loop {
                let snap = state.supervisor.snapshot(&sid).await.unwrap();
                if snapshot_text(&snap).contains(needle) {
                    break;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "text '{needle}' never appeared; screen: {}",
                    snapshot_text(&snap)
                );
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
        }
    };
    send("echo FIRST_MARKER_1\r".into()).await;
    wait_text("FIRST_MARKER_1").await;

    // Stats count real I/O bytes and never leak contents.
    match call(&state, Request::SessionStats { session_id: info.id.clone() }).await {
        Response::SessionStats { stats, .. } => {
            assert!(stats.output_bytes > 0, "{stats:?}");
            assert!(stats.input_bytes > 0, "{stats:?}");
        }
        other => panic!("unexpected stats response: {other:?}"),
    }

    // Local PTY process exit becomes Disconnected (never Reconnecting or
    // Closed) so the session stays retryable while keeping its id/history.
    send("exit\r".into()).await;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
    loop {
        let cur = state.supervisor.get_info(&info.id).unwrap().state;
        if cur == rabby_protocol::SessionState::Disconnected {
            break;
        }
        assert_ne!(
            cur,
            rabby_protocol::SessionState::Reconnecting,
            "local PTY must not auto-reconnect even with runtime.reconnect.enabled"
        );
        assert_ne!(cur, rabby_protocol::SessionState::Closed, "local session must stay retryable");
        assert!(
            tokio::time::Instant::now() < deadline,
            "local session did not reach Disconnected (state={cur:?})"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    // Explicit reconnect keeps the same session id and reopens the shell.
    let first = match call(&state, Request::SessionReconnect { session_id: info.id.clone() }).await {
        Response::SessionReconnect { accepted, session } => {
            assert!(accepted);
            assert_eq!(session.id, info.id);
            session
        }
        other => panic!("unexpected reconnect response: {other:?}"),
    };
    assert_ne!(first.state, rabby_protocol::SessionState::Closed);
    // A duplicate click while reconnecting/connected is coalesced.
    let second = call(&state, Request::SessionReconnect { session_id: info.id.clone() }).await;
    assert!(matches!(second, Response::SessionReconnect { accepted: true, .. }));
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
    loop {
        let cur = state.supervisor.get_info(&info.id).unwrap().state;
        if cur == rabby_protocol::SessionState::Connected {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "local session did not reconnect (state={cur:?})"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(state.supervisor.session_count(), 1, "reconnect must not create a new session");
    send("echo SECOND_MARKER_2\r".into()).await;
    wait_text("FIRST_MARKER_1").await;
    wait_text("SECOND_MARKER_2").await;

    // Unknown session reports structured not_found.
    match call(&state, Request::SessionReconnect { session_id: "s-missing".into() }).await {
        Response::Error { code, .. } => assert_eq!(code, "not_found"),
        other => panic!("unexpected reconnect error response: {other:?}"),
    }
    let response = call(&state, Request::SessionClose { session_id: info.id }).await;
    assert!(matches!(response, Response::Ok));
    assert_eq!(state.supervisor.session_count(), 0);
}

#[tokio::test]
async fn gui_session_open_retains_failed_telnet_session_for_reconnect() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let yaml = format!(
        "schema_version: 1\nid: telnet-gui-fail\nkind: terminal\nconnection:\n  type: telnet\n  host: 127.0.0.1\n  port: {port}\n  connect_timeout_seconds: 1\n"
    );
    let (_dir, state) = core_state(&[("telnet-gui-fail.yaml", yaml.as_str())]);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();

    // GUI-originated initial connection failure retains a real Failed session.
    let mut gui = ClientConnection {
        source: Some(ClientSource::Gui),
        ..Default::default()
    };
    let response = state
        .handle_client(
            1,
            Request::SessionOpen {
                profile_id: "telnet-gui-fail".into(),
                background: false,
            },
            &tx,
            &mut gui,
        )
        .await;
    let info = match response {
        Response::Error {
            code,
            message,
            details,
        } => {
            assert_eq!(code, "telnet_connect_failed");
            assert!(message.contains(&port.to_string()), "unexpected message: {message}");
            retained_session_from_details(details.as_ref().expect("details"))
                .expect("retained failed session info")
        }
        other => panic!("expected retained failed error response, got {other:?}"),
    };
    assert_eq!(info.state, rabby_protocol::SessionState::Failed);
    assert_eq!(info.connection_type, ConnectionType::Telnet);
    assert_eq!(state.supervisor.session_count(), 1);
    assert_eq!(
        state.supervisor.get_info(&info.id).unwrap().state,
        rabby_protocol::SessionState::Failed
    );

    // CLI/MCP/SDK keep error-only semantics and create no session.
    let mut cli = ClientConnection {
        source: Some(ClientSource::Cli),
        ..Default::default()
    };
    let cli_response = state
        .handle_client(
            2,
            Request::SessionOpen {
                profile_id: "telnet-gui-fail".into(),
                background: false,
            },
            &tx,
            &mut cli,
        )
        .await;
    match cli_response {
        Response::Error {
            code, details, ..
        } => {
            assert_eq!(code, "telnet_connect_failed");
            assert!(
                details.is_none(),
                "CLI open must not retain a failed session: {details:?}"
            );
        }
        other => panic!("expected CLI error response, got {other:?}"),
    }
    assert_eq!(state.supervisor.session_count(), 1);

    // Reconnect targets the same retained session id; the closed port fails
    // again and leaves it retryable in Failed state.
    match call(
        &state,
        Request::SessionReconnect {
            session_id: info.id.clone(),
        },
    )
    .await
    {
        Response::SessionReconnect { accepted, session } => {
            assert!(accepted);
            assert_eq!(session.id, info.id);
        }
        other => panic!("unexpected reconnect response: {other:?}"),
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let current = state.supervisor.get_info(&info.id).unwrap().state;
        if current == rabby_protocol::SessionState::Failed {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "retained failed session did not settle back to Failed (state={current:?})"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(state.supervisor.session_count(), 1);
    assert!(matches!(
        call(&state, Request::SessionClose { session_id: info.id }).await,
        Response::Ok
    ));
    assert_eq!(state.supervisor.session_count(), 0);
}
