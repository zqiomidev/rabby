use super::*;

use rabby_profile::Profile;

use russh::client::Handler;

use russh::keys::PublicKey;


fn ssh_profile(extra_connection: &str) -> Profile {
    let yaml = format!(
        "schema_version: 1\nid: ssh-test\nkind: terminal\nconnection:\n  type: ssh\n  host: example.com\n  username: dev\n{extra_connection}"
    );
    let parsed = rabby_profile::parse::parse(&yaml, rabby_profile::Format::Yaml, "ssh-test.yaml").unwrap();
    rabby_profile::from_value(parsed.value).unwrap()
}


fn key_a_text() -> &'static str {
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILIG2T/B0l0gaqj3puu510tu9N1OkQ4znY3LYuEm5zCF"
}

fn key_b_text() -> &'static str {
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ"
}

fn key_a() -> PublicKey {
    PublicKey::from_openssh(key_a_text()).unwrap()
}

fn key_b() -> PublicKey {
    PublicKey::from_openssh(key_b_text()).unwrap()
}


fn handler(policy: KnownHostsPolicy, path: PathBuf, contents: &str) -> ClientHandler {
    std::fs::write(&path, contents).unwrap();
    let entries = known_hosts::load(&path).unwrap();
    ClientHandler {
        host: "example.com".into(),
        port: 22,
        known_hosts_path: path,
        policy,
        entries,
        remote_forwards: Arc::new(Mutex::new(HashMap::new())),
        agent_forward: false,
        x11: None,
        progress: None,
    }
}


// ---------------------------------------------------------------------
// In-process russh server integration tests (no external network).
// ---------------------------------------------------------------------

// Throwaway ed25519 test keys generated for this test suite only.
const CLIENT_KEY_PEM: &str = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW\nQyNTUxOQAAACAWUEXPx7EUXDPvqf15sKzcJjR/o1t8hPh8qn9En3op/AAAAJhgqjCCYKow\nggAAAAtzc2gtZWQyNTUxOQAAACAWUEXPx7EUXDPvqf15sKzcJjR/o1t8hPh8qn9En3op/A\nAAAEDwnO8av67mtrGjppS5zLZRSxf9paW8/OznD100B/l52RZQRc/HsRRcM++p/XmwrNwm\nNH+jW3yE+Hyqf0Sfein8AAAADnB0LXRlc3QtY2xpZW50AQIDBAUGBw==\n-----END OPENSSH PRIVATE KEY-----\n";

const SERVER_KEY_PEM: &str = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW\nQyNTUxOQAAACDLh9IpGneiMTjvGScxuistRCVMH5pXP3x9wTJfTpMgXAAAAJh3YF75d2Be\n+QAAAAtzc2gtZWQyNTUxOQAAACDLh9IpGneiMTjvGScxuistRCVMH5pXP3x9wTJfTpMgXA\nAAAEDjyTnTXUPw2+KRG+YdfM/xZchxVt/2EF7CKmc231fE1cuH0ikad6IxOO8ZJzG6Ky1E\nJUwfmlc/fH3BMl9OkyBcAAAADnB0LXRlc3Qtc2VydmVyAQIDBAUGBw==\n-----END OPENSSH PRIVATE KEY-----\n";

const SERVER_PUB_B64: &str =
    "AAAAC3NzaC1lZDI1NTE5AAAAIMuH0ikad6IxOO8ZJzG6Ky1EJUwfmlc/fH3BMl9OkyBc";


#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubsystemMode {
    Accept,
    /// Accept the subsystem request, never send `SSH_FXP_VERSION`.
    AcceptNoVersion,
    /// Never reply to the subsystem request (withholds reply until client gives up).
    Silent,
    Reject,
    Close,
    /// Accept the subsystem request, send v3 `SSH_FXP_VERSION`, then ignore
    /// all subsequent SFTP requests (stalled mid-session server).
    StallAfterHandshake,
}


impl Default for SubsystemMode {
    fn default() -> Self {
        Self::Accept
    }
}


