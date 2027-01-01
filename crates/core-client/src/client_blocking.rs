//! Synchronous shared-operation client used by the CLI.

use std::time::{Duration, Instant};

use rabby_ipc::BlockingConnection;
use rabby_protocol::{
    ClientSource, CoreMetrics, McpServerStatus, PluginActionResult, PluginStatus, Request,
    Response, SessionInfo, SessionLogListResult, SessionLogReadResult, SessionLogSearchResult,
    SessionReadResult, TerminalHistory, TerminalSnapshot, TerminalSnapshotSlice,
};
use serde_json::json;

use crate::dto::{
    source_name, CommandRunResult, SftpListResult, SftpStagedResult, SftpTransferResult, SftpTransfersResult, HelloInfo, PluginListResult, ProfileListResult,
    ProfileSaveResult, ProfileShowResult, ProfileValidateResult, SessionCloseResult,
    SessionFocusResult, SessionInputResult, SessionListResult, SessionLoggingResult,
    ProfileImportResult, SessionOpenResult, SessionReconnectResult, SessionResizeResult, SessionSnapshotResult,
    SessionStatsResult, SystemStatus, WaitMatch,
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
use crate::snapshot::snapshot_payload;
use crate::target::target_to_string;

mod wait;

/// Blocking client over one persistent IPC connection.
///
/// `source` is fixed at construction (`ClientSource::Cli` for the CLI
/// adapter); operation parameters have no `source` field so callers cannot
/// forge the audit origin.
pub struct BlockingClient {
    conn: BlockingConnection,
    socket: String,
    source: ClientSource,
}

impl BlockingClient {
    /// Connect to Core on `socket`. Never launches Core.
    pub fn connect(socket: &str, source: ClientSource) -> Result<Self, ClientError> {
        let conn = BlockingConnection::connect(socket)
            .map_err(|e| ClientError::core_unavailable(socket, e))?;
        Ok(Self {
            conn,
            socket: socket.to_string(),
            source,
        })
    }

    pub fn socket(&self) -> &str {
        &self.socket
    }

    pub fn source(&self) -> ClientSource {
        self.source
    }

    /// Consume the client and return the underlying connection (for event
    /// streaming after a subscribe / watch request).
    pub fn into_connection(self) -> BlockingConnection {
        self.conn
    }

    fn call(&mut self, body: Request) -> Result<Response, ClientError> {
        match self.conn.call(body).map_err(ClientError::ipc_error)? {
            Response::Error { code, message, details } => {
                Err(ClientError::from_core_details(code, message, details))
            }
            other => Ok(other),
        }
    }

    /// Perform a long-running RPC (SSH connect, transfer, plugin action)
    /// without the default 2s read timeout; the connection's previous timeout
    /// is restored afterwards.
    fn call_long(&mut self, body: Request) -> Result<Response, ClientError> {
        let previous = self.conn.read_timeout();
        self.conn.set_read_timeout(None);
        let result = self.call(body);
        self.conn.set_read_timeout(previous);
        result
    }

    /// Handshake + status (`system.status`).
    pub fn system_status(&mut self) -> Result<SystemStatus, ClientError> {
        let hello = self.system_hello()?;
        match self.call(Request::SystemStatus)? {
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

    /// Single strict `system.hello` handshake.
    pub fn system_hello(&mut self) -> Result<HelloInfo, ClientError> {
        let hello = self.call(Request::SystemHello {
            client_name: source_name(self.source).to_string(),
            client_source: self.source,
            protocol_version: rabby_protocol::PROTOCOL_VERSION,
        })?;
        match hello {
            Response::Hello {
                protocol_version,
                capabilities,
            } => Ok(HelloInfo {
                protocol_version,
                capabilities,
            }),
            other => Err(unexpected_response("hello", &other)),
        }
    }

    /// Read-only status of Core's embedded Streamable HTTP MCP listener
    /// (`mcp.httpStatus`; never contains secret values).
    pub fn mcp_http_status(&mut self) -> Result<McpServerStatus, ClientError> {
        match self.call(Request::McpHttpStatus)? {
            Response::McpHttpStatus { mut servers } => servers.pop().ok_or_else(|| {
                ClientError::new("unexpected_response", "Core returned an empty mcp.httpStatus entry")
            }),
            other => Err(unexpected_response("mcpHttpStatus", &other)),
        }
    }

    /// Operate Core's embedded Streamable HTTP MCP listener (start/stop/restart).
    pub fn mcp_http_control(&mut self, action: &str) -> Result<McpServerStatus, ClientError> {
        match self.call(Request::McpHttpControl { action: action.to_string() })? {
            Response::McpHttpStatus { mut servers } => servers.pop().ok_or_else(|| {
                ClientError::new("unexpected_response", "Core returned an empty mcp.httpControl entry")
            }),
            other => Err(unexpected_response("mcpHttpControl", &other)),
        }
    }

    /// Aggregate Core performance/transport counters (`system.metrics`).
    pub fn system_metrics(&mut self) -> Result<CoreMetrics, ClientError> {
        match self.call(Request::SystemMetrics)? {
            Response::Metrics(metrics) => Ok(metrics),
            other => Err(unexpected_response("metrics", &other)),
        }
    }

    /// Request a graceful Core daemon shutdown (`system.shutdown`). Sends
    /// `system.hello` first so Core audits the bound client source.
    pub fn system_shutdown(&mut self) -> Result<(), ClientError> {
        let _ = self.system_hello()?;
        match self.call(Request::SystemShutdown)? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    /// List discovered plugins with validation diagnostics, grants, runtime
    /// state and declarative contributions (`plugin.list`).
    pub fn plugin_list(&mut self) -> Result<PluginListResult, ClientError> {
        match self.call(Request::PluginList)? {
            Response::PluginList { plugins } => Ok(PluginListResult { plugins }),
            other => Err(unexpected_response("pluginList", &other)),
        }
    }

    /// Query one plugin's status (`plugin.status`).
    pub fn plugin_status(
        &mut self,
        params: PluginStatusParams,
    ) -> Result<PluginStatus, ClientError> {
        params.validate()?;
        match self.call(Request::PluginStatus {
            plugin_id: params.plugin_id,
        })? {
            Response::PluginStatus(status) => Ok(status),
            other => Err(unexpected_response("pluginStatus", &other)),
        }
    }

    /// Invoke a declared plugin action (`plugin.action`).
    pub fn plugin_action(
        &mut self,
        params: PluginActionParams,
    ) -> Result<PluginActionResult, ClientError> {
        params.validate()?;
        match self.call_long(Request::PluginAction {
            plugin_id: params.plugin_id,
            action_id: params.action_id,
            session_id: params.session_id,
            args: params.args,
        })? {
            Response::PluginAction(result) => Ok(result),
            other => Err(unexpected_response("pluginAction", &other)),
        }
    }

    /// Declare visible/active sessions for delta push filtering.
    pub fn session_set_visible(&mut self, session_ids: &[String]) -> Result<(), ClientError> {
        match self.call(Request::SessionSetVisible { session_ids: session_ids.to_vec() })? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    /// Fetch one paginated visible-grid snapshot slice.
    pub fn session_snapshot_slice(
        &mut self,
        session_id: &str,
        start_row: u16,
        max_rows: u16,
    ) -> Result<TerminalSnapshotSlice, ClientError> {
        crate::params::require_non_empty("session_id", session_id)?;
        match self.call(Request::SessionSnapshotSlice {
            session_id: session_id.to_string(),
            start_row,
            max_rows,
        })? {
            Response::SnapshotSlice(slice) => Ok(slice),
            other => Err(unexpected_response("snapshotSlice", &other)),
        }
    }

    pub fn profile_list(&mut self) -> Result<ProfileListResult, ClientError> {
        match self.call(Request::ProfileList)? {
            Response::Profiles(profiles) => Ok(ProfileListResult { profiles }),
            other => Err(unexpected_response("profiles", &other)),
        }
    }

    /// Lightweight Profile revision check (`profile.revision`) for cache
    /// invalidation without transferring Profile content.
    pub fn profile_revision(&mut self, id: &str) -> Result<u64, ClientError> {
        let id = id.trim();
        crate::params::require_non_empty("id", id)?;
        match self.call(Request::ProfileRevision { id: id.to_string() })? {
            Response::ProfileRevision { revision } => Ok(revision),
            other => Err(unexpected_response("profileRevision", &other)),
        }
    }

    pub fn profile_show(&mut self, params: ProfileIdParams) -> Result<ProfileShowResult, ClientError> {
        params.validate()?;
        match self.call(Request::ProfileRead { id: params.id })? {
            Response::Profile(profile) => Ok(ProfileShowResult { profile }),
            other => Err(unexpected_response("profile", &other)),
        }
    }

    pub fn profile_validate(
        &mut self,
        params: ProfileIdParams,
    ) -> Result<ProfileValidateResult, ClientError> {
        params.validate()?;
        match self.call(Request::ProfileValidate { id: params.id })? {
            Response::Diagnostics(diagnostics) => Ok(ProfileValidateResult { diagnostics }),
            other => Err(unexpected_response("diagnostics", &other)),
        }
    }

    pub fn profile_save(
        &mut self,
        params: ProfileSaveParams,
    ) -> Result<ProfileSaveResult, ClientError> {
        params.validate()?;
        let id = params.id;
        match self.call(Request::ProfileSave {
            id: id.clone(),
            expected_revision: params.expected_revision,
            content: params.content,
        })? {
            Response::Saved { revision } => Ok(ProfileSaveResult {
                saved: true,
                id,
                revision,
            }),
            other => Err(unexpected_response("saved", &other)),
        }
    }

    pub fn profile_create(
        &mut self,
        params: ProfileCreateParams,
    ) -> Result<ProfileSaveResult, ClientError> {
        params.validate()?;
        let id = params.id;
        match self.call(Request::ProfileCreate {
            id: id.clone(),
            content: params.content,
        })? {
            Response::Saved { revision } => Ok(ProfileSaveResult {
                saved: true,
                id,
                revision,
            }),
            other => Err(unexpected_response("saved", &other)),
        }
    }

    pub fn profile_import(
        &mut self,
        params: ProfileImportParams,
    ) -> Result<ProfileImportResult, ClientError> {
        params.validate()?;
        match self.call(Request::ProfileImport {
            file_name: params.file_name,
            content: params.content,
            id: params.id,
            force: params.force,
        })? {
            Response::ProfileImport(result) => Ok(result),
            other => Err(unexpected_response("profileImport", &other)),
        }
    }

    pub fn profile_delete(&mut self, id: &str) -> Result<(), ClientError> {
        let id = id.trim();
        crate::params::require_non_empty("id", id)?;
        match self.call(Request::ProfileDelete { id: id.to_string() })? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    pub fn profile_watch(&mut self) -> Result<(), ClientError> {
        match self.call(Request::ProfileWatch)? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    pub fn session_open(
        &mut self,
        params: SessionOpenParams,
    ) -> Result<SessionOpenResult, ClientError> {
        params.validate()?;
        match self.call_long(Request::SessionOpen {
            profile_id: params.profile_id,
            background: params.background,
        })? {
            Response::Session(info) => Ok(SessionOpenResult::from(info)),
            other => Err(unexpected_response("session", &other)),
        }
    }

    /// Open a local terminal in an existing directory (Shell integration,
    /// `session.openDirectory`). Core picks the default terminal Profile when
    /// it is a local shell, otherwise falls back to a detected local shell and
    /// overrides `cwd` for this session; there is no `background` field.
    pub fn session_open_directory(
        &mut self,
        directory: &str,
    ) -> Result<SessionOpenResult, ClientError> {
        crate::params::require_non_empty("directory", directory)?;
        match self.call_long(Request::SessionOpenDirectory {
            directory: directory.to_string(),
        })? {
            Response::Session(info) => Ok(SessionOpenResult::from(info)),
            other => Err(unexpected_response("session", &other)),
        }
    }

    pub fn session_list(&mut self) -> Result<SessionListResult, ClientError> {
        let sessions = match self.call(Request::SessionList)? {
            Response::Sessions(sessions) => sessions,
            other => return Err(unexpected_response("sessions", &other)),
        };
        let focused_session_id = match self.call(Request::SessionFocus { session_id: None })? {
            Response::SessionFocus { focused: true, session_id, .. } => session_id,
            Response::SessionFocus { .. } => None,
            other => return Err(unexpected_response("sessionFocus", &other)),
        };
        Ok(SessionListResult { sessions, focused_session_id })
    }

    /// Set or query Core's focused session (`session.focus`).
    pub fn session_focus(
        &mut self,
        params: SessionFocusParams,
    ) -> Result<SessionFocusResult, ClientError> {
        params.validate()?;
        match self.call(Request::SessionFocus { session_id: params.session_id })? {
            Response::SessionFocus { focused, session_id, session } => {
                Ok(SessionFocusResult { focused, session_id, session })
            }
            other => Err(unexpected_response("sessionFocus", &other)),
        }
    }

    /// Reconnect a session transport in place (same session id/history).
    pub fn session_reconnect(
        &mut self,
        params: SessionReconnectParams,
    ) -> Result<SessionReconnectResult, ClientError> {
        params.validate()?;
        match self.call_long(Request::SessionReconnect {
            session_id: params.session_id,
        })? {
            Response::SessionReconnect { accepted, session } => {
                Ok(SessionReconnectResult { accepted, session })
            }
            other => Err(unexpected_response("sessionReconnect", &other)),
        }
    }

    /// Query per-session I/O and control counters (`session.stats`).
    pub fn session_stats(
        &mut self,
        params: SessionStatsParams,
    ) -> Result<SessionStatsResult, ClientError> {
        params.validate()?;
        match self.call(Request::SessionStats {
            session_id: params.session_id.clone(),
        })? {
            Response::SessionStats { session_id, stats } => {
                Ok(SessionStatsResult { session_id, stats })
            }
            other => Err(unexpected_response("sessionStats", &other)),
        }
    }

    /// Return scrollback history above the visible viewport (`session.history`).
    pub fn session_history(
        &mut self,
        params: SessionHistoryParams,
    ) -> Result<TerminalHistory, ClientError> {
        params.validate()?;
        let max_lines = params.max_lines_or_all();
        match self.call(Request::SessionHistory {
            session_id: params.session_id,
            max_lines,
        })? {
            Response::History(history) => Ok(history),
            other => Err(unexpected_response("history", &other)),
        }
    }

    /// Bounded read-only terminal tail read (`session.read`, docs/10 §6.4).
    pub fn session_read(
        &mut self,
        params: SessionReadParams,
    ) -> Result<SessionReadResult, ClientError> {
        let resolved = params.resolve()?;
        match self.call(Request::SessionRead {
            session_id: resolved.session_id,
            max_lines: Some(resolved.max_lines),
            max_bytes: Some(resolved.max_bytes),
            filter: resolved.filter,
        })? {
            Response::SessionRead(result) => Ok(result),
            other => Err(unexpected_response("sessionRead", &other)),
        }
    }

    /// List recorded session log files (metadata only, `session.logs.list`).
    pub fn log_list(&mut self) -> Result<SessionLogListResult, ClientError> {
        match self.call(Request::SessionLogsList)? {
            Response::SessionLogsList(result) => Ok(result),
            other => Err(unexpected_response("sessionLogsList", &other)),
        }
    }

    /// Bounded ANSI-normalized tail read of one recorded log file.
    pub fn log_read(&mut self, params: LogReadParams) -> Result<SessionLogReadResult, ClientError> {
        params.validate()?;
        match self.call(Request::SessionLogsRead {
            file: params.file,
            max_lines: params.max_lines,
            strip_ansi: params.strip_ansi,
        })? {
            Response::SessionLogsRead(result) => Ok(result),
            other => Err(unexpected_response("sessionLogsRead", &other)),
        }
    }

    /// Bounded substring search across recorded log files.
    pub fn log_search(
        &mut self,
        params: LogSearchParams,
    ) -> Result<SessionLogSearchResult, ClientError> {
        params.validate()?;
        match self.call(Request::SessionLogsSearch {
            query: params.query,
            case_sensitive: params.case_sensitive,
            file: params.file,
            max_matches: params.max_matches,
            context_lines: params.context_lines,
            offset: params.offset,
            strip_ansi: params.strip_ansi,
        })? {
            Response::SessionLogsSearch(result) => Ok(result),
            other => Err(unexpected_response("sessionLogsSearch", &other)),
        }
    }

    /// Set (`Some`) or clear (`None`) the explicit per-session display alias.
    pub fn session_rename(
        &mut self,
        params: SessionRenameParams,
    ) -> Result<SessionInfo, ClientError> {
        params.validate()?;
        match self.call(Request::SessionRename {
            session_id: params.session_id,
            alias: params.alias,
        })? {
            Response::SessionRenamed(info) => Ok(info),
            other => Err(unexpected_response("sessionRenamed", &other)),
        }
    }

    /// Query or toggle live session-log recording.
    pub fn session_logging(
        &mut self,
        params: SessionLoggingParams,
    ) -> Result<SessionLoggingResult, ClientError> {
        params.validate()?;
        match self.call(Request::SessionLogging {
            session_id: params.session_id,
            enabled: params.enabled,
        })? {
            Response::SessionLogging { session_id, recording } => {
                Ok(SessionLoggingResult { session_id, recording })
            }
            other => Err(unexpected_response("sessionLogging", &other)),
        }
    }

    pub fn session_close(
        &mut self,
        params: SessionCloseParams,
    ) -> Result<SessionCloseResult, ClientError> {
        params.validate()?;
        match self.call(Request::SessionClose {
            session_id: params.session_id.clone(),
        })? {
            Response::Ok => Ok(SessionCloseResult {
                closed: true,
                session_id: params.session_id,
            }),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    pub fn session_input(
        &mut self,
        params: SessionInputParams,
    ) -> Result<SessionInputResult, ClientError> {
        let prepared = params.prepare()?;
        match self.call(Request::SessionInput {
            session_id: prepared.session_id.clone(),
            target: prepared.target.clone(),
            data_base64: crate::input::encode_base64(&prepared.bytes),
            source: self.source,
        })? {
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

    pub fn session_resize(
        &mut self,
        params: SessionResizeParams,
    ) -> Result<SessionResizeResult, ClientError> {
        params.validate()?;
        let pixel_width = params.pixel_width();
        let pixel_height = params.pixel_height();
        match self.call(Request::SessionResize {
            session_id: params.session_id.clone(),
            cols: params.cols,
            rows: params.rows,
            pixel_width,
            pixel_height,
        })? {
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

    pub fn session_snapshot(
        &mut self,
        params: SessionSnapshotParams,
    ) -> Result<SessionSnapshotResult, ClientError> {
        params.validate()?;
        let include_lines = params.include_lines();
        match self.call(Request::SessionSnapshot {
            session_id: params.session_id,
        })? {
            Response::Snapshot(snapshot) => Ok(snapshot_payload(&snapshot, include_lines)),
            other => Err(unexpected_response("snapshot", &other)),
        }
    }

    /// Wait until `text` appears in the rendered snapshot (`session.wait`).
    /// Event-driven: a dedicated visibility-filtered connection wakes the
    /// waiter on terminal deltas/resync instead of polling the full viewport
    /// every `interval_ms`; snapshots are taken only on wakeups (plus a final
    /// race-free check at the deadline). `interval_ms` remains the fallback
    /// cadence only if the event connection cannot be established.
    pub fn session_wait(&mut self, params: SessionWaitParams) -> Result<WaitMatch, ClientError> {
        let options = params.resolve()?;
        let context = options.context_lines as usize;
        let deadline = Instant::now() + Duration::from_millis(options.timeout_ms);
        if let Some(matched) = self.wait_screen_match(&params, context)? {
            return Ok(matched);
        }
        // Old scrollback lines must not satisfy a wait that started later.
        let (baseline_lines, _, _) = self.wait_history_lines(&params.session_id)?;
        let history_enabled = !baseline_lines.iter().any(|line| line.contains(&params.text));
        if history_enabled {
            if let Some(matched) = self.wait_history_match(&params, context)? {
                return Ok(matched);
            }
        }
        let mut events = self.open_wait_events(
            &params.session_id,
            deadline.saturating_duration_since(Instant::now()),
        );
        if events.is_some() {
            // Close the race between the first snapshot and visibility setup.
            if let Some(matched) = self.wait_screen_match(&params, context)? {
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
                Some(conn) => {
                    conn.set_read_timeout(Some(remaining));
                    match conn.read_message() {
                        Ok(rabby_protocol::Message::Event(rabby_protocol::Event::TerminalDelta(
                            delta,
                        ))) if delta.session_id == params.session_id => {
                            if let Some(matched) = self.wait_screen_match(&params, context)? {
                                return Ok(matched);
                            }
                            if history_enabled && last_history_check.elapsed() >= history_interval {
                                last_history_check = Instant::now();
                                if let Some(matched) =
                                    self.wait_history_match(&params, context)?
                                {
                                    return Ok(matched);
                                }
                            }
                        }
                        Ok(rabby_protocol::Message::Event(
                            rabby_protocol::Event::TerminalResync { session_id, .. },
                        )) if session_id == params.session_id => {
                            if let Some(matched) = self.wait_screen_match(&params, context)? {
                                return Ok(matched);
                            }
                            if history_enabled && last_history_check.elapsed() >= history_interval {
                                last_history_check = Instant::now();
                                if let Some(matched) =
                                    self.wait_history_match(&params, context)?
                                {
                                    return Ok(matched);
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(rabby_ipc::IpcError::Timeout { .. }) => break,
                        Err(_) => events = None,
                    }
                }
                None => {
                    let interval = Duration::from_millis(options.interval_ms);
                    std::thread::sleep(interval.min(remaining));
                    if let Some(matched) = self.wait_screen_match(&params, context)? {
                        return Ok(matched);
                    }
                    if history_enabled {
                        if let Some(matched) = self.wait_history_match(&params, context)? {
                            return Ok(matched);
                        }
                    }
                }
            }
        }
        if let Some(matched) = self.wait_screen_match(&params, context)? {
            return Ok(matched);
        }
        if history_enabled {
            if let Some(matched) = self.wait_history_match(&params, context)? {
                return Ok(matched);
            }
        }
        Err(wait_timeout_error(&params, options.timeout_ms))
    }

    pub fn command_run(
        &mut self,
        params: CommandRunParams,
    ) -> Result<CommandRunResult, ClientError> {
        let target = params.resolve_target()?;
        let args = params.args_or_default();
        match self.call(Request::CommandRun {
            profile_id: params.profile_id.clone(),
            command_id: params.command_id.clone(),
            args,
            target: target.clone(),
            source: self.source,
        })? {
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

    /// `session.subscribe` handshake for `session stream` / `attach`.
    /// Returns the initial snapshot when `last_seq == 0` (or when replay fell
    /// behind the delta window).
    pub fn session_subscribe(
        &mut self,
        session_id: &str,
        last_seq: u64,
    ) -> Result<Option<TerminalSnapshot>, ClientError> {
        crate::params::require_non_empty("session_id", session_id)?;
        match self.call(Request::SessionSubscribe {
            session_id: session_id.to_string(),
            last_seq,
        })? {
            Response::Snapshot(snapshot) => Ok(Some(snapshot)),
            Response::Ok => Ok(None),
            other => Err(unexpected_response("snapshot", &other)),
        }
    }

    /// Fetch one raw terminal snapshot (`session.snapshot`) including `seq`,
    /// grid dimensions and cursor. Used by `attach` resync on an independent
    /// control connection so the event stream is never interleaved.
    pub fn terminal_snapshot(
        &mut self,
        session_id: &str,
    ) -> Result<TerminalSnapshot, ClientError> {
        crate::params::require_non_empty("session_id", session_id)?;
        match self.call(Request::SessionSnapshot {
            session_id: session_id.to_string(),
        })? {
            Response::Snapshot(snapshot) => Ok(snapshot),
            other => Err(unexpected_response("snapshot", &other)),
        }
    }

    // ---- SFTP file operations (docs/15; CLI + MCP) ----

    pub fn sftp_open(&mut self, params: SftpSessionParams) -> Result<SftpListResult, ClientError> {
        params.validate()?;
        match self.call(Request::SftpOpen { session_id: params.session_id })? {
            Response::SftpListed { session_id, path, files } => Ok(SftpListResult { session_id, path, files }),
            other => Err(unexpected_response("sftpListed", &other)),
        }
    }

    pub fn sftp_close(&mut self, params: SftpSessionParams) -> Result<(), ClientError> {
        params.validate()?;
        match self.call(Request::SftpClose { session_id: params.session_id })? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    pub fn sftp_list(&mut self, params: SftpPathParams) -> Result<SftpListResult, ClientError> {
        params.validate()?;
        match self.call(Request::SftpList { session_id: params.session_id, path: params.path })? {
            Response::SftpListed { session_id, path, files } => Ok(SftpListResult { session_id, path, files }),
            other => Err(unexpected_response("sftpListed", &other)),
        }
    }

    pub fn sftp_mkdir(&mut self, params: SftpPathParams) -> Result<(), ClientError> {
        params.validate()?;
        match self.call(Request::SftpMkdir { session_id: params.session_id, path: params.path })? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    pub fn sftp_rename(&mut self, params: SftpRenameParams) -> Result<(), ClientError> {
        params.validate()?;
        match self.call(Request::SftpRename {
            session_id: params.session_id,
            from: params.from,
            to: params.to,
            overwrite: params.overwrite,
        })? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    pub fn sftp_delete(&mut self, params: SftpDeleteParams) -> Result<(), ClientError> {
        params.validate()?;
        match self.call(Request::SftpDelete {
            session_id: params.session_id,
            path: params.path,
            recursive: params.recursive,
        })? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    pub fn sftp_upload(&mut self, params: SftpUploadParams) -> Result<SftpTransferResult, ClientError> {
        params.validate()?;
        match self.call_long(Request::SftpUpload {
            session_id: params.session_id,
            local_paths: params.local_paths,
            remote_dir: params.remote_dir,
            overwrite: params.overwrite,
        })? {
            Response::SftpTransfer { transfer } => Ok(SftpTransferResult { transfer }),
            other => Err(unexpected_response("sftpTransfer", &other)),
        }
    }

    pub fn sftp_download(&mut self, params: SftpDownloadParams) -> Result<SftpTransferResult, ClientError> {
        params.validate()?;
        match self.call_long(Request::SftpDownload {
            session_id: params.session_id,
            remote_paths: params.remote_paths,
            local_dir: params.local_dir,
            overwrite: params.overwrite,
        })? {
            Response::SftpTransfer { transfer } => Ok(SftpTransferResult { transfer }),
            other => Err(unexpected_response("sftpTransfer", &other)),
        }
    }

    pub fn sftp_cancel(&mut self, params: SftpCancelParams) -> Result<(), ClientError> {
        params.validate()?;
        match self.call(Request::SftpCancel {
            session_id: params.session_id,
            transfer_id: params.transfer_id,
        })? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    pub fn sftp_transfers(&mut self, params: SftpSessionParams) -> Result<SftpTransfersResult, ClientError> {
        params.validate()?;
        match self.call(Request::SftpTransfers { session_id: params.session_id })? {
            Response::SftpTransfers { transfers } => Ok(SftpTransfersResult { transfers }),
            other => Err(unexpected_response("sftpTransfers", &other)),
        }
    }

    pub fn sftp_stage_download(&mut self, params: SftpDownloadParams) -> Result<SftpStagedResult, ClientError> {
        params.validate()?;
        match self.call_long(Request::SftpStageDownload {
            session_id: params.session_id,
            remote_paths: params.remote_paths,
        })? {
            Response::SftpStaged { entries } => Ok(SftpStagedResult { entries }),
            other => Err(unexpected_response("sftpStaged", &other)),
        }
    }

    // ---- SCP file operations (docs/15; CLI + MCP, no GUI) ----

    pub fn scp_upload(&mut self, params: ScpUploadParams) -> Result<SftpTransferResult, ClientError> {
        params.validate()?;
        match self.call_long(Request::ScpUpload {
            session_id: params.session_id,
            local_paths: params.local_paths,
            remote_target: params.remote_target,
            recursive: params.recursive,
            preserve_times: params.preserve_times,
        })? {
            Response::SftpTransfer { transfer } => Ok(SftpTransferResult { transfer }),
            other => Err(unexpected_response("sftpTransfer", &other)),
        }
    }

    pub fn scp_download(&mut self, params: ScpDownloadParams) -> Result<SftpTransferResult, ClientError> {
        params.validate()?;
        match self.call_long(Request::ScpDownload {
            session_id: params.session_id,
            remote_paths: params.remote_paths,
            local_target: params.local_target,
            recursive: params.recursive,
        })? {
            Response::SftpTransfer { transfer } => Ok(SftpTransferResult { transfer }),
            other => Err(unexpected_response("sftpTransfer", &other)),
        }
    }
}

pub(crate) fn wait_timeout_error(params: &SessionWaitParams, timeout_ms: u64) -> ClientError {
    ClientError::with_extra(
        "wait_timeout",
        format!(
            "text {:?} not found in session '{}' within {} ms",
            params.text, params.session_id, timeout_ms
        ),
        json!({
            "session_id": params.session_id,
            "text": params.text,
            "timeout_ms": timeout_ms,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::SessionWaitParams;
    use rabby_protocol::{ConnectionType, Message, SessionInfo, SessionState};

    fn unique_socket(prefix: &str) -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        format!("{prefix}-{}-{nanos}", std::process::id())
    }

    fn sample_session() -> SessionInfo {
        SessionInfo {
            id: "s-dir".into(),
            profile_id: "auto-shell-powershell".into(),
            state: SessionState::Connected,
            connection_type: ConnectionType::Local,
            profile_revision: 1,
            recording: false,
            display_name: "PowerShell".into(),
            alias: None,
        }
    }

    #[tokio::test]
    async fn session_open_directory_sends_request_and_decodes_session() {
        let socket = unique_socket("rabby-cc-open-dir");
        let listener = rabby_ipc::IpcListener::bind(&socket).await.unwrap();
        let server = tokio::spawn(async move {
            let mut conn = listener.accept().await.unwrap();
            let Message::Request { id, body } = conn.read_message().await.unwrap() else {
                panic!("expected request");
            };
            assert!(matches!(
                body,
                Request::SessionOpenDirectory { directory } if directory == "/work/demo"
            ));
            conn.write_message(&Message::Response {
                id,
                body: Response::Session(sample_session()),
            })
            .await
            .unwrap();
        });
        let result = tokio::task::spawn_blocking(move || {
            let mut client = BlockingClient::connect(&socket, ClientSource::Cli).unwrap();
            client.session_open_directory("/work/demo")
        })
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result.session_id, "s-dir");
        assert_eq!(result.profile_id, "auto-shell-powershell");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn session_open_directory_propagates_core_error_and_rejects_empty() {
        let socket = unique_socket("rabby-cc-open-dir-err");
        let listener = rabby_ipc::IpcListener::bind(&socket).await.unwrap();
        let server = tokio::spawn(async move {
            let mut conn = listener.accept().await.unwrap();
            let Message::Request { id, .. } = conn.read_message().await.unwrap() else {
                panic!("expected request");
            };
            conn.write_message(&Message::Response {
                id,
                body: Response::Error {
                    code: "invalid_argument".into(),
                    message: "directory is not a directory".into(),
                details: None,
                },
            })
            .await
            .unwrap();
        });
        let err = tokio::task::spawn_blocking(move || {
            let mut client = BlockingClient::connect(&socket, ClientSource::Cli).unwrap();
            client.session_open_directory("/missing").unwrap_err()
        })
        .await
        .unwrap();
        assert_eq!(err.code, "invalid_argument");
        assert!(err.message.contains("not a directory"));
        server.await.unwrap();

    }

    #[tokio::test]
    async fn session_open_directory_rejects_empty_without_ipc_request() {
        let socket = unique_socket("rabby-cc-open-dir-empty");
        let listener = rabby_ipc::IpcListener::bind(&socket).await.unwrap();
        let server = tokio::spawn(async move {
            let _conn = listener.accept().await.unwrap();
            // The client must validate locally and never send a request.
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        });
        let err = tokio::task::spawn_blocking(move || {
            let mut client = BlockingClient::connect(&socket, ClientSource::Cli).unwrap();
            client.session_open_directory("  ").unwrap_err()
        })
        .await
        .unwrap();
        assert_eq!(err.code, "invalid_argument");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn terminal_snapshot_decodes_raw_snapshot() {
        let socket = unique_socket("rabby-cc-raw-snap");
        let listener = rabby_ipc::IpcListener::bind(&socket).await.unwrap();
        let snapshot = TerminalSnapshot {
            session_id: "s-dir".into(),
            seq: 12,
            revision: 3,
            cols: 80,
            rows: 24,
            lines: vec![],
            cursor_row: 0,
            cursor_column: 0,
            modes: Default::default(),
            styles: Default::default(),
        };
        let expected = snapshot.clone();
        let server = tokio::spawn(async move {
            let mut conn = listener.accept().await.unwrap();
            let Message::Request { id, body } = conn.read_message().await.unwrap() else {
                panic!("expected request");
            };
            assert!(matches!(body, Request::SessionSnapshot { session_id } if session_id == "s-dir"));
            conn.write_message(&Message::Response {
                id,
                body: Response::Snapshot(snapshot),
            })
            .await
            .unwrap();
        });
        let got = tokio::task::spawn_blocking(move || {
            let mut client = BlockingClient::connect(&socket, ClientSource::Cli).unwrap();
            client.terminal_snapshot("s-dir")
        })
        .await
        .unwrap()
        .unwrap();
        assert_eq!(got.seq, expected.seq);
        assert_eq!(got.session_id, "s-dir");
        server.await.unwrap();
    }

    #[test]
    fn wait_timeout_error_carries_structured_details() {
        let params = SessionWaitParams {
            session_id: "s-1".into(),
            text: "READY".into(),
            timeout_ms: Some(50),
            interval_ms: None,
            context_lines: None,
        };
        let err = wait_timeout_error(&params, 50);
        assert_eq!(err.code, "wait_timeout");
        assert!(err.message.contains("s-1"));
        assert!(err.message.contains("50 ms"));
        let value = err.to_value();
        assert_eq!(value["code"], "wait_timeout");
        assert_eq!(value["session_id"], "s-1");
        assert_eq!(value["text"], "READY");
        assert_eq!(value["timeout_ms"], 50);
    }

    #[tokio::test]
    async fn async_client_reports_core_unavailable_for_missing_socket() {
        let socket = format!(
            "pt-cc-async-missing-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let client = crate::AsyncClient::new(socket.clone(), ClientSource::Mcp);
        let err = client.system_status().await.unwrap_err();
        assert_eq!(err.code, "core_unavailable");
        assert!(err.message.contains(&socket));
        // No launch attempted: missing binary env is irrelevant to this client.
        let err = client.profile_list().await.unwrap_err();
        assert_eq!(err.code, "core_unavailable");
    }
}
