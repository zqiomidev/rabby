use super::*;


#[tokio::test]
async fn dynamic_socks5_forward_connect_and_unsupported_command() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (port, state, server_task) = start_multi_test_server().await;
    let (echo_port, echo_task) = start_echo_server().await;
    let socks_port = free_port().await;
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("id_ed25519");
    std::fs::write(&key_path, CLIENT_KEY_PEM).unwrap();
    let known = dir.path().join("known_hosts");
    std::fs::write(
        &known,
        format!("[127.0.0.1]:{port} ssh-ed25519 {SERVER_PUB_B64}\n"),
    )
    .unwrap();
    let forwards =
        format!("  forwards:\n    dynamic:\n      - bind: 127.0.0.1:{socks_port}\n");
    let profile = forward_profile(port, &key_path, &known, &forwards);
    let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    let mut adapter = SshAdapter::connect(&spec).await.unwrap();

    // CONNECT 127.0.0.1:echo_port through the SOCKS5 proxy.
    let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", socks_port))
        .await
        .unwrap();
    socket.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
    let mut greeting = [0u8; 2];
    socket.read_exact(&mut greeting).await.unwrap();
    assert_eq!(greeting, [0x05, 0x00]);
    let mut request = vec![0x05, 0x01, 0x00, 0x01];
    request.extend_from_slice(&[127, 0, 0, 1]);
    request.extend_from_slice(&echo_port.to_be_bytes());
    socket.write_all(&request).await.unwrap();
    let mut reply = [0u8; 10];
    socket.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply[..2], &[0x05, 0x00]);
    socket.write_all(b"socks-ping").await.unwrap();
    let mut buf = [0u8; 10];
    socket.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"socks-ping");
    // Domain-name CONNECT form is also accepted.
    let mut socket2 = tokio::net::TcpStream::connect(("127.0.0.1", socks_port))
        .await
        .unwrap();
    socket2.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
    socket2.read_exact(&mut greeting).await.unwrap();
    let domain = b"localhost";
    let mut request = vec![0x05, 0x01, 0x00, 0x03, domain.len() as u8];
    request.extend_from_slice(domain);
    request.extend_from_slice(&echo_port.to_be_bytes());
    socket2.write_all(&request).await.unwrap();
    socket2.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply[..2], &[0x05, 0x00]);
    socket2.write_all(b"domain-ok").await.unwrap();
    let mut buf = [0u8; 9];
    socket2.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"domain-ok");

    // BIND (0x02) is not supported: reply 0x07 command not supported.
    let mut socket3 = tokio::net::TcpStream::connect(("127.0.0.1", socks_port))
        .await
        .unwrap();
    socket3.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
    socket3.read_exact(&mut greeting).await.unwrap();
    socket3
        .write_all(&[0x05, 0x02, 0x00, 0x01, 127, 0, 0, 1, 0, 80])
        .await
        .unwrap();
    socket3.read_exact(&mut reply).await.unwrap();
    assert_eq!(reply[0], 0x05);
    assert_eq!(reply[1], 0x07);
    assert!(state
        .direct_tcpip_calls
        .lock()
        .unwrap()
        .iter()
        .any(|(host, p)| host == "127.0.0.1" && *p == u32::from(echo_port)));
    adapter.close().await.unwrap();
    wait_until_connect_fails(socks_port).await;
    server_task.abort();
    echo_task.abort();
}


#[tokio::test]
async fn transport_reconnect_reestablishes_session_with_backoff() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server_key = russh::keys::PrivateKey::from_openssh(SERVER_KEY_PEM).unwrap();
    let mut config = russh::server::Config::default();
    config.keys = vec![server_key];
    config.inactivity_timeout = Some(Duration::from_secs(15));
    let config = Arc::new(config);
    let server_task = tokio::spawn(async move {
        let mut index = 0usize;
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let config = Arc::clone(&config);
            let handler = ReconnectServer { index };
            index += 1;
            tokio::spawn(async move {
                if let Ok(running) = russh::server::run_stream(config, stream, handler).await {
                    let _ = running.await;
                }
            });
        }
    });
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
        "schema_version: 1\nid: ssh-reconnect\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  port: {port}\n  username: dev\n  connect_timeout_seconds: 3\n  auth:\n    method: private_key\n    private_keys:\n      - '{}'\n  known_hosts:\n    policy: strict\n    path: '{}'\nruntime:\n  reconnect:\n    enabled: true\n    max_retries: 3\n    initial_backoff_ms: 10\n    max_backoff_ms: 50\n",
        key_path.display(),
        known.display()
    );
    let profile = rabby_profile::from_value(
        rabby_profile::parse::parse(&yaml, rabby_profile::Format::Yaml, "ssh-reconnect.yaml")
            .unwrap()
            .value,
    )
    .unwrap();
    let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    assert!(spec.reconnect.unwrap().enabled);
    let mut adapter = SshAdapter::connect(&spec).await.unwrap();
    let first = read_until(&mut adapter, b"welcome-0").await;
    assert!(String::from_utf8_lossy(&first).contains("welcome-0"));
    // Ask the server to drop the TCP transport; adapter should reconnect
    // and receive the second connection's banner without read_bytes EOF.
    adapter.write_bytes(b"drop-transport\r").await.unwrap();
    let second = read_until(&mut adapter, b"welcome-1").await;
    assert!(String::from_utf8_lossy(&second).contains("welcome-1"));
    assert_eq!(adapter.status(), TransportStatus::Connected);
    adapter.close().await.unwrap();
    server_task.abort();
}


