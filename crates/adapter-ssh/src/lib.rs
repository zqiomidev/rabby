//! SSH terminal adapter via `russh` (docs/05 §6).
//!
//! Implements [`rabby_session::TerminalIo`] so the Terminal Actor stays transport
//! agnostic: raw remote bytes are handed to the actor, which owns all ANSI/VT
//! parsing. The adapter owns TCP + SSH handshake, host key verification
//! (`known_hosts` policy incl. `@revoked`, `@cert-authority` / host
//! certificates), authentication (password, private key + passphrase,
//! ssh-agent / Pageant, keyboard-interactive), ProxyJump chains, PTY/shell
//! setup, Local/Remote/Dynamic(SOCKS5) port forwarding, keepalive and
//! transport reconnect (`runtime.reconnect`), plus a background reader task
//! that forwards channel output into a cancel-safe channel.

mod config;
mod forward;
mod known_hosts;
pub mod scp;
pub mod sftp;
mod proxy;
mod x11;

use std::{
    borrow::Cow,
    collections::HashMap,
    fmt, io,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context as TaskContext, Poll},
    time::Duration,
};

use async_trait::async_trait;
use rabby_profile::KnownHostsPolicy;
use russh::{
    client::{self, ChannelOpenHandle, Handle, Msg},
    keys::{
        agent::AgentIdentity, Algorithm, EcdsaCurve, HashAlg, PrivateKeyWithHashAlg, PublicKey,
        PublicKeyOrCertificate,
    },
    ChannelMsg, ChannelOpenFailure, ChannelReadHalf, ChannelStream, ChannelWriteHalf, Disconnect,
};
use rabby_secrets::{SecretResolver, SecretValue};
use rabby_session::{TerminalIo, TransportStatus};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    task::JoinHandle,
};

pub use config::{
    default_known_hosts_path, expand_local_path, home_dir, parse_host_port, remote_cd_command,
    DynamicForwardSpec, KeepaliveSpec, KnownHostsSpec, PortForwardSpec, ProfileResolver,
    ReconnectPolicy, SshAlgorithmsSpec, SshAuthSpec, SshEndpointSpec, SshForwardsSpec, SshJumpSpec,
    SshProxySpec, SshSpawnSpec, DEFAULT_CONNECT_TIMEOUT_SECONDS, DEFAULT_KEEPALIVE_COUNT,
    DEFAULT_KEEPALIVE_INTERVAL_SECONDS, DEFAULT_SSH_PORT, DEFAULT_TERM, MAX_JUMP_DEPTH,
    PROXY_COMMAND_FALLBACK_HOST,
};
pub use known_hosts::{
    decide, evaluate, evaluate_certificate, has_cert_authority_for, learn, learn_host_key,
    load as load_known_hosts, lookup_host, parse as parse_known_hosts, HostCertificateStatus,
    HostEntry, HostKeyDecision, HostKeyRejection, HostKeyStatus, KnownHostsError, Marker,
};

/// Errors produced while preparing or running an SSH session.
///
/// Messages never contain passwords, passphrases or private key material.
#[derive(Debug, thiserror::Error)]
pub enum AdapterError {
    #[error("Profile has no SSH connection")]
    NotSsh,
    #[error("invalid SSH configuration: {0}")]
    Config(String),
    #[error("known_hosts error: {0}")]
    KnownHosts(String),
    #[error("SSH connection to {host}:{port} failed: {detail}")]
    Connect {
        host: String,
        port: u16,
        detail: String,
    },
    #[error("SSH host key for {host}:{port} does not match known_hosts (presented {fingerprint})")]
    HostKeyMismatch {
        host: String,
        port: u16,
        fingerprint: String,
    },
    #[error("SSH host key for {host}:{port} is revoked by known_hosts (presented {fingerprint})")]
    HostKeyRevoked {
        host: String,
        port: u16,
        fingerprint: String,
    },
    #[error("SSH host {host}:{port} is not in known_hosts and policy is strict (presented {fingerprint})")]
    HostKeyUnknown {
        host: String,
        port: u16,
        fingerprint: String,
    },
    #[error("SSH host key for {host}:{port} requires confirmation, but policy 'ask' has no interactive prompt channel (presented {fingerprint})")]
    HostKeyConfirmationRequired {
        host: String,
        port: u16,
        fingerprint: String,
        known_hosts_path: String,
        key_type: String,
        key_base64: String,
    },
    #[error("SSH host certificate for {host}:{port} was rejected (certificate key {fingerprint}): {reason}")]
    HostKeyCertificateRejected {
        host: String,
        port: u16,
        fingerprint: String,
        reason: String,
    },
    #[error("SSH host certificate for {host}:{port} is not supported; add the server's plain host key to known_hosts")]
    HostKeyCertificateUnsupported { host: String, port: u16 },
    #[error("SSH ProxyJump via '{id}' failed: {detail}")]
    Jump { id: String, detail: String },
    #[error("SSH port forwarding error: {detail}")]
    Forward { detail: String },
    #[error("cannot resolve SSH secret '{reference}': {detail}")]
    Secret { reference: String, detail: String },
    #[error("SSH authentication failed for {username}@{host}:{port} ({method}): {detail}")]
    Auth {
        username: String,
        host: String,
        port: u16,
        method: &'static str,
        detail: String,
    },
    #[error("SSH private key '{path}' is encrypted but no passphrase secret is configured")]
    PassphraseRequired { path: String },
    #[error("SSH session setup failed: {0}")]
    SessionSetup(String),
    #[error("SSH I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("SFTP error ({code}): {message}")]
    Sftp {
        code: &'static str,
        message: String,
    },
    /// The remote SSH server rejected the `sftp` subsystem request (or closed
    /// the channel before replying). Kept separate from generic connection
    /// failures so clients return the stable `sftp_unsupported` code and can
    /// suggest SCP instead of retrying/waiting for a timeout.
    #[error("SFTP is not supported by {host}:{port}: the SSH server rejected the 'sftp' subsystem request; use `rabby scp` (CLI) or `scp_upload`/`scp_download` (MCP) instead")]
    SftpUnsupported { host: String, port: u16 },
    /// The SFTP SSH connection/setup failed before the subsystem was ready
    /// (TCP/handshake/auth/channel-open/handshake timeout). Stable
    /// `sftp_connect_failed` is distinct from `sftp_unsupported`.
    #[error("SFTP connection to {host}:{port} failed: {detail}")]
    SftpConnect {
        host: String,
        port: u16,
        detail: String,
    },
    #[error("SCP error ({code}): {message}")]
    Scp {
        code: &'static str,
        message: String,
    },
}

impl AdapterError {
    /// Stable RPC error code surfaced by `apps/core` (`session.open`, `sftp.*`).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Sftp { code, .. } | Self::Scp { code, .. } => code,
            Self::SftpUnsupported { .. } => "sftp_unsupported",
            Self::SftpConnect { .. } => "sftp_connect_failed",
            Self::NotSsh | Self::Config(_) | Self::PassphraseRequired { .. } => "ssh_config_error",
            Self::KnownHosts(_) => "ssh_known_hosts_error",
            Self::Connect { .. } => "ssh_connect_failed",
            Self::HostKeyMismatch { .. } => "ssh_host_key_mismatch",
            Self::HostKeyRevoked { .. } => "ssh_host_key_revoked",
            Self::HostKeyUnknown { .. } => "ssh_host_key_unknown",
            Self::HostKeyConfirmationRequired { .. } => "ssh_host_key_confirmation_required",
            Self::HostKeyCertificateRejected { .. } => "ssh_host_key_certificate_rejected",
            Self::HostKeyCertificateUnsupported { .. } => "ssh_host_key_unsupported",
            Self::Jump { .. } => "ssh_jump_failed",
            Self::Forward { .. } => "ssh_forward_failed",
            Self::Secret { .. } => "ssh_secret_error",
            Self::Auth { .. } => "ssh_auth_failed",
            Self::SessionSetup(_) => "ssh_session_failed",
            Self::Io(_) => "ssh_io_error",
        }
    }
}