#[derive(Default)]
struct ServerState {
    pty: std::sync::Mutex<Option<(String, u32, u32)>>,
    resizes: std::sync::Mutex<Vec<(u32, u32, u32, u32)>>,
    received: std::sync::Mutex<Vec<u8>>,
    direct_tcpip_calls: std::sync::Mutex<Vec<(String, u32)>>,
    tcpip_forward_calls: std::sync::Mutex<Vec<(String, u32)>>,
    cancel_tcpip_forward_calls: std::sync::Mutex<Vec<(String, u32)>>,
    remote_forward_listeners: std::sync::Mutex<HashMap<u32, JoinHandle<()>>>,
    subsystem_mode: std::sync::Mutex<SubsystemMode>,
    subsystem_requests: std::sync::Mutex<Vec<String>>,
}


const KI_PASSWORD: &str = "ki-secret-2026";


struct TestServer {
    state: Arc<ServerState>,
    ki_round: u8,
}


impl russh::server::Handler for TestServer {
    type Error = russh::Error;

    async fn auth_publickey(
        &mut self,
        user: &str,
        _key: russh::server::VerifiedPublicKey<'_>,
    ) -> Result<russh::server::Auth, Self::Error> {
        Ok(if user == "dev" {
            russh::server::Auth::Accept
        } else {
            russh::server::Auth::reject()
        })
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        user: &str,
        _submethods: &str,
        response: Option<russh::server::Response<'a>>,
    ) -> Result<russh::server::Auth, Self::Error> {
        if user != "dev" {
            return Ok(russh::server::Auth::reject());
        }
        let Some(response) = response else {
            self.ki_round = 1;
            return Ok(russh::server::Auth::Partial {
                name: "password".into(),
                instructions: "Round 1: password".into(),
                prompts: vec![("Password: ".into(), false)].into(),
            });
        };
        let answers: Vec<String> = response
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .collect();
        match self.ki_round {
            1 if answers == vec![KI_PASSWORD.to_string()] => {
                self.ki_round = 2;
                Ok(russh::server::Auth::Partial {
                    name: "verify".into(),
                    instructions: "Round 2: verification".into(),
                    prompts: vec![
                        ("Verification: ".into(), false),
                        ("Confirmation: ".into(), false),
                    ]
                    .into(),
                })
            }
            2 if answers == vec![KI_PASSWORD.to_string(), KI_PASSWORD.to_string()] => {
                Ok(russh::server::Auth::Accept)
            }
            _ => Ok(russh::server::Auth::reject()),
        }
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: russh::Channel<russh::server::Msg>,
        host_to_connect: &str,
        port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: russh::server::ChannelOpenHandle,
        _session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        self.state
            .direct_tcpip_calls
            .lock()
            .unwrap()
            .push((host_to_connect.to_string(), port_to_connect));
        let destination = format!("{host_to_connect}:{port_to_connect}");
        let stream = tokio::time::timeout(
            Duration::from_secs(3),
            tokio::net::TcpStream::connect(&destination),
        )
        .await;
        match stream {
            Ok(Ok(stream)) => {
                reply.accept().await;
                tokio::spawn(async move {
                    let mut stream = stream;
                    let mut channel_stream = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut channel_stream)
                        .await;
                });
            }
            _ => reply.reject(russh::ChannelOpenFailure::ConnectFailed).await,
        }
        Ok(())
    }

    async fn tcpip_forward(
        &mut self,
        address: &str,
        port: &mut u32,
        session: &mut russh::server::Session,
    ) -> Result<bool, Self::Error> {
        let requested = *port;
        self.state
            .tcpip_forward_calls
            .lock()
            .unwrap()
            .push((address.to_string(), requested));
        let bind = format!("{address}:{requested}");
        let listener = match tokio::net::TcpListener::bind(&bind).await {
            Ok(listener) => listener,
            Err(_) => return Ok(false),
        };
        let actual_port = listener
            .local_addr()
            .map(|a| a.port())
            .unwrap_or(requested as u16);
        *port = u32::from(actual_port);
        let handle = session.handle();
        let address_owned = address.to_string();
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut tcp, peer)) = listener.accept().await else {
                    break;
                };
                let handle = handle.clone();
                let address = address_owned.clone();
                tokio::spawn(async move {
                    let Ok(channel) = handle
                        .channel_open_forwarded_tcpip(
                            address,
                            u32::from(actual_port),
                            peer.ip().to_string(),
                            u32::from(peer.port()),
                        )
                        .await
                    else {
                        return;
                    };
                    let mut channel_stream = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut tcp, &mut channel_stream)
                        .await;
                });
            }
        });
        self.state
            .remote_forward_listeners
            .lock()
            .unwrap()
            .insert(u32::from(actual_port), task);
        Ok(true)
    }

    async fn cancel_tcpip_forward(
        &mut self,
        address: &str,
        port: u32,
        _session: &mut russh::server::Session,
    ) -> Result<bool, Self::Error> {
        self.state
            .cancel_tcpip_forward_calls
            .lock()
            .unwrap()
            .push((address.to_string(), port));
        if let Some(task) = self
            .state
            .remote_forward_listeners
            .lock()
            .unwrap()
            .remove(&port)
        {
            task.abort();
        }
        Ok(true)
    }

    async fn channel_open_session(
        &mut self,
        channel: russh::Channel<russh::server::Msg>,
        reply: russh::server::ChannelOpenHandle,
        _session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        let state = Arc::clone(&self.state);
        tokio::spawn(async move {
            let (mut read_half, write_half) = channel.split();
            while let Some(msg) = read_half.wait().await {
                match msg {
                    ChannelMsg::Data { data } => {
                        state.received.lock().unwrap().extend_from_slice(&data);
                        let echo = matches!(
                            *state.subsystem_mode.lock().unwrap(),
                            SubsystemMode::Accept
                        );
                        if echo && write_half.data_bytes(data.to_vec()).await.is_err() {
                            break;
                        }
                    }
                    ChannelMsg::Eof | ChannelMsg::Close => break,
                    _ => {}
                }
            }
            let _ = write_half.eof().await;
        });
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: russh::ChannelId,
        term: &str,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(russh::Pty, u32)],
        session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        *self.state.pty.lock().unwrap() = Some((term.to_string(), col_width, row_height));
        session.channel_success(channel)?;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: russh::ChannelId,
        session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        let _ = session.data(channel, b"welcome\r\n".to_vec());
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel: russh::ChannelId,
        name: &str,
        session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        self.state
            .subsystem_requests
            .lock()
            .unwrap()
            .push(name.to_string());
        match *self.state.subsystem_mode.lock().unwrap() {
            SubsystemMode::Accept | SubsystemMode::AcceptNoVersion => {
                session.channel_success(channel)?;
            }
            SubsystemMode::Silent => {
                // Never reply: exercises the subsystem reply timeout.
            }
            SubsystemMode::Reject => {
                session.channel_failure(channel)?;
            }
            SubsystemMode::Close => {
                let _ = session.close(channel);
            }
            SubsystemMode::StallAfterHandshake => {
                session.channel_success(channel)?;
                // SSH_FXP_VERSION: length=5, type=2, version=3.
                let _ = session.data(channel, vec![0, 0, 0, 5, 2, 0, 0, 0, 3]);
            }
        }
        Ok(())
    }

    async fn window_change_request(
        &mut self,
        _channel: russh::ChannelId,
        col_width: u32,
        row_height: u32,
        pix_width: u32,
        pix_height: u32,
        _session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        self.state
            .resizes
            .lock()
            .unwrap()
            .push((col_width, row_height, pix_width, pix_height));
        Ok(())
    }
}


