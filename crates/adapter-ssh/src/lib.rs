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

/// Stage of an interactive SSH connect/reconnect attempt reported through
/// [`SshConnectProgressCallback`] for GUI progress display (never secrets).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SshConnectStage {
    #[default]
    Connecting,
    Handshake,
    HostKey,
    Auth,
    AuthAttempt,
    Opening,
}

/// One SSH connect/reconnect progress update. `fingerprint` is the verified
/// server host key; `key_path`/`attempt` describe the private key being tried.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SshConnectProgress {
    pub stage: SshConnectStage,
    pub fingerprint: Option<String>,
    pub auth_method: Option<String>,
    pub key_path: Option<String>,
    pub attempt: Option<u32>,
}

/// Optional callback invoked synchronously on the connect path.
pub type SshConnectProgressCallback = Arc<dyn Fn(SshConnectProgress) + Send + Sync + 'static>;

fn report_progress(progress: Option<&SshConnectProgressCallback>, event: SshConnectProgress) {
    if let Some(callback) = progress {
        callback(event);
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
    progress: Option<SshConnectProgressCallback>,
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
                    HostKeyDecision::Accept => {
                        report_progress(
                            self.progress.as_ref(),
                            SshConnectProgress {
                                stage: SshConnectStage::HostKey,
                                fingerprint: Some(fingerprint),
                                ..Default::default()
                            },
                        );
                        Ok(true)
                    }
                    HostKeyDecision::AcceptAndLearn => {
                        known_hosts::learn(&self.known_hosts_path, &self.host, self.port, key)
                            .map_err(|e| HandlerError::KnownHosts(e.to_string()))?;
                        tracing::info!(
                            host = %self.host,
                            port = self.port,
                            fingerprint = %fingerprint,
                            "learned new SSH host key (known_hosts policy accept-new)"
                        );
                        report_progress(
                            self.progress.as_ref(),
                            SshConnectProgress {
                                stage: SshConnectStage::HostKey,
                                fingerprint: Some(fingerprint),
                                ..Default::default()
                            },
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
                        report_progress(
                            self.progress.as_ref(),
                            SshConnectProgress {
                                stage: SshConnectStage::HostKey,
                                fingerprint: Some(fingerprint),
                                ..Default::default()
                            },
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
    /// `(configured path label, key)` pairs (path is non-secret config data).
    PrivateKey(Vec<(String, Arc<russh::keys::PrivateKey>)>),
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
    progress: Option<SshConnectProgressCallback>,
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
        Self::connect_with_progress(spec, resolver, None).await
    }

    /// Connect with an optional progress callback invoked for handshake, host
    /// key, authentication/key attempts and session opening stages. The
    /// callback is also retained for internal transport reconnects.
    pub async fn connect_with_progress(
        spec: &SshSpawnSpec,
        resolver: &SecretResolver,
        progress: Option<SshConnectProgressCallback>,
    ) -> Result<Self, AdapterError> {
        let remote_registry = forward::remote_forward_map(&spec.forwards.remote);
        let shared_session = forward::new_shared_session();

        let timeout = spec.connect_timeout;
        let setup = async {
            let established = establish(spec, resolver, remote_registry.clone(), progress.as_ref()).await?;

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
            progress,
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
                let established = establish(
                    &self.spec,
                    &self.resolver,
                    self.remote_registry.clone(),
                    self.progress.as_ref(),
                )
                .await?;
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
    establish_chain_with_progress(spec, resolver, remote_registry, None).await
}

async fn establish_chain_with_progress(
    spec: &SshSpawnSpec,
    resolver: &SecretResolver,
    remote_registry: forward::RemoteForwardMap,
    progress: Option<&SshConnectProgressCallback>,
) -> Result<EstablishedChain, AdapterError> {
    report_progress(
        progress,
        SshConnectProgress {
            stage: SshConnectStage::Connecting,
            ..Default::default()
        },
    );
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
            progress: progress.cloned(),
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

        report_progress(
            progress,
            SshConnectProgress {
                stage: SshConnectStage::Handshake,
                ..Default::default()
            },
        );
        report_progress(
            progress,
            SshConnectProgress {
                stage: SshConnectStage::Auth,
                auth_method: Some(hop.auth.method_name().to_string()),
                ..Default::default()
            },
        );

        // 2c. Authenticate this hop.
        authenticate(
            &mut session,
            &hop.endpoint.username,
            &host,
            port,
            &hop.auth,
            progress,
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
    progress: Option<&SshConnectProgressCallback>,
) -> Result<Established, AdapterError> {
    let EstablishedChain {
        session,
        jumps,
        x11_spec,
    } = establish_chain_with_progress(spec, resolver, remote_registry, progress).await?;

    report_progress(
        progress,
        SshConnectProgress {
            stage: SshConnectStage::Opening,
            ..Default::default()
        },
    );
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
                keys.push((path.display().to_string(), Arc::new(key)));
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
    progress: Option<&SshConnectProgressCallback>,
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
            for (index, (path, key)) in keys.iter().enumerate() {
                report_progress(
                    progress,
                    SshConnectProgress {
                        stage: SshConnectStage::AuthAttempt,
                        auth_method: Some("private_key".into()),
                        key_path: Some(path.clone()),
                        attempt: Some((index + 1) as u32),
                        ..Default::default()
                    },
                );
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
        ResolvedAuth::Agent => {
            authenticate_agent(session, username, host, port, progress).await
        }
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
    progress: Option<&SshConnectProgressCallback>,
) -> Result<(), AdapterError> {
    let auth_err = |detail: String| AdapterError::Auth {
        username: username.to_string(),
        host: host.to_string(),
        port,
        method: "agent",
        detail,
    };
    let mut agent = connect_agent().await.map_err(auth_err)?;
    authenticate_agent_with_progress(session, username, host, port, &mut agent, progress).await
}

/// Agent authentication against an already-connected agent client (injectable
/// for tests with an in-process mock agent).
#[cfg(test)]
async fn authenticate_agent_with(
    session: &mut Handle<ClientHandler>,
    username: &str,
    host: &str,
    port: u16,
    agent: &mut DynAgent<'_>,
) -> Result<(), AdapterError> {
    authenticate_agent_with_progress(session, username, host, port, agent, None).await
}

async fn authenticate_agent_with_progress(
    session: &mut Handle<ClientHandler>,
    username: &str,
    host: &str,
    port: u16,
    agent: &mut DynAgent<'_>,
    progress: Option<&SshConnectProgressCallback>,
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
    for (index, identity) in identities.into_iter().enumerate() {
        let AgentIdentity::PublicKey { key, comment } = identity else {
            // Agent-held certificates are not supported yet.
            continue;
        };
        report_progress(
            progress,
            SshConnectProgress {
                stage: SshConnectStage::AuthAttempt,
                auth_method: Some("agent".into()),
                key_path: if comment.is_empty() { None } else { Some(comment.clone()) },
                attempt: Some((index + 1) as u32),
                ..Default::default()
            },
        );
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
mod tests;
