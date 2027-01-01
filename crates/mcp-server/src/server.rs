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

use std::sync::Arc;

use rabby_core_client::permissions::{PermissionDenied, PermissionPolicy};
use rabby_core_client::{
    ProfileSaveParams, ScpDownloadParams, ScpUploadParams, SftpCancelParams, SftpDeleteParams,
    SftpDownloadParams, SftpPathParams, SftpRenameParams, SftpSessionParams, SftpUploadParams,
};
use rabby_profile::McpServerSettings;
use rmcp::{
    handler::server::router::tool::ToolRouter,
    model::{CallToolResult, Implementation, JsonObject, ServerCapabilities, ServerConfig},
    tool, tool_router, ServerHandler,
};
use serde_json::{json, Value};

use crate::util::{
    dto_value, finish, ok_result_with_text, parse_args, schema_for, ToolError,
};

// ---------------------------------------------------------------------------
// Tool parameter schemas live in `params.rs`.
// ---------------------------------------------------------------------------

pub use crate::params::*;

// ---------------------------------------------------------------------------
// Shared server context (moved to `context.rs` to keep this file within the
// repo-guard line ratchet; re-exported for existing callers/tests)
// ---------------------------------------------------------------------------

pub use crate::context::{ServerContext, TransportMode};

// ---------------------------------------------------------------------------
// Server
// ---------------------------------------------------------------------------

/// MCP Server instance (one per stdio process / Streamable HTTP session).
#[derive(Clone)]
pub struct McpServer {
    tool_router: ToolRouter<McpServer>,
    pub(crate) ctx: Arc<ServerContext>,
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
    pub(crate) async fn authorize(&self, tool_name: &str) -> Result<McpServerSettings, ToolError> {
        let settings: McpServerSettings = self.ctx.global_settings().await?;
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
        if tool_name.starts_with("log_") && !settings.log_content_enabled() {
            return Err(ToolError::new(
                "mcp_log_access_disabled",
                "MCP log content access is disabled; set global.mcp_server.log_access.enabled: true to allow log_list/log_read/log_search",
            ));
        }
        Ok(settings)
    }

    /// Resolve the session a tool call applies to without background rules:
    /// explicit id > this server's default > Core's focused session (never
    /// persisted as the server default implicitly).
    pub(crate) async fn resolve_session_id(&self, provided: Option<&str>) -> Result<String, ToolError> {
        self.resolve_session_for(provided, false).await
    }

    /// Resolve the target session for a tool call.
    ///
    /// Order: explicit `session_id` > this MCP server's default session
    /// (from `--profile`, `session_open`/`session_focus`) > Core's focused
    /// session. With `background = true`, the Core-focus fallback is disabled:
    /// a background call must never write to whatever session the user
    /// happens to have focused in the GUI; it requires an explicit
    /// `session_id` or a remembered default (`session_open` with
    /// `remember: true` / `--profile`).
    pub(crate) async fn resolve_session_for(
        &self,
        provided: Option<&str>,
        background: bool,
    ) -> Result<String, ToolError> {
        if let Some(id) = provided.map(str::trim).filter(|id| !id.is_empty()) {
            return Ok(id.to_string());
        }
        if let Some(id) = self.ctx.default_session() {
            return Ok(id);
        }
        if background {
            return Err(ToolError::new(
                "invalid_argument",
                "session_id is required in background mode when this MCP server has no default session; pass session_id or call session_open with remember=true (background calls never fall back to Core's focused session)",
            ));
        }
        let focus = self
            .ctx
            .client()
            .session_focus(rabby_core_client::SessionFocusParams { session_id: None })
            .await?;
        if let Some(id) = focus.session_id {
            return Ok(id);
        }
        Err(ToolError::new(
            "invalid_argument",
            "session_id is required when no default session is set and no session is focused (pass session_id or call session_open)",
        ))
    }

    /// Enforce `mcp_server.session_access`: session-targeting tools are only
    /// allowed for profiles whose group is enabled (or temporary sessions when
    /// `allow_temporary` is explicitly true).
    pub(crate) async fn enforce_session_allowed(
        &self,
        settings: &McpServerSettings,
        session_id: &str,
    ) -> Result<(), ToolError> {
        let list = self.ctx.client().session_list().await?;
        let Some(info) = list.sessions.iter().find(|s| s.id == session_id) else {
            // Let Core report not-found / stale ids through the tool call.
            return Ok(());
        };
        let group = self.ctx.profile_group(&info.profile_id).await?;
        if !settings.allows_session(&info.profile_id, group.as_deref()) {
            return Err(ToolError::new(
                "mcp_session_not_allowed",
                format!(
                    "session for Profile '{}' is not allowed by global.mcp_server.session_access; allow it in Settings → MCP → Session access, or set global.mcp_server.session_access.profiles.{0}: true (or allow_temporary: true for ungrouped Profiles)",
                    info.profile_id
                ),
            ));
        }
        Ok(())
    }