async fn start_test_server_with_subsystem(
    mode: SubsystemMode,
) -> (u16, Arc<ServerState>, tokio::task::JoinHandle<()>) {
    let (port, state, task) = start_test_server().await;
    *state.subsystem_mode.lock().unwrap() = mode;
    (port, state, task)
}


async fn start_test_server() -> (u16, Arc<ServerState>, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server_key = russh::keys::PrivateKey::from_openssh(SERVER_KEY_PEM).unwrap();
    let mut config = russh::server::Config::default();
    config.keys = vec![server_key];
    config.inactivity_timeout = Some(Duration::from_secs(15));
    let config = Arc::new(config);
    let state = Arc::new(ServerState::default());
    let task_state = Arc::clone(&state);
    let task = tokio::spawn(async move {
        if let Ok((stream, _)) = listener.accept().await {
            let handler = TestServer { state: task_state, ki_round: 0 };
            if let Ok(running) = russh::server::run_stream(config, stream, handler).await {
                let _ = running.await;
            }
        }
    });
    (port, state, task)
}


/// Accept-loop server backed by `TestServer` (one fresh handler per
/// connection) for tests that need more than one SSH connection.
async fn start_multi_test_server() -> (u16, Arc<ServerState>, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server_key = russh::keys::PrivateKey::from_openssh(SERVER_KEY_PEM).unwrap();
    let mut config = russh::server::Config::default();
    config.keys = vec![server_key];
    config.inactivity_timeout = Some(Duration::from_secs(15));
    let config = Arc::new(config);
    let state = Arc::new(ServerState::default());
    let task_state = Arc::clone(&state);
    let task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let config = Arc::clone(&config);
            let state = Arc::clone(&task_state);
            tokio::spawn(async move {
                let handler = TestServer { state, ki_round: 0 };
                if let Ok(running) = russh::server::run_stream(config, stream, handler).await {
                    let _ = running.await;
                }
            });
        }
    });
    (port, state, task)
}


