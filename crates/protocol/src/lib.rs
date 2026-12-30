//! Core <-> clients (GUI / CLI / MCP) IPC contract.
//!
//! All clients share this single protocol. Core is the only source of truth;
//! clients are thin views / input devices. This crate depends on neither
//! Tokio, GPUI, nor any transport adapter.

use serde::{Deserialize, Serialize};

/// Current protocol version. Bump on breaking change; negotiate via `system.hello`.
pub const PROTOCOL_VERSION: u32 = 2;

/// Maximum single frame payload size (bytes).
pub const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;

/// Capability names advertised by `system.hello` (docs/10 §3, §5) for current
/// version runtime feature checks.
pub const CAP_SDK_SOURCE: &str = "sdk.source";
pub const CAP_SESSION_BACKGROUND: &str = "session.background";
pub const CAP_SESSION_FOCUS: &str = "session.focus";
pub const CAP_SESSION_RECONNECT: &str = "session.reconnect";
pub const CAP_SESSION_SUBSCRIBE: &str = "session.subscribe";

/// Who originated a request. Recorded in audit log, never trusted for auth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientSource {
    Gui,
    Cli,
    Mcp,
    /// External programs/scripts using `rabby-sdk` (fixed by the SDK), and
    /// external plugin processes managed by the Core Plugin Host (requests from
    /// `Plugin` connections are checked against the bound manifest + grants).
    Sdk,
    Plugin,
}

/// Plugin manifest schema version supported by this Core (docs/10 §3.1).
pub const PLUGIN_SCHEMA_VERSION: u32 = 1;
/// Plugin manifest `api_version` major version supported by this Core.
pub const PLUGIN_API_MAJOR: &str = "1";

/// Curated v1 plugin operation allowlist (docs/10 §6.4). A plugin manifest may
/// only request operations from this list; anything else (including all
/// secret/keychain/profile-file capabilities) is denied / diagnosed.
pub const PLUGIN_OPERATIONS: &[&str] = &[
    "session.list",
    "session.snapshot",
    "session.read",
    "session.input",
    "session.logging",
    "hooks.subscribe",
];

/// Plugin build kinds (docs/10 §6): `external` plugins run as isolated
/// processes managed by the Core Plugin Host; `wasm` plugins are single
/// `.wasm` modules compiled into the Core process via the embedded Wasmtime
/// runtime. Logging and the command bar are native Core/GUI functionality.
pub const PLUGIN_KIND_WASM: &str = "wasm";
pub const PLUGIN_KIND_EXTERNAL: &str = "external";

/// Plugin target registries (`core` / `gui` / `cli`).
pub const PLUGIN_TARGET_CORE: &str = "core";
pub const PLUGIN_TARGET_GUI: &str = "gui";
pub const PLUGIN_TARGET_CLI: &str = "cli";

/// Curated status-bar placement values for plugin contributions.
pub const STATUS_BAR_SLOT_LEFT: &str = "left";
pub const STATUS_BAR_SLOT_RIGHT: &str = "right";
pub const STATUS_BAR_KIND_STATUS: &str = "status";
pub const STATUS_BAR_KIND_TOGGLE: &str = "toggle";
pub const STATUS_BAR_KIND_BUTTON: &str = "button";

/// Curated v1 hook event names (docs/10 §7.1). High-frequency events
/// (`terminal.output`, `session.input`) require explicit manifest declaration
/// and user grant. Events not listed here are unknown and never delivered.
pub const PLUGIN_EVENTS: &[&str] = &[
    "session.opened",
    "session.closed",
    "session.state_changed",
    "session.reconnected",
    "session.focus_changed",
    "session.input",
    "terminal.output",
    "command.run",
    "profile.saved",
    "profile.changed",
    "theme.updated",
    "workspace.updated",
    "hook.dropped",
];

/// Whether a capability/operation/event name is a hard-forbidden secret
/// accessor. Plugins can never be granted these, regardless of configuration.
pub fn is_plugin_forbidden_permission(name: &str) -> bool {
    const FORBIDDEN: &[&str] = &[
        "secret",
        "keychain",
        "keyring",
        "credential",
        "password",
        "passphrase",
        "vault",
        "token",
    ];
    let lower = name.trim().to_ascii_lowercase();
    FORBIDDEN.iter().any(|p| lower.contains(p))
}

pub fn is_known_plugin_operation(name: &str) -> bool {
    PLUGIN_OPERATIONS.contains(&name.trim())
}

pub fn is_known_plugin_event(name: &str) -> bool {
    PLUGIN_EVENTS.contains(&name.trim())
}

/// Plugin build kind (`external` or `wasm`). Any other value fails to deserialize.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginKind {
    #[default]
    External,
    Wasm,
}

impl PluginKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::External => PLUGIN_KIND_EXTERNAL,
            Self::Wasm => PLUGIN_KIND_WASM,
        }
    }
}

/// Plugin target registry (`core` / `gui` / `cli`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginTarget {
    Core,
    Gui,
    Cli,
}

impl PluginTarget {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Core => PLUGIN_TARGET_CORE,
            Self::Gui => PLUGIN_TARGET_GUI,
            Self::Cli => PLUGIN_TARGET_CLI,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            PLUGIN_TARGET_CORE => Some(Self::Core),
            PLUGIN_TARGET_GUI => Some(Self::Gui),
            PLUGIN_TARGET_CLI => Some(Self::Cli),
            _ => None,
        }
    }
}

/// Safe plugin id / namespace identifier: 1–128 chars of `[a-z0-9._-]`,
/// starting with a lowercase alphanumeric (e.g. `com.example.notifier`).
pub fn is_valid_plugin_id(id: &str) -> bool {
    let id = id.trim();
    let mut chars = id.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit() => {}
        _ => return false,
    }
    id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

/// Safe contribution item id (action id, toolbar/status-bar id): 1–64 chars of
/// `[A-Za-z0-9._-]`, starting with an alphanumeric.
pub fn is_valid_contribution_id(id: &str) -> bool {
    let id = id.trim();
    let mut chars = id.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Hard limits for the bounded read-only `session.read` request (docs/10 §6.4).
pub const SESSION_READ_DEFAULT_LINES: u32 = 50;
pub const SESSION_READ_MAX_LINES: u32 = 200;
pub const SESSION_READ_DEFAULT_BYTES: u32 = 8 * 1024;
pub const SESSION_READ_MAX_BYTES: u32 = 64 * 1024;

/// Stable version of the `Event::HookEvent` envelope schema.
pub const HOOK_EVENT_VERSION: u32 = 1;

/// Where a command / input should be delivered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Target {
    Active,
    AllSplits,
    Session(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum SessionState {
    Starting,
    Connected,
    Disconnected,
    Reconnecting,
    Failed,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionType {
    Local,
    Ssh,
    Wsl,
    Serial,
    Telnet,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileSummary {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub favorite: bool,
    pub diagnostic_error_count: usize,
    pub diagnostic_warning_count: usize,
    /// True for dynamically auto-detected Profiles (read-only, not on disk).
    #[serde(default)]
    pub auto: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileDocument {
    pub id: String,
    pub path: String,
    pub format: String,
    pub content: String,
    pub revision: u64,
    /// Validated inline SVG for a Profile `icon: custom:<name>` reference,
    /// loaded by Core from `<profile_dir>/icons/<name>.svg` (safe subset,
    /// ≤ 64 KiB). Omitted when the Profile uses a built-in semantic icon or
    /// the custom icon is missing/invalid (GUI falls back to shell default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_svg: Option<String>,
}

/// Result of importing a Profile file into the user Profile directory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileImportResult {
    pub id: String,
    pub path: String,
    pub format: String,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: String,
    pub profile_id: String,
    pub state: SessionState,
    pub connection_type: ConnectionType,
    pub profile_revision: u64,
    /// True when this session currently has a live session-log recorder.
    #[serde(default)]
    pub recording: bool,
}

/// Per-session I/O and control counters (never terminal contents or secrets).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionStats {
    /// Bytes accepted from clients (upstream / input).
    #[serde(default)]
    pub input_bytes: u64,
    /// Bytes received from the transport (downstream / output).
    #[serde(default)]
    pub output_bytes: u64,
    /// Control operations handled by the session actor (resize, out-of-band replies).
    #[serde(default)]
    pub control_events: u64,
    /// Out-of-band control replies generated by Core (e.g. terminal status reports).
    #[serde(default)]
    pub oob_events: u64,
    /// Bytes written to the transport out-of-band (not originating from a client).
    #[serde(default)]
    pub oob_bytes: u64,
}

/// A contiguous run of cells sharing the same attributes, in a single line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GlyphRun {
    pub column: u16,
    pub text: String,
    /// Packed style id resolved by the theme pipeline on the client side.
    pub style: u32,
}

/// Foreground/background color of an extended cell style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StyleColor {
    Default,
    /// ANSI palette entry 0..15.
    Ansi(u8),
    /// 256-color palette index.
    Indexed(u8),
    /// 24-bit RGB color.
    Rgb(u8, u8, u8),
}

/// Extended cell style definition referenced by an extended `GlyphRun::style`
/// (`style & (1 << 31) != 0`; low 31 bits are the 1-based id in the table).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CellStyle {
    pub fg: StyleColor,
    pub bg: StyleColor,
    /// Display attribute bits (see the terminal-model style flags).
    #[serde(default)]
    pub flags: u8,
}

