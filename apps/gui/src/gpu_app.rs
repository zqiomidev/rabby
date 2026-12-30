//! GPUI window wiring real Core IPC, terminal grid, session tabs, status bar,
//! Profile selector and the vertical bottom command bar.
//!
//! Behavior controllers live in `controller/` and render support in `chrome/`;
//! window chrome renderers live in child modules (`topbar`, `picker`, `bottom`,
//! `main_panel`, `status_bar`, `term_menu`, `plugin_actions`) which share this
//! module's private state.

mod bottom;
mod config_panels;
mod chrome;
mod controller;
mod connection_dialogs;
mod connections;
#[cfg(all(test, feature = "gpu-test"))]
mod connections_ui_tests;
mod about;
mod icons;
mod main_panel;
mod picker;
mod plugin_actions;
mod profile_icons;
mod quick_connect;
mod settings;
mod settings_view;
mod sftp;
mod widgets;
mod status_bar;
mod term_menu;
mod topbar;
mod util;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{px, App, AppContext, Bounds, Context, Entity, FocusHandle, Subscription, Window, WindowBounds, WindowOptions};
use gpui_kit::base::input::{
    InputState, TextareaState,
};
use gpui_platform::application;
use rabby_protocol::{
    ProfileDocument, ProfileSummary, SessionInfo,
};
use rabby_logging::HighlightRuleCache;
use rabby_terminal_input::EncodingConfig;
use rabby_terminal_render::{Selection, TerminalGrid};
use rabby_theme::{ResolvedTheme, ThemeRegistry};
use rabby_ui_kit::{
    layout, ProfileListState, QuickBarState,
    TabBarState, WorkspaceLayout,
};

use crate::frame_pipeline::{
    FrameCoalescer, FrameTiming,
};
use crate::i18n::{t, t_args};
use crate::ime_composition::TerminalImeState;
use crate::ipc_client::{ConnectionStatus, IpcClient};
use crate::perf_probe::PerfProbe;
use crate::keymap::KeymapBindings;
use crate::profile_parse::{ProfileMeta, SerialTransportConfig};
use crate::quickbar_logic::CommandHistory;
use crate::quick_commands::QuickCommandsStore;
use crate::terminal_element::TerminalMetrics;
use crate::workspace_config::GuiSettings;
use crate::settings_config::{
    CloseBehavior, TerminalUiSettings, ThemeModePref, UiDensity, WasmDefaults,
};

gpui::actions!(
    rabby_command_bar,
    [CommandBarHistoryPrevious, CommandBarHistoryNext, CommandBarCloseBottom]
);

#[derive(Clone)]
#[allow(dead_code)]
pub(super) enum Pending {
    Ignore,
    Profiles,
    Sessions,
    GlobalRead,
    GlobalSave { content: String, layout: WorkspaceLayout, theme: String, settings_seq: u64 },
    GlobalCreate { content: String, layout: WorkspaceLayout, theme: String, settings_seq: u64 },
    /// Read the latest `global` revision before resetting to defaults.
    ResetDefaultsFetch { attempt: u32 },
    /// Core `profile.save` / `profile.create` of the default global template.
    ResetDefaultsSave { attempt: u32, created: bool },
    SettingsValidate,
    ThemeDoc { id: String },
    /// Read a conflicting existing Profile before offering overwrite/rename/cancel
    /// for an imported theme.
    ThemeImportConflictFetch {
        theme: crate::settings_config::PreparedTheme,
        target_id: String,
    },
    /// Core `profile.create` / `profile.save` for an imported theme.
    ThemeImportSave {
        theme: crate::settings_config::PreparedTheme,
        action: settings::ThemeImportSaveAction,
    },
    SessionOpen { profile_id: String, placeholder_id: String },
    SessionOpenDirectory { directory: String },
    SessionClose { session_id: String },
    SessionSubscribe { session_id: String },
    SessionSnapshot { session_id: String },
    SessionHistory { session_id: String },
    SessionResize { session_id: String },
    SessionReconnect { session_id: String },
    SessionLogging { session_id: String },
    SessionRename { session_id: String },
    SessionStats { session_id: String },
    SessionInput { session_id: String },
    CommandRun,
    ProfileMeta { id: String },
    ConnectionsEditFetch { id: String },
    ConnectionsDuplicateFetch { source_id: String },
    ConnectionsCreate { id: String, duplicate: bool },
    ConnectionsSave { id: String },
    ConnectionsDelete { id: String },
    ConnectionsValidate { id: String },
    ConnectionsGroupMoveFetch { id: String },
    ConnectionsGroupMoveSave { id: String },
    QuickCommandFetch {
        profile_id: String,
        edit_id: Option<String>,
        command_id: String,
        label: String,
        command: String,
    },
    QuickCommandSave { profile_id: String, command_id: String },
    /// Core `profile.read` for the built-in user-overridable
    /// `quick-commands` Profile (GUI quick-command bar / groups).
    QuickCommandsRead,
    /// Core `profile.save` of the quick-commands Profile.
    QuickCommandsSave {
        sent_seq: u64,
        actions: Vec<QuickCommandsSaveAction>,
    },
    /// Core `profile.create` materialising the user override when the
    /// quick-commands Profile is still Core's read-only built-in.
    QuickCommandsCreate {
        sent_seq: u64,
        actions: Vec<QuickCommandsSaveAction>,
    },
    DataPlaneAttach { session_id: String },
    PluginList,
    PluginAction { plugin_id: String, action_id: String },
    McpHttpStatus,
    McpHttpControl { action: String },
    SyncStatus,
    SyncRun,
    SyncSetPassword,
    /// Graceful Core daemon shutdown requested by the GUI exit flow.
    SystemShutdown,
    /// Builtin logging `toggle-recording` action (executed by Core, fixed
    /// `source=gui`); response data carries `{recording: bool}`.
    LoggingToggle { session_id: String },
    /// Serialize a quick-connect / serial-baud-confirmed Profile through Core
    /// `profile.create`; retried with a unique id suffix on `already_exists`.
    ProfileCreate {
        profile_id: String,
        attempt: u32,
        draft: quick_connect::ProfileDraft,
    },
    /// Read the Profile document after an SSH auth failure to decide whether
    /// the password prompt should be shown (needs `password_secret`/user/host).
    AuthPromptFetch {
        profile_id: String,
        placeholder_id: String,
        code: String,
        message: String,
    },
    /// Read an auto-detected serial Profile before showing the baud selector.
    SerialBaudFetch { profile_id: String },
    /// Read the active serial session's Profile before patching `baud_rate`.
    SerialBaudChangeFetch {
        session_id: String,
        profile_id: String,
        baud_rate: u32,
    },
    /// The serial Profile baud rate was saved; reopen the session with it.
    SerialBaudSave {
        session_id: String,
        profile_id: String,
        baud_rate: u32,
        serial_transport: Option<SerialTransportConfig>,
    },
    /// Materialize a read-only auto-detected serial Profile into a writable
    /// `serial-<port>` user Profile before reopening the active session.
    SerialBaudCreate {
        session_id: String,
        profile_id: String,
        attempt: u32,
        draft: quick_connect::ProfileDraft,
        baud_rate: u32,
    },
    /// Refresh the Profile document before a manual reconnect of a Serial
    /// session to decide whether changed transport settings need a reopen.
    SerialReconnectFetch {
        session_id: String,
        profile_id: String,
    },
    SftpOpen { session_id: String },
    SftpList { session_id: String, path: String },
    SftpMkdir { session_id: String, path: String },
    SftpRename { session_id: String, from: String, to: String },
    SftpDelete { session_id: String, path: String },
    SftpUpload {
        session_id: String,
        local_paths: Vec<String>,
        remote_dir: String,
    },
    SftpDownload {
        session_id: String,
        remote_paths: Vec<String>,
        local_dir: String,
    },
    SftpStage { session_id: String, remote_paths: Vec<String> },
    SftpCancel,
}