/// Errors returned by the russh client handler (host key verification).
#[derive(Debug, thiserror::Error)]
enum HandlerError {
    #[error("host key mismatch for {host}:{port} (presented {fingerprint})")]
    HostKeyMismatch {
        host: String,
        port: u16,
        fingerprint: String,
    },
    #[error("host key revoked for {host}:{port} (presented {fingerprint})")]
    HostKeyRevoked {
        host: String,
        port: u16,
        fingerprint: String,
    },
    #[error("host {host}:{port} is not in known_hosts (presented {fingerprint})")]
    HostKeyUnknown {
        host: String,
        port: u16,
        fingerprint: String,
    },
    #[error("host key confirmation required for {host}:{port} (presented {fingerprint})")]
    HostKeyConfirmationRequired {
        host: String,
        port: u16,
        fingerprint: String,
        known_hosts_path: String,
        key_type: String,
        key_base64: String,
    },
    #[error("host certificate rejected for {host}:{port} (presented {fingerprint}): {reason}")]
    HostKeyCertificateRejected {
        host: String,
        port: u16,
        fingerprint: String,
        reason: String,
    },
    #[error("known_hosts error: {0}")]
    KnownHosts(String),
    #[error(transparent)]
    Russh(#[from] russh::Error),
}

impl From<HandlerError> for AdapterError {
    fn from(err: HandlerError) -> Self {
        match err {
            HandlerError::HostKeyMismatch { host, port, fingerprint } => {
                Self::HostKeyMismatch { host, port, fingerprint }
            }
            HandlerError::HostKeyRevoked { host, port, fingerprint } => {
                Self::HostKeyRevoked { host, port, fingerprint }
            }
            HandlerError::HostKeyUnknown { host, port, fingerprint } => {
                Self::HostKeyUnknown { host, port, fingerprint }
            }
            HandlerError::HostKeyConfirmationRequired {
                host,
                port,
                fingerprint,
                known_hosts_path,
                key_type,
                key_base64,
            } => Self::HostKeyConfirmationRequired {
                host,
                port,
                fingerprint,
                known_hosts_path,
                key_type,
                key_base64,
            },
            HandlerError::HostKeyCertificateRejected { host, port, fingerprint, reason } => {
                Self::HostKeyCertificateRejected { host, port, fingerprint, reason }
            }
            HandlerError::KnownHosts(detail) => Self::KnownHosts(detail),
            HandlerError::Russh(e) => Self::Connect {
                host: String::new(),
                port: 0,
                detail: e.to_string(),
            },
        }
    }
}

fn key_details(key: &PublicKey) -> (String, String) {
    let openssh = key.to_openssh().unwrap_or_default();
    let mut fields = openssh.split_whitespace();
    let key_type = fields.next().unwrap_or_default().to_string();
    let key_base64 = fields.next().unwrap_or_default().to_string();
    (key_type, key_base64)
}

/// russh client handler performing known_hosts verification before kex finishes
/// and serving incoming `forwarded-tcpip` channels for remote forwards.
pub(crate) struct ClientHandler {
    host: String,
    port: u16,
    known_hosts_path: PathBuf,
    policy: KnownHostsPolicy,
    entries: Vec<HostEntry>,
    remote_forwards: forward::RemoteForwardMap,
    /// Accept server-opened `auth-agent@openssh.com` channels and relay to the local agent.
    agent_forward: bool,
    /// Accept server-opened `x11` channels and relay to the local X server.
    x11: Option<x11::X11Target>,
}



impl client::Handler for ClientHandler {
    type Error = HandlerError;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        match server_public_key {
            PublicKeyOrCertificate::PublicKey { key, .. } => {
                let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
                let status = known_hosts::evaluate(&self.entries, &self.host, self.port, key)
                    .map_err(|e| HandlerError::KnownHosts(e.to_string()))?;
                match known_hosts::decide(self.policy, status) {
                    HostKeyDecision::Accept => Ok(true),
                    HostKeyDecision::AcceptAndLearn => {
                        known_hosts::learn(&self.known_hosts_path, &self.host, self.port, key)
                            .map_err(|e| HandlerError::KnownHosts(e.to_string()))?;
                        tracing::info!(
                            host = %self.host,
                            port = self.port,
                            fingerprint = %fingerprint,
                            "learned new SSH host key (known_hosts policy accept-new)"
                        );
                        Ok(true)
                    }
                    HostKeyDecision::Reject(reason) => Err(match reason {
                        HostKeyRejection::Mismatch => HandlerError::HostKeyMismatch {
                            host: self.host.clone(),
                            port: self.port,
                            fingerprint,
                        },
                        HostKeyRejection::Revoked => HandlerError::HostKeyRevoked {
                            host: self.host.clone(),
                            port: self.port,
                            fingerprint,
                        },
                        HostKeyRejection::UnknownStrict => HandlerError::HostKeyUnknown {
                            host: self.host.clone(),
                            port: self.port,
                            fingerprint,
                        },
                        HostKeyRejection::ConfirmationRequired => {
                            let (key_type, key_base64) = key_details(key);
                            HandlerError::HostKeyConfirmationRequired {
                                host: self.host.clone(),
                                port: self.port,
                                fingerprint,
                                known_hosts_path: self.known_hosts_path.display().to_string(),
                                key_type,
                                key_base64,
                            }
                        }
                    }),
                }
            }
            PublicKeyOrCertificate::Certificate(cert) => {
                let certified_key = PublicKey::new(cert.public_key().clone(), "");
                let fingerprint = certified_key.fingerprint(HashAlg::Sha256).to_string();
                let status = known_hosts::evaluate_certificate(
                    &self.entries,
                    &self.host,
                    self.port,
                    cert,
                )
                .map_err(|e| HandlerError::KnownHosts(e.to_string()))?;
                match status {
                    HostCertificateStatus::Trusted => {
                        tracing::info!(
                            host = %self.host,
                            port = self.port,
                            fingerprint = %fingerprint,
                            "accepted SSH host certificate signed by @cert-authority"
                        );
                        Ok(true)
                    }
                    HostCertificateStatus::Revoked => Err(HandlerError::HostKeyRevoked {
                        host: self.host.clone(),
                        port: self.port,
                        fingerprint,
                    }),
                    HostCertificateStatus::NoCertAuthority => {
                        Err(HandlerError::HostKeyCertificateRejected {
                            host: self.host.clone(),
                            port: self.port,
                            fingerprint,
                            reason: "no matching @cert-authority entry in known_hosts".into(),
                        })
                    }
                    HostCertificateStatus::Invalid(reason) => {
                        Err(HandlerError::HostKeyCertificateRejected {
                            host: self.host.clone(),
                            port: self.port,
                            fingerprint,
                            reason,
                        })
                    }
                }
            }
        }
    }