/// Append-only slice of the per-session extended style table.
///
/// Entries are assigned stable 1-based ids: `entries[i]` has id
/// `start_id + i`. Snapshots carry the full table with `start_id == 1`;
/// deltas carry only newly interned entries. An empty `entries` list means no
/// table change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleTableUpdate {
    #[serde(default)]
    pub start_id: u32,
    #[serde(default)]
    pub entries: Vec<CellStyle>,
}

impl StyleTableUpdate {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LineDelta {
    pub row: u16,
    pub runs: Vec<GlyphRun>,
}

/// Terminal-emulated protocol modes tracked by the Core terminal model from
/// DECSET/DECRST (alacritty `TermMode`). Clients use these to encode input
/// (DECCKM arrows) and bracket pastes only when the application enabled
/// DECSET 2004.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalModes {
    /// DECSET 2004 bracketed paste currently enabled by the application.
    pub bracketed_paste: bool,
    /// DECCKM (`ESC [ ? 1 h`) application cursor keys enabled.
    pub application_cursor_keys: bool,
}

/// Increment of visible grid changes. Monotonic `seq` per session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminalDelta {
    pub session_id: String,
    pub seq: u64,
    pub revision: u64,
    pub lines: Vec<LineDelta>,
    pub cursor_row: u16,
    pub cursor_column: u16,
    /// Active terminal protocol modes after this delta.
    pub modes: TerminalModes,
    /// Newly interned extended styles referenced by this delta.
    #[serde(default, skip_serializing_if = "StyleTableUpdate::is_empty")]
    pub styles: StyleTableUpdate,
}

/// Full grid state, carrying the `seq` it represents so deltas can resume atomically.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminalSnapshot {
    pub session_id: String,
    pub seq: u64,
    pub revision: u64,
    pub cols: u16,
    pub rows: u16,
    pub lines: Vec<LineDelta>,
    pub cursor_row: u16,
    pub cursor_column: u16,
    /// Active terminal protocol modes at snapshot time.
    pub modes: TerminalModes,
    /// Full extended style table (`start_id == 1` when non-empty).
    #[serde(default, skip_serializing_if = "StyleTableUpdate::is_empty")]
    pub styles: StyleTableUpdate,
}

/// One paginated slice of a [`TerminalSnapshot`] (docs/02 §5.6 P0: snapshot
/// chunks avoid sending an unbounded grid in one frame). All slices of the same
/// snapshot share `seq`; the client stitches them back into one grid and only
/// applies deltas with `seq > snapshot.seq`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminalSnapshotSlice {
    pub session_id: String,
    pub seq: u64,
    pub revision: u64,
    pub cols: u16,
    pub rows: u16,
    /// First visible row included in `lines`.
    pub start_row: u16,
    pub total_rows: u16,
    pub lines: Vec<LineDelta>,
    pub cursor_row: u16,
    pub cursor_column: u16,
    /// Active terminal protocol modes for the snapshot (identical on every slice).
    pub modes: TerminalModes,
    /// Full extended style table on the first slice (`start_row == 0`); empty on
    /// later slices so the table is not repeated.
    #[serde(default, skip_serializing_if = "StyleTableUpdate::is_empty")]
    pub styles: StyleTableUpdate,
    /// True when this slice reaches `total_rows`.
    pub done: bool,
}

/// Scrollback history above the visible viewport. Rows are ordered oldest to
/// newest (`lines[0]` is the oldest retained history line). `styles` carries
/// the full extended style table (`start_id == 1`) so runs resolve on their own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TerminalHistory {
    pub session_id: String,
    /// Current terminal `seq` at capture time (matches a snapshot taken with no
    /// intervening output).
    pub seq: u64,
    pub revision: u64,
    pub cols: u16,
    /// History lines, oldest first. Row indexes are 0-based order indexes, not
    /// viewport coordinates.
    pub lines: Vec<LineDelta>,
    #[serde(default, skip_serializing_if = "StyleTableUpdate::is_empty")]
    pub styles: StyleTableUpdate,
    /// Total history lines retained in the terminal model before `max_lines`
    /// truncation.
    pub total_lines: usize,
    /// True when older lines were omitted to satisfy `max_lines`.
    pub truncated: bool,
}

/// Shared-memory data-plane segment allocated for one client-session
/// (docs/02 §5.6 optional acceleration; default disabled).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataPlaneInfo {
    pub session_id: String,
    /// Platform object name (Windows `Local\...` mapping) to open.
    pub segment_name: String,
    pub slot_count: u32,
    pub slot_size: u32,
    pub version: u32,
}

/// Aggregate performance counters exposed via `system.metrics` (docs/02 §5.6).
/// Never contains session contents or secrets.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreMetrics {
    #[serde(default)]
    pub frames_sent: u64,
    #[serde(default)]
    pub bytes_sent: u64,
    #[serde(default)]
    pub frames_received: u64,
    #[serde(default)]
    pub bytes_received: u64,
    #[serde(default)]
    pub serialize_nanos_total: u64,
    #[serde(default)]
    pub deserialize_nanos_total: u64,
    #[serde(default)]
    pub deltas_sent: u64,
    #[serde(default)]
    pub deltas_dropped: u64,
    #[serde(default)]
    pub deltas_coalesced: u64,
    #[serde(default)]
    pub resyncs: u64,
    #[serde(default)]
    pub snapshot_slices: u64,
    #[serde(default)]
    pub connected_clients: u64,
    /// Resident set size of the Core process, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rss_bytes: Option<u64>,
    /// Optional shared-memory data-plane frames/bytes and fallback count.
    #[serde(default)]
    pub shm_frames_sent: u64,
    #[serde(default)]
    pub shm_bytes_sent: u64,
    #[serde(default)]
    pub shm_fallbacks: u64,
    /// Active observe-only hook subscriptions (connections).
    #[serde(default)]
    pub hook_subscriptions: u64,
    /// Hook events queued to subscriber connections.
    #[serde(default)]
    pub hook_events_delivered: u64,
    /// Hook events dropped because a subscriber's bounded queue was full or the
    /// event chain exceeded the loop-prevention depth limit.
    #[serde(default)]
    pub hook_events_dropped: u64,
    /// Hook deliveries that could not be queued (subscriber gone/closed).
    #[serde(default)]
    pub hook_events_failed: u64,
}

/// MCP server lifecycle state (docs/06 §9). `Degraded` is reserved for the
/// aggregate view; individual servers use the other states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum McpState {
    Disabled,
    Starting,
    Connected,
    Degraded,
    Disconnected,
    Failed,
    Stopped,
}

/// Tool metadata cached from an MCP server's `tools/list` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpToolInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Tool input schema as returned by the server (JSON Schema object).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_schema: Option<serde_json::Value>,
}

/// One authenticated client currently seen by Core's embedded Streamable HTTP
/// MCP listener (`mcp.httpStatus`). Never contains tokens or request bodies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpHttpConnection {
    /// Stable opaque id (derived from client address/User-Agent).
    pub id: String,
    /// Remote peer address (IP:port as observed by the listener).
    pub remote_addr: String,
    /// User-Agent reported by the client, or empty when absent.
    #[serde(default)]
    pub user_agent: String,
    /// Seconds since this client was first seen.
    pub duration_seconds: u64,
    /// Seconds since this client's most recent request.
    pub idle_seconds: u64,
    /// Number of HTTP requests authenticated from this client.
    pub requests: u64,
}

/// Per-server MCP status reported by `mcp.httpStatus`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerStatus {
    pub id: String,
    /// `stdio` or `streamable-http`.
    pub transport: String,
    pub enabled: bool,
    pub state: McpState,
    pub connected: bool,
    #[serde(default)]
    pub tools: Vec<McpToolInfo>,
    /// Redacted error summary (never contains secret values).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Profile that declared this server (or referenced it by id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_profile: Option<String>,
    /// Active or configured bind address for Core's embedded Streamable HTTP
    /// listener (`mcp.httpStatus`; docs/06 §4). Absent for non-HTTP entries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind: Option<String>,
    /// Whether Core auto-starts this listener from `mcp_server.http.auto_start`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_start: Option<bool>,
    /// Active authenticated MCP clients (embedded HTTP listener only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connections: Vec<McpHttpConnection>,
}

/// Write-only secret value carried by a local IPC request (e.g. the WebDAV
/// sync password sent via `sync.setPassword`). Serializes transparently as a
/// JSON string so the wire format stays an ordinary string, but `Debug`
/// always redacts the value so it can never leak through logs/diagnostics.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretInput(String);

impl SecretInput {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Expose the plaintext only at the point of use (keychain write / auth).
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SecretInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

/// One conflict detected during a sync run: both local and remote versions
/// changed relative to the last synced base. Neither side is overwritten;
/// the user resolves the conflict manually and syncs again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncConflict {
    pub file: String,
    #[serde(default)]
    pub base_hash: Option<String>,
    pub local_hash: String,
    pub remote_hash: String,
}