pub(super) struct SessionView {
    pub info: SessionInfo,
    pub name: String,
    pub title: Option<String>,
    pub grid: TerminalGrid,
    pub has_snapshot: bool,
    pub subscribed: bool,
    pub snapshot_in_flight: bool,
    /// True once scrollback history was fetched from Core (or the request
    /// failed on an older Core that does not advertise `session.history`).
    pub history_loaded: bool,
    pub history_in_flight: bool,
    /// True when output was applied since the last complete history snapshot,
    /// so local heuristic scrollback capture may have gaps (fast output can
    /// scroll more than a viewport between deltas). Upward scrolling refreshes
    /// the complete history from Core.
    pub history_dirty: bool,
    /// History response waiting for the grid to reach its `seq` before it can
    /// replace the local scrollback without duplicating rows.
    pub pending_history: Option<rabby_protocol::TerminalHistory>,
    /// Effective `terminal.scrollback_lines` capacity captured when this
    /// session opened (Profile override > global default); applies to the
    /// local scrollback grid for the lifetime of the session.
    pub scrollback_lines: usize,
    pub sent_size: Option<(u16, u16)>,
    pub selection: Option<Selection>,
    pub selecting: bool,
    pub last_error: Option<String>,
    /// Per-session bottom command dock visibility (default hidden; follows the
    /// session when switching tabs).
    pub bottom_bar_visible: bool,
    /// True after Core reported `sftp_unsupported` for this session: the
    /// status-bar file segment is disabled with an explanatory tooltip until
    /// the session reconnects (Core clears its negative cache on reconnect).
    pub sftp_unsupported: bool,
    /// One-shot flags derived from the profile's behavior settings.
    pub cleared_on_connect: bool,
    pub session_end_handled: bool,
    /// True for a client-side placeholder tab while `session.open` is in
    /// flight or after it failed (no Core session exists for this id yet).
    pub pending_open: bool,
    /// Serial transport/middleware settings captured when this session opened;
    /// reconnect compares against the refreshed Profile to detect edits (e.g.
    /// baud rate) that require closing/reopening the session.
    pub serial_transport: Option<SerialTransportConfig>,
    /// Cached GPUI shaped rows keyed by grid row version + style epoch.
    pub shape_cache: Rc<RefCell<crate::terminal_element::TerminalShapeCache>>,
    /// Incremented whenever `grid` is replaced by a fresh snapshot grid (its
    /// per-row version counter restarts, so the shape cache epoch must change).
    pub shape_generation: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NoticeKind {
    Info,
    Success,
    Warning,
    Error,
}

impl NoticeKind {
    /// Auto-dismiss delay; errors stay until dismissed or replaced.
    /// Info/success ~2s, warning ~4s.
    pub(super) fn auto_dismiss(self) -> Option<Duration> {
        match self {
            NoticeKind::Info | NoticeKind::Success => Some(Duration::from_millis(2000)),
            NoticeKind::Warning => Some(Duration::from_millis(4000)),
            NoticeKind::Error => None,
        }
    }
}

pub(super) struct Notice {
    /// Incrementing generation so stale dismiss timers never clear a newer toast.
    pub id: u64,
    pub text: String,
    pub kind: NoticeKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeltaOutcome {
    Applied,
    Skipped,
    NeedSnapshot,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(super) enum FocusTarget {
    None,
    Terminal,
    Command,
    TermSearch,
    /// Focus the root (used by the baud selector so keys never leak to the terminal).
    Root,
    /// Clear and focus the SSH password input.
    Password,
}

enum PickerRowSelection {
    Profile(String),
    Quick { kind: String, query: String },
}

/// Where the shared quick-command dialog was opened from (controls focus
/// restoration and the success notice after saving).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum QuickDialogOrigin {
    Bottom,
    Settings,
}

/// Post-save UI effect for a persisted quick-commands Profile mutation.
#[derive(Clone)]
pub(super) enum QuickCommandsSaveAction {
    /// Settings quick-command panel commit (success toast).
    Commit,
    /// Master switch toggle; disabling also closes the dock and dialog.
    ToggleEnabled { enabled: bool },
    /// Shared add/edit dialog submit from the bottom dock or Settings page.
    Dialog {
        origin: QuickDialogOrigin,
        command_id: String,
    },
    /// "Restore defaults" from General settings.
    ResetDefaults,
}

/// Shared add/edit dialog state for quick commands (name + command content),
/// reused by the bottom command dock and the Settings -> Quick commands page.
#[derive(Clone)]
pub(super) struct QuickCommandDialog {
    pub origin: QuickDialogOrigin,
    /// Target command group id inside the `quick-commands` Profile.
    pub group_id: String,
    /// `Some(id)` when editing an existing command; `None` adds a new one.
    pub edit_id: Option<String>,
    pub name: String,
    pub command: String,
    /// Automatic trigger pattern (empty = manual only). Only editable from the
    /// Settings -> Quick commands dialog; serialized into `triggers[0].pattern`.
    pub trigger_pattern: String,
    pub trigger_regex: bool,
    pub raw: bool,
    pub error: Option<String>,
    pub busy: bool,
}

mod paste_confirm;
pub(crate) use paste_confirm::PasteConfirm;
/// Shared rename dialog for a terminal tab (session alias; empty clears it).
#[derive(Clone)]
pub(super) struct TabRenameDialog {
    pub session_id: String,
    /// Current resolved display name shown as a hint when the alias is empty.
    pub current_name: String,
    pub value: String,
    pub error: Option<String>,
    pub busy: bool,
}

/// Terminal right-click context menu anchor (window coordinates).
#[derive(Debug, Clone, Copy)]
pub(super) struct TermContextMenu {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, PartialEq)]
pub(super) enum DragKind {
    BottomBarResize,
    SftpSidebarResize,
    TerminalScrollbar {
        session_id: String,
        /// Track top/height in window logical pixels.
        track_top: f32,
        track_height: f32,
    },
}

#[derive(Clone)]
pub(super) struct TabDrag {
    pub session_id: String,
}

#[derive(Clone, Default)]
pub(super) struct TermGeometry {
    pub origin_x: f32,
    pub origin_y: f32,
    pub cols: u16,
    pub rows: u16,
    pub cell_width: f32,
    pub line_height: f32,
}

pub(super) struct CachedMetrics {
    key: String,
    metrics: TerminalMetrics,
}

pub struct GuiApp {
    // Theme and persisted settings
    pub(super) theme_registry: ThemeRegistry,
    pub(super) base_theme_id: String,
    pub(super) theme_id: String,
    pub(super) theme: ResolvedTheme,
    pub(super) settings: GuiSettings,
    /// Settings UI state (Tabby-style full settings surface).
    pub(in crate::gpu_app) settings_ui: settings::SettingsUi,
    /// Light-mode theme id (`app.theme_light`) and colour scheme mode
    /// (`app.theme_mode`), consumed by `resolve_base_theme_id`.
    pub(super) theme_light: Option<String>,
    pub(super) theme_mode: ThemeModePref,
    /// Whether the OS currently reports a dark appearance (`auto` mode).
    pub(super) system_dark: bool,
    /// `app.density` (UI spacing preset).
    pub(super) density: UiDensity,
    /// `app.ui_scale` zoom factor (1.0 standard ..= 1.5).
    pub(super) ui_scale: f32,
    /// `app.close_behavior` (default `tray`: closing hides to the tray).
    pub(super) close_behavior: CloseBehavior,
    /// `app.exit_daemon_on_gui_close` (default `true`): gracefully stop the
    /// Core daemon when the GUI process actually exits.
    pub(super) exit_daemon_on_gui_close: bool,
    /// Guard: `begin_gui_exit` already started the exit sequence.
    pub(super) gui_exit_started: bool,
    /// Guard: Core graceful shutdown was requested by this GUI exit (suppresses
    /// the fatal "Core connection failed" dialog on the expected disconnect).
    pub(super) core_exiting_for_gui: bool,
    /// Guard: `cx.quit()` was already requested.
    pub(super) gui_exit_done: bool,
    /// Native system tray controller (Windows; `None` on other platforms or
    /// if tray initialisation failed).
    pub(super) tray: Option<crate::tray::Tray>,
    /// Native HWND of the main window (Windows), used for hide/restore.
    pub(super) main_hwnd: Option<isize>,
    /// GUI-consumed `terminal.*` defaults (copy on select, right click, ...).
    pub(super) terminal_ui: TerminalUiSettings,
    /// Current phase of the terminal cursor blink timer (true = visible).
    pub(super) cursor_blink_visible: bool,
    /// Main window handle (used to bring the window to front for shell-integration handoffs).
    pub(super) window_handle: Option<gpui::AnyWindowHandle>,
    /// Whether Windows Explorer Shell integration entries are installed.
    pub(super) shell_integration_installed: bool,
    /// Whether the current GUI executable is registered for launch at startup
    /// (HKCU Run on Windows; always false on other platforms).
    pub(super) autostart_enabled: bool,
    /// Folder-launch requests waiting for Core to come online.
    pub(super) pending_open_directories: VecDeque<String>,
    /// Effective `plugins.wasm` default limits shown on the Plugins page.
    pub(super) wasm_defaults: WasmDefaults,
    /// Profile-driven keymap overrides (`global.yaml` `keymap.bindings`).
    pub(super) keymap_bindings: KeymapBindings,
    pub(super) settings_loaded: bool,
    /// Production GUI wiring only: enables delayed automatic update checks
    /// (headless tests pass `pump_ipc_events = false` and stay offline).
    pub(super) auto_update_wiring: bool,
    pub(super) global_doc: Option<ProfileDocument>,
    pub(super) settings_dirty: bool,
    pub(super) settings_save_at: Option<Instant>,
    pub(super) settings_save_in_flight: bool,
    /// Compiled `terminal_output` highlight rules, invalidated when the global
    /// Profile's `logging.highlights` changes (docs/08 §5 hot update).
    pub(super) highlight_cache: HighlightRuleCache,