#[test]
fn algorithms_apply_to_russh_preferences_in_order() {
    let mut config = client::Config::default();
    let spec = SshAlgorithmsSpec {
        ciphers: vec!["aes256-gcm@openssh.com".into(), "aes128-ctr".into()],
        kex: vec!["curve25519-sha256".into(), "ecdh-sha2-nistp256".into()],
        hmac: vec!["hmac-sha2-512".into(), "hmac-sha2-256".into()],
        host_keys: vec!["ssh-ed25519".into(), "rsa-sha2-512".into()],
        compression: vec!["zlib".into(), "none".into()],
    };
    apply_algorithms(&mut config, Some(&spec)).unwrap();
    assert_eq!(
        config
            .preferred
            .cipher
            .iter()
            .map(|name| name.as_ref().to_string())
            .collect::<Vec<_>>(),
        vec!["aes256-gcm@openssh.com", "aes128-ctr"]
    );
    assert_eq!(
        config
            .preferred
            .kex
            .iter()
            .map(|name| name.as_ref().to_string())
            .collect::<Vec<_>>(),
        vec!["curve25519-sha256", "ecdh-sha2-nistp256"]
    );
    assert_eq!(
        config
            .preferred
            .mac
            .iter()
            .map(|name| name.as_ref().to_string())
            .collect::<Vec<_>>(),
        vec!["hmac-sha2-512", "hmac-sha2-256"]
    );
    assert_eq!(
        config
            .preferred
            .key
            .iter()
            .map(|algo| algo.to_string())
            .collect::<Vec<_>>(),
        vec!["ssh-ed25519", "rsa-sha2-512"]
    );
    assert_eq!(
        config
            .preferred
            .compression
            .iter()
            .map(|name| name.as_ref().to_string())
            .collect::<Vec<_>>(),
        vec!["zlib", "none"]
    );

    // Empty lists leave the corresponding defaults untouched.
    let mut defaults = client::Config::default();
    let defaults_snapshot = defaults.preferred.clone();
    apply_algorithms(
        &mut defaults,
        Some(&SshAlgorithmsSpec::default()),
    )
    .unwrap();
    assert_eq!(defaults.preferred.cipher, defaults_snapshot.cipher);
    assert_eq!(defaults.preferred.kex, defaults_snapshot.kex);
    assert_eq!(defaults.preferred.mac, defaults_snapshot.mac);
    assert_eq!(defaults.preferred.key, defaults_snapshot.key);
    assert_eq!(defaults.preferred.compression, defaults_snapshot.compression);

    // Unknown names are rejected explicitly.
    for (field, bad) in [
        ("ciphers", "no-such-cipher"),
        ("kex", "no-such-kex"),
        ("hmac", "no-such-hmac"),
        ("host_keys", "ssh-dss"),
        ("compression", "no-such-compression"),
    ] {
        let mut spec = SshAlgorithmsSpec::default();
        match field {
            "ciphers" => spec.ciphers = vec![bad.into()],
            "kex" => spec.kex = vec![bad.into()],
            "hmac" => spec.hmac = vec![bad.into()],
            "host_keys" => spec.host_keys = vec![bad.into()],
            _ => spec.compression = vec![bad.into()],
        }
        let mut config = client::Config::default();
        let err = apply_algorithms(&mut config, Some(&spec)).unwrap_err();
        assert_eq!(err.code(), "ssh_config_error", "field: {field}");
    }
}


