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
pub const CAP_SESSION_CONNECT_PROGRESS: &str = "session.connect-progress";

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
    /// Immutable machine identifier (`s-<startup-epoch>-<counter>` for new
    /// sessions; restored sessions keep their persisted id). Always used for
    /// RPC addressing; never edited by users.
    pub id: String,
    pub profile_id: String,
    pub state: SessionState,
    pub connection_type: ConnectionType,
    pub profile_revision: u64,
    /// True when this session currently has a live session-log recorder.
    #[serde(default)]
    pub recording: bool,
    /// Resolved display name: explicit alias > Profile name > Profile id.
    /// OSC titles are observation-only events and never override it.
    /// Display names may repeat; addressing always uses `id`.
    #[serde(default)]
    pub display_name: String,
    /// Explicit per-session alias set via `session.rename` (None = automatic).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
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
    /// Scrollback lines retained by the terminal model above the visible
    /// viewport after this delta. Core is authoritative; clients use it for
    /// scrollbar sizing/position without fetching the full history.
    #[serde(default)]
    pub history_len: usize,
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
    /// Rolling-window IPC frame encode latency percentiles (microseconds).
    #[serde(default)]
    pub encode_p50_us: u64,
    #[serde(default)]
    pub encode_p95_us: u64,
    #[serde(default)]
    pub encode_p99_us: u64,
    /// Rolling-window IPC frame decode latency percentiles (microseconds).
    #[serde(default)]
    pub decode_p50_us: u64,
    #[serde(default)]
    pub decode_p95_us: u64,
    #[serde(default)]
    pub decode_p99_us: u64,
    /// Current / peak per-client bounded delta queue depth.
    #[serde(default)]
    pub outbox_delta_queue_depth: u64,
    #[serde(default)]
    pub outbox_delta_queue_max: u64,
    /// Shared-memory publish fallbacks decomposed by reason.
    #[serde(default)]
    pub shm_fallback_too_large: u64,
    #[serde(default)]
    pub shm_fallback_full: u64,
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

/// One recorded session log file below the resolved session log root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionLogFile {
    /// Path relative to the session log root, using `/` separators.
    pub name: String,
    pub bytes: u64,
    /// Last modified time in Unix milliseconds (`0` when unavailable).
    #[serde(default)]
    pub modified_ms: u64,
}

/// Result of `session.logs.list` (metadata only, never file contents).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionLogListResult {
    pub dir: String,
    pub exists: bool,
    pub files: Vec<SessionLogFile>,
    pub truncated: bool,
}

/// One normalized line of a session log file (1-based line number).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionLogLine {
    pub line: u32,
    pub text: String,
}

/// Result of `session.logs.read` (bounded, ANSI-normalized tail read).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionLogReadResult {
    pub file: String,
    pub lines: Vec<SessionLogLine>,
    pub text: String,
    pub line_count: u32,
    /// Total lines in the file (before tail truncation).
    pub total_lines: u32,
    pub truncated: bool,
}

/// One search match inside a recorded session log file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionLogMatch {
    pub file: String,
    pub line: u32,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<SessionLogLine>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<SessionLogLine>,
}

