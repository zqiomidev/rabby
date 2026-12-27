//! Settings UI state, Core-backed persistence and interactions.
//!
//! All configuration lives in Core's `global` Profile: edits patch the raw
//! YAML text (comments preserved) and are saved via `profile.save`; when the
//! built-in read-only `global` is active (`builtin_read_only`) the desired
//! document is materialised as the user `global.yaml` via `profile.create`
//! first. Saving is serialized through one optimistic content queue so rapid
//! edits never race each other or the workspace layout save.

use std::cell::RefCell;
use std::collections::HashMap;
use std::process::Stdio;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Bounds, Context, Entity, Pixels, Window};
use gpui_kit::base::input::{
    InputEvent as BaseInputEvent, InputState, TextareaState,
};

use super::{ConnectionStatus, GuiApp, Pending};
use crate::i18n::{apply_locale, t, t_args};
use crate::keymap::KeymapBindings;
use crate::settings_config::{
    binding_disabled, bindings_for_action, capture_restores_disabled_default, combo_conflicts,
    config_text_is_valid, format_float, format_hotkey_combo, format_wasm_memory_mib,
    list_to_text, mcp_field_candidate, mcp_service_toggle_candidate, mcp_stdio_config_json,
    mcp_tab_for_issue_field, parse_extra_settings, parse_mcp_settings,
    parse_wasm_memory_mib, patch_app_density, patch_app_locale, patch_app_theme,
    patch_app_theme_light, patch_app_theme_mode, patch_app_ui_scale, patch_font_cjk_fallback,
    patch_font_ligatures, patch_font_line_height, patch_font_mono, patch_font_mono_size,
    patch_font_ui, patch_font_ui_size, patch_font_weight, patch_font_weight_bold,
    patch_keymap_bindings, patch_keymap_disabled_bindings, patch_mcp_access_list,
    patch_mcp_allow_non_loopback, patch_mcp_allow_temporary_sessions, patch_mcp_bind,
    patch_mcp_limit, patch_mcp_service_toggle, patch_mcp_session_groups,
    patch_mcp_session_profiles, patch_mcp_token_secret, patch_mcp_tool_groups,
    patch_plugin_enabled, patch_terminal_copy_on_select,
    patch_terminal_cursor_blink, patch_terminal_cursor_shape,
    patch_terminal_paste_on_middle_click, patch_terminal_right_click,
    patch_terminal_scroll_on_input, patch_terminal_scroll_on_output, patch_wasm_default_max_fuel,
    join_mcp_bind, masked_mcp_token, mcp_install_config_json, split_mcp_bind,
    patch_wasm_default_max_memory_bytes, patch_wasm_default_timeout_ms,
    patch_workspace_restore_layout, remove_binding, remove_disabled_binding,
    strip_yaml_comments, text_to_list, CursorShapePref, ExtraSettings, McpForm, McpIssue,
    RightClickMode, ThemeModePref, UiDensity, MAX_WASM_MAX_FUEL, MAX_WASM_TIMEOUT_MS,
    MIN_WASM_MAX_FUEL, MIN_WASM_TIMEOUT_MS,
};
use crate::workspace_config::{
    parse_global_settings, GuiSettings,
};

/// Left navigation categories, in Tabby's settings order.
///
/// Nine categories backed by real configuration/controls. The former
/// Application + Window pages are merged into General; Color Scheme is a tab
/// inside Appearance; Vault / Shell / SSH placeholders were removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsPage {
    General,
    Appearance,
    Connections,
    Terminal,
    ConfigSync,
    Hotkeys,
    Plugins,
    ConfigFile,
    Logging,
    Highlights,
    QuickCommands,
    Mcp,
    About,
}

impl SettingsPage {
    /// Navigation order: regular settings first, then the bottom group
    /// (日志 / 高亮 / 快速命令 / MCP) separated by a blank gap, with About pinned
    /// at the bottom.
    pub const ALL: [SettingsPage; 13] = [
        SettingsPage::General,
        SettingsPage::Appearance,
        SettingsPage::Connections,
        SettingsPage::Terminal,
        SettingsPage::ConfigSync,
        SettingsPage::Hotkeys,
        SettingsPage::Plugins,
        SettingsPage::ConfigFile,
        SettingsPage::Logging,
        SettingsPage::Highlights,
        SettingsPage::QuickCommands,
        SettingsPage::Mcp,
        SettingsPage::About,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Appearance => "appearance",
            Self::Connections => "connections",
            Self::Terminal => "terminal",
            Self::ConfigSync => "config-sync",
            Self::Hotkeys => "hotkeys",
            Self::Plugins => "plugins",
            Self::ConfigFile => "config-file",
            Self::Logging => "logging",
            Self::Highlights => "highlights",
            Self::QuickCommands => "quick-commands",
            Self::Mcp => "mcp",
            Self::About => "about",
        }
    }

    pub fn title_key(self) -> &'static str {
        match self {
            Self::General => "settings.nav.general",
            Self::Appearance => "settings.nav.appearance",
            Self::Connections => "settings.nav.connections",
            Self::Terminal => "settings.nav.terminal",
            Self::ConfigSync => "settings.nav.config_sync",
            Self::Hotkeys => "settings.nav.hotkeys",
            Self::Plugins => "settings.nav.plugins",
            Self::ConfigFile => "settings.nav.config_file",
            Self::Logging => "settings.nav.logging",
            Self::Highlights => "settings.nav.highlights",
            Self::QuickCommands => "settings.nav.quick_commands",
            Self::Mcp => "settings.nav.mcp",
            Self::About => "settings.nav.about",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::General => "window",
            Self::Appearance => "palette",
            Self::Connections => "window-restore",
            Self::Terminal => "terminal",
            Self::ConfigSync => "cloud",
            Self::Hotkeys => "keyboard",
            Self::Plugins => "puzzle",
            Self::ConfigFile => "code",
            Self::Logging => "book",
            Self::Highlights => "palette",
            Self::QuickCommands => "lightbulb",
            Self::Mcp => "list",
            Self::About => "help",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ColorSchemeTab {
    Dark,
    Light,
}

/// Top-level tabs of the Appearance settings page (docs/12 §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum AppearanceTab {
    #[default]
    Font,
    Colors,
}

impl AppearanceTab {
    pub const ALL: [AppearanceTab; 2] = [AppearanceTab::Font, AppearanceTab::Colors];

    pub fn id(self) -> &'static str {
        match self {
            Self::Font => "font",
            Self::Colors => "colors",
        }
    }

    pub fn title_key(self) -> &'static str {
        match self {
            Self::Font => "settings.appearance.tab.font",
            Self::Colors => "settings.appearance.tab.colors",
        }
    }
}

/// Top-level tabs of the MCP settings page (3 tabs: basic / access control /
/// session binding). The former connect tab is merged into Basic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum McpTab {
    #[default]
    Basic,
    Access,
    Sessions,
}

impl McpTab {
    pub const ALL: [McpTab; 3] = [McpTab::Basic, McpTab::Access, McpTab::Sessions];

    pub fn id(self) -> &'static str {
        match self {
            Self::Basic => "basic",
            Self::Access => "access",
            Self::Sessions => "sessions",
        }
    }

    pub fn title_key(self) -> &'static str {
        match self {
            Self::Basic => "settings.mcp.tab.basic",
            Self::Access => "settings.mcp.tab.access",
            Self::Sessions => "settings.mcp.tab.sessions",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id {
            "access" | "connect" | "listen-auth" | "limits" | "permissions" | "tools"
            | "tool-permissions" => Self::Access,
            "sessions" | "session-access" | "session_access" | "session-permissions" => {
                Self::Sessions
            }
            _ => Self::Basic,
        }
    }

    pub fn for_issue_field(field: &str) -> Self {
        Self::from_id(mcp_tab_for_issue_field(field))
    }
}

/// Client access presentation mode in the MCP page: the embedded Streamable
/// HTTP listener (default) or the external-host-launched stdio child process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum McpClientAccess {
    #[default]
    Http,
    Stdio,
}

/// Shared save state shown by the MCP / config-file pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SaveStatus {
    Idle,
    Dirty,
    Saving,
    Saved,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum SettingsDropdownKind {
    Language,
    RightClick,
    FontFamily,
    FontSize,
    LineHeight,
    FontWeight,
    FontWeightBold,
    CursorShape,
    Density,
    UiFont,
    UiSize,
    UiScale,
}

/// Curated monospace families offered by the Appearance font dropdown.
const FONT_FAMILY_CHOICES: &[&str] = &[
    "Cascadia Code",
    "Cascadia Mono",
    "Consolas",
    "Courier New",
    "DejaVu Sans Mono",
    "Fira Code",
    "Hack",
    "IBM Plex Mono",
    "Iosevka",
    "JetBrains Mono",
    "Lucida Console",
    "Menlo",
    "MesloLGS NF",
    "Monaco",
    "Noto Sans Mono",
    "Source Code Pro",
    "Ubuntu Mono",
];

const FONT_SIZE_CHOICES: &[f32] = &[
    6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 18.0, 20.0, 22.0, 24.0, 26.0,
    28.0, 30.0, 32.0, 36.0, 40.0, 44.0, 48.0,
];

const LINE_HEIGHT_CHOICES: &[f32] = &[
    0.8, 0.9, 1.0, 1.1, 1.2, 1.25, 1.3, 1.4, 1.5, 1.6, 1.75, 1.8, 2.0, 2.2, 2.5,
];

/// Font weight choices (`app.font.font_weight` / `font_weight_bold`).
const FONT_WEIGHT_CHOICES: &[u32] = &[100, 200, 300, 400, 500, 600, 700, 800, 900];

fn weight_choices(current: u32) -> Vec<(String, bool)> {
    let current = current.clamp(100, 900);
    let mut choices: Vec<u32> = FONT_WEIGHT_CHOICES.to_vec();
    if !choices.contains(&current) {
        choices.push(current);
        choices.sort_unstable();
    }
    choices
        .into_iter()
        .map(|weight| (weight.to_string(), weight == current))
        .collect()
}

/// Curated UI font families (`app.font.ui`); the first option is the system
/// default (stored as null).
const UI_FONT_CHOICES: &[&str] = &[
    "Inter",
    "Segoe UI",
    "Microsoft YaHei UI",
    "PingFang SC",
    "Noto Sans SC",
    "Arial",
    "Helvetica Neue",
    "Roboto",
];

const UI_SIZE_CHOICES: &[f32] = &[
    8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 17.0, 18.0, 19.0, 20.0,
];

/// Preset levels for the overall UI zoom (`app.ui_scale`). 115% is the
/// default; the standard 100% remains selectable.
const UI_SCALE_CHOICES: &[f32] = &[1.0, 1.1, 1.15, 1.25, 1.5];

pub(super) fn pixel_label(value: f32) -> String {
    format!("{} px", format_float(value))
}

pub(super) fn cursor_shape_label(shape: CursorShapePref) -> String {
    match shape {
        CursorShapePref::Block => t("settings.appearance.cursor_shape_option.block"),
        CursorShapePref::Beam => t("settings.appearance.cursor_shape_option.beam"),
        CursorShapePref::Underline => t("settings.appearance.cursor_shape_option.underline"),
    }
}

fn cursor_shape_choices() -> Vec<(String, CursorShapePref)> {
    [
        CursorShapePref::Block,
        CursorShapePref::Beam,
        CursorShapePref::Underline,
    ]
    .into_iter()
    .map(|shape| (cursor_shape_label(shape), shape))
    .collect()
}

pub(super) fn ui_scale_label(scale: f32) -> String {
    if (scale - 1.0).abs() < 1e-4 {
        t("settings.window.ui_scale_standard")
    } else {
        format!("{}%", (scale * 100.0).round() as i32)
    }
}

fn ui_scale_choices() -> Vec<(String, f32)> {
    UI_SCALE_CHOICES
        .iter()
        .map(|scale| (ui_scale_label(*scale), *scale))
        .collect()
}

pub(super) fn is_system_ui_font(family: &str) -> bool {
    let trimmed = family.trim();
    trimmed.is_empty() || trimmed == ".SystemUIFont"
}

pub(super) fn ui_font_label(current: &str) -> String {
    if is_system_ui_font(current) {
        t("settings.window.ui_font_system")
    } else {
        current.trim().to_string()
    }
}

/// `(display label, stored value)` pairs: system default first, then the
/// current custom value, then presets.
fn ui_font_choices(current: &str) -> Vec<(String, String)> {
    let system_label = t("settings.window.ui_font_system");
    let mut out: Vec<(String, String)> = vec![(system_label, String::new())];
    let current = current.trim();
    if !is_system_ui_font(current) {
        out.push((current.to_string(), current.to_string()));
    }
    for choice in UI_FONT_CHOICES {
        if *choice != current && !out.iter().any(|(label, _)| label == choice) {
            out.push(((*choice).to_string(), (*choice).to_string()));
        }
    }
    out
}

