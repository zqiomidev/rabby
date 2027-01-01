//! MCP tool parameter schemas (strict `deny_unknown_fields`, snake_case).
//!
//! Shared structured params (log read/search, SFTP/SCP, quick commands) live
//! in `rabby-core-client` and are referenced directly by the tool router.

use rabby_core_client::{LogReadParams as CoreLogReadParams, LogSearchParams as CoreLogSearchParams};
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Parameters for `profile_show` / `profile_validate` (`rabby-core-client`).
pub use rabby_core_client::ProfileIdParams;

/// Parameters for `session_open`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionOpenParams {
    /// Profile id declaring the connection (local PTY / SSH / Telnet / Serial).
    pub profile_id: String,
    /// Non-focusing/background mode (default false): must not change Core's
    /// focused session or activate a GUI tab.
    #[serde(default)]
    pub background: bool,
    /// When true (with or without background), remember the opened session as
    /// this MCP server's default session for later tools that omit session_id.
    /// With background=true this never changes Core's focused session or GUI.
    #[serde(default)]
    pub remember: bool,
}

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
    /// Session id to reconnect in place; omit to use the default session.
    #[serde(default)]
    pub session_id: Option<String>,
}

/// Parameters for `session_logging` (`enabled` omitted = query live state).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionLoggingParams {
    /// Session id whose recorder should be queried/toggled; omit to use the default session.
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
    /// Session id to close; omit to use the default session.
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
    /// Target session id; omit to use this server's default session.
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
    /// focused session or activate a GUI tab. With background=true and no
    /// explicit/default session, session_id is required (never falls back to
    /// Core's focused session).
    #[serde(default)]
    pub background: bool,
}

/// Parameters for `session_resize`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionResizeParams {
    /// Session id to resize; omit to use the default session.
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
    /// Session id to snapshot; omit to use the default session.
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
    /// Session id to poll; omit to use the default session.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Plain substring to look for in the visible grid or recent scrollback.
    pub text: String,
    /// Overall timeout in milliseconds (default 10000, max 3600000; note the
    /// HTTP MCP listener's request timeout also applies).
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// Poll interval in milliseconds (default 100, minimum 1).
    #[serde(default)]
    pub interval_ms: Option<u64>,
    /// Surrounding lines returned in `context` (default 3, max 20).
    #[serde(default)]
    pub context_lines: Option<u32>,
    /// Background / non-focusing mode (default false): must not change Core's
    /// focused session or activate a GUI tab (explicit session_focus still focuses).
    #[serde(default)]
    pub background: bool,
}

/// Parameters for `session_read` (bounded tail read of the visible grid).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionReadParams {
    /// Session id to read; omit to use the default session.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Maximum lines to return (default 50, max 200).
    #[serde(default)]
    pub max_lines: Option<u32>,
    /// Maximum UTF-8 bytes to return (default 8192, max 65536).
    #[serde(default)]
    pub max_bytes: Option<u32>,
    /// Optional substring filter applied to visible-screen lines (max 256 bytes).
    #[serde(default)]
    pub filter: Option<String>,
    /// Background / non-focusing mode (default false).
    #[serde(default)]
    pub background: bool,
}

/// Parameters for `session_history` (scrollback above the visible viewport).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionHistoryParams {
    /// Session id whose scrollback should be read; omit to use the default session.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Maximum newest scrollback lines to return (default 200, max 2000).
    #[serde(default)]
    pub max_lines: Option<u32>,
    /// Optional substring filter applied to the returned lines.
    #[serde(default)]
    pub filter: Option<String>,
    /// Background / non-focusing mode (default false).
    #[serde(default)]
    pub background: bool,
}

/// Parameters for `session_stats`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionStatsParams {
    /// Session id whose counters should be queried; omit to use the default session.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Background / non-focusing mode (default false).
    #[serde(default)]
    pub background: bool,
}

/// Parameters for `log_read` (reuses shared core-client validation/schema).
pub type LogReadParams = CoreLogReadParams;
/// Parameters for `log_search` (reuses shared core-client validation/schema).
pub type LogSearchParams = CoreLogSearchParams;
