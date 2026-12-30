//! Tokio-friendly shared-operation client used by the MCP Server.
//!
//! Every operation opens a fresh IPC connection (or reuses one for a single
//! poll loop), so concurrent MCP requests cannot interleave frames. This
//! client **never launches Core**: connection failures surface as structured
//! `core_unavailable` errors.

use std::time::Duration;

use rabby_ipc::IpcConnection;
use rabby_protocol::{
    ClientSource, CoreMetrics, McpServerStatus, PluginActionResult, PluginStatus, Request,
    Response, SessionInfo, SessionReadResult, TerminalHistory, TerminalSnapshot, TerminalSnapshotSlice,
};
use tokio::time::Instant;

use crate::dto::{
    source_name, CommandRunResult, SftpListResult, SftpStagedResult, SftpTransferResult, SftpTransfersResult, HelloInfo, PluginListResult, ProfileImportResult,
    ProfileListResult, ProfileSaveResult,
    ProfileShowResult, ProfileValidateResult, SessionCloseResult, SessionFocusResult,
    SessionInputResult, SessionListResult, SessionLoggingResult, SessionOpenResult,
    SessionReconnectResult, SessionResizeResult, SessionSnapshotResult, SessionStatsResult,
    SystemStatus, WaitMatch,
};
use crate::error::{unexpected_response, ClientError, IPC_TIMEOUT};
use crate::params::{
    CommandRunParams, PluginActionParams, PluginStatusParams, ProfileCreateParams, ProfileIdParams,
    ProfileImportParams, ProfileSaveParams, SessionCloseParams, SessionFocusParams, SessionHistoryParams,
    SessionInputParams, SessionLoggingParams, SessionOpenParams, SessionReadParams,
    SessionReconnectParams, SessionRenameParams, SessionResizeParams, SessionSnapshotParams, SessionStatsParams,
    SessionWaitParams, ScpDownloadParams, ScpUploadParams, SftpCancelParams, SftpDeleteParams,
    SftpDownloadParams, SftpPathParams, SftpRenameParams, SftpSessionParams, SftpUploadParams,
};
use crate::snapshot::{snapshot_payload, snapshot_text};
use crate::target::target_to_string;

/// Default per-request IPC timeout. Keeps a wedged Core from hanging MCP
/// tool calls forever; long polls (`session_wait`) enforce their own overall
/// timeout per request and poll in short snapshot calls.
pub const DEFAULT_CALL_TIMEOUT: Duration = Duration::from_secs(60);
/// Default timeout for establishing a local IPC connection.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// One async request/response connection to Core.
pub struct AsyncConnection {
    conn: IpcConnection,
    next_id: u64,
    timeout: Duration,
}

impl AsyncConnection {
    pub async fn connect(socket: &str) -> Result<Self, ClientError> {
        Self::connect_with_timeouts(socket, DEFAULT_CONNECT_TIMEOUT, DEFAULT_CALL_TIMEOUT).await
    }

    pub async fn connect_with_timeout(socket: &str, timeout: Duration) -> Result<Self, ClientError> {
        Self::connect_with_timeouts(socket, DEFAULT_CONNECT_TIMEOUT, timeout).await
    }

    pub async fn connect_with_timeouts(
        socket: &str,
        connect_timeout: Duration,
        call_timeout: Duration,
    ) -> Result<Self, ClientError> {
        let conn = tokio::time::timeout(connect_timeout, IpcConnection::connect(socket))
            .await
            .map_err(|_| {
                ClientError::core_unavailable(
                    socket,
                    format!("connect timed out after {} ms", connect_timeout.as_millis()),
                )
            })?
            .map_err(|e| ClientError::core_unavailable(socket, e))?;
        Ok(Self {
            conn,
            next_id: 1,
            timeout: call_timeout,
        })
    }

    pub async fn call(&mut self, body: Request) -> Result<Response, ClientError> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let response = tokio::time::timeout(self.timeout, self.conn.request(id, body))
            .await
            .map_err(|_| {
                ClientError::with_extra(
                    IPC_TIMEOUT,
                    format!(
                        "Core request timed out after {} ms",
                        self.timeout.as_millis()
                    ),
                    serde_json::json!({"timeout_ms": self.timeout.as_millis() as u64}),
                )
            })?
            .map_err(ClientError::ipc_error)?;
        match response {
            Response::Error { code, message, details } => {
                Err(ClientError::from_core_details(code, message, details))
            }
            other => Ok(other),
        }
    }
}