    async fn server_channel_open_agent_forward(
        &mut self,
        channel: russh::Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut russh::client::Session,
    ) -> Result<(), Self::Error> {
        if !self.agent_forward {
            reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
            return Ok(());
        }
        match connect_agent().await {
            Ok(agent) => {
                reply.accept().await;
                let mut agent_stream = agent.into_inner();
                tokio::spawn(async move {
                    let mut channel_stream = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut channel_stream, &mut agent_stream)
                        .await;
                });
            }
            Err(e) => {
                tracing::warn!(error = %e, "SSH agent forwarding: cannot connect to local ssh-agent");
                reply.reject(ChannelOpenFailure::ConnectFailed).await;
            }
        }
        Ok(())
    }

    async fn server_channel_open_x11(
        &mut self,
        channel: russh::Channel<Msg>,
        _originator_address: &str,
        _originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut russh::client::Session,
    ) -> Result<(), Self::Error> {
        let Some(target) = self.x11.clone() else {
            reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
            return Ok(());
        };
        match x11::connect(&target).await {
            Ok(stream) => {
                reply.accept().await;
                tokio::spawn(async move {
                    let mut stream = stream;
                    let mut channel_stream = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut channel_stream).await;
                });
            }
            Err(e) => {
                tracing::warn!(error = %e, "X11 forwarding: cannot connect to local X server");
                reply.reject(ChannelOpenFailure::ConnectFailed).await;
            }
        }
        Ok(())
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: russh::Channel<Msg>,
        connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut russh::client::Session,
    ) -> Result<(), Self::Error> {
        let destination = {
            let map = self.remote_forwards.lock().unwrap_or_else(|p| p.into_inner());
            map.get(&(connected_address.to_string(), connected_port))
                .cloned()
        };
        let Some((dest_host, dest_port)) = destination else {
            reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
            return Ok(());
        };
        let stream = tokio::time::timeout(
            Duration::from_secs(5),
            TcpStream::connect((dest_host.as_str(), dest_port)),
        )
        .await;
        match stream {
            Ok(Ok(stream)) => {
                reply.accept().await;
                tokio::spawn(async move {
                    let mut stream = stream;
                    let mut channel_stream = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut channel_stream).await;
                });
            }
            Ok(Err(e)) => {
                tracing::warn!(
                    connected = %format!("{connected_address}:{connected_port}"),
                    destination = %format!("{dest_host}:{dest_port}"),
                    error = %e,
                    "remote port forward: local destination connect failed"
                );
                reply.reject(ChannelOpenFailure::ConnectFailed).await;
            }
            Err(_) => {
                tracing::warn!(
                    destination = %format!("{dest_host}:{dest_port}"),
                    "remote port forward: local destination connect timed out"
                );
                reply.reject(ChannelOpenFailure::ConnectFailed).await;
            }
        }
        Ok(())
    }
}

/// Authentication material resolved for one connection attempt. Never logged;
/// no `Debug` impl to avoid accidental disclosure.
enum ResolvedAuth {
    Agent,
    Password(String),
    PrivateKey(Vec<Arc<russh::keys::PrivateKey>>),
    KeyboardInteractive { password: Option<String> },
}

impl ResolvedAuth {
    fn method_name(&self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Password(_) => "password",
            Self::PrivateKey(_) => "private_key",
            Self::KeyboardInteractive { .. } => "keyboard-interactive",
        }
    }
}

type DynAgent<'a> = russh::keys::agent::client::AgentClient<
    Box<dyn russh::keys::agent::client::AgentStream + Send + Unpin + 'a>,
>;

/// Transport stream for one hop: a direct TCP socket or an SSH channel through
/// the previous jump host (`channel.into_stream()`).
enum Transport {
    Tcp(TcpStream),
    Channel(ChannelStream<Msg>),
    Proxy(proxy::ProxyCommandStream),
}

impl AsyncRead for Transport {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_read(cx, buf),
            Self::Channel(s) => Pin::new(s).poll_read(cx, buf),
            Self::Proxy(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Transport {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_write(cx, buf),
            Self::Channel(s) => Pin::new(s).poll_write(cx, buf),
            Self::Proxy(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_flush(cx),
            Self::Channel(s) => Pin::new(s).poll_flush(cx),
            Self::Proxy(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_shutdown(cx),
            Self::Channel(s) => Pin::new(s).poll_shutdown(cx),
            Self::Proxy(s) => Pin::new(s).poll_shutdown(cx),
        }
    }
}

/// Result of establishing TCP+SSH+PTY/shell (target session and jump sessions).
struct Established {
    session: Arc<Handle<ClientHandler>>,
    jumps: Vec<Arc<Handle<ClientHandler>>>,
    read_half: ChannelReadHalf,
    write_half: ChannelWriteHalf<Msg>,
}

/// SSH adapter implementing [`TerminalIo`].
pub struct SshAdapter {
    session: Option<Arc<Handle<ClientHandler>>>,
    jumps: Vec<Arc<Handle<ClientHandler>>>,
    channel: ChannelWriteHalf<Msg>,
    read_rx: mpsc::UnboundedReceiver<io::Result<Vec<u8>>>,
    reader_task: JoinHandle<()>,
    forward_tasks: Vec<JoinHandle<()>>,
    remote_forwards: Vec<(String, u32)>,
    remote_registry: forward::RemoteForwardMap,
    shared_session: forward::SharedSession,
    spec: SshSpawnSpec,
    resolver: SecretResolver,
    closed: bool,
    status: TransportStatus,
}

impl fmt::Debug for SshAdapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SshAdapter")
            .field("status", &self.status)
            .field("closed", &self.closed)
            .field("jumps", &self.jumps.len())
            .finish()
    }
}

impl SshAdapter {
    /// Connect to the remote host and start an interactive PTY shell.
    ///
    /// Uses the default OS keychain-backed [`SecretResolver`].
    pub async fn connect(spec: &SshSpawnSpec) -> Result<Self, AdapterError> {
        let resolver = SecretResolver::default();
        Self::connect_with(spec, &resolver).await
    }

