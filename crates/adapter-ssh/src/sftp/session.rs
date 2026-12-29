//! Independent SSH connection dedicated to the SFTP subsystem.
//!
//! Reuses `adapter-ssh`'s full connection chain (ProxyJump, proxy command,
//! known_hosts verification, password/key/agent/keyboard-interactive auth) so
//! SFTP has identical security semantics to the terminal session without
//! touching the terminal actor / reconnect lifecycle.

use std::sync::Arc;

use rabby_secrets::SecretResolver;
use russh::client::Handle;

use super::client::SftpClient;
use crate::{
    establish_chain, AdapterError, ClientHandler, SshSpawnSpec,
};
use crate::forward;

/// An open SFTP subsystem bound to one SSH connection chain.
pub struct SftpSession {
    client: Arc<SftpClient>,
    session: Arc<Handle<ClientHandler>>,
    jumps: Vec<Arc<Handle<ClientHandler>>>,
}

impl SftpSession {
    /// Establish an independent SSH connection and open the `sftp` subsystem.
    ///
    /// The whole setup is bounded by `spec.connect_timeout`. On any failure
    /// the partially established SSH handles are disconnected.
    pub async fn connect(
        spec: &SshSpawnSpec,
        resolver: &SecretResolver,
    ) -> Result<Self, AdapterError> {
        let setup = async {
            let chain =
                establish_chain(spec, resolver, forward::remote_forward_map(&[])).await?;
            let channel = chain
                .session
                .channel_open_session()
                .await
                .map_err(|e| {
                    AdapterError::SessionSetup(format!("opening SFTP channel failed: {e}"))
                })?;
            channel
                .request_subsystem(true, "sftp")
                .await
                .map_err(|e| {
                    AdapterError::SessionSetup(format!("requesting sftp subsystem failed: {e}"))
                })?;
            let stream = channel.into_stream();
            let client = SftpClient::new(stream).await?;
            Ok::<_, AdapterError>((Arc::new(client), chain))
        };
        match tokio::time::timeout(spec.connect_timeout, setup).await {
            Ok(Ok((client, chain))) => Ok(Self {
                client,
                session: chain.session,
                jumps: chain.jumps,
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(AdapterError::Connect {
                host: spec.host.clone(),
                port: spec.port,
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
        let _ = self
            .session
            .disconnect(russh::Disconnect::ByApplication, "", "en")
            .await;
        for jump in &self.jumps {
            let _ = jump
                .disconnect(russh::Disconnect::ByApplication, "", "en")
                .await;
        }
    }
}

impl std::fmt::Debug for SftpSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SftpSession")
            .field("jumps", &self.jumps.len())
            .finish_non_exhaustive()
    }
}
