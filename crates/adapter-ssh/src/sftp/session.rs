//! Independent SSH connection dedicated to the SFTP subsystem.
//!
//! Reuses `adapter-ssh`'s full connection chain (ProxyJump, proxy command,
//! known_hosts verification, password/key/agent/keyboard-interactive auth) so
//! SFTP has identical security semantics to the terminal session without
//! touching the terminal actor / reconnect lifecycle.

use std::sync::Arc;
use std::time::Duration;

use rabby_secrets::SecretResolver;
use russh::client::Handle;
use russh::ChannelMsg;

use super::client::{SftpClient, DEFAULT_OPERATION_TIMEOUT};
use crate::{
    establish_chain, AdapterError, ClientHandler, SshSpawnSpec,
};
use crate::forward;

/// Upper bound for waiting on the server's `CHANNEL_SUCCESS` / `CHANNEL_FAILURE`
/// reply to the `subsystem` request. The outer `spec.connect_timeout` still
/// bounds the whole setup; this shorter bound turns a silent server into a
/// deterministic `sftp_connect_failed` instead of consuming the full timeout.
const SUBSYSTEM_REPLY_TIMEOUT: Duration = Duration::from_secs(5);

/// Upper bound for waiting on the SFTP `SSH_FXP_VERSION` handshake after the
/// subsystem request was accepted. A server that accepts `sftp` but never
/// speaks SFTP fails fast as `sftp_connect_failed` instead of holding the
/// connection until the outer connect timeout.
const SFTP_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// Bound for best-effort disconnect during cleanup so a wedged peer can never
/// stall session reconnect/close.
const DISCONNECT_TIMEOUT: Duration = Duration::from_millis(500);

/// An open SFTP subsystem bound to one SSH connection chain.
pub struct SftpSession {
    client: Arc<SftpClient>,
    session: Arc<Handle<ClientHandler>>,
    jumps: Vec<Arc<Handle<ClientHandler>>>,
}

/// Wait for the reply to `request_subsystem("sftp")`.
///
/// `russh`'s `request_subsystem` only writes the SSH `CHANNEL_REQUEST`; the
/// server's `CHANNEL_SUCCESS` / `CHANNEL_FAILURE` arrives later as a
/// `ChannelMsg`. Servers that do not implement SFTP answer with
/// `ChannelMsg::Failure`, while others close the channel immediately
/// (`Eof`/`Close`/`None`). Both cases mean the subsystem is unsupported.
async fn wait_subsystem_reply(
    channel: &mut russh::Channel<russh::client::Msg>,
    host: &str,
    port: u16,
) -> Result<(), AdapterError> {
    let deadline = tokio::time::Instant::now() + SUBSYSTEM_REPLY_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err(AdapterError::SftpConnect {
                host: host.to_string(),
                port,
                detail: "timed out waiting for the SSH server to answer the 'sftp' subsystem request"
                    .into(),
            });
        }
        match tokio::time::timeout(remaining, channel.wait()).await {
            Ok(Some(ChannelMsg::Success)) => return Ok(()),
            Ok(Some(ChannelMsg::Failure))
            | Ok(Some(ChannelMsg::Close))
            | Ok(Some(ChannelMsg::Eof))
            | Ok(None) => {
                return Err(AdapterError::SftpUnsupported {
                    host: host.to_string(),
                    port,
                })
            }
            Ok(Some(_)) => {
                // Ignore unrelated channel messages before the reply (e.g.
                // early server data/EOF notifications).
            }
            Err(_) => {
                return Err(AdapterError::SftpConnect {
                    host: host.to_string(),
                    port,
                    detail:
                        "timed out waiting for the SSH server to answer the 'sftp' subsystem request"
                            .into(),
                })
            }
        }
    }
}

async fn disconnect_chain(session: &Handle<ClientHandler>, jumps: &[Arc<Handle<ClientHandler>>]) {
    let _ = tokio::time::timeout(
        DISCONNECT_TIMEOUT,
        session.disconnect(russh::Disconnect::ByApplication, "", "en"),
    )
    .await;
    for jump in jumps {
        let _ = tokio::time::timeout(
            DISCONNECT_TIMEOUT,
            jump.disconnect(russh::Disconnect::ByApplication, "", "en"),
        )
        .await;
    }
}

