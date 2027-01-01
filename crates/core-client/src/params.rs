//! Canonical operation parameter structs and validation.
//!
//! Shared by the MCP Server (JSON args deserialized + schema generated from
//! these structs) and the CLI (constructed from argv). Parameter names are
//! snake_case, unknown fields are rejected, and every validation rule lives
//! here so CLI and MCP cannot drift.

use std::collections::BTreeMap;

use rabby_protocol::{
    Target, SESSION_READ_DEFAULT_BYTES, SESSION_READ_DEFAULT_LINES, SESSION_READ_MAX_BYTES,
    SESSION_READ_MAX_LINES,
};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::error::ClientError;
use crate::input::encode_session_input;
use crate::target::{parse_target, resolve_command_target};

pub fn require_non_empty(field: &str, value: &str) -> Result<(), ClientError> {
    if value.trim().is_empty() {
        Err(ClientError::invalid_argument(format!(
            "{field} must not be empty"
        )))
    } else {
        Ok(())
    }
}

/// Parameters for `profile_show` / `profile_validate`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileIdParams {
    /// Profile id (without file extension), e.g. `local-dev`.
    pub id: String,
}

impl ProfileIdParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("id", &self.id)
    }
}

/// Parameters for `profile_save`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileSaveParams {
    /// Profile id to save.
    pub id: String,
    /// Revision observed via `profile_show` (optimistic lock).
    pub expected_revision: u64,
    /// Full new Profile file content (YAML, matching the file format).
    pub content: String,
}

impl ProfileSaveParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("id", &self.id)
    }
}

/// Parameters for `profile.create`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileCreateParams {
    /// New Profile id (file stem, no extension).
    pub id: String,
    /// Full YAML content of the new Profile.
    pub content: String,
}

/// Parameters for `profile.import`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileImportParams {
    /// Original file path/name used for extension checks and diagnostics.
    pub file_name: String,
    /// Full YAML content read from the source file.
    pub content: String,
    /// Optional id override applied before validation/writing.
    #[serde(default)]
    pub id: Option<String>,
    /// Overwrite an existing user Profile with the same id.
    #[serde(default)]
    pub force: bool,
}

impl ProfileImportParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("file_name", &self.file_name)?;
        if let Some(id) = &self.id {
            require_non_empty("id", id)?;
        }
        Ok(())
    }
}

impl ProfileCreateParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("id", &self.id)?;
        if self.id.len() > 128
            || !self.id.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
            || !self
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            return Err(ClientError::new(
                "invalid_argument",
                "id must contain only ASCII letters, digits, '-' or '_' and start with a letter or digit",
            ));
        }
        Ok(())
    }
}

/// Parameters for `session_open`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionOpenParams {
    /// Profile id declaring the connection (local PTY / SSH / Telnet / Serial).
    pub profile_id: String,
    /// Non-focusing/background mode (default false): must not change Core's
    /// focused session or activate a GUI tab.
    #[serde(default)]
    pub background: bool,
}

impl SessionOpenParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("profile_id", &self.profile_id)
    }
}

/// Parameters for `session_close`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionCloseParams {
    /// Session id returned by `session_open` / `session_list`.
    pub session_id: String,
}

impl SessionCloseParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)
    }
}

/// Parameters for `session_focus` (omit `session_id` to query current focus).
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionFocusParams {
    /// Session id to focus; omit to query the currently focused session.
    #[serde(default)]
    pub session_id: Option<String>,
}

impl SessionFocusParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        if let Some(session_id) = &self.session_id {
            require_non_empty("session_id", session_id)?;
        }
        Ok(())
    }
}

/// Parameters for `session_reconnect`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionReconnectParams {
    /// Session id to reconnect in place (same id, terminal history preserved).
    pub session_id: String,
}

impl SessionReconnectParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)
    }
}

/// Parameters for `session_rename` (`alias: None` clears the explicit alias).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionRenameParams {
    pub session_id: String,
    #[serde(default)]
    pub alias: Option<String>,
}

impl SessionRenameParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)?;
        if let Some(alias) = &self.alias {
            if alias.trim().is_empty() {
                return Err(ClientError::invalid_argument(
                    "alias must not be empty; omit/null to clear it",
                ));
            }
            if alias.trim().chars().count() > 128
                || alias.chars().any(char::is_control)
            {
                return Err(ClientError::invalid_argument(
                    "alias must be at most 128 characters without control characters",
                ));
            }
        }
        Ok(())
    }
}