fn density_choices() -> Vec<(String, UiDensity)> {
    vec![
        (t("settings.window.density_option.compact"), UiDensity::Compact),
        (t("settings.window.density_option.cozy"), UiDensity::Cozy),
        (t("settings.window.density_option.comfortable"), UiDensity::Comfortable),
    ]
}

pub(super) fn density_label(density: UiDensity) -> String {
    match density {
        UiDensity::Compact => t("settings.window.density_option.compact"),
        UiDensity::Cozy => t("settings.window.density_option.cozy"),
        UiDensity::Comfortable => t("settings.window.density_option.comfortable"),
    }
}

/// Current value first (so the selected row is visible in the anchored
/// panel), followed by the preset choices in order.
fn font_family_choices(current: &str) -> Vec<String> {
    let current = current.trim();
    let mut out: Vec<String> = Vec::with_capacity(FONT_FAMILY_CHOICES.len() + 1);
    if !current.is_empty() {
        out.push(current.to_string());
    }
    for choice in FONT_FAMILY_CHOICES {
        if *choice != current {
            out.push((*choice).to_string());
        }
    }
    out
}

fn numeric_choices(presets: &[f32], current: f32) -> Vec<String> {
    let mut out = vec![format_float(current)];
    for value in presets {
        let label = format_float(*value);
        if label != out[0] {
            out.push(label);
        }
    }
    out
}

fn pixel_choices(presets: &[f32], current: f32) -> Vec<String> {
    numeric_choices(presets, current)
        .into_iter()
        .map(|value| format!("{value} px"))
        .collect()
}

/// Open anchored dropdown state. Positioning comes from the trigger bounds
/// captured during prepaint (`dropdown_anchors`), never from click
/// coordinates.
#[derive(Debug, Clone, Copy)]
pub(super) struct SettingsDropdown {
    pub kind: SettingsDropdownKind,
    pub highlighted: usize,
}

pub(super) type DropdownAnchors =
    Rc<RefCell<HashMap<SettingsDropdownKind, Bounds<Pixels>>>>;

/// Single-line inputs owned by the settings view (persistent entities so
/// focus/IME behave like any other GPUI input).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum SettingsField {
    HotkeySearch,
    FontFamily,
    FontSize,
    FontFallback,
    LineHeight,
    UiFont,
    UiSize,
    McpBind,
    McpBindPort,
    McpTokenSecret,
    McpAccessAllow,
    McpAccessDeny,
    McpAllowedHosts,
    McpAllowedOrigins,
    McpTrustedProxies,
    McpMaxBodyBytes,
    McpMaxConcurrent,
    McpRequestTimeout,
    McpRateLimit,
    WasmDefaultMemory,
    WasmDefaultFuel,
    WasmDefaultTimeout,
}

impl SettingsField {
    pub const ALL: [SettingsField; 22] = [
        SettingsField::HotkeySearch,
        SettingsField::FontFamily,
        SettingsField::FontSize,
        SettingsField::FontFallback,
        SettingsField::LineHeight,
        SettingsField::UiFont,
        SettingsField::UiSize,
        SettingsField::McpBind,
        SettingsField::McpBindPort,
        SettingsField::McpTokenSecret,
        SettingsField::McpAccessAllow,
        SettingsField::McpAccessDeny,
        SettingsField::McpAllowedHosts,
        SettingsField::McpAllowedOrigins,
        SettingsField::McpTrustedProxies,
        SettingsField::McpMaxBodyBytes,
        SettingsField::McpMaxConcurrent,
        SettingsField::McpRequestTimeout,
        SettingsField::McpRateLimit,
        SettingsField::WasmDefaultMemory,
        SettingsField::WasmDefaultFuel,
        SettingsField::WasmDefaultTimeout,
    ];

    fn placeholder(self) -> String {
        let literal = |s: &str| s.to_string();
        match self {
            Self::HotkeySearch => t("settings.hotkeys.search_placeholder"),
            Self::FontFamily => literal("JetBrains Mono"),
            Self::FontSize => literal("13"),
            Self::FontFallback => literal("Microsoft YaHei UI, Microsoft YaHei"),
            Self::LineHeight => literal("1.25"),
            Self::UiFont => t("settings.window.ui_font_placeholder"),
            Self::UiSize => literal("13"),
            Self::McpBind => literal("127.0.0.1"),
            Self::McpBindPort => literal("8787"),
            Self::McpTokenSecret => literal("secret://mcp/server/token 或自动生成的 Token"),
            Self::McpAccessAllow => literal("127.0.0.1/32, ::1/128"),
            Self::McpAccessDeny => String::new(),
            Self::McpAllowedHosts => literal("127.0.0.1, localhost"),
            Self::McpAllowedOrigins => literal("http://localhost:3000"),
            Self::McpTrustedProxies => String::new(),
            Self::McpMaxBodyBytes => literal("2097152"),
            Self::McpMaxConcurrent => literal("32"),
            Self::McpRequestTimeout => literal("120000"),
            Self::McpRateLimit => literal("0"),
            Self::WasmDefaultMemory => literal("16"),
            Self::WasmDefaultFuel => literal("500000000"),
            Self::WasmDefaultTimeout => literal("5000"),
        }
    }
}

pub(super) struct SettingsUi {
    /// Whether the settings tab is currently selected and visible.
    pub open: bool,
    /// Whether the settings tab exists in the tab bar (survives switching to a
    /// terminal tab, unlike `open`).
    pub tab_open: bool,
    pub page: SettingsPage,
    pub dropdown: Option<SettingsDropdown>,
    /// Window-space bounds of each select trigger, used to anchor its panel.
    pub dropdown_anchors: DropdownAnchors,
    pub appearance_tab: AppearanceTab,
    pub color_tab: ColorSchemeTab,
    pub hotkey_filter: String,
    /// Action id whose next key combo is being captured.
    pub hotkey_capture: Option<String>,
    pub hotkey_capture_error: Option<String>,
    pub mcp_form: McpForm,
    pub mcp_tab: McpTab,
    pub mcp_issues: Vec<McpIssue>,
    /// Selected client access mode in the Basic tab (HTTP or stdio).
    pub mcp_client_access: McpClientAccess,
    /// Whether the MCP bearer token is shown in plaintext (eye toggle).
    pub mcp_token_revealed: bool,
    /// Latest Core embedded MCP HTTP listener status (never contains secrets).
    pub mcp_status: Option<dotterm_protocol::McpServerStatus>,
    /// Whether the MCP active-connections popup is open.
    pub mcp_connections_open: bool,
    /// A start/stop/restart request is in flight.
    pub mcp_control_in_flight: bool,
    /// Start the embedded HTTP listener once the enabling save lands in Core
    /// (resets Core's manual-stop override when toggling "启用 MCP 服务" on).
    pub mcp_start_after_save: bool,
    pub config_text: String,
    pub config_dirty: bool,
    pub diagnostics: Vec<dotterm_protocol::Diagnostic>,
    /// Latest desired `global.yaml` content not yet confirmed by Core.
    pub desired_content: Option<String>,
    /// Monotonic local change counter (detects edits during in-flight saves).
    pub save_seq: u64,
    pub save_debounce_at: Option<Instant>,
    pub save_status: SaveStatus,
    pub save_error: Option<String>,
    pub pending_input_sync: bool,
    pub inputs: HashMap<SettingsField, Entity<InputState>>,
    pub config_input: Option<Entity<TextareaState>>,
    pub field_errors: HashMap<&'static str, String>,
    /// State for the Logging / Highlights / Quick Commands config panels.
    pub config_panels: super::config_panels::ConfigPanelsUi,
    /// About page state (update check).
    pub about: super::about::AboutUi,
}

impl SettingsUi {
    pub fn new() -> Self {
        Self {
            open: false,
            tab_open: false,
            page: SettingsPage::General,
            dropdown: None,
            dropdown_anchors: Rc::new(RefCell::new(HashMap::new())),
            appearance_tab: AppearanceTab::Font,
            color_tab: ColorSchemeTab::Dark,
            hotkey_filter: String::new(),
            hotkey_capture: None,
            hotkey_capture_error: None,
            mcp_form: McpForm::default(),
            mcp_tab: McpTab::Basic,
            mcp_issues: Vec::new(),
            mcp_client_access: McpClientAccess::Http,
            mcp_token_revealed: false,
            mcp_status: None,
            mcp_connections_open: false,
            mcp_control_in_flight: false,
            mcp_start_after_save: false,
            config_text: String::new(),
            config_dirty: false,
            diagnostics: Vec::new(),
            desired_content: None,
            save_seq: 0,
            save_debounce_at: None,
            save_status: SaveStatus::Idle,
            save_error: None,
            pending_input_sync: false,
            inputs: HashMap::new(),
            config_input: None,
            field_errors: HashMap::new(),
            config_panels: super::config_panels::ConfigPanelsUi::new(),
            about: super::about::AboutUi::default(),
        }
    }
}

impl Default for SettingsUi {
    fn default() -> Self {
        Self::new()
    }
}

impl GuiApp {
    // ------------------------------------------------------------------
    // Input wiring
    // ------------------------------------------------------------------

