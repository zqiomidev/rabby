//! Stable SDK DTOs and identifiers.
//!
//! These types are intentionally independent from `crates/protocol` so wire
//! refactors never break SDK users (docs/10 §3.3). Conversions live in this
//! crate and only use `rabby-core-client` DTOs + protocol field values.

use std::fmt;
use std::ops::Deref;

use serde::{Deserialize, Serialize};

/// Stable session identifier (wire string).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(String);

impl SessionId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl Deref for SessionId {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AsRef<str> for SessionId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<String> for SessionId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for SessionId {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

/// Stable Profile identifier (wire string).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProfileId(String);

impl ProfileId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl Deref for ProfileId {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AsRef<str> for ProfileId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ProfileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<String> for ProfileId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for ProfileId {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

/// Session lifecycle state (wire values match Core: `Starting`, `Connected`, ...).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
#[non_exhaustive]
pub enum SessionState {
    Starting,
    Connected,
    Disconnected,
    Reconnecting,
    Failed,
    Closed,
}

impl From<rabby_protocol::SessionState> for SessionState {
    fn from(value: rabby_protocol::SessionState) -> Self {
        match value {
            rabby_protocol::SessionState::Starting => Self::Starting,
            rabby_protocol::SessionState::Connected => Self::Connected,
            rabby_protocol::SessionState::Disconnected => Self::Disconnected,
            rabby_protocol::SessionState::Reconnecting => Self::Reconnecting,
            rabby_protocol::SessionState::Failed => Self::Failed,
            rabby_protocol::SessionState::Closed => Self::Closed,
        }
    }
}

impl SessionState {
    /// Wire string as used by protocol events/snapshots.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Starting => "Starting",
            Self::Connected => "Connected",
            Self::Disconnected => "Disconnected",
            Self::Reconnecting => "Reconnecting",
            Self::Failed => "Failed",
            Self::Closed => "Closed",
        }
    }
}

/// Transport type of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ConnectionType {
    Local,
    Ssh,
    Wsl,
    Serial,
    Telnet,
}

impl From<rabby_protocol::ConnectionType> for ConnectionType {
    fn from(value: rabby_protocol::ConnectionType) -> Self {
        match value {
            rabby_protocol::ConnectionType::Local => Self::Local,
            rabby_protocol::ConnectionType::Ssh => Self::Ssh,
            rabby_protocol::ConnectionType::Wsl => Self::Wsl,
            rabby_protocol::ConnectionType::Serial => Self::Serial,
            rabby_protocol::ConnectionType::Telnet => Self::Telnet,
        }
    }
}

/// Routing target for input / quick commands.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Target {
    /// Core's focused session.
    Active,
    /// All splits of the focused session.
    AllSplits,
    /// One explicit session.
    Session(SessionId),
}

impl Target {
    pub fn session(id: impl Into<SessionId>) -> Self {
        Self::Session(id.into())
    }

    /// Wire string accepted by the shared operation layer's target parser.
    pub fn to_wire(&self) -> String {
        match self {
            Self::Active => "active".to_string(),
            Self::AllSplits => "all-splits".to_string(),
            Self::Session(id) => format!("session:{id}"),
        }
    }
}

/// Snapshot rendering format.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SnapshotFormat {
    /// Rendered plain text plus metadata (default).
    #[default]
    Text,
    /// Rendered text plus raw `lines` / `styles` structures.
    Json,
}

/// `profile.list` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct ProfileSummary {
    pub id: ProfileId,
    pub name: String,
    pub kind: String,
    pub favorite: bool,
    pub diagnostic_error_count: usize,
    pub diagnostic_warning_count: usize,
    /// True for dynamically auto-detected read-only Profiles (additive).
    #[serde(default)]
    pub auto: bool,
}

/// Profile validation diagnostic (positions are 1-based lines/columns).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct Diagnostic {
    pub severity: String,
    pub code: String,
    pub message: String,
    pub source: String,
    pub file: String,
    pub start_line: u32,
    pub start_column: u32,
    pub end_line: u32,
    pub end_column: u32,
    pub pointer: String,
}