/// Parameters for `session_logging` (omit `enabled` to query the live state).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionLoggingParams {
    /// Session id whose live recorder should be queried/toggled.
    pub session_id: String,
    /// `Some(true)` start recording, `Some(false)` stop, `None` query.
    #[serde(default)]
    pub enabled: Option<bool>,
}

impl SessionLoggingParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)
    }
}

/// Parameters for `session_stats`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionStatsParams {
    /// Session id whose counters should be queried.
    pub session_id: String,
}

impl SessionStatsParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)
    }
}

/// Parameters for `session_history` (`max_lines: None` requests the full
/// configured scrollback).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionHistoryParams {
    /// Session id whose scrollback history should be returned.
    pub session_id: String,
    /// Maximum newest history lines to return (`None` = all retained lines).
    #[serde(default)]
    pub max_lines: Option<u32>,
}

impl SessionHistoryParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)
    }

    /// Protocol value: `0` requests the actor's full configured scrollback.
    pub fn max_lines_or_all(&self) -> u32 {
        self.max_lines.unwrap_or(0)
    }
}

/// Parameters for `session_read` (bounded read-only tail read, docs/10 §6.4).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionReadParams {
    /// Session id to read from.
    pub session_id: String,
    /// Maximum lines to return (default 50, hard cap 200).
    #[serde(default)]
    pub max_lines: Option<u32>,
    /// Maximum UTF-8 bytes to return (default 8 KiB, hard cap 64 KiB).
    #[serde(default)]
    pub max_bytes: Option<u32>,
    /// Optional substring filter (trimmed; at most 256 bytes).
    #[serde(default)]
    pub filter: Option<String>,
}

/// Validated (defaults applied) `session_read` parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSessionRead {
    pub session_id: String,
    pub max_lines: u32,
    pub max_bytes: u32,
    pub filter: Option<String>,
}

impl SessionReadParams {
    pub fn resolve(&self) -> Result<ResolvedSessionRead, ClientError> {
        require_non_empty("session_id", &self.session_id)?;
        let max_lines = self.max_lines.unwrap_or(SESSION_READ_DEFAULT_LINES);
        if max_lines == 0 || max_lines > SESSION_READ_MAX_LINES {
            return Err(ClientError::invalid_argument(format!(
                "max_lines must be between 1 and {SESSION_READ_MAX_LINES} (default {SESSION_READ_DEFAULT_LINES})"
            )));
        }
        let max_bytes = self.max_bytes.unwrap_or(SESSION_READ_DEFAULT_BYTES);
        if max_bytes == 0 || max_bytes > SESSION_READ_MAX_BYTES {
            return Err(ClientError::invalid_argument(format!(
                "max_bytes must be between 1 and {SESSION_READ_MAX_BYTES} (default {SESSION_READ_DEFAULT_BYTES})"
            )));
        }
        let filter = self
            .filter
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if let Some(filter) = &filter {
            if filter.len() > 256 {
                return Err(ClientError::invalid_argument(
                    "filter must be at most 256 bytes",
                ));
            }
        }
        Ok(ResolvedSessionRead {
            session_id: self.session_id.clone(),
            max_lines,
            max_bytes,
            filter,
        })
    }
}

/// Parameters for `plugin.status`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginStatusParams {
    pub plugin_id: String,
}

impl PluginStatusParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("plugin_id", &self.plugin_id)
    }
}

/// Parameters for `plugin.action`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginActionParams {
    pub plugin_id: String,
    pub action_id: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub args: BTreeMap<String, String>,
}

impl PluginActionParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("plugin_id", &self.plugin_id)?;
        require_non_empty("action_id", &self.action_id)?;
        if let Some(session_id) = &self.session_id {
            require_non_empty("session_id", session_id)?;
        }
        Ok(())
    }
}

/// Parameters for `plugin.hello` (plugin identity handshake on a connection
/// whose `system.hello` declared `client_source: "plugin"`).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginHelloParams {
    pub plugin_id: String,
    pub manifest_digest: String,
    pub sdk_version: String,
    pub api_version: String,
}

impl PluginHelloParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("plugin_id", &self.plugin_id)?;
        require_non_empty("manifest_digest", &self.manifest_digest)?;
        require_non_empty("api_version", &self.api_version)
    }
}