    // IPC
    pub(super) ipc: IpcClient,
    pub(super) connection: ConnectionStatus,
    pub(super) pending: HashMap<u64, Pending>,
    pub(super) sessions_synced: bool,
    /// Sessions currently declared visible to Core (delta push filter).
    pub(super) visible_sessions: Vec<String>,
    pub(super) visible_initialized: bool,
    /// P0: coalesce deltas between UI frames instead of notifying per delta.
    pub(super) delta_coalescer: FrameCoalescer,
    pub(super) delta_flush_scheduled: bool,
    /// Time of the last coalesced delta flush (leading-edge throttle).
    pub(super) delta_last_flush: Option<Instant>,
    pub(super) apply_timing: FrameTiming,
    /// P0: terminal element prepaint+paint durations (ms) for p95 metrics.
    pub(super) frame_timing: Rc<RefCell<FrameTiming>>,

    // Profiles
    pub(super) profiles: ProfileListState,
    pub(super) profile_summaries: Vec<ProfileSummary>,
    pub(super) profile_meta: HashMap<String, ProfileMeta>,
    /// Set once the first `profile.list` response arrives (startup auto-open).
    pub(super) profiles_loaded: bool,
    /// Set once startup decided whether to auto-open the default terminal.
    pub(super) startup_open_checked: bool,
    pub(super) recent_profiles: Vec<String>,
    pub(super) picker: rabby_ui_kit::ProfilePickerState,
    pub(super) profile_picker_open: bool,
    /// "配置和连接" page + new/edit connection modal state.
    connections_ui: connections::ConnectionsUi,
    /// Parsed connection metadata per Profile id (quick-connect reuse, quick
    /// string conversion, serial baud detection, password prompt decisions).
    pub(super) connection_info: HashMap<String, quick_connect::ProfileConnection>,
    /// SSH password prompt (Tabby `promptModal`); at most one at a time.
    pub(super) password_dialog: Option<connection_dialogs::PasswordDialog>,
    /// Clear the password input entity on the next windowed frame.
    pub(super) password_clear_pending: bool,
    /// Serial baud-rate selector (Tabby `selector.show('Baud rate', ...)`).
    pub(super) baud_dialog: Option<connection_dialogs::BaudDialog>,
    pub(super) term_menu: Option<TermContextMenu>,
    pub(super) bottom_menu_open: bool,
    /// Per-session I/O stats sampled for the status bar (active session only).
    pub(super) session_stats: HashMap<String, status_bar::StatsView>,
    pub(super) stats_session: Option<String>,
    pub(super) stats_last_poll: Option<Instant>,
    pub(super) stats_in_flight: bool,
    pub(super) stats_timer_started: bool,