    /// Connect using an explicit secret resolver (injectable for tests).
    ///
    /// `spec.connect_timeout` bounds the whole connection setup: auth material
    /// resolution, ProxyJump hops, TCP connect, SSH handshake (incl. host key
    /// verification), authentication, session channel / PTY / env / shell
    /// setup, port forwarding setup and the initial cwd command. Dropping the
    /// partially built state on timeout closes the underlying sessions, local
    /// listeners and TCP streams.
    pub async fn connect_with(
        spec: &SshSpawnSpec,
        resolver: &SecretResolver,
    ) -> Result<Self, AdapterError> {
        let remote_registry = forward::remote_forward_map(&spec.forwards.remote);
        let shared_session = forward::new_shared_session();

        let timeout = spec.connect_timeout;
        let setup = async {
            let established = establish(spec, resolver, remote_registry.clone()).await?;

            if let Err(e) = open_remote_forwards(spec, &established.session).await {
                return Err(e);
            }

            let forward_tasks = match bind_local_forwards(spec, &shared_session).await {
                Ok(tasks) => tasks,
                Err(e) => {
                    cancel_remote_forwards(
                        &spec.forwards.remote.iter().map(|f| (f.bind_host.clone(), u32::from(f.bind_port))).collect::<Vec<_>>(),
                        &established.session,
                    )
                    .await;
                    return Err(e);
                }
            };
            *shared_session.write().unwrap_or_else(|p| p.into_inner()) =
                Some(Arc::clone(&established.session));
            Ok::<_, AdapterError>((established, forward_tasks))
        };

        let (established, forward_tasks) = match tokio::time::timeout(timeout, setup).await {
            Ok(Ok(parts)) => parts,
            Ok(Err(e)) => return Err(e),
            Err(_) => {
                return Err(AdapterError::Connect {
                    host: spec.host.clone(),
                    port: spec.port,
                    detail: format!(
                        "connection setup timed out after {}s (TCP, handshake, authentication or session/PTY setup)",
                        timeout.as_secs()
                    ),
                })
            }
        };

        let (read_rx, reader_task) = spawn_reader(established.read_half);
        let remote_forwards = spec
            .forwards
            .remote
            .iter()
            .map(|f| (f.bind_host.clone(), u32::from(f.bind_port)))
            .collect();

        Ok(Self {
            session: Some(established.session),
            jumps: established.jumps,
            channel: established.write_half,
            read_rx,
            reader_task,
            forward_tasks,
            remote_forwards,
            remote_registry,
            shared_session,
            spec: spec.clone(),
            resolver: resolver.clone(),
            closed: false,
            status: TransportStatus::Connected,
        })
    }

    fn can_reconnect(&self) -> bool {
        self.spec
            .reconnect
            .map(|p| p.enabled && p.max_retries > 0)
            .unwrap_or(false)
    }

    /// Attempt transport reconnect with exponential backoff per
    /// `runtime.reconnect`. Local/dynamic forward listeners stay bound and
    /// switch to the new session; remote forwards are re-requested; jump
    /// chains are re-established. Returns `true` when a new transport is live.
    async fn try_reconnect(&mut self) -> bool {
        let Some(policy) = self.spec.reconnect else {
            return false;
        };
        if !policy.enabled || policy.max_retries == 0 {
            return false;
        }
        self.status = TransportStatus::Disconnected;
        *self.shared_session.write().unwrap_or_else(|p| p.into_inner()) = None;
        self.reader_task.abort();
        // Tear down the old transport first so server-side forwarded ports are
        // released before the reconnect requests them again.
        if let Some(old) = self.session.take() {
            cancel_remote_forwards(&self.remote_forwards, &old).await;
            let _ = tokio::time::timeout(
                Duration::from_millis(500),
                old.disconnect(Disconnect::ByApplication, "reconnecting", "en"),
            )
            .await;
        }
        self.jumps.clear();

        for attempt in 0..policy.max_retries {
            if self.closed {
                return false;
            }
            let delay = policy.backoff(attempt);
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            if self.closed {
                return false;
            }
            let setup = async {
                let established =
                    establish(&self.spec, &self.resolver, self.remote_registry.clone()).await?;
                open_remote_forwards(&self.spec, &established.session).await?;
                Ok::<_, AdapterError>(established)
            };
            match tokio::time::timeout(self.spec.connect_timeout, setup).await {
                Ok(Ok(established)) => {
                    let (read_rx, reader_task) = spawn_reader(established.read_half);
                    self.session = Some(established.session);
                    self.jumps = established.jumps;
                    self.channel = established.write_half;
                    self.read_rx = read_rx;
                    self.reader_task = reader_task;
                    *self.shared_session.write().unwrap_or_else(|p| p.into_inner()) =
                        self.session.clone();
                    self.status = TransportStatus::Connected;
                    tracing::info!(
                        session = %format!("{}@{}:{}", self.spec.username, self.spec.host, self.spec.port),
                        attempt = attempt + 1,
                        "SSH transport reconnected"
                    );
                    return true;
                }
                Ok(Err(e)) => {
                    tracing::warn!(
                        session = %format!("{}@{}:{}", self.spec.username, self.spec.host, self.spec.port),
                        attempt = attempt + 1,
                        error = %e,
                        "SSH reconnect attempt failed"
                    );
                }
                Err(_) => {
                    tracing::warn!(
                        session = %format!("{}@{}:{}", self.spec.username, self.spec.host, self.spec.port),
                        attempt = attempt + 1,
                        "SSH reconnect attempt timed out"
                    );
                }
            }
        }
        false
    }
}

fn spawn_reader(
    mut read_half: ChannelReadHalf,
) -> (mpsc::UnboundedReceiver<io::Result<Vec<u8>>>, JoinHandle<()>) {
    let (tx, read_rx) = mpsc::unbounded_channel::<io::Result<Vec<u8>>>();
    let reader_task = tokio::spawn(async move {
        loop {
            match read_half.wait().await {
                Some(ChannelMsg::Data { data }) => {
                    if tx.send(Ok(data.to_vec())).is_err() {
                        break;
                    }
                }
                Some(ChannelMsg::ExtendedData { data, .. }) => {
                    // With a PTY the server normally merges stderr into the
                    // data stream; forward extended data too to avoid loss.
                    if tx.send(Ok(data.to_vec())).is_err() {
                        break;
                    }
                }
                Some(ChannelMsg::Eof | ChannelMsg::Close | ChannelMsg::ExitSignal { .. }) => {
                    break;
                }
                Some(_) => {}
                None => break,
            }
        }
        // Dropping `read_half` here closes the read side; the channel
        // closes, `read_bytes` returns Ok(None) and the actor calls close().
    });
    (read_rx, reader_task)
}

fn endpoint_from_spec(spec: &SshSpawnSpec) -> SshEndpointSpec {
    SshEndpointSpec {
        host: spec.host.clone(),
        port: spec.port,
        username: spec.username.clone(),
        auth: spec.auth.clone(),
        known_hosts: spec.known_hosts.clone(),
        connect_timeout: spec.connect_timeout,
        keepalive: spec.keepalive,
    }
}

struct Hop {
    /// `Some(id)` for ProxyJump bastions, `None` for the target host.
    jump_id: Option<String>,
    endpoint: SshEndpointSpec,
    entries: Vec<HostEntry>,
    auth: ResolvedAuth,
}

fn certificate_algorithms() -> Vec<Algorithm> {
    vec![
        Algorithm::Ed25519,
        Algorithm::Ecdsa { curve: EcdsaCurve::NistP256 },
        Algorithm::Ecdsa { curve: EcdsaCurve::NistP384 },
        Algorithm::Ecdsa { curve: EcdsaCurve::NistP521 },
        Algorithm::Rsa { hash: Some(HashAlg::Sha512) },
        Algorithm::Rsa { hash: Some(HashAlg::Sha256) },
        Algorithm::Rsa { hash: None },
    ]
}

/// Established TCP+SSH transport chain (target session and all ProxyJump hops),
/// before any session channel (PTY shell or SFTP subsystem) is opened.
pub(crate) struct EstablishedChain {
    pub(crate) session: Arc<Handle<ClientHandler>>,
    pub(crate) jumps: Vec<Arc<Handle<ClientHandler>>>,
    pub(crate) x11_spec: Option<x11::X11Spec>,
}

