//! rmcp-backed MCP Server exposing rabby Core operations as tools.
//!
//! Every tool is a thin adapter over `rabby_core_client::AsyncClient` with a fixed
//! audit source (`mcp`) and the shared canonical parameter/validation rules.
//! The server **never launches Core**: when Core is unreachable tool calls
//! return structured `core_unavailable` errors.
//!
//! Tool permissions are read from Core's `global` Profile
//! (`mcp_server.permissions`) on every call; secret access is hard-forbidden
//! and cannot be enabled by any configuration.

use std::sync::{Arc, RwLock};

use rabby_core_client::permissions::{PermissionDenied, PermissionPolicy};
use rabby_core_client::{
    AsyncClient, ClientError, ProfileIdParams, ProfileSaveParams, ScpDownloadParams,
    ScpUploadParams, SessionOpenParams, SftpCancelParams, SftpDeleteParams, SftpDownloadParams,
    SftpPathParams, SftpRenameParams, SftpSessionParams, SftpUploadParams,
};
use rabby_profile::McpServerSettings;
use rabby_protocol::ClientSource;
use rmcp::{
    handler::server::router::tool::ToolRouter,
    model::{CallToolResult, Implementation, JsonObject, ServerCapabilities, ServerConfig},
    schemars::JsonSchema,
    tool, tool_handler, tool_router, ServerHandler,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::config::fetch_global_settings;
use crate::util::{
    dto_value, finish, ok_result_with_text, parse_args, schema_for, ToolError,
};

// ---------------------------------------------------------------------------
// MCP tool parameter schemas
// ---------------------------------------------------------------------------

/// Parameters for `session_focus` (`session_id` optional: omit to query).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionFocusParams {
    /// Session id to focus; omit to query the currently focused session.
    #[serde(default)]
    pub session_id: Option<String>,
}

/// Parameters for `session_reconnect` (`session_id` optional with `--profile`).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionReconnectParams {
    /// Session id to reconnect in place; omit to use the --profile session.
    #[serde(default)]
    pub session_id: Option<String>,
}

/// Parameters for `session_logging` (`enabled` omitted = query live state).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionLoggingParams {
    /// Session id whose recorder should be queried/toggled; omit to use the --profile session.
    #[serde(default)]
    pub session_id: Option<String>,
    /// true = start recording, false = stop recording, omitted = query current state.
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// Parameters for `session_close` (`session_id` optional with `--profile`).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionCloseParams {
    /// Session id to close; omit to use the default session opened via `--profile`.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Background / non-focusing mode (default false): must not change Core's
    /// focused session or activate a GUI tab (explicit session_focus still focuses).
    #[serde(default)]
    pub background: bool,
}

/// Parameters for `session_input`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionInputParams {
    /// Target session id; omit to use the default session opened via `--profile`.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Literal text to send; a trailing CR (`\r`) is appended unless `append_cr` is false.
    #[serde(default)]
    pub data: Option<String>,
    /// Base64-encoded raw bytes, sent verbatim (no CR appended). Mutually exclusive with `data`.
    #[serde(default)]
    pub base64: Option<String>,
    /// Routing target: `session` (default, this session), `active`, `all-splits` or `session:<id>`.
    #[serde(default)]
    pub target: Option<String>,
    /// Append a trailing CR to `data` (default true). Ignored for `base64`.
    #[serde(default)]
    pub append_cr: Option<bool>,
    /// Background / non-focusing mode (default false): must not change Core's
    /// focused session or activate a GUI tab (explicit session_focus still focuses).
    #[serde(default)]
    pub background: bool,
}

/// Parameters for `session_resize`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionResizeParams {
    /// Session id to resize; omit to use the default session opened via `--profile`.
    #[serde(default)]
    pub session_id: Option<String>,
    /// New grid width in columns (> 0).
    pub cols: u16,
    /// New grid height in rows (> 0).
    pub rows: u16,
    /// Optional pixel width (default 0).
    #[serde(default)]
    pub pixel_width: Option<u16>,
    /// Optional pixel height (default 0).
    #[serde(default)]
    pub pixel_height: Option<u16>,
    /// Background / non-focusing mode (default false): must not change Core's
    /// focused session or activate a GUI tab (explicit session_focus still focuses).
    #[serde(default)]
    pub background: bool,
}

/// Parameters for `session_snapshot`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionSnapshotParams {
    /// Session id to snapshot; omit to use the default session opened via `--profile`.
    #[serde(default)]
    pub session_id: Option<String>,
    /// `text` (default) or `json` (also returns raw `lines` / `styles`).
    #[serde(default)]
    pub format: Option<rabby_core_client::SnapshotFormat>,
    /// Background / non-focusing mode (default false): must not change Core's
    /// focused session or activate a GUI tab (explicit session_focus still focuses).
    #[serde(default)]
    pub background: bool,
}

/// Parameters for `session_wait`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionWaitParams {
    /// Session id to poll; omit to use the default session opened via `--profile`.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Plain substring to look for in the rendered snapshot text.
    pub text: String,
    /// Overall timeout in milliseconds (default 10000).
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// Poll interval in milliseconds (default 100, minimum 1).
    #[serde(default)]
    pub interval_ms: Option<u64>,
    /// Background / non-focusing mode (default false): must not change Core's
    /// focused session or activate a GUI tab (explicit session_focus still focuses).
    #[serde(default)]
    pub background: bool,
}

