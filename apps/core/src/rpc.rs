//! Core RPC routing: system.*, profile.*, session.* and command.run.
//!
//! Terminal exposes an MCP **Server** (`crates/mcp-server` library) that proxies Core
//! RPCs; the product does not implement an MCP Client, so there are no MCP Client
//! protocol methods. Core optionally runs the embedded Streamable HTTP MCP listener
//! in-process (`mcp.httpStatus` reports its read-only state; docs/06 §4).

use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use rabby_adapter_pty::{LocalPtyAdapter, PtySpawnSpec};
use rabby_adapter_serial::{AdapterError as SerialAdapterError, SerialAdapter, SerialSpawnSpec};
use rabby_adapter_ssh::{
    AdapterError as SshAdapterError, SshAdapter, SshConnectProgress, SshConnectStage,
    SshSpawnSpec,
};
use rabby_adapter_telnet::{AdapterError as TelnetAdapterError, TelnetAdapter, TelnetSpawnSpec};
use rabby_adapter_wsl::{AdapterError as WslAdapterError, WslAdapter, WslSpawnSpec};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use rabby_profile::{
    ConnectionConfig, QuickCommand, ShellPreset, TerminalIdentification,
};
use rabby_profile_store::ProfileStore;
use rabby_protocol::{
    ClientSource, ConnectStage, ConnectionType, Event, Message, Request, Response,
    SessionConnectProgress, SessionReadResult, Target, PLUGIN_API_MAJOR, PROTOCOL_VERSION,
    SESSION_READ_DEFAULT_BYTES, SESSION_READ_DEFAULT_LINES, SESSION_READ_MAX_BYTES,
    SESSION_READ_MAX_LINES,
};
use rabby_session::{
    IoConnectFuture, PersistedRuntimeState, PersistedScrollback, PersistedSession, ReconnectPolicy,
    ReconnectSetup, RuntimeStateStore, SessionCreateOptions, SessionMiddleware, SessionSupervisor,
    SupervisorEvent, TerminalIo,
};
use tokio::sync::{broadcast, mpsc};
use tracing::{info, warn};

use crate::hooks::{HookFilter, HookHub};
use crate::mcp_http::McpHttpManager;
use crate::metrics::MetricsStore;
use crate::outbox::ClientOutbox;
use crate::plugins::PluginManager;
use crate::sync::SyncManager;
use crate::sftp::SftpManager;

/// Emits [`Event::SessionConnectProgress`] for one session being opened or
/// reconnected. The session id is bound after `create_session` returns;
/// connectable sessions retained in `Failed` state on initial connection
/// failure bind before emitting `failed`, and every reconnect attempt reports
/// target, host key fingerprint, auth method/key attempts, stages, failure
/// reason and stable error code (never secrets).
struct ConnectProgressEmitter {
    events: broadcast::Sender<Event>,
    session_id: Mutex<Option<String>>,
    target: String,
}

impl ConnectProgressEmitter {
    fn new(events: broadcast::Sender<Event>, target: String) -> Arc<Self> {
        Arc::new(Self {
            events,
            session_id: Mutex::new(None),
            target,
        })
    }

    fn bind(&self, session_id: &str) {
        *self
            .session_id
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(session_id.to_string());
    }

    fn emit(
        &self,
        stage: ConnectStage,
        fingerprint: Option<String>,
        auth_method: Option<String>,
        key_path: Option<String>,
        attempt: Option<u32>,
        message: Option<String>,
        error_code: Option<String>,
    ) {
        let Some(session_id) = self
            .session_id
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
        else {
            return;
        };
        let _ = self
            .events
            .send(Event::SessionConnectProgress(SessionConnectProgress {
                session_id,
                stage,
                target: Some(self.target.clone()),
                fingerprint,
                auth_method,
                key_path,
                attempt,
                message,
                error_code,
            }));
    }

    fn ssh_callback(self: &Arc<Self>) -> rabby_adapter_ssh::SshConnectProgressCallback {
        let emitter = Arc::clone(self);
        Arc::new(move |progress: SshConnectProgress| {
            let stage = match progress.stage {
                SshConnectStage::Connecting => ConnectStage::Connecting,
                SshConnectStage::Handshake => ConnectStage::Handshake,
                SshConnectStage::HostKey => ConnectStage::HostKey,
                SshConnectStage::Auth => ConnectStage::Auth,
                SshConnectStage::AuthAttempt => ConnectStage::AuthAttempt,
                SshConnectStage::Opening => ConnectStage::Opening,
            };
            emitter.emit(
                stage,
                progress.fingerprint,
                progress.auth_method,
                progress.key_path,
                progress.attempt,
                None,
                None,
            );
        })
    }

    fn failed(&self, error_code: &str, message: String) {
        self.emit(
            ConnectStage::Failed,
            None,
            None,
            None,
            None,
            Some(message),
            Some(error_code.to_string()),
        );
    }

    fn connected(&self) {
        self.emit(ConnectStage::Connected, None, None, None, None, None, None);
    }
}

/// Shell escaping dialect for `command.run` (docs/03 §9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellFamily {
    Posix,
    Fish,
    PowerShell,
    Cmd,
}

/// Keep the newest `max_bytes` UTF-8 bytes of a restored scrollback string so
/// a tampered state file cannot exceed the Profile byte budget.
/// Returns the bounded suffix and whether older bytes were dropped.
fn truncate_utf8_tail(text: &str, max_bytes: usize) -> (&str, bool) {
    if text.len() <= max_bytes {
        return (text, false);
    }
    let mut cut = text.len() - max_bytes;
    while cut < text.len() && !text.is_char_boundary(cut) {
        cut += 1;
    }
    (&text[cut..], true)
}

/// Streaming byte counter for measuring JSON serialization without allocating
/// an output buffer (PERF-06).
struct ByteCounter(usize);

impl std::io::Write for ByteCounter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(buf.len());
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn json_serialized_len<T: serde::Serialize + ?Sized>(value: &T) -> usize {
    let mut counter = ByteCounter(0);
    serde_json::to_writer(&mut counter, value)
        .map(|_| counter.0)
        .unwrap_or(usize::MAX)
}

/// Keep a `session.history` response within the IPC frame limit. Extremely
/// styled scrollback can serialize larger than `MAX_FRAME_BYTES`; drop the
/// oldest lines (marking `truncated`) so the response never fails the writer
/// and kills the client connection. Typical histories are returned unchanged.
fn fit_history_frame(
    history: rabby_protocol::TerminalHistory,
) -> rabby_protocol::TerminalHistory {
    const MARGIN_BYTES: usize = 16 * 1024;
    let budget = rabby_protocol::MAX_FRAME_BYTES.saturating_sub(MARGIN_BYTES);
    fit_history_frame_to_budget(history, budget)
}

/// Frame-fit selection with an explicit byte budget (unit-testable). Measures
/// each line's JSON length once incrementally instead of re-serializing the
/// whole history per binary-search probe, then keeps the newest suffix that
/// fits.
fn fit_history_frame_to_budget(
    history: rabby_protocol::TerminalHistory,
    budget: usize,
) -> rabby_protocol::TerminalHistory {
    let skeleton = |truncated: bool| rabby_protocol::TerminalHistory {
        session_id: history.session_id.clone(),
        seq: history.seq,
        revision: history.revision,
        cols: history.cols,
        lines: Vec::new(),
        styles: history.styles.clone(),
        total_lines: history.total_lines,
        truncated,
    };
    let line_lens: Vec<usize> = history
        .lines
        .iter()
        .map(json_serialized_len)
        .collect();
    let lines_total = line_lens
        .iter()
        .fold(0usize, |acc, len| acc.saturating_add(*len));
    let commas = history.lines.len().saturating_sub(1);
    let full_len = json_serialized_len(&skeleton(history.truncated))
        .saturating_add(lines_total)
        .saturating_add(commas);
    if full_len <= budget {
        return history;
    }
    let base_truncated = json_serialized_len(&skeleton(true));
    if base_truncated > budget {
        // Even the style table alone exceeds a frame (pathological history).
        return rabby_protocol::TerminalHistory {
            session_id: history.session_id,
            seq: history.seq,
            revision: history.revision,
            cols: history.cols,
            lines: Vec::new(),
            styles: rabby_protocol::StyleTableUpdate::default(),
            total_lines: history.total_lines,
            truncated: true,
        };
    }
    let mut keep = 0usize;
    let mut used = base_truncated;
    for len in line_lens.iter().rev() {
        let add = len.saturating_add(if keep > 0 { 1 } else { 0 });
        if used.saturating_add(add) > budget {
            break;
        }
        used += add;
        keep += 1;
    }
    let total = history.lines.len();
    rabby_protocol::TerminalHistory {
        session_id: history.session_id.clone(),
        seq: history.seq,
        revision: history.revision,
        cols: history.cols,
        lines: history.lines[total.saturating_sub(keep)..].to_vec(),
        styles: history.styles.clone(),
        total_lines: history.total_lines,
        truncated: true,
    }
}

pub const CAPABILITIES: &[&str] = &[
    "sdk.handshake",
    "sdk.source",
    "profile.list",
    "profile.read",
    "profile.validate",
    "profile.save",
    "profile.watch",
    "session.input",
    "session.focus",
    "session.background",
    "session.reconnect",
    "session.connect-progress",
    "session.rename",
    "session.stats",
    "session.logging",
    "session.subscribe",
    "session.visible",
    "session.snapshot.slice",
    "session.history",
    "command.run",
    "terminal.snapshot",
    "system.metrics",
    "system.shutdown",
    // Plugin / curated capability surface (docs/10 §6.4, §7).
    "plugins.manifest-v1",
    "plugins.actions",
    "plugins.wasm",
    "plugins.action-data",
    "session.read",
    "hooks.subscribe",
    "hooks.observe-only",
    "hooks.high-frequency",
    "sync.config",
];

/// Advertised only when Core was started with `--data-plane shm`.
pub const DATA_PLANE_CAPABILITY: &str = "session.dataplane.shm";