/// Establish the full SSH chain: optional ProxyJump hops, target handshake and
/// authentication. Shared by the interactive terminal adapter and the SFTP
/// subsystem client so auth / known_hosts / proxy / jump handling stay identical.
async fn establish_chain(
    spec: &SshSpawnSpec,
    resolver: &SecretResolver,
    remote_registry: forward::RemoteForwardMap,
) -> Result<EstablishedChain, AdapterError> {
    let target_endpoint = endpoint_from_spec(spec);
    let x11_spec = if spec.x11 {
        Some(x11::resolve().map_err(AdapterError::Config)?)
    } else {
        None
    };

    // 1. Load all known_hosts files and resolve all authentication material
    //    before any network activity so corrupt files / missing secrets fail
    //    fast with a clear error (and no partial connections).
    let mut hops: Vec<Hop> = Vec::with_capacity(spec.jump_hosts.len() + 1);
    for jump in &spec.jump_hosts {
        let entries = known_hosts::load(&jump.endpoint.known_hosts.path)
            .map_err(|e| AdapterError::KnownHosts(e.to_string()))?;
        let auth = resolve_auth(&jump.endpoint, resolver).await.map_err(|e| match e {
            AdapterError::Secret { reference, detail } => AdapterError::Secret {
                reference: format!("{} (jump host '{}')", reference, jump.id),
                detail,
            },
            other => other,
        })?;
        hops.push(Hop {
            jump_id: Some(jump.id.clone()),
            endpoint: jump.endpoint.clone(),
            entries,
            auth,
        });
    }
    let target_entries = known_hosts::load(&target_endpoint.known_hosts.path)
        .map_err(|e| AdapterError::KnownHosts(e.to_string()))?;
    let target_auth = resolve_auth(&target_endpoint, resolver).await?;
    hops.push(Hop {
        jump_id: None,
        endpoint: target_endpoint,
        entries: target_entries,
        auth: target_auth,
    });

    let mut jumps: Vec<Arc<Handle<ClientHandler>>> = Vec::new();
    let mut target_session: Option<Arc<Handle<ClientHandler>>> = None;
    let mut last_jump_id: Option<String> = None;

    let total = hops.len();
    for (index, hop) in hops.into_iter().enumerate() {
        let is_target = index + 1 == total;
        let label = hop.jump_id.as_deref();
        let port = hop.endpoint.port;
        let host = if hop.endpoint.host.is_empty() {
            match &spec.proxy {
                Some(SshProxySpec::Command { .. }) if is_target => {
                    PROXY_COMMAND_FALLBACK_HOST.to_string()
                }
                _ => hop.endpoint.host.clone(),
            }
        } else {
            hop.endpoint.host.clone()
        };

        // 2a. Transport to this hop: direct TCP for the first hop, otherwise a
        //     direct-tcpip channel through the previous jump host. A configured
        //     proxy replaces the direct TCP connect of the first hop.
        let transport = if index == 0 {
            match &spec.proxy {
                Some(proxy_spec) => {
                    open_proxy_transport(proxy_spec, &hop.endpoint.host, port, &host).await?
                }
                None => {
                    let stream = TcpStream::connect((hop.endpoint.host.as_str(), hop.endpoint.port))
                        .await
                        .map_err(|e| AdapterError::Connect {
                            host: host.clone(),
                            port,
                            detail: match label {
                                Some(id) => format!("via jump host '{id}': {e}"),
                                None => e.to_string(),
                            },
                        })?;
                    Transport::Tcp(stream)
                }
            }
        } else {
            let Some(previous) = jumps.last() else {
                return Err(AdapterError::Jump {
                    id: label.unwrap_or("?").to_string(),
                    detail: "previous jump session missing".into(),
                });
            };
            let failure_id = label.or(last_jump_id.as_deref()).unwrap_or("jump");
            let channel = previous
                .channel_open_direct_tcpip(
                    host.clone(),
                    u32::from(port),
                    "127.0.0.1",
                    0,
                )
                .await
                .map_err(|e| AdapterError::Jump {
                    id: failure_id.to_string(),
                    detail: format!(
                        "cannot open channel to {host}:{port} through previous hop: {e}"
                    ),
                })?;
            Transport::Channel(channel.into_stream())
        };

        // 2b. SSH handshake (+ host key verification in handler).
        let handler = ClientHandler {
            host: host.clone(),
            port,
            known_hosts_path: hop.endpoint.known_hosts.path.clone(),
            policy: hop.endpoint.known_hosts.policy,
            entries: hop.entries,
            remote_forwards: if is_target {
                remote_registry.clone()
            } else {
                Arc::new(Mutex::new(HashMap::new()))
            },
            agent_forward: is_target && spec.agent_forward,
            x11: if is_target {
                x11_spec.as_ref().map(|x11| x11.target.clone())
            } else {
                None
            },
        };
        let mut config = client::Config::default();
        config.keepalive_interval = hop.endpoint.keepalive.interval;
        config.keepalive_max = hop.endpoint.keepalive.max_missed;
        config.nodelay = true;
        if known_hosts::has_cert_authority_for(&handler.entries, &host, port) {
            config.preferred.host_key_certificates = Cow::Owned(certificate_algorithms());
        }
        if is_target {
            apply_algorithms(&mut config, spec.algorithms.as_ref())?;
        }
        let config = Arc::new(config);
        let mut session = client::connect_stream(config, transport, handler)
            .await
            .map_err(|e| map_connect_error(e, &host, port, label))?;

        // 2c. Authenticate this hop.
        authenticate(
            &mut session,
            &hop.endpoint.username,
            &host,
            port,
            &hop.auth,
        )
        .await?;

        let session = Arc::new(session);
        if is_target {
            target_session = Some(session);
        } else {
            last_jump_id = label.map(str::to_string);
            jumps.push(session);
        }
    }

    let Some(session) = target_session else {
        return Err(AdapterError::SessionSetup(
            "internal error: target SSH session was not established".into(),
        ));
    };

    Ok(EstablishedChain {
        session,
        jumps,
        x11_spec,
    })
}

/// Establish the full SSH chain: optional ProxyJump hops, then the target
/// session channel with PTY/env/shell and the initial cwd command.
async fn establish(
    spec: &SshSpawnSpec,
    resolver: &SecretResolver,
    remote_registry: forward::RemoteForwardMap,
) -> Result<Established, AdapterError> {
    let EstablishedChain {
        session,
        jumps,
        x11_spec,
    } = establish_chain(spec, resolver, remote_registry).await?;

    // 2d. Open the target session channel, request a PTY, env, and a shell.
    let channel = session.channel_open_session().await.map_err(|e| {
        AdapterError::SessionSetup(format!("opening session channel failed: {e}"))
    })?;
    channel
        .request_pty(
            false,
            &spec.term,
            u32::from(spec.cols),
            u32::from(spec.rows),
            0,
            0,
            &[],
        )
        .await
        .map_err(|e| AdapterError::SessionSetup(format!("PTY request failed: {e}")))?;
    if let Some(x11_spec) = &x11_spec {
        channel
            .request_x11(
                false,
                false,
                x11_spec.protocol.as_str(),
                x11_spec.cookie.as_str(),
                x11_spec.screen,
            )
            .await
            .map_err(|e| AdapterError::SessionSetup(format!("X11 request failed: {e}")))?;
    }
    if spec.agent_forward {
        channel
            .agent_forward(false)
            .await
            .map_err(|e| AdapterError::SessionSetup(format!("agent forwarding request failed: {e}")))?;
    }
    for (name, value) in &spec.env {
        // Servers reject unknown env names unless AcceptEnv allows them;
        // failures are not fatal and want_reply is false.
        if let Err(e) = channel.set_env(false, name.as_str(), value.as_str()).await {
            tracing::debug!(session = %format!("{}@{}", spec.username, spec.host), variable = %name, error = %e, "SSH env request failed");
        }
    }
    channel
        .request_shell(true)
        .await
        .map_err(|e| AdapterError::SessionSetup(format!("shell request failed: {e}")))?;

    let (read_half, write_half) = channel.split();
    if let Some(command) = remote_cd_command(spec.cwd.as_deref()) {
        write_half.data_bytes(command.into_bytes()).await.map_err(|e| {
            AdapterError::SessionSetup(format!("sending initial cwd command failed: {e}"))
        })?;
    }

    Ok(Established {
        session,
        jumps,
        read_half,
        write_half,
    })
}