/// Profile document (`profile.show`). The YAML content only ever contains
/// `secret://` references, never resolved secret values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct ProfileDocument {
    pub id: ProfileId,
    pub path: String,
    pub format: String,
    pub content: String,
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_svg: Option<String>,
}

/// `profile.list` result wrapper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct ProfileListResult {
    pub profiles: Vec<ProfileSummary>,
}

/// `profile.show` result wrapper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct ProfileShowResult {
    pub profile: ProfileDocument,
}

/// `profile.validate` result wrapper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct ProfileValidateResult {
    pub diagnostics: Vec<Diagnostic>,
}

/// `profile.save` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct ProfileSaveResult {
    pub saved: bool,
    pub id: ProfileId,
    pub revision: u64,
}

/// Session metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct SessionInfo {
    pub id: SessionId,
    pub profile_id: ProfileId,
    pub state: SessionState,
    pub connection_type: ConnectionType,
    pub profile_revision: u64,
    pub recording: bool,
    /// Resolved display name (may repeat across sessions; addressing uses `id`).
    pub display_name: String,
    /// Explicit per-session alias (`None` = automatic display name).
    pub alias: Option<String>,
}

/// `session.open` result (mirrors the shared operation DTO field names).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct SessionOpenResult {
    pub session_id: SessionId,
    pub profile_id: ProfileId,
    pub state: SessionState,
    pub connection_type: ConnectionType,
    pub profile_revision: u64,
    pub display_name: String,
    pub alias: Option<String>,
}

/// `session.list` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct SessionListResult {
    pub sessions: Vec<SessionInfo>,
    #[serde(default)]
    pub focused_session_id: Option<SessionId>,
}

/// `session.focus` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct SessionFocusResult {
    pub focused: bool,
    pub session_id: Option<SessionId>,
    pub session: Option<SessionInfo>,
}

/// `session.reconnect` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct SessionReconnectResult {
    pub accepted: bool,
    pub session: SessionInfo,
}

/// `session.close` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct SessionCloseResult {
    pub closed: bool,
    pub session_id: SessionId,
}

/// `session.input` result. Never echoes input bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct SessionInputResult {
    pub sent: bool,
    pub session_id: SessionId,
    pub target: String,
    pub bytes: usize,
    pub source: String,
}

/// `session.resize` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct SessionResizeResult {
    pub resized: bool,
    pub session_id: SessionId,
    pub cols: u16,
    pub rows: u16,
    pub pixel_width: u16,
    pub pixel_height: u16,
}

/// Cursor position inside the visible terminal grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct CursorPosition {
    pub row: u16,
    pub column: u16,
}

/// Foreground/background color of an extended terminal cell style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum StyleColor {
    Default,
    Ansi(u8),
    Indexed(u8),
    Rgb(u8, u8, u8),
}

impl From<rabby_protocol::StyleColor> for StyleColor {
    fn from(value: rabby_protocol::StyleColor) -> Self {
        match value {
            rabby_protocol::StyleColor::Default => Self::Default,
            rabby_protocol::StyleColor::Ansi(v) => Self::Ansi(v),
            rabby_protocol::StyleColor::Indexed(v) => Self::Indexed(v),
            rabby_protocol::StyleColor::Rgb(r, g, b) => Self::Rgb(r, g, b),
        }
    }
}

/// Extended cell style definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct CellStyle {
    pub fg: StyleColor,
    pub bg: StyleColor,
    #[serde(default)]
    pub flags: u8,
}

impl From<rabby_protocol::CellStyle> for CellStyle {
    fn from(value: rabby_protocol::CellStyle) -> Self {
        Self {
            fg: value.fg.into(),
            bg: value.bg.into(),
            flags: value.flags,
        }
    }
}

/// Append-only slice of the per-session extended style table.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct StyleTableUpdate {
    #[serde(default)]
    pub start_id: u32,
    #[serde(default)]
    pub entries: Vec<CellStyle>,
}

