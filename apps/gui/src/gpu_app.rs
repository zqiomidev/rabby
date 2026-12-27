//! GPUI window wiring real Core IPC, terminal grid, session tabs, status bar,
//! Profile selector and the vertical bottom command bar.
//!
//! Rendering lives in child modules (`topbar`, `picker`, `bottom`, `main_panel`,
//! `status_bar`) which share this module's private state.

mod bottom;
mod config_panels;
mod connection_dialogs;
mod connections;
mod connections_ui;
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
mod settings_widgets;
mod status_bar;
mod term_menu;
mod topbar;
mod util;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    px, App, AppContext, Bounds, Context, Entity, EntityInputHandler, FocusHandle,
    Focusable as _, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, ScrollEvent, Subscription, UTF16Selection, Window, WindowBounds, WindowOptions,
};
use gpui_kit::base::input::{
    InputEvent as BaseInputEvent, InputState, TextareaState,
};
use gpui_platform::application;
use dotterm_protocol::{
    ConnectionType, Event, ProfileDocument, ProfileSummary, Response, SessionInfo, SessionState,
    Target, TerminalDelta, TerminalSnapshot,
};
use dotterm_logging::HighlightRuleCache;
use dotterm_terminal_input::{encode_paste, EncodingConfig, Key, KeyEvent, Modifiers};
use dotterm_terminal_render::{selected_text, CellPos, Selection, TerminalGrid};
use dotterm_theme::{ResolvedTheme, ThemeRegistry};
use dotterm_ui_kit::{
    layout, PickerGroup, PickerItem, PickerQuickItem, PickerRow, ProfileListState, QuickBarState,
    TabBarState, TabItem, WorkspaceLayout,
};

use crate::external_open;
use crate::frame_pipeline::{
    flush_delay, FrameCoalescer, FrameTiming, FRAME_FLUSH_INTERVAL,
};
use crate::i18n::{apply_locale, t, t_args};
use crate::ime_composition::{
    is_text_input_key, ImeCommit, TerminalImeState,
};
use crate::ipc_client::{ClientEvent, ConnectionStatus, IpcClient};
use crate::perf_probe::PerfProbe;
use crate::keymap::{
    map_keystroke, resolve_shortcut_with_bindings, KeymapBindings, ModifierState, Shortcut,
    ShortcutContext,
};
use crate::profile_parse::{
    is_terminal_kind, parse_global_profiles_ui, parse_profile_meta, ProfileMeta,
};
use crate::quickbar_logic::{
    add_quick_command_yaml as append_quick_command, encode_command_input, resolve_target,
    update_quick_command_yaml, CommandHistory,
};
use crate::quick_commands::QuickCommandsStore;
use crate::terminal_element::TerminalMetrics;
use crate::terminal_layout::{cell_at, pixel_size, TerminalFontSpec};
use crate::workspace_config::{
    effective_terminal_font, effective_terminal_opacity, effective_terminal_padding,
    parse_global_settings, patch_global_theme, patch_global_workspace,
    Appearance, GuiSettings,
};
use crate::settings_config::{
    parse_extra_settings, unique_id_from_name, ExtraSettings, RightClickMode,
    TerminalUiSettings, ThemeModePref, UiDensity, WasmDefaults,
};

const TOP_BAR_HEIGHT: f32 = 38.0;