/// Open the first-hop transport through the configured proxy. Runtime failures
/// map to the same connect error as a direct TCP failure.
async fn open_proxy_transport(
    proxy: &SshProxySpec,
    target_host: &str,
    target_port: u16,
    label_host: &str,
) -> Result<Transport, AdapterError> {
    let connect_err = |detail: String| AdapterError::Connect {
        host: label_host.to_string(),
        port: target_port,
        detail,
    };
    match proxy {
        SshProxySpec::Command { command } => {
            let stream = proxy::ProxyCommandStream::spawn(command).map_err(|e| {
                connect_err(format!("cannot start proxy_command: {e}"))
            })?;
            Ok(Transport::Proxy(stream))
        }
        SshProxySpec::Socks5 { host, port } => {
            let mut stream = TcpStream::connect((host.as_str(), *port))
                .await
                .map_err(|e| {
                    connect_err(format!("cannot connect to SOCKS5 proxy {host}:{port}: {e}"))
                })?;
            proxy::socks5_handshake(&mut stream, target_host, target_port)
                .await
                .map_err(|e| connect_err(format!("SOCKS5 proxy {host}:{port}: {e}")))?;
            Ok(Transport::Tcp(stream))
        }
        SshProxySpec::Http { host, port } => {
            let mut stream = TcpStream::connect((host.as_str(), *port))
                .await
                .map_err(|e| {
                    connect_err(format!("cannot connect to HTTP proxy {host}:{port}: {e}"))
                })?;
            proxy::http_connect_handshake(&mut stream, target_host, target_port)
                .await
                .map_err(|e| connect_err(format!("HTTP proxy {host}:{port}: {e}")))?;
            Ok(Transport::Tcp(stream))
        }
    }
}

/// Apply validated algorithm preferences onto the russh client config.
/// Non-empty lists replace that family in order; empty lists keep defaults.
fn apply_algorithms(
    config: &mut client::Config,
    algorithms: Option<&SshAlgorithmsSpec>,
) -> Result<(), AdapterError> {
    let Some(algorithms) = algorithms else {
        return Ok(());
    };
    if !algorithms.ciphers.is_empty() {
        let mut list = Vec::with_capacity(algorithms.ciphers.len());
        for name in &algorithms.ciphers {
            let parsed = russh::cipher::Name::try_from(name.as_str()).map_err(|_| {
                AdapterError::Config(format!("unsupported SSH ciphers algorithm '{name}'"))
            })?;
            list.push(parsed);
        }
        config.preferred.cipher = Cow::Owned(list);
    }
    if !algorithms.kex.is_empty() {
        let mut list = Vec::with_capacity(algorithms.kex.len());
        for name in &algorithms.kex {
            let parsed = russh::kex::Name::try_from(name.as_str()).map_err(|_| {
                AdapterError::Config(format!("unsupported SSH kex algorithm '{name}'"))
            })?;
            list.push(parsed);
        }
        config.preferred.kex = Cow::Owned(list);
    }
    if !algorithms.hmac.is_empty() {
        let mut list = Vec::with_capacity(algorithms.hmac.len());
        for name in &algorithms.hmac {
            let parsed = russh::mac::Name::try_from(name.as_str()).map_err(|_| {
                AdapterError::Config(format!("unsupported SSH hmac algorithm '{name}'"))
            })?;
            list.push(parsed);
        }
        config.preferred.mac = Cow::Owned(list);
    }
    if !algorithms.host_keys.is_empty() {
        let mut list = Vec::with_capacity(algorithms.host_keys.len());
        for name in &algorithms.host_keys {
            let parsed = name
                .parse::<Algorithm>()
                .ok()
                .filter(|algo| {
                    russh::Preferred::DEFAULT
                        .key
                        .iter()
                        .any(|supported| supported == algo)
                })
                .ok_or_else(|| {
                    AdapterError::Config(format!("unsupported SSH host_keys algorithm '{name}'"))
                })?;
            list.push(parsed);
        }
        config.preferred.key = Cow::Owned(list);
    }
    if !algorithms.compression.is_empty() {
        let mut list = Vec::with_capacity(algorithms.compression.len());
        for name in &algorithms.compression {
            let parsed = russh::compression::Name::try_from(name.as_str()).map_err(|_| {
                AdapterError::Config(format!("unsupported SSH compression algorithm '{name}'"))
            })?;
            list.push(parsed);
        }
        config.preferred.compression = Cow::Owned(list);
    }
    Ok(())
}

fn map_connect_error(
    err: HandlerError,
    host: &str,
    port: u16,
    jump_id: Option<&str>,
) -> AdapterError {
    match err {
        HandlerError::Russh(e) => AdapterError::Connect {
            host: host.to_string(),
            port,
            detail: match jump_id {
                Some(id) => format!("via jump host '{id}': {e}"),
                None => e.to_string(),
            },
        },
        HandlerError::KnownHosts(detail) if jump_id.is_some() => AdapterError::Jump {
            id: jump_id.unwrap_or("?").to_string(),
            detail: format!("known_hosts error: {detail}"),
        },
        other => other.into(),
    }
}

async fn open_remote_forwards(
    spec: &SshSpawnSpec,
    session: &Handle<ClientHandler>,
) -> Result<(), AdapterError> {
    let mut requested: Vec<(String, u32)> = Vec::new();
    for fwd in &spec.forwards.remote {
        let bind_port = u32::from(fwd.bind_port);
        match session
            .tcpip_forward(fwd.bind_host.clone(), bind_port)
            .await
        {
            Ok(_) => requested.push((fwd.bind_host.clone(), bind_port)),
            Err(e) => {
                cancel_remote_forwards(&requested, session).await;
                return Err(AdapterError::Forward {
                    detail: format!(
                        "remote forward {}:{} -> {}:{} failed: {e}",
                        fwd.bind_host, fwd.bind_port, fwd.destination_host, fwd.destination_port
                    ),
                });
            }
        }
    }
    Ok(())
}

async fn cancel_remote_forwards(
    forwards: &[(String, u32)],
    session: &Handle<ClientHandler>,
) {
    for (address, port) in forwards {
        let _ = tokio::time::timeout(
            Duration::from_millis(500),
            session.cancel_tcpip_forward(address.clone(), *port),
        )
        .await;
    }
}