    pub(super) fn init_settings_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for field in SettingsField::ALL {
            let placeholder = field.placeholder();
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            let subscription = cx.subscribe_in(
                &input,
                window,
                move |this, input, event, window, cx| {
                    this.on_settings_input_event(field, input, event, window, cx);
                },
            );
            self.subscriptions.push(subscription);
            self.settings_ui.inputs.insert(field, input);
        }
        let config_input = cx.new(|cx| TextareaState::new(window, cx));
        let subscription = cx.subscribe_in(
            &config_input,
            window,
            |this, input, event, window, cx| {
                this.on_settings_config_event(input, event, window, cx);
            },
        );
        self.subscriptions.push(subscription);
        self.settings_ui.config_input = Some(config_input);
        self.settings_ui.pending_input_sync = true;
    }

    fn input_entity(&self, field: SettingsField) -> Option<Entity<InputState>> {
        self.settings_ui.inputs.get(&field).cloned()
    }

    pub(super) fn settings_input(&self, field: SettingsField) -> Option<Entity<InputState>> {
        self.input_entity(field)
    }

    fn on_settings_input_event(
        &mut self,
        field: SettingsField,
        input: &Entity<InputState>,
        event: &BaseInputEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            BaseInputEvent::Change => {
                let value = input.read(cx).value().to_string();
                self.handle_settings_field_change(field, value, cx);
            }
            BaseInputEvent::PressEnter { .. } => {
                // Apply debounced text edits immediately on Enter.
                if matches!(
                    field,
                    SettingsField::FontFamily
                        | SettingsField::FontSize
                        | SettingsField::FontFallback
                        | SettingsField::LineHeight
                        | SettingsField::UiFont
                        | SettingsField::UiSize
                        | SettingsField::McpBind
                        | SettingsField::McpBindPort
                        | SettingsField::McpTokenSecret
                        | SettingsField::McpAccessAllow
                        | SettingsField::McpAccessDeny
                        | SettingsField::McpAllowedHosts
                        | SettingsField::McpAllowedOrigins
                        | SettingsField::McpTrustedProxies
                        | SettingsField::McpMaxBodyBytes
                        | SettingsField::McpMaxConcurrent
                        | SettingsField::McpRequestTimeout
                        | SettingsField::McpRateLimit
                        | SettingsField::WasmDefaultMemory
                        | SettingsField::WasmDefaultFuel
                        | SettingsField::WasmDefaultTimeout
                ) {
                    self.flush_global_save(cx);
                }
            }
            _ => {}
        }
    }

    fn on_settings_config_event(
        &mut self,
        input: &Entity<TextareaState>,
        event: &BaseInputEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let BaseInputEvent::Change = event {
            self.settings_ui.config_text = input.read(cx).value().to_string();
            self.settings_ui.config_dirty = true;
            self.settings_ui.save_status = SaveStatus::Dirty;
            self.settings_ui.save_error = None;
            cx.notify();
        }
    }

    /// Push current model values into the persistent input entities. Called at
    /// the start of a render when `pending_input_sync` is set (settings open,
    /// page switch, external reload) so typing is never interrupted by saves.
    pub(super) fn apply_pending_input_sync(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.settings_ui.pending_input_sync {
            return;
        }
        self.settings_ui.pending_input_sync = false;
        let mut values: Vec<(SettingsField, String)> = vec![
            (SettingsField::HotkeySearch, self.settings_ui.hotkey_filter.clone()),
            (SettingsField::FontFamily, self.settings.mono_font.clone()),
            (SettingsField::FontSize, format_float(self.settings.mono_size)),
            (
                SettingsField::FontFallback,
                list_to_text(&self.settings.cjk_fallback),
            ),
            (SettingsField::LineHeight, format_float(self.settings.line_height)),
            (SettingsField::UiFont, self.settings.ui_font.clone()),
            (SettingsField::UiSize, format_float(self.settings.ui_size)),
        ];
        let form = self.settings_ui.mcp_form.clone();
        values.extend([
            (SettingsField::McpBind, split_mcp_bind(&form.bind).0),
            (SettingsField::McpBindPort, split_mcp_bind(&form.bind).1),
            (SettingsField::McpTokenSecret, form.token_secret),
            (SettingsField::McpAccessAllow, form.access_allow),
            (SettingsField::McpAccessDeny, form.access_deny),
            (SettingsField::McpAllowedHosts, form.allowed_hosts),
            (SettingsField::McpAllowedOrigins, form.allowed_origins),
            (SettingsField::McpTrustedProxies, form.trusted_proxies),
            (SettingsField::McpMaxBodyBytes, form.max_body_bytes),
            (SettingsField::McpMaxConcurrent, form.max_concurrent_requests),
            (SettingsField::McpRequestTimeout, form.request_timeout_ms),
            (SettingsField::McpRateLimit, form.rate_limit_per_minute),
            (
                SettingsField::WasmDefaultMemory,
                format_wasm_memory_mib(self.wasm_defaults.max_memory_bytes),
            ),
            (
                SettingsField::WasmDefaultFuel,
                self.wasm_defaults.max_fuel.to_string(),
            ),
            (
                SettingsField::WasmDefaultTimeout,
                self.wasm_defaults.timeout_ms.to_string(),
            ),
        ]);
        for (field, value) in values {
            if let Some(entity) = self.input_entity(field) {
                entity.update(cx, |state, cx| state.set_value(value, window, cx));
            }
        }
        let config_text = self.settings_ui.config_text.clone();
        if let Some(entity) = self.settings_ui.config_input.clone() {
            entity.update(cx, |state, cx| state.set_value(config_text, window, cx));
        }
    }

    // ------------------------------------------------------------------
    // Open / close / navigation
    // ------------------------------------------------------------------

    pub(super) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_ui.open {
            if let Some(handle) = &self.root_focus {
                window.focus(handle, cx);
            }
            return;
        }
        let new_tab = !self.settings_ui.tab_open;
        self.settings_ui.tab_open = true;
        self.settings_ui.open = true;
        self.settings_ui.dropdown = None;
        self.settings_ui.hotkey_capture = None;
        self.settings_ui.hotkey_capture_error = None;
        self.profile_picker_open = false;
        self.term_menu = None;
        self.bottom_menu_open = false;
        self.overflow_open = false;
        self.quick_dialog = None;
        if new_tab {
            if self.global_doc.is_none() && matches!(self.connection, ConnectionStatus::Online { .. }) {
                let rid = self.ipc.profile_read("global");
                self.track(rid, Pending::GlobalRead);
            }
            self.sync_settings_ui_from_doc();
            self.apply_pending_input_sync(window, cx);
            if matches!(self.connection, ConnectionStatus::Online { .. }) {
                let rid = self.ipc.profile_validate("global");
                self.track(rid, Pending::SettingsValidate);
            }
            if self.settings_ui.page == SettingsPage::Plugins {
                self.request_plugin_list();
            }
            if self.settings_ui.page == SettingsPage::Mcp {
                self.request_mcp_status();
            }
        }
        if let Some(handle) = &self.root_focus {
            window.focus(handle, cx);
        }
        cx.notify();
    }

    /// Leave the settings tab without closing it (Esc returns to terminal).
    pub(super) fn deactivate_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_ui.open {
            return;
        }
        self.settings_ui.open = false;
        self.settings_ui.dropdown = None;
        self.settings_ui.hotkey_capture = None;
        self.settings_ui.mcp_connections_open = false;
        self.settings_ui.hotkey_capture_error = None;
        self.focus_terminal(window, cx);
        self.settings_ui.mcp_connections_open = false;
        cx.notify();
    }

    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_ui.open && !self.settings_ui.tab_open {
            return;
        }
        self.settings_ui.tab_open = false;
        self.settings_ui.open = false;
        self.settings_ui.dropdown = None;
        self.settings_ui.hotkey_capture = None;
        self.settings_ui.hotkey_capture_error = None;
        self.focus_terminal(window, cx);
        cx.notify();
    }

    pub(super) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_ui.open {
            self.close_settings(window, cx);
        } else {
            self.open_settings(window, cx);
        }
    }

    pub(super) fn set_settings_page(
        &mut self,
        page: SettingsPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_ui.page != page {
            self.settings_ui.page = page;
            self.settings_ui.dropdown = None;
            self.settings_ui.hotkey_capture = None;
            self.settings_ui.mcp_connections_open = false;
            self.settings_ui.hotkey_capture_error = None;
        }
        if page == SettingsPage::Mcp {
            self.sync_mcp_form_from_doc();
        }
        if page == SettingsPage::ConfigFile && !self.settings_ui.config_dirty {
            self.sync_config_text_from_doc();
        }
        if page == SettingsPage::Plugins {
            self.request_plugin_list();
        }
        if page == SettingsPage::About
            && self.settings.auto_update
            && self.settings_ui.about.status.is_none()
            && !self.settings_ui.about.checking
        {
            self.start_update_check(cx);
        }
        if matches!(
            page,
            SettingsPage::Logging
                | SettingsPage::Highlights
                | SettingsPage::QuickCommands
                | SettingsPage::About
        ) {
            let yaml = self.ui_global_yaml();
            self.sync_config_panels(&yaml, cx);
        }
        if page == SettingsPage::Mcp {
            self.request_mcp_status();
        }
        self.settings_ui.pending_input_sync = true;
        if let Some(handle) = &self.root_focus {
            window.focus(handle, cx);
        }
        self.apply_pending_input_sync(window, cx);
        cx.notify();
    }

    pub(super) fn open_section(&mut self, page: SettingsPage, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_ui.open {
            self.open_settings(window, cx);
        }
        self.set_settings_page(page, window, cx);
    }

    // ------------------------------------------------------------------
    // Document sync
    // ------------------------------------------------------------------

    fn doc_content(&self) -> Option<String> {
        self.global_doc.as_ref().map(|d| d.content.clone())
    }

    pub(super) fn sync_settings_ui_from_doc(&mut self) {
        let content = self.doc_content();
        let data = parse_mcp_settings(content.as_deref().unwrap_or(""));
        let form = self.with_default_mcp_token(McpForm::from_data(&data));
        self.settings_ui.mcp_form = form;
        self.settings_ui.mcp_issues.clear();
        if !self.settings_ui.config_dirty {
            let text = content.unwrap_or_else(|| {
                crate::workspace_config::global_template_with_theme("graphite-dark")
            });
            self.settings_ui.config_text = strip_yaml_comments(&text);
        }
        self.settings_ui.pending_input_sync = true;
    }

    fn sync_mcp_form_from_doc(&mut self) {
        // Prefer the optimistic desired document so a pending local write is
        // not snapshotted back to an older confirmed revision on page switch.
        let content = self
            .settings_ui
            .desired_content
            .clone()
            .or_else(|| self.doc_content())
            .unwrap_or_default();
        let data = parse_mcp_settings(&content);
        let form = self.with_default_mcp_token(McpForm::from_data(&data));
        self.settings_ui.mcp_form = form;
        self.settings_ui.mcp_issues.clear();
        self.settings_ui.pending_input_sync = true;
    }

    fn sync_config_text_from_doc(&mut self) {
        let text = self.doc_content().unwrap_or_else(|| {
            crate::workspace_config::global_template_with_theme("graphite-dark")
        });
        self.settings_ui.config_text = strip_yaml_comments(&text);
        self.settings_ui.pending_input_sync = true;
    }

    /// Re-apply locally parsed settings after a settings patch or a saved /
    /// reloaded `global` document. Preserves in-flight workspace layout edits.
    pub(super) fn apply_global_content_locally(
        &mut self,
        content: &str,
        cx: &mut Context<Self>,
    ) {
        let preserve_layout = self.settings_dirty;
        let previous_layout = self.settings.layout.clone();
        let parsed: GuiSettings = parse_global_settings(content);
        apply_locale(parsed.locale.as_deref());
        self.settings = parsed;
        if preserve_layout {
            self.settings.layout = previous_layout;
        }
        self.keymap_bindings = KeymapBindings::from_profile(
            &self.settings.keymap_bindings,
            &self.settings.keymap_disabled_bindings,
        );
        self.highlight_cache.invalidate();
        let extra: ExtraSettings = parse_extra_settings(content);
        self.theme_light = extra.theme_light;
        self.theme_mode = extra.theme_mode;
        self.density = extra.density;
        self.ui_scale = extra.ui_scale;
        self.terminal_ui = extra.terminal;
        self.wasm_defaults = extra.wasm_defaults;
        self.base_theme_id = self
            .settings
            .theme
            .clone()
            .unwrap_or_else(|| "graphite-dark".to_string());
        self.theme_id.clear();
        self.cached_metrics = None;
        self.refresh_theme(cx);
        self.sync_command_rows(cx);
        self.rebuild_picker_items();
        self.refresh_quick_picker_items();
        if matches!(
            self.settings_ui.page,
            SettingsPage::Logging
                | SettingsPage::Highlights
                | SettingsPage::QuickCommands
                | SettingsPage::About
        ) {
            self.sync_config_panels(content, cx);
        }
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Save queue (shared with workspace layout persistence)
    // ------------------------------------------------------------------

    /// Patch the current desired `global.yaml` content and update local state
    /// optimistically. `immediate` flushes immediately; otherwise a short
    /// debounce coalesces text-field keystrokes.
    pub(super) fn settings_apply_patch(
        &mut self,
        cx: &mut Context<Self>,
        immediate: bool,
        patch: impl FnOnce(&str) -> String,
    ) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.settings_ui.save_status = SaveStatus::Error;
            self.settings_ui.save_error = Some(t("settings.core_offline"));
            self.notice_warning(t("settings.core_offline"), cx);
            cx.notify();
            return;
        }
        if self.global_doc.is_none() {
            if !self.pending.values().any(|p| matches!(p, Pending::GlobalRead)) {
                let rid = self.ipc.profile_read("global");
                self.track(rid, Pending::GlobalRead);
            }
            self.settings_ui.save_status = SaveStatus::Error;
            self.settings_ui.save_error = Some(t("settings.core_offline_read"));
            self.notice_warning(t("settings.core_offline_read"), cx);
            self.settings_ui.pending_input_sync = true;
            cx.notify();
            return;
        }
        let base = self
            .settings_ui
            .desired_content
            .clone()
            .or_else(|| self.doc_content())
            .unwrap_or_default();
        let next = patch(&base);
        if self.settings_ui.desired_content.is_none()
            && self.global_doc.as_ref().is_some_and(|d| d.content == next)
        {
            self.settings_ui.save_status = SaveStatus::Saved;
            self.settings_ui.save_error = None;
            cx.notify();
            return;
        }
        self.settings_ui.desired_content = Some(next.clone());
        self.settings_ui.save_seq = self.settings_ui.save_seq.wrapping_add(1);
        self.settings_ui.save_status = SaveStatus::Dirty;
        self.settings_ui.save_error = None;
        self.apply_global_content_locally(&next, cx);
        if immediate {
            self.settings_ui.save_debounce_at = None;
            self.flush_global_save(cx);
        } else {
            self.settings_ui.save_debounce_at = Some(Instant::now());
            cx.notify();
        }
    }

    /// Send the latest desired content with optimistic locking; called from the
    /// settings patch path and from `save_settings_now` (workspace layout).
    pub(super) fn flush_global_save(&mut self, cx: &mut Context<Self>) {
        if self.settings_save_in_flight {
            return;
        }
        let Some(desired) = self.settings_ui.desired_content.clone() else {
            return;
        };
        let Some(doc) = &self.global_doc else {
            return;
        };
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.settings_ui.save_status = SaveStatus::Error;
            self.settings_ui.save_error = Some(t("settings.core_offline"));
            cx.notify();
            return;
        }
        if desired == doc.content {
            self.settings_ui.desired_content = None;
            self.settings_ui.save_status = SaveStatus::Saved;
            self.settings_ui.save_error = None;
            if self.settings_dirty {
                self.save_settings_now(cx);
            }
            cx.notify();
            return;
        }
        let revision = doc.revision;
        let layout = self.settings.layout.clone();
        let theme = self.resolve_base_theme_id();
        let seq = self.settings_ui.save_seq;
        let rid = self.ipc.profile_save("global", revision, &desired);
        self.settings_save_in_flight = true;
        self.settings_ui.save_status = SaveStatus::Saving;
        self.settings_ui.save_error = None;
        self.track(
            rid,
            Pending::GlobalSave {
                content: desired,
                layout,
                theme,
                settings_seq: seq,
            },
        );
        cx.notify();
    }

    pub(super) fn flush_settings_ui_debounce(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.settings_ui.save_debounce_at else {
            return;
        };
        let debounce = Duration::from_millis(300);
        if at.elapsed() >= debounce {
            self.settings_ui.save_debounce_at = None;
            self.flush_global_save(cx);
            return;
        }
        if self.settings_save_in_flight {
            return;
        }
        let remaining = debounce.saturating_sub(at.elapsed());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(remaining).await;
            let _ = this.update(cx, |this, cx| {
                if this.settings_ui.save_debounce_at == Some(at) {
                    this.settings_ui.save_debounce_at = None;
                    this.flush_global_save(cx);
                }
            });
        })
        .detach();
    }

    /// Called after Core confirmed a global save/create.
    pub(super) fn on_global_saved(
        &mut self,
        content: String,
        revision: u64,
        created: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(doc) = &mut self.global_doc {
            doc.revision = revision;
            doc.content = content.clone();
        }
        self.settings_save_in_flight = false;
        self.settings_ui.save_status = SaveStatus::Saved;
        self.settings_ui.save_error = None;
        let has_newer = self.settings_ui.desired_content.is_some()
            && self.settings_ui.desired_content.as_deref() != Some(content.as_str());
        if self.settings_ui.desired_content.as_deref() == Some(content.as_str()) {
            self.settings_ui.desired_content = None;
        }
        if !has_newer {
            self.apply_global_content_locally(&content, cx);
        }
        if matches!(self.connection, ConnectionStatus::Online { .. }) {
            let rid = self.ipc.profile_validate("global");
            self.track(rid, Pending::SettingsValidate);
            self.request_plugin_list();
        }
        if created {
            // Refresh path/revision metadata for the newly materialised
            // user global.yaml (builtin path is replaced by the user file).
            let rid = self.ipc.profile_read("global");
            self.track(rid, Pending::GlobalRead);
        }
        if self.settings_ui.desired_content.is_some() {
            self.flush_global_save(cx);
        } else if self.settings_dirty {
            self.save_settings_now(cx);
        } else {
            self.settings_dirty = false;
            self.settings_save_at = None;
        }
        if self.settings_ui.mcp_start_after_save
            && self.settings_ui.desired_content.is_none()
        {
            self.settings_ui.mcp_start_after_save = false;
            // The enabling write is now in Core; start the embedded listener
            // explicitly so a previous manual stop override cannot keep the
            // freshly enabled service down.
            if self.settings_ui.mcp_form.enabled
                && matches!(self.connection, ConnectionStatus::Online { .. })
            {
                self.control_mcp_service("start", cx);
            }
        }
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Page controls
    // ------------------------------------------------------------------

    fn set_field_error(&mut self, field: &'static str, message: Option<String>) {
        match message {
            Some(msg) => {
                self.settings_ui.field_errors.insert(field, msg);
            }
            None => {
                self.settings_ui.field_errors.remove(field);
            }
        }
    }

    pub(super) fn settings_field_error(&self, field: &'static str) -> Option<String> {
        self.settings_ui.field_errors.get(field).cloned()
    }

    fn handle_settings_field_change(
        &mut self,
        field: SettingsField,
        value: String,
        cx: &mut Context<Self>,
    ) {
        match field {
            SettingsField::HotkeySearch => {
                self.settings_ui.hotkey_filter = value;
                cx.notify();
            }
            SettingsField::FontFamily => {
                let trimmed = value.trim().to_string();
                if trimmed.is_empty() {
                    self.set_field_error(
                        "font_family",
                        Some(t("settings.appearance.font_required")),
                    );
                    cx.notify();
                    return;
                }
                self.set_field_error("font_family", None);
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_font_mono(yaml, &trimmed)
                });
            }
            SettingsField::FontSize => match parse_px_f32(&value, 6.0, 48.0) {
                Some(size) => {
                    self.set_field_error("font_size", None);
                    self.settings_apply_patch(cx, false, move |yaml| {
                        patch_font_mono_size(yaml, size)
                    });
                }
                None => {
                    self.set_field_error(
                        "font_size",
                        Some(t("settings.appearance.invalid_size")),
                    );
                    cx.notify();
                }
            },
            SettingsField::FontFallback => {
                let list = text_to_list(&value);
                self.set_field_error("font_fallback", None);
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_font_cjk_fallback(yaml, &list)
                });
            }
            SettingsField::LineHeight => match parse_range_f32(&value, 0.8, 2.5) {
                Some(line_height) => {
                    self.set_field_error("line_height", None);
                    self.settings_apply_patch(cx, false, move |yaml| {
                        patch_font_line_height(yaml, line_height)
                    });
                }
                None => {
                    self.set_field_error(
                        "line_height",
                        Some(t("settings.appearance.invalid_line_height")),
                    );
                    cx.notify();
                }
            },
            SettingsField::UiFont => {
                let trimmed = value.trim().to_string();
                self.set_field_error("ui_font", None);
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_font_ui(yaml, &trimmed)
                });
            }
            SettingsField::UiSize => match parse_px_f32(&value, 8.0, 20.0) {
                Some(size) => {
                    self.set_field_error("ui_size", None);
                    self.settings_apply_patch(cx, false, move |yaml| patch_font_ui_size(yaml, size));
                }
                None => {
                    self.set_field_error(
                        "ui_size",
                        Some(t("settings.window.invalid_ui_size")),
                    );
                    cx.notify();
                }
            },
            SettingsField::WasmDefaultMemory => match parse_wasm_memory_mib(&value) {
                Some(bytes) => {
                    self.set_field_error("wasm_memory", None);
                    self.settings_apply_patch(cx, false, move |yaml| {
                        patch_wasm_default_max_memory_bytes(yaml, bytes)
                    });
                }
                None => {
                    self.set_field_error(
                        "wasm_memory",
                        Some(t("settings.plugins.wasm.error.memory")),
                    );
                    cx.notify();
                }
            },
            SettingsField::WasmDefaultFuel => match value.trim().parse::<u64>() {
                Ok(fuel) if (MIN_WASM_MAX_FUEL..=MAX_WASM_MAX_FUEL).contains(&fuel) => {
                    self.set_field_error("wasm_fuel", None);
                    self.settings_apply_patch(cx, false, move |yaml| {
                        patch_wasm_default_max_fuel(yaml, fuel)
                    });
                }
                _ => {
                    self.set_field_error(
                        "wasm_fuel",
                        Some(t("settings.plugins.wasm.error.fuel")),
                    );
                    cx.notify();
                }
            },
            SettingsField::WasmDefaultTimeout => match value.trim().parse::<u64>() {
                Ok(timeout) if (MIN_WASM_TIMEOUT_MS..=MAX_WASM_TIMEOUT_MS).contains(&timeout) => {
                    self.set_field_error("wasm_timeout", None);
                    self.settings_apply_patch(cx, false, move |yaml| {
                        patch_wasm_default_timeout_ms(yaml, timeout)
                    });
                }
                _ => {
                    self.set_field_error(
                        "wasm_timeout",
                        Some(t("settings.plugins.wasm.error.timeout")),
                    );
                    cx.notify();
                }
            },
            other => {
                {
                    let form = &mut self.settings_ui.mcp_form;
                    match other {
                        SettingsField::McpBind => {
                            let (_, port) = split_mcp_bind(&form.bind);
                            form.bind = join_mcp_bind(&value, &port);
                        }
                        SettingsField::McpBindPort => {
                            let (ip, _) = split_mcp_bind(&form.bind);
                            form.bind = join_mcp_bind(&ip, &value);
                        }
                        SettingsField::McpTokenSecret => form.token_secret = value,
                        SettingsField::McpAccessAllow => form.access_allow = value,
                        SettingsField::McpAccessDeny => form.access_deny = value,
                        SettingsField::McpAllowedHosts => form.allowed_hosts = value,
                        SettingsField::McpAllowedOrigins => form.allowed_origins = value,
                        SettingsField::McpTrustedProxies => form.trusted_proxies = value,
                        SettingsField::McpMaxBodyBytes => form.max_body_bytes = value,
                        SettingsField::McpMaxConcurrent => form.max_concurrent_requests = value,
                        SettingsField::McpRequestTimeout => form.request_timeout_ms = value,
                        SettingsField::McpRateLimit => form.rate_limit_per_minute = value,
                        _ => {}
                    }
                }
                self.clear_mcp_diagnostics();
                self.settings_ui.save_error = None;
                // Listen/auth fields, access lists and limits all apply
                // immediately (debounced while typing); invalid input stays
                // inline and is never persisted.
                self.apply_mcp_immediate_text_field(other, cx);
            }
        }
    }

    pub(super) fn set_app_locale(&mut self, locale: Option<&'static str>, cx: &mut Context<Self>) {
        let locale = locale.map(str::to_string);
        self.settings_ui.dropdown = None;
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_app_locale(yaml, locale.as_deref())
        });
    }

    // ------------------------------------------------------------------
    // Anchored select dropdowns
    // ------------------------------------------------------------------

    pub(super) fn settings_dropdown_options(
        &self,
        kind: SettingsDropdownKind,
    ) -> Vec<(String, bool)> {
        match kind {
            SettingsDropdownKind::Language => {
                let current = self.settings.locale.as_deref();
                let normalized = current.and_then(crate::i18n::normalize_locale);
                vec![
                    (t("settings.language.auto"), current.is_none()),
                    ("中文（简体）".to_string(), normalized == Some("zh-CN")),
                    ("English".to_string(), normalized == Some("en-US")),
                ]
            }
            SettingsDropdownKind::RightClick => {
                let current = self.terminal_ui.right_click;
                [
                    (RightClickMode::Off, t("settings.terminal.right_click.off")),
                    (RightClickMode::Menu, t("settings.terminal.right_click.menu")),
                    (RightClickMode::Paste, t("settings.terminal.right_click.paste")),
                    (
                        RightClickMode::Clipboard,
                        t("settings.terminal.right_click.clipboard"),
                    ),
                ]
                .into_iter()
                .map(|(mode, label)| (label, current == mode))
                .collect()
            }
            SettingsDropdownKind::FontFamily => {
                let current = self.settings.mono_font.clone();
                font_family_choices(&current)
                    .into_iter()
                    .map(|label| {
                        let selected = label == current;
                        (label, selected)
                    })
                    .collect()
            }
            SettingsDropdownKind::FontSize => {
                let current = pixel_label(self.settings.mono_size);
                pixel_choices(FONT_SIZE_CHOICES, self.settings.mono_size)
                    .into_iter()
                    .map(|label| {
                        let selected = label == current;
                        (label, selected)
                    })
                    .collect()
            }
            SettingsDropdownKind::LineHeight => {
                let current = format_float(self.settings.line_height);
                numeric_choices(LINE_HEIGHT_CHOICES, self.settings.line_height)
                    .into_iter()
                    .map(|label| {
                        let selected = label == current;
                        (label, selected)
                    })
                    .collect()
            }
            SettingsDropdownKind::FontWeight => weight_choices(self.settings.font_weight),
            SettingsDropdownKind::FontWeightBold => {
                weight_choices(self.settings.font_weight_bold)
            }
            SettingsDropdownKind::CursorShape => {
                let current = self.terminal_ui.cursor_shape;
                cursor_shape_choices()
                    .into_iter()
                    .map(|(label, shape)| (label, shape == current))
                    .collect()
            }
            SettingsDropdownKind::Density => density_choices()
                .into_iter()
                .map(|(label, density)| (label, density == self.density))
                .collect(),
            SettingsDropdownKind::UiFont => {
                let current_system = is_system_ui_font(&self.settings.ui_font);
                let current = self.settings.ui_font.trim().to_string();
                ui_font_choices(&self.settings.ui_font)
                    .into_iter()
                    .map(|(label, value)| {
                        let selected = if value.is_empty() {
                            current_system
                        } else {
                            value == current
                        };
                        (label, selected)
                    })
                    .collect()
            }
            SettingsDropdownKind::UiSize => {
                let current = pixel_label(self.settings.ui_size);
                pixel_choices(UI_SIZE_CHOICES, self.settings.ui_size)
                    .into_iter()
                    .map(|label| {
                        let selected = label == current;
                        (label, selected)
                    })
                    .collect()
            }
            SettingsDropdownKind::UiScale => ui_scale_choices()
                .into_iter()
                .map(|(label, scale)| (label, (scale - self.ui_scale).abs() < 1e-4))
                .collect(),
        }
    }

    pub(super) fn toggle_settings_dropdown(
        &mut self,
        kind: SettingsDropdownKind,
        cx: &mut Context<Self>,
    ) {
        if self
            .settings_ui
            .dropdown
            .is_some_and(|open| open.kind == kind)
        {
            self.settings_ui.dropdown = None;
            cx.notify();
            return;
        }
        let options = self.settings_dropdown_options(kind);
        let highlighted = options
            .iter()
            .position(|(_, selected)| *selected)
            .unwrap_or(0);
        self.settings_ui.dropdown = Some(SettingsDropdown { kind, highlighted });
        cx.notify();
    }

    pub(super) fn move_settings_dropdown_highlight(&mut self, delta: i32, cx: &mut Context<Self>) {
        let Some(open) = self.settings_ui.dropdown else {
            return;
        };
        if delta == 0 {
            return;
        }
        let len = self.settings_dropdown_options(open.kind).len();
        if len == 0 {
            return;
        }
        let next = (open.highlighted as i32 + delta).rem_euclid(len as i32) as usize;
        self.settings_ui.dropdown = Some(SettingsDropdown {
            kind: open.kind,
            highlighted: next,
        });
        cx.notify();
    }

    pub(super) fn confirm_settings_dropdown_highlight(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.settings_ui.dropdown else {
            return;
        };
        self.apply_settings_dropdown_choice(open.kind, open.highlighted, window, cx);
    }

    pub(super) fn apply_settings_dropdown_choice(
        &mut self,
        kind: SettingsDropdownKind,
        index: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui.dropdown = None;
        match kind {
            SettingsDropdownKind::Language => match index {
                0 => self.set_app_locale(None, cx),
                1 => self.set_app_locale(Some("zh-CN"), cx),
                _ => self.set_app_locale(Some("en-US"), cx),
            },
            SettingsDropdownKind::RightClick => {
                let mode = match index {
                    0 => RightClickMode::Off,
                    1 => RightClickMode::Menu,
                    2 => RightClickMode::Paste,
                    _ => RightClickMode::Clipboard,
                };
                self.set_terminal_right_click(mode, cx);
            }
            SettingsDropdownKind::FontFamily => {
                if let Some(family) = font_family_choices(&self.settings.mono_font).get(index).cloned() {
                    self.handle_settings_field_change(SettingsField::FontFamily, family, cx);
                }
            }
            SettingsDropdownKind::FontSize => {
                if let Some(size) = numeric_choices(FONT_SIZE_CHOICES, self.settings.mono_size)
                    .get(index)
                    .cloned()
                {
                    self.handle_settings_field_change(SettingsField::FontSize, size, cx);
                }
            }
            SettingsDropdownKind::LineHeight => {
                if let Some(line_height) =
                    numeric_choices(LINE_HEIGHT_CHOICES, self.settings.line_height)
                        .get(index)
                        .cloned()
                {
                    self.handle_settings_field_change(SettingsField::LineHeight, line_height, cx);
                }
            }
            SettingsDropdownKind::FontWeight => {
                if let Some((label, _)) = weight_choices(self.settings.font_weight).get(index) {
                    if let Ok(weight) = label.parse::<u32>() {
                        self.set_font_weight(weight, cx);
                    }
                }
            }
            SettingsDropdownKind::FontWeightBold => {
                if let Some((label, _)) =
                    weight_choices(self.settings.font_weight_bold).get(index)
                {
                    if let Ok(weight) = label.parse::<u32>() {
                        self.set_font_weight_bold(weight, cx);
                    }
                }
            }
            SettingsDropdownKind::CursorShape => {
                if let Some(shape) = cursor_shape_choices()
                    .get(index)
                    .map(|(_, shape)| *shape)
                {
                    self.set_terminal_cursor_shape(shape, cx);
                }
            }
            SettingsDropdownKind::Density => {
                let density = match index {
                    0 => UiDensity::Compact,
                    1 => UiDensity::Cozy,
                    _ => UiDensity::Comfortable,
                };
                self.set_density(density, cx);
            }
            SettingsDropdownKind::UiFont => {
                if let Some((_, value)) = ui_font_choices(&self.settings.ui_font)
                    .get(index)
                    .cloned()
                {
                    self.handle_settings_field_change(SettingsField::UiFont, value, cx);
                }
            }
            SettingsDropdownKind::UiSize => {
                if let Some(size) = numeric_choices(UI_SIZE_CHOICES, self.settings.ui_size)
                    .get(index)
                    .cloned()
                {
                    self.handle_settings_field_change(SettingsField::UiSize, size, cx);
                }
            }
            SettingsDropdownKind::UiScale => {
                if let Some((_, scale)) = ui_scale_choices().get(index).cloned() {
                    self.set_ui_scale(scale, cx);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn set_density(&mut self, density: UiDensity, cx: &mut Context<Self>) {
        self.settings_apply_patch(cx, true, move |yaml| patch_app_density(yaml, density));
    }

    pub(super) fn set_font_weight(&mut self, weight: u32, cx: &mut Context<Self>) {
        let weight = weight.clamp(100, 900);
        self.settings_apply_patch(cx, true, move |yaml| patch_font_weight(yaml, weight));
    }

    pub(super) fn set_font_weight_bold(&mut self, weight: u32, cx: &mut Context<Self>) {
        let weight = weight.clamp(100, 900);
        self.settings_apply_patch(cx, true, move |yaml| patch_font_weight_bold(yaml, weight));
    }

    pub(super) fn set_terminal_cursor_shape(
        &mut self,
        shape: CursorShapePref,
        cx: &mut Context<Self>,
    ) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_terminal_cursor_shape(yaml, shape)
        });
    }

    pub(super) fn set_terminal_cursor_blink(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if !enabled {
            self.cursor_blink_visible = true;
        }
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_terminal_cursor_blink(yaml, enabled)
        });
    }

    pub(super) fn set_ui_scale(&mut self, scale: f32, cx: &mut Context<Self>) {
        let scale = scale.clamp(1.0, 1.5);
        self.settings_apply_patch(cx, true, move |yaml| patch_app_ui_scale(yaml, scale));
    }

    pub(super) fn set_restore_layout(&mut self, restore: bool, cx: &mut Context<Self>) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_workspace_restore_layout(yaml, restore)
        });
    }

    pub(super) fn set_font_ligatures(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_font_ligatures(yaml, enabled)
        });
    }

    pub(super) fn set_terminal_copy_on_select(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_terminal_copy_on_select(yaml, enabled)
        });
    }

    pub(super) fn set_terminal_right_click(&mut self, mode: RightClickMode, cx: &mut Context<Self>) {
        self.settings_ui.dropdown = None;
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_terminal_right_click(yaml, mode)
        });
    }

    pub(super) fn set_terminal_paste_on_middle_click(
        &mut self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_terminal_paste_on_middle_click(yaml, enabled)
        });
    }

    pub(super) fn set_terminal_scroll_on_input(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_terminal_scroll_on_input(yaml, enabled)
        });
    }

    pub(super) fn set_terminal_scroll_on_output(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_terminal_scroll_on_output(yaml, enabled)
        });
    }

    /// Enable/disable an external or WASM plugin by patching
    /// `plugins.entries.<id>.enabled` in `global.yaml` (comment-preserving,
    /// via the shared Core-backed settings save queue). Core `plugin.list`
    /// re-syncs after the save / `plugin.changed` reload.
    pub(super) fn set_plugin_enabled(
        &mut self,
        plugin_id: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_warning(t("settings.core_offline"), cx);
            cx.notify();
            return;
        }
        let id = plugin_id.to_string();
        // Optimistic immediate effect (also applied when the YAML reloads).
        for row in &mut self.plugins {
            if row.id == id {
                row.enabled = enabled;
                row.state = if enabled {
                    dotterm_protocol::PluginRuntimeState::Running
                } else {
                    dotterm_protocol::PluginRuntimeState::Disabled
                };
            }
        }
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_plugin_enabled(yaml, &id, enabled)
        });
        self.request_plugin_list();
        cx.notify();
    }

    pub(super) fn set_theme_mode_pref(&mut self, mode: ThemeModePref, cx: &mut Context<Self>) {
        self.settings_apply_patch(cx, true, move |yaml| patch_app_theme_mode(yaml, mode));
    }

    pub(super) fn select_color_theme(
        &mut self,
        theme_id: String,
        tab: ColorSchemeTab,
        cx: &mut Context<Self>,
    ) {
        self.settings_apply_patch(cx, true, move |yaml| match tab {
            ColorSchemeTab::Dark => patch_app_theme(yaml, &theme_id),
            ColorSchemeTab::Light => patch_app_theme_light(yaml, &theme_id),
        });
    }

    pub(super) fn toggle_color_tab(&mut self, tab: ColorSchemeTab, cx: &mut Context<Self>) {
        self.settings_ui.color_tab = tab;
        cx.notify();
    }

    pub(super) fn set_appearance_tab(
        &mut self,
        tab: AppearanceTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_ui.appearance_tab != tab {
            self.settings_ui.appearance_tab = tab;
            // Switching the outer tab hides the active tab's inputs (notably
            // the color search box); release focus so typing cannot leak into
            // a hidden field, and drop transient menu/capture state.
            self.settings_ui.dropdown = None;
            self.settings_ui.hotkey_capture = None;
            self.settings_ui.hotkey_capture_error = None;
            if let Some(handle) = &self.root_focus {
                window.focus(handle, cx);
            }
            cx.notify();
        }
    }

    // ------------------------------------------------------------------
    // MCP save / reset
    // ------------------------------------------------------------------

    pub(super) fn set_mcp_tab(
        &mut self,
        tab: McpTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_ui.mcp_tab != tab {
            self.settings_ui.mcp_tab = tab;
            // Switching tabs must keep form drafts, but any hidden input that
            // still owns focus has to release it so typing cannot leak into
            // another tab's field.
            if let Some(handle) = &self.root_focus {
                window.focus(handle, cx);
            }
            cx.notify();
        }
    }

    fn clear_mcp_diagnostics(&mut self) {
        self.settings_ui.diagnostics.retain(|d| {
            !(d.pointer.starts_with("/mcp_server")
                || d.code.contains("mcp")
                || d.message.contains("mcp_server"))
        });
    }

    fn mcp_base_yaml(&self) -> String {
        self.settings_ui
            .desired_content
            .clone()
            .or_else(|| self.doc_content())
            .unwrap_or_default()
    }

    fn mcp_live_base(&mut self, cx: &mut Context<Self>) -> Option<String> {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.settings_ui.save_status = SaveStatus::Error;
            self.settings_ui.save_error = Some(t("settings.core_offline"));
            self.notice_warning(t("settings.core_offline"), cx);
            cx.notify();
            return None;
        }
        if self.global_doc.is_none() {
            if !self.pending.values().any(|p| matches!(p, Pending::GlobalRead)) {
                let rid = self.ipc.profile_read("global");
                self.track(rid, Pending::GlobalRead);
            }
            self.settings_ui.save_status = SaveStatus::Error;
            self.settings_ui.save_error = Some(t("settings.core_offline_read"));
            self.notice_warning(t("settings.core_offline_read"), cx);
            self.settings_ui.pending_input_sync = true;
            cx.notify();
            return None;
        }
        Some(self.mcp_base_yaml())
    }

    fn remove_mcp_issues(&mut self, fields: &[&'static str]) {
        self.settings_ui
            .mcp_issues
            .retain(|issue| !fields.contains(&issue.field));
    }

    /// Apply the "启用 MCP 服务" switch linkage immediately.
    ///
    /// Enabling writes `enabled: true`, guarantees `transports` contains both
    /// `stdio` and `streamable-http`, turns on `http.auto_start` and persists a
    /// valid 64-char token (reusing the form token or generating a fresh one so
    /// enabling never fails token validation). Disabling writes
    /// `enabled: false` + `auto_start: false` and lets Core's reload stop the
    /// listener. Invalid state shows inline errors and is not persisted.
    pub(super) fn set_mcp_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let Some(base) = self.mcp_live_base(cx) else {
            return;
        };
        if !enabled {
            // Disabling must never be blocked by unrelated invalid drafts or a
            // manually broken document: always write enabled=false +
            // auto_start=false and let Core's reload stop the listener.
            self.settings_ui.mcp_form.enabled = false;
            self.settings_ui.mcp_form.auto_start = false;
            self.remove_mcp_issues(&["enabled", "transports", "auto_start"]);
            self.clear_mcp_diagnostics();
            self.settings_ui.mcp_start_after_save = false;
            self.settings_ui.save_error = None;
            self.settings_apply_patch(cx, true, move |yaml| {
                patch_mcp_service_toggle(yaml, false, None)
            });
            self.notice_success(t("settings.mcp.disabled_toast"), cx);
            self.schedule_mcp_status_refresh(700, cx);
            cx.notify();
            return;
        }
        let form = self.settings_ui.mcp_form.clone();
        let fresh_token = Self::fresh_mcp_token();
        let (candidate, generated_token, parsed) =
            mcp_service_toggle_candidate(&base, &form, true, &fresh_token);
        match parsed {
            Ok(data) => {
                // The enable linkage carries a valid token (possibly freshly
                // generated) so stale token errors no longer apply.
                self.remove_mcp_issues(&[
                    "enabled",
                    "transports",
                    "auto_start",
                    "token_secret",
                ]);
                self.clear_mcp_diagnostics();
                self.settings_ui.mcp_form.enabled = candidate.enabled;
                self.settings_ui.mcp_form.stdio = candidate.stdio;
                self.settings_ui.mcp_form.streamable_http = candidate.streamable_http;
                self.settings_ui.mcp_form.auto_start = candidate.auto_start;
                self.settings_ui.mcp_form.token_secret =
                    candidate.token_secret.trim().to_string();
                if generated_token.is_some() {
                    // Keep the revealed token input in sync with the generated
                    // value on the next render (no input change event).
                    self.settings_ui.pending_input_sync = true;
                }
                self.settings_ui.mcp_start_after_save = true;
                self.settings_ui.save_error = None;
                let token_secret = data.token_secret.clone();
                self.settings_apply_patch(cx, true, move |yaml| {
                    patch_mcp_service_toggle(yaml, true, token_secret.as_deref())
                });
                self.notice_success(t("settings.mcp.enabled_toast"), cx);
                self.schedule_mcp_status_refresh(700, cx);
                cx.notify();
            }
            Err(issues) => {
                self.remove_mcp_issues(&[
                    "enabled",
                    "transports",
                    "auto_start",
                    "bind",
                    "token_secret",
                ]);
                self.settings_ui.mcp_issues.extend(issues);
                self.settings_ui.save_error = None;
                self.settings_ui.mcp_start_after_save = false;
                cx.notify();
            }
        }
    }

    /// Show a coalesced "MCP settings updated" toast after the last accepted
    /// immediate write (keyed by the monotonic save sequence).
    fn schedule_mcp_applied_toast(&mut self, cx: &mut Context<Self>) {
        let seq = self.settings_ui.save_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(450))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.settings_ui.save_seq == seq {
                    this.notice_success(t("settings.mcp.applied_toast"), cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Apply an immediate single-field listen/auth, access-list or limits edit
    /// (debounced while typing). Invalid values show inline errors and are not
    /// persisted; valid values patch only the edited field in `global.yaml`.
    fn apply_mcp_immediate_text_field(
        &mut self,
        field: SettingsField,
        cx: &mut Context<Self>,
    ) {
        let Some(base) = self.mcp_live_base(cx) else {
            return;
        };
        let form = self.settings_ui.mcp_form.clone();
        let mut listen_auth = false;
        let (target, data, issues): (_, _, Vec<McpIssue>) = match field {
            SettingsField::McpBind | SettingsField::McpBindPort => {
                listen_auth = true;
                let (data, issues) = mcp_field_candidate(&base, |f| f.bind = form.bind.clone());
                ("bind", data, issues)
            }
            SettingsField::McpTokenSecret => {
                listen_auth = true;
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.token_secret = form.token_secret.clone()
                });
                ("token_secret", data, issues)
            }
            SettingsField::McpAccessAllow => {
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.access_allow = form.access_allow.clone()
                });
                ("access.allow", data, issues)
            }
            SettingsField::McpAccessDeny => {
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.access_deny = form.access_deny.clone()
                });
                ("access.deny", data, issues)
            }
            SettingsField::McpAllowedHosts => {
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.allowed_hosts = form.allowed_hosts.clone()
                });
                ("access.allowed_hosts", data, issues)
            }
            SettingsField::McpAllowedOrigins => {
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.allowed_origins = form.allowed_origins.clone()
                });
                ("access.allowed_origins", data, issues)
            }
            SettingsField::McpTrustedProxies => {
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.trusted_proxies = form.trusted_proxies.clone()
                });
                ("access.trusted_proxies", data, issues)
            }
            SettingsField::McpMaxBodyBytes => {
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.max_body_bytes = form.max_body_bytes.clone()
                });
                ("limits.max_body_bytes", data, issues)
            }
            SettingsField::McpMaxConcurrent => {
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.max_concurrent_requests = form.max_concurrent_requests.clone()
                });
                ("limits.max_concurrent_requests", data, issues)
            }
            SettingsField::McpRequestTimeout => {
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.request_timeout_ms = form.request_timeout_ms.clone()
                });
                ("limits.request_timeout_ms", data, issues)
            }
            SettingsField::McpRateLimit => {
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.rate_limit_per_minute = form.rate_limit_per_minute.clone()
                });
                ("limits.rate_limit_per_minute", data, issues)
            }
            _ => return,
        };
        let relevant: Vec<McpIssue> = issues
            .into_iter()
            .filter(|issue| issue.field == target)
            .collect();
        self.remove_mcp_issues(&[target]);
        if !relevant.is_empty() {
            self.settings_ui.mcp_issues.extend(relevant);
            self.settings_ui.save_error = None;
            cx.notify();
            return;
        }
        self.clear_mcp_diagnostics();
        self.settings_ui.save_error = None;
        match field {
            SettingsField::McpBind | SettingsField::McpBindPort => {
                let bind = data.bind.clone();
                self.settings_apply_patch(cx, false, move |yaml| patch_mcp_bind(yaml, &bind));
            }
            SettingsField::McpTokenSecret => {
                let token = data.token_secret.clone();
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_token_secret(yaml, token.as_deref())
                });
            }
            SettingsField::McpAccessAllow => {
                let items = data.access.allow.clone();
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_access_list(yaml, target, &items)
                });
            }
            SettingsField::McpAccessDeny => {
                let items = data.access.deny.clone();
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_access_list(yaml, target, &items)
                });
            }
            SettingsField::McpAllowedHosts => {
                let items = data.access.allowed_hosts.clone();
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_access_list(yaml, target, &items)
                });
            }
            SettingsField::McpAllowedOrigins => {
                let items = data.access.allowed_origins.clone();
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_access_list(yaml, target, &items)
                });
            }
            SettingsField::McpTrustedProxies => {
                let items = data.access.trusted_proxies.clone();
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_access_list(yaml, target, &items)
                });
            }
            SettingsField::McpMaxBodyBytes => {
                let value = data.limits.max_body_bytes as i64;
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_limit(yaml, target, value)
                });
            }
            SettingsField::McpMaxConcurrent => {
                let value = i64::from(data.limits.max_concurrent_requests);
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_limit(yaml, target, value)
                });
            }
            SettingsField::McpRequestTimeout => {
                let value = data.limits.request_timeout_ms as i64;
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_limit(yaml, target, value)
                });
            }
            SettingsField::McpRateLimit => {
                let value = i64::from(data.limits.rate_limit_per_minute);
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_limit(yaml, target, value)
                });
            }
            _ => {}
        }
        if listen_auth {
            // Listen/auth edits feed Core's embedded HTTP reload path.
            self.schedule_mcp_status_refresh(700, cx);
            self.schedule_mcp_applied_toast(cx);
        }
        cx.notify();
    }

    /// Generate a fresh 384-bit CSPRNG bearer token encoded as 64 base64 chars.
    pub(super) fn fresh_mcp_token() -> String {
        use base64::Engine as _;
        use rand::RngCore;
        let mut bytes = [0u8; 48];
        rand::rngs::OsRng.fill_bytes(&mut bytes);
        let token = base64::engine::general_purpose::STANDARD.encode(bytes);
        debug_assert_eq!(token.len(), 64);
        token
    }

    /// Fill a generated default token when the document has none, keeping an
    /// already generated in-memory token stable across form resyncs.
    fn with_default_mcp_token(&self, mut form: McpForm) -> McpForm {
        if form.token_secret.trim().is_empty() {
            let previous = self.settings_ui.mcp_form.token_secret.trim();
            form.token_secret = if previous.is_empty() {
                Self::fresh_mcp_token()
            } else {
                previous.to_string()
            };
        }
        form
    }

    /// Generate a fresh 384-bit CSPRNG bearer token and persist it immediately
    /// (validated first; a token validation failure never echoes the value).
    pub(super) fn generate_mcp_token(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(base) = self.mcp_live_base(cx) else {
            return;
        };
        let token = Self::fresh_mcp_token();
        let field = self
            .settings_ui
            .inputs
            .get(&SettingsField::McpTokenSecret)
            .cloned();
        if let Some(entity) = field {
            entity.update(cx, |state, cx| state.set_value(token.clone(), window, cx));
        }
        self.settings_ui.mcp_form.token_secret = token.clone();
        self.settings_ui.mcp_token_revealed = true;
        let (data, issues) =
            mcp_field_candidate(&base, |f| f.token_secret = token.clone());
        let relevant: Vec<McpIssue> = issues
            .into_iter()
            .filter(|issue| issue.field == "token_secret")
            .collect();
        self.remove_mcp_issues(&["token_secret"]);
        if !relevant.is_empty() {
            self.settings_ui.mcp_issues.extend(relevant);
            self.settings_ui.save_error = None;
            cx.notify();
            return;
        }
        self.clear_mcp_diagnostics();
        self.settings_ui.save_error = None;
        let token_secret = data.token_secret.clone();
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_mcp_token_secret(yaml, token_secret.as_deref())
        });
        self.notice_success(t("settings.mcp.token.regenerated"), cx);
        self.schedule_mcp_status_refresh(700, cx);
        cx.notify();
    }

    pub(super) fn toggle_mcp_token_reveal(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.mcp_token_revealed = !self.settings_ui.mcp_token_revealed;
        cx.notify();
    }

    /// Apply the `allow_non_loopback` switch immediately. Invalid bind/token
    /// combinations show inline errors and are not persisted.
    pub(super) fn set_mcp_allow_non_loopback(&mut self, value: bool, cx: &mut Context<Self>) {
        let Some(base) = self.mcp_live_base(cx) else {
            return;
        };
        let (data, issues) = mcp_field_candidate(&base, |f| f.allow_non_loopback = value);
        let relevant: Vec<McpIssue> = issues
            .into_iter()
            .filter(|issue| issue.field == "bind")
            .collect();
        self.remove_mcp_issues(&["bind"]);
        if !relevant.is_empty() {
            self.settings_ui.mcp_issues.extend(relevant);
            self.settings_ui.save_error = None;
            cx.notify();
            return;
        }
        self.settings_ui.mcp_form.allow_non_loopback = data.allow_non_loopback;
        self.clear_mcp_diagnostics();
        self.settings_ui.save_error = None;
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_mcp_allow_non_loopback(yaml, value)
        });
        self.schedule_mcp_status_refresh(700, cx);
        self.schedule_mcp_applied_toast(cx);
        cx.notify();
    }

    /// Tool-group switches write `permissions.tools.deny` immediately.
    pub(super) fn set_mcp_tool_group(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.mcp_live_base(cx).is_none() {
            return;
        }
        let Some(on) = self.settings_ui.mcp_form.tool_groups.get_mut(index) else {
            return;
        };
        *on = !*on;
        let groups = self.settings_ui.mcp_form.tool_groups.clone();
        self.remove_mcp_issues(&[
            "permissions",
            "permissions.default",
            "permissions.tools_allow",
            "permissions.tools_deny",
        ]);
        self.clear_mcp_diagnostics();
        self.settings_ui.save_error = None;
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_mcp_tool_groups(yaml, &groups)
        });
        cx.notify();
    }

    /// Per-group session permission overrides apply immediately.
    pub(super) fn set_mcp_session_group(
        &mut self,
        group_id: String,
        allowed: bool,
        cx: &mut Context<Self>,
    ) {
        if self.mcp_live_base(cx).is_none() {
            return;
        }
        self.settings_ui
            .mcp_form
            .session_groups
            .insert(group_id, allowed);
        let groups = self.settings_ui.mcp_form.session_groups.clone();
        self.remove_mcp_issues(&["session_access.groups"]);
        self.clear_mcp_diagnostics();
        self.settings_ui.save_error = None;
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_mcp_session_groups(yaml, &groups)
        });
        cx.notify();
    }

    /// Per-session permission overrides apply immediately.
    pub(super) fn set_mcp_session_profile(
        &mut self,
        profile_id: String,
        allowed: bool,
        cx: &mut Context<Self>,
    ) {
        if self.mcp_live_base(cx).is_none() {
            return;
        }
        self.settings_ui
            .mcp_form
            .session_profiles
            .insert(profile_id, allowed);
        let profiles = self.settings_ui.mcp_form.session_profiles.clone();
        self.remove_mcp_issues(&["session_access.profiles"]);
        self.clear_mcp_diagnostics();
        self.settings_ui.save_error = None;
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_mcp_session_profiles(yaml, &profiles)
        });
        cx.notify();
    }

    /// Un-grouped / temporary session permission applies immediately.
    pub(super) fn set_mcp_allow_temporary_sessions(
        &mut self,
        allowed: bool,
        cx: &mut Context<Self>,
    ) {
        if self.mcp_live_base(cx).is_none() {
            return;
        }
        self.settings_ui.mcp_form.allow_temporary_sessions = allowed;
        self.remove_mcp_issues(&["session_access.allow_temporary"]);
        self.clear_mcp_diagnostics();
        self.settings_ui.save_error = None;
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_mcp_allow_temporary_sessions(yaml, allowed)
        });
        cx.notify();
    }

    /// Select the client access mode (HTTP embedded service vs stdio child
    /// process) shown in the MCP Basic tab.
    pub(super) fn set_mcp_client_access(
        &mut self,
        mode: McpClientAccess,
        cx: &mut Context<Self>,
    ) {
        if self.settings_ui.mcp_client_access != mode {
            self.settings_ui.mcp_client_access = mode;
            cx.notify();
        }
    }

    /// Build a one-click install prompt (URL + Bearer token) that can be pasted
    /// straight to an AI Agent to register this MCP Server. In stdio mode the
    /// copy-ready child-process preset is copied instead.
    pub(super) fn copy_mcp_install_prompt(&mut self, cx: &mut Context<Self>) {
        if self.settings_ui.mcp_client_access == McpClientAccess::Stdio {
            let config = mcp_stdio_config_json();
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(config));
            self.notice_success(t("settings.mcp.client.stdio_copied"), cx);
            return;
        }
        let form = self.settings_ui.mcp_form.clone();
        match mcp_http_copy_config(&form) {
            Ok(config) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(config));
                self.notice_success(t("settings.mcp.install_prompt_copied"), cx);
            }
            Err(key) => self.notice_warning(t(key), cx),
        }
    }

    pub(super) fn mcp_install_preview(&self) -> String {
        mcp_client_preview_text(
            McpClientAccess::Http,
            &self.settings_ui.mcp_form,
            self.settings_ui.mcp_token_revealed,
        )
    }

    pub(super) fn request_mcp_status(&mut self) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            return;
        }
        let rid = self.ipc.mcp_http_status();
        self.track(rid, Pending::McpHttpStatus);
    }

    pub(super) fn schedule_mcp_status_refresh(
        &mut self,
        delay_ms: u64,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay_ms))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.request_mcp_status();
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn control_mcp_service(
        &mut self,
        action: &'static str,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_warning(t("settings.core_offline"), cx);
            return;
        }
        if self.settings_ui.mcp_control_in_flight {
            return;
        }
        self.settings_ui.mcp_control_in_flight = true;
        let rid = self.ipc.mcp_http_control(action);
        self.track(
            rid,
            Pending::McpHttpControl {
                action: action.to_string(),
            },
        );
        cx.notify();
    }

    pub(super) fn apply_mcp_status_response(
        &mut self,
        mut servers: Vec<dotterm_protocol::McpServerStatus>,
        pending: Pending,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui.mcp_control_in_flight = false;
        let Some(status) = servers.pop() else {
            return;
        };
        let failed = status.state == dotterm_protocol::McpState::Failed
            || status.error.is_some();
        let error = status.error.clone();
        self.settings_ui.mcp_status = Some(status);
        match pending {
            Pending::McpHttpControl { action } => {
                if failed {
                    let text = error
                        .map(|raw| super::settings_view::mcp_service_error_text(&raw))
                        .unwrap_or_else(|| t("settings.mcp.control.failed"));
                    self.notice_error(text, cx);
                } else {
                    let key = match action.as_str() {
                        "stop" => "settings.mcp.control.stopped",
                        "restart" => "settings.mcp.control.restarted",
                        _ => "settings.mcp.control.started",
                    };
                    self.notice_success(t(key), cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Raw config file page
    // ------------------------------------------------------------------

    pub(super) fn save_config_text(&mut self, cx: &mut Context<Self>) {
        if !config_text_is_valid(&self.settings_ui.config_text) {
            self.settings_ui.save_status = SaveStatus::Error;
            self.settings_ui.save_error = Some(t("settings.config_file.invalid_syntax"));
            cx.notify();
            return;
        }
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.settings_ui.save_status = SaveStatus::Error;
            self.settings_ui.save_error = Some(t("settings.core_offline"));
            self.notice_warning(t("settings.core_offline"), cx);
            cx.notify();
            return;
        }
        if self.global_doc.is_none() {
            let rid = self.ipc.profile_read("global");
            self.track(rid, Pending::GlobalRead);
            self.settings_ui.save_status = SaveStatus::Error;
            self.settings_ui.save_error = Some(t("settings.core_offline_read"));
            cx.notify();
            return;
        }
        let content = self.settings_ui.config_text.clone();
        self.settings_ui.desired_content = Some(content.clone());
        self.settings_ui.save_seq = self.settings_ui.save_seq.wrapping_add(1);
        self.settings_ui.config_dirty = false;
        self.settings_ui.save_status = SaveStatus::Dirty;
        self.settings_ui.save_error = None;
        self.apply_global_content_locally(&content, cx);
        self.flush_global_save(cx);
    }

    // ------------------------------------------------------------------
    // Hotkey capture and binding edits
    // ------------------------------------------------------------------

    pub(super) fn begin_hotkey_capture(&mut self, action: &str, cx: &mut Context<Self>) {
        self.settings_ui.hotkey_capture = Some(action.to_string());
        self.settings_ui.hotkey_capture_error = None;
        cx.notify();
    }

    pub(super) fn cancel_hotkey_capture(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.hotkey_capture = None;
        self.settings_ui.hotkey_capture_error = None;
        cx.notify();
    }

    /// Handle keys while capturing a new hotkey combo. Returns `true` when the
    /// event was consumed.
    pub(super) fn handle_hotkey_capture(
        &mut self,
        event: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(action) = self.settings_ui.hotkey_capture.clone() else {
            return false;
        };
        let ks = &event.keystroke;
        let mods = crate::keymap::ModifierState {
            ctrl: ks.modifiers.control,
            alt: ks.modifiers.alt,
            shift: ks.modifiers.shift,
            platform: ks.modifiers.platform,
        };
        let key = ks.key.to_ascii_lowercase();
        if key == "escape" && !mods.ctrl && !mods.alt && !mods.shift && !mods.platform {
            self.cancel_hotkey_capture(cx);
            return true;
        }
        let Some(combo) = format_hotkey_combo(&ks.key, ks.key_char.as_deref(), mods) else {
            // Bare modifiers / unsupported keys: keep waiting.
            return true;
        };
        if combo_conflicts(
            &self.settings.keymap_bindings,
            &self.settings.keymap_disabled_bindings,
            &combo,
        ) {
            let msg = t_args(
                "settings.hotkeys.duplicate",
                &[("keys", combo.clone())],
            );
            self.settings_ui.hotkey_capture = None;
            self.settings_ui.hotkey_capture_error = Some(msg);
            cx.notify();
            return true;
        }
        let mut next_bindings = self.settings.keymap_bindings.clone();
        let mut next_disabled = self.settings.keymap_disabled_bindings.clone();
        // Re-capturing a disabled default for the same action restores the
        // default (removes it from disabled_bindings) instead of adding a
        // duplicate custom binding or reporting a conflict.
        if capture_restores_disabled_default(&next_disabled, &action, &combo) {
            remove_disabled_binding(&mut next_disabled, &action, &combo);
        } else {
            // A combo disabled for another action may still be taken by a
            // custom binding (custom bindings resolve before defaults; the
            // other action's default stays disabled).
            next_bindings.push((action, combo));
        }
        self.settings_ui.hotkey_capture = None;
        self.settings_ui.hotkey_capture_error = None;
        self.settings_apply_patch(cx, true, move |yaml| {
            let yaml = patch_keymap_bindings(yaml, &next_bindings);
            patch_keymap_disabled_bindings(&yaml, &next_disabled)
        });
        true
    }

    pub(super) fn remove_hotkey_binding(
        &mut self,
        action: &str,
        keys: &str,
        cx: &mut Context<Self>,
    ) {
        let mut next = self.settings.keymap_bindings.clone();
        if !remove_binding(&mut next, action, keys) {
            return;
        }
        self.settings_apply_patch(cx, true, move |yaml| patch_keymap_bindings(yaml, &next));
    }

    /// Disable one built-in default chip: appends `(action, keys)` to
    /// `keymap.disabled_bindings` (comment-preserving) so the default no
    /// longer resolves or shows on the Hotkeys page. Re-capturing the same
    /// default key for this action restores it.
    pub(super) fn disable_default_hotkey(
        &mut self,
        action: &str,
        keys: &str,
        cx: &mut Context<Self>,
    ) {
        let mut next = self.settings.keymap_disabled_bindings.clone();
        if binding_disabled(&next, action, keys) {
            return;
        }
        next.push((action.to_string(), keys.to_string()));
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_keymap_disabled_bindings(yaml, &next)
        });
    }

    pub(super) fn configured_bindings_for(&self, action: &str) -> Vec<String> {
        bindings_for_action(&self.settings.keymap_bindings, action)
            .into_iter()
            .map(str::to_string)
            .collect()
    }

    /// True when the built-in default `keys` for `action` was disabled.
    pub(super) fn default_binding_disabled_for(&self, action: &str, keys: &str) -> bool {
        binding_disabled(&self.settings.keymap_disabled_bindings, action, keys)
    }

    // ------------------------------------------------------------------
    // Theme helpers
    // ------------------------------------------------------------------

    /// All known themes: `(id, display name, mode)`, sorted by id (built-ins
    /// included via `ThemeRegistry`).
    pub(super) fn theme_list(&self) -> Vec<(String, String, dotterm_theme::ThemeMode)> {
        self.theme_registry
            .ids()
            .into_iter()
            .filter_map(|id| {
                self.theme_registry.get(id).map(|def| {
                    (id.to_string(), def.name.clone(), def.mode)
                })
            })
            .collect()
    }

    // ------------------------------------------------------------------
    // External links / folders
    // ------------------------------------------------------------------

    pub(super) fn open_external_url(&mut self, url: &str, cx: &mut Context<Self>) {
        if let Err(err) = launch_url(url) {
            self.notice_error(
                t_args("notices.open_url_failed", &[("message", err)]),
                cx,
            );
        }
    }

    pub(super) fn open_plugins_folder(&mut self, cx: &mut Context<Self>) {
        let dir = dotterm_paths::plugins_dir();
        if let Err(err) = std::fs::create_dir_all(&dir) {
            self.notice_error(
                t_args("notices.open_folder_failed", &[("message", err.to_string())]),
                cx,
            );
            return;
        }
        if let Err(err) = crate::external_open::open_folder(&dir) {
            self.notice_error(
                t_args("notices.open_folder_failed", &[("message", err)]),
                cx,
            );
        }
    }

    /// Quietly copy the active terminal selection (copy-on-select / clipboard
    /// right-click) without user-facing notices.
    pub(super) fn copy_selection_silent(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session_id) = self.active_session_id() else {
            return false;
        };
        let Some(session) = self.sessions.get(&session_id) else {
            return false;
        };
        let Some(selection) = session.selection.filter(|s| !s.is_empty()) else {
            return false;
        };
        let frame = session.grid.frame();
        let text = dotterm_terminal_render::selected_text(&frame, &selection);
        if text.is_empty() {
            return false;
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        true
    }
}

fn parse_range_f32(raw: &str, min: f32, max: f32) -> Option<f32> {
    let value: f32 = raw.trim().parse().ok()?;
    if value.is_finite() && (min..=max).contains(&value) {
        Some(value)
    } else {
        None
    }
}

/// Copy payload for the HTTP client access mode: requires a printable bearer
/// token (never copied for a keychain-only `secret://` reference) and a bind
/// with an explicit port.
fn mcp_http_copy_config(form: &McpForm) -> Result<String, &'static str> {
    let token = form.token_secret.trim();
    if token.is_empty() || token.starts_with("secret://") {
        return Err("settings.mcp.install_prompt_need_token");
    }
    let bind = form.bind.trim();
    let (_, port) = split_mcp_bind(bind);
    if bind.is_empty() || port.trim().is_empty() {
        return Err("settings.mcp.install_prompt_need_bind");
    }
    Ok(mcp_install_config_json(bind, token))
}