static NEXT_CONNECTION_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Allocate a unique per-IPC-connection id (used for hook subscriptions).
pub fn next_connection_id() -> u64 {
    NEXT_CONNECTION_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Plugin identity bound to a connection by `plugin.hello`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginBinding {
    pub plugin_id: String,
    pub manifest_digest: String,
    pub api_version: String,
}

/// Per-connection state tracked by `serve_client` and passed to
/// [`CoreState::handle_client`].
#[derive(Default, Clone)]
pub struct ClientConnection {
    pub conn_id: u64,
    pub source: Option<ClientSource>,
    pub plugin: Option<PluginBinding>,
    /// Outbox used by bounded hook delivery (set for IPC connections).
    pub outbox: Option<Arc<ClientOutbox>>,
}

/// SFTP/SCP requests may wait on a remote subsystem (connect, handshake,
/// channel I/O) and must never serialize terminal/SSH requests sharing the
/// same IPC connection (the GUI uses one multiplexed connection).
pub(crate) fn is_sftp_request(request: &Request) -> bool {
    matches!(
        request,
        Request::SftpOpen { .. }
            | Request::SftpClose { .. }
            | Request::SftpList { .. }
            | Request::SftpMkdir { .. }
            | Request::SftpRename { .. }
            | Request::SftpDelete { .. }
            | Request::SftpUpload { .. }
            | Request::SftpDownload { .. }
            | Request::SftpStageDownload { .. }
            | Request::SftpCancel { .. }
            | Request::SftpTransfers { .. }
            | Request::ScpUpload { .. }
            | Request::ScpDownload { .. }
    )
}

/// Ordering-sensitive SFTP requests are serialized within one client
/// connection (preserving open → mutation/transfer order), while read-only
/// `list`, internal drag-out `stageDownload`, and `close`/`cancel`/`transfers`
/// bypass the queue so directory navigation, cancellation and cleanup are never
/// stuck behind a slow operation or a recursive transfer preparation. Wire
/// requests still share `SftpClient`'s channel mutex, so SFTP framing stays
/// serialized per packet/READ window. Lifecycle isolation from concurrent
/// SSH/terminal requests is guaranteed by Core's SFTP generations.
pub(crate) fn sftp_request_serialized(request: &Request) -> bool {
    !matches!(
        request,
        Request::SftpClose { .. }
            | Request::SftpCancel { .. }
            | Request::SftpTransfers { .. }
            | Request::SftpStageDownload { .. }
            | Request::SftpList { .. }
    )
}

/// Dispatch one SFTP/SCP request off the connection read loop so a slow or
/// stalled SFTP operation cannot block SSH terminal input/reconnect on the
/// same connection.
pub(crate) fn spawn_sftp_request(
    state: &Arc<CoreState>,
    outbox: &Arc<ClientOutbox>,
    conn: &ClientConnection,
    serial: &Arc<tokio::sync::Mutex<()>>,
    id: u64,
    request: Request,
) {
    let state = Arc::clone(state);
    let outbox = Arc::clone(outbox);
    let mut conn = conn.clone();
    let serialized = sftp_request_serialized(&request);
    let serial = Arc::clone(serial);
    tokio::spawn(async move {
        let _guard = if serialized {
            Some(serial.lock().await)
        } else {
            None
        };
        let (side_tx, mut side_rx) = tokio::sync::mpsc::unbounded_channel::<Message>();
        let response = state.handle_client(id, request, &side_tx, &mut conn).await;
        while let Ok(sidecar) = side_rx.try_recv() {
            outbox.push_control(sidecar);
        }
        outbox.push_control(Message::Response { id, body: response });
    });
}

enum PluginDecision {
    /// Operation allowed when granted in the bound plugin's effective allowlist.
    Operation(&'static str),
    /// Connection/control requests that are not plugin operations.
    NoPermission,
    /// Not permitted for plugin connections.
    Denied(&'static str),
}

fn plugin_decision(request: &Request) -> PluginDecision {
    match request {
        Request::SystemHello { .. }
        | Request::SystemStatus
        | Request::PluginHello { .. }
        | Request::HooksUnsubscribe => PluginDecision::NoPermission,
        Request::SessionList => PluginDecision::Operation("session.list"),
        Request::SessionSnapshot { .. } | Request::SessionSnapshotSlice { .. } => {
            PluginDecision::Operation("session.snapshot")
        }
        Request::SessionRead { .. } => PluginDecision::Operation("session.read"),
        Request::SessionLogsList
        | Request::SessionLogsRead { .. }
        | Request::SessionLogsSearch { .. } => PluginDecision::Denied("session.logs"),
        Request::SessionInput { .. } => PluginDecision::Operation("session.input"),
        Request::SessionLogging { .. } => PluginDecision::Operation("session.logging"),
        Request::HooksSubscribe { .. } => PluginDecision::Operation("hooks.subscribe"),
        Request::ProfileList => PluginDecision::Denied("profile.list"),
        Request::ProfileRevision { .. } => PluginDecision::Denied("profile.revision"),
        Request::ProfileRead { .. } => PluginDecision::Denied("profile.read"),
        Request::ProfileValidate { .. } => PluginDecision::Denied("profile.validate"),
        Request::ProfileSave { .. } => PluginDecision::Denied("profile.save"),
        Request::ProfileCreate { .. } => PluginDecision::Denied("profile.create"),
        Request::ProfileImport { .. } => PluginDecision::Denied("profile.import"),
        Request::ProfileDelete { .. } => PluginDecision::Denied("profile.delete"),
        Request::ProfileWatch => PluginDecision::Denied("profile.watch"),
        Request::SessionOpen { .. } => PluginDecision::Denied("session.open"),
        Request::SessionOpenDirectory { .. } => PluginDecision::Denied("session.openDirectory"),
        Request::SessionClose { .. } => PluginDecision::Denied("session.close"),
        Request::SessionRename { .. } => PluginDecision::Denied("session.rename"),
        Request::SessionFocus { .. } => PluginDecision::Denied("session.focus"),
        Request::SessionResize { .. } => PluginDecision::Denied("session.resize"),
        Request::SessionReconnect { .. } => PluginDecision::Denied("session.reconnect"),
        Request::SessionClear { .. } => PluginDecision::Denied("session.clear"),
        Request::SessionStats { .. } => PluginDecision::Denied("session.stats"),
        Request::SessionSubscribe { .. } => PluginDecision::Denied("session.subscribe"),
        Request::SessionSetVisible { .. } => PluginDecision::Denied("session.setVisible"),
        Request::SystemMetrics => PluginDecision::Denied("system.metrics"),
        Request::SystemShutdown => PluginDecision::Denied("system.shutdown"),
        Request::DataPlaneAttach { .. } => PluginDecision::Denied("dataPlane.attach"),
        Request::DataPlaneDetach { .. } => PluginDecision::Denied("dataPlane.detach"),
        Request::CommandRun { .. } => PluginDecision::Denied("command.run"),
        Request::McpHttpStatus | Request::McpHttpControl { .. } => PluginDecision::Denied("mcp.httpStatus"),
        Request::SyncStatus | Request::SyncRun | Request::SyncSetPassword { .. } => {
            PluginDecision::Denied("sync.config")
        }
        Request::PluginList => PluginDecision::Denied("plugin.list"),
        Request::PluginStatus { .. } => PluginDecision::Denied("plugin.status"),
        Request::PluginAction { .. } => PluginDecision::Denied("plugin.action"),
        Request::SessionHistory { .. } => PluginDecision::Denied("session.history"),
        Request::SftpOpen { .. }
        | Request::SftpClose { .. }
        | Request::SftpList { .. }
        | Request::SftpMkdir { .. }
        | Request::SftpRename { .. }
        | Request::SftpDelete { .. }
        | Request::SftpUpload { .. }
        | Request::SftpDownload { .. }
        | Request::SftpStageDownload { .. }
        | Request::SftpCancel { .. }
        | Request::SftpTransfers { .. }
        | Request::ScpUpload { .. }
        | Request::ScpDownload { .. } => PluginDecision::Denied("sftp"),
    }
}

/// Static audit operation name (never includes request payloads).
fn audit_operation_name(request: &Request) -> &'static str {
    match request {
        Request::SystemHello { .. } => "system.hello",
        Request::SystemStatus => "system.status",
        Request::SystemShutdown => "system.shutdown",
        Request::ProfileList => "profile.list",
        Request::ProfileRevision { .. } => "profile.revision",
        Request::ProfileRead { .. } => "profile.read",
        Request::ProfileValidate { .. } => "profile.validate",
        Request::ProfileSave { .. } => "profile.save",
        Request::ProfileCreate { .. } => "profile.create",
        Request::ProfileImport { .. } => "profile.import",
        Request::ProfileDelete { .. } => "profile.delete",
        Request::ProfileWatch => "profile.watch",
        Request::SessionOpen { .. } => "session.open",
        Request::SessionOpenDirectory { .. } => "session.openDirectory",
        Request::SessionList => "session.list",
        Request::SessionClose { .. } => "session.close",
        Request::SessionRename { .. } => "session.rename",
        Request::SessionFocus { .. } => "session.focus",
        Request::SessionInput { .. } => "session.input",
        Request::SessionResize { .. } => "session.resize",
        Request::SessionSubscribe { .. } => "session.subscribe",
        Request::SessionSnapshot { .. } => "session.snapshot",
        Request::SessionReconnect { .. } => "session.reconnect",
        Request::SessionClear { .. } => "session.clear",
        Request::SessionStats { .. } => "session.stats",
        Request::SessionLogging { .. } => "session.logging",
        Request::SessionSnapshotSlice { .. } => "session.snapshot.slice",
        Request::SessionSetVisible { .. } => "session.setVisible",
        Request::SystemMetrics => "system.metrics",
        Request::DataPlaneAttach { .. } => "dataPlane.attach",
        Request::DataPlaneDetach { .. } => "dataPlane.detach",
        Request::CommandRun { .. } => "command.run",
        Request::McpHttpStatus => "mcp.httpStatus",
        Request::McpHttpControl { .. } => "mcp.httpControl",
        Request::SyncStatus => "sync.status",
        Request::SyncRun => "sync.run",
        Request::SyncSetPassword { .. } => "sync.setPassword",
        Request::PluginHello { .. } => "plugin.hello",
        Request::PluginList => "plugin.list",
        Request::PluginStatus { .. } => "plugin.status",
        Request::PluginAction { .. } => "plugin.action",
        Request::SessionRead { .. } => "session.read",
        Request::SessionLogsList => "session.logs.list",
        Request::SessionLogsRead { .. } => "session.logs.read",
        Request::SessionLogsSearch { .. } => "session.logs.search",
        Request::HooksSubscribe { .. } => "hooks.subscribe",
        Request::HooksUnsubscribe => "hooks.unsubscribe",
        Request::SessionHistory { .. } => "session.history",
        Request::SftpOpen { .. } => "sftp.open",
        Request::SftpClose { .. } => "sftp.close",
        Request::SftpList { .. } => "sftp.list",
        Request::SftpMkdir { .. } => "sftp.mkdir",
        Request::SftpRename { .. } => "sftp.rename",
        Request::SftpDelete { .. } => "sftp.delete",
        Request::SftpUpload { .. } => "sftp.upload",
        Request::SftpDownload { .. } => "sftp.download",
        Request::SftpStageDownload { .. } => "sftp.stageDownload",
        Request::SftpCancel { .. } => "sftp.cancel",
        Request::SftpTransfers { .. } => "sftp.transfers",
        Request::ScpUpload { .. } => "scp.upload",
        Request::ScpDownload { .. } => "scp.download",
    }
}

fn response_outcome(response: &Response) -> String {
    match response {
        Response::Error { code, .. } => code.clone(),
        _ => "ok".to_string(),
    }
}

fn source_label(source: Option<ClientSource>) -> &'static str {
    match source {
        Some(ClientSource::Gui) => "gui",
        Some(ClientSource::Cli) => "cli",
        Some(ClientSource::Mcp) => "mcp",
        Some(ClientSource::Sdk) => "sdk",
        Some(ClientSource::Plugin) => "plugin",
        None => "unknown",
    }
}

fn target_label(target: &Target) -> String {
    match target {
        Target::Active => "active".into(),
        Target::AllSplits => "all-splits".into(),
        Target::Session(id) => format!("session:{id}"),
    }
}

pub struct CoreState {
    pub store: Arc<ProfileStore>,
    pub supervisor: Arc<SessionSupervisor>,
    pub events: broadcast::Sender<Event>,
    pub metrics: Arc<MetricsStore>,
    /// Observe-only hook dispatcher (docs/10 §7).
    pub hooks: Arc<HookHub>,
    /// Plugin registry, process host and audit ring (docs/10 §6).
    pub plugins: Arc<PluginManager>,
    /// Optional embedded Streamable HTTP MCP listener lifecycle (docs/06 §4).
    pub mcp_http: Arc<McpHttpManager>,
    /// Core-managed folder / WebDAV configuration sync (docs/14-config-sync).
    pub sync: Arc<SyncManager>,
    /// SFTP sessions and transfers for SSH sessions (docs/15).
    pub sftp: Arc<SftpManager>,
    pub started_at: Instant,
    /// Whether the optional shared-memory data plane is enabled (default off).
    pub data_plane_shm: bool,
    /// Runtime-state persistence (docs/03 §10 `runtime.restore` foundation).
    /// Core startup attaches it using `--state-dir` / `RABBY_STATE_DIR` or
    /// the default `<data-root>/state` directory (docs/09 §4); unit tests can
    /// leave it `None` for an in-memory CoreState.
    pub runtime_state: Option<Arc<RuntimeStateStore>>,
    /// Suppresses per-event persistence once graceful shutdown has captured the
    /// final session set (so `close_all` does not overwrite it with an empty list).
    shutting_down: std::sync::atomic::AtomicBool,
    /// Set when a client explicitly requests `system.shutdown`; the daemon
    /// main loop watches `shutdown_notify` and performs graceful teardown.
    shutdown_requested: std::sync::atomic::AtomicBool,
    shutdown_notify: tokio::sync::Notify,
}

/// Per-open overrides (restore reuses the persisted session id/alias).
#[derive(Debug, Clone, Default)]
pub struct OpenSessionOptions {
    pub explicit_id: Option<String>,
    pub alias: Option<String>,
    /// GUI-originated opens retain SSH/Serial/Telnet sessions in `Failed`
    /// state when the initial transport connect fails, so the tab can retry
    /// through the unified `session.reconnect` flow. CLI/MCP/SDK keep the
    /// existing error response without creating a session.
    pub retain_failed: bool,
}

/// Outcome of restoring persisted sessions after a Core restart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RestoreSummary {
    pub restored: usize,
    pub skipped: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RestoreOutcome {
    Restored,
    Skipped,
    Failed,
}

impl CoreState {
    pub fn new(store: Arc<ProfileStore>, supervisor: Arc<SessionSupervisor>, events: broadcast::Sender<Event>) -> Self {
        let metrics = Arc::new(MetricsStore::new());
        let hooks = HookHub::new(Arc::clone(&metrics));
        let plugins = PluginManager::new(
            Vec::new(),
            rabby_plugin::PluginHostOptions::default(),
            None,
        );
        Self {
            store,
            supervisor,
            events: events.clone(),
            metrics,
            hooks,
            plugins,
            mcp_http: Arc::new(McpHttpManager::new(None, false)),
            sync: Arc::new(SyncManager::noop()),
            sftp: Arc::new(SftpManager::new(events)),
            started_at: Instant::now(),
            data_plane_shm: false,
            runtime_state: None,
            shutting_down: std::sync::atomic::AtomicBool::new(false),
            shutdown_requested: std::sync::atomic::AtomicBool::new(false),
            shutdown_notify: tokio::sync::Notify::new(),
        }
    }

    /// Request graceful daemon shutdown (called by `system.shutdown`). Only an
    /// explicit RPC reaches this path; client disconnects never do.
    pub fn request_shutdown(&self) {
        self.shutdown_requested
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.shutdown_notify.notify_one();
    }

    /// True once `system.shutdown` was requested.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn shutdown_requested(&self) -> bool {
        self.shutdown_requested
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Wait until a client requests graceful shutdown via `system.shutdown`.
    pub async fn wait_for_shutdown(&self) {
        self.shutdown_notify.notified().await;
    }

    /// Attach a configured plugin manager (Core startup / tests).
    pub fn with_plugins(mut self, plugins: Arc<PluginManager>) -> Self {
        self.plugins = plugins;
        self
    }

    /// Attach the Core-managed embedded MCP Streamable HTTP listener manager
    /// (Core startup; tests keep the default no-socket manager).
    pub fn with_mcp_http(mut self, mcp_http: Arc<McpHttpManager>) -> Self {
        self.mcp_http = mcp_http;
        self
    }

    /// Attach the Core-managed configuration sync manager (Core startup; tests
    /// default to a no-op manager).
    pub fn with_sync(mut self, sync: Arc<SyncManager>) -> Self {
        self.sync = sync;
        self
    }

    /// Enable the optional shared-memory data plane (default off; JSON IPC is
    /// always the control plane and fallback).
    pub fn with_data_plane_shm(mut self, enabled: bool) -> Self {
        self.data_plane_shm = enabled;
        self
    }

    /// Advertised capabilities (includes the optional data plane only when on).
    pub fn capabilities(&self) -> Vec<String> {
        let mut caps: Vec<String> = CAPABILITIES.iter().map(|s| (*s).to_string()).collect();
        if self.data_plane_shm {
            caps.push(DATA_PLANE_CAPABILITY.to_string());
        }
        caps
    }

    /// Attach runtime-state persistence (Core builder).
    pub fn with_runtime_state(mut self, store: Arc<RuntimeStateStore>) -> Self {
        self.runtime_state = Some(store);
        self
    }

    /// Capture current session metadata and atomically persist it (no-op when
    /// persistence is not configured or graceful shutdown already froze it).
    pub fn persist_runtime_state(&self) {
        if self
            .shutting_down
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        self.persist_runtime_state_now();
    }

    fn persist_runtime_state_now(&self) {
        let Some(store) = &self.runtime_state else {
            return;
        };
        let document = PersistedRuntimeState::capture(self.supervisor.list());
        if let Err(e) = store.save(&document) {
            warn!(error = %e, path = %store.path().display(), "failed to persist runtime state");
        }
    }

    /// Effective scrollback persistence budget for a Profile: `max_scrollback_mb`
    /// (defaults to 16 MiB when 0) hard-capped at 16 MiB.
    fn restore_scrollback_limit_bytes(profile: &rabby_profile::Profile) -> usize {
        const HARD_CAP_MB: u32 = 16;
        let requested = profile
            .runtime
            .as_ref()
            .and_then(|r| r.restore.as_ref())
            .map(|r| r.max_scrollback_mb)
            .unwrap_or(0);
        let mb = if requested == 0 { HARD_CAP_MB } else { requested.min(HARD_CAP_MB) };
        (mb as usize) * 1024 * 1024
    }

    /// Graceful shutdown: capture session metadata *and* opt-in plain-text
    /// scrollback for Profiles with `runtime.restore.enabled` +
    /// `include_scrollback`, bounded by `max_scrollback_mb` (hard cap 16 MiB).
    /// Scrollback is captured only at shutdown (not on every state change) so
    /// normal operation never pays a per-event history scan; a crash restores
    /// session metadata without scrollback.
    async fn persist_runtime_state_with_scrollback(&self) {
        let Some(store) = &self.runtime_state else {
            return;
        };
        let mut document = PersistedRuntimeState::capture(self.supervisor.list());
        for persisted in &mut document.sessions {
            if persisted.state == rabby_protocol::SessionState::Closed {
                continue;
            }
            let Ok(resolved) = self.store.resolve(&persisted.profile_id) else {
                continue;
            };
            let Some(cfg) = resolved
                .profile
                .runtime
                .as_ref()
                .and_then(|r| r.restore.as_ref())
            else {
                continue;
            };
            if !cfg.enabled || !cfg.include_scrollback {
                continue;
            }
            let max_bytes = Self::restore_scrollback_limit_bytes(&resolved.profile);
            match self.supervisor.scrollback_text(&persisted.id, 0, max_bytes).await {
                Ok((text, truncated)) if !text.is_empty() => {
                    persisted.scrollback = Some(PersistedScrollback {
                        text,
                        truncated,
                    });
                }
                Ok(_) => {}
                Err(e) => warn!(
                    session = %persisted.id,
                    error = %e,
                    "failed to capture scrollback for runtime restore"
                ),
            }
        }
        if let Err(e) = store.save(&document) {
            warn!(error = %e, path = %store.path().display(), "failed to persist runtime state");
        }
    }

    /// Conservative Core-side recovery (docs/03 §10 `runtime.restore`):
    /// re-open sessions recorded in the state file only when the Profile still
    /// resolves, its `runtime.restore.enabled` is true, and its connection type
    /// is supported by `session.open`. When the Profile also opts into
    /// `include_scrollback`, persisted plain-text scrollback is seeded into the
    /// restored session's terminal history (bounded by `max_scrollback_mb`,
    /// hard-capped at 16 MiB). Layout is never restored by Core.
    pub async fn restore_from_state_store(self: &Arc<Self>) -> RestoreSummary {
        use futures::stream::{self, StreamExt};
        const RESTORE_CONCURRENCY: usize = 4;
        let mut summary = RestoreSummary::default();
        let Some(store) = &self.runtime_state else {
            return summary;
        };
        let state = match store.load() {
            Ok(Some(state)) => state,
            Ok(None) => return summary,
            Err(e) => {
                warn!(error = %e, "runtime state file unreadable; skipping session restore");
                return summary;
            }
        };
        // Restore sessions with bounded concurrency: each open may include a
        // network handshake or large scrollback seed; serial restoring made
        // startup O(n × connect/seed latency).
        let outcomes: Vec<RestoreOutcome> = stream::iter(state.sessions)
            .map(|persisted| {
                let this = Arc::clone(self);
                async move { this.restore_persisted_session(persisted).await }
            })
            .buffer_unordered(RESTORE_CONCURRENCY)
            .collect()
            .await;
        for outcome in outcomes {
            match outcome {
                RestoreOutcome::Restored => summary.restored += 1,
                RestoreOutcome::Skipped => summary.skipped += 1,
                RestoreOutcome::Failed => summary.failed += 1,
            }
        }
        self.persist_runtime_state();
        summary
    }

    /// Restore one persisted session (see [`Self::restore_from_state_store`]).
    /// WSL sessions are deferred: startup never invokes `wsl.exe`/waits for a
    /// distro, so the persisted session is skipped and the user reconnects
    /// explicitly (manual reconnect still follows the normal open path).
    async fn restore_persisted_session(
        self: &Arc<Self>,
        persisted: PersistedSession,
    ) -> RestoreOutcome {
        if persisted.state == rabby_protocol::SessionState::Closed {
            return RestoreOutcome::Skipped;
        }
        let resolved = match self.store.resolve(&persisted.profile_id) {
            Ok(r) => r,
            Err(e) => {
                warn!(profile = %persisted.profile_id, error = %e, "restore skipped: profile unavailable");
                return RestoreOutcome::Skipped;
            }
        };
        let restore_cfg = resolved
            .profile
            .runtime
            .as_ref()
            .and_then(|r| r.restore.as_ref());
        let restore_enabled = restore_cfg.map(|r| r.enabled).unwrap_or(false);
        if !restore_enabled {
            info!(profile = %persisted.profile_id, "restore skipped: runtime.restore.enabled is false");
            return RestoreOutcome::Skipped;
        }
        if matches!(resolved.profile.connection, Some(ConnectionConfig::Wsl { .. })) {
            warn!(
                profile = %persisted.profile_id,
                session = %persisted.id,
                "restore deferred: WSL session requires manual reconnect (startup never waits for WSL)"
            );
            return RestoreOutcome::Skipped;
        }
        let scrollback_text = restore_cfg
            .filter(|r| r.include_scrollback)
            .and_then(|_| persisted.scrollback.as_ref())
            .map(|s| s.text.as_str())
            .filter(|text| !text.is_empty())
            .map(|text| {
                let max_bytes = Self::restore_scrollback_limit_bytes(&resolved.profile);
                let (bounded, dropped) = truncate_utf8_tail(text, max_bytes);
                if dropped {
                    warn!(
                        profile = %persisted.profile_id,
                        max_bytes,
                        kept_bytes = bounded.len(),
                        "persisted scrollback exceeded max_scrollback_mb; restoring newest bytes only"
                    );
                }
                bounded.to_string()
            });
        match self
            .session_open_with_options(
                &persisted.profile_id,
                OpenSessionOptions {
                    explicit_id: Some(persisted.id.clone()),
                    alias: persisted.alias.clone(),
                    retain_failed: false,
                },
            )
            .await
        {
            Response::Session(info) => {
                // ISSUE-003: per-session log recording state survives
                // restart along with the restored session (keyed by the
                // reused session id, never by display name).
                let current_recording = self
                    .supervisor
                    .logging_status(&info.id)
                    .await
                    .unwrap_or(info.recording);
                if current_recording != persisted.recording {
                    match self
                        .session_logging(&info.id, Some(persisted.recording))
                        .await
                    {
                        Ok(recording) => info!(
                            session = %info.id,
                            recording,
                            "restored session logging state"
                        ),
                        Err(resp) => warn!(
                            session = %info.id,
                            requested = persisted.recording,
                            response = ?resp,
                            "failed to restore session logging state"
                        ),
                    }
                }
                if let Some(text) = scrollback_text {
                    let bytes = text.len();
                    match self.supervisor.seed_scrollback(&info.id, text).await {
                        Ok(()) => info!(
                            profile = %persisted.profile_id,
                            session = %info.id,
                            bytes,
                            "restored scrollback into session history"
                        ),
                        Err(e) => warn!(
                            profile = %persisted.profile_id,
                            session = %info.id,
                            error = %e,
                            "failed to seed restored scrollback"
                        ),
                    }
                }
                info!(
                    profile = %persisted.profile_id,
                    session = %info.id,
                    restored_id = %persisted.id,
                    recording = persisted.recording,
                    alias_present = persisted.alias.is_some(),
                    "restored session metadata"
                );
                RestoreOutcome::Restored
            }
            other => {
                warn!(profile = %persisted.profile_id, response = ?other, "restore failed to open session");
                RestoreOutcome::Failed
            }
        }
    }

    /// Graceful shutdown: announce `core.shutdown`, give clients a short
    /// window to receive it, then close every session (terminating PTY children
    /// / forwarding resources via adapter `close()`) before the process exits.
    pub async fn shutdown(&self, client_grace: Duration) -> usize {
        // Freeze per-event persistence first; close_all below removes sessions
        // and must not overwrite the restore snapshot captured here.
        self.shutting_down
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = self.events.send(Event::CoreShutdown);
        // Stop accepting MCP HTTP requests before tearing down sessions. The
        // listener is bounded by MCP_HTTP_SHUTDOWN_TIMEOUT (2s): on timeout its
        // task is aborted and the socket released, so in-flight/stuck HTTP
        // requests can never keep the daemon alive.
        self.mcp_http.stop().await;
        if !client_grace.is_zero() {
            tokio::time::sleep(client_grace).await;
        }
        // Preserve the set of sessions that were open before graceful shutdown
        // so an explicit `--restore-sessions` start can re-open them (and, when
        // opted in, their scrollback), then stop plugin child processes before
        // closing sessions so plugin cleanup can never outlive Core or block
        // terminal teardown.
        self.persist_runtime_state_with_scrollback().await;
        self.plugins.stop_all().await;
        self.sftp.close_all().await;
        let closed = self.supervisor.close_all().await;
        info!(sessions_closed = closed, "Core shutdown complete");
        closed
    }

    /// Reload discovered plugins and start/stop external processes / load or
    /// unload WASM modules from current `global.yaml` grants. Logging is a
    /// native Core feature and is unaffected by plugin enablement.
    pub async fn reload_plugins(self: &Arc<Self>) {
        self.plugins.reload(&self.store).await;
    }

    /// Re-evaluate `global.mcp_server` and start/stop/rebind the embedded
    /// Streamable HTTP MCP listener without restarting Core (docs/06 §4.3).
    pub async fn reload_mcp_http(self: &Arc<Self>) {
        self.mcp_http.reload(&self.store).await;
    }

    /// Reload global-controlled subsystems after configuration sync downloaded
    /// a new `global.yaml`.
    pub async fn reload_global_subsystems(self: &Arc<Self>) {
        self.reload_mcp_http().await;
        self.reload_plugins().await;
        self.reload_session_logging().await;
        self.reload_all_session_triggers().await;
        self.reload_all_session_highlights().await;
    }

    /// Schedule a change-triggered configuration sync when enabled with
    /// `auto_sync: true`. Debounced; skipped when a run is active or within the
    /// post-run cooldown so downloaded files never cause a sync loop.
    pub fn schedule_auto_sync(self: &Arc<Self>) {
        if !self.sync.auto_sync_enabled(&self.store) {
            return;
        }
        let state = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            if !state.sync.auto_sync_enabled(&state.store) {
                return;
            }
            if let Some(status) = state.sync.run_auto(&state.store, &state.events).await {
                if status.uploaded + status.downloaded + status.deleted_local + status.deleted_remote > 0 {
                    state.reload_global_subsystems().await;
                }
            }
        });
    }

    /// True when the native session-logging feature master switch
    /// (`global.logging.sessions.feature_enabled`) is on (defaults to `false`).
    pub(crate) fn session_logging_feature_enabled(&self) -> bool {
        self.store
            .resolve("global")
            .ok()
            .and_then(|resolved| resolved.profile.logging)
            .map(|logging| logging.sessions.feature_enabled)
            .unwrap_or(false)
    }

    /// Stop active recordings when the session-logging feature master switch
    /// is turned off so disabling it never leaves sessions recording silently.
    pub async fn reload_session_logging(self: &Arc<Self>) {
        if self.session_logging_feature_enabled() {
            return;
        }
        for info in self.supervisor.list() {
            if info.recording {
                if let Err(err) = self.supervisor.set_logging(&info.id, false, None).await {
                    warn!(session = %info.id, error = %err, "failed to stop session logging");
                }
            }
        }
    }

    /// Spawn the observe-only hook event mapper task (Core startup / tests).
    pub fn start_hook_forwarder(self: &Arc<Self>) {
        crate::hooks::spawn_hook_forwarder(Arc::clone(self));
    }

    /// Forward Profile watch events and Session/Actor events into the global Event bus.
    pub fn start_event_forwarders(self: &Arc<Self>, watch_rx: std::sync::mpsc::Receiver<Vec<rabby_profile_store::WatchChange>>) {
        let state = Arc::clone(self);
        tokio::spawn(async move {
            let (tx, mut rx) = mpsc::unbounded_channel::<Vec<rabby_profile_store::WatchChange>>();
            let _ = tokio::task::spawn_blocking(move || {
                while let Ok(changes) = watch_rx.recv() {
                    if tx.send(changes).is_err() {
                        break;
                    }
                }
            });
            while let Some(changes) = rx.recv().await {
                for change in changes {
                    let diagnostics = state.store.diagnostics(&change.id).unwrap_or_default();
                    let _ = state.events.send(Event::ProfileChanged {
                        id: change.id.clone(),
                        revision: change.revision,
                    });
                    let _ = state.events.send(Event::ProfileDiagnostics {
                        id: change.id.clone(),
                        diagnostics,
                    });
                    if change.id == "global" {
                        let st = Arc::clone(&state);
                        tokio::spawn(async move {
                            st.reload_global_subsystems().await;
                        });
                    }
                    state.reload_triggers_on_profile(&change.id);
                    state.reload_highlights_on_profile(&change.id);
                    // Profile renames refresh the default display name of open
                    // sessions (explicit aliases win).
                    state.refresh_session_naming(&change.id);
                    state.schedule_auto_sync();
                }
            }
        });

        let core = Arc::clone(self);
        let mut sup_rx = core.supervisor.subscribe_events();
        tokio::spawn(async move {
            loop {
                match sup_rx.recv().await {
                    Ok(SupervisorEvent::StateChanged { session_id, state }) => {
                        let _ = core.events.send(Event::SessionStateChanged { session_id, state });
                        core.persist_runtime_state();
                    }
                    Ok(SupervisorEvent::Renamed {
                        session_id,
                        display_name,
                        alias,
                    }) => {
                        let _ = core.events.send(Event::SessionRenamed {
                            session_id,
                            display_name,
                            alias,
                        });
                    }
                    Ok(SupervisorEvent::Closed { session_id }) => {
                        core.sftp.close_session(&session_id).await;
                        core.persist_runtime_state();
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        warn!(skipped = n, "session event forwarder lagged");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    /// Forward OSC title updates from the session actor as observation-only
    /// `terminalTitleChanged` events. Display names resolve explicit alias >
    /// Profile name > Profile id; OSC titles never rename tabs/sessions.
    fn forward_session_titles(self: &Arc<Self>, session_id: &str) {
        let Some(mut rx) = self.supervisor.subscribe_title(session_id) else {
            return;
        };
        let core = Arc::clone(self);
        let sid = session_id.to_string();
        tokio::spawn(async move {
            let mut last: Option<Option<String>> = None;
            loop {
                let current = rx.borrow_and_update().clone();
                if last.as_ref() != Some(&current) {
                    let first = last.is_none();
                    last = Some(current.clone());
                    // Skip the initial `None`; always emit real titles/resets.
                    if !first || current.is_some() {
                        let _ = core.events.send(Event::TerminalTitleChanged {
                            session_id: sid.clone(),
                            title: current.clone().unwrap_or_default(),
                        });
                    }
                }
                if rx.changed().await.is_err() {
                    break;
                }
            }
        });
    }

    /// Refresh Profile-derived naming for all sessions using `profile_id`.
    /// Missing/deleted Profiles fall back to the Profile id.
    fn refresh_session_naming(&self, profile_id: &str) {
        if profile_id == "global" {
            return;
        }
        let profile_name = match self.store.resolve(profile_id) {
            Ok(resolved) => resolved
                .profile
                .name
                .clone()
                .filter(|name| !name.trim().is_empty())
                .or_else(|| Some(resolved.profile.id.clone())),
            Err(_) => Some(profile_id.to_string()),
        };
        let _ = self
            .supervisor
            .refresh_profile_naming(profile_id, profile_name.as_deref());
    }

    fn forward_session_deltas(self: &Arc<Self>, session_id: &str) {
        let Ok(mut rx) = self.supervisor.subscribe_deltas(session_id) else {
            return;
        };
        let events = self.events.clone();
        let sid = session_id.to_string();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(delta) => {
                        let _ = events.send(Event::TerminalDelta((*delta).clone()));
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        warn!(session = %sid, skipped = n, "terminal delta forwarder lagged");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    /// Handle one RPC request with a stateless default connection (unit tests
    /// and direct callers). IPC connections use [`CoreState::handle_client`].
    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn handle(
        self: &Arc<Self>,
        id: u64,
        request: Request,
        outbound: &mpsc::UnboundedSender<Message>,
    ) -> Response {
        let mut conn = ClientConnection::default();
        self.handle_client(id, request, outbound, &mut conn).await
    }

    /// Handle one RPC request for a specific IPC connection: binds the audit
    /// source (`system.hello`), performs `plugin.hello` identity handshake,
    /// enforces plugin permissions and records plugin audit entries.
    pub async fn handle_client(
        self: &Arc<Self>,
        id: u64,
        request: Request,
        outbound: &mpsc::UnboundedSender<Message>,
        conn: &mut ClientConnection,
    ) -> Response {
        // 1. `system.hello` establishes the connection source (never auth, but
        //    Plugin connections are subject to the plugin permission model).
        if let Request::SystemHello {
            ref client_name,
            client_source,
            protocol_version,
        } = request
        {
            if protocol_version != PROTOCOL_VERSION {
                info!(
                    client = %client_name,
                    source = ?client_source,
                    requested_protocol_version = protocol_version,
                    protocol_version = PROTOCOL_VERSION,
                    "system.hello rejected: unsupported protocol version"
                );
                return error(
                    "unsupported_protocol_version",
                    format!(
                        "Core supports protocol version {PROTOCOL_VERSION}, client requested {protocol_version}"
                    ),
                );
            }
            info!(client = %client_name, source = ?client_source, protocol_version = PROTOCOL_VERSION, "system.hello");
            conn.source = Some(client_source);
            if conn.plugin.take().is_some() {
                // Re-handshaking invalidates any previous plugin identity/hooks.
                self.hooks.unsubscribe(conn.conn_id);
            }
            return Response::Hello {
                protocol_version: PROTOCOL_VERSION,
                capabilities: self.capabilities(),
            };
        }

        // 2. `plugin.hello` binds the connection to a discovered plugin.
        if let Request::PluginHello {
            plugin_id,
            manifest_digest,
            sdk_version,
            api_version,
        } = request
        {
            if conn.source != Some(ClientSource::Plugin) {
                self.plugins.record_audit(
                    &plugin_id,
                    "plugin.hello",
                    "denied",
                    Some("requires system.hello client_source=plugin".into()),
                );
                return error(
                    "permission_denied",
                    "plugin.hello requires a system.hello with client_source=plugin on this connection",
                );
            }
            match self.plugins.plugin_hello(
                &self.store,
                &plugin_id,
                &manifest_digest,
                &api_version,
                &sdk_version,
            ) {
                Ok(access) => {
                    if let Some(old) = &conn.plugin {
                        if old.plugin_id != access.plugin_id {
                            self.hooks.unsubscribe(conn.conn_id);
                        }
                    }
                    conn.plugin = Some(PluginBinding {
                        plugin_id: access.plugin_id.clone(),
                        manifest_digest: access.digest.clone(),
                        api_version: PLUGIN_API_MAJOR.to_string(),
                    });
                    return Response::PluginHello {
                        plugin_id: access.plugin_id,
                        manifest_digest: access.digest,
                        api_version: PLUGIN_API_MAJOR.to_string(),
                        granted_operations: access.permissions.operations,
                        granted_events: access.permissions.events,
                    };
                }
                Err((code, message)) => return error(code, message),
            }
        }

        // 3. A Plugin connection must complete plugin.hello before other calls.
        if conn.source == Some(ClientSource::Plugin) && conn.plugin.is_none() {
            return error(
                "permission_denied",
                "plugin connection must complete plugin.hello before calling other operations",
            );
        }

        let audit_op = audit_operation_name(&request);

        // 4. Permission gate for bound plugin connections (default deny; secret
        //    capabilities are absent from the allowlist entirely).
        if let Some(binding) = conn.plugin.as_ref() {
            match plugin_decision(&request) {
                PluginDecision::Operation(op) => match self.plugins.access(&self.store, &binding.plugin_id) {
                    Ok(access) if !access.enabled => {
                        let resp = error(
                            "plugin_disabled",
                            format!("plugin '{}' is disabled", binding.plugin_id),
                        );
                        self.plugins.record_audit(&binding.plugin_id, audit_op, "plugin_disabled", None);
                        return resp;
                    }
                    Ok(access) if !access.may_operate(op) => {
                        let resp = error(
                            "permission_denied",
                            format!(
                                "plugin '{}' is not granted operation '{op}' (declare it in the manifest and grant it in global.yaml plugins.entries)",
                                binding.plugin_id
                            ),
                        );
                        self.plugins.record_audit(&binding.plugin_id, audit_op, "permission_denied", Some(op.into()));
                        return resp;
                    }
                    Ok(_) => {}
                    Err((code, message)) => {
                        self.plugins.record_audit(&binding.plugin_id, audit_op, &code, None);
                        return error(code, message);
                    }
                },
                PluginDecision::NoPermission => {}
                PluginDecision::Denied(method) => {
                    let resp = error(
                        "permission_denied",
                        format!("operation '{method}' is not permitted for plugins"),
                    );
                    self.plugins.record_audit(&binding.plugin_id, audit_op, "permission_denied", Some(method.into()));
                    return resp;
                }
            }
        }

        let bound_before = conn.plugin.as_ref().map(|b| b.plugin_id.clone());
        let response = self.handle_core_request(id, request, outbound, conn).await;
        if let Some(plugin_id) = bound_before {
            let outcome = response_outcome(&response);
            self.plugins.record_audit(&plugin_id, audit_op, &outcome, None);
        }
        response
    }

    /// Route one request after connection/permission checks.
    async fn handle_core_request(
        self: &Arc<Self>,
        _id: u64,
        request: Request,
        outbound: &mpsc::UnboundedSender<Message>,
        conn: &mut ClientConnection,
    ) -> Response {
        match request {
            Request::SystemHello { .. } => {
                unreachable!("system.hello is handled before core request dispatch")
            }
            Request::SystemStatus => Response::Status {
                version: env!("CARGO_PKG_VERSION").to_string(),
                uptime_seconds: self.started_at.elapsed().as_secs(),
                session_count: self.supervisor.session_count(),
            },
            Request::SystemShutdown => {
                info!("system.shutdown requested over IPC");
                self.request_shutdown();
                Response::Ok
            }
            Request::ProfileList => Response::Profiles(self.store.list_summaries()),
            Request::ProfileRevision { id: pid } => match self.store.entry(&pid) {
                Some(entry) => Response::ProfileRevision { revision: entry.revision },
                None => error("not_found", format!("Profile '{pid}' not found")),
            },
            Request::ProfileRead { id: pid } => match self.store.read_document(&pid) {
                Ok(doc) => Response::Profile(doc),
                Err(e) => rpc_err(e),
            },
            Request::ProfileValidate { id: pid } => match self.store.diagnostics(&pid) {
                Ok(diags) => Response::Diagnostics(diags),
                Err(e) => rpc_err(e),
            },
            Request::ProfileSave { id: pid, expected_revision, content } => {
                match self.store.save(&pid, expected_revision, &content) {
                    Ok(revision) => {
                        self.hooks.publish(
                            "profile.saved",
                            None,
                            Some(&pid),
                            None,
                            serde_json::json!({"revision": revision}),
                        );
                        if pid == "global" {
                            // Local saves update the store cache directly, so the
                            // file watcher emits no change event; re-evaluate
                            // global-controlled subsystems immediately.
                            let st = Arc::clone(self);
                            tokio::spawn(async move {
                                st.reload_mcp_http().await;
                                st.reload_plugins().await;
                                st.reload_session_logging().await;
                            });
                        }
                        self.reload_triggers_on_profile(&pid);
                        self.refresh_session_naming(&pid);
                        self.schedule_auto_sync();
                        Response::Saved { revision }
                    }
                    Err(e) => rpc_err(e),
                }
            }
            Request::ProfileCreate { id: pid, content } => {
                match self.store.create(&pid, &content) {
                    Ok(revision) => {
                        self.hooks.publish(
                            "profile.saved",
                            None,
                            Some(&pid),
                            None,
                            serde_json::json!({"revision": revision}),
                        );
                        let _ = self.events.send(Event::ProfileChanged {
                            id: pid.clone(),
                            revision,
                        });
                        let diagnostics = self.store.diagnostics(&pid).unwrap_or_default();
                        let _ = self.events.send(Event::ProfileDiagnostics {
                            id: pid.clone(),
                            diagnostics,
                        });
                        if pid == "global" {
                            let st = Arc::clone(self);
                            tokio::spawn(async move {
                                st.reload_mcp_http().await;
                                st.reload_plugins().await;
                                st.reload_session_logging().await;
                            });
                        }
                        self.reload_triggers_on_profile(&pid);
                        self.refresh_session_naming(&pid);
                        self.schedule_auto_sync();
                        Response::Saved { revision }
                    }
                    Err(e) => rpc_err(e),
                }
            }
            Request::ProfileImport {
                file_name,
                content,
                id,
                force,
            } => match crate::profile_import::import_profile(&file_name, &content, id.as_deref(), force) {
                Ok(result) => {
                    let _ = self.events.send(Event::ProfileChanged {
                        id: result.id.clone(),
                        revision: 0,
                    });
                    let _ = self.events.send(Event::ProfileDiagnostics {
                        id: result.id.clone(),
                        diagnostics: result.diagnostics.clone(),
                    });
                    self.reload_triggers_on_profile(&result.id);
                    self.refresh_session_naming(&result.id);
                    self.schedule_auto_sync();
                    Response::ProfileImport(result)
                }
                Err(failure) => match failure.details {
                    Some(details) => error_with_details(failure.code, failure.message, details),
                    None => error(failure.code, failure.message),
                },
            },
            Request::ProfileDelete { id: pid } => {
                if pid == "global" {
                    return error("invalid_argument", "the global configuration cannot be deleted");
                }
                match self.store.delete(&pid) {
                    Ok(()) => {
                        let _ = self.events.send(Event::ProfileChanged {
                            id: pid.clone(),
                            revision: 0,
                        });
                        let _ = self.events.send(Event::ProfileDiagnostics {
                            id: pid.clone(),
                            diagnostics: Vec::new(),
                        });
                        if pid == "global" {
                            let st = Arc::clone(self);
                            tokio::spawn(async move {
                                st.reload_mcp_http().await;
                                st.reload_plugins().await;
                                st.reload_session_logging().await;
                            });
                        }
                        self.reload_triggers_on_profile(&pid);
                        self.refresh_session_naming(&pid);
                        self.schedule_auto_sync();
                        Response::Ok
                    }
                    Err(e) => rpc_err(e),
                }
            }
            Request::ProfileWatch => Response::Ok,
            Request::SessionOpen { profile_id, background } => {
                let previous_focus = self.supervisor.focused_session();
                let options = OpenSessionOptions {
                    retain_failed: conn.source == Some(ClientSource::Gui),
                    ..Default::default()
                };
                let response = self
                    .session_open_with_options(&profile_id, options)
                    .await;
                if !background {
                    match &response {
                        Response::Session(info) => {
                            self.focus_opened_session(previous_focus.as_deref(), info)
                        }
                        Response::Error {
                            details: Some(details),
                            ..
                        } => {
                            if let Some(info) = retained_session_from_details(details) {
                                self.focus_opened_session(previous_focus.as_deref(), &info);
                            }
                        }
                        _ => {}
                    }
                }
                response
            }
            Request::SessionOpenDirectory { directory } => {
                let previous_focus = self.supervisor.focused_session();
                let response = self.session_open_directory(&directory).await;
                if let Response::Session(info) = &response {
                    self.focus_opened_session(previous_focus.as_deref(), info);
                }
                response
            }
            Request::SessionList => Response::Sessions(self.supervisor.list()),
            Request::SessionClose { session_id } => match self.supervisor.close(&session_id).await {
                Ok(()) => {
                    self.sftp.close_session(&session_id).await;
                    self.persist_runtime_state();
                    Response::Ok
                }
                Err(e) => rpc_err(e),
            },
            Request::SessionRename { session_id, alias } => {
                let normalized = match alias.as_deref() {
                    None => None,
                    Some(raw) => {
                        let trimmed = raw.trim();
                        if trimmed.is_empty() {
                            return error(
                                "invalid_argument",
                                "alias must not be empty; pass null/omit alias to clear it",
                            );
                        }
                        if trimmed.chars().count() > 128
                            || trimmed.chars().any(char::is_control)
                        {
                            return error(
                                "invalid_argument",
                                "alias must be at most 128 characters without control characters",
                            );
                        }
                        Some(trimmed.to_string())
                    }
                };
                match self.supervisor.rename(&session_id, normalized.as_deref()) {
                    Ok(info) => {
                        self.persist_runtime_state();
                        info!(
                            session = %info.id,
                            alias_present = info.alias.is_some(),
                            "session renamed"
                        );
                        Response::SessionRenamed(info)
                    }
                    Err(e) => rpc_err(e),
                }
            }
            Request::SessionFocus { session_id } => {
                let previous = self.supervisor.focused_session();
                match self.supervisor.focus(session_id.as_deref()) {
                    Ok(Some(id)) => match self.supervisor.get_info(&id) {
                        Some(session) => {
                            if session_id.is_some() && previous.as_deref() != Some(id.as_str()) {
                                self.hooks.publish(
                                    "session.focus_changed",
                                    Some(&id),
                                    Some(&session.profile_id),
                                    None,
                                    serde_json::json!({"focused": true}),
                                );
                            }
                            Response::SessionFocus {
                                focused: true,
                                session_id: Some(id),
                                session: Some(session),
                            }
                        }
                        None => Response::SessionFocus {
                            focused: false,
                            session_id: None,
                            session: None,
                        },
                    },
                    Ok(None) => Response::SessionFocus {
                        focused: false,
                        session_id: None,
                        session: None,
                    },
                    Err(e) => rpc_err(e),
                }
            }
            Request::SessionInput { session_id, target, data_base64, source } => {
                let bytes = match BASE64.decode(data_base64.as_bytes()) {
                    Ok(b) => b,
                    Err(e) => return error("invalid_base64", format!("invalid base64 input: {e}")),
                };
                let plugin_id = conn.plugin.as_ref().map(|b| b.plugin_id.clone());
                // A bound plugin connection cannot spoof another audit source.
                let effective_source = if plugin_id.is_some() {
                    ClientSource::Plugin
                } else {
                    source
                };
                let byte_len = bytes.len();
                let target_text = target_label(&target);
                if let Some(pid) = &plugin_id {
                    self.hooks.note_plugin_operation(pid, &session_id);
                }
                match self
                    .supervisor
                    .input(&session_id, &target, bytes, effective_source)
                    .await
                {
                    Ok(_audit) => {
                        let profile_id = self
                            .supervisor
                            .get_info(&session_id)
                            .map(|info| info.profile_id);
                        self.hooks.publish(
                            "session.input",
                            Some(&session_id),
                            profile_id.as_deref(),
                            plugin_id.as_deref(),
                            serde_json::json!({
                                "bytes": byte_len,
                                "source": source_label(Some(effective_source)),
                                "target": target_text,
                            }),
                        );
                        Response::Ok
                    }
                    Err(e) => rpc_err(e),
                }
            }
            Request::SessionResize { session_id, cols, rows, pixel_width, pixel_height } => {
                match self.supervisor.resize(&session_id, cols, rows, pixel_width, pixel_height).await {
                    Ok(()) => Response::Ok,
                    Err(e) => rpc_err(e),
                }
            }
            Request::SessionReconnect { session_id } => {
                match self.supervisor.reconnect(&session_id).await {
                    Ok(session) => {
                        info!(
                            session = %session.id,
                            profile = %session.profile_id,
                            state = ?session.state,
                            "session reconnect requested"
                        );
                        self.sftp.close_session(&session.id).await;
                        Response::SessionReconnect { accepted: true, session }
                    }
                    Err(e) => rpc_err(e),
                }
            }
            Request::SessionClear { session_id } => {
                match self.supervisor.clear_screen(&session_id).await {
                    Ok(()) => Response::Ok,
                    Err(e) => rpc_err(e),
                }
            }
            Request::SessionStats { session_id } => match self.supervisor.stats(&session_id).await {
                Ok(stats) => Response::SessionStats { session_id, stats },
                Err(e) => rpc_err(e),
            },
            Request::SessionLogging { session_id, enabled } => {
                match self.session_logging(&session_id, enabled).await {
                    Ok(recording) => {
                        info!(session = %session_id, recording, "session logging updated");
                        if enabled.is_some() {
                            self.persist_runtime_state();
                        }
                        Response::SessionLogging { session_id, recording }
                    }
                    Err(response) => response,
                }
            }
            Request::SessionSubscribe { session_id, last_seq } => {
                if last_seq == 0 {
                    return match self.supervisor.snapshot(&session_id).await {
                        Ok(snap) => Response::Snapshot(snap),
                        Err(e) => rpc_err(e),
                    };
                }
                match self.supervisor.deltas_since(&session_id, last_seq).await {
                    Ok((deltas, needs_snapshot)) => {
                        if needs_snapshot {
                            match self.supervisor.snapshot(&session_id).await {
                                Ok(snap) => return Response::Snapshot(snap),
                                Err(e) => return rpc_err(e),
                            }
                        }
                        for d in deltas {
                            let _ = outbound.send(Message::Event(Event::TerminalDelta(d)));
                        }
                        Response::Ok
                    }
                    Err(e) => rpc_err(e),
                }
            }
            Request::SessionSnapshot { session_id } => match self.supervisor.snapshot(&session_id).await {
                Ok(snap) => Response::Snapshot(snap),
                Err(e) => rpc_err(e),
            },
            Request::SessionHistory { session_id, max_lines } => {
                match self.supervisor.history(&session_id, max_lines).await {
                    Ok(history) => Response::History(fit_history_frame(history)),
                    Err(e) => rpc_err(e),
                }
            }
            Request::SessionSnapshotSlice { session_id, start_row, max_rows } => {
                match self.supervisor.snapshot_slice(&session_id, start_row, max_rows).await {
                    Ok(slice) => Response::SnapshotSlice(slice),
                    Err(e) => rpc_err(e),
                }
            }
            Request::SessionSetVisible { .. } => Response::Ok,
            Request::SystemMetrics => Response::Metrics(self.metrics.snapshot()),
            Request::SessionRead { session_id, max_lines, max_bytes, filter } => {
                self.session_read(&session_id, max_lines, max_bytes, filter.as_deref()).await
            }
            Request::SessionLogsList => {
                let dir = self.session_logs_dir();
                Response::SessionLogsList(crate::session_logs::list_session_logs(&dir, None))
            }
            Request::SessionLogsRead { file, max_lines, strip_ansi } => {
                let dir = self.session_logs_dir();
                match crate::session_logs::read_session_log(&dir, &file, max_lines, strip_ansi) {
                    Ok(result) => Response::SessionLogsRead(result),
                    Err((code, message)) => error(&code, &message),
                }
            }
            Request::SessionLogsSearch {
                query,
                case_sensitive,
                file,
                max_matches,
                context_lines,
                offset,
                strip_ansi,
            } => {
                let dir = self.session_logs_dir();
                match crate::session_logs::search_session_logs(
                    &dir,
                    &query,
                    case_sensitive,
                    file.as_deref(),
                    max_matches,
                    context_lines,
                    offset,
                    strip_ansi,
                ) {
                    Ok(result) => Response::SessionLogsSearch(result),
                    Err((code, message)) => error(&code, &message),
                }
            }
            Request::HooksSubscribe { events, session_id, profile_id } => {
                let Some(binding) = conn.plugin.as_ref() else {
                    return error(
                        "permission_denied",
                        "hooks.subscribe requires a plugin connection bound with plugin.hello",
                    );
                };
                let Some(outbox) = conn.outbox.as_ref() else {
                    return error(
                        "internal_error",
                        "hooks.subscribe requires an IPC connection with an outbox",
                    );
                };
                let access = match self.plugins.access(&self.store, &binding.plugin_id) {
                    Ok(a) => a,
                    Err((code, message)) => return error(code, message),
                };
                if !access.may_operate("hooks.subscribe") {
                    return error(
                        "permission_denied",
                        format!(
                            "plugin '{}' is not granted operation 'hooks.subscribe'",
                            binding.plugin_id
                        ),
                    );
                }
                let granted: std::collections::BTreeSet<String> = if events.is_empty() {
                    access.permissions.events.iter().cloned().collect()
                } else {
                    let mut set = std::collections::BTreeSet::new();
                    for raw in &events {
                        let name = raw.trim();
                        if !rabby_protocol::is_known_plugin_event(name)
                            || !access.may_subscribe(name)
                        {
                            return error(
                                "permission_denied",
                                format!(
                                    "plugin '{}' is not granted hook event '{name}' (declare it in manifest permissions.events and grant it in global.yaml)",
                                    binding.plugin_id
                                ),
                            );
                        }
                        set.insert(name.to_string());
                    }
                    set
                };
                if granted.is_empty() {
                    return error(
                        "permission_denied",
                        format!(
                            "plugin '{}' has no granted hook events (declare permissions.events and grant them in global.yaml)",
                            binding.plugin_id
                        ),
                    );
                }
                let session_filter = session_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let profile_filter = profile_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                self.hooks.subscribe(
                    conn.conn_id,
                    &binding.plugin_id,
                    HookFilter::new(granted.clone(), session_filter, profile_filter),
                    Arc::clone(outbox),
                );
                let events: Vec<String> = granted.into_iter().collect();
                Response::HooksSubscribed { events }
            }
            Request::HooksUnsubscribe => {
                self.hooks.unsubscribe(conn.conn_id);
                Response::Ok
            }
            Request::PluginList => {
                // Rescan plugin directories on demand so dropping a plugin
                // folder into `<data-root>/plugins` shows up in the settings
                // list without restarting Core.
                self.plugins.reload(&self.store).await;
                Response::PluginList {
                    plugins: self.plugins.statuses(&self.store),
                }
            }
            Request::PluginStatus { plugin_id } => match self.plugins.status(&self.store, &plugin_id) {
                Some(status) => Response::PluginStatus(status),
                None => error(
                    "plugin_not_found",
                    format!("plugin '{plugin_id}' is not installed or discovered"),
                ),
            },
            Request::PluginAction { plugin_id, action_id, session_id, args } => {
                let caller = source_label(conn.source);
                match self
                    .plugins
                    .invoke_action(&self.store, &plugin_id, &action_id, session_id, args, caller)
                    .await
                {
                    Ok(result) => Response::PluginAction(result),
                    Err((code, message)) => error(code, message),
                }
            }
            Request::PluginHello { .. } => error(
                "permission_denied",
                "plugin.hello is handled during connection initialization",
            ),
            Request::DataPlaneAttach { .. } | Request::DataPlaneDetach { .. } => error(
                "data_plane_unavailable",
                "shared-memory data plane attach is only available on a client IPC connection",
            ),
            Request::CommandRun { profile_id, command_id, args, target, source } => {
                self.command_run(&profile_id, &command_id, &args, &target, source).await
            }
            Request::McpHttpStatus => Response::McpHttpStatus {
                servers: vec![self.mcp_http.status()],
            },
            Request::McpHttpControl { action } => match self.mcp_http.control(&self.store, &action).await {
                Ok(status) => Response::McpHttpStatus {
                    servers: vec![status],
                },
                Err((code, message)) => error(code, message),
            },
            Request::SyncStatus => Response::SyncStatus(self.sync.status(&self.store)),
            Request::SyncRun => match self.sync.run(&self.store, &self.events).await {
                Ok(status) => {
                    if status.uploaded + status.downloaded + status.deleted_local + status.deleted_remote > 0 {
                        self.reload_global_subsystems().await;
                    }
                    Response::SyncStatus(status)
                }
                Err((code, message)) => error(code, message),
            },
            Request::SyncSetPassword { password } => {
                match self
                    .sync
                    .set_password(&self.store, password.expose(), &self.events)
                    .await
                {
                    Ok(status) => Response::SyncStatus(status),
                    Err((code, message)) => error(code, message),
                }
            }
            Request::SftpOpen { session_id } => match self.sftp_connect_spec(&session_id).await {
                Ok((spec, resolver)) => match self.sftp.open(&session_id, &spec, &resolver).await {
                    Ok((path, files)) => Response::SftpListed {
                        session_id,
                        path,
                        files,
                    },
                    Err(e) => e.into_response(),
                },
                Err(e) => e.into_response(),
            },
            Request::SftpClose { session_id } => {
                self.sftp.close_session(&session_id).await;
                Response::Ok
            }
            Request::SftpList { session_id, path } => match self.sftp.list(&session_id, &path).await {
                Ok(files) => Response::SftpListed {
                    session_id,
                    path,
                    files,
                },
                Err(e) => e.into_response(),
            },
            Request::SftpMkdir { session_id, path } => match self.sftp.mkdir(&session_id, &path).await {
                Ok(()) => Response::Ok,
                Err(e) => e.into_response(),
            },
            Request::SftpRename { session_id, from, to, overwrite } => {
                match self.sftp.rename(&session_id, &from, &to, overwrite).await {
                    Ok(()) => Response::Ok,
                    Err(e) => e.into_response(),
                }
            }
            Request::SftpDelete { session_id, path, recursive } => {
                match self.sftp.delete(&session_id, &path, recursive).await {
                    Ok(()) => Response::Ok,
                    Err(e) => e.into_response(),
                }
            }
            Request::SftpUpload { session_id, local_paths, remote_dir, overwrite } => {
                match self.sftp.upload(&session_id, &local_paths, &remote_dir, overwrite).await {
                    Ok(transfer) => Response::SftpTransfer { transfer },
                    Err(e) => e.into_response(),
                }
            }
            Request::SftpDownload { session_id, remote_paths, local_dir, overwrite } => {
                match self.sftp.download(&session_id, &remote_paths, &local_dir, overwrite).await {
                    Ok(transfer) => Response::SftpTransfer { transfer },
                    Err(e) => e.into_response(),
                }
            }
            Request::SftpStageDownload { session_id, remote_paths } => {
                match self.sftp.stage_download(&session_id, &remote_paths).await {
                    Ok(entries) => Response::SftpStaged { entries },
                    Err(e) => e.into_response(),
                }
            }
            Request::SftpCancel { session_id, transfer_id } => {
                match self.sftp.cancel(&session_id, &transfer_id) {
                    Ok(()) => Response::Ok,
                    Err(e) => e.into_response(),
                }
            }
            Request::SftpTransfers { session_id } => Response::SftpTransfers {
                transfers: self.sftp.active_transfers(&session_id),
            },
            Request::ScpUpload { session_id, local_paths, remote_target, recursive, preserve_times } => {
                match self.sftp_connect_spec(&session_id).await {
                    Ok((spec, resolver)) => match self.sftp.scp_upload(
                        &session_id, &spec, &resolver, &local_paths, &remote_target, recursive, preserve_times,
                    ).await {
                        Ok(transfer) => Response::SftpTransfer { transfer },
                        Err(e) => e.into_response(),
                    },
                    Err(e) => e.into_response(),
                }
            }
            Request::ScpDownload { session_id, remote_paths, local_target, recursive } => {
                match self.sftp_connect_spec(&session_id).await {
                    Ok((spec, resolver)) => match self.sftp.scp_download(
                        &session_id, &spec, &resolver, &remote_paths, &local_target, recursive,
                    ).await {
                        Ok(transfer) => Response::SftpTransfer { transfer },
                        Err(e) => e.into_response(),
                    },
                    Err(e) => e.into_response(),
                }
            }
        }
    }

    /// Build the SSH spawn spec + secret resolver for an existing SSH session.
    /// Reuses `adapter-ssh`'s profile parsing so SFTP authentication, host key
    /// checks, proxy and jump host handling match the terminal session exactly.
    async fn sftp_connect_spec(
        &self,
        session_id: &str,
    ) -> Result<(SshSpawnSpec, rabby_secrets::SecretResolver), crate::sftp::SftpRpcError> {
        use crate::sftp::SftpRpcError;
        let info = self.supervisor.get_info(session_id).ok_or_else(|| {
            SftpRpcError::new("sftp_unavailable", "session not found")
        })?;
        if info.connection_type != ConnectionType::Ssh {
            return Err(SftpRpcError::new(
                "sftp_unavailable",
                "SFTP is only available for SSH sessions",
            ));
        }
        let resolved = self.store.resolve(&info.profile_id).map_err(|e| {
            SftpRpcError::new("sftp_unavailable", format!("cannot resolve SSH Profile: {e}"))
        })?;
        let resolve_profile = |id: &str| -> Result<rabby_profile::Profile, String> {
            self.store
                .resolve(id)
                .map(|r| r.profile)
                .map_err(|e| e.to_string())
        };
        let spec = SshSpawnSpec::from_profile_with_resolver(
            &resolved.profile,
            80,
            24,
            &resolve_profile,
        )
        .map_err(|e| SftpRpcError::new("sftp_connect_failed", e.to_string()))?;
        Ok((spec, rabby_secrets::SecretResolver::default()))
    }

    async fn session_open_with_options(
        self: &Arc<Self>,
        profile_id: &str,
        options: OpenSessionOptions,
    ) -> Response {
        let resolved = match self.store.resolve(profile_id) {
            Ok(r) => r,
            Err(e) => return rpc_err(e),
        };
        let connection_type = match resolved.profile.connection.as_ref() {
            Some(ConnectionConfig::Local { .. }) => ConnectionType::Local,
            Some(ConnectionConfig::Ssh { .. }) => ConnectionType::Ssh,
            Some(ConnectionConfig::Wsl { .. }) => ConnectionType::Wsl,
            Some(ConnectionConfig::Serial { .. }) => ConnectionType::Serial,
            Some(ConnectionConfig::Telnet { .. }) => ConnectionType::Telnet,
            None => {
                return error("unsupported_connection", "Profile has no connection section");
            }
        };
        match connection_type {
            ConnectionType::Local => self.open_local_session(profile_id, &resolved.profile, &options),
            ConnectionType::Ssh => {
                self.open_ssh_session(profile_id, &resolved.profile, &options)
                    .await
            }
            ConnectionType::Wsl => {
                self.open_wsl_session(profile_id, &resolved.profile, &options)
                    .await
            }
            ConnectionType::Serial => {
                self.open_serial_session(profile_id, &resolved.profile, &options)
                    .await
            }
            ConnectionType::Telnet => {
                self.open_telnet_session(profile_id, &resolved.profile, &options)
                    .await
            }
        }
    }

    /// Build the supervisor creation options (naming metadata + restore
    /// overrides) shared by all session open paths.
    fn session_create_options_for(
        profile: &rabby_profile::Profile,
        options: &OpenSessionOptions,
        middleware: SessionMiddleware,
        history_lines: usize,
    ) -> SessionCreateOptions {
        let profile_name = profile
            .name
            .clone()
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
            .or_else(|| Some(profile.id.clone()));
        SessionCreateOptions {
            explicit_id: options.explicit_id.clone(),
            alias: options.alias.clone(),
            profile_name,
            middleware,
            history_lines,
        }
    }

    /// Focus a newly opened session and publish the focus hook event when the
    /// focused session actually changed.
    fn focus_opened_session(
        &self,
        previous_focus: Option<&str>,
        info: &rabby_protocol::SessionInfo,
    ) {
        if let Err(e) = self.supervisor.focus(Some(&info.id)) {
            warn!(session = %info.id, error = %e, "failed to focus newly opened session");
        } else if previous_focus != Some(info.id.as_str()) {
            self.hooks.publish(
                "session.focus_changed",
                Some(&info.id),
                Some(&info.profile_id),
                None,
                serde_json::json!({"focused": true}),
            );
        }
    }

    /// Select the local shell profile for Shell integration folder launches:
    /// use `workspace.default_profile` when it is a local terminal profile;
    /// otherwise fall back to a detected concrete local shell (PowerShell/CMD,
    /// PowerShell 7, Git Bash, Bash), then the first valid local profile.
    fn shell_integration_profile(&self) -> Option<(String, rabby_profile::Profile)> {
        let mut candidates: Vec<String> = Vec::new();
        if let Some(id) = self
            .store
            .resolve("global")
            .ok()
            .and_then(|resolved| resolved.profile.workspace)
            .and_then(|workspace| workspace.default_profile)
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty())
        {
            candidates.push(id);
        }
        let auto_shells = [
            "auto-shell-powershell",
            "auto-shell-pwsh",
            "auto-shell-cmd",
            "auto-shell-zsh",
            "auto-shell-fish",
        ];
        #[cfg(windows)]
        let concrete_shells: &[&str] = &["windows-pwsh", "git-bash", "local-bash"];
        #[cfg(not(windows))]
        let concrete_shells: &[&str] = &["local-bash", "git-bash", "windows-pwsh"];
        for id in auto_shells.iter().chain(concrete_shells.iter()) {
            if !candidates.iter().any(|existing| existing.as_str() == *id) {
                candidates.push((*id).to_string());
            }
        }
        for id in &candidates {
            if let Ok(resolved) = self.store.resolve(id) {
                if matches!(resolved.profile.connection, Some(ConnectionConfig::Local { .. })) {
                    return Some((id.clone(), resolved.profile));
                }
            }
        }
        for summary in self.store.list_summaries() {
            if candidates.iter().any(|id| id == &summary.id) {
                continue;
            }
            if let Ok(resolved) = self.store.resolve(&summary.id) {
                if matches!(resolved.profile.connection, Some(ConnectionConfig::Local { .. })) {
                    return Some((summary.id, resolved.profile));
                }
            }
        }
        None
    }

    /// Shell integration: open a local terminal starting in `directory`.
    async fn session_open_directory(self: &Arc<Self>, directory: &str) -> Response {
        let dir = directory.trim();
        if dir.is_empty() {
            return error("invalid_argument", "directory must not be empty");
        }
        if !std::path::Path::new(dir).is_dir() {
            return error(
                "invalid_argument",
                format!("directory does not exist or is not a directory: {dir}"),
            );
        }
        let Some((profile_id, profile)) = self.shell_integration_profile() else {
            return error(
                "profile_not_found",
                "no local shell profile is available for opening a directory",
            );
        };
        self.open_local_session_with_cwd(
            &profile_id,
            &profile,
            Some(dir),
            &OpenSessionOptions::default(),
        )
    }

    /// Tabby `clearServiceMessagesOnConnect` effective default: SSH profiles
    /// default to true (clear viewport/scrollback after a new connection is
    /// open); Serial/Telnet/Local/WSL default to false (keep old output).
    /// Explicit `clear_service_messages_on_connect` in the Profile wins.
    fn effective_clear_service_messages_on_connect(profile: &rabby_profile::Profile) -> bool {
        profile.clear_service_messages_on_connect.unwrap_or(matches!(
            profile.connection.as_ref(),
            Some(ConnectionConfig::Ssh { .. })
        ))
    }

    /// Build a manual-only reconnect setup (local PTY / WSL): the connect
    /// factory supports `session.reconnect`, while automatic transport retry is
    /// disabled regardless of `runtime.reconnect`.
    fn manual_reconnect_setup(
        profile: &rabby_profile::Profile,
        make: impl Fn() -> IoConnectFuture + Send + Sync + 'static,
    ) -> ReconnectSetup {
        ReconnectSetup {
            policy: ReconnectPolicy::disabled(),
            factory: Arc::new(make),
            clear_on_connect: Self::effective_clear_service_messages_on_connect(profile),
        }
    }

    /// Build a [`ReconnectSetup`] for any adapter. All sessions keep a connect
    /// factory so `session.reconnect` works for local PTY, WSL, SSH, Serial and
    /// Telnet; automatic transport reconnect still follows `runtime.reconnect`.
    fn reconnect_setup(
        profile: &rabby_profile::Profile,
        make: impl Fn() -> IoConnectFuture + Send + Sync + 'static,
    ) -> ReconnectSetup {
        let cfg = profile.runtime.as_ref().and_then(|r| r.reconnect.as_ref());
        ReconnectSetup {
            policy: ReconnectPolicy::from_config(cfg),
            factory: Arc::new(make),
            clear_on_connect: Self::effective_clear_service_messages_on_connect(profile),
        }
    }

    /// Effective terminal scrollback line capacity for a Profile: explicit
    /// `terminal.scrollback_lines` wins, otherwise `global.terminal.scrollback_lines`
    /// (default 10000, valid range 1000–100000). The terminal model still
    /// applies the per-session memory budget cap.
    fn effective_scrollback_lines(&self, profile: &rabby_profile::Profile) -> usize {
        let global = self
            .store
            .resolve("global")
            .ok()
            .and_then(|resolved| resolved.profile.terminal)
            .and_then(|terminal| terminal.scrollback_lines);
        let profile_value = profile
            .terminal
            .as_ref()
            .and_then(|terminal| terminal.scrollback_lines);
        rabby_profile::effective_scrollback_lines(global, profile_value)
    }


    /// Resolve the effective session log configuration for a terminal Profile:
    /// `global.logging` + `global.logging.sessions` overlaid with the Profile's
    /// `runtime.logging` (docs/08 §4). `force_enabled` is used by the live
    /// status-bar recording toggle: it enables output recording with input
    /// recording forced off (never capture typed secrets).
    fn resolve_session_log(
        &self,
        profile: Option<&rabby_profile::Profile>,
        force_enabled: bool,
    ) -> rabby_logging::ResolvedSessionLog {
        let global_logging = match self.store.resolve("global") {
            Ok(resolved) => resolved.profile.logging.unwrap_or_default(),
            Err(err) => {
                // Never silently fall back to default log paths when the
                // global Profile cannot be resolved (a schema/parse regression
                // would otherwise redirect session logs without any trace).
                warn!(error = %err, "failed to resolve global logging config; using defaults");
                Default::default()
            }
        };
        let terminal_override = profile.and_then(|p| p.runtime.as_ref().and_then(|r| r.logging.as_ref()));
        let profile_id = profile.map(|p| p.id.as_str()).unwrap_or("");
        let profile_group = profile.and_then(|p| self.effective_profile_binding_group(p));
        let profile_group_ref = profile_group.as_deref();
        let mut resolved = global_logging.resolve_session_log_for(
            terminal_override,
            profile_id,
            profile_group_ref,
        );
        // Built-in / imported Profiles stay off by default even when
        // `logging.sessions.enabled` is on; recording must be opted in
        // explicitly via group/profile defaults (or runtime.logging).
        if profile_group_ref.is_some_and(rabby_profile::is_virtual_profile_group) {
            let explicit_group = profile_group_ref.is_some_and(|group| {
                global_logging.sessions.group_defaults.contains_key(group)
            });
            let explicit_profile = !profile_id.is_empty()
                && global_logging.sessions.profile_defaults.contains_key(profile_id);
            let explicit_override = terminal_override.is_some_and(|over| {
                over.enabled.is_some() || over.output == Some(true) || over.input == Some(true)
            });
            if !explicit_group && !explicit_profile && !explicit_override {
                resolved.enabled = false;
            }
        }
        if force_enabled {
            resolved.enabled = true;
            resolved.output = true;
            resolved.input = false;
        }
        resolved
    }

    /// Directory holding recorded session logs (global logging config, the
    /// same resolution used when opening a log sink). Read-only query RPCs
    /// only ever access files below this directory.
    fn session_logs_dir(&self) -> std::path::PathBuf {
        self.resolve_session_log(None, false).resolve_dir()
    }

    /// Build a deferred session-log sink opener for the native Core logging
    /// feature (docs/08 §5). Returns `None` when logging is not enabled for the
    /// Profile. No plugin/provider indirection is involved.
    fn session_log_opener(
        &self,
        profile: Option<&rabby_profile::Profile>,
        force_enabled: bool,
    ) -> Option<rabby_session::SessionLogOpener> {
        let config = self.resolve_session_log(profile, force_enabled);
        if !config.enabled {
            return None;
        }
        Some(Box::new(move |session_id: &str, profile_id: &str| {
            rabby_logging::SessionLogSink::new(session_id, profile_id, config.clone())
                .map(|sink| Box::new(sink) as Box<dyn rabby_logging::SessionLogTarget>)
                .map_err(|e| format!("session logging error: {e}"))
        }))
    }

    async fn session_logging(
        &self,
        session_id: &str,
        enabled: Option<bool>,
    ) -> Result<bool, Response> {
        let Some(info) = self.supervisor.get_info(session_id) else {
            return Err(rpc_err(rabby_session::SessionError::NotFound(session_id.to_string())));
        };
        match enabled {
            None => self
                .supervisor
                .logging_status(session_id)
                .await
                .map_err(rpc_err),
            Some(flag) => {
                if flag && !self.session_logging_feature_enabled() {
                    return Err(error(
                        "logging_disabled",
                        "session logging is disabled in global configuration",
                    ));
                }
                let profile = if flag {
                    self.store.resolve(&info.profile_id).ok().map(|r| r.profile)
                } else {
                    None
                };
                if flag && profile.is_none() {
                    return Err(error(
                        "not_found",
                        format!("profile '{}' not found", info.profile_id),
                    ));
                }
                let sink = if flag {
                    let config = self.resolve_session_log(profile.as_ref(), true);
                    let sink = rabby_logging::SessionLogSink::new(
                        &info.id,
                        &info.profile_id,
                        config,
                    )
                    .map_err(|e| error("session_log_error", e.to_string()))?;
                    Some(Box::new(sink) as Box<dyn rabby_logging::SessionLogTarget>)
                } else {
                    None
                };
                self.supervisor
                    .set_logging(session_id, flag, sink)
                    .await
                    .map_err(rpc_err)
            }
        }
    }

    fn open_local_session(
        self: &Arc<Self>,
        profile_id: &str,
        profile: &rabby_profile::Profile,
        options: &OpenSessionOptions,
    ) -> Response {
        self.open_local_session_with_cwd(profile_id, profile, None, options)
    }

    fn open_local_session_with_cwd(
        self: &Arc<Self>,
        profile_id: &str,
        profile: &rabby_profile::Profile,
        cwd_override: Option<&str>,
        options: &OpenSessionOptions,
    ) -> Response {
        let mut spec = match PtySpawnSpec::from_profile_with_cwd(profile, 80, 24, cwd_override) {
            Ok(s) => s,
            Err(e) => return rpc_err(e),
        };
        // Windows terminal identification (docs/03 §5 `profiles.terminal_identification`,
        // matching Tabby's Windows shell env vars).
        #[cfg(windows)]
        {
            match self
                .store
                .global_profiles_config()
                .terminal_identification
            {
                Some(TerminalIdentification::Wt) => {
                    spec.env.insert("WT_SESSION".to_string(), "0".to_string());
                }
                Some(TerminalIdentification::Cygwin) => {
                    spec.env.insert("TERM".to_string(), "cygwin".to_string());
                }
                None => {}
            }
        }
        let revision = self.profile_revision(profile_id);
        let session_log = self.session_log_opener(Some(profile), false);
        let reconnect = {
            let spec = spec.clone();
            Self::manual_reconnect_setup(profile, move || {
                let spec = spec.clone();
                Box::pin(async move {
                    LocalPtyAdapter::spawn(&spec)
                        .map(|a| Box::new(a) as Box<dyn TerminalIo>)
                        .map_err(std::io::Error::other)
                }) as IoConnectFuture
            })
        };
        let scrollback_lines = self.effective_scrollback_lines(profile);
        let middleware = self.session_middleware_for(profile_id, profile);
        let create_options = Self::session_create_options_for(
            profile,
            options,
            middleware,
            scrollback_lines,
        );
        let info = match self.supervisor.create_session(
            profile_id,
            ConnectionType::Local,
            revision,
            80,
            24,
            Some(reconnect),
            session_log,
            create_options,
            || Ok(Box::new(
                LocalPtyAdapter::spawn(&spec).map_err(std::io::Error::other)?,
            )),
        ) {
            Ok(i) => i,
            Err(e) => return rpc_err(e),
        };
        self.finish_session_open(&info, profile_id);
        Response::Session(info)
    }

    /// Open a WSL session (Windows-only): `wsl.exe` runs inside a ConPTY.
    /// WSL has no independent transport layer, so no reconnect factory is
    /// wired (docs/03 §10, docs/05 §10.1): process exit => `Closed`.
    async fn open_wsl_session(
        self: &Arc<Self>,
        profile_id: &str,
        profile: &rabby_profile::Profile,
        options: &OpenSessionOptions,
    ) -> Response {
        let spec = match WslSpawnSpec::from_profile(profile, 80, 24) {
            Ok(s) => s,
            Err(e) => return wsl_error(e),
        };
        // Preflight through `wsl.exe --list --quiet` (docs/05 §5.2) so an
        // unknown distribution is reported as `wsl_open_failed` before a PTY
        // is allocated.
        if let Some(distro) = spec.distro.clone() {
            match tokio::task::spawn_blocking(move || rabby_adapter_wsl::ensure_distro_exists(&distro)).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => return wsl_error(e),
                Err(join_err) => {
                    return error(
                        "wsl_open_failed",
                        format!("WSL preflight task failed: {join_err}"),
                    );
                }
            }
        }
        let spawn_spec = spec.clone();
        let adapter = match tokio::task::spawn_blocking(move || WslAdapter::spawn(&spawn_spec)).await {
            Ok(Ok(a)) => a,
            Ok(Err(e)) => {
                warn!(
                    profile = %profile_id,
                    code = e.code(),
                    distro = ?spec.distro,
                    "WSL session open failed: {e}"
                );
                return wsl_error(e);
            }
            Err(join_err) => {
                return error(
                    "wsl_open_failed",
                    format!("WSL spawn task failed: {join_err}"),
                );
            }
        };
        let revision = self.profile_revision(profile_id);
        let session_log = self.session_log_opener(Some(profile), false);
        let reconnect = {
            let spec = spec.clone();
            Self::manual_reconnect_setup(profile, move || {
                let spec = spec.clone();
                Box::pin(async move {
                    tokio::task::spawn_blocking(move || WslAdapter::spawn(&spec))
                        .await
                        .map_err(std::io::Error::other)?
                        .map(|a| Box::new(a) as Box<dyn TerminalIo>)
                        .map_err(std::io::Error::other)
                }) as IoConnectFuture
            })
        };
        let scrollback_lines = self.effective_scrollback_lines(profile);
        let middleware = self.session_middleware_for(profile_id, profile);
        let create_options = Self::session_create_options_for(
            profile,
            options,
            middleware,
            scrollback_lines,
        );
        let info = match self.supervisor.create_session(
            profile_id,
            ConnectionType::Wsl,
            revision,
            80,
            24,
            Some(reconnect),
            session_log,
            create_options,
            || Ok(Box::new(adapter)),
        ) {
            Ok(i) => i,
            Err(e) => return rpc_err(e),
        };
        self.finish_session_open(&info, profile_id);
        Response::Session(info)
    }

    /// Open an SSH session. The network handshake is async, while
    /// `SessionSupervisor::create` takes a synchronous factory: connect here on
    /// the async runtime and hand the already-connected adapter to the factory
    /// (no `block_on` inside a runtime).
    async fn open_ssh_session(
        self: &Arc<Self>,
        profile_id: &str,
        profile: &rabby_profile::Profile,
        options: &OpenSessionOptions,
    ) -> Response {
        let resolve_profile = |id: &str| -> Result<rabby_profile::Profile, String> {
            self.store
                .resolve(id)
                .map(|resolved| resolved.profile)
                .map_err(|e| e.to_string())
        };
        let spec = match SshSpawnSpec::from_profile_with_resolver(
            profile,
            80,
            24,
            &resolve_profile,
        ) {
            Ok(s) => s,
            Err(e) => return ssh_error(e),
        };
        let revision = self.profile_revision(profile_id);
        let progress = ConnectProgressEmitter::new(
            self.events.clone(),
            format!("{}@{}:{}", spec.username, spec.host, spec.port),
        );
        let reconnect = {
            let spec = spec.clone();
            let emitter = Arc::clone(&progress);
            Self::reconnect_setup(profile, move || {
                let spec = spec.clone();
                let emitter = Arc::clone(&emitter);
                Box::pin(async move {
                    let callback = emitter.ssh_callback();
                    match SshAdapter::connect_with_progress(
                        &spec,
                        &rabby_secrets::SecretResolver::default(),
                        Some(callback),
                    )
                    .await
                    {
                        Ok(adapter) => {
                            emitter.connected();
                            Ok(Box::new(adapter) as Box<dyn TerminalIo>)
                        }
                        Err(error) => {
                            let code = error.code();
                            let message = error.to_string();
                            emitter.failed(code, message.clone());
                            Err(std::io::Error::other(message))
                        }
                    }
                }) as IoConnectFuture
            })
        };
        let session_log = self.session_log_opener(Some(profile), false);
        let middleware = self.session_middleware_for(profile_id, profile);
        let scrollback_lines = self.effective_scrollback_lines(profile);
        let create_options = Self::session_create_options_for(
            profile,
            options,
            middleware,
            scrollback_lines,
        );
        let adapter = match SshAdapter::connect(&spec).await {
            Ok(a) => a,
            Err(e) => {
                warn!(
                    profile = %profile_id,
                    code = e.code(),
                    host = %spec.host,
                    port = spec.port,
                    "SSH session open failed: {e}"
                );
                if options.retain_failed {
                    let code = e.code();
                    let message = e.to_string();
                    let extra = ssh_error_details(&e);
                    return self
                        .retain_failed_connectable_session(
                            profile_id,
                            ConnectionType::Ssh,
                            revision,
                            &progress,
                            reconnect,
                            session_log,
                            create_options,
                            code,
                            message,
                            extra,
                        )
                        .await;
                }
                return ssh_error(e);
            }
        };
        let info = match self.supervisor.create_session(
            profile_id,
            ConnectionType::Ssh,
            revision,
            80,
            24,
            Some(reconnect),
            session_log,
            create_options,
            || Ok(Box::new(adapter)),
        ) {
            Ok(i) => i,
            Err(e) => return rpc_err(e),
        };
        progress.bind(&info.id);
        self.finish_session_open(&info, profile_id);
        Response::Session(info)
    }

    /// Open a Serial session. Device opening runs on the blocking pool (the
    /// serial builder API is synchronous), then the opened adapter is handed
    /// to the synchronous supervisor factory like SSH.
    async fn open_serial_session(
        self: &Arc<Self>,
        profile_id: &str,
        profile: &rabby_profile::Profile,
        options: &OpenSessionOptions,
    ) -> Response {
        let spec = match SerialSpawnSpec::from_profile(profile) {
            Ok(s) => s,
            Err(e) => return serial_error(e),
        };
        let revision = self.profile_revision(profile_id);
        let progress = ConnectProgressEmitter::new(
            self.events.clone(),
            format!("{} @ {}", spec.device, spec.baud_rate),
        );
        let reconnect = {
            let state = Arc::clone(self);
            let profile_id = profile_id.to_string();
            let fallback_spec = spec.clone();
            let emitter = Arc::clone(&progress);
            Self::reconnect_setup(profile, move || {
                let state = Arc::clone(&state);
                let profile_id = profile_id.clone();
                let fallback_spec = fallback_spec.clone();
                let emitter = Arc::clone(&emitter);
                Box::pin(async move {
                    emitter.emit(ConnectStage::Connecting, None, None, None, None, None, None);
                    emitter.emit(ConnectStage::Opening, None, None, None, None, None, None);
                    let spec =
                        resolve_serial_reconnect_spec(&state.store, &profile_id, &fallback_spec);
                    let opened = tokio::task::spawn_blocking(move || {
                        open_with_bounded_retry(
                            SERIAL_OPEN_MAX_ATTEMPTS,
                            SerialAdapterError::is_retryable_open,
                            std::thread::sleep,
                            || SerialAdapter::open(&spec),
                        )
                    })
                    .await;
                    match opened {
                        Ok(Ok(adapter)) => {
                            emitter.connected();
                            Ok(Box::new(adapter) as Box<dyn TerminalIo>)
                        }
                        Ok(Err((e, attempts))) => {
                            let code = e.code();
                            let message = format!(
                                "serial reconnect open failed after {attempts} attempt(s): {e}"
                            );
                            emitter.failed(code, message.clone());
                            Err(std::io::Error::other(message))
                        }
                        Err(join_err) => {
                            let message = format!("serial open task failed: {join_err}");
                            emitter.failed("serial_open_failed", message.clone());
                            Err(std::io::Error::other(message))
                        }
                    }
                }) as IoConnectFuture
            })
        };
        let session_log = self.session_log_opener(Some(profile), false);
        let middleware = self.session_middleware_for(profile_id, profile);
        let scrollback_lines = self.effective_scrollback_lines(profile);
        let create_options = Self::session_create_options_for(
            profile,
            options,
            middleware,
            scrollback_lines,
        );
        let device = spec.device.clone();
        let open_spec = spec.clone();
        let adapter = match tokio::task::spawn_blocking(move || {
            open_with_bounded_retry(
                SERIAL_OPEN_MAX_ATTEMPTS,
                SerialAdapterError::is_retryable_open,
                std::thread::sleep,
                || SerialAdapter::open(&open_spec),
            )
        })
        .await
        {
            Ok(Ok(a)) => a,
            Ok(Err((e, attempts))) => {
                warn!(
                    profile = %profile_id,
                    code = e.code(),
                    device = %device,
                    attempts,
                    "serial session open failed after {attempts} attempt(s): {e}"
                );
                if options.retain_failed {
                    let code = e.code();
                    let message = e.to_string();
                    return self
                        .retain_failed_connectable_session(
                            profile_id,
                            ConnectionType::Serial,
                            revision,
                            &progress,
                            reconnect,
                            session_log,
                            create_options,
                            code,
                            message,
                            None,
                        )
                        .await;
                }
                return serial_error(e);
            }
            Err(join_err) => {
                let message = format!("serial open task failed: {join_err}");
                if options.retain_failed {
                    return self
                        .retain_failed_connectable_session(
                            profile_id,
                            ConnectionType::Serial,
                            revision,
                            &progress,
                            reconnect,
                            session_log,
                            create_options,
                            "serial_open_failed",
                            message,
                            None,
                        )
                        .await;
                }
                return error("serial_open_failed", message);
            }
        };
        let info = match self.supervisor.create_session(
            profile_id,
            ConnectionType::Serial,
            revision,
            80,
            24,
            Some(reconnect),
            session_log,
            create_options,
            || Ok(Box::new(adapter)),
        ) {
            Ok(i) => i,
            Err(e) => return rpc_err(e),
        };
        progress.bind(&info.id);
        self.finish_session_open(&info, profile_id);
        Response::Session(info)
    }

    /// Open a Telnet session: TCP connect + initial negotiation are async,
    /// then the connected adapter is handed to the supervisor factory.
    async fn open_telnet_session(
        self: &Arc<Self>,
        profile_id: &str,
        profile: &rabby_profile::Profile,
        options: &OpenSessionOptions,
    ) -> Response {
        let spec = match TelnetSpawnSpec::from_profile(profile, 80, 24) {
            Ok(s) => s,
            Err(e) => return telnet_error(e),
        };
        let revision = self.profile_revision(profile_id);
        let progress = ConnectProgressEmitter::new(
            self.events.clone(),
            format!("{}:{}", spec.host, spec.port),
        );
        let reconnect = {
            let spec = spec.clone();
            let emitter = Arc::clone(&progress);
            Self::reconnect_setup(profile, move || {
                let spec = spec.clone();
                let emitter = Arc::clone(&emitter);
                Box::pin(async move {
                    emitter.emit(ConnectStage::Connecting, None, None, None, None, None, None);
                    match TelnetAdapter::connect(&spec).await {
                        Ok(adapter) => {
                            emitter.emit(ConnectStage::Opening, None, None, None, None, None, None);
                            emitter.connected();
                            Ok(Box::new(adapter) as Box<dyn TerminalIo>)
                        }
                        Err(error) => {
                            let code = error.code();
                            let message = error.to_string();
                            emitter.failed(code, message.clone());
                            Err(std::io::Error::other(message))
                        }
                    }
                }) as IoConnectFuture
            })
        };
        let session_log = self.session_log_opener(Some(profile), false);
        let middleware = self.session_middleware_for(profile_id, profile);
        let scrollback_lines = self.effective_scrollback_lines(profile);
        let create_options = Self::session_create_options_for(
            profile,
            options,
            middleware,
            scrollback_lines,
        );
        let adapter = match TelnetAdapter::connect(&spec).await {
            Ok(a) => a,
            Err(e) => {
                warn!(
                    profile = %profile_id,
                    code = e.code(),
                    host = %spec.host,
                    port = spec.port,
                    "telnet session open failed: {e}"
                );
                if options.retain_failed {
                    let code = e.code();
                    let message = e.to_string();
                    return self
                        .retain_failed_connectable_session(
                            profile_id,
                            ConnectionType::Telnet,
                            revision,
                            &progress,
                            reconnect,
                            session_log,
                            create_options,
                            code,
                            message,
                            None,
                        )
                        .await;
                }
                return telnet_error(e);
            }
        };
        let info = match self.supervisor.create_session(
            profile_id,
            ConnectionType::Telnet,
            revision,
            80,
            24,
            Some(reconnect),
            session_log,
            create_options,
            || Ok(Box::new(adapter)),
        ) {
            Ok(i) => i,
            Err(e) => return rpc_err(e),
        };
        progress.bind(&info.id);
        self.finish_session_open(&info, profile_id);
        Response::Session(info)
    }

    /// Retain a GUI-opened connectable session in `Failed` state after its
    /// initial transport connect failed. The session keeps its real id, log
    /// recording and reconnect factory; GUI converts its placeholder tab in
    /// place so any-key/status-bar/menu retries use the unified
    /// `session.reconnect` flow. The error response carries the failed
    /// `SessionInfo` in `details.session` (never secrets).
    #[allow(clippy::too_many_arguments)]
    async fn retain_failed_connectable_session(
        self: &Arc<Self>,
        profile_id: &str,
        connection_type: ConnectionType,
        revision: u64,
        progress: &Arc<ConnectProgressEmitter>,
        reconnect: ReconnectSetup,
        session_log: Option<rabby_session::SessionLogOpener>,
        create_options: SessionCreateOptions,
        error_code: &str,
        error_message: String,
        extra_details: Option<serde_json::Value>,
    ) -> Response {
        let info = match self.supervisor.create_session(
            profile_id,
            connection_type,
            revision,
            80,
            24,
            Some(reconnect),
            session_log,
            create_options,
            || Ok(Box::new(rabby_session::FailedTransport)),
        ) {
            Ok(i) => i,
            Err(e) => return rpc_err(e),
        };
        progress.bind(&info.id);
        progress.failed(error_code, error_message.clone());
        self.forward_session_deltas(&info.id);
        self.inject_session_triggers(&info.id);
        self.inject_session_highlights(&info.id);
        self.forward_session_titles(&info.id);
        self.persist_runtime_state();
        warn!(
            session = %info.id,
            profile = %profile_id,
            connection = ?connection_type,
            code = %error_code,
            "session open failed; retained Failed session for reconnect"
        );
        let mut details = extra_details.unwrap_or_else(|| serde_json::json!({}));
        if !details.is_object() {
            details = serde_json::json!({});
        }
        if let Some(object) = details.as_object_mut() {
            object.insert(
                "session".to_string(),
                serde_json::to_value(&info).unwrap_or(serde_json::Value::Null),
            );
        }
        error_with_details(error_code, error_message, details)
    }

    fn profile_revision(&self, profile_id: &str) -> u64 {
        self.store.entry(profile_id).map(|e| e.revision).unwrap_or(1)
    }

    fn finish_session_open(self: &Arc<Self>, info: &rabby_protocol::SessionInfo, profile_id: &str) {
        self.forward_session_deltas(&info.id);
        self.inject_session_triggers(&info.id);
        self.inject_session_highlights(&info.id);
        self.forward_session_titles(&info.id);
        let _ = self.events.send(Event::SessionCreated(info.clone()));
        self.persist_runtime_state();
        info!(
            session = %info.id,
            profile = %profile_id,
            connection = ?info.connection_type,
            "session opened"
        );
    }

    /// Unified Agent entry point: validate quick command parameters, escape per
    /// target shell, write bytes through `session.input` and emit an audit record.
    async fn command_run(
        self: &Arc<Self>,
        profile_id: &str,
        command_id: &str,
        args: &BTreeMap<String, String>,
        target: &Target,
        source: ClientSource,
    ) -> Response {
        let resolved = match self.store.resolve(profile_id) {
            Ok(r) => r,
            Err(e) => return rpc_err(e),
        };
        let Some(qc) = resolved.profile.quick_commands.iter().find(|q| q.id == command_id) else {
            return error("unknown_command", format!("quick command '{command_id}' not found in '{profile_id}'"));
        };
        let expanded = match expand_command(qc, args, self.shell_family_for(profile_id)) {
            Ok(cmd) => cmd,
            Err(e) => return e,
        };
        match self
            .supervisor
            .input(profile_id, target, expanded.into_bytes(), source)
            .await
        {
            Ok(audit) => {
                info!(
                    command_id = %command_id,
                    source = ?audit.source,
                    target = ?audit.target,
                    session_id = %audit.session_id,
                    byte_len = audit.byte_len,
                    "command.run audit"
                );
                self.hooks.publish(
                    "command.run",
                    Some(&audit.session_id),
                    Some(profile_id),
                    None,
                    serde_json::json!({
                        "command_id": command_id,
                        "profile_id": profile_id,
                        "source": source_label(Some(audit.source)),
                        "byte_len": audit.byte_len,
                    }),
                );
                Response::Ok
            }
            Err(e) => rpc_err(e),
        }
    }

    /// Bounded read-only tail read of a session's rendered terminal text
    /// (docs/10 §6.4). Hard caps are enforced on lines and UTF-8 bytes; plugins
    /// need the `session.read` permission. Secrets are never resolved here.
    async fn session_read(
        &self,
        session_id: &str,
        max_lines: Option<u32>,
        max_bytes: Option<u32>,
        filter: Option<&str>,
    ) -> Response {
        if session_id.trim().is_empty() {
            return error("invalid_argument", "session_id must not be empty");
        }
        let max_lines = max_lines.unwrap_or(SESSION_READ_DEFAULT_LINES);
        if max_lines == 0 || max_lines > SESSION_READ_MAX_LINES {
            return error(
                "invalid_argument",
                format!(
                    "max_lines must be between 1 and {SESSION_READ_MAX_LINES} (default {SESSION_READ_DEFAULT_LINES})"
                ),
            );
        }
        let max_bytes = max_bytes.unwrap_or(SESSION_READ_DEFAULT_BYTES);
        if max_bytes == 0 || max_bytes > SESSION_READ_MAX_BYTES {
            return error(
                "invalid_argument",
                format!(
                    "max_bytes must be between 1 and {SESSION_READ_MAX_BYTES} (default {SESSION_READ_DEFAULT_BYTES})"
                ),
            );
        }
        let filter = filter.map(str::trim).filter(|s| !s.is_empty());
        if let Some(f) = filter {
            if f.len() > 256 {
                return error("invalid_argument", "filter must be at most 256 bytes");
            }
        }
        let snapshot = match self.supervisor.snapshot(session_id).await {
            Ok(s) => s,
            Err(e) => return rpc_err(e),
        };
        let mut lines: Vec<String> = snapshot
            .lines
            .iter()
            .map(|line| {
                line.runs
                    .iter()
                    .map(|r| r.text.as_str())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect();
        // Drop trailing blank rows of the visible grid so the tail is useful.
        while lines.last().map(|l| l.is_empty()).unwrap_or(false) {
            lines.pop();
        }
        if let Some(f) = filter {
            lines.retain(|line| line.contains(f));
        }
        let mut truncated = false;
        if lines.len() > max_lines as usize {
            let skip = lines.len() - max_lines as usize;
            lines.drain(..skip);
            truncated = true;
        }
        let mut text = lines.join("\n");
        if text.len() > max_bytes as usize {
            let mut cut = text.len() - max_bytes as usize;
            while cut < text.len() && !text.is_char_boundary(cut) {
                cut += 1;
            }
            text = text[cut..].to_string();
            truncated = true;
        }
        let line_count = if text.is_empty() {
            0
        } else {
            text.split('\n').count() as u32
        };
        Response::SessionRead(SessionReadResult {
            session_id: session_id.to_string(),
            seq: snapshot.seq,
            byte_len: text.len() as u32,
            line_count,
            truncated,
            text,
        })
    }

    fn shell_family_for(&self, profile_id: &str) -> ShellFamily {
        let Ok(resolved) = self.store.resolve(profile_id) else {
            return ShellFamily::Posix;
        };
        match &resolved.profile.connection {
            Some(ConnectionConfig::Local { shell: Some(cfg), .. }) => match cfg.preset {
                Some(ShellPreset::Powershell) | Some(ShellPreset::Pwsh) => ShellFamily::PowerShell,
                Some(ShellPreset::Cmd) => ShellFamily::Cmd,
                Some(ShellPreset::Fish) => ShellFamily::Fish,
                _ => ShellFamily::Posix,
            },
            _ => ShellFamily::Posix,
        }
    }
}

fn error(code: impl Into<String>, message: impl Into<String>) -> Response {
    Response::Error {
        code: code.into(),
        message: message.into(),
        details: None,
    }
}

fn error_with_details(
    code: impl Into<String>,
    message: impl Into<String>,
    details: serde_json::Value,
) -> Response {
    Response::Error {
        code: code.into(),
        message: message.into(),
        details: Some(details),
    }
}

fn rpc_err<E: std::fmt::Display>(e: E) -> Response {
    let text = e.to_string();
    let code = if text.contains("revision conflict") {
        "revision_conflict"
    } else if text.contains("already exists") {
        "already_exists"
    } else if text.contains("not found") {
        "not_found"
    } else if text.contains("not connected") {
        "session_not_connected"
    } else if text.contains("logging error") {
        "session_log_error"
    } else if text.contains("read-only") {
        "builtin_read_only"
    } else if text.contains("extends") || text.contains("cyclic") {
        "extends_error"
    } else {
        "internal_error"
    };
    error(code, text)
}

fn retained_session_from_details(
    details: &serde_json::Value,
) -> Option<rabby_protocol::SessionInfo> {
    let info: rabby_protocol::SessionInfo =
        serde_json::from_value(details.get("session")?.clone()).ok()?;
    (info.state == rabby_protocol::SessionState::Failed).then_some(info)
}

/// Structured error details for SSH failures (`ask` policy host key fields).
fn ssh_error_details(e: &SshAdapterError) -> Option<serde_json::Value> {
    if let SshAdapterError::HostKeyConfirmationRequired {
        host,
        port,
        fingerprint,
        known_hosts_path,
        key_type,
        key_base64,
    } = e
    {
        return Some(serde_json::json!({
            "host": host,
            "port": port,
            "fingerprint": fingerprint,
            "known_hosts_path": known_hosts_path,
            "key_type": key_type,
            "key_base64": key_base64,
        }));
    }
    None
}

fn ssh_error(e: SshAdapterError) -> Response {
    // `ask` policy: carry structured host key details in `Response::Error.details`.
    if let Some(details) = ssh_error_details(&e) {
        return error_with_details(e.code(), e.to_string(), details);
    }
    error(e.code(), e.to_string())
}

fn serial_error(e: SerialAdapterError) -> Response {
    error(e.code(), e.to_string())
}

/// Maximum serial open attempts for transient device contention plus the
/// linear backoff base (60/120/180/240 ms = 600 ms total wait).
const SERIAL_OPEN_MAX_ATTEMPTS: u32 = 5;
const SERIAL_OPEN_RETRY_BASE_DELAY_MS: u64 = 60;

fn serial_open_retry_delay(failed_attempt: u32) -> Duration {
    Duration::from_millis(
        SERIAL_OPEN_RETRY_BASE_DELAY_MS.saturating_mul(u64::from(failed_attempt.max(1))),
    )
}

/// Run a blocking serial open with bounded retries for transient failures
/// (Windows COM port briefly held by the driver after close). Returns the
/// failed attempt count alongside the error for logging. Sleeps are injected
/// so the policy is unit-testable; production runs this on the blocking pool.
fn open_with_bounded_retry<T, E>(
    max_attempts: u32,
    retryable: impl Fn(&E) -> bool,
    mut sleep: impl FnMut(Duration),
    mut open: impl FnMut() -> Result<T, E>,
) -> Result<T, (E, u32)> {
    let max_attempts = max_attempts.max(1);
    let mut attempt = 1;
    loop {
        match open() {
            Ok(value) => return Ok(value),
            Err(err) if attempt < max_attempts && retryable(&err) => {
                sleep(serial_open_retry_delay(attempt));
                attempt += 1;
            }
            Err(err) => return Err((err, attempt)),
        }
    }
}

/// Re-resolve a Serial session's Profile for its reconnect factory so baud /
/// framing edits saved after the session opened take effect on reconnect; the
/// original spec is kept only as a fallback when the Profile is gone/invalid.
fn resolve_serial_reconnect_spec(
    store: &ProfileStore,
    profile_id: &str,
    fallback: &SerialSpawnSpec,
) -> SerialSpawnSpec {
    store
        .resolve(profile_id)
        .ok()
        .and_then(|resolved| SerialSpawnSpec::from_profile(&resolved.profile).ok())
        .unwrap_or_else(|| fallback.clone())
}

fn telnet_error(e: TelnetAdapterError) -> Response {
    error(e.code(), e.to_string())
}

fn wsl_error(e: WslAdapterError) -> Response {
    error(e.code(), e.to_string())
}

/// Validate quick command parameters and expand `${name}` with shell-specific escaping.
pub fn expand_command(
    qc: &QuickCommand,
    args: &BTreeMap<String, String>,
    family: ShellFamily,
) -> Result<String, Response> {
    let declared: HashSet<&str> = qc.parameters.iter().map(|p| p.name.as_str()).collect();
    for key in args.keys() {
        if !declared.contains(key.as_str()) {
            return Err(error("unknown_parameter", format!("unknown parameter '{key}' for command '{}'", qc.id)));
        }
    }
    let mut values: BTreeMap<&str, String> = BTreeMap::new();
    for param in &qc.parameters {
        let value = match args.get(&param.name) {
            Some(v) => v.clone(),
            None if param.required => {
                return Err(error("missing_parameter", format!("required parameter '{}' is missing", param.name)));
            }
            None => param.default.clone().unwrap_or_default(),
        };
        if !param.choices.is_empty() && !param.choices.contains(&value) {
            return Err(error(
                "invalid_choice",
                format!("value '{value}' for '{}' is not in allowed choices {:?}", param.name, param.choices),
            ));
        }
        values.insert(param.name.as_str(), value);
    }

    let mut out = String::with_capacity(qc.command.len() + 16);
    let mut rest = qc.command.as_str();
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let name = &after[..end];
        let raw = values.get(name).map(String::as_str).unwrap_or("");
        out.push_str(&escape_shell_arg(raw, family));
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out.push('\r');
    Ok(out)
}

/// Escape a single parameter value for the target interactive shell (docs/03 §9).
pub fn escape_shell_arg(value: &str, family: ShellFamily) -> String {
    match family {
        ShellFamily::Posix => format!("'{}'", value.replace('\'', "'\\''")),
        ShellFamily::Fish => format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'")),
        ShellFamily::PowerShell => format!("'{}'", value.replace('\'', "''")),
        ShellFamily::Cmd => format!("\"{}\"", value.replace('"', "\"\"").replace('%', "")),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod plugin_tests;
