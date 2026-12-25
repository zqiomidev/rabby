//! GPUI window wiring real Core IPC, terminal grid, Profile sidebar/editor,
//! session tabs, status bar and the vertical bottom command bar.
//!
//! Rendering lives in child modules (`topbar`, `sidebar`, `picker`, `bottom`,
//! `main_panel`, `editor_view`) which share this module's private state.

mod bottom;
mod editor_view;
mod icons;
mod main_panel;
mod picker;
mod plugin_actions;
mod profile_icons;
mod sidebar;
mod status_bar;
mod term_menu;
mod topbar;
mod util;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    px, App, AppContext, Bounds, Context, Entity, EntityInputHandler, FocusHandle,
    Focusable as _, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, ScrollEvent, Subscription, UTF16Selection, Window, WindowBounds, WindowOptions,
};
use gpui_kit::base::input::{
    EditorState, InputEvent as BaseInputEvent, InputState, TextareaState,
};
use gpui_platform::application;
use dotterm_protocol::{
    Event, ProfileDocument, ProfileSummary, Response, SessionInfo, SessionState, Target,
    TerminalDelta, TerminalSnapshot,
};
use dotterm_logging::HighlightRuleCache;
use dotterm_terminal_input::{encode_paste, EncodingConfig, Key, KeyEvent, Modifiers};
use dotterm_terminal_render::{selected_text, CellPos, Selection, TerminalGrid};
use dotterm_theme::{ResolvedTheme, ThemeRegistry};
use dotterm_ui_kit::{
    layout, PickerGroup, PickerItem, ProfileListState, QuickBarState, TabBarState, TabItem,
    WorkspaceLayout,
};

use crate::editor_logic::{
    self, clear_secret_ref, diagnostic_view, flatten_outline_nodes, format_document,
    local_diagnostics, merge_diagnostics, new_connection_template, outline, replace_profile_id,
    secret_refs, three_way_merge, DiagnosticView, FlatOutline, KnownIds, LocalDiagnostic,
    MergeOutcome, SaveState, SecretRef,
};
use crate::editor_support::{
    apply_editor_diagnostics, configure_editor_languages, editor_style, ProfileCompletionProvider,
    ProfileHoverProvider, ProfileHighlighter,
};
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
use crate::profile_parse::{is_terminal_kind, parse_profile_meta, ProfileMeta};
use crate::quickbar_logic::{
    add_quick_command_yaml as append_quick_command, builtin_quick_commands, decide_send,
    encode_command_input, resolve_target, update_quick_command_yaml, CommandHistory, SendDecision,
};
use crate::terminal_element::TerminalMetrics;
use crate::terminal_layout::{cell_at, pixel_size, TerminalFontSpec};
use crate::workspace_config::{
    effective_terminal_font, effective_terminal_opacity, effective_terminal_padding,
    parse_global_highlights, parse_global_settings, patch_global_theme, patch_global_workspace,
    Appearance, GuiSettings,
};

/// Internal helper used only by the sidebar/editor views to keep imports tidy.
fn command_id_from_draft_hint(draft: &str) -> String {
    crate::quickbar_logic::command_id_from_draft(draft)
}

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
    GlobalSave { content: String, layout: WorkspaceLayout, theme: String },
    ThemeDoc { id: String },
    SessionOpen { profile_id: String },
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
    OpenEditor { id: String, force: bool },
    EditorValidate { id: String },
    EditorSave { id: String, content: String, connect: bool, is_new: bool },
    ConflictReload { id: String },
    ConflictMerge { id: String },
    ConflictOverwriteFetch { id: String },
    DuplicateFetch { source_id: String },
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
    /// session when switching tabs — `docs/03` §8).
    pub bottom_bar_visible: bool,
    /// Cached GPUI shaped rows keyed by grid row version + style epoch.
    pub shape_cache: Rc<RefCell<crate::terminal_element::TerminalShapeCache>>,
}

pub(super) struct EditorSurface {
    pub id: String,
    pub path: String,
    pub revision: u64,
    /// Content last loaded from / saved to disk (merge base).
    pub baseline: String,
    pub dirty: bool,
    pub save_state: SaveState,
    pub loading: bool,
    pub is_new: bool,
    pub diagnostics_local: Vec<LocalDiagnostic>,
    pub diagnostics_core: Vec<DiagnosticView>,
    pub diagnostics: Vec<DiagnosticView>,
    pub outline: Vec<FlatOutline>,
    pub secret_refs: Vec<SecretRef>,
    pub overwrite_armed: bool,
    pub show_outline: bool,
    pub show_problems: bool,
}

impl EditorSurface {
    fn new(id: &str, path: &str, revision: u64, baseline: &str, is_new: bool) -> Self {
        Self {
            id: id.to_string(),
            path: path.to_string(),
            revision,
            baseline: baseline.to_string(),
            dirty: is_new,
            save_state: if is_new { SaveState::Unsaved } else { SaveState::Saved },
            loading: false,
            is_new,
            diagnostics_local: Vec::new(),
            diagnostics_core: Vec::new(),
            diagnostics: Vec::new(),
            outline: Vec::new(),
            secret_refs: Vec::new(),
            overwrite_armed: false,
            show_outline: true,
            show_problems: true,
        }
    }
}