/// Parameters for `hooks.subscribe` (observe-only Hook subscription on a
/// connection bound with `plugin.hello`).
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HooksSubscribeParams {
    /// Hook event names (`session.opened`, ...). Empty = all granted events.
    #[serde(default)]
    pub events: Vec<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub profile_id: Option<String>,
}

impl HooksSubscribeParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        if let Some(session_id) = &self.session_id {
            if session_id.trim().is_empty() {
                return Err(ClientError::invalid_argument(
                    "session_id must not be empty when provided",
                ));
            }
        }
        if let Some(profile_id) = &self.profile_id {
            if profile_id.trim().is_empty() {
                return Err(ClientError::invalid_argument(
                    "profile_id must not be empty when provided",
                ));
            }
        }
        for event in &self.events {
            if event.trim().is_empty() {
                return Err(ClientError::invalid_argument(
                    "event names must not be empty",
                ));
            }
        }
        Ok(())
    }
}

/// Parameters for `session_input`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionInputParams {
    /// Target session id (also used as the routing hint for `target: "active"`).
    #[serde(default)]
    pub session_id: String,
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
}

/// Validated `session_input` parameters ready for the Core RPC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedSessionInput {
    pub session_id: String,
    pub target: Target,
    pub bytes: Vec<u8>,
}

impl SessionInputParams {
    pub fn prepare(&self) -> Result<PreparedSessionInput, ClientError> {
        require_non_empty("session_id", &self.session_id)?;
        let append_cr = self.append_cr.unwrap_or(true);
        let bytes = encode_session_input(self.data.as_deref(), self.base64.as_deref(), append_cr)?;
        if bytes.is_empty() {
            return Err(ClientError::invalid_argument("input is empty"));
        }
        let target = parse_target(self.target.as_deref().unwrap_or("session"), &self.session_id)?;
        Ok(PreparedSessionInput {
            session_id: self.session_id.clone(),
            target,
            bytes,
        })
    }
}

/// Parameters for `session_resize`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionResizeParams {
    /// Session id to resize.
    #[serde(default)]
    pub session_id: String,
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
}

impl SessionResizeParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)?;
        if self.cols == 0 || self.rows == 0 {
            return Err(ClientError::invalid_argument(
                "cols and rows must be greater than 0",
            ));
        }
        Ok(())
    }

    pub fn pixel_width(&self) -> u16 {
        self.pixel_width.unwrap_or(0)
    }

    pub fn pixel_height(&self) -> u16 {
        self.pixel_height.unwrap_or(0)
    }
}

/// Snapshot rendering format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SnapshotFormat {
    /// Plain rendered text plus metadata (default).
    Text,
    /// Plain rendered text plus metadata and raw `lines` / `styles` structures.
    Json,
}

/// Parameters for `session_snapshot`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionSnapshotParams {
    /// Session id to snapshot.
    #[serde(default)]
    pub session_id: String,
    /// `text` (default) or `json` (also returns raw `lines` / `styles`).
    #[serde(default)]
    pub format: Option<SnapshotFormat>,
}

impl SessionSnapshotParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)?;
        Ok(())
    }

    pub fn include_lines(&self) -> bool {
        matches!(self.format, Some(SnapshotFormat::Json))
    }
}

/// Parameters for `session_wait`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionWaitParams {
    /// Session id to poll.
    #[serde(default)]
    pub session_id: String,
    /// Plain substring to look for in the rendered snapshot text.
    pub text: String,
    /// Overall timeout in milliseconds (default 10000, max 3600000).
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// Poll interval in milliseconds (default 100, minimum 1).
    #[serde(default)]
    pub interval_ms: Option<u64>,
    /// Number of surrounding lines returned in `context` (default 0, max 20).
    #[serde(default)]
    pub context_lines: Option<u32>,
}

/// Resolved wait parameters (defaults applied and validated).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaitOptions {
    pub timeout_ms: u64,
    pub interval_ms: u64,
    pub context_lines: u32,
}

impl SessionWaitParams {
    pub fn resolve(&self) -> Result<WaitOptions, ClientError> {
        require_non_empty("session_id", &self.session_id)?;
        if self.text.is_empty() {
            return Err(ClientError::invalid_argument("text must not be empty"));
        }
        let timeout_ms = self.timeout_ms.unwrap_or(10_000);
        if timeout_ms > 3_600_000 {
            return Err(ClientError::invalid_argument(
                "timeout_ms must be <= 3600000 (1 hour)",
            ));
        }
        let interval_ms = self.interval_ms.unwrap_or(100).max(1);
        let context_lines = self.context_lines.unwrap_or(0);
        if context_lines > 20 {
            return Err(ClientError::invalid_argument(
                "context_lines must be <= 20",
            ));
        }
        Ok(WaitOptions {
            timeout_ms,
            interval_ms,
            context_lines,
        })
    }
}

