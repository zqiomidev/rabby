//! Result DTOs shared by CLI and MCP Server adapters.

use rabby_protocol::{
    ConnectionType, Diagnostic, ProfileDocument, ProfileSummary, SessionInfo, SessionState,
    SftpFileEntry, SftpStagedPath, SftpTransferInfo,
};
use serde::{Deserialize, Serialize};

use crate::snapshot::SessionSnapshotPayload;

/// `system.status` + `system.hello` result (shared handshake data).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemStatus {
    pub version: String,
    pub uptime_seconds: u64,
    pub session_count: usize,
    pub protocol_version: u32,
    pub capabilities: Vec<String>,
}

/// Result of the `system.hello` handshake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloInfo {
    pub protocol_version: u32,
    pub capabilities: Vec<String>,
}

/// `profile.list` result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileListResult {
    pub profiles: Vec<ProfileSummary>,
}

/// `profile.show` result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileShowResult {
    pub profile: ProfileDocument,
}

/// `profile.validate` result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileValidateResult {
    pub diagnostics: Vec<Diagnostic>,
}

pub use rabby_protocol::ProfileImportResult;

/// `profile.save` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileSaveResult {
    pub saved: bool,
    pub id: String,
    pub revision: u64,
}

/// `session.open` result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionOpenResult {
    pub session_id: String,
    pub profile_id: String,
    pub state: SessionState,
    pub connection_type: ConnectionType,
    pub profile_revision: u64,
    /// Resolved display name (alias > Profile name > Profile id).
    #[serde(default)]
    pub display_name: String,
    /// Explicit per-session alias (None = automatic display name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
}

impl From<SessionInfo> for SessionOpenResult {
    fn from(info: SessionInfo) -> Self {
        Self {
            session_id: info.id,
            profile_id: info.profile_id,
            state: info.state,
            connection_type: info.connection_type,
            profile_revision: info.profile_revision,
            display_name: info.display_name,
            alias: info.alias,
        }
    }
}

/// `session.focus` result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionFocusResult {
    pub focused: bool,
    pub session_id: Option<String>,
    pub session: Option<SessionInfo>,
}

/// `session.list` result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionListResult {
    pub sessions: Vec<SessionInfo>,
    /// Core's currently focused session, if any.
    #[serde(default)]
    pub focused_session_id: Option<String>,
}

/// `session.stats` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionStatsResult {
    pub session_id: String,
    pub stats: rabby_protocol::SessionStats,
}

/// `plugin.hello` result (plugin identity binding + effective grants).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginHelloResult {
    pub plugin_id: String,
    pub manifest_digest: String,
    pub api_version: String,
    pub granted_operations: Vec<String>,
    pub granted_events: Vec<String>,
}

/// `hooks.subscribe` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HooksSubscribedResult {
    pub events: Vec<String>,
}

/// `session.close` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionCloseResult {
    pub closed: bool,
    pub session_id: String,
}

/// `session.reconnect` result.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SessionReconnectResult {
    pub accepted: bool,
    pub session: SessionInfo,
}

/// `session.logging` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionLoggingResult {
    pub session_id: String,
    pub recording: bool,
}

/// `session.input` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInputResult {
    pub sent: bool,
    pub session_id: String,
    pub target: String,
    pub bytes: usize,
    pub source: String,
}

/// `session.resize` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionResizeResult {
    pub resized: bool,
    pub session_id: String,
    pub cols: u16,
    pub rows: u16,
    pub pixel_width: u16,
    pub pixel_height: u16,
}

/// `session.snapshot` result (same shape for text and json formats).
pub type SessionSnapshotResult = SessionSnapshotPayload;

/// `session.wait` match result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitMatch {
    pub matched: bool,
    pub session_id: String,
    pub seq: u64,
    pub revision: u64,
    /// The query text passed to `session_wait`.
    pub text: String,
    /// The line that contained the match (trimmed of trailing padding).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_line: Option<String>,
    /// Up to `context_lines` surrounding lines (before, then after; the
    /// matched line itself is reported in `matched_line`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context: Vec<String>,
    /// Where the match was found: `screen` (visible grid) or `history`
    /// (scrollback above the viewport).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// `command.run` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandRunResult {
    pub sent: bool,
    pub profile_id: String,
    pub command_id: String,
    pub target: String,
    pub source: String,
}

/// `plugin.list` result (docs/10 §6.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginListResult {
    pub plugins: Vec<rabby_protocol::PluginStatus>,
}

/// Stable wire name for a [`rabby_protocol::ClientSource`]
/// (`gui`/`cli`/`mcp`/`sdk`/`plugin`).
pub fn source_name(source: rabby_protocol::ClientSource) -> &'static str {
    match source {
        rabby_protocol::ClientSource::Gui => "gui",
        rabby_protocol::ClientSource::Cli => "cli",
        rabby_protocol::ClientSource::Mcp => "mcp",
        rabby_protocol::ClientSource::Sdk => "sdk",
        rabby_protocol::ClientSource::Plugin => "plugin",
    }
}

/// Result of `sftp_open` / `sftp_list`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SftpListResult {
    pub session_id: String,
    pub path: String,
    pub files: Vec<SftpFileEntry>,
}

/// Result of `sftp_upload` / `sftp_download` / `scp_upload` / `scp_download`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SftpTransferResult {
    pub transfer: SftpTransferInfo,
}

/// Result of `sftp_stage_download`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SftpStagedResult {
    pub entries: Vec<SftpStagedPath>,
}

/// Result of `sftp_transfers`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SftpTransfersResult {
    pub transfers: Vec<SftpTransferInfo>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_names_are_lowercase() {
        assert_eq!(source_name(rabby_protocol::ClientSource::Gui), "gui");
        assert_eq!(source_name(rabby_protocol::ClientSource::Cli), "cli");
        assert_eq!(source_name(rabby_protocol::ClientSource::Mcp), "mcp");
        assert_eq!(source_name(rabby_protocol::ClientSource::Sdk), "sdk");
        assert_eq!(source_name(rabby_protocol::ClientSource::Plugin), "plugin");
    }

    #[test]
    fn session_open_result_flattens_protocol_session_info() {
        let info = SessionInfo {
            id: "s1".into(),
            profile_id: "p".into(),
            state: SessionState::Connected,
            connection_type: ConnectionType::Local,
            profile_revision: 3,
            recording: false,
            display_name: "Dev Server".into(),
            alias: Some("deploy".into()),
        };
        let result: SessionOpenResult = info.into();
        let value = serde_json::to_value(&result).unwrap();
        assert_eq!(value["session_id"], "s1");
        assert_eq!(value["profile_id"], "p");
        assert_eq!(value["state"], "Connected");
        assert_eq!(value["connection_type"], "local");
        assert_eq!(value["profile_revision"], 3);
        assert_eq!(value["display_name"], "Dev Server");
        assert_eq!(value["alias"], "deploy");
    }
}
