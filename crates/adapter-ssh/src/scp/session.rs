//! Independent SSH connection dedicated to one SCP transfer.
//!
//! Reuses `adapter-ssh`'s full connection chain (ProxyJump, proxy command,
//! known_hosts verification, password/key/agent/keyboard-interactive auth) so
//! SCP has identical security semantics to the terminal session while keeping
//! the credentials inside Core. The SSH handles stay alive until the transfer
//! channel finishes.

use std::{path::PathBuf, sync::Arc};

use rabby_secrets::SecretResolver;
use russh::client::Handle;

use super::client::{upload, download, CancelHook, ProgressHook, ScpChannel};
use super::protocol::build_scp_command;
use crate::{establish_chain, forward, AdapterError, ClientHandler, SshSpawnSpec};

/// An open SCP exec channel plus the SSH connection handles that own it.
pub struct ScpSession {
    channel: ScpChannel,
    session: Arc<Handle<ClientHandler>>,
    jumps: Vec<Arc<Handle<ClientHandler>>>,
}

impl ScpSession {
    /// Establish an independent SSH connection and start the remote `scp`
    /// binary in sink (`-t`) or source (`-f`) mode.
    ///
    /// The whole setup is bounded by `spec.connect_timeout`. On any failure
    /// the partially established SSH handles are disconnected.
    pub async fn connect(
        spec: &SshSpawnSpec,
        resolver: &SecretResolver,
        sink: bool,
        recursive: bool,
        preserve_times: bool,
        remote_paths: &[String],
    ) -> Result<Self, AdapterError> {
        let command = build_scp_command(sink, recursive, preserve_times, remote_paths)?;
        let setup = async {
            let chain =
                establish_chain(spec, resolver, forward::remote_forward_map(&[])).await?;
            let channel = chain
                .session
                .channel_open_session()
                .await
                .map_err(|e| {
                    AdapterError::SessionSetup(format!("opening SCP channel failed: {e}"))
                })?;
            channel
                .exec(true, command.clone())
                .await
                .map_err(|e| {
                    AdapterError::SessionSetup(format!("starting remote scp failed: {e}"))
                })?;
            Ok::<_, AdapterError>((ScpChannel::new(channel), chain))
        };
        match tokio::time::timeout(spec.connect_timeout, setup).await {
            Ok(Ok((channel, chain))) => Ok(Self {
                channel,
                session: chain.session,
                jumps: chain.jumps,
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(AdapterError::Connect {
                host: spec.host.clone(),
                port: spec.port,
                detail: format!(
                    "SCP connection setup timed out after {}s",
                    spec.connect_timeout.as_secs()
                ),
            }),
        }
    }

    /// Upload local files/directories through the open `scp -t` channel.
    pub async fn run_upload(
        &mut self,
        local_paths: &[PathBuf],
        recursive: bool,
        preserve_times: bool,
        on_progress: ProgressHook,
        is_cancelled: CancelHook,
    ) -> Result<(), AdapterError> {
        upload(&mut self.channel, local_paths, recursive, preserve_times, on_progress, is_cancelled).await
    }

    /// Download into `local_dir` through the open `scp -f` channel.
    pub async fn run_download(
        &mut self,
        local_dir: &std::path::Path,
        on_progress: ProgressHook,
        is_cancelled: CancelHook,
    ) -> Result<(), AdapterError> {
        download(&mut self.channel, local_dir, on_progress, is_cancelled).await
    }

    /// Close the SCP SSH connection and all jump hops.
    pub async fn disconnect(&mut self) {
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

impl std::fmt::Debug for ScpSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScpSession")
            .field("jumps", &self.jumps.len())
            .finish_non_exhaustive()
    }
}