// ---------------------------------------------------------------------------
// Shared server context
// ---------------------------------------------------------------------------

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
                .session_focus(rabby_core_client::SessionFocusParams {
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
                .session_close(rabby_core_client::SessionCloseParams {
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

// ---------------------------------------------------------------------------
// Server
// ---------------------------------------------------------------------------

/// MCP Server instance (one per stdio process / Streamable HTTP session).
#[derive(Clone)]
pub struct McpServer {
    tool_router: ToolRouter<McpServer>,
    ctx: Arc<ServerContext>,
}

#[tool_router(router = tool_router)]
impl McpServer {
    /// Create a stdio-context server bridged to `socket` (no default profile).
    pub fn new(socket: impl Into<String>) -> Self {
        Self::from_context(Arc::new(ServerContext::new(socket, TransportMode::Stdio)))
    }

    pub fn from_context(ctx: Arc<ServerContext>) -> Self {
        Self {
            tool_router: Self::tool_router(),
            ctx,
        }
    }

    /// Core IPC socket this server is bridged to.
    pub fn socket(&self) -> &str {
        self.ctx.socket()
    }

    pub fn context(&self) -> &Arc<ServerContext> {
        &self.ctx
    }

    /// Fetch `global.mcp_server` from Core, gate enabled/transport and check
    /// the tool permission policy. Returns `mcp_server_disabled`,
    /// `mcp_transport_disabled`, `core_unavailable`, `mcp_config_invalid` or
    /// `mcp_tool_not_allowed` as structured tool errors.
    async fn authorize(&self, tool_name: &str) -> Result<McpServerSettings, ToolError> {
        let settings: McpServerSettings = fetch_global_settings(self.ctx.client()).await?;
        if !settings.enabled {
            return Err(ToolError::new(
                "mcp_server_disabled",
                "MCP Server is disabled by global.mcp_server.enabled = false",
            ));
        }
        let transport_enabled = match self.ctx.transport() {
            TransportMode::Stdio => settings.stdio_enabled(),
            TransportMode::Http => settings.http_enabled(),
        };
        if !transport_enabled {
            return Err(ToolError::new(
                "mcp_transport_disabled",
                format!(
                    "transport '{}' is not enabled in global.mcp_server.transports",
                    match self.ctx.transport() {
                        TransportMode::Stdio => "stdio",
                        TransportMode::Http => "streamable-http",
                    }
                ),
            ));
        }
        // Defense in depth: Core-side permissions are separate; this is the
        // MCP Server-side check (hard-forbidden secret access can never pass).
        let policy = PermissionPolicy::from_settings(&settings);
        policy.check(tool_name).map_err(|denied| match denied {
            PermissionDenied::Forbidden | PermissionDenied::Denied => {
                ToolError::from(PermissionPolicy::denial_error(tool_name))
            }
        })?;
        Ok(settings)
    }

    /// Resolve the session a tool call applies to: an explicit id wins, then
    /// this server's default (or `--profile`), then Core's focused session.
    async fn resolve_session_id(&self, provided: Option<&str>) -> Result<String, ToolError> {
        if let Some(id) = provided.map(str::trim).filter(|id| !id.is_empty()) {
            return Ok(id.to_string());
        }
        if let Some(id) = self.ctx.default_session() {
            return Ok(id);
        }
        let focus = self
            .ctx
            .client()
            .session_focus(rabby_core_client::SessionFocusParams { session_id: None })
            .await?;
        if let Some(id) = focus.session_id {
            self.ctx.set_default_session(id.clone());
            return Ok(id);
        }
        Err(ToolError::new(
            "invalid_argument",
            "session_id is required when no session is focused (use session_focus, session_open or --profile <id>)",
        ))
    }

    /// Enforce `mcp_server.session_access`: session-targeting tools are only
    /// allowed for profiles whose group is enabled (or temporary sessions when
    /// `allow_temporary` is explicitly true).
    async fn enforce_session_allowed(
        &self,
        settings: &McpServerSettings,
        session_id: &str,
    ) -> Result<(), ToolError> {
        let list = self.ctx.client().session_list().await?;
        let Some(info) = list.sessions.iter().find(|s| s.id == session_id) else {
            // Let Core report not-found / stale ids through the tool call.
            return Ok(());
        };
        let group =
            crate::config::fetch_profile_group(self.ctx.client(), &info.profile_id).await?;
        if !settings.allows_session(&info.profile_id, group.as_deref()) {
            return Err(ToolError::new(
                "mcp_session_not_allowed",
                "session is not allowed by global.mcp_server.session_access",
            ));
        }
        Ok(())
    }

    // -- system -------------------------------------------------------------

    #[tool(
        name = "terminal_status",
        description = "Handshake with the local rabby Core and return its version, uptime, active session count, protocol version and capabilities."
    )]
    async fn terminal_status(&self) -> CallToolResult {
        finish(self.do_terminal_status().await)
    }

    // -- profile ------------------------------------------------------------

    #[tool(
        name = "profile_list",
        description = "List all Profiles discovered by Core with id, name, kind, favorite flag and diagnostic counts."
    )]
    async fn profile_list(&self) -> CallToolResult {
        finish(self.do_profile_list().await)
    }

    #[tool(
        name = "profile_show",
        description = "Show a Profile's raw content, path, format (yaml) and current revision. Only secret:// references are returned; plaintext secrets are never exposed.",
        input_schema = schema_for::<ProfileIdParams>()
    )]
    async fn profile_show(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_profile_show(args).await)
    }

    #[tool(
        name = "profile_validate",
        description = "Validate a Profile and return its L1/L2/L3 diagnostics.",
        input_schema = schema_for::<ProfileIdParams>()
    )]
    async fn profile_validate(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_profile_validate(args).await)
    }

    #[tool(
        name = "profile_save",
        description = "Atomically save a Profile with optimistic locking (expected_revision). A stale revision fails with code 'revision_conflict'.",
        input_schema = schema_for::<ProfileSaveParams>()
    )]
    async fn profile_save(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_profile_save(args).await)
    }

    // -- session ------------------------------------------------------------

    #[tool(
        name = "session_open",
        description = "Open a terminal session from a Profile (local PTY, SSH, Telnet or Serial). Returns session_id, state and connection_type. background=true opens without changing Core's focused session, activating a GUI tab, or replacing this server's default session.",
        input_schema = schema_for::<SessionOpenParams>()
    )]
    async fn session_open(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_session_open(args).await)
    }

    #[tool(
        name = "session_list",
        description = "List all sessions currently known to Core with profile id, state, connection type and profile revision. Also returns focused_session_id: the session used by omitted session_id and target='active'."
    )]
    async fn session_list(&self) -> CallToolResult {
        finish(self.do_session_list().await)
    }

    #[tool(
        name = "session_focus",
        description = "Set or query Core's focused session. With session_id: validates the session exists and makes it the default for later tools that omit session_id and for target='active'. Without session_id: returns the current focus (focused, session_id, session). Opening a session focuses it automatically; closing the focused session falls back to a remaining session.",
        input_schema = schema_for::<SessionFocusParams>()
    )]
    async fn session_focus(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_session_focus(args).await)
    }

    #[tool(
        name = "session_reconnect",
        description = "Reconnect a session's transport in place while keeping the same session_id, terminal output and scrollback history (supported for local PTY, SSH, WSL, Serial and Telnet). Repeated calls while connected/reconnecting are coalesced. On failure the session stays in state Failed and can be retried. Returns accepted and the updated session info.",
        input_schema = schema_for::<SessionReconnectParams>()
    )]
    async fn session_reconnect(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_session_reconnect(args).await)
    }

    #[tool(
        name = "session_logging",
        description = "Query or toggle live session-log recording for a session (same safe log location as Profile logging.sessions). With enabled=true recording starts; enabled=false stops; omit enabled to query. Returns session_id and recording. Recorder never logs resolved secrets or keystrokes by default.",
        input_schema = schema_for::<SessionLoggingParams>()
    )]
    async fn session_logging(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_session_logging(args).await)
    }

    #[tool(
        name = "session_close",
        description = "Close a terminal session by id. In --profile mode session_id may be omitted to close the default session.",
        input_schema = schema_for::<SessionCloseParams>()
    )]
    async fn session_close(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_session_close(args).await)
    }

    #[tool(
        name = "session_input",
        description = "Write input bytes into a session through Core (source=mcp). Provide exactly one of 'data' (literal text, CR appended by default) or 'base64' (raw bytes verbatim). target: session (default) | active | all-splits | session:<id>. session_id defaults to the --profile session when omitted. background=true guarantees Core's focused session and GUI tabs are not changed (input never focuses; explicit session_id is recommended).",
        input_schema = schema_for::<SessionInputParams>()
    )]
    async fn session_input(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_session_input(args).await)
    }

    #[tool(
        name = "session_resize",
        description = "Resize a session's terminal grid (cols/rows, optional pixel dimensions). session_id defaults to the --profile session when omitted.",
        input_schema = schema_for::<SessionResizeParams>()
    )]
    async fn session_resize(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_session_resize(args).await)
    }

    #[tool(
        name = "session_snapshot",
        description = "Fetch the full visible terminal grid of a session. Returns readable 'text' (lines joined with newlines) plus seq, revision, cols, rows, cursor; format='json' also includes raw lines/styles. session_id defaults to the --profile session when omitted.",
        input_schema = schema_for::<SessionSnapshotParams>()
    )]
    async fn session_snapshot(&self, args: JsonObject) -> CallToolResult {
        match self.do_session_snapshot(args).await {
            Ok((value, text)) => ok_result_with_text(value, text),
            Err(error) => error.to_result(),
        }
    }

    #[tool(
        name = "session_wait",
        description = "Poll a session snapshot until 'text' appears in the rendered output. Fails with structured error code 'wait_timeout' on timeout; a client 'notifications/cancelled' stops the poll with code 'cancelled'. session_id defaults to the --profile session when omitted.",
        input_schema = schema_for::<SessionWaitParams>()
    )]
    async fn session_wait(
        &self,
        args: JsonObject,
        ct: tokio_util::sync::CancellationToken,
    ) -> CallToolResult {
        finish(cancellable(&ct, self.do_session_wait(args)).await)
    }

    // -- command ------------------------------------------------------------

    #[tool(
        name = "command_run",
        description = "Expand a Profile quick_commands template (parameter validation + shell escaping done by Core) and send it to a session with source=mcp. target defaults to 'active' (or the --profile default session when session_id is omitted); pass session_id (or target 'session' / 'session:<id>') to target a specific session. background=true guarantees the call does not change Core's focused session or GUI tabs.",
        input_schema = schema_for::<rabby_core_client::CommandRunParams>()
    )]
    async fn command_run(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_command_run(args).await)
    }

    // -- sftp / scp (SSH sessions only; docs/15) ----------------------------

    #[tool(
        name = "sftp_open",
        description = "Open (or lazily establish) the SFTP subsystem for an SSH session and return its home directory listing. session_id defaults to the focused/default session when omitted.",
        input_schema = schema_for::<SftpSessionParams>()
    )]
    async fn sftp_open(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_open(args).await)
    }

    #[tool(
        name = "sftp_close",
        description = "Close the SFTP connection for an SSH session and cancel its active transfers.",
        input_schema = schema_for::<SftpSessionParams>()
    )]
    async fn sftp_close(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_close(args).await)
    }

    #[tool(
        name = "sftp_list",
        description = "List files in a remote directory over SFTP.",
        input_schema = schema_for::<SftpPathParams>()
    )]
    async fn sftp_list(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_list(args).await)
    }

    #[tool(
        name = "sftp_mkdir",
        description = "Create a remote directory over SFTP.",
        input_schema = schema_for::<SftpPathParams>()
    )]
    async fn sftp_mkdir(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_mkdir(args).await)
    }

    #[tool(
        name = "sftp_rename",
        description = "Rename a remote file or directory over SFTP. overwrite=true replaces an existing target.",
        input_schema = schema_for::<SftpRenameParams>()
    )]
    async fn sftp_rename(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_rename(args).await)
    }

    #[tool(
        name = "sftp_delete",
        description = "Delete a remote file or empty directory; recursive=true deletes directories and their contents.",
        input_schema = schema_for::<SftpDeleteParams>()
    )]
    async fn sftp_delete(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_delete(args).await)
    }

    #[tool(
        name = "sftp_upload",
        description = "Upload local files/directories into a remote directory over SFTP. Returns a transfer descriptor for progress/cancellation queries.",
        input_schema = schema_for::<SftpUploadParams>()
    )]
    async fn sftp_upload(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_upload(args).await)
    }

    #[tool(
        name = "sftp_download",
        description = "Download remote files/directories into a local directory over SFTP. Returns a transfer descriptor.",
        input_schema = schema_for::<SftpDownloadParams>()
    )]
    async fn sftp_download(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_download(args).await)
    }

    #[tool(
        name = "sftp_transfers",
        description = "Query active SFTP/SCP transfers for a session.",
        input_schema = schema_for::<SftpSessionParams>()
    )]
    async fn sftp_transfers(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_transfers(args).await)
    }

    #[tool(
        name = "sftp_cancel",
        description = "Cancel a running SFTP/SCP transfer.",
        input_schema = schema_for::<SftpCancelParams>()
    )]
    async fn sftp_cancel(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_cancel(args).await)
    }

    #[tool(
        name = "scp_upload",
        description = "Copy local files/directories to a remote POSIX target using the SCP v1 protocol (scp -t). recursive enables directory copy; preserve_times keeps mtime/mode. No GUI.",
        input_schema = schema_for::<ScpUploadParams>()
    )]
    async fn scp_upload(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_scp_upload(args).await)
    }

    #[tool(
        name = "scp_download",
        description = "Copy remote files/directories into a local directory using the SCP v1 protocol (scp -f). recursive enables directory copy. No GUI.",
        input_schema = schema_for::<ScpDownloadParams>()
    )]
    async fn scp_download(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_scp_download(args).await)
    }

    // -- implementations ----------------------------------------------------

    async fn do_terminal_status(&self) -> Result<Value, ToolError> {
        self.authorize("terminal_status").await?;
        let status = self.ctx.client().system_status().await?;
        let mut value = dto_value(&status)?;
        value["core_socket"] = json!(self.ctx.socket());
        Ok(value)
    }

    async fn do_profile_list(&self) -> Result<Value, ToolError> {
        self.authorize("profile_list").await?;
        let result = self.ctx.client().profile_list().await?;
        dto_value(&result)
    }

    async fn do_profile_show(&self, args: JsonObject) -> Result<Value, ToolError> {
        self.authorize("profile_show").await?;
        let params: ProfileIdParams = parse_args(args)?;
        let result = self.ctx.client().profile_show(params).await?;
        dto_value(&result)
    }

    async fn do_profile_validate(&self, args: JsonObject) -> Result<Value, ToolError> {
        self.authorize("profile_validate").await?;
        let params: ProfileIdParams = parse_args(args)?;
        let result = self.ctx.client().profile_validate(params).await?;
        dto_value(&result)
    }

    async fn do_profile_save(&self, args: JsonObject) -> Result<Value, ToolError> {
        self.authorize("profile_save").await?;
        let params: ProfileSaveParams = parse_args(args)?;
        let result = self.ctx.client().profile_save(params).await?;
        dto_value(&result)
    }

    async fn do_session_open(&self, args: JsonObject) -> Result<Value, ToolError> {
        let settings = self.authorize("session_open").await?;
        let mut params: SessionOpenParams = parse_args(args)?;
        let group =
            crate::config::fetch_profile_group(self.ctx.client(), &params.profile_id).await?;
        if !settings.allows_session(&params.profile_id, group.as_deref()) {
            return Err(ToolError::new(
                "mcp_session_not_allowed",
                "session group is not allowed by global.mcp_server.session_access",
            ));
        }
        params.background = self.ctx.effective_background(params.background);
        let background = params.background;
        let result = self.ctx.client().session_open(params).await?;
        self.ctx.note_session_opened(result.session_id.clone());
        if !background {
            self.ctx.set_default_session(result.session_id.clone());
        }
        dto_value(&result)
    }

    async fn do_session_list(&self) -> Result<Value, ToolError> {
        self.authorize("session_list").await?;
        let result = self.ctx.client().session_list().await?;
        match &result.focused_session_id {
            Some(id) => self.ctx.set_default_session(id.clone()),
            None => self.ctx.clear_default_session(),
        }
        dto_value(&result)
    }

    async fn do_session_focus(&self, args: JsonObject) -> Result<Value, ToolError> {
        let settings = self.authorize("session_focus").await?;
        let params: SessionFocusParams = parse_args(args)?;
        let session_id = params
            .session_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        if let Some(id) = session_id.as_deref() {
            self.enforce_session_allowed(&settings, id).await?;
        }
        let result = self
            .ctx
            .client()
            .session_focus(rabby_core_client::SessionFocusParams { session_id })
            .await?;
        match &result.session_id {
            Some(id) if result.focused => self.ctx.set_default_session(id.clone()),
            _ => self.ctx.clear_default_session(),
        }
        dto_value(&result)
    }

    async fn do_session_reconnect(&self, args: JsonObject) -> Result<Value, ToolError> {
        let settings = self.authorize("session_reconnect").await?;
        let params: SessionReconnectParams = parse_args(args)?;
        let session_id = self.resolve_session_id(params.session_id.as_deref()).await?;
        self.enforce_session_allowed(&settings, &session_id).await?;
        let result = self
            .ctx
            .client()
            .session_reconnect(rabby_core_client::SessionReconnectParams { session_id })
            .await?;
        dto_value(&result)
    }

    async fn do_session_logging(&self, args: JsonObject) -> Result<Value, ToolError> {
        let settings = self.authorize("session_logging").await?;
        let params: SessionLoggingParams = parse_args(args)?;
        let session_id = self.resolve_session_id(params.session_id.as_deref()).await?;
        self.enforce_session_allowed(&settings, &session_id).await?;
        let result = self
            .ctx
            .client()
            .session_logging(rabby_core_client::SessionLoggingParams {
                session_id,
                enabled: params.enabled,
            })
            .await?;
        dto_value(&result)
    }

    async fn do_session_close(&self, args: JsonObject) -> Result<Value, ToolError> {
        let settings = self.authorize("session_close").await?;
        let params: SessionCloseParams = parse_args(args)?;
        let session_id = self.resolve_session_id(params.session_id.as_deref()).await?;
        self.enforce_session_allowed(&settings, &session_id).await?;
        let result = self
            .ctx
            .client()
            .session_close(rabby_core_client::SessionCloseParams {
                session_id: session_id.clone(),
            })
            .await?;
        self.ctx.forget_session(&session_id);
        // Core may fall back to another focused session; drop the local mirror
        // so the next omitted-session call re-reads Core's focus.
        self.ctx.clear_default_session();
        dto_value(&result)
    }

    async fn do_session_input(&self, args: JsonObject) -> Result<Value, ToolError> {
        let settings = self.authorize("session_input").await?;
        let params: SessionInputParams = parse_args(args)?;
        let session_id = self.resolve_session_id(params.session_id.as_deref()).await?;
        let target_session = params
            .target
            .as_deref()
            .and_then(|target| target.strip_prefix("session:"))
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        if let Some(target_id) = target_session.as_deref() {
            self.enforce_session_allowed(&settings, target_id).await?;
        } else {
            self.enforce_session_allowed(&settings, &session_id).await?;
        }
        let result = self
            .ctx
            .client()
            .session_input(rabby_core_client::SessionInputParams {
                session_id,
                data: params.data,
                base64: params.base64,
                target: params.target,
                append_cr: params.append_cr,
            })
            .await?;
        dto_value(&result)
    }

    async fn do_session_resize(&self, args: JsonObject) -> Result<Value, ToolError> {
        let settings = self.authorize("session_resize").await?;
        let params: SessionResizeParams = parse_args(args)?;
        let session_id = self.resolve_session_id(params.session_id.as_deref()).await?;
        self.enforce_session_allowed(&settings, &session_id).await?;
        let result = self
            .ctx
            .client()
            .session_resize(rabby_core_client::SessionResizeParams {
                session_id,
                cols: params.cols,
                rows: params.rows,
                pixel_width: params.pixel_width,
                pixel_height: params.pixel_height,
            })
            .await?;
        dto_value(&result)
    }

    async fn do_session_snapshot(
        &self,
        args: JsonObject,
    ) -> Result<(Value, String), ToolError> {
        let settings = self.authorize("session_snapshot").await?;
        let params: SessionSnapshotParams = parse_args(args)?;
        let session_id = self.resolve_session_id(params.session_id.as_deref()).await?;
        self.enforce_session_allowed(&settings, &session_id).await?;
        let result = self
            .ctx
            .client()
            .session_snapshot(rabby_core_client::SessionSnapshotParams {
                session_id,
                format: params.format,
            })
            .await?;
        let text = result.text.clone();
        let value = dto_value(&result)?;
        Ok((value, text))
    }

    async fn do_session_wait(&self, args: JsonObject) -> Result<Value, ToolError> {
        let settings = self.authorize("session_wait").await?;
        let params: SessionWaitParams = parse_args(args)?;
        let session_id = self.resolve_session_id(params.session_id.as_deref()).await?;
        self.enforce_session_allowed(&settings, &session_id).await?;
        let result = self
            .ctx
            .client()
            .session_wait(rabby_core_client::SessionWaitParams {
                session_id,
                text: params.text,
                timeout_ms: params.timeout_ms,
                interval_ms: params.interval_ms,
            })
            .await?;
        dto_value(&result)
    }

    async fn do_command_run(&self, args: JsonObject) -> Result<Value, ToolError> {
        let settings = self.authorize("command_run").await?;
        let mut params: rabby_core_client::CommandRunParams = parse_args(args)?;
        // In --profile mode, a missing session hint defaults to the profile's
        // default session instead of Core's `active`.
        if params.session_id.is_none() && params.target.is_none() {
            if let Some(default) = self.ctx.default_session() {
                params.session_id = Some(default);
            }
        } else if params.session_id.is_none() {
            // Explicit `target: session` also honours the default session.
            if params.target.as_deref() == Some("session") {
                if let Some(default) = self.ctx.default_session() {
                    params.session_id = Some(default);
                }
            }
        }
        let explicit = params
            .session_id
            .clone()
            .or_else(|| params.target.as_deref().and_then(|t| t.strip_prefix("session:")).map(str::to_string));
        if let Some(id) = explicit.as_deref() {
            self.enforce_session_allowed(&settings, id).await?;
        } else if matches!(params.target.as_deref(), None | Some("active") | Some("all-splits")) {
            if let Ok(id) = self.resolve_session_id(None).await {
                self.enforce_session_allowed(&settings, &id).await?;
            }
        }
        let result = self.ctx.client().command_run(params).await?;
        dto_value(&result)
    }
    // -- sftp / scp implementations ----------------------------------------

    async fn sftp_scoped_session(
        &self,
        tool: &str,
        session_id: &mut String,
    ) -> Result<rabby_profile::McpServerSettings, ToolError> {
        let settings = self.authorize(tool).await?;
        if session_id.trim().is_empty() {
            *session_id = self.resolve_session_id(None).await?;
        }
        self.enforce_session_allowed(&settings, session_id).await?;
        Ok(settings)
    }

    async fn do_sftp_open(&self, args: JsonObject) -> Result<Value, ToolError> {
        let mut params: SftpSessionParams = parse_args(args)?;
        self.sftp_scoped_session("sftp_open", &mut params.session_id).await?;
        dto_value(&self.ctx.client().sftp_open(params).await?)
    }

    async fn do_sftp_close(&self, args: JsonObject) -> Result<Value, ToolError> {
        let mut params: SftpSessionParams = parse_args(args)?;
        self.sftp_scoped_session("sftp_close", &mut params.session_id).await?;
        self.ctx.client().sftp_close(params).await?;
        Ok(json!({"ok": true}))
    }

    async fn do_sftp_list(&self, args: JsonObject) -> Result<Value, ToolError> {
        let mut params: SftpPathParams = parse_args(args)?;
        self.sftp_scoped_session("sftp_list", &mut params.session_id).await?;
        dto_value(&self.ctx.client().sftp_list(params).await?)
    }

    async fn do_sftp_mkdir(&self, args: JsonObject) -> Result<Value, ToolError> {
        let mut params: SftpPathParams = parse_args(args)?;
        self.sftp_scoped_session("sftp_mkdir", &mut params.session_id).await?;
        self.ctx.client().sftp_mkdir(params).await?;
        Ok(json!({"ok": true}))
    }

    async fn do_sftp_rename(&self, args: JsonObject) -> Result<Value, ToolError> {
        let mut params: SftpRenameParams = parse_args(args)?;
        self.sftp_scoped_session("sftp_rename", &mut params.session_id).await?;
        self.ctx.client().sftp_rename(params).await?;
        Ok(json!({"ok": true}))
    }

    async fn do_sftp_delete(&self, args: JsonObject) -> Result<Value, ToolError> {
        let mut params: SftpDeleteParams = parse_args(args)?;
        self.sftp_scoped_session("sftp_delete", &mut params.session_id).await?;
        self.ctx.client().sftp_delete(params).await?;
        Ok(json!({"ok": true}))
    }

    async fn do_sftp_upload(&self, args: JsonObject) -> Result<Value, ToolError> {
        let mut params: SftpUploadParams = parse_args(args)?;
        self.sftp_scoped_session("sftp_upload", &mut params.session_id).await?;
        dto_value(&self.ctx.client().sftp_upload(params).await?)
    }

    async fn do_sftp_download(&self, args: JsonObject) -> Result<Value, ToolError> {
        let mut params: SftpDownloadParams = parse_args(args)?;
        self.sftp_scoped_session("sftp_download", &mut params.session_id).await?;
        dto_value(&self.ctx.client().sftp_download(params).await?)
    }

    async fn do_sftp_transfers(&self, args: JsonObject) -> Result<Value, ToolError> {
        let mut params: SftpSessionParams = parse_args(args)?;
        self.sftp_scoped_session("sftp_transfers", &mut params.session_id).await?;
        dto_value(&self.ctx.client().sftp_transfers(params).await?)
    }

    async fn do_sftp_cancel(&self, args: JsonObject) -> Result<Value, ToolError> {
        let mut params: SftpCancelParams = parse_args(args)?;
        self.sftp_scoped_session("sftp_cancel", &mut params.session_id).await?;
        self.ctx.client().sftp_cancel(params).await?;
        Ok(json!({"ok": true}))
    }

    async fn do_scp_upload(&self, args: JsonObject) -> Result<Value, ToolError> {
        let mut params: ScpUploadParams = parse_args(args)?;
        self.sftp_scoped_session("scp_upload", &mut params.session_id).await?;
        dto_value(&self.ctx.client().scp_upload(params).await?)
    }

    async fn do_scp_download(&self, args: JsonObject) -> Result<Value, ToolError> {
        let mut params: ScpDownloadParams = parse_args(args)?;
        self.sftp_scoped_session("scp_download", &mut params.session_id).await?;
        dto_value(&self.ctx.client().scp_download(params).await?)
    }
}

