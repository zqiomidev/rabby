//! Tokio-friendly shared-operation client used by the MCP Server and SDK.
//!
//! Requests are multiplexed over one shared IPC connection (unique request ids
//! + oneshot response slots; see `async_shared`), so concurrent tool calls
//! reuse the connection without interleaving frames and reconnect after a
//! transport failure. This client **never launches Core**: connection failures
//! surface as structured `core_unavailable` errors.

use std::time::Duration;

use rabby_protocol::{
    ClientSource, CoreMetrics, Event, McpServerStatus, PluginActionResult, PluginStatus, Request,
    Response, SessionInfo, SessionLogListResult, SessionLogReadResult, SessionLogSearchResult,
    SessionReadResult, TerminalHistory, TerminalSnapshot, TerminalSnapshotSlice,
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
use crate::error::{unexpected_response, ClientError};
use crate::params::{
    CommandRunParams, PluginActionParams, PluginStatusParams, ProfileCreateParams, ProfileIdParams,
    LogReadParams, LogSearchParams, ProfileImportParams, ProfileSaveParams, SessionCloseParams,
    SessionFocusParams, SessionHistoryParams, SessionInputParams, SessionLoggingParams,
    SessionOpenParams, SessionReadParams, SessionReconnectParams, SessionRenameParams,
    SessionResizeParams, SessionSnapshotParams, SessionStatsParams, SessionWaitParams,
    ScpDownloadParams, ScpUploadParams, SftpCancelParams, SftpDeleteParams, SftpDownloadParams,
    SftpPathParams, SftpRenameParams, SftpSessionParams, SftpUploadParams,
};
use crate::async_shared::{SharedAsyncPool, SharedHandle};
use crate::snapshot::{history_lines, snapshot_lines, snapshot_payload};
use crate::wait::find_line_match;
use crate::target::target_to_string;

/// Default per-request IPC timeout. Keeps a wedged Core from hanging MCP
/// tool calls forever; long polls (`session_wait`) enforce their own overall
/// timeout per request and poll in short snapshot calls.
pub const DEFAULT_CALL_TIMEOUT: Duration = Duration::from_secs(60);
/// Default timeout for establishing a local IPC connection.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Recent scrollback lines scanned by `session_wait` as a fallback when the
/// matched text has already scrolled out of the visible grid.
pub const WAIT_HISTORY_LINES: u32 = 1000;

pub use crate::async_connection::AsyncConnection;

/// Cloneable async Core client with a fixed audit `source`.
#[derive(Debug, Clone)]
pub struct AsyncClient {
    socket: String,
    source: ClientSource,
    client_name: String,
    call_timeout: Duration,
    connect_timeout: Duration,
    shared: SharedAsyncPool,
}

impl AsyncClient {
    /// Create a client for `socket` with a fixed source (MCP adapter passes
    /// [`ClientSource::Mcp`], SDK passes [`ClientSource::Sdk`]). Never launches Core.
    pub fn new(socket: impl Into<String>, source: ClientSource) -> Self {
        let socket = socket.into();
        let client_name = source_name(source).to_string();
        Self {
            shared: SharedAsyncPool::new(socket.clone()),
            socket,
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

    async fn connect(&self) -> Result<SharedHandle, ClientError> {
        self.shared
            .connect(self.connect_timeout, self.call_timeout)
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

    async fn hello_on(&self, conn: &mut SharedHandle) -> Result<HelloInfo, ClientError> {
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

    /// Lightweight Profile revision check (`profile.revision`) for cache
    /// invalidation without transferring Profile content.
    pub async fn profile_revision(&self, id: &str) -> Result<u64, ClientError> {
        crate::params::require_non_empty("id", id)?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::ProfileRevision {
                id: id.to_string(),
            })
            .await?
        {
            Response::ProfileRevision { revision } => Ok(revision),
            other => Err(unexpected_response("profileRevision", &other)),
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

    /// List recorded session log files (metadata only, `session.logs.list`).
    pub async fn log_list(&self) -> Result<SessionLogListResult, ClientError> {
        let mut conn = self.connect().await?;
        match conn.call(Request::SessionLogsList).await? {
            Response::SessionLogsList(result) => Ok(result),
            other => Err(unexpected_response("sessionLogsList", &other)),
        }
    }

    /// Bounded ANSI-normalized tail read of one recorded log file.
    pub async fn log_read(&self, params: LogReadParams) -> Result<SessionLogReadResult, ClientError> {
        params.validate()?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionLogsRead {
                file: params.file,
                max_lines: params.max_lines,
                strip_ansi: params.strip_ansi,
            })
            .await?
        {
            Response::SessionLogsRead(result) => Ok(result),
            other => Err(unexpected_response("sessionLogsRead", &other)),
        }
    }

    /// Bounded substring search across recorded log files.
    pub async fn log_search(
        &self,
        params: LogSearchParams,
    ) -> Result<SessionLogSearchResult, ClientError> {
        params.validate()?;
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionLogsSearch {
                query: params.query,
                case_sensitive: params.case_sensitive,
                file: params.file,
                max_matches: params.max_matches,
                context_lines: params.context_lines,
                offset: params.offset,
                strip_ansi: params.strip_ansi,
            })
            .await?
        {
            Response::SessionLogsSearch(result) => Ok(result),
            other => Err(unexpected_response("sessionLogsSearch", &other)),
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

    async fn wait_screen_match(
        &self,
        params: &SessionWaitParams,
        context_lines: usize,
    ) -> Result<Option<WaitMatch>, ClientError> {
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionSnapshot {
                session_id: params.session_id.clone(),
            })
            .await?
        {
            Response::Snapshot(snapshot) => {
                let lines = snapshot_lines(&snapshot);
                let Some(hit) = find_line_match(&lines, &params.text, context_lines, true) else {
                    return Ok(None);
                };
                Ok(Some(WaitMatch {
                    matched: true,
                    session_id: snapshot.session_id,
                    seq: snapshot.seq,
                    revision: snapshot.revision,
                    text: params.text.clone(),
                    matched_line: Some(hit.matched_line),
                    context: hit.context,
                    source: Some("screen".to_string()),
                }))
            }
            other => Err(unexpected_response("snapshot", &other)),
        }
    }

    async fn wait_history_lines(
        &self,
        session_id: &str,
    ) -> Result<(Vec<String>, u64, u64), ClientError> {
        let mut conn = self.connect().await?;
        match conn
            .call(Request::SessionHistory {
                session_id: session_id.to_string(),
                max_lines: WAIT_HISTORY_LINES,
            })
            .await?
        {
            Response::History(history) => {
                Ok((history_lines(&history), history.seq, history.revision))
            }
            other => Err(unexpected_response("history", &other)),
        }
    }

    async fn wait_history_match(
        &self,
        params: &SessionWaitParams,
        context_lines: usize,
    ) -> Result<Option<WaitMatch>, ClientError> {
        let (lines, seq, revision) = self.wait_history_lines(&params.session_id).await?;
        let Some(hit) = find_line_match(&lines, &params.text, context_lines, true) else {
            return Ok(None);
        };
        Ok(Some(WaitMatch {
            matched: true,
            session_id: params.session_id.clone(),
            seq,
            revision,
            text: params.text.clone(),
            matched_line: Some(hit.matched_line),
            context: hit.context,
            source: Some("history".to_string()),
        }))
    }

    async fn open_wait_events(
        &self,
        session_id: &str,
    ) -> Result<crate::events::AsyncEventConnection, ClientError> {
        let mut conn = crate::events::AsyncEventConnection::connect_with_timeouts(
            &self.socket,
            self.source,
            self.connect_timeout,
            self.call_timeout,
        )
        .await?;
        conn = conn.with_client_name(self.client_name.clone());
        conn.session_set_visible(&[session_id.to_string()]).await?;
        Ok(conn)
    }

    /// Wait until `text` appears in the visible screen or in recent scrollback
    /// (`session.wait`). Event-driven: a dedicated visibility-filtered
    /// connection wakes the waiter on terminal deltas/resync instead of polling
    /// the full viewport every `interval_ms`.
    ///
    /// Scrollback fallback only considers text that was **not** already present
    /// in scrollback when the wait began, so an old line cannot satisfy a new
    /// wait. When the match happened in scrollback the result reports
    /// `source: "history"`.
    pub async fn session_wait(&self, params: SessionWaitParams) -> Result<WaitMatch, ClientError> {
        let options = params.resolve()?;
        let context = options.context_lines as usize;
        let deadline = Instant::now() + Duration::from_millis(options.timeout_ms);
        if let Some(matched) = self.wait_screen_match(&params, context).await? {
            return Ok(matched);
        }
        // Capture whether the query already exists in scrollback before the
        // wait starts; old scrollback lines must not satisfy this wait.
        let (baseline_lines, _, _) = self.wait_history_lines(&params.session_id).await?;
        let history_enabled = !baseline_lines.iter().any(|line| line.contains(&params.text));
        if history_enabled {
            if let Some(matched) = self.wait_history_match(&params, context).await? {
                return Ok(matched);
            }
        }
        let mut events = self.open_wait_events(&params.session_id).await.ok();
        if events.is_some() {
            // Close the race between the first snapshot and visibility setup.
            if let Some(matched) = self.wait_screen_match(&params, context).await? {
                return Ok(matched);
            }
        }
        let history_interval = Duration::from_millis(options.interval_ms.max(50));
        let mut last_history_check = Instant::now();
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let remaining = deadline.saturating_duration_since(now);
            match events.as_mut() {
                Some(conn) => match tokio::time::timeout(remaining, conn.next_event()).await {
                    Ok(Ok(Event::TerminalDelta(delta)))
                        if delta.session_id == params.session_id =>
                    {
                        if let Some(matched) = self.wait_screen_match(&params, context).await? {
                            return Ok(matched);
                        }
                        if history_enabled && last_history_check.elapsed() >= history_interval {
                            last_history_check = Instant::now();
                            if let Some(matched) = self.wait_history_match(&params, context).await? {
                                return Ok(matched);
                            }
                        }
                    }
                    Ok(Ok(Event::TerminalResync { session_id, .. }))
                        if session_id == params.session_id =>
                    {
                        if let Some(matched) = self.wait_screen_match(&params, context).await? {
                            return Ok(matched);
                        }
                        if history_enabled && last_history_check.elapsed() >= history_interval {
                            last_history_check = Instant::now();
                            if let Some(matched) = self.wait_history_match(&params, context).await? {
                                return Ok(matched);
                            }
                        }
                    }
                    Ok(Ok(_)) => {}
                    Ok(Err(_)) => events = None,
                    Err(_) => break,
                },
                None => {
                    let interval = Duration::from_millis(options.interval_ms);
                    tokio::time::sleep(interval.min(remaining)).await;
                    if let Some(matched) = self.wait_screen_match(&params, context).await? {
                        return Ok(matched);
                    }
                    if history_enabled {
                        if let Some(matched) = self.wait_history_match(&params, context).await? {
                            return Ok(matched);
                        }
                    }
                }
            }
        }
        if let Some(matched) = self.wait_screen_match(&params, context).await? {
            return Ok(matched);
        }
        if history_enabled {
            if let Some(matched) = self.wait_history_match(&params, context).await? {
                return Ok(matched);
            }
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
mod tests;