// A server that completes the handshake and accepts auth, but never
// answers the channel-open request, so session setup hangs.
struct HangingServer;


impl russh::server::Handler for HangingServer {
    type Error = russh::Error;

    async fn auth_publickey(
        &mut self,
        _user: &str,
        _key: russh::server::VerifiedPublicKey<'_>,
    ) -> Result<russh::server::Auth, Self::Error> {
        Ok(russh::server::Auth::Accept)
    }

    async fn channel_open_session(
        &mut self,
        _channel: russh::Channel<russh::server::Msg>,
        _reply: russh::server::ChannelOpenHandle,
        _session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        std::future::pending::<()>().await;
        Ok(())
    }
}


async fn start_hanging_server() -> (u16, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server_key = russh::keys::PrivateKey::from_openssh(SERVER_KEY_PEM).unwrap();
    let mut config = russh::server::Config::default();
    config.keys = vec![server_key];
    config.inactivity_timeout = Some(Duration::from_secs(15));
    let config = Arc::new(config);
    let task = tokio::spawn(async move {
        if let Ok((stream, _)) = listener.accept().await {
            if let Ok(running) =
                russh::server::run_stream(config, stream, HangingServer).await
            {
                let _ = running.await;
            }
        }
    });
    (port, task)
}


fn it_profile(
    port: u16,
    username: &str,
    client_key_path: &Path,
    known_hosts_path: &Path,
    policy: &str,
    cwd: Option<&str>,
) -> Profile {
    let cwd_line = cwd.map(|c| format!("  cwd: '{c}'\n")).unwrap_or_default();
    let yaml = format!(
        "schema_version: 1\nid: ssh-it\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  port: {port}\n  username: {username}\n  connect_timeout_seconds: 5\n{cwd_line}  auth:\n    method: private_key\n    private_keys:\n      - '{}'\n  known_hosts:\n    policy: {policy}\n    path: '{}'\n",
        client_key_path.display(),
        known_hosts_path.display()
    );
    let parsed = rabby_profile::parse::parse(&yaml, rabby_profile::Format::Yaml, "ssh-it.yaml").unwrap();
    rabby_profile::from_value(parsed.value).unwrap()
}