impl From<rabby_protocol::StyleTableUpdate> for StyleTableUpdate {
    fn from(value: rabby_protocol::StyleTableUpdate) -> Self {
        Self {
            start_id: value.start_id,
            entries: value.entries.into_iter().map(Into::into).collect(),
        }
    }
}

/// A contiguous run of cells sharing one style. `Debug` never prints text.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct GlyphRun {
    pub column: u16,
    pub text: String,
    pub style: u32,
}

impl fmt::Debug for GlyphRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GlyphRun")
            .field("column", &self.column)
            .field("text_len", &self.text.len())
            .field("style", &self.style)
            .finish()
    }
}

impl From<rabby_protocol::GlyphRun> for GlyphRun {
    fn from(value: rabby_protocol::GlyphRun) -> Self {
        Self {
            column: value.column,
            text: value.text,
            style: value.style,
        }
    }
}

/// One changed terminal row. `Debug` redacts glyph text.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct LineDelta {
    pub row: u16,
    pub runs: Vec<GlyphRun>,
}

impl fmt::Debug for LineDelta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LineDelta")
            .field("row", &self.row)
            .field("runs", &self.runs.len())
            .finish()
    }
}

impl From<rabby_protocol::LineDelta> for LineDelta {
    fn from(value: rabby_protocol::LineDelta) -> Self {
        Self {
            row: value.row,
            runs: value.runs.into_iter().map(Into::into).collect(),
        }
    }
}

/// Incremental visible-grid update. `Debug` redacts terminal text.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct TerminalDelta {
    pub session_id: SessionId,
    pub seq: u64,
    pub revision: u64,
    pub lines: Vec<LineDelta>,
    pub cursor_row: u16,
    pub cursor_column: u16,
    #[serde(default)]
    pub styles: StyleTableUpdate,
    /// Scrollback lines retained by Core above the visible viewport after this delta.
    #[serde(default)]
    pub history_len: usize,
}

impl fmt::Debug for TerminalDelta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TerminalDelta")
            .field("session_id", &self.session_id)
            .field("seq", &self.seq)
            .field("revision", &self.revision)
            .field("lines", &self.lines.len())
            .field("cursor_row", &self.cursor_row)
            .field("cursor_column", &self.cursor_column)
            .finish()
    }
}

impl From<rabby_protocol::TerminalDelta> for TerminalDelta {
    fn from(value: rabby_protocol::TerminalDelta) -> Self {
        Self {
            session_id: value.session_id.into(),
            seq: value.seq,
            revision: value.revision,
            lines: value.lines.into_iter().map(Into::into).collect(),
            cursor_row: value.cursor_row,
            cursor_column: value.cursor_column,
            styles: value.styles.into(),
            history_len: value.history_len,
        }
    }
}

/// `session.snapshot` result (text plus optional raw grid structures).
/// `Debug` redacts terminal text and lines.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SessionSnapshot {
    pub session_id: SessionId,
    pub seq: u64,
    pub revision: u64,
    pub cols: u16,
    pub rows: u16,
    pub cursor: CursorPosition,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<Vec<LineDelta>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub styles: Option<StyleTableUpdate>,
}

impl fmt::Debug for SessionSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionSnapshot")
            .field("session_id", &self.session_id)
            .field("seq", &self.seq)
            .field("revision", &self.revision)
            .field("cols", &self.cols)
            .field("rows", &self.rows)
            .field("cursor", &self.cursor)
            .field("text_len", &self.text.len())
            .field("lines", &self.lines.as_ref().map(Vec::len))
            .finish()
    }
}

impl From<rabby_core_client::SessionSnapshotResult> for SessionSnapshot {
    fn from(value: rabby_core_client::SessionSnapshotResult) -> Self {
        Self {
            session_id: value.session_id.into(),
            seq: value.seq,
            revision: value.revision,
            cols: value.cols,
            rows: value.rows,
            cursor: CursorPosition {
                row: value.cursor.row,
                column: value.cursor.column,
            },
            text: value.text,
            lines: value
                .lines
                .map(|lines| lines.into_iter().map(Into::into).collect()),
            styles: value.styles.map(Into::into),
        }
    }
}