/// Client access preview text for the selected mode. HTTP masks the bearer
/// token unless revealed; stdio never needs a token or listener.
fn mcp_client_preview_text(mode: McpClientAccess, form: &McpForm, revealed: bool) -> String {
    match mode {
        McpClientAccess::Http => {
            let token = if revealed {
                form.token_secret.trim().to_string()
            } else {
                masked_mcp_token(&form.token_secret)
            };
            mcp_install_config_json(&form.bind, &token)
        }
        McpClientAccess::Stdio => mcp_stdio_config_json(),
    }
}

fn parse_px_f32(raw: &str, min: f32, max: f32) -> Option<f32> {
    let trimmed = raw.trim();
    let number = if trimmed.len() >= 2
        && trimmed
            .get(trimmed.len() - 2..)
            .is_some_and(|unit| unit.eq_ignore_ascii_case("px"))
    {
        trimmed[..trimmed.len() - 2].trim_end()
    } else {
        trimmed
    };
    parse_range_f32(number, min, max)
}

fn launch_url(url: &str) -> Result<(), String> {
    let mut cmd = if cfg!(target_os = "windows") {
        let mut cmd = std::process::Command::new("cmd");
        cmd.args(["/C", "start", "", url]);
        cmd
    } else if cfg!(target_os = "macos") {
        let mut cmd = std::process::Command::new("open");
        cmd.arg(url);
        cmd
    } else {
        let mut cmd = std::process::Command::new("xdg-open");
        cmd.arg(url);
        cmd
    };
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::{AppearanceTab, McpTab};
    use crate::settings_config::CursorShapePref;

    #[test]
    fn appearance_tab_ids_and_titles_are_complete() {
        assert_eq!(AppearanceTab::ALL.len(), 2);
        assert_eq!(AppearanceTab::default(), AppearanceTab::Font);
        let mut ids: Vec<&str> = AppearanceTab::ALL.iter().map(|tab| tab.id()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids, vec!["colors", "font"]);
        for tab in AppearanceTab::ALL {
            assert!(!tab.title_key().is_empty());
        }
    }

    #[test]
    fn mcp_tab_ids_titles_and_issue_mapping_are_complete() {
        assert_eq!(McpTab::ALL.len(), 3);
        let mut ids: Vec<&str> = McpTab::ALL.iter().map(|tab| tab.id()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 3);
        let mut titles: Vec<&str> = McpTab::ALL.iter().map(|tab| tab.title_key()).collect();
        titles.sort();
        titles.dedup();
        assert_eq!(titles.len(), 3);
        for tab in McpTab::ALL {
            assert_eq!(McpTab::from_id(tab.id()), tab);
        }
        assert_eq!(McpTab::for_issue_field("transports"), McpTab::Basic);
        assert_eq!(McpTab::for_issue_field("auto_start"), McpTab::Basic);
        assert_eq!(McpTab::for_issue_field("bind"), McpTab::Basic);
        assert_eq!(McpTab::for_issue_field("token_secret"), McpTab::Basic);
        assert_eq!(McpTab::for_issue_field("access.allow"), McpTab::Access);
        assert_eq!(McpTab::for_issue_field("access.allowed_origins"), McpTab::Access);
        assert_eq!(McpTab::for_issue_field("limits.rate_limit_per_minute"), McpTab::Access);
        assert_eq!(McpTab::for_issue_field("session_access.groups"), McpTab::Sessions);
        assert_eq!(McpTab::for_issue_field("session_access.profiles"), McpTab::Sessions);
        assert_eq!(McpTab::for_issue_field("session_access.allow_temporary"), McpTab::Sessions);
        assert_eq!(
            McpTab::for_issue_field("permissions.tools_allow"),
            McpTab::Access
        );
    }

    #[test]
    fn font_size_choices_include_px_unit_and_accept_px_input() {
        assert_eq!(super::pixel_label(18.0), "18 px");
        assert_eq!(super::pixel_label(13.0), "13 px");
        let choices = super::pixel_choices(super::FONT_SIZE_CHOICES, 18.0);
        assert_eq!(choices[0], "18 px");
        assert!(choices.contains(&"13 px".to_string()));
        let ui_choices = super::pixel_choices(super::UI_SIZE_CHOICES, 13.0);
        assert_eq!(ui_choices[0], "13 px");
        assert!(ui_choices.contains(&"15 px".to_string()));
        // Zoom levels keep 100/110/115/125/150 with 115% selectable.
        assert_eq!(
            super::UI_SCALE_CHOICES,
            &[1.0, 1.1, 1.15, 1.25, 1.5]
        );
        let scale_choices = super::ui_scale_choices();
        assert!(scale_choices.iter().any(|(label, scale)| {
            label == "115%" && (*scale - 1.15).abs() < 1e-6
        }));

        assert_eq!(super::parse_px_f32("18 px", 6.0, 48.0), Some(18.0));
        assert_eq!(super::parse_px_f32("18px", 6.0, 48.0), Some(18.0));
        assert_eq!(super::parse_px_f32(" 18 PX ", 6.0, 48.0), Some(18.0));
        assert_eq!(super::parse_px_f32("18", 6.0, 48.0), Some(18.0));
        assert_eq!(super::parse_px_f32("18 px", 8.0, 20.0), Some(18.0));
        assert_eq!(super::parse_px_f32("5 px", 6.0, 48.0), None);
        assert_eq!(super::parse_px_f32("汉字", 6.0, 48.0), None);
        assert_eq!(super::parse_px_f32("px", 6.0, 48.0), None);
    }

    #[test]
    fn cursor_shape_choices_cover_all_shapes_in_order() {
        let shapes: Vec<CursorShapePref> = super::cursor_shape_choices()
            .into_iter()
            .map(|(_, shape)| shape)
            .collect();
        assert_eq!(
            shapes,
            vec![
                CursorShapePref::Block,
                CursorShapePref::Beam,
                CursorShapePref::Underline
            ]
        );
    }

    #[test]
    fn mcp_service_toggle_and_immediate_listen_auth_round_trip() {
        use crate::settings_config::{
            mcp_field_candidate, mcp_service_toggle_candidate, mcp_stdio_config_json,
            parse_mcp_settings, patch_mcp_allow_non_loopback, patch_mcp_bind, patch_mcp_limit,
            patch_mcp_service_toggle, patch_mcp_token_secret, McpForm,
        };
        use super::McpClientAccess;
        let base = "# doc\nschema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: false\n  transports: [stdio]\n  http:\n    auto_start: false\n    bind: 127.0.0.1:8787\n";
        let token = "q8Z2mN5pL1xR7vT9wY3bC6dF0hJ4kM8nP2qS5uV8xZ1aB4cE7gI0jK3lM6nO9pQ2";
        let mut form = McpForm::from_data(&parse_mcp_settings(base));
        form.token_secret = token.into();
        // Enabling persists enabled + stdio/streamable-http + auto_start + token.
        let (_candidate, generated, parsed) =
            mcp_service_toggle_candidate(base, &form, true, "fresh");
        assert!(generated.is_none());
        let data = parsed.expect("enable candidate valid");
        let next = patch_mcp_service_toggle(base, true, data.token_secret.as_deref());
        assert!(next.contains("# doc"));
        let after = parse_mcp_settings(&next);
        assert!(after.enabled && after.stdio && after.streamable_http && after.auto_start);
        assert_eq!(after.token_secret.as_deref(), Some(token));
        // A missing token is generated so enabling never fails validation.
        let mut missing = form.clone();
        missing.token_secret = String::new();
        let (_candidate, generated, parsed) =
            mcp_service_toggle_candidate(&next, &missing, true, token);
        assert_eq!(generated.as_deref(), Some(token));
        assert!(parsed.is_ok());
        // Disabling stops the listener (enabled false + auto_start false) while
        // keeping transports and token untouched.
        let disabled = patch_mcp_service_toggle(&next, false, None);
        let after = parse_mcp_settings(&disabled);
        assert!(!after.enabled && !after.auto_start);
        assert!(after.stdio && after.streamable_http);
        assert_eq!(after.token_secret.as_deref(), Some(token));
        // Single-field listen/auth patches compose immediately and keep comments.
        let mut updated = patch_mcp_bind(&next, "0.0.0.0:9000");
        updated = patch_mcp_allow_non_loopback(&updated, true);
        updated = patch_mcp_token_secret(&updated, Some(token));
        updated = patch_mcp_limit(&updated, "limits.max_body_bytes", 4096);
        assert!(updated.contains("# doc"));
        let after = parse_mcp_settings(&updated);
        assert_eq!(after.bind, "0.0.0.0:9000");
        assert!(after.allow_non_loopback);
        assert_eq!(after.limits.max_body_bytes, 4096);
        // Invalid bind edits are rejected locally before any patch is written.
        let (_data, issues) = mcp_field_candidate(&next, |f| {
            f.bind = "0.0.0.0:9000".into();
            f.allow_non_loopback = false;
        });
        assert!(issues.iter().any(|issue| issue.field == "bind"), "{issues:?}");
        // Client access defaults to HTTP; stdio preset stays complete.
        assert_eq!(McpClientAccess::default(), McpClientAccess::Http);
        let stdio: serde_json::Value =
            serde_json::from_str(&mcp_stdio_config_json()).expect("stdio json");
        assert_eq!(stdio["mcpServers"]["dotterm"]["command"], "dotterm");
        assert_eq!(stdio["mcpServers"]["dotterm"]["args"], serde_json::json!(["mcp"]));
    }

    #[test]
    fn mcp_client_preview_and_copy_match_http_and_stdio_modes() {
        use super::{mcp_client_preview_text, mcp_http_copy_config, McpClientAccess};
        use crate::settings_config::McpForm;
        let token = "q8Z2mN5pL1xR7vT9wY3bC6dF0hJ4kM8nP2qS5uV8xZ1aB4cE7gI0jK3lM6nO9pQ2";
        let mut form = McpForm::default();
        form.bind = "127.0.0.1:8787".into();
        form.token_secret = token.into();
        // HTTP preview masks the token by default and reveals it when asked.
        let masked = mcp_client_preview_text(McpClientAccess::Http, &form, false);
        assert!(masked.contains("http://127.0.0.1:8787/mcp"), "{masked}");
        assert!(masked.contains("Bearer q8Z2••••••••9pQ2"), "{masked}");
        assert!(
            !masked.contains(token),
            "masked preview must not leak the full token"
        );
        let revealed = mcp_client_preview_text(McpClientAccess::Http, &form, true);
        assert!(revealed.contains(&format!("Bearer {token}")), "{revealed}");
        // Copy always uses the full HTTP token (matching the revealed preview).
        assert_eq!(mcp_http_copy_config(&form).expect("http copy"), revealed);
        // stdio preview/copy never involve a token, bind address or listener.
        let stdio = mcp_client_preview_text(McpClientAccess::Stdio, &form, false);
        assert!(stdio.contains("\"command\": \"dotterm\""), "{stdio}");
        assert!(stdio.contains("\"mcp\""), "{stdio}");
        assert!(!stdio.contains("Authorization"), "{stdio}");
        assert!(!stdio.contains("8787"), "{stdio}");
        // secret:// refs and bind without port cannot be copied as HTTP config.
        form.token_secret = "secret://mcp/server/token".into();
        assert_eq!(
            mcp_http_copy_config(&form),
            Err("settings.mcp.install_prompt_need_token")
        );
        form.token_secret = token.into();
        form.bind = "127.0.0.1".into();
        assert_eq!(
            mcp_http_copy_config(&form),
            Err("settings.mcp.install_prompt_need_bind")
        );
    }

    #[test]
    fn mcp_redesign_removes_legacy_switches_and_keeps_every_field() {
        let view = include_str!("settings_view.rs");
        let zh = include_str!("../../locales/zh-CN.yaml");
        let en = include_str!("../../locales/en-US.yaml");
        for removed in [
            concat!("settings-mcp-", "save"),
            concat!("settings-mcp-", "stdio"),
            concat!("settings-mcp-", "http"),
            concat!("settings-mcp-", "auto-start"),
            concat!("set_mcp_", "bool_field"),
            concat!("save_mcp_", "form"),
        ] {
            assert!(
                !view.contains(removed),
                "legacy MCP control still rendered: {removed}"
            );
        }
        for needle in [
            "settings-mcp-enabled",
            "settings-mcp-connections",
            "settings-mcp-service-start",
            "settings-mcp-service-stop",
            "settings-mcp-service-restart",
            "settings-mcp-allow-non-loopback",
            "settings-mcp-token-eye",
            "settings-mcp-token-generate",
            "settings-mcp-client-http",
            "settings-mcp-client-stdio",
            "settings-mcp-install-prompt",
            "settings-mcp-allow-temporary",
            "settings-mcp-group-",
            "settings-mcp-session-group-",
            "settings-mcp-session-profile-",
            "McpAccessAllow",
            "McpAllowedHosts",
            "McpAllowedOrigins",
            "McpTrustedProxies",
            "McpMaxBodyBytes",
            "McpMaxConcurrent",
            "McpRequestTimeout",
            "McpRateLimit",
            "MCP_TOOL_GROUPS",
            "panel_binding_list",
            "panel_binding_setting_row",
            "segmented_control_with_ids",
            "readonly_field_with_slot",
        ] {
            assert!(view.contains(needle), "MCP view missing control/field {needle}");
        }
        for removed in [
            concat!("stdio ", "传输"),
            concat!("Streamable HTTP ", "传输"),
            concat!("请先启用 Streamable HTTP ", "传输"),
            concat!("MCP 设置", "已保存"),
            concat!("MCP settings ", "saved"),
            concat!("transport_", "disabled:"),
            concat!("server_", "disabled:"),
            concat!("saved_", "toast:"),
        ] {
            assert!(!zh.contains(removed), "stale zh MCP copy/key: {removed}");
            assert!(!en.contains(removed), "stale en MCP copy/key: {removed}");
        }
        for needle in ["启用 MCP 服务", "HTTP（常驻服务）", "stdio（子进程）", "复制配置"] {
            assert!(zh.contains(needle), "zh MCP copy missing {needle}");
        }
        for needle in [
            "Enable MCP service",
            "HTTP (embedded service)",
            "stdio (child process)",
            "Copy config",
        ] {
            assert!(en.contains(needle), "en MCP copy missing {needle}");
        }
    }
}