    // Tabs and sessions
    pub(super) tab_bar: TabBarState,
    pub(super) overflow_open: bool,
    pub(super) sessions: HashMap<String, SessionView>,
    pub(super) next_pending_session_id: u64,
    pub(super) failed_open: Option<(String, String)>,
    pub(super) focus_mode: bool,
    /// Declarative plugin contributions fetched from Core (`plugin.list`).
    pub(super) plugins: Vec<rabby_protocol::PluginStatus>,
    /// Whether the session-toolbar plugin "more" popup is open.
    pub(super) plugin_menu_open: bool,
    /// Native bottom command-bar state (quick commands + per-session visibility).
    pub(super) quick_commands_store: QuickCommandsStore,
    /// A quick-commands Profile save/create is in flight.
    pub(super) quick_commands_save_in_flight: bool,
    /// Later quick-commands mutations queued behind the in-flight save.
    pub(super) quick_commands_save_queue: Vec<QuickCommandsSaveAction>,

    // Command bar and notices
    pub(super) quick_bar: QuickBarState,
    pub(super) applied_chip: Option<String>,
    pub(super) command_history: CommandHistory,
    pub(super) notice: Option<Notice>,
    pub(super) notice_seq: u64,
    pub(super) quick_dialog: Option<QuickCommandDialog>,
    pub(super) quick_name_input: Option<Entity<InputState>>,
    pub(super) quick_command_input: Option<Entity<TextareaState>>,
    pub(super) quick_trigger_input: Option<Entity<InputState>>,
    /// Multiline clipboard paste confirmation dialog (shared `Dialog`).
    pub(super) paste_confirm: Option<PasteConfirm>,
    /// Tab rename dialog state + single-line input entity (shared `Dialog`).
    pub(super) tab_rename: Option<TabRenameDialog>,
    pub(super) tab_rename_input: Option<Entity<InputState>>,