async fn bind_local_forwards(
    spec: &SshSpawnSpec,
    shared_session: &forward::SharedSession,
) -> Result<Vec<JoinHandle<()>>, AdapterError> {
    let mut tasks = Vec::new();
    for fwd in &spec.forwards.local {
        let listener = TcpListener::bind((fwd.bind_host.as_str(), fwd.bind_port))
            .await
            .map_err(|e| AdapterError::Forward {
                detail: format!(
                    "local forward bind {}:{} failed: {e}",
                    fwd.bind_host, fwd.bind_port
                ),
            })?;
        tasks.push(forward::spawn_local_forward(
            listener,
            fwd.clone(),
            shared_session.clone(),
        ));
    }
    for fwd in &spec.forwards.dynamic {
        let listener = TcpListener::bind((fwd.bind_host.as_str(), fwd.bind_port))
            .await
            .map_err(|e| AdapterError::Forward {
                detail: format!(
                    "dynamic forward bind {}:{} failed: {e}",
                    fwd.bind_host, fwd.bind_port
                ),
            })?;
        tasks.push(forward::spawn_dynamic_forward(
            listener,
            shared_session.clone(),
        ));
    }
    Ok(tasks)
}

async fn resolve_secret(
    resolver: &SecretResolver,
    uri: &str,
) -> Result<SecretValue, AdapterError> {
    let resolver = resolver.clone();
    let to_resolve = uri.to_string();
    let reference = uri.to_string();
    let joined = tokio::task::spawn_blocking(move || resolver.resolve(&to_resolve))
        .await
        .map_err(|e| AdapterError::Secret {
            reference: reference.clone(),
            detail: format!("secret resolution task failed: {e}"),
        })?;
    joined.map_err(|e| AdapterError::Secret {
        reference,
        detail: e.to_string(),
    })
}

async fn resolve_auth(
    endpoint: &SshEndpointSpec,
    resolver: &SecretResolver,
) -> Result<ResolvedAuth, AdapterError> {
    match &endpoint.auth {
        SshAuthSpec::Agent => Ok(ResolvedAuth::Agent),
        SshAuthSpec::Password { password_secret } => {
            let value = resolve_secret(resolver, password_secret).await?;
            Ok(ResolvedAuth::Password(value.expose().to_string()))
        }
        SshAuthSpec::PrivateKey {
            paths,
            passphrase_secret,
        } => {
            let passphrase = match passphrase_secret {
                Some(uri) => Some(resolve_secret(resolver, uri).await?.expose().to_string()),
                None => None,
            };
            let mut keys = Vec::with_capacity(paths.len());
            for path in paths {
                let key = load_private_key(path, passphrase.as_deref())?;
                keys.push(Arc::new(key));
            }
            Ok(ResolvedAuth::PrivateKey(keys))
        }
        SshAuthSpec::KeyboardInteractive { password_secret } => {
            let password = match password_secret {
                Some(uri) => Some(resolve_secret(resolver, uri).await?.expose().to_string()),
                None => None,
            };
            Ok(ResolvedAuth::KeyboardInteractive { password })
        }
    }
}

/// Load a private key file, mapping "encrypted without passphrase" to a clear
/// error without echoing any secret material.
fn load_private_key(
    path: &Path,
    passphrase: Option<&str>,
) -> Result<russh::keys::PrivateKey, AdapterError> {
    let path_label = path.display().to_string();
    russh::keys::load_secret_key(path, passphrase).map_err(|e| match e {
        russh::keys::Error::KeyIsEncrypted => {
            AdapterError::PassphraseRequired { path: path_label.clone() }
        }
        other => AdapterError::Config(format!("cannot load private key '{path_label}': {other}")),
    })
}

async fn authenticate(
    session: &mut Handle<ClientHandler>,
    username: &str,
    host: &str,
    port: u16,
    auth: &ResolvedAuth,
) -> Result<(), AdapterError> {
    let auth_err = |detail: String| AdapterError::Auth {
        username: username.to_string(),
        host: host.to_string(),
        port,
        method: auth.method_name(),
        detail,
    };
    match auth {
        ResolvedAuth::Password(password) => {
            let result = session
                .authenticate_password(username, password.clone())
                .await
                .map_err(|e| auth_err(format!("protocol error: {e}")))?;
            if !result.success() {
                return Err(auth_err("server rejected the credentials".into()));
            }
            Ok(())
        }
        ResolvedAuth::PrivateKey(keys) => {
            let hash_alg = session
                .best_supported_rsa_hash()
                .await
                .map_err(|e| auth_err(format!("key algorithm negotiation failed: {e}")))?
                .flatten();
            if keys.is_empty() {
                return Err(auth_err("no private keys configured".into()));
            }
            for key in keys {
                let key = PrivateKeyWithHashAlg::new(Arc::clone(key), hash_alg);
                let result = session
                    .authenticate_publickey(username, key)
                    .await
                    .map_err(|e| auth_err(format!("protocol error: {e}")))?;
                if result.success() {
                    return Ok(());
                }
            }
            Err(auth_err("server rejected the public key".into()))
        }
        ResolvedAuth::Agent => authenticate_agent(session, username, host, port).await,
        ResolvedAuth::KeyboardInteractive { password } => {
            authenticate_keyboard_interactive(session, username, host, port, password.as_deref())
                .await
        }
    }
}

async fn connect_agent() -> Result<DynAgent<'static>, String> {
    #[cfg(unix)]
    {
        let client = russh::keys::agent::client::AgentClient::connect_env()
            .await
            .map_err(|e| format!("cannot connect to ssh-agent via SSH_AUTH_SOCK: {e}"))?;
        Ok(client.dynamic())
    }
    #[cfg(windows)]
    {
        use russh::keys::agent::client::AgentClient;
        // Prefer the Windows OpenSSH agent named pipe, then fall back to Pageant.
        const OPENSSH_AGENT_PIPE: &str = r"\\.\pipe\openssh-ssh-agent";
        match AgentClient::connect_named_pipe(OPENSSH_AGENT_PIPE).await {
            Ok(client) => Ok(client.dynamic()),
            Err(pipe_err) => match AgentClient::connect_pageant().await {
                Ok(client) => Ok(client.dynamic()),
                Err(pageant_err) => Err(format!(
                    "cannot connect to Windows OpenSSH agent ({pipe_err}) or Pageant ({pageant_err})"
                )),
            },
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        Err("ssh-agent authentication is not supported on this platform".into())
    }
}

async fn authenticate_agent(
    session: &mut Handle<ClientHandler>,
    username: &str,
    host: &str,
    port: u16,
) -> Result<(), AdapterError> {
    let auth_err = |detail: String| AdapterError::Auth {
        username: username.to_string(),
        host: host.to_string(),
        port,
        method: "agent",
        detail,
    };
    let mut agent = connect_agent().await.map_err(auth_err)?;
    authenticate_agent_with(session, username, host, port, &mut agent).await
}

/// Agent authentication against an already-connected agent client (injectable
/// for tests with an in-process mock agent).
async fn authenticate_agent_with(
    session: &mut Handle<ClientHandler>,
    username: &str,
    host: &str,
    port: u16,
    agent: &mut DynAgent<'_>,
) -> Result<(), AdapterError> {
    let auth_err = |detail: String| AdapterError::Auth {
        username: username.to_string(),
        host: host.to_string(),
        port,
        method: "agent",
        detail,
    };
    let identities = agent
        .request_identities()
        .await
        .map_err(|e| auth_err(format!("ssh-agent identity request failed: {e}")))?;
    if identities.is_empty() {
        return Err(auth_err("ssh-agent has no identities loaded".into()));
    }
    let hash_alg = session
        .best_supported_rsa_hash()
        .await
        .map_err(|e| auth_err(format!("key algorithm negotiation failed: {e}")))?
        .flatten();
    for identity in identities {
        let AgentIdentity::PublicKey { key, comment } = identity else {
            // Agent-held certificates are not supported yet.
            continue;
        };
        match session
            .authenticate_publickey_with(username, key, hash_alg, agent)
            .await
        {
            Ok(result) if result.success() => return Ok(()),
            Ok(_) => continue,
            Err(e) => {
                return Err(auth_err(format!(
                    "ssh-agent signing failed for identity '{comment}': {e}"
                )))
            }
        }
    }
    Err(auth_err("none of the ssh-agent identities were accepted".into()))
}