/// Read-only configuration sync status (`sync.status` / `Event::SyncStatus`).
/// Never contains passwords, tokens or file contents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncStatus {
    #[serde(default)]
    pub enabled: bool,
    /// `folder` or `webdav`.
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub auto_sync: bool,
    /// `disabled` | `idle` | `syncing` | `ok` | `conflict` | `error`.
    #[serde(default)]
    pub phase: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_sync_unix_secs: Option<u64>,
    #[serde(default)]
    pub uploaded: u32,
    #[serde(default)]
    pub downloaded: u32,
    #[serde(default)]
    pub deleted_local: u32,
    #[serde(default)]
    pub deleted_remote: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<SyncConflict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    /// Whether the WebDAV password exists in the OS keychain (boolean only).
    #[serde(default)]
    pub password_configured: bool,
}

impl Default for SyncStatus {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: "folder".to_string(),
            auto_sync: true,
            phase: "disabled".to_string(),
            last_sync_unix_secs: None,
            uploaded: 0,
            downloaded: 0,
            deleted_local: 0,
            deleted_remote: 0,
            conflicts: Vec::new(),
            error_code: None,
            error_message: None,
            password_configured: false,
        }
    }
}

/// Plugin validation/runtime diagnostic surfaced by `plugin.list`/`plugin.status`
/// and CLI `plugin validate`. Never contains secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDiagnostic {
    /// `error` or `warning`.
    pub severity: String,
    /// Stable dot-separated code (e.g. `plugin.manifest.unknown_contribution`).
    pub code: String,
    pub message: String,
    /// Optional manifest JSON pointer / field path.
    #[serde(default)]
    pub path: String,
}

/// Declarative toolbar button declared by a plugin (docs/10 §6.4). Only data:
/// the GUI renders it and asks Core to invoke `action`; no plugin UI code runs
/// in-process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginToolbarItem {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// `session_toolbar_more` (default), `top_bar_menu` or `command_palette`.
    #[serde(default = "default_toolbar_location")]
    pub location: String,
    /// Declared action id to invoke when clicked.
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<String>,
}

fn default_toolbar_location() -> String {
    "session_toolbar_more".to_string()
}

/// Declarative plugin action metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginActionItem {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

fn default_status_bar_slot() -> String {
    STATUS_BAR_SLOT_RIGHT.to_string()
}

/// Declarative status-bar item (text/icon + optional action trigger).
///
/// Optional placement fields (`slot`, `order`, `kind`, `toggle`) default to
/// `slot: "right"`, `order: 0` when omitted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginStatusBarItem {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// `left` or `right` (default `right`).
    #[serde(default = "default_status_bar_slot")]
    pub slot: String,
    /// Ascending render order inside the slot (default `0`; ties break by id).
    #[serde(default)]
    pub order: i32,
    /// Optional semantic kind: `status`, `toggle` or `button`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// For `kind: toggle`: action-result `data` key carrying the toggled bool
    /// state (e.g. `recording` / `visible`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toggle: Option<String>,
}

/// One quick command contributed by a plugin command bar / manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginQuickCommandItem {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Per-command enabled state (default `true`; `false` = sleeping: kept in
    /// configuration but hidden from the bottom command bar chips).
    #[serde(default = "default_true")]
    pub enabled: bool,
}

/// Declarative command-bar contribution (pure data; GUI renders it and routes
/// in-process actions to its registered GUI plugin handler).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginCommandBarContribution {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    /// Whether the command input area is shown by default.
    #[serde(default = "default_true")]
    pub show_input: bool,
    /// Default quick commands (used when the plugin has no user data yet).
    #[serde(default)]
    pub quick_commands: Vec<PluginQuickCommandItem>,
    /// Optional data file name inside the plugin data directory
    /// (`rabby_paths::plugin_data_dir(plugin_id)`), e.g. `session_state.json`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_file: Option<String>,
}

fn default_true() -> bool {
    true
}

/// Declarative CLI command metadata exposed via `plugin.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginCliCommandItem {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
}

/// Declarative data contributions exposed to clients (no UI code execution).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginContributions {
    #[serde(default)]
    pub toolbar: Vec<PluginToolbarItem>,
    #[serde(default)]
    pub actions: Vec<PluginActionItem>,
    #[serde(default)]
    pub status_bar: Vec<PluginStatusBarItem>,
    #[serde(default)]
    pub quick_commands: Vec<String>,
    #[serde(default)]
    pub profiles: Vec<String>,
    #[serde(default)]
    pub themes: Vec<String>,
    #[serde(default)]
    pub icons: Vec<String>,
    /// Command-bar contribution (`contributes.command_bar`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_bar: Option<PluginCommandBarContribution>,
    /// CLI command metadata (`contributes.cli_commands`).
    #[serde(default)]
    pub cli_commands: Vec<PluginCliCommandItem>,
}

/// Plugin lifecycle state shown by `plugin.list` / `plugin.status`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginRuntimeState {
    #[default]
    Disabled,
    Stopped,
    Starting,
    Running,
    Restarting,
    Failed,
    Invalid,
}