impl From<rabby_protocol::TerminalSnapshot> for SessionSnapshot {
    fn from(value: rabby_protocol::TerminalSnapshot) -> Self {
        rabby_core_client::snapshot_payload(&value, false).into()
    }
}

/// `session.wait` match result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct WaitMatch {
    pub matched: bool,
    pub session_id: SessionId,
    pub seq: u64,
    pub revision: u64,
    pub text: String,
}

/// `command.run` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct CommandRunResult {
    pub sent: bool,
    pub profile_id: ProfileId,
    pub command_id: String,
    pub target: String,
    pub source: String,
}

/// `system.status` result (handshake + live Core status).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct SystemStatus {
    pub version: String,
    pub uptime_seconds: u64,
    pub session_count: usize,
    pub protocol_version: u32,
    pub capabilities: Vec<String>,
}

/// Aggregate Core performance/transport counters (never terminal content).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct CoreMetrics {
    pub frames_sent: u64,
    pub bytes_sent: u64,
    pub frames_received: u64,
    pub bytes_received: u64,
    pub serialize_nanos_total: u64,
    pub deserialize_nanos_total: u64,
    pub deltas_sent: u64,
    pub deltas_dropped: u64,
    pub deltas_coalesced: u64,
    pub resyncs: u64,
    pub snapshot_slices: u64,
    pub connected_clients: u64,
    pub rss_bytes: Option<u64>,
    pub shm_frames_sent: u64,
    pub shm_bytes_sent: u64,
    pub shm_fallbacks: u64,
    pub hook_subscriptions: u64,
    pub hook_events_delivered: u64,
    pub hook_events_dropped: u64,
    pub hook_events_failed: u64,
    #[serde(default)]
    pub encode_p50_us: u64,
    #[serde(default)]
    pub encode_p95_us: u64,
    #[serde(default)]
    pub encode_p99_us: u64,
    #[serde(default)]
    pub decode_p50_us: u64,
    #[serde(default)]
    pub decode_p95_us: u64,
    #[serde(default)]
    pub decode_p99_us: u64,
    #[serde(default)]
    pub outbox_delta_queue_depth: u64,
    #[serde(default)]
    pub outbox_delta_queue_max: u64,
    #[serde(default)]
    pub shm_fallback_too_large: u64,
    #[serde(default)]
    pub shm_fallback_full: u64,
}

/// `system.hello` result (protocol version + capabilities).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct HelloInfo {
    pub protocol_version: u32,
    pub capabilities: Vec<String>,
}

impl From<rabby_core_client::HelloInfo> for HelloInfo {
    fn from(value: rabby_core_client::HelloInfo) -> Self {
        Self {
            protocol_version: value.protocol_version,
            capabilities: value.capabilities,
        }
    }
}

/// `session.logging` result (query or toggle live recording state).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct SessionLoggingResult {
    pub session_id: SessionId,
    pub recording: bool,
}

/// Per-session I/O and control counters (never terminal contents or secrets).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct SessionStats {
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub control_events: u64,
    pub oob_events: u64,
    pub oob_bytes: u64,
}

impl From<rabby_protocol::SessionStats> for SessionStats {
    fn from(value: rabby_protocol::SessionStats) -> Self {
        Self {
            input_bytes: value.input_bytes,
            output_bytes: value.output_bytes,
            control_events: value.control_events,
            oob_events: value.oob_events,
            oob_bytes: value.oob_bytes,
        }
    }
}

/// `session.stats` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct SessionStatsResult {
    pub session_id: SessionId,
    pub stats: SessionStats,
}

impl From<rabby_core_client::SessionStatsResult> for SessionStatsResult {
    fn from(value: rabby_core_client::SessionStatsResult) -> Self {
        Self {
            session_id: value.session_id.into(),
            stats: value.stats.into(),
        }
    }
}