    // Terminal interaction
    pub(super) term_search: rabby_terminal_render::SearchState,
    pub(super) term_search_entity: Option<Entity<InputState>>,
    pub(super) term_geometry: TermGeometry,
    pub(super) viewport: (f32, f32),
    pub(super) cached_metrics: Option<CachedMetrics>,
    /// In-flight IME composition for the terminal (displayed as preedit).
    pub(super) terminal_ime: TerminalImeState,

    // Input entities and focus
    pub(super) command_input: Option<Entity<TextareaState>>,
    pub(super) picker_input: Option<Entity<InputState>>,
    pub(super) password_input: Option<Entity<InputState>>,
    pub(super) root_focus: Option<FocusHandle>,
    pub(super) terminal_focus: Option<FocusHandle>,
    /// App-level focus stack/layer orchestration (restore + Tab/Esc routing).
    pub(in crate::gpu_app) focus_flow: controller::FocusOrchestrator,
    pub(super) pending_focus: Option<FocusTarget>,
    pub(super) subscriptions: Vec<Subscription>,
    pub(super) input_config: EncodingConfig,
    pub(super) command_max_rows: usize,
    /// Opt-in latency probe (disabled unless `RABBY_GUI_PROBE_REPORT` is set).
    pub(super) probe: std::sync::Arc<PerfProbe>,
    /// Optional shared-memory data plane: Core advertises the capability when
    /// started with --data-plane shm; the GUI opts in per visible session.
    pub(super) data_plane_supported: bool,
    pub(super) data_plane_attached: HashSet<String>,

    // SFTP file sidebar (docs/15)
    pub(super) sftp: sftp::SftpPanelState,
    pub(super) sftp_input: Option<Entity<InputState>>,
}

/// Whether `id` is a platform-duplicate/hidden built-in shell in user-facing
/// shell lists: Windows exposes `git-bash` (POSIX exposes `local-bash`), and
/// PowerShell 7 is shown only through the auto-detected `auto-shell-pwsh`
/// entry when `pwsh.exe` actually exists (the static `windows-pwsh` built-in
/// remains resolvable by id for defaults/legacy configs but is not listed).
pub(super) fn is_platform_duplicate_bash(id: &str) -> bool {
    match id.trim() {
        "local-bash" => cfg!(windows),
        "git-bash" => !cfg!(windows),
        "windows-pwsh" => cfg!(windows),
        _ => false,
    }
}

impl GuiApp {
    /// State-only constructor used by smoke tests without a window. Never
    /// launches Core.
    pub fn new() -> Self {
        Self::new_with_ipc(IpcClient::default())
    }

    fn new_with_ipc(ipc: IpcClient) -> Self {
        let theme_registry = ThemeRegistry::with_builtins();
        let theme = theme_registry
            .resolve("graphite-dark")
            .expect("built-in graphite-dark theme");
        let mut tab_bar = TabBarState::default();
        tab_bar.workspace_name = "Workspace".into();
        let quick_bar = QuickBarState::default();
        let mut profiles = ProfileListState::default();
        profiles.favorites = Vec::new();
        Self {
            theme_registry,
            base_theme_id: "graphite-dark".into(),
            theme_id: "graphite-dark".into(),
            theme,
            settings: GuiSettings::default(),
            settings_ui: settings::SettingsUi::new(),
            theme_light: None,
            theme_mode: ThemeModePref::Auto,
            system_dark: true,
            density: UiDensity::Compact,
            ui_scale: crate::settings_config::DEFAULT_UI_SCALE,
            close_behavior: CloseBehavior::Tray,
            exit_daemon_on_gui_close: true,
            gui_exit_started: false,
            core_exiting_for_gui: false,
            gui_exit_done: false,
            tray: None,
            main_hwnd: None,
            terminal_ui: TerminalUiSettings::default(),
            cursor_blink_visible: true,
            window_handle: None,
            shell_integration_installed: crate::shell_integration::is_installed(),
            autostart_enabled: crate::shell_integration::autostart_is_installed(),
            pending_open_directories: VecDeque::new(),
            wasm_defaults: WasmDefaults::default(),
            keymap_bindings: KeymapBindings::default(),
            settings_loaded: false,
            auto_update_wiring: false,
            global_doc: None,
            settings_dirty: false,
            settings_save_at: None,
            settings_save_in_flight: false,
            highlight_cache: HighlightRuleCache::new(),
            ipc,
            connection: ConnectionStatus::Connecting,
            pending: HashMap::new(),
            sessions_synced: false,
            visible_sessions: Vec::new(),
            visible_initialized: false,
            delta_coalescer: FrameCoalescer::new(),
            delta_flush_scheduled: false,
            delta_last_flush: None,
            apply_timing: FrameTiming::new(),
            frame_timing: Rc::new(RefCell::new(FrameTiming::new())),
            profiles,
            profile_summaries: Vec::new(),
            profile_meta: HashMap::new(),
            profiles_loaded: false,
            startup_open_checked: false,
            recent_profiles: Vec::new(),
            picker: rabby_ui_kit::ProfilePickerState::default(),
            profile_picker_open: false,
            connections_ui: connections::ConnectionsUi::default(),
            connection_info: HashMap::new(),
            password_dialog: None,
            password_clear_pending: false,
            baud_dialog: None,
            term_menu: None,
            bottom_menu_open: false,
            session_stats: HashMap::new(),
            stats_session: None,
            stats_last_poll: None,
            stats_in_flight: false,
            stats_timer_started: false,
            tab_bar,
            overflow_open: false,
            sessions: HashMap::new(),
            next_pending_session_id: 0,
            failed_open: None,
            focus_mode: false,
            plugins: Vec::new(),
            plugin_menu_open: false,
            quick_commands_store: QuickCommandsStore::new(),
            quick_commands_save_in_flight: false,
            quick_commands_save_queue: Vec::new(),
            quick_bar,
            applied_chip: None,
            command_history: CommandHistory::with_capacity(100),
            notice: None,
            notice_seq: 0,
            quick_dialog: None,
            quick_name_input: None,
            quick_command_input: None,
            quick_trigger_input: None,
            paste_confirm: None,
            tab_rename: None,
            tab_rename_input: None,
            term_search: rabby_terminal_render::SearchState::default(),
            term_search_entity: None,
            term_geometry: TermGeometry::default(),
            viewport: (1440.0, 900.0),
            cached_metrics: None,
            terminal_ime: TerminalImeState::new(),
            command_input: None,
            picker_input: None,
            password_input: None,
            root_focus: None,
            terminal_focus: None,
            focus_flow: controller::FocusOrchestrator::default(),
            pending_focus: None,
            subscriptions: Vec::new(),
            input_config: EncodingConfig::default(),
            command_max_rows: 3,
            probe: std::sync::Arc::new(PerfProbe::from_env()),
            data_plane_supported: false,
            data_plane_attached: HashSet::new(),
            sftp: sftp::SftpPanelState::default(),
            sftp_input: None,
        }
    }