/// One plugin audit summary entry. Only operation/outcome metadata is recorded
/// (never terminal payloads, secrets or command arguments).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginAuditEntry {
    pub at_ms: u64,
    pub plugin_id: String,
    pub operation: String,
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Plugin status/info returned by `plugin.list` and `plugin.status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginStatus {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub manifest_digest: String,
    /// Plugin build kind (`external` or `wasm`).
    #[serde(default)]
    pub kind: PluginKind,
    /// Target registries that host this plugin (`core`/`gui`/`cli`).
    #[serde(default)]
    pub targets: Vec<PluginTarget>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub valid: bool,
    #[serde(default)]
    pub state: PluginRuntimeState,
    #[serde(default)]
    pub declared_operations: Vec<String>,
    #[serde(default)]
    pub declared_events: Vec<String>,
    #[serde(default)]
    pub granted_operations: Vec<String>,
    #[serde(default)]
    pub granted_events: Vec<String>,
    #[serde(default)]
    pub effective_operations: Vec<String>,
    #[serde(default)]
    pub effective_events: Vec<String>,
    #[serde(default)]
    pub diagnostics: Vec<PluginDiagnostic>,
    #[serde(default)]
    pub contributions: PluginContributions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default)]
    pub restart_count: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audit: Vec<PluginAuditEntry>,
}

/// Result of `plugin.action`: declarative action invocation dispatched to the
/// plugin process with a bounded timeout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginActionResult {
    pub plugin_id: String,
    pub action_id: String,
    pub request_id: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default)]
    pub elapsed_ms: u64,
    /// Optional structured action result data (e.g. `{"recording": true}` or
    /// `{"visible": false}`); defaults to `None` when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

/// Result of the bounded read-only `session.read` request (docs/10 §6.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionReadResult {
    pub session_id: String,
    /// Snapshot sequence the read was taken at.
    #[serde(default)]
    pub seq: u64,
    pub text: String,
    /// Number of lines returned after tail/filter/byte limits.
    pub line_count: u32,
    /// UTF-8 byte length of `text`.
    pub byte_len: u32,
    /// True when lines/bytes were trimmed by the requested/hard limits.
    #[serde(default)]
    pub truncated: bool,
}

/// Hook event envelope pushed to plugin/SDK subscriptions (docs/10 §5, §7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookEvent {
    pub id: String,
    /// Monotonic sequence per subscriber connection (gaps allowed when dropped).
    pub seq: u64,
    /// Dot-separated event name, e.g. `session.state_changed`.
    pub name: String,
    pub version: u32,
    pub emitted_at_ms: u64,
    /// Origin plugin id when the event was triggered by a plugin operation.
    #[serde(default)]
    pub plugin_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub profile_id: Option<String>,
    #[serde(default)]
    pub data: serde_json::Value,
}

/// One remote file/directory entry returned by `sftp.list` (docs/15 §4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpFileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    /// Unix epoch seconds.
    pub modified: u32,
    /// Permission bits (POSIX low 12 bits).
    pub mode: u32,
    /// POSIX-style mode string, e.g. `drwxr-xr-x`.
    pub mode_string: String,
}

/// Direction of an SFTP transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SftpTransferDirection {
    Upload,
    Download,
}

/// Lifecycle state of an SFTP transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SftpTransferState {
    Running,
    Done,
    Cancelled,
    Error,
}

/// Transfer progress / final state (never carries secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpTransferInfo {
    pub transfer_id: String,
    pub session_id: String,
    pub direction: SftpTransferDirection,
    pub source: String,
    pub target: String,
    pub transferred: u64,
    pub total: u64,
    pub state: SftpTransferState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
}

/// A remote entry downloaded into a local staging path for outbound drag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpStagedPath {
    pub remote_path: String,
    pub local_path: String,
    pub is_dir: bool,
}

/// Client -> Core requests.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "camelCase")]
pub enum Request {
    /// Single strict handshake: the client reports its name, source and target
    /// protocol version; Core validates `protocol_version` (returning
    /// `unsupported_protocol_version` on mismatch) and advertises runtime
    /// capabilities.
    SystemHello {
        client_name: String,
        client_source: ClientSource,
        protocol_version: u32,
    },
    SystemStatus,
    /// Request a graceful Core daemon shutdown. Core responds `Ok`, stops the
    /// embedded MCP HTTP listener, persists the restore snapshot, terminates
    /// sessions/logs, broadcasts `Event::CoreShutdown`, releases the IPC
    /// socket and exits. Ordinary IPC disconnects never trigger shutdown.
    SystemShutdown,

    ProfileList,
    ProfileRead { id: String },
    ProfileValidate { id: String },
    ProfileSave { id: String, expected_revision: u64, content: String },
    /// Create a brand-new user configuration file (never overwrites).
    ProfileCreate { id: String, content: String },
    /// Validate and import a Profile YAML into the user Profile directory.
    ProfileImport {
        /// Original file path/name used for extension checks and diagnostics.
        file_name: String,
        content: String,
        /// Optional id override (`--id`); comments are preserved on rewrite.
        #[serde(default)]
        id: Option<String>,
        /// Overwrite an existing user Profile with the same id.
        #[serde(default)]
        force: bool,
    },
    /// Delete a user configuration file (built-in/auto are read-only).
    ProfileDelete { id: String },
    ProfileWatch,

    /// Open a session from a Profile (default: the new session becomes the
    /// focused session). `background: true` opens it without changing the
    /// focused session or asking GUI clients to activate a tab.
    SessionOpen {
        profile_id: String,
        #[serde(default, skip_serializing_if = "is_false")]
        background: bool,
    },
    /// Open a local terminal in an existing directory (Shell integration).
    /// Core selects the configured default terminal when it is a local shell,
    /// otherwise falls back to a detected local CMD/PowerShell profile.
    SessionOpenDirectory { directory: String },
    SessionList,
    SessionClose { session_id: String },
    /// Set or query the focused (active) session. `Some(id)` validates the
    /// session exists and makes it Core's active session; `None` only queries.
    SessionFocus {
        #[serde(default)]
        session_id: Option<String>,
    },
    /// Raw input bytes (base64-encoded string) written into a session's input stream.
    /// Shared single entry point for GUI keyboard, CLI, and MCP/Agent.
    SessionInput {
        session_id: String,
        target: Target,
        data_base64: String,
        source: ClientSource,
    },
    SessionResize {
        session_id: String,
        cols: u16,
        rows: u16,
        pixel_width: u16,
        pixel_height: u16,
    },
    SessionSubscribe { session_id: String, last_seq: u64 },
    SessionSnapshot { session_id: String },
    /// Scrollback history above the visible viewport (docs/02 §6 restore).
    /// `max_lines: 0` requests the actor's full configured scrollback (capped
    /// by the terminal model's memory budget). Visible viewport rows are still
    /// delivered by `session.snapshot`, so clients combine both without gaps.
    SessionHistory {
        session_id: String,
        #[serde(default, skip_serializing_if = "is_zero_u32")]
        max_lines: u32,
    },
    /// Reconnect a session's transport in place, keeping the same session id,
    /// terminal model and scrollback history. Supported for local PTY, SSH,
    /// WSL, Serial and Telnet sessions; repeated calls while reconnecting are
    /// coalesced.
    SessionReconnect { session_id: String },
    /// Query per-session input/output/control counters.
    SessionStats { session_id: String },
    /// Query (`enabled: None`) or toggle live session-log recording.
    SessionLogging {
        session_id: String,
        #[serde(default)]
        enabled: Option<bool>,
    },
    /// Paginated visible-grid snapshot slice (P0: chunked snapshots).
    SessionSnapshotSlice {
        session_id: String,
        #[serde(default)]
        start_row: u16,
        #[serde(default)]
        max_rows: u16,
    },
    /// Declare which sessions are visible/active for delta push filtering.
    /// Core only pushes deltas for sessions declared here.
    SessionSetVisible { session_ids: Vec<String> },
    /// Aggregate transport/performance counters (never session contents).
    SystemMetrics,
    /// Opt-in attach to the optional shared-memory data plane for a session.
    DataPlaneAttach { session_id: String },
    /// Detach from the shared-memory data plane and resume JSON deltas.
    DataPlaneDetach { session_id: String },

    /// Expand a Profile quick command template and write the result to a session.
    /// Primary automation entry point for Agents.
    CommandRun {
        profile_id: String,
        command_id: String,
        args: std::collections::BTreeMap<String, String>,
        target: Target,
        source: ClientSource,
    },

    /// Read-only status of Core's embedded Streamable HTTP MCP listener
    /// (docs/06 §4.4). Returns `Response::McpHttpStatus` with one entry.
    McpHttpStatus,
    /// Operate Core's embedded Streamable HTTP MCP listener: `action` is
    /// `start`, `stop` or `restart`. Returns the updated `Response::McpHttpStatus`.
    McpHttpControl {
        action: String,
    },

    /// Read Core-managed configuration sync status (user Profile YAML sync).
    SyncStatus,
    /// Trigger a bidirectional configuration sync immediately. Returns the
    /// updated `Response::SyncStatus` (also broadcast via `Event::SyncStatus`).
    SyncRun,
    /// Store the WebDAV sync password in the OS keychain (never persisted in
    /// global.yaml, logs or responses) and mark `password_secret` configured.
    SyncSetPassword {
        password: SecretInput,
    },

    /// Plugin identity handshake on a `ClientSource::Plugin` connection
    /// (docs/10 §6.2): validates the discovered manifest digest / api_version
    /// and binds this connection to the plugin for permission checks + audit.
    PluginHello {
        plugin_id: String,
        manifest_digest: String,
        sdk_version: String,
        api_version: String,
    },
    /// List discovered plugins with validation, grants, runtime state and
    /// declarative contributions.
    PluginList,
    /// Query one plugin's status.
    PluginStatus { plugin_id: String },
    /// Invoke a declared plugin action (GUI toolbar / command palette / CLI).
    /// Core dispatches an `action` event to the plugin process with a bounded
    /// timeout; plugin failures never affect Core or terminal sessions.
    PluginAction {
        plugin_id: String,
        action_id: String,
        #[serde(default)]
        session_id: Option<String>,
        #[serde(default)]
        args: std::collections::BTreeMap<String, String>,
    },
    /// Bounded read-only terminal tail read (docs/10 §6.4). Hard caps:
    /// `SESSION_READ_MAX_LINES` / `SESSION_READ_MAX_BYTES`.
    SessionRead {
        session_id: String,
        #[serde(default)]
        max_lines: Option<u32>,
        #[serde(default)]
        max_bytes: Option<u32>,
        #[serde(default)]
        filter: Option<String>,
    },
    /// Subscribe this connection to observe-only hook events. Plugin
    /// connections are permission-checked against `permissions.events`.
    HooksSubscribe {
        #[serde(default)]
        events: Vec<String>,
        #[serde(default)]
        session_id: Option<String>,
        #[serde(default)]
        profile_id: Option<String>,
    },
    /// Remove the hook subscription for this connection.
    HooksUnsubscribe,

    // ---- SFTP file panel (SSH sessions only; docs/15) ----
    /// Open (or lazily establish) the SFTP subsystem for an SSH session and
    /// return the initial directory listing (realpath(".")).
    SftpOpen { session_id: String },
    /// Close the session's SFTP connection and cancel all its transfers.
    SftpClose { session_id: String },
    /// List a remote directory.
    SftpList { session_id: String, path: String },
    /// Create a remote directory.
    SftpMkdir { session_id: String, path: String },
    /// Rename a remote file or directory. `overwrite: false` rejects when target exists.
    SftpRename {
        session_id: String,
        from: String,
        to: String,
        #[serde(default)]
        overwrite: bool,
    },
    /// Delete a remote file or directory (`recursive` required for non-empty dirs).
    SftpDelete {
        session_id: String,
        path: String,
        #[serde(default)]
        recursive: bool,
    },
    /// Upload local files/directories (recursive) into a remote directory.
    SftpUpload {
        session_id: String,
        local_paths: Vec<String>,
        remote_dir: String,
        #[serde(default)]
        overwrite: bool,
    },
    /// Download remote files/directories (recursive) into a local directory.
    SftpDownload {
        session_id: String,
        remote_paths: Vec<String>,
        local_dir: String,
        #[serde(default)]
        overwrite: bool,
    },
    /// Stage remote entries into a local cache directory for outbound drag.
    SftpStageDownload {
        session_id: String,
        remote_paths: Vec<String>,
    },
    /// Cancel a running transfer and clean up partial/temporary files.
    SftpCancel {
        session_id: String,
        transfer_id: String,
    },
    /// Query currently active transfers for a session.
    SftpTransfers { session_id: String },

    // ---- SCP file copy (SSH sessions only; docs/15) ----
    /// Copy local files/directories to a remote path using the SCP v1 protocol.
    /// `remote_target` is a POSIX path passed to the remote `scp -t` binary.
    ScpUpload {
        session_id: String,
        local_paths: Vec<String>,
        remote_target: String,
        #[serde(default)]
        recursive: bool,
        #[serde(default)]
        preserve_times: bool,
    },
    /// Copy remote files/directories into a local directory using SCP v1.
    ScpDownload {
        session_id: String,
        remote_paths: Vec<String>,
        local_target: String,
        #[serde(default)]
        recursive: bool,
    },
}

/// Core -> Client responses.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "result", content = "data", rename_all = "camelCase")]
pub enum Response {
    Ok,
    Error {
        code: String,
        message: String,
        /// Optional structured error details (e.g. SSH host-key confirmation
        /// fields). Never contains secrets.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        details: Option<serde_json::Value>,
    },
    Hello { protocol_version: u32, capabilities: Vec<String> },
    Status { version: String, uptime_seconds: u64, session_count: usize },
    Profiles(Vec<ProfileSummary>),
    Profile(ProfileDocument),
    Diagnostics(Vec<Diagnostic>),
    Saved { revision: u64 },
    ProfileImport(ProfileImportResult),
    Session(SessionInfo),
    Sessions(Vec<SessionInfo>),
    /// Result of `Request::SessionFocus`: the focused id plus its session
    /// info when the session still exists.
    SessionFocus {
        focused: bool,
        session_id: Option<String>,
        session: Option<SessionInfo>,
    },
    /// Result of `Request::SessionReconnect`: the reconnect attempt was
    /// accepted (or the session was already connected/reconnecting).
    SessionReconnect {
        accepted: bool,
        session: SessionInfo,
    },
    /// Result of `Request::SessionStats`.
    SessionStats {
        session_id: String,
        stats: SessionStats,
    },
    /// Result of `Request::SessionLogging`: current live recording state.
    SessionLogging {
        session_id: String,
        recording: bool,
    },
    Delta(TerminalDelta),
    Snapshot(TerminalSnapshot),
    SnapshotSlice(TerminalSnapshotSlice),
    /// Result of `Request::SessionHistory`.
    History(TerminalHistory),
    Metrics(CoreMetrics),
    /// Result of `Request::McpHttpStatus` / `Request::McpHttpControl` (docs/06 §9).
    McpHttpStatus { servers: Vec<McpServerStatus> },
    /// Result of `Request::SyncStatus` / `Request::SyncRun`.
    SyncStatus(SyncStatus),
    /// Result of `Request::DataPlaneAttach`.
    DataPlane(DataPlaneInfo),
    /// Result of `Request::PluginHello`: granted effective permissions.
    PluginHello {
        plugin_id: String,
        manifest_digest: String,
        api_version: String,
        granted_operations: Vec<String>,
        granted_events: Vec<String>,
    },
    /// Result of `Request::PluginList`.
    PluginList { plugins: Vec<PluginStatus> },
    /// Result of `Request::PluginStatus`.
    PluginStatus(PluginStatus),
    /// Result of `Request::PluginAction`.
    PluginAction(PluginActionResult),
    /// Result of `Request::SessionRead`.
    SessionRead(SessionReadResult),
    /// Result of `Request::HooksSubscribe`.
    HooksSubscribed { events: Vec<String> },
    /// Result of `Request::SftpOpen` / `Request::SftpList`.
    SftpListed {
        session_id: String,
        path: String,
        files: Vec<SftpFileEntry>,
    },
    /// Result of `Request::SftpUpload` / `Request::SftpDownload`.
    SftpTransfer { transfer: SftpTransferInfo },
    /// Result of `Request::SftpStageDownload`.
    SftpStaged { entries: Vec<SftpStagedPath> },
    /// Result of `Request::SftpTransfers`.
    SftpTransfers { transfers: Vec<SftpTransferInfo> },
}

/// Core -> Client asynchronous events.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "camelCase")]
pub enum Event {
    ProfileChanged { id: String, revision: u64 },
    ProfileDiagnostics { id: String, diagnostics: Vec<Diagnostic> },
    SessionCreated(SessionInfo),
    SessionStateChanged { session_id: String, state: SessionState },
    TerminalDelta(TerminalDelta),
    /// Sent when a client's bounded delta queue overflowed and intermediate
    /// deltas were dropped. The client must request `session.snapshot` to
    /// resync; `latest_seq` is the newest delta sequence known at drop time.
    TerminalResync { session_id: String, latest_seq: u64 },
    TerminalTitleChanged { session_id: String, title: String },
    TerminalBell { session_id: String },
    /// Tiny control notification: a `TerminalDelta` with `seq` was published
    /// into the attached shared-memory data-plane segment (payload not in JSON).
    TerminalDeltaShm { session_id: String, seq: u64 },
    /// Observe-only hook event delivered to a subscribed connection (docs/10 §7).
    HookEvent(HookEvent),
    /// Configuration sync status changed (never contains secrets).
    SyncStatus(SyncStatus),
    /// Throttled progress or final state of an SFTP transfer (docs/15 §5).
    SftpTransferProgress(SftpTransferInfo),
    CoreShutdown,
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

/// A framed message on the wire (one JSON object per length-prefixed frame).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Message {
    Request { id: u64, body: Request },
    Response { id: u64, body: Response },
    Event(Event),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_request() {
        let req = Request::SessionInput {
            session_id: "s1".into(),
            target: Target::Active,
            data_base64: "ZWNobyBoaQ==".into(),
            source: ClientSource::Mcp,
        };
        let msg = Message::Request { id: 1, body: req };
        let json = serde_json::to_string(&msg).unwrap();
        let back: Message = serde_json::from_str(&json).unwrap();
        match back {
            Message::Request { id, body: Request::SessionInput { source, .. } } => {
                assert_eq!(id, 1);
                assert_eq!(source, ClientSource::Mcp);
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn new_perf_p0_messages_roundtrip() {
        let slice = Response::SnapshotSlice(TerminalSnapshotSlice {
            session_id: "s1".into(),
            seq: 9,
            revision: 2,
            cols: 80,
            rows: 24,
            start_row: 8,
            total_rows: 24,
            lines: vec![LineDelta { row: 8, runs: vec![GlyphRun { column: 0, text: "x".into(), style: 0 }] }],
            cursor_row: 2,
            cursor_column: 3,
            modes: TerminalModes::default(),
            styles: StyleTableUpdate::default(),
            done: false,
        });
        let back: Response = serde_json::from_str(&serde_json::to_string(&slice).unwrap()).unwrap();
        match back {
            Response::SnapshotSlice(s) => {
                assert_eq!(s.start_row, 8);
                assert_eq!(s.total_rows, 24);
                assert!(!s.done);
            }
            other => panic!("unexpected: {other:?}"),
        }

        let metrics = Response::Metrics(CoreMetrics {
            frames_sent: 10,
            bytes_sent: 2048,
            deltas_sent: 4,
            deltas_dropped: 2,
            resyncs: 1,
            rss_bytes: Some(1024),
            ..Default::default()
        });
        let json = serde_json::to_string(&metrics).unwrap();
        assert!(json.contains(r#""result":"metrics""#));
        let back: Response = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_value(&back).unwrap(), serde_json::to_value(&metrics).unwrap());

        let resync = Event::TerminalResync { session_id: "s1".into(), latest_seq: 42 };
        let json = serde_json::to_string(&resync).unwrap();
        assert!(json.contains(r#""event":"terminalResync""#));
        let back: Event = serde_json::from_str(&json).unwrap();
        assert!(matches!(back, Event::TerminalResync { session_id, latest_seq } if session_id == "s1" && latest_seq == 42));

        for req in [
            Request::SessionSetVisible { session_ids: vec!["s1".into()] },
            Request::SessionSnapshotSlice {
                session_id: "s1".into(),
                start_row: 2,
                max_rows: 8,
            },
            Request::SystemMetrics,
            Request::SessionFocus { session_id: Some("s1".into()) },
            Request::SessionFocus { session_id: None },
        ] {
            let json = serde_json::to_string(&req).unwrap();
            let back: Request = serde_json::from_str(&json).unwrap();
            assert_eq!(serde_json::to_value(&back).unwrap(), serde_json::to_value(&req).unwrap());
        }
        // Omitted pagination fields default to the first/full page.
        let parsed: Request = serde_json::from_str(
            r#"{"method":"sessionSnapshotSlice","params":{"session_id":"s1"}}"#,
        )
        .unwrap();
        assert!(matches!(parsed, Request::SessionSnapshotSlice { start_row: 0, max_rows: 0, .. }));

        let focus = Response::SessionFocus {
            focused: true,
            session_id: Some("s1".into()),
            session: Some(SessionInfo {
                id: "s1".into(),
                profile_id: "p".into(),
                state: SessionState::Connected,
                connection_type: ConnectionType::Local,
                profile_revision: 1,
                recording: false,
            }),
        };
        let json = serde_json::to_string(&focus).unwrap();
        assert!(json.contains(r#""result":"sessionFocus""#), "{json}");
        let back: Response = serde_json::from_str(&json).unwrap();
        match back {
            Response::SessionFocus { focused, session_id, session } => {
                assert!(focused);
                assert_eq!(session_id.as_deref(), Some("s1"));
                assert_eq!(session.as_ref().map(|s| s.id.as_str()), Some("s1"));
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn data_plane_messages_roundtrip_and_session_open_background() {
        let info = DataPlaneInfo {
            session_id: "s1".into(),
            segment_name: "Local\\rabby-shm-1-2-3".into(),
            slot_count: 32,
            slot_size: 65536,
            version: 1,
        };
        let resp = Response::DataPlane(info.clone());
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains(r#""result":"dataPlane""#));
        let back: Response = serde_json::from_str(&json).unwrap();
        assert!(matches!(back, Response::DataPlane(x) if x.segment_name == info.segment_name));

        for req in [
            Request::DataPlaneAttach { session_id: "s1".into() },
            Request::DataPlaneDetach { session_id: "s1".into() },
        ] {
            let json = serde_json::to_string(&req).unwrap();
            let back: Request = serde_json::from_str(&json).unwrap();
            assert_eq!(serde_json::to_value(&back).unwrap(), serde_json::to_value(&req).unwrap());
        }

        let notify = Event::TerminalDeltaShm { session_id: "s1".into(), seq: 9 };
        let json = serde_json::to_string(&notify).unwrap();
        assert!(json.contains(r#""event":"terminalDeltaShm""#));
        let back: Event = serde_json::from_str(&json).unwrap();
        assert!(matches!(back, Event::TerminalDeltaShm { session_id, seq } if session_id == "s1" && seq == 9));

        let bg: Request = serde_json::from_str(
            r#"{"method":"sessionOpen","params":{"profile_id":"p","background":true}}"#,
        )
        .unwrap();
        assert!(matches!(bg, Request::SessionOpen { background: true, .. }));
        assert_eq!(
            serde_json::to_value(&bg).unwrap()["params"]["background"],
            serde_json::json!(true)
        );

        // Optional CoreMetrics counters default to 0 when omitted.
        let metrics: CoreMetrics = serde_json::from_str(r#"{"frames_sent":1}"#).unwrap();
        assert_eq!(metrics.shm_frames_sent, 0);
        assert_eq!(metrics.shm_fallbacks, 0);
    }

    #[test]
    fn roundtrip_delta() {
        let d = TerminalDelta {
            session_id: "s1".into(),
            seq: 42,
            revision: 7,
            lines: vec![LineDelta {
                row: 0,
                runs: vec![GlyphRun { column: 0, text: "hello".into(), style: 1 }],
            }],
            cursor_row: 0,
            cursor_column: 5,
            modes: TerminalModes::default(),
            styles: StyleTableUpdate::default(),
        };
        let json = serde_json::to_string(&Event::TerminalDelta(d)).unwrap();
        let back: Event = serde_json::from_str(&json).unwrap();
        assert!(matches!(back, Event::TerminalDelta(x) if x.seq == 42));
    }

    #[test]
    fn terminal_payloads_without_styles_use_defaults() {
        let plain_delta = r#"{
            "event": "terminalDelta",
            "data": {
                "session_id": "s1",
                "seq": 3,
                "revision": 1,
                "lines": [],
                "cursor_row": 0,
                "cursor_column": 0,
                "modes": { "bracketed_paste": false, "application_cursor_keys": false }
            }
        }"#;
        let parsed: Event = serde_json::from_str(plain_delta).unwrap();
        match parsed {
            Event::TerminalDelta(d) => assert!(d.styles.is_empty()),
            other => panic!("unexpected: {other:?}"),
        }

        let plain_snapshot = r#"{
            "session_id": "s1",
            "seq": 4,
            "revision": 1,
            "cols": 80,
            "rows": 24,
            "lines": [],
            "cursor_row": 0,
            "cursor_column": 0,
            "modes": { "bracketed_paste": false, "application_cursor_keys": false }
        }"#;
        let snapshot: TerminalSnapshot = serde_json::from_str(plain_snapshot).unwrap();
        assert!(snapshot.styles.is_empty());
    }

    #[test]
    fn style_table_update_roundtrips_extended_colors() {
        let snap = TerminalSnapshot {
            session_id: "s1".into(),
            seq: 9,
            revision: 1,
            cols: 10,
            rows: 2,
            lines: vec![],
            cursor_row: 0,
            cursor_column: 0,
            modes: TerminalModes::default(),
            styles: StyleTableUpdate {
                start_id: 1,
                entries: vec![
                    CellStyle {
                        fg: StyleColor::Rgb(1, 2, 3),
                        bg: StyleColor::Indexed(200),
                        flags: 3,
                    },
                    CellStyle {
                        fg: StyleColor::Ansi(2),
                        bg: StyleColor::Default,
                        flags: 0,
                    },
                ],
            },
        };
        let json = serde_json::to_string(&snap).unwrap();
        let back: TerminalSnapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(back.styles, snap.styles);
    }

    #[test]
    fn mcp_http_status_response_roundtrips() {
        let status = Response::McpHttpStatus {
            servers: vec![
                McpServerStatus {
                    id: "filesystem".into(),
                    transport: "stdio".into(),
                    enabled: true,
                    state: McpState::Connected,
                    connected: true,
                    tools: vec![McpToolInfo {
                        name: "read_file".into(),
                        description: Some("Read a file".into()),
                        input_schema: Some(serde_json::json!({"type": "object"})),
                    }],
                    error: None,
                    source_profile: Some("mcp-work".into()),
                    bind: None,
                    auto_start: None,
                    connections: vec![],
                },
                McpServerStatus {
                    id: "docs".into(),
                    transport: "streamable-http".into(),
                    enabled: true,
                    state: McpState::Failed,
                    connected: false,
                    tools: vec![],
                    error: Some("mcp_secret_missing: secret://mcp/docs/token".into()),
                    source_profile: None,
                    bind: Some("127.0.0.1:8787".into()),
                    auto_start: Some(true),
                    connections: vec![],
                },
            ],
        };
        let text = serde_json::to_string(&status).unwrap();
        let back: Response = serde_json::from_str(&text).unwrap();
        match back {
            Response::McpHttpStatus { servers } => {
                assert_eq!(servers.len(), 2);
                assert_eq!(servers[0].state, McpState::Connected);
                assert!(servers[0].connected);
                assert_eq!(servers[0].tools[0].name, "read_file");
                assert_eq!(servers[1].state, McpState::Failed);
                assert!(!servers[1].connected);
                assert_eq!(servers[1].error.as_deref(), Some("mcp_secret_missing: secret://mcp/docs/token"));
            }
            other => panic!("unexpected: {other:?}"),
        }
    }
    #[test]
    fn mcp_state_and_tool_info_serde_roundtrip() {
        for (state, wire) in [
            (McpState::Disabled, "disabled"),
            (McpState::Starting, "starting"),
            (McpState::Connected, "connected"),
            (McpState::Degraded, "degraded"),
            (McpState::Disconnected, "disconnected"),
            (McpState::Failed, "failed"),
            (McpState::Stopped, "stopped"),
        ] {
            assert_eq!(serde_json::to_value(state).unwrap(), serde_json::Value::String(wire.into()));
            let back: McpState = serde_json::from_value(serde_json::Value::String(wire.into())).unwrap();
            assert_eq!(back, state);
        }
        // Optional McpServerStatus fields have defaults when omitted.
        let minimal = r#"{"id":"s","transport":"stdio","enabled":true,"state":"stopped","connected":false}"#;
        let parsed: McpServerStatus = serde_json::from_str(minimal).unwrap();
        assert!(parsed.tools.is_empty());
        assert!(parsed.error.is_none());
        assert!(parsed.source_profile.is_none());

        let empty_profiles = r#"{"result":"profiles","data":[]}"#;
        let _: Response = serde_json::from_str(empty_profiles).unwrap();
    }

    #[test]
    fn reconnect_stats_and_logging_roundtrip() {
        let info = SessionInfo {
            id: "s1".into(),
            profile_id: "p".into(),
            state: SessionState::Reconnecting,
            connection_type: ConnectionType::Local,
            profile_revision: 2,
            recording: true,
        };
        for req in [
            Request::SessionReconnect { session_id: "s1".into() },
            Request::SessionStats { session_id: "s1".into() },
            Request::SessionLogging { session_id: "s1".into(), enabled: Some(true) },
            Request::SessionLogging { session_id: "s1".into(), enabled: None },
        ] {
            let json = serde_json::to_string(&req).unwrap();
            let back: Request = serde_json::from_str(&json).unwrap();
            assert_eq!(serde_json::to_value(&back).unwrap(), serde_json::to_value(&req).unwrap());
        }
        let defaults: Request =
            serde_json::from_str(r#"{"method":"sessionLogging","params":{"session_id":"s1"}}"#).unwrap();
        assert!(matches!(defaults, Request::SessionLogging { enabled: None, .. }));

        let resp = Response::SessionReconnect { accepted: true, session: info.clone() };
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains(r#""result":"sessionReconnect""#), "{json}");
        let back: Response = serde_json::from_str(&json).unwrap();
        match back {
            Response::SessionReconnect { accepted, session } => {
                assert!(accepted);
                assert!(session.recording);
                assert_eq!(session.state, SessionState::Reconnecting);
            }
            other => panic!("unexpected: {other:?}"),
        }

        let stats = Response::SessionStats {
            session_id: "s1".into(),
            stats: SessionStats {
                input_bytes: 10,
                output_bytes: 20,
                control_events: 3,
                oob_events: 1,
                oob_bytes: 8,
            },
        };
        let json = serde_json::to_string(&stats).unwrap();
        assert!(json.contains(r#""result":"sessionStats""#), "{json}");
        let back: Response = serde_json::from_str(&json).unwrap();
        match back {
            Response::SessionStats { stats, .. } => {
                assert_eq!(stats.output_bytes, 20);
                assert_eq!(stats.oob_events, 1);
            }
            other => panic!("unexpected: {other:?}"),
        }

        let log = Response::SessionLogging { session_id: "s1".into(), recording: true };
        let json = serde_json::to_string(&log).unwrap();
        assert!(json.contains(r#""result":"sessionLogging""#), "{json}");
        let back: Response = serde_json::from_str(&json).unwrap();
        assert!(matches!(back, Response::SessionLogging { recording: true, .. }));

        // Optional `recording` field defaults to false.
        let minimal = r#"{"id":"s1","profile_id":"p","state":"Connected","connection_type":"local","profile_revision":1}"#;
        let parsed: SessionInfo = serde_json::from_str(minimal).unwrap();
        assert!(!parsed.recording);
    }

    #[test]
    fn session_history_request_and_response_roundtrip_with_defaults() {
        let req = Request::SessionHistory { session_id: "s1".into(), max_lines: 0 };
        let json = serde_json::to_string(&req).unwrap();
        assert!(json.contains(r#""method":"sessionHistory""#), "{json}");
        assert!(!json.contains("max_lines"), "zero max_lines is omitted: {json}");
        let back: Request = serde_json::from_str(&json).unwrap();
        assert!(matches!(back, Request::SessionHistory { max_lines: 0, .. }));

        let defaulted: Request =
            serde_json::from_str(r#"{"method":"sessionHistory","params":{"session_id":"s1"}}"#).unwrap();
        assert!(matches!(defaulted, Request::SessionHistory { max_lines: 0, .. }));

        let resp = Response::History(TerminalHistory {
            session_id: "s1".into(),
            seq: 4,
            revision: 1,
            cols: 80,
            lines: vec![LineDelta {
                row: 0,
                runs: vec![GlyphRun { column: 0, text: "hello".into(), style: 0 }],
            }],
            styles: StyleTableUpdate::default(),
            total_lines: 1,
            truncated: false,
        });
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains(r#""result":"history""#), "{json}");
        let back: Response = serde_json::from_str(&json).unwrap();
        match back {
            Response::History(h) => {
                assert_eq!(h.session_id, "s1");
                assert_eq!(h.lines.len(), 1);
                assert_eq!(h.lines[0].runs[0].text, "hello");
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn sdk_and_plugin_client_sources_use_lowercase_wire_names() {
        for (source, wire) in [
            (ClientSource::Gui, "gui"),
            (ClientSource::Cli, "cli"),
            (ClientSource::Mcp, "mcp"),
            (ClientSource::Sdk, "sdk"),
            (ClientSource::Plugin, "plugin"),
        ] {
            assert_eq!(serde_json::to_value(source).unwrap(), serde_json::Value::String(wire.into()));
            let back: ClientSource =
                serde_json::from_value(serde_json::Value::String(wire.into())).unwrap();
            assert_eq!(back, source);
        }

        // Source travels through input/command.run envelopes and survives
        // parsing when unknown extra fields are present.
        let input = Request::SessionInput {
            session_id: "s1".into(),
            target: Target::Session("s1".into()),
            data_base64: "ZWNobyBoaQ==".into(),
            source: ClientSource::Sdk,
        };
        let json = serde_json::to_string(&input).unwrap();
        assert!(json.contains(r#""source":"sdk""#), "{json}");
        let back: Request = serde_json::from_str(&json).unwrap();
        assert!(matches!(back, Request::SessionInput { source: ClientSource::Sdk, .. }));

        let cmd = Request::CommandRun {
            profile_id: "p".into(),
            command_id: "c".into(),
            args: Default::default(),
            target: Target::Active,
            source: ClientSource::Plugin,
        };
        let json = serde_json::to_string(&cmd).unwrap();
        assert!(json.contains(r#""source":"plugin""#), "{json}");
        let back: Request = serde_json::from_str(&json).unwrap();
        assert!(matches!(back, Request::CommandRun { source: ClientSource::Plugin, .. }));
    }

    #[test]
    fn system_hello_is_the_single_strict_handshake() {
        let hello = Request::SystemHello {
            client_name: "gui".into(),
            client_source: ClientSource::Gui,
            protocol_version: PROTOCOL_VERSION,
        };
        let json = serde_json::to_string(&hello).unwrap();
        assert!(json.contains(r#""method":"systemHello""#), "{json}");
        let back: Request = serde_json::from_str(&json).unwrap();
        assert!(matches!(
            back,
            Request::SystemHello {
                client_source: ClientSource::Gui,
                protocol_version: PROTOCOL_VERSION,
                ..
            }
        ));
        // protocol_version is mandatory; removed negotiate method is rejected.
        assert!(serde_json::from_str::<Request>(
            r#"{"method":"systemHello","params":{"client_name":"gui","client_source":"gui"}}"#
        )
        .is_err());
        assert!(serde_json::from_str::<Request>(
            r#"{"method":"systemNegotiate","params":{"client_name":"sdk","client_source":"sdk","protocol_version":1}}"#
        )
        .is_err());
    }

    #[test]
    fn unknown_methods_and_events_are_rejected() {
        assert!(serde_json::from_str::<Request>(
            r#"{"method":"mcpInvoke","params":{"server_id":"s","tool":"t","args_json":"{}"}}"#
        )
        .is_err());
        assert!(serde_json::from_str::<Request>(r#"{"method":"mcpStatus"}"#).is_err());
        assert!(serde_json::from_str::<Event>(
            r#"{"event":"futureEvent","data":{"x":1}}"#
        )
        .is_err());
        assert!(serde_json::from_str::<PluginKind>("\"builtin\"").is_err());
    }

    #[test]
    fn plugin_and_hook_messages_roundtrip_with_additive_defaults() {
        for (source, wire) in [
            (ClientSource::Gui, "gui"),
            (ClientSource::Cli, "cli"),
            (ClientSource::Mcp, "mcp"),
            (ClientSource::Sdk, "sdk"),
            (ClientSource::Plugin, "plugin"),
        ] {
            assert_eq!(serde_json::to_value(source).unwrap(), serde_json::json!(wire));
            let back: ClientSource = serde_json::from_value(serde_json::json!(wire)).unwrap();
            assert_eq!(back, source);
        }
        // Unknown source values are rejected (closed enum).
        assert!(serde_json::from_value::<ClientSource>(serde_json::json!("unknown")).is_err());

        let mut args = std::collections::BTreeMap::new();
        args.insert("k".to_string(), "v".to_string());
        let requests = vec![
            Request::PluginHello {
                plugin_id: "com.example.notifier".into(),
                manifest_digest: "abc".into(),
                sdk_version: "1.0.0".into(),
                api_version: "1".into(),
            },
            Request::PluginList,
            Request::PluginStatus { plugin_id: "com.example.notifier".into() },
            Request::PluginAction {
                plugin_id: "com.example.notifier".into(),
                action_id: "refresh".into(),
                session_id: Some("s1".into()),
                args,
            },
            Request::SessionRead {
                session_id: "s1".into(),
                max_lines: Some(10),
                max_bytes: Some(2048),
                filter: Some("error".into()),
            },
            Request::HooksSubscribe {
                events: vec!["session.opened".into()],
                session_id: None,
                profile_id: Some("dev".into()),
            },
            Request::HooksUnsubscribe,
        ];
        for req in requests {
            let json = serde_json::to_string(&req).unwrap();
            let back: Request = serde_json::from_str(&json).unwrap();
            assert_eq!(serde_json::to_value(&back).unwrap(), serde_json::to_value(&req).unwrap());
        }
        // Sparse session.read params use safe defaults.
        let sparse: Request = serde_json::from_str(
            r#"{"method":"sessionRead","params":{"session_id":"s1"}}"#,
        )
        .unwrap();
        assert!(matches!(
            sparse,
            Request::SessionRead { max_lines: None, max_bytes: None, filter: None, .. }
        ));
        let wire = serde_json::to_string(&Request::HooksSubscribe {
            events: vec![],
            session_id: None,
            profile_id: None,
        })
        .unwrap();
        assert!(wire.contains(r#""method":"hooksSubscribe""#), "{wire}");
        assert!(serde_json::to_string(&Request::PluginAction {
            plugin_id: "p".into(),
            action_id: "a".into(),
            session_id: None,
            args: Default::default(),
        })
        .unwrap()
        .contains(r#""method":"pluginAction""#));

        let status = PluginStatus {
            id: "com.example.notifier".into(),
            name: "Notifier".into(),
            version: "1.2.0".into(),
            description: Some("demo".into()),
            manifest_digest: "digest".into(),
            kind: PluginKind::Wasm,
            targets: vec![PluginTarget::Core],
            enabled: true,
            valid: true,
            state: PluginRuntimeState::Running,
            declared_operations: vec!["session.read".into()],
            declared_events: vec!["session.opened".into()],
            granted_operations: vec!["session.read".into()],
            granted_events: vec![],
            effective_operations: vec!["session.read".into()],
            effective_events: vec![],
            diagnostics: vec![PluginDiagnostic {
                severity: "warning".into(),
                code: "plugin.manifest.unknown_contribution".into(),
                message: "ignored".into(),
                path: "/contributes/x".into(),
            }],
            contributions: PluginContributions {
                toolbar: vec![PluginToolbarItem {
                    id: "refresh".into(),
                    label: "Refresh".into(),
                    icon: Some("refresh".into()),
                    location: "session_toolbar_more".into(),
                    action: "refresh".into(),
                    tooltip: None,
                }],
                actions: vec![PluginActionItem {
                    id: "refresh".into(),
                    label: Some("Refresh".into()),
                    description: None,
                }],
                ..Default::default()
            },
            last_error: None,
            restart_count: 1,
            audit: vec![PluginAuditEntry {
                at_ms: 1,
                plugin_id: "com.example.notifier".into(),
                operation: "session.read".into(),
                outcome: "ok".into(),
                detail: None,
            }],
        };
        let resp = Response::PluginList { plugins: vec![status.clone()] };
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains(r#""result":"pluginList""#), "{json}");
        let back: Response = serde_json::from_str(&json).unwrap();
        match back {
            Response::PluginList { plugins } => {
                assert_eq!(plugins.len(), 1);
                assert_eq!(plugins[0].state, PluginRuntimeState::Running);
                assert_eq!(plugins[0].contributions.toolbar[0].action, "refresh");
            }
            other => panic!("unexpected: {other:?}"),
        }
        // Optional status fields use defaults.
        let minimal = r#"{"id":"p","name":"P","version":"1.0.0"}"#;
        let parsed: PluginStatus = serde_json::from_str(minimal).unwrap();
        assert!(!parsed.enabled);
        assert_eq!(parsed.state, PluginRuntimeState::Disabled);
        assert!(parsed.diagnostics.is_empty());
        assert!(parsed.contributions.toolbar.is_empty());
        assert!(parsed.contributions.command_bar.is_none());
        assert!(parsed.contributions.cli_commands.is_empty());
        assert!(parsed.audit.is_empty());
        assert_eq!(parsed.kind, PluginKind::External);
        assert!(parsed.targets.is_empty());

        // Contribution fields round-trip; status_bar items
        // default slot/order/kind/toggle.
        let extended: Response = serde_json::from_str(
            r#"{"result":"pluginList","data":{"plugins":[{"id":"p","name":"P","version":"1.0.0","kind":"wasm","targets":["core"],"contributions":{"status_bar":[{"id":"rec","icon":"record","action":"toggle","slot":"right","order":40,"kind":"toggle","toggle":"recording"}],"command_bar":{"id":"command-bar","placeholder":"输入命令","show_input":true,"quick_commands":[{"id":"clear","name":"清屏","command":"clear"}],"data_file":"session_state.json"},"cli_commands":[{"id":"logs","about":"列出日志"}]}}]}}"#,
        )
        .unwrap();
        match extended {
            Response::PluginList { plugins } => {
                let p = &plugins[0];
                assert_eq!(p.kind, PluginKind::Wasm);
                assert_eq!(p.targets, vec![PluginTarget::Core]);
                assert_eq!(p.contributions.status_bar[0].slot, "right");
                assert_eq!(p.contributions.status_bar[0].order, 40);
                assert_eq!(p.contributions.status_bar[0].kind.as_deref(), Some("toggle"));
                assert_eq!(p.contributions.status_bar[0].toggle.as_deref(), Some("recording"));
                let cb = p.contributions.command_bar.as_ref().unwrap();
                assert!(cb.show_input);
                assert_eq!(cb.data_file.as_deref(), Some("session_state.json"));
                assert_eq!(cb.quick_commands[0].command, "clear");
                assert_eq!(p.contributions.cli_commands[0].id, "logs");
            }
            other => panic!("unexpected: {other:?}"),
        }
        let minimal_bar: PluginStatusBarItem = serde_json::from_str(
            r#"{"id":"item","text":"Hi","icon":"terminal","action":"greet"}"#,
        )
        .unwrap();
        assert_eq!(minimal_bar.slot, "right");
        assert_eq!(minimal_bar.order, 0);
        assert!(minimal_bar.kind.is_none() && minimal_bar.toggle.is_none());

        let action = Response::PluginAction(PluginActionResult {
            plugin_id: "com.example.notifier".into(),
            action_id: "refresh".into(),
            request_id: "act-1".into(),
            ok: true,
            message: Some("done".into()),
            elapsed_ms: 12,
            data: Some(serde_json::json!({"recording": true})),
        });
        let json = serde_json::to_string(&action).unwrap();
        assert!(json.contains(r#""result":"pluginAction""#), "{json}");
        assert!(json.contains(r#""data":{"recording":true}"#), "{json}");
        let _: Response = serde_json::from_str(&json).unwrap();
        let minimal_action: PluginActionResult = serde_json::from_str(
            r#"{"plugin_id":"p","action_id":"a","request_id":"r","ok":true,"elapsed_ms":1}"#,
        )
        .unwrap();
        assert!(minimal_action.data.is_none());

        let read = Response::SessionRead(SessionReadResult {
            session_id: "s1".into(),
            seq: 7,
            text: "line".into(),
            line_count: 1,
            byte_len: 4,
            truncated: false,
        });
        let json = serde_json::to_string(&read).unwrap();
        assert!(json.contains(r#""result":"sessionRead""#), "{json}");
        let _: Response = serde_json::from_str(&json).unwrap();

        let subscribed = Response::HooksSubscribed { events: vec!["session.opened".into()] };
        let json = serde_json::to_string(&subscribed).unwrap();
        assert!(json.contains(r#""result":"hooksSubscribed""#), "{json}");

        let hook = Event::HookEvent(HookEvent {
            id: "evt_1".into(),
            seq: 42,
            name: "session.state_changed".into(),
            version: HOOK_EVENT_VERSION,
            emitted_at_ms: 1760000000000,
            plugin_id: None,
            session_id: Some("s-1".into()),
            profile_id: Some("dev-server".into()),
            data: serde_json::json!({"state": "Disconnected"}),
        });
        let json = serde_json::to_string(&hook).unwrap();
        assert!(json.contains(r#""event":"hookEvent""#), "{json}");
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["data"]["name"], "session.state_changed");
        assert_eq!(value["data"]["version"], 1);
        assert_eq!(value["data"]["seq"], 42);
        let back: Event = serde_json::from_str(&json).unwrap();
        match back {
            Event::HookEvent(h) => {
                assert_eq!(h.seq, 42);
                assert_eq!(h.session_id.as_deref(), Some("s-1"));
                assert_eq!(h.profile_id.as_deref(), Some("dev-server"));
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn plugin_permission_helpers_enforce_curated_allowlist_and_ids() {
        assert!(is_known_plugin_operation("session.read"));
        assert!(is_known_plugin_operation("hooks.subscribe"));
        assert!(!is_known_plugin_operation("profile.read"));
        assert!(!is_known_plugin_operation("secret.resolve"));
        assert!(is_known_plugin_event("terminal.output"));
        assert!(is_known_plugin_event("session.state_changed"));
        assert!(!is_known_plugin_event("plugin.error"));
        for forbidden in [
            "secret.resolve",
            "keychain.read",
            "credential.get",
            "profile.secret",
            "mcp.token",
            "password.read",
        ] {
            assert!(is_plugin_forbidden_permission(forbidden), "{forbidden}");
        }
        assert!(!is_plugin_forbidden_permission("session.read"));

        assert!(is_valid_plugin_id("com.example.notifier"));
        assert!(is_valid_plugin_id("my-plugin_1"));
        assert!(!is_valid_plugin_id(""));
        assert!(!is_valid_plugin_id("Com.Example"));
        assert!(!is_valid_plugin_id("../escape"));
        assert!(!is_valid_plugin_id(&"a".repeat(129)));

        assert!(is_valid_contribution_id("refresh-btn"));
        assert!(!is_valid_contribution_id("-bad"));
        assert!(!is_valid_contribution_id("has space"));
        // Hard caps stay bounded.
        assert_eq!(SESSION_READ_MAX_LINES, 200);
        assert_eq!(SESSION_READ_MAX_BYTES, 64 * 1024);
        assert!(SESSION_READ_DEFAULT_LINES <= SESSION_READ_MAX_LINES);
        assert!(SESSION_READ_DEFAULT_BYTES <= SESSION_READ_MAX_BYTES);
    }

    #[test]
    fn sync_requests_redact_password_in_debug_and_serialize_status() {
        let secret = "hunter2-sync-secret";
        let request = Request::SyncSetPassword {
            password: SecretInput::new(secret),
        };
        let debug = format!("{request:?}");
        assert!(debug.contains("<redacted>"), "{debug}");
        assert!(!debug.contains(secret), "debug leaked password: {debug}");
        let wire = serde_json::to_string(&request).unwrap();
        assert!(wire.contains(r#""method":"syncSetPassword""#), "{wire}");
        assert!(wire.contains(secret), "wire must carry the password to Core");
        match serde_json::from_str::<Request>(&wire).unwrap() {
            Request::SyncSetPassword { password } => assert_eq!(password.expose(), secret),
            other => panic!("unexpected request: {other:?}"),
        }

        let status = SyncStatus {
            enabled: true,
            mode: "webdav".into(),
            auto_sync: false,
            phase: "conflict".into(),
            last_sync_unix_secs: Some(1_700_000_000),
            uploaded: 1,
            downloaded: 2,
            deleted_local: 3,
            deleted_remote: 4,
            conflicts: vec![SyncConflict {
                file: "work.yaml".into(),
                base_hash: Some("a".repeat(64)),
                local_hash: "b".repeat(64),
                remote_hash: "c".repeat(64),
            }],
            error_code: Some("sync_auth_failed".into()),
            error_message: Some("WebDAV authentication failed (HTTP 401)".into()),
            password_configured: true,
        };
        let wire = serde_json::to_string(&Event::SyncStatus(status.clone())).unwrap();
        assert!(wire.contains(r#""event":"syncStatus""#), "{wire}");
        assert!(!wire.contains(secret));
        match serde_json::from_str::<Event>(&wire).unwrap() {
            Event::SyncStatus(back) => assert_eq!(back, status),
            other => panic!("unexpected event: {other:?}"),
        }
    }
}