/// Parameters for `log_read` (recorded session log tail read, docs/08 §5).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LogReadParams {
    /// Recorded log file path relative to the session log directory
    /// (for example `local-cmd-s-1.log`); must end with `.log` or `.log.gz`.
    pub file: String,
    /// Maximum newest lines to return (default 200, max 2000).
    #[serde(default)]
    pub max_lines: Option<u32>,
    /// Strip ANSI/control sequences before returning text (default true).
    #[serde(default)]
    pub strip_ansi: Option<bool>,
}

impl LogReadParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        let file = self.file.trim();
        if file.is_empty() {
            return Err(ClientError::invalid_argument("file must not be empty"));
        }
        if let Some(max_lines) = self.max_lines {
            if max_lines == 0 || max_lines > 2000 {
                return Err(ClientError::invalid_argument(
                    "max_lines must be between 1 and 2000 (default 200)",
                ));
            }
        }
        Ok(())
    }
}

/// Parameters for `log_search` (substring search across recorded logs).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LogSearchParams {
    /// Plain substring to search for (required; at most 512 bytes).
    pub query: String,
    /// Case-sensitive match (default false = case-insensitive).
    #[serde(default)]
    pub case_sensitive: bool,
    /// Restrict the search to a single relative log file path.
    #[serde(default)]
    pub file: Option<String>,
    /// Maximum matches to return (default 50, max 500).
    #[serde(default)]
    pub max_matches: Option<u32>,
    /// Context lines before/after each match (default 0, max 20).
    #[serde(default)]
    pub context_lines: Option<u32>,
    /// Pagination offset into the match list (default 0).
    #[serde(default)]
    pub offset: Option<u32>,
    /// Strip ANSI/control sequences before matching (default true).
    #[serde(default)]
    pub strip_ansi: Option<bool>,
}

impl LogSearchParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        if self.query.is_empty() {
            return Err(ClientError::invalid_argument("query must not be empty"));
        }
        if self.query.len() > 512 {
            return Err(ClientError::invalid_argument(
                "query must be at most 512 bytes",
            ));
        }
        if let Some(max_matches) = self.max_matches {
            if max_matches == 0 || max_matches > 500 {
                return Err(ClientError::invalid_argument(
                    "max_matches must be between 1 and 500 (default 50)",
                ));
            }
        }
        if let Some(context_lines) = self.context_lines {
            if context_lines > 20 {
                return Err(ClientError::invalid_argument(
                    "context_lines must be <= 20",
                ));
            }
        }
        Ok(())
    }
}

/// Parameters for `command_run`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CommandRunParams {
    /// Profile id declaring the quick command.
    pub profile_id: String,
    /// Quick command id inside the Profile.
    pub command_id: String,
    /// Template parameters as a JSON object of string values.
    #[serde(default)]
    pub args: Option<BTreeMap<String, String>>,
    /// Routing target: `active` (default), `all-splits`, `session` or `session:<id>`.
    #[serde(default)]
    pub target: Option<String>,
    /// Session id hint; when `target` is omitted it routes to `session:<session_id>`.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Background / non-focusing mode (default false): command execution never
    /// moves Core focus or activates a GUI tab.
    #[serde(default)]
    pub background: bool,
}

impl CommandRunParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("profile_id", &self.profile_id)?;
        require_non_empty("command_id", &self.command_id)?;
        Ok(())
    }

    pub fn resolve_target(&self) -> Result<Target, ClientError> {
        self.validate()?;
        resolve_command_target(self.target.as_deref(), self.session_id.as_deref())
    }

    pub fn args_or_default(&self) -> BTreeMap<String, String> {
        self.args.clone().unwrap_or_default()
    }
}

// ---- SFTP / SCP file operations (docs/15) ----

/// Parameters for `sftp_open` / `sftp_close` / `sftp_transfers`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SftpSessionParams {
    /// Active SSH session id. Omit to use the focused/default session (MCP).
    #[serde(default)]
    pub session_id: String,
}