    // -- system -------------------------------------------------------------

    #[tool(
        name = "terminal_status",
        description = "Handshake with the local rabby Core and return its version, uptime, active session count, protocol version and capabilities.",
        annotations(title = "Core status", read_only_hint = true, open_world_hint = false)
    )]
    async fn terminal_status(&self) -> CallToolResult {
        finish(self.do_terminal_status().await)
    }

    // -- profile ------------------------------------------------------------

    #[tool(
        name = "profile_list",
        description = "List all Profiles discovered by Core with id, name, kind, favorite flag and diagnostic counts.",
        annotations(title = "List Profiles", read_only_hint = true, open_world_hint = false)
    )]
    async fn profile_list(&self) -> CallToolResult {
        finish(self.do_profile_list().await)
    }

    #[tool(
        name = "profile_show",
        description = "Show a Profile's raw content, path, format (yaml) and current revision. Only secret:// references are returned; plaintext secrets are never exposed.",
        input_schema = schema_for::<ProfileIdParams>(),
        annotations(title = "Show Profile", read_only_hint = true, open_world_hint = false)
    )]
    async fn profile_show(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_profile_show(args).await)
    }

    #[tool(
        name = "profile_validate",
        description = "Validate a Profile and return its L1/L2/L3 diagnostics.",
        input_schema = schema_for::<ProfileIdParams>(),
        annotations(title = "Validate Profile", read_only_hint = true, open_world_hint = false)
    )]
    async fn profile_validate(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_profile_validate(args).await)
    }

    #[tool(
        name = "profile_save",
        description = "Atomically save a Profile with optimistic locking (expected_revision). A stale revision fails with code 'revision_conflict'.",
        input_schema = schema_for::<ProfileSaveParams>(),
        annotations(title = "Save Profile", read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = false)
    )]
    async fn profile_save(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_profile_save(args).await)
    }

    // -- session ------------------------------------------------------------

    #[tool(
        name = "session_open",
        description = "Open a terminal session from a Profile (local PTY, SSH, Telnet or Serial). Returns session_id, state and connection_type. background=true opens without changing Core's focused session, activating a GUI tab, or replacing this server's default session.",
        input_schema = schema_for::<SessionOpenParams>(),
        annotations(title = "Open Session", read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = true)
    )]
    async fn session_open(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_session_open(args).await)
    }

    #[tool(
        name = "session_list",
        description = "List all sessions currently known to Core with profile id, state, connection type and profile revision. Also returns focused_session_id: the session used by omitted session_id and target='active'.",
        annotations(title = "List Sessions", read_only_hint = true, open_world_hint = false)
    )]
    async fn session_list(&self) -> CallToolResult {
        finish(self.do_session_list().await)
    }

    #[tool(
        name = "session_focus",
        description = "Set or query Core's focused session. With session_id: validates the session exists and makes it the default for later tools that omit session_id and for target='active'. Without session_id: returns the current focus (focused, session_id, session). Opening a session focuses it automatically; closing the focused session falls back to a remaining session.",
        input_schema = schema_for::<SessionFocusParams>(),
        annotations(title = "Focus Session", read_only_hint = false, destructive_hint = false, idempotent_hint = true, open_world_hint = false)
    )]
    async fn session_focus(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_session_focus(args).await)
    }

    #[tool(
        name = "session_reconnect",
        description = "Reconnect a session's transport in place while keeping the same session_id, terminal output and scrollback history (supported for local PTY, SSH, WSL, Serial and Telnet). Repeated calls while connected/reconnecting are coalesced. On failure the session stays in state Failed and can be retried. Returns accepted and the updated session info.",
        input_schema = schema_for::<SessionReconnectParams>(),
        annotations(title = "Reconnect Session", read_only_hint = false, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    async fn session_reconnect(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_session_reconnect(args).await)
    }

    #[tool(
        name = "session_logging",
        description = "Query or toggle live session-log recording for a session (same safe log location as Profile logging.sessions). With enabled=true recording starts; enabled=false stops; omit enabled to query. Returns session_id and recording. Recorder never logs resolved secrets or keystrokes by default.",
        input_schema = schema_for::<SessionLoggingParams>(),
        annotations(title = "Session Logging", read_only_hint = false, destructive_hint = false, idempotent_hint = true, open_world_hint = false)
    )]
    async fn session_logging(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_session_logging(args).await)
    }

    #[tool(
        name = "session_close",
        description = "Close a terminal session by id. In --profile mode session_id may be omitted to close the default session.",
        input_schema = schema_for::<SessionCloseParams>(),
        annotations(title = "Close Session", read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn session_close(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_session_close(args).await)
    }

    #[tool(
        name = "session_input",
        description = "Write input bytes into a session through Core (source=mcp). Provide exactly one of 'data' (literal text, CR appended by default) or 'base64' (raw bytes verbatim). target: session (default) | active | all-splits | session:<id>. session_id defaults to the --profile session when omitted. background=true guarantees Core's focused session and GUI tabs are not changed (input never focuses; explicit session_id is recommended).",
        input_schema = schema_for::<SessionInputParams>(),
        annotations(title = "Send Session Input", read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = true)
    )]
    async fn session_input(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_session_input(args).await)
    }

    #[tool(
        name = "session_resize",
        description = "Resize a session's terminal grid (cols/rows, optional pixel dimensions). session_id defaults to the --profile session when omitted.",
        input_schema = schema_for::<SessionResizeParams>(),
        annotations(title = "Resize Session", read_only_hint = false, destructive_hint = false, idempotent_hint = true, open_world_hint = false)
    )]
    async fn session_resize(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_session_resize(args).await)
    }

    #[tool(
        name = "session_snapshot",
        description = "Fetch the full visible terminal grid of a session. Returns readable 'text' (lines joined with newlines) plus seq, revision, cols, rows, cursor; format='json' also includes raw lines/styles. session_id defaults to the --profile session when omitted.",
        input_schema = schema_for::<SessionSnapshotParams>(),
        annotations(title = "Session Snapshot", read_only_hint = true, open_world_hint = false)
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
        input_schema = schema_for::<SessionWaitParams>(),
        annotations(title = "Wait for Session Text", read_only_hint = true, open_world_hint = false)
    )]
    async fn session_wait(
        &self,
        args: JsonObject,
        ct: tokio_util::sync::CancellationToken,
    ) -> CallToolResult {
        finish(cancellable(&ct, self.do_session_wait(args)).await)
    }

    #[tool(
        name = "session_read",
        description = "Read a bounded tail of the session's visible terminal grid (text lines). Optional substring filter matches only the visible grid; use session_history for scrollback. Returns session_id, seq, text, line_count, byte_len and truncated.",
        input_schema = schema_for::<SessionReadParams>(),
        annotations(title = "Read Session Tail", read_only_hint = true, open_world_hint = false),
    )]
    async fn session_read(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_session_read(args).await)
    }

    #[tool(
        name = "session_history",
        description = "Read scrollback history above the visible viewport (oldest to newest). max_lines defaults to 200 (max 2000); optional filter keeps lines containing the substring. Returns text, line_count, total_lines, truncated, seq, revision and cols.",
        input_schema = schema_for::<SessionHistoryParams>(),
        annotations(title = "Read Session Scrollback", read_only_hint = true, open_world_hint = false),
    )]
    async fn session_history(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_session_history(args).await)
    }

    #[tool(
        name = "session_stats",
        description = "Query per-session input/output/control counters (no terminal contents). Useful to check whether a session is still producing output before reading it.",
        input_schema = schema_for::<SessionStatsParams>(),
        annotations(title = "Session Stats", read_only_hint = true, open_world_hint = false),
    )]
    async fn session_stats(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_session_stats(args).await)
    }

    // -- recorded session logs (opt-in via global.mcp_server.log_access) ------

    #[tool(
        name = "log_list",
        description = "List recorded session log files (name, bytes, modified_ms; metadata only, never contents). Requires global.mcp_server.log_access.enabled: true.",
        annotations(title = "List Recorded Logs", read_only_hint = true, open_world_hint = false),
    )]
    async fn log_list(&self) -> CallToolResult {
        finish(self.do_log_list().await)
    }

    #[tool(
        name = "log_read",
        description = "Read the tail of one recorded session log file (relative path from log_list; .log or .log.gz). ANSI/OSC control sequences are stripped by default. max_lines defaults to 200 (max 2000). Returns lines with 1-based line numbers, text, total_lines and truncated. Requires global.mcp_server.log_access.enabled: true.",
        input_schema = schema_for::<rabby_core_client::LogReadParams>(),
        annotations(title = "Read Recorded Log", read_only_hint = true, open_world_hint = false),
    )]
    async fn log_read(&self, args: JsonObject) -> CallToolResult {
        match self.do_log_read(args).await {
            Ok((value, text)) => ok_result_with_text(value, text),
            Err(error) => error.to_result(),
        }
    }

    #[tool(
        name = "log_search",
        description = "Search recorded session logs for a plain substring (case-insensitive by default), newest files first. Optional file, context_lines (default 0, max 20), max_matches (default 50, max 500), offset pagination; returns matches with file, line, text, before/after context, truncated and next_offset. Requires global.mcp_server.log_access.enabled: true.",
        input_schema = schema_for::<rabby_core_client::LogSearchParams>(),
        annotations(title = "Search Recorded Logs", read_only_hint = true, open_world_hint = false),
    )]
    async fn log_search(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_log_search(args).await)
    }

    // -- command ------------------------------------------------------------

    #[tool(
        name = "command_run",
        description = "Expand a Profile quick_commands template (parameter validation + shell escaping done by Core) and send it to a session with source=mcp. target defaults to 'active' (or the --profile default session when session_id is omitted); pass session_id (or target 'session' / 'session:<id>') to target a specific session. background=true guarantees the call does not change Core's focused session or GUI tabs.",
        input_schema = schema_for::<rabby_core_client::CommandRunParams>(),
        annotations(title = "Run Quick Command", read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = true)
    )]
    async fn command_run(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_command_run(args).await)
    }

    // -- sftp / scp (SSH sessions only; docs/15) ----------------------------

    #[tool(
        name = "sftp_open",
        description = "Open (or lazily establish) the SFTP subsystem for an SSH session and return its home directory listing. session_id defaults to the focused/default session when omitted.",
        input_schema = schema_for::<SftpSessionParams>(),
        annotations(title = "Open SFTP", read_only_hint = true, open_world_hint = true)
    )]
    async fn sftp_open(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_open(args).await)
    }

    #[tool(
        name = "sftp_close",
        description = "Close the SFTP connection for an SSH session and cancel its active transfers.",
        input_schema = schema_for::<SftpSessionParams>(),
        annotations(title = "Close SFTP", read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = true)
    )]
    async fn sftp_close(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_close(args).await)
    }

    #[tool(
        name = "sftp_list",
        description = "List files in a remote directory over SFTP.",
        input_schema = schema_for::<SftpPathParams>(),
        annotations(title = "List Remote Files", read_only_hint = true, open_world_hint = false)
    )]
    async fn sftp_list(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_list(args).await)
    }

    #[tool(
        name = "sftp_mkdir",
        description = "Create a remote directory over SFTP.",
        input_schema = schema_for::<SftpPathParams>(),
        annotations(title = "Create Remote Directory", read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = true)
    )]
    async fn sftp_mkdir(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_mkdir(args).await)
    }

    #[tool(
        name = "sftp_rename",
        description = "Rename a remote file or directory over SFTP. overwrite=true replaces an existing target.",
        input_schema = schema_for::<SftpRenameParams>(),
        annotations(title = "Rename Remote Path", read_only_hint = false, destructive_hint = true, idempotent_hint = false, open_world_hint = true)
    )]
    async fn sftp_rename(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_rename(args).await)
    }

    #[tool(
        name = "sftp_delete",
        description = "Delete a remote file or empty directory; recursive=true deletes directories and their contents.",
        input_schema = schema_for::<SftpDeleteParams>(),
        annotations(title = "Delete Remote Path", read_only_hint = false, destructive_hint = true, idempotent_hint = false, open_world_hint = true)
    )]
    async fn sftp_delete(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_delete(args).await)
    }

    #[tool(
        name = "sftp_upload",
        description = "Upload local files/directories into a remote directory over SFTP. Returns a transfer descriptor for progress/cancellation queries.",
        input_schema = schema_for::<SftpUploadParams>(),
        annotations(title = "Upload via SFTP", read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = true)
    )]
    async fn sftp_upload(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_upload(args).await)
    }

    #[tool(
        name = "sftp_download",
        description = "Download remote files/directories into a local directory over SFTP. Returns a transfer descriptor.",
        input_schema = schema_for::<SftpDownloadParams>(),
        annotations(title = "Download via SFTP", read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = true)
    )]
    async fn sftp_download(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_download(args).await)
    }

    #[tool(
        name = "sftp_transfers",
        description = "Query active SFTP/SCP transfers for a session.",
        input_schema = schema_for::<SftpSessionParams>(),
        annotations(title = "List Transfers", read_only_hint = true, open_world_hint = false)
    )]
    async fn sftp_transfers(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_transfers(args).await)
    }

    #[tool(
        name = "sftp_cancel",
        description = "Cancel a running SFTP/SCP transfer.",
        input_schema = schema_for::<SftpCancelParams>(),
        annotations(title = "Cancel Transfer", read_only_hint = false, destructive_hint = true, idempotent_hint = false, open_world_hint = false)
    )]
    async fn sftp_cancel(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_sftp_cancel(args).await)
    }

    #[tool(
        name = "scp_upload",
        description = "Copy local files/directories to a remote POSIX target using the SCP v1 protocol (scp -t). recursive enables directory copy; preserve_times keeps mtime/mode. No GUI.",
        input_schema = schema_for::<ScpUploadParams>(),
        annotations(title = "Upload via SCP", read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = true)
    )]
    async fn scp_upload(&self, args: JsonObject) -> CallToolResult {
        finish(self.do_scp_upload(args).await)
    }

    #[tool(
        name = "scp_download",
        description = "Copy remote files/directories into a local directory using the SCP v1 protocol (scp -f). recursive enables directory copy. No GUI.",
        input_schema = schema_for::<ScpDownloadParams>(),
        annotations(title = "Download via SCP", read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = true)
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
        let mut value = dto_value(&result)?;
        // Never return plaintext secret values (e.g. a GUI-generated MCP HTTP
        // bearer token stored in `global.yaml`) to MCP clients.
        let (content, redacted_fields) =
            crate::ops::redact_profile_content(&result.profile.content);
        if !redacted_fields.is_empty() {
            if let Some(profile) = value.get_mut("profile").and_then(Value::as_object_mut) {
                profile.insert("content".into(), Value::String(content));
            }
            value["redacted_fields"] = json!(redacted_fields);
        }
        Ok(value)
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
        if params.id.trim() == "global" {
            return Err(ToolError::new(
                "profile_save_forbidden",
                "the global Profile cannot be modified through MCP (it holds MCP permissions, session access and the HTTP token); edit it in Settings or with the rabby CLI",
            ));
        }
        let result = self.ctx.client().profile_save(params).await?;
        dto_value(&result)
    }

    async fn do_session_open(&self, args: JsonObject) -> Result<Value, ToolError> {
        let settings = self.authorize("session_open").await?;
        let params: SessionOpenParams = parse_args(args)?;
        let group = self.ctx.profile_group(&params.profile_id).await?;
        if !settings.allows_session(&params.profile_id, group.as_deref()) {
            return Err(ToolError::new(
                "mcp_session_not_allowed",
                format!(
                    "session for Profile '{}' is not allowed by global.mcp_server.session_access; allow it in Settings → MCP → Session access, or set global.mcp_server.session_access.profiles.{0}: true (or allow_temporary: true for ungrouped Profiles)",
                    params.profile_id
                ),
            ));
        }
        let background = self.ctx.effective_background(params.background);
        let result = self
            .ctx
            .client()
            .session_open(rabby_core_client::SessionOpenParams {
                profile_id: params.profile_id,
                background,
            })
            .await?;
        self.ctx.note_session_opened(result.session_id.clone());
        // A non-background open focuses the session and becomes this server's
        // default. A background open never changes Core focus; with
        // remember=true it is still remembered as this server's default so
        // later background calls don't need to repeat session_id.
        if !background || params.remember {
            self.ctx.set_default_session(result.session_id.clone());
        }
        dto_value(&result)
    }

    async fn do_session_list(&self) -> Result<Value, ToolError> {
        self.authorize("session_list").await?;
        let result = self.ctx.client().session_list().await?;
        // Reading the session list never adopts Core's focused session as
        // this server's default (that would let a background agent silently
        // inherit whatever the user has focused in the GUI).
        if let Some(default) = self.ctx.default_session() {
            if !result.sessions.iter().any(|s| s.id == default) {
                self.ctx.clear_default_session();
            }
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
        let explicit = session_id.is_some();
        if let Some(id) = session_id.as_deref() {
            self.enforce_session_allowed(&settings, id).await?;
        }
        let result = self
            .ctx
            .client()
            .session_focus(rabby_core_client::SessionFocusParams { session_id })
            .await?;
        if explicit {
            match &result.session_id {
                Some(id) if result.focused => self.ctx.set_default_session(id.clone()),
                _ => self.ctx.clear_default_session(),
            }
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
        let background = self.ctx.effective_background(params.background);
        let session_id = self
            .resolve_session_for(params.session_id.as_deref(), background)
            .await?;
        self.enforce_session_allowed(&settings, &session_id).await?;
        let result = self
            .ctx
            .client()
            .session_close(rabby_core_client::SessionCloseParams {
                session_id: session_id.clone(),
            })
            .await?;
        self.ctx.forget_session(&session_id);
        if self.ctx.default_session().as_deref() == Some(session_id.as_str()) {
            self.ctx.clear_default_session();
        }
        dto_value(&result)
    }

    async fn do_session_input(&self, args: JsonObject) -> Result<Value, ToolError> {
        let settings = self.authorize("session_input").await?;
        let params: SessionInputParams = parse_args(args)?;
        let background = self.ctx.effective_background(params.background);
        let session_id = self
            .resolve_session_for(params.session_id.as_deref(), background)
            .await?;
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
        let background = self.ctx.effective_background(params.background);
        let session_id = self
            .resolve_session_for(params.session_id.as_deref(), background)
            .await?;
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
        let background = self.ctx.effective_background(params.background);
        let session_id = self
            .resolve_session_for(params.session_id.as_deref(), background)
            .await?;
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
        let background = self.ctx.effective_background(params.background);
        let session_id = self
            .resolve_session_for(params.session_id.as_deref(), background)
            .await?;
        self.enforce_session_allowed(&settings, &session_id).await?;
        let result = self
            .ctx
            .client()
            .session_wait(rabby_core_client::SessionWaitParams {
                session_id,
                text: params.text,
                timeout_ms: params.timeout_ms,
                interval_ms: params.interval_ms,
                context_lines: Some(params.context_lines.unwrap_or(3)),
            })
            .await?;
        dto_value(&result)
    }

    async fn do_command_run(&self, args: JsonObject) -> Result<Value, ToolError> {
        let settings = self.authorize("command_run").await?;
        let mut params: rabby_core_client::CommandRunParams = parse_args(args)?;
        let background = self.ctx.effective_background(params.background);
        params.background = background;
        // In --profile mode, a missing session hint defaults to this server's
        // default session instead of Core's `active`.
        if params.session_id.is_none() && params.target.is_none() {
            if let Some(default) = self.ctx.default_session() {
                params.session_id = Some(default);
            } else if background {
                return Err(ToolError::new(
                    "invalid_argument",
                    "session_id (or target) is required in background mode when this MCP server has no default session; background command_run never falls back to Core's focused session",
                ));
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
            if let Ok(id) = self.resolve_session_for(None, background).await {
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

    async fn call_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
        let tcc = rmcp::handler::server::tool::ToolCallContext::new(self, request, context);
        self.tool_router.call(tcc).await
    }

    /// `tools/list` filtered by the live `global.mcp_server` settings:
    /// tools denied by the permission policy and log-content tools while
    /// `log_access.enabled` is false are omitted so Agents do not see (and
    /// spend context tokens on) unusable tools. If Core is unreachable the
    /// full catalog is returned; individual calls then fail with
    /// `core_unavailable`.
    async fn list_tools(
        &self,
        request: Option<rmcp::model::PaginatedRequestParams>,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::ListToolsResult, rmcp::ErrorData> {
        rmcp::handler::server::common::reject_cursor(request.as_ref())?;
        let supports_cache_hints = context
            .protocol_version()
            .is_some_and(|version| version >= rmcp::model::ProtocolVersion::V_2026_07_28);
        let mut tools = self.tool_router.list_all();
        if let Ok(settings) = self.ctx.global_settings().await {
            let policy = PermissionPolicy::from_settings(&settings);
            tools.retain(|tool| {
                let name = tool.name.as_ref();
                if name.starts_with("log_") && !settings.log_content_enabled() {
                    return false;
                }
                policy.check(name).is_ok()
            });
        }
        Ok(rmcp::model::ListToolsResult {
            result_type: Some(rmcp::model::ResultType::COMPLETE),
            tools,
            meta: None,
            next_cursor: None,
            ttl_ms: supports_cache_hints.then_some(0),
            cache_scope: supports_cache_hints.then_some(rmcp::model::CacheScope::Public),
        })
    }

    fn get_tool(&self, name: &str) -> Option<rmcp::model::Tool> {
        self.tool_router.get(name).cloned()
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