#[tokio::test]
async fn socks5_proxy_connect_reaches_ssh_server() {
    let (ssh_port, _state, server_task) = start_test_server().await;
    let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_port = proxy_listener.local_addr().unwrap().port();
    let proxy_task = tokio::spawn(async move {
        let (mut client, _) = proxy_listener.accept().await.unwrap();
        // Act as a SOCKS5 server: no-auth greeting and IPv4 CONNECT.
        let mut greeting = [0u8; 3];
        tokio::io::AsyncReadExt::read_exact(&mut client, &mut greeting)
            .await
            .unwrap();
        assert_eq!(greeting, [0x05, 0x01, 0x00]);
        tokio::io::AsyncWriteExt::write_all(&mut client, &[0x05, 0x00])
            .await
            .unwrap();
        let mut req = [0u8; 10];
        tokio::io::AsyncReadExt::read_exact(&mut client, &mut req)
            .await
            .unwrap();
        assert_eq!(req[0], 0x05);
        assert_eq!(req[1], 0x01);
        assert_eq!(req[3], 0x01);
        let port = u16::from_be_bytes([req[8], req[9]]);
        let upstream = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        tokio::io::AsyncWriteExt::write_all(
            &mut client,
            &[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0],
        )
        .await
        .unwrap();
        let mut upstream = upstream;
        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
    });

    let (spec, _dir) = ssh_key_profile(
        "127.0.0.1",
        ssh_port,
        &format!(
            "  socks_proxy_host: 127.0.0.1\n  socks_proxy_port: {proxy_port}\n"
        ),
    )
    .await;
    let mut adapter = SshAdapter::connect(&spec).await.unwrap();
    let welcome = read_until(&mut adapter, b"welcome").await;
    assert!(String::from_utf8_lossy(&welcome).contains("welcome"));
    adapter.close().await.unwrap();
    proxy_task.abort();
    server_task.abort();
}


#[tokio::test]
async fn http_proxy_connect_reaches_ssh_server() {
    let (ssh_port, _state, server_task) = start_test_server().await;
    let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_port = proxy_listener.local_addr().unwrap().port();
    let proxy_task = tokio::spawn(async move {
        let (mut client, _) = proxy_listener.accept().await.unwrap();
        let mut buf = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            tokio::io::AsyncReadExt::read_exact(&mut client, &mut byte)
                .await
                .unwrap();
            buf.push(byte[0]);
            if buf.ends_with(b"\r\n\r\n") {
                break;
            }
        }
        let request = String::from_utf8_lossy(&buf).to_string();
        assert!(request.contains(&format!(":{ssh_port} ")), "{request}");
        tokio::io::AsyncWriteExt::write_all(
            &mut client,
            b"HTTP/1.1 200 Connection Established\r\n\r\n",
        )
        .await
        .unwrap();
        let upstream = tokio::net::TcpStream::connect(("127.0.0.1", ssh_port))
            .await
            .unwrap();
        let mut upstream = upstream;
        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
    });

    let (spec, _dir) = ssh_key_profile(
        "127.0.0.1",
        ssh_port,
        &format!(
            "  http_proxy_host: 127.0.0.1\n  http_proxy_port: {proxy_port}\n"
        ),
    )
    .await;
    let mut adapter = SshAdapter::connect(&spec).await.unwrap();
    let welcome = read_until(&mut adapter, b"welcome").await;
    assert!(String::from_utf8_lossy(&welcome).contains("welcome"));
    adapter.close().await.unwrap();
    proxy_task.abort();
    server_task.abort();
}


#[tokio::test]
async fn sftp_subsystem_rejection_and_early_close_map_to_sftp_unsupported() {
    for mode in [SubsystemMode::Reject, SubsystemMode::Close] {
        let (port, state, server_task) = start_test_server_with_subsystem(mode).await;
        let dir = tempfile::tempdir().unwrap();
        let key_path = dir.path().join("id_ed25519");
        std::fs::write(&key_path, CLIENT_KEY_PEM).unwrap();
        let known = dir.path().join("known_hosts");
        std::fs::write(
            &known,
            format!("[127.0.0.1]:{port} ssh-ed25519 {SERVER_PUB_B64}\n"),
        )
        .unwrap();
        let profile = it_profile(port, "dev", &key_path, &known, "strict", None);
        let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
        let started = tokio::time::Instant::now();
        let err = match crate::sftp::SftpSession::connect(&spec, &SecretResolver::default()).await
        {
            Ok(_) => panic!("expected subsystem rejection ({mode:?})"),
            Err(e) => e,
        };
        assert_eq!(err.code(), "sftp_unsupported", "mode {mode:?}: {err}");
        let message = err.to_string();
        assert!(message.contains("sftp"), "{message}");
        assert!(message.contains("rabby scp"), "{message}");
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "subsystem rejection must fail immediately, not wait for the connect timeout ({mode:?})"
        );
        wait_for(
            || {
                state
                    .subsystem_requests
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|name| name == "sftp")
            },
            "subsystem request",
        )
        .await;
        server_task.abort();
    }
}