async fn read_until(adapter: &mut SshAdapter, needle: &[u8]) -> Vec<u8> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut out = Vec::new();
    while !out.windows(needle.len()).any(|w| w == needle) {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out waiting for {:?}; collected {:?}",
            String::from_utf8_lossy(needle),
            String::from_utf8_lossy(&out)
        );
        match tokio::time::timeout(remaining, adapter.read_bytes()).await {
            Ok(Ok(Some(chunk))) => out.extend_from_slice(&chunk),
            Ok(Ok(None)) => panic!(
                "unexpected EOF; collected {:?}",
                String::from_utf8_lossy(&out)
            ),
            Ok(Err(e)) => panic!("read error: {e}"),
            Err(_) => panic!(
                "timed out waiting for {:?}; collected {:?}",
                String::from_utf8_lossy(needle),
                String::from_utf8_lossy(&out)
            ),
        }
    }
    out
}


async fn wait_for(mut cond: impl FnMut() -> bool, what: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !cond() {
        assert!(tokio::time::Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}


// ---------------------------------------------------------------------
// Host certificate, keyboard-interactive, agent, ProxyJump, forwarding
// and reconnect tests (all in-process, no external network).
// ---------------------------------------------------------------------

fn openssh_pub_line(pem: &str) -> String {
    let key = russh::keys::PrivateKey::from_openssh(pem).unwrap();
    let text = key.public_key().to_openssh().unwrap();
    let mut fields = text.split_whitespace();
    format!(
        "{} {}",
        fields.next().unwrap_or_default(),
        fields.next().unwrap_or_default()
    )
}


fn build_host_cert(
    signer_pem: &str,
    subject_pem: &str,
    cert_type: russh::keys::ssh_key::certificate::CertType,
    principals: &[&str],
    valid_after: u64,
    valid_before: u64,
) -> russh::keys::Certificate {
    use russh::keys::ssh_key::certificate::Builder;
    let signer = russh::keys::PrivateKey::from_openssh(signer_pem).unwrap();
    let subject = russh::keys::PrivateKey::from_openssh(subject_pem).unwrap();
    let mut builder = Builder::new(
        vec![7u8; 16],
        subject.public_key().clone(),
        valid_after,
        valid_before,
    )
    .unwrap();
    builder.cert_type(cert_type).unwrap();
    for principal in principals {
        builder.valid_principal(*principal).unwrap();
    }
    builder.sign(&signer).unwrap()
}


fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}


async fn start_cert_server(
    cert: russh::keys::Certificate,
) -> (u16, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server_key = russh::keys::PrivateKey::from_openssh(SERVER_KEY_PEM).unwrap();
    let mut config = russh::server::Config::default();
    config.keys = vec![server_key];
    config.certificates = vec![cert];
    config.inactivity_timeout = Some(Duration::from_secs(15));
    let config = Arc::new(config);
    let state = Arc::new(ServerState::default());
    let task = tokio::spawn(async move {
        if let Ok((stream, _)) = listener.accept().await {
            let handler = TestServer { state, ki_round: 0 };
            if let Ok(running) = russh::server::run_stream(config, stream, handler).await {
                let _ = running.await;
            }
        }
    });
    (port, task)
}


async fn raw_client_session(port: u16) -> Handle<ClientHandler> {
    let entries = known_hosts::parse(&format!(
        "[127.0.0.1]:{port} ssh-ed25519 {SERVER_PUB_B64}\n"
    ))
    .unwrap();
    let handler = ClientHandler {
        host: "127.0.0.1".into(),
        port,
        known_hosts_path: PathBuf::from("unused_known_hosts"),
        policy: KnownHostsPolicy::Strict,
        entries,
        remote_forwards: Arc::new(Mutex::new(HashMap::new())),
        agent_forward: false,
        x11: None,
        progress: None,
    };
    let config = Arc::new(client::Config::default());
    client::connect(config, ("127.0.0.1", port), handler)
        .await
        .unwrap()
}


async fn start_echo_server() -> (u16, tokio::task::JoinHandle<()>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                loop {
                    match socket.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if socket.write_all(&buf[..n]).await.is_err() {
                                break;
                            }
                        }
                    }
                }
            });
        }
    });
    (port, task)
}