const MAX_KEYBOARD_INTERACTIVE_ROUNDS: usize = 8;

async fn authenticate_keyboard_interactive(
    session: &mut Handle<ClientHandler>,
    username: &str,
    host: &str,
    port: u16,
    password: Option<&str>,
) -> Result<(), AdapterError> {
    let auth_err = |detail: String| AdapterError::Auth {
        username: username.to_string(),
        host: host.to_string(),
        port,
        method: "keyboard-interactive",
        detail,
    };
    let mut response = session
        .authenticate_keyboard_interactive_start(username, None)
        .await
        .map_err(|e| auth_err(format!("protocol error: {e}")))?;
    // Multi-round challenge/response: each InfoRequest may have several
    // prompts, and the server may issue further rounds after our reply. The
    // number of rounds is bounded to avoid a malicious server loop.
    for round in 0..MAX_KEYBOARD_INTERACTIVE_ROUNDS {
        match response {
            russh::client::KeyboardInteractiveAuthResponse::Success => return Ok(()),
            russh::client::KeyboardInteractiveAuthResponse::Failure { .. } => {
                return Err(auth_err("server rejected the responses".into()))
            }
            russh::client::KeyboardInteractiveAuthResponse::InfoRequest {
                name,
                prompts,
                ..
            } => {
                if round + 1 == MAX_KEYBOARD_INTERACTIVE_ROUNDS {
                    return Err(auth_err(format!(
                        "too many keyboard-interactive rounds (limit {MAX_KEYBOARD_INTERACTIVE_ROUNDS})"
                    )));
                }
                let Some(password) = password else {
                    let labels: Vec<String> = prompts
                        .iter()
                        .map(|p| format!("'{}'", p.prompt))
                        .collect();
                    let detail = if labels.is_empty() {
                        format!(
                            "server requested keyboard-interactive input ('{name}') but no password_secret is configured"
                        )
                    } else {
                        format!(
                            "server requested keyboard-interactive input ('{name}', prompts {}) but no password_secret is configured",
                            labels.join(", ")
                        )
                    };
                    return Err(auth_err(detail));
                };
                // The Profile model only carries one secret for
                // keyboard-interactive (docs/03 §6.3); answer every prompt of
                // every round with it. Servers that require distinct one-time
                // codes per round are rejected by the server and reported as
                // an auth failure.
                let answers = vec![password.to_string(); prompts.len()];
                response = session
                    .authenticate_keyboard_interactive_respond(answers)
                    .await
                    .map_err(|e| auth_err(format!("protocol error: {e}")))?;
            }
        }
    }
    Err(auth_err("too many keyboard-interactive rounds".into()))
}

#[async_trait]
impl TerminalIo for SshAdapter {
    async fn read_bytes(&mut self) -> io::Result<Option<Vec<u8>>> {
        loop {
            match self.read_rx.recv().await {
                Some(Ok(chunk)) => return Ok(Some(chunk)),
                Some(Err(e)) => {
                    if !self.closed && self.can_reconnect() {
                        tracing::warn!(error = %e, "SSH transport read error; attempting reconnect");
                        if self.try_reconnect().await {
                            continue;
                        }
                        self.status = TransportStatus::Failed;
                        return Err(io::Error::other(format!(
                            "SSH transport failed and reconnect gave up: {e}"
                        )));
                    }
                    self.status = TransportStatus::Failed;
                    return Err(e);
                }
                None => {
                    if self.closed {
                        return Ok(None);
                    }
                    // A closed shell channel with a still-live transport is a
                    // normal remote shell exit, not a transport failure.
                    let transport_alive = self
                        .session
                        .as_ref()
                        .map(|s| !s.is_closed())
                        .unwrap_or(false);
                    if !transport_alive && self.can_reconnect() {
                        if self.try_reconnect().await {
                            continue;
                        }
                        self.status = TransportStatus::Failed;
                        return Err(io::Error::other(
                            "SSH transport closed and reconnect gave up",
                        ));
                    }
                    self.status = TransportStatus::Closed;
                    return Ok(None);
                }
            }
        }
    }

    async fn write_bytes(&mut self, data: &[u8]) -> io::Result<()> {
        if self.closed {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "SSH channel is closed"));
        }
        self.channel
            .data_bytes(data.to_vec())
            .await
            .map_err(|e| {
                self.status = TransportStatus::Failed;
                io::Error::other(format!("SSH channel write failed: {e}"))
            })
    }

    async fn resize(
        &mut self,
        cols: u16,
        rows: u16,
        pixel_width: u16,
        pixel_height: u16,
    ) -> io::Result<()> {
        if self.closed {
            return Ok(());
        }
        self.channel
            .window_change(
                u32::from(cols.max(1)),
                u32::from(rows.max(1)),
                u32::from(pixel_width),
                u32::from(pixel_height),
            )
            .await
            .map_err(|e| io::Error::other(format!("SSH window change failed: {e}")))
    }

    async fn close(&mut self) -> io::Result<()> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        self.status = TransportStatus::Closed;
        *self.shared_session.write().unwrap_or_else(|p| p.into_inner()) = None;
        for task in self.forward_tasks.drain(..) {
            task.abort();
        }
        if let Some(session) = &self.session {
            cancel_remote_forwards(&self.remote_forwards, session).await;
        }
        let _ = self.channel.eof().await;
        let _ = self.channel.close().await;
        self.reader_task.abort();
        if let Some(session) = self.session.take() {
            let _ = tokio::time::timeout(
                Duration::from_secs(2),
                session.disconnect(Disconnect::ByApplication, "session closed", "en"),
            )
            .await;
        }
        self.jumps.clear();
        Ok(())
    }

    fn status(&self) -> TransportStatus {
        self.status
    }
}

impl Drop for SshAdapter {
    fn drop(&mut self) {
        // Dropping the reader half closes the channel; dropping the handle ends
        // the russh session task and its TCP stream. Explicit close() sends a
        // graceful SSH_MSG_DISCONNECT first and cancels remote forwards.
        self.reader_task.abort();
        for task in self.forward_tasks.drain(..) {
            task.abort();
        }
        *self.shared_session.write().unwrap_or_else(|p| p.into_inner()) = None;
    }
}
#[cfg(test)]
mod tests {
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
        }
    }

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
        Reject,
        Close,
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
                            if write_half.data_bytes(data.to_vec()).await.is_err() {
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
                SubsystemMode::Accept => {
                    session.channel_success(channel)?;
                }
                SubsystemMode::Reject => {
                    session.channel_failure(channel)?;
                }
                SubsystemMode::Close => {
                    let _ = session.close(channel);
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
        };
        let config = Arc::new(client::Config::default());
        client::connect(config, ("127.0.0.1", port), handler)
            .await
            .unwrap()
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
}