impl SftpSessionParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)
    }
}

/// Parameters for `sftp_list` / `sftp_mkdir` / `sftp_delete`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SftpPathParams {
    /// Active SSH session id.
    #[serde(default)]
    pub session_id: String,
    /// POSIX remote path.
    pub path: String,
}

impl SftpPathParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)?;
        require_non_empty("path", &self.path)
    }
}

/// Parameters for `sftp_rename`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SftpRenameParams {
    #[serde(default)]
    pub session_id: String,
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub overwrite: bool,
}

impl SftpRenameParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)?;
        require_non_empty("from", &self.from)?;
        require_non_empty("to", &self.to)
    }
}

/// Parameters for `sftp_delete`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SftpDeleteParams {
    #[serde(default)]
    pub session_id: String,
    pub path: String,
    #[serde(default)]
    pub recursive: bool,
}

impl SftpDeleteParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)?;
        require_non_empty("path", &self.path)
    }
}

/// Parameters for `sftp_upload`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SftpUploadParams {
    #[serde(default)]
    pub session_id: String,
    pub local_paths: Vec<String>,
    pub remote_dir: String,
    #[serde(default)]
    pub overwrite: bool,
}

impl SftpUploadParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)?;
        if self.local_paths.is_empty() {
            return Err(ClientError::invalid_argument("local_paths must not be empty"));
        }
        require_non_empty("remote_dir", &self.remote_dir)
    }
}

/// Parameters for `sftp_download`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SftpDownloadParams {
    #[serde(default)]
    pub session_id: String,
    pub remote_paths: Vec<String>,
    pub local_dir: String,
    #[serde(default)]
    pub overwrite: bool,
}

impl SftpDownloadParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)?;
        if self.remote_paths.is_empty() {
            return Err(ClientError::invalid_argument("remote_paths must not be empty"));
        }
        require_non_empty("local_dir", &self.local_dir)
    }
}

/// Parameters for `sftp_cancel`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SftpCancelParams {
    #[serde(default)]
    pub session_id: String,
    pub transfer_id: String,
}

impl SftpCancelParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)?;
        require_non_empty("transfer_id", &self.transfer_id)
    }
}

/// Parameters for `scp_upload`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScpUploadParams {
    #[serde(default)]
    pub session_id: String,
    pub local_paths: Vec<String>,
    pub remote_target: String,
    #[serde(default)]
    pub recursive: bool,
    #[serde(default)]
    pub preserve_times: bool,
}

impl ScpUploadParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)?;
        if self.local_paths.is_empty() {
            return Err(ClientError::invalid_argument("local_paths must not be empty"));
        }
        require_non_empty("remote_target", &self.remote_target)
    }
}

/// Parameters for `scp_download`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScpDownloadParams {
    #[serde(default)]
    pub session_id: String,
    pub remote_paths: Vec<String>,
    pub local_target: String,
    #[serde(default)]
    pub recursive: bool,
}

