//! Settings state, persistence & interactions — state.

use super::*;

/// Open anchored dropdown state. Positioning comes from the trigger bounds
/// captured during prepaint (`dropdown_anchors`), never from click
/// coordinates.
#[derive(Debug, Clone, Copy)]
pub(in crate::gpu_app) struct SettingsDropdown {
    pub kind: SettingsDropdownKind,
    pub highlighted: usize,
}

pub(in crate::gpu_app) type DropdownAnchors =
    Rc<RefCell<HashMap<SettingsDropdownKind, Bounds<Pixels>>>>;

/// Single-line inputs owned by the settings view (persistent entities so
/// focus/IME behave like any other GPUI input).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::gpu_app) enum SettingsField {
    HotkeySearch,
    FontFamily,
    FontSize,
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
    ScrollbackLines,
    SyncWebdavUrl,
    SyncWebdavUsername,
    SyncWebdavRemotePath,
    SyncWebdavPassword,
}

impl SettingsField {
    pub const ALL: [SettingsField; 26] = [
        SettingsField::HotkeySearch,
        SettingsField::FontFamily,
        SettingsField::FontSize,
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
        SettingsField::ScrollbackLines,
        SettingsField::SyncWebdavUrl,
        SettingsField::SyncWebdavUsername,
        SettingsField::SyncWebdavRemotePath,
        SettingsField::SyncWebdavPassword,
    ];

    pub(super) fn placeholder(self) -> String {
        let literal = |s: &str| s.to_string();
        match self {
            Self::HotkeySearch => t("settings.hotkeys.search_placeholder"),
            Self::FontFamily => literal("JetBrains Mono"),
            Self::FontSize => literal("13"),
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
            Self::ScrollbackLines => literal("10000"),
            Self::SyncWebdavUrl => literal("https://dav.example.com/rabby"),
            Self::SyncWebdavUsername => literal("alice"),
            Self::SyncWebdavRemotePath => literal("devices/pc1"),
            Self::SyncWebdavPassword => t("settings.config_sync.password_placeholder"),
        }
    }
}

/// Explicit main-content view state: the terminal surface or the settings
/// surface. Settings is not a tab and never participates in tab overflow /
/// persistence / restore; leaving it returns to the preserved terminal view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(in crate::gpu_app) enum MainView {
    #[default]
    Terminal,
    Settings,
}

pub(in crate::gpu_app) struct SettingsUi {
    /// Current main-content view (`Terminal` by default; `Settings` while the
    /// built-in settings surface replaces terminal content).
    pub main_view: MainView,
    pub page: SettingsPage,
    pub dropdown: Option<SettingsDropdown>,
    /// Window-space bounds of each select trigger, used to anchor its panel.
    pub dropdown_anchors: DropdownAnchors,
    pub appearance_tab: AppearanceTab,
    pub general_tab: GeneralTab,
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
    pub mcp_status: Option<rabby_protocol::McpServerStatus>,
    /// Whether the MCP active-connections popup is open.
    pub mcp_connections_open: bool,
    /// A start/stop/restart request is in flight.
    pub mcp_control_in_flight: bool,
    /// Start the embedded HTTP listener once the enabling save lands in Core
    /// (resets Core's manual-stop override when toggling "启用 MCP 服务" on).
    pub mcp_start_after_save: bool,
    /// Config sync form state (password is write-only via the keychain).
    pub sync_form: SyncForm,
    /// Latest Core config sync status (never contains secrets).
    pub sync_status: Option<rabby_protocol::SyncStatus>,
    /// A manual sync request is in flight.
    pub sync_in_flight: bool,
    /// A keychain password save request is in flight.
    pub sync_password_in_flight: bool,
    pub config_text: String,
    pub config_dirty: bool,
    pub diagnostics: Vec<rabby_protocol::Diagnostic>,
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
    pub config_panels: super::super::config_panels::ConfigPanelsUi,
    /// Open theme-import conflict dialog (None when no import is pending).
    pub theme_import: Option<ThemeImportDialog>,
    /// Confirmation dialog for the destructive "restore default settings" action.
    pub reset_defaults_dialog: bool,
    /// About page state (update check).
    pub about: super::super::about::AboutUi,
}

impl SettingsUi {
    pub fn is_open(&self) -> bool {
        self.main_view == MainView::Settings
    }

    pub fn show(&mut self) {
        self.main_view = MainView::Settings;
    }

    pub fn hide(&mut self) {
        self.main_view = MainView::Terminal;
    }

    pub fn new() -> Self {
        Self {
            main_view: MainView::Terminal,
            page: SettingsPage::General,
            dropdown: None,
            dropdown_anchors: Rc::new(RefCell::new(HashMap::new())),
            appearance_tab: AppearanceTab::Interface,
            general_tab: GeneralTab::Basic,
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
            sync_form: SyncForm::default(),
            sync_status: None,
            sync_in_flight: false,
            sync_password_in_flight: false,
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
            config_panels: super::super::config_panels::ConfigPanelsUi::new(),
            theme_import: None,
            reset_defaults_dialog: false,
            about: super::super::about::AboutUi::default(),
        }
    }
}

impl Default for SettingsUi {
    fn default() -> Self {
        Self::new()
    }
}

