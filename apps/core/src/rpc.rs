//! Core RPC routing: system.*, profile.*, session.* and command.run.
//!
//! Terminal exposes an MCP **Server** (`crates/mcp-server` library) that proxies Core
//! RPCs; the product does not implement an MCP Client, so there are no MCP Client
//! protocol methods. Core optionally runs the embedded Streamable HTTP MCP listener
//! in-process (`mcp.httpStatus` reports its read-only state; docs/06 §4).

use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use rabby_adapter_pty::{LocalPtyAdapter, PtySpawnSpec};
use rabby_adapter_serial::{AdapterError as SerialAdapterError, SerialAdapter, SerialSpawnSpec};
use rabby_adapter_ssh::{AdapterError as SshAdapterError, SshAdapter, SshSpawnSpec};
use rabby_adapter_telnet::{AdapterError as TelnetAdapterError, TelnetAdapter, TelnetSpawnSpec};
use rabby_adapter_wsl::{AdapterError as WslAdapterError, WslAdapter, WslSpawnSpec};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use rabby_profile::{
    ConnectionConfig, QuickCommand, ShellPreset, TerminalIdentification,
};
use rabby_profile_store::ProfileStore;
use rabby_protocol::{
    ClientSource, ConnectionType, Event, Message, Request, Response, SessionReadResult, Target,
    PLUGIN_API_MAJOR, PROTOCOL_VERSION, SESSION_READ_DEFAULT_BYTES, SESSION_READ_DEFAULT_LINES,
    SESSION_READ_MAX_BYTES, SESSION_READ_MAX_LINES,
};
use rabby_session::{
    IoConnectFuture, PersistedRuntimeState, PersistedScrollback, ReconnectPolicy, ReconnectSetup,
    RuntimeStateStore, SessionCreateOptions, SessionMiddleware, SessionSupervisor, SupervisorEvent,
    TerminalIo,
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

/// Keep a `session.history` response within the IPC frame limit. Extremely
/// styled scrollback can serialize larger than `MAX_FRAME_BYTES`; drop the
/// oldest lines (marking `truncated`) so the response never fails the writer
/// and kills the client connection. Typical histories are returned unchanged.
fn fit_history_frame(
    history: rabby_protocol::TerminalHistory,
) -> rabby_protocol::TerminalHistory {
    const MARGIN_BYTES: usize = 16 * 1024;
    let budget = rabby_protocol::MAX_FRAME_BYTES.saturating_sub(MARGIN_BYTES);
    let serialized_len = |h: &rabby_protocol::TerminalHistory| {
        serde_json::to_vec(h).map(|v| v.len()).unwrap_or(usize::MAX)
    };
    if serialized_len(&history) <= budget {
        return history;
    }
    let total = history.lines.len();
    let build = |keep: usize| rabby_protocol::TerminalHistory {
        session_id: history.session_id.clone(),
        seq: history.seq,
        revision: history.revision,
        cols: history.cols,
        lines: history.lines[total.saturating_sub(keep)..].to_vec(),
        styles: history.styles.clone(),
        total_lines: history.total_lines,
        truncated: true,
    };
    let (mut lo, mut hi) = (0usize, total);
    while lo < hi {
        let mid = lo + (hi - lo + 1) / 2;
        if serialized_len(&build(mid)) <= budget {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut fitted = build(lo);
    if serialized_len(&fitted) > budget {
        // Even the style table alone exceeds a frame (pathological history).
        fitted.lines.clear();
        fitted.styles = rabby_protocol::StyleTableUpdate::default();
        fitted.truncated = true;
    }
    fitted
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
#[derive(Default)]
pub struct ClientConnection {
    pub conn_id: u64,
    pub source: Option<ClientSource>,
    pub plugin: Option<PluginBinding>,
    /// Outbox used by bounded hook delivery (set for IPC connections).
    pub outbox: Option<Arc<ClientOutbox>>,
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
        Request::SessionInput { .. } => PluginDecision::Operation("session.input"),
        Request::SessionLogging { .. } => PluginDecision::Operation("session.logging"),
        Request::HooksSubscribe { .. } => PluginDecision::Operation("hooks.subscribe"),
        Request::ProfileList => PluginDecision::Denied("profile.list"),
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
}

/// Outcome of restoring persisted sessions after a Core restart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RestoreSummary {
    pub restored: usize,
    pub skipped: usize,
    pub failed: usize,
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
        for persisted in state.sessions {
            if persisted.state == rabby_protocol::SessionState::Closed {
                summary.skipped += 1;
                continue;
            }
            let resolved = match self.store.resolve(&persisted.profile_id) {
                Ok(r) => r,
                Err(e) => {
                    warn!(profile = %persisted.profile_id, error = %e, "restore skipped: profile unavailable");
                    summary.skipped += 1;
                    continue;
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
                summary.skipped += 1;
                continue;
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
                    summary.restored += 1;
                }
                other => {
                    warn!(profile = %persisted.profile_id, response = ?other, "restore failed to open session");
                    summary.failed += 1;
                }
            }
        }
        self.persist_runtime_state();
        summary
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
        // Stop accepting MCP HTTP requests before tearing down sessions; in-flight
        // requests are bounded by the listener's shutdown timeout and cannot keep
        // the daemon alive.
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
    /// (`global.logging.sessions.feature_enabled`) is on (defaults to `true`).
    pub(crate) fn session_logging_feature_enabled(&self) -> bool {
        self.store
            .resolve("global")
            .ok()
            .and_then(|resolved| resolved.profile.logging)
            .map(|logging| logging.sessions.feature_enabled)
            .unwrap_or(true)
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
                    // Profile rename / disable_dynamic_title edits refresh the
                    // default display name of open sessions (aliases win).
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

    /// Forward OSC title updates from the session actor into the unified
    /// display-name pipeline (`Supervisor::set_dynamic_title` resolves
    /// alias > title > Profile name > Profile id and emits `SessionRenamed`).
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
                        let _ = core.supervisor.set_dynamic_title(&sid, current.as_deref());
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
        let (profile_name, disable_dynamic_title) = match self.store.resolve(profile_id) {
            Ok(resolved) => (
                resolved
                    .profile
                    .name
                    .clone()
                    .filter(|name| !name.trim().is_empty())
                    .or_else(|| Some(resolved.profile.id.clone())),
                resolved.profile.disable_dynamic_title,
            ),
            Err(_) => (Some(profile_id.to_string()), false),
        };
        let _ = self.supervisor.refresh_profile_naming(
            profile_id,
            profile_name.as_deref(),
            disable_dynamic_title,
        );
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
                        let _ = events.send(Event::TerminalDelta(delta));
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
                let response = self.session_open(&profile_id).await;
                if !background {
                    if let Response::Session(info) = &response {
                        self.focus_opened_session(previous_focus.as_deref(), info);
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

    async fn session_open(self: &Arc<Self>, profile_id: &str) -> Response {
        self.session_open_with_options(profile_id, OpenSessionOptions::default())
            .await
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
            disable_dynamic_title: profile.disable_dynamic_title,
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

    /// Build a manual-only reconnect setup (local PTY / WSL): the connect
    /// factory supports `session.reconnect`, while automatic transport retry is
    /// disabled regardless of `runtime.reconnect`.
    fn manual_reconnect_setup(
        make: impl Fn() -> IoConnectFuture + Send + Sync + 'static,
    ) -> ReconnectSetup {
        ReconnectSetup {
            policy: ReconnectPolicy::disabled(),
            factory: Arc::new(make),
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
        let global_logging = self
            .store
            .resolve("global")
            .ok()
            .and_then(|resolved| resolved.profile.logging)
            .unwrap_or_default();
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
            Self::manual_reconnect_setup(move || {
                let spec = spec.clone();
                Box::pin(async move {
                    LocalPtyAdapter::spawn(&spec)
                        .map(|a| Box::new(a) as Box<dyn TerminalIo>)
                        .map_err(std::io::Error::other)
                }) as IoConnectFuture
            })
        };
        let scrollback_lines = self.effective_scrollback_lines(profile);
        let create_options = Self::session_create_options_for(
            profile,
            options,
            SessionMiddleware::default(),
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
            Self::manual_reconnect_setup(move || {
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
        let create_options = Self::session_create_options_for(
            profile,
            options,
            SessionMiddleware::default(),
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
                return ssh_error(e);
            }
        };
        let revision = self.profile_revision(profile_id);
        let reconnect = {
            let spec = spec.clone();
            Self::reconnect_setup(profile, move || {
                let spec = spec.clone();
                Box::pin(async move {
                    SshAdapter::connect(&spec)
                        .await
                        .map(|a| Box::new(a) as Box<dyn TerminalIo>)
                        .map_err(std::io::Error::other)
                }) as IoConnectFuture
            })
        };
        let session_log = self.session_log_opener(Some(profile), false);
        let middleware = SessionMiddleware::from_profile(profile);
        let scrollback_lines = self.effective_scrollback_lines(profile);
        let create_options = Self::session_create_options_for(
            profile,
            options,
            middleware,
            scrollback_lines,
        );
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
                return serial_error(e);
            }
            Err(join_err) => {
                return error(
                    "serial_open_failed",
                    format!("serial open task failed: {join_err}"),
                );
            }
        };
        let revision = self.profile_revision(profile_id);
        let reconnect = {
            let state = Arc::clone(self);
            let profile_id = profile_id.to_string();
            let fallback_spec = spec.clone();
            Self::reconnect_setup(profile, move || {
                let state = Arc::clone(&state);
                let profile_id = profile_id.clone();
                let fallback_spec = fallback_spec.clone();
                Box::pin(async move {
                    let spec =
                        resolve_serial_reconnect_spec(&state.store, &profile_id, &fallback_spec);
                    tokio::task::spawn_blocking(move || {
                        open_with_bounded_retry(
                            SERIAL_OPEN_MAX_ATTEMPTS,
                            SerialAdapterError::is_retryable_open,
                            std::thread::sleep,
                            || SerialAdapter::open(&spec),
                        )
                    })
                    .await
                    .map_err(|join_err| {
                        std::io::Error::other(format!("serial open task failed: {join_err}"))
                    })?
                    .map_err(|(e, attempts)| {
                        std::io::Error::other(format!(
                            "serial reconnect open failed after {attempts} attempt(s): {e}"
                        ))
                    })
                    .map(|a| Box::new(a) as Box<dyn TerminalIo>)
                }) as IoConnectFuture
            })
        };
        let session_log = self.session_log_opener(Some(profile), false);
        let middleware = SessionMiddleware::from_profile(profile);
        let scrollback_lines = self.effective_scrollback_lines(profile);
        let create_options = Self::session_create_options_for(
            profile,
            options,
            middleware,
            scrollback_lines,
        );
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
                return telnet_error(e);
            }
        };
        let revision = self.profile_revision(profile_id);
        let reconnect = {
            let spec = spec.clone();
            Self::reconnect_setup(profile, move || {
                let spec = spec.clone();
                Box::pin(async move {
                    TelnetAdapter::connect(&spec)
                        .await
                        .map(|a| Box::new(a) as Box<dyn TerminalIo>)
                        .map_err(std::io::Error::other)
                }) as IoConnectFuture
            })
        };
        let session_log = self.session_log_opener(Some(profile), false);
        let middleware = SessionMiddleware::from_profile(profile);
        let scrollback_lines = self.effective_scrollback_lines(profile);
        let create_options = Self::session_create_options_for(
            profile,
            options,
            middleware,
            scrollback_lines,
        );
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
        self.finish_session_open(&info, profile_id);
        Response::Session(info)
    }

    fn profile_revision(&self, profile_id: &str) -> u64 {
        self.store.entry(profile_id).map(|e| e.revision).unwrap_or(1)
    }

    fn finish_session_open(self: &Arc<Self>, info: &rabby_protocol::SessionInfo, profile_id: &str) {
        self.forward_session_deltas(&info.id);
        self.inject_session_triggers(&info.id);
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

fn ssh_error(e: SshAdapterError) -> Response {
    // `ask` policy: carry structured host key details in `Response::Error.details`.
    if let SshAdapterError::HostKeyConfirmationRequired {
        host,
        port,
        fingerprint,
        known_hosts_path,
        key_type,
        key_base64,
    } = &e
    {
        let details = serde_json::json!({
            "host": host,
            "port": port,
            "fingerprint": fingerprint,
            "known_hosts_path": known_hosts_path,
            "key_type": key_type,
            "key_base64": key_base64,
        });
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
mod tests {
    use super::*;
    use rabby_profile::QuickCommandParam;

    fn core_state(profiles: &[(&str, &str)]) -> (tempfile::TempDir, Arc<CoreState>) {
        let dir = tempfile::tempdir().unwrap();
        for (name, content) in profiles {
            std::fs::write(dir.path().join(name), content).unwrap();
        }
        let store = Arc::new(ProfileStore::with_dirs(vec![(
            dir.path().to_path_buf(),
            rabby_profile_store::ProfileScope::Extra,
        )]));
        let supervisor = Arc::new(SessionSupervisor::new());
        let (events, _) = broadcast::channel(256);
        let state = Arc::new(CoreState::new(store, supervisor, events));
        (dir, state)
    }

    async fn call(state: &Arc<CoreState>, request: Request) -> Response {
        let (tx, _rx) = mpsc::unbounded_channel();
        state.handle(1, request, &tx).await
    }

    fn core_state_with_runtime_state(
        profiles: &[(&str, &str)],
        state_dir: &std::path::Path,
    ) -> (tempfile::TempDir, Arc<CoreState>) {
        let dir = tempfile::tempdir().unwrap();
        for (name, content) in profiles {
            std::fs::write(dir.path().join(name), content).unwrap();
        }
        let store = Arc::new(ProfileStore::with_dirs(vec![(
            dir.path().to_path_buf(),
            rabby_profile_store::ProfileScope::Extra,
        )]));
        let supervisor = Arc::new(SessionSupervisor::new());
        let (events, _) = broadcast::channel(256);
        let state = Arc::new(
            CoreState::new(store, supervisor, events)
                .with_runtime_state(Arc::new(RuntimeStateStore::new(state_dir))),
        );
        (dir, state)
    }

    fn expect_error(response: Response) -> (String, String) {
        match response {
            Response::Error { code, message, .. } => (code, message),
            other => panic!("expected error response, got {other:?}"),
        }
    }

    fn ssh_profile_yaml(id: &str, port: u16, auth: &str, known_hosts_path: &str, policy: &str) -> String {
        format!(
            "schema_version: 1\nid: {id}\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  port: {port}\n  username: dev\n  connect_timeout_seconds: 5\n  auth:\n{auth}  known_hosts:\n    policy: {policy}\n    path: '{known_hosts_path}'\n"
        )
    }

    #[tokio::test]
    async fn session_open_ssh_corrupt_known_hosts_returns_known_hosts_error() {
        let (dir, state) = core_state(&[]);
        let known = dir.path().join("known_hosts");
        std::fs::write(&known, "garbage_without_key_fields\n").unwrap();
        let yaml = ssh_profile_yaml(
            "ssh-bad-known",
            22,
            "    method: agent\n",
            &known.display().to_string(),
            "strict",
        );
        std::fs::write(dir.path().join("ssh-bad-known.yaml"), &yaml).unwrap();
        // Reload to pick up files written after store creation.
        state.store.reload().unwrap();
        let (code, message) = expect_error(call(&state, Request::SessionOpen { profile_id: "ssh-bad-known".into(), background: false }).await);
        assert_eq!(code, "ssh_known_hosts_error");
        assert!(message.to_lowercase().contains("known_hosts"));
    }

    #[tokio::test]
    async fn session_open_ssh_rejects_plaintext_password_reference() {
        let (_dir, state) = core_state(&[(
            "ssh-plain.yaml",
            &ssh_profile_yaml(
                "ssh-plain",
                2222,
                "    method: password\n    password_secret: super-secret-plaintext\n",
                "~/known_hosts_unused",
                "strict",
            ),
        )]);
        let (code, message) = expect_error(call(&state, Request::SessionOpen { profile_id: "ssh-plain".into(), background: false }).await);
        assert_eq!(code, "ssh_config_error");
        assert!(!message.contains("super-secret-plaintext"));
    }

    #[tokio::test]
    async fn session_open_ssh_missing_auth_and_secret_errors() {
        let dir = tempfile::tempdir().unwrap();
        let known = dir.path().join("known_hosts");
        std::fs::write(&known, "").unwrap();
        let no_auth = format!(
            "schema_version: 1\nid: ssh-no-auth\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  username: dev\n  known_hosts:\n    policy: strict\n    path: '{}'\n",
            known.display()
        );
        let missing_secret = ssh_profile_yaml(
            "ssh-missing-secret",
            2222,
            "    method: password\n    password_secret: secret://ssh/pt-test-core-missing/password\n",
            &known.display().to_string(),
            "accept-new",
        );
        let (_guard, state) = core_state(&[
            ("ssh-no-auth.yaml", no_auth.as_str()),
            ("ssh-missing-secret.yaml", missing_secret.as_str()),
        ]);
        let (code, _) = expect_error(call(&state, Request::SessionOpen { profile_id: "ssh-no-auth".into(), background: false }).await);
        assert_eq!(code, "ssh_config_error");
        let (code, message) = expect_error(
            call(&state, Request::SessionOpen { profile_id: "ssh-missing-secret".into(), background: false }).await,
        );
        assert_eq!(code, "ssh_secret_error");
        assert!(message.contains("secret://ssh/pt-test-core-missing/password"));
    }

    #[tokio::test]
    async fn session_open_ssh_handshake_failure_maps_to_connect_failed() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                use tokio::io::AsyncWriteExt;
                let _ = socket.write_all(b"NOT-SSH\r\n").await;
                let _ = socket.shutdown().await;
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let known = dir.path().join("known_hosts");
        std::fs::write(&known, "").unwrap();
        let yaml = ssh_profile_yaml(
            "ssh-refused",
            port,
            "    method: agent\n",
            &known.display().to_string(),
            "strict",
        );
        let (_guard, state) = core_state(&[("ssh-refused.yaml", yaml.as_str())]);
        let (code, message) = expect_error(call(&state, Request::SessionOpen { profile_id: "ssh-refused".into(), background: false }).await);
        assert_eq!(code, "ssh_connect_failed");
        assert!(message.contains(&port.to_string()));
        let _ = server.await;
        assert_eq!(state.supervisor.session_count(), 0);
    }

    fn line_delta_text(line: &rabby_protocol::LineDelta) -> String {
        line.runs.iter().map(|r| r.text.as_str()).collect::<String>().trim_end().to_string()
    }

    fn snapshot_text(snap: &rabby_protocol::TerminalSnapshot) -> String {
        snap.lines
            .iter()
            .map(|line| {
                line.runs
                    .iter()
                    .map(|run| run.text.as_str())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[tokio::test]
    async fn session_open_directory_falls_back_to_local_shell_and_overrides_cwd() {
        let base = tempfile::tempdir().unwrap();
        let target = base.path().join("folder with space");
        std::fs::create_dir_all(&target).unwrap();
        let target_str = target.display().to_string();
        #[cfg(windows)]
        let (program, args_yaml) = ("cmd.exe", "args: [\"/Q\"]");
        #[cfg(not(windows))]
        let (program, args_yaml) = ("/bin/sh", "args: []");
        let global = "schema_version: 1\nid: global\nkind: global\nworkspace:\n  default_profile: ssh-remote\n";
        let ssh = "schema_version: 1\nid: ssh-remote\nkind: terminal\nname: SSH\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  port: 2222\n  auth:\n    method: agent\n";
        let fallback = format!(
            "schema_version: 1\nid: auto-shell-powershell\nkind: terminal\nname: Local Fallback\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args_yaml}\n  cwd: '{}'\n",
            base.path().display()
        );
        let (_dir, state) = core_state(&[
            ("global.yaml", global),
            ("ssh-remote.yaml", ssh),
            ("auto-shell-powershell.yaml", fallback.as_str()),
        ]);
        // Non-local default (SSH) falls back to the local PowerShell/CMD profile.
        let response = call(
            &state,
            Request::SessionOpenDirectory { directory: target_str.clone() },
        )
        .await;
        let info = match response {
            Response::Session(info) => info,
            other => panic!("expected session, got {other:?}"),
        };
        assert_eq!(info.profile_id, "auto-shell-powershell");
        assert_eq!(info.connection_type, ConnectionType::Local);
        // The session actually starts in the requested directory (override wins
        // over the profile's configured cwd).
        #[cfg(windows)]
        let cmd = "cd\r";
        #[cfg(not(windows))]
        let cmd = "pwd\r";
        match call(
            &state,
            Request::SessionInput {
                session_id: info.id.clone(),
                target: Target::Session(info.id.clone()),
                data_base64: BASE64.encode(cmd.as_bytes()),
                source: ClientSource::Cli,
            },
        )
        .await
        {
            Response::Ok => {}
            other => panic!("unexpected input response: {other:?}"),
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        loop {
            if let Ok(snap) = state.supervisor.snapshot(&info.id).await {
                let text = snapshot_text(&snap);
                if text.contains("folder with space") {
                    break;
                }
                if tokio::time::Instant::now() >= deadline {
                    panic!("requested cwd never appeared in session output: {text}");
                }
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        // Missing/non-directory paths are rejected with a stable error code.
        let (code, _) = expect_error(
            call(
                &state,
                Request::SessionOpenDirectory {
                    directory: base.path().join("missing").display().to_string(),
                },
            )
            .await,
        );
        assert_eq!(code, "invalid_argument");
        let _ = state.shutdown(Duration::from_millis(50)).await;
    }

    #[tokio::test]
    async fn session_open_directory_prefers_configured_local_profile() {
        let base = tempfile::tempdir().unwrap();
        let target = base.path().join("target");
        std::fs::create_dir_all(&target).unwrap();
        #[cfg(windows)]
        let (program, args_yaml) = ("cmd.exe", "args: [\"/Q\"]");
        #[cfg(not(windows))]
        let (program, args_yaml) = ("/bin/sh", "args: []");
        let global = "schema_version: 1\nid: global\nkind: global\nworkspace:\n  default_profile: custom-local\n";
        let local = format!(
            "schema_version: 1\nid: custom-local\nkind: terminal\nname: Local\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args_yaml}\n  cwd: '{}'\n",
            base.path().display()
        );
        let (_dir, state) = core_state(&[
            ("global.yaml", global),
            ("custom-local.yaml", local.as_str()),
        ]);
        let response = call(
            &state,
            Request::SessionOpenDirectory {
                directory: target.display().to_string(),
            },
        )
        .await;
        let info = match response {
            Response::Session(info) => info,
            other => panic!("expected session, got {other:?}"),
        };
        assert_eq!(info.profile_id, "custom-local");
        assert_eq!(info.connection_type, ConnectionType::Local);
        let _ = state.shutdown(Duration::from_millis(50)).await;
    }

    #[tokio::test]
    async fn session_open_wsl_invalid_config_returns_wsl_config_error() {
        let (_dir, state) = core_state(&[
            (
                "wsl-bad-distro.yaml",
                "schema_version: 1\nid: wsl-bad-distro\nkind: terminal\nconnection:\n  type: wsl\n  distro: \"Ubuntu; rm -rf /\"\n",
            ),
            (
                "wsl-bad-shell.yaml",
                "schema_version: 1\nid: wsl-bad-shell\nkind: terminal\nconnection:\n  type: wsl\n  shell:\n    preset: powershell\n",
            ),
        ]);
        let (code, message) = expect_error(
            call(&state, Request::SessionOpen { profile_id: "wsl-bad-distro".into(), background: false }).await,
        );
        assert_eq!(code, "wsl_config_error");
        assert!(message.contains("distro"), "unexpected message: {message}");

        let (code, _) = expect_error(
            call(&state, Request::SessionOpen { profile_id: "wsl-bad-shell".into(), background: false }).await,
        );
        assert_eq!(code, "wsl_config_error");
        assert_eq!(state.supervisor.session_count(), 0);
    }

    #[tokio::test]
    async fn session_open_wsl_unknown_distro_or_unavailable_leaves_no_session() {
        let (_dir, state) = core_state(&[(
            "wsl-unknown.yaml",
            "schema_version: 1\nid: wsl-unknown\nkind: terminal\nconnection:\n  type: wsl\n  distro: PtNoSuchDistro-xyz\n",
        )]);
        let (code, _) = expect_error(
            call(&state, Request::SessionOpen { profile_id: "wsl-unknown".into(), background: false }).await,
        );
        #[cfg(windows)]
        assert!(
            matches!(code.as_str(), "wsl_open_failed" | "wsl_unavailable"),
            "unexpected WSL open error code: {code}"
        );
        #[cfg(not(windows))]
        assert_eq!(code, "wsl_unavailable");
        assert_eq!(state.supervisor.session_count(), 0);
    }

    #[tokio::test]
    async fn mcp_http_status_reports_embedded_listener_without_secrets() {
        let (_dir, state) = core_state(&[]);
        let response = call(&state, Request::McpHttpStatus).await;
        match response {
            Response::McpHttpStatus { servers } => {
                assert_eq!(servers.len(), 1);
                let entry = &servers[0];
                assert_eq!(entry.id, "embedded");
                assert_eq!(entry.transport, "streamable-http");
                assert_eq!(entry.auto_start, Some(false));
                assert!(!entry.connected);
                assert!(entry.error.is_none());
                assert_eq!(entry.source_profile.as_deref(), Some("global"));
                let json = serde_json::to_string(entry).unwrap();
                assert!(!json.to_lowercase().contains("token"));
            }
            other => panic!("unexpected mcp.httpStatus response: {other:?}"),
        }
    }

    #[tokio::test]
    async fn system_hello_validates_protocol_and_advertises_sdk_capabilities() {
        let (_dir, state) = core_state(&[]);
        match call(
            &state,
            Request::SystemHello {
                client_name: "rabby-sdk".into(),
                client_source: ClientSource::Sdk,
                protocol_version: rabby_protocol::PROTOCOL_VERSION,
            },
        )
        .await
        {
            Response::Hello { protocol_version, capabilities } => {
                assert_eq!(protocol_version, PROTOCOL_VERSION);
                for cap in [
                    "sdk.handshake",
                    "sdk.source",
                    "session.background",
                    "session.focus",
                    "session.reconnect",
                    "session.subscribe",
                ] {
                    assert!(capabilities.iter().any(|c| c == cap), "missing {cap}: {capabilities:?}");
                }
                assert!(!capabilities.iter().any(|c| c.starts_with("mcp.")), "{capabilities:?}");
            }
            other => panic!("unexpected hello response: {other:?}"),
        }

        // Mismatched protocol versions get a structured error, not a panic.
        let (code, message) = expect_error(
            call(
                &state,
                Request::SystemHello {
                    client_name: "rabby-sdk".into(),
                    client_source: ClientSource::Sdk,
                    protocol_version: PROTOCOL_VERSION + 1,
                },
            )
            .await,
        );
        assert_eq!(code, "unsupported_protocol_version");
        assert!(message.contains("protocol version"), "unexpected message: {message}");
    }

    /// Real WSL acceptance through Core's session.open/input/snapshot/resize/
    /// close path. Requires a WSL distribution (`PT_WSL_TEST_DISTRO`, default
    /// Ubuntu-24.04) and root access; run scripts/runtime/run-wsl-e2e.sh.
    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "requires WSL (PT_WSL_TEST_DISTRO); run scripts/runtime/run-wsl-e2e.sh"]
    async fn session_open_wsl_real_distro_input_snapshot_resize_close() {
        let distro = std::env::var("PT_WSL_TEST_DISTRO").unwrap_or_else(|_| "Ubuntu-24.04".into());
        let yaml = format!(
            "schema_version: 1\nid: wsl-core-real\nkind: terminal\nconnection:\n  type: wsl\n  distro: {distro}\n  username: root\n  shell:\n    program: bash\n    args: [\"-l\"]\n  cwd: \"~\"\n  env:\n    PT_WSL_CORE_ENV: core-wsl-env\n"
        );
        let (_dir, state) = core_state(&[("wsl-core-real.yaml", yaml.as_str())]);
        let response = call(
            &state,
            Request::SessionOpen { profile_id: "wsl-core-real".into(), background: false },
        )
        .await;
        let info = match response {
            Response::Session(info) => info,
            other => panic!("expected WSL session, got {other:?}"),
        };
        assert_eq!(info.connection_type, ConnectionType::Wsl);
        assert_eq!(state.supervisor.session_count(), 1);

        let response = call(
            &state,
            Request::SessionInput {
                session_id: info.id.clone(),
                target: Target::Session(info.id.clone()),
                data_base64: BASE64.encode(b"uname -a; echo \"WSL_CORE_OK $PT_WSL_CORE_ENV\"; pwd\r"),
                source: ClientSource::Cli,
            },
        )
        .await;
        assert!(matches!(response, Response::Ok), "unexpected input response: {response:?}");

        let mut matched = false;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
        while tokio::time::Instant::now() < deadline {
            let snap = state.supervisor.snapshot(&info.id).await.unwrap();
            let text = snapshot_text(&snap);
            if text.contains("WSL_CORE_OK core-wsl-env") && text.contains("Linux") {
                matched = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(matched, "WSL output not rendered in terminal snapshot");

        let response = call(
            &state,
            Request::SessionResize {
                session_id: info.id.clone(),
                cols: 120,
                rows: 40,
                pixel_width: 0,
                pixel_height: 0,
            },
        )
        .await;
        assert!(matches!(response, Response::Ok), "unexpected resize response: {response:?}");
        let snap = state.supervisor.snapshot(&info.id).await.unwrap();
        assert_eq!((snap.cols, snap.rows), (120, 40));

        let response = call(&state, Request::SessionClose { session_id: info.id }).await;
        assert!(matches!(response, Response::Ok), "unexpected close response: {response:?}");
        assert_eq!(state.supervisor.session_count(), 0);
    }

    #[tokio::test]
    async fn session_open_serial_missing_device_and_config_errors() {
        #[cfg(windows)]
        let device = "COM_DOES_NOT_EXIST_999";
        #[cfg(not(windows))]
        let device = "/dev/pt_missing_core_serial";
        let missing = format!(
            "schema_version: 1\nid: serial-missing\nkind: terminal\nconnection:\n  type: serial\n  device: {device}\n  baud_rate: 115200\n"
        );
        let bad_cfg = "schema_version: 1\nid: serial-bad\nkind: terminal\nconnection:\n  type: serial\n  device: COM3\n  baud_rate: 0\n";
        let (_dir, state) = core_state(&[
            ("serial-missing.yaml", missing.as_str()),
            ("serial-bad.yaml", bad_cfg),
        ]);
        let (code, message) = expect_error(
            call(&state, Request::SessionOpen { profile_id: "serial-missing".into(), background: false }).await,
        );
        assert_eq!(code, "serial_open_failed");
        assert!(message.contains(device), "unexpected message: {message}");

        let (code, message) = expect_error(
            call(&state, Request::SessionOpen { profile_id: "serial-bad".into(), background: false }).await,
        );
        assert_eq!(code, "serial_config_error");
        assert!(message.contains("baud_rate"), "unexpected message: {message}");
        assert_eq!(state.supervisor.session_count(), 0);
    }

    #[test]
    fn bounded_serial_open_retry_retries_only_transient_errors() {
        let mut sleeps = Vec::new();
        let mut calls = 0;
        let result: Result<&str, (&str, u32)> = open_with_bounded_retry(
            4,
            |err: &&str| *err == "busy",
            |delay| sleeps.push(delay),
            || {
                calls += 1;
                if calls < 3 {
                    Err("busy")
                } else {
                    Ok("open")
                }
            },
        );
        assert_eq!(result, Ok("open"));
        assert_eq!(calls, 3);
        assert_eq!(
            sleeps,
            vec![
                Duration::from_millis(SERIAL_OPEN_RETRY_BASE_DELAY_MS),
                Duration::from_millis(SERIAL_OPEN_RETRY_BASE_DELAY_MS * 2),
            ]
        );

        // Permanent errors fail immediately without sleeping.
        let mut sleeps = Vec::new();
        let mut calls = 0;
        let result: Result<&str, (&str, u32)> = open_with_bounded_retry(
            5,
            |err: &&str| *err == "busy",
            |delay| sleeps.push(delay),
            || {
                calls += 1;
                Err("missing")
            },
        );
        assert_eq!(result, Err(("missing", 1)));
        assert_eq!(calls, 1);
        assert!(sleeps.is_empty());

        // Transient failures stop after the attempt budget.
        let mut sleeps = Vec::new();
        let mut calls = 0;
        let result: Result<&str, (&str, u32)> = open_with_bounded_retry(
            5,
            |err: &&str| *err == "busy",
            |delay| sleeps.push(delay),
            || {
                calls += 1;
                Err("busy")
            },
        );
        assert_eq!(result, Err(("busy", 5)));
        assert_eq!(calls, 5);
        assert_eq!(sleeps.len(), 4);
        assert_eq!(sleeps.last().copied(), Some(Duration::from_millis(240)));
    }

    #[test]
    fn serial_reconnect_spec_uses_latest_saved_profile() {
        let yaml = "schema_version: 1\nid: serial-board\nkind: terminal\nconnection:\n  type: serial\n  device: COM3\n  baud_rate: 115200\n";
        let (_dir, state) = core_state(&[("serial-board.yaml", yaml)]);
        let resolved = state.store.resolve("serial-board").unwrap();
        let fallback = SerialSpawnSpec::from_profile(&resolved.profile).unwrap();
        assert_eq!(fallback.baud_rate, 115_200);
        assert_eq!(fallback.encoding, rabby_adapter_serial::SerialEncoding::Utf8);

        let revision = state.store.entry("serial-board").unwrap().revision;
        let updated = yaml.replace("baud_rate: 115200", "baud_rate: 9600");
        state.store.save("serial-board", revision, &updated).unwrap();
        let spec = resolve_serial_reconnect_spec(&state.store, "serial-board", &fallback);
        assert_eq!(spec.baud_rate, 9600);
        assert_eq!(spec.device, "COM3");

        // Missing/malformed Profile falls back to the spec captured at open.
        let fallback_spec = resolve_serial_reconnect_spec(&state.store, "gone", &fallback);
        assert_eq!(fallback_spec.baud_rate, 115_200);
    }

    #[tokio::test]
    async fn session_open_telnet_connect_and_config_errors() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let closed = format!(
            "schema_version: 1\nid: telnet-closed\nkind: terminal\nconnection:\n  type: telnet\n  host: 127.0.0.1\n  port: {port}\n  connect_timeout_seconds: 1\n"
        );
        let bad = "schema_version: 1\nid: telnet-bad\nkind: terminal\nconnection:\n  type: telnet\n  host: 127.0.0.1\n  port: 0\n";
        let (_dir, state) = core_state(&[
            ("telnet-closed.yaml", closed.as_str()),
            ("telnet-bad.yaml", bad),
        ]);
        let (code, message) = expect_error(
            call(&state, Request::SessionOpen { profile_id: "telnet-closed".into(), background: false }).await,
        );
        assert_eq!(code, "telnet_connect_failed");
        assert!(message.contains(&port.to_string()), "unexpected message: {message}");

        let (code, _) = expect_error(
            call(&state, Request::SessionOpen { profile_id: "telnet-bad".into(), background: false }).await,
        );
        assert_eq!(code, "telnet_config_error");
        assert_eq!(state.supervisor.session_count(), 0);
    }

    #[tokio::test]
    async fn session_open_telnet_local_server_input_snapshot_close() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            // Telnet negotiation (WILL ECHO, DO NAWS) mixed with banner data.
            let banner: &[u8] = &[
                255, 251, 1, b'w', b'e', b'l', b'c', b'o', b'm', b'e', b'\r', b'\n', 255, 253, 31,
            ];
            let _ = socket.write_all(banner).await;
            let mut buf = [0u8; 512];
            loop {
                match socket.read(&mut buf).await {
                    Ok(0) => break,
                    Ok(n) => {
                        let got_ping = buf[..n].windows(4).any(|w| w == b"ping");
                        if got_ping {
                            let _ = socket.write_all(b"pong\r\n").await;
                        }
                    }
                    Err(_) => break,
                }
            }
        });

        let yaml = format!(
            "schema_version: 1\nid: telnet-core-it\nkind: terminal\nconnection:\n  type: telnet\n  host: 127.0.0.1\n  port: {port}\n  connect_timeout_seconds: 5\n"
        );
        let (_dir, state) = core_state(&[("telnet-core-it.yaml", yaml.as_str())]);
        let response = call(
            &state,
            Request::SessionOpen { profile_id: "telnet-core-it".into(), background: false },
        )
        .await;
        let info = match response {
            Response::Session(info) => info,
            other => panic!("expected telnet session, got {other:?}"),
        };
        assert_eq!(info.connection_type, ConnectionType::Telnet);
        assert_eq!(state.supervisor.session_count(), 1);

        // Banner (with IAC bytes stripped) reaches the terminal snapshot.
        let mut saw_welcome = false;
        for _ in 0..100 {
            let snap = state.supervisor.snapshot(&info.id).await.unwrap();
            if snapshot_text(&snap).contains("welcome") {
                saw_welcome = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(saw_welcome, "telnet banner not rendered in terminal snapshot");

        // session.input -> telnet write -> server reply -> snapshot.
        let response = call(
            &state,
            Request::SessionInput {
                session_id: info.id.clone(),
                target: Target::Session(info.id.clone()),
                data_base64: BASE64.encode(b"ping\r"),
                source: ClientSource::Cli,
            },
        )
        .await;
        assert!(matches!(response, Response::Ok), "unexpected input response: {response:?}");

        let mut saw_pong = false;
        for _ in 0..150 {
            let snap = state.supervisor.snapshot(&info.id).await.unwrap();
            if snapshot_text(&snap).contains("pong") {
                saw_pong = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(saw_pong, "telnet reply not rendered in terminal snapshot");

        let response = call(
            &state,
            Request::SessionSnapshot { session_id: info.id.clone() },
        )
        .await;
        match response {
            Response::Snapshot(snap) => assert!(snapshot_text(&snap).contains("pong")),
            other => panic!("expected snapshot, got {other:?}"),
        }

        let response = call(&state, Request::SessionClose { session_id: info.id }).await;
        assert!(matches!(response, Response::Ok), "unexpected close response: {response:?}");
        assert_eq!(state.supervisor.session_count(), 0);
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), server).await;
    }

    #[tokio::test]
    async fn telnet_session_reconnects_after_transport_eof_via_core() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            // First connection: send a banner then drop to simulate a link failure.
            if let Ok((mut socket, _)) = listener.accept().await {
                let _ = socket.write_all(b"first-banner\r\n").await;
                let _ = socket.shutdown().await;
                drop(socket);
            }
            // Second connection: stays up, answers ping.
            if let Ok((mut socket, _)) = listener.accept().await {
                if socket.write_all(b"second-banner\r\n").await.is_err() {
                    return;
                }
                let mut buf = [0u8; 512];
                loop {
                    match socket.read(&mut buf).await {
                        Ok(0) => break,
                        Ok(n) => {
                            if buf[..n].windows(4).any(|w| w == b"ping") {
                                if socket.write_all(b"pong\r\n").await.is_err() {
                                    break;
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
            }
        });

        let yaml = format!(
            "schema_version: 1\nid: telnet-reconnect-it\nkind: terminal\nconnection:\n  type: telnet\n  host: 127.0.0.1\n  port: {port}\n  connect_timeout_seconds: 5\nruntime:\n  reconnect:\n    enabled: true\n    max_retries: 3\n    initial_backoff_ms: 30\n    max_backoff_ms: 60\n"
        );
        let (_dir, state) = core_state(&[("telnet-reconnect-it.yaml", yaml.as_str())]);
        let mut events = state.supervisor.subscribe_events();
        let response = call(
            &state,
            Request::SessionOpen { profile_id: "telnet-reconnect-it".into(), background: false },
        )
        .await;
        let info = match response {
            Response::Session(info) => info,
            other => panic!("expected session, got {other:?}"),
        };
        assert_eq!(info.connection_type, ConnectionType::Telnet);

        let mut saw_states = Vec::new();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(6);
        loop {
            match tokio::time::timeout(std::time::Duration::from_millis(100), events.recv()).await {
                Ok(Ok(rabby_session::SupervisorEvent::StateChanged { session_id, state: st }))
                    if session_id == info.id =>
                {
                    saw_states.push(st);
                }
                _ => {}
            }
            let snap = state.supervisor.snapshot(&info.id).await.unwrap();
            let text = snapshot_text(&snap);
            let cur = state.supervisor.get_info(&info.id).unwrap().state;
            if text.contains("second-banner") && cur == rabby_protocol::SessionState::Connected {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                panic!("telnet session did not reconnect: state={cur:?} text={text:?} states={saw_states:?}");
            }
        }
        assert!(
            saw_states.contains(&rabby_protocol::SessionState::Disconnected),
            "missing Disconnected transition: {saw_states:?}"
        );
        assert!(
            saw_states.contains(&rabby_protocol::SessionState::Reconnecting),
            "missing Reconnecting transition: {saw_states:?}"
        );
        let snap = state.supervisor.snapshot(&info.id).await.unwrap();
        let text = snapshot_text(&snap);
        assert!(text.contains("first-banner"), "history lost after reconnect: {text}");
        assert!(text.contains("second-banner"), "new output missing: {text}");

        // Input works on the rebuilt transport.
        let response = call(
            &state,
            Request::SessionInput {
                session_id: info.id.clone(),
                target: Target::Session(info.id.clone()),
                data_base64: BASE64.encode(b"ping\r"),
                source: ClientSource::Cli,
            },
        )
        .await;
        assert!(matches!(response, Response::Ok), "unexpected input response: {response:?}");
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let snap = state.supervisor.snapshot(&info.id).await.unwrap();
            if snapshot_text(&snap).contains("pong") {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "pong not rendered after reconnect");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }

        let response = call(&state, Request::SessionClose { session_id: info.id }).await;
        assert!(matches!(response, Response::Ok));
        assert_eq!(state.supervisor.session_count(), 0);
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), server).await;
    }

    #[tokio::test]
    async fn local_session_process_exit_disconnects_and_reconnects_in_place() {
        #[cfg(windows)]
        let (program, args) = ("cmd.exe", "args: [\"/Q\"]");
        #[cfg(not(windows))]
        let (program, args) = ("/bin/sh", "args: []");
        let yaml = format!(
            "schema_version: 1\nid: local-exit\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args}\nruntime:\n  reconnect:\n    enabled: true\n    max_retries: 5\n    initial_backoff_ms: 20\n    max_backoff_ms: 40\n"
        );
        let (_dir, state) = core_state(&[("local-exit.yaml", yaml.as_str())]);
        let response = call(&state, Request::SessionOpen { profile_id: "local-exit".into(), background: false }).await;
        let info = match response {
            Response::Session(info) => info,
            other => panic!("expected session, got {other:?}"),
        };
        assert!(!info.recording, "recording is off by default");
        let send = |text: String| {
            let state = Arc::clone(&state);
            let sid = info.id.clone();
            async move {
                match call(
                    &state,
                    Request::SessionInput {
                        session_id: sid.clone(),
                        target: Target::Session(sid),
                        data_base64: BASE64.encode(text.as_bytes()),
                        source: ClientSource::Cli,
                    },
                )
                .await
                {
                    Response::Ok => {}
                    other => panic!("unexpected input response: {other:?}"),
                }
            }
        };
        let wait_text = |needle: &'static str| {
            let state = Arc::clone(&state);
            let sid = info.id.clone();
            async move {
                let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
                loop {
                    let snap = state.supervisor.snapshot(&sid).await.unwrap();
                    if snapshot_text(&snap).contains(needle) {
                        break;
                    }
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "text '{needle}' never appeared; screen: {}",
                        snapshot_text(&snap)
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                }
            }
        };
        send("echo FIRST_MARKER_1\r".into()).await;
        wait_text("FIRST_MARKER_1").await;

        // Stats count real I/O bytes and never leak contents.
        match call(&state, Request::SessionStats { session_id: info.id.clone() }).await {
            Response::SessionStats { stats, .. } => {
                assert!(stats.output_bytes > 0, "{stats:?}");
                assert!(stats.input_bytes > 0, "{stats:?}");
            }
            other => panic!("unexpected stats response: {other:?}"),
        }

        // Local PTY process exit becomes Disconnected (never Reconnecting or
        // Closed) so the session stays retryable while keeping its id/history.
        send("exit\r".into()).await;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
        loop {
            let cur = state.supervisor.get_info(&info.id).unwrap().state;
            if cur == rabby_protocol::SessionState::Disconnected {
                break;
            }
            assert_ne!(
                cur,
                rabby_protocol::SessionState::Reconnecting,
                "local PTY must not auto-reconnect even with runtime.reconnect.enabled"
            );
            assert_ne!(cur, rabby_protocol::SessionState::Closed, "local session must stay retryable");
            assert!(
                tokio::time::Instant::now() < deadline,
                "local session did not reach Disconnected (state={cur:?})"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }

        // Explicit reconnect keeps the same session id and reopens the shell.
        let first = match call(&state, Request::SessionReconnect { session_id: info.id.clone() }).await {
            Response::SessionReconnect { accepted, session } => {
                assert!(accepted);
                assert_eq!(session.id, info.id);
                session
            }
            other => panic!("unexpected reconnect response: {other:?}"),
        };
        assert_ne!(first.state, rabby_protocol::SessionState::Closed);
        // A duplicate click while reconnecting/connected is coalesced.
        let second = call(&state, Request::SessionReconnect { session_id: info.id.clone() }).await;
        assert!(matches!(second, Response::SessionReconnect { accepted: true, .. }));
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
        loop {
            let cur = state.supervisor.get_info(&info.id).unwrap().state;
            if cur == rabby_protocol::SessionState::Connected {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "local session did not reconnect (state={cur:?})"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(state.supervisor.session_count(), 1, "reconnect must not create a new session");
        send("echo SECOND_MARKER_2\r".into()).await;
        wait_text("FIRST_MARKER_1").await;
        wait_text("SECOND_MARKER_2").await;

        // Unknown session reports structured not_found.
        match call(&state, Request::SessionReconnect { session_id: "s-missing".into() }).await {
            Response::Error { code, .. } => assert_eq!(code, "not_found"),
            other => panic!("unexpected reconnect error response: {other:?}"),
        }
        let response = call(&state, Request::SessionClose { session_id: info.id }).await;
        assert!(matches!(response, Response::Ok));
        assert_eq!(state.supervisor.session_count(), 0);
    }

    #[tokio::test]
    async fn session_logging_toggle_and_default_on_flag_record_output() {
        #[cfg(windows)]
        let (program, args) = ("cmd.exe", "args: [\"/Q\"]");
        #[cfg(not(windows))]
        let (program, args) = ("/bin/sh", "args: []");
        let yaml = format!(
            "schema_version: 1\nid: local-log\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args}\n"
        );
        let logs = tempfile::tempdir().unwrap();
        let log_dir = logs.path().display().to_string().replace('\\', "/");
        let global = format!(
            "schema_version: 1\nid: global\nkind: global\nname: Global\nlogging:\n  sessions:\n    enabled: false\n    dir: '{log_dir}'\n    format: text\n"
        );
        let (_dir, state) = core_state(&[("global.yaml", global.as_str()), ("local-log.yaml", yaml.as_str())]);
        let info = match call(&state, Request::SessionOpen { profile_id: "local-log".into(), background: false }).await {
            Response::Session(info) => info,
            other => panic!("expected session, got {other:?}"),
        };
        assert!(!info.recording, "default config has recording off");
        match call(&state, Request::SessionLogging { session_id: info.id.clone(), enabled: None }).await {
            Response::SessionLogging { recording: false, .. } => {}
            other => panic!("unexpected logging query: {other:?}"),
        }
        // Toggle live recording on through the same RPC the GUI status bar uses.
        match call(&state, Request::SessionLogging { session_id: info.id.clone(), enabled: Some(true) }).await {
            Response::SessionLogging { recording: true, .. } => {}
            other => panic!("unexpected logging enable: {other:?}"),
        }
        match call(&state, Request::SessionList).await {
            Response::Sessions(list) => {
                let s = list.iter().find(|s| s.id == info.id).unwrap();
                assert!(s.recording, "SessionInfo must reflect live recording state");
            }
            other => panic!("unexpected session list: {other:?}"),
        }
        let marker = "LOG_RECORD_MARKER_ABC";
        let _ = call(
            &state,
            Request::SessionInput {
                session_id: info.id.clone(),
                target: Target::Session(info.id.clone()),
                data_base64: BASE64.encode(format!("echo {marker}\r").as_bytes()),
                source: ClientSource::Cli,
            },
        )
        .await;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
        loop {
            let snap = state.supervisor.snapshot(&info.id).await.unwrap();
            if snapshot_text(&snap).contains(marker) {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "marker never rendered");
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        match call(&state, Request::SessionLogging { session_id: info.id.clone(), enabled: Some(false) }).await {
            Response::SessionLogging { recording: false, .. } => {}
            other => panic!("unexpected logging disable: {other:?}"),
        }
        call(&state, Request::SessionClose { session_id: info.id.clone() }).await;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(4);
        loop {
            let contents: Vec<String> = std::fs::read_dir(logs.path())
                .map(|rd| {
                    rd.flatten()
                        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
                        .collect()
                })
                .unwrap_or_default();
            if contents.iter().any(|c| c.contains(marker)) {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "manual recording did not write marker into {log_dir}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        }

        // Persistent default-on flag (`global.logging.sessions.enabled: true`):
        // a new session starts recording automatically and reports it.
        let logs2 = tempfile::tempdir().unwrap();
        let log_dir2 = logs2.path().display().to_string().replace('\\', "/");
        let global_on = format!(
            "schema_version: 1\nid: global\nkind: global\nname: Global\nlogging:\n  sessions:\n    enabled: true\n    dir: '{log_dir2}'\n    format: text\n"
        );
        let (_dir2, state2) = core_state(&[("global.yaml", global_on.as_str()), ("local-log.yaml", yaml.as_str())]);
        let info2 = match call(&state2, Request::SessionOpen { profile_id: "local-log".into(), background: false }).await {
            Response::Session(info) => info,
            other => panic!("expected session, got {other:?}"),
        };
        assert!(info2.recording, "default-on flag must start recording on open");
        match call(&state2, Request::SessionLogging { session_id: info2.id.clone(), enabled: None }).await {
            Response::SessionLogging { recording: true, .. } => {}
            other => panic!("unexpected default-on logging query: {other:?}"),
        }
        let marker2 = "DEFAULT_ON_MARKER_XYZ";
        let _ = call(
            &state2,
            Request::SessionInput {
                session_id: info2.id.clone(),
                target: Target::Session(info2.id.clone()),
                data_base64: BASE64.encode(format!("echo {marker2}\r").as_bytes()),
                source: ClientSource::Cli,
            },
        )
        .await;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
        loop {
            let snap = state2.supervisor.snapshot(&info2.id).await.unwrap();
            if snapshot_text(&snap).contains(marker2) {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "default-on marker never rendered");
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        call(&state2, Request::SessionClose { session_id: info2.id.clone() }).await;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(4);
        loop {
            let contents: Vec<String> = std::fs::read_dir(logs2.path())
                .map(|rd| {
                    rd.flatten()
                        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
                        .collect()
                })
                .unwrap_or_default();
            if contents.iter().any(|c| c.contains(marker2)) {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "default-on recording did not write marker into {log_dir2}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        }
    }

    #[tokio::test]
    async fn session_logging_writes_timestamp_template_and_group_directory() {
        #[cfg(windows)]
        let (program, args) = ("cmd.exe", "args: [\"/Q\"]");
        #[cfg(not(windows))]
        let (program, args) = ("/bin/sh", "args: []");
        let logs = tempfile::tempdir().unwrap();
        let log_dir = logs.path().display().to_string().replace('\\', "/");
        let yaml = format!(
            "schema_version: 1\nid: local-group-log\nkind: terminal\ngroup: work\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args}\n"
        );
        let global = format!(
            "schema_version: 1\nid: global\nkind: global\nname: Global\nlogging:\n  timezone: utc\n  sessions:\n    enabled: true\n    dir: '{log_dir}'\n    format: text\n    timestamps: true\n    timestamp_template: '{{epoch}} {{date}} {{time}} {{offset}}'\n    filename_template: 'core-{{group}}-{{session}}'\n    group_dirs: true\n    scope: output\n"
        );
        let (_dir, state) = core_state(&[
            ("global.yaml", global.as_str()),
            ("local-group-log.yaml", yaml.as_str()),
        ]);
        let info = match call(
            &state,
            Request::SessionOpen {
                profile_id: "local-group-log".into(),
                background: false,
            },
        )
        .await
        {
            Response::Session(info) => info,
            other => panic!("expected session, got {other:?}"),
        };
        assert!(info.recording, "enabled=true records by default");
        let marker = "GROUP_LOG_TIMESTAMP_MARKER";
        let _ = call(
            &state,
            Request::SessionInput {
                session_id: info.id.clone(),
                target: Target::Session(info.id.clone()),
                data_base64: BASE64.encode(format!("echo {marker}\r").as_bytes()),
                source: ClientSource::Cli,
            },
        )
        .await;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
        loop {
            let snap = state.supervisor.snapshot(&info.id).await.unwrap();
            if snapshot_text(&snap).contains(marker) {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "marker never rendered");
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        call(&state, Request::SessionClose { session_id: info.id.clone() }).await;
        let group_dir = logs.path().join("work");
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(4);
        let mut found: Option<String> = None;
        while tokio::time::Instant::now() < deadline {
            if let Ok(rd) = std::fs::read_dir(&group_dir) {
                for entry in rd.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if let Ok(content) = std::fs::read_to_string(entry.path()) {
                        if content.contains(marker) {
                            assert!(
                                name.starts_with(&format!("core-work-{}.", info.id)),
                                "filename template must render group/session: {name}"
                            );
                            found = Some(content);
                            break;
                        }
                    }
                }
            }
            if found.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        }
        let content = found.expect("log file written under group directory");
        let marker_line = content
            .lines()
            .find(|line| line.contains(marker))
            .expect("marker line present");
        // `<epoch> <YYYY-MM-DD> <HH:MM:SS> Z INFO output ...`
        let parts: Vec<&str> = marker_line.splitn(6, ' ').collect();
        assert_eq!(parts.len(), 6, "{marker_line}");
        assert!(parts[0].chars().all(|c| c.is_ascii_digit()), "{marker_line}");
        assert_eq!(parts[1].len(), 10, "{marker_line}");
        assert_eq!(parts[2].len(), 8, "{marker_line}");
        assert_eq!(parts[3], "Z", "{marker_line}");
        assert_eq!(parts[4], "INFO", "{marker_line}");
        assert!(parts[5].starts_with("output "), "{marker_line}");
    }

    #[tokio::test]
    async fn logging_is_native_core_feature_and_builtin_style_ids_are_not_plugins() {
        #[cfg(windows)]
        let (program, args) = ("cmd.exe", "args: [\"/Q\"]");
        #[cfg(not(windows))]
        let (program, args) = ("/bin/sh", "args: []");
        let yaml = format!(
            "schema_version: 1\nid: local-native-log\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args}\n"
        );
        let logs = tempfile::tempdir().unwrap();
        let log_dir = logs.path().display().to_string().replace('\\', "/");
        // `plugins.entries.com.rabby.builtin.*` are ordinary config entries
        // with no matching discovered plugin; they never produce builtin plugins.
        let global = format!(
            "schema_version: 1\nid: global\nkind: global\nname: Global\nlogging:\n  sessions:\n    enabled: false\n    dir: '{log_dir}'\n    format: text\nplugins:\n  entries:\n    com.rabby.builtin.logging:\n      enabled: false\n      operations: []\n      events: []\n    com.rabby.builtin.command-bar:\n      enabled: false\n      operations: []\n      events: []\n"
        );
        let (dir, state) = core_state(&[
            ("global.yaml", global.as_str()),
            ("local-native-log.yaml", yaml.as_str()),
        ]);

        // No builtin plugins appear in plugin.list / plugin.status.
        let plugins = match call(&state, Request::PluginList).await {
            Response::PluginList { plugins } => plugins,
            other => panic!("unexpected plugin list: {other:?}"),
        };
        assert!(
            !plugins.iter().any(|p| p.id.starts_with("com.rabby.builtin.")),
            "builtin plugins must not be listed: {plugins:?}"
        );
        let (code, _) = expect_error(
            call(
                &state,
                Request::PluginStatus {
                    plugin_id: "com.rabby.builtin.logging".into(),
                },
            )
            .await,
        );
        assert_eq!(code, "plugin_not_found");

        // Native session.logging works regardless of plugin entries.
        let info = match call(
            &state,
            Request::SessionOpen {
                profile_id: "local-native-log".into(),
                background: false,
            },
        )
        .await
        {
            Response::Session(info) => info,
            other => panic!("expected session, got {other:?}"),
        };
        assert!(!info.recording);
        match call(&state, Request::SessionLogging { session_id: info.id.clone(), enabled: Some(true) }).await {
            Response::SessionLogging { recording: true, .. } => {}
            other => panic!("unexpected logging enable: {other:?}"),
        }
        let marker = "NATIVE_LOG_MARKER";
        let _ = call(
            &state,
            Request::SessionInput {
                session_id: info.id.clone(),
                target: Target::Session(info.id.clone()),
                data_base64: BASE64.encode(format!("echo {marker}\r").as_bytes()),
                source: ClientSource::Cli,
            },
        )
        .await;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
        loop {
            let snap = state.supervisor.snapshot(&info.id).await.unwrap();
            if snapshot_text(&snap).contains(marker) {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "marker never rendered");
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        match call(&state, Request::SessionLogging { session_id: info.id.clone(), enabled: Some(false) }).await {
            Response::SessionLogging { recording: false, .. } => {}
            other => panic!("unexpected logging disable: {other:?}"),
        }
        call(&state, Request::SessionClose { session_id: info.id.clone() }).await;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(4);
        loop {
            let contents: Vec<String> = std::fs::read_dir(logs.path())
                .map(|rd| {
                    rd.flatten()
                        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
                        .collect()
                })
                .unwrap_or_default();
            if contents.iter().any(|c| c.contains(marker)) {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "native session logging did not write marker into {log_dir}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        }

        // Plugin entries do not block native logging hot reloads.
        let global_default_on = format!(
            "schema_version: 1\nid: global\nkind: global\nname: Global\nlogging:\n  sessions:\n    enabled: true\n    dir: '{log_dir}'\n    format: text\nplugins:\n  entries:\n    com.rabby.builtin.logging:\n      enabled: false\n      operations: []\n      events: []\n"
        );
        std::fs::write(dir.path().join("global.yaml"), &global_default_on).unwrap();
        state.store.reload().unwrap();
        state.reload_plugins().await;
        let info2 = match call(
            &state,
            Request::SessionOpen {
                profile_id: "local-native-log".into(),
                background: false,
            },
        )
        .await
        {
            Response::Session(info) => info,
            other => panic!("session open failed: {other:?}"),
        };
        assert!(info2.recording, "global.logging.sessions.enabled=true must auto-record");
        match call(&state, Request::SessionLogging { session_id: info2.id.clone(), enabled: None }).await {
            Response::SessionLogging { recording: true, .. } => {}
            other => panic!("unexpected logging query: {other:?}"),
        }
        call(&state, Request::SessionClose { session_id: info2.id.clone() }).await;
    }

    #[tokio::test]
    async fn session_logging_feature_master_switch_blocks_auto_and_explicit_recording() {
        #[cfg(windows)]
        let (program, args) = ("cmd.exe", "args: [\"/Q\"]");
        #[cfg(not(windows))]
        let (program, args) = ("/bin/sh", "args: []");
        let yaml = format!(
            "schema_version: 1\nid: local-log-master\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args}\n"
        );
        let logs = tempfile::tempdir().unwrap();
        let log_dir = logs.path().display().to_string().replace('\\', "/");
        let global_off = format!(
            "schema_version: 1\nid: global\nkind: global\nname: Global\nlogging:\n  sessions:\n    feature_enabled: false\n    enabled: true\n    dir: '{log_dir}'\n    format: text\n"
        );
        let (dir, state) = core_state(&[
            ("global.yaml", global_off.as_str()),
            ("local-log-master.yaml", yaml.as_str()),
        ]);
        let info = match call(
            &state,
            Request::SessionOpen {
                profile_id: "local-log-master".into(),
                background: false,
            },
        )
        .await
        {
            Response::Session(info) => info,
            other => panic!("expected session, got {other:?}"),
        };
        assert!(
            !info.recording,
            "feature_enabled=false must suppress default-on auto recording"
        );
        let (code, _) = expect_error(
            call(
                &state,
                Request::SessionLogging {
                    session_id: info.id.clone(),
                    enabled: Some(true),
                },
            )
            .await,
        );
        assert_eq!(code, "logging_disabled");
        match call(&state, Request::SessionLogging { session_id: info.id.clone(), enabled: None }).await {
            Response::SessionLogging { recording: false, .. } => {}
            other => panic!("unexpected logging query: {other:?}"),
        }

        // Hot reload: enabling the feature lets a new session auto-record;
        // turning the master switch off again stops active recordings.
        let global_on = format!(
            "schema_version: 1\nid: global\nkind: global\nname: Global\nlogging:\n  sessions:\n    feature_enabled: true\n    enabled: true\n    dir: '{log_dir}'\n    format: text\n"
        );
        std::fs::write(dir.path().join("global.yaml"), &global_on).unwrap();
        state.store.reload().unwrap();
        assert!(state.session_logging_feature_enabled());
        let info2 = match call(
            &state,
            Request::SessionOpen {
                profile_id: "local-log-master".into(),
                background: false,
            },
        )
        .await
        {
            Response::Session(info) => info,
            other => panic!("expected session, got {other:?}"),
        };
        assert!(info2.recording, "feature_enabled=true restores auto recording");
        let global_stop = format!(
            "schema_version: 1\nid: global\nkind: global\nname: Global\nlogging:\n  sessions:\n    feature_enabled: false\n    enabled: true\n    dir: '{log_dir}'\n    format: text\n"
        );
        std::fs::write(dir.path().join("global.yaml"), &global_stop).unwrap();
        state.store.reload().unwrap();
        state.reload_session_logging().await;
        match call(&state, Request::SessionLogging { session_id: info2.id.clone(), enabled: None }).await {
            Response::SessionLogging { recording: false, .. } => {}
            other => panic!("master switch off did not stop active recording: {other:?}"),
        }
        call(&state, Request::SessionClose { session_id: info.id.clone() }).await;
        call(&state, Request::SessionClose { session_id: info2.id.clone() }).await;
    }

    #[tokio::test]
    async fn system_shutdown_rpc_requests_graceful_shutdown_once_and_emits_event() {
        let (_dir, state) = core_state(&[]);
        assert!(!state.shutdown_requested());
        // Ordinary requests never request shutdown.
        let status = call(&state, Request::SystemStatus).await;
        assert!(matches!(status, Response::Status { .. }));
        assert!(!state.shutdown_requested());
        let mut events = state.events.subscribe();
        let response = call(&state, Request::SystemShutdown).await;
        assert!(matches!(response, Response::Ok), "unexpected: {response:?}");
        assert!(state.shutdown_requested());
        // Main loop wake-up signal is observable immediately.
        tokio::time::timeout(std::time::Duration::from_secs(1), state.wait_for_shutdown())
            .await
            .expect("shutdown notification triggered");
        // Running the same graceful shutdown path closes sessions and emits
        // `core.shutdown` before exiting.
        let closed = state.shutdown(std::time::Duration::ZERO).await;
        assert_eq!(closed, 0);
        let mut saw_shutdown = false;
        while let Ok(ev) = events.try_recv() {
            if matches!(ev, Event::CoreShutdown) {
                saw_shutdown = true;
            }
        }
        assert!(saw_shutdown, "system.shutdown must lead to core.shutdown broadcast");
        // Capability is advertised so clients can feature-detect the RPC.
        assert!(state.capabilities().iter().any(|c| c == "system.shutdown"));
    }

    #[tokio::test]
    async fn graceful_shutdown_emits_core_shutdown_and_closes_sessions() {
        #[cfg(windows)]
        let program = "cmd.exe";
        #[cfg(not(windows))]
        let program = "/bin/sh";
        let yaml = format!(
            "schema_version: 1\nid: local-shutdown\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n  cwd: \"~\"\n"
        );
        let (_dir, state) = core_state(&[("local-shutdown.yaml", yaml.as_str())]);
        let mut events = state.events.subscribe();
        let response = call(&state, Request::SessionOpen { profile_id: "local-shutdown".into(), background: false }).await;
        assert!(matches!(response, Response::Session(_)), "unexpected open response: {response:?}");
        assert_eq!(state.supervisor.session_count(), 1);
        let closed = state.shutdown(std::time::Duration::from_millis(50)).await;
        assert_eq!(closed, 1);
        assert_eq!(state.supervisor.session_count(), 0);
        let mut saw_shutdown = false;
        while let Ok(ev) = events.try_recv() {
            if matches!(ev, Event::CoreShutdown) {
                saw_shutdown = true;
            }
        }
        assert!(saw_shutdown, "core.shutdown event was not emitted before closing sessions");
    }

    #[tokio::test]
    async fn system_shutdown_rpc_returns_ok_and_wakes_main_loop_waiter() {
        let (_dir, state) = core_state(&[]);
        let waiter = state.wait_for_shutdown();
        tokio::pin!(waiter);
        let response = call(&state, Request::SystemShutdown).await;
        assert!(matches!(response, Response::Ok), "unexpected response: {response:?}");
        tokio::time::timeout(std::time::Duration::from_millis(500), &mut waiter)
            .await
            .expect("system.shutdown must wake the Core main loop");
    }

    #[tokio::test]
    async fn runtime_state_persists_session_metadata_and_updates_on_close() {
        #[cfg(windows)]
        let program = "cmd.exe";
        #[cfg(not(windows))]
        let program = "/bin/sh";
        let state_dir = tempfile::tempdir().unwrap();
        let yaml = format!(
            "schema_version: 1\nid: local-persist\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n  cwd: \"~\"\n"
        );
        let (_profiles, state) =
            core_state_with_runtime_state(&[("local-persist.yaml", yaml.as_str())], state_dir.path());
        let response = call(&state, Request::SessionOpen { profile_id: "local-persist".into(), background: false }).await;
        let info = match response {
            Response::Session(info) => info,
            other => panic!("unexpected open response: {other:?}"),
        };
        let store = RuntimeStateStore::new(state_dir.path());
        let persisted = store.load().unwrap().expect("state file written on session open");
        assert_eq!(persisted.schema_version, rabby_session::RUNTIME_STATE_SCHEMA_VERSION);
        assert_eq!(persisted.sessions.len(), 1);
        assert_eq!(persisted.sessions[0].id, info.id);
        assert_eq!(persisted.sessions[0].profile_id, "local-persist");
        assert_eq!(persisted.sessions[0].connection_type, ConnectionType::Local);
        assert_eq!(persisted.workspace.active_session_ids, vec![info.id.clone()]);

        let response = call(&state, Request::SessionClose { session_id: info.id.clone() }).await;
        assert!(matches!(response, Response::Ok));
        let after_close = store.load().unwrap().expect("state file still present");
        assert!(after_close.sessions.is_empty(), "closed session should be removed");
        assert!(after_close.workspace.active_session_ids.is_empty());
    }

    #[tokio::test]
    async fn graceful_shutdown_preserves_restore_snapshot_in_state_file() {
        #[cfg(windows)]
        let program = "cmd.exe";
        #[cfg(not(windows))]
        let program = "/bin/sh";
        let state_dir = tempfile::tempdir().unwrap();
        let yaml = format!(
            "schema_version: 1\nid: local-restore-snap\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n  cwd: \"~\"\n"
        );
        let (_profiles, state) = core_state_with_runtime_state(
            &[("local-restore-snap.yaml", yaml.as_str())],
            state_dir.path(),
        );
        let response = call(
            &state,
            Request::SessionOpen { profile_id: "local-restore-snap".into(), background: false },
        )
        .await;
        assert!(matches!(response, Response::Session(_)));
        assert_eq!(state.supervisor.session_count(), 1);
        let closed = state.shutdown(std::time::Duration::ZERO).await;
        assert_eq!(closed, 1);
        assert_eq!(state.supervisor.session_count(), 0);
        let persisted = RuntimeStateStore::new(state_dir.path()).load().unwrap().unwrap();
        assert_eq!(
            persisted.sessions.len(),
            1,
            "graceful shutdown must keep the pre-shutdown restore snapshot"
        );
        assert_eq!(persisted.sessions[0].profile_id, "local-restore-snap");
        assert_eq!(persisted.workspace.active_session_ids.len(), 1);
    }

    #[tokio::test]
    async fn restore_reopens_only_profiles_with_restore_enabled() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let accepted_srv = Arc::clone(&accepted);
        let server = tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                accepted_srv.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let _ = socket.write_all(b"restored-banner\r\n").await;
                let mut buf = [0u8; 64];
                let _ = socket.read(&mut buf).await;
                let _ = socket.shutdown().await;
            }
        });
        let restore_yaml = format!(
            "schema_version: 1\nid: telnet-restore\nkind: terminal\nconnection:\n  type: telnet\n  host: 127.0.0.1\n  port: {port}\n  connect_timeout_seconds: 5\nruntime:\n  restore:\n    enabled: true\n    include_scrollback: false\n    max_scrollback_mb: 16\n"
        );
        let no_restore_yaml = "schema_version: 1\nid: local-no-restore\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: cmd.exe\n";
        let state_dir = tempfile::tempdir().unwrap();
        let store = RuntimeStateStore::new(state_dir.path());
        store
            .save(&PersistedRuntimeState::capture(vec![
                rabby_protocol::SessionInfo {
                    id: "s-old-1".into(),
                    profile_id: "telnet-restore".into(),
                    state: rabby_protocol::SessionState::Connected,
                    connection_type: ConnectionType::Telnet,
                    profile_revision: 1,
                    recording: false,
                    display_name: "restore".into(),
                    alias: Some("Restored Telnet".into()),
                },
                rabby_protocol::SessionInfo {
                    id: "s-old-2".into(),
                    profile_id: "local-no-restore".into(),
                    state: rabby_protocol::SessionState::Connected,
                    connection_type: ConnectionType::Local,
                    profile_revision: 1,
                    recording: false,
                    display_name: "no restore".into(),
                    alias: None,
                },
                rabby_protocol::SessionInfo {
                    id: "s-old-3".into(),
                    profile_id: "missing-profile".into(),
                    state: rabby_protocol::SessionState::Connected,
                    connection_type: ConnectionType::Ssh,
                    profile_revision: 1,
                    recording: false,
                    display_name: "missing".into(),
                    alias: None,
                },
            ]))
            .unwrap();
        let (_profiles, state) = core_state_with_runtime_state(
            &[
                ("telnet-restore.yaml", restore_yaml.as_str()),
                ("local-no-restore.yaml", no_restore_yaml),
            ],
            state_dir.path(),
        );
        let summary = state.restore_from_state_store().await;
        assert_eq!(
            summary,
            RestoreSummary {
                restored: 1,
                skipped: 2,
                failed: 0
            }
        );
        assert_eq!(state.supervisor.session_count(), 1);
        let sessions = state.supervisor.list();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].profile_id, "telnet-restore");
        assert_eq!(
            sessions[0].id, "s-old-1",
            "restore reuses the persisted session id"
        );
        assert_eq!(sessions[0].alias.as_deref(), Some("Restored Telnet"));
        assert_eq!(sessions[0].display_name, "Restored Telnet");
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let snap = state.supervisor.snapshot(&sessions[0].id).await.unwrap();
            if snapshot_text(&snap).contains("restored-banner") {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "restored session did not receive banner");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(accepted.load(std::sync::atomic::Ordering::SeqCst), 1);
        // State file now reflects the newly restored session metadata.
        let persisted = store.load().unwrap().unwrap();
        assert_eq!(persisted.sessions.len(), 1);
        assert_eq!(persisted.sessions[0].profile_id, "telnet-restore");
        assert_eq!(persisted.sessions[0].id, "s-old-1");
        assert_eq!(persisted.sessions[0].alias.as_deref(), Some("Restored Telnet"));
        let response = call(
            &state,
            Request::SessionClose { session_id: sessions[0].id.clone() },
        )
        .await;
        assert!(matches!(response, Response::Ok));
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), server).await;
    }

    #[tokio::test]
    async fn profile_rename_refreshes_open_session_display_name_unless_aliased() {
        #[cfg(windows)]
        let (program, args) = ("cmd.exe", "args: [\"/Q\"]");
        #[cfg(not(windows))]
        let (program, args) = ("/bin/sh", "args: []");
        let yaml = format!(
            "schema_version: 1\nid: rename-profile\nkind: terminal\nname: Old Name\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args}\n"
        );
        let (_dir, state) = core_state(&[("rename-profile.yaml", yaml.as_str())]);
        let info = match call(
            &state,
            Request::SessionOpen {
                profile_id: "rename-profile".into(),
                background: false,
            },
        )
        .await
        {
            Response::Session(info) => info,
            other => panic!("unexpected open: {other:?}"),
        };
        assert_eq!(info.display_name, "Old Name");
        let updated = format!(
            "schema_version: 1\nid: rename-profile\nkind: terminal\nname: New Name\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args}\n"
        );
        let revision = state.store.entry("rename-profile").unwrap().revision;
        match call(
            &state,
            Request::ProfileSave {
                id: "rename-profile".into(),
                expected_revision: revision,
                content: updated.clone(),
            },
        )
        .await
        {
            Response::Saved { .. } => {}
            other => panic!("unexpected save: {other:?}"),
        }
        assert_eq!(
            state.supervisor.get_info(&info.id).unwrap().display_name,
            "New Name",
            "Profile rename refreshes default session name"
        );
        // Explicit alias wins over later Profile renames.
        match call(
            &state,
            Request::SessionRename {
                session_id: info.id.clone(),
                alias: Some("Pinned".into()),
            },
        )
        .await
        {
            Response::SessionRenamed(info) => assert_eq!(info.display_name, "Pinned"),
            other => panic!("unexpected rename: {other:?}"),
        }
        let revision = state.store.entry("rename-profile").unwrap().revision;
        let updated_again = updated.replace("New Name", "Third Name");
        match call(
            &state,
            Request::ProfileSave {
                id: "rename-profile".into(),
                expected_revision: revision,
                content: updated_again,
            },
        )
        .await
        {
            Response::Saved { .. } => {}
            other => panic!("unexpected save: {other:?}"),
        }
        let after = state.supervisor.get_info(&info.id).unwrap();
        assert_eq!(after.display_name, "Pinned");
        assert_eq!(after.alias.as_deref(), Some("Pinned"));
        call(&state, Request::SessionClose { session_id: info.id }).await;
    }

    #[tokio::test]
    async fn restore_preserves_session_recording_alias_and_id() {
        #[cfg(windows)]
        let (program, args) = ("cmd.exe", "args: [\"/Q\"]");
        #[cfg(not(windows))]
        let (program, args) = ("/bin/sh", "args: []");
        let profile_yaml = format!(
            "schema_version: 1\nid: restore-state\nkind: terminal\nname: Restore State\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args}\nruntime:\n  restore:\n    enabled: true\n    include_scrollback: false\n    max_scrollback_mb: 16\n"
        );
        let logs = tempfile::tempdir().unwrap();
        let log_dir = logs.path().display().to_string().replace('\\', "/");
        let global_yaml = format!(
            "schema_version: 1\nid: global\nkind: global\nlogging:\n  sessions:\n    enabled: false\n    dir: '{log_dir}'\n    format: text\n"
        );
        let state_dir = tempfile::tempdir().unwrap();
        let (_profiles1, state1) = core_state_with_runtime_state(
            &[
                ("global.yaml", global_yaml.as_str()),
                ("restore-state.yaml", profile_yaml.as_str()),
            ],
            state_dir.path(),
        );
        let info = match call(
            &state1,
            Request::SessionOpen {
                profile_id: "restore-state".into(),
                background: false,
            },
        )
        .await
        {
            Response::Session(info) => info,
            other => panic!("expected session, got {other:?}"),
        };
        assert!(!info.recording);
        // Rename alias + enable live recording before graceful shutdown.
        match call(
            &state1,
            Request::SessionRename {
                session_id: info.id.clone(),
                alias: Some("  Build Shell  ".into()),
            },
        )
        .await
        {
            Response::SessionRenamed(renamed) => {
                assert_eq!(renamed.alias.as_deref(), Some("Build Shell"));
                assert_eq!(renamed.display_name, "Build Shell");
            }
            other => panic!("unexpected rename response: {other:?}"),
        }
        match call(
            &state1,
            Request::SessionLogging {
                session_id: info.id.clone(),
                enabled: Some(true),
            },
        )
        .await
        {
            Response::SessionLogging { recording: true, .. } => {}
            other => panic!("unexpected logging enable: {other:?}"),
        }
        state1.shutdown(std::time::Duration::ZERO).await;

        // Restart with a fresh Core state sharing the profile + state dirs.
        let (_profiles2, state2) = core_state_with_runtime_state(
            &[
                ("global.yaml", global_yaml.as_str()),
                ("restore-state.yaml", profile_yaml.as_str()),
            ],
            state_dir.path(),
        );
        let summary = state2.restore_from_state_store().await;
        assert_eq!(summary.restored, 1, "{summary:?}");
        let restored = state2
            .supervisor
            .list()
            .into_iter()
            .find(|s| s.id == info.id)
            .expect("restored session keeps its persisted id");
        assert_eq!(restored.id, info.id);
        assert_eq!(restored.profile_id, "restore-state");
        assert_eq!(restored.alias.as_deref(), Some("Build Shell"));
        assert_eq!(restored.display_name, "Build Shell");
        assert!(
            restored.recording,
            "persisted per-session recording=true must be restored"
        );
        match call(
            &state2,
            Request::SessionLogging {
                session_id: restored.id.clone(),
                enabled: None,
            },
        )
        .await
        {
            Response::SessionLogging { recording: true, .. } => {}
            other => panic!("unexpected restored logging query: {other:?}"),
        }
        // Clearing the alias via null restores automatic naming.
        match call(
            &state2,
            Request::SessionRename {
                session_id: restored.id.clone(),
                alias: None,
            },
        )
        .await
        {
            Response::SessionRenamed(renamed) => {
                assert_eq!(renamed.alias, None);
                assert_eq!(renamed.display_name, "Restore State");
            }
            other => panic!("unexpected rename clear response: {other:?}"),
        }
        call(
            &state2,
            Request::SessionClose {
                session_id: restored.id,
            },
        )
        .await;
    }

    #[tokio::test]
    async fn session_history_and_scrollback_restore_roundtrip() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        async fn spawn_banner_server(lines: usize, banner: &'static str, wait_for_input: bool) -> u16 {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            tokio::spawn(async move {
                if let Ok((mut socket, _)) = listener.accept().await {
                    if wait_for_input {
                        // Ignore initial telnet negotiation bytes and wait for
                        // the test's explicit trigger payload.
                        let mut seen = Vec::new();
                        let mut buf = [0u8; 64];
                        while !seen.windows(7).any(|w| w == b"trigger") {
                            match socket.read(&mut buf).await {
                                Ok(0) | Err(_) => break,
                                Ok(n) => seen.extend_from_slice(&buf[..n]),
                            }
                        }
                    }
                    let mut payload = String::new();
                    for i in 0..lines {
                        payload.push_str(&format!("SCROLL-OLD-{i}\r\n"));
                    }
                    payload.push_str(banner);
                    let _ = socket.write_all(payload.as_bytes()).await;
                    let mut buf = [0u8; 64];
                    let _ = socket.read(&mut buf).await;
                    let _ = socket.shutdown().await;
                }
            });
            port
        }

        let port1 = spawn_banner_server(60, "END-OLD-MARKER\r\n", false).await;
        let yaml1 = format!(
            "schema_version: 1\nid: telnet-scroll\nkind: terminal\nconnection:\n  type: telnet\n  host: 127.0.0.1\n  port: {port1}\n  connect_timeout_seconds: 5\nruntime:\n  restore:\n    enabled: true\n    include_scrollback: true\n    max_scrollback_mb: 1\n"
        );
        let state_dir = tempfile::tempdir().unwrap();
        let (_profiles1, state1) = core_state_with_runtime_state(
            &[("telnet-scroll.yaml", yaml1.as_str())],
            state_dir.path(),
        );
        let response = call(
            &state1,
            Request::SessionOpen { profile_id: "telnet-scroll".into(), background: false },
        )
        .await;
        let info = match response {
            Response::Session(info) => info,
            other => panic!("unexpected open response: {other:?}"),
        };
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let snap = state1.supervisor.snapshot(&info.id).await.unwrap();
            if snapshot_text(&snap).contains("END-OLD-MARKER") {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "server output not rendered");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }

        // 1) `session.history` returns scrollback older than the viewport.
        let response = call(
            &state1,
            Request::SessionHistory { session_id: info.id.clone(), max_lines: 0 },
        )
        .await;
        let history = match response {
            Response::History(h) => h,
            other => panic!("unexpected history response: {other:?}"),
        };
        assert!(history.total_lines >= 30, "expected retained history, got {}", history.total_lines);
        assert!(!history.truncated);
        assert_eq!(history.lines.len(), history.total_lines);
        let text: String = history
            .lines
            .iter()
            .map(|l| line_delta_text(l))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("SCROLL-OLD-0"), "oldest history line missing: {text}");
        assert!(text.contains("SCROLL-OLD-30"), "newer history line missing: {text}");

        let response = call(
            &state1,
            Request::SessionHistory { session_id: info.id.clone(), max_lines: 5 },
        )
        .await;
        match response {
            Response::History(h) => {
                assert_eq!(h.lines.len(), 5);
                assert!(h.truncated);
                let text: String = h
                    .lines
                    .iter()
                    .map(|l| line_delta_text(l))
                    .collect::<Vec<_>>()
                    .join("\n");
                assert!(!text.contains("SCROLL-OLD-0\n"));
            }
            other => panic!("unexpected history response: {other:?}"),
        }

        // 2) Graceful shutdown persists opt-in scrollback text.
        let closed = state1.shutdown(std::time::Duration::ZERO).await;
        assert_eq!(closed, 1);
        let persisted = RuntimeStateStore::new(state_dir.path()).load().unwrap().unwrap();
        let saved = persisted.sessions[0]
            .scrollback
            .as_ref()
            .expect("include_scrollback profile must persist scrollback");
        assert!(saved.text.contains("SCROLL-OLD-0"), "persisted text missing old line");
        assert!(saved.text.contains("END-OLD-MARKER"), "persisted text missing marker");
        assert!(saved.text.len() <= 1024 * 1024, "max_scrollback_mb bound exceeded");

        // 3) Restore reuses the persisted session id and seeds its scrollback.
        let port2 = spawn_banner_server(0, "NEW-BANNER\r\n", true).await;
        let yaml2 = format!(
            "schema_version: 1\nid: telnet-scroll\nkind: terminal\nconnection:\n  type: telnet\n  host: 127.0.0.1\n  port: {port2}\n  connect_timeout_seconds: 5\nruntime:\n  restore:\n    enabled: true\n    include_scrollback: true\n    max_scrollback_mb: 1\n"
        );
        let (_profiles2, state2) = core_state_with_runtime_state(
            &[("telnet-scroll.yaml", yaml2.as_str())],
            state_dir.path(),
        );
        let summary = state2.restore_from_state_store().await;
        assert_eq!(summary.restored, 1);
        let restored = state2.supervisor.list();
        assert_eq!(restored.len(), 1);
        let sid = restored[0].id.clone();
        assert_eq!(sid, info.id, "restore must reuse the persisted session id");
        // Wait for the restored transport and seeded scrollback before asking the
        // server to emit its new banner; otherwise the banner can arrive first
        // and be pushed out of the viewport by the seeded history.
        let connected_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let connected = state2
                .supervisor
                .list()
                .into_iter()
                .any(|s| s.id == sid && s.state == rabby_protocol::SessionState::Connected);
            if connected {
                break;
            }
            assert!(
                tokio::time::Instant::now() < connected_deadline,
                "restored telnet session did not connect"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        // Seeded scrollback is applied asynchronously after reconnect; wait
        // until it is rendered so the new banner is not pushed out later.
        let seeded_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let snap = state2.supervisor.snapshot(&sid).await.unwrap();
            if snapshot_text(&snap).contains("END-OLD-MARKER") {
                break;
            }
            assert!(
                tokio::time::Instant::now() < seeded_deadline,
                "restored scrollback not seeded"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let response = call(
            &state2,
            Request::SessionInput {
                session_id: sid.clone(),
                target: Target::Session(sid.clone()),
                data_base64: BASE64.encode(b"trigger\r"),
                source: ClientSource::Cli,
            },
        )
        .await;
        assert!(matches!(response, Response::Ok), "trigger input failed: {response:?}");
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let snap = state2.supervisor.snapshot(&sid).await.unwrap();
            if snapshot_text(&snap).contains("NEW-BANNER") {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "new banner not rendered");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let snap_text = snapshot_text(&state2.supervisor.snapshot(&sid).await.unwrap());
        let history = match call(
            &state2,
            Request::SessionHistory { session_id: sid.clone(), max_lines: 0 },
        )
        .await
        {
            Response::History(h) => h,
            other => panic!("unexpected history response: {other:?}"),
        };
        let history_text: String = history
            .lines
            .iter()
            .map(|l| line_delta_text(l))
            .collect::<Vec<_>>()
            .join("\n");
        let combined = format!("{snap_text}\n{history_text}");
        assert!(combined.contains("SCROLL-OLD-0"), "restored scrollback missing old content: {combined}");
        assert!(combined.contains("END-OLD-MARKER"), "restored scrollback missing marker: {combined}");
        assert!(combined.contains("NEW-BANNER"), "new session output missing: {combined}");
        let _ = call(&state2, Request::SessionClose { session_id: sid }).await;
    }

    #[test]
    fn truncate_utf8_tail_keeps_newest_bytes_on_char_boundary() {
        assert_eq!(truncate_utf8_tail("abcdef", 6), ("abcdef", false));
        assert_eq!(truncate_utf8_tail("abcdef", 10), ("abcdef", false));
        assert_eq!(truncate_utf8_tail("abcdef", 3), ("def", true));
        // Never split a multi-byte character: "a" + 3-byte char + "b".
        let text = "a中b";
        let (kept, dropped) = truncate_utf8_tail(text, 3);
        assert!(dropped);
        assert!(kept.len() <= 3);
        assert!(std::str::from_utf8(kept.as_bytes()).is_ok());
        assert!(kept.ends_with('b') || kept.is_empty());
    }

    #[test]
    fn fit_history_frame_truncates_oversized_history_to_newest_lines() {
        use rabby_protocol::{GlyphRun, LineDelta, StyleTableUpdate, TerminalHistory};
        let make_line = |row: usize, width: usize| LineDelta {
            row: row as u16,
            runs: vec![GlyphRun { column: 0, text: "x".repeat(width), style: 0 }],
        };
        // Small histories pass through untouched.
        let small = TerminalHistory {
            session_id: "s".into(),
            seq: 1,
            revision: 0,
            cols: 80,
            lines: vec![make_line(0, 8), make_line(1, 8)],
            styles: StyleTableUpdate::default(),
            total_lines: 2,
            truncated: false,
        };
        let fitted = fit_history_frame(small.clone());
        assert_eq!(fitted.lines.len(), 2);
        assert!(!fitted.truncated);
        assert_eq!(fitted.lines[0].runs[0].text, small.lines[0].runs[0].text);

        // ~9 MiB of lines: exceeds MAX_FRAME_BYTES, so only the newest lines stay.
        let line_bytes = 128 * 1024;
        let count = 72; // ~9 MiB
        let mut lines = Vec::with_capacity(count);
        for row in 0..count {
            let mut line = make_line(row, line_bytes - 8);
            line.runs[0].text = format!("{row:06}-{}", "y".repeat(line_bytes - 8));
            lines.push(line);
        }
        let huge = TerminalHistory {
            session_id: "s".into(),
            seq: 2,
            revision: 0,
            cols: u16::MAX,
            lines,
            styles: StyleTableUpdate::default(),
            total_lines: count,
            truncated: false,
        };
        let fitted = fit_history_frame(huge.clone());
        assert!(fitted.truncated);
        assert!(fitted.lines.len() < count);
        assert!(!fitted.lines.is_empty());
        assert!(serde_json::to_vec(&fitted).unwrap().len() <= rabby_protocol::MAX_FRAME_BYTES);
        assert_eq!(fitted.total_lines, count);
        // Kept lines are the newest suffix, in order.
        let first_kept = fitted.lines[0].runs[0].text[..6].parse::<usize>().unwrap();
        assert_eq!(first_kept, count - fitted.lines.len());
        let last_kept = fitted.lines.last().unwrap().runs[0].text[..6].parse::<usize>().unwrap();
        assert_eq!(last_kept, count - 1);
    }

    fn rss_mib() -> f64 {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::ProcessStatus::{
                GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
            };
            use windows_sys::Win32::System::Threading::GetCurrentProcess;
            let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
            counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            let ok = unsafe {
                GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb)
            };
            if ok != 0 {
                return counters.WorkingSetSize as f64 / (1024.0 * 1024.0);
            }
            0.0
        }
        #[cfg(not(windows))]
        {
            let statm = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
            let pages: f64 = statm
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(0.0);
            pages * 4096.0 / (1024.0 * 1024.0)
        }
    }

    fn delta_text_all(delta: &rabby_protocol::TerminalDelta) -> String {
        delta
            .lines
            .iter()
            .map(|l| l.runs.iter().map(|r| r.text.as_str()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Ten concurrent SSH sessions with heavy output + bounded ring/backpressure
    /// acceptance. Requires the WSL sshd environment from
    /// `scripts/runtime/run-ssh-stress.sh` (ignored by default).
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "requires WSL sshd env (PT_STRESS_SSH_KEY); run scripts/runtime/run-ssh-stress.sh"]
    async fn stress_ten_ssh_sessions_concurrent_output_and_backpressure() {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::Duration;

        let port: u16 = std::env::var("PT_STRESS_SSH_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(2223);
        let user = std::env::var("PT_STRESS_SSH_USER").unwrap_or_else(|_| "ptcore".into());
        let key_spec = std::env::var("PT_STRESS_SSH_KEY")
            .expect("PT_STRESS_SSH_KEY must point to the private key file");
        let key_path = std::path::PathBuf::from(&key_spec);
        assert!(key_path.is_file(), "missing SSH key at {}", key_path.display());
        let sessions_n: usize = std::env::var("PT_STRESS_SESSIONS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(10);
        let lines: usize = std::env::var("PT_STRESS_LINES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(30_000);
        let rounds: usize = std::env::var("PT_STRESS_ROUNDS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(2);
        let bp_lines: usize = std::env::var("PT_STRESS_BP_LINES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(360);
        let key_yaml = key_path.to_string_lossy().replace('\\', "/");
        let line_payload = "PT_STRESS_DATA_LINE_0123456789"; // 29 chars + CRLF = 30 bytes
        let line_bytes = (line_payload.len() + 1) as f64;

        let dir = tempfile::tempdir().unwrap();
        let known_hosts = dir.path().join("known_hosts");
        let known_yaml = known_hosts.to_string_lossy().replace('\\', "/");
        for i in 0..sessions_n {
            let yaml = format!(
                "schema_version: 1\nid: ssh-stress-{i}\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  port: {port}\n  username: {user}\n  connect_timeout_seconds: 10\n  auth:\n    method: private_key\n    private_keys:\n      - '{key_yaml}'\n  known_hosts:\n    policy: accept-new\n    path: '{known_yaml}'\n"
            );
            std::fs::write(dir.path().join(format!("ssh-stress-{i}.yaml")), yaml).unwrap();
        }
        let store = Arc::new(ProfileStore::with_dirs(vec![(
            dir.path().to_path_buf(),
            rabby_profile_store::ProfileScope::Extra,
        )]));
        let supervisor = Arc::new(SessionSupervisor::new());
        let (events, _) = broadcast::channel::<Event>(1024);
        let state = Arc::new(CoreState::new(store, supervisor, events.clone()));

        // Global Core event bus consumer (like a connected GUI): must keep up /
        // handle lag without crashing.
        let bus_deltas = Arc::new(AtomicU64::new(0));
        let bus_lagged = Arc::new(AtomicU64::new(0));
        let bus_task = {
            let mut rx = events.subscribe();
            let deltas = Arc::clone(&bus_deltas);
            let lagged = Arc::clone(&bus_lagged);
            tokio::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(Event::TerminalDelta(_)) => {
                            deltas.fetch_add(1, Ordering::Relaxed);
                        }
                        Ok(_) => {}
                        Err(broadcast::error::RecvError::Lagged(n)) => {
                            lagged.fetch_add(n, Ordering::Relaxed);
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            })
        };

        let rss_start = rss_mib();
        let open_start = std::time::Instant::now();
        let mut session_ids = Vec::new();
        for i in 0..sessions_n {
            let response = call(
                &state,
                Request::SessionOpen {
                    profile_id: format!("ssh-stress-{i}"),
                    background: false,
                },
            )
            .await;
            match response {
                Response::Session(info) => session_ids.push(info.id),
                other => panic!("session open {i} failed: {other:?}"),
            }
        }
        let open_ms = open_start.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(session_ids.len(), sessions_n);
        let rss_open = rss_mib();
        println!(
            "STRESS open: sessions={sessions_n} open_total_ms={open_ms:.1} rss_start={rss_start:.1}MiB rss_after_open={rss_open:.1}MiB"
        );

        let token_base = format!("{:x}", std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis());
        let mut rss_rounds = Vec::new();
        let mut total_deltas_fast = 0u64;
        let mut total_lag_fast = 0u64;
        let mut total_bytes = 0.0f64;

        for round in 0..rounds {
            let round_start = std::time::Instant::now();
            let mut collectors = Vec::new();
            for (i, sid) in session_ids.iter().enumerate() {
                let mut rx = state.supervisor.subscribe_deltas(sid).unwrap();
                let done_marker = format!("STRESS_DONE_{round}_{i}_{token_base}");
                collectors.push(tokio::spawn(async move {
                    let started = std::time::Instant::now();
                    let mut deltas = 0u64;
                    let mut lagged = 0u64;
                    let mut last_seq = 0u64;
                    let mut monotonic = true;
                    let mut got_done = false;
                    let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
                    loop {
                        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                        if remaining.is_zero() {
                            break;
                        }
                        match tokio::time::timeout(remaining, rx.recv()).await {
                            Ok(Ok(delta)) => {
                                if delta.seq <= last_seq {
                                    monotonic = false;
                                }
                                last_seq = delta.seq;
                                deltas += 1;
                                if delta_text_all(&delta).contains(&done_marker) {
                                    got_done = true;
                                    break;
                                }
                            }
                            Ok(Err(broadcast::error::RecvError::Lagged(n))) => {
                                lagged += n;
                            }
                            Ok(Err(broadcast::error::RecvError::Closed)) => break,
                            Err(_) => break,
                        }
                    }
                    (i, deltas, lagged, monotonic, got_done, last_seq, started.elapsed().as_secs_f64() * 1000.0)
                }));
            }
            // Fire all inputs concurrently.
            let mut senders = Vec::new();
            for (i, sid) in session_ids.iter().enumerate() {
                let sup = Arc::clone(&state.supervisor);
                let sid = sid.clone();
                let done_prefix = format!("STRESS_DONE_{round}_{i}_");
                // Build the marker remotely with shell string concatenation so
                // the command echo does not contain the completed marker.
                let cmd = format!(
                    "yes '{line_payload}' | head -n {lines}; echo '{done_prefix}'\"{token_base}\"\r"
                );
                senders.push(tokio::spawn(async move {
                    sup.input(&sid, &Target::Session(sid.clone()), cmd.into_bytes(), ClientSource::Cli)
                        .await
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                }));
            }
            let mut results = Vec::new();
            for h in collectors {
                results.push(h.await.expect("collector task panicked"));
            }
            for h in senders {
                h.await.expect("input task panicked").expect("input failed");
            }
            let wall = round_start.elapsed();
            let mut latencies_ms = Vec::new();
            let mut round_deltas = 0u64;
            let mut round_lag = 0u64;
            for (i, deltas, lagged, monotonic, got_done, _last_seq, elapsed_ms) in results {
                assert!(got_done, "round {round} session {i} never reached done marker");
                assert!(monotonic, "round {round} session {i} delta seq not monotonic");
                assert_eq!(lagged, 0, "round {round} session {i} fast consumer lagged {lagged}");
                round_deltas += deltas;
                round_lag += lagged;
                latencies_ms.push(elapsed_ms);
            }
            total_deltas_fast += round_deltas;
            total_lag_fast += round_lag;
            let bytes = sessions_n as f64 * lines as f64 * line_bytes;
            total_bytes += bytes;
            let mib = bytes / (1024.0 * 1024.0);
            let mib_s = mib / wall.as_secs_f64();
            let lines_s = (sessions_n * lines) as f64 / wall.as_secs_f64();
            let rss_now = rss_mib();
            rss_rounds.push(rss_now);
            let mut sorted = latencies_ms.clone();
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let p50 = sorted[sorted.len() / 2];
            println!(
                "STRESS round {round}: sessions={sessions_n} lines/session={lines} wall={:.2}s lines_per_s={lines_s:.0} throughput={mib_s:.2}MiB/s deltas={round_deltas} fast_lag=0 rss={rss_now:.1}MiB latency_ms(min/p50/max)={:.1}/{:.1}/{:.1}",
                wall.as_secs_f64(),
                sorted.first().copied().unwrap_or(0.0),
                p50,
                sorted.last().copied().unwrap_or(0.0),
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let rss_after_rounds = *rss_rounds.last().unwrap();
        let rss_growth_rounds = if rss_rounds.len() >= 2 {
            rss_rounds[rss_rounds.len() - 1] - rss_rounds[rss_rounds.len() - 2]
        } else {
            rss_after_rounds - rss_open
        };
        assert!(
            rss_growth_rounds < 96.0,
            "RSS kept growing between stress rounds by {rss_growth_rounds:.1} MiB (bounded scrollback expected)"
        );

        // Bounded ring / backpressure: one session produces >256 coalesced
        // deltas while no slow consumer drains; ring must stay bounded and the
        // caller must be told to snapshot, which still shows the final marker.
        let sid0 = session_ids[0].clone();
        let mut slow_rx = state.supervisor.subscribe_deltas(&sid0).unwrap();
        let mut fast_rx = state.supervisor.subscribe_deltas(&sid0).unwrap();
        let bp_done = format!("BP_DONE_{token_base}");
        let bp_cmd = format!(
            "for i in $(seq 1 {bp_lines}); do echo BP_LINE_$i; sleep 0.021; done; echo 'BP_DONE_'\"{token_base}\"\r"
        );
        state
            .supervisor
            .input(&sid0, &Target::Session(sid0.clone()), bp_cmd.into_bytes(), ClientSource::Cli)
            .await
            .unwrap();
        let bp_start = std::time::Instant::now();
        let mut bp_fast_deltas = 0u64;
        let mut bp_last_seq = 0u64;
        let mut bp_monotonic = true;
        let mut bp_saw_done = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        while !bp_saw_done {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(!remaining.is_zero(), "backpressure marker never arrived");
            match tokio::time::timeout(remaining, fast_rx.recv()).await {
                Ok(Ok(delta)) => {
                    if delta.seq <= bp_last_seq {
                        bp_monotonic = false;
                    }
                    bp_last_seq = delta.seq;
                    bp_fast_deltas += 1;
                    if delta_text_all(&delta).contains(&bp_done) {
                        bp_saw_done = true;
                    }
                }
                Ok(Err(broadcast::error::RecvError::Lagged(n))) => {
                    panic!("fast receiver lagged by {n} during backpressure test");
                }
                Ok(Err(broadcast::error::RecvError::Closed)) => break,
                Err(_) => panic!("timed out waiting for backpressure marker"),
            }
        }
        assert!(bp_saw_done);
        assert!(bp_monotonic, "delta seq must stay monotonic during backpressure");
        let bp_wall = bp_start.elapsed();
        let (replay, needs_snapshot) = state.supervisor.deltas_since(&sid0, 0).await.unwrap();
        assert!(
            needs_snapshot,
            "ring should overflow after {bp_fast_deltas} deltas and request snapshot"
        );
        assert!(
            replay.len() <= rabby_session::DEFAULT_DELTA_RING_CAPACITY,
            "ring exceeded bound: {} > {}",
            replay.len(),
            rabby_session::DEFAULT_DELTA_RING_CAPACITY
        );
        let snap = state.supervisor.snapshot(&sid0).await.unwrap();
        assert!(snapshot_text(&snap).contains(&bp_done));
        let rss_after_bp = rss_mib();
        // Slow subscriber (never polled) must have hit bounded-channel lag or
        // still have queued deltas; either way it must not block the actor.
        let mut slow_lag = 0u64;
        loop {
            match slow_rx.try_recv() {
                Ok(_) => continue,
                Err(broadcast::error::TryRecvError::Lagged(n)) => {
                    slow_lag += n;
                    break;
                }
                Err(broadcast::error::TryRecvError::Empty) => break,
                Err(broadcast::error::TryRecvError::Closed) => break,
            }
        }
        println!(
            "STRESS backpressure: bp_lines={bp_lines} bp_wall={:.2}s fast_deltas={bp_fast_deltas} ring_replay={} needs_snapshot={} snapshot_recovered=true slow_lag={slow_lag} rss_after_bp={rss_after_bp:.1}MiB",
            bp_wall.as_secs_f64(),
            replay.len(),
            needs_snapshot,
        );

        println!(
            "STRESS memory: rss_start={rss_start:.1}MiB rss_after_open={rss_open:.1}MiB rss_rounds={:?}MiB growth_last_round={rss_growth_rounds:.1}MiB rss_after_bp={rss_after_bp:.1}MiB",
            rss_rounds.iter().map(|v| (*v * 10.0).round() / 10.0).collect::<Vec<_>>()
        );
        println!(
            "STRESS summary: total_output={:.1}MiB total_fast_deltas={total_deltas_fast} fast_lag={total_lag_fast} core_bus_deltas={} core_bus_lagged={}",
            total_bytes / (1024.0 * 1024.0),
            bus_deltas.load(Ordering::Relaxed),
            bus_lagged.load(Ordering::Relaxed),
        );

        let closed = state.supervisor.close_all().await;
        assert_eq!(closed, sessions_n);
        assert_eq!(state.supervisor.session_count(), 0);
        bus_task.abort();
    }

    #[tokio::test]
    async fn session_open_focus_query_switch_and_close_fallback() {
        #[cfg(windows)]
        let program = "cmd.exe";
        #[cfg(not(windows))]
        let program = "/bin/sh";
        let yaml = format!(
            "schema_version: 1\nid: local-focus\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n  cwd: \"~\"\n"
        );
        let (_dir, state) = core_state(&[("local-focus.yaml", yaml.as_str())]);
        let first = match call(&state, Request::SessionOpen { profile_id: "local-focus".into(), background: false }).await {
            Response::Session(info) => info,
            other => panic!("expected session, got {other:?}"),
        };
        // Opening a session focuses it automatically.
        match call(&state, Request::SessionFocus { session_id: None }).await {
            Response::SessionFocus { focused: true, session_id, .. } => {
                assert_eq!(session_id.as_deref(), Some(first.id.as_str()));
            }
            other => panic!("unexpected focus query: {other:?}"),
        }
        let second = match call(&state, Request::SessionOpen { profile_id: "local-focus".into(), background: false }).await {
            Response::Session(info) => info,
            other => panic!("expected session, got {other:?}"),
        };
        match call(&state, Request::SessionFocus { session_id: Some(second.id.clone()) }).await {
            Response::SessionFocus { focused: true, session_id, session } => {
                assert_eq!(session_id.as_deref(), Some(second.id.as_str()));
                assert_eq!(session.as_ref().map(|s| s.id.as_str()), Some(second.id.as_str()));
            }
            other => panic!("unexpected focus set: {other:?}"),
        }
        // Switch focus back to the first session and send through `active` with
        // the second session id as a hint; the focused session wins.
        match call(&state, Request::SessionFocus { session_id: Some(first.id.clone()) }).await {
            Response::SessionFocus { focused: true, .. } => {}
            other => panic!("unexpected focus switch: {other:?}"),
        }
        let marker = "CORE_FOCUS_ACTIVE_OK";
        let response = call(
            &state,
            Request::SessionInput {
                session_id: second.id.clone(),
                target: Target::Active,
                data_base64: BASE64.encode(format!("echo {marker}\r").as_bytes()),
                source: ClientSource::Cli,
            },
        )
        .await;
        assert!(matches!(response, Response::Ok), "unexpected input response: {response:?}");
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let first_text = snapshot_text(&state.supervisor.snapshot(&first.id).await.unwrap());
            let second_text = snapshot_text(&state.supervisor.snapshot(&second.id).await.unwrap());
            if first_text.contains(marker) {
                assert!(!second_text.contains(marker), "active input leaked to non-focused session");
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "focused session did not receive active input");
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        // Unknown session focus is rejected with a structured error.
        let (code, _) = expect_error(
            call(&state, Request::SessionFocus { session_id: Some("s-missing".into()) }).await,
        );
        assert_eq!(code, "not_found");
        // Closing the focused session falls back to the remaining session.
        assert!(matches!(call(&state, Request::SessionClose { session_id: first.id }).await, Response::Ok));
        match call(&state, Request::SessionFocus { session_id: None }).await {
            Response::SessionFocus { focused: true, session_id, .. } => {
                assert_eq!(session_id.as_deref(), Some(second.id.as_str()));
            }
            other => panic!("unexpected focus fallback: {other:?}"),
        }
        assert!(matches!(call(&state, Request::SessionClose { session_id: second.id }).await, Response::Ok));
        match call(&state, Request::SessionFocus { session_id: None }).await {
            Response::SessionFocus { focused: false, session_id: None, session: None } => {}
            other => panic!("unexpected empty focus: {other:?}"),
        }
    }

    #[tokio::test]
    async fn background_session_open_input_and_command_run_keep_focus() {
        #[cfg(windows)]
        let program = "cmd.exe";
        #[cfg(not(windows))]
        let program = "/bin/sh";
        let yaml = format!(
            "schema_version: 1\nid: local-bg\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n  cwd: \"~\"\nquick_commands:\n  - id: ping\n    command: \"echo ${{name}}\"\n    parameters:\n      - name: name\n        required: true\n"
        );
        let (_dir, state) = core_state(&[("local-bg.yaml", yaml.as_str())]);
        let focused = match call(&state, Request::SessionOpen { profile_id: "local-bg".into(), background: false }).await {
            Response::Session(info) => info,
            other => panic!("expected session, got {other:?}"),
        };
        // Background open creates a session without moving focus.
        let background = match call(&state, Request::SessionOpen { profile_id: "local-bg".into(), background: true }).await {
            Response::Session(info) => info,
            other => panic!("expected session, got {other:?}"),
        };
        assert_ne!(focused.id, background.id);
        match call(&state, Request::SessionFocus { session_id: None }).await {
            Response::SessionFocus { focused: true, session_id, .. } => {
                assert_eq!(session_id.as_deref(), Some(focused.id.as_str()), "background open must not change focus");
            }
            other => panic!("unexpected focus: {other:?}"),
        }
        // Input aimed at the background session does not move focus.
        let marker = "BG_INPUT_MARK";
        assert!(matches!(
            call(
                &state,
                Request::SessionInput {
                    session_id: background.id.clone(),
                    target: Target::Session(background.id.clone()),
                    data_base64: BASE64.encode(format!("echo {marker}\r").as_bytes()),
                    source: ClientSource::Cli,
                }
            )
            .await,
            Response::Ok
        ));
        // command.run aimed at the background session does not move focus.
        assert!(matches!(
            call(
                &state,
                Request::CommandRun {
                    profile_id: "local-bg".into(),
                    command_id: "ping".into(),
                    args: BTreeMap::from([("name".to_string(), "BG_OK".to_string())]),
                    target: Target::Session(background.id.clone()),
                    source: ClientSource::Mcp,
                }
            )
            .await,
            Response::Ok
        ));
        match call(&state, Request::SessionFocus { session_id: None }).await {
            Response::SessionFocus { focused: true, session_id, .. } => {
                assert_eq!(session_id.as_deref(), Some(focused.id.as_str()), "input/command must not change focus");
            }
            other => panic!("unexpected focus after input: {other:?}"),
        }
        // The background session actually received output.
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let text = snapshot_text(&state.supervisor.snapshot(&background.id).await.unwrap());
            if text.contains(marker) && text.contains("BG_OK") {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "background session did not receive input: {text}");
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        // Explicit focus still works even from a background-oriented client.
        match call(&state, Request::SessionFocus { session_id: Some(background.id.clone()) }).await {
            Response::SessionFocus { focused: true, session_id, .. } => {
                assert_eq!(session_id.as_deref(), Some(background.id.as_str()));
            }
            other => panic!("unexpected explicit focus: {other:?}"),
        }
        let _ = call(&state, Request::SessionClose { session_id: focused.id }).await;
        let _ = call(&state, Request::SessionClose { session_id: background.id }).await;
    }

    #[tokio::test]
    async fn session_open_local_path_and_command_run_still_work() {
        #[cfg(windows)]
        let (program, id) = ("cmd.exe", "local-core-test");
        #[cfg(not(windows))]
        let (program, id) = ("/bin/sh", "local-core-test");
        let yaml = format!(
            "schema_version: 1\nid: {id}\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n  cwd: \"~\"\nquick_commands:\n  - id: greet\n    command: \"echo hello ${{name}}\"\n    parameters:\n      - name: name\n        required: true\n"
        );
        let (_dir, state) = core_state(&[("local-core-test.yaml", yaml.as_str())]);
        let response = call(&state, Request::SessionOpen { profile_id: id.into(), background: false }).await;
        let rabby_protocol::SessionInfo { id: session_id, connection_type, .. } = match response {
            Response::Session(info) => info,
            other => panic!("expected session, got {other:?}"),
        };
        assert_eq!(connection_type, ConnectionType::Local);
        assert_eq!(state.supervisor.session_count(), 1);

        // command.run still routes to the local session.
        let response = call(
            &state,
            Request::CommandRun {
                profile_id: id.into(),
                command_id: "greet".into(),
                args: BTreeMap::from([("name".to_string(), "world".to_string())]),
                target: Target::Session(session_id.clone()),
                source: ClientSource::Cli,
            },
        )
        .await;
        assert!(matches!(response, Response::Ok), "unexpected response: {response:?}");

        let response = call(&state, Request::SessionClose { session_id }).await;
        assert!(matches!(response, Response::Ok), "unexpected response: {response:?}");
        assert_eq!(state.supervisor.session_count(), 0);
    }

    fn qc() -> QuickCommand {
        QuickCommand {
            id: "deploy".into(),
            name: None,
            command: "./deploy.sh ${environment} ${tag}".into(),
            description: None,
            enabled: true,
            parameters: vec![
                QuickCommandParam {
                    name: "environment".into(),
                    description: None,
                    required: true,
                    choices: vec!["staging".into(), "production".into()],
                    default: None,
                },
                QuickCommandParam {
                    name: "tag".into(),
                    description: None,
                    required: false,
                    choices: vec![],
                    default: Some("latest".into()),
                },
            ],
            confirm: false,
            target: None,
            shortcut: None,
            raw: false,
            triggers: vec![],
        }
    }

    #[test]
    fn parameter_validation_and_choices() {
        let ok = expand_command(
            &qc(),
            &BTreeMap::from([("environment".into(), "staging".into())]),
            ShellFamily::Posix,
        )
        .unwrap();
        assert_eq!(ok, "./deploy.sh 'staging' 'latest'\r");

        assert!(matches!(
            expand_command(&qc(), &BTreeMap::new(), ShellFamily::Posix),
            Err(Response::Error { code, .. }) if code == "missing_parameter"
        ));
        assert!(matches!(
            expand_command(
                &qc(),
                &BTreeMap::from([("environment".into(), "evil".into())]),
                ShellFamily::Posix
            ),
            Err(Response::Error { code, .. }) if code == "invalid_choice"
        ));
        assert!(matches!(
            expand_command(
                &qc(),
                &BTreeMap::from([
                    ("environment".into(), "staging".into()),
                    ("extra".into(), "x".into()),
                ]),
                ShellFamily::Posix
            ),
            Err(Response::Error { code, .. }) if code == "unknown_parameter"
        ));
    }

    #[test]
    fn shell_specific_escaping_prevents_injection() {
        let attack = "staging'; rm -rf / #";
        let posix = escape_shell_arg(attack, ShellFamily::Posix);
        assert_eq!(posix, "'staging'\\''; rm -rf / #'");
        let ps = escape_shell_arg("prod'; Invoke-Expression 'evil", ShellFamily::PowerShell);
        assert_eq!(ps, "'prod''; Invoke-Expression ''evil'");
    }

    #[tokio::test]
    async fn session_open_ssh_extended_config_errors() {
        let dir = tempfile::tempdir().unwrap();
        let known = dir.path().join("known_hosts");
        std::fs::write(&known, "").unwrap();
        let bad_forward = format!(
            "schema_version: 1\nid: ssh-bad-fwd\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  username: dev\n  auth:\n    method: agent\n  known_hosts:\n    policy: strict\n    path: '{}'\n  forwards:\n    local:\n      - bind: 127.0.0.1\n        destination: 127.0.0.1:80\n",
            known.display()
        );
        let missing_jump = format!(
            "schema_version: 1\nid: ssh-missing-jump\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  username: dev\n  auth:\n    method: agent\n  known_hosts:\n    policy: strict\n    path: '{}'\n  jump_hosts:\n    - id: no-such-bastion\n",
            known.display()
        );
        let (_guard, state) = core_state(&[
            ("ssh-bad-fwd.yaml", bad_forward.as_str()),
            ("ssh-missing-jump.yaml", missing_jump.as_str()),
        ]);
        let (code, message) = expect_error(
            call(&state, Request::SessionOpen { profile_id: "ssh-bad-fwd".into(), background: false }).await,
        );
        assert_eq!(code, "ssh_config_error");
        assert!(message.contains("forwards.local[0].bind"), "unexpected: {message}");

        let (code, message) = expect_error(
            call(&state, Request::SessionOpen { profile_id: "ssh-missing-jump".into(), background: false }).await,
        );
        assert_eq!(code, "ssh_config_error");
        assert!(message.contains("no-such-bastion"), "unexpected: {message}");
    }

    #[test]
    fn ssh_host_key_confirmation_error_carries_machine_readable_details() {
        let response = ssh_error(SshAdapterError::HostKeyConfirmationRequired {
            host: "example.com".into(),
            port: 2222,
            fingerprint: "SHA256:abc".into(),
            known_hosts_path: "/home/dev/.ssh/known_hosts".into(),
            key_type: "ssh-ed25519".into(),
            key_base64: "AAAAC3NzaC1lZDI1NTE5AAAAIAAA".into(),
        });
        let Response::Error { code, message, details } = response else {
            panic!("expected error response");
        };
        assert_eq!(code, "ssh_host_key_confirmation_required");
        assert!(message.contains("example.com:2222"));
        assert!(message.contains("SHA256:abc"));
        assert!(!message.contains("ssh_confirmation="));
        let details = details.expect("structured details");
        assert_eq!(details["host"], "example.com");
        assert_eq!(details["port"], 2222);
        assert_eq!(details["fingerprint"], "SHA256:abc");
        assert_eq!(details["known_hosts_path"], "/home/dev/.ssh/known_hosts");
        assert_eq!(details["key_type"], "ssh-ed25519");
        assert_eq!(details["key_base64"], "AAAAC3NzaC1lZDI1NTE5AAAAIAAA");
    }

    #[tokio::test]
    async fn auto_profiles_list_read_open_and_reject_save() {
        #[cfg(windows)]
        let (program, args) = ("cmd.exe", "args: [\"/Q\"]");
        #[cfg(not(windows))]
        let (program, args) = ("/bin/sh", "args: []");
        let content = format!(
            "schema_version: 1\nid: auto-shell-test\nkind: terminal\nname: Auto Shell Test\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args}\n"
        );
        let profiles = vec![rabby_profile_store::AutoProfile {
            id: "auto-shell-test".into(),
            name: "Auto Shell Test".into(),
            origin: rabby_profile_store::AutoOrigin::Shell,
            content: content.clone(),
        }];
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(
            ProfileStore::with_dirs(vec![(
                dir.path().to_path_buf(),
                rabby_profile_store::ProfileScope::Extra,
            )])
            .with_auto_detector(std::sync::Arc::new(move || profiles.clone())),
        );
        let supervisor = Arc::new(SessionSupervisor::new());
        let (events, _) = broadcast::channel(256);
        let state = Arc::new(CoreState::new(store, supervisor, events));

        let Response::Profiles(summaries) = call(&state, Request::ProfileList).await else {
            panic!("expected profiles response");
        };
        let auto = summaries.iter().find(|p| p.id == "auto-shell-test").expect("auto profile listed");
        assert!(auto.auto);
        assert_eq!(auto.name, "Auto Shell Test");
        assert_eq!(auto.kind, "terminal");

        let Response::Profile(doc) = call(
            &state,
            Request::ProfileRead { id: "auto-shell-test".into() },
        )
        .await
        else {
            panic!("expected profile document");
        };
        assert_eq!(doc.path, "auto://auto-shell-test");
        assert!(doc.content.contains("type: local"));

        let Response::Diagnostics(diags) = call(
            &state,
            Request::ProfileValidate { id: "auto-shell-test".into() },
        )
        .await
        else {
            panic!("expected diagnostics");
        };
        assert!(diags.is_empty());

        let (code, message) = expect_error(
            call(
                &state,
                Request::ProfileSave {
                    id: "auto-shell-test".into(),
                    expected_revision: 1,
                    content: content.clone(),
                },
            )
            .await,
        );
        assert_eq!(code, "builtin_read_only");
        assert!(message.contains("read-only"));

        let info = match call(
            &state,
            Request::SessionOpen { profile_id: "auto-shell-test".into(), background: false },
        )
        .await
        {
            Response::Session(info) => info,
            other => panic!("expected session from auto profile, got {other:?}"),
        };
        assert_eq!(info.profile_id, "auto-shell-test");
        assert_eq!(info.connection_type, ConnectionType::Local);
        let close = call(&state, Request::SessionClose { session_id: info.id }).await;
        assert!(matches!(close, Response::Ok), "unexpected close response: {close:?}");
    }

    #[tokio::test]
    async fn quick_commands_profile_is_a_core_managed_user_override() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(ProfileStore::with_dirs(vec![(
            dir.path().to_path_buf(),
            rabby_profile_store::ProfileScope::User,
        )]));
        let supervisor = Arc::new(SessionSupervisor::new());
        let (events, _) = broadcast::channel(256);
        let state = Arc::new(CoreState::new(store, supervisor, events));

        let Response::Profiles(summaries) = call(&state, Request::ProfileList).await else {
            panic!("expected profiles");
        };
        let quick = summaries
            .iter()
            .find(|profile| profile.id == "quick-commands")
            .expect("builtin quick-commands profile listed");
        assert_eq!(quick.kind, "quick-commands");

        let Response::Profile(doc) = call(
            &state,
            Request::ProfileRead { id: "quick-commands".into() },
        )
        .await
        else {
            panic!("expected quick-commands document");
        };
        assert!(doc.content.contains("kind: quick-commands"));
        assert!(doc.path.starts_with("builtin://"));

        // Builtin is read-only; first save requires materialising the override.
        let (code, _) = expect_error(
            call(
                &state,
                Request::ProfileSave {
                    id: "quick-commands".into(),
                    expected_revision: doc.revision,
                    content: doc.content.clone(),
                },
            )
            .await,
        );
        assert_eq!(code, "builtin_read_only");

        let override_content = doc
            .content
            .replacen("enabled: true\n", "enabled: false\n", 1)
            .replace(
                "        command: help\n        enabled: true\n",
                "        command: help\n        enabled: false\n",
            );
        let Response::Saved { revision } = call(
            &state,
            Request::ProfileCreate {
                id: "quick-commands".into(),
                content: override_content,
            },
        )
        .await
        else {
            panic!("expected quick-commands create to succeed");
        };
        assert_eq!(revision, 1);

        let Response::Profile(created) = call(
            &state,
            Request::ProfileRead { id: "quick-commands".into() },
        )
        .await
        else {
            panic!("expected user quick-commands document");
        };
        assert!(created.content.contains("enabled: false"));
        assert!(!created.path.starts_with("builtin://"));

        let updated = created.content.replace("enabled: false", "enabled: true");
        let Response::Saved { revision } = call(
            &state,
            Request::ProfileSave {
                id: "quick-commands".into(),
                expected_revision: created.revision,
                content: updated,
            },
        )
        .await
        else {
            panic!("expected quick-commands save to succeed");
        };
        assert_eq!(revision, 2);
        let Response::Profile(saved) = call(
            &state,
            Request::ProfileRead { id: "quick-commands".into() },
        )
        .await
        else {
            panic!("expected saved quick-commands document");
        };
        assert!(saved.content.contains("enabled: true"));
        assert!(saved.content.contains("id: help"));
    }

    struct HistoryIo {
        chunks: std::collections::VecDeque<Vec<u8>>,
        status: rabby_session::TransportStatus,
    }

    #[async_trait::async_trait]
    impl TerminalIo for HistoryIo {
        async fn read_bytes(&mut self) -> std::io::Result<Option<Vec<u8>>> {
            if let Some(chunk) = self.chunks.pop_front() {
                Ok(Some(chunk))
            } else {
                std::future::pending::<std::io::Result<Option<Vec<u8>>>>().await
            }
        }
        async fn write_bytes(&mut self, _data: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
        async fn resize(
            &mut self,
            _cols: u16,
            _rows: u16,
            _pixel_width: u16,
            _pixel_height: u16,
        ) -> std::io::Result<()> {
            Ok(())
        }
        async fn close(&mut self) -> std::io::Result<()> {
            self.status = rabby_session::TransportStatus::Closed;
            Ok(())
        }
        fn status(&self) -> rabby_session::TransportStatus {
            self.status
        }
    }

    fn local_profile_yaml(id: &str, extra: &str) -> String {
        format!(
            "schema_version: 1\nid: {id}\nkind: terminal\nname: {id}\nconnection:\n  type: local\n  shell:\n    program: cmd.exe\n{extra}"
        )
    }

    async fn wait_snapshot_marker(
        state: &Arc<CoreState>,
        session_id: &str,
        marker: &str,
    ) {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let snap = state.supervisor.snapshot(session_id).await.unwrap();
            if snapshot_text(&snap).contains(marker) {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "marker {marker} never rendered"
            );
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn scrollback_resolution_and_session_history_follow_global_and_profile() {
        let global = "schema_version: 1\nid: global\nkind: global\nterminal:\n  scrollback_lines: 1000\n";
        let (_dir, state) = core_state(&[
            ("global.yaml", global),
            ("hist-default.yaml", &local_profile_yaml("hist-default", "")),
            (
                "hist-override.yaml",
                &local_profile_yaml("hist-override", "terminal:\n  scrollback_lines: 100000\n"),
            ),
            (
                "hist-invalid.yaml",
                &local_profile_yaml("hist-invalid", "terminal:\n  scrollback_lines: 50\n"),
            ),
        ]);
        let resolve = |id: &str| state.store.resolve(id).unwrap().profile;
        assert_eq!(state.effective_scrollback_lines(&resolve("hist-default")), 1_000);
        assert_eq!(state.effective_scrollback_lines(&resolve("hist-override")), 100_000);
        // Invalid Profile override falls back to the valid global value.
        assert_eq!(state.effective_scrollback_lines(&resolve("hist-invalid")), 1_000);

        // Core resolution feeds the session actor terminal model directly.
        let lines = |start: usize| -> Vec<u8> {
            (start..start + 1_500)
                .map(|i| format!("line-{i}\r\n"))
                .collect::<String>()
                .into_bytes()
        };
        let requested = state.effective_scrollback_lines(&resolve("hist-default"));
        let io = HistoryIo {
            chunks: std::collections::VecDeque::from(vec![lines(0)]),
            status: rabby_session::TransportStatus::Connected,
        };
        let info = state
            .supervisor
            .create_with_scrollback(
                "hist-default",
                ConnectionType::Local,
                1,
                || Ok(Box::new(io) as Box<dyn TerminalIo>),
                80,
                24,
                None,
                None,
                SessionMiddleware::default(),
                requested,
            )
            .unwrap();
        wait_snapshot_marker(&state, &info.id, "line-1499").await;
        let history = state.supervisor.history(&info.id, 0).await.unwrap();
        assert_eq!(history.total_lines, 1_000);
        state.supervisor.close(&info.id).await.unwrap();

        let requested = state.effective_scrollback_lines(&resolve("hist-override"));
        let io2 = HistoryIo {
            chunks: std::collections::VecDeque::from(vec![lines(2_000)]),
            status: rabby_session::TransportStatus::Connected,
        };
        let info2 = state
            .supervisor
            .create_with_scrollback(
                "hist-override",
                ConnectionType::Local,
                1,
                || Ok(Box::new(io2) as Box<dyn TerminalIo>),
                80,
                24,
                None,
                None,
                SessionMiddleware::default(),
                requested,
            )
            .unwrap();
        wait_snapshot_marker(&state, &info2.id, "line-3499").await;
        let history2 = state.supervisor.history(&info2.id, 0).await.unwrap();
        assert!(
            history2.total_lines > 1_000 && history2.total_lines < 1_500,
            "Profile override must increase retained history, got {}",
            history2.total_lines
        );
        state.supervisor.close(&info2.id).await.unwrap();

        // Invalid global value falls back to the default 10000.
        let (_dir2, state2) = core_state(&[
            ("global.yaml", "schema_version: 1\nid: global\nkind: global\nterminal:\n  scrollback_lines: 500\n"),
            ("hist-default.yaml", &local_profile_yaml("hist-default", "")),
        ]);
        let profile = state2.store.resolve("hist-default").unwrap().profile;
        assert_eq!(state2.effective_scrollback_lines(&profile), 10_000);
    }

    #[tokio::test]
    async fn logging_binding_resolves_builtin_and_ssh_import_virtual_groups() {
        let auto_profiles = vec![
            rabby_profile_store::AutoProfile {
                id: "auto-ssh-dev".into(),
                name: "Dev".into(),
                origin: rabby_profile_store::AutoOrigin::SshConfig,
                content: "schema_version: 1\nid: auto-ssh-dev\nkind: terminal\nname: Dev\nconnection:\n  type: ssh\n  host: example.com\n  username: dev\n".into(),
            },
            rabby_profile_store::AutoProfile {
                id: "auto-shell-test".into(),
                name: "Shell".into(),
                origin: rabby_profile_store::AutoOrigin::Shell,
                content: "schema_version: 1\nid: auto-shell-test\nkind: terminal\nname: Shell\nconnection:\n  type: local\n  shell:\n    program: cmd.exe\n".into(),
            },
        ];
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("global.yaml"),
            "schema_version: 1\nid: global\nkind: global\nlogging:\n  sessions:\n    enabled: true\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("local-user.yaml"),
            local_profile_yaml("local-user", ""),
        )
        .unwrap();
        let store = Arc::new(
            ProfileStore::with_dirs(vec![(
                dir.path().to_path_buf(),
                rabby_profile_store::ProfileScope::Extra,
            )])
            .with_auto_detector(Arc::new(move || auto_profiles.clone())),
        );
        let supervisor = Arc::new(SessionSupervisor::new());
        let (events, _) = broadcast::channel(64);
        let state = Arc::new(CoreState::new(store, supervisor, events));

        let builtin = state.store.resolve("windows-pwsh").unwrap().profile;
        let auto_ssh = state.store.resolve("auto-ssh-dev").unwrap().profile;
        let auto_shell = state.store.resolve("auto-shell-test").unwrap().profile;
        let user = state.store.resolve("local-user").unwrap().profile;
        assert_eq!(
            state.effective_profile_binding_group(&builtin).as_deref(),
            Some(rabby_profile::VIRTUAL_PROFILE_GROUP_BUILTIN)
        );
        assert_eq!(
            state.effective_profile_binding_group(&auto_ssh).as_deref(),
            Some(rabby_profile::VIRTUAL_PROFILE_GROUP_SSHCONFIG)
        );
        assert_eq!(
            state.effective_profile_binding_group(&auto_shell).as_deref(),
            Some(rabby_profile::VIRTUAL_PROFILE_GROUP_BUILTIN)
        );
        assert_eq!(state.effective_profile_binding_group(&user), None);

        // Global default-on recording must not auto-enable built-in/SSH groups.
        assert!(!state.resolve_session_log(Some(&builtin), false).enabled);
        assert!(!state.resolve_session_log(Some(&auto_ssh), false).enabled);
        assert!(!state.resolve_session_log(Some(&auto_shell), false).enabled);
        assert!(state.resolve_session_log(Some(&user), false).enabled);
        // Live status-bar forced enable still works for any session.
        assert!(state.resolve_session_log(Some(&builtin), true).enabled);

        let reload_global = |yaml: &str| {
            std::fs::write(dir.path().join("global.yaml"), yaml).unwrap();
            state.store.reload().unwrap();
        };
        reload_global(
            "schema_version: 1\nid: global\nkind: global\nlogging:\n  sessions:\n    enabled: true\n    group_defaults:\n      __builtin__: true\n      __sshconfig__: true\n",
        );
        assert!(state.resolve_session_log(Some(&builtin), false).enabled);
        assert!(state.resolve_session_log(Some(&auto_ssh), false).enabled);
        reload_global(
            "schema_version: 1\nid: global\nkind: global\nlogging:\n  sessions:\n    enabled: false\n    profile_defaults:\n      windows-pwsh: true\n      auto-ssh-dev: true\n",
        );
        assert!(state.resolve_session_log(Some(&builtin), false).enabled);
        assert!(state.resolve_session_log(Some(&auto_ssh), false).enabled);
        assert!(!state.resolve_session_log(Some(&auto_shell), false).enabled);
        reload_global(
            "schema_version: 1\nid: global\nkind: global\nlogging:\n  sessions:\n    feature_enabled: false\n    enabled: true\n    profile_defaults:\n      windows-pwsh: true\n",
        );
        assert!(!state.resolve_session_log(Some(&builtin), false).enabled);
    }
    #[tokio::test]
    async fn sftp_rpcs_reject_missing_session_without_leaking_secrets() {
        let (_dir, state) = core_state(&[]);
        let requests = vec![
            Request::SftpOpen { session_id: "s-missing".into() },
            Request::SftpList { session_id: "s-missing".into(), path: "/".into() },
            Request::SftpMkdir { session_id: "s-missing".into(), path: "/x".into() },
            Request::SftpRename { session_id: "s-missing".into(), from: "/a".into(), to: "/b".into(), overwrite: false },
            Request::SftpDelete { session_id: "s-missing".into(), path: "/a".into(), recursive: false },
            Request::SftpUpload { session_id: "s-missing".into(), local_paths: vec!["C:/a".into()], remote_dir: "/".into(), overwrite: false },
            Request::SftpDownload { session_id: "s-missing".into(), remote_paths: vec!["/a".into()], local_dir: "C:/tmp".into(), overwrite: false },
            Request::SftpStageDownload { session_id: "s-missing".into(), remote_paths: vec!["/a".into()] },
            Request::SftpCancel { session_id: "s-missing".into(), transfer_id: "t-1".into() },
            Request::SftpTransfers { session_id: "s-missing".into() },
            Request::ScpUpload { session_id: "s-missing".into(), local_paths: vec!["C:/a".into()], remote_target: "/tmp".into(), recursive: false, preserve_times: false },
            Request::ScpDownload { session_id: "s-missing".into(), remote_paths: vec!["/a".into()], local_target: "C:/tmp".into(), recursive: false },
        ];
        for req in requests {
            let name = audit_operation_name(&req);
            assert!(name.starts_with("sftp.") || name.starts_with("scp."), "audit name for {name}");
            assert!(matches!(plugin_decision(&req), PluginDecision::Denied("sftp")));
            let resp = call(&state, req).await;
            if let Response::Error { code, message, .. } = resp {
                assert!(
                    code == "sftp_unavailable" || (code == "sftp_not_found" && name == "sftp.cancel"),
                    "unexpected error code {code} for {name}"
                );
                assert!(!message.contains("secret://"));
            } else if let Response::SftpTransfers { transfers } = resp {
                assert!(transfers.is_empty());
            } else {
                panic!("unexpected response for SFTP RPC");
            }
        }
    }
}

#[cfg(test)]
mod plugin_tests;