/// Bounded read-only terminal tail read (`session.read`).
/// `Debug` never prints terminal text.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct SessionReadResult {
    pub session_id: SessionId,
    /// Snapshot sequence the read was taken at.
    #[serde(default)]
    pub seq: u64,
    pub text: String,
    /// Number of lines returned after tail/filter/byte limits.
    pub line_count: u32,
    /// UTF-8 byte length of `text`.
    pub byte_len: u32,
    /// True when lines/bytes were trimmed by requested or hard limits.
    #[serde(default)]
    pub truncated: bool,
}

impl fmt::Debug for SessionReadResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionReadResult")
            .field("session_id", &self.session_id)
            .field("seq", &self.seq)
            .field("text_len", &self.text.len())
            .field("line_count", &self.line_count)
            .field("byte_len", &self.byte_len)
            .field("truncated", &self.truncated)
            .finish()
    }
}

impl From<rabby_protocol::SessionReadResult> for SessionReadResult {
    fn from(value: rabby_protocol::SessionReadResult) -> Self {
        Self {
            session_id: value.session_id.into(),
            seq: value.seq,
            text: value.text,
            line_count: value.line_count,
            byte_len: value.byte_len,
            truncated: value.truncated,
        }
    }
}

/// Paginated visible-grid snapshot slice (`session.snapshotSlice`).
/// `Debug` never prints terminal text.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct SessionSnapshotSlice {
    pub session_id: SessionId,
    pub seq: u64,
    pub revision: u64,
    pub cols: u16,
    pub rows: u16,
    pub start_row: u16,
    pub total_rows: u16,
    pub lines: Vec<LineDelta>,
    pub cursor: CursorPosition,
    pub styles: StyleTableUpdate,
    pub done: bool,
}

impl fmt::Debug for SessionSnapshotSlice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionSnapshotSlice")
            .field("session_id", &self.session_id)
            .field("seq", &self.seq)
            .field("revision", &self.revision)
            .field("cols", &self.cols)
            .field("rows", &self.rows)
            .field("start_row", &self.start_row)
            .field("total_rows", &self.total_rows)
            .field("lines", &self.lines.len())
            .field("cursor", &self.cursor)
            .field("done", &self.done)
            .finish()
    }
}

impl From<rabby_protocol::TerminalSnapshotSlice> for SessionSnapshotSlice {
    fn from(value: rabby_protocol::TerminalSnapshotSlice) -> Self {
        Self {
            session_id: value.session_id.into(),
            seq: value.seq,
            revision: value.revision,
            cols: value.cols,
            rows: value.rows,
            start_row: value.start_row,
            total_rows: value.total_rows,
            lines: value.lines.into_iter().map(Into::into).collect(),
            cursor: CursorPosition {
                row: value.cursor_row,
                column: value.cursor_column,
            },
            styles: value.styles.into(),
            done: value.done,
        }
    }
}

/// Scrollback history above the visible viewport (`session.history`).
/// `Debug` never prints terminal text.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct SessionHistory {
    pub session_id: SessionId,
    pub seq: u64,
    pub revision: u64,
    pub cols: u16,
    pub lines: Vec<LineDelta>,
    pub styles: StyleTableUpdate,
    pub total_lines: usize,
    pub truncated: bool,
}

impl fmt::Debug for SessionHistory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionHistory")
            .field("session_id", &self.session_id)
            .field("seq", &self.seq)
            .field("revision", &self.revision)
            .field("cols", &self.cols)
            .field("lines", &self.lines.len())
            .field("total_lines", &self.total_lines)
            .field("truncated", &self.truncated)
            .finish()
    }
}

impl From<rabby_protocol::TerminalHistory> for SessionHistory {
    fn from(value: rabby_protocol::TerminalHistory) -> Self {
        Self {
            session_id: value.session_id.into(),
            seq: value.seq,
            revision: value.revision,
            cols: value.cols,
            lines: value.lines.into_iter().map(Into::into).collect(),
            styles: value.styles.into(),
            total_lines: value.total_lines,
            truncated: value.truncated,
        }
    }
}

/// Shared-memory data-plane segment info (`dataPlane.attach`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct DataPlaneInfo {
    pub session_id: SessionId,
    /// Platform object name (Windows `Local\...` mapping) to open.
    pub segment_name: String,
    pub slot_count: u32,
    pub slot_size: u32,
    pub version: u32,
}