gpui::actions!(
    dotterm_command_bar,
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
    SettingsValidate,
    ThemeDoc { id: String },
    SessionOpen { profile_id: String, placeholder_id: String },
    SessionOpenDirectory { directory: String },
    SessionClose { session_id: String },
    SessionSubscribe { session_id: String },
    SessionSnapshot { session_id: String },
    SessionHistory { session_id: String },
    SessionResize { session_id: String },
    SessionReconnect { session_id: String },
    SessionLogging { session_id: String },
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
    DataPlaneAttach { session_id: String },
    PluginList,
    PluginAction { plugin_id: String, action_id: String },
    McpHttpStatus,
    McpHttpControl { action: String },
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
    pub sent_size: Option<(u16, u16)>,
    pub selection: Option<Selection>,
    pub selecting: bool,
    pub last_error: Option<String>,
    /// Per-session bottom command dock visibility (default hidden; follows the
    /// session when switching tabs).
    pub bottom_bar_visible: bool,
    /// One-shot flags derived from the profile's behavior settings.
    pub cleared_on_connect: bool,
    pub session_end_handled: bool,
    /// True for a client-side placeholder tab while `session.open` is in
    /// flight or after it failed (no Core session exists for this id yet).
    pub pending_open: bool,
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

/// Shared add/edit dialog state for quick commands (name + command content),
/// reused by the bottom command dock and the Settings -> Quick commands page.
#[derive(Clone)]
pub(super) struct QuickCommandDialog {
    pub origin: QuickDialogOrigin,
    /// Target command group id inside `quick_commands.json`.
    pub group_id: String,
    /// `Some(id)` when editing an existing command; `None` adds a new one.
    pub edit_id: Option<String>,
    pub name: String,
    pub command: String,
    pub error: Option<String>,
    pub busy: bool,
}

/// Terminal right-click context menu anchor (window coordinates).
#[derive(Debug, Clone, Copy)]
pub(super) struct TermContextMenu {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum DragKind {
    BottomBarResize,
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
    /// GUI-consumed `terminal.*` defaults (copy on select, right click, ...).
    pub(super) terminal_ui: TerminalUiSettings,
    /// Current phase of the terminal cursor blink timer (true = visible).
    pub(super) cursor_blink_visible: bool,
    /// Main window handle (used to bring the window to front for shell-integration handoffs).
    pub(super) window_handle: Option<gpui::AnyWindowHandle>,
    /// Whether Windows Explorer Shell integration entries are installed.
    pub(super) shell_integration_installed: bool,
    /// Folder-launch requests waiting for Core to come online.
    pub(super) pending_open_directories: VecDeque<String>,
    /// Effective `plugins.wasm` default limits shown on the Plugins page.
    pub(super) wasm_defaults: WasmDefaults,
    /// Profile-driven keymap overrides (`global.yaml` `keymap.bindings`).
    pub(super) keymap_bindings: KeymapBindings,
    pub(super) settings_loaded: bool,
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
    pub(super) picker: dotterm_ui_kit::ProfilePickerState,
    pub(super) profile_picker_open: bool,
    /// "配置和连接" page + new/edit connection modal state.
    connections: connections::ConnectionsState,
    /// Tabby 1:1 preview UI state for "配置和连接" (GUI-only demo data for now).
    connections_ui: connections_ui::ConnectionsUi,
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
    /// Quick-add dialog trigger bounds for trigger-aware backdrop closing.
    pub(super) quick_add_anchor: Rc<RefCell<Option<Bounds<Pixels>>>>,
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
    pub(super) plugins: Vec<dotterm_protocol::PluginStatus>,
    /// Whether the session-toolbar plugin "more" popup is open.
    pub(super) plugin_menu_open: bool,
    /// Native bottom command-bar state (quick commands + per-session visibility).
    pub(super) quick_commands_store: QuickCommandsStore,

    // Command bar and notices
    pub(super) quick_bar: QuickBarState,
    pub(super) applied_chip: Option<String>,
    pub(super) command_history: CommandHistory,
    pub(super) notice: Option<Notice>,
    pub(super) notice_seq: u64,
    pub(super) quick_dialog: Option<QuickCommandDialog>,
    pub(super) quick_name_input: Option<Entity<InputState>>,
    pub(super) quick_command_input: Option<Entity<TextareaState>>,

    // Terminal interaction
    pub(super) term_search: dotterm_terminal_render::SearchState,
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
    pub(super) pending_focus: Option<FocusTarget>,
    pub(super) subscriptions: Vec<Subscription>,
    pub(super) input_config: EncodingConfig,
    pub(super) command_max_rows: usize,
    /// Opt-in latency probe (disabled unless `DOTTERM_GUI_PROBE_REPORT` is set).
    pub(super) probe: std::sync::Arc<PerfProbe>,
    /// Optional shared-memory data plane: Core advertises the capability when
    /// started with --data-plane shm; the GUI opts in per visible session.
    pub(super) data_plane_supported: bool,
    pub(super) data_plane_attached: HashSet<String>,
}

/// Compatibility built-ins kept for Core fallback/tests but hidden from every
/// user-facing profile list (Tabby exposes concrete shells only).
///
/// `git-bash` and `local-bash` resolve to the same shell on each platform
/// (`Git Bash` on Windows, `bash` on POSIX), so only the platform-native one
/// stays visible. Both ids remain registered for legacy configs, hidden
/// fallbacks and default-shell candidates.
pub(super) fn hidden_compat_profile(id: &str) -> bool {
    let id = id.trim();
    match id {
        "local-default" => true,
        "local-bash" => cfg!(windows),
        "git-bash" => !cfg!(windows),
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
            theme_mode: ThemeModePref::Unset,
            system_dark: true,
            density: UiDensity::Compact,
            ui_scale: crate::settings_config::DEFAULT_UI_SCALE,
            terminal_ui: TerminalUiSettings::default(),
            cursor_blink_visible: true,
            window_handle: None,
            shell_integration_installed: crate::shell_integration::is_installed(),
            pending_open_directories: VecDeque::new(),
            wasm_defaults: WasmDefaults::default(),
            keymap_bindings: KeymapBindings::default(),
            settings_loaded: false,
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
            picker: dotterm_ui_kit::ProfilePickerState::default(),
            profile_picker_open: false,
            connections: connections::ConnectionsState::default(),
            connections_ui: connections_ui::ConnectionsUi::default(),
            connection_info: HashMap::new(),
            password_dialog: None,
            password_clear_pending: false,
            baud_dialog: None,
            term_menu: None,
            bottom_menu_open: false,
            quick_add_anchor: Rc::new(RefCell::new(None)),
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
            quick_bar,
            applied_chip: None,
            command_history: CommandHistory::with_capacity(100),
            notice: None,
            notice_seq: 0,
            quick_dialog: None,
            quick_name_input: None,
            quick_command_input: None,
            term_search: dotterm_terminal_render::SearchState::default(),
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
            pending_focus: None,
            subscriptions: Vec::new(),
            input_config: EncodingConfig::default(),
            command_max_rows: 3,
            probe: std::sync::Arc::new(PerfProbe::from_env()),
            data_plane_supported: false,
            data_plane_attached: HashSet::new(),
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
        app.root_focus = Some(cx.focus_handle());
        app.terminal_focus = Some(cx.focus_handle());
        app.window_handle = Some(window.window_handle());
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
        let quick_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("bottom.name_placeholder")));
        let quick_command_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder(t("bottom.command_placeholder"))
        });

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
        app.subscriptions.push(cx.subscribe_in(
            &quick_name_input,
            window,
            |this, input, event, window, cx| this.on_quick_name_event(input, event, window, cx),
        ));
        app.subscriptions.push(cx.subscribe_in(
            &quick_command_input,
            window,
            |this, input, event, window, cx| {
                this.on_quick_command_event(input, event, window, cx)
            },
        ));

        app.command_input = Some(command_input);
        app.picker_input = Some(picker_input);
        app.password_input = Some(password_input);
        app.term_search_entity = Some(term_search_input);
        app.quick_name_input = Some(quick_name_input);
        app.quick_command_input = Some(quick_command_input);
        app.init_connections_inputs(window, cx);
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
        app
    }

    /// Convert a GUI key event into bytes for `session.input`.
    pub fn encode_key(&self, event: KeyEvent) -> Vec<u8> {
        dotterm_terminal_input::encode_key_with(event, &self.input_config)
    }

    /// Smoke-test helper: encode Ctrl+C without a GUI event loop.
    pub fn ctrl_c_bytes(&self) -> Vec<u8> {
        self.encode_key(KeyEvent::new(Key::Char('c'), Modifiers::CTRL))
    }

    pub fn ipc(&self) -> &IpcClient {
        &self.ipc
    }

    // ------------------------------------------------------------------
    // Focus helpers
    // ------------------------------------------------------------------

    pub(super) fn command_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.command_input
            .as_ref()
            .map(|input| input.read(cx).focus_handle(cx).is_focused(window))
            .unwrap_or(false)
    }

    pub(super) fn term_search_focused(&self, window: &Window, cx: &App) -> bool {
        self.term_search_entity
            .as_ref()
            .map(|input| input.read(cx).focus_handle(cx).is_focused(window))
            .unwrap_or(false)
    }

    pub(super) fn terminal_focused(&self, window: &Window, _cx: &App) -> bool {
        self.terminal_focus
            .as_ref()
            .map(|handle| handle.is_focused(window))
            .unwrap_or(false)
    }

    pub(super) fn focus_command_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.command_input {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    pub(super) fn focus_quick_name(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.quick_name_input {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    pub(super) fn focus_picker_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.picker_input {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    pub(super) fn focus_term_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.term_search_entity {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    pub(super) fn focus_terminal(&self, window: &mut Window, cx: &mut Context<Self>) {
        // The terminal container only exists while a mounted session surface is
        // shown; connecting/failed placeholder tabs (`pending_open`) render a
        // card without `terminal_focus`, and the empty state has no session.
        // In both cases focus the root so global shortcuts (Alt/Ctrl+1..9, Esc)
        // keep working (tracked focus handles absent from the frame cannot take
        // focus).
        let terminal_mounted = self
            .active_session_id()
            .and_then(|id| self.sessions.get(&id))
            .is_some_and(|session| !session.pending_open);
        let handle = if terminal_mounted {
            self.terminal_focus.as_ref()
        } else {
            self.root_focus.as_ref()
        };
        if let Some(handle) = handle {
            window.focus(handle, cx);
        }
    }

    pub(super) fn focus_root(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = &self.root_focus {
            window.focus(handle, cx);
        }
    }

    fn set_focus(&mut self, target: FocusTarget, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            FocusTarget::None => {}
            FocusTarget::Command => self.focus_command_input(window, cx),
            FocusTarget::TermSearch => self.focus_term_search(window, cx),
            FocusTarget::Terminal => self.focus_terminal(window, cx),
            FocusTarget::Root => self.focus_root(window, cx),
            FocusTarget::Password => {
                if let Some(input) = self.password_input.clone() {
                    input.update(cx, |state, cx| state.set_value("", window, cx));
                }
                if let Some(dialog) = &mut self.password_dialog {
                    dialog.password.clear();
                }
                self.focus_password_input(window, cx);
            }
        }
    }

    // ------------------------------------------------------------------
    // Input entity events
    // ------------------------------------------------------------------

    fn on_command_input_event(
        &mut self,
        input: &Entity<TextareaState>,
        event: &BaseInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            BaseInputEvent::Change => {
                let value = input.read(cx).value().to_string();
                self.quick_bar.draft = value.clone();
                if let Some(chip_id) = &self.applied_chip {
                    let template = self.quick_bar.chip(chip_id).map(|c| c.template.clone());
                    if template.as_deref() != Some(value.as_str()) {
                        self.applied_chip = None;
                    }
                }
                cx.notify();
            }
            BaseInputEvent::PressEnter { secondary, shift } => {
                if *shift && !*secondary {
                    // gpui-base inserted the newline for Shift+Enter.
                    return;
                }
                self.send_command(*secondary, window, cx);
            }
            _ => {}
        }
    }

    fn on_quick_name_event(
        &mut self,
        input: &Entity<InputState>,
        event: &BaseInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            BaseInputEvent::Change => {
                let value = input.read(cx).value().to_string();
                if let Some(dialog) = &mut self.quick_dialog {
                    dialog.name = value;
                    dialog.error = None;
                }
                cx.notify();
            }
            BaseInputEvent::PressEnter { shift, .. } => {
                if !*shift {
                    self.submit_quick_dialog(window, cx);
                }
            }
            _ => {}
        }
    }

    fn on_quick_command_event(
        &mut self,
        input: &Entity<TextareaState>,
        event: &BaseInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            BaseInputEvent::Change => {
                let value = input.read(cx).value().to_string();
                if let Some(dialog) = &mut self.quick_dialog {
                    dialog.command = value;
                    dialog.error = None;
                }
                cx.notify();
            }
            BaseInputEvent::PressEnter { secondary, .. } => {
                if *secondary {
                    self.submit_quick_dialog(window, cx);
                }
            }
            _ => {}
        }
    }

    fn on_picker_input_event(
        &mut self,
        input: &Entity<InputState>,
        event: &BaseInputEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Enter is handled once by the global key handler (`Shortcut::Confirm`);
        // handling it here too opened the selected Profile twice.
        if let BaseInputEvent::Change = event {
            let query = input.read(cx).value().to_string();
            self.picker.set_query(query);
            self.refresh_quick_picker_items();
            cx.notify();
        }
    }

    fn on_password_input_event(
        &mut self,
        input: &Entity<InputState>,
        event: &BaseInputEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Enter/Esc are handled once by the global key handler; typing, paste
        // and IME composition stay in the masked InputState.
        if let BaseInputEvent::Change = event {
            let value = input.read(cx).value().to_string();
            if let Some(dialog) = &mut self.password_dialog {
                dialog.password = value;
                dialog.error = None;
            }
            cx.notify();
        }
    }

    fn on_term_search_event(
        &mut self,
        input: &Entity<InputState>,
        event: &BaseInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            BaseInputEvent::Change => {
                let query = input.read(cx).value().to_string();
                self.refresh_term_search(&query);
                cx.notify();
            }
            BaseInputEvent::PressEnter { shift, .. } => {
                if *shift {
                    self.term_search_prev(cx);
                } else {
                    self.term_search_next(cx);
                }
                let _ = window;
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------
    // Global keyboard
    // ------------------------------------------------------------------

    pub(super) fn on_global_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let mods = ModifierState {
            ctrl: ks.modifiers.control,
            alt: ks.modifiers.alt,
            shift: ks.modifiers.shift,
            platform: ks.modifiers.platform,
        };
        let key = ks.key.to_ascii_lowercase();
        let ctx = ShortcutContext {
            picker_open: self.profile_picker_open,
            terminal_search_open: self.term_search.open && !self.command_input_focused(window, cx),
            command_focused: self.command_input_focused(window, cx),
            terminal_focused: self.terminal_focused(window, cx),
        };

        // SSH password prompt owns Escape / Enter; typing, paste and IME stay
        // with the masked InputState (do not resolve global shortcuts here).
        if self.password_dialog.is_some() {
            if key == "escape" {
                self.cancel_password_dialog(window, cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if key == "enter" && !mods.ctrl && !mods.alt && !mods.shift {
                self.submit_password_dialog(window, cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            return;
        }
        // Serial baud selector owns the keyboard while open so keys never leak
        // into the terminal underneath.
        if self.baud_dialog.is_some() {
            match key.as_str() {
                "escape" => self.cancel_baud_dialog(window, cx),
                "up" => {
                    if let Some(dialog) = self.baud_dialog.as_mut() {
                        dialog.move_selection(-1);
                    }
                    cx.notify();
                }
                "down" => {
                    if let Some(dialog) = self.baud_dialog.as_mut() {
                        dialog.move_selection(1);
                    }
                    cx.notify();
                }
                "pageup" => {
                    if let Some(dialog) = self.baud_dialog.as_mut() {
                        dialog.move_selection(-10);
                    }
                    cx.notify();
                }
                "pagedown" => {
                    if let Some(dialog) = self.baud_dialog.as_mut() {
                        dialog.move_selection(10);
                    }
                    cx.notify();
                }
                "enter" if !mods.ctrl && !mods.alt && !mods.shift => {
                    self.confirm_baud_dialog(cx);
                }
                _ => {}
            }
            cx.stop_propagation();
            return;
        }

        // Quick-command add/edit dialog owns the keyboard while open.
        if self.quick_dialog.is_some() {
            if key == "escape" {
                self.close_quick_dialog(window, cx);
                cx.stop_propagation();
                return;
            }
            if key == "enter" && (mods.ctrl || mods.platform) && !mods.shift && !mods.alt {
                self.submit_quick_dialog(window, cx);
                cx.stop_propagation();
                return;
            }
            return;
        }

        // Tabby-style preview connections UI overlays (modals / picker / menus)
        // own the keyboard while open.
        if let Some(result) = self.connections_ui_overlay_key(
            &key,
            mods.ctrl || mods.platform,
            mods.shift,
            mods.alt,
            cx,
        ) {
            if result {
                cx.stop_propagation();
            }
            return;
        }

        // Connection editor modal / delete confirmation owns the keyboard.
        if let Some(result) = self.connections_overlay_key(
            &key,
            mods.ctrl || mods.platform,
            mods.shift,
            mods.alt,
            window,
            cx,
        ) {
            if result {
                cx.stop_propagation();
            }
            return;
        }

        // The top-bar help popover closes on Esc before any settings / menu
        // Esc handling below (including closing the settings surface itself).
        if key == "escape" && self.overflow_open {
            self.overflow_open = false;
            cx.stop_propagation();
            cx.notify();
            return;
        }

        // Settings UI owns the keyboard while open unless the profile picker is
        // layered above it; while the picker is open, picker shortcuts (Esc,
        // Enter, Up/Down, Ctrl+Shift+P) must win over settings hotkeys.
        if self.settings_ui.open && !self.profile_picker_open {
            if self.settings_ui.hotkey_capture.is_some() {
                self.handle_hotkey_capture(event, cx);
                cx.stop_propagation();
                return;
            }
            // Anchored select dropdown owns Up/Down/Enter/Esc while open.
            if self.settings_ui.dropdown.is_some() {
                match key.as_str() {
                    "escape" => {
                        self.settings_ui.dropdown = None;
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    "up" if !mods.ctrl && !mods.alt && !mods.shift => {
                        self.move_settings_dropdown_highlight(-1, cx);
                        cx.stop_propagation();
                        return;
                    }
                    "down" if !mods.ctrl && !mods.alt && !mods.shift => {
                        self.move_settings_dropdown_highlight(1, cx);
                        cx.stop_propagation();
                        return;
                    }
                    "enter" if !mods.ctrl && !mods.alt && !mods.shift => {
                        self.confirm_settings_dropdown_highlight(window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    _ => {}
                }
            }
            if key == "escape" {
                self.deactivate_settings(window, cx);
                cx.stop_propagation();
                return;
            }
            if (mods.ctrl || mods.platform) && !mods.shift && !mods.alt && key == "w" {
                self.close_settings(window, cx);
                cx.stop_propagation();
                return;
            }
            // Tab switching shortcuts (Alt/Ctrl+1..9 and bound
            // `surface.switch_*`) still work while settings is open, matching
            // terminal-tab behavior and leaving the settings tab in the strip.
            if let Some(shortcut @ Shortcut::SwitchSurface(_)) =
                resolve_shortcut_with_bindings(&key, mods, ctx, &self.keymap_bindings)
            {
                let handled = self.handle_shortcut(shortcut, window, cx);
                if handled {
                    cx.stop_propagation();
                    cx.notify();
                }
                return;
            }
            return;
        }

        // Tabby selector keyboard: PageUp/PageDown jump 10 rows; Backspace on an
        // empty query converts a convertible selected profile into its free
        // quick-connect input (e.g. `user@host`, `COM3`).
        if self.profile_picker_open
            && (key == "pageup" || key == "pagedown")
            && !mods.ctrl
            && !mods.alt
            && !mods.shift
        {
            let delta = if key == "pageup" { -10 } else { 10 };
            self.picker.move_selection(delta);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.profile_picker_open
            && key == "backspace"
            && self.picker.query.is_empty()
            && !mods.ctrl
            && !mods.alt
        {
            if let Some(free_input) = self
                .picker
                .selected_item()
                .and_then(|item| item.free_input.clone())
            {
                self.picker.set_query(free_input.clone());
                self.refresh_quick_picker_items();
                if let Some(input) = self.picker_input.clone() {
                    input.update(cx, |state, cx| state.set_value(free_input, window, cx));
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        // Escape closes open transient menus / the bottom-bar menu first.
        if key == "escape" && self.bottom_menu_open && !self.profile_picker_open {
            self.bottom_menu_open = false;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if key == "escape" && self.term_menu.is_some() && !self.profile_picker_open {
            self.term_menu = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // Esc while the bottom command input is focused hides the bar (persisted);
        // Ctrl+L re-opens it and focuses the input.
        if key == "escape"
            && !self.profile_picker_open
            && self.command_input_focused(window, cx)
            && self.bottom_bar_visible()
        {
            self.hide_bottom_bar_from_input(window, cx);
            cx.stop_propagation();
            return;
        }
        // Shift+PageUp/PageDown scroll the local scrollback while the terminal is focused.
        if !self.profile_picker_open
            && ctx.terminal_focused
            && mods.shift
            && !mods.ctrl
            && !mods.alt
            && (key == "pageup" || key == "pagedown")
        {
            let delta = if key == "pageup" { 10 } else { -10 };
            self.scroll_active_terminal(delta, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // Enter in the terminal search box jumps to the next/previous hit.
        if !self.profile_picker_open
            && self.term_search.open
            && self.term_search_focused(window, cx)
            && !mods.ctrl
            && !mods.alt
        {
            if key == "enter" && !mods.shift {
                self.term_search_next(cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if key == "enter" && mods.shift {
                self.term_search_prev(cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }

        let Some(shortcut) = resolve_shortcut_with_bindings(&key, mods, ctx, &self.keymap_bindings) else {
            return;
        };
        let handled = self.handle_shortcut(shortcut, window, cx);
        if handled {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn handle_shortcut(
        &mut self,
        shortcut: Shortcut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match shortcut {
            Shortcut::ProfilePicker => {
                if self.profile_picker_open {
                    self.close_profile_picker(window, cx);
                } else {
                    self.open_profile_picker(window, cx);
                }
            }
            Shortcut::NewLocalTerminal => {
                self.open_default_terminal(window, cx);
            }
            Shortcut::CloseSurface => {
                if self.profile_picker_open {
                    self.close_profile_picker(window, cx);
                } else {
                    self.close_active_surface(window, cx);
                }
            }
            Shortcut::SwitchSurface(index) => self.switch_surface(index, window, cx),
            Shortcut::FocusCommand => {
                if self.focus_mode {
                    self.focus_mode = false;
                }
                let Some(active_id) = self.active_session_id() else {
                    return false;
                };
                let already_visible = self
                    .sessions
                    .get(&active_id)
                    .map(|session| session.bottom_bar_visible)
                    .unwrap_or(false);
                if !already_visible {
                    let visible = self.quick_commands_store.toggle_visible(&active_id);
                    if let Some(session) = self.sessions.get_mut(&active_id) {
                        session.bottom_bar_visible = visible;
                    }
                }
                self.bottom_menu_open = false;
                self.sync_command_rows(cx);
                self.focus_command_input(window, cx);
            }
            Shortcut::SendAllSplits => {
                if self.command_input_focused(window, cx) {
                    self.send_command(true, window, cx);
                } else {
                    return false;
                }
            }
            Shortcut::ToggleFocusMode => {
                self.focus_mode = !self.focus_mode;
            }
            Shortcut::ToggleTerminalSearch => self.open_terminal_search(window, cx),
            Shortcut::CopySelection => {
                // Always consume the shortcut (even with no selection / empty
                // clipboard) so the modified key never leaks into the terminal.
                let _ = self.copy_terminal_selection(cx);
            }
            Shortcut::PasteSelection => self.paste_clipboard(cx),
            Shortcut::Retry => {}
            Shortcut::Cancel => {
                if self.profile_picker_open {
                    self.close_profile_picker(window, cx);
                } else if self.term_search.open {
                    self.close_terminal_search(window, cx);
                } else {
                    return false;
                }
            }
            Shortcut::PickNext => self.picker.move_selection(1),
            Shortcut::PickPrevious => self.picker.move_selection(-1),
            Shortcut::Confirm => {
                self.confirm_picker_selection(window, cx);
            }
            Shortcut::SaveQuickCommand => {
                if self.command_input_focused(window, cx) {
                    self.save_draft_as_quick_command(window, cx);
                } else {
                    return false;
                }
            }
            Shortcut::CommandHistoryPrevious => {
                self.command_history_prev(window, cx);
            }
            Shortcut::CommandHistoryNext => {
                self.command_history_next(window, cx);
            }
        }
        true
    }

    pub(super) fn command_history_prev(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.command_draft(cx);
        if let Some(prev) = self.command_history.previous(&draft) {
            self.set_command_draft(&prev, window, cx);
        }
    }

    pub(super) fn command_history_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(next) = self.command_history.next() {
            self.set_command_draft(&next, window, cx);
        }
    }

    pub(super) fn hide_bottom_bar_from_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.bottom_bar_visible() {
            return;
        }
        if let Some(active_id) = self.active_session_id() {
            let visible = self.quick_commands_store.toggle_visible(&active_id);
            if let Some(session) = self.sessions.get_mut(&active_id) {
                session.bottom_bar_visible = visible;
            }
        }
        self.bottom_menu_open = false;
        self.sync_command_rows(cx);
        self.focus_terminal(window, cx);
        cx.notify();
    }

    pub(super) fn open_profile_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Keep any open settings page (e.g. Connections) mounted underneath the
        // picker; closing the picker returns to the same page.
        self.settings_ui.dropdown = None;
        self.settings_ui.hotkey_capture = None;
        self.rebuild_picker_items();
        self.picker.set_query("");
        self.refresh_quick_picker_items();
        self.picker.open();
        self.profile_picker_open = true;
        self.bottom_menu_open = false;
        if let Some(input) = &self.picker_input {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.focus_picker_input(window, cx);
        cx.notify();
    }

    pub(super) fn close_profile_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker.close();
        self.profile_picker_open = false;
        if self.settings_ui.open {
            self.focus_root(window, cx);
        } else if self.terminal_focus.is_some() {
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }

    pub(super) fn clear_recent_profiles(&mut self) {
        self.recent_profiles.clear();
        self.rebuild_picker_items();
    }

    // ------------------------------------------------------------------
    // Terminal mouse / keyboard / search
    // ------------------------------------------------------------------

    fn cell_for_position(&self, x: f32, y: f32) -> CellPos {
        let geom = &self.term_geometry;
        cell_at(
            x - geom.origin_x,
            y - geom.origin_y,
            geom.cell_width,
            geom.line_height,
            geom.cols.max(1),
            geom.rows.max(1),
        )
    }

    pub(super) fn on_terminal_right_click(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_session_id().is_none() {
            return;
        }
        self.focus_terminal(window, cx);
        match self.terminal_ui.right_click {
            RightClickMode::Off => {
                cx.stop_propagation();
                return;
            }
            RightClickMode::Menu => {
                // Right-click opens the terminal context menu without touching
                // the existing selection (selection copy/paste keeps working).
                self.term_menu = Some(TermContextMenu {
                    x: f32::from(event.position.x),
                    y: f32::from(event.position.y),
                });
                self.bottom_menu_open = false;
                cx.stop_propagation();
                cx.notify();
                return;
            }
            RightClickMode::Paste => {
                self.paste_clipboard(cx);
                cx.stop_propagation();
                return;
            }
            RightClickMode::Clipboard => {
                if self.copy_selection_silent(cx) {
                    cx.stop_propagation();
                    return;
                }
                self.paste_clipboard(cx);
                cx.stop_propagation();
                return;
            }
        }
    }

    /// Middle mouse button on the terminal surface: optional paste.
    pub(super) fn on_terminal_middle_click(
        &mut self,
        _event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.terminal_ui.paste_on_middle_click {
            return;
        }
        if self.active_session_id().is_none() {
            return;
        }
        self.focus_terminal(window, cx);
        self.paste_clipboard(cx);
        cx.stop_propagation();
    }

    pub(super) fn on_terminal_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left {
            return;
        }
        self.focus_terminal(window, cx);
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        let cell = self.cell_for_position(f32::from(event.position.x), f32::from(event.position.y));
        let rows = self
            .sessions
            .get(&session_id)
            .map(|s| s.grid.rows())
            .unwrap_or(24);
        let cell = CellPos::new(cell.row.min(rows.saturating_sub(1)), cell.col);
        if let Some(session) = self.sessions.get_mut(&session_id) {
            session.grid.scroll_to_bottom();
            if event.click_count >= 2 {
                // Double click: select the whole row.
                session.selection = Some(Selection::new(
                    CellPos::new(cell.row, 0),
                    CellPos::new(cell.row, self.term_geometry.cols.saturating_sub(1)),
                ));
                session.selecting = false;
            } else {
                session.selection = Some(Selection::new(cell, cell));
                session.selecting = true;
            }
        }
        self.refresh_term_search_keep_query();
        cx.notify();
    }

    pub(super) fn on_terminal_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.dragging() {
            return;
        }
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        let cell = self.cell_for_position(f32::from(event.position.x), f32::from(event.position.y));
        let mut changed = false;
        if let Some(session) = self.sessions.get_mut(&session_id) {
            if session.selecting {
                if let Some(sel) = session.selection {
                    let rows = session.grid.rows();
                    let cell = CellPos::new(cell.row.min(rows.saturating_sub(1)), cell.col);
                    session.selection = Some(sel.with_head(cell));
                    changed = true;
                }
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub(super) fn on_terminal_mouse_up(
        &mut self,
        _event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        let mut copy_on_select = false;
        if let Some(session) = self.sessions.get_mut(&session_id) {
            session.selecting = false;
            if session.selection.is_some_and(|s| s.is_empty()) {
                session.selection = None;
                cx.notify();
            } else if session.selection.is_some() {
                copy_on_select = true;
            }
        }
        if copy_on_select && self.terminal_ui.copy_on_select {
            self.copy_selection_silent(cx);
        }
    }

    pub(super) fn on_terminal_scroll_wheel(
        &mut self,
        event: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line_height = self.term_geometry.line_height.max(1.0);
        let delta = event.delta.pixel_delta(px(line_height));
        let lines = (f32::from(delta.y) / line_height).round() as isize;
        if lines != 0 {
            self.scroll_active_terminal(lines, cx);
        }
    }

    fn scroll_active_terminal(&mut self, lines: isize, cx: &mut Context<Self>) {
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        let history = self
            .sessions
            .get(&session_id)
            .map(|s| s.grid.history_len())
            .unwrap_or(0);
        if history == 0 {
            return;
        }
        let _offset = self
            .sessions
            .get_mut(&session_id)
            .map(|s| s.grid.scroll_lines(lines))
            .unwrap_or(0);
        self.refresh_term_search_keep_query();
        cx.notify();
    }

    pub(super) fn on_terminal_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // While the in-terminal search box has focus its own input handles keys.
        if self.term_search.open && self.term_search_focused(window, cx) {
            return;
        }
        self.cursor_blink_visible = true;
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            return;
        }
        let ks = &event.keystroke;
        let mods = ModifierState {
            ctrl: ks.modifiers.control,
            alt: ks.modifiers.alt,
            shift: ks.modifiers.shift,
            platform: ks.modifiers.platform,
        };
        let has_ctrl_alt = mods.ctrl || mods.alt || mods.platform;
        // While an IME composition is active, let the platform IME process all
        // plain keys (candidate navigation/selection/commit); never consume
        // them here and never forward raw pinyin keystrokes.
        if self.terminal_ime.is_composing() && !has_ctrl_alt {
            return;
        }
        // Multi-character key_char (IME commit / composed text) is pasted as-is.
        if let Some(text) = ks.key_char.as_deref() {
            if text.chars().count() > 1 && !has_ctrl_alt {
                let bytes = encode_paste(text, false);
                if self.terminal_ui.scroll_on_input {
                    if let Some(session) = self.sessions.get_mut(&session_id) {
                        session.grid.scroll_to_bottom();
                    }
                }
                let rid = self.ipc.session_input(&session_id, Target::Active, &bytes);
                self.track(rid, Pending::SessionInput { session_id });
                cx.stop_propagation();
                return;
            }
        }
        // Printable single characters are produced by the platform text-input
        // path (TranslateMessage -> WM_CHAR -> replace_text_in_range). Leaving
        // propagation untouched lets IME composition/commit own the text and
        // avoids forwarding raw keys twice (garbled output).
        if is_text_input_key(&ks.key, mods.ctrl, mods.alt, mods.platform) {
            return;
        }
        // Named / modified keys (Enter, Tab, Backspace, arrows, Ctrl+C, ...).
        let Some(key_event) = map_keystroke(&ks.key, ks.key_char.as_deref(), mods) else {
            return;
        };
        let bytes = self.encode_key(key_event);
        if bytes.is_empty() {
            return;
        }
        if self.terminal_ui.scroll_on_input {
            if let Some(session) = self.sessions.get_mut(&session_id) {
                session.grid.scroll_to_bottom();
            }
        }
        let rid = self.ipc.session_input(&session_id, Target::Active, &bytes);
        self.track(rid, Pending::SessionInput { session_id });
        cx.stop_propagation();
    }

    pub(super) fn copy_terminal_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session_id) = self.active_session_id() else {
            return false;
        };
        let Some(session) = self.sessions.get(&session_id) else {
            return false;
        };
        let Some(selection) = session.selection.filter(|s| !s.is_empty()) else {
            self.notice_info(t("notices.copy_no_selection"), cx);
            return false;
        };
        let frame = session.grid.frame();
        let text = selected_text(&frame, &selection);
        if text.is_empty() {
            self.notice_info(t("notices.copy_empty"), cx);
            return false;
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        true
    }

    pub(super) fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            self.notice_info(t("notices.clipboard_empty"), cx);
            return;
        };
        let Some(text) = item.text() else {
            self.notice_info(t("notices.clipboard_no_text"), cx);
            return;
        };
        if text.is_empty() {
            return;
        }
        let Some(session_id) = self.active_session_id() else {
            self.notice_warning(t("notices.no_active_session_paste"), cx);
            return;
        };
        if self
            .sessions
            .get(&session_id)
            .is_some_and(|session| session.pending_open)
        {
            return;
        }
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_paste"), cx);
            return;
        }
        if self.terminal_ui.scroll_on_input {
            if let Some(session) = self.sessions.get_mut(&session_id) {
                session.grid.scroll_to_bottom();
            }
        }
        let bytes = encode_paste(&text, false);
        let rid = self.ipc.session_input(&session_id, Target::Active, &bytes);
        self.track(rid, Pending::SessionInput { session_id });
    }

    pub(super) fn open_terminal_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = self.active_session_id().and_then(|id| self.sessions.get_mut(&id)) {
            session.grid.scroll_to_bottom();
        }
        self.term_search.open();
        if let Some(input) = &self.term_search_entity {
            let query = self.term_search.query.clone();
            input.update(cx, |state, cx| state.set_value(query, window, cx));
        }
        self.term_search_focus_after_open(window, cx);
        self.refresh_term_search_keep_query();
        cx.notify();
    }

    fn term_search_focus_after_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_term_search(window, cx);
    }

    pub(super) fn close_terminal_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.term_search.close();
        self.focus_terminal(window, cx);
        cx.notify();
    }

    fn refresh_term_search(&mut self, query: &str) {
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        let Some(session) = self.sessions.get(&session_id) else {
            return;
        };
        let frame = session.grid.frame();
        self.term_search.set_query(&frame, query);
        self.jump_to_current_match();
    }

    fn refresh_term_search_keep_query(&mut self) {
        if self.term_search.query.is_empty() {
            self.term_search.matches.clear();
            self.term_search.current = None;
            return;
        }
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        let Some(session) = self.sessions.get(&session_id) else {
            return;
        };
        let frame = session.grid.frame();
        self.term_search.refresh(&frame);
        self.jump_to_current_match();
    }

    fn jump_to_current_match(&mut self) {
        let Some(m) = self.term_search.current_match() else {
            return;
        };
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        if let Some(session) = self.sessions.get_mut(&session_id) {
            session.selection = None;
            // Bring the hit's row into view if the local scrollback is active.
            let _ = m;
        }
    }

    fn term_search_next(&mut self, cx: &mut Context<Self>) {
        if self.term_search.next().is_some() {
            self.jump_to_current_match();
        }
        cx.notify();
    }

    fn term_search_prev(&mut self, cx: &mut Context<Self>) {
        if self.term_search.previous().is_some() {
            self.jump_to_current_match();
        }
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Core commands
    // ------------------------------------------------------------------

    fn command_draft(&self, cx: &App) -> String {
        self.command_input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .or_else(|| Some(self.quick_bar.draft.clone()))
            .unwrap_or_default()
    }

    fn set_command_draft(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.command_input {
            input.update(cx, |state, cx| state.set_value(text, window, cx));
        }
        self.quick_bar.draft = text.to_string();
        cx.notify();
    }

    fn send_command(&mut self, force_all_splits: bool, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.command_draft(cx);
        self.quick_bar.draft = draft.clone();
        if draft.trim().is_empty() {
            return;
        }
        let text = draft.clone();
        if text.trim().is_empty() {
            return;
        }
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_send"), cx);
            cx.notify();
            return;
        }
        let Some(active_id) = self.active_session_id() else {
            self.notice_warning(t("notices.no_active_session_open_profile"), cx);
            cx.notify();
            return;
        };
        if self
            .sessions
            .get(&active_id)
            .is_some_and(|session| session.pending_open)
        {
            return;
        }
        let target = resolve_target(force_all_splits, self.quick_bar.target.as_ref());
        let sent_draft = draft.clone();
        let bytes = encode_command_input(&text);
        let rid = self.ipc.session_input(&active_id, target, &bytes);
        self.track(rid, Pending::SessionInput { session_id: active_id });
        self.command_history.record(&sent_draft);
        if let Some(input) = &self.command_input {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.quick_bar.take_draft();
        self.applied_chip = None;
        cx.notify();
    }

    pub(super) fn display_quick_chips(&self) -> Vec<dotterm_ui_kit::QuickChip> {
        let profile_id = self
            .active_profile_id()
            .or_else(|| self.profiles.selected.clone())
            .unwrap_or_default();
        let commands = if self.profile_is_bindable_session(&profile_id) {
            let profile_group = self
                .profile_meta
                .get(&profile_id)
                .and_then(|meta| meta.group.clone());
            self.quick_commands_store
                .resolve_commands_for(&profile_id, profile_group.as_deref())
        } else {
            self.quick_commands_store.quick_commands()
        };
        commands
            .into_iter()
            .map(|item| {
                let label = item.name.clone().unwrap_or_else(|| item.id.clone());
                let needs_args = item.command.contains("${");
                dotterm_ui_kit::QuickChip {
                    id: item.id,
                    label,
                    template: item.command,
                    needs_args,
                    confirm: false,
                    target: None,
                }
            })
            .collect()
    }

    fn quick_profile_id(&self) -> Option<String> {
        self.active_profile_id().or_else(|| self.profiles.selected.clone())
    }

    /// Command group that the bottom command dock is currently showing for the
    /// active session (explicit session binding -> profile group -> default).
    fn quick_dialog_group_for_profile(&self, profile_id: &str) -> String {
        let file = self.quick_commands_store.quick_commands_file();
        if profile_id.is_empty() || !self.profile_is_bindable_session(profile_id) {
            return file.default_group.clone();
        }
        let profile_group = self
            .profile_meta
            .get(profile_id)
            .and_then(|meta| meta.group.clone());
        file.resolve_group_for(profile_id, profile_group.as_deref())
            .map(|group| group.id.clone())
            .unwrap_or(file.default_group)
    }

    /// Open the shared quick-command dialog from the Settings -> Quick commands
    /// page for a specific command group (same window as the bottom dock).
    pub(super) fn open_settings_quick_command_dialog(
        &mut self,
        group_id: &str,
        edit_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = edit_id.and_then(|id| {
            self.quick_commands_store
                .quick_commands_file()
                .groups
                .into_iter()
                .find(|g| g.id == group_id)
                .and_then(|g| g.commands.into_iter().find(|c| c.id == id))
        });
        let (edit_id, name, command) = match existing {
            Some(c) => (
                Some(c.id),
                c.name.unwrap_or_default(),
                c.command,
            ),
            None => (None, String::new(), String::new()),
        };
        self.open_quick_dialog(
            window,
            cx,
            QuickCommandDialog {
                origin: QuickDialogOrigin::Settings,
                group_id: group_id.to_string(),
                edit_id,
                name,
                command,
                error: None,
                busy: false,
            },
        );
    }

    pub(super) fn save_draft_as_quick_command(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_quick_add_dialog(window, cx);
    }

    pub(super) fn open_quick_add_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = self.command_draft(cx);
        let name: String = if draft.trim().is_empty() {
            String::new()
        } else {
            draft
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(24)
                .collect::<String>()
                .trim()
                .to_string()
        };
        let profile_id = self.quick_profile_id().unwrap_or_default();
        let group_id = self.quick_dialog_group_for_profile(&profile_id);
        self.open_quick_dialog(
            window,
            cx,
            QuickCommandDialog {
                origin: QuickDialogOrigin::Bottom,
                group_id,
                edit_id: None,
                name,
                command: draft,
                error: None,
                busy: false,
            },
        );
    }

    pub(super) fn open_quick_edit_dialog(
        &mut self,
        chip_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(chip) = self.display_quick_chips().into_iter().find(|c| c.id == chip_id) else {
            return;
        };
        let edit_id = if chip.id.starts_with("builtin:") {
            None
        } else {
            Some(chip.id.clone())
        };
        let profile_id = self.quick_profile_id().unwrap_or_default();
        let group_id = self.quick_dialog_group_for_profile(&profile_id);
        self.open_quick_dialog(
            window,
            cx,
            QuickCommandDialog {
                origin: QuickDialogOrigin::Bottom,
                group_id,
                edit_id,
                name: chip.label,
                command: chip.template,
                error: None,
                busy: false,
            },
        );
    }

    pub(super) fn open_quick_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        dialog: QuickCommandDialog,
    ) {
        if let Some(input) = &self.quick_name_input {
            input.update(cx, |state, cx| state.set_value(dialog.name.clone(), window, cx));
        }
        if let Some(input) = &self.quick_command_input {
            input.update(cx, |state, cx| state.set_value(dialog.command.clone(), window, cx));
        }
        self.quick_dialog = Some(dialog);
        self.bottom_menu_open = false;
        self.focus_quick_name(window, cx);
        cx.notify();
    }

    pub(super) fn close_quick_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.quick_dialog.take() else {
            return;
        };
        if dialog.origin == QuickDialogOrigin::Settings || self.settings_ui.open {
            self.focus_root(window, cx);
        } else if self.bottom_bar_visible() {
            self.focus_command_input(window, cx);
        } else {
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }

    fn submit_quick_dialog(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.quick_dialog.clone() else {
            return;
        };
        if dialog.busy {
            return;
        }
        let name = dialog.name.trim().to_string();
        let command = dialog.command.trim().to_string();
        if name.is_empty() || command.is_empty() {
            if let Some(active) = self.quick_dialog.as_mut() {
                active.error = Some(t("notices.quick_fields_required"));
            }
            cx.notify();
            return;
        }
        // Quick commands live in `<data-root>/state/quick_commands.json` (v2
        // groups). The shared dialog edits the group it was opened for.
        let mut file = self.quick_commands_store.quick_commands_file();
        let target_group = if file.groups.iter().any(|g| g.id == dialog.group_id) {
            dialog.group_id.clone()
        } else {
            file.default_group.clone()
        };
        let Some(group) = file.groups.iter_mut().find(|g| g.id == target_group) else {
            let msg = t("notices.quick_not_editable");
            if let Some(active) = self.quick_dialog.as_mut() {
                active.busy = false;
                active.error = Some(msg.clone());
            }
            self.notice_warning(msg, cx);
            cx.notify();
            return;
        };
        let existing_ids: Vec<String> = group.commands.iter().map(|c| c.id.clone()).collect();
        let command_id = match &dialog.edit_id {
            Some(id) => {
                let Some(existing) = group.commands.iter_mut().find(|item| &item.id == id) else {
                    let msg = t("notices.quick_not_editable");
                    if let Some(active) = self.quick_dialog.as_mut() {
                        active.busy = false;
                        active.error = Some(msg.clone());
                    }
                    self.notice_warning(msg, cx);
                    cx.notify();
                    return;
                };
                existing.name = Some(name);
                existing.command = command;
                id.clone()
            }
            None => {
                let id = unique_id_from_name(&name, "cmd", |candidate| {
                    existing_ids.iter().any(|existing| existing == candidate)
                });
                group.commands.push(dotterm_protocol::PluginQuickCommandItem {
                    id: id.clone(),
                    name: Some(name),
                    command,
                    description: None,
                });
                id
            }
        };
        if let Some(active) = self.quick_dialog.as_mut() {
            active.busy = true;
            active.error = None;
        }
        match self.quick_commands_store.save_quick_commands_file(&file) {
            Ok(()) => {
                let origin = dialog.origin;
                self.quick_dialog = None;
                self.applied_chip = None;
                self.quick_bar.set_chips(Vec::new());
                self.pending_focus = Some(if origin == QuickDialogOrigin::Settings
                    || self.settings_ui.open
                {
                    FocusTarget::Root
                } else if self.bottom_bar_visible() {
                    FocusTarget::Command
                } else {
                    FocusTarget::Terminal
                });
                if origin == QuickDialogOrigin::Settings {
                    self.notice_success(t("settings.quick_commands.saved"), cx);
                } else {
                    self.notice_success(
                        t_args(
                            "notices.saved_quick_command",
                            &[("command", command_id.to_string())],
                        ),
                        cx,
                    );
                }
            }
            Err(msg) => {
                let text = if dialog.origin == QuickDialogOrigin::Settings {
                    t_args("settings.quick_commands.save_failed", &[("message", msg)])
                } else {
                    t_args("notices.save_quick_failed", &[("message", msg)])
                };
                if let Some(active) = self.quick_dialog.as_mut() {
                    active.busy = false;
                    active.error = Some(text.clone());
                }
                self.notice_error(text, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn open_session_for_profile(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        self.open_session_for_profile_inner(profile_id, true, cx);
    }

    fn profile_connection_type(&self, profile_id: &str) -> ConnectionType {
        let kind = self
            .profile_meta
            .get(profile_id)
            .and_then(|m| m.connection_type.as_deref())
            .or_else(|| {
                self.connection_info
                    .get(profile_id)
                    .and_then(|c| c.kind)
                    .map(|k| k.as_str())
            });
        match kind {
            Some("ssh") => ConnectionType::Ssh,
            Some("wsl") => ConnectionType::Wsl,
            Some("serial") => ConnectionType::Serial,
            Some("telnet") => ConnectionType::Telnet,
            _ => ConnectionType::Local,
        }
    }

    /// Create a new session tab immediately so connecting/errors happen inside
    /// their own tab (Tabby-style) instead of blocking or failing silently.
    fn create_pending_session_tab(&mut self, profile_id: &str) -> String {
        self.next_pending_session_id = self.next_pending_session_id.wrapping_add(1);
        let placeholder_id = format!("pending-{}", self.next_pending_session_id);
        let name = self.profile_display_name(profile_id);
        let connection_type = self.profile_connection_type(profile_id);
        let info = SessionInfo {
            id: placeholder_id.clone(),
            profile_id: profile_id.to_string(),
            state: SessionState::Starting,
            connection_type,
            profile_revision: 0,
            recording: false,
        };
        let view = SessionView {
            info: info.clone(),
            name: name.clone(),
            title: None,
            grid: TerminalGrid::new(80, 24),
            has_snapshot: false,
            subscribed: false,
            snapshot_in_flight: false,
            history_loaded: false,
            history_in_flight: false,
            sent_size: None,
            selection: None,
            selecting: false,
            last_error: None,
            bottom_bar_visible: false,
            cleared_on_connect: false,
            session_end_handled: false,
            pending_open: true,
            shape_cache: Rc::new(RefCell::new(
                crate::terminal_element::TerminalShapeCache::default(),
            )),
            shape_generation: 0,
        };
        self.sessions.insert(placeholder_id.clone(), view);
        self.tab_bar.tabs.push(TabItem::new(
            placeholder_id.clone(),
            name,
            SessionState::Starting,
            connection_type,
        ));
        self.tab_bar.active_index = Some(self.tab_bar.tabs.len().saturating_sub(1));
        self.overflow_open = false;
        placeholder_id
    }

    fn open_session_for_profile_inner(
        &mut self,
        profile_id: &str,
        _announce: bool,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.failed_open = Some((profile_id.to_string(), t("notices.core_offline_open")));
            self.notice_error(t("notices.core_offline_open"), cx);
            cx.notify();
            return;
        }
        // Repeated clicks while the same connection attempt is in flight just
        // focus its existing placeholder tab instead of queueing another open.
        if let Some(existing) = self.sessions.iter().find_map(|(id, session)| {
            (session.pending_open
                && session.info.profile_id == profile_id
                && matches!(session.info.state, SessionState::Starting))
            .then(|| id.clone())
        }) {
            if let Some(index) = self
                .tab_bar
                .tabs
                .iter()
                .position(|tab| tab.session_id == existing)
            {
                self.tab_bar.active_index = Some(index);
            }
            self.overflow_open = false;
            self.profile_picker_open = false;
            self.settings_ui.open = false;
            self.settings_ui.dropdown = None;
            self.settings_ui.hotkey_capture = None;
            self.term_menu = None;
            cx.notify();
            return;
        }
        self.failed_open = None;
        let placeholder_id = self.create_pending_session_tab(profile_id);
        // Opening a connection always switches to the new session tab first.
        self.settings_ui.open = false;
        self.settings_ui.dropdown = None;
        self.settings_ui.hotkey_capture = None;
        self.profile_picker_open = false;
        self.term_menu = None;
        self.bottom_menu_open = false;
        self.pending_focus = Some(FocusTarget::Terminal);
        let rid = self.ipc.session_open(profile_id);
        self.track(
            rid,
            Pending::SessionOpen {
                profile_id: profile_id.to_string(),
                placeholder_id,
            },
        );
        self.refresh_theme(cx);
        cx.notify();
    }

    /// Retry a failed placeholder tab in place (keeps the same tab).
    pub(super) fn retry_pending_session(&mut self, placeholder_id: &str, cx: &mut Context<Self>) {
        let Some(profile_id) = self
            .sessions
            .get(placeholder_id)
            .filter(|s| s.pending_open)
            .map(|s| s.info.profile_id.clone())
        else {
            return;
        };
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_open"), cx);
            return;
        }
        if self.pending.values().any(|pending| {
            matches!(pending, Pending::SessionOpen { placeholder_id: id, .. } if id == placeholder_id)
        }) {
            return;
        }
        if let Some(session) = self.sessions.get_mut(placeholder_id) {
            session.info.state = SessionState::Starting;
            session.last_error = None;
            session.subscribed = false;
            session.snapshot_in_flight = false;
        }
        if let Some(tab) = self
            .tab_bar
            .tabs
            .iter_mut()
            .find(|tab| tab.session_id == placeholder_id)
        {
            tab.state = SessionState::Starting;
        }
        self.failed_open = None;
        let rid = self.ipc.session_open(&profile_id);
        self.track(
            rid,
            Pending::SessionOpen {
                profile_id,
                placeholder_id: placeholder_id.to_string(),
            },
        );
        self.refresh_theme(cx);
        cx.notify();
    }

    fn mark_pending_session_failed(&mut self, placeholder_id: &str, message: &str) -> bool {
        let Some(session) = self.sessions.get_mut(placeholder_id) else {
            return false;
        };
        if !session.pending_open {
            return false;
        }
        session.info.state = SessionState::Failed;
        session.last_error = Some(message.to_string());
        session.subscribed = false;
        session.snapshot_in_flight = false;
        if let Some(tab) = self
            .tab_bar
            .tabs
            .iter_mut()
            .find(|tab| tab.session_id == placeholder_id)
        {
            tab.state = SessionState::Failed;
        }
        if self.stats_session.as_deref() == Some(placeholder_id) {
            self.stats_session = None;
            self.stats_last_poll = None;
            self.stats_in_flight = false;
        }
        true
    }

    /// Mark a placeholder tab as failed and show the error inside that tab.
    pub(super) fn fail_pending_session(
        &mut self,
        placeholder_id: &str,
        profile_id: &str,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        if !placeholder_id.is_empty() {
            if let Some(session) = self.sessions.get_mut(placeholder_id) {
                if session.pending_open {
                    session.info.state = SessionState::Failed;
                    session.last_error = Some(message.to_string());
                    session.subscribed = false;
                    session.snapshot_in_flight = false;
                    if let Some(tab) = self
                        .tab_bar
                        .tabs
                        .iter_mut()
                        .find(|tab| tab.session_id == placeholder_id)
                    {
                        tab.state = SessionState::Failed;
                    }
                    if self.stats_session.as_deref() == Some(placeholder_id) {
                        self.stats_session = None;
                        self.stats_last_poll = None;
                        self.stats_in_flight = false;
                    }
                    self.failed_open = None;
                    self.sync_open_profiles(cx);
                    cx.notify();
                    return;
                }
            }
        }
        self.failed_open = Some((profile_id.to_string(), message.to_string()));
        let name = self.profile_display_name(profile_id);
        self.notice_error(
            t_args(
                "notices.open_profile_failed",
                &[("name", name), ("message", message.to_string())],
            ),
            cx,
        );
        cx.notify();
    }

    fn finish_pending_session(
        &mut self,
        placeholder_id: &str,
        info: SessionInfo,
        cx: &mut Context<Self>,
    ) {
        if placeholder_id.is_empty() {
            self.absorb_session(info, true, cx);
            return;
        }
        let had_placeholder = self
            .sessions
            .get(placeholder_id)
            .is_some_and(|session| session.pending_open);
        if !had_placeholder {
            // The user closed the placeholder tab while the request was in
            // flight: discard the newly connected Core session quietly.
            if matches!(self.connection, ConnectionStatus::Online { .. }) {
                let rid = self.ipc.session_close(&info.id);
                self.track(rid, Pending::Ignore);
            }
            return;
        }
        self.sessions.remove(placeholder_id);
        let name = self.profile_display_name(&info.profile_id);
        if let Some(tab) = self
            .tab_bar
            .tabs
            .iter_mut()
            .find(|tab| tab.session_id == placeholder_id)
        {
            tab.session_id = info.id.clone();
            tab.name = name;
            tab.state = info.state.clone();
            tab.connection_type = info.connection_type;
        }
        if self.stats_session.as_deref() == Some(placeholder_id) {
            self.stats_session = Some(info.id.clone());
            self.stats_last_poll = None;
            self.stats_in_flight = false;
        }
        self.absorb_session(info, true, cx);
    }

    /// Shell integration: open a local terminal in `directory` via Core (Core
    /// picks the local shell profile and falls back from non-local defaults).
    pub(super) fn open_terminal_in_directory(
        &mut self,
        directory: String,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.pending_open_directories.push_back(directory);
            return;
        }
        self.failed_open = None;
        self.pending_focus = Some(FocusTarget::Terminal);
        let rid = self.ipc.session_open_directory(&directory);
        self.track(rid, Pending::SessionOpenDirectory { directory });
        cx.notify();
    }

    fn on_open_directory_request(&mut self, directory: String, cx: &mut Context<Self>) {
        if let Some(handle) = self.window_handle {
            let _ = cx.update_window(handle, |_, window, _| window.activate_window());
        }
        self.open_terminal_in_directory(directory, cx);
    }

    /// Toggle Windows Explorer Shell integration (per-user registry entries).
    pub(super) fn set_shell_integration(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let result = if enabled {
            crate::shell_integration::install()
        } else {
            crate::shell_integration::uninstall()
        };
        self.shell_integration_installed = crate::shell_integration::is_installed();
        if let Err(err) = result {
            self.notice_error(
                t_args("notices.shell_integration_failed", &[("message", err)]),
                cx,
            );
        }
        cx.notify();
    }

    pub(super) fn open_profiles_folder(&mut self, cx: &mut Context<Self>) {
        let dir = dotterm_paths::profiles_dir();
        if let Err(err) = std::fs::create_dir_all(&dir) {
            self.notice_error(
                t_args("notices.open_folder_failed", &[("message", err.to_string())]),
                cx,
            );
            return;
        }
        if let Err(err) = external_open::open_folder(&dir) {
            self.notice_error(
                t_args("notices.open_folder_failed", &[("message", err)]),
                cx,
            );
        }
    }

    pub(super) fn set_default_profile(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        let already = self.settings.layout.default_profile.as_deref() == Some(profile_id);
        self.settings.layout.default_profile = Some(profile_id.to_string());
        self.mark_settings_dirty();
        self.save_settings_now(cx);
        let name = self.profile_display_name(profile_id);
        if already {
            self.notice_info(
                t_args("notices.default_terminal_named", &[("name", name)]),
                cx,
            );
        } else {
            self.notice_success(
                t_args("notices.set_default_terminal_named", &[("name", name)]),
                cx,
            );
        }
    }

    // ------------------------------------------------------------------
    // Tabs / sessions
    // ------------------------------------------------------------------

    pub(super) fn active_session_id(&self) -> Option<String> {
        self.tab_bar.active_tab().map(|tab| tab.session_id.clone())
    }

    pub(super) fn active_profile_id(&self) -> Option<String> {
        self.active_session_id().and_then(|id| {
            self.sessions.get(&id).map(|session| session.info.profile_id.clone())
        })
    }

    /// Tell Core which session the GUI has focused so CLI/MCP calls using
    /// `target: active` (or no session id) follow the visible tab.
    pub(super) fn sync_core_focus(&mut self) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            return;
        }
        if let Some(active_id) = self.active_session_id() {
            if self
                .sessions
                .get(&active_id)
                .is_some_and(|session| session.pending_open)
            {
                return;
            }
            let rid = self.ipc.session_focus(&active_id);
            self.track(rid, Pending::Ignore);
        }
    }

    /// Whether the bottom command dock is visible for the active session: it
    /// is hidden by default and each session keeps its own toggle state
    /// (follows the session when switching tabs). Also hidden in focus mode.
    pub(super) fn bottom_bar_visible(&self) -> bool {
        !self.focus_mode
            && self
                .active_session_id()
                .and_then(|id| self.sessions.get(&id))
                .map(|session| session.bottom_bar_visible)
                .unwrap_or(false)
    }

    /// Total vertical space occupied by the docked bottom command bar. Zero
    /// when the command bar is hidden.
    pub(super) fn bottom_bar_outer_height(&self) -> f32 {
        if self.bottom_bar_visible() {
            self.settings.layout.bottom_bar_height as f32 * self.ui_scale_factor()
        } else {
            0.0
        }
    }

    /// Overall UI scale (`app.ui_scale`, default 1.15). Layout/chrome sizes are
    /// expressed in rems relative to the 13px baseline or multiplied by this
    /// factor; the UI font size (`app.font.ui_size`) is decoupled and only
    /// scales text through [`util::Palette::text`].
    pub(super) fn ui_scale_factor(&self) -> f32 {
        self.ui_scale.clamp(1.0, 1.5)
    }

    /// Text-only scale: `(ui_size / 13) * app.ui_scale`. Passed into
    /// [`util::Palette`] so `p.text(base_px)` scales UI text and line height without
    /// changing any rem layout size.
    pub(super) fn ui_text_scale(&self) -> f32 {
        (self.settings.ui_size.clamp(8.0, 20.0) / 13.0) * self.ui_scale.clamp(1.0, 1.5)
    }

    /// Theme palette carrying the current UI text scale.
    pub(super) fn palette(&self) -> util::Palette {
        let mut palette = util::Palette::from_theme(&self.theme);
        palette.text_scale = self.ui_text_scale();
        palette
    }

    /// Scaled top bar height (used for layout math and overlay anchoring).
    pub(super) fn top_bar_height(&self) -> f32 {
        TOP_BAR_HEIGHT * self.ui_scale_factor()
    }

    /// tmux-style session status bar below the dock (main column bottom). Stays
    /// visible when the bottom command bar is hidden.
    pub(super) fn status_bar_visible(&self) -> bool {
        !self.focus_mode && self.active_session_id().is_some()
    }

    pub(super) fn status_bar_height(&self) -> f32 {
        if self.status_bar_visible() {
            layout::STATUS_BAR_HEIGHT as f32 * self.ui_scale_factor()
        } else {
            0.0
        }
    }

    pub(super) fn bottom_chrome_height(&self) -> f32 {
        self.bottom_bar_outer_height() + self.status_bar_height()
    }

    /// Drive periodic status-bar stats polling even when the window is idle
    /// (render notifications alone would stop once the last delta is drawn).
    fn ensure_stats_timer(&mut self, cx: &mut Context<Self>) {
        if self.stats_timer_started {
            return;
        }
        self.stats_timer_started = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(900))
                    .await;
                let alive = this
                    .update(cx, |app, cx| {
                        app.poll_active_session_stats();
                        cx.notify();
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    /// Poll the active session's I/O/control counters about once per second
    /// so the status bar can show up/down rates and cumulative/OOB stats.
    pub(super) fn poll_active_session_stats(&mut self) {
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        if self
            .sessions
            .get(&session_id)
            .is_some_and(|session| session.pending_open)
        {
            return;
        }
        if self.stats_session.as_deref() != Some(session_id.as_str()) {
            self.stats_session = Some(session_id.clone());
            self.stats_last_poll = None;
            self.stats_in_flight = false;
        }
        if self.stats_in_flight
            || !matches!(self.connection, ConnectionStatus::Online { .. })
            || !self.sessions.contains_key(&session_id)
        {
            return;
        }
        let now = Instant::now();
        if self
            .stats_last_poll
            .is_some_and(|last| now.duration_since(last) < Duration::from_millis(800))
        {
            return;
        }
        self.stats_last_poll = Some(now);
        self.stats_in_flight = true;
        let rid = self.ipc.session_stats(&session_id);
        self.track(rid, Pending::SessionStats { session_id });
    }

    /// Request an in-place reconnect (same session id/tab/history).
    pub(super) fn reconnect_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_reconnect"), cx);
            return;
        }
        let Some(session) = self.sessions.get(session_id) else {
            return;
        };
        if session.pending_open {
            self.retry_pending_session(session_id, cx);
            return;
        }
        let rid = self.ipc.session_reconnect(session_id);
        self.track(rid, Pending::SessionReconnect { session_id: session_id.to_string() });
        cx.notify();
    }

    /// Toggle live session-log recording for a session through Core's native
    /// `session.logging` RPC (executed by Core with the GUI connection's fixed
    /// `source=gui`; the GUI never writes log files directly).
    pub(super) fn toggle_session_logging(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_logging"), cx);
            cx.notify();
            return;
        }
        let Some(session) = self.sessions.get(session_id) else {
            return;
        };
        if session.pending_open {
            return;
        }
        let next = !session.info.recording;
        let rid = self.ipc.session_logging(session_id, Some(next));
        self.track(
            rid,
            Pending::LoggingToggle {
                session_id: session_id.to_string(),
            },
        );
        cx.notify();
    }

    fn apply_session_update(&mut self, session: SessionInfo, cx: &mut Context<Self>) {
        let id = session.id.clone();
        if let Some(view) = self.sessions.get_mut(&id) {
            view.info = session.clone();
            if !matches!(session.state, SessionState::Failed) {
                view.last_error = None;
            }
        }
        self.tab_bar.set_state(&id, session.state.clone());
        self.refresh_theme(cx);
    }

    pub(super) fn profile_display_name(&self, profile_id: &str) -> String {
        self.profile_summaries
            .iter()
            .find(|p| p.id == profile_id)
            .map(|p| p.name.clone())
            .or_else(|| self.profile_meta.get(profile_id).and_then(|m| m.name.clone()))
            .unwrap_or_else(|| profile_id.to_string())
    }

    pub(super) fn on_tab_click(&mut self, session_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.profile_picker_open = false;
        self.settings_ui.open = false;
        self.settings_ui.dropdown = None;
        self.settings_ui.hotkey_capture = None;
        self.overflow_open = false;
        self.term_menu = None;
        if self.tab_bar.activate(&session_id) {
            let mut connected_profile = None;
            if let Some((profile_id, pending_open)) = self
                .sessions
                .get(&session_id)
                .map(|session| (session.info.profile_id.clone(), session.pending_open))
            {
                self.apply_meta_for_profile(&profile_id);
                if !pending_open {
                    connected_profile = Some(profile_id);
                }
            }
            if let Some(profile_id) = connected_profile {
                self.push_recent(&profile_id);
            }
            self.refresh_term_search_keep_query();
            self.focus_terminal(window, cx);
            self.refresh_theme(cx);
            self.sync_core_focus();
            cx.notify();
        }
    }

    pub(super) fn close_session(&mut self, session_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let pending_open = self
            .sessions
            .get(session_id)
            .is_some_and(|session| session.pending_open);
        self.sessions.remove(session_id);
        self.tab_bar.close(session_id);
        if !pending_open && matches!(self.connection, ConnectionStatus::Online { .. }) {
            let rid = self.ipc.session_close(session_id);
            self.track(rid, Pending::SessionClose { session_id: session_id.to_string() });
        }
        if self.tab_bar.active_index.is_none() {
            self.pending_focus = Some(FocusTarget::Terminal);
        }
        self.focus_terminal(window, cx);
        self.refresh_theme(cx);
        self.sync_core_focus();
        self.sync_open_profiles(cx);
        cx.notify();
    }

    fn close_active_surface(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active_session_id() {
            self.close_session(&id, window, cx);
        }
    }

    fn switch_surface(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let session_ids: Vec<String> = self.tab_bar.tabs.iter().map(|t| t.session_id.clone()).collect();
        if let Some(id) = session_ids.get(index) {
            if self.tab_bar.activate(id) {
                self.profile_picker_open = false;
                self.settings_ui.open = false;
                self.settings_ui.dropdown = None;
                self.settings_ui.hotkey_capture = None;
                self.settings_ui.hotkey_capture_error = None;
                self.overflow_open = false;
                self.term_menu = None;
                if let Some(profile_id) = self.sessions.get(id).map(|s| s.info.profile_id.clone()) {
                    self.apply_meta_for_profile(&profile_id);
                }
                self.focus_terminal(window, cx);
                self.refresh_theme(cx);
                self.sync_core_focus();
            }
        }
        cx.notify();
    }

    fn absorb_session(&mut self, info: SessionInfo, activate: bool, cx: &mut Context<Self>) {
        let id = info.id.clone();
        let profile_id = info.profile_id.clone();
        let name = self.profile_display_name(&profile_id);
        if let Some(session) = self.sessions.get_mut(&id) {
            session.info = info.clone();
            session.name = name.clone();
        } else {
            let grid = TerminalGrid::new(80, 24);
            let session = SessionView {
                info: info.clone(),
                name: name.clone(),
                title: None,
                grid,
                has_snapshot: false,
                subscribed: false,
                snapshot_in_flight: false,
                history_loaded: false,
                history_in_flight: false,
                sent_size: None,
                selection: None,
                selecting: false,
                last_error: None,
                bottom_bar_visible: false,
                cleared_on_connect: false,
                session_end_handled: false,
                pending_open: false,
                shape_cache: Rc::new(RefCell::new(
                    crate::terminal_element::TerminalShapeCache::default(),
                )),
                shape_generation: 0,
            };
            self.sessions.insert(id.clone(), session);
        }
        if let Some(tab) = self.tab_bar.tabs.iter_mut().find(|t| t.session_id == id) {
            tab.state = info.state.clone();
            tab.connection_type = info.connection_type;
            if let Some(session) = self.sessions.get(&id) {
                tab.name = session.title.clone().unwrap_or_else(|| name.clone());
            }
        } else {
            let tab_name = self
                .sessions
                .get(&id)
                .and_then(|s| s.title.clone())
                .unwrap_or_else(|| name.clone());
            self.tab_bar.tabs.push(TabItem::new(
                id.clone(),
                tab_name,
                info.state.clone(),
                info.connection_type,
            ));
            if self.tab_bar.active_index.is_none() {
                self.tab_bar.active_index = Some(self.tab_bar.tabs.len() - 1);
            }
        }
        if activate {
            self.tab_bar.activate(&id);
            self.overflow_open = false;
        }
        let need_subscribe = self.sessions.get(&id).map(|s| !s.subscribed).unwrap_or(false);
        if need_subscribe {
            let last_seq = self.sessions.get(&id).map(|s| s.grid.seq()).unwrap_or(0);
            if let Some(session) = self.sessions.get_mut(&id) {
                session.subscribed = true;
            }
            let rid = self.ipc.session_subscribe(&id, last_seq);
            self.track(rid, Pending::SessionSubscribe { session_id: id.clone() });
        }
        if activate {
            self.apply_meta_for_profile(&profile_id);
            self.push_recent(&profile_id);
            self.refresh_theme(cx);
            self.sync_core_focus();
        }
        self.sync_open_profiles(cx);
    }

    fn sync_sessions(&mut self, list: Vec<SessionInfo>, cx: &mut Context<Self>) {
        let listed: HashSet<String> = list.iter().map(|info| info.id.clone()).collect();
        for info in list {
            self.absorb_session(info, false, cx);
        }
        let has_pending_open = self.pending.values().any(|p| matches!(p, Pending::SessionOpen { .. }));
        if !self.sessions_synced && !has_pending_open {
            let stale: Vec<String> = self
                .sessions
                .iter()
                .filter(|(id, session)| !listed.contains(*id) && !session.pending_open)
                .map(|(id, _)| id.clone())
                .collect();
            for id in stale {
                self.sessions.remove(&id);
                self.tab_bar.close(&id);
            }
            self.sessions_synced = true;
        }
        if self.tab_bar.active_index.is_none() {
            if let Some(first) = self.tab_bar.tabs.first() {
                let id = first.session_id.clone();
                self.tab_bar.active_index = Some(0);
                if let Some(profile_id) = self.sessions.get(&id).map(|s| s.info.profile_id.clone()) {
                    self.apply_meta_for_profile(&profile_id);
                }
            }
        }
        self.refresh_theme(cx);
        self.maybe_restore_startup_sessions(cx);
    }

    fn apply_meta_for_profile(&mut self, profile_id: &str) {
        let active = self.active_profile_id();
        if active.as_deref().is_some_and(|active| active != profile_id) {
            return;
        }
        // Quick commands are owned by the native command-bar state file
        // (`<data-root>/state/quick_commands.json`); keep the legacy per-profile
        // cache empty so the native data is always authoritative.
        self.quick_bar.set_chips(Vec::new());
        self.applied_chip = None;
    }

    fn push_recent(&mut self, profile_id: &str) {
        if profile_id == "global" {
            return;
        }
        self.recent_profiles.retain(|id| id != profile_id);
        self.recent_profiles.insert(0, profile_id.to_string());
        self.recent_profiles.truncate(50);
        self.rebuild_picker_items();
    }

    fn apply_snapshot(&mut self, snapshot: &TerminalSnapshot) {
        let mut applied = false;
        let mut need_history = false;
        if let Some(session) = self.sessions.get_mut(&snapshot.session_id) {
            // Preserve local scrollback across reconnect/resizes: only after
            // the new grid accepted the snapshot, carry the previous history
            // over. Core history is fetched once when the local history is
            // still empty (e.g. after GUI/Core restart).
            let mut grid = TerminalGrid::new(snapshot.cols.max(1), snapshot.rows.max(1));
            if grid.apply_snapshot(snapshot).is_ok() {
                grid.set_max_history(TerminalGrid::DEFAULT_MAX_HISTORY);
                let old_history = session.grid.take_history();
                if !old_history.is_empty() {
                    grid.set_history(old_history);
                }
                session.grid = grid;
                session.shape_generation = session.shape_generation.wrapping_add(1);
                session.has_snapshot = true;
                applied = true;
                if !session.history_loaded && !session.history_in_flight && session.grid.history_len() == 0 {
                    session.history_in_flight = true;
                    need_history = true;
                }
            }
        }
        if applied {
            self.ipc.observe_delta(&snapshot.session_id, snapshot.seq);
            if need_history {
                // Only the newest local-scrollback budget is needed; the full
                // Core history may be far larger.
                let max_lines = TerminalGrid::DEFAULT_MAX_HISTORY as u32;
                let rid = self.ipc.session_history(&snapshot.session_id, max_lines);
                self.track(
                    rid,
                    Pending::SessionHistory {
                        session_id: snapshot.session_id.clone(),
                    },
                );
            }
            if self.active_session_id().as_deref() == Some(snapshot.session_id.as_str()) {
                // Snapshot replaced the grid; drop out-of-range selection.
                if let Some(session) = self.sessions.get_mut(&snapshot.session_id) {
                    session.selection = None;
                }
                self.refresh_term_search_keep_query();
            }
        }
    }

    /// Seed a session's local scrollback from Core's `session.history`
    /// response. If deltas already accumulated local rows that Core's capture
    /// covers (`grid.seq() <= history.seq`), replace them with the complete
    /// Core history; otherwise prepend Core's older rows in front of them.
    fn apply_history(&mut self, history: dotterm_protocol::TerminalHistory) {
        if let Some(session) = self.sessions.get_mut(&history.session_id) {
            session.history_in_flight = false;
            session.history_loaded = true;
            if history.lines.is_empty() {
                return;
            }
            if session.grid.history_len() == 0 || session.grid.seq() <= history.seq {
                let _ = session.grid.seed_history(&history);
            } else {
                let _ = session.grid.prepend_history(&history);
            }
        }
    }

    fn apply_delta(&mut self, delta: &TerminalDelta) {
        let outcome = self.apply_delta_inner(delta);
        if outcome == DeltaOutcome::Applied
            && self.active_session_id().as_deref() == Some(delta.session_id.as_str())
        {
            self.refresh_term_search_keep_query();
        }
        if outcome == DeltaOutcome::NeedSnapshot {
            self.request_snapshot(&delta.session_id);
        }
    }

    fn apply_delta_inner(&mut self, delta: &TerminalDelta) -> DeltaOutcome {
        let mut need_snapshot = false;
        let mut applied = false;
        let scroll_on_output = self.terminal_ui.scroll_on_output;
        if let Some(session) = self.sessions.get_mut(&delta.session_id) {
            if session.has_snapshot {
                if delta.seq <= session.grid.seq() {
                    // Stale replay from before the snapshot; ignore.
                } else if delta.seq > session.grid.seq().saturating_add(1) {
                    need_snapshot = true;
                } else if session.grid.apply_delta(delta).is_err() {
                    need_snapshot = true;
                } else {
                    if scroll_on_output {
                        session.grid.scroll_to_bottom();
                    }
                    applied = true;
                }
            }
        }
        if applied {
            self.ipc.observe_delta(&delta.session_id, delta.seq);
            DeltaOutcome::Applied
        } else if need_snapshot {
            DeltaOutcome::NeedSnapshot
        } else {
            DeltaOutcome::Skipped
        }
    }

    /// Queue an incoming delta and schedule one coalesced frame flush.
    ///
    /// Leading-edge throttle: if no flush happened within the refresh
    /// interval, apply + notify immediately (isolated echo); otherwise batch
    /// until the interval elapses so bursts still merge into one frame.
    fn queue_delta(&mut self, delta: TerminalDelta, cx: &mut Context<Self>) {
        self.probe.delta_recv(&delta.session_id, delta.seq);
        let schedule = self.delta_coalescer.push(delta);
        if !schedule || self.delta_flush_scheduled {
            return;
        }
        let elapsed = self
            .delta_last_flush
            .map(|at| at.elapsed())
            .unwrap_or(FRAME_FLUSH_INTERVAL);
        match flush_delay(elapsed, FRAME_FLUSH_INTERVAL) {
            None => self.flush_coalesced_deltas(cx),
            Some(delay) => {
                self.delta_flush_scheduled = true;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(delay).await;
                    this.update(cx, |app, cx| app.flush_coalesced_deltas(cx)).ok();
                })
                .detach();
            }
        }
    }

    /// Apply every delta buffered since the last frame in one pass and notify
    /// once. Search is refreshed at most once per session batch.
    fn flush_coalesced_deltas(&mut self, cx: &mut Context<Self>) {
        self.delta_flush_scheduled = false;
        let batches = self.delta_coalescer.drain();
        if batches.is_empty() {
            return;
        }
        self.delta_last_flush = Some(Instant::now());
        let started = Instant::now();
        let active = self.active_session_id();
        let active_changed = {
            let mut active_changed = false;
            for (session_id, deltas) in batches {
                let mut needs_snapshot = false;
                let mut last_seq = 0u64;
                for delta in &deltas {
                    last_seq = delta.seq;
                    match self.apply_delta_inner(delta) {
                        DeltaOutcome::Applied => {
                            if active.as_deref() == Some(session_id.as_str()) {
                                active_changed = true;
                            }
                        }
                        DeltaOutcome::NeedSnapshot => {
                            needs_snapshot = true;
                            break;
                        }
                        DeltaOutcome::Skipped => {}
                    }
                }
                if needs_snapshot {
                    self.request_snapshot(&session_id);
                } else if last_seq > 0 {
                    self.probe.delta_applied(
                        &session_id,
                        last_seq,
                        deltas.len(),
                        started.elapsed().as_secs_f64() * 1000.0,
                    );
                }
            }
            active_changed
        };
        if active_changed {
            self.refresh_term_search_keep_query();
        }
        self.apply_timing
            .record_ms(started.elapsed().as_secs_f64() * 1000.0);
        cx.notify();
    }

    /// Tell Core which session is visible; when a hidden session becomes
    /// visible again, fetch a snapshot to catch up on skipped deltas.
    fn sync_visible_sessions(&mut self, cx: &mut Context<Self>) {
        let desired: Vec<String> = self
            .active_session_id()
            .filter(|id| {
                self.sessions
                    .get(id)
                    .is_some_and(|session| !session.pending_open)
            })
            .into_iter()
            .collect();
        if self.visible_initialized && desired == self.visible_sessions {
            self.ensure_data_plane_attach(&desired);
            return;
        }
        let newly_visible: Vec<String> = desired
            .iter()
            .filter(|id| !self.visible_sessions.contains(id))
            .cloned()
            .collect();
        let changed = desired != self.visible_sessions;
        self.visible_sessions = desired.clone();
        self.visible_initialized = true;
        if matches!(self.connection, ConnectionStatus::Online { .. }) && changed {
            let rid = self.ipc.session_set_visible(&desired);
            self.pending.insert(rid, Pending::Ignore);
        }
        for session_id in newly_visible {
            self.request_snapshot(&session_id);
        }
        self.ensure_data_plane_attach(&desired);
        let _ = cx;
    }

    /// Opt in to the optional shared-memory data plane for visible sessions
    /// when Core advertises the capability. Failures are silent and fall back
    /// to the JSON delta stream.
    fn ensure_data_plane_attach(&mut self, desired: &[String]) {
        if !self.data_plane_supported {
            return;
        }
        for session_id in desired {
            if self.sessions.contains_key(session_id)
                && !self.data_plane_attached.contains(session_id)
            {
                self.data_plane_attached.insert(session_id.clone());
                let rid = self.ipc.data_plane_attach(session_id);
                self.track(
                    rid,
                    Pending::DataPlaneAttach {
                        session_id: session_id.clone(),
                    },
                );
            }
        }
    }

    fn request_snapshot(&mut self, session_id: &str) {
        let Some(session) = self.sessions.get_mut(session_id) else {
            return;
        };
        if session.snapshot_in_flight {
            return;
        }
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            return;
        }
        session.snapshot_in_flight = true;
        let rid = self.ipc.session_snapshot(session_id);
        self.track(rid, Pending::SessionSnapshot { session_id: session_id.to_string() });
    }

    // ------------------------------------------------------------------
    // Profile picker / favorites / menu
    // ------------------------------------------------------------------

    pub(super) fn rebuild_picker_items(&mut self) {
        let global_owned = self
            .settings_ui
            .desired_content
            .clone()
            .or_else(|| self.global_doc.as_ref().map(|d| d.content.clone()));
        let ui = parse_global_profiles_ui(global_owned.as_deref().unwrap_or(""));
        let blacklist: HashSet<&str> = ui.blacklist.iter().map(String::as_str).collect();
        let show_recent = ui.show_recent.max(0) as usize;
        let mut items: Vec<PickerItem> = Vec::new();
        // Tabby keeps recent entries in their own group and also leaves them in
        // their normal group (the screenshot shows `ubuntu` under 最近 and PC).
        for (weight, id) in self.recent_profiles.iter().take(show_recent).enumerate() {
            if blacklist.contains(id.as_str()) {
                continue;
            }
            let Some(summary) = self.profile_summaries.iter().find(|p| p.id == *id) else {
                continue;
            };
            if hidden_compat_profile(&summary.id) {
                continue;
            }
            if !ui.show_builtin && self.summary_is_builtin(summary) {
                continue;
            }
            let Some(mut item) = self.build_picker_item_for_id(id) else {
                continue;
            };
            item.group = PickerGroup::Recent;
            item.group_label.clear();
            item.weight = weight as i32;
            items.push(item);
        }
        for summary in &self.profile_summaries {
            if hidden_compat_profile(&summary.id) || blacklist.contains(summary.id.as_str()) {
                continue;
            }
            if !ui.show_builtin && self.summary_is_builtin(summary) {
                continue;
            }
            items.push(self.build_picker_item(summary));
        }
        // Synthetic built-in entries: the profile selector mirrors the
        // Connections page's built-in template rows. Selecting one opens the
        // "New config" modal pre-filled with that template instead of trying
        // to connect with empty endpoints.
        if ui.show_builtin {
            for template in connections_ui::BUILTIN_TEMPLATES {
                if blacklist.contains(template.id) {
                    continue;
                }
                items.push(PickerItem {
                    id: template.id.to_string(),
                    name: t(template.name_key),
                    badge: template.badge.to_string(),
                    group: PickerGroup::Builtin,
                    group_label: String::new(),
                    favorite: false,
                    status: "ok".into(),
                    description: String::new(),
                    free_input: None,
                    weight: 0,
                });
            }
        }
        self.picker.set_items(items);
    }

    pub(super) fn summary_is_builtin(&self, summary: &ProfileSummary) -> bool {
        summary.auto
            || self
                .profile_meta
                .get(&summary.id)
                .and_then(|m| m.path.as_deref())
                .is_some_and(|path| {
                    path.starts_with("builtin://") || path.starts_with("auto://")
                })
    }

    fn build_picker_item_for_id(&self, id: &str) -> Option<PickerItem> {
        let summary = self.profile_summaries.iter().find(|p| p.id == id)?;
        Some(self.build_picker_item(summary))
    }

    fn build_picker_item(&self, summary: &ProfileSummary) -> PickerItem {
        let meta = self.profile_meta.get(&summary.id);
        let conn = self.connection_info.get(&summary.id);
        let badge = meta
            .and_then(|m| m.badge())
            .map(str::to_string)
            .unwrap_or_else(|| entry_badge_for_kind(&summary.kind).to_string());
        let (group, group_label) = self.picker_group_for(summary, meta);
        PickerItem {
            id: summary.id.clone(),
            name: summary.name.clone(),
            badge,
            group,
            group_label,
            favorite: summary.favorite || self.profiles.favorites.contains(&summary.id),
            status: if summary.diagnostic_error_count > 0 {
                "error".into()
            } else if summary.diagnostic_warning_count > 0 {
                "warning".into()
            } else {
                "ok".into()
            },
            description: self.picker_item_description(&summary.id, meta, conn),
            free_input: conn.and_then(quick_connect::quick_connect_string),
            weight: 0,
        }
    }

    fn picker_group_for(
        &self,
        summary: &ProfileSummary,
        meta: Option<&ProfileMeta>,
    ) -> (PickerGroup, String) {
        let origin = crate::config_file_edit::profile_origin(
            &summary.id,
            summary.auto,
            meta.and_then(|m| m.path.as_deref()),
        );
        match origin {
            crate::config_file_edit::ConnectionOrigin::AutoSsh => (
                PickerGroup::Ssh,
                t("connections.group_ssh_config"),
            ),
            crate::config_file_edit::ConnectionOrigin::User => {
                if summary.favorite || self.profiles.favorites.contains(&summary.id) {
                    return (PickerGroup::Favorites, String::new());
                }
                if let Some(group_id) = meta
                    .and_then(|m| m.group.as_deref())
                    .map(str::trim)
                    .filter(|g| !g.is_empty())
                {
                    if let Some(path) = self.profile_group_path(group_id) {
                        return (PickerGroup::Local, path);
                    }
                }
                (PickerGroup::Ungrouped, String::new())
            }
            _ => (PickerGroup::Builtin, String::new()),
        }
    }

    fn picker_item_description(
        &self,
        id: &str,
        meta: Option<&ProfileMeta>,
        conn: Option<&quick_connect::ProfileConnection>,
    ) -> String {
        if let Some(meta) = meta {
            if let Some(host) = &meta.host {
                let kind = meta.connection_type.as_deref();
                if kind == Some("serial") {
                    if let Some(device) = conn.and_then(|c| c.device.as_deref()) {
                        return device.to_string();
                    }
                }
                let port = conn.and_then(|c| c.port).or(meta.port);
                if let Some(port) = port {
                    let default_port = if kind == Some("telnet") { 23 } else { 22 };
                    if port != default_port {
                        return format!("{host}:{port}");
                    }
                }
                return host.clone();
            }
            if let Some(shell) = &meta.shell {
                return shell.clone();
            }
            if let Some(program) = &meta.shell_program {
                return program.clone();
            }
        }
        if let Some(conn) = conn {
            if let Some(device) = &conn.device {
                return device.clone();
            }
            if let Some(host) = &conn.host {
                if let Some(port) = conn.port {
                    if port != 22 && port != 23 {
                        return format!("{host}:{port}");
                    }
                }
                return host.clone();
            }
        }
        id.to_string()
    }

    /// Build the localized `连接到 "<输入>"...` rows for the current query;
    /// the detected default provider is listed first (SSH unless the query
    /// looks like a serial device / has a `telnet ` prefix).
    pub(super) fn refresh_quick_picker_items(&mut self) {
        let query = self.picker.query.trim().to_string();
        let global_owned = self
            .settings_ui
            .desired_content
            .clone()
            .or_else(|| self.global_doc.as_ref().map(|d| d.content.clone()));
        let configured = parse_global_profiles_ui(global_owned.as_deref().unwrap_or(""))
            .default_quick_connect;
        let configured_kind = match configured.as_deref() {
            Some("telnet") => quick_connect::QuickKind::Telnet,
            Some("serial") => quick_connect::QuickKind::Serial,
            _ => quick_connect::QuickKind::Ssh,
        };
        let default_kind = if query.is_empty() {
            configured_kind
        } else if query.starts_with("ssh ")
            || query.starts_with("ssh://")
            || query.starts_with("telnet ")
            || query.starts_with("telnet://")
            || query.starts_with("serial:")
            || query.starts_with("COM")
        {
            quick_connect::default_quick_kind(&query)
        } else {
            match quick_connect::default_quick_kind(&query) {
                // A bare serial device looks distinct enough to win over the
                // configured default; a bare `user@host` follows it.
                quick_connect::QuickKind::Serial => quick_connect::QuickKind::Serial,
                _ => configured_kind,
            }
        };
        let mut order = vec![default_kind];
        for kind in [
            quick_connect::QuickKind::Ssh,
            quick_connect::QuickKind::Serial,
            quick_connect::QuickKind::Telnet,
        ] {
            if kind != default_kind {
                order.push(kind);
            }
        }
        let pattern = t("quick.connect_to").replace("%{query}", "%s");
        let items = order
            .into_iter()
            .map(|kind| {
                let label = match kind {
                    quick_connect::QuickKind::Ssh => t("connection.kind_ssh"),
                    quick_connect::QuickKind::Serial => t("connection.kind_serial"),
                    quick_connect::QuickKind::Telnet => t("connection.kind_telnet"),
                };
                PickerQuickItem {
                    id: format!("quick:{}", kind.as_str()),
                    title_pattern: pattern.clone(),
                    description: format!("({label})"),
                    kind: kind.as_str().to_string(),
                }
            })
            .collect();
        self.picker.set_quick_items(items);
    }

    pub(super) fn confirm_picker_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = match self.picker.selected_row() {
            Some(PickerRow::Profile(item)) => PickerRowSelection::Profile(item.id.clone()),
            Some(PickerRow::Quick(item)) => PickerRowSelection::Quick {
                kind: item.kind.clone(),
                query: self.picker.query.clone(),
            },
            None => return,
        };
        self.close_profile_picker(window, cx);
        match selected {
            PickerRowSelection::Profile(profile_id) => {
                self.open_picked_profile(profile_id, window, cx)
            }
            PickerRowSelection::Quick { kind, query } => {
                self.quick_connect_from_picker(kind, query, cx)
            }
        }
    }

    /// Open a Profile chosen from the selector: auto-detected serial Profiles
    /// (and serial Profiles without a baud rate) first show the baud selector;
    /// everything else goes straight to `session.open`. The synthetic built-in
    /// Telnet template row opens the New config modal instead.
    pub(super) fn open_picked_profile(
        &mut self,
        profile_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if connections_ui::builtin_template_by_id(&profile_id).is_some() {
            self.open_builtin_template_by_id(&profile_id, window, cx);
            return;
        }
        if self.needs_baud_dialog_for_profile(&profile_id) {
            self.request_serial_baud_for_profile(&profile_id, cx);
            return;
        }
        self.open_session_for_profile(&profile_id, cx);
    }

    fn needs_baud_dialog_for_profile(&self, profile_id: &str) -> bool {
        let summary = self.profile_summaries.iter().find(|p| p.id == profile_id);
        let is_serial = self
            .profile_meta
            .get(profile_id)
            .and_then(|m| m.connection_type.as_deref())
            == Some("serial")
            || self.connection_info.get(profile_id).and_then(|c| c.kind)
                == Some(quick_connect::QuickKind::Serial)
            || summary.is_some_and(|s| s.id.starts_with("auto-serial-"));
        if !is_serial {
            return false;
        }
        if summary.is_some_and(|s| s.auto) {
            // Tabby semantics: auto-detected serial entries have no saved baud.
            return true;
        }
        match self.connection_info.get(profile_id) {
            Some(conn) => conn.baud_rate.is_none(),
            // User serial Profiles require `baud_rate` in the schema; if the
            // document is not loaded yet, let Core connect directly.
            None => false,
        }
    }

    fn request_serial_baud_for_profile(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_open"), cx);
            return;
        }
        let rid = self.ipc.profile_read(profile_id);
        self.track(
            rid,
            Pending::SerialBaudFetch {
                profile_id: profile_id.to_string(),
            },
        );
        cx.notify();
    }

    pub(super) fn quick_connect_from_picker(
        &mut self,
        kind: String,
        query: String,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = quick_connect::QuickKind::from_str(&kind) else {
            return;
        };
        let Some(quick) = quick_connect::parse_quick_connect_as(&query, kind) else {
            self.notice_error(t_args("quick.parse_failed", &[("query", query)]), cx);
            return;
        };
        if quick.kind == quick_connect::QuickKind::Serial && quick.baud_rate.is_none() {
            let device = quick.device.clone().unwrap_or_default();
            if device.is_empty() {
                self.notice_error(t("connection.serial_no_device"), cx);
                return;
            }
            self.open_baud_dialog(connection_dialogs::BaudDialog::new_quick(device), cx);
            return;
        }
        self.begin_quick_connect(quick, cx);
    }

    /// Reuse an existing writable user Profile matching host/port/user/device,
    /// otherwise create one through Core `profile.create` and open it.
    pub(super) fn begin_quick_connect(
        &mut self,
        quick: quick_connect::QuickConnect,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_open"), cx);
            return;
        }
        if let Some(existing) = self.find_reusable_quick_profile(&quick) {
            self.open_session_for_profile(&existing, cx);
            return;
        }
        self.submit_profile_draft(quick_connect::ProfileDraft::Quick(quick), cx);
    }

    fn find_reusable_quick_profile(&self, quick: &quick_connect::QuickConnect) -> Option<String> {
        for summary in &self.profile_summaries {
            if summary.auto {
                continue;
            }
            if self
                .profile_meta
                .get(&summary.id)
                .and_then(|m| m.path.as_deref())
                .is_some_and(|path| path.starts_with("builtin://"))
            {
                continue;
            }
            if let Some(conn) = self.connection_info.get(&summary.id) {
                if quick_connect::matches_quick(conn, quick) {
                    return Some(summary.id.clone());
                }
            }
        }
        None
    }

    pub(super) fn submit_profile_draft(
        &mut self,
        draft: quick_connect::ProfileDraft,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_open"), cx);
            return;
        }
        // A baud-confirmed auto serial device may already have a matching
        // writable `serial-<port>` user Profile (same device + baud).
        if let quick_connect::ProfileDraft::SerialFromAuto {
            device, baud_rate, ..
        } = &draft
        {
            let quick = quick_connect::QuickConnect::serial(device.clone(), *baud_rate);
            if let Some(existing) = self.find_reusable_quick_profile(&quick) {
                self.open_session_for_profile(&existing, cx);
                return;
            }
        }
        let existing: HashSet<String> = self
            .profile_summaries
            .iter()
            .map(|summary| summary.id.clone())
            .collect();
        let base_id = quick_connect::ProfileDraft::base_id(&draft);
        let profile_id = quick_connect::unique_profile_id(&base_id, &existing);
        let content = quick_connect::ProfileDraft::yaml_for_id(&draft, &profile_id);
        let rid = self.ipc.profile_create(&profile_id, &content);
        self.track(
            rid,
            Pending::ProfileCreate {
                profile_id,
                attempt: 1,
                draft,
            },
        );
        cx.notify();
    }

    pub(super) fn on_chip_click(&mut self, chip_id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chip) = self.display_quick_chips().into_iter().find(|c| c.id == chip_id) else {
            return;
        };
        let is_builtin = chip.id.starts_with("builtin:");
        // Templates with arguments or a confirm flag need review/input first.
        if chip.needs_args || chip.template.contains("${") || chip.confirm {
            let template = chip.template.clone();
            self.quick_bar.draft = template.clone();
            self.applied_chip = if is_builtin { None } else { Some(chip_id) };
            if let Some(input) = &self.command_input {
                input.update(cx, |state, cx| state.set_value(template, window, cx));
            }
            self.focus_command_input(window, cx);
            cx.notify();
            return;
        }
        // Plain quick command: send raw bytes through the GUI Core client
        // (`source=gui`).
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_send"), cx);
            cx.notify();
            return;
        }
        let Some(active_id) = self.active_session_id() else {
            self.notice_warning(t("notices.no_active_session_open_profile"), cx);
            cx.notify();
            return;
        };
        let command = chip.template.clone();
        if command.trim().is_empty() {
            return;
        }
        let target = chip.target.clone().unwrap_or(Target::Active);
        let cmd_target = match target {
            Target::Active => Target::Session(active_id.clone()),
            other => other,
        };
        let bytes = encode_command_input(&command);
        let rid = self.ipc.session_input(&active_id, cmd_target, &bytes);
        self.track(rid, Pending::SessionInput { session_id: active_id });
        self.command_history.record(&command);
        self.applied_chip = None;
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Theme and settings
    // ------------------------------------------------------------------

    fn resolve_base_theme_id(&self) -> String {
        let theme_exists = |id: &str| self.theme_registry.get(id).is_some();
        let theme_mode = |id: &str| self.theme_registry.get(id).map(|def| def.mode);
        let dark_theme = self
            .settings
            .theme
            .clone()
            .filter(|id| theme_exists(id) && theme_mode(id) == Some(dotterm_theme::ThemeMode::Dark))
            .unwrap_or_else(|| "graphite-dark".to_string());
        let light_theme = self
            .theme_light
            .clone()
            .filter(|id| theme_exists(id) && theme_mode(id) == Some(dotterm_theme::ThemeMode::Light))
            .unwrap_or_else(|| "paper-light".to_string());
        match self.theme_mode {
            ThemeModePref::Unset => self
                .settings
                .theme
                .clone()
                .filter(|id| theme_exists(id))
                .unwrap_or_else(|| "graphite-dark".to_string()),
            ThemeModePref::Dark => dark_theme,
            ThemeModePref::Light => light_theme,
            ThemeModePref::Auto => {
                if self.system_dark {
                    dark_theme
                } else {
                    light_theme
                }
            }
        }
    }

    fn resolve_active_theme_id(&self) -> String {
        let base = self.resolve_base_theme_id();
        let override_id = self
            .active_profile_id()
            .and_then(|id| self.profile_meta.get(&id))
            .and_then(|m| m.theme.clone());
        match override_id {
            Some(id) if self.theme_registry.get(&id).is_some() => id,
            _ => base,
        }
    }

    pub(super) fn refresh_theme(&mut self, cx: &mut Context<Self>) {
        let target = self.resolve_active_theme_id();
        if target == self.theme_id {
            return;
        }
        if let Ok(resolved) = self.theme_registry.resolve(&target) {
            self.theme = resolved;
            self.theme_id = target;
            self.cached_metrics = None;
            util::sync_gpui_base_theme(&self.theme, cx);
            cx.notify();
        }
    }

    pub(super) fn mark_settings_dirty(&mut self) {
        self.settings_dirty = true;
        self.settings_save_at = Some(Instant::now());
    }

    pub(super) fn save_settings_now(&mut self, cx: &mut Context<Self>) {
        if self.settings_save_in_flight {
            return;
        }
        if !self.settings_dirty && self.settings_ui.desired_content.is_none() {
            return;
        }
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            return;
        }
        let Some(doc) = &self.global_doc else {
            return;
        };
        let base = self
            .settings_ui
            .desired_content
            .clone()
            .unwrap_or_else(|| doc.content.clone());
        let mut content = patch_global_workspace(&base, &self.settings.layout);
        // Theme choices are patched directly by the settings UI; only the
        // legacy (theme_mode unset) path rewrites `app.theme` here.
        if self.theme_mode == ThemeModePref::Unset {
            let base_theme = self.resolve_base_theme_id();
            content = patch_global_theme(&content, &base_theme);
        }
        if content == doc.content && self.settings_ui.desired_content.is_none() {
            self.settings_dirty = false;
            self.settings_save_at = None;
            self.settings_ui.save_status = settings::SaveStatus::Saved;
            cx.notify();
            return;
        }
        if self.settings_ui.desired_content.as_deref() != Some(content.as_str()) {
            self.settings_ui.desired_content = Some(content);
            self.settings_ui.save_seq = self.settings_ui.save_seq.wrapping_add(1);
        }
        self.settings_dirty = true;
        self.settings_ui.save_status = settings::SaveStatus::Dirty;
        self.flush_global_save(cx);
    }

    // ------------------------------------------------------------------
    // Notices
    // ------------------------------------------------------------------

    pub(super) fn notice_info(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.show_notice(NoticeKind::Info, text.into(), cx);
    }

    pub(super) fn notice_success(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.show_notice(NoticeKind::Success, text.into(), cx);
    }

    pub(super) fn notice_warning(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.show_notice(NoticeKind::Warning, text.into(), cx);
    }

    pub(super) fn notice_error(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.show_notice(NoticeKind::Error, text.into(), cx);
    }

    pub(super) fn show_notice(&mut self, kind: NoticeKind, text: String, cx: &mut Context<Self>) {
        // A new generation id makes any older dismiss timer a no-op, so a
        // repeated message resets its timeout instead of being cleared early.
        let id = self.notice_seq.wrapping_add(1);
        self.notice_seq = id;
        self.notice = Some(Notice { id, text, kind });
        if let Some(delay) = kind.auto_dismiss() {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |app, cx| {
                    if app.notice.as_ref().is_some_and(|notice| notice.id == id) {
                        app.notice = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub(super) fn clear_notice(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        cx.notify();
    }

    // ------------------------------------------------------------------
    // IPC event handling
    // ------------------------------------------------------------------

    fn track(&mut self, id: u64, pending: Pending) -> u64 {
        self.pending.insert(id, pending);
        id
    }

    fn on_client_event(&mut self, event: ClientEvent, cx: &mut Context<Self>) {
        // Responses that only acknowledge a side-effect-free request (input
        // bytes, focus/visibility sync) do not change the UI; notifying here
        // would schedule an extra pre-echo paint and double input latency.
        let silent_ack = match &event {
            ClientEvent::Response { id, body: Response::Ok } => matches!(
                self.pending.get(id),
                Some(Pending::SessionInput { .. }) | Some(Pending::Ignore)
            ),
            ClientEvent::Response { id, body: Response::DataPlane(_) } => matches!(
                self.pending.get(id),
                Some(Pending::DataPlaneAttach { .. }) | Some(Pending::Ignore)
            ),
            _ => false,
        };
        match event {
            ClientEvent::Connection(status) => self.handle_connection(status, cx),
            ClientEvent::RequestError { id, message } => {
                if let Some(pending) = self.pending.remove(&id) {
                    if matches!(
                        &pending,
                        Pending::ConnectionsEditFetch { .. }
                            | Pending::ConnectionsDuplicateFetch { .. }
                            | Pending::ConnectionsCreate { .. }
                            | Pending::ConnectionsSave { .. }
                            | Pending::ConnectionsDelete { .. }
                            | Pending::ConnectionsValidate { .. }
                            | Pending::ConnectionsGroupMoveFetch { .. }
                            | Pending::ConnectionsGroupMoveSave { .. }
                    ) {
                        self.on_connections_ui_request_error(pending, message, cx);
                    } else if !message.is_empty() {
                        self.notice_error(message, cx);
                    }
                } else if !message.is_empty() {
                    self.notice_error(message, cx);
                }
            }
            ClientEvent::Response { id, body } => self.handle_response(id, body, cx),
            ClientEvent::Event(event) => self.handle_core_event(event, cx),
            ClientEvent::CoreLaunch(_) => {}
        }
        if silent_ack {
            return;
        }
        self.sync_visible_sessions(cx);
        cx.notify();
    }

    fn handle_connection(&mut self, status: ConnectionStatus, cx: &mut Context<Self>) {
        match &status {
            ConnectionStatus::Online { capabilities, .. } => {
                self.data_plane_supported = capabilities
                    .iter()
                    .any(|c| c == "session.dataplane.shm");
                self.data_plane_attached.clear();
                self.connection = status;
                self.notice = None;
                self.sessions_synced = false;
                self.settings_save_in_flight = false;
                self.stats_in_flight = false;
                self.stats_last_poll = None;
                // Re-declare visibility after (re)connect.
                self.visible_initialized = false;
                self.visible_sessions.clear();
                self.bootstrap_requests();
            }
            ConnectionStatus::Offline { reason } => {
                let reason = reason.clone();
                self.data_plane_supported = false;
                self.data_plane_attached.clear();
                self.connection = status;
                self.pending.clear();
                self.plugins.clear();
                self.plugin_menu_open = false;
                self.settings_save_in_flight = false;
                self.stats_in_flight = false;
                self.stats_last_poll = None;
                #[cfg(not(all(test, feature = "gpu-test")))]
                {
                    crate::core_launch::fatal_error_dialog(
                        "Dotterm",
                        &t_args("notices.core_connect_failed_exit", &[("reason", reason)]),
                    );
                    std::process::exit(1);
                }
                #[cfg(all(test, feature = "gpu-test"))]
                let _ = reason;
            }
            ConnectionStatus::Connecting => {
                self.data_plane_supported = false;
                self.data_plane_attached.clear();
                self.connection = status;
                self.pending.clear();
                let offline = t("notices.core_offline_open");
                let placeholders: Vec<String> = self
                    .sessions
                    .iter()
                    .filter(|(_, session)| session.pending_open && !matches!(session.info.state, SessionState::Failed))
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in placeholders {
                    self.mark_pending_session_failed(&id, &offline);
                }
                self.settings_save_in_flight = false;
                self.stats_in_flight = false;
                self.stats_last_poll = None;
            }
        }
        self.refresh_theme(cx);
    }

    /// Request Core's authoritative plugin list (external + WASM statuses).
    pub(super) fn request_plugin_list(&mut self) {
        if matches!(self.connection, ConnectionStatus::Online { .. }) {
            let rid = self.ipc.plugin_list();
            self.track(rid, Pending::PluginList);
        }
    }

    /// Apply Core `plugin.list` statuses (external + WASM plugins). Native
    /// command-bar and logging features are always available.
    pub(super) fn apply_plugin_list(&mut self, plugins: Vec<dotterm_protocol::PluginStatus>) {
        self.plugins = plugins;
        if self.plugin_toolbar_items().is_empty() {
            self.plugin_menu_open = false;
        }
    }

    fn bootstrap_requests(&mut self) {
        let rid = self.ipc.profile_list();
        self.track(rid, Pending::Profiles);
        let rid = self.ipc.session_list();
        self.track(rid, Pending::Sessions);
        self.request_plugin_list();
        let rid = self.ipc.profile_watch();
        self.track(rid, Pending::Ignore);
        if self.global_doc.is_none() && !self.pending.values().any(|p| matches!(p, Pending::GlobalRead)) {
            let rid = self.ipc.profile_read("global");
            self.track(rid, Pending::GlobalRead);
        }
        let subscriptions: Vec<(String, u64)> = self
            .sessions
            .iter_mut()
            .filter(|(_, session)| !session.pending_open)
            .map(|(id, session)| {
                session.subscribed = true;
                session.snapshot_in_flight = false;
                (id.clone(), session.grid.seq())
            })
            .collect();
        for (id, seq) in subscriptions {
            let rid = self.ipc.session_subscribe(&id, seq);
            self.track(rid, Pending::SessionSubscribe { session_id: id });
        }
    }

    fn handle_response(&mut self, id: u64, body: Response, cx: &mut Context<Self>) {
        let pending = self.pending.remove(&id).unwrap_or(Pending::Ignore);
        match body {
            Response::Ok => match pending {
                Pending::SessionSubscribe { session_id } => {
                    if let Some(session) = self.sessions.get_mut(&session_id) {
                        session.subscribed = true;
                    }
                }
                Pending::ConnectionsDelete { id } => {
                    self.on_connections_ui_deleted(id, cx);
                }
                _ => {}
            },
            Response::Error { code, message } => self.handle_error_response(pending, &code, &message, cx),
            Response::Hello { .. } => {}
            Response::Status { .. } => {}
            Response::Profiles(list) => self.handle_profiles(list, cx),
            Response::Profile(doc) => self.handle_profile_document(doc, pending, cx),
            Response::Diagnostics(diagnostics) => {
                self.settings_ui.diagnostics = diagnostics.clone();
                if let Pending::ConnectionsValidate { id } = pending {
                    self.on_connections_validated(id, diagnostics, cx);
                }
            }
            Response::Saved { revision } => self.handle_saved(pending, revision, cx),
            Response::Session(info) => {
                let profile_id = info.profile_id.clone();
                let placeholder_id = match pending {
                    Pending::SessionOpen { placeholder_id, .. } => Some(placeholder_id),
                    _ => None,
                };
                self.failed_open = None;
                if self
                    .password_dialog
                    .as_ref()
                    .is_some_and(|dialog| dialog.profile_id == profile_id)
                {
                    if let Some(dialog) = self.password_dialog.take() {
                        if !dialog.remember {
                            // "记住密码" unchecked: remove the temporary secret
                            // after a successful connection (best effort, async).
                            let secret_ref = dialog.secret_ref.clone();
                            let _ = std::thread::Builder::new()
                                .name("dotterm-secret-cleanup".into())
                                .spawn(move || {
                                    let _ = dotterm_secrets::SecretResolver::default()
                                        .delete(&secret_ref);
                                });
                        }
                    }
                    self.password_clear_pending = true;
                }
                match placeholder_id {
                    Some(placeholder_id) => {
                        self.finish_pending_session(&placeholder_id, info, cx);
                    }
                    None => self.absorb_session(info, true, cx),
                }
                self.profile_picker_open = false;
                self.settings_ui.open = false;
                self.settings_ui.dropdown = None;
                self.settings_ui.hotkey_capture = None;
                self.notice = None;
                self.pending_focus = Some(FocusTarget::Terminal);
                if !self.profile_meta.contains_key(&profile_id) {
                    let rid = self.ipc.profile_read(&profile_id);
                    self.track(rid, Pending::ProfileMeta { id: profile_id });
                }
            }
            Response::Sessions(list) => self.sync_sessions(list, cx),
            Response::SessionFocus { .. } => {}
            Response::SessionReconnect { accepted, session } => {
                let _ = accepted;
                self.apply_session_update(session, cx);
            }
            Response::SessionStats { session_id, stats } => {
                self.stats_in_flight = false;
                self.session_stats
                    .entry(session_id)
                    .or_default()
                    .apply_sample(stats, Instant::now());
            }
            Response::SessionLogging { session_id, recording } => {
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    session.info.recording = recording;
                }
            }
            Response::Delta(delta) => self.apply_delta(&delta),
            Response::Snapshot(snapshot) => {
                if let Some(session) = self.sessions.get_mut(&snapshot.session_id) {
                    session.snapshot_in_flight = false;
                }
                self.apply_snapshot(&snapshot);
            }
            Response::History(history) => self.apply_history(history),
            Response::McpStatus { servers } => {
                self.apply_mcp_status_response(servers, pending, cx);
            }
            Response::McpResult(_) => {}
            Response::DataPlane(_) => {}
            Response::PluginList { plugins } => {
                self.apply_plugin_list(plugins);
            }
            Response::PluginAction(result) => {
                if !result.ok {
                    if let Some(message) = result.message {
                        self.notice_error(message, cx);
                    } else {
                        self.notice_error(
                            t_args("notices.plugin_action_failed", &[("action", result.action_id)]),
                            cx,
                        );
                    }
                }
            }
            Response::PluginHello { .. }
            | Response::PluginStatus(_)
            | Response::SessionRead(_)
            | Response::HooksSubscribed { .. } => {}
            // P0: chunked snapshots are consumed by clients that opt into
            // `session.snapshotSlice`; the GUI currently asks for one snapshot.
            Response::SnapshotSlice(_) | Response::Metrics(_) => {}
        }
    }

    fn handle_error_response(
        &mut self,
        pending: Pending,
        code: &str,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        match pending {
            Pending::Ignore | Pending::SettingsValidate => {}
            Pending::McpHttpStatus => {}
            Pending::McpHttpControl { action } => {
                self.settings_ui.mcp_control_in_flight = false;
                self.notice_error(
                    t_args(
                        "notices.mcp_control_failed_code",
                        &[("action", action), ("message", message.to_string())],
                    ),
                    cx,
                );
            }
            // Plugin list is optional (older Core without plugin capability) and
            // must never surface an error notice in the terminal UI.
            Pending::PluginList => {}
            Pending::PluginAction { plugin_id, action_id } => {
                if code == "plugin_disabled" {
                    self.notice_error(
                        t_args("notices.plugin_disabled", &[("plugin", plugin_id)]),
                        cx,
                    );
                    self.request_plugin_list();
                } else {
                    self.notice_error(
                        t_args("notices.plugin_action_failed", &[("action", action_id)]),
                        cx,
                    );
                }
            }
            Pending::LoggingToggle { .. } => {
                self.notice_error(
                    t_args(
                        "notices.logging_failed_code",
                        &[("code", code.to_string()), ("message", message.to_string())],
                    ),
                    cx,
                );
            }
            // Shared-memory attach failed: stay on JSON deltas silently.
            Pending::DataPlaneAttach { .. } => {}
            Pending::GlobalSave { content, layout, theme, settings_seq } => {
                if code == "builtin_read_only" {
                    // Built-in `global` is read-only: materialise the desired
                    // document as the user's global.yaml, then keep saving
                    // further edits against the new user revision.
                    let rid = self.ipc.profile_create("global", &content);
                    self.track(
                        rid,
                        Pending::GlobalCreate {
                            content,
                            layout,
                            theme,
                            settings_seq,
                        },
                    );
                    self.settings_save_in_flight = true;
                    self.settings_ui.save_status = settings::SaveStatus::Saving;
                    cx.notify();
                    return;
                }
                self.settings_save_in_flight = false;
                self.settings_ui.save_error = Some(message.to_string());
                if code == "revision_conflict" {
                    self.settings_dirty = false;
                    self.settings_save_at = None;
                    self.settings_ui.desired_content = None;
                    self.settings_ui.save_status = settings::SaveStatus::Error;
                    self.notice_warning(
                        t_args(
                            "notices.layout_save_conflict",
                            &[("message", message.to_string())],
                        ),
                        cx,
                    );
                    let rid = self.ipc.profile_read("global");
                    self.track(rid, Pending::GlobalRead);
                } else {
                    self.settings_ui.save_status = settings::SaveStatus::Error;
                    self.notice_warning(
                        t_args(
                            "notices.layout_save_conflict",
                            &[("message", message.to_string())],
                        ),
                        cx,
                    );
                }
                // A failed save may have left the optimistic plugin toggle
                // ahead of global.yaml; resync from Core's authoritative list.
                self.request_plugin_list();
            }
            Pending::GlobalCreate { .. } => {
                self.settings_save_in_flight = false;
                self.settings_ui.save_status = settings::SaveStatus::Error;
                self.settings_ui.save_error = Some(message.to_string());
                if code == "already_exists" {
                    self.settings_ui.desired_content = None;
                    let rid = self.ipc.profile_read("global");
                    self.track(rid, Pending::GlobalRead);
                }
                self.notice_info(t("notices.global_builtin_readonly"), cx);
                self.request_plugin_list();
            }
            Pending::SessionOpen { profile_id, placeholder_id } => {
                // The password dialog is waiting on this attempt: keep it open
                // with a short error (never echo the password).
                let mut auth_retry = false;
                let mut close_dialog = false;
                if let Some(dialog) = self.password_dialog.as_mut() {
                    if dialog.profile_id == profile_id && dialog.busy {
                        if code == "ssh_secret_error" || code == "ssh_auth_failed" {
                            dialog.busy = false;
                            dialog.error = Some(if code == "ssh_auth_failed" {
                                t("connection.password_wrong")
                            } else {
                                t("connection.password_required")
                            });
                            dialog.password.clear();
                            auth_retry = true;
                        } else {
                            close_dialog = true;
                        }
                    }
                }
                if close_dialog {
                    self.password_dialog = None;
                    self.password_clear_pending = true;
                    self.fail_pending_session(&placeholder_id, &profile_id, &message, cx);
                    cx.notify();
                    return;
                }
                if auth_retry {
                    self.password_clear_pending = true;
                    self.pending_focus = Some(FocusTarget::Password);
                    // Keep the placeholder tab in its connecting state while the
                    // password prompt is open.
                    if let Some(session) = self.sessions.get_mut(&placeholder_id) {
                        session.info.state = SessionState::Starting;
                        session.last_error = None;
                    }
                    if let Some(tab) = self
                        .tab_bar
                        .tabs
                        .iter_mut()
                        .find(|tab| tab.session_id == placeholder_id)
                    {
                        tab.state = SessionState::Starting;
                    }
                    cx.notify();
                    return;
                }
                if code == "ssh_secret_error" || code == "ssh_auth_failed" {
                    // Fetch the Profile document so the prompt only appears when
                    // this connection actually uses `password_secret`.
                    if self.password_dialog.is_none()
                        && matches!(self.connection, ConnectionStatus::Online { .. })
                    {
                        let rid = self.ipc.profile_read(&profile_id);
                        self.track(
                            rid,
                            Pending::AuthPromptFetch {
                                profile_id,
                                placeholder_id,
                                code: code.to_string(),
                                message: message.to_string(),
                            },
                        );
                        cx.notify();
                        return;
                    }
                }
                let _ = code;
                self.fail_pending_session(&placeholder_id, &profile_id, &message, cx);
            }
            Pending::ProfileCreate {
                profile_id,
                attempt,
                draft,
            } => {
                if code == "already_exists" && attempt < 20 {
                    let mut existing: HashSet<String> = self
                        .profile_summaries
                        .iter()
                        .map(|summary| summary.id.clone())
                        .collect();
                    existing.insert(profile_id);
                    let base_id = quick_connect::ProfileDraft::base_id(&draft);
                    let next_id =
                        quick_connect::next_suffixed_id(&base_id, &existing, attempt + 1);
                    let content = quick_connect::ProfileDraft::yaml_for_id(&draft, &next_id);
                    let rid = self.ipc.profile_create(&next_id, &content);
                    self.track(
                        rid,
                        Pending::ProfileCreate {
                            profile_id: next_id,
                            attempt: attempt + 1,
                            draft,
                        },
                    );
                } else {
                    self.notice_error(
                        t_args("quick.create_failed", &[("message", message.to_string())]),
                        cx,
                    );
                    self.pending_focus = Some(FocusTarget::Terminal);
                }
            }
            Pending::AuthPromptFetch {
                profile_id,
                placeholder_id,
                message: session_message,
                ..
            } => {
                self.fail_pending_session(&placeholder_id, &profile_id, &session_message, cx);
                self.notice_error(
                    t_args("notices.profile_read_failed", &[("message", message.to_string())]),
                    cx,
                );
            }
            Pending::SerialBaudFetch { profile_id } => {
                let _ = profile_id;
                self.notice_error(
                    t_args("notices.profile_read_failed", &[("message", message.to_string())]),
                    cx,
                );
                self.pending_focus = Some(FocusTarget::Terminal);
            }
            Pending::SessionSnapshot { session_id } => {
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    session.snapshot_in_flight = false;
                }
            }
            Pending::SessionHistory { session_id } => {
                // Older Core without `session.history`: stop retrying; local
                // scrollback just stays empty.
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    session.history_in_flight = false;
                    session.history_loaded = true;
                }
            }
            Pending::SessionReconnect { .. } => {
                self.notice_error(
                    t_args(
                        "notices.reconnect_failed_code",
                        &[("code", code.to_string()), ("message", message.to_string())],
                    ),
                    cx,
                );
            }
            Pending::SessionLogging { .. } => {
                self.notice_error(
                    t_args(
                        "notices.logging_failed_code",
                        &[("code", code.to_string()), ("message", message.to_string())],
                    ),
                    cx,
                );
            }
            Pending::SessionStats { .. } => {
                self.stats_in_flight = false;
            }
            Pending::QuickCommandFetch { profile_id, .. } => {
                let msg = t_args(
                    "notices.read_profile_for_quick_failed",
                    &[("config", profile_id.clone()), ("message", message.to_string())],
                );
                if let Some(dialog) = self.quick_dialog.as_mut() {
                    dialog.busy = false;
                    dialog.error = Some(msg.clone());
                } else {
                    self.notice_error(msg, cx);
                }
            }
            Pending::QuickCommandSave { .. } => {
                let msg = t_args("notices.save_quick_failed", &[("message", message.to_string())]);
                if let Some(dialog) = self.quick_dialog.as_mut() {
                    dialog.busy = false;
                    dialog.error = Some(msg.clone());
                } else {
                    self.notice_error(msg, cx);
                }
            }
            Pending::ConnectionsEditFetch { .. } | Pending::ConnectionsDuplicateFetch { .. } => {
                self.on_connections_fetch_error(false, code, message, cx);
            }
            Pending::ConnectionsGroupMoveFetch { .. } | Pending::ConnectionsGroupMoveSave { .. } => {
                self.notice_error(format!("{code}: {message}"), cx);
            }
            Pending::ConnectionsCreate { .. } => {
                self.on_connections_ui_save_error(code, message, cx);
            }
            Pending::ConnectionsSave { .. } => {
                self.on_connections_ui_save_error(code, message, cx);
            }
            Pending::ConnectionsDelete { .. } => {
                self.on_connections_ui_delete_error(code, message, cx);
            }
            Pending::ConnectionsValidate { .. } => {}
            _ => {
                self.notice_error(format!("{code}: {message}"), cx);
            }
        }
    }

    fn handle_profiles(&mut self, list: Vec<ProfileSummary>, cx: &mut Context<Self>) {
        let terminal_profiles: Vec<ProfileSummary> = list
            .iter()
            .filter(|p| is_terminal_kind(&p.kind))
            .cloned()
            .collect();
        let theme_profiles: Vec<String> = list
            .iter()
            .filter(|p| p.kind == "theme")
            .map(|p| p.id.clone())
            .collect();
        let previous_selected = self.profiles.selected.clone();
        let favorites = self.profiles.favorites.clone();
        self.profiles.favorites = favorites;
        self.profiles.set_profiles(terminal_profiles.clone());
        if let Some(selected) = previous_selected {
            if self.profiles.profiles.iter().any(|e| e.summary.id == selected) {
                self.profiles.select(Some(&selected));
            } else {
                self.profiles.select(None);
            }
        }
        if self.profiles.selected.is_none() {
            if let Some(first) = self.profiles.profiles.first() {
                let id = first.summary.id.clone();
                self.profiles.select(Some(&id));
            }
        }
        self.profile_summaries = terminal_profiles;
        let terminal_ids: HashSet<String> = self
            .profile_summaries
            .iter()
            .map(|p| p.id.clone())
            .collect();
        self.connection_info
            .retain(|id, _| terminal_ids.contains(id));
        self.profile_meta.retain(|id, _| {
            id == "global"
                || self.profiles.profiles.iter().any(|e| &e.summary.id == id)
                || self.theme_registry.get(id).is_some() && theme_profiles.contains(id)
        });
        let missing: Vec<String> = self
            .profiles
            .profiles
            .iter()
            .filter(|e| !self.profile_meta.contains_key(&e.summary.id))
            .map(|e| e.summary.id.clone())
            .collect();
        for profile_id in missing {
            let rid = self.ipc.profile_read(&profile_id);
            self.track(rid, Pending::ProfileMeta { id: profile_id });
        }
        for theme_id in theme_profiles {
            if self.theme_registry.get(&theme_id).is_none() {
                let rid = self.ipc.profile_read(&theme_id);
                self.track(rid, Pending::ThemeDoc { id: theme_id });
            }
        }
        self.rebuild_picker_items();
        if let Some(selected) = self.active_profile_id().or_else(|| self.profiles.selected.clone()) {
            self.apply_meta_for_profile(&selected);
        }
        self.profiles_loaded = true;
        self.refresh_theme(cx);
        self.maybe_restore_startup_sessions(cx);
    }

    /// Profile opened on startup and by the top-bar `+` button: the configured
    /// `workspace.default_profile` when it still exists, otherwise a concrete
    /// detected local shell (Tabby-style; never the hidden compatibility
    /// `local-default` placeholder), otherwise the first discovered terminal.
    pub(super) fn resolve_default_profile(&self) -> Option<String> {
        if let Some(id) = self.settings.layout.default_profile.as_deref() {
            if !hidden_compat_profile(id)
                && self.profile_summaries.iter().any(|p| p.id == id)
            {
                return Some(id.to_string());
            }
        }
        if let Some(id) = self.preferred_concrete_shell_profile() {
            return Some(id);
        }
        if self.profile_summaries.iter().any(|p| p.id == "local-default") {
            return Some("local-default".to_string());
        }
        self.profile_summaries.first().map(|p| p.id.clone())
    }

    /// Concrete shell profile used when no default terminal is configured
    /// (and to migrate legacy `local-default` selections / tabs).
    pub(super) fn preferred_concrete_shell_profile(&self) -> Option<String> {
        let has = |id: &str| self.profile_summaries.iter().any(|p| p.id == id);
        #[cfg(windows)]
        let candidates: &[&str] = &[
            "auto-shell-powershell",
            "auto-shell-cmd",
            "windows-pwsh",
            "git-bash",
            "local-bash",
        ];
        #[cfg(not(windows))]
        let candidates: &[&str] = &[
            "auto-shell-zsh",
            "auto-shell-fish",
            "local-bash",
            "git-bash",
            "windows-pwsh",
        ];
        candidates
            .iter()
            .find(|id| has(id))
            .map(|id| (*id).to_string())
    }

    /// Persist the currently open session profiles (tab order) into
    /// `workspace.open_profiles` so the next GUI start can reconnect them.
    pub(super) fn sync_open_profiles(&mut self, cx: &mut Context<Self>) {
        if !self.settings_loaded || self.global_doc.is_none() || !self.sessions_synced {
            return;
        }
        // Wait for a batch of startup/session-open responses so we do not
        // overwrite the saved list with a partial set while restoring.
        if self
            .pending
            .values()
            .any(|p| matches!(p, Pending::SessionOpen { .. }))
        {
            return;
        }
        let open: Vec<String> = self
            .tab_bar
            .tabs
            .iter()
            .filter_map(|tab| {
                self.sessions
                    .get(&tab.session_id)
                    .filter(|session| !session.pending_open)
                    .map(|session| session.info.profile_id.clone())
            })
            .collect();
        if self.settings.layout.open_profiles == open {
            return;
        }
        self.settings.layout.open_profiles = open;
        self.mark_settings_dirty();
        self.save_settings_now(cx);
    }

    /// On the first connection, restore the sessions recorded in
    /// `workspace.open_profiles` (falling back to the default terminal). Waits
    /// for profiles, settings and the initial session list so sessions that
    /// are already alive in Core are adopted instead of duplicated.
    fn maybe_restore_startup_sessions(&mut self, cx: &mut Context<Self>) {
        if self.startup_open_checked
            || !self.settings_loaded
            || !self.profiles_loaded
            || !self.sessions_synced
        {
            return;
        }
        if self.pending.values().any(|p| {
            matches!(
                p,
                Pending::SessionOpen { .. } | Pending::SessionOpenDirectory { .. }
            )
        }) {
            return;
        }
        self.startup_open_checked = true;
        if !self.pending_open_directories.is_empty() {
            let dirs: Vec<String> = self.pending_open_directories.drain(..).collect();
            for dir in dirs {
                self.open_terminal_in_directory(dir, cx);
            }
            self.sync_open_profiles(cx);
            return;
        }
        if !self.sessions.is_empty() {
            // Core already holds sessions (e.g. GUI was restarted while Core
            // kept running): adopt them and mirror their profiles.
            self.sync_open_profiles(cx);
            return;
        }
        let existing: HashSet<String> =
            self.profile_summaries.iter().map(|p| p.id.clone()).collect();
        let fallback_shell = self.preferred_concrete_shell_profile();
        let mut desired: Vec<String> = Vec::new();
        for id in &self.settings.layout.open_profiles {
            if hidden_compat_profile(id) {
                if let Some(fallback) = &fallback_shell {
                    desired.push(fallback.clone());
                }
            } else if existing.contains(id) {
                desired.push(id.clone());
            }
        }
        if desired.is_empty() {
            if let Some(default) = self.resolve_default_profile() {
                desired.push(default);
            }
        }
        for profile_id in desired {
            self.open_session_for_profile_inner(&profile_id, false, cx);
        }
    }

    pub(super) fn open_default_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(profile_id) = self.resolve_default_profile() {
            self.profile_picker_open = false;
            self.profiles.select(Some(&profile_id));
            self.open_session_for_profile(&profile_id, cx);
        } else {
            self.open_profile_picker(window, cx);
        }
        cx.notify();
    }

    fn handle_profile_document(&mut self, doc: ProfileDocument, pending: Pending, cx: &mut Context<Self>) {
        let mut meta = parse_profile_meta(&doc.content);
        meta.custom_icon_svg = doc.icon_svg.clone();
        meta.path = Some(doc.path.clone());
        let doc_id = doc.id.clone();
        if doc_id != "global" {
            let conn = quick_connect::parse_profile_connection(&doc.content);
            if conn.kind.is_some() {
                self.connection_info.insert(doc_id.clone(), conn);
            } else {
                self.connection_info.remove(&doc_id);
            }
        }
        let preserve_local = self.settings_loaded
            && (self.settings_ui.desired_content.is_some() || self.settings_save_in_flight);
        if doc_id == "global" && !preserve_local {
            let parsed = parse_global_settings(&doc.content);
            // Hot-switch UI language without restart (docs/11-i18n.md).
            apply_locale(parsed.locale.as_deref());
            self.settings.editor = parsed.editor.clone();
            self.settings.highlights = parsed.highlights.clone();
            self.settings.highlights_enabled = parsed.highlights_enabled;
            self.settings.highlight_groups = parsed.highlight_groups.clone();
            self.settings.highlight_disabled_groups = parsed.highlight_disabled_groups.clone();
            self.settings.highlight_disabled_sessions = parsed.highlight_disabled_sessions.clone();
            self.settings.auto_update = parsed.auto_update;
            self.highlight_cache.invalidate();
            self.keymap_bindings = KeymapBindings::from_profile(
                &parsed.keymap_bindings,
                &parsed.keymap_disabled_bindings,
            );
            let extra: ExtraSettings = parse_extra_settings(&doc.content);
            self.theme_light = extra.theme_light;
            self.theme_mode = extra.theme_mode;
            self.density = extra.density;
            self.ui_scale = extra.ui_scale;
            self.terminal_ui = extra.terminal;
            self.wasm_defaults = extra.wasm_defaults;
            self.base_theme_id = parsed
                .theme
                .clone()
                .unwrap_or_else(|| "graphite-dark".to_string());
        }
        self.profile_meta.insert(doc_id.clone(), meta.clone());
        if let Some(summary) = self.profile_summaries.iter_mut().find(|p| p.id == doc_id) {
            summary.favorite = summary.favorite || meta.favorite;
        }
        if let Some(entry) = self.profiles.profiles.iter_mut().find(|e| e.summary.id == doc_id) {
            entry.summary.favorite = entry.summary.favorite || meta.favorite;
            if entry.group.is_none() {
                if let Some(tag) = meta.tags.first() {
                    entry.group = Some(tag.clone());
                }
            }
        }
        // Keep the resolved theme list in sync with the actual document.
        if let Some(theme_id) = &meta.theme {
            if self.theme_registry.get(theme_id).is_none() && doc_id == "global" {
                // Unknown custom theme: keep builtin fallback silently.
                let _ = theme_id;
            }
        }

        match pending {
            Pending::GlobalRead => {
                let was_loaded = self.settings_loaded;
                let changed = self
                    .global_doc
                    .as_ref()
                    .map(|old| old.content != doc.content || old.revision != doc.revision)
                    .unwrap_or(true);
                if !was_loaded {
                    self.settings_loaded = true;
                    self.apply_global_content_locally(&doc.content, cx);
                    self.sync_settings_ui_from_doc();
                    self.global_doc = Some(doc);
                } else {
                    let preserve = self.settings_ui.desired_content.is_some()
                        || self.settings_save_in_flight;
                    if !preserve {
                        self.global_doc = Some(doc.clone());
                        if changed {
                            self.apply_global_content_locally(&doc.content, cx);
                            self.settings_ui.desired_content = None;
                            self.settings_ui.save_status = settings::SaveStatus::Idle;
                            self.sync_settings_ui_from_doc();
                        }
                    }
                    // While local edits are pending/in-flight keep the local
                    // document; a read response may be stale relative to the
                    // optimistic content.
                }
                if self.settings_dirty {
                    self.save_settings_now(cx);
                }
                self.maybe_restore_startup_sessions(cx);
            }
            Pending::GlobalSave { .. } | Pending::GlobalCreate { .. } => {}
            Pending::ThemeDoc { id } => {
                if self.theme_registry.get(&id).is_none() {
                    let _ = self.theme_registry.register_yaml(&doc.content);
                }
                let base = self.resolve_base_theme_id();
                if id == self.base_theme_id
                    || id == self.theme_id
                    || id == base
                    || self.theme_light.as_deref() == Some(id.as_str())
                {
                    self.theme_id.clear();
                    self.refresh_theme(cx);
                }
                self.rebuild_picker_items();
            }
            Pending::SerialBaudFetch { profile_id } => {
                let conn = quick_connect::parse_profile_connection(&doc.content);
                let device = conn
                    .device
                    .clone()
                    .or_else(|| self.connection_info.get(&profile_id).and_then(|c| c.device.clone()));
                match device {
                    Some(device) => {
                        let name = conn
                            .name
                            .clone()
                            .unwrap_or_else(|| self.profile_display_name(&profile_id));
                        let dialog = connection_dialogs::BaudDialog::new_auto(
                            profile_id,
                            doc.content.clone(),
                            device,
                            name,
                        );
                        self.open_baud_dialog(dialog, cx);
                    }
                    None => self.notice_error(t("connection.serial_no_device"), cx),
                }
            }
            Pending::AuthPromptFetch {
                profile_id,
                placeholder_id,
                code,
                message,
            } => {
                let conn = quick_connect::parse_profile_connection(&doc.content);
                if let Some(info) = quick_connect::password_prompt_for_error(
                    &conn,
                    &quick_connect::default_os_user(),
                    &code,
                    &message,
                ) {
                    self.open_password_dialog(
                        profile_id,
                        placeholder_id,
                        info.secret_ref,
                        info.user,
                        info.host,
                        info.wrong_password,
                        cx,
                    );
                } else {
                    self.fail_pending_session(&placeholder_id, &profile_id, &message, cx);
                }
            }
            Pending::QuickCommandFetch { profile_id, edit_id, command_id, label, command } => {
                let updated = match &edit_id {
                    Some(id) => update_quick_command_yaml(&doc.content, id, &label, &command),
                    None => {
                        let next = append_quick_command(&doc.content, &command_id, &label, &command);
                        if next == doc.content {
                            None
                        } else {
                            Some(next)
                        }
                    }
                };
                match updated {
                    None => {
                        let msg = if edit_id.is_some() {
                            t("notices.quick_not_editable")
                        } else {
                            t("notices.quick_inline_cannot_append")
                        };
                        if let Some(dialog) = self.quick_dialog.as_mut() {
                            dialog.busy = false;
                            dialog.error = Some(msg.clone());
                        }
                        self.notice_warning(msg, cx);
                    }
                    Some(updated) => {
                        if matches!(self.connection, ConnectionStatus::Online { .. }) {
                            let rid = self.ipc.profile_save(&profile_id, doc.revision, &updated);
                            self.track(rid, Pending::QuickCommandSave { profile_id, command_id });
                        } else {
                            let msg = t("notices.core_offline_save_quick");
                            if let Some(dialog) = self.quick_dialog.as_mut() {
                                dialog.busy = false;
                                dialog.error = Some(msg.clone());
                            }
                            self.notice_error(msg, cx);
                        }
                    }
                }
            }
            Pending::ConnectionsEditFetch { id } => {
                self.on_connections_ui_edit_document(id, doc, cx);
            }
            Pending::ConnectionsDuplicateFetch { source_id } => {
                self.on_connections_ui_duplicate_document(source_id, doc, cx);
            }
            Pending::ConnectionsGroupMoveFetch { id } => {
                self.on_connections_ui_group_move_document(id, doc, cx);
            }
            _ => {
                let target = self.active_profile_id().or_else(|| self.profiles.selected.clone());
                if target.as_deref() == Some(doc_id.as_str()) {
                    self.apply_meta_for_profile(&doc_id);
                }
                self.rebuild_picker_items();
                self.refresh_theme(cx);
            }
        }
    }

    fn handle_saved(&mut self, pending: Pending, revision: u64, cx: &mut Context<Self>) {
        match pending {
            Pending::ProfileCreate {
                profile_id, draft, ..
            } => {
                let content = draft.yaml_for_id(&profile_id);
                let mut meta = parse_profile_meta(&content);
                if meta.path.is_none() {
                    meta.path = Some(
                        dotterm_paths::profiles_dir()
                            .join(format!("{profile_id}.yaml"))
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
                let conn = quick_connect::parse_profile_connection(&content);
                self.connection_info.insert(profile_id.clone(), conn);
                self.profile_meta.insert(profile_id.clone(), meta);
                self.open_session_for_profile(&profile_id, cx);
            }
            Pending::GlobalSave { content, .. } => {
                self.on_global_saved(content, revision, false, cx);
            }
            Pending::GlobalCreate { content, .. } => {
                self.on_global_saved(content, revision, true, cx);
            }
            Pending::QuickCommandSave { profile_id, command_id } => {
                if self.quick_dialog.is_some() {
                    self.quick_dialog = None;
                    self.pending_focus = Some(if self.bottom_bar_visible() {
                        FocusTarget::Command
                    } else {
                        FocusTarget::Terminal
                    });
                }
                let rid = self.ipc.profile_read(&profile_id);
                self.track(rid, Pending::ProfileMeta { id: profile_id.clone() });
                let rid = self.ipc.profile_list();
                self.track(rid, Pending::Profiles);
                if self.active_profile_id().as_deref() == Some(profile_id.as_str()) {
                    self.quick_bar.set_chips(Vec::new());
                }
                self.notice_success(
                    t_args(
                        "notices.saved_quick_command",
                        &[("command", command_id.to_string())],
                    ),
                    cx,
                );
            }
            Pending::ConnectionsCreate { id, duplicate } => {
                let _ = revision;
                if duplicate {
                    self.on_connections_ui_saved_duplicate(id, cx);
                } else {
                    self.on_connections_ui_saved(id, true, cx);
                }
            }
            Pending::ConnectionsSave { id } => {
                let _ = revision;
                self.on_connections_ui_saved(id, false, cx);
            }
            Pending::ConnectionsGroupMoveSave { id } => {
                let _ = revision;
                self.on_connections_ui_group_move_saved(id, cx);
            }
            _ => {}
        }
    }

    fn handle_core_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::ProfileChanged { id, .. } => {
                let rid = self.ipc.profile_list();
                self.track(rid, Pending::Profiles);
                if id == "global" {
                    // Hot-reload global display settings (e.g. logging.highlights)
                    // and plugin enablement (`plugins.entries.<id>.enabled`).
                    let rid = self.ipc.profile_read("global");
                    self.track(rid, Pending::GlobalRead);
                    self.request_plugin_list();
                }
                let active_or_selected = self.active_profile_id().as_deref() == Some(id.as_str())
                    || self.profiles.selected.as_deref() == Some(id.as_str());
                if active_or_selected {
                    let rid = self.ipc.profile_read(&id);
                    self.track(rid, Pending::ProfileMeta { id });
                }
            }
            Event::ProfileDiagnostics { id, diagnostics } => {
                if id == "global" {
                    self.settings_ui.diagnostics = diagnostics;
                }
            }
            Event::SessionCreated(info) => {
                // When a client-side placeholder tab is waiting for this
                // `session.open` response, let Response::Session convert that
                // tab in place; absorbing here would append a duplicate tab.
                let awaiting_placeholder = self
                    .sessions
                    .values()
                    .any(|s| s.pending_open && s.info.profile_id == info.profile_id);
                if !awaiting_placeholder {
                    self.absorb_session(info, false, cx);
                }
            }
            Event::SessionStateChanged { session_id, state } => {
                let profile_id = self
                    .sessions
                    .get(&session_id)
                    .map(|s| s.info.profile_id.clone());
                let meta = profile_id
                    .as_deref()
                    .and_then(|id| self.profile_meta.get(id))
                    .cloned();
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    session.info.state = state.clone();
                    // No technical debug text in the UI; the status bar and
                    // session toolbar express the state itself.
                    session.last_error = None;
                    if !matches!(state, SessionState::Closed) {
                        session.session_end_handled = false;
                    }
                    if matches!(state, SessionState::Reconnecting) {
                        session.cleared_on_connect = false;
                    }
                    if matches!(state, SessionState::Connected)
                        && meta
                            .as_ref()
                            .is_some_and(|m| m.clear_service_messages_on_connect)
                        && !session.cleared_on_connect
                    {
                        session.cleared_on_connect = true;
                        session.grid.clear_screen_local();
                    }
                }
                self.tab_bar.set_state(&session_id, state.clone());
                if matches!(state, SessionState::Closed) {
                    let behavior = meta
                        .as_ref()
                        .map(|m| m.behavior_on_session_end.as_str())
                        .unwrap_or("auto");
                    let already_handled = self
                        .sessions
                        .get(&session_id)
                        .map(|s| s.session_end_handled)
                        .unwrap_or(true);
                    if !already_handled {
                        if let Some(session) = self.sessions.get_mut(&session_id) {
                            session.session_end_handled = true;
                        }
                        match behavior {
                            "close" => {
                                self.sessions.remove(&session_id);
                                self.tab_bar.close(&session_id);
                                if self.tab_bar.active_index.is_none() {
                                    self.pending_focus = Some(FocusTarget::Terminal);
                                }
                                self.sync_open_profiles(cx);
                            }
                            "reconnect" => {
                                if matches!(self.connection, ConnectionStatus::Online { .. })
                                    && self.sessions.contains_key(&session_id)
                                {
                                    self.reconnect_session(&session_id, cx);
                                }
                            }
                            _ => {
                                self.pending_focus = Some(FocusTarget::Terminal);
                            }
                        }
                    }
                }
            }
            Event::TerminalDelta(delta) => self.queue_delta(delta, cx),
            Event::TerminalResync { session_id, .. } => {
                // The bounded client queue overflowed; drop any buffered
                // deltas for this session and recover from a fresh snapshot.
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    session.snapshot_in_flight = false;
                }
                self.request_snapshot(&session_id);
            }
            Event::TerminalTitleChanged { session_id, title } => {
                let disable_dynamic_title = self
                    .sessions
                    .get(&session_id)
                    .and_then(|s| self.profile_meta.get(&s.info.profile_id))
                    .is_some_and(|m| m.disable_dynamic_title);
                if disable_dynamic_title {
                    // Profile pinned its name; ignore OSC title updates.
                } else {
                    if let Some(session) = self.sessions.get_mut(&session_id) {
                        session.title = Some(title.clone());
                    }
                    if let Some(tab) = self
                        .tab_bar
                        .tabs
                        .iter_mut()
                        .find(|t| t.session_id == session_id)
                    {
                        if !title.is_empty() {
                            tab.name = title;
                        }
                    }
                }
            }
            Event::TerminalBell { .. } => {}
            // Converted to TerminalDelta by the IPC worker after reading the
            // shared-memory ring; never expected directly on the UI thread.
            Event::TerminalDeltaShm { .. } => {}
            Event::McpRequested { .. } | Event::McpResult { .. } => {}
            Event::HookEvent(_) => {}
            Event::CoreShutdown => {
                self.notice_warning(t("notices.core_shutting_down"), cx);
            }
        }
    }

    // ------------------------------------------------------------------
    // Render support
    // ------------------------------------------------------------------

    pub(super) fn terminal_font_spec(&self) -> TerminalFontSpec {
        let appearance = self.active_appearance();
        let (family, size, line_height) = effective_terminal_font(&self.settings, appearance.as_ref());
        TerminalFontSpec {
            family,
            fallbacks: self.settings.terminal_font_fallbacks(),
            size,
            line_height_ratio: line_height,
            ligatures: self.settings.ligatures,
            font_weight: self.settings.font_weight.clamp(100, 900) as u16,
            font_weight_bold: self.settings.font_weight_bold.clamp(100, 900) as u16,
        }
    }

    /// Effective cursor visibility (respects `terminal.cursor_blink`).
    pub(super) fn cursor_visible(&self) -> bool {
        !self.terminal_ui.cursor_blink || self.cursor_blink_visible
    }

    fn active_appearance(&self) -> Option<Appearance> {
        let profile_id = self.active_profile_id()?;
        let meta = self.profile_meta.get(&profile_id)?;
        if meta.theme.is_none()
            && meta.font_family.is_none()
            && meta.font_size.is_none()
            && meta.line_height.is_none()
            && meta.opacity.is_none()
            && meta.padding.is_none()
        {
            return None;
        }
        Some(Appearance {
            theme: meta.theme.clone(),
            font_family: meta.font_family.clone(),
            font_size: meta.font_size,
            line_height: meta.line_height,
            opacity: meta.opacity,
            padding: meta.padding,
        })
    }

    /// Terminal inner padding for the active Profile (`appearance.padding`, 0–64 px);
    /// falls back to the `app.density` preset when the Profile sets none.
    pub(super) fn active_terminal_padding(&self) -> f32 {
        let appearance = self.active_appearance();
        if appearance.as_ref().and_then(|a| a.padding).is_some() {
            effective_terminal_padding(appearance.as_ref())
        } else {
            self.density.terminal_padding()
        }
    }

    /// Terminal surface background opacity for the active Profile (0.5–1.0).
    pub(super) fn active_terminal_opacity(&self) -> f32 {
        effective_terminal_opacity(self.active_appearance().as_ref())
    }

    pub(super) fn measure_metrics(&mut self, window: &mut Window) -> TerminalMetrics {
        let spec = self.terminal_font_spec();
        let scale = window.scale_factor();
        let key = format!(
            "{}|{}|{}|{}|{}|{}|{:.3}",
            spec.family,
            spec.size,
            spec.line_height_ratio,
            spec.fallbacks.join(","),
            spec.font_weight,
            spec.font_weight_bold,
            scale
        );
        if let Some(cached) = &self.cached_metrics {
            if cached.key == key {
                return cached.metrics.clone();
            }
        }
        let metrics = TerminalMetrics::measure(window, &spec);
        self.cached_metrics = Some(CachedMetrics { key, metrics: metrics.clone() });
        metrics
    }

    fn sync_command_rows(&mut self, cx: &mut Context<Self>) {
        let cmd_height = self.settings.layout.input_block_height();
        let rows = (((cmd_height.saturating_sub(14)) as f32 / 18.0).floor() as usize).clamp(2, 12);
        if rows != self.command_max_rows {
            self.command_max_rows = rows;
            if let Some(input) = &self.command_input {
                input.update(cx, |state, cx| state.set_auto_grow(1, rows, cx));
            }
        }
    }

    fn sync_terminal_size(&mut self, _window: &mut Window, metrics: &TerminalMetrics) {
        let (vw, vh) = self.viewport;
        // No sidebar: the main column always spans the full window width.
        let bottom = self.bottom_chrome_height();
        let top_bar_h = self.top_bar_height();
        let main_w = vw.max(1.0);
        let main_h = (vh - top_bar_h - bottom).max(1.0);
        let pad = self.active_terminal_padding();
        let content_w = (main_w - pad * 2.0).max(1.0);
        // Top/bottom padding is half of the horizontal padding to keep the
        // terminal compact; the rounded grid is centered inside it.
        let vpad = pad * 0.5;
        let content_h = (main_h - vpad * 2.0).max(1.0);
        let (cols, rows) = metrics.grid_size_for(px(content_w), px(content_h));
        let rendered_h = rows as f32 * f32::from(metrics.line_height);
        let vertical_slack = (content_h - rendered_h).max(0.0);
        self.term_geometry = TermGeometry {
            origin_x: pad,
            // Center the rounded grid vertically so the top and bottom margins
            // around the terminal content stay equal.
            origin_y: top_bar_h + vpad + vertical_slack * 0.5,
            cols,
            rows,
            cell_width: f32::from(metrics.cell_width),
            line_height: f32::from(metrics.line_height),
        };
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            return;
        }
        let (pw, ph) = pixel_size(cols, rows, f32::from(metrics.cell_width), f32::from(metrics.line_height));
        let to_resize: Vec<String> = self
            .sessions
            .iter()
            .filter(|(_, session)| {
                !session.pending_open && session.sent_size != Some((cols, rows))
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in to_resize {
            if let Some(session) = self.sessions.get_mut(&id) {
                session.sent_size = Some((cols, rows));
                session.selection = None;
                session.selecting = false;
            }
            let rid = self.ipc.session_resize(&id, cols, rows, pw, ph);
            self.track(rid, Pending::SessionResize { session_id: id.clone() });
            self.request_snapshot(&id);
        }
    }

    fn apply_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.password_clear_pending {
            self.password_clear_pending = false;
            if let Some(input) = self.password_input.clone() {
                input.update(cx, |state, cx| state.set_value("", window, cx));
            }
        }
        if let Some(target) = self.pending_focus.take() {
            if matches!(target, FocusTarget::Terminal) {
                if self.terminal_focus.is_some() {
                    self.focus_terminal(window, cx);
                }
            } else if !matches!(target, FocusTarget::None) {
                self.set_focus(target, window, cx);
            }
        }
    }

    pub(super) fn flush_pending_settings(&mut self, cx: &mut Context<Self>) {
        self.flush_settings_ui_debounce(cx);
        let Some(at) = self.settings_save_at else {
            return;
        };
        let debounce = Duration::from_millis(350);
        if at.elapsed() >= debounce {
            self.settings_save_at = None;
            self.save_settings_now(cx);
            return;
        }
        // An idle window (e.g. after finishing a drag resize) may never render
        // again on its own; arm a timer so the debounced layout save still runs.
        let remaining = debounce.saturating_sub(at.elapsed());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(remaining).await;
            let _ = this.update(cx, |this, cx| {
                if this.settings_save_at == Some(at) {
                    this.settings_save_at = None;
                    this.save_settings_now(cx);
                }
            });
        })
        .detach();
    }
}