/// Run `fut` until completion or client cancellation (`notifications/cancelled`).
/// Cancellation stops the Core polling loop promptly and returns a structured
/// `cancelled` tool error (rmcp may drop the wire response for cancelled requests).
async fn cancellable<F, T>(
    ct: &tokio_util::sync::CancellationToken,
    fut: F,
) -> Result<T, ToolError>
where
    F: std::future::Future<Output = Result<T, ToolError>>,
{
    tokio::select! {
        result = fut => result,
        _ = ct.cancelled() => Err(ToolError::new(
            "cancelled",
            "session_wait was cancelled by the client",
        )),
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for McpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                format!("{}-mcp", rabby_brand::SLUG),
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(format!(
                "Controls {} Core (Profiles and terminal sessions). Every operation goes through Core RPC; all input tools record source=mcp in Core's audit log. Secret values are never exposed.",
                rabby_brand::DISPLAY_NAME
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::parse_args;
    use std::collections::BTreeMap;

    #[test]
    fn tool_router_exposes_all_28_tools_with_strict_schemas() {
        let router = McpServer::tool_router();
        let tools = router.list_all();
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
        for expected in [
            "terminal_status",
            "profile_list",
            "profile_show",
            "profile_validate",
            "profile_save",
            "session_open",
            "session_list",
            "session_focus",
            "session_reconnect",
            "session_logging",
            "session_close",
            "session_input",
            "session_resize",
            "session_snapshot",
            "session_wait",
            "command_run",
            "sftp_open", "sftp_close", "sftp_list", "sftp_mkdir", "sftp_rename",
            "sftp_delete", "sftp_upload", "sftp_download", "sftp_transfers", "sftp_cancel",
            "scp_upload", "scp_download",
        ] {
            assert!(names.contains(&expected), "missing tool {expected}: {names:?}");
        }
        assert_eq!(names.len(), 28, "only the 28 catalog tools may be exposed: {names:?}");

        let tool = |name: &str| {
            tools
                .iter()
                .find(|t| t.name == name)
                .unwrap_or_else(|| panic!("tool {name} missing"))
        };
        for name in ["terminal_status", "profile_list", "session_list"] {
            let schema = &tool(name).input_schema;
            assert_eq!(schema.get("type").unwrap(), "object");
            assert_eq!(schema.get("properties").unwrap(), &json!({}));
        }
        fn required(schema: &JsonObject) -> Vec<String> {
            schema
                .get("required")
                .and_then(|r| r.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        }
        // profile_* params come from the shared core-client structs.
        let show = &tool("profile_show").input_schema;
        assert_eq!(required(show), vec!["id"]);
        assert_eq!(show["properties"]["id"]["type"], "string");
        let save = &tool("profile_save").input_schema;
        assert_eq!(required(save), vec!["id", "expected_revision", "content"]);
        let open = &tool("session_open").input_schema;
        assert_eq!(required(open), vec!["profile_id"]);
        assert!(open["properties"].get("background").is_some());

        // session_* tools keep session_id optional so --profile default works.
        let wait = &tool("session_wait").input_schema;
        assert_eq!(required(wait), vec!["text"]);
        assert!(wait["properties"].get("session_id").is_some());
        let input = &tool("session_input").input_schema;
        assert!(required(input).is_empty());
        for field in ["session_id", "data", "base64", "target", "background"] {
            assert!(
                input["properties"].get(field).is_some(),
                "session_input schema missing {field}"
            );
        }
        let close = &tool("session_close").input_schema;
        assert!(required(close).is_empty());
        assert!(close["properties"].get("background").is_some());
        let focus = &tool("session_focus").input_schema;
        assert!(required(focus).is_empty());
        assert!(focus["properties"].get("session_id").is_some());
        let reconnect = &tool("session_reconnect").input_schema;
        assert!(required(reconnect).is_empty());
        assert!(reconnect["properties"].get("session_id").is_some());
        let logging = &tool("session_logging").input_schema;
        assert!(required(logging).is_empty());
        assert!(logging["properties"].get("session_id").is_some());
        assert!(logging["properties"].get("enabled").is_some());
        let snapshot = &tool("session_snapshot").input_schema;
        assert!(required(snapshot).is_empty());

        let run = &tool("command_run").input_schema;
        assert_eq!(required(run), vec!["profile_id", "command_id"]);
        assert!(run["properties"].get("background").is_some());

        let sftp_open = &tool("sftp_open").input_schema;
        assert_eq!(required(sftp_open), Vec::<String>::new());
        assert!(sftp_open["properties"].get("session_id").is_some());
        let sftp_upload = &tool("sftp_upload").input_schema;
        assert_eq!(required(sftp_upload), vec!["local_paths", "remote_dir"]);
        assert!(sftp_upload["properties"].get("overwrite").is_some());
        let scp_upload = &tool("scp_upload").input_schema;
        assert_eq!(required(scp_upload), vec!["local_paths", "remote_target"]);
        assert!(scp_upload["properties"].get("recursive").is_some());
        assert!(scp_upload["properties"].get("preserve_times").is_some());
        let scp_download = &tool("scp_download").input_schema;
        assert_eq!(required(scp_download), vec!["remote_paths", "local_target"]);
    }

    #[test]
    fn session_param_structs_parse_strictly() {
        let mut args = JsonObject::new();
        args.insert("session_id".into(), json!("s1"));
        let parsed: SessionSnapshotParams = parse_args(args).unwrap();
        assert_eq!(parsed.session_id.as_deref(), Some("s1"));

        let mut missing = JsonObject::new();
        missing.insert("text".into(), json!("READY"));
        let parsed: SessionWaitParams = parse_args(missing).unwrap();
        assert!(parsed.session_id.is_none());
        assert_eq!(parsed.text, "READY");

        let mut unknown = JsonObject::new();
        unknown.insert("text".into(), json!("READY"));
        unknown.insert("bogus".into(), json!(1));
        assert_eq!(
            parse_args::<SessionWaitParams>(unknown).unwrap_err().code,
            "invalid_argument"
        );
    }

    #[test]
    fn command_run_params_accept_canonical_fields() {
        let mut args = JsonObject::new();
        args.insert("profile_id".into(), json!("p"));
        args.insert("command_id".into(), json!("c"));
        args.insert("args".into(), json!({"name": "world"}));
        let parsed: rabby_core_client::CommandRunParams = parse_args(args).unwrap();
        assert_eq!(parsed.args.unwrap_or_default().get("name").map(String::as_str), Some("world"));
        let _ = BTreeMap::<String, String>::new();
    }

    #[test]
    fn server_context_background_default_is_inherited_by_tools() {
        let ctx = ServerContext::new("sock", TransportMode::Stdio);
        assert!(!ctx.effective_background(false));
        assert!(ctx.effective_background(true));
        let ctx = ctx.with_background(true);
        assert!(ctx.effective_background(false));
        assert!(ctx.effective_background(true));
    }

    #[test]
    fn server_context_records_and_forgets_sessions() {
        let ctx = ServerContext::new("sock", TransportMode::Stdio);
        assert_eq!(ctx.default_session(), None);
        assert!(!ctx.close_on_exit());
        ctx.note_session_opened("s1");
        ctx.note_session_opened("s1");
        ctx.note_session_opened("s2");
        assert_eq!(ctx.opened_sessions(), vec!["s1".to_string(), "s2".to_string()]);
        ctx.set_default_session("s2");
        ctx.forget_session("s2");
        assert_eq!(ctx.opened_sessions(), vec!["s1".to_string()]);
        assert_eq!(ctx.default_session(), None);
    }

    #[tokio::test]
    async fn resolve_session_id_prefers_param_then_default() {
        let ctx = Arc::new(ServerContext::new("sock", TransportMode::Stdio));
        let server = McpServer::from_context(Arc::clone(&ctx));
        // Explicit ids and the local default never touch Core.
        ctx.set_default_session("default-1");
        assert_eq!(server.resolve_session_id(None).await.unwrap(), "default-1");
        assert_eq!(server.resolve_session_id(Some("  ")).await.unwrap(), "default-1");
        assert_eq!(server.resolve_session_id(Some("explicit")).await.unwrap(), "explicit");
        // No default -> query Core focus; a missing Core surfaces as
        // core_unavailable (never launches Core).
        ctx.clear_default_session();
        let err = server.resolve_session_id(None).await.unwrap_err();
        assert_eq!(err.code, "core_unavailable");
    }

    #[tokio::test]
    async fn authorize_reports_core_unavailable_without_launching_core() {
        // Nonexistent socket: no Core process may be spawned; error is
        // structured core_unavailable (not core_not_found).
        let socket = format!(
            "pt-mcp-cc-missing-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let server = McpServer::new(socket.clone());
        let err = server.authorize("session_list").await.unwrap_err();
        assert_eq!(err.code, "core_unavailable");
        assert!(err.message.contains(&socket));
    }

    #[tokio::test]
    async fn cancellable_stops_pending_wait_and_reports_cancelled() {
        let ct = tokio_util::sync::CancellationToken::new();
        let cancel = ct.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            cancel.cancel();
        });
        let started = std::time::Instant::now();
        let err = cancellable(&ct, async {
            std::future::pending::<Result<Value, ToolError>>().await
        })
        .await
        .unwrap_err();
        assert_eq!(err.code, "cancelled");
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        // A completed future is unaffected.
        let ok = cancellable(&tokio_util::sync::CancellationToken::new(), async {
            Ok::<_, ToolError>(Value::from(7))
        })
        .await
        .unwrap();
        assert_eq!(ok, Value::from(7));
    }
}