impl From<rabby_protocol::DataPlaneInfo> for DataPlaneInfo {
    fn from(value: rabby_protocol::DataPlaneInfo) -> Self {
        Self {
            session_id: value.session_id.into(),
            segment_name: value.segment_name,
            slot_count: value.slot_count,
            slot_size: value.slot_size,
            version: value.version,
        }
    }
}

// ---------------------------------------------------------------------------
// Conversions from core-client / protocol DTOs
// ---------------------------------------------------------------------------

impl From<rabby_core_client::SystemStatus> for SystemStatus {
    fn from(value: rabby_core_client::SystemStatus) -> Self {
        Self {
            version: value.version,
            uptime_seconds: value.uptime_seconds,
            session_count: value.session_count,
            protocol_version: value.protocol_version,
            capabilities: value.capabilities,
        }
    }
}

impl From<rabby_protocol::CoreMetrics> for CoreMetrics {
    fn from(value: rabby_protocol::CoreMetrics) -> Self {
        Self {
            frames_sent: value.frames_sent,
            bytes_sent: value.bytes_sent,
            frames_received: value.frames_received,
            bytes_received: value.bytes_received,
            serialize_nanos_total: value.serialize_nanos_total,
            deserialize_nanos_total: value.deserialize_nanos_total,
            deltas_sent: value.deltas_sent,
            deltas_dropped: value.deltas_dropped,
            deltas_coalesced: value.deltas_coalesced,
            resyncs: value.resyncs,
            snapshot_slices: value.snapshot_slices,
            connected_clients: value.connected_clients,
            rss_bytes: value.rss_bytes,
            shm_frames_sent: value.shm_frames_sent,
            shm_bytes_sent: value.shm_bytes_sent,
            shm_fallbacks: value.shm_fallbacks,
            hook_subscriptions: value.hook_subscriptions,
            hook_events_delivered: value.hook_events_delivered,
            hook_events_dropped: value.hook_events_dropped,
            hook_events_failed: value.hook_events_failed,
            encode_p50_us: value.encode_p50_us,
            encode_p95_us: value.encode_p95_us,
            encode_p99_us: value.encode_p99_us,
            decode_p50_us: value.decode_p50_us,
            decode_p95_us: value.decode_p95_us,
            decode_p99_us: value.decode_p99_us,
            outbox_delta_queue_depth: value.outbox_delta_queue_depth,
            outbox_delta_queue_max: value.outbox_delta_queue_max,
            shm_fallback_too_large: value.shm_fallback_too_large,
            shm_fallback_full: value.shm_fallback_full,
        }
    }
}

impl From<rabby_protocol::ProfileSummary> for ProfileSummary {
    fn from(value: rabby_protocol::ProfileSummary) -> Self {
        Self {
            id: value.id.into(),
            name: value.name,
            kind: value.kind,
            favorite: value.favorite,
            diagnostic_error_count: value.diagnostic_error_count,
            diagnostic_warning_count: value.diagnostic_warning_count,
            auto: value.auto,
        }
    }
}

impl From<rabby_protocol::Diagnostic> for Diagnostic {
    fn from(value: rabby_protocol::Diagnostic) -> Self {
        Self {
            severity: value.severity,
            code: value.code,
            message: value.message,
            source: value.source,
            file: value.file,
            start_line: value.start_line,
            start_column: value.start_column,
            end_line: value.end_line,
            end_column: value.end_column,
            pointer: value.pointer,
        }
    }
}

impl From<rabby_protocol::ProfileDocument> for ProfileDocument {
    fn from(value: rabby_protocol::ProfileDocument) -> Self {
        Self {
            id: value.id.into(),
            path: value.path,
            format: value.format,
            content: value.content,
            revision: value.revision,
            icon_svg: value.icon_svg,
        }
    }
}