pub(super) struct PendingEditorLoad {
    content: String,
    mark: EditorLoadMark,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditorLoadMark {
    Fresh,
    New,
    Merge,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NoticeKind {
    Info,
    Success,
    Warning,
    Error,
}

pub(super) struct Notice {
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
    Editor,
    TermSearch,
}

pub(super) struct SidebarMenu {
    pub profile_id: String,
    pub x: f32,
    pub y: f32,
}

/// Shared add/edit dialog state for quick commands (name + command content).
#[derive(Clone)]
pub(super) struct QuickCommandDialog {
    pub profile_id: String,
    /// `Some(id)` when editing an existing Profile quick command; `None` adds
    /// a new one (also used when customizing a built-in fallback).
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
    SidebarResize,
    BottomBarResize,
}

#[derive(Clone)]
pub(super) struct TabDrag {
    pub session_id: String,
}

#[derive(Clone)]
pub(super) struct ProfileDrag {
    pub profile_id: String,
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
    /// Profile-driven keymap overrides (`global.yaml` `keymap.bindings`).
    pub(super) keymap_bindings: KeymapBindings,
    pub(super) settings_loaded: bool,
    pub(super) global_doc: Option<ProfileDocument>,
    pub(super) settings_dirty: bool,
    pub(super) settings_save_at: Option<Instant>,
    pub(super) settings_save_in_flight: bool,
    /// Compiled `terminal_output` highlight rules, invalidated when the global
    /// Profile's `logging.highlights` changes (docs/13 §5 hot update).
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
    pub(super) collapsed_groups: HashSet<String>,
    pub(super) sidebar_menu: Option<SidebarMenu>,
    pub(super) term_menu: Option<TermContextMenu>,
    pub(super) bottom_menu_open: bool,
    /// Per-session I/O stats sampled for the status bar (active session only).
    pub(super) session_stats: HashMap<String, status_bar::StatsView>,
    pub(super) stats_session: Option<String>,
    pub(super) stats_last_poll: Option<Instant>,
    pub(super) stats_in_flight: bool,
    pub(super) stats_timer_started: bool,
    pub(super) profile_pending_click: Option<(String, u64)>,
    pub(super) profile_click_seq: u64,

    // Tabs and sessions
    pub(super) tab_bar: TabBarState,
    pub(super) overflow_open: bool,
    pub(super) sessions: HashMap<String, SessionView>,
    pub(super) failed_open: Option<(String, String)>,
    pub(super) show_editor: bool,
    pub(super) focus_mode: bool,
    /// Declarative plugin contributions fetched from Core (`plugin.list`).
    pub(super) plugins: Vec<dotterm_protocol::PluginStatus>,
    /// Whether the session-toolbar plugin "more" popup is open.
    pub(super) plugin_menu_open: bool,

    // Command bar and notices
    pub(super) quick_bar: QuickBarState,
    pub(super) applied_chip: Option<String>,
    pub(super) command_history: CommandHistory,
    pub(super) notice: Option<Notice>,
    pub(super) quick_dialog: Option<QuickCommandDialog>,
    pub(super) quick_name_input: Option<Entity<InputState>>,
    pub(super) quick_command_input: Option<Entity<TextareaState>>,

    // Editor
    pub(super) editor: Option<EditorSurface>,
    pub(super) editor_state: Option<Entity<EditorState>>,
    pub(super) editor_entity: Option<Entity<EditorState>>,
    pub(super) pending_editor_load: Option<PendingEditorLoad>,
    pub(super) confirm_clear_secret: Option<usize>,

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
            collapsed_groups: HashSet::new(),
            sidebar_menu: None,
            term_menu: None,
            bottom_menu_open: false,
            session_stats: HashMap::new(),
            stats_session: None,
            stats_last_poll: None,
            stats_in_flight: false,
            stats_timer_started: false,
            profile_pending_click: None,
            profile_click_seq: 0,
            tab_bar,
            overflow_open: false,
            sessions: HashMap::new(),
            failed_open: None,
            show_editor: false,
            focus_mode: false,
            plugins: Vec::new(),
            plugin_menu_open: false,
            quick_bar,
            applied_chip: None,
            command_history: CommandHistory::with_capacity(100),
            notice: None,
            quick_dialog: None,
            quick_name_input: None,
            quick_command_input: None,
            editor: None,
            editor_state: None,
            editor_entity: None,
            pending_editor_load: None,
            confirm_clear_secret: None,
            term_search: dotterm_terminal_render::SearchState::default(),
            term_search_entity: None,
            term_geometry: TermGeometry::default(),
            viewport: (1440.0, 900.0),
            cached_metrics: None,
            terminal_ime: TerminalImeState::new(),
            command_input: None,
            picker_input: None,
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

    pub(super) fn new_in(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut app = Self::new_with_ipc(IpcClient::default());
        app.root_focus = Some(cx.focus_handle());
        app.terminal_focus = Some(cx.focus_handle());

        let command_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .submit_on_enter(true)
                .auto_grow(1, 3)
                .placeholder(t("bottom.placeholder"))
        });
        let picker_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("picker.placeholder")));
        let term_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("search.placeholder")));
        let quick_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("bottom.name_placeholder")));
        let quick_command_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder(t("bottom.command_placeholder"))
        });
        let editor_state = {
            let initial_theme = app.theme.clone();
            cx.new(|cx| {
                let mut state = EditorState::new(window, cx)
                    .language("yaml")
                    .line_number(true)
                    .folding(true)
                    .auto_close(true)
                    .smart_indent(true)
                    .placeholder("Profile YAML");
                state.set_highlighter_factory(
                    Rc::new(|_lang: &str| {
                        Some(Box::new(ProfileHighlighter::new())
                            as Box<dyn gpui_kit::base::input::InputHighlighter>)
                    }),
                    cx,
                );
                state.set_editor_style(editor_style(&initial_theme));
                state.lsp_mut().completion_provider = Some(Rc::new(ProfileCompletionProvider {
                    known: KnownIds::default(),
                }));
                state.lsp_mut().hover_provider = Some(Rc::new(ProfileHoverProvider));
                state
            })
        };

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
        app.subscriptions.push(cx.subscribe_in(
            &editor_state,
            window,
            |this, _editor, event, window, cx| this.on_editor_input_event(event, window, cx),
        ));

        app.command_input = Some(command_input);
        app.picker_input = Some(picker_input);
        app.term_search_entity = Some(term_search_input);
        app.quick_name_input = Some(quick_name_input);
        app.quick_command_input = Some(quick_command_input);
        app.editor_state = Some(editor_state.clone());
        app.editor_entity = Some(editor_state);
        app.pending_focus = Some(FocusTarget::Terminal);
        app.ensure_stats_timer(cx);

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

    pub(super) fn editor_focused(&self, window: &Window, cx: &App) -> bool {
        self.editor_state
            .as_ref()
            .map(|state| state.read(cx).focus_handle(cx).is_focused(window))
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

    pub(super) fn focus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = &self.editor_state {
            state.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    pub(super) fn focus_terminal(&self, window: &mut Window, cx: &mut Context<Self>) {
        // The terminal container only exists while a session surface is shown;
        // with no session (empty state) focus the root so global shortcuts keep
        // working (tracked focus handles absent from the frame cannot take focus).
        let handle = if !self.show_editor && self.active_session_id().is_some() {
            self.terminal_focus.as_ref()
        } else {
            self.root_focus.as_ref()
        };
        if let Some(handle) = handle {
            window.focus(handle, cx);
        }
    }

    fn set_focus(&mut self, target: FocusTarget, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            FocusTarget::None => {}
            FocusTarget::Command => self.focus_command_input(window, cx),
            FocusTarget::Editor => self.focus_editor(window, cx),
            FocusTarget::TermSearch => self.focus_term_search(window, cx),
            FocusTarget::Terminal => self.focus_terminal(window, cx),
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

    fn on_editor_input_event(
        &mut self,
        event: &BaseInputEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(event, BaseInputEvent::Change) {
            return;
        }
        let Some(editor) = &self.editor else {
            return;
        };
        if editor.loading {
            return;
        }
        let Some(state) = &self.editor_state else {
            return;
        };
        let content = state.read(cx).value().to_string();
        self.refresh_editor_derived(&content, cx);
        if let Some(editor) = &mut self.editor {
            let dirty = content != editor.baseline;
            editor.dirty = dirty;
            if !editor.save_state.is_conflict() {
                editor.save_state = if dirty { SaveState::Unsaved } else { SaveState::Saved };
            }
        }
        cx.notify();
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
            editor_open: self.show_editor && self.editor.is_some(),
            terminal_search_open: self.term_search.open && !self.editor_focused(window, cx) && !self.command_input_focused(window, cx),
            command_focused: self.command_input_focused(window, cx),
            terminal_focused: self.terminal_focused(window, cx) && !self.editor_focused(window, cx),
        };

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

        // Escape closes the bottom-bar menu / sidebar context menu first.
        if self.profile_picker_open && key == "backspace" && self.picker.query.is_empty() && !mods.ctrl && !mods.alt {
            if let Some(id) = self.picker.selected_id() {
                self.recent_profiles.retain(|entry| entry != &id);
                self.rebuild_picker_items();
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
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
        if key == "escape" && self.sidebar_menu.is_some() && !self.profile_picker_open {
            self.sidebar_menu = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // Esc while the bottom command input is focused hides the bar (persisted);
        // Ctrl+L re-opens it and focuses the input.
        if key == "escape"
            && !self.profile_picker_open
            && !self.show_editor
            && self.command_input_focused(window, cx)
            && self.bottom_bar_visible()
        {
            self.hide_bottom_bar_from_input(window, cx);
            cx.stop_propagation();
            return;
        }
        // Ctrl+Space requests context-aware completion in the Profile editor.
        if !self.profile_picker_open
            && self.show_editor
            && (mods.ctrl || mods.platform)
            && !mods.shift
            && !mods.alt
            && key == "space"
        {
            self.request_editor_completion(cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // Shift+PageUp/PageDown scroll the local scrollback while the terminal is focused.
        if !self.profile_picker_open
            && !self.show_editor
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
            Shortcut::NewProfile => self.open_new_profile_editor(window, cx),
            Shortcut::EditProfile => {
                if let Some(id) = self.selected_or_first_profile() {
                    self.open_profile_editor(&id, cx);
                } else {
                    self.notice_info(t("notices.no_editable_profile"));
                }
            }
            Shortcut::SaveProfile => {
                if self.show_editor {
                    self.save_editor(false, window, cx);
                } else {
                    return false;
                }
            }
            Shortcut::SaveAndConnect => {
                if self.show_editor {
                    self.save_editor(true, window, cx);
                } else {
                    return false;
                }
            }
            Shortcut::ValidateProfile => self.validate_editor(cx),
            Shortcut::FormatDocument => self.format_editor(window, cx),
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
                if let Some(session) = self.sessions.get_mut(&active_id) {
                    session.bottom_bar_visible = true;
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
                self.notice_info(if self.focus_mode {
                    t("notices.focus_on")
                } else {
                    t("notices.focus_off")
                });
            }
            Shortcut::ToggleTerminalSearch => self.open_terminal_search(window, cx),
            Shortcut::CopySelection => {
                if !self.copy_terminal_selection(cx) {
                    return false;
                }
            }
            Shortcut::PasteSelection => self.paste_clipboard(cx),
            Shortcut::ToggleSidebar => {
                self.focus_mode = false;
                self.settings.layout.toggle_collapsed();
                self.mark_settings_dirty();
                self.save_settings_now(cx);
            }
            Shortcut::Retry => {}
            Shortcut::Cancel => {
                if self.profile_picker_open {
                    self.close_profile_picker(window, cx);
                } else if self.term_search.open {
                    self.close_terminal_search(window, cx);
                } else if self.show_editor {
                    return false;
                } else {
                    return false;
                }
            }
            Shortcut::PickNext => self.picker.move_selection(1),
            Shortcut::PickPrevious => self.picker.move_selection(-1),
            Shortcut::Confirm => {
                if let Some(id) = self.picker.selected_id() {
                    self.close_profile_picker(window, cx);
                    self.open_session_for_profile(&id, cx);
                }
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
            if let Some(session) = self.sessions.get_mut(&active_id) {
                session.bottom_bar_visible = false;
            }
        }
        self.bottom_menu_open = false;
        self.sync_command_rows(cx);
        self.focus_terminal(window, cx);
        cx.notify();
    }

    pub(super) fn open_profile_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rebuild_picker_items();
        self.picker.set_query("");
        self.picker.open();
        self.profile_picker_open = true;
        self.sidebar_menu = None;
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
        if self.terminal_focus.is_some() {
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
        if self.show_editor || self.active_session_id().is_none() {
            return;
        }
        // Right-click opens the terminal context menu without touching the
        // existing selection (selection copy/paste keeps working unchanged).
        self.focus_terminal(window, cx);
        self.term_menu = Some(TermContextMenu {
            x: f32::from(event.position.x),
            y: f32::from(event.position.y),
        });
        self.sidebar_menu = None;
        self.bottom_menu_open = false;
        cx.stop_propagation();
        cx.notify();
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
        if self.editor_focused(window, cx) {
            return;
        }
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
        if let Some(session) = self.sessions.get_mut(&session_id) {
            session.selecting = false;
            if session.selection.is_some_and(|s| s.is_empty()) {
                session.selection = None;
                cx.notify();
            }
        }
    }

    pub(super) fn on_terminal_scroll_wheel(
        &mut self,
        event: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.show_editor {
            return;
        }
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
        let offset = self
            .sessions
            .get_mut(&session_id)
            .map(|s| s.grid.scroll_lines(lines))
            .unwrap_or(0);
        if offset == 0 {
            self.notice = Some(Notice {
                text: t("notices.back_to_bottom").into(),
                kind: NoticeKind::Info,
            });
        }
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
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    session.grid.scroll_to_bottom();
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
        if let Some(session) = self.sessions.get_mut(&session_id) {
            session.grid.scroll_to_bottom();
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
            self.notice_info(t("notices.copy_no_selection"));
            return false;
        };
        let frame = session.grid.frame();
        let text = selected_text(&frame, &selection);
        if text.is_empty() {
            self.notice_info(t("notices.copy_empty"));
            return false;
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.notice_success(t("notices.copy_done"));
        true
    }

    pub(super) fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            self.notice_info(t("notices.clipboard_empty"));
            return;
        };
        let Some(text) = item.text() else {
            self.notice_info(t("notices.clipboard_no_text"));
            return;
        };
        if text.is_empty() {
            return;
        }
        let Some(session_id) = self.active_session_id() else {
            self.notice_warning(t("notices.no_active_session_paste"));
            return;
        };
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_paste"));
            return;
        }
        if let Some(session) = self.sessions.get_mut(&session_id) {
            session.grid.scroll_to_bottom();
        }
        let bytes = encode_paste(&text, false);
        let rid = self.ipc.session_input(&session_id, Target::Active, &bytes);
        self.track(rid, Pending::SessionInput { session_id });
        self.notice_success(t("notices.paste_done"));
    }

    pub(super) fn open_terminal_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_editor {
            return;
        }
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
        let chip = self
            .applied_chip
            .as_deref()
            .and_then(|id| self.quick_bar.chip(id).cloned());
        let Some(decision) = decide_send(&draft, chip.as_ref()) else {
            return;
        };
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_send"));
            cx.notify();
            return;
        }
        let Some(active_id) = self.active_session_id() else {
            self.notice_warning(t("notices.no_active_session_open_profile"));
            cx.notify();
            return;
        };
        let target = resolve_target(force_all_splits, self.quick_bar.target.as_ref());
        let profile_id = self
            .sessions
            .get(&active_id)
            .map(|s| s.info.profile_id.clone())
            .or_else(|| self.profiles.selected.clone())
            .unwrap_or_default();
        let sent_draft = draft.clone();
        match decision {
            SendDecision::QuickCommand { command_id } => {
                let cmd_target = match target {
                    Target::Active => Target::Session(active_id.clone()),
                    other => other,
                };
                let rid = self.ipc.command_run(&profile_id, &command_id, BTreeMap::new(), cmd_target);
                self.track(rid, Pending::CommandRun);
            }
            SendDecision::RawInput => {
                let bytes = encode_command_input(&draft);
                let rid = self.ipc.session_input(&active_id, target, &bytes);
                self.track(rid, Pending::SessionInput { session_id: active_id });
            }
        }
        self.command_history.record(&sent_draft);
        if let Some(input) = &self.command_input {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.quick_bar.take_draft();
        self.applied_chip = None;
        cx.notify();
    }

    pub(super) fn display_quick_chips(&self) -> Vec<dotterm_ui_kit::QuickChip> {
        if !self.quick_bar.chips.is_empty() {
            return self.quick_bar.chips.clone();
        }
        let meta = self
            .active_profile_id()
            .or_else(|| self.profiles.selected.clone())
            .and_then(|id| self.profile_meta.get(&id));
        if let Some(meta) = meta {
            if !meta.quick_commands.is_empty() {
                return meta.quick_commands.clone();
            }
        }
        builtin_quick_commands(
            meta.and_then(|m| m.shell_program.as_deref()),
            meta.and_then(|m| m.connection_type.as_deref()),
        )
    }

    fn quick_profile_id(&self) -> Option<String> {
        self.active_profile_id().or_else(|| self.profiles.selected.clone())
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
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_save_quick"));
            cx.notify();
            return;
        }
        let Some(profile_id) = self.quick_profile_id() else {
            self.notice_warning(t("notices.no_selected_profile"));
            cx.notify();
            return;
        };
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
        self.open_quick_dialog(
            window,
            cx,
            QuickCommandDialog {
                profile_id,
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
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_save_quick"));
            cx.notify();
            return;
        }
        let Some(chip) = self.display_quick_chips().into_iter().find(|c| c.id == chip_id) else {
            return;
        };
        let Some(profile_id) = self.quick_profile_id() else {
            self.notice_warning(t("notices.no_selected_profile"));
            cx.notify();
            return;
        };
        let edit_id = if chip.id.starts_with("builtin:") {
            None
        } else {
            Some(chip.id.clone())
        };
        self.open_quick_dialog(
            window,
            cx,
            QuickCommandDialog {
                profile_id,
                edit_id,
                name: chip.label,
                command: chip.template,
                error: None,
                busy: false,
            },
        );
    }

    fn open_quick_dialog(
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
        if self.quick_dialog.take().is_none() {
            return;
        }
        if self.bottom_bar_visible() {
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
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            if let Some(active) = self.quick_dialog.as_mut() {
                active.error = Some(t("notices.core_offline_save_quick"));
            }
            cx.notify();
            return;
        }
        let command_id = match &dialog.edit_id {
            Some(id) => id.clone(),
            None => {
                let from_name = command_id_from_draft_hint(&name);
                let base_id = if from_name == "cmd" {
                    command_id_from_draft_hint(&command)
                } else {
                    from_name
                };
                let existing: HashSet<String> = self
                    .profile_meta
                    .get(&dialog.profile_id)
                    .map(|m| m.quick_commands.iter().map(|c| c.id.clone()).collect())
                    .unwrap_or_default();
                let mut command_id = base_id.clone();
                let mut n = 2;
                while existing.contains(&command_id) {
                    command_id = format!("{base_id}-{n}");
                    n += 1;
                }
                command_id
            }
        };
        if let Some(active) = self.quick_dialog.as_mut() {
            active.busy = true;
            active.error = None;
        }
        let rid = self.ipc.profile_read(&dialog.profile_id);
        self.track(
            rid,
            Pending::QuickCommandFetch {
                profile_id: dialog.profile_id,
                edit_id: dialog.edit_id,
                command_id,
                label: name,
                command,
            },
        );
        cx.notify();
    }

    pub(super) fn open_session_for_profile(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.failed_open = Some((profile_id.to_string(), t("notices.core_offline_open")));
            cx.notify();
            return;
        }
        self.failed_open = None;
        self.pending_focus = Some(FocusTarget::Terminal);
        let rid = self.ipc.session_open(profile_id);
        self.track(rid, Pending::SessionOpen { profile_id: profile_id.to_string() });
        cx.notify();
    }

    pub(super) fn open_profile_editor(&mut self, id: &str, cx: &mut Context<Self>) {
        let path_hint = format!("{id}.yaml");
        let mut surface = EditorSurface::new(id, &path_hint, 0, "", false);
        surface.loading = true;
        surface.save_state = SaveState::Saving;
        self.editor = Some(surface);
        self.show_editor = true;
        self.profile_picker_open = false;
        self.sidebar_menu = None;
        self.pending_focus = Some(FocusTarget::Editor);
        self.confirm_clear_secret = None;
        if matches!(self.connection, ConnectionStatus::Online { .. }) {
            let rid = self.ipc.profile_read(id);
            self.track(rid, Pending::OpenEditor { id: id.to_string(), force: true });
        } else {
            if let Some(editor) = &mut self.editor {
                editor.loading = false;
                editor.save_state = SaveState::Error("Core offline".into());
            }
            self.notice_error(t("notices.core_offline_read_profile"));
        }
        cx.notify();
    }

    pub(super) fn open_new_profile_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_new_connection_editor("local", window, cx);
    }

    /// Create a new Profile draft from a built-in connection template
    /// (`local` / `ssh` / `wsl` / `telnet` / `serial`).
    pub(super) fn open_new_connection_editor(
        &mut self,
        kind: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let base = match kind {
            "ssh" => "new-ssh",
            "wsl" => "new-wsl",
            "telnet" => "new-telnet",
            "serial" => "new-serial",
            _ => "new-profile",
        };
        let id = self.unique_new_profile_id(base);
        let template = new_connection_template(&id, kind);
        let path = format!("{id}.yaml");
        self.open_new_draft_editor(&id, &path, &template, window, cx);
    }

    fn unique_new_profile_id(&self, base: &str) -> String {
        let exists = |id: &str| self.profile_summaries.iter().any(|p| p.id == id);
        if !exists(base) {
            return base.to_string();
        }
        let mut n = 2;
        loop {
            let candidate = format!("{base}-{n}");
            if !exists(&candidate) {
                return candidate;
            }
            n += 1;
        }
    }

    fn open_new_draft_editor(
        &mut self,
        id: &str,
        path: &str,
        content: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut surface = EditorSurface::new(id, path, 0, content, true);
        surface.dirty = true;
        surface.save_state = SaveState::Unsaved;
        surface.is_new = true;
        let local = local_diagnostics(content);
        surface.diagnostics_local = local;
        surface.diagnostics = merge_diagnostics(&surface.diagnostics_local, &[]);
        surface.outline = flatten_outline(outline(content));
        surface.secret_refs = secret_refs(content);
        self.editor = Some(surface);
        self.show_editor = true;
        self.profile_picker_open = false;
        self.sidebar_menu = None;
        self.confirm_clear_secret = None;
        self.pending_editor_load = Some(PendingEditorLoad {
            content: content.to_string(),
            mark: EditorLoadMark::New,
        });
        self.pending_focus = Some(FocusTarget::Editor);
        let _ = window;
        self.refresh_theme(cx);
        cx.notify();
    }

    pub(super) fn duplicate_profile(&mut self, source_id: &str, _cx: &mut Context<Self>) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_read_source"));
            return;
        }
        let rid = self.ipc.profile_read(source_id);
        self.track(rid, Pending::DuplicateFetch { source_id: source_id.to_string() });
    }

    fn validate_editor(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        if editor.loading {
            return;
        }
        let id = editor.id.clone();
        let is_new = editor.is_new;
        let local_errors = editor.diagnostics_local.iter().filter(|d| d.severity == "error").count();
        let local_warnings = editor.diagnostics_local.iter().filter(|d| d.severity == "warning").count();
        if is_new || !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_info(t_args(
                "editor.local_check",
                &[
                    ("errors", local_errors.to_string()),
                    ("warnings", local_warnings.to_string()),
                    (
                        "suffix",
                        if is_new {
                            t("editor.new_profile_after_save")
                        } else {
                            t("editor.core_offline")
                        },
                    ),
                ],
            ));
            cx.notify();
            return;
        }
        let rid = self.ipc.profile_validate(&id);
        self.track(rid, Pending::EditorValidate { id });
        cx.notify();
    }

    fn format_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        if editor.loading {
            return;
        }
        let Some(state) = &self.editor_state else {
            return;
        };
        let current = state.read(cx).value().to_string();
        match format_document(&current) {
            Ok(formatted) => {
                if formatted != current {
                    state.update(cx, |state, cx| state.replace_all(formatted.clone(), window, cx));
                    self.refresh_editor_derived(&formatted, cx);
                    if let Some(editor) = &mut self.editor {
                        editor.dirty = formatted != editor.baseline;
                        if !editor.save_state.is_conflict() {
                            editor.save_state = if editor.dirty { SaveState::Unsaved } else { SaveState::Saved };
                        }
                    }
                    self.notice_success(t("notices.format_done"));
                } else {
                    self.notice_info(t("notices.format_already"));
                }
            }
            Err(message) => self.notice_warning(message),
        }
        cx.notify();
    }

    fn save_editor(&mut self, connect: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        if editor.loading {
            return;
        }
        let id = editor.id.clone();
        let revision = editor.revision;
        let is_new = editor.is_new;
        let Some(state) = &self.editor_state else {
            return;
        };
        let content = state.read(cx).value().to_string();
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            if let Some(editor) = &mut self.editor {
                editor.save_state = SaveState::Error("Core offline".into());
            }
            self.notice_error(t("notices.core_offline_save_profile"));
            cx.notify();
            return;
        }
        // Local syntax errors block saving to avoid corrupting the file.
        let local = local_diagnostics(&content);
        if local.iter().any(|d| d.severity == "error") {
            if let Some(editor) = &mut self.editor {
                editor.diagnostics_local = local;
                editor.diagnostics = merge_diagnostics(&editor.diagnostics_local, &editor.diagnostics_core);
                editor.save_state = SaveState::Error(t("editor.syntax_error").into());
            }
            self.notice_error(t("notices.syntax_error_block_save"));
            cx.notify();
            return;
        }
        if let Some(editor) = &mut self.editor {
            editor.save_state = SaveState::Saving;
            editor.overwrite_armed = false;
        }
        let rid = if is_new {
            self.ipc.profile_save(&id, 0, &content)
        } else {
            self.ipc.profile_save(&id, revision, &content)
        };
        self.track(rid, Pending::EditorSave { id, content, connect, is_new });
        let _ = window;
        cx.notify();
    }

    fn request_conflict_reload(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        let id = editor.id.clone();
        let rid = self.ipc.profile_read(&id);
        self.track(rid, Pending::ConflictReload { id });
        cx.notify();
    }

    fn request_conflict_merge(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        let id = editor.id.clone();
        let rid = self.ipc.profile_read(&id);
        self.track(rid, Pending::ConflictMerge { id });
        cx.notify();
    }

    fn request_conflict_overwrite(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        if !editor.overwrite_armed {
            editor.overwrite_armed = true;
            self.notice_warning(t("notices.overwrite_confirm"));
            cx.notify();
            return;
        }
        editor.overwrite_armed = false;
        let id = editor.id.clone();
        let rid = self.ipc.profile_read(&id);
        self.track(rid, Pending::ConflictOverwriteFetch { id });
        cx.notify();
    }

    fn clear_secret_ref_at(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        if self.confirm_clear_secret != Some(index) {
            self.confirm_clear_secret = Some(index);
            cx.notify();
            return;
        }
        self.confirm_clear_secret = None;
        let Some(reference) = editor.secret_refs.get(index).cloned() else {
            return;
        };
        let Some(state) = &self.editor_state else {
            return;
        };
        let current = state.read(cx).value().to_string();
        let cleared = clear_secret_ref(&current, &reference);
        state.update(cx, |state, cx| state.set_value(cleared.clone(), window, cx));
        self.refresh_editor_derived(&cleared, cx);
        if let Some(editor) = &mut self.editor {
            editor.secret_refs = secret_refs(&cleared);
            editor.dirty = cleared != editor.baseline;
            if !editor.save_state.is_conflict() {
                editor.save_state = if editor.dirty { SaveState::Unsaved } else { SaveState::Saved };
            }
        }
        self.notice_info(t("notices.secret_cleared"));
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Editor derived state
    // ------------------------------------------------------------------

    fn editor_known_ids(&self, content: &str) -> KnownIds {
        let meta = parse_profile_meta(content);
        KnownIds {
            profiles: self
                .profile_summaries
                .iter()
                .map(|p| p.id.clone())
                .filter(|id| self.editor.as_ref().map(|e| e.id != *id).unwrap_or(true))
                .collect(),
            themes: self.theme_registry.ids().into_iter().map(str::to_string).collect(),
            commands: meta.quick_commands.into_iter().map(|c| c.id).collect(),
        }
    }

    fn refresh_editor_derived(&mut self, content: &str, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        let local = local_diagnostics(content);
        let core = editor.diagnostics_core.clone();
        let merged = merge_diagnostics(&local, &core);
        let outline_flat = flatten_outline(outline(content));
        let refs = secret_refs(content);
        let known = self.editor_known_ids(content);
        if let Some(editor) = &mut self.editor {
            editor.diagnostics_local = local;
            editor.diagnostics = merged.clone();
            editor.outline = outline_flat;
            editor.secret_refs = refs;
        }
        if let Some(state) = &self.editor_state {
            state.update(cx, |state, cx| {
                state.lsp_mut().completion_provider = Some(Rc::new(ProfileCompletionProvider { known }));
                state.lsp_mut().hover_provider = Some(Rc::new(ProfileHoverProvider));
                apply_editor_diagnostics(state, &merged, cx);
            });
        }
        cx.notify();
    }

    /// Manually request completion at the editor cursor (Ctrl+Space).
    fn request_editor_completion(&mut self, cx: &mut Context<Self>) {
        if self.editor.is_none() {
            return;
        }
        let Some(state_entity) = &self.editor_state else {
            return;
        };
        let (content, cursor) = {
            let state = state_entity.read(cx);
            (state.value().to_string(), state.cursor())
        };
        let known = self.editor_known_ids(&content);
        let entries = editor_logic::completion_entries(&content, cursor, &known);
        if entries.is_empty() {
            self.notice_info(t("notices.no_completion"));
            return;
        }
        let (word_start, word) = editor_logic::word_at_cursor(&content, cursor);
        let items: Vec<lsp_types::CompletionItem> = entries
            .into_iter()
            .map(|entry| lsp_types::CompletionItem {
                label: entry.label,
                detail: (!entry.detail.is_empty()).then_some(entry.detail),
                kind: Some(lsp_types::CompletionItemKind::VALUE),
                ..Default::default()
            })
            .collect();
        state_entity.update(cx, |state, cx| {
            state.present_completion_items(word_start, word.to_string(), items, cx);
        });
    }

    // ------------------------------------------------------------------
    // Tabs / sessions
    // ------------------------------------------------------------------

    pub(super) fn active_session_id(&self) -> Option<String> {
        self.tab_bar.active_tab().map(|tab| tab.session_id.clone())
    }

    pub(super) fn active_profile_id(&self) -> Option<String> {
        if self.show_editor {
            if let Some(editor) = &self.editor {
                return Some(editor.id.clone());
            }
        }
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
            self.settings.layout.bottom_bar_height as f32
        } else {
            0.0
        }
    }

    /// tmux-style session status bar below the dock (main column bottom). Stays
    /// visible when the bottom command bar is hidden.
    pub(super) fn status_bar_visible(&self) -> bool {
        !self.focus_mode && !self.show_editor && self.active_session_id().is_some()
    }

    pub(super) fn status_bar_height(&self) -> f32 {
        if self.status_bar_visible() {
            layout::STATUS_BAR_HEIGHT as f32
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
            self.notice_error("Core 离线：无法重新连接");
            return;
        }
        if !self.sessions.contains_key(session_id) {
            return;
        }
        let rid = self.ipc.session_reconnect(session_id);
        self.track(rid, Pending::SessionReconnect { session_id: session_id.to_string() });
        cx.notify();
    }

    /// Toggle live session-log recording for a session.
    pub(super) fn toggle_session_logging(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error("Core 离线：无法切换录制");
            return;
        }
        let Some(session) = self.sessions.get(session_id) else {
            return;
        };
        let next = !session.info.recording;
        let rid = self.ipc.session_logging(session_id, Some(next));
        self.track(rid, Pending::SessionLogging { session_id: session_id.to_string() });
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

    pub(super) fn selected_or_first_profile(&self) -> Option<String> {
        self.profiles
            .selected
            .clone()
            .or_else(|| self.profiles.filtered().first().map(|e| e.summary.id.clone()))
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
        self.show_editor = false;
        self.profile_picker_open = false;
        self.overflow_open = false;
        self.sidebar_menu = None;
        self.term_menu = None;
        self.sidebar_menu = None;
        if self.tab_bar.activate(&session_id) {
            if let Some(session) = self.sessions.get(&session_id) {
                let profile_id = session.info.profile_id.clone();
                self.apply_meta_for_profile(&profile_id);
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
        self.sessions.remove(session_id);
        self.tab_bar.close(session_id);
        if matches!(self.connection, ConnectionStatus::Online { .. }) {
            let rid = self.ipc.session_close(session_id);
            self.track(rid, Pending::SessionClose { session_id: session_id.to_string() });
        }
        if self.tab_bar.active_index.is_none() {
            if self.editor.is_some() && self.show_editor {
                self.pending_focus = Some(FocusTarget::Editor);
            } else {
                self.show_editor = false;
                self.pending_focus = Some(FocusTarget::Terminal);
            }
        }
        if self.show_editor {
            self.focus_editor(window, cx);
        } else {
            self.focus_terminal(window, cx);
        }
        self.refresh_theme(cx);
        self.sync_core_focus();
        self.sync_open_profiles(cx);
        cx.notify();
    }

    fn close_active_surface(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_editor {
            self.close_editor(window, cx);
            return;
        }
        if let Some(id) = self.active_session_id() {
            self.close_session(&id, window, cx);
        }
    }

    pub(super) fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_editor = false;
        self.editor = None;
        self.confirm_clear_secret = None;
        self.pending_focus = Some(FocusTarget::Terminal);
        self.refresh_theme(cx);
        self.focus_terminal(window, cx);
        cx.notify();
    }

    fn switch_surface(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let session_ids: Vec<String> = self.tab_bar.tabs.iter().map(|t| t.session_id.clone()).collect();
        if let Some(id) = session_ids.get(index) {
            if self.tab_bar.activate(id) {
                self.show_editor = false;
                self.profile_picker_open = false;
                if let Some(profile_id) = self.sessions.get(id).map(|s| s.info.profile_id.clone()) {
                    self.apply_meta_for_profile(&profile_id);
                }
                self.focus_terminal(window, cx);
                self.refresh_theme(cx);
                self.sync_core_focus();
            }
        } else if index == session_ids.len() && self.editor.is_some() {
            self.show_editor = true;
            self.profile_picker_open = false;
            self.focus_editor(window, cx);
            self.refresh_theme(cx);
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
                shape_cache: Rc::new(RefCell::new(
                    crate::terminal_element::TerminalShapeCache::default(),
                )),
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
            self.show_editor = false;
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
                .keys()
                .filter(|id| !listed.contains(*id))
                .cloned()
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
        if let Some(meta) = self.profile_meta.get(profile_id).cloned() {
            self.quick_bar.set_chips(meta.quick_commands);
            self.applied_chip = None;
        } else if profile_id != "global" {
            // Meta not loaded yet: clear stale chips from the previous profile.
            self.quick_bar.set_chips(Vec::new());
            self.applied_chip = None;
        }
    }

    fn push_recent(&mut self, profile_id: &str) {
        if profile_id == "global" {
            return;
        }
        self.recent_profiles.retain(|id| id != profile_id);
        self.recent_profiles.insert(0, profile_id.to_string());
        self.recent_profiles.truncate(8);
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
        if let Some(session) = self.sessions.get_mut(&delta.session_id) {
            if session.has_snapshot {
                if delta.seq <= session.grid.seq() {
                    // Stale replay from before the snapshot; ignore.
                } else if delta.seq > session.grid.seq().saturating_add(1) {
                    need_snapshot = true;
                } else if session.grid.apply_delta(delta).is_err() {
                    need_snapshot = true;
                } else {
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
        let desired: Vec<String> = if self.show_editor {
            Vec::new()
        } else {
            self.active_session_id()
                .filter(|id| self.sessions.contains_key(id))
                .into_iter()
                .collect()
        };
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
        let mut items: Vec<PickerItem> = Vec::new();
        for summary in &self.profile_summaries {
            let meta = self.profile_meta.get(&summary.id);
            let badge = meta
                .and_then(|m| m.badge())
                .map(str::to_string)
                .unwrap_or_else(|| entry_badge_for_kind(&summary.kind).to_string());
            let group = self.picker_group_for(summary, meta);
            items.push(PickerItem {
                id: summary.id.clone(),
                name: summary.name.clone(),
                badge,
                group,
                favorite: summary.favorite || self.profiles.favorites.contains(&summary.id),
                status: if summary.diagnostic_error_count > 0 {
                    "error".into()
                } else if summary.diagnostic_warning_count > 0 {
                    "warning".into()
                } else {
                    "ok".into()
                },
            });
        }
        self.picker.set_items(items);
    }

    fn picker_group_for(&self, summary: &ProfileSummary, meta: Option<&ProfileMeta>) -> PickerGroup {
        if self.recent_profiles.iter().any(|id| id == &summary.id) {
            return PickerGroup::Recent;
        }
        if summary.favorite || self.profiles.favorites.contains(&summary.id) {
            return PickerGroup::Favorites;
        }
        match meta.and_then(|m| m.connection_type.as_deref()) {
            Some("ssh") => PickerGroup::Ssh,
            Some("serial") | Some("telnet") => PickerGroup::Remote,
            Some("wsl") | Some("local") => PickerGroup::Local,
            None => {
                if matches!(summary.kind.as_str(), "local" | "wsl" | "ssh" | "serial" | "telnet") {
                    match summary.kind.as_str() {
                        "ssh" => PickerGroup::Ssh,
                        "serial" | "telnet" => PickerGroup::Remote,
                        _ => PickerGroup::Local,
                    }
                } else {
                    PickerGroup::Local
                }
            }
            _ => PickerGroup::Other,
        }
    }

    pub(super) fn toggle_favorite(&mut self, profile_id: &str) {
        let now_favorite = self.profiles.toggle_favorite(profile_id);
        if now_favorite {
            if !self.profiles.favorites.iter().any(|id| id == profile_id) {
                self.profiles.favorites.push(profile_id.to_string());
            }
        } else {
            self.profiles.favorites.retain(|id| id != profile_id);
        }
        if let Some(summary) = self.profile_summaries.iter_mut().find(|p| p.id == profile_id) {
            summary.favorite = now_favorite;
        }
        self.rebuild_picker_items();
    }

    pub(super) fn cancel_pending_profile_click(&mut self) {
        self.profile_click_seq = self.profile_click_seq.wrapping_add(1);
        self.profile_pending_click = None;
    }

    pub(super) fn on_profile_row_click(
        &mut self,
        profile_id: String,
        click_count: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.profiles.select(Some(&profile_id));
        self.sidebar_menu = None;
        if click_count >= 2 {
            // Double click: edit the Profile (cancel the deferred connect).
            self.cancel_pending_profile_click();
            self.open_profile_editor(&profile_id, cx);
            cx.notify();
            return;
        }
        // Single click: connect. Defer briefly so a double click can cancel it.
        self.profile_click_seq = self.profile_click_seq.wrapping_add(1);
        let generation = self.profile_click_seq;
        self.profile_pending_click = Some((profile_id.clone(), generation));
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(230))
                .await;
            this.update(cx, |app, cx| {
                if app.profile_pending_click.as_ref()
                    == Some(&(profile_id.clone(), generation))
                {
                    app.profile_pending_click = None;
                    app.open_session_for_profile(&profile_id, cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn on_profile_right_click(
        &mut self,
        profile_id: String,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.profiles.select(Some(&profile_id));
        self.cancel_pending_profile_click();
        self.sidebar_menu = Some(SidebarMenu {
            profile_id,
            x: f32::from(event.position.x),
            y: f32::from(event.position.y),
        });
        self.bottom_menu_open = false;
        cx.notify();
    }

    pub(super) fn on_profile_menu_action(
        &mut self,
        action: dotterm_ui_kit::ProfileMenuAction,
        profile_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_menu = None;
        match action {
            dotterm_ui_kit::ProfileMenuAction::Connect => {
                self.open_session_for_profile(&profile_id, cx);
            }
            dotterm_ui_kit::ProfileMenuAction::Edit => self.open_profile_editor(&profile_id, cx),
            dotterm_ui_kit::ProfileMenuAction::Duplicate => self.duplicate_profile(&profile_id, cx),
            dotterm_ui_kit::ProfileMenuAction::ToggleFavorite => self.toggle_favorite(&profile_id),
            dotterm_ui_kit::ProfileMenuAction::SetDefault => {
                let already = self.settings.layout.default_profile.as_deref() == Some(profile_id.as_str());
                self.settings.layout.default_profile = Some(profile_id.clone());
                self.mark_settings_dirty();
                self.save_settings_now(cx);
                let name = self.profile_display_name(&profile_id);
                if already {
                    self.notice_info(t_args(
                        "notices.default_terminal_named",
                        &[("name", name.clone())],
                    ));
                } else {
                    self.notice_success(t_args(
                        "notices.set_default_terminal_named",
                        &[("name", name)],
                    ));
                }
            }
        }
        // Closing the context-menu overlay removes the focused menu item;
        // restore keyboard focus so shortcuts keep working immediately.
        self.focus_terminal(window, cx);
        cx.notify();
    }

    pub(super) fn assign_group(&mut self, profile_id: &str, group: Option<String>) {
        self.profiles.assign_group(profile_id, group);
        self.rebuild_picker_items();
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
        // Plain quick command: send immediately (like pressing its chip).
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_send"));
            cx.notify();
            return;
        }
        let Some(active_id) = self.active_session_id() else {
            self.notice_warning(t("notices.no_active_session_open_profile"));
            cx.notify();
            return;
        };
        let profile_id = self
            .sessions
            .get(&active_id)
            .map(|s| s.info.profile_id.clone())
            .or_else(|| self.profiles.selected.clone())
            .unwrap_or_default();
        let target = chip.target.unwrap_or(Target::Active);
        let cmd_target = match target {
            Target::Active => Target::Session(active_id.clone()),
            other => other,
        };
        if is_builtin {
            let bytes = encode_command_input(&chip.template);
            let rid = self.ipc.session_input(&active_id, cmd_target, &bytes);
            self.track(rid, Pending::SessionInput { session_id: active_id });
        } else {
            let rid = self.ipc.command_run(&profile_id, &chip.id, BTreeMap::new(), cmd_target);
            self.track(rid, Pending::CommandRun);
        }
        self.command_history.record(&chip.template);
        self.applied_chip = None;
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Theme and settings
    // ------------------------------------------------------------------

    fn resolve_base_theme_id(&self) -> String {
        if self.theme_registry.get(&self.base_theme_id).is_some() {
            self.base_theme_id.clone()
        } else {
            "graphite-dark".to_string()
        }
    }

    fn resolve_active_theme_id(&self) -> String {
        let base = self.resolve_base_theme_id();
        let override_id = if self.show_editor {
            self.editor
                .as_ref()
                .and_then(|e| self.profile_meta.get(&e.id))
                .and_then(|m| m.theme.clone())
        } else {
            self.active_profile_id()
                .and_then(|id| self.profile_meta.get(&id))
                .and_then(|m| m.theme.clone())
        };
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
            self.apply_editor_theme(cx);
            self.cached_metrics = None;
            cx.notify();
        }
    }

    fn apply_editor_theme(&mut self, cx: &mut Context<Self>) {
        let style = editor_style(&self.theme);
        if let Some(state) = &self.editor_state {
            state.update(cx, |state, cx| {
                state.set_editor_style(style);
                state.refresh(cx);
            });
        }
    }

    pub(super) fn mark_settings_dirty(&mut self) {
        self.settings_dirty = true;
        self.settings_save_at = Some(Instant::now());
    }

    pub(super) fn save_settings_now(&mut self, cx: &mut Context<Self>) {
        if !self.settings_dirty || self.settings_save_in_flight {
            return;
        }
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            return;
        }
        let Some(doc) = &self.global_doc else {
            return;
        };
        let base_theme = self.resolve_base_theme_id();
        let mut content = patch_global_workspace(&doc.content, &self.settings.layout);
        content = patch_global_theme(&content, &base_theme);
        if content == doc.content {
            self.settings_dirty = false;
            return;
        }
        let revision = doc.revision;
        let rid = self.ipc.profile_save("global", revision, &content);
        self.settings_save_in_flight = true;
        self.track(
            rid,
            Pending::GlobalSave {
                content,
                layout: self.settings.layout.clone(),
                theme: base_theme,
            },
        );
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Notices
    // ------------------------------------------------------------------

    pub(super) fn notice_info(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice { text: text.into(), kind: NoticeKind::Info });
    }

    pub(super) fn notice_success(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice { text: text.into(), kind: NoticeKind::Success });
    }

    pub(super) fn notice_warning(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice { text: text.into(), kind: NoticeKind::Warning });
    }

    pub(super) fn notice_error(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice { text: text.into(), kind: NoticeKind::Error });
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
                self.pending.remove(&id);
                if !message.is_empty() {
                    self.notice_error(message);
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
                crate::core_launch::fatal_error_dialog(
                    "Dotterm",
                    &t_args("notices.core_connect_failed_exit", &[("reason", reason)]),
                );
                std::process::exit(1);
            }
            ConnectionStatus::Connecting => {
                self.data_plane_supported = false;
                self.data_plane_attached.clear();
                self.connection = status;
                self.pending.clear();
                self.settings_save_in_flight = false;
                self.stats_in_flight = false;
                self.stats_last_poll = None;
            }
        }
        self.refresh_theme(cx);
    }

    fn bootstrap_requests(&mut self) {
        let rid = self.ipc.profile_list();
        self.track(rid, Pending::Profiles);
        let rid = self.ipc.session_list();
        self.track(rid, Pending::Sessions);
        let rid = self.ipc.plugin_list();
        self.track(rid, Pending::PluginList);
        let rid = self.ipc.profile_watch();
        self.track(rid, Pending::Ignore);
        if self.global_doc.is_none() && !self.pending.values().any(|p| matches!(p, Pending::GlobalRead)) {
            let rid = self.ipc.profile_read("global");
            self.track(rid, Pending::GlobalRead);
        }
        let subscriptions: Vec<(String, u64)> = self
            .sessions
            .iter_mut()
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
            Response::Ok => {
                if let Pending::SessionSubscribe { session_id } = pending {
                    if let Some(session) = self.sessions.get_mut(&session_id) {
                        session.subscribed = true;
                    }
                }
            }
            Response::Error { code, message } => self.handle_error_response(pending, &code, &message, cx),
            Response::Hello { .. } => {}
            Response::Status { .. } => {}
            Response::Profiles(list) => self.handle_profiles(list, cx),
            Response::Profile(doc) => self.handle_profile_document(doc, pending, cx),
            Response::Diagnostics(diagnostics) => {
                let views: Vec<DiagnosticView> = diagnostics.iter().map(diagnostic_view).collect();
                if let Pending::EditorValidate { id } = pending {
                    if let Some(editor) = &mut self.editor {
                        if editor.id == id {
                            editor.diagnostics_core = views;
                            let core = editor.diagnostics_core.clone();
                            editor.diagnostics = merge_diagnostics(&editor.diagnostics_local, &core);
                            let merged = editor.diagnostics.clone();
                            if let Some(state) = &self.editor_state {
                                state.update(cx, |state, cx| apply_editor_diagnostics(state, &merged, cx));
                            }
                        }
                    }
                }
            }
            Response::Saved { revision } => self.handle_saved(pending, revision, cx),
            Response::Session(info) => {
                let profile_id = info.profile_id.clone();
                self.failed_open = None;
                self.absorb_session(info, true, cx);
                self.show_editor = false;
                self.profile_picker_open = false;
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
            Response::McpStatus { .. } | Response::McpResult(_) => {}
            Response::DataPlane(_) => {}
            Response::PluginList { plugins } => {
                self.plugins = plugins;
                if self.plugin_toolbar_items().is_empty() {
                    self.plugin_menu_open = false;
                }
            }
            Response::PluginAction(result) => {
                if !result.ok {
                    if let Some(message) = result.message {
                        self.notice_error(message);
                    } else {
                        self.notice_error(t_args(
                            "notices.plugin_action_failed",
                            &[("action", result.action_id)],
                        ));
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
            Pending::Ignore => {}
            // Plugin list is optional (older Core without plugin capability) and
            // must never surface an error notice in the terminal UI.
            Pending::PluginList => {}
            Pending::PluginAction { action_id, .. } => {
                self.notice_error(t_args(
                    "notices.plugin_action_failed",
                    &[("action", action_id)],
                ));
            }
            // Shared-memory attach failed: stay on JSON deltas silently.
            Pending::DataPlaneAttach { .. } => {}
            Pending::OpenEditor { .. } => {
                let still_loading = self.editor.as_ref().map(|e| e.loading).unwrap_or(false);
                if still_loading {
                    if let Some(editor) = &mut self.editor {
                        editor.loading = false;
                        editor.save_state = SaveState::Error(message.to_string());
                    }
                    self.notice_error(t_args("notices.profile_read_failed", &[("message", message.to_string())]));
                } else {
                    self.notice_warning(t_args("notices.profile_not_loaded", &[("message", message.to_string())]));
                }
            }
            Pending::EditorSave { id, content, connect, is_new } => {
                if code == "revision_conflict" {
                    if let Some(editor) = &mut self.editor {
                        if editor.id == id {
                            editor.save_state = SaveState::Conflict;
                            editor.overwrite_armed = false;
                        }
                    }
                    self.notice_warning(t("notices.save_conflict_global"));
                } else if is_new && code == "not_found" {
                    // Core has no create RPC yet: write the new file into the
                    // user Profile directory (Core's watcher loads it).
                    self.finish_new_profile_file(&id, &content, connect, cx);
                } else if let Some(editor) = &mut self.editor {
                    if editor.id == id {
                        editor.save_state = SaveState::Error(message.to_string());
                    }
                    self.notice_error(t_args(
                        "notices.save_failed_code",
                        &[("code", code.to_string()), ("message", message.to_string())],
                    ));
                }
            }
            Pending::GlobalSave { .. } => {
                self.settings_save_in_flight = false;
                if code == "builtin_read_only" {
                    // No user global.yaml yet: degrade to in-memory settings
                    // instead of retrying forever.
                    self.settings_dirty = false;
                    self.notice_info(t("notices.global_builtin_readonly"));
                } else {
                    self.notice_warning(t_args(
                        "notices.layout_save_conflict",
                        &[("message", message.to_string())],
                    ));
                    let rid = self.ipc.profile_read("global");
                    self.track(rid, Pending::GlobalRead);
                }
            }
            Pending::SessionOpen { profile_id } => {
                // The centered failure card shows profile id + reason; no toast needed.
                let _ = code;
                self.failed_open = Some((profile_id.clone(), message.to_string()));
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
                self.notice_error(format!("重新连接失败（{code}）：{message}"));
            }
            Pending::SessionLogging { .. } => {
                self.notice_error(format!("录制切换失败（{code}）：{message}"));
            }
            Pending::SessionStats { .. } => {
                self.stats_in_flight = false;
            }
            Pending::QuickCommandFetch { profile_id, .. } => {
                let msg = t_args(
                    "notices.read_profile_for_quick_failed",
                    &[("profile", profile_id.clone()), ("message", message.to_string())],
                );
                if let Some(dialog) = self.quick_dialog.as_mut() {
                    dialog.busy = false;
                    dialog.error = Some(msg.clone());
                } else {
                    self.notice_error(msg);
                }
            }
            Pending::QuickCommandSave { .. } => {
                let msg = t_args("notices.save_quick_failed", &[("message", message.to_string())]);
                if let Some(dialog) = self.quick_dialog.as_mut() {
                    dialog.busy = false;
                    dialog.error = Some(msg.clone());
                } else {
                    self.notice_error(msg);
                }
            }
            Pending::DuplicateFetch { .. } => {
                self.notice_error(t_args("notices.duplicate_failed", &[("message", message.to_string())]));
            }
            Pending::EditorValidate { id } => {
                let _ = id;
                self.notice_warning(t_args(
                    "notices.validate_failed_code",
                    &[("code", code.to_string()), ("message", message.to_string())],
                ));
            }
            _ => {
                self.notice_error(format!("{code}: {message}"));
            }
        }
    }

    fn finish_new_profile_file(
        &mut self,
        id: &str,
        content: &str,
        connect: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = editor_logic::default_user_profiles_dir() else {
            self.notice_error(t("notices.no_home_dir"));
            return;
        };
        match editor_logic::write_new_profile_file(&dir, id, content) {
            Ok(path) => {
                self.notice_success(t_args(
                    "notices.new_profile_written",
                    &[("path", path.display().to_string())],
                ));
                if let Some(editor) = &mut self.editor {
                    editor.is_new = false;
                    editor.dirty = false;
                    editor.save_state = SaveState::Saved;
                    editor.path = path.to_string_lossy().into_owned();
                    editor.baseline = content.to_string();
                }
                let id_owned = id.to_string();
                let connect_now = connect;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(650)).await;
                    this.update(cx, |app, cx| {
                        let rid = app.ipc.profile_list();
                        app.track(rid, Pending::Profiles);
                        let rid = app.ipc.profile_read(&id_owned);
                        app.track(
                            rid,
                            Pending::OpenEditor { id: id_owned.clone(), force: true },
                        );
                        if connect_now {
                            app.open_session_for_profile(&id_owned, cx);
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            Err(e) => {
                if let Some(editor) = &mut self.editor {
                    editor.save_state = SaveState::Error(e.to_string());
                }
                self.notice_error(t_args(
                    "notices.write_new_profile_failed",
                    &[("error", e.to_string())],
                ));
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
    /// `workspace.default_profile` when it still exists, otherwise the
    /// built-in `local-default`, otherwise the first discovered terminal.
    pub(super) fn resolve_default_profile(&self) -> Option<String> {
        if let Some(id) = self.settings.layout.default_profile.as_deref() {
            if self.profile_summaries.iter().any(|p| p.id == id) {
                return Some(id.to_string());
            }
        }
        if self.profile_summaries.iter().any(|p| p.id == "local-default") {
            return Some("local-default".to_string());
        }
        self.profile_summaries.first().map(|p| p.id.clone())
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
        if self.pending.values().any(|p| matches!(p, Pending::SessionOpen { .. })) {
            return;
        }
        self.startup_open_checked = true;
        if !self.sessions.is_empty() {
            // Core already holds sessions (e.g. GUI was restarted while Core
            // kept running): adopt them and mirror their profiles.
            self.sync_open_profiles(cx);
            return;
        }
        let existing: HashSet<String> =
            self.profile_summaries.iter().map(|p| p.id.clone()).collect();
        let mut desired: Vec<String> = self
            .settings
            .layout
            .open_profiles
            .iter()
            .filter(|id| existing.contains(*id))
            .cloned()
            .collect();
        if desired.is_empty() {
            if let Some(default) = self.resolve_default_profile() {
                desired.push(default);
            }
        }
        for profile_id in desired {
            self.open_session_for_profile(&profile_id, cx);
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
        let doc_id = doc.id.clone();
        if doc_id == "global" {
            let parsed = parse_global_settings(&doc.content);
            // Hot-switch UI language without restart (docs/16-i18n.md).
            apply_locale(parsed.locale.as_deref());
            self.settings.highlights = parse_global_highlights(&doc.content);
            self.highlight_cache.invalidate();
            self.keymap_bindings = KeymapBindings::from_profile(&parsed.keymap_bindings);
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
                if !self.settings_loaded {
                    let parsed = parse_global_settings(&doc.content);
                    self.base_theme_id = parsed.theme.clone().unwrap_or_else(|| "graphite-dark".into());
                    let layout = parsed.layout.clone();
                    self.settings = parsed;
                    self.settings_loaded = true;
                    if !self.settings.layout.sidebar_collapsed {
                        self.settings.layout = layout;
                    }
                    self.theme_id.clear();
                    self.refresh_theme(cx);
                    self.sync_command_rows(cx);
                }
                self.global_doc = Some(doc);
                if self.settings_dirty {
                    self.save_settings_now(cx);
                }
                self.maybe_restore_startup_sessions(cx);
            }
            Pending::GlobalSave { .. } => {}
            Pending::ThemeDoc { id } => {
                if self.theme_registry.get(&id).is_none() {
                    let _ = self.theme_registry.register_yaml(&doc.content);
                }
                if id == self.base_theme_id || id == self.theme_id {
                    self.theme_id.clear();
                    self.refresh_theme(cx);
                }
                self.rebuild_picker_items();
            }
            Pending::OpenEditor { id, force } => {
                let same = self
                    .editor
                    .as_ref()
                    .map(|e| e.id == id && !e.loading)
                    .unwrap_or(false);
                let dirty = self.editor.as_ref().map(|e| e.dirty).unwrap_or(false);
                let should_load = if same {
                    if force && dirty {
                        self.notice_warning(t("notices.unsaved_cancel_reload"));
                        false
                    } else {
                        // Reload clean documents on explicit reload / external change.
                        force
                    }
                } else {
                    true
                };
                if should_load {
                    let baseline = doc.content.clone();
                    let local = local_diagnostics(&doc.content);
                    let mut surface = EditorSurface::new(
                        &doc.id,
                        &doc.path,
                        doc.revision,
                        &baseline,
                        false,
                    );
                    surface.diagnostics_local = local;
                    surface.diagnostics = merge_diagnostics(&surface.diagnostics_local, &[]);
                    surface.outline = flatten_outline(outline(&doc.content));
                    surface.secret_refs = secret_refs(&doc.content);
                    self.editor = Some(surface);
                    self.pending_editor_load = Some(PendingEditorLoad {
                        content: doc.content.clone(),
                        mark: EditorLoadMark::Fresh,
                    });
                    self.pending_focus = Some(FocusTarget::Editor);
                    self.show_editor = true;
                    self.apply_meta_for_profile(&doc.id);
                    if matches!(self.connection, ConnectionStatus::Online { .. }) {
                        let rid = self.ipc.profile_validate(&doc.id);
                        self.track(rid, Pending::EditorValidate { id: doc.id.clone() });
                    }
                    self.refresh_theme(cx);
                }
            }
            Pending::ConflictReload { id } => {
                if let Some(editor) = &mut self.editor {
                    if editor.id == id {
                        editor.revision = doc.revision;
                        editor.baseline = doc.content.clone();
                        editor.dirty = false;
                        editor.loading = false;
                        editor.save_state = SaveState::Saved;
                        editor.overwrite_armed = false;
                        editor.diagnostics_core.clear();
                        self.pending_editor_load = Some(PendingEditorLoad {
                            content: doc.content.clone(),
                            mark: EditorLoadMark::Fresh,
                        });
                        self.notice_info(t("notices.reloaded"));
                    }
                }
            }
            Pending::ConflictMerge { id } => {
                let ours = self
                    .editor_state
                    .as_ref()
                    .map(|s| s.read(cx).value().to_string())
                    .unwrap_or_default();
                if let Some(editor) = &mut self.editor {
                    if editor.id == id {
                        let MergeOutcome { text, conflicts } =
                            three_way_merge(&editor.baseline, &ours, &doc.content);
                        editor.revision = doc.revision;
                        editor.baseline = doc.content.clone();
                        editor.dirty = true;
                        editor.save_state = SaveState::Unsaved;
                        editor.overwrite_armed = false;
                        editor.diagnostics_core.clear();
                        self.pending_editor_load = Some(PendingEditorLoad {
                            content: text,
                            mark: EditorLoadMark::Merge,
                        });
                        if conflicts > 0 {
                            self.notice_warning(t_args(
                                "notices.merged_conflicts",
                                &[("count", conflicts.to_string())],
                            ));
                        } else {
                            self.notice_success(t("notices.merged_auto"));
                        }
                    }
                }
            }
            Pending::ConflictOverwriteFetch { id } => {
                let content = self
                    .editor_state
                    .as_ref()
                    .map(|s| s.read(cx).value().to_string())
                    .unwrap_or_default();
                if matches!(self.connection, ConnectionStatus::Online { .. }) {
                    let rid = self.ipc.profile_save(&id, doc.revision, &content);
                    self.track(
                        rid,
                        Pending::EditorSave { id, content, connect: false, is_new: false },
                    );
                    if let Some(editor) = &mut self.editor {
                        editor.save_state = SaveState::Saving;
                    }
                }
            }
            Pending::DuplicateFetch { source_id } => {
                // Window is not available here; the draft is created on the
                // next render through a pending duplicate request.
                let new_id = self.unique_new_profile_id(&format!("{source_id}-copy"));
                let content = replace_profile_id(&doc.content, &new_id);
                let path = format!("{new_id}.yaml");
                let mut surface = EditorSurface::new(&new_id, &path, 0, "", true);
                let local = local_diagnostics(&content);
                surface.diagnostics_local = local;
                surface.diagnostics = merge_diagnostics(&surface.diagnostics_local, &[]);
                surface.outline = flatten_outline(outline(&content));
                surface.secret_refs = secret_refs(&content);
                self.editor = Some(surface);
                self.show_editor = true;
                self.sidebar_menu = None;
                self.pending_editor_load = Some(PendingEditorLoad {
                    content,
                    mark: EditorLoadMark::New,
                });
                self.pending_focus = Some(FocusTarget::Editor);
                self.refresh_theme(cx);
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
                        self.notice_warning(msg);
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
                            self.notice_error(msg);
                        }
                    }
                }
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
            Pending::GlobalSave { content, layout, theme } => {
                if let Some(doc) = &mut self.global_doc {
                    doc.revision = revision;
                    doc.content = content.clone();
                }
                self.settings.highlights = parse_global_highlights(&content);
                self.highlight_cache.invalidate();
                self.settings_save_in_flight = false;
                if self.settings.layout != layout || self.resolve_base_theme_id() != theme {
                    // More changes arrived while saving.
                    self.settings_dirty = true;
                    self.save_settings_now(cx);
                } else {
                    self.settings_dirty = false;
                }
            }
            Pending::EditorSave { id, content, connect, is_new } => {
                if id == "global" {
                    self.settings.highlights = parse_global_highlights(&content);
                    self.highlight_cache.invalidate();
                }
                if let Some(editor) = &mut self.editor {
                    if editor.id == id {
                        editor.revision = revision;
                        editor.baseline = content.clone();
                        editor.save_state = SaveState::Saved;
                        editor.overwrite_armed = false;
                        editor.path = if is_new {
                            editor.path.clone()
                        } else {
                            editor.path.clone()
                        };
                        let current = self
                            .editor_state
                            .as_ref()
                            .map(|s| s.read(cx).value().to_string())
                            .unwrap_or_else(|| content.clone());
                        editor.dirty = current != content;
                        if editor.dirty {
                            editor.save_state = SaveState::Unsaved;
                        }
                    }
                }
                let rid = self.ipc.profile_validate(&id);
                self.track(rid, Pending::EditorValidate { id: id.clone() });
                let rid = self.ipc.profile_read(&id);
                self.track(rid, Pending::ProfileMeta { id: id.clone() });
                let rid = self.ipc.profile_list();
                self.track(rid, Pending::Profiles);
                self.notice_success(t_args(
                    "notices.saved_id_revision",
                    &[
                        ("id", id.to_string()),
                        ("revision", revision.to_string()),
                    ],
                ));
                if connect {
                    let rid = self.ipc.session_open(&id);
                    self.track(rid, Pending::SessionOpen { profile_id: id });
                }
            }
            Pending::QuickCommandSave { profile_id, command_id } => {
                if self
                    .quick_dialog
                    .as_ref()
                    .is_some_and(|dialog| dialog.profile_id == profile_id)
                {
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
                self.notice_success(t_args(
                    "notices.saved_quick_command",
                    &[("command", command_id.to_string())],
                ));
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
                    // Hot-reload global display settings (e.g. logging.highlights).
                    let rid = self.ipc.profile_read("global");
                    self.track(rid, Pending::GlobalRead);
                }
                let active_or_selected = self.active_profile_id().as_deref() == Some(id.as_str())
                    || self.profiles.selected.as_deref() == Some(id.as_str());
                let editor_open = self
                    .editor
                    .as_ref()
                    .map(|e| e.id == id && !e.loading && !e.dirty)
                    .unwrap_or(false);
                if active_or_selected || editor_open {
                    let rid = self.ipc.profile_read(&id);
                    if editor_open && self.show_editor {
                        self.track(rid, Pending::OpenEditor { id: id.clone(), force: true });
                    } else {
                        self.track(rid, Pending::ProfileMeta { id: id.clone() });
                    }
                    if editor_open && self.show_editor {
                        let rid = self.ipc.profile_read(&id);
                        self.track(rid, Pending::ProfileMeta { id });
                    }
                }
            }
            Event::ProfileDiagnostics { id, diagnostics } => {
                let views: Vec<DiagnosticView> = diagnostics.iter().map(diagnostic_view).collect();
                if let Some(editor) = &mut self.editor {
                    if editor.id == id && !editor.dirty && !editor.loading {
                        editor.diagnostics_core = views;
                        let merged = merge_diagnostics(&editor.diagnostics_local, &editor.diagnostics_core);
                        editor.diagnostics = merged.clone();
                        if let Some(state) = &self.editor_state {
                            state.update(cx, |state, cx| apply_editor_diagnostics(state, &merged, cx));
                        }
                    }
                }
            }
            Event::SessionCreated(info) => {
                self.absorb_session(info, false, cx);
            }
            Event::SessionStateChanged { session_id, state } => {
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    session.info.state = state.clone();
                    // No technical debug text in the UI; the status bar and
                    // session toolbar express the state itself.
                    session.last_error = None;
                }
                self.tab_bar.set_state(&session_id, state);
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
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    session.title = Some(title.clone());
                }
                if let Some(tab) = self.tab_bar.tabs.iter_mut().find(|t| t.session_id == session_id) {
                    if !title.is_empty() {
                        tab.name = title;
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
                self.notice_warning(t("notices.core_shutting_down"));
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
        }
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

    /// Terminal inner padding for the active Profile (`appearance.padding`, 0–64 px).
    pub(super) fn active_terminal_padding(&self) -> f32 {
        effective_terminal_padding(self.active_appearance().as_ref())
    }

    /// Terminal surface background opacity for the active Profile (0.5–1.0).
    pub(super) fn active_terminal_opacity(&self) -> f32 {
        effective_terminal_opacity(self.active_appearance().as_ref())
    }

    pub(super) fn measure_metrics(&mut self, window: &mut Window) -> TerminalMetrics {
        let spec = self.terminal_font_spec();
        let scale = window.scale_factor();
        let key = format!(
            "{}|{}|{}|{}|{:.3}",
            spec.family,
            spec.size,
            spec.line_height_ratio,
            spec.fallbacks.join(","),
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
        let sidebar = if self.focus_mode {
            0.0
        } else {
            self.settings.layout.effective_sidebar_width() as f32
        };
        let bottom = self.bottom_chrome_height();
        let main_w = (vw - sidebar).max(1.0);
        let main_h = (vh - TOP_BAR_HEIGHT - bottom).max(1.0);
        let pad = self.active_terminal_padding();
        let content_w = (main_w - pad * 2.0).max(1.0);
        let content_h = (main_h - pad * 2.0).max(1.0);
        let (cols, rows) = metrics.grid_size_for(px(content_w), px(content_h));
        self.term_geometry = TermGeometry {
            origin_x: sidebar + pad,
            origin_y: TOP_BAR_HEIGHT + pad,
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
            .filter(|(_, session)| session.sent_size != Some((cols, rows)))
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
        if let Some(load) = self.pending_editor_load.take() {
            if let Some(state_entity) = &self.editor_state {
                let theme = self.theme.clone();
                let known = self.editor_known_ids(&load.content);
                let content = load.content.clone();
                let style = editor_style(&theme);
                state_entity.update(cx, |state, cx| {
                    state.set_highlighter("yaml", cx);
                    state.set_editor_style(style);
                    state.lsp_mut().completion_provider = Some(Rc::new(ProfileCompletionProvider { known }));
                    state.lsp_mut().hover_provider = Some(Rc::new(ProfileHoverProvider));
                    state.set_value(content.clone(), window, cx);
                    state.refresh(cx);
                });
                if let Some(editor) = &mut self.editor {
                    editor.loading = false;
                    match load.mark {
                        EditorLoadMark::Fresh => {
                            editor.dirty = false;
                            editor.save_state = SaveState::Saved;
                        }
                        EditorLoadMark::New => {
                            editor.dirty = true;
                            editor.save_state = SaveState::Unsaved;
                        }
                        EditorLoadMark::Merge => {
                            editor.dirty = true;
                            editor.save_state = SaveState::Unsaved;
                        }
                    }
                }
                let content_for_derived = load.content.clone();
                self.refresh_editor_derived(&content_for_derived, cx);
            }
            self.pending_focus = Some(FocusTarget::Editor);
        }
        if let Some(target) = self.pending_focus.take() {
            if matches!(target, FocusTarget::Editor) && self.show_editor {
                self.focus_editor(window, cx);
            } else if matches!(target, FocusTarget::Terminal) && !self.show_editor {
                if self.terminal_focus.is_some() {
                    self.focus_terminal(window, cx);
                }
            } else if !matches!(target, FocusTarget::None) {
                self.set_focus(target, window, cx);
            }
        }
    }

    pub(super) fn flush_pending_settings(&mut self, cx: &mut Context<Self>) {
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

fn flatten_outline(nodes: Vec<editor_logic::OutlineNode>) -> Vec<FlatOutline> {
    flatten_outline_nodes(&nodes)
}
// Keep the helper import referenced for the sidebar/editor modules.
#[allow(unused_imports)]
use crate::quickbar_logic::draft_args_hint as _draft_args_hint_import;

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
        if let Some(session) = self.sessions.get_mut(&session_id) {
            if session.grid.scroll_offset() > 0 {
                session.grid.scroll_to_bottom();
                needs_notify = true;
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
        !self.show_editor
            && matches!(self.connection, ConnectionStatus::Online { .. })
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
    let socket = dotterm_ipc::resolve_socket_name(None);
    if let Err(err) = crate::core_launch::ensure_core_ready(&socket) {
        crate::core_launch::fatal_error_dialog(
            &t("notices.startup_failed_title"),
            &t_args("notices.startup_failed_body", &[("error", err)]),
        );
        std::process::exit(1);
    }
    application().run(|cx: &mut App| {
        gpui_kit::init(cx);
        // Command-bar key bindings override the textarea's cursor movement for
        // Up/Down/Esc only while focus is inside the bottom input (its wrapper
        // carries the `CommandBar` key context).
        cx.bind_keys([
            gpui::KeyBinding::new("up", CommandBarHistoryPrevious, Some("CommandBar > Input")),
            gpui::KeyBinding::new("down", CommandBarHistoryNext, Some("CommandBar > Input")),
            gpui::KeyBinding::new("escape", CommandBarCloseBottom, Some("CommandBar > Input")),
        ]);
        configure_editor_languages(cx);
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
                    // Tabby-style top bar is the title bar (docs/03 §4).
                    appears_transparent: cfg!(target_os = "windows"),
                    ..Default::default()
                }),
                window_background: gpui::WindowBackgroundAppearance::Opaque,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| GuiApp::new_in(window, cx)),
        )
        .expect("open main window");
        cx.activate(true);
    });
}