/// Result of `session.logs.search` (bounded substring search, newest files first).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionLogSearchResult {
    pub dir: String,
    pub query: String,
    pub matches: Vec<SessionLogMatch>,
    pub scanned_files: u32,
    pub scanned_bytes: u64,
    /// True when more matches exist beyond the returned page or a scan limit
    /// was reached.
    pub truncated: bool,
    /// Offset to pass to the next `session.logs.search` call when truncated by
    /// pagination.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<u32>,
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
    /// Lightweight optimistic-concurrency version check (`profile.revision`):
    /// returns the current revision without transferring Profile content.
    /// Used by MCP Server clients to invalidate cached parsed configuration.
    ProfileRevision { id: String },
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
    /// Set or clear the explicit per-session display alias. `Some(name)`
    /// sets a non-empty alias (trimmed, ≤128 chars, no control characters);
    /// `None` clears it so the name falls back to the OSC dynamic title /
    /// Profile name / Profile id resolution. Session addressing never changes.
    SessionRename {
        session_id: String,
        #[serde(default)]
        alias: Option<String>,
    },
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
    /// Clear a session's visible terminal viewport and retained scrollback
    /// (context-menu Clear) without writing input to the shell/transport.
    /// Emits a full-viewport delta with the cursor at the top-left.
    SessionClear { session_id: String },
    /// Query per-session input/output/control counters.
    SessionStats { session_id: String },
    /// Query (`enabled: None`) or toggle live session-log recording.
    SessionLogging {
        session_id: String,
        #[serde(default)]
        enabled: Option<bool>,
    },
    /// List recorded session log files (metadata only; docs/08 §5).
    SessionLogsList,
    /// Bounded tail read of one recorded session log file, ANSI-normalized.
    SessionLogsRead {
        /// Path relative to the session log root (validated: no traversal).
        file: String,
        /// Maximum newest lines to return (default 200, max 2000).
        #[serde(default)]
        max_lines: Option<u32>,
        /// Strip ANSI/control sequences from recorded text (default true).
        #[serde(default)]
        strip_ansi: Option<bool>,
    },
    /// Bounded substring search across recorded session log files.
    SessionLogsSearch {
        /// Plain substring to search for (1–512 bytes, required).
        query: String,
        #[serde(default)]
        case_sensitive: bool,
        /// Optional single file (relative path) to restrict the search to.
        #[serde(default)]
        file: Option<String>,
        /// Maximum matches to return (default 50, max 500).
        #[serde(default)]
        max_matches: Option<u32>,
        /// Context lines before/after each match (default 0, max 20).
        #[serde(default)]
        context_lines: Option<u32>,
        /// Pagination offset into the match list (default 0).
        #[serde(default)]
        offset: Option<u32>,
        /// Strip ANSI/control sequences before matching (default true).
        #[serde(default)]
        strip_ansi: Option<bool>,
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
    /// Result of `Request::ProfileRevision`.
    ProfileRevision { revision: u64 },
    Diagnostics(Vec<Diagnostic>),
    Saved { revision: u64 },
    ProfileImport(ProfileImportResult),
    Session(SessionInfo),
    /// Result of `Request::SessionRename` (updated session metadata).
    SessionRenamed(SessionInfo),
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
    /// Result of `Request::SessionLogsList`.
    SessionLogsList(SessionLogListResult),
    /// Result of `Request::SessionLogsRead`.
    SessionLogsRead(SessionLogReadResult),
    /// Result of `Request::SessionLogsSearch`.
    SessionLogsSearch(SessionLogSearchResult),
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

/// Connection/reconnect progress stage reported by Core while a transport is
/// being rebuilt (SSH / Serial / Telnet). Never contains secret material.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectStage {
    Connecting,
    Handshake,
    HostKey,
    Auth,
    AuthAttempt,
    Opening,
    Connected,
    Failed,
}

/// Progress for one connection/reconnect attempt of a session. Every field is
/// optional except `session_id`/`stage`; clients render localized stage labels
/// plus the target/fingerprint/auth/key/failure details when present.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionConnectProgress {
    pub session_id: String,
    pub stage: ConnectStage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Stable adapter error code on `failed` progress (e.g.
    /// `ssh_auth_failed`, `ssh_secret_error`, `ssh_connect_failed`,
    /// `serial_open_failed`, `telnet_connect_failed`; never secrets).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
}

/// Core -> Client asynchronous events.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "camelCase")]
pub enum Event {
    ProfileChanged { id: String, revision: u64 },
    ProfileDiagnostics { id: String, diagnostics: Vec<Diagnostic> },
    SessionCreated(SessionInfo),
    /// The resolved display name changed (explicit `session.rename` or
    /// Profile rename refresh). Addressing still uses `session_id`.
    SessionRenamed {
        session_id: String,
        display_name: String,
        alias: Option<String>,
    },
    SessionStateChanged { session_id: String, state: SessionState },
    /// Reconnect/connect progress for a session (target, host key fingerprint,
    /// auth method/private-key attempts, failure reason; no secrets).
    SessionConnectProgress(SessionConnectProgress),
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
mod tests;