impl From<rabby_core_client::ProfileListResult> for ProfileListResult {
    fn from(value: rabby_core_client::ProfileListResult) -> Self {
        Self {
            profiles: value.profiles.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<rabby_core_client::ProfileShowResult> for ProfileShowResult {
    fn from(value: rabby_core_client::ProfileShowResult) -> Self {
        Self {
            profile: value.profile.into(),
        }
    }
}

impl From<rabby_core_client::ProfileValidateResult> for ProfileValidateResult {
    fn from(value: rabby_core_client::ProfileValidateResult) -> Self {
        Self {
            diagnostics: value.diagnostics.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<rabby_core_client::ProfileSaveResult> for ProfileSaveResult {
    fn from(value: rabby_core_client::ProfileSaveResult) -> Self {
        Self {
            saved: value.saved,
            id: value.id.into(),
            revision: value.revision,
        }
    }
}

impl From<rabby_protocol::SessionInfo> for SessionInfo {
    fn from(value: rabby_protocol::SessionInfo) -> Self {
        Self {
            id: value.id.into(),
            profile_id: value.profile_id.into(),
            state: value.state.into(),
            connection_type: value.connection_type.into(),
            profile_revision: value.profile_revision,
            recording: value.recording,
            display_name: value.display_name,
            alias: value.alias,
        }
    }
}

impl From<rabby_core_client::SessionOpenResult> for SessionOpenResult {
    fn from(value: rabby_core_client::SessionOpenResult) -> Self {
        Self {
            session_id: value.session_id.into(),
            profile_id: value.profile_id.into(),
            state: value.state.into(),
            connection_type: value.connection_type.into(),
            profile_revision: value.profile_revision,
            display_name: value.display_name,
            alias: value.alias,
        }
    }
}

impl From<rabby_core_client::SessionListResult> for SessionListResult {
    fn from(value: rabby_core_client::SessionListResult) -> Self {
        Self {
            sessions: value.sessions.into_iter().map(Into::into).collect(),
            focused_session_id: value.focused_session_id.map(Into::into),
        }
    }
}

impl From<rabby_core_client::SessionFocusResult> for SessionFocusResult {
    fn from(value: rabby_core_client::SessionFocusResult) -> Self {
        Self {
            focused: value.focused,
            session_id: value.session_id.map(Into::into),
            session: value.session.map(Into::into),
        }
    }
}

impl From<rabby_core_client::SessionReconnectResult> for SessionReconnectResult {
    fn from(value: rabby_core_client::SessionReconnectResult) -> Self {
        Self {
            accepted: value.accepted,
            session: value.session.into(),
        }
    }
}

impl From<rabby_core_client::SessionCloseResult> for SessionCloseResult {
    fn from(value: rabby_core_client::SessionCloseResult) -> Self {
        Self {
            closed: value.closed,
            session_id: value.session_id.into(),
        }
    }
}

impl From<rabby_core_client::SessionInputResult> for SessionInputResult {
    fn from(value: rabby_core_client::SessionInputResult) -> Self {
        Self {
            sent: value.sent,
            session_id: value.session_id.into(),
            target: value.target,
            bytes: value.bytes,
            source: value.source,
        }
    }
}

impl From<rabby_core_client::SessionResizeResult> for SessionResizeResult {
    fn from(value: rabby_core_client::SessionResizeResult) -> Self {
        Self {
            resized: value.resized,
            session_id: value.session_id.into(),
            cols: value.cols,
            rows: value.rows,
            pixel_width: value.pixel_width,
            pixel_height: value.pixel_height,
        }
    }
}

impl From<rabby_core_client::WaitMatch> for WaitMatch {
    fn from(value: rabby_core_client::WaitMatch) -> Self {
        Self {
            matched: value.matched,
            session_id: value.session_id.into(),
            seq: value.seq,
            revision: value.revision,
            text: value.text,
        }
    }
}

impl From<rabby_core_client::CommandRunResult> for CommandRunResult {
    fn from(value: rabby_core_client::CommandRunResult) -> Self {
        Self {
            sent: value.sent,
            profile_id: value.profile_id.into(),
            command_id: value.command_id,
            target: value.target,
            source: value.source,
        }
    }
}