    pub(super) fn new_in(
        window: &mut Window,
        cx: &mut Context<Self>,
        handoff_rx: Option<tokio::sync::mpsc::UnboundedReceiver<String>>,
        initial_open_dir: Option<String>,
    ) -> Self {
        Self::new_in_with_ipc(
            window,
            cx,
            handoff_rx,
            initial_open_dir,
            IpcClient::default(),
            true,
        )
    }

    pub(super) fn new_in_with_ipc(
        window: &mut Window,
        cx: &mut Context<Self>,
        mut handoff_rx: Option<tokio::sync::mpsc::UnboundedReceiver<String>>,
        initial_open_dir: Option<String>,
        ipc: IpcClient,
        pump_ipc_events: bool,
    ) -> Self {
        let mut app = Self::new_with_ipc(ipc);
        app.auto_update_wiring = pump_ipc_events;
        app.root_focus = Some(cx.focus_handle());
        app.terminal_focus = Some(cx.focus_handle());
        app.window_handle = Some(window.window_handle());
        app.main_hwnd = crate::tray::native_window_id(window);
        {
            let close_entity = cx.weak_entity();
            window.on_window_should_close(cx, move |_window, cx| {
                let mut should_close = true;
                if close_entity
                    .update(cx, |app, cx| {
                        should_close = app.on_main_window_should_close(cx);
                    })
                    .is_err()
                {
                    return true;
                }
                should_close
            });
        }
        app.subscriptions.push(cx.on_app_quit(move |app, _cx| {
            app.shutdown_tray();
            async {}
        }));
        if let Some(dir) = initial_open_dir {
            app.pending_open_directories.push_back(dir);
        }
        if let Some(rx) = handoff_rx.take() {
            cx.spawn(async move |this, cx| {
                let mut rx = rx;
                while let Some(dir) = rx.recv().await {
                    if this
                        .update(cx, |app, cx| app.on_open_directory_request(dir, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }

        let command_placeholder = app.quick_commands_store.placeholder();
        let command_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .submit_on_enter(true)
                .auto_grow(1, 3)
                .placeholder(command_placeholder)
        });
        let picker_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("picker.placeholder")));
        let password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(t("connection.password_placeholder"))
        });
        let term_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("search.placeholder")));
        let sftp_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("sftp.path_placeholder")));
        let tab_rename_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("topbar.rename_tab_placeholder")));

        app.subscriptions.push(cx.subscribe_in(
            &command_input,
            window,
            |this, input, event, window, cx| this.on_command_input_event(input, event, window, cx),
        ));
        app.subscriptions.push(cx.subscribe_in(
            &picker_input,
            window,
            |this, input, event, window, cx| this.on_picker_input_event(input, event, window, cx),
        ));
        app.subscriptions.push(cx.subscribe_in(
            &password_input,
            window,
            |this, input, event, window, cx| {
                this.on_password_input_event(input, event, window, cx)
            },
        ));
        app.subscriptions.push(cx.subscribe_in(
            &term_search_input,
            window,
            |this, input, event, window, cx| this.on_term_search_event(input, event, window, cx),
        ));
        app.init_quick_dialog_inputs(window, cx);
        app.subscriptions.push(cx.subscribe_in(
            &sftp_input,
            window,
            |this, input, event, window, cx| {
                this.on_sftp_input_event(input, event, window, cx)
            },
        ));
        app.subscriptions.push(cx.subscribe_in(
            &tab_rename_input,
            window,
            |this, input, event, window, cx| {
                this.on_tab_rename_event(input, event, window, cx)
            },
        ));

        app.command_input = Some(command_input);
        app.picker_input = Some(picker_input);
        app.password_input = Some(password_input);
        app.term_search_entity = Some(term_search_input);
        app.sftp_input = Some(sftp_input);
        app.tab_rename_input = Some(tab_rename_input);
        app.pending_focus = Some(FocusTarget::Terminal);
        app.system_dark = matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        );
        app.init_settings_inputs(window, cx);
        app.subscriptions.push(cx.observe_window_appearance(window, |this, window, cx| {
            let dark = matches!(
                window.appearance(),
                gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
            );
            if this.system_dark != dark {
                this.system_dark = dark;
                this.theme_id.clear();
                this.refresh_theme(cx);
                cx.notify();
            }
        }));
        app.ensure_stats_timer(cx);

        // Native Windows system tray: icon reuses the embedded exe icon;
        // events are pumped on the GPUI foreground thread. Skipped when the
        // caller opts out of production event pumping (headless tests).
        if pump_ipc_events && crate::tray::is_supported() {
            match crate::tray::start(Self::current_tray_labels()) {
                Ok((tray, mut rx)) => {
                    app.tray = Some(tray);
                    cx.spawn(async move |this, cx| {
                        while let Some(event) = rx.recv().await {
                            match event {
                                crate::tray::TrayEvent::ShowMainWindow => {
                                    if this
                                        .update(cx, |app, cx| {
                                            app.restore_main_window_from_tray(cx)
                                        })
                                        .is_err()
                                    {
                                        break;
                                    }
                                }
                                crate::tray::TrayEvent::Quit => {
                                    let _ = this.update(cx, |app, cx| app.quit_from_tray(cx));
                                    break;
                                }
                            }
                        }
                    })
                    .detach();
                }
                Err(err) => tracing::warn!(error = %err, "tray.init_failed"),
            }
        }

        if pump_ipc_events {
            if let Some(mut rx) = app.ipc.take_event_receiver() {
                cx.spawn(async move |this, cx| {
                    while let Some(ev) = rx.recv().await {
                        if this
                            .update(cx, |app, cx| app.on_client_event(ev, cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
            }
        }
        util::sync_gpui_base_theme(&app.theme, cx);
        // Terminal cursor blink phase timer (~530 ms, xterm-like cadence).
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(530)).await;
                if this
                    .update(cx, |app, cx| {
                        if !app.terminal_ui.cursor_blink {
                            if !app.cursor_blink_visible {
                                app.cursor_blink_visible = true;
                                cx.notify();
                            }
                        } else if app.active_session_id().is_some() {
                            app.cursor_blink_visible = !app.cursor_blink_visible;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        if pump_ipc_events {
            app.handle_update_startup(cx);
        }
        app
    }

    /// Localized tray context-menu labels for the active locale.
    pub(super) fn current_tray_labels() -> crate::tray::TrayLabels {
        crate::tray::TrayLabels {
            show_window: t("tray.show_window"),
            quit_app: t_args(
                "tray.quit_app",
                &[("app", rabby_brand::DISPLAY_NAME.to_string())],
            ),
        }
    }

    /// Push the active locale's tray labels to the tray thread.
    pub(super) fn sync_tray_labels(&self) {
        if let Some(tray) = &self.tray {
            tray.set_labels(Self::current_tray_labels());
        }
    }

    /// Main-window close interception: `app.close_behavior: tray` hides the
    /// window to the tray and returns `false` (GUI and daemon keep running);
    /// otherwise the GUI exit sequence starts (optionally shutting down Core
    /// gracefully first) and the native close is deferred until quit.
    pub(super) fn on_main_window_should_close(&mut self, cx: &mut Context<Self>) -> bool {
        match crate::exit_flow::main_window_close_action(
            self.close_behavior,
            self.tray.is_some(),
        ) {
            crate::exit_flow::MainWindowCloseAction::HideToTray => {
                self.hide_main_window_to_tray(cx);
            }
            crate::exit_flow::MainWindowCloseAction::ExitGui => {
                self.begin_gui_exit(cx);
            }
        }
        false
    }

    /// Start the real GUI exit: when `app.exit_daemon_on_gui_close` is true
    /// and Core is online, request graceful Core shutdown (`system.shutdown`)
    /// and wait briefly for its acknowledgement/`core.shutdown` event before
    /// quitting; a bounded timeout guarantees the GUI never hangs if Core is
    /// slow/unavailable. When false (or Core offline), only the GUI exits.
    pub(super) fn begin_gui_exit(&mut self, cx: &mut Context<Self>) {
        if self.gui_exit_started {
            return;
        }
        self.gui_exit_started = true;
        self.shutdown_tray();
        let core_online = matches!(self.connection, ConnectionStatus::Online { .. });
        if crate::exit_flow::should_shutdown_core_on_gui_exit(
            self.exit_daemon_on_gui_close,
            core_online,
        ) {
            self.core_exiting_for_gui = true;
            let rid = self.ipc.system_shutdown();
            self.track(rid, Pending::SystemShutdown);
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(
                        crate::exit_flow::DAEMON_EXIT_TIMEOUT_MS,
                    ))
                    .await;
                let _ = this.update(cx, |app, cx| app.finish_gui_exit(cx));
            })
            .detach();
        } else {
            self.finish_gui_exit(cx);
        }
    }

    /// Complete the GUI exit (idempotent): remove tray icon and quit GPUI.
    pub(super) fn finish_gui_exit(&mut self, cx: &mut Context<Self>) {
        if self.gui_exit_done {
            return;
        }
        self.gui_exit_done = true;
        self.shutdown_tray();
        cx.quit();
    }

    fn hide_main_window_to_tray(&mut self, cx: &mut Context<Self>) {
        if let Some(hwnd) = self.main_hwnd {
            crate::tray::hide_window(hwnd);
        }
        cx.notify();
    }

    /// Tray click / "Show main window": restore, foreground and redraw the
    /// existing main window without recreating GPUI state or sessions.
    pub(super) fn restore_main_window_from_tray(&mut self, cx: &mut Context<Self>) {
        if let Some(hwnd) = self.main_hwnd {
            crate::tray::show_window(hwnd);
        }
        if let Some(handle) = self.window_handle {
            let _ = cx.update_window(handle, |_, window, _| {
                window.activate_window();
                window.refresh();
            });
        }
        cx.activate(true);
        cx.notify();
    }

    /// Tray menu "Quit Rabby": remove the tray icon and run the GUI exit
    /// sequence (gracefully stopping Core when enabled).
    pub(super) fn quit_from_tray(&mut self, cx: &mut Context<Self>) {
        self.begin_gui_exit(cx);
    }

    /// Remove the tray icon and stop the tray thread (idempotent).
    pub(super) fn shutdown_tray(&mut self) {
        if let Some(tray) = self.tray.take() {
            tray.shutdown();
        }
    }

}

impl Default for GuiApp {
    fn default() -> Self {
        Self::new()
    }
}

pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let open_dir = crate::shell_integration::parse_open_directory(args);
    if let Some(dir) = &open_dir {
        if crate::shell_integration::forward_open_directory(dir) {
            return;
        }
    }
    let logging = crate::process_log::init_gui();
    let socket = rabby_core_client::resolve_endpoint(None).socket;
    if let Err(err) = crate::core_launch::ensure_core_ready(&socket) {
        tracing::error!(error = %err, "core startup failed");
        crate::core_launch::fatal_error_dialog(
            &t("notices.startup_failed_title"),
            &t_args("notices.startup_failed_body", &[("error", err)]),
        );
        logging.exit(1);
    }
    let (handoff_tx, handoff_rx) = crate::shell_integration::new_handoff_channel();
    let listener_started = crate::shell_integration::start_gui_listener(handoff_tx);
    if !listener_started {
        if let Some(dir) = &open_dir {
            // Another GUI instance may be finishing its startup; retry handoff.
            for _ in 0..5 {
                std::thread::sleep(Duration::from_millis(80));
                if crate::shell_integration::forward_open_directory(dir) {
                    return;
                }
            }
        }
    }
    let mut initial_open_dir = open_dir;
    let mut handoff_rx = Some(handoff_rx);
    application().run(move |cx: &mut App| {
        gpui_kit::init(cx);
        // Command-bar key bindings override the textarea's cursor movement for
        // Up/Down/Esc only while focus is inside the bottom input (its wrapper
        // carries the `CommandBar` key context).
        cx.bind_keys([
            gpui::KeyBinding::new("up", CommandBarHistoryPrevious, Some("CommandBar > Input")),
            gpui::KeyBinding::new("down", CommandBarHistoryNext, Some("CommandBar > Input")),
            gpui::KeyBinding::new("escape", CommandBarCloseBottom, Some("CommandBar > Input")),
        ]);
        let bounds = Bounds::centered(
            None,
            gpui::size(
                px(layout::DEFAULT_WINDOW_WIDTH as f32),
                px(layout::DEFAULT_WINDOW_HEIGHT as f32),
            ),
            cx,
        );
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(rabby_brand::DISPLAY_NAME.into()),
                    // Windows: hide the native caption/border so the custom
                    // Tabby-style top bar is the title bar.
                    appears_transparent: cfg!(target_os = "windows"),
                    ..Default::default()
                }),
                window_background: gpui::WindowBackgroundAppearance::Opaque,
                ..Default::default()
            },
            move |window, cx| {
                let rx = handoff_rx.take();
                let initial = initial_open_dir.take();
                cx.new(|cx| GuiApp::new_in(window, cx, rx, initial))
            },
        )
        .expect("open main window");
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_duplicate_bash_hides_duplicate_shell() {
        if cfg!(windows) {
            assert!(!is_platform_duplicate_bash("git-bash"));
            assert!(is_platform_duplicate_bash("local-bash"));
        } else {
            assert!(is_platform_duplicate_bash("git-bash"));
            assert!(!is_platform_duplicate_bash("local-bash"));
        }
        assert!(!is_platform_duplicate_bash("auto-shell-powershell"));
        assert!(!is_platform_duplicate_bash("auto-shell-pwsh"));
        assert_eq!(
            is_platform_duplicate_bash("windows-pwsh"),
            cfg!(windows),
            "static windows-pwsh is replaced by auto-shell-pwsh on Windows"
        );
        assert!(!is_platform_duplicate_bash("my-profile"));
    }

    #[test]
    fn ui_scale_defaults_to_100_and_is_decoupled_from_ui_font_size() {
        let mut app = GuiApp::new();
        // Default zoom 100%, default UI font size 13px.
        assert!((app.ui_scale - 1.0).abs() < 1e-6);
        assert_eq!(app.settings.ui_size, 13.0);
        assert!((app.ui_scale_factor() - 1.0).abs() < 1e-6);
        assert!((app.ui_text_scale() - 1.0).abs() < 1e-6);
        // Text helper = base px * ui_size/13 * ui_scale.
        let base_text = f32::from(app.palette().text(13.0));
        assert!((base_text - 13.0).abs() < 1e-3, "{base_text}");

        // Changing the UI font size changes text only; the layout factor stays
        // pinned to `app.ui_scale` (no bubble zoom / double scaling).
        app.settings.ui_size = 18.0;
        assert!((app.ui_scale_factor() - 1.0).abs() < 1e-6);
        assert!((app.ui_text_scale() - (18.0 / 13.0)).abs() < 1e-4);
        let larger_text = f32::from(app.palette().text(13.0));
        assert!((larger_text - 18.0).abs() < 1e-3, "{larger_text}");
        let larger_line = f32::from(app.palette().text(20.0));
        assert!((larger_line - 20.0 * (18.0 / 13.0)).abs() < 1e-3);

        // Changing zoom scales both layout and text; values clamp to 1.0..=1.5.
        app.settings.ui_size = 13.0;
        app.ui_scale = 1.5;
        assert!((app.ui_scale_factor() - 1.5).abs() < 1e-6);
        assert!((f32::from(app.palette().text(13.0)) - 19.5).abs() < 1e-3);
        app.ui_scale = 9.0;
        assert!((app.ui_scale_factor() - 1.5).abs() < 1e-6);
        app.ui_scale = 0.2;
        assert!((app.ui_scale_factor() - 1.0).abs() < 1e-6);
    }
}