fn entry_badge_for_kind(kind: &str) -> &'static str {
    match kind {
        "ssh" => "SSH",
        "wsl" => "WSL",
        "serial" => "SERIAL",
        "telnet" => "TELNET",
        "powershell" | "pwsh" => "PWSH",
        "local" => "LOCAL",
        _ => "TERM",
    }
}

impl GuiApp {
    fn send_terminal_text_bytes(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if bytes.is_empty() {
            return;
        }
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            return;
        }
        let mut needs_notify = false;
        if self.terminal_ui.scroll_on_input {
            if let Some(session) = self.sessions.get_mut(&session_id) {
                if session.grid.scroll_offset() > 0 {
                    session.grid.scroll_to_bottom();
                    needs_notify = true;
                }
            }
        }
        let probe_text = String::from_utf8_lossy(bytes).into_owned();
        self.probe.input(&probe_text, &session_id);
        let rid = self.ipc.session_input(&session_id, Target::Active, bytes);
        self.probe.input_sent(&probe_text, &session_id, rid);
        self.track(rid, Pending::SessionInput { session_id });
        // Typing does not change the local grid; the echo delta triggers the
        // repaint. Avoid an extra pre-echo frame (and extra shaping cost).
        if needs_notify {
            cx.notify();
        }
    }
}