async fn free_port() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    listener.local_addr().unwrap().port()
}


fn forward_profile(
    port: u16,
    key_path: &Path,
    known_hosts_path: &Path,
    forwards_yaml: &str,
) -> Profile {
    let yaml = format!(
        "schema_version: 1\nid: ssh-fwd\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  port: {port}\n  username: dev\n  connect_timeout_seconds: 5\n  auth:\n    method: private_key\n    private_keys:\n      - '{}'\n  known_hosts:\n    policy: strict\n    path: '{}'\n{forwards_yaml}",
        key_path.display(),
        known_hosts_path.display()
    );
    rabby_profile::from_value(
        rabby_profile::parse::parse(&yaml, rabby_profile::Format::Yaml, "ssh-fwd.yaml")
            .unwrap()
            .value,
    )
    .unwrap()
}


async fn tcp_roundtrip(port: u16, payload: &[u8]) -> Vec<u8> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    socket.write_all(payload).await.unwrap();
    let mut buf = vec![0u8; payload.len()];
    tokio::time::timeout(Duration::from_secs(5), socket.read_exact(&mut buf))
        .await
        .unwrap()
        .unwrap();
    buf
}


async fn wait_until_connect_fails(port: u16) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        match tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
            Err(_) => return,
            Ok(_) => {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "port {port} still accepting connections"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    }
}


/// Server that drops the transport when it receives `drop-transport` and
/// serves a distinct banner on each accepted connection (reconnect test).
struct ReconnectServer {
    index: usize,
}


impl russh::server::Handler for ReconnectServer {
    type Error = russh::Error;

    async fn auth_publickey(
        &mut self,
        user: &str,
        _key: russh::server::VerifiedPublicKey<'_>,
    ) -> Result<russh::server::Auth, Self::Error> {
        Ok(if user == "dev" {
            russh::server::Auth::Accept
        } else {
            russh::server::Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        _channel: russh::Channel<russh::server::Msg>,
        reply: russh::server::ChannelOpenHandle,
        _session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: russh::ChannelId,
        _term: &str,
        _col_width: u32,
        _row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(russh::Pty, u32)],
        session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: russh::ChannelId,
        session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        let banner = format!("welcome-{}\r\n", self.index);
        session.data(channel, banner.into_bytes())?;
        Ok(())
    }

    async fn data(
        &mut self,
        channel: russh::ChannelId,
        data: &[u8],
        session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        if data
            .windows(b"drop-transport".len())
            .any(|w| w == b"drop-transport")
        {
            session.disconnect(Disconnect::ByApplication, "test-drop", "en")?;
        } else {
            session.data(channel, data.to_vec())?;
        }
        Ok(())
    }
}


async fn ssh_key_profile(
    host: &str,
    port: u16,
    extra: &str,
) -> (SshSpawnSpec, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("id_ed25519");
    std::fs::write(&key_path, CLIENT_KEY_PEM).unwrap();
    let known = dir.path().join("known_hosts");
    std::fs::write(
        &known,
        format!("[{host}]:{port} ssh-ed25519 {SERVER_PUB_B64}\n"),
    )
    .unwrap();
    let yaml = format!(
        "schema_version: 1\nid: ssh-proxy-test\nkind: terminal\nconnection:\n  type: ssh\n  host: {host}\n  port: {port}\n  username: dev\n  connect_timeout_seconds: 5\n  auth:\n    method: private_key\n    private_keys:\n      - '{}'\n  known_hosts:\n    policy: strict\n    path: '{}'\n{extra}",
        key_path.display(),
        known.display()
    );
    let profile = rabby_profile::from_value(
        rabby_profile::parse::parse(&yaml, rabby_profile::Format::Yaml, "ssh-proxy.yaml")
            .unwrap()
            .value,
    )
    .unwrap();
    // Keep the temp dir alive for the duration of the test.
    let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
    (spec, dir)
}

mod part1;
mod part2;