/// Cloneable async Core client with a fixed audit `source`.
#[derive(Debug, Clone)]
pub struct AsyncClient {
    socket: String,
    source: ClientSource,
    client_name: String,
    call_timeout: Duration,
    connect_timeout: Duration,
}

impl AsyncClient {
    /// Create a client for `socket` with a fixed source (MCP adapter passes
    /// [`ClientSource::Mcp`], SDK passes [`ClientSource::Sdk`]). Never launches Core.
    pub fn new(socket: impl Into<String>, source: ClientSource) -> Self {
        let client_name = source_name(source).to_string();
        Self {
            socket: socket.into(),
            source,
            client_name,
            call_timeout: DEFAULT_CALL_TIMEOUT,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
        }
    }

    /// Override the per-request IPC timeout (mainly for tests and callers
    /// with known latency budgets).
    pub fn with_call_timeout(mut self, timeout: Duration) -> Self {
        self.call_timeout = timeout;
        self
    }

    /// Override the connect timeout.
    pub fn with_connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }

    /// Override the `client_name` reported to Core in `system.hello`.
    pub fn with_client_name(mut self, name: impl Into<String>) -> Self {
        self.client_name = name.into();
        self
    }

    pub fn call_timeout(&self) -> Duration {
        self.call_timeout
    }

    pub fn connect_timeout(&self) -> Duration {
        self.connect_timeout
    }

    pub fn socket(&self) -> &str {
        &self.socket
    }

    pub fn source(&self) -> ClientSource {
        self.source
    }

    async fn connect(&self) -> Result<AsyncConnection, ClientError> {
        AsyncConnection::connect_with_timeouts(&self.socket, self.connect_timeout, self.call_timeout)
            .await
    }

    /// Perform the single strict handshake (`system.hello` then `system.status`).
    /// Rejects protocol versions this build cannot speak instead of sending
    /// incompatible requests.
    pub async fn handshake(&self) -> Result<SystemStatus, ClientError> {
        let mut conn = self.connect().await?;
        let hello = self.hello_on(&mut conn).await?;
        match conn.call(Request::SystemStatus).await? {
            Response::Status {
                version,
                uptime_seconds,
                session_count,
            } => Ok(SystemStatus {
                version,
                uptime_seconds,
                session_count,
                protocol_version: hello.protocol_version,
                capabilities: hello.capabilities,
            }),
            other => Err(unexpected_response("status", &other)),
        }
    }

    async fn hello_on(&self, conn: &mut AsyncConnection) -> Result<HelloInfo, ClientError> {
        let hello = conn
            .call(Request::SystemHello {
                client_name: self.client_name.clone(),
                client_source: self.source,
                protocol_version: rabby_protocol::PROTOCOL_VERSION,
            })
            .await?;
        let info = match hello {
            Response::Hello {
                protocol_version,
                capabilities,
            } => HelloInfo {
                protocol_version,
                capabilities,
            },
            other => return Err(unexpected_response("hello", &other)),
        };
        if info.protocol_version != rabby_protocol::PROTOCOL_VERSION {
            return Err(ClientError::new(
                "unsupported_protocol_version",
                format!(
                    "Core speaks protocol version {}, this client supports {}",
                    info.protocol_version,
                    rabby_protocol::PROTOCOL_VERSION
                ),
            ));
        }
        Ok(info)
    }

    /// Single strict `system.hello` handshake (`HelloInfo`).
    pub async fn system_hello(&self) -> Result<HelloInfo, ClientError> {
        let mut conn = self.connect().await?;
        self.hello_on(&mut conn).await
    }

    pub async fn system_status(&self) -> Result<SystemStatus, ClientError> {
        let mut conn = self.connect().await?;
        let hello = self.hello_on(&mut conn).await?;
        match conn.call(Request::SystemStatus).await? {
            Response::Status {
                version,
                uptime_seconds,
                session_count,
            } => Ok(SystemStatus {
                version,
                uptime_seconds,
                session_count,
                protocol_version: hello.protocol_version,
                capabilities: hello.capabilities,
            }),
            other => Err(unexpected_response("status", &other)),
        }
    }

    /// Read-only status of Core's embedded Streamable HTTP MCP listener
    /// (`mcp.httpStatus`; never contains secret values).
    pub async fn mcp_http_status(&self) -> Result<McpServerStatus, ClientError> {
        let mut conn = self.connect().await?;
        match conn.call(Request::McpHttpStatus).await? {
            Response::McpHttpStatus { mut servers } => servers.pop().ok_or_else(|| {
                ClientError::new("unexpected_response", "Core returned an empty mcp.httpStatus entry")
            }),
            other => Err(unexpected_response("mcpHttpStatus", &other)),
        }
    }

    /// Operate Core's embedded Streamable HTTP MCP listener (start/stop/restart).
    pub async fn mcp_http_control(&self, action: &str) -> Result<McpServerStatus, ClientError> {
        let mut conn = self.connect().await?;
        match conn.call(Request::McpHttpControl { action: action.to_string() }).await? {
            Response::McpHttpStatus { mut servers } => servers.pop().ok_or_else(|| {
                ClientError::new("unexpected_response", "Core returned an empty mcp.httpControl entry")
            }),
            other => Err(unexpected_response("mcpHttpControl", &other)),
        }
    }

    /// Aggregate Core performance/transport counters (`system.metrics`).
    pub async fn system_metrics(&self) -> Result<CoreMetrics, ClientError> {
        let mut conn = self.connect().await?;
        match conn.call(Request::SystemMetrics).await? {
            Response::Metrics(metrics) => Ok(metrics),
            other => Err(unexpected_response("metrics", &other)),
        }
    }

    /// Request a graceful Core daemon shutdown (`system.shutdown`). Sends
    /// `system.hello` first so Core audits the bound client source.
    pub async fn system_shutdown(&self) -> Result<(), ClientError> {
        let mut conn = self.connect().await?;
        self.hello_on(&mut conn).await?;
        match conn.call(Request::SystemShutdown).await? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    pub async fn profile_watch(&self) -> Result<(), ClientError> {
        let mut conn = self.connect().await?;
        match conn.call(Request::ProfileWatch).await? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    /// List discovered plugins with validation diagnostics, grants, runtime
    /// state and declarative contributions (`plugin.list`).
    pub async fn plugin_list(&self) -> Result<PluginListResult, ClientError> {
        let mut conn = self.connect().await?;
        match conn.call(Request::PluginList).await? {
            Response::PluginList { plugins } => Ok(PluginListResult { plugins }),
            other => Err(unexpected_response("pluginList", &other)),
        }
    }

    /// Query one plugin's status (`plugin.status`).
    pub async fn plugin_status(
        &self,
        params: PluginStatusParams,
    ) -> Result<PluginStatus, ClientError> {
        params.validate()?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::PluginStatus {
                plugin_id: params.plugin_id,
            })
            .await?
        {
            Response::PluginStatus(status) => Ok(status),
            other => Err(unexpected_response("pluginStatus", &other)),
        }
    }

    /// Invoke a declared plugin action (`plugin.action`).
    pub async fn plugin_action(
        &self,
        params: PluginActionParams,
    ) -> Result<PluginActionResult, ClientError> {
        params.validate()?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::PluginAction {
                plugin_id: params.plugin_id,
                action_id: params.action_id,
                session_id: params.session_id,
                args: params.args,
            })
            .await?
        {
            Response::PluginAction(result) => Ok(result),
            other => Err(unexpected_response("pluginAction", &other)),
        }
    }

    /// Declare visible/active sessions for delta push filtering.
    pub async fn session_set_visible(&self, session_ids: &[String]) -> Result<(), ClientError> {
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionSetVisible { session_ids: session_ids.to_vec() })
            .await?
        {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    /// Fetch one paginated visible-grid snapshot slice.
    pub async fn session_snapshot_slice(
        &self,
        session_id: &str,
        start_row: u16,
        max_rows: u16,
    ) -> Result<TerminalSnapshotSlice, ClientError> {
        crate::params::require_non_empty("session_id", session_id)?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionSnapshotSlice {
                session_id: session_id.to_string(),
                start_row,
                max_rows,
            })
            .await?
        {
            Response::SnapshotSlice(slice) => Ok(slice),
            other => Err(unexpected_response("snapshotSlice", &other)),
        }
    }

    pub async fn profile_list(&self) -> Result<ProfileListResult, ClientError> {
        let mut conn = self.connect().await?;
        match conn.call(Request::ProfileList).await? {
            Response::Profiles(profiles) => Ok(ProfileListResult { profiles }),
            other => Err(unexpected_response("profiles", &other)),
        }
    }

    pub async fn profile_show(
        &self,
        params: ProfileIdParams,
    ) -> Result<ProfileShowResult, ClientError> {
        params.validate()?;
        let mut conn = self.connect().await?;
        match conn.call(Request::ProfileRead { id: params.id }).await? {
            Response::Profile(profile) => Ok(ProfileShowResult { profile }),
            other => Err(unexpected_response("profile", &other)),
        }
    }

    pub async fn profile_validate(
        &self,
        params: ProfileIdParams,
    ) -> Result<ProfileValidateResult, ClientError> {
        params.validate()?;
        let mut conn = self.connect().await?;
        match conn.call(Request::ProfileValidate { id: params.id }).await? {
            Response::Diagnostics(diagnostics) => Ok(ProfileValidateResult { diagnostics }),
            other => Err(unexpected_response("diagnostics", &other)),
        }
    }

    pub async fn profile_save(
        &self,
        params: ProfileSaveParams,
    ) -> Result<ProfileSaveResult, ClientError> {
        params.validate()?;
        let id = params.id;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::ProfileSave {
                id: id.clone(),
                expected_revision: params.expected_revision,
                content: params.content,
            })
            .await?
        {
            Response::Saved { revision } => Ok(ProfileSaveResult {
                saved: true,
                id,
                revision,
            }),
            other => Err(unexpected_response("saved", &other)),
        }
    }

    pub async fn profile_create(
        &self,
        params: ProfileCreateParams,
    ) -> Result<ProfileSaveResult, ClientError> {
        params.validate()?;
        let id = params.id;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::ProfileCreate {
                id: id.clone(),
                content: params.content,
            })
            .await?
        {
            Response::Saved { revision } => Ok(ProfileSaveResult {
                saved: true,
                id,
                revision,
            }),
            other => Err(unexpected_response("saved", &other)),
        }
    }

    pub async fn profile_import(
        &self,
        params: ProfileImportParams,
    ) -> Result<ProfileImportResult, ClientError> {
        params.validate()?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::ProfileImport {
                file_name: params.file_name,
                content: params.content,
                id: params.id,
                force: params.force,
            })
            .await?
        {
            Response::ProfileImport(result) => Ok(result),
            other => Err(unexpected_response("profileImport", &other)),
        }
    }

    pub async fn profile_delete(&self, id: &str) -> Result<(), ClientError> {
        let id = id.trim();
        crate::params::require_non_empty("id", id)?;
        let mut conn = self.connect().await?;
        match conn.call(Request::ProfileDelete { id: id.to_string() }).await? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    pub async fn session_open(
        &self,
        params: SessionOpenParams,
    ) -> Result<SessionOpenResult, ClientError> {
        params.validate()?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionOpen {
                profile_id: params.profile_id,
                background: params.background,
            })
            .await?
        {
            Response::Session(info) => Ok(SessionOpenResult::from(info)),
            other => Err(unexpected_response("session", &other)),
        }
    }

    /// Open a local terminal in an existing directory (Shell integration,
    /// `session.openDirectory`; no `background` field).
    pub async fn session_open_directory(
        &self,
        directory: &str,
    ) -> Result<SessionOpenResult, ClientError> {
        crate::params::require_non_empty("directory", directory)?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionOpenDirectory {
                directory: directory.to_string(),
            })
            .await?
        {
            Response::Session(info) => Ok(SessionOpenResult::from(info)),
            other => Err(unexpected_response("session", &other)),
        }
    }

    pub async fn session_list(&self) -> Result<SessionListResult, ClientError> {
        let mut conn = self.connect().await?;
        let sessions = match conn.call(Request::SessionList).await? {
            Response::Sessions(sessions) => sessions,
            other => return Err(unexpected_response("sessions", &other)),
        };
        let focused_session_id = match conn.call(Request::SessionFocus { session_id: None }).await? {
            Response::SessionFocus { focused: true, session_id, .. } => session_id,
            Response::SessionFocus { .. } => None,
            other => return Err(unexpected_response("sessionFocus", &other)),
        };
        Ok(SessionListResult { sessions, focused_session_id })
    }

    /// Set or query Core's focused session (`session.focus`).
    pub async fn session_focus(
        &self,
        params: SessionFocusParams,
    ) -> Result<SessionFocusResult, ClientError> {
        params.validate()?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionFocus { session_id: params.session_id })
            .await?
        {
            Response::SessionFocus { focused, session_id, session } => {
                Ok(SessionFocusResult { focused, session_id, session })
            }
            other => Err(unexpected_response("sessionFocus", &other)),
        }
    }

    /// Reconnect a session transport in place (same session id/history).
    pub async fn session_reconnect(
        &self,
        params: SessionReconnectParams,
    ) -> Result<SessionReconnectResult, ClientError> {
        params.validate()?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionReconnect {
                session_id: params.session_id,
            })
            .await?
        {
            Response::SessionReconnect { accepted, session } => {
                Ok(SessionReconnectResult { accepted, session })
            }
            other => Err(unexpected_response("sessionReconnect", &other)),
        }
    }

    /// Query per-session I/O and control counters (`session.stats`).
    pub async fn session_stats(
        &self,
        params: SessionStatsParams,
    ) -> Result<SessionStatsResult, ClientError> {
        params.validate()?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionStats {
                session_id: params.session_id.clone(),
            })
            .await?
        {
            Response::SessionStats { session_id, stats } => {
                Ok(SessionStatsResult { session_id, stats })
            }
            other => Err(unexpected_response("sessionStats", &other)),
        }
    }

    /// Return scrollback history above the visible viewport (`session.history`).
    pub async fn session_history(
        &self,
        params: SessionHistoryParams,
    ) -> Result<TerminalHistory, ClientError> {
        params.validate()?;
        let max_lines = params.max_lines_or_all();
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionHistory {
                session_id: params.session_id,
                max_lines,
            })
            .await?
        {
            Response::History(history) => Ok(history),
            other => Err(unexpected_response("history", &other)),
        }
    }

    /// Bounded read-only terminal tail read (`session.read`, docs/10 §6.4).
    pub async fn session_read(
        &self,
        params: SessionReadParams,
    ) -> Result<SessionReadResult, ClientError> {
        let resolved = params.resolve()?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionRead {
                session_id: resolved.session_id,
                max_lines: Some(resolved.max_lines),
                max_bytes: Some(resolved.max_bytes),
                filter: resolved.filter,
            })
            .await?
        {
            Response::SessionRead(result) => Ok(result),
            other => Err(unexpected_response("sessionRead", &other)),
        }
    }

    /// Set (`Some`) or clear (`None`) the explicit per-session display alias.
    pub async fn session_rename(
        &self,
        params: SessionRenameParams,
    ) -> Result<SessionInfo, ClientError> {
        params.validate()?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionRename {
                session_id: params.session_id,
                alias: params.alias,
            })
            .await?
        {
            Response::SessionRenamed(info) => Ok(info),
            other => Err(unexpected_response("sessionRenamed", &other)),
        }
    }

    /// Query or toggle live session-log recording.
    pub async fn session_logging(
        &self,
        params: SessionLoggingParams,
    ) -> Result<SessionLoggingResult, ClientError> {
        params.validate()?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionLogging {
                session_id: params.session_id,
                enabled: params.enabled,
            })
            .await?
        {
            Response::SessionLogging { session_id, recording } => {
                Ok(SessionLoggingResult { session_id, recording })
            }
            other => Err(unexpected_response("sessionLogging", &other)),
        }
    }

    pub async fn session_close(
        &self,
        params: SessionCloseParams,
    ) -> Result<SessionCloseResult, ClientError> {
        params.validate()?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionClose {
                session_id: params.session_id.clone(),
            })
            .await?
        {
            Response::Ok => Ok(SessionCloseResult {
                closed: true,
                session_id: params.session_id,
            }),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    pub async fn session_input(
        &self,
        params: SessionInputParams,
    ) -> Result<SessionInputResult, ClientError> {
        let prepared = params.prepare()?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionInput {
                session_id: prepared.session_id.clone(),
                target: prepared.target.clone(),
                data_base64: crate::input::encode_base64(&prepared.bytes),
                source: self.source,
            })
            .await?
        {
            Response::Ok => Ok(SessionInputResult {
                sent: true,
                session_id: prepared.session_id,
                target: target_to_string(&prepared.target),
                bytes: prepared.bytes.len(),
                source: source_name(self.source).to_string(),
            }),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    pub async fn session_resize(
        &self,
        params: SessionResizeParams,
    ) -> Result<SessionResizeResult, ClientError> {
        params.validate()?;
        let pixel_width = params.pixel_width();
        let pixel_height = params.pixel_height();
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionResize {
                session_id: params.session_id.clone(),
                cols: params.cols,
                rows: params.rows,
                pixel_width,
                pixel_height,
            })
            .await?
        {
            Response::Ok => Ok(SessionResizeResult {
                resized: true,
                session_id: params.session_id,
                cols: params.cols,
                rows: params.rows,
                pixel_width,
                pixel_height,
            }),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    pub async fn session_snapshot(
        &self,
        params: SessionSnapshotParams,
    ) -> Result<SessionSnapshotResult, ClientError> {
        params.validate()?;
        let include_lines = params.include_lines();
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionSnapshot {
                session_id: params.session_id,
            })
            .await?
        {
            Response::Snapshot(snapshot) => Ok(snapshot_payload(&snapshot, include_lines)),
            other => Err(unexpected_response("snapshot", &other)),
        }
    }

    /// `session.subscribe` handshake (single-shot). Returns the initial
    /// snapshot when `last_seq == 0` or replay fell behind the delta window;
    /// callers that need the replayed/live deltas should subscribe over a
    /// long-lived [`crate::AsyncEventConnection`] instead.
    pub async fn session_subscribe(
        &self,
        session_id: &str,
        last_seq: u64,
    ) -> Result<Option<TerminalSnapshot>, ClientError> {
        crate::params::require_non_empty("session_id", session_id)?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionSubscribe {
                session_id: session_id.to_string(),
                last_seq,
            })
            .await?
        {
            Response::Snapshot(snapshot) => Ok(Some(snapshot)),
            Response::Ok => Ok(None),
            other => Err(unexpected_response("snapshot", &other)),
        }
    }

    pub async fn session_wait(&self, params: SessionWaitParams) -> Result<WaitMatch, ClientError> {
        let options = params.resolve()?;
        let interval = Duration::from_millis(options.interval_ms);
        let deadline = Instant::now() + Duration::from_millis(options.timeout_ms);
        let mut conn = self.connect().await?;
        loop {
            match conn
                .call(Request::SessionSnapshot {
                    session_id: params.session_id.clone(),
                })
                .await?
            {
                Response::Snapshot(snapshot) => {
                    if snapshot_text(&snapshot).contains(&params.text) {
                        return Ok(WaitMatch {
                            matched: true,
                            session_id: snapshot.session_id,
                            seq: snapshot.seq,
                            revision: snapshot.revision,
                            text: params.text,
                        });
                    }
                }
                other => return Err(unexpected_response("snapshot", &other)),
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            tokio::time::sleep(interval.min(deadline.saturating_duration_since(now))).await;
        }
        Err(crate::client_blocking::wait_timeout_error(
            &params,
            options.timeout_ms,
        ))
    }

    pub async fn command_run(
        &self,
        params: CommandRunParams,
    ) -> Result<CommandRunResult, ClientError> {
        let target = params.resolve_target()?;
        let args = params.args_or_default();
        let mut conn = self.connect().await?;
        match conn
            .call(Request::CommandRun {
                profile_id: params.profile_id.clone(),
                command_id: params.command_id.clone(),
                args,
                target: target.clone(),
                source: self.source,
            })
            .await?
        {
            Response::Ok => Ok(CommandRunResult {
                sent: true,
                profile_id: params.profile_id,
                command_id: params.command_id,
                target: target_to_string(&target),
                source: source_name(self.source).to_string(),
            }),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    /// Fetch a raw terminal snapshot (used by `attach`-style helpers / tests).
    pub async fn terminal_snapshot(
        &self,
        session_id: &str,
    ) -> Result<TerminalSnapshot, ClientError> {
        crate::params::require_non_empty("session_id", session_id)?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionSnapshot {
                session_id: session_id.to_string(),
            })
            .await?
        {
            Response::Snapshot(snapshot) => Ok(snapshot),
            other => Err(unexpected_response("snapshot", &other)),
        }
    }
    // ---- SFTP file operations (docs/15; CLI + MCP) ----

    pub async fn sftp_open(&self, params: SftpSessionParams) -> Result<SftpListResult, ClientError> {
        params.validate()?;
        match self.connect().await?.call(Request::SftpOpen { session_id: params.session_id }).await? {
            Response::SftpListed { session_id, path, files } => Ok(SftpListResult { session_id, path, files }),
            other => Err(unexpected_response("sftpListed", &other)),
        }
    }

    pub async fn sftp_close(&self, params: SftpSessionParams) -> Result<(), ClientError> {
        params.validate()?;
        match self.connect().await?.call(Request::SftpClose { session_id: params.session_id }).await? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    pub async fn sftp_list(&self, params: SftpPathParams) -> Result<SftpListResult, ClientError> {
        params.validate()?;
        match self.connect().await?.call(Request::SftpList { session_id: params.session_id, path: params.path }).await? {
            Response::SftpListed { session_id, path, files } => Ok(SftpListResult { session_id, path, files }),
            other => Err(unexpected_response("sftpListed", &other)),
        }
    }

    pub async fn sftp_mkdir(&self, params: SftpPathParams) -> Result<(), ClientError> {
        params.validate()?;
        match self.connect().await?.call(Request::SftpMkdir { session_id: params.session_id, path: params.path }).await? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    pub async fn sftp_rename(&self, params: SftpRenameParams) -> Result<(), ClientError> {
        params.validate()?;
        match self.connect().await?.call(Request::SftpRename {
            session_id: params.session_id,
            from: params.from,
            to: params.to,
            overwrite: params.overwrite,
        }).await? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    pub async fn sftp_delete(&self, params: SftpDeleteParams) -> Result<(), ClientError> {
        params.validate()?;
        match self.connect().await?.call(Request::SftpDelete {
            session_id: params.session_id,
            path: params.path,
            recursive: params.recursive,
        }).await? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    pub async fn sftp_upload(&self, params: SftpUploadParams) -> Result<SftpTransferResult, ClientError> {
        params.validate()?;
        match self.connect().await?.call(Request::SftpUpload {
            session_id: params.session_id,
            local_paths: params.local_paths,
            remote_dir: params.remote_dir,
            overwrite: params.overwrite,
        }).await? {
            Response::SftpTransfer { transfer } => Ok(SftpTransferResult { transfer }),
            other => Err(unexpected_response("sftpTransfer", &other)),
        }
    }

    pub async fn sftp_download(&self, params: SftpDownloadParams) -> Result<SftpTransferResult, ClientError> {
        params.validate()?;
        match self.connect().await?.call(Request::SftpDownload {
            session_id: params.session_id,
            remote_paths: params.remote_paths,
            local_dir: params.local_dir,
            overwrite: params.overwrite,
        }).await? {
            Response::SftpTransfer { transfer } => Ok(SftpTransferResult { transfer }),
            other => Err(unexpected_response("sftpTransfer", &other)),
        }
    }

    pub async fn sftp_cancel(&self, params: SftpCancelParams) -> Result<(), ClientError> {
        params.validate()?;
        match self.connect().await?.call(Request::SftpCancel {
            session_id: params.session_id,
            transfer_id: params.transfer_id,
        }).await? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    pub async fn sftp_transfers(&self, params: SftpSessionParams) -> Result<SftpTransfersResult, ClientError> {
        params.validate()?;
        match self.connect().await?.call(Request::SftpTransfers { session_id: params.session_id }).await? {
            Response::SftpTransfers { transfers } => Ok(SftpTransfersResult { transfers }),
            other => Err(unexpected_response("sftpTransfers", &other)),
        }
    }

    pub async fn sftp_stage_download(&self, params: SftpDownloadParams) -> Result<SftpStagedResult, ClientError> {
        params.validate()?;
        match self.connect().await?.call(Request::SftpStageDownload {
            session_id: params.session_id,
            remote_paths: params.remote_paths,
        }).await? {
            Response::SftpStaged { entries } => Ok(SftpStagedResult { entries }),
            other => Err(unexpected_response("sftpStaged", &other)),
        }
    }

    // ---- SCP file operations (docs/15; CLI + MCP, no GUI) ----

    pub async fn scp_upload(&self, params: ScpUploadParams) -> Result<SftpTransferResult, ClientError> {
        params.validate()?;
        match self.connect().await?.call(Request::ScpUpload {
            session_id: params.session_id,
            local_paths: params.local_paths,
            remote_target: params.remote_target,
            recursive: params.recursive,
            preserve_times: params.preserve_times,
        }).await? {
            Response::SftpTransfer { transfer } => Ok(SftpTransferResult { transfer }),
            other => Err(unexpected_response("sftpTransfer", &other)),
        }
    }

    pub async fn scp_download(&self, params: ScpDownloadParams) -> Result<SftpTransferResult, ClientError> {
        params.validate()?;
        match self.connect().await?.call(Request::ScpDownload {
            session_id: params.session_id,
            remote_paths: params.remote_paths,
            local_target: params.local_target,
            recursive: params.recursive,
        }).await? {
            Response::SftpTransfer { transfer } => Ok(SftpTransferResult { transfer }),
            other => Err(unexpected_response("sftpTransfer", &other)),
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_protocol::Request;

    fn unique_socket(prefix: &str) -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        format!("{prefix}-{}-{nanos}", std::process::id())
    }

    #[tokio::test]
    async fn session_open_directory_uses_protocol_request() {
        use rabby_protocol::{ConnectionType, Message, SessionInfo, SessionState};

        let socket = unique_socket("rabby-cc-async-open-dir");
        let listener = rabby_ipc::IpcListener::bind(&socket).await.unwrap();
        let server = tokio::spawn(async move {
            let mut conn = listener.accept().await.unwrap();
            let Message::Request { id, body } = conn.read_message().await.unwrap() else {
                panic!("expected request");
            };
            assert!(matches!(
                body,
                Request::SessionOpenDirectory { directory } if directory == "/tmp/work"
            ));
            conn.write_message(&Message::Response {
                id,
                body: Response::Session(SessionInfo {
                    id: "s-async-dir".into(),
                    profile_id: "windows-pwsh".into(),
                    state: SessionState::Connected,
                    connection_type: ConnectionType::Local,
                    profile_revision: 2,
                    recording: false,
                    display_name: "Local Shell".into(),
                    alias: None,
                }),
            })
            .await
            .unwrap();
        });
        let client = AsyncClient::new(socket, ClientSource::Mcp);
        let err = client.session_open_directory(" ").await.unwrap_err();
        assert_eq!(err.code, "invalid_argument");
        let result = client.session_open_directory("/tmp/work").await.unwrap();
        assert_eq!(result.session_id, "s-async-dir");
        assert_eq!(result.profile_id, "windows-pwsh");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn hung_core_request_times_out_with_structured_ipc_timeout() {
        let socket = unique_socket("rabby-core-client-timeout");
        let listener = rabby_ipc::IpcListener::bind(&socket).await.unwrap();
        // Accept and hold the connection open without replying.
        let server = tokio::spawn(async move {
            let _conn = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
        });

        let mut conn = AsyncConnection::connect_with_timeout(&socket, Duration::from_millis(80))
            .await
            .unwrap();
        let started = Instant::now();
        let err = conn.call(Request::SystemMetrics).await.unwrap_err();
        assert_eq!(err.code, IPC_TIMEOUT);
        assert!(started.elapsed() < Duration::from_secs(2), "timeout must be prompt");
        let value = err.to_value();
        assert_eq!(value["code"], IPC_TIMEOUT);
        assert_eq!(value["timeout_ms"], 80);
        assert!(err.message.contains("timed out"));
        server.abort();

        assert!(
            DEFAULT_CALL_TIMEOUT >= Duration::from_secs(10),
            "default timeout must allow slow SSH opens while still bounding hangs"
        );
        let client = AsyncClient::new("unused", ClientSource::Mcp);
        assert_eq!(client.call_timeout(), DEFAULT_CALL_TIMEOUT);
        let custom = client.with_call_timeout(Duration::from_millis(250));
        assert_eq!(custom.call_timeout(), Duration::from_millis(250));
    }
}
