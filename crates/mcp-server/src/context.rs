//! Shared per-server context (Core client, transport, default session and
//! revision-validated configuration cache).

use std::sync::RwLock;

use rabby_core_client::{
    AsyncClient, ClientError, SessionCloseParams, SessionFocusParams, SessionOpenParams,
};
use rabby_profile::McpServerSettings;
use rabby_protocol::ClientSource;

use crate::config::ConfigCache;

/// Transport an MCP server instance is serving on (used for transport gating).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportMode {
    Stdio,
    Http,
}

/// State shared by every MCP session/connection of one server process.
pub struct ServerContext {
    client: AsyncClient,
    transport: TransportMode,
    default_session: RwLock<Option<String>>,
    opened_sessions: std::sync::Mutex<Vec<String>>,
    close_on_exit: bool,
    /// Server-wide background default (false unless launched with --background).
    background_default: bool,
    /// Parsed `global.mcp_server` and Profile binding groups keyed by Core
    /// Profile revision (avoids re-transferring/re-parsing YAML per tool call).
    config_cache: ConfigCache,
}

impl std::fmt::Debug for ServerContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerContext")
            .field("socket", &self.client.socket())
            .field("transport", &self.transport)
            .field("close_on_exit", &self.close_on_exit)
            .finish()
    }
}

impl ServerContext {
    /// Create a context bound to `socket` with `source = mcp`.
    pub fn new(socket: impl Into<String>, transport: TransportMode) -> Self {
        Self {
            client: AsyncClient::new(socket, ClientSource::Mcp),
            transport,
            default_session: RwLock::new(None),
            opened_sessions: std::sync::Mutex::new(Vec::new()),
            close_on_exit: false,
            background_default: false,
            config_cache: ConfigCache::new(),
        }
    }

    pub fn with_close_on_exit(mut self, close_on_exit: bool) -> Self {
        self.close_on_exit = close_on_exit;
        self
    }

    /// Enable/disable server-wide background (non-focusing) mode.
    pub fn with_background(mut self, background: bool) -> Self {
        self.background_default = background;
        self
    }

    /// Effective background mode for a tool call: the tool parameter or the
    /// server-wide default (`--background`).
    pub fn effective_background(&self, requested: bool) -> bool {
        requested || self.background_default
    }

    pub fn client(&self) -> &AsyncClient {
        &self.client
    }

    pub fn socket(&self) -> &str {
        self.client.socket()
    }

    pub fn transport(&self) -> TransportMode {
        self.transport
    }

    pub fn close_on_exit(&self) -> bool {
        self.close_on_exit
    }

    /// Revision-cached `global.mcp_server` settings.
    pub async fn global_settings(&self) -> Result<McpServerSettings, ClientError> {
        self.config_cache.global_settings(&self.client).await
    }

    /// Revision-cached effective session-binding group for a Profile.
    pub async fn profile_group(&self, profile_id: &str) -> Result<Option<String>, ClientError> {
        self.config_cache.profile_group(&self.client, profile_id).await
    }

    pub fn default_session(&self) -> Option<String> {
        self.default_session.read().expect("default session lock").clone()
    }

    pub fn set_default_session(&self, session_id: impl Into<String>) {
        *self.default_session.write().expect("default session lock") = Some(session_id.into());
    }

    pub fn clear_default_session(&self) {
        *self.default_session.write().expect("default session lock") = None;
    }

    pub fn note_session_opened(&self, session_id: impl Into<String>) {
        let session_id = session_id.into();
        let mut opened = self.opened_sessions.lock().expect("opened sessions lock");
        if !opened.contains(&session_id) {
            opened.push(session_id);
        }
    }

    pub fn forget_session(&self, session_id: &str) {
        let mut opened = self.opened_sessions.lock().expect("opened sessions lock");
        opened.retain(|id| id != session_id);
        let mut default = self.default_session.write().expect("default session lock");
        if default.as_deref() == Some(session_id) {
            *default = None;
        }
    }

    pub fn opened_sessions(&self) -> Vec<String> {
        self.opened_sessions.lock().expect("opened sessions lock").clone()
    }

    /// Open `profile_id` through Core, record it as opened and set it as the
    /// default session (used by `--profile`). Never launches Core. In
    /// background mode the session is opened without moving Core focus.
    pub async fn open_default_profile(
        &self,
        profile_id: &str,
        background: bool,
    ) -> Result<String, ClientError> {
        let opened = self
            .client
            .session_open(SessionOpenParams {
                profile_id: profile_id.to_string(),
                background,
            })
            .await?;
        self.note_session_opened(opened.session_id.clone());
        self.set_default_session(opened.session_id.clone());
        if !background {
            // Core focuses newly opened sessions; refresh our mirror explicitly
            // so older Core versions and race conditions still agree.
            let _ = self
                .client
                .session_focus(SessionFocusParams {
                    session_id: Some(opened.session_id.clone()),
                })
                .await;
        }
        Ok(opened.session_id)
    }

    /// Close every session opened by this server when `--close-on-exit` is set.
    pub async fn close_opened_sessions(&self) {
        if !self.close_on_exit {
            return;
        }
        let sessions = {
            let mut opened = self.opened_sessions.lock().expect("opened sessions lock");
            std::mem::take(&mut *opened)
        };
        for session_id in sessions {
            match self
                .client
                .session_close(SessionCloseParams {
                    session_id: session_id.clone(),
                })
                .await
            {
                Ok(_) => tracing::info!(session_id = %session_id, "closed session on MCP server exit"),
                Err(error) => {
                    tracing::debug!(
                        session_id = %session_id,
                        code = %error.code,
                        "ignoring session close error on MCP server exit"
                    );
                }
            }
        }
    }
}