impl EntityInputHandler for GuiApp {
    fn text_for_range(
        &mut self,
        range: std::ops::Range<usize>,
        adjusted_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let preedit = self.terminal_ime.text_for_range(range);
        *adjusted_range = Some(0..self.terminal_ime.preedit_utf16_len());
        Some(preedit)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let len = self.terminal_ime.preedit_utf16_len();
        Some(UTF16Selection { range: len..len, reversed: false })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        self.terminal_ime.marked_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.terminal_ime.is_composing() {
            self.terminal_ime.unmark();
            cx.notify();
        }
    }

    fn paste(
        &mut self,
        item: gpui::ClipboardItem,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(text) = item.text() {
            if !text.is_empty() {
                let bytes = encode_paste(&text, false);
                self.send_terminal_text_bytes(&bytes, cx);
            }
        }
    }

    fn replace_text_in_range(
        &mut self,
        _range: Option<std::ops::Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.terminal_ime.commit(text) {
            ImeCommit::Bytes(bytes) => self.send_terminal_text_bytes(&bytes, cx),
            ImeCommit::Empty => {
                if self.terminal_ime.is_composing() {
                    self.terminal_ime.unmark();
                    cx.notify();
                }
            }
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<std::ops::Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<std::ops::Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.terminal_ime.accept_composition(new_text);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: std::ops::Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let cell_width = px(self.term_geometry.cell_width.max(8.0));
        let line_height = px(self.term_geometry.line_height.max(8.0));
        if let Some(session) = self.active_session_id().and_then(|id| self.sessions.get(&id)) {
            let (cursor_row, cursor_column) = session.grid.cursor_position();
            let x = element_bounds.left() + cell_width * (cursor_column as f32);
            let y = element_bounds.top() + line_height * (cursor_row as f32);
            return Some(Bounds::new(gpui::point(x, y), gpui::size(cell_width, line_height)));
        }
        Some(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }

    fn text_length_utf16(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        Some(self.terminal_ime.preedit_utf16_len())
    }

    fn accepts_text_input(&self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
        matches!(self.connection, ConnectionStatus::Online { .. })
            && self.active_session_id().is_some()
    }
}

impl Default for GuiApp {
    fn default() -> Self {
        Self::new()
    }
}

pub fn run() {
    crate::i18n::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let open_dir = crate::shell_integration::parse_open_directory(args);
    if let Some(dir) = &open_dir {
        if crate::shell_integration::forward_open_directory(dir) {
            return;
        }
    }
    let socket = dotterm_ipc::resolve_socket_name(None);
    if let Err(err) = crate::core_launch::ensure_core_ready(&socket) {
        crate::core_launch::fatal_error_dialog(
            &t("notices.startup_failed_title"),
            &t_args("notices.startup_failed_body", &[("error", err)]),
        );
        std::process::exit(1);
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
                    title: Some("Dotterm".into()),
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
    fn hidden_compat_profile_hides_platform_duplicate_bash() {
        assert!(hidden_compat_profile("local-default"));
        assert!(hidden_compat_profile(" local-default "));
        if cfg!(windows) {
            assert!(!hidden_compat_profile("git-bash"));
            assert!(hidden_compat_profile("local-bash"));
        } else {
            assert!(hidden_compat_profile("git-bash"));
            assert!(!hidden_compat_profile("local-bash"));
        }
        assert!(!hidden_compat_profile("auto-shell-powershell"));
        assert!(!hidden_compat_profile("windows-pwsh"));
        assert!(!hidden_compat_profile("my-profile"));
    }

    #[test]
    fn ui_scale_defaults_to_115_and_is_decoupled_from_ui_font_size() {
        let mut app = GuiApp::new();
        // Default zoom 115%, default UI font size 13px.
        assert!((app.ui_scale - 1.15).abs() < 1e-6);
        assert_eq!(app.settings.ui_size, 13.0);
        assert!((app.ui_scale_factor() - 1.15).abs() < 1e-6);
        assert!((app.ui_text_scale() - 1.15).abs() < 1e-6);
        // Text helper = base px * ui_size/13 * ui_scale.
        let base_text = f32::from(app.palette().text(13.0));
        assert!((base_text - 13.0 * 1.15).abs() < 1e-3, "{base_text}");

        // Changing the UI font size changes text only; the layout factor stays
        // pinned to `app.ui_scale` (no bubble zoom / double scaling).
        app.settings.ui_size = 18.0;
        assert!((app.ui_scale_factor() - 1.15).abs() < 1e-6);
        assert!((app.ui_text_scale() - (18.0 / 13.0) * 1.15).abs() < 1e-4);
        let larger_text = f32::from(app.palette().text(13.0));
        assert!((larger_text - 18.0 * 1.15).abs() < 1e-3, "{larger_text}");
        let larger_line = f32::from(app.palette().text(20.0));
        assert!((larger_line - 20.0 * (18.0 / 13.0) * 1.15).abs() < 1e-3);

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