/// Open the `sftp` subsystem channel and complete the SFTP version handshake.
async fn open_sftp_client(
    session: &Arc<Handle<ClientHandler>>,
    host: &str,
    port: u16,
    operation_timeout: Duration,
) -> Result<SftpClient, AdapterError> {
    let mut channel = session
        .channel_open_session()
        .await
        .map_err(|e| AdapterError::SftpConnect {
            host: host.to_string(),
            port,
            detail: format!("opening SFTP channel failed: {e}"),
        })?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|e| AdapterError::SftpConnect {
            host: host.to_string(),
            port,
            detail: format!("requesting sftp subsystem failed: {e}"),
        })?;
    wait_subsystem_reply(&mut channel, host, port).await?;
    let stream = channel.into_stream();
    let handshake = SftpClient::new_with_timeout(stream, operation_timeout);
    match tokio::time::timeout(SFTP_HANDSHAKE_TIMEOUT, handshake).await {
        Ok(Ok(client)) => Ok(client),
        Ok(Err(e)) => match e {
            AdapterError::Sftp { code, message } if code == "sftp_unsupported" => {
                Err(AdapterError::Sftp { code, message })
            }
            AdapterError::Sftp { code, message } if code == "sftp_protocol_error" => {
                Err(AdapterError::Sftp { code, message })
            }
            other => Err(AdapterError::SftpConnect {
                host: host.to_string(),
                port,
                detail: format!("SFTP handshake failed: {other}"),
            }),
        },
        Err(_) => Err(AdapterError::SftpConnect {
            host: host.to_string(),
            port,
            detail: "timed out waiting for the SFTP version handshake".into(),
        }),
    }
}

impl SftpSession {
    /// Establish an independent SSH connection and open the `sftp` subsystem.
    ///
    /// The whole setup is bounded by `spec.connect_timeout`. On any failure
    /// the partially established SSH handles are explicitly disconnected so
    /// server-side sessions/channels are released promptly.
    pub async fn connect(
        spec: &SshSpawnSpec,
        resolver: &SecretResolver,
    ) -> Result<Self, AdapterError> {
        Self::connect_inner(spec, resolver, DEFAULT_OPERATION_TIMEOUT).await
    }

    #[cfg(test)]
    pub(crate) async fn connect_with_operation_timeout(
        spec: &SshSpawnSpec,
        resolver: &SecretResolver,
        operation_timeout: Duration,
    ) -> Result<Self, AdapterError> {
        Self::connect_inner(spec, resolver, operation_timeout).await
    }

    async fn connect_inner(
        spec: &SshSpawnSpec,
        resolver: &SecretResolver,
        operation_timeout: Duration,
    ) -> Result<Self, AdapterError> {
        let host = spec.host.clone();
        let port = spec.port;
        let setup = async {
            let chain = establish_chain(spec, resolver, forward::remote_forward_map(&[]))
                .await
                .map_err(|e| AdapterError::SftpConnect {
                    host: host.clone(),
                    port,
                    detail: e.to_string(),
                })?;
            match open_sftp_client(&chain.session, &host, port, operation_timeout).await {
                Ok(client) => Ok((Arc::new(client), chain)),
                Err(error) => {
                    disconnect_chain(&chain.session, &chain.jumps).await;
                    Err(error)
                }
            }
        };
        match tokio::time::timeout(spec.connect_timeout, setup).await {
            Ok(Ok((client, chain))) => Ok(Self {
                client,
                session: chain.session,
                jumps: chain.jumps,
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(AdapterError::SftpConnect {
                host,
                port,
                detail: format!(
                    "SFTP connection setup timed out after {}s",
                    spec.connect_timeout.as_secs()
                ),
            }),
        }
    }

    /// Shared SFTP client handle (safe to use while the session stays open).
    pub fn client(&self) -> Arc<SftpClient> {
        Arc::clone(&self.client)
    }

    /// Close the SFTP SSH connection and all jump hops.
    pub async fn disconnect(&self) {
        disconnect_chain(&self.session, &self.jumps).await;
    }
}

impl std::fmt::Debug for SftpSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SftpSession")
            .field("jumps", &self.jumps.len())
            .finish_non_exhaustive()
    }
}