impl ScpDownloadParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)?;
        if self.remote_paths.is_empty() {
            return Err(ClientError::invalid_argument("remote_paths must not be empty"));
        }
        require_non_empty("local_target", &self.local_target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_open_background_defaults_false_and_parses() {
        let open: SessionOpenParams =
            serde_json::from_value(serde_json::json!({"profile_id": "p"})).unwrap();
        assert!(!open.background);
        let open: SessionOpenParams =
            serde_json::from_value(serde_json::json!({"profile_id": "p", "background": true})).unwrap();
        assert!(open.background);
    }

    #[test]
    fn profile_id_validation() {
        assert!(ProfileIdParams { id: "demo".into() }.validate().is_ok());
        let err = ProfileIdParams { id: "  ".into() }.validate().unwrap_err();
        assert_eq!(err.code, "invalid_argument");
        let err = SessionOpenParams { profile_id: String::new(), background: false }.validate().unwrap_err();
        assert_eq!(err.code, "invalid_argument");
    }

    #[test]
    fn session_input_prepare_validates_and_encodes() {
        let params = SessionInputParams {
            session_id: "s1".into(),
            data: Some("echo hi".into()),
            base64: None,
            target: None,
            append_cr: None,
        };
        let prepared = params.prepare().unwrap();
        assert_eq!(prepared.bytes, b"echo hi\r");
        assert_eq!(prepared.target, Target::Session("s1".into()));

        let params = SessionInputParams {
            session_id: "s1".into(),
            data: None,
            base64: Some("ZWNobyBoaQ==".into()),
            target: Some("active".into()),
            append_cr: Some(true),
        };
        let prepared = params.prepare().unwrap();
        assert_eq!(prepared.bytes, b"echo hi");
        assert_eq!(prepared.target, Target::Active);

        // Both / neither / empty / bad base64 / bad target / empty session.
        let bad = |data: Option<&str>, b64: Option<&str>, target: Option<&str>, sid: &str| {
            SessionInputParams {
                session_id: sid.into(),
                data: data.map(str::to_string),
                base64: b64.map(str::to_string),
                target: target.map(str::to_string),
                append_cr: None,
            }
            .prepare()
            .unwrap_err()
        };
        assert_eq!(bad(Some("x"), Some("eA=="), None, "s1").code, "invalid_argument");
        assert_eq!(bad(None, None, None, "s1").code, "invalid_argument");
        assert_eq!(bad(None, Some(""), None, "s1").code, "invalid_argument");
        assert_eq!(bad(None, Some("!!!"), None, "s1").code, "invalid_base64");
        assert_eq!(bad(Some("x"), None, Some("bogus"), "s1").code, "invalid_argument");
        assert_eq!(bad(Some("x"), None, None, " ").code, "invalid_argument");
    }

    #[test]
    fn session_resize_validation() {
        let ok = SessionResizeParams {
            session_id: "s1".into(),
            cols: 80,
            rows: 24,
            pixel_width: Some(800),
            pixel_height: None,
        };
        ok.validate().unwrap();
        assert_eq!(ok.pixel_width(), 800);
        assert_eq!(ok.pixel_height(), 0);
        let zero = SessionResizeParams {
            session_id: "s1".into(),
            cols: 0,
            rows: 24,
            pixel_width: None,
            pixel_height: None,
        };
        assert_eq!(zero.validate().unwrap_err().code, "invalid_argument");
        let mut empty = zero.clone();
        empty.cols = 10;
        empty.session_id = "".into();
        assert_eq!(empty.validate().unwrap_err().code, "invalid_argument");
    }

    #[test]
    fn session_wait_resolution_defaults_and_bounds() {
        let params = SessionWaitParams {
            session_id: "s1".into(),
            text: "READY".into(),
            timeout_ms: None,
            interval_ms: None,
            context_lines: None,
        };
        assert_eq!(
            params.resolve().unwrap(),
            WaitOptions {
                timeout_ms: 10_000,
                interval_ms: 100,
                context_lines: 0,
            }
        );
        let params = SessionWaitParams {
            session_id: "s1".into(),
            text: "READY".into(),
            timeout_ms: Some(500),
            interval_ms: Some(0),
            context_lines: None,
        };
        assert_eq!(
            params.resolve().unwrap(),
            WaitOptions {
                timeout_ms: 500,
                interval_ms: 1,
                context_lines: 0,
            }
        );
        for bad in [
            SessionWaitParams { session_id: "s1".into(), text: "".into(), timeout_ms: None, interval_ms: None, context_lines: None },
            SessionWaitParams { session_id: "".into(), text: "x".into(), timeout_ms: None, interval_ms: None, context_lines: None },
            SessionWaitParams { session_id: "s1".into(), text: "x".into(), timeout_ms: Some(3_600_001), interval_ms: None, context_lines: None },
            SessionWaitParams { session_id: "s1".into(), text: "x".into(), timeout_ms: None, interval_ms: None, context_lines: Some(21) },
        ] {
            assert_eq!(bad.resolve().unwrap_err().code, "invalid_argument");
        }
    }

    #[test]
    fn command_run_params_resolution_and_deserialization() {
        let params: CommandRunParams = serde_json::from_value(serde_json::json!({
            "profile_id": "p",
            "command_id": "c",
            "args": {"name": "world"},
            "session_id": "s1"
        }))
        .unwrap();
        assert_eq!(params.resolve_target().unwrap(), Target::Session("s1".into()));
        assert_eq!(params.args_or_default().get("name").map(String::as_str), Some("world"));

        let err = serde_json::from_value::<CommandRunParams>(serde_json::json!({
            "profile_id": "p",
            "command_id": "c",
            "unexpected": 1
        }))
        .unwrap_err();
        assert!(err.to_string().contains("unexpected"));

        let missing = serde_json::from_value::<CommandRunParams>(serde_json::json!({
            "profile_id": "p"
        }))
        .unwrap_err();
        assert!(missing.to_string().contains("command_id"));
    }

    #[test]
    fn snapshot_params_deserialization() {
        let parsed: SessionSnapshotParams = serde_json::from_value(serde_json::json!({
            "session_id": "s1",
            "format": "json"
        }))
        .unwrap();
        assert_eq!(parsed.format, Some(SnapshotFormat::Json));
        assert!(parsed.include_lines());
        assert!(serde_json::from_value::<SessionSnapshotParams>(serde_json::json!({
            "session_id": "s1",
            "format": "yaml"
        }))
        .is_err());
    }

    #[test]
    fn extended_session_params_validate_and_default_like_core() {
        let read = SessionReadParams {
            session_id: "s1".into(),
            max_lines: None,
            max_bytes: None,
            filter: Some("  ".into()),
        };
        let resolved = read.resolve().unwrap();
        assert_eq!(resolved.max_lines, SESSION_READ_DEFAULT_LINES);
        assert_eq!(resolved.max_bytes, SESSION_READ_DEFAULT_BYTES);
        assert_eq!(resolved.filter, None);

        let read = SessionReadParams {
            session_id: "s1".into(),
            max_lines: Some(SESSION_READ_MAX_LINES),
            max_bytes: Some(SESSION_READ_MAX_BYTES),
            filter: Some(" error ".into()),
        };
        let resolved = read.resolve().unwrap();
        assert_eq!(resolved.filter.as_deref(), Some("error"));

        for bad in [
            SessionReadParams { session_id: " ".into(), ..read.clone() },
            SessionReadParams { max_lines: Some(0), ..read.clone() },
            SessionReadParams { max_lines: Some(SESSION_READ_MAX_LINES + 1), ..read.clone() },
            SessionReadParams { max_bytes: Some(SESSION_READ_MAX_BYTES + 1), ..read.clone() },
            SessionReadParams { filter: Some("x".repeat(257)), ..read.clone() },
        ] {
            assert_eq!(bad.resolve().unwrap_err().code, "invalid_argument");
        }

        let history = SessionHistoryParams {
            session_id: "s1".into(),
            max_lines: None,
        };
        history.validate().unwrap();
        assert_eq!(history.max_lines_or_all(), 0);
        assert_eq!(
            SessionHistoryParams { session_id: "s1".into(), max_lines: Some(5) }.max_lines_or_all(),
            5
        );
        assert_eq!(
            SessionHistoryParams { session_id: "".into(), max_lines: None }
                .validate()
                .unwrap_err()
                .code,
            "invalid_argument"
        );
        assert_eq!(
            SessionStatsParams { session_id: "s1".into() }.validate().unwrap(),
            ()
        );
    }

    #[test]
    fn plugin_and_hook_params_validation() {
        PluginStatusParams { plugin_id: "p".into() }.validate().unwrap();
        assert_eq!(
            PluginStatusParams { plugin_id: " ".into() }.validate().unwrap_err().code,
            "invalid_argument"
        );
        let action = PluginActionParams {
            plugin_id: "p".into(),
            action_id: "a".into(),
            session_id: Some("s1".into()),
            args: BTreeMap::new(),
        };
        action.validate().unwrap();
        let bad = PluginActionParams {
            plugin_id: "p".into(),
            action_id: "".into(),
            ..action.clone()
        };
        assert_eq!(bad.validate().unwrap_err().code, "invalid_argument");
        let bad = PluginActionParams {
            session_id: Some("".into()),
            ..action
        };
        assert_eq!(bad.validate().unwrap_err().code, "invalid_argument");

        let hello = PluginHelloParams {
            plugin_id: "com.example.p".into(),
            manifest_digest: "abc".into(),
            sdk_version: String::new(),
            api_version: "1".into(),
        };
        hello.validate().unwrap();
        let bad = PluginHelloParams { manifest_digest: " ".into(), ..hello };
        assert_eq!(bad.validate().unwrap_err().code, "invalid_argument");

        HooksSubscribeParams::default().validate().unwrap();
        HooksSubscribeParams {
            events: vec!["session.opened".into()],
            session_id: Some("s1".into()),
            profile_id: Some("p1".into()),
        }
        .validate()
        .unwrap();
        let bad = HooksSubscribeParams {
            events: vec!["".into()],
            ..Default::default()
        };
        assert_eq!(bad.validate().unwrap_err().code, "invalid_argument");
    }
}