#[tokio::test]
async fn sftp_silent_or_stalled_subsystem_setup_is_bounded() {
    // A server that never answers the subsystem request, or accepts it but
    // never sends SSH_FXP_VERSION, must fail as sftp_connect_failed within the
    // connect timeout instead of hanging the caller forever.
    for mode in [SubsystemMode::Silent, SubsystemMode::AcceptNoVersion] {
        let (port, _state, server_task) = start_test_server_with_subsystem(mode).await;
        let dir = tempfile::tempdir().unwrap();
        let key_path = dir.path().join("id_ed25519");
        std::fs::write(&key_path, CLIENT_KEY_PEM).unwrap();
        let known = dir.path().join("known_hosts");
        std::fs::write(
            &known,
            format!("[127.0.0.1]:{port} ssh-ed25519 {SERVER_PUB_B64}\n"),
        )
        .unwrap();
        let profile = it_profile(port, "dev", &key_path, &known, "strict", None);
        let mut spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
        spec.connect_timeout = Duration::from_millis(350);
        let started = tokio::time::Instant::now();
        let err = match crate::sftp::SftpSession::connect(&spec, &SecretResolver::default()).await
        {
            Ok(_) => panic!("expected bounded setup failure ({mode:?})"),
            Err(e) => e,
        };
        assert_eq!(err.code(), "sftp_connect_failed", "mode {mode:?}: {err}");
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "unresponsive subsystem setup must be bounded by connect_timeout ({mode:?})"
        );
        server_task.abort();
    }
}

#[tokio::test]
async fn sftp_stalled_channel_request_times_out_and_poisons_client() {
    let (port, _state, server_task) =
        start_test_server_with_subsystem(SubsystemMode::StallAfterHandshake).await;
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("id_ed25519");
    std::fs::write(&key_path, CLIENT_KEY_PEM).unwrap();
    let known = dir.path().join("known_hosts");
    std::fs::write(
        &known,
        format!("[127.0.0.1]:{port} ssh-ed25519 {SERVER_PUB_B64}\n"),
    )
    .unwrap();
    let profile = it_profile(port, "dev", &key_path, &known, "strict", None);
    let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    let session = crate::sftp::SftpSession::connect_with_operation_timeout(
        &spec,
        &SecretResolver::default(),
        Duration::from_millis(250),
    )
    .await
    .unwrap();
    let client = session.client();
    let started = tokio::time::Instant::now();
    let err = client.realpath(".").await.expect_err("stalled server must time out");
    assert_eq!(err.code(), "sftp_connection_lost", "{err}");
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(client.is_closed());
    // After poisoning, subsequent requests fail immediately instead of waiting
    // again on the channel mutex.
    let started = tokio::time::Instant::now();
    let err = client.stat("/", false).await.expect_err("closed client must fail");
    assert_eq!(err.code(), "sftp_connection_lost", "{err}");
    assert!(started.elapsed() < Duration::from_millis(200));
    session.disconnect().await;
    server_task.abort();
}

#[tokio::test]
async fn sftp_connect_failure_is_distinct_from_unsupported() {
    // Connection setup errors use sftp_connect_failed, never the
    // subsystem-rejection code `sftp_unsupported`.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("id_ed25519");
    std::fs::write(&key_path, CLIENT_KEY_PEM).unwrap();
    let known = dir.path().join("known_hosts");
    std::fs::write(&known, "").unwrap();
    let profile = it_profile(port, "dev", &key_path, &known, "accept-new", None);
    let mut spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    spec.connect_timeout = Duration::from_millis(800);
    let err = match crate::sftp::SftpSession::connect(&spec, &SecretResolver::default()).await {
        Ok(_) => panic!("expected SFTP connect failure"),
        Err(e) => e,
    };
    assert_eq!(err.code(), "sftp_connect_failed", "{err}");
    assert!(!err.to_string().contains("rabby scp"), "{err}");
}
