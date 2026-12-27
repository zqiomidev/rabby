//! Tabby-style "Configs & connections" management page (real Core-backed UI).
//!
//! Profiles, groups, defaults, blacklist and selector preferences are persisted
//! through Core (`profile.list/read/save/create/delete`) and `global.yaml`
//! (`profiles` section); secrets are stored only through `secret://` refs and
//! the OS keychain. Unsupported Tabby-only controls are intentionally absent.

#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use dotterm_theme::{Color, ResolvedTheme};
use gpui::{
    anchored, deferred, div, point, px, Anchor, AnyElement, AppContext as _, Bounds, ClickEvent,
    Context, Div, Entity, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement, PathPromptOptions, Pixels, Rgba, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
};
use gpui_kit::base::input::{InputEvent as BaseInputEvent, InputState};
use gpui_kit::TestSupportExt as _;
use serde_yaml::Value as YamlValue;

use super::icons::icon;
use super::profile_icons::{badge as shell_badge, kind_for, ShellIconKind};
use super::settings_widgets::{
    anchored_select, badge, button, checkbox, danger_button, dropdown_panel, elevated_panel,
    field_label, CONTENT_MAX_WIDTH, CONTENT_PADDING_X,
    icon_button, input_box_styled, key_badge, overlay_backdrop, primary_button, readonly_field,
    search_input_box_with_id, secondary_button, segmented_control, tab_strip, toggle_switch,
    ButtonOptions, ButtonVariant, DropdownItem, FormRow, IconButtonOptions, InputBoxStyle,
    TabStripItem,
};
use super::util::{rp, to_gpui, Palette, RADIUS_LG, RADIUS_MD};
use super::{GuiApp, Pending};
use crate::config_file_edit::{
    connection_kind_from_meta, describe_connection, patch_yaml_fields, profile_origin,
    replace_top_level_id, suggest_connection_id, validate_profile_id_full, ConnectionKind,
    ConnectionOrigin, FieldPatch,
};
use crate::i18n::{t, t_args};
use crate::profile_parse::parse_global_profiles_ui;

const LIST_ROW_H: f32 = 38.0;
const LIST_GROUP_H: f32 = 40.0;
const MODAL_W: f32 = 840.0;
const MODAL_PAD_X: f32 = 24.0;
const MODAL_LEFT_W: f32 = 250.0;
const MODAL_GAP: f32 = 24.0;
const MODAL_CONTROL_W: f32 = 200.0;
const MODAL_HEADER_H: f32 = 58.0;
const MODAL_FOOTER_H: f32 = 58.0;
const PICKER_W: f32 = 520.0;

/// Synthetic built-in template row ids. They are not real Core Profiles;
/// clicking one opens the "New config" modal pre-filled with that template.
pub(super) const BUILTIN_SSH_TEMPLATE_ID: &str = "builtin-template:ssh";
pub(super) const BUILTIN_TELNET_TEMPLATE_ID: &str = "builtin-template:telnet";
pub(super) const BUILTIN_SERIAL_TEMPLATE_ID: &str = "builtin-template:serial";
pub(super) const BUILTIN_RAW_TEMPLATE_ID: &str = "builtin-template:raw";

/// Built-in "template" entries shown in the Configs list and profile selector,
/// mirroring Tabby `getBuiltinProfiles()` (SSH / Telnet / Serial / Raw socket).
pub(super) struct BuiltinTemplate {
    pub id: &'static str,
    pub kind: UiKind,
    pub name_key: &'static str,
    pub icon: ShellIconKind,
    pub badge: &'static str,
    pub badge_kind: UiBadge,
    pub port: Option<&'static str>,
    pub raw_socket: bool,
}

pub(super) const BUILTIN_TEMPLATES: &[BuiltinTemplate] = &[
    BuiltinTemplate {
        id: BUILTIN_SSH_TEMPLATE_ID,
        kind: UiKind::Ssh,
        name_key: "connections_ui.tpl_ssh",
        icon: ShellIconKind::Ssh,
        badge: "SSH",
        badge_kind: UiBadge::Ssh,
        port: None,
        raw_socket: false,
    },
    BuiltinTemplate {
        id: BUILTIN_TELNET_TEMPLATE_ID,
        kind: UiKind::Telnet,
        name_key: "connections_ui.tpl_telnet",
        icon: ShellIconKind::Telnet,
        badge: "TELNET",
        badge_kind: UiBadge::Telnet,
        port: None,
        raw_socket: false,
    },
    BuiltinTemplate {
        id: BUILTIN_SERIAL_TEMPLATE_ID,
        kind: UiKind::Serial,
        name_key: "connections_ui.tpl_serial",
        icon: ShellIconKind::Serial,
        badge: "SERIAL",
        badge_kind: UiBadge::Serial,
        port: None,
        raw_socket: false,
    },
    BuiltinTemplate {
        id: BUILTIN_RAW_TEMPLATE_ID,
        kind: UiKind::Telnet,
        name_key: "connections_ui.tpl_raw",
        icon: ShellIconKind::Telnet,
        badge: "TELNET",
        badge_kind: UiBadge::Telnet,
        port: Some("1234"),
        raw_socket: true,
    },
];

pub(super) fn builtin_template_by_id(id: &str) -> Option<&'static BuiltinTemplate> {
    BUILTIN_TEMPLATES.iter().find(|tpl| tpl.id == id)
}

// ---------------------------------------------------------------------------
// Preview enums / data
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub(super) enum UiPageTab {
    #[default]
    Configs,
    Advanced,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum UiKind {
    Local,
    Ssh,
    Serial,
    Telnet,
    Wsl,
}

impl UiKind {
    fn id(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Ssh => "ssh",
            Self::Serial => "serial",
            Self::Telnet => "telnet",
            Self::Wsl => "wsl",
        }
    }

    fn provider_key(self) -> &'static str {
        match self {
            Self::Local => "connections_ui.provider_local",
            Self::Ssh => "connections_ui.provider_ssh",
            Self::Serial => "connections_ui.provider_serial",
            Self::Telnet => "connections_ui.provider_telnet",
            Self::Wsl => "connections_ui.provider_wsl",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum UiModalTab {
    General,
    Ports,
    Advanced,
    Ciphers,
    Colors,
    LoginScripts,
    Input,
}

impl UiModalTab {
    fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Ports => "ports",
            Self::Advanced => "advanced",
            Self::Ciphers => "ciphers",
            Self::Colors => "colors",
            Self::LoginScripts => "login-scripts",
            Self::Input => "input",
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::General => "connections_ui.modal.tab_general",
            Self::Ports => "connections_ui.modal.tab_ports",
            Self::Advanced => "connections_ui.modal.tab_advanced",
            Self::Ciphers => "connections_ui.modal.tab_ciphers",
            Self::Colors => "connections_ui.modal.tab_colors",
            Self::LoginScripts => "connections_ui.modal.tab_login_scripts",
            Self::Input => "connections_ui.modal.tab_input",
        }
    }
}

fn tabs_for_kind(kind: UiKind) -> &'static [UiModalTab] {
    const SSH_TABS: &[UiModalTab] = &[
        UiModalTab::General,
        UiModalTab::Ports,
        UiModalTab::Advanced,
        UiModalTab::Ciphers,
        UiModalTab::Colors,
        UiModalTab::LoginScripts,
        UiModalTab::Input,
    ];
    const SERIAL_TABS: &[UiModalTab] = &[
        UiModalTab::General,
        UiModalTab::Advanced,
        UiModalTab::Colors,
        UiModalTab::LoginScripts,
        UiModalTab::Input,
    ];
    const TELNET_TABS: &[UiModalTab] = &[
        UiModalTab::General,
        UiModalTab::LoginScripts,
        UiModalTab::Input,
    ];
    const LOCAL_TABS: &[UiModalTab] = &[UiModalTab::General, UiModalTab::Colors];
    match kind {
        UiKind::Ssh => SSH_TABS,
        UiKind::Serial => SERIAL_TABS,
        UiKind::Telnet => TELNET_TABS,
        UiKind::Local | UiKind::Wsl => LOCAL_TABS,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum UiAuth {
    Auto,
    Password,
    Key,
    Agent,
    Interactive,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum UiSessionEnd {
    Auto,
    Keep,
    Reconnect,
    Close,
}

impl UiSessionEnd {
    fn label_key(self) -> &'static str {
        match self {
            Self::Auto => "connections_ui.modal.session_end_auto",
            Self::Keep => "connections_ui.modal.session_end_keep",
            Self::Reconnect => "connections_ui.modal.session_end_reconnect",
            Self::Close => "connections_ui.modal.session_end_close",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum UiConnMode {
    Direct,
    ProxyCommand,
    JumpHost,
    Socks,
    Http,
}

impl UiConnMode {
    fn label_key(self) -> &'static str {
        match self {
            Self::Direct => "connections_ui.ssh_options.mode_direct",
            Self::ProxyCommand => "connections_ui.ssh_options.mode_proxy_command",
            Self::JumpHost => "connections_ui.ssh_options.mode_jump_host",
            Self::Socks => "connections_ui.ssh_options.mode_socks",
            Self::Http => "connections_ui.ssh_options.mode_http",
        }
    }

    fn desc_key(self) -> &'static str {
        match self {
            Self::Direct => "",
            Self::ProxyCommand => "connections_ui.ssh_options.mode_proxy_command_desc",
            Self::JumpHost => "connections_ui.ssh_options.mode_jump_host_desc",
            Self::Socks => "connections_ui.ssh_options.mode_socks_desc",
            Self::Http => "connections_ui.ssh_options.mode_http_desc",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum UiInputMode {
    Normal,
    LocalEcho,
    Readline,
    Hex,
}

impl UiInputMode {
    fn label_key(self) -> &'static str {
        match self {
            Self::Normal => "connections_ui.serial_options.mode_normal",
            Self::LocalEcho => "connections_ui.serial_options.mode_local_echo",
            Self::Readline => "connections_ui.serial_options.mode_readline",
            Self::Hex => "connections_ui.serial_options.mode_hex",
        }
    }

    fn desc_key(self) -> &'static str {
        match self {
            Self::Normal => "connections_ui.serial_options.mode_input_normal_desc",
            Self::LocalEcho => "connections_ui.serial_options.mode_input_local_echo_desc",
            Self::Readline => "connections_ui.serial_options.mode_input_readline_desc",
            Self::Hex => "connections_ui.serial_options.mode_input_hex_desc",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum UiOutputMode {
    Normal,
    Hex,
}

impl UiOutputMode {
    fn label_key(self) -> &'static str {
        match self {
            Self::Normal => "connections_ui.serial_options.mode_normal",
            Self::Hex => "connections_ui.serial_options.mode_hex",
        }
    }

    fn desc_key(self) -> &'static str {
        match self {
            Self::Normal => "connections_ui.serial_options.mode_output_normal_desc",
            Self::Hex => "connections_ui.serial_options.mode_output_hex_desc",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum UiNewline {
    Keep,
    Strip,
    Cr,
    Lf,
    Crlf,
    ImplicitCr,
    ImplicitLf,
}

impl UiNewline {
    fn label_key(self) -> &'static str {
        match self {
            Self::Keep => "connections_ui.serial_options.newline_keep",
            Self::Strip => "connections_ui.serial_options.newline_strip",
            Self::Cr => "connections_ui.serial_options.newline_cr",
            Self::Lf => "connections_ui.serial_options.newline_lf",
            Self::Crlf => "connections_ui.serial_options.newline_crlf",
            Self::ImplicitCr => "connections_ui.serial_options.newline_implicit_cr",
            Self::ImplicitLf => "connections_ui.serial_options.newline_implicit_lf",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum UiParity {
    None,
    Even,
    Odd,
    Mark,
    Space,
}

impl UiParity {
    fn label_key(self) -> &'static str {
        match self {
            Self::None => "connections_ui.serial_options.parity_none",
            Self::Even => "connections_ui.serial_options.parity_even",
            Self::Odd => "connections_ui.serial_options.parity_odd",
            Self::Mark => "connections_ui.serial_options.parity_mark",
            Self::Space => "connections_ui.serial_options.parity_space",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum UiBackspace {
    PassThrough,
    CtrlH,
    CtrlQ,
    Delete,
}

impl UiBackspace {
    fn label_key(self) -> &'static str {
        match self {
            Self::PassThrough => "connections_ui.input.backspace_passthrough",
            Self::CtrlH => "connections_ui.input.backspace_ctrl_h",
            Self::CtrlQ => "connections_ui.input.backspace_ctrl_q",
            Self::Delete => "connections_ui.input.backspace_delete",
        }
    }
}

fn ui_input_mode_from_str(raw: &str) -> UiInputMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "local-echo" | "localecho" => UiInputMode::LocalEcho,
        "readline" => UiInputMode::Readline,
        "readline-hex" | "hex" => UiInputMode::Hex,
        _ => UiInputMode::Normal,
    }
}

fn ui_input_mode_str(mode: UiInputMode) -> Option<&'static str> {
    match mode {
        UiInputMode::Normal => None,
        UiInputMode::LocalEcho => Some("local-echo"),
        UiInputMode::Readline => Some("readline"),
        UiInputMode::Hex => Some("readline-hex"),
    }
}

fn ui_output_mode_from_str(raw: &str) -> UiOutputMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "hex" => UiOutputMode::Hex,
        _ => UiOutputMode::Normal,
    }
}

fn ui_output_mode_str(mode: UiOutputMode) -> Option<&'static str> {
    match mode {
        UiOutputMode::Normal => None,
        UiOutputMode::Hex => Some("hex"),
    }
}

fn ui_newline_from_str(raw: Option<&str>) -> UiNewline {
    match raw.unwrap_or("").trim().to_ascii_lowercase().as_str() {
        "strip" => UiNewline::Strip,
        "cr" => UiNewline::Cr,
        "lf" => UiNewline::Lf,
        "crlf" => UiNewline::Crlf,
        "implicit_cr" => UiNewline::ImplicitCr,
        "implicit_lf" => UiNewline::ImplicitLf,
        _ => UiNewline::Keep,
    }
}

fn ui_newline_str(mode: UiNewline) -> Option<&'static str> {
    match mode {
        UiNewline::Keep => None,
        UiNewline::Strip => Some("strip"),
        UiNewline::Cr => Some("cr"),
        UiNewline::Lf => Some("lf"),
        UiNewline::Crlf => Some("crlf"),
        UiNewline::ImplicitCr => Some("implicit_cr"),
        UiNewline::ImplicitLf => Some("implicit_lf"),
    }
}

fn ui_backspace_from_str(raw: &str) -> UiBackspace {
    match raw.trim().to_ascii_lowercase().as_str() {
        "ctrl-h" => UiBackspace::CtrlH,
        "ctrl-?" | "ctrl-q" => UiBackspace::CtrlQ,
        "delete" => UiBackspace::Delete,
        _ => UiBackspace::PassThrough,
    }
}

fn ui_backspace_str(mode: UiBackspace) -> &'static str {
    match mode {
        UiBackspace::PassThrough => "backspace",
        UiBackspace::CtrlH => "ctrl-h",
        UiBackspace::CtrlQ => "ctrl-?",
        UiBackspace::Delete => "delete",
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
enum UiForwardType {
    #[default]
    Local,
    Remote,
    Dynamic,
}

impl UiForwardType {
    fn label_key(self) -> &'static str {
        match self {
            Self::Local => "connections_ui.ports.local",
            Self::Remote => "connections_ui.ports.remote",
            Self::Dynamic => "connections_ui.ports.dynamic",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum UiBadge {
    Ssh,
    Serial,
    Telnet,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum DropdownKind {
    ConnectionMode,
    SessionEnd,
    InputMode,
    OutputMode,
    InputNewlines,
    OutputNewlines,
    Parity,
    Backspace,
    Theme,
    ProfileGroup,
    ParentGroup,
    DefaultProfile,
    TerminalId,
    QuickConnect,
    JumpHost,
    WslShell,
    ScriptMenu(usize),
}

#[derive(Clone)]
struct UiForward {
    kind: UiForwardType,
    host: String,
    port: String,
    target_host: String,
    target_port: String,
    description: String,
}

#[derive(Clone)]
struct UiScript {
    expect: String,
    send: String,
    is_regex: bool,
    optional: bool,
}

#[derive(Clone, PartialEq, Eq)]
enum DefaultsTarget {
    Global,
    Group(String),
}

#[derive(Clone, Default)]
struct NewForwardDraft {
    kind: UiForwardType,
    host: String,
    port: String,
    target_host: String,
    target_port: String,
    description: String,
}

#[derive(Clone)]
struct UiModal {
    kind: UiKind,
    defaults_mode: bool,
    defaults_from_group: bool,
    defaults_target: DefaultsTarget,
    is_new: bool,
    profile_id: String,
    original_content: String,
    revision: u64,
    active_tab: UiModalTab,
    error: Option<String>,
    busy: bool,
    // base fields
    name: String,
    group: String,
    icon: String,
    color: String,
    disable_dynamic_title: bool,
    session_end: UiSessionEnd,
    clear_terminal: bool,
    connectable: bool,
    // SSH
    connection_mode: UiConnMode,
    jump_host_id: String,
    host: String,
    port: String,
    username: String,
    proxy_command: String,
    socks_host: String,
    socks_port: String,
    http_host: String,
    http_port: String,
    theme: String,
    auth: UiAuth,
    has_saved_password: bool,
    password_secret: String,
    passphrase_secret: String,
    password_editor_open: bool,
    private_keys: Vec<String>,
    forwards: Vec<UiForward>,
    new_forward_type: UiForwardType,
    new_forward: NewForwardDraft,
    x11: bool,
    agent_forward: bool,
    skip_banner: bool,
    reuse_session: bool,
    remember_cwd: bool,
    term: String,
    keepalive_interval: String,
    keepalive_count: String,
    ready_timeout: String,
    checked_algs: HashSet<String>,
    scripts: Vec<UiScript>,
    backspace: UiBackspace,
    // Serial / Telnet stream
    device: String,
    baud: String,
    input_mode: UiInputMode,
    input_newlines: UiNewline,
    output_mode: UiOutputMode,
    output_newlines: UiNewline,
    data_bits: String,
    stop_bits: String,
    parity: UiParity,
    flow_control: String,
    rtscts: bool,
    xon: bool,
    xoff: bool,
    xany: bool,
    slow_feed: bool,
    // Local
    local_argv_mode: bool,
    local_preset: String,
    local_command: String,
    local_program: String,
    local_args: Vec<String>,
    run_as_admin: bool,
    cwd: String,
    env: Vec<(String, String)>,
    // WSL
    wsl_distro: String,
    wsl_user: String,
    wsl_shell: String,
    wsl_program: String,
    wsl_args: String,
}

impl UiModal {
    fn title(&self) -> String {
        if self.defaults_mode {
            let provider = t(self.kind.provider_key());
            t_args("connections_ui.defaults_for", &[("type", provider)])
        } else if self.name.trim().is_empty() {
            t("connections_ui.new_config")
        } else {
            self.name.clone()
        }
    }

    fn current_tab(&self) -> UiModalTab {
        let tabs = tabs_for_kind(self.kind);
        if tabs.contains(&self.active_tab) {
            self.active_tab
        } else {
            tabs[0]
        }
    }
}

#[derive(Clone)]
struct UiGroupModal {
    editing_id: Option<String>,
    is_new: bool,
    name: String,
    parent: String,
    icon: String,
    color: String,
}

#[derive(Clone)]
struct UiDeleteProfile {
    id: String,
    name: String,
}

#[derive(Clone)]
struct UiDeleteGroup {
    id: String,
    name: String,
    has_profiles: bool,
    profile_ids: Vec<String>,
    group_ids: Vec<String>,
}

pub(super) struct ConnectionsUi {
    page_tab: UiPageTab,
    filter: String,
    new_menu_open: bool,
    picker_open: bool,
    picker_query: String,
    picker_selected: usize,
    modal: Option<UiModal>,
    group_modal: Option<UiGroupModal>,
    delete_profile: Option<UiDeleteProfile>,
    delete_group: Option<UiDeleteGroup>,
    advanced_recent_error: Option<String>,
    collapsed: HashSet<String>,
    dropdown: Option<DropdownKind>,
    anchors: Rc<RefCell<HashMap<DropdownKind, Bounds<Pixels>>>>,
    new_button_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    inputs: HashMap<String, Entity<InputState>>,
    input_subs: Vec<Subscription>,
    sync_inputs: bool,
    syncing_inputs: bool,
    global_synced_rev: Option<u64>,
}

impl Default for ConnectionsUi {
    fn default() -> Self {
        Self {
            page_tab: UiPageTab::Configs,
            filter: String::new(),
            new_menu_open: false,
            picker_open: false,
            picker_query: String::new(),
            picker_selected: 0,
            modal: None,
            group_modal: None,
            delete_profile: None,
            delete_group: None,
            advanced_recent_error: None,
            collapsed: HashSet::new(),
            dropdown: None,
            anchors: Rc::new(RefCell::new(HashMap::new())),
            new_button_bounds: Rc::new(RefCell::new(None)),
            inputs: HashMap::new(),
            input_subs: Vec::new(),
            sync_inputs: true,
            syncing_inputs: false,
            global_synced_rev: None,
        }
    }
}

const CIPHERS: &[&str] = &[
    "chacha20-poly1305@openssh.com",
    "aes256-gcm@openssh.com",
    "aes128-gcm@openssh.com",
    "aes256-ctr",
    "aes192-ctr",
    "aes128-ctr",
    "aes256-cbc",
    "aes128-cbc",
];
const DEFAULT_CIPHERS: &[&str] = &[
    "chacha20-poly1305@openssh.com",
    "aes256-gcm@openssh.com",
    "aes256-ctr",
    "aes192-ctr",
    "aes128-ctr",
];
const KEX_ALGS: &[&str] = &[
    "mlkem768x25519-sha256",
    "curve25519-sha256",
    "curve25519-sha256@libssh.org",
    "diffie-hellman-group16-sha512",
    "diffie-hellman-group14-sha256",
    "ext-info-c",
    "ext-info-s",
    "kex-strict-c-v00@openssh.com",
    "kex-strict-s-v00@openssh.com",
    "ecdh-sha2-nistp256",
    "ecdh-sha2-nistp384",
    "diffie-hellman-group14-sha1",
];
const DEFAULT_KEX: &[&str] = &[
    "mlkem768x25519-sha256",
    "curve25519-sha256",
    "curve25519-sha256@libssh.org",
    "diffie-hellman-group16-sha512",
    "diffie-hellman-group14-sha256",
    "ext-info-c",
    "ext-info-s",
    "kex-strict-c-v00@openssh.com",
    "kex-strict-s-v00@openssh.com",
];
const HMAC_ALGS: &[&str] = &[
    "hmac-sha2-512-etm@openssh.com",
    "hmac-sha2-256-etm@openssh.com",
    "hmac-sha2-512",
    "hmac-sha2-256",
    "hmac-sha1-etm@openssh.com",
    "hmac-sha1",
];
const DEFAULT_HMAC: &[&str] = HMAC_ALGS;
const HOSTKEY_ALGS: &[&str] = &[
    "ssh-ed25519",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp521",
    "ecdsa-sha2-nistp384",
    "rsa-sha2-256",
    "rsa-sha2-512",
    "ssh-rsa",
];
const DEFAULT_HOSTKEY: &[&str] = &[
    "ssh-ed25519",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp521",
    "rsa-sha2-256",
    "rsa-sha2-512",
    "ssh-rsa",
];
const COMPRESSION_ALGS: &[&str] = &["none", "zlib@openssh.com", "zlib"];
const DEFAULT_COMPRESSION: &[&str] = &["none"];

fn default_checked_algs() -> HashSet<String> {
    let mut set = HashSet::new();
    for alg in DEFAULT_CIPHERS
        .iter()
        .chain(DEFAULT_KEX)
        .chain(DEFAULT_HMAC)
        .chain(DEFAULT_HOSTKEY)
        .chain(DEFAULT_COMPRESSION)
    {
        set.insert((*alg).to_string());
    }
    set
}

fn default_modal(kind: UiKind) -> UiModal {
    UiModal {
        kind,
        defaults_mode: false,
        defaults_from_group: false,
        defaults_target: DefaultsTarget::Global,
        is_new: true,
        profile_id: String::new(),
        original_content: String::new(),
        revision: 0,
        active_tab: UiModalTab::General,
        error: None,
        busy: false,
        name: String::new(),
        group: String::new(),
        icon: "fas fa-terminal".to_string(),
        color: "#000000".to_string(),
        disable_dynamic_title: false,
        session_end: UiSessionEnd::Auto,
        clear_terminal: matches!(kind, UiKind::Ssh),
        connectable: matches!(kind, UiKind::Ssh | UiKind::Serial | UiKind::Telnet),
        connection_mode: UiConnMode::Direct,
        jump_host_id: String::new(),
        host: String::new(),
        port: match kind {
            UiKind::Ssh => "22".to_string(),
            UiKind::Telnet => "23".to_string(),
            _ => String::new(),
        },
        username: if kind == UiKind::Ssh {
            "root".to_string()
        } else {
            String::new()
        },
        proxy_command: String::new(),
        socks_host: String::new(),
        socks_port: "5000".to_string(),
        http_host: String::new(),
        http_port: "5000".to_string(),
        theme: String::new(),
        auth: UiAuth::Auto,
        has_saved_password: false,
        password_secret: String::new(),
        passphrase_secret: String::new(),
        password_editor_open: false,
        private_keys: Vec::new(),
        forwards: Vec::new(),
        new_forward_type: UiForwardType::Local,
        new_forward: NewForwardDraft::default(),
        x11: false,
        agent_forward: false,
        skip_banner: false,
        reuse_session: true,
        remember_cwd: false,
        term: "xterm-256color".to_string(),
        keepalive_interval: String::new(),
        keepalive_count: String::new(),
        ready_timeout: String::new(),
        checked_algs: default_checked_algs(),
        scripts: Vec::new(),
        backspace: UiBackspace::PassThrough,
        device: String::new(),
        baud: String::new(),
        input_mode: UiInputMode::Normal,
        input_newlines: UiNewline::Keep,
        output_mode: UiOutputMode::Normal,
        output_newlines: UiNewline::Keep,
        data_bits: String::new(),
        stop_bits: String::new(),
        parity: UiParity::None,
        flow_control: "none".to_string(),
        rtscts: false,
        xon: false,
        xoff: false,
        xany: false,
        slow_feed: false,
        local_argv_mode: false,
        local_preset: String::new(),
        local_command: String::new(),
        local_program: String::new(),
        local_args: Vec::new(),
        run_as_admin: false,
        cwd: String::new(),
        env: Vec::new(),
        wsl_distro: String::new(),
        wsl_user: String::new(),
        wsl_shell: "auto".to_string(),
        wsl_program: String::new(),
        wsl_args: String::new(),
    }
}

// ---------------------------------------------------------------------------
// UI actions and modal state transitions
// ---------------------------------------------------------------------------

impl GuiApp {
    fn ui_close_modal(&mut self, cx: &mut Context<Self>) {
        self.connections_ui.modal = None;
        self.connections_ui.dropdown = None;
        // Drop the password input entity so an unsubmitted secret is not
        // retained in memory or restored when another modal opens.
        self.connections_ui.inputs.remove("modal.password");
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    fn ui_close_picker(&mut self, cx: &mut Context<Self>) {
        self.connections_ui.picker_open = false;
        self.connections_ui.picker_selected = 0;
        self.connections_ui.picker_query.clear();
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    fn ui_dropdown_select(
        &mut self,
        kind: DropdownKind,
        idx: usize,
        label: &str,
        cx: &mut Context<Self>,
    ) {
        match kind {
            DropdownKind::ConnectionMode => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.connection_mode = match idx {
                        0 => UiConnMode::Direct,
                        1 => UiConnMode::ProxyCommand,
                        2 => UiConnMode::JumpHost,
                        3 => UiConnMode::Socks,
                        _ => UiConnMode::Http,
                    };
                }
            }
            DropdownKind::InputMode => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.input_mode = match idx {
                        0 => UiInputMode::Normal,
                        1 => UiInputMode::LocalEcho,
                        2 => UiInputMode::Readline,
                        _ => UiInputMode::Hex,
                    };
                }
            }
            DropdownKind::OutputMode => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.output_mode = match idx {
                        0 => UiOutputMode::Normal,
                        _ => UiOutputMode::Hex,
                    };
                }
            }
            DropdownKind::InputNewlines => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.input_newlines = newline_by_index(idx);
                }
            }
            DropdownKind::OutputNewlines => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.output_newlines = newline_by_index(idx);
                }
            }
            DropdownKind::Backspace => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.backspace = match idx {
                        0 => UiBackspace::PassThrough,
                        1 => UiBackspace::CtrlH,
                        2 => UiBackspace::CtrlQ,
                        _ => UiBackspace::Delete,
                    };
                }
            }
            DropdownKind::Theme => {
                let id = if idx == 0 {
                    String::new()
                } else {
                    let mut themes = self.theme_list();
                    themes.sort_by(|a, b| a.1.to_ascii_lowercase().cmp(&b.1.to_ascii_lowercase()));
                    themes
                        .into_iter()
                        .nth(idx - 1)
                        .map(|(id, _, _)| id)
                        .unwrap_or_default()
                };
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.theme = id;
                }
            }
            DropdownKind::ScriptMenu(idx_script) => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    if let Some(script) = modal.scripts.get_mut(idx_script) {
                        match idx {
                            0 => script.is_regex = false,
                            1 => script.is_regex = true,
                            _ => script.optional = !script.optional,
                        }
                    }
                }
            }
            DropdownKind::SessionEnd => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    let connectable = modal.connectable;
                    modal.session_end = match (idx, connectable) {
                        (0, _) => UiSessionEnd::Auto,
                        (1, _) => UiSessionEnd::Keep,
                        (2, true) => UiSessionEnd::Reconnect,
                        _ => UiSessionEnd::Close,
                    };
                }
            }
            DropdownKind::Parity => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.parity = parity_values()
                        .get(idx)
                        .copied()
                        .unwrap_or(UiParity::None);
                }
            }
            DropdownKind::ProfileGroup => {
                let _ = label;
                let group_id = self
                    .ui_groups_map()
                    .values()
                    .nth(idx.saturating_sub(1))
                    .filter(|_| idx > 0)
                    .map(|g| g.id.clone())
                    .unwrap_or_default();
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.group = group_id;
                }
            }
            DropdownKind::ParentGroup => {
                let _ = label;
                let groups = self.ui_groups_map();
                let editing = self
                    .connections_ui
                    .group_modal
                    .as_ref()
                    .and_then(|g| g.editing_id.clone())
                    .unwrap_or_default();
                let group_id = if idx == 0 {
                    String::new()
                } else {
                    let visible: Vec<&UiGroupDef> = groups
                        .values()
                        .filter(|g| !self.ui_group_has_cycle(&groups, &editing, &g.id))
                        .collect();
                    visible
                        .get(idx - 1)
                        .map(|g| g.id.clone())
                        .unwrap_or_default()
                };
                if let Some(group) = self.connections_ui.group_modal.as_mut() {
                    group.parent = group_id;
                }
            }
            DropdownKind::JumpHost => {
                let _ = label;
                let own_id = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.profile_id.clone())
                    .unwrap_or_default();
                let jump_id = if idx == 0 {
                    String::new()
                } else {
                    self.profile_summaries
                        .iter()
                        .filter(|s| s.id != own_id)
                        .filter(|s| {
                            self.profile_meta
                                .get(&s.id)
                                .and_then(|m| m.connection_type.as_deref())
                                == Some("ssh")
                        })
                        .nth(idx - 1)
                        .map(|s| s.id.clone())
                        .unwrap_or_default()
                };
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.jump_host_id = jump_id;
                }
            }
            DropdownKind::DefaultProfile => {
                let _ = label;
                // Option layout: 0 = custom header, 1..=custom_count = custom
                // profiles, custom_count+1 = builtin header, custom_count+2..
                // = auto/builtin profiles. Keep this in sync with
                // `dropdown_options(DefaultProfile)`.
                let custom_count = self
                    .profile_summaries
                    .iter()
                    .filter(|s| !s.auto && !super::hidden_compat_profile(&s.id))
                    .count();
                let id = if idx >= 1 && idx <= custom_count {
                    self.profile_summaries
                        .iter()
                        .filter(|s| !s.auto && !super::hidden_compat_profile(&s.id))
                        .nth(idx - 1)
                        .map(|p| p.id.clone())
                } else if idx >= custom_count + 2 {
                    self.profile_summaries
                        .iter()
                        .filter(|s| s.auto && !super::hidden_compat_profile(&s.id))
                        .nth(idx - custom_count - 2)
                        .map(|p| p.id.clone())
                } else {
                    None
                };
                if let Some(id) = id {
                    self.set_default_profile(&id, cx);
                }
            }
            DropdownKind::TerminalId => {
                let value = if idx == 0 { "wt" } else { "cygwin" };
                self.ui_patch_global(
                    cx,
                    vec![FieldPatch::scalar(
                        "profiles.terminal_identification",
                        value,
                    )],
                    true,
                );
            }
            DropdownKind::QuickConnect => {
                let value = match idx {
                    0 => "ssh",
                    1 => "telnet",
                    _ => "serial",
                };
                self.ui_patch_global(
                    cx,
                    vec![FieldPatch::scalar(
                        "profiles.default_quick_connect",
                        value,
                    )],
                    true,
                );
                self.refresh_quick_picker_items();
            }
            DropdownKind::WslShell => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.wsl_shell = match idx {
                        0 => "auto",
                        1 => "bash",
                        2 => "zsh",
                        _ => "fish",
                    }
                    .to_string();
                }
            }
        }
        self.connections_ui.dropdown = None;
        cx.notify();
    }

    pub(super) fn connections_ui_overlay_key(
        &mut self,
        key: &str,
        _ctrl: bool,
        _shift: bool,
        _alt: bool,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        if self.connections_ui.dropdown.is_some() {
            if key == "escape" {
                self.connections_ui.dropdown = None;
                cx.notify();
                return Some(true);
            }
            return Some(false);
        }
        if self.connections_ui.delete_profile.is_some()
            || self.connections_ui.delete_group.is_some()
        {
            if key == "escape" {
                self.connections_ui.delete_profile = None;
                self.connections_ui.delete_group = None;
                cx.notify();
                return Some(true);
            }
            return Some(false);
        }
        if self.connections_ui.modal.is_some() {
            if key == "escape" {
                let edited_password = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .is_some_and(|m| m.password_editor_open);
                if edited_password {
                    if let Some(modal) = self.connections_ui.modal.as_mut() {
                        modal.password_editor_open = false;
                    }
                    self.connections_ui.inputs.remove("modal.password");
                    self.connections_ui.sync_inputs = true;
                    cx.notify();
                    return Some(true);
                }
                self.ui_close_modal(cx);
                return Some(true);
            }
            return Some(false);
        }
        if self.connections_ui.group_modal.is_some() {
            if key == "escape" {
                self.ui_cancel_group_modal(cx);
                return Some(true);
            }
            return Some(false);
        }
        if self.connections_ui.picker_open {
            let count = self.ui_picker_filtered_entries().len();
            match key {
                "escape" => {
                    self.ui_close_picker(cx);
                    return Some(true);
                }
                "up" => {
                    if self.connections_ui.picker_selected > 0 {
                        self.connections_ui.picker_selected -= 1;
                    }
                    cx.notify();
                    return Some(true);
                }
                "down" => {
                    if count > 0 && self.connections_ui.picker_selected + 1 < count {
                        self.connections_ui.picker_selected += 1;
                    }
                    cx.notify();
                    return Some(true);
                }
                "enter" => {
                    let idx = self.connections_ui.picker_selected;
                    self.ui_picker_confirm(idx, cx);
                    return Some(true);
                }
                _ => return Some(false),
            }
        }
        if self.connections_ui.new_menu_open {
            if key == "escape" {
                self.connections_ui.new_menu_open = false;
                cx.notify();
                return Some(true);
            }
            return Some(false);
        }
        None
    }
}

fn newline_by_index(idx: usize) -> UiNewline {
    match idx {
        0 => UiNewline::Keep,
        1 => UiNewline::Strip,
        2 => UiNewline::Cr,
        3 => UiNewline::Lf,
        4 => UiNewline::Crlf,
        5 => UiNewline::ImplicitCr,
        _ => UiNewline::ImplicitLf,
    }
}

// ---------------------------------------------------------------------------
// Small shared widget helpers
// ---------------------------------------------------------------------------

fn ui_tight_rows(rows: Vec<AnyElement>) -> Vec<AnyElement> {
    vec![div()
        .flex()
        .flex_col()
        .gap(rp(0.))
        .w_full()
        .children(rows)
        .into_any_element()]
}

fn ui_toggle_modal(
    p: &Palette,
    id: &'static str,
    checked: bool,
    toggle: fn(&mut UiModal),
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    div()
        .flex()
        .justify_end()
        .w_full()
        .child(toggle_switch(
            id,
            p,
            checked,
            cx,
            move |this, _cx| {
                if let Some(m) = this.connections_ui.modal.as_mut() {
                    toggle(m);
                }
            },
        ))
        .into_any_element()
}

fn modal_icon_preview(
    icon_text: &str,
    kind: UiKind,
    theme: &ResolvedTheme,
    p: &Palette,
) -> AnyElement {
    let lower = icon_text.to_ascii_lowercase();
    let shell_kind = if lower.contains("linux") || lower.contains("ubuntu") {
        ShellIconKind::Ubuntu
    } else if lower.contains("microchip") {
        ShellIconKind::Serial
    } else if lower.contains("network") {
        ShellIconKind::Telnet
    } else if lower.contains("git") {
        ShellIconKind::GitBash
    } else if lower.contains("windows") || lower.contains("powershell") {
        ShellIconKind::PowerShell
    } else {
        match kind {
            UiKind::Ssh => ShellIconKind::Ssh,
            UiKind::Serial => ShellIconKind::Serial,
            UiKind::Telnet => ShellIconKind::Telnet,
            UiKind::Wsl => ShellIconKind::Wsl,
            UiKind::Local => ShellIconKind::Local,
        }
    };
    div()
        .flex()
        .items_center()
        .justify_center()
        .w(rp(36.))
        .h(rp(36.))
        .flex_shrink_0()
        .rounded(rp(RADIUS_MD))
        .bg(p.bg_canvas)
        .border_1()
        .border_color(p.border_default)
        .child(shell_badge(shell_kind, 22.0, Some(theme), None, None))
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Page rendering
// ---------------------------------------------------------------------------

impl GuiApp {
    pub(super) fn render_connections_ui_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ui_inputs_prepare(window, cx);
        let p = self.palette();
        let page_tab = self.connections_ui.page_tab;

        let title = div()
            .id("connections-title")
            .flex()
            .items_center()
            .h(rp(32.))
            .mb(rp(8.))
            .text_size(p.text(24.))
            .line_height(p.text(30.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(p.text_primary)
            .child(SharedString::from(t("connections_ui.page_title")));

        let tabs = tab_strip(
            &p,
            vec![
                TabStripItem::new(
                    "connections-tab-configs",
                    t("connections_ui.tab_profiles"),
                    page_tab == UiPageTab::Configs,
                    |this, _window, cx| {
                        this.connections_ui.page_tab = UiPageTab::Configs;
                        this.connections_ui.new_menu_open = false;
                        this.connections_ui.dropdown = None;
                        this.connections_ui.advanced_recent_error = None;
                        this.connections_ui.sync_inputs = true;
                        cx.notify();
                    },
                ),
                TabStripItem::new(
                    "connections-tab-advanced",
                    t("connections_ui.tab_advanced"),
                    page_tab == UiPageTab::Advanced,
                    |this, _window, cx| {
                        this.connections_ui.page_tab = UiPageTab::Advanced;
                        this.connections_ui.new_menu_open = false;
                        this.connections_ui.dropdown = None;
                        this.connections_ui.advanced_recent_error = None;
                        this.connections_ui.sync_inputs = true;
                        cx.notify();
                    },
                ),
            ],
            cx,
        );

        let body = match page_tab {
            UiPageTab::Configs => self.render_ui_configs_tab_real(&p, cx),
            UiPageTab::Advanced => self.render_ui_advanced_tab_real(&p, cx),
        };

        div()
            .id("connections-page")
            .size_full()
            .min_w(rp(0.))
            .min_h(rp(0.))
            .flex()
            .flex_col()
            .bg(p.bg_canvas)
            .child(
                div()
                    .w_full()
                    .max_w(gpui::rems(CONTENT_MAX_WIDTH / 13.0))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(rp(0.))
                    .px(gpui::rems(CONTENT_PADDING_X / 13.0))
                    .pt(gpui::rems(20.0 / 13.0))
                    .pb(gpui::rems(40.0 / 13.0))
                    .child(title)
                    .child(tabs)
                    .child(body),
            )
            .into_any_element()
    }

    /// Returns overlay layers in back-to-front paint order. A dropdown is a
    /// sibling layer on top of the modal/picker/menu underneath instead of
    /// replacing it, so opening a select inside a dialog keeps the dialog
    /// visible (`docs/12-ui-design.md` §3.1).
    pub(super) fn render_connections_ui_overlays(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        self.ui_inputs_prepare(window, cx);
        let p = self.palette();
        let (vw, vh) = self.viewport;
        let mut layers: Vec<AnyElement> = Vec::new();

        // Bottom-to-top: group modal (kept alive under a defaults modal), edit
        // modal, delete confirmations, picker, new menu, then the dropdown
        // panel above everything.
        if let Some(group) = self.connections_ui.group_modal.clone() {
            layers.push(self.render_ui_group_modal_layer(&group, &p, vw, vh, cx));
        }
        if let Some(modal) = self.connections_ui.modal.clone() {
            layers.push(self.render_ui_edit_modal_layer(&modal, &p, vw, vh, cx));
        }
        if let Some(confirm) = self.connections_ui.delete_group.clone() {
            layers.push(self.render_ui_delete_group_layer(&confirm, &p, vw, vh, cx));
        }
        if let Some(confirm) = self.connections_ui.delete_profile.clone() {
            layers.push(self.render_ui_delete_profile_layer(&confirm, &p, vw, vh, cx));
        }
        if self.connections_ui.picker_open {
            layers.push(self.render_ui_picker_layer_real(&p, vw, vh, cx));
        }
        if self.connections_ui.new_menu_open {
            layers.push(self.render_ui_new_menu_layer(&p, vw, vh, cx));
        }
        if self.connections_ui.dropdown.is_some() {
            layers.push(self.render_ui_dropdown_layer(&p, vw, vh, cx));
        }
        layers
    }

    fn render_ui_new_menu_layer(
        &mut self,
        p: &Palette,
        vw: f32,
        vh: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = *self.connections_ui.new_button_bounds.borrow();
        let panel = elevated_panel(p)
            .id("connections-new-menu")
            .w(rp(176.))
            .p(rp(4.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("connections-new-profile")
                    .accessibility_id("connections-new-profile")
                    .test_support()
                    .role(Role::Button)
                    .aria_label(t("connections_ui.new_config"))
                    .flex()
                    .items_center()
                    .gap(rp(8.))
                    .h(rp(34.))
                    .px(rp(10.))
                    .rounded(rp(RADIUS_MD))
                    .cursor_pointer()
                    .text_size(p.text(13.))
                    .text_color(p.text_primary)
                    .hover(|s| s.bg(p.bg_hover))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.connections_ui.new_menu_open = false;
                        this.connections_ui.picker_open = true;
                        this.connections_ui.picker_query.clear();
                        this.connections_ui.picker_selected = 0;
                        this.connections_ui.sync_inputs = true;
                        cx.notify();
                    }))
                    .child(icon("plus", 15.0, p.text_secondary))
                    .child(SharedString::from(t("connections_ui.new_config"))),
            )
            .child(
                div()
                    .id("connections-new-group")
                    .accessibility_id("connections-new-group")
                    .test_support()
                    .role(Role::Button)
                    .aria_label(t("connections_ui.new_group"))
                    .flex()
                    .items_center()
                    .gap(rp(8.))
                    .h(rp(34.))
                    .px(rp(10.))
                    .rounded(rp(RADIUS_MD))
                    .cursor_pointer()
                    .text_size(p.text(13.))
                    .text_color(p.text_primary)
                    .hover(|s| s.bg(p.bg_hover))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.connections_ui.new_menu_open = false;
                        this.ui_open_group_modal(None, cx);
                    }))
                    .child(icon("plus", 15.0, p.text_secondary))
                    .child(SharedString::from(t("connections_ui.new_group"))),
            )
            .into_any_element();

        let menu = match target {
            Some(bounds) => deferred(
                anchored()
                    .attach(bounds, Anchor::BottomRight)
                    .anchor(Anchor::TopRight)
                    .offset(point(px(0.), px(4.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(panel),
            )
            .with_priority(20)
            .into_any_element(),
            None => deferred(
                anchored()
                    .position(point(px(760.), px(160.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(panel),
            )
            .with_priority(20)
            .into_any_element(),
        };

        let trigger = target;
        let close_left = move |this: &mut GuiApp,
                               event: &gpui::MouseDownEvent,
                               _window: &mut gpui::Window,
                               cx: &mut Context<GuiApp>| {
            let on_trigger = trigger.is_some_and(|bounds| {
                let pos = event.position;
                pos.x >= bounds.origin.x
                    && pos.x <= bounds.origin.x + bounds.size.width
                    && pos.y >= bounds.origin.y
                    && pos.y <= bounds.origin.y + bounds.size.height
            });
            if !on_trigger {
                this.connections_ui.new_menu_open = false;
                cx.notify();
            }
        };
        overlay_backdrop(vw, vh, false)
            .id("connections-new-menu-backdrop")
            .on_mouse_down(MouseButton::Left, cx.listener(close_left))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.connections_ui.new_menu_open = false;
                    cx.notify();
                }),
            )
            .child(menu)
            .into_any_element()
    }

    fn render_ui_delete_profile_layer(
        &mut self,
        confirm: &UiDeleteProfile,
        p: &Palette,
        vw: f32,
        vh: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = self.ui_scale_factor();
        let width = (400.0 * scale).min((vw - 32.0 * scale).max(280.0 * scale));
        let left = ((vw - width) / 2.0).max(8.0);
        let top = ((vh - 190.0 * scale) / 2.0).max(12.0);
        let title = t_args("connections_ui.remove.title", &[("name", confirm.name.clone())]);
        let card = elevated_panel(p)
            .id("connection-delete-dialog")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .gap(rp(14.))
            .p(rp(22.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(p.text(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from(title)),
            )
            .child(
                div()
                    .text_size(p.text(13.))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(t("connections_ui.remove.hint"))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(rp(10.))
                    .child(secondary_button(
                        p,
                        "connection-delete-cancel",
                        t("connections_ui.remove.keep"),
                        None,
                        cx,
                        |this, _, cx| {
                            this.connections_ui.delete_profile = None;
                            cx.notify();
                        },
                    ))
                    .child(danger_button(
                        p,
                        "connection-delete-confirm",
                        t("connections_ui.remove.delete"),
                        cx,
                        |this, _, cx| this.ui_confirm_delete_profile(cx),
                    )),
            );
        overlay_backdrop(vw, vh, true)
            .id("connection-delete-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.connections_ui.delete_profile = None;
                    cx.notify();
                }),
            )
            .child(card)
            .into_any_element()
    }

    fn render_ui_delete_group_layer(
        &mut self,
        confirm: &UiDeleteGroup,
        p: &Palette,
        vw: f32,
        vh: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = self.ui_scale_factor();
        let width = (440.0 * scale).min((vw - 32.0 * scale).max(300.0 * scale));
        let left = ((vw - width) / 2.0).max(8.0);
        let top = ((vh - 220.0 * scale) / 2.0).max(12.0);
        let title = t_args(
            "connections_ui.remove.group_title",
            &[("name", confirm.name.clone())],
        );
        let mut body = div()
            .flex()
            .flex_col()
            .gap(rp(10.))
            .child(
                div()
                    .text_size(p.text(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from(title)),
            )
            .child(
                div()
                    .text_size(p.text(13.))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(t("connections_ui.remove.group_hint"))),
            );
        if confirm.has_profiles {
            body = body.child(
                div()
                    .text_size(p.text(13.))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(t("connections_ui.remove.group_nonempty"))),
            );
        }
        let has_profiles = confirm.has_profiles;
        let mut actions = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(rp(10.))
            .mt(rp(4.))
            .child(secondary_button(
                p,
                "group-delete-keep",
                t("connections_ui.remove.keep"),
                None,
                cx,
                |this, _, cx| {
                    this.connections_ui.delete_group = None;
                    cx.notify();
                },
            ));
        if has_profiles {
            actions = actions.child(primary_button(
                p,
                "group-delete-move",
                t("connections_ui.remove.move_ungrouped"),
                None,
                true,
                cx,
                |this, _, cx| {
                    this.ui_confirm_delete_group(true, cx);
                },
            ));
        }
        let actions = actions.child(danger_button(
            p,
            "group-delete-confirm",
            t("connections_ui.remove.delete"),
            cx,
            |this, _, cx| {
                this.ui_confirm_delete_group(false, cx);
            },
        ));
        let card = elevated_panel(p)
            .id("group-delete-dialog")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .gap(rp(14.))
            .p(rp(22.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(body)
            .child(actions);
        overlay_backdrop(vw, vh, true)
            .id("group-delete-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.connections_ui.delete_group = None;
                    cx.notify();
                }),
            )
            .child(card)
            .into_any_element()
    }
}

fn hex_color_str(raw: &str) -> Option<Rgba> {
    raw.trim().parse::<Color>().ok().map(to_gpui)
}

fn newline_label(value: UiNewline) -> String {
    t(value.label_key())
}

fn newline_options() -> Vec<DropdownItem> {
    [
        UiNewline::Keep,
        UiNewline::Strip,
        UiNewline::Cr,
        UiNewline::Lf,
        UiNewline::Crlf,
        UiNewline::ImplicitCr,
        UiNewline::ImplicitLf,
    ]
    .into_iter()
    .map(|n| DropdownItem {
        label: t(n.label_key()),
        description: None,
        selected: false,
        header: false,
    })
    .collect()
}

impl GuiApp {
    fn dropdown_options(&self, kind: DropdownKind) -> Vec<DropdownItem> {
        match kind {
            DropdownKind::ConnectionMode => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.connection_mode)
                    .unwrap_or(UiConnMode::Direct);
                [UiConnMode::Direct, UiConnMode::ProxyCommand, UiConnMode::JumpHost, UiConnMode::Socks, UiConnMode::Http]
                .into_iter()
                .map(|mode| DropdownItem {
                    label: t(mode.label_key()),
                    description: if mode.desc_key().is_empty() {
                        None
                    } else {
                        Some(t(mode.desc_key()))
                    },
                    selected: mode == current,
                    header: false,
                })
                .collect()
            }
            DropdownKind::Theme => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.theme.clone())
                    .unwrap_or_default();
                let mut options = vec![DropdownItem {
                    label: t("connections_ui.colors.default"),
                    description: None,
                    selected: current.trim().is_empty(),
                    header: false,
                }];
                let mut themes = self.theme_list();
                themes.sort_by(|a, b| a.1.to_ascii_lowercase().cmp(&b.1.to_ascii_lowercase()));
                for (id, name, _mode) in themes {
                    options.push(DropdownItem {
                        label: name,
                        description: Some(id.clone()),
                        selected: current == id,
                        header: false,
                    });
                }
                options
            }
            DropdownKind::SessionEnd => {
                let modal = self.connections_ui.modal.as_ref();
                let current = modal.map(|m| m.session_end).unwrap_or(UiSessionEnd::Auto);
                let connectable = modal.map(|m| m.connectable).unwrap_or(true);
                let mut values = vec![UiSessionEnd::Auto, UiSessionEnd::Keep];
                if connectable {
                    values.push(UiSessionEnd::Reconnect);
                }
                values.push(UiSessionEnd::Close);
                values
                    .into_iter()
                    .map(|v| DropdownItem {
                        label: t(v.label_key()),
                        description: None,
                        selected: v == current,
                        header: false,
                    })
                    .collect()
            }
            DropdownKind::InputMode => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.input_mode)
                    .unwrap_or(UiInputMode::Normal);
                [
                    UiInputMode::Normal,
                    UiInputMode::LocalEcho,
                    UiInputMode::Readline,
                    UiInputMode::Hex,
                ]
                .into_iter()
                .map(|mode| DropdownItem {
                    label: t(mode.label_key()),
                    description: Some(t(mode.desc_key())),
                    selected: mode == current,
                    header: false,
                })
                .collect()
            }
            DropdownKind::OutputMode => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.output_mode)
                    .unwrap_or(UiOutputMode::Normal);
                [UiOutputMode::Normal, UiOutputMode::Hex]
                    .into_iter()
                    .map(|mode| DropdownItem {
                        label: t(mode.label_key()),
                        description: Some(t(mode.desc_key())),
                        selected: mode == current,
                        header: false,
                    })
                    .collect()
            }
            DropdownKind::InputNewlines => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.input_newlines)
                    .unwrap_or(UiNewline::Keep);
                newline_options()
                    .into_iter()
                    .enumerate()
                    .map(|(i, mut o)| {
                        o.selected = newline_by_index(i) == current;
                        o
                    })
                    .collect()
            }
            DropdownKind::OutputNewlines => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.output_newlines)
                    .unwrap_or(UiNewline::Keep);
                newline_options()
                    .into_iter()
                    .enumerate()
                    .map(|(i, mut o)| {
                        o.selected = newline_by_index(i) == current;
                        o
                    })
                    .collect()
            }
            DropdownKind::Parity => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.parity)
                    .unwrap_or(UiParity::None);
                parity_values()
                    .into_iter()
                    .map(|v| DropdownItem {
                        label: t(v.label_key()),
                        description: None,
                        selected: v == current,
                        header: false,
                    })
                    .collect()
            }
            DropdownKind::Backspace => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.backspace)
                    .unwrap_or(UiBackspace::PassThrough);
                [
                    UiBackspace::PassThrough,
                    UiBackspace::CtrlH,
                    UiBackspace::CtrlQ,
                    UiBackspace::Delete,
                ]
                .into_iter()
                .map(|v| DropdownItem {
                    label: t(v.label_key()),
                    description: None,
                    selected: v == current,
                    header: false,
                })
                .collect()
            }
            DropdownKind::ProfileGroup => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.group.clone())
                    .unwrap_or_default();
                let mut options = vec![DropdownItem {
                    label: t("connections.group_ungrouped"),
                    description: None,
                    selected: current.is_empty(),
                    header: false,
                }];
                for group in self.ui_groups_map().values() {
                    options.push(DropdownItem {
                        label: group.name.clone(),
                        description: None,
                        selected: current == group.id,
                        header: false,
                    });
                }
                options
            }
            DropdownKind::ParentGroup => {
                let modal = self.connections_ui.group_modal.as_ref();
                let current = modal.map(|g| g.parent.clone()).unwrap_or_default();
                let editing = modal.and_then(|g| g.editing_id.clone()).unwrap_or_default();
                let groups = self.ui_groups_map();
                let mut options = vec![DropdownItem {
                    label: t("connections.group_ungrouped"),
                    description: None,
                    selected: current.is_empty(),
                    header: false,
                }];
                for group in groups.values() {
                    if self.ui_group_has_cycle(&groups, &editing, &group.id) {
                        continue;
                    }
                    options.push(DropdownItem {
                        label: group.name.clone(),
                        description: None,
                        selected: current == group.id,
                        header: false,
                    });
                }
                options
            }
            DropdownKind::JumpHost => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.jump_host_id.clone())
                    .unwrap_or_default();
                let own_id = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.profile_id.clone())
                    .unwrap_or_default();
                let mut options = vec![DropdownItem {
                    label: t("connections_ui.ssh_options.select"),
                    description: None,
                    selected: current.is_empty(),
                    header: false,
                }];
                for summary in &self.profile_summaries {
                    if summary.id == own_id {
                        continue;
                    }
                    let Some(meta) = self.profile_meta.get(&summary.id) else {
                        continue;
                    };
                    if meta.connection_type.as_deref() != Some("ssh") {
                        continue;
                    }
                    options.push(DropdownItem {
                        label: summary.name.clone(),
                        description: Some(summary.id.clone()),
                        selected: current == summary.id,
                        header: false,
                    });
                }
                options
            }
            DropdownKind::DefaultProfile => {
                let current = self
                    .settings
                    .layout
                    .default_profile
                    .clone()
                    .filter(|id| !super::hidden_compat_profile(id))
                    .or_else(|| self.resolve_default_profile())
                    .unwrap_or_default();
                let mut options = vec![DropdownItem {
                    label: t("connections_ui.custom_configs"),
                    description: None,
                    selected: false,
                    header: true,
                }];
                for summary in self
                    .profile_summaries
                    .iter()
                    .filter(|s| !s.auto && !super::hidden_compat_profile(&s.id))
                {
                    options.push(DropdownItem {
                        label: summary.name.clone(),
                        description: None,
                        selected: summary.id == current,
                        header: false,
                    });
                }
                options.push(DropdownItem {
                    label: t("connections_ui.builtin_configs"),
                    description: None,
                    selected: false,
                    header: true,
                });
                for summary in self
                    .profile_summaries
                    .iter()
                    .filter(|s| s.auto && !super::hidden_compat_profile(&s.id))
                {
                    options.push(DropdownItem {
                        label: summary.name.clone(),
                        description: None,
                        selected: summary.id == current,
                        header: false,
                    });
                }
                options
            }
            DropdownKind::TerminalId => {
                let current = self
                    .ui_global_profiles_ui()
                    .terminal_identification
                    .unwrap_or_else(|| "wt".to_string());
                [("wt", "connections_ui.ident_wt"), ("cygwin", "connections_ui.ident_cygwin")]
                    .into_iter()
                    .map(|(value, key)| DropdownItem {
                        label: t(key),
                        description: None,
                        selected: current == value,
                        header: false,
                    })
                    .collect()
            }
            DropdownKind::QuickConnect => {
                let current = self
                    .ui_global_profiles_ui()
                    .default_quick_connect
                    .unwrap_or_else(|| "ssh".to_string());
                [("ssh", "connections.badge.ssh"), ("telnet", "connections.badge.telnet"), ("serial", "connections.badge.serial")]
                    .into_iter()
                    .map(|(value, key)| DropdownItem {
                        label: t(key),
                        description: None,
                        selected: current == value,
                        header: false,
                    })
                    .collect()
            }
            DropdownKind::WslShell => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.wsl_shell.clone())
                    .unwrap_or_else(|| "auto".to_string());
                [("auto", "connections_ui.wsl.shell_auto"), ("bash", "connections.badge.ssh"), ("zsh", "connections.badge.ssh"), ("fish", "connections.badge.ssh")]
                    .into_iter()
                    .map(|(value, _key)| DropdownItem {
                        label: match value {
                            "auto" => t("connections_ui.wsl.shell_auto"),
                            other => other.to_string(),
                        },
                        description: None,
                        selected: current == value,
                        header: false,
                    })
                    .collect()
            }
            DropdownKind::ScriptMenu(idx) => {
                let script = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .and_then(|m| m.scripts.get(idx));
                vec![
                    DropdownItem {
                        label: t("connections_ui.scripts.exact"),
                        description: None,
                        selected: script.is_some_and(|s| !s.is_regex),
                        header: false,
                    },
                    DropdownItem {
                        label: t("connections_ui.scripts.regex"),
                        description: None,
                        selected: script.is_some_and(|s| s.is_regex),
                        header: false,
                    },
                    DropdownItem {
                        label: t("connections_ui.scripts.optional"),
                        description: None,
                        selected: script.is_some_and(|s| s.optional),
                        header: false,
                    },
                ]
            }
        }
    }

    fn render_ui_dropdown_layer(
        &mut self,
        p: &Palette,
        vw: f32,
        vh: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(kind) = self.connections_ui.dropdown else {
            return div().into_any_element();
        };
        let anchor = self.connections_ui.anchors.borrow().get(&kind).copied();
        let options = self.dropdown_options(kind);
        let min_width = match kind {
            DropdownKind::ConnectionMode => 300.,
            DropdownKind::InputMode | DropdownKind::OutputMode | DropdownKind::Theme => 220.,
            DropdownKind::DefaultProfile => 220.,
            DropdownKind::ScriptMenu(_) => 160.,
            _ => 150.,
        };
        let width = anchor
            .map(|b| f32::from(b.size.width))
            .unwrap_or(180.)
            .clamp(min_width, 320.);

        let panel = dropdown_panel(
            p,
            "connections-ui-dropdown",
            "ui-dropdown-row",
            width,
            300.0,
            options,
            None,
            cx,
            move |this, idx, label, _window, cx| {
                this.ui_dropdown_select(kind, idx, label, cx);
            },
        );

        let menu = match anchor {
            Some(target) => deferred(
                anchored()
                    .attach(target, Anchor::BottomLeft)
                    .anchor(Anchor::TopLeft)
                    .offset(point(px(0.), px(4.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(panel),
            )
            .with_priority(30)
            .into_any_element(),
            None => deferred(
                anchored()
                    .position(point(px(300.), px(180.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(panel),
            )
            .with_priority(30)
            .into_any_element(),
        };

        let anchors = self.connections_ui.anchors.clone();
        let close_left = move |this: &mut GuiApp,
                               event: &gpui::MouseDownEvent,
                               _window: &mut gpui::Window,
                               cx: &mut Context<GuiApp>| {
            // Clicking the open trigger must let its own click handler toggle
            // the panel closed; closing on mouse-down here would make the
            // click immediately reopen the panel ("refresh").
            let on_trigger = anchors.borrow().get(&kind).is_some_and(|bounds| {
                let pos = event.position;
                pos.x >= bounds.origin.x
                    && pos.x <= bounds.origin.x + bounds.size.width
                    && pos.y >= bounds.origin.y
                    && pos.y <= bounds.origin.y + bounds.size.height
            });
            if !on_trigger {
                this.connections_ui.dropdown = None;
                cx.notify();
            }
        };
        let close_right = |this: &mut GuiApp,
                           _event: &gpui::MouseDownEvent,
                           _window: &mut gpui::Window,
                           cx: &mut Context<GuiApp>| {
            this.connections_ui.dropdown = None;
            cx.notify();
        };
        overlay_backdrop(vw, vh, false)
            .id("connections-ui-dropdown-backdrop")
            .on_mouse_down(MouseButton::Left, cx.listener(close_left))
            .on_mouse_down(MouseButton::Right, cx.listener(close_right))
            .child(menu)
            .into_any_element()
    }
}

// ---------------------------------------------------------------------------
// Edit profile modal
// ---------------------------------------------------------------------------

fn modal_field(p: &Palette, label: impl Into<String>, control: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(rp(4.))
        .w_full()
        .child(field_label(label, p))
        .child(control)
}

impl GuiApp {
    /// Shared anchored select trigger bound to the connections-UI dropdown
    /// state (`DropdownKind`). Renders the trigger with bounds capture so the
    /// dropdown layer can attach below it.
    fn ui_select_control(
        &self,
        p: &Palette,
        id: impl Into<SharedString>,
        label: impl Into<String>,
        width: f32,
        kind: DropdownKind,
        muted: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.connections_ui.dropdown == Some(kind);
        let anchors = self.connections_ui.anchors.clone();
        anchored_select(
            p,
            id,
            label,
            Some(width),
            open,
            false,
            muted,
            kind,
            anchors,
            cx,
            move |this, cx| {
                this.connections_ui.new_menu_open = false;
                this.connections_ui.dropdown = if this.connections_ui.dropdown == Some(kind) {
                    None
                } else {
                    Some(kind)
                };
                cx.notify();
            },
        )
    }

    fn ui_modal_tabs(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = modal.current_tab();
        let items = tabs_for_kind(modal.kind)
            .iter()
            .map(|tab| {
                let tab = *tab;
                TabStripItem::new(
                    format!("connection-tab-{}", tab.id()),
                    t(tab.label_key()),
                    tab == active,
                    move |this, _window, cx| {
                        if let Some(modal) = this.connections_ui.modal.as_mut() {
                            modal.active_tab = tab;
                        }
                        this.connections_ui.dropdown = None;
                        this.connections_ui.sync_inputs = true;
                        cx.notify();
                    },
                )
            })
            .collect();
        div()
            .mb(rp(14.))
            .child(tab_strip(p, items, cx))
            .into_any_element()
    }

    fn ui_modal_left_column(
        &mut self,
        modal: &UiModal,
        theme: &ResolvedTheme,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name_field = modal_field(
            p,
            t("connections_ui.modal.name"),
            self.ui_text_input(p, "modal.name", 36., false),
        );

        let group_display = self
            .ui_groups_map()
            .get(&modal.group)
            .map(|g| g.name.clone())
            .unwrap_or_default();
        let group_empty = group_display.is_empty();
        let group_label = if group_empty {
            t("connections.group_ungrouped")
        } else {
            group_display
        };
        let group_control = self.ui_select_control(
            p,
            "ui-select-ProfileGroup",
            group_label,
            MODAL_LEFT_W,
            DropdownKind::ProfileGroup,
            group_empty,
            cx,
        );
        let group_field = modal_field(p, t("connections_ui.modal.group"), group_control);

        let icon_input = div()
            .flex()
            .items_center()
            .gap(rp(6.))
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w(rp(0.))
                    .child(self.ui_text_input(p, "modal.icon", 36., false)),
            )
            .child(modal_icon_preview(&modal.icon, modal.kind, theme, p));
        let icon_field = modal_field(p, t("connections_ui.modal.icon"), icon_input);

        let color_field = div()
            .flex()
            .items_center()
            .gap(rp(8.))
            .w_full()
            .child(field_label(t("connections_ui.modal.color"), p))
            .child(div().flex_1())
            .child(
                div()
                    .w(rp(110.))
                    .child(self.ui_text_input(p, "modal.color", 36., true)),
            );
        let color_field = div()
            .flex()
            .flex_col()
            .gap(rp(4.))
            .w_full()
            .child(color_field);

        let disable_row = div()
            .flex()
            .items_center()
            .gap(rp(10.))
            .w_full()
            .min_h(rp(46.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(rp(2.))
                    .flex_1()
                    .min_w(rp(0.))
                    .child(
                        div()
                            .text_size(p.text(14.))
                            .line_height(p.text(20.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_primary)
                            .child(SharedString::from(t(
                                "connections_ui.modal.disable_dynamic_title",
                            ))),
                    )
                    .child(
                        div()
                            .text_size(p.text(13.))
                            .line_height(p.text(18.))
                            .text_color(p.text_muted)
                            .child(SharedString::from(t(
                                "connections_ui.modal.disable_dynamic_title_desc",
                            ))),
                    ),
            )
            .child(toggle_switch(
                "ui-modal-disable-dynamic",
                p,
                modal.disable_dynamic_title,
                cx,
                |this, _cx| {
                    if let Some(modal) = this.connections_ui.modal.as_mut() {
                        modal.disable_dynamic_title = !modal.disable_dynamic_title;
                    }
                },
            ));

        let session_desc = if modal.session_end == UiSessionEnd::Auto {
            Some(t("connections_ui.modal.session_end_auto_desc"))
        } else {
            None
        };
        let session_label = t(modal.session_end.label_key());
        let session_select = self.ui_select_control(
            p,
            "ui-select-SessionEnd",
            session_label.clone(),
            78.,
            DropdownKind::SessionEnd,
            false,
            cx,
        );
        let mut session_row = div()
            .flex()
            .items_center()
            .gap(rp(10.))
            .w_full()
            .min_h(rp(50.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(rp(2.))
                    .flex_1()
                    .min_w(rp(0.))
                    .child(
                        div()
                            .text_size(p.text(14.))
                            .line_height(p.text(20.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_primary)
                            .child(SharedString::from(t("connections_ui.modal.session_end"))),
                    ),
            )
            .child(session_select);
        if let Some(desc) = session_desc {
            session_row = div()
                .flex()
                .items_center()
                .gap(rp(10.))
                .w_full()
                .min_h(rp(54.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(rp(2.))
                        .flex_1()
                        .min_w(rp(0.))
                        .child(
                            div()
                                .text_size(p.text(14.))
                                .line_height(p.text(20.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_primary)
                                .child(SharedString::from(t("connections_ui.modal.session_end"))),
                        )
                        .child(
                            div()
                                .text_size(p.text(13.))
                                .line_height(p.text(18.))
                                .text_color(p.text_muted)
                                .child(SharedString::from(desc)),
                        ),
                )
                .child(self.ui_select_control(
                    p,
                    "ui-select-SessionEnd",
                    session_label,
                    78.,
                    DropdownKind::SessionEnd,
                    false,
                    cx,
                ));
        }

        let clear_row = if modal.connectable {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(rp(10.))
                .w_full()
                .min_h(rp(40.))
                .child(
                    div()
                        .text_size(p.text(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_primary)
                        .child(SharedString::from(t("connections_ui.modal.clear_terminal"))),
                )
                .child(toggle_switch(
                    "ui-modal-clear-terminal",
                    p,
                    modal.clear_terminal,
                    cx,
                    |this, _cx| {
                        if let Some(modal) = this.connections_ui.modal.as_mut() {
                            modal.clear_terminal = !modal.clear_terminal;
                        }
                    },
                ))
                .into_any_element()
        } else {
            div().into_any_element()
        };

        div()
            .id("connection-modal-base")
            .w(rp(MODAL_LEFT_W))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(rp(12.))
            .min_h(rp(0.))
            .overflow_y_scroll()
            .child(name_field)
            .child(group_field)
            .child(icon_field)
            .child(color_field)
            .child(disable_row)
            .child(session_row)
            .child(clear_row)
            .into_any_element()
    }

    fn render_ui_edit_modal_layer(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        vw: f32,
        vh: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.clone();
        let scale = self.ui_scale_factor();
        let width = (MODAL_W * scale).min((vw - 32.0 * scale).max(340.0 * scale));
        let height = (vh - 48.0 * scale).clamp(420.0 * scale, 720.0 * scale);
        let left = ((vw - width) / 2.0).max(8.0);
        let top = ((vh - height) / 2.0).max(12.0);
        let title = modal.title();

        let header = div()
            .flex()
            .items_center()
            .h(rp(MODAL_HEADER_H))
            .px(rp(MODAL_PAD_X))
            .flex_shrink_0()
            .child(
                div()
                    .text_size(p.text(20.))
                    .line_height(p.text(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from(title)),
            );

        let mut right_col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(rp(0.))
            .min_h(rp(0.));
        right_col = right_col.child(self.ui_modal_tabs(modal, p, cx));
        let rows = self.ui_modal_content(modal, &theme, p, cx);
        right_col = right_col.child(
            div()
                .id("connection-modal-tab-content")
                .flex()
                .flex_col()
                .gap(rp(12.))
                .flex_1()
                .min_h(rp(0.))
                .overflow_y_scroll()
                .pb(rp(6.))
                .children(rows),
        );

        let mut body = div()
            .id("connection-modal-body")
            .flex()
            .flex_1()
            .min_h(rp(0.))
            .gap(rp(MODAL_GAP))
            .px(rp(MODAL_PAD_X))
            .pt(rp(6.))
            .pb(rp(6.));
        if !modal.defaults_mode {
            body = body.child(self.ui_modal_left_column(modal, &theme, p, cx));
        }
        body = body.child(right_col);

        let save_label = if modal.busy {
            t("connections.saving")
        } else {
            t("connections_ui.modal.save")
        };
        let cancel_label = t("connections_ui.modal.cancel");
        let error_el = modal.error.clone().map(|message| {
            div()
                .flex()
                .items_center()
                .gap(rp(8.))
                .px(rp(MODAL_PAD_X))
                .pb(rp(8.))
                .flex_shrink_0()
                .text_size(p.text(13.))
                .text_color(p.danger)
                .child(icon("alert", 15.0, p.danger))
                .child(SharedString::from(message))
        });
        let footer = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(rp(10.))
            .h(rp(MODAL_FOOTER_H))
            .px(rp(MODAL_PAD_X))
            .flex_shrink_0()
            .child(primary_button(
                p,
                "connection-modal-save",
                save_label,
                None,
                true,
                cx,
                |this, _window, cx| {
                    this.ui_save_modal(cx);
                },
            ))
            .child(secondary_button(
                p,
                "connection-modal-cancel",
                cancel_label,
                None,
                cx,
                |this, _window, cx| {
                    this.ui_close_modal(cx);
                },
            ));

        let card = elevated_panel(p)
            .id("connection-modal")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(body)
            .children(error_el)
            .child(footer);

        overlay_backdrop(vw, vh, true)
            .id("connection-modal-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.ui_close_modal(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.ui_close_modal(cx);
                }),
            )
            .child(card)
            .into_any_element()
    }

    fn render_ui_group_modal_layer(
        &mut self,
        group: &UiGroupModal,
        p: &Palette,
        vw: f32,
        vh: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = self.ui_scale_factor();
        let width = (MODAL_W * scale).min((vw - 32.0 * scale).max(340.0 * scale));
        let height = (vh - 48.0 * scale).clamp(420.0 * scale, 620.0 * scale);
        let left = ((vw - width) / 2.0).max(8.0);
        let top = ((vh - height) / 2.0).max(12.0);
        let title = if group.name.trim().is_empty() {
            t("connections_ui.group.new_title")
        } else {
            group.name.clone()
        };

        let header = div()
            .flex()
            .items_center()
            .h(rp(MODAL_HEADER_H))
            .px(rp(MODAL_PAD_X))
            .flex_shrink_0()
            .child(
                div()
                    .text_size(p.text(20.))
                    .line_height(p.text(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from(title)),
            );

        let name_field = modal_field(
            p,
            t("connections_ui.group.name"),
            self.ui_text_input(p, "group.name", 36., false),
        );

        let parent_display = self
            .ui_groups_map()
            .get(&group.parent)
            .map(|g| g.name.clone())
            .unwrap_or_default();
        let parent_empty = parent_display.is_empty();
        let parent_label = if parent_empty {
            t("connections.group_ungrouped")
        } else {
            parent_display
        };
        let parent_control = self.ui_select_control(
            p,
            "ui-select-ParentGroup",
            parent_label,
            MODAL_LEFT_W,
            DropdownKind::ParentGroup,
            parent_empty,
            cx,
        );
        let parent_field = modal_field(
            p,
            t("connections_ui.group.parent_group"),
            parent_control,
        );

        let color_swatch = hex_color_str(&group.color).unwrap_or(p.bg_canvas);
        let icon_color = hex_color_str(&group.color).unwrap_or(p.text_secondary);
        let icon_input = div()
            .flex()
            .items_center()
            .gap(rp(6.))
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w(rp(0.))
                    .child(self.ui_text_input(p, "group.icon", 36., false)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(rp(36.))
                    .h(rp(36.))
                    .flex_shrink_0()
                    .rounded(rp(RADIUS_MD))
                    .bg(p.bg_canvas)
                    .border_1()
                    .border_color(p.border_default)
                    .child(icon("folder-open", 19.0, icon_color)),
            );
        let icon_field = modal_field(p, t("connections_ui.group.icon"), icon_input);

        let color_input = div()
            .flex()
            .items_center()
            .gap(rp(6.))
            .w_full()
            .child(
                div()
                    .w(rp(38.))
                    .h(rp(36.))
                    .flex_shrink_0()
                    .rounded(rp(RADIUS_MD))
                    .bg(color_swatch)
                    .border_1()
                    .border_color(p.border_default),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(rp(0.))
                    .child(self.ui_text_input(p, "group.color", 36., true)),
            );
        let color_field = modal_field(p, t("connections_ui.group.color"), color_input);

        let left_col = div()
            .id("group-modal-left")
            .w(rp(MODAL_LEFT_W))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(rp(12.))
            .min_h(rp(0.))
            .overflow_y_scroll()
            .child(name_field)
            .child(parent_field)
            .child(icon_field)
            .child(color_field)
            .into_any_element();

        let providers = [
            (UiKind::Local, "conn-grp-def-local", "connections_ui.provider_local"),
            (UiKind::Ssh, "conn-grp-def-ssh", "connections_ui.provider_ssh"),
            (
                UiKind::Serial,
                "conn-grp-def-serial",
                "connections_ui.provider_serial",
            ),
            (
                UiKind::Telnet,
                "conn-grp-def-telnet",
                "connections_ui.provider_telnet",
            ),
            (UiKind::Wsl, "conn-grp-def-wsl", "connections_ui.provider_wsl"),
        ];
        let mut provider_rows: Vec<AnyElement> = Vec::new();
        for (kind, group_name, key) in providers.into_iter().take(if group.is_new { 0 } else { 5 }) {
            let label = t(key);
            let gd_id = SharedString::from(format!("ui-group-default-{}", kind.id()));
            provider_rows.push(
                div()
                    .id(gd_id.clone())
                    .accessibility_id(gd_id)
                    .test_support()
                    .group(group_name)
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .flex()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .h(rp(40.))
                    .px(rp(14.))
                    .rounded(rp(RADIUS_MD))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        let (gid, is_new) = this
                            .connections_ui
                            .group_modal
                            .as_ref()
                            .map(|g| (g.editing_id.clone().unwrap_or_default(), g.is_new))
                            .unwrap_or_default();
                        if is_new || gid.trim().is_empty() {
                            this.notice_warning(t("connections_ui.group.save_first"), cx);
                            return;
                        }
                        this.ui_open_defaults_modal(kind, DefaultsTarget::Group(gid), cx);
                    }))
                    .child(
                        div()
                            .text_size(p.text(14.))
                            .text_color(p.text_primary)
                            .child(SharedString::from(label)),
                    )
                    .child(icon_button(
                        p,
                        SharedString::from(format!(
                            "ui-group-default-restore-{}",
                            kind.id()
                        )),
                        "trash",
                        IconButtonOptions {
                            width: 24.0,
                            height: 24.0,
                            icon_size: 14.0,
                            tooltip: Some(t("connections_ui.restore_defaults")),
                            aria_label: Some(t("connections_ui.restore_defaults")),
                            group_hover: Some(group_name),
                            ..Default::default()
                        },
                        cx,
                        move |this, _window, cx| {
                            cx.stop_propagation();
                            let (gid, is_new) = this
                                .connections_ui
                                .group_modal
                                .as_ref()
                                .map(|g| (g.editing_id.clone().unwrap_or_default(), g.is_new))
                                .unwrap_or_default();
                            if is_new || gid.trim().is_empty() {
                                return;
                            }
                            this.ui_patch_global(
                                cx,
                                vec![FieldPatch::remove(format!(
                                    "profiles.groups.{gid}.defaults.{}",
                                    kind.id()
                                ))],
                                true,
                            );
                        },
                    ))
                    .into_any_element(),
            );
        }
        let right_col = div()
            .id("group-modal-right")
            .flex()
            .flex_col()
            .flex_1()
            .min_w(rp(0.))
            .min_h(rp(0.))
            .overflow_y_scroll()
            .child(
                div()
                    .text_size(p.text(14.))
                    .line_height(p.text(20.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(SharedString::from(t("connections_ui.group.defaults_title"))),
            )
            .child(
                div()
                    .mt(rp(2.))
                    .text_size(p.text(13.))
                    .line_height(p.text(18.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("connections_ui.group.defaults_desc"))),
            )
            .child(if group.is_new {
                div()
                    .mt(rp(12.))
                    .text_size(p.text(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("connections_ui.group.save_first")))
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .mt(rp(12.))
                    .py(rp(4.))
                    .rounded(rp(RADIUS_LG))
                    .bg(p.bg_surface)
                    .border_1()
                    .border_color(p.border_subtle)
                    .children(provider_rows)
                    .into_any_element()
            })
            .into_any_element();

        let body = div()
            .id("group-modal-body")
            .flex()
            .flex_1()
            .min_h(rp(0.))
            .gap(rp(MODAL_GAP))
            .px(rp(MODAL_PAD_X))
            .pt(rp(6.))
            .pb(rp(6.))
            .child(left_col)
            .child(right_col);

        let footer = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(rp(10.))
            .h(rp(MODAL_FOOTER_H))
            .px(rp(MODAL_PAD_X))
            .flex_shrink_0()
            .child(primary_button(
                p,
                "group-modal-save",
                t("connections_ui.group.save"),
                None,
                true,
                cx,
                |this, _window, cx| {
                    this.ui_collect_inputs_into_modal(cx);
                    this.ui_save_group_modal(cx);
                },
            ))
            .child(secondary_button(
                p,
                "group-modal-cancel",
                t("connections_ui.group.cancel"),
                None,
                cx,
                |this, _window, cx| {
                    this.ui_cancel_group_modal(cx);
                },
            ));

        let card = elevated_panel(p)
            .id("group-edit-modal")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(body)
            .child(footer);

        overlay_backdrop(vw, vh, true)
            .id("group-modal-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.ui_cancel_group_modal(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.ui_cancel_group_modal(cx);
                }),
            )
            .child(card)
            .into_any_element()
    }

    fn ui_modal_content(
        &mut self,
        modal: &UiModal,
        _theme: &ResolvedTheme,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let tab = modal.current_tab();
        match modal.kind {
            UiKind::Ssh => match tab {
                UiModalTab::General => self.ui_ssh_general_rows_real(modal, p, cx),
                UiModalTab::Ports => self.ui_ssh_ports_rows_real(modal, p, cx),
                UiModalTab::Advanced => ui_tight_rows(self.ui_ssh_advanced_rows_real(modal, p, cx)),
                UiModalTab::Ciphers => ui_tight_rows(self.ui_ssh_ciphers_rows_real(modal, p, cx)),
                UiModalTab::Colors => self.ui_colors_rows_real(modal, p, cx),
                UiModalTab::LoginScripts => self.ui_login_scripts_rows_real(modal, p, cx),
                UiModalTab::Input => self.ui_input_rows_real(modal, p, cx),
            },
            UiKind::Serial => match tab {
                UiModalTab::General => self.ui_serial_general_rows_real(modal, p, cx),
                UiModalTab::Advanced => {
                    ui_tight_rows(self.ui_serial_advanced_rows_real(modal, p, cx))
                }
                UiModalTab::Colors => self.ui_colors_rows_real(modal, p, cx),
                UiModalTab::LoginScripts => self.ui_login_scripts_rows_real(modal, p, cx),
                UiModalTab::Input => self.ui_input_rows_real(modal, p, cx),
                _ => Vec::new(),
            },
            UiKind::Telnet => match tab {
                UiModalTab::General => self.ui_telnet_general_rows_real(modal, p, cx),
                UiModalTab::LoginScripts => self.ui_login_scripts_rows_real(modal, p, cx),
                UiModalTab::Input => self.ui_input_rows_real(modal, p, cx),
                _ => Vec::new(),
            },
            UiKind::Local | UiKind::Wsl => match tab {
                UiModalTab::General => {
                    if modal.kind == UiKind::Local {
                        self.ui_local_general_rows_real(modal, p, cx)
                    } else {
                        self.ui_wsl_general_rows_real(modal, p, cx)
                    }
                }
                UiModalTab::Colors => self.ui_colors_rows_real(modal, p, cx),
                _ => Vec::new(),
            },
        }
    }
}

struct UiGroupDef {
    id: String,
    name: String,
    parent: String,
    icon: String,
    color: String,
}

fn ui_kind_to_connection(kind: UiKind) -> ConnectionKind {
    match kind {
        UiKind::Local => ConnectionKind::Local,
        UiKind::Ssh => ConnectionKind::Ssh,
        UiKind::Serial => ConnectionKind::Serial,
        UiKind::Telnet => ConnectionKind::Telnet,
        UiKind::Wsl => ConnectionKind::Wsl,
    }
}

fn ui_kind_from_connection(kind: ConnectionKind) -> UiKind {
    match kind {
        ConnectionKind::Local => UiKind::Local,
        ConnectionKind::Ssh => UiKind::Ssh,
        ConnectionKind::Serial => UiKind::Serial,
        ConnectionKind::Telnet => UiKind::Telnet,
        ConnectionKind::Wsl => UiKind::Wsl,
    }
}

fn yaml_str<'a>(value: &'a YamlValue, key: &str) -> Option<&'a str> {
    value.get(key).and_then(YamlValue::as_str)
}

fn yaml_bool(value: &YamlValue, key: &str) -> Option<bool> {
    value.get(key).and_then(YamlValue::as_bool)
}

fn yaml_u64(value: &YamlValue, key: &str) -> Option<u64> {
    value.get(key).and_then(YamlValue::as_u64)
}

fn yaml_env_rows(value: &YamlValue) -> Vec<(String, String)> {
    value
        .as_mapping()
        .map(|map| {
            map.iter()
                .filter_map(|(k, v)| {
                    let key = k.as_str()?.to_string();
                    let val = match v {
                        YamlValue::String(s) => s.clone(),
                        YamlValue::Null => String::new(),
                        other => serde_yaml::to_string(other)
                            .unwrap_or_default()
                            .trim()
                            .to_string(),
                    };
                    Some((key, val))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn ui_flow_toggles(flow_control: &str) -> (bool, bool) {
    match flow_control.trim().to_ascii_lowercase().as_str() {
        "hardware" | "rtscts" => (true, false),
        "software" | "xonxoff" => (false, true),
        _ => (false, false),
    }
}

fn ui_flow_control_value(rtscts: bool, xon: bool) -> &'static str {
    if rtscts {
        "hardware"
    } else if xon {
        "software"
    } else {
        "none"
    }
}

fn ui_parity_from_str(raw: &str) -> UiParity {
    match raw.trim().to_ascii_lowercase().as_str() {
        "even" => UiParity::Even,
        "odd" => UiParity::Odd,
        "mark" => UiParity::Mark,
        "space" => UiParity::Space,
        _ => UiParity::None,
    }
}

fn ui_parity_str(parity: UiParity) -> &'static str {
    match parity {
        UiParity::None => "none",
        UiParity::Even => "even",
        UiParity::Odd => "odd",
        UiParity::Mark => "mark",
        UiParity::Space => "space",
    }
}

fn parity_values() -> Vec<UiParity> {
    let mut values = vec![UiParity::None, UiParity::Even, UiParity::Odd];
    if cfg!(windows) {
        values.push(UiParity::Mark);
        values.push(UiParity::Space);
    }
    values
}

fn ui_session_end_from_str(raw: &str) -> UiSessionEnd {
    match raw.trim() {
        "keep" => UiSessionEnd::Keep,
        "reconnect" => UiSessionEnd::Reconnect,
        "close" => UiSessionEnd::Close,
        _ => UiSessionEnd::Auto,
    }
}

fn ui_session_end_str(end: UiSessionEnd) -> &'static str {
    match end {
        UiSessionEnd::Auto => "auto",
        UiSessionEnd::Keep => "keep",
        UiSessionEnd::Reconnect => "reconnect",
        UiSessionEnd::Close => "close",
    }
}

fn ui_auth_from_str(raw: Option<&str>) -> UiAuth {
    match raw.unwrap_or("").trim().to_ascii_lowercase().as_str() {
        "password" => UiAuth::Password,
        "private_key" | "privatekey" | "private-key" | "key" => UiAuth::Key,
        "agent" => UiAuth::Agent,
        "keyboard-interactive" | "keyboardinteractive" | "keyboard_interactive" | "interactive" => {
            UiAuth::Interactive
        }
        _ => UiAuth::Auto,
    }
}

fn ui_auth_str(auth: UiAuth) -> &'static str {
    match auth {
        UiAuth::Auto => "auto",
        UiAuth::Password => "password",
        UiAuth::Key => "private_key",
        UiAuth::Agent => "agent",
        UiAuth::Interactive => "keyboard-interactive",
    }
}

fn secret_ref_for(profile_id: &str, field: &str) -> String {
    let id = profile_id.trim();
    let id = if id.is_empty() { "profile" } else { id };
    format!("secret://ssh/{id}/{field}")
}

fn secret_is_configured(uri: &str) -> bool {
    let uri = uri.trim();
    if uri.is_empty() {
        return false;
    }
    dotterm_secrets::SecretResolver::default().is_configured(uri)
}

fn split_command_line(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut has = false;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
                continue;
            }
            if q == '"' && ch == '\\' && chars.peek() == Some(&'"') {
                chars.next();
                cur.push('"');
                has = true;
                continue;
            }
            cur.push(ch);
            has = true;
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                has = true;
            }
            '\\' => {
                if let Some(&next) = chars.peek() {
                    if next.is_whitespace() || matches!(next, '"' | '\'' | '\\') {
                        chars.next();
                        cur.push(next);
                        has = true;
                        continue;
                    }
                }
                cur.push('\\');
                has = true;
            }
            c if c.is_whitespace() => {
                if has {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            c => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        out.push(cur);
    }
    out
}

fn is_valid_group_icon_name(raw: &str) -> bool {
    matches!(raw.trim(), "far fa-folder" | "fas fa-folder")
        || crate::config_file_edit::is_valid_icon_name(raw.trim())
}

fn quote_command_token(token: &str) -> String {    if token.is_empty() {
        return "\"\"".to_string();
    }
    if token.chars().any(|c| c.is_whitespace() || matches!(c, '"' | '\'')) {
        format!("\"{}\"", token.replace('"', "\\\""))
    } else {
        token.to_string()
    }
}

fn join_command_line(program: &str, args: &[String]) -> String {
    let mut tokens = Vec::new();
    if !program.trim().is_empty() {
        tokens.push(quote_command_token(program.trim()));
    }
    for arg in args {
        tokens.push(quote_command_token(arg));
    }
    tokens.join(" ")
}

fn split_host_port(raw: &str) -> (String, String) {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix('[') {
        if let Some((host, port)) = rest.split_once("]:") {
            return (host.to_string(), port.to_string());
        }
    }
    if let Some((host, port)) = raw.rsplit_once(':') {
        if !host.contains(':') {
            return (host.to_string(), port.to_string());
        }
    }
    (raw.to_string(), String::new())
}

fn format_host_port(host: &str, port: &str) -> String {
    let host = host.trim();
    let port = port.trim();
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn yaml_scripts(conn: &YamlValue) -> Vec<UiScript> {
    conn.get("scripts")
        .and_then(YamlValue::as_sequence)
        .map(|seq| {
            seq.iter()
                .map(|item| UiScript {
                    expect: yaml_str(item, "expect").unwrap_or("").to_string(),
                    send: yaml_str(item, "send").unwrap_or("").to_string(),
                    is_regex: yaml_bool(item, "is_regex")
                        .or_else(|| yaml_bool(item, "isRegex"))
                        .unwrap_or(false),
                    optional: yaml_bool(item, "optional").unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn yaml_backspace(conn: &YamlValue) -> UiBackspace {
    conn.get("input")
        .and_then(|input| yaml_str(input, "backspace"))
        .map(ui_backspace_from_str)
        .unwrap_or(UiBackspace::PassThrough)
}

fn yaml_stream_fields(conn: &YamlValue) -> (UiInputMode, UiNewline, UiOutputMode, UiNewline) {
    (
        yaml_str(conn, "input_mode")
            .map(ui_input_mode_from_str)
            .unwrap_or(UiInputMode::Normal),
        yaml_str(conn, "input_newlines")
            .map(|v| ui_newline_from_str(Some(v)))
            .unwrap_or(UiNewline::Keep),
        yaml_str(conn, "output_mode")
            .map(ui_output_mode_from_str)
            .unwrap_or(UiOutputMode::Normal),
        yaml_str(conn, "output_newlines")
            .map(|v| ui_newline_from_str(Some(v)))
            .unwrap_or(UiNewline::Keep),
    )
}

fn modal_from_yaml(
    kind: UiKind,
    yaml: &str,
    is_new: bool,
    profile_id: &str,
    revision: u64,
) -> UiModal {
    let mut modal = default_modal(kind);
    modal.is_new = is_new;
    modal.profile_id = profile_id.to_string();
    modal.original_content = yaml.to_string();
    modal.revision = revision;
    modal.connectable = matches!(kind, UiKind::Ssh | UiKind::Serial | UiKind::Telnet);
    let value = serde_yaml::from_str::<YamlValue>(yaml).unwrap_or(YamlValue::Null);
    modal.name = yaml_str(&value, "name").unwrap_or("").to_string();
    modal.group = yaml_str(&value, "group").unwrap_or("").to_string();
    modal.icon = yaml_str(&value, "icon").unwrap_or("").to_string();
    modal.color = yaml_str(&value, "color").unwrap_or("").to_string();
    modal.theme = yaml_str(
        value.get("appearance").unwrap_or(&YamlValue::Null),
        "theme",
    )
    .unwrap_or("")
    .to_string();
    modal.disable_dynamic_title = yaml_bool(&value, "disable_dynamic_title").unwrap_or(false);
    modal.session_end =
        ui_session_end_from_str(yaml_str(&value, "behavior_on_session_end").unwrap_or("auto"));
    modal.clear_terminal = yaml_bool(&value, "clear_service_messages_on_connect")
        .unwrap_or(matches!(kind, UiKind::Ssh | UiKind::Serial | UiKind::Telnet));
    let conn = value.get("connection").cloned().unwrap_or(YamlValue::Null);
    modal.local_argv_mode = false;
    match kind {
        UiKind::Ssh => {
            modal.host = yaml_str(&conn, "host").unwrap_or("").to_string();
            modal.port = yaml_u64(&conn, "port").map(|v| v.to_string()).unwrap_or_default();
            modal.username = yaml_str(&conn, "username").unwrap_or("").to_string();
            modal.term = yaml_str(&conn, "term").unwrap_or("").to_string();
            modal.proxy_command = yaml_str(&conn, "proxy_command").unwrap_or("").to_string();
            modal.socks_host = yaml_str(&conn, "socks_proxy_host").unwrap_or("").to_string();
            modal.socks_port = yaml_u64(&conn, "socks_proxy_port")
                .map(|v| v.to_string())
                .unwrap_or_else(|| "5000".to_string());
            modal.http_host = yaml_str(&conn, "http_proxy_host").unwrap_or("").to_string();
            modal.http_port = yaml_u64(&conn, "http_proxy_port")
                .map(|v| v.to_string())
                .unwrap_or_else(|| "5000".to_string());
            modal.x11 = yaml_bool(&conn, "x11").unwrap_or(false);
            modal.agent_forward = yaml_bool(&conn, "agent_forward").unwrap_or(false);
            modal.skip_banner = yaml_bool(&conn, "skip_banner").unwrap_or(false);
            modal.reuse_session = yaml_bool(&conn, "reuse_session").unwrap_or(true);
            modal.remember_cwd = yaml_bool(&conn, "remember_cwd").unwrap_or(false);
            modal.scripts = yaml_scripts(&conn);
            modal.backspace = yaml_backspace(&conn);
            if let Some(algs) = conn.get("algorithms").and_then(YamlValue::as_mapping) {
                let mut selected = HashSet::new();
                for (_group, values) in algs {
                    if let Some(seq) = values.as_sequence() {
                        for value in seq {
                            if let Some(name) = value.as_str() {
                                selected.insert(name.to_string());
                            }
                        }
                    }
                }
                modal.checked_algs = selected;
            }
            if let Some(auth) = conn.get("auth") {
                modal.auth = ui_auth_from_str(yaml_str(auth, "method"));
                if let Some(key) = yaml_str(auth, "private_key") {
                    let key = key.trim();
                    if !key.is_empty() {
                        modal.private_keys.push(key.to_string());
                    }
                }
                if let Some(seq) = auth.get("private_keys").and_then(YamlValue::as_sequence) {
                    for item in seq {
                        if let Some(key) = item.as_str() {
                            let key = key.trim();
                            if !key.is_empty() && !modal.private_keys.iter().any(|k| k == key) {
                                modal.private_keys.push(key.to_string());
                            }
                        }
                    }
                }
                modal.password_secret = yaml_str(auth, "password_secret").unwrap_or("").to_string();
                modal.passphrase_secret =
                    yaml_str(auth, "passphrase_secret").unwrap_or("").to_string();
            }
            if let Some(seq) = conn.get("jump_hosts").and_then(YamlValue::as_sequence) {
                if let Some(id) = seq.first().and_then(|v| yaml_str(v, "id")) {
                    modal.jump_host_id = id.to_string();
                }
            }
            modal.connection_mode = if !modal.proxy_command.trim().is_empty() {
                UiConnMode::ProxyCommand
            } else if !modal.jump_host_id.trim().is_empty() {
                UiConnMode::JumpHost
            } else if !modal.socks_host.trim().is_empty() {
                UiConnMode::Socks
            } else if !modal.http_host.trim().is_empty() {
                UiConnMode::Http
            } else {
                UiConnMode::Direct
            };
            if let Some(forwards) = conn.get("forwards") {
                for (key, kind) in [("local", UiForwardType::Local), ("remote", UiForwardType::Remote)]
                {
                    if let Some(seq) = forwards.get(key).and_then(YamlValue::as_sequence) {
                        for fwd in seq {
                            let bind = yaml_str(fwd, "bind").unwrap_or("");
                            let dest = yaml_str(fwd, "destination").unwrap_or("");
                            let (h, p) = split_host_port(bind);
                            let (th, tp) = split_host_port(dest);
                            modal.forwards.push(UiForward {
                                kind,
                                host: h,
                                port: p,
                                target_host: th,
                                target_port: tp,
                                description: yaml_str(fwd, "description").unwrap_or("").to_string(),
                            });
                        }
                    }
                }
                if let Some(seq) = forwards.get("dynamic").and_then(YamlValue::as_sequence) {
                    for fwd in seq {
                        let bind = yaml_str(fwd, "bind").unwrap_or("");
                        let (h, p) = split_host_port(bind);
                        modal.forwards.push(UiForward {
                            kind: UiForwardType::Dynamic,
                            host: h,
                            port: p,
                            target_host: String::new(),
                            target_port: String::new(),
                            description: yaml_str(fwd, "description").unwrap_or("").to_string(),
                        });
                    }
                }
            }
            if let Some(keepalive) = conn.get("keepalive") {
                modal.keepalive_interval = yaml_u64(keepalive, "interval_seconds")
                    .map(|v| (v * 1000).to_string())
                    .unwrap_or_default();
                modal.keepalive_count = yaml_u64(keepalive, "count")
                    .map(|v| v.to_string())
                    .unwrap_or_default();
            }
            modal.ready_timeout = yaml_u64(&conn, "connect_timeout_seconds")
                .map(|v| (v * 1000).to_string())
                .unwrap_or_default();
        }
        UiKind::Serial => {
            modal.device = yaml_str(&conn, "device").unwrap_or("").to_string();
            modal.baud = yaml_u64(&conn, "baud_rate")
                .map(|v| v.to_string())
                .unwrap_or_default();
            modal.data_bits = yaml_u64(&conn, "data_bits")
                .map(|v| v.to_string())
                .unwrap_or_default();
            modal.stop_bits = yaml_str(&conn, "stop_bits").unwrap_or("").to_string();
            modal.parity = yaml_str(&conn, "parity")
                .map(ui_parity_from_str)
                .unwrap_or(UiParity::None);
            let flow = yaml_str(&conn, "flow_control").unwrap_or("none");
            let (rtscts, xon) = ui_flow_toggles(flow);
            modal.rtscts = rtscts;
            modal.xon = xon;
            modal.flow_control = flow.to_string();
            modal.slow_feed = yaml_bool(&conn, "slow_send").unwrap_or(false);
            modal.xoff = yaml_bool(&conn, "xoff").unwrap_or(false);
            modal.xany = yaml_bool(&conn, "xany").unwrap_or(false);
            let (input_mode, input_newlines, output_mode, output_newlines) =
                yaml_stream_fields(&conn);
            modal.input_mode = input_mode;
            modal.input_newlines = input_newlines;
            modal.output_mode = output_mode;
            modal.output_newlines = output_newlines;
            modal.scripts = yaml_scripts(&conn);
            modal.backspace = yaml_backspace(&conn);
        }
        UiKind::Local => {
            if let Some(shell) = conn.get("shell") {
                let preset = yaml_str(shell, "preset").unwrap_or("").to_string();
                let program = yaml_str(shell, "program").unwrap_or("").to_string();
                let args: Vec<String> = shell
                    .get("args")
                    .and_then(YamlValue::as_sequence)
                    .map(|seq| {
                        seq.iter()
                            .filter_map(YamlValue::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if program.trim().is_empty() && !preset.trim().is_empty() {
                    // Keep the shell preset (and its args) untouched unless the
                    // user enters an explicit command override.
                    modal.local_preset = preset;
                    modal.local_command.clear();
                    modal.local_program.clear();
                    modal.local_args = args;
                } else {
                    modal.local_preset.clear();
                    modal.local_command = join_command_line(&program, &args);
                    modal.local_program = program;
                    modal.local_args = args;
                }
            }
            modal.cwd = yaml_str(&conn, "cwd").unwrap_or("").to_string();
            modal.env = yaml_env_rows(conn.get("env").unwrap_or(&YamlValue::Null));
            modal.run_as_admin = yaml_bool(&conn, "run_as_administrator").unwrap_or(false);
        }
        UiKind::Telnet => {
            modal.host = yaml_str(&conn, "host").unwrap_or("").to_string();
            modal.port = yaml_u64(&conn, "port").map(|v| v.to_string()).unwrap_or_default();
            let (input_mode, input_newlines, output_mode, output_newlines) =
                yaml_stream_fields(&conn);
            modal.input_mode = if conn.get("input_mode").is_some() {
                input_mode
            } else {
                UiInputMode::LocalEcho
            };
            modal.input_newlines = input_newlines;
            modal.output_mode = output_mode;
            modal.output_newlines = if conn.get("output_newlines").is_some() {
                output_newlines
            } else {
                UiNewline::Crlf
            };
            modal.scripts = yaml_scripts(&conn);
            modal.backspace = yaml_backspace(&conn);
        }
        UiKind::Wsl => {
            modal.wsl_distro = yaml_str(&conn, "distro").unwrap_or("").to_string();
            modal.wsl_user = yaml_str(&conn, "username").unwrap_or("").to_string();
            modal.wsl_shell = yaml_str(&conn, "shell.preset").unwrap_or("auto").to_string();
            if let Some(shell) = conn.get("shell") {
                modal.wsl_shell = yaml_str(shell, "preset").unwrap_or("auto").to_string();
                modal.wsl_program = yaml_str(shell, "program").unwrap_or("").to_string();
                modal.wsl_args = shell
                    .get("args")
                    .and_then(YamlValue::as_sequence)
                    .map(|seq| {
                        let args: Vec<String> = seq
                            .iter()
                            .filter_map(YamlValue::as_str)
                            .map(str::to_string)
                            .collect();
                        join_command_line("", &args)
                    })
                    .unwrap_or_default();
            }
            modal.cwd = yaml_str(&conn, "cwd").unwrap_or("").to_string();
            modal.env = yaml_env_rows(conn.get("env").unwrap_or(&YamlValue::Null));
        }
    }
    if !modal.password_secret.trim().is_empty() {
        modal.has_saved_password = secret_is_configured(&modal.password_secret);
    }
    modal
}

fn deep_merge_yaml(base: &mut YamlValue, overlay: &YamlValue) {
    match (&mut *base, overlay) {
        (YamlValue::Mapping(base_map), YamlValue::Mapping(overlay_map)) => {
            for (k, v) in overlay_map {
                match base_map.get_mut(k) {
                    Some(existing) if existing.is_mapping() && v.is_mapping() => {
                        deep_merge_yaml(existing, v);
                    }
                    _ => {
                        base_map.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        _ => *base = overlay.clone(),
    }
}

impl GuiApp {
    pub(super) fn ui_global_yaml(&self) -> String {
        self.settings_ui
            .desired_content
            .clone()
            .or_else(|| self.global_doc.as_ref().map(|d| d.content.clone()))
            .unwrap_or_default()
    }

    fn ui_global_profiles_ui(&self) -> crate::profile_parse::GlobalProfilesUi {
        parse_global_profiles_ui(&self.ui_global_yaml())
    }

    fn ui_groups_map(&self) -> BTreeMap<String, UiGroupDef> {
        let Ok(value) = serde_yaml::from_str::<YamlValue>(&self.ui_global_yaml()) else {
            return BTreeMap::new();
        };
        let Some(groups) = value
            .get("profiles")
            .and_then(|p| p.get("groups"))
            .and_then(YamlValue::as_mapping)
        else {
            return BTreeMap::new();
        };
        let mut out = BTreeMap::new();
        for (key, group) in groups {
            let Some(id) = key.as_str() else { continue };
            let name = yaml_str(group, "name").unwrap_or("").to_string();
            if name.trim().is_empty() {
                continue;
            }
            out.insert(
                id.to_string(),
                UiGroupDef {
                    id: id.to_string(),
                    name,
                    parent: yaml_str(group, "parent").unwrap_or("").to_string(),
                    icon: yaml_str(group, "icon")
                        .unwrap_or("far fa-folder")
                        .to_string(),
                    color: yaml_str(group, "color").unwrap_or("").to_string(),
                },
            );
        }
        out
    }

    /// Resolve a user group id to its full display path ("Parent / Child").
    pub(super) fn profile_group_path(&self, group_id: &str) -> Option<String> {
        let groups = self.ui_groups_map();
        let mut parts: Vec<String> = Vec::new();
        let mut current = group_id.trim().to_string();
        let mut seen: HashSet<String> = HashSet::new();
        while !current.is_empty() && seen.insert(current.clone()) {
            let group = groups.get(&current)?;
            let name = group.name.trim();
            if !name.is_empty() {
                parts.push(name.to_string());
            }
            current = group.parent.trim().to_string();
        }
        if parts.is_empty() {
            None
        } else {
            parts.reverse();
            Some(parts.join(" / "))
        }
    }

    fn ui_group_has_cycle(&self, groups: &BTreeMap<String, UiGroupDef>, id: &str, parent: &str) -> bool {
        let mut current = parent.to_string();
        let mut seen = HashSet::new();
        while !current.is_empty() {
            if current == id {
                return true;
            }
            if !seen.insert(current.clone()) {
                return true;
            }
            current = groups
                .get(&current)
                .map(|g| g.parent.clone())
                .unwrap_or_default();
        }
        false
    }

    pub(super) fn ui_patch_global(&mut self, cx: &mut Context<Self>, patches: Vec<FieldPatch>, immediate: bool) {
        if patches.is_empty() {
            return;
        }
        self.settings_apply_patch(cx, immediate, |base| patch_yaml_fields(base, &patches));
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    fn ui_defaults_value(&self, target: &DefaultsTarget, kind: UiKind) -> YamlValue {
        let Ok(value) = serde_yaml::from_str::<YamlValue>(&self.ui_global_yaml()) else {
            return YamlValue::Null;
        };
        let kind_key = kind.id();
        let defaults = match target {
            DefaultsTarget::Global => value.get("profiles").and_then(|p| p.get("defaults")),
            DefaultsTarget::Group(id) => value
                .get("profiles")
                .and_then(|p| p.get("groups"))
                .and_then(|g| g.get(id))
                .and_then(|g| g.get("defaults")),
        };
        defaults
            .and_then(|d| d.get(kind_key))
            .cloned()
            .unwrap_or(YamlValue::Null)
    }

    fn ui_open_defaults_modal(&mut self, kind: UiKind, target: DefaultsTarget, cx: &mut Context<Self>) {
        let defaults = self.ui_defaults_value(&target, kind);
        let mut root = serde_yaml::Mapping::new();
        root.insert("schema_version".into(), YamlValue::Number(1.into()));
        root.insert("id".into(), YamlValue::String("defaults".into()));
        root.insert("kind".into(), YamlValue::String("terminal".into()));
        let mut conn = serde_yaml::Mapping::new();
        conn.insert("type".into(), YamlValue::String(kind.id().into()));
        if let Some(map) = defaults.as_mapping() {
            for (k, v) in map {
                if k.as_str() == Some("connection") {
                    if let Some(c) = v.as_mapping() {
                        for (ck, cv) in c {
                            if ck.as_str() != Some("type") {
                                conn.insert(ck.clone(), cv.clone());
                            }
                        }
                    }
                } else {
                    root.insert(k.clone(), v.clone());
                }
            }
        }
        root.insert("connection".into(), YamlValue::Mapping(conn));
        let yaml = serde_yaml::to_string(&YamlValue::Mapping(root)).unwrap_or_default();
        let mut modal = modal_from_yaml(kind, &yaml, true, "", 0);
        modal.defaults_mode = true;
        modal.defaults_from_group = matches!(target, DefaultsTarget::Group(_));
        modal.defaults_target = target;
        modal.name.clear();
        modal.group.clear();
        modal.icon.clear();
        modal.color.clear();
        modal.error = None;
        modal.busy = false;
        self.connections_ui.modal = Some(modal);
        self.connections_ui.dropdown = None;
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    /// Open the "New config" modal from a built-in template row (Configs page
    /// or profile selector). Host stays empty so the user must fill it in;
    /// conventional ports stay pre-selected (22/23/1234).
    pub(super) fn open_builtin_template_by_id(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(template) = builtin_template_by_id(id) else {
            return;
        };
        self.open_section(super::settings::SettingsPage::Connections, window, cx);
        self.connections_ui.page_tab = UiPageTab::Configs;
        self.connections_ui.filter.clear();
        self.connections_ui.picker_open = false;
        self.connections_ui.new_menu_open = false;
        self.ui_open_template_opts(template.kind, Some(template), cx);
    }

    /// Backwards-compatible entry for the built-in Telnet template row.
    pub(super) fn open_builtin_telnet_template(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_builtin_template_by_id(BUILTIN_TELNET_TEMPLATE_ID, window, cx);
    }

    fn ui_open_template(&mut self, kind: UiKind, cx: &mut Context<Self>) {
        self.ui_open_template_opts(kind, None, cx);
    }

    fn ui_open_template_opts(
        &mut self,
        kind: UiKind,
        template: Option<&'static BuiltinTemplate>,
        cx: &mut Context<Self>,
    ) {
        let template_str = crate::profile_templates::new_connection_template(
            "new-config",
            ui_kind_to_connection(kind).as_str(),
        );
        let mut modal = modal_from_yaml(kind, &template_str, true, "", 0);
        modal.name.clear();
        modal.original_content.clear();
        modal.connection_mode = UiConnMode::Direct;
        // The bundled templates carry commented sample values; start a new
        // config modal with empty endpoints so placeholders guide the user.
        match kind {
            UiKind::Ssh => {
                modal.host.clear();
                modal.username = "root".to_string();
                modal.port = "22".to_string();
                modal.auth = UiAuth::Auto;
            }
            UiKind::Serial => {
                modal.device.clear();
            }
            UiKind::Telnet => {
                modal.host.clear();
                let raw = template.is_some_and(|t| t.raw_socket);
                modal.port = template
                    .and_then(|t| t.port)
                    .unwrap_or("23")
                    .to_string();
                modal.input_mode = if raw {
                    UiInputMode::LocalEcho
                } else {
                    UiInputMode::Readline
                };
                modal.output_mode = UiOutputMode::Normal;
                modal.output_newlines = UiNewline::Crlf;
            }
            UiKind::Wsl => {
                modal.wsl_distro.clear();
            }
            UiKind::Local => {}
        }
        if matches!(kind, UiKind::Ssh | UiKind::Serial | UiKind::Telnet) {
            modal.clear_terminal = matches!(kind, UiKind::Ssh);
        }
        self.connections_ui.modal = Some(modal);
        self.connections_ui.picker_open = false;
        self.connections_ui.new_menu_open = false;
        self.connections_ui.dropdown = None;
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    fn ui_open_group_modal(&mut self, group_id: Option<String>, cx: &mut Context<Self>) {
        let groups = self.ui_groups_map();
        let modal = match group_id {
            Some(id) => {
                let g = groups.get(&id);
                UiGroupModal {
                    editing_id: Some(id.clone()),
                    is_new: false,
                    name: g.map(|g| g.name.clone()).unwrap_or_default(),
                    parent: g.map(|g| g.parent.clone()).unwrap_or_default(),
                    icon: g
                        .map(|g| g.icon.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "far fa-folder".to_string()),
                    color: g
                        .map(|g| g.color.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "#000000".to_string()),
                }
            }
            None => {
                let base = format!("group-{}", groups.len() + 1);
                let mut id = base.clone();
                let mut n = 2;
                while groups.contains_key(&id) {
                    id = format!("{base}-{n}");
                    n += 1;
                }
                UiGroupModal {
                    editing_id: Some(id),
                    is_new: true,
                    name: String::new(),
                    parent: String::new(),
                    icon: "far fa-folder".to_string(),
                    color: "#000000".to_string(),
                }
            }
        };
        self.connections_ui.group_modal = Some(modal);
        self.connections_ui.delete_group = None;
        self.connections_ui.dropdown = None;
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    pub(super) fn on_connections_ui_edit_document(
        &mut self,
        id: String,
        doc: dotterm_protocol::ProfileDocument,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = crate::config_file_edit::ConnectionForm::detect_kind(&doc.content)
            .or_else(|| connection_kind_from_meta(self.profile_meta.get(&id)))
        else {
            self.notice_warning(t("connections.error.unsupported_kind"), cx);
            return;
        };
        let modal = modal_from_yaml(
            ui_kind_from_connection(kind),
            &doc.content,
            false,
            &id,
            doc.revision,
        );
        self.connections_ui.modal = Some(modal);
        self.connections_ui.dropdown = None;
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    pub(super) fn on_connections_ui_duplicate_document(
        &mut self,
        source_id: String,
        doc: dotterm_protocol::ProfileDocument,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = crate::config_file_edit::ConnectionForm::detect_kind(&doc.content)
            .or_else(|| connection_kind_from_meta(self.profile_meta.get(&source_id)))
        else {
            self.notice_warning(t("connections.error.unsupported_kind"), cx);
            return;
        };
        let summary = self.profile_summaries.iter().find(|p| p.id == source_id);
        let builtin = summary.is_some_and(|s| s.auto)
            || doc.path.starts_with("builtin://")
            || doc.path.starts_with("auto://")
            || self
                .profile_meta
                .get(&source_id)
                .and_then(|m| m.path.as_deref())
                .is_some_and(|p| p.starts_with("builtin://") || p.starts_with("auto://"));
        let mut modal = modal_from_yaml(
            ui_kind_from_connection(kind),
            &doc.content,
            true,
            "",
            0,
        );
        modal.original_content = doc.content.clone();
        modal.profile_id.clear();
        if !builtin {
            let base = if modal.name.trim().is_empty() {
                source_id.clone()
            } else {
                modal.name.clone()
            };
            modal.name = t_args("connections.copy_name", &[("name", base)]);
        }
        // Keep the source name for built-ins; templates keep their name too.
        if builtin && modal.name.trim().is_empty() {
            modal.name = self.profile_display_name(&source_id);
        }
        modal.is_new = true;
        self.connections_ui.modal = Some(modal);
        self.connections_ui.picker_open = false;
        self.connections_ui.new_menu_open = false;
        self.connections_ui.dropdown = None;
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    fn ui_open_edit_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        if !matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
            self.notice_error(t("connections.error.core_offline"), cx);
            return;
        }
        let rid = self.ipc.profile_read(id);
        self.track(
            rid,
            Pending::ConnectionsEditFetch {
                id: id.to_string(),
            },
        );
    }

    fn ui_open_duplicate_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        if !matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
            self.notice_error(t("connections.error.core_offline"), cx);
            return;
        }
        let rid = self.ipc.profile_read(id);
        self.track(
            rid,
            Pending::ConnectionsDuplicateFetch {
                source_id: id.to_string(),
            },
        );
    }

    fn ui_toggle_blacklist(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut ui = self.ui_global_profiles_ui();
        if let Some(pos) = ui.blacklist.iter().position(|x| x == id) {
            ui.blacklist.remove(pos);
        } else {
            ui.blacklist.push(id.to_string());
        }
        self.ui_patch_global(
            cx,
            vec![FieldPatch::list("profiles.blacklist", ui.blacklist)],
            true,
        );
        self.rebuild_picker_items();
    }

    fn ui_ask_delete_profile(&mut self, id: &str, name: String, cx: &mut Context<Self>) {
        self.connections_ui.delete_profile = Some(UiDeleteProfile {
            id: id.to_string(),
            name,
        });
        cx.notify();
    }

    fn ui_confirm_delete_profile(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = self.connections_ui.delete_profile.take() else {
            return;
        };
        if !matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
            self.connections_ui.delete_profile = Some(confirm);
            self.notice_error(t("connections.error.core_offline"), cx);
            return;
        }
        let rid = self.ipc.profile_delete(&confirm.id);
        self.track(rid, Pending::ConnectionsDelete { id: confirm.id });
        cx.notify();
    }

    fn ui_save_group_modal(&mut self, cx: &mut Context<Self>) {
        self.ui_collect_inputs_into_modal(cx);
        let Some(group) = self.connections_ui.group_modal.clone() else {
            return;
        };
        let Some(id) = group.editing_id.clone() else {
            return;
        };
        let Some(name) = Some(group.name.trim()).filter(|n| !n.is_empty()) else {
            if let Some(g) = self.connections_ui.group_modal.as_mut() {
                g.name = group.name;
            }
            self.notice_warning(t("connections.error.name_required"), cx);
            return;
        };
        let groups = self.ui_groups_map();
        if !group.parent.trim().is_empty() && self.ui_group_has_cycle(&groups, &id, group.parent.trim()) {
            self.notice_warning(t("connections.error.group_parent_cycle"), cx);
            return;
        }
        let icon = group.icon.trim();
        if !icon.is_empty() && !is_valid_group_icon_name(icon) {
            self.notice_warning(t("connections.error.icon_invalid"), cx);
            return;
        }
        let color = group.color.trim();
        if !color.is_empty() && !crate::config_file_edit::is_valid_hex_color(color) {
            self.notice_warning(t("connections.error.color_invalid"), cx);
            return;
        }
        let prefix = format!("profiles.groups.{id}");
        let mut patches = vec![FieldPatch::scalar(format!("{prefix}.name"), name)];
        if group.parent.trim().is_empty() {
            patches.push(FieldPatch::remove(format!("{prefix}.parent")));
        } else {
            patches.push(FieldPatch::scalar(format!("{prefix}.parent"), group.parent.trim()));
        }
        if icon.is_empty() {
            patches.push(FieldPatch::remove(format!("{prefix}.icon")));
        } else {
            patches.push(FieldPatch::scalar(format!("{prefix}.icon"), icon));
        }
        if color.is_empty() {
            patches.push(FieldPatch::remove(format!("{prefix}.color")));
        } else {
            patches.push(FieldPatch::scalar(format!("{prefix}.color"), color));
        }
        self.connections_ui.group_modal = None;
        self.connections_ui.dropdown = None;
        self.ui_patch_global(cx, patches, true);
    }

    fn ui_cancel_group_modal(&mut self, cx: &mut Context<Self>) {
        if self.connections_ui.group_modal.take().is_none() {
            return;
        }
        self.connections_ui.dropdown = None;
        cx.notify();
    }

    fn ui_confirm_delete_group(&mut self, move_profiles: bool, cx: &mut Context<Self>) {
        let Some(confirm) = self.connections_ui.delete_group.take() else {
            return;
        };
        let mut patches: Vec<FieldPatch> = if confirm.group_ids.is_empty() {
            vec![FieldPatch::remove(format!("profiles.groups.{}", confirm.id))]
        } else {
            confirm
                .group_ids
                .iter()
                .map(|gid| FieldPatch::remove(format!("profiles.groups.{gid}")))
                .collect()
        };
        let ui = self.ui_global_profiles_ui();
        if ui.blacklist.iter().any(|x| confirm.profile_ids.contains(x)) {
            let remaining: Vec<String> = ui
                .blacklist
                .iter()
                .filter(|x| !confirm.profile_ids.contains(x))
                .cloned()
                .collect();
            patches.push(FieldPatch::list("profiles.blacklist", remaining));
        }
        self.ui_patch_global(cx, patches, true);
        if matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
            for profile_id in confirm.profile_ids {
                if move_profiles {
                    let rid = self.ipc.profile_read(&profile_id);
                    self.track(rid, Pending::ConnectionsGroupMoveFetch { id: profile_id });
                } else {
                    let rid = self.ipc.profile_delete(&profile_id);
                    self.track(rid, Pending::ConnectionsDelete { id: profile_id });
                }
            }
        }
        self.connections_ui.group_modal = None;
        cx.notify();
    }

    fn ui_adjust_modal_inputs(&mut self) {
        self.connections_ui.sync_inputs = true;
    }
}

// ---------------------------------------------------------------------------
// Editable inputs (InputState bridge)
// ---------------------------------------------------------------------------

fn ui_modal_field_mut<'a>(modal: &'a mut UiModal, key: &str) -> Option<&'a mut String> {
    match key {
        "modal.name" => Some(&mut modal.name),
        "modal.icon" => Some(&mut modal.icon),
        "modal.color" => Some(&mut modal.color),
        "modal.host" => Some(&mut modal.host),
        "modal.port" => Some(&mut modal.port),
        "modal.username" => Some(&mut modal.username),
        "modal.proxy_command" => Some(&mut modal.proxy_command),
        "modal.socks_host" => Some(&mut modal.socks_host),
        "modal.socks_port" => Some(&mut modal.socks_port),
        "modal.http_host" => Some(&mut modal.http_host),
        "modal.http_port" => Some(&mut modal.http_port),
        "modal.term" => Some(&mut modal.term),
        "modal.keepalive_interval" => Some(&mut modal.keepalive_interval),
        "modal.keepalive_count" => Some(&mut modal.keepalive_count),
        "modal.ready_timeout" => Some(&mut modal.ready_timeout),
        "modal.device" => Some(&mut modal.device),
        "modal.baud" => Some(&mut modal.baud),
        "modal.data_bits" => Some(&mut modal.data_bits),
        "modal.stop_bits" => Some(&mut modal.stop_bits),
        "modal.local_command" => Some(&mut modal.local_command),
        "modal.local_program" => Some(&mut modal.local_program),
        "modal.cwd" => Some(&mut modal.cwd),
        "modal.wsl_distro" => Some(&mut modal.wsl_distro),
        "modal.wsl_user" => Some(&mut modal.wsl_user),
        "modal.wsl_program" => Some(&mut modal.wsl_program),
        "modal.wsl_args" => Some(&mut modal.wsl_args),
        _ => {
            if let Some(rest) = key.strip_prefix("modal.script.") {
                let (idx, field) = rest.split_once('.')?;
                let idx: usize = idx.parse().ok()?;
                let script = modal.scripts.get_mut(idx)?;
                return match field {
                    "expect" => Some(&mut script.expect),
                    "send" => Some(&mut script.send),
                    _ => None,
                };
            }
            if let Some(rest) = key.strip_prefix("modal.privkey.") {
                let idx: usize = rest.parse().ok()?;
                return modal.private_keys.get_mut(idx);
            }
            if let Some(rest) = key.strip_prefix("modal.forward.") {
                let (idx, field) = rest.split_once('.')?;
                let idx: usize = idx.parse().ok()?;
                let fwd = modal.forwards.get_mut(idx)?;
                return match field {
                    "host" => Some(&mut fwd.host),
                    "port" => Some(&mut fwd.port),
                    "target_host" => Some(&mut fwd.target_host),
                    "target_port" => Some(&mut fwd.target_port),
                    "description" => Some(&mut fwd.description),
                    _ => None,
                };
            }
            if let Some(field) = key.strip_prefix("modal.new_forward.") {
                return match field {
                    "host" => Some(&mut modal.new_forward.host),
                    "port" => Some(&mut modal.new_forward.port),
                    "target_host" => Some(&mut modal.new_forward.target_host),
                    "target_port" => Some(&mut modal.new_forward.target_port),
                    "description" => Some(&mut modal.new_forward.description),
                    _ => None,
                };
            }
            if let Some(rest) = key.strip_prefix("modal.local_arg.") {
                let idx: usize = rest.parse().ok()?;
                return modal.local_args.get_mut(idx);
            }
            if let Some(rest) = key.strip_prefix("modal.env.") {
                let (idx, field) = rest.split_once('.')?;
                let idx: usize = idx.parse().ok()?;
                let row = modal.env.get_mut(idx)?;
                return match field {
                    "key" => Some(&mut row.0),
                    "value" => Some(&mut row.1),
                    _ => None,
                };
            }
            None
        }
    }
}

impl GuiApp {
    fn ui_input_specs(&self) -> Vec<(String, String, String, bool)> {
        let mut out: Vec<(String, String, String, bool)> = Vec::new();
        out.push((
            "page.filter".into(),
            self.connections_ui.filter.clone(),
            t("connections_ui.filter"),
            false,
        ));
        let global = self.ui_global_profiles_ui();
        if self.connections_ui.page_tab == UiPageTab::Advanced {
            out.push((
                "advanced.show_recent".into(),
                global.show_recent.to_string(),
                "3".into(),
                false,
            ));
        }
        if self.connections_ui.picker_open {
            out.push((
                "picker.search".into(),
                self.connections_ui.picker_query.clone(),
                t("connections_ui.picker_placeholder"),
                false,
            ));
        }
        if let Some(modal) = &self.connections_ui.modal {
            if !modal.defaults_mode {
                out.push(("modal.name".into(), modal.name.clone(), String::new(), false));
                out.push(("modal.icon".into(), modal.icon.clone(), String::new(), false));
                out.push((
                    "modal.color".into(),
                    modal.color.clone(),
                    "#000000".into(),
                    false,
                ));
            }
            match modal.kind {
                UiKind::Ssh => {
                    out.push(("modal.host".into(), modal.host.clone(), String::new(), false));
                    out.push(("modal.port".into(), modal.port.clone(), "22".into(), false));
                    out.push((
                        "modal.proxy_command".into(),
                        modal.proxy_command.clone(),
                        String::new(),
                        false,
                    ));
                    out.push((
                        "modal.socks_host".into(),
                        modal.socks_host.clone(),
                        String::new(),
                        false,
                    ));
                    out.push((
                        "modal.socks_port".into(),
                        modal.socks_port.clone(),
                        "5000".into(),
                        false,
                    ));
                    out.push((
                        "modal.http_host".into(),
                        modal.http_host.clone(),
                        String::new(),
                        false,
                    ));
                    out.push((
                        "modal.http_port".into(),
                        modal.http_port.clone(),
                        "5000".into(),
                        false,
                    ));
                    out.push((
                        "modal.username".into(),
                        modal.username.clone(),
                        t("connections_ui.ssh_options.username_placeholder"),
                        false,
                    ));
                    if matches!(modal.auth, UiAuth::Auto | UiAuth::Password) {
                        if modal.password_editor_open {
                            out.push((
                                "modal.password".into(),
                                String::new(),
                                t("connection.password_placeholder"),
                                true,
                            ));
                        }
                    }
                    if matches!(modal.auth, UiAuth::Auto | UiAuth::Key) {
                        for (idx, key) in modal.private_keys.iter().enumerate() {
                            out.push((
                                format!("modal.privkey.{idx}"),
                                key.clone(),
                                "~/.ssh/id_ed25519".into(),
                                false,
                            ));
                        }
                    }
                    if modal.current_tab() == UiModalTab::Ports {
                        for (idx, fwd) in modal.forwards.iter().enumerate() {
                            for (field, value, placeholder) in [
                                ("host", &fwd.host, "127.0.0.1"),
                                ("port", &fwd.port, "8000"),
                                ("target_host", &fwd.target_host, "127.0.0.1"),
                                ("target_port", &fwd.target_port, "80"),
                                ("description", &fwd.description, "Description"),
                            ] {
                                out.push((
                                    format!("modal.forward.{idx}.{field}"),
                                    value.clone(),
                                    placeholder.into(),
                                    false,
                                ));
                            }
                        }
                        for (field, value, placeholder) in [
                            ("host", &modal.new_forward.host, "127.0.0.1"),
                            ("port", &modal.new_forward.port, "8000"),
                            ("target_host", &modal.new_forward.target_host, "127.0.0.1"),
                            ("target_port", &modal.new_forward.target_port, "80"),
                            (
                                "description",
                                &modal.new_forward.description,
                                "Description",
                            ),
                        ] {
                            out.push((
                                format!("modal.new_forward.{field}"),
                                value.clone(),
                                placeholder.into(),
                                false,
                            ));
                        }
                    }
                    if modal.current_tab() == UiModalTab::Advanced {
                        out.push((
                            "modal.term".into(),
                            modal.term.clone(),
                            "xterm-256color".into(),
                            false,
                        ));
                        out.push((
                            "modal.keepalive_interval".into(),
                            modal.keepalive_interval.clone(),
                            "0".into(),
                            false,
                        ));
                        out.push((
                            "modal.keepalive_count".into(),
                            modal.keepalive_count.clone(),
                            "3".into(),
                            false,
                        ));
                        out.push((
                            "modal.ready_timeout".into(),
                            modal.ready_timeout.clone(),
                            "20000".into(),
                            false,
                        ));
                    }
                }
                UiKind::Serial => {
                    out.push((
                        "modal.device".into(),
                        modal.device.clone(),
                        "COM3".into(),
                        false,
                    ));
                    out.push((
                        "modal.baud".into(),
                        modal.baud.clone(),
                        "115200".into(),
                        false,
                    ));
                    if modal.current_tab() == UiModalTab::Advanced {
                        out.push((
                            "modal.data_bits".into(),
                            modal.data_bits.clone(),
                            "8".into(),
                            false,
                        ));
                        out.push((
                            "modal.stop_bits".into(),
                            modal.stop_bits.clone(),
                            "1".into(),
                            false,
                        ));
                    }
                }
                UiKind::Local => {
                    if modal.local_argv_mode {
                        out.push((
                            "modal.local_program".into(),
                            modal.local_program.clone(),
                            String::new(),
                            false,
                        ));
                        for (idx, arg) in modal.local_args.iter().enumerate() {
                            out.push((
                                format!("modal.local_arg.{idx}"),
                                arg.clone(),
                                String::new(),
                                false,
                            ));
                        }
                    } else {
                        out.push((
                            "modal.local_command".into(),
                            modal.local_command.clone(),
                            String::new(),
                            false,
                        ));
                    }
                    out.push((
                        "modal.cwd".into(),
                        modal.cwd.clone(),
                        t("connections_ui.local.cwd_placeholder"),
                        false,
                    ));
                    for (idx, (key, value)) in modal.env.iter().enumerate() {
                        out.push((
                            format!("modal.env.{idx}.key"),
                            key.clone(),
                            t("connections_ui.local.var_name"),
                            false,
                        ));
                        out.push((
                            format!("modal.env.{idx}.value"),
                            value.clone(),
                            t("connections_ui.local.var_value"),
                            false,
                        ));
                    }
                }
                UiKind::Telnet => {
                    out.push(("modal.host".into(), modal.host.clone(), String::new(), false));
                    out.push(("modal.port".into(), modal.port.clone(), "23".into(), false));
                }
                UiKind::Wsl => {
                    out.push((
                        "modal.wsl_distro".into(),
                        modal.wsl_distro.clone(),
                        "Ubuntu-24.04".into(),
                        false,
                    ));
                    out.push((
                        "modal.wsl_user".into(),
                        modal.wsl_user.clone(),
                        String::new(),
                        false,
                    ));
                    out.push((
                        "modal.wsl_program".into(),
                        modal.wsl_program.clone(),
                        "/bin/bash".into(),
                        false,
                    ));
                    out.push((
                        "modal.wsl_args".into(),
                        modal.wsl_args.clone(),
                        String::new(),
                        false,
                    ));
                    out.push((
                        "modal.cwd".into(),
                        modal.cwd.clone(),
                        t("connections_ui.wsl.cwd_placeholder"),
                        false,
                    ));
                    for (idx, (key, value)) in modal.env.iter().enumerate() {
                        out.push((
                            format!("modal.env.{idx}.key"),
                            key.clone(),
                            t("connections_ui.local.var_name"),
                            false,
                        ));
                        out.push((
                            format!("modal.env.{idx}.value"),
                            value.clone(),
                            t("connections_ui.local.var_value"),
                            false,
                        ));
                    }
                }
            }
            if modal.current_tab() == UiModalTab::LoginScripts {
                for (idx, script) in modal.scripts.iter().enumerate() {
                    out.push((
                        format!("modal.script.{idx}.expect"),
                        script.expect.clone(),
                        t("connections_ui.scripts.expect"),
                        false,
                    ));
                    out.push((
                        format!("modal.script.{idx}.send"),
                        script.send.clone(),
                        t("connections_ui.scripts.send"),
                        false,
                    ));
                }
            }
        }
        if let Some(group) = &self.connections_ui.group_modal {
            out.push((
                "group.name".into(),
                group.name.clone(),
                String::new(),
                false,
            ));
            out.push((
                "group.icon".into(),
                group.icon.clone(),
                "far fa-folder".into(),
                false,
            ));
            out.push((
                "group.color".into(),
                group.color.clone(),
                "#000000".into(),
                false,
            ));
        }
        out
    }

    fn ui_inputs_prepare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_ui.open || self.settings_ui.page != super::settings::SettingsPage::Connections {
            return;
        }
        let specs = self.ui_input_specs();
        let mut new_keys: Vec<String> = Vec::new();
        for (key, _value, placeholder, masked) in &specs {
            if !self.connections_ui.inputs.contains_key(key) {
                let placeholder = placeholder.clone();
                let masked = *masked;
                let entity = cx.new(|cx| {
                    let mut state = InputState::new(window, cx).placeholder(placeholder);
                    if masked {
                        state = state.masked(true);
                    }
                    state
                });
                let key_clone = key.clone();
                let sub = cx.subscribe_in(&entity, window, move |this, input, event, _window, cx| {
                    if matches!(event, BaseInputEvent::Change)
                        && !this.connections_ui.syncing_inputs
                    {
                        let value = input.read(cx).value().to_string();
                        this.on_ui_input_change(&key_clone, value, cx);
                    }
                });
                self.connections_ui.input_subs.push(sub);
                self.connections_ui.inputs.insert(key.clone(), entity);
                new_keys.push(key.clone());
            }
        }
        let sync_all = self.connections_ui.sync_inputs;
        self.connections_ui.sync_inputs = false;
        self.connections_ui.syncing_inputs = true;
        for (key, value, _placeholder, _masked) in specs {
            let should = sync_all || new_keys.iter().any(|k| k == &key);
            if !should {
                continue;
            }
            if let Some(entity) = self.connections_ui.inputs.get(&key) {
                if entity.read(cx).value() != value {
                    entity.update(cx, |state, cx| state.set_value(value, window, cx));
                }
            }
        }
        let global_content = self.ui_global_yaml();
        if let Some(doc) = &self.global_doc {
            if self.connections_ui.global_synced_rev != Some(doc.revision) {
                self.connections_ui.global_synced_rev = Some(doc.revision);
                let show_recent =
                    parse_global_profiles_ui(&global_content).show_recent.to_string();
                if let Some(entity) = self.connections_ui.inputs.get("advanced.show_recent") {
                    if entity.read(cx).value() != show_recent {
                        entity.update(cx, |state, cx| state.set_value(show_recent, window, cx));
                    }
                }
            }
        }
        self.connections_ui.syncing_inputs = false;
    }

    fn on_ui_input_change(&mut self, key: &str, value: String, cx: &mut Context<Self>) {
        match key {
            "page.filter" => {
                self.connections_ui.filter = value;
            }
            "picker.search" => {
                self.connections_ui.picker_query = value;
                self.connections_ui.picker_selected = 0;
            }
            "advanced.show_recent" => {
                if let Ok(n) = value.trim().parse::<u32>() {
                    self.connections_ui.advanced_recent_error = None;
                    self.settings_apply_patch(cx, false, |base| {
                        patch_yaml_fields(
                            base,
                            &[FieldPatch::number("profiles.show_recent", n.to_string())],
                        )
                    });
                } else {
                    self.connections_ui.advanced_recent_error =
                        Some(t("connections.error.show_recent_invalid"));
                }
            }
            "modal.password" => {}
            k if k.starts_with("modal.") => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    if let Some(field) = ui_modal_field_mut(modal, k) {
                        *field = value;
                        modal.error = None;
                    }
                }
            }
            k if k.starts_with("group.") => {
                if let Some(group) = self.connections_ui.group_modal.as_mut() {
                    match k {
                        "group.name" => group.name = value,
                        "group.icon" => group.icon = value,
                        "group.color" => group.color = value,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn ui_input(&self, key: &str) -> Option<Entity<InputState>> {
        self.connections_ui.inputs.get(key).cloned()
    }

    fn ui_text_input(
        &self,
        p: &Palette,
        key: &str,
        height: f32,
        mono: bool,
    ) -> AnyElement {
        input_box_styled(
            p,
            self.ui_input(key),
            InputBoxStyle {
                id: Some(SharedString::from(format!("cu-input:{key}"))),
                height,
                mono,
                ..Default::default()
            },
        )
    }

    fn ui_collect_inputs_into_modal(&mut self, cx: &Context<Self>) {
        let active_keys: HashSet<String> = self
            .ui_input_specs()
            .into_iter()
            .map(|(key, _, _, _)| key)
            .filter(|k| k.starts_with("modal.") || k.starts_with("group."))
            .collect();
        let keys: Vec<String> = self
            .connections_ui
            .inputs
            .keys()
            .filter(|k| active_keys.contains(*k))
            .cloned()
            .collect();
        for key in keys {
            let Some(entity) = self.connections_ui.inputs.get(&key) else {
                continue;
            };
            let value = entity.read(cx).value().to_string();
            if let Some(modal) = self.connections_ui.modal.as_mut() {
                if let Some(field) = ui_modal_field_mut(modal, &key) {
                    *field = value.clone();
                }
            }
            if let Some(group) = self.connections_ui.group_modal.as_mut() {
                match key.as_str() {
                    "group.name" => group.name = value.clone(),
                    "group.icon" => group.icon = value.clone(),
                    "group.color" => group.color = value.clone(),
                    _ => {}
                }
            }
        }
    }

    fn ui_suggest_modal_name(&self, modal: &UiModal) -> String {
        match modal.kind {
            UiKind::Ssh => {
                let host = modal.host.trim();
                if host.is_empty() {
                    return "SSH".into();
                }
                let user = modal.username.trim();
                let port = modal.port.trim();
                match (user.is_empty(), port.is_empty(), port == "22") {
                    (false, false, false) => format!("{user}@{host}:{port}"),
                    (false, _, _) => format!("{user}@{host}"),
                    (true, false, false) => format!("{host}:{port}"),
                    _ => host.to_string(),
                }
            }
            UiKind::Serial => {
                let device = modal.device.trim();
                if device.is_empty() {
                    "Serial".into()
                } else {
                    device.to_string()
                }
            }
            UiKind::Telnet => {
                let host = modal.host.trim();
                if host.is_empty() {
                    "Telnet".into()
                } else {
                    host.to_string()
                }
            }
            UiKind::Wsl => {
                let distro = modal.wsl_distro.trim();
                if distro.is_empty() {
                    "WSL".into()
                } else {
                    format!("WSL / {distro}")
                }
            }
            UiKind::Local => {
                let program = if modal.local_argv_mode {
                    modal.local_program.trim()
                } else {
                    modal.local_command.split_whitespace().next().unwrap_or("")
                };
                if program.is_empty() {
                    "Local".into()
                } else {
                    program.to_string()
                }
            }
        }
    }

    fn ui_modal_endpoint_hint(&self, modal: &UiModal) -> String {
        match modal.kind {
            UiKind::Ssh | UiKind::Telnet => modal.host.clone(),
            UiKind::Serial => modal.device.clone(),
            UiKind::Wsl => modal.wsl_distro.clone(),
            UiKind::Local => {
                if modal.local_argv_mode {
                    modal.local_program.clone()
                } else {
                    modal.local_command.clone()
                }
            }
        }
    }

    fn ui_modal_patches(
        &self,
        modal: &UiModal,
    ) -> Result<Vec<FieldPatch>, String> {
        let connection_kind = ui_kind_to_connection(modal.kind);
        let prefix = if modal.defaults_mode {
            match &modal.defaults_target {
                DefaultsTarget::Global => format!("profiles.defaults.{}", modal.kind.id()),
                DefaultsTarget::Group(id) => {
                    format!("profiles.groups.{id}.defaults.{}", modal.kind.id())
                }
            }
        } else {
            String::new()
        };
        let path = |p: &str| -> String {
            if prefix.is_empty() {
                p.to_string()
            } else {
                format!("{prefix}.{p}")
            }
        };
        let push_scalar = |out: &mut Vec<FieldPatch>, field: &str, value: &str| {
            let field = path(field);
            if value.trim().is_empty() {
                out.push(FieldPatch::remove(field));
            } else {
                out.push(FieldPatch::scalar(field, value.trim()));
            }
        };
        let push_number = |out: &mut Vec<FieldPatch>, field: &str, value: &str| {
            let field = path(field);
            if value.trim().is_empty() {
                out.push(FieldPatch::remove(field));
            } else {
                out.push(FieldPatch::number(field, value.trim()));
            }
        };
        let mut out = Vec::new();
        let push_stream_fields = |out: &mut Vec<FieldPatch>, modal: &UiModal| {
            for (field, value) in [
                ("connection.input_mode", ui_input_mode_str(modal.input_mode)),
                (
                    "connection.input_newlines",
                    ui_newline_str(modal.input_newlines),
                ),
                (
                    "connection.output_mode",
                    ui_output_mode_str(modal.output_mode),
                ),
                (
                    "connection.output_newlines",
                    ui_newline_str(modal.output_newlines),
                ),
            ] {
                match value {
                    Some(value) => out.push(FieldPatch::scalar(path(field), value)),
                    None => out.push(FieldPatch::remove(path(field))),
                }
            }
        };
        if !modal.defaults_mode {
            if modal.name.trim().is_empty() {
                return Err(t("connections.error.name_required"));
            }
            out.push(FieldPatch::scalar("name", modal.name.trim()));
            if modal.group.trim().is_empty() {
                out.push(FieldPatch::remove("group"));
            } else {
                out.push(FieldPatch::scalar("group", modal.group.trim()));
            }
            if modal.icon.trim().is_empty() {
                out.push(FieldPatch::remove("icon"));
            } else if !crate::config_file_edit::is_valid_icon_name(modal.icon.trim()) {
                return Err(t("connections.error.icon_invalid"));
            } else {
                out.push(FieldPatch::scalar("icon", modal.icon.trim()));
            }
            if modal.color.trim().is_empty() {
                out.push(FieldPatch::remove("color"));
            } else if !crate::config_file_edit::is_valid_hex_color(modal.color.trim()) {
                return Err(t("connections.error.color_invalid"));
            } else {
                out.push(FieldPatch::scalar("color", modal.color.trim()));
            }
            out.push(FieldPatch::bool(
                "disable_dynamic_title",
                modal.disable_dynamic_title,
            ));
            out.push(FieldPatch::scalar(
                "behavior_on_session_end",
                ui_session_end_str(modal.session_end),
            ));
            if modal.connectable {
                out.push(FieldPatch::bool(
                    "clear_service_messages_on_connect",
                    modal.clear_terminal,
                ));
            }
        }
        if modal.theme.trim().is_empty() {
            out.push(FieldPatch::remove(path("appearance.theme")));
        } else {
            if !modal.defaults_mode && self.theme_registry.get(modal.theme.trim()).is_none() {
                return Err(t("connections.error.theme_invalid"));
            }
            out.push(FieldPatch::scalar(
                path("appearance.theme"),
                modal.theme.trim(),
            ));
        }
        match modal.kind {
            UiKind::Ssh => {
                let mode = modal.connection_mode;
                let host = modal.host.trim();
                if mode == UiConnMode::ProxyCommand {
                    let proxy = modal.proxy_command.trim();
                    if proxy.is_empty() && !modal.defaults_mode {
                        return Err(t("connections.error.proxy_command_required"));
                    }
                    push_scalar(&mut out, "connection.proxy_command", proxy);
                } else {
                    if host.is_empty() && !modal.defaults_mode {
                        return Err(t("connections.error.host_required"));
                    }
                    push_scalar(&mut out, "connection.host", host);
                    if !modal.port.trim().is_empty() {
                        let port: u16 = modal
                            .port
                            .trim()
                            .parse()
                            .ok()
                            .filter(|p| *p > 0)
                            .ok_or_else(|| t("connections.error.port_invalid"))?;
                        push_number(&mut out, "connection.port", &port.to_string());
                    } else {
                        push_number(&mut out, "connection.port", "");
                    }
                    out.push(FieldPatch::remove(path("connection.proxy_command")));
                }
                if mode == UiConnMode::Socks {
                    let proxy_host = modal.socks_host.trim();
                    if proxy_host.is_empty() && !modal.defaults_mode {
                        return Err(t("connections.error.proxy_host_required"));
                    }
                    push_scalar(&mut out, "connection.socks_proxy_host", proxy_host);
                    let raw_port = if modal.socks_port.trim().is_empty() {
                        "5000"
                    } else {
                        modal.socks_port.trim()
                    };
                    let port: u16 = raw_port
                        .parse()
                        .ok()
                        .filter(|p| *p > 0)
                        .ok_or_else(|| t("connections.error.proxy_port_invalid"))?;
                    out.push(FieldPatch::number(
                        path("connection.socks_proxy_port"),
                        port.to_string(),
                    ));
                } else {
                    out.push(FieldPatch::remove(path("connection.socks_proxy_host")));
                    out.push(FieldPatch::remove(path("connection.socks_proxy_port")));
                }
                if mode == UiConnMode::Http {
                    let proxy_host = modal.http_host.trim();
                    if proxy_host.is_empty() && !modal.defaults_mode {
                        return Err(t("connections.error.proxy_host_required"));
                    }
                    push_scalar(&mut out, "connection.http_proxy_host", proxy_host);
                    let raw_port = if modal.http_port.trim().is_empty() {
                        "5000"
                    } else {
                        modal.http_port.trim()
                    };
                    let port: u16 = raw_port
                        .parse()
                        .ok()
                        .filter(|p| *p > 0)
                        .ok_or_else(|| t("connections.error.proxy_port_invalid"))?;
                    out.push(FieldPatch::number(
                        path("connection.http_proxy_port"),
                        port.to_string(),
                    ));
                } else {
                    out.push(FieldPatch::remove(path("connection.http_proxy_host")));
                    out.push(FieldPatch::remove(path("connection.http_proxy_port")));
                }
                push_scalar(&mut out, "connection.username", &modal.username);
                // Auth: in defaults mode skip the untouched Auto default to avoid
                // forcing every profile to auto; explicit choices are saved.
                let auth_fields_touched = modal.auth != UiAuth::Auto
                    || !modal.private_keys.is_empty()
                    || !modal.password_secret.trim().is_empty();
                if !modal.defaults_mode || auth_fields_touched {
                    out.push(FieldPatch::scalar(
                        path("connection.auth.method"),
                        ui_auth_str(modal.auth),
                    ));
                    let keys: Vec<String> = modal
                        .private_keys
                        .iter()
                        .map(|k| k.trim().to_string())
                        .filter(|k| !k.is_empty())
                        .collect();
                    if modal.auth == UiAuth::Key && keys.is_empty() {
                        return Err(t("connections.error.private_key_required"));
                    }
                    if keys.is_empty() {
                        out.push(FieldPatch::remove(path(
                            "connection.auth.private_key",
                        )));
                        out.push(FieldPatch::remove(path(
                            "connection.auth.private_keys",
                        )));
                    } else {
                        out.push(FieldPatch::remove(path(
                            "connection.auth.private_key",
                        )));
                        out.push(FieldPatch::list(
                            path("connection.auth.private_keys"),
                            keys,
                        ));
                    }
                    if modal.auth == UiAuth::Key
                        && !modal.passphrase_secret.trim().is_empty()
                    {
                        out.push(FieldPatch::scalar(
                            path("connection.auth.passphrase_secret"),
                            modal.passphrase_secret.trim(),
                        ));
                    } else {
                        out.push(FieldPatch::remove(path(
                            "connection.auth.passphrase_secret",
                        )));
                    }
                    let password_secret = modal.password_secret.trim();
                    if modal.auth == UiAuth::Password && password_secret.is_empty() {
                        return Err(t("connections.error.password_secret_required"));
                    }
                    if !password_secret.is_empty()
                        && !crate::config_file_edit::is_valid_secret_ref(password_secret)
                    {
                        return Err(t("connections.error.secret_invalid"));
                    }
                    if password_secret.is_empty() {
                        out.push(FieldPatch::remove(path(
                            "connection.auth.password_secret",
                        )));
                    } else {
                        out.push(FieldPatch::scalar(
                            path("connection.auth.password_secret"),
                            password_secret,
                        ));
                    }
                }
                if modal.connection_mode == UiConnMode::JumpHost {
                    let jump = modal.jump_host_id.trim();
                    if jump.is_empty() && !modal.defaults_mode {
                        return Err(t("connections.error.host_required"));
                    }
                    if jump.is_empty() {
                        out.push(FieldPatch::remove(path("connection.jump_hosts")));
                    } else {
                        let mut item = serde_yaml::Mapping::new();
                        item.insert("id".into(), YamlValue::String(jump.to_string()));
                        out.push(FieldPatch::yaml(
                            path("connection.jump_hosts"),
                            YamlValue::Sequence(vec![YamlValue::Mapping(item)]),
                        ));
                    }
                } else {
                    out.push(FieldPatch::remove(path("connection.jump_hosts")));
                }
                // Port forwards
                let mut local = Vec::new();
                let mut remote = Vec::new();
                let mut dynamic = Vec::new();
                for fwd in &modal.forwards {
                    let host = fwd.host.trim();
                    let port = fwd.port.trim();
                    if host.is_empty() || port.is_empty() {
                        return Err(t("connections.error.forward_invalid"));
                    }
                    port.parse::<u16>()
                        .ok()
                        .filter(|p| *p > 0)
                        .ok_or_else(|| t("connections.error.forward_invalid"))?;
                    let mut m = serde_yaml::Mapping::new();
                    m.insert(
                        "bind".into(),
                        YamlValue::String(format_host_port(host, port)),
                    );
                    if !fwd.description.trim().is_empty() {
                        m.insert(
                            "description".into(),
                            YamlValue::String(fwd.description.trim().to_string()),
                        );
                    }
                    match fwd.kind {
                        UiForwardType::Local | UiForwardType::Remote => {
                            let th = fwd.target_host.trim();
                            let tp = fwd.target_port.trim();
                            if th.is_empty() || tp.is_empty() {
                                return Err(t("connections.error.forward_invalid"));
                            }
                            tp.parse::<u16>()
                                .ok()
                                .filter(|p| *p > 0)
                                .ok_or_else(|| t("connections.error.forward_invalid"))?;
                            m.insert(
                                "destination".into(),
                                YamlValue::String(format_host_port(th, tp)),
                            );
                            if fwd.kind == UiForwardType::Local {
                                local.push(YamlValue::Mapping(m));
                            } else {
                                remote.push(YamlValue::Mapping(m));
                            }
                        }
                        UiForwardType::Dynamic => dynamic.push(YamlValue::Mapping(m)),
                    }
                }
                if local.is_empty() && remote.is_empty() && dynamic.is_empty() {
                    out.push(FieldPatch::remove(path("connection.forwards")));
                } else {
                    let mut fwds = serde_yaml::Mapping::new();
                    if !local.is_empty() {
                        fwds.insert("local".into(), YamlValue::Sequence(local));
                    }
                    if !remote.is_empty() {
                        fwds.insert("remote".into(), YamlValue::Sequence(remote));
                    }
                    if !dynamic.is_empty() {
                        fwds.insert("dynamic".into(), YamlValue::Sequence(dynamic));
                    }
                    out.push(FieldPatch::yaml(
                        path("connection.forwards"),
                        YamlValue::Mapping(fwds),
                    ));
                }
                push_scalar(&mut out, "connection.term", &modal.term);
                let interval_ms: Option<u64> = if modal.keepalive_interval.trim().is_empty() {
                    None
                } else {
                    Some(
                        modal
                            .keepalive_interval
                            .trim()
                            .parse::<u64>()
                            .ok()
                            .filter(|v| *v > 0)
                            .ok_or_else(|| t("connections.error.port_invalid"))?,
                    )
                };
                let count: Option<u32> = if modal.keepalive_count.trim().is_empty() {
                    None
                } else {
                    Some(
                        modal
                            .keepalive_count
                            .trim()
                            .parse::<u32>()
                            .ok()
                            .filter(|v| *v > 0)
                            .ok_or_else(|| t("connections.error.port_invalid"))?,
                    )
                };
                if interval_ms.is_none() && count.is_none() {
                    out.push(FieldPatch::remove(path("connection.keepalive")));
                } else {
                    if let Some(ms) = interval_ms {
                        let seconds = ((ms + 999) / 1000).max(1);
                        out.push(FieldPatch::number(
                            path("connection.keepalive.interval_seconds"),
                            seconds.to_string(),
                        ));
                    } else {
                        out.push(FieldPatch::remove(path(
                            "connection.keepalive.interval_seconds",
                        )));
                    }
                    if let Some(count) = count {
                        out.push(FieldPatch::number(
                            path("connection.keepalive.count"),
                            count.to_string(),
                        ));
                    } else {
                        out.push(FieldPatch::remove(path("connection.keepalive.count")));
                    }
                }
                if modal.ready_timeout.trim().is_empty() {
                    out.push(FieldPatch::remove(path("connection.connect_timeout_seconds")));
                } else {
                    let ms: u64 = modal
                        .ready_timeout
                        .trim()
                        .parse()
                        .ok()
                        .filter(|v| *v > 0)
                        .ok_or_else(|| t("connections.error.port_invalid"))?;
                    let seconds = ((ms + 999) / 1000).max(1);
                    out.push(FieldPatch::number(
                        path("connection.connect_timeout_seconds"),
                        seconds.to_string(),
                    ));
                }
                for (field, value) in [
                    ("connection.x11", modal.x11),
                    ("connection.agent_forward", modal.agent_forward),
                    ("connection.skip_banner", modal.skip_banner),
                    ("connection.reuse_session", modal.reuse_session),
                    ("connection.remember_cwd", modal.remember_cwd),
                ] {
                    out.push(FieldPatch::bool(path(field), value));
                }
                if modal.checked_algs == default_checked_algs() {
                    out.push(FieldPatch::remove(path("connection.algorithms")));
                } else {
                    let mut alg_map = serde_yaml::Mapping::new();
                    for (key, all) in [
                        ("ciphers", CIPHERS),
                        ("kex", KEX_ALGS),
                        ("hmac", HMAC_ALGS),
                        ("host_keys", HOSTKEY_ALGS),
                        ("compression", COMPRESSION_ALGS),
                    ] {
                        let selected: Vec<YamlValue> = all
                            .iter()
                            .filter(|alg| modal.checked_algs.contains(**alg))
                            .map(|alg| YamlValue::String((*alg).to_string()))
                            .collect();
                        alg_map.insert(key.into(), YamlValue::Sequence(selected));
                    }
                    out.push(FieldPatch::yaml(
                        path("connection.algorithms"),
                        YamlValue::Mapping(alg_map),
                    ));
                }
            }
            UiKind::Serial => {
                let device = modal.device.trim();
                if device.is_empty() && !modal.defaults_mode {
                    return Err(t("connections.error.device_required"));
                }
                push_scalar(&mut out, "connection.device", device);
                let baud_raw = if modal.baud.trim().is_empty() {
                    "115200"
                } else {
                    modal.baud.trim()
                };
                let baud: u32 = baud_raw
                    .parse()
                    .ok()
                    .filter(|v| *v > 0)
                    .ok_or_else(|| t("connections.error.baud_invalid"))?;
                out.push(FieldPatch::number(path("connection.baud_rate"), baud.to_string()));
                let data_bits_raw = modal.data_bits.trim();
                if data_bits_raw.is_empty() {
                    out.push(FieldPatch::remove(path("connection.data_bits")));
                } else {
                    let bits: u8 = data_bits_raw
                        .parse()
                        .ok()
                        .filter(|v| (5..=8).contains(v))
                        .ok_or_else(|| t("connections.error.data_bits_invalid"))?;
                    out.push(FieldPatch::number(
                        path("connection.data_bits"),
                        bits.to_string(),
                    ));
                }
                let stop_bits = match modal.stop_bits.trim().to_ascii_lowercase().as_str() {
                    "" => None,
                    "one" | "1" => Some("one"),
                    "two" | "2" => Some("two"),
                    _ => return Err(t("connections.error.stop_bits_invalid")),
                };
                if let Some(stop_bits) = stop_bits {
                    out.push(FieldPatch::scalar(path("connection.stop_bits"), stop_bits));
                } else {
                    out.push(FieldPatch::remove(path("connection.stop_bits")));
                }
                let parity = ui_parity_str(modal.parity);
                out.push(FieldPatch::scalar(path("connection.parity"), parity));
                out.push(FieldPatch::scalar(
                    path("connection.flow_control"),
                    ui_flow_control_value(modal.rtscts, modal.xon),
                ));
                out.push(FieldPatch::bool(
                    path("connection.slow_send"),
                    modal.slow_feed,
                ));
                out.push(FieldPatch::bool(path("connection.xoff"), modal.xoff));
                out.push(FieldPatch::bool(path("connection.xany"), modal.xany));
                push_stream_fields(&mut out, modal);
            }
            UiKind::Local => {
                let (program, args) = if modal.local_argv_mode {
                    (
                        modal.local_program.trim().to_string(),
                        modal
                            .local_args
                            .iter()
                            .map(|a| a.trim().to_string())
                            .filter(|a| !a.is_empty())
                            .collect::<Vec<_>>(),
                    )
                } else {
                    let tokens = split_command_line(modal.local_command.trim());
                    if tokens.is_empty() {
                        (String::new(), Vec::new())
                    } else {
                        (tokens[0].clone(), tokens[1..].to_vec())
                    }
                };
                if program.is_empty() {
                    if modal.local_preset.trim().is_empty() {
                        out.push(FieldPatch::remove(path("connection.shell.program")));
                        out.push(FieldPatch::remove(path("connection.shell.args")));
                    } else if modal.defaults_mode {
                        out.push(FieldPatch::scalar(
                            path("connection.shell.preset"),
                            modal.local_preset.trim(),
                        ));
                    }
                    // Editing a preset-only profile without entering a command
                    // keeps the existing shell.preset and args untouched.
                } else {
                    out.push(FieldPatch::scalar(path("connection.shell.program"), &program));
                    out.push(FieldPatch::remove(path("connection.shell.preset")));
                    if args.is_empty() {
                        out.push(FieldPatch::remove(path("connection.shell.args")));
                    } else {
                        out.push(FieldPatch::list(path("connection.shell.args"), args));
                    }
                }
                push_scalar(&mut out, "connection.cwd", &modal.cwd);
                let env: BTreeMap<String, String> = modal
                    .env
                    .iter()
                    .filter(|(k, _)| !k.trim().is_empty())
                    .map(|(k, v)| (k.trim().to_string(), v.clone()))
                    .collect();
                if env.is_empty() {
                    out.push(FieldPatch::remove(path("connection.env")));
                } else {
                    out.push(FieldPatch::map(
                        path("connection.env"),
                        env.into_iter().collect(),
                    ));
                }
                out.push(FieldPatch::bool(
                    path("connection.run_as_administrator"),
                    modal.run_as_admin,
                ));
            }
            UiKind::Telnet => {
                let host = modal.host.trim();
                if host.is_empty() && !modal.defaults_mode {
                    return Err(t("connections.error.host_required"));
                }
                push_scalar(&mut out, "connection.host", host);
                if !modal.port.trim().is_empty() {
                    let port: u16 = modal
                        .port
                        .trim()
                        .parse()
                        .ok()
                        .filter(|p| *p > 0)
                        .ok_or_else(|| t("connections.error.port_invalid"))?;
                    push_number(&mut out, "connection.port", &port.to_string());
                } else {
                    push_number(&mut out, "connection.port", "");
                }
                push_stream_fields(&mut out, modal);
            }
            UiKind::Wsl => {
                push_scalar(&mut out, "connection.distro", &modal.wsl_distro);
                push_scalar(&mut out, "connection.username", &modal.wsl_user);
                push_scalar(&mut out, "connection.shell.preset", &modal.wsl_shell);
                push_scalar(&mut out, "connection.shell.program", &modal.wsl_program);
                let args = split_command_line(modal.wsl_args.trim());
                if args.is_empty() {
                    out.push(FieldPatch::remove(path("connection.shell.args")));
                } else {
                    out.push(FieldPatch::list(path("connection.shell.args"), args));
                }
                push_scalar(&mut out, "connection.cwd", &modal.cwd);
                let env: BTreeMap<String, String> = modal
                    .env
                    .iter()
                    .filter(|(k, _)| !k.trim().is_empty())
                    .map(|(k, v)| (k.trim().to_string(), v.clone()))
                    .collect();
                if env.is_empty() {
                    out.push(FieldPatch::remove(path("connection.env")));
                } else {
                    out.push(FieldPatch::map(
                        path("connection.env"),
                        env.into_iter().collect(),
                    ));
                }
            }
        }
        if matches!(modal.kind, UiKind::Ssh | UiKind::Serial | UiKind::Telnet) {
            let scripts: Vec<YamlValue> = modal
                .scripts
                .iter()
                .filter(|script| !script.expect.is_empty() || !script.send.is_empty())
                .map(|script| {
                    let mut item = serde_yaml::Mapping::new();
                    item.insert("expect".into(), YamlValue::String(script.expect.clone()));
                    item.insert("send".into(), YamlValue::String(script.send.clone()));
                    if script.is_regex {
                        item.insert("is_regex".into(), YamlValue::Bool(true));
                    }
                    if script.optional {
                        item.insert("optional".into(), YamlValue::Bool(true));
                    }
                    YamlValue::Mapping(item)
                })
                .collect();
            if scripts.is_empty() {
                out.push(FieldPatch::remove(path("connection.scripts")));
            } else {
                out.push(FieldPatch::yaml(
                    path("connection.scripts"),
                    YamlValue::Sequence(scripts),
                ));
            }
            if modal.backspace == UiBackspace::PassThrough {
                out.push(FieldPatch::remove(path("connection.input")));
            } else {
                let mut input_map = serde_yaml::Mapping::new();
                input_map.insert(
                    "backspace".into(),
                    YamlValue::String(ui_backspace_str(modal.backspace).to_string()),
                );
                out.push(FieldPatch::yaml(
                    path("connection.input"),
                    YamlValue::Mapping(input_map),
                ));
            }
        }
        let _ = connection_kind;
        Ok(out)
    }

    fn ui_save_modal(&mut self, cx: &mut Context<Self>) {
        if self.connections_ui.modal.as_ref().is_none_or(|m| m.busy) {
            return;
        }
        self.ui_collect_inputs_into_modal(cx);
        let Some(mut modal) = self.connections_ui.modal.clone() else {
            return;
        };
        if modal.defaults_mode {
            let patches = match self.ui_modal_patches(&modal) {
                Ok(p) => p,
                Err(message) => {
                    if let Some(m) = self.connections_ui.modal.as_mut() {
                        m.error = Some(message);
                    }
                    cx.notify();
                    return;
                }
            };
            self.connections_ui.modal = None;
            self.connections_ui.dropdown = None;
            self.ui_patch_global(cx, patches, true);
            cx.notify();
            return;
        }
        if modal.name.trim().is_empty() {
            if modal.is_new {
                modal.name = self.ui_suggest_modal_name(&modal);
            }
            if modal.name.trim().is_empty() {
                if let Some(m) = self.connections_ui.modal.as_mut() {
                    m.error = Some(t("connections.error.name_required"));
                }
                cx.notify();
                return;
            }
        }
        let patches = match self.ui_modal_patches(&modal) {
            Ok(p) => p,
            Err(message) => {
                if let Some(m) = self.connections_ui.modal.as_mut() {
                    m.error = Some(message);
                }
                cx.notify();
                return;
            }
        };
        let offline = !matches!(
            self.connection,
            crate::ipc_client::ConnectionStatus::Online { .. }
        );
        if offline {
            if let Some(m) = self.connections_ui.modal.as_mut() {
                m.error = Some(t("connections.error.core_offline"));
            }
            cx.notify();
            return;
        }
        if modal.is_new {
            let existing: HashSet<String> = self
                .profile_summaries
                .iter()
                .map(|p| p.id.clone())
                .collect();
            let id = if validate_profile_id_full(modal.profile_id.trim()) {
                modal.profile_id.trim().to_string()
            } else {
                suggest_connection_id(
                    ui_kind_to_connection(modal.kind),
                    modal.name.trim(),
                    self.ui_modal_endpoint_hint(&modal).as_str(),
                    &existing,
                )
            };
            if existing.contains(&id) {
                if let Some(m) = self.connections_ui.modal.as_mut() {
                    m.error = Some(t("connections.error.already_exists"));
                }
                cx.notify();
                return;
            }
            let mut content = if modal.original_content.trim().is_empty() {
                crate::profile_templates::new_connection_template(
                    &id,
                    ui_kind_to_connection(modal.kind).as_str(),
                )
            } else {
                replace_top_level_id(&modal.original_content, &id)
                    .unwrap_or_else(|| modal.original_content.clone())
            };
            content = patch_yaml_fields(&content, &patches);
            if let Some(m) = self.connections_ui.modal.as_mut() {
                m.profile_id = id.clone();
                m.busy = true;
                m.error = None;
            }
            let rid = self.ipc.profile_create(&id, &content);
            self.track(rid, Pending::ConnectionsCreate { id, duplicate: false });
            cx.notify();
        } else {
            let content = patch_yaml_fields(&modal.original_content, &patches);
            if content == modal.original_content {
                self.connections_ui.modal = None;
                self.connections_ui.dropdown = None;
                cx.notify();
                return;
            }
            let id = modal.profile_id.clone();
            if let Some(m) = self.connections_ui.modal.as_mut() {
                m.busy = true;
                m.error = None;
            }
            let rid = self.ipc.profile_save(&id, modal.revision, &content);
            self.track(rid, Pending::ConnectionsSave { id });
            cx.notify();
        }
    }

    pub(super) fn on_connections_ui_saved(&mut self, id: String, created: bool, cx: &mut Context<Self>) {
        self.connections_ui.modal = None;
        self.connections_ui.dropdown = None;
        self.connections_ui.inputs.remove("modal.password");
        let rid = self.ipc.profile_list();
        self.track(rid, Pending::Profiles);
        let rid = self.ipc.profile_read(&id);
        self.track(rid, Pending::ProfileMeta { id: id.clone() });
        let rid = self.ipc.profile_validate(&id);
        self.track(rid, Pending::ConnectionsValidate { id: id.clone() });
        if created {
            self.notice_success(t_args("connections.created", &[("id", id)]), cx);
        } else {
            self.notice_success(t_args("connections.saved", &[("id", id)]), cx);
        }
        cx.notify();
    }

    pub(super) fn on_connections_ui_saved_duplicate(&mut self, id: String, cx: &mut Context<Self>) {
        self.connections_ui.modal = None;
        self.connections_ui.dropdown = None;
        self.connections_ui.inputs.remove("modal.password");
        let rid = self.ipc.profile_list();
        self.track(rid, Pending::Profiles);
        let rid = self.ipc.profile_read(&id);
        self.track(rid, Pending::ProfileMeta { id: id.clone() });
        self.notice_success(t_args("connections.copied", &[("id", id)]), cx);
        cx.notify();
    }

    pub(super) fn on_connections_ui_save_error(&mut self, code: &str, message: &str, cx: &mut Context<Self>) {
        let text = match code {
            "already_exists" => t("connections.error.already_exists"),
            "revision_conflict" => t("connections.error.revision_conflict"),
            "builtin_read_only" => t("connections.error.read_only"),
            _ => t_args(
                "connections.error.save_failed_code",
                &[("code", code.to_string()), ("message", message.to_string())],
            ),
        };
        if let Some(modal) = self.connections_ui.modal.as_mut() {
            modal.busy = false;
            modal.error = Some(text);
        } else {
            self.notice_error(text, cx);
        }
        cx.notify();
    }

    pub(super) fn on_connections_ui_delete_error(&mut self, code: &str, message: &str, cx: &mut Context<Self>) {
        if code == "builtin_read_only" {
            self.notice_warning(t("connections.error.read_only"), cx);
        } else {
            self.notice_error(
                t_args("connections.error.delete_failed", &[("message", message.to_string())]),
                cx,
            );
        }
    }

    pub(super) fn on_connections_ui_deleted(&mut self, id: String, cx: &mut Context<Self>) {
        let rid = self.ipc.profile_list();
        self.track(rid, Pending::Profiles);
        self.recent_profiles.retain(|p| p != &id);
        let ui = self.ui_global_profiles_ui();
        if ui.blacklist.iter().any(|p| p == &id) {
            let remaining: Vec<String> = ui
                .blacklist
                .into_iter()
                .filter(|p| p != &id)
                .collect();
            self.ui_patch_global(
                cx,
                vec![FieldPatch::list("profiles.blacklist", remaining)],
                true,
            );
        }
        self.rebuild_picker_items();
        self.notice_success(t_args("connections.deleted", &[("id", id)]), cx);
        cx.notify();
    }

    pub(super) fn on_connections_ui_group_move_document(
        &mut self,
        id: String,
        doc: dotterm_protocol::ProfileDocument,
        cx: &mut Context<Self>,
    ) {
        let content = patch_yaml_fields(&doc.content, &[FieldPatch::remove("group")]);
        if content == doc.content {
            return;
        }
        if matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
            let rid = self.ipc.profile_save(&id, doc.revision, &content);
            self.track(rid, Pending::ConnectionsGroupMoveSave { id });
        }
        cx.notify();
    }

    pub(super) fn on_connections_ui_group_move_saved(&mut self, _id: String, cx: &mut Context<Self>) {
        let rid = self.ipc.profile_list();
        self.track(rid, Pending::Profiles);
        cx.notify();
    }

    fn ui_modal_sync_after_row_change(&mut self) {
        self.connections_ui.sync_inputs = true;
    }

    fn ui_add_forward(&mut self, cx: &mut Context<Self>) {
        self.ui_collect_inputs_into_modal(cx);
        let Some(modal) = self.connections_ui.modal.as_mut() else {
            return;
        };
        let kind = modal.new_forward_type;
        let draft = modal.new_forward.clone();
        if draft.host.trim().is_empty() || draft.port.trim().is_empty() {
            modal.error = Some(t("connections.error.forward_invalid"));
            return;
        }
        if draft.port.trim().parse::<u16>().ok().filter(|p| *p > 0).is_none() {
            modal.error = Some(t("connections.error.forward_invalid"));
            return;
        }
        if kind != UiForwardType::Dynamic
            && (draft.target_host.trim().is_empty()
                || draft.target_port.trim().is_empty()
                || draft
                    .target_port
                    .trim()
                    .parse::<u16>()
                    .ok()
                    .filter(|p| *p > 0)
                    .is_none())
        {
            modal.error = Some(t("connections.error.forward_invalid"));
            return;
        }
        modal.forwards.push(UiForward {
            kind,
            host: draft.host.trim().to_string(),
            port: draft.port.trim().to_string(),
            target_host: draft.target_host.trim().to_string(),
            target_port: draft.target_port.trim().to_string(),
            description: draft.description.trim().to_string(),
        });
        modal.new_forward = NewForwardDraft {
            kind,
            ..NewForwardDraft::default()
        };
        modal.error = None;
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    fn ui_open_password_editor(&mut self, cx: &mut Context<Self>) {
        if let Some(modal) = self.connections_ui.modal.as_mut() {
            modal.password_editor_open = true;
            modal.error = None;
        }
        cx.notify();
    }

    fn ui_set_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self
            .connections_ui
            .inputs
            .get("modal.password")
            .map(|e| e.read(cx).value().to_string())
            .unwrap_or_default();
        let Some(current) = self.connections_ui.modal.clone() else {
            return;
        };
        if value.is_empty() {
            if let Some(m) = self.connections_ui.modal.as_mut() {
                m.error = Some(t("connection.password_required"));
            }
            cx.notify();
            return;
        }
        let id = if !current.profile_id.trim().is_empty() {
            current.profile_id.trim().to_string()
        } else {
            let existing: HashSet<String> = self
                .profile_summaries
                .iter()
                .map(|p| p.id.clone())
                .collect();
            suggest_connection_id(
                ui_kind_to_connection(current.kind),
                current.name.trim(),
                &self.ui_modal_endpoint_hint(&current),
                &existing,
            )
        };
        let secret_ref = if current.password_secret.trim().is_empty() {
            secret_ref_for(&id, "password")
        } else {
            current.password_secret.trim().to_string()
        };
        let result = dotterm_secrets::SecretResolver::default().set(&secret_ref, &value);
        if let Some(entity) = self.connections_ui.inputs.get("modal.password") {
            entity.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
        self.connections_ui.inputs.remove("modal.password");
        if let Some(modal) = self.connections_ui.modal.as_mut() {
            modal.password_editor_open = false;
            match result {
                Ok(()) => {
                    if modal.profile_id.trim().is_empty() {
                        // Pin the generated id so the saved Profile and the
                        // keychain reference stay aligned.
                        modal.profile_id = id;
                    }
                    modal.password_secret = secret_ref;
                    modal.has_saved_password = true;
                    modal.error = None;
                }
                Err(e) => {
                    modal.error = Some(format!("{}: {}", t("connection.password_store_failed"), e));
                }
            }
        }
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    fn ui_forget_password(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = self.connections_ui.modal.as_mut() else {
            return;
        };
        let secret_ref = modal.password_secret.trim().to_string();
        if !secret_ref.is_empty() {
            let _ = dotterm_secrets::SecretResolver::default().delete(&secret_ref);
        }
        modal.has_saved_password = false;
        modal.password_editor_open = false;
        modal.password_secret.clear();
        modal.error = None;
        self.connections_ui.inputs.remove("modal.password");
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    pub(super) fn on_connections_ui_request_error(
        &mut self,
        pending: Pending,
        message: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(modal) = self.connections_ui.modal.as_mut() {
            modal.busy = false;
            if !message.is_empty() {
                modal.error = Some(message.clone());
            }
        }
        if !message.is_empty() {
            self.notice_error(message, cx);
        }
        match pending {
            Pending::ConnectionsDelete { .. } => {
                let rid = self.ipc.profile_list();
                self.track(rid, Pending::Profiles);
            }
            _ => {}
        }
        cx.notify();
    }

    fn ui_picker_entries(&self) -> Vec<UiPickerEntry> {
        let mut out = Vec::new();
        for template in BUILTIN_TEMPLATES {
            out.push(UiPickerEntry {
                section: PickerSection::Template,
                template: Some(template),
                profile_id: None,
                title: t(template.name_key),
                description: String::new(),
                icon: template.icon,
                badge: Some(template.badge_kind),
            });
        }
        let global = self.ui_global_profiles_ui();
        let show_builtin = global.show_builtin;
        let groups = self.ui_groups_map();
        for summary in &self.profile_summaries {
            if super::hidden_compat_profile(&summary.id)
                || global.blacklist.iter().any(|id| id == &summary.id)
            {
                continue;
            }
            let meta = self.profile_meta.get(&summary.id);
            let origin = profile_origin(
                &summary.id,
                summary.auto,
                meta.and_then(|m| m.path.as_deref()),
            );
            let is_builtin = summary.auto
                || meta
                    .and_then(|m| m.path.as_deref())
                    .is_some_and(|path| {
                        path.starts_with("builtin://") || path.starts_with("auto://")
                    });
            if !show_builtin && is_builtin {
                continue;
            }
            let kind = connection_kind_from_meta(meta);
            let badge = match kind {
                Some(ConnectionKind::Ssh) => Some(UiBadge::Ssh),
                Some(ConnectionKind::Serial) => Some(UiBadge::Serial),
                Some(ConnectionKind::Telnet) => Some(UiBadge::Telnet),
                _ => None,
            };
            let badge_str = match badge {
                Some(UiBadge::Ssh) => "SSH",
                Some(UiBadge::Serial) => "SERIAL",
                Some(UiBadge::Telnet) => "TELNET",
                None => "",
            };
            let icon = kind_for(&summary.id, &summary.name, badge_str, meta, None);
            let mut title = summary.name.clone();
            if let Some(group_id) = meta.and_then(|m| m.group.as_deref()) {
                if let Some(group) = groups.get(group_id) {
                    title = format!("{} / {}", group.name, summary.name);
                }
            } else if origin == ConnectionOrigin::AutoSsh {
                title = format!(
                    "{} / {}",
                    t("connections_ui.group_ssh_config"),
                    summary.name
                );
            }
            let description = describe_connection(meta, kind, &summary.id);
            let description = if description.is_empty() {
                meta.and_then(|m| m.description.clone()).unwrap_or_default()
            } else {
                description
            };
            out.push(UiPickerEntry {
                section: PickerSection::Existing,
                template: None,
                profile_id: Some(summary.id.clone()),
                title,
                description,
                icon,
                badge,
            });
        }
        out
    }

    fn ui_picker_filtered_entries(&self) -> Vec<UiPickerEntry> {
        let query = self.connections_ui.picker_query.trim().to_ascii_lowercase();
        self.ui_picker_entries()
            .into_iter()
            .filter(|entry| {
                query.is_empty()
                    || entry.title.to_ascii_lowercase().contains(&query)
                    || entry.description.to_ascii_lowercase().contains(&query)
            })
            .collect()
    }

    fn ui_picker_confirm(&mut self, idx: usize, cx: &mut Context<Self>) {
        let entries = self.ui_picker_filtered_entries();
        let Some(entry) = entries.get(idx) else {
            return;
        };
        let entry = entry.clone();
        self.connections_ui.picker_open = false;
        self.connections_ui.picker_selected = 0;
        match entry.section {
            PickerSection::Template => {
                if let Some(template) = entry.template {
                    self.ui_open_template_opts(template.kind, Some(template), cx);
                }
            }
            PickerSection::Existing => {
                if let Some(id) = entry.profile_id {
                    self.ui_open_duplicate_profile(&id, cx);
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PickerSection {
    Template,
    Existing,
}

#[derive(Clone)]
struct UiPickerEntry {
    section: PickerSection,
    template: Option<&'static BuiltinTemplate>,
    profile_id: Option<String>,
    title: String,
    description: String,
    icon: ShellIconKind,
    badge: Option<UiBadge>,
}

// ---------------------------------------------------------------------------
// Real page rendering
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct UiProfileRender {
    id: String,
    name: String,
    description: String,
    icon: ShellIconKind,
    badge: Option<UiBadge>,
    read_only: bool,
    hidden: bool,
    error_count: usize,
    warning_count: usize,
    /// Some(template) for synthetic built-in template rows: clicking opens the
    /// New config modal instead of connecting/editing a Profile.
    template: Option<&'static BuiltinTemplate>,
}

#[derive(Clone)]
struct UiGroupRender {
    id: String,
    name: String,
    editable: bool,
    depth: f32,
    icon: String,
    color: String,
    profiles: Vec<UiProfileRender>,
}

fn push_fixed_group(
    id: &str,
    buckets: &mut HashMap<String, Vec<UiProfileRender>>,
    query: &str,
    out: &mut Vec<UiGroupRender>,
) {
    let profiles = buckets.remove(id).unwrap_or_default();
    if !query.is_empty() && profiles.is_empty() {
        return;
    }
    let name = match id {
        "ungrouped" => t("connections.group_ungrouped"),
        "sshconfig" => t("connections_ui.group_ssh_config"),
        _ => t("connections_ui.group_builtin"),
    };
    out.push(UiGroupRender {
        id: id.to_string(),
        name,
        editable: false,
        depth: 0.0,
        icon: "far fa-folder".to_string(),
        color: String::new(),
        profiles,
    });
}

impl GuiApp {
    fn ui_build_group_renders(&self) -> Vec<UiGroupRender> {
        let global = self.ui_global_profiles_ui();
        let groups = self.ui_groups_map();
        let query = self.connections_ui.filter.trim().to_ascii_lowercase();
        let blacklist: HashSet<String> = global.blacklist.into_iter().collect();
        let mut buckets: HashMap<String, Vec<UiProfileRender>> = HashMap::new();
        for summary in &self.profile_summaries {
            if super::hidden_compat_profile(&summary.id) {
                continue;
            }
            let meta = self.profile_meta.get(&summary.id);
            let kind = connection_kind_from_meta(meta);
            let origin = profile_origin(
                &summary.id,
                summary.auto,
                meta.and_then(|m| m.path.as_deref()),
            );
            let mut description = describe_connection(meta, kind, &summary.id);
            if description.is_empty() {
                description = meta.and_then(|m| m.description.clone()).unwrap_or_default();
            }
            let badge = match kind {
                Some(ConnectionKind::Ssh) => Some(UiBadge::Ssh),
                Some(ConnectionKind::Serial) => Some(UiBadge::Serial),
                Some(ConnectionKind::Telnet) => Some(UiBadge::Telnet),
                _ => None,
            };
            let badge_str = match badge {
                Some(UiBadge::Ssh) => "SSH",
                Some(UiBadge::Serial) => "SERIAL",
                Some(UiBadge::Telnet) => "TELNET",
                None => "",
            };
            let icon = kind_for(&summary.id, &summary.name, badge_str, meta, None);
            if !query.is_empty() {
                let mut haystack =
                    format!("{} {} {}", summary.name, description, summary.id).to_ascii_lowercase();
                if let Some(kind) = kind {
                    haystack.push(' ');
                    haystack.push_str(kind.as_str());
                    for kw in kind.filter_keywords() {
                        haystack.push(' ');
                        haystack.push_str(kw);
                    }
                }
                if !haystack.contains(&query) {
                    continue;
                }
            }
            let group_id = if origin == ConnectionOrigin::User {
                meta.and_then(|m| m.group.as_deref())
                    .filter(|g| groups.contains_key(*g))
                    .map(str::to_string)
                    .unwrap_or_else(|| "ungrouped".to_string())
            } else if origin == ConnectionOrigin::AutoSsh {
                "sshconfig".to_string()
            } else {
                "builtin".to_string()
            };
            buckets.entry(group_id).or_default().push(UiProfileRender {
                id: summary.id.clone(),
                name: summary.name.clone(),
                description,
                icon,
                badge,
                read_only: origin != ConnectionOrigin::User,
                hidden: blacklist.contains(&summary.id),
                error_count: summary.diagnostic_error_count,
                warning_count: summary.diagnostic_warning_count,
                template: None,
            });
        }
        // Built-in template entries (SSH / Telnet / Serial / Raw socket): visible,
        // read-only rows in the built-in group mirroring Tabby templates.
        for template in BUILTIN_TEMPLATES {
            let name = t(template.name_key);
            let mut haystack = format!("{name} {} {}", template.id, template.badge).to_ascii_lowercase();
            let conn_kind = ui_kind_to_connection(template.kind);
            for kw in conn_kind.filter_keywords() {
                haystack.push(' ');
                haystack.push_str(kw);
            }
            if template.raw_socket {
                haystack.push_str(" raw socket 原始套接字");
            }
            if query.is_empty() || haystack.contains(&query) {
                buckets
                    .entry("builtin".to_string())
                    .or_default()
                    .push(UiProfileRender {
                        id: template.id.to_string(),
                        name,
                        description: String::new(),
                        icon: template.icon,
                        badge: Some(template.badge_kind),
                        read_only: true,
                        hidden: false,
                        error_count: 0,
                        warning_count: 0,
                        template: Some(template),
                    });
            }
        }
        for list in buckets.values_mut() {
            list.sort_by(|a, b| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
                    .then_with(|| a.id.cmp(&b.id))
            });
        }
        let mut out = Vec::new();
        push_fixed_group("ungrouped", &mut buckets, &query, &mut out);
        // User groups: roots sorted by name, children recursively after profiles.
        let mut roots: Vec<&UiGroupDef> = groups
            .values()
            .filter(|g| g.parent.trim().is_empty() || !groups.contains_key(g.parent.trim()))
            .collect();
        roots.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
        let mut visited: HashSet<String> = HashSet::new();
        fn push_group(
            group: &UiGroupDef,
            depth: f32,
            groups: &BTreeMap<String, UiGroupDef>,
            buckets: &mut HashMap<String, Vec<UiProfileRender>>,
            query: &str,
            visited: &mut HashSet<String>,
            out: &mut Vec<UiGroupRender>,
        ) {
            if !visited.insert(group.id.clone()) || depth > 8.0 {
                return;
            }
            let profiles = buckets.remove(&group.id).unwrap_or_default();
            let mut children: Vec<&UiGroupDef> = groups
                .values()
                .filter(|g| g.parent.trim() == group.id)
                .collect();
            children.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
            let has_visible = !query.is_empty() && !profiles.is_empty();
            let _ = has_visible;
            if !query.is_empty() && profiles.is_empty() && children.is_empty() {
                return;
            }
            out.push(UiGroupRender {
                id: group.id.clone(),
                name: group.name.clone(),
                editable: true,
                depth,
                icon: if group.icon.trim().is_empty() {
                    "far fa-folder".to_string()
                } else {
                    group.icon.clone()
                },
                color: group.color.clone(),
                profiles,
            });
            for child in children {
                push_group(child, depth + 1.0, groups, buckets, query, visited, out);
            }
        }
        for root in roots {
            push_group(
                root,
                0.0,
                &groups,
                &mut buckets,
                &query,
                &mut visited,
                &mut out,
            );
        }
        push_fixed_group("sshconfig", &mut buckets, &query, &mut out);
        push_fixed_group("builtin", &mut buckets, &query, &mut out);
        out
    }

    fn render_ui_configs_tab_real(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let default_id = self
            .settings
            .layout
            .default_profile
            .clone()
            .filter(|id| !super::hidden_compat_profile(id))
            .or_else(|| self.resolve_default_profile());
        let default_name = default_id
            .as_deref()
            .and_then(|id| {
                self.profile_summaries
                    .iter()
                    .find(|s| s.id == id)
                    .map(|s| s.name.clone())
            })
            .unwrap_or_else(|| t("connections_ui.default_profile_unset"));
        let default_select = self.ui_select_control(
            p,
            "connections-default-profile",
            default_name,
            MODAL_CONTROL_W,
            DropdownKind::DefaultProfile,
            false,
            cx,
        );
        let default_row = div()
            .flex()
            .items_center()
            .gap(rp(20.))
            .w_full()
            .h(rp(34.))
            .mt(rp(12.))
            .mb(rp(12.))
            .child(
                div()
                    .flex_1()
                    .min_w(rp(0.))
                    .text_size(p.text(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(SharedString::from(t("connections_ui.default_profile"))),
            )
            .child(default_select);

        let filter_entity = self.ui_input("page.filter");
        let search = div()
            .flex_1()
            .min_w(rp(0.))
            .child(search_input_box_with_id(
                p,
                "connections-filter-box",
                filter_entity,
            ));

        let new_bounds = self.connections_ui.new_button_bounds.clone();
        let open_new_menu = self.connections_ui.new_menu_open;
        let new_button = button(
            p,
            "connections-new",
            t("connections_ui.new"),
            ButtonOptions {
                variant: ButtonVariant::Primary,
                icon: Some("plus"),
                trailing_icon: Some("caret-down"),
                expanded: Some(open_new_menu),
                ..Default::default()
            },
            cx,
            |this, _window, cx| {
                this.connections_ui.dropdown = None;
                this.connections_ui.new_menu_open = !this.connections_ui.new_menu_open;
                cx.notify();
            },
        );
        let new_wrap = div()
            .flex_shrink_0()
            .child(new_button)
            .on_children_prepainted(move |bounds, _window, _cx| {
                if let Some(b) = bounds.first() {
                    *new_bounds.borrow_mut() = Some(*b);
                }
            });

        let filter_row = div()
            .flex()
            .items_center()
            .gap(rp(12.))
            .w_full()
            .mb(rp(12.))
            .child(search)
            .child(new_wrap);

        let groups = self.ui_build_group_renders();
        let mut list_children: Vec<AnyElement> = Vec::new();
        for group in groups {
            list_children.push(self.render_ui_group_header_real(&group, p, cx));
            if self.connections_ui.collapsed.contains(&group.id) {
                continue;
            }
            for profile in &group.profiles {
                list_children.push(self.render_ui_profile_row_real(
                    profile,
                    group.depth,
                    p,
                    cx,
                ));
            }
        }
        let list = if list_children.is_empty() {
            div()
                .id("connections-list")
                .flex()
                .flex_1()
                .min_h(rp(160.))
                .flex_col()
                .items_center()
                .justify_center()
                .gap(rp(8.))
                .rounded(rp(RADIUS_LG))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.border_subtle)
                .child(icon("terminal", 26.0, p.text_muted))
                .child(
                    div()
                        .text_size(p.text(13.))
                        .text_color(p.text_muted)
                        .child(SharedString::from(if self.connections_ui.filter.trim().is_empty() {
                            t("connections.empty")
                        } else {
                            t("connections.no_matching")
                        })),
                )
                .into_any_element()
        } else {
            div()
                .id("connections-list")
                .flex()
                .flex_col()
                .flex_1()
                .min_h(rp(0.))
                .w_full()
                .rounded(rp(RADIUS_LG))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.border_subtle)
                .overflow_y_scroll()
                .py(rp(6.))
                .children(list_children)
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(rp(0.))
            .w_full()
            .child(default_row)
            .child(filter_row)
            .child(list)
            .into_any_element()
    }

    fn render_ui_group_header_real(
        &mut self,
        group: &UiGroupRender,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let collapsed = self.connections_ui.collapsed.contains(&group.id);
        let group_name = group.name.clone();
        let group_id = group.id.clone();
        let indent = 12.0 + group.depth * 18.0;
        let group_row_id = SharedString::from(format!("conn-ui-group-{}", group.id));
        let mut row = div()
            .id(group_row_id.clone())
            .accessibility_id(group_row_id)
            .test_support()
            .group("conn-group-hover")
            .role(Role::Button)
            .aria_label(group.name.clone())
            .flex()
            .items_center()
            .gap(rp(8.))
            .w_full()
            .h(rp(LIST_GROUP_H))
            .pl(rp(indent))
            .pr(rp(10.))
            .rounded(rp(RADIUS_MD))
            .cursor_pointer()
            .hover(|s| s.bg(p.bg_hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                if !this.connections_ui.collapsed.remove(&group_id) {
                    this.connections_ui.collapsed.insert(group_id.clone());
                }
                cx.notify();
            }))
            .child(icon(
                if collapsed { "folder" } else { "folder-open" },
                15.0,
                p.text_muted,
            ))
            .child(
                div()
                    .text_size(p.text(14.))
                    .line_height(p.text(18.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(SharedString::from(group.name.clone())),
            )
            .child(div().flex_1());
        if group.editable {
            let edit_id = group.id.clone();
            row = row.child(icon_button(
                p,
                SharedString::from(format!("conn-edit-group-{}", group.id)),
                "pencil",
                IconButtonOptions {
                    tooltip: Some(t("connections.edit")),
                    aria_label: Some(t("connections.edit")),
                    group_hover: Some("conn-group-hover"),
                    ..Default::default()
                },
                cx,
                move |this, _window, cx| {
                    cx.stop_propagation();
                    this.ui_open_group_modal(Some(edit_id.clone()), cx);
                },
            ));
            let del_id = group.id.clone();
            let del_name = group_name.clone();
            row = row.child(icon_button(
                p,
                SharedString::from(format!("conn-del-group-{}", group.id)),
                "trash",
                IconButtonOptions {
                    tooltip: Some(t("connections_ui.delete")),
                    aria_label: Some(t("connections_ui.delete")),
                    group_hover: Some("conn-group-hover"),
                    ..Default::default()
                },
                cx,
                move |this, _window, cx| {
                    cx.stop_propagation();
                    let groups = this.ui_groups_map();
                    let mut target_ids: HashSet<String> = HashSet::new();
                    target_ids.insert(del_id.clone());
                    loop {
                        let before = target_ids.len();
                        for g in groups.values() {
                            if target_ids.contains(g.parent.trim()) {
                                target_ids.insert(g.id.clone());
                            }
                        }
                        if target_ids.len() == before {
                            break;
                        }
                    }
                    let profile_ids: Vec<String> = this
                        .ui_build_group_renders()
                        .into_iter()
                        .filter(|g| target_ids.contains(&g.id))
                        .flat_map(|g| g.profiles.into_iter().map(|p| p.id))
                        .collect();
                    let mut group_ids: Vec<String> = target_ids.into_iter().collect();
                    group_ids.sort();
                    this.connections_ui.delete_group = Some(UiDeleteGroup {
                        id: del_id.clone(),
                        name: del_name.clone(),
                        has_profiles: !profile_ids.is_empty(),
                        profile_ids,
                        group_ids,
                    });
                    cx.notify();
                },
            ));
        }
        row.into_any_element()
    }

    fn render_ui_profile_row_real(
        &mut self,
        profile: &UiProfileRender,
        depth: f32,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.clone();
        let name = profile.name.clone();
        let id = profile.id.clone();
        let profile_row_id = SharedString::from(format!("conn-row-{}", profile.id));
        let mut row = div()
            .id(profile_row_id.clone())
            .accessibility_id(profile_row_id)
            .test_support()
            .group("conn-row")
            .role(Role::Button)
            .aria_label(name.clone())
            .flex()
            .items_center()
            .gap(rp(10.))
            .w_full()
            .h(rp(LIST_ROW_H))
            .flex_shrink_0()
            .pl(rp(30.0 + depth * 18.0))
            .pr(rp(10.))
            .rounded(rp(RADIUS_MD))
            .opacity(if profile.hidden { 0.55 } else { 1.0 })
            .hover(|s| s.bg(p.bg_hover));
        let template = profile.template;
        if let Some(tpl) = template {
            row = row.cursor_pointer().on_click(cx.listener(
                move |this, _: &ClickEvent, _window, cx| {
                    this.ui_open_template_opts(tpl.kind, Some(tpl), cx);
                },
            ));
        } else if !profile.read_only {
            let edit_id = id.clone();
            row = row.cursor_pointer().on_click(cx.listener(
                move |this, _: &ClickEvent, _window, cx| {
                    this.ui_open_edit_profile(&edit_id.clone(), cx);
                },
            ));
        }
        row = row
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(rp(20.))
                    .h(rp(20.))
                    .flex_shrink_0()
                    .child(shell_badge(profile.icon, 20.0, Some(&theme), None, None)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(rp(320.))
                    .truncate()
                    .text_size(p.text(14.))
                    .line_height(p.text(18.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(SharedString::from(name.clone())),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(rp(0.))
                    .truncate()
                    .text_size(p.text(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(profile.description.clone())),
            );
        let mut actions = div().flex().items_center().gap(rp(2.)).flex_shrink_0();
        let play_id = id.clone();
        let launch_label = if template.is_some() {
            t("connections_ui.new_config")
        } else {
            t("connections_ui.launch")
        };
        actions = actions.child(icon_button(
            p,
            SharedString::from(format!("conn-play-{}", profile.id)),
            "play",
            IconButtonOptions {
                icon_size: 14.0,
                tooltip: Some(launch_label.clone()),
                aria_label: Some(launch_label),
                group_hover: Some("conn-row"),
                ..Default::default()
            },
            cx,
            move |this, _window, cx| {
                cx.stop_propagation();
                if let Some(tpl) = template {
                    this.ui_open_template_opts(tpl.kind, Some(tpl), cx);
                } else {
                    this.open_session_for_profile(&play_id.clone(), cx);
                }
            },
        ));
        let dup_id = id.clone();
        let dup_label = t("connections_ui.duplicate");
        actions = actions.child(icon_button(
            p,
            SharedString::from(format!("conn-dup-{}", profile.id)),
            "copy",
            IconButtonOptions {
                icon_size: 14.0,
                tooltip: Some(dup_label.clone()),
                aria_label: Some(dup_label),
                group_hover: Some("conn-row"),
                ..Default::default()
            },
            cx,
            move |this, _window, cx| {
                cx.stop_propagation();
                if let Some(tpl) = template {
                    this.ui_open_template_opts(tpl.kind, Some(tpl), cx);
                } else {
                    this.ui_open_duplicate_profile(&dup_id.clone(), cx);
                }
            },
        ));
        if template.is_none() {
            let eye_id = id.clone();
            let eye_label = if profile.hidden {
                t("connections_ui.show")
            } else {
                t("connections_ui.hide")
            };
            actions = actions.child(icon_button(
                p,
                SharedString::from(format!("conn-eye-{}", profile.id)),
                if profile.hidden { "eye" } else { "eye-slash" },
                IconButtonOptions {
                    tooltip: Some(eye_label.clone()),
                    aria_label: Some(eye_label),
                    group_hover: Some("conn-row"),
                    ..Default::default()
                },
                cx,
                move |this, _window, cx| {
                    cx.stop_propagation();
                    this.ui_toggle_blacklist(&eye_id.clone(), cx);
                },
            ));
        }
        if !profile.read_only {
            let del_id = id.clone();
            let del_name = name.clone();
            let del_label = t("connections_ui.delete");
            actions = actions.child(icon_button(
                p,
                SharedString::from(format!("conn-del-{}", profile.id)),
                "trash",
                IconButtonOptions {
                    icon_size: 14.0,
                    tooltip: Some(del_label.clone()),
                    aria_label: Some(del_label),
                    group_hover: Some("conn-row"),
                    ..Default::default()
                },
                cx,
                move |this, _window, cx| {
                    cx.stop_propagation();
                    this.ui_ask_delete_profile(&del_id.clone(), del_name.clone(), cx);
                },
            ));
        }
        row = row.child(actions);
        if profile.error_count > 0 || profile.warning_count > 0 {
            let color = if profile.error_count > 0 {
                p.danger
            } else {
                p.warning
            };
            row = row.child(icon("alert", 14.0, color));
        }
        if let Some(profile_badge) = profile.badge {
            row = row.child(match profile_badge {
                UiBadge::Ssh => {
                    badge(t("connections_ui.badge_ssh"), p.bg_active, p.text_primary, p)
                }
                UiBadge::Serial => {
                    badge(t("connections_ui.badge_serial"), p.success, p.text_inverse, p)
                }
                UiBadge::Telnet => {
                    badge(t("connections_ui.badge_telnet"), p.info, p.text_inverse, p)
                }
            });
        }
        row.into_any_element()
    }

    fn render_ui_advanced_tab_real(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let global = self.ui_global_profiles_ui();
        let recent_input = self.ui_text_input(p, "advanced.show_recent", 36., false);
        let mut row_recent = FormRow::new(t("connections_ui.advanced_recent"))
            .description(t("connections_ui.advanced_recent_desc"))
            .width(MODAL_CONTROL_W)
            .control(div().w(rp(MODAL_CONTROL_W)).child(recent_input));
        if let Some(error) = self.connections_ui.advanced_recent_error.clone() {
            row_recent = row_recent.errors(vec![(error, true)]);
        }
        let row_recent = row_recent.render(p);

        let show_builtin = global.show_builtin;
        let builtin_toggle = toggle_switch(
            "ui-advanced-builtin",
            p,
            show_builtin,
            cx,
            |this, cx| {
                let next = !this.ui_global_profiles_ui().show_builtin;
                this.ui_patch_global(
                    cx,
                    vec![FieldPatch::bool("profiles.show_builtin", next)],
                    true,
                );
                this.rebuild_picker_items();
            },
        );
        let row_builtin = FormRow::new(t("connections_ui.advanced_builtin"))
            .description(t("connections_ui.advanced_builtin_desc"))
            .width(MODAL_CONTROL_W)
            .control(builtin_toggle)
            .render(p);

        let ident_value = match global.terminal_identification.as_deref() {
            Some("cygwin") => t("connections_ui.ident_cygwin"),
            _ => t("connections_ui.ident_wt"),
        };
        let ident = self.ui_select_control(
            p,
            "ui-select-TerminalId",
            ident_value,
            MODAL_CONTROL_W,
            DropdownKind::TerminalId,
            false,
            cx,
        );
        let row_ident = if cfg!(target_os = "windows") {
            FormRow::new(t("connections_ui.advanced_ident"))
                .description(t("connections_ui.advanced_ident_desc"))
                .width(MODAL_CONTROL_W)
                .control(ident)
                .render(p)
        } else {
            div().into_any_element()
        };

        let quick_value = match global.default_quick_connect.as_deref() {
            Some("telnet") => t("connections.badge.telnet"),
            Some("serial") => t("connections.badge.serial"),
            _ => t("connections.badge.ssh"),
        };
        let quick = self.ui_select_control(
            p,
            "ui-select-QuickConnect",
            quick_value,
            MODAL_CONTROL_W,
            DropdownKind::QuickConnect,
            false,
            cx,
        );
        let row_quick = FormRow::new(t("connections_ui.advanced_quick"))
            .description(t("connections_ui.advanced_quick_desc"))
            .width(MODAL_CONTROL_W)
            .control(quick)
            .render(p);

        let defaults_header = div()
            .flex()
            .flex_col()
            .gap(rp(2.))
            .w_full()
            .mt(rp(12.))
            .mb(rp(12.))
            .child(
                div()
                    .text_size(p.text(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(SharedString::from(t("connections_ui.defaults_title"))),
            )
            .child(
                div()
                    .text_size(p.text(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("connections_ui.defaults_desc"))),
            );

        let providers = [
            (UiKind::Local, "conn-def-local", "connections_ui.provider_local"),
            (UiKind::Ssh, "conn-def-ssh", "connections_ui.provider_ssh"),
            (
                UiKind::Serial,
                "conn-def-serial",
                "connections_ui.provider_serial",
            ),
            (
                UiKind::Telnet,
                "conn-def-telnet",
                "connections_ui.provider_telnet",
            ),
            (UiKind::Wsl, "conn-def-wsl", "connections_ui.provider_wsl"),
        ];
        let mut rows: Vec<AnyElement> = Vec::new();
        for (kind, group_name, key) in providers {
            let label = t(key);
            let kind_id = kind.id();
            let restore_label = t("connections_ui.restore_defaults");
            let restore = icon_button(
                p,
                SharedString::from(format!("ui-default-restore-{}", kind_id)),
                "trash",
                IconButtonOptions {
                    width: 26.0,
                    height: 26.0,
                    tooltip: Some(restore_label.clone()),
                    aria_label: Some(restore_label),
                    group_hover: Some(group_name),
                    ..Default::default()
                },
                cx,
                move |this, _window, cx| {
                    cx.stop_propagation();
                    this.ui_patch_global(
                        cx,
                        vec![FieldPatch::remove(format!("profiles.defaults.{kind_id}"))],
                        true,
                    );
                },
            );
            let def_row_id = SharedString::from(format!("ui-default-row-{}", kind_id));
            rows.push(
                div()
                    .id(def_row_id.clone())
                    .accessibility_id(def_row_id)
                    .test_support()
                    .group(group_name)
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .flex()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .h(rp(42.))
                    .px(rp(14.))
                    .rounded(rp(RADIUS_MD))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.connections_ui.group_modal = None;
                        this.ui_open_defaults_modal(kind, DefaultsTarget::Global, cx);
                    }))
                    .child(
                        div()
                            .text_size(p.text(14.))
                            .text_color(p.text_primary)
                            .child(SharedString::from(label)),
                    )
                    .child(restore)
                    .into_any_element(),
            );
        }
        let defaults_list = div()
            .flex()
            .flex_col()
            .w_full()
            .py(rp(4.))
            .rounded(rp(RADIUS_LG))
            .bg(p.bg_surface)
            .border_1()
            .border_color(p.border_subtle)
            .children(rows);

        div()
            .id("connections-advanced-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(rp(0.))
            .w_full()
            .pt(rp(4.))
            .overflow_y_scroll()
            .child(row_recent)
            .child(row_builtin)
            .child(row_ident)
            .child(row_quick)
            .child(defaults_header)
            .child(defaults_list)
            .child(div().h(rp(24.)))
            .into_any_element()
    }

    fn render_ui_picker_layer_real(
        &mut self,
        p: &Palette,
        vw: f32,
        vh: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entries = self.ui_picker_filtered_entries();
        let selected = self
            .connections_ui
            .picker_selected
            .min(entries.len().saturating_sub(1));
        let scale = self.ui_scale_factor();
        let width = (PICKER_W * scale).min((vw - 32.0 * scale).max(320.0 * scale));
        let height = (vh - 48.0 * scale).clamp(360.0 * scale, 760.0 * scale);
        let left = ((vw - width) / 2.0).max(8.0);
        let top = ((vh - height) / 2.0).max(12.0);
        let theme = self.theme.clone();
        let search_input = self.ui_input("picker.search");
        let search = input_box_styled(
            p,
            search_input,
            InputBoxStyle {
                id: Some(SharedString::from("cu-input:picker.search")),
                height: 46.0,
                text_size: 15.0 / 13.0,
                accent: true,
                ..Default::default()
            },
        );

        let mut list_children: Vec<AnyElement> = Vec::new();
        let mut last_section: Option<PickerSection> = None;
        let mut rendered_any = false;
        for (idx, entry) in entries.iter().enumerate() {
            if last_section != Some(entry.section) {
                last_section = Some(entry.section);
                let header_key = match entry.section {
                    PickerSection::Template => "connections_ui.picker_template",
                    PickerSection::Existing => "connections_ui.picker_duplicate",
                };
                list_children.push(
                    div()
                        .px(rp(16.))
                        .pt(rp(12.))
                        .pb(rp(8.))
                        .text_size(p.text(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_primary)
                        .child(SharedString::from(t(header_key)))
                        .into_any_element(),
                );
            }
            rendered_any = true;
            let is_selected = idx == selected;
            let text_color = if is_selected {
                p.text_inverse
            } else {
                p.text_primary
            };
            let desc_color = if is_selected {
                p.text_inverse
            } else {
                p.text_muted
            };
            let picker_row_id = SharedString::from(format!("connections-picker-row-{idx}"));
            let mut row = div()
                .id(picker_row_id.clone())
                .accessibility_id(picker_row_id)
                .test_support()
                .role(Role::Button)
                .aria_label(entry.title.clone())
                .aria_selected(is_selected)
                .flex()
                .items_center()
                .gap(rp(8.))
                .w_full()
                .h(rp(34.))
                .px(rp(10.))
                .rounded(rp(RADIUS_MD))
                .cursor_pointer()
                .bg(if is_selected { p.accent } else { p.bg_elevated })
                .hover(move |s| {
                    if is_selected {
                        s
                    } else {
                        s.bg(p.bg_hover)
                    }
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.connections_ui.picker_selected = idx;
                    this.ui_picker_confirm(idx, cx);
                }))
                .child(shell_badge(
                    entry.icon,
                    16.0,
                    Some(&theme),
                    None,
                    None,
                ))
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w(rp(310.))
                        .truncate()
                        .text_size(p.text(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(text_color)
                        .child(SharedString::from(entry.title.clone())),
                );
            if !entry.description.is_empty() {
                row = row.child(
                    div()
                        .flex_1()
                        .min_w(rp(0.))
                        .truncate()
                        .text_size(p.text(13.))
                        .text_color(desc_color)
                        .child(SharedString::from(entry.description.clone())),
                );
            } else {
                row = row.child(div().flex_1());
            }
            if let Some(entry_badge) = entry.badge {
                if !is_selected {
                    row = row.child(match entry_badge {
                        UiBadge::Ssh => badge(
                            t("connections_ui.badge_ssh"),
                            p.bg_active,
                            p.text_primary,
                            p,
                        ),
                        UiBadge::Serial => badge(
                            t("connections_ui.badge_serial"),
                            p.success,
                            p.text_inverse,
                            p,
                        ),
                        UiBadge::Telnet => badge(
                            t("connections_ui.badge_telnet"),
                            p.info,
                            p.text_inverse,
                            p,
                        ),
                    });
                }
            }
            if is_selected {
                row = row.child(key_badge(p, "ENTER", Some("arrow-right")));
            }
            list_children.push(row.into_any_element());
        }
        if !rendered_any {
            list_children.push(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(rp(120.))
                    .text_size(p.text(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("picker.no_matching")))
                    .into_any_element(),
            );
        }

        let card = elevated_panel(p)
            .id("connections-picker")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(search)
            .child(
                div()
                    .id("connections-picker-list")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(rp(0.))
                    .overflow_y_scroll()
                    .px(rp(8.))
                    .pb(rp(8.))
                    .children(list_children),
            );

        overlay_backdrop(vw, vh, false)
            .id("connections-picker-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.connections_ui.picker_open = false;
                    this.connections_ui.picker_selected = 0;
                    cx.notify();
                }),
            )
            .child(card)
            .into_any_element()
    }

    fn ui_ssh_general_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        let mode = modal.connection_mode;
        let mode_label = t(mode.label_key());
        let connection_field = modal_field(
            p,
            t("connections_ui.ssh_options.connection"),
            self.ui_select_control(
                p,
                "ui-select-ConnectionMode",
                mode_label,
                104.,
                DropdownKind::ConnectionMode,
                false,
                cx,
            ),
        );
        let mut connection_row = div()
            .flex()
            .items_start()
            .gap(rp(8.))
            .w_full()
            .child(
                div()
                    .w(rp(104.))
                    .flex_shrink_0()
                    .child(connection_field),
            );
        if mode == UiConnMode::ProxyCommand {
            connection_row = connection_row.child(div().flex_1().min_w(rp(0.)).child(modal_field(
                p,
                t("connections_ui.ssh_options.proxy_command"),
                self.ui_text_input(p, "modal.proxy_command", 36., false),
            )));
        } else {
            connection_row = connection_row
                .child(
                    div().flex_1().min_w(rp(0.)).child(modal_field(
                        p,
                        t("connections_ui.ssh_options.host"),
                        self.ui_text_input(p, "modal.host", 36., false),
                    )),
                )
                .child(
                    div().w(rp(110.)).flex_shrink_0().child(modal_field(
                        p,
                        t("connections_ui.ssh_options.port"),
                        self.ui_text_input(p, "modal.port", 36., false),
                    )),
                );
        }
        rows.push(connection_row.into_any_element());
        if mode == UiConnMode::Socks || mode == UiConnMode::Http {
            let (host_key, host_label, port_key, port_label, placeholder) = if mode == UiConnMode::Socks {
                (
                    "modal.socks_host",
                    t("connections_ui.ssh_options.socks_host"),
                    "modal.socks_port",
                    t("connections_ui.ssh_options.socks_port"),
                    "5000",
                )
            } else {
                (
                    "modal.http_host",
                    t("connections_ui.ssh_options.http_host"),
                    "modal.http_port",
                    t("connections_ui.ssh_options.http_port"),
                    "5000",
                )
            };
            rows.push(
                div()
                    .flex()
                    .items_start()
                    .gap(rp(8.))
                    .w_full()
                    .child(div().flex_1().min_w(rp(0.)).child(modal_field(
                        p,
                        host_label,
                        self.ui_text_input(p, host_key, 36., false),
                    )))
                    .child(div().w(rp(110.)).flex_shrink_0().child(modal_field(
                        p,
                        port_label,
                        self.ui_text_input(p, port_key, 36., false),
                    )))
                    .into_any_element(),
            );
            let _ = placeholder;
        }
        if mode == UiConnMode::JumpHost {
            let jump_name = self
                .profile_summaries
                .iter()
                .find(|s| s.id == modal.jump_host_id)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| t("connections_ui.ssh_options.select"));
            let jump_control = self.ui_select_control(
                p,
                "ui-select-JumpHost",
                jump_name,
                MODAL_W - 2. * MODAL_PAD_X - MODAL_LEFT_W - MODAL_GAP,
                DropdownKind::JumpHost,
                false,
                cx,
            );
            rows.push(
                modal_field(
                    p,
                    t("connections_ui.ssh_options.jump_host"),
                    jump_control,
                )
                .into_any_element(),
            );
        }
        rows.push(
            modal_field(
                p,
                t("connections_ui.ssh_options.username"),
                self.ui_text_input(p, "modal.username", 36., false),
            )
            .into_any_element(),
        );

        let auth_options = [
            (
                UiAuth::Auto,
                "connections_ui.ssh_options.auth_auto",
                "lightbulb",
                "auto",
            ),
            (
                UiAuth::Password,
                "connections_ui.ssh_options.auth_password",
                "font",
                "password",
            ),
            (
                UiAuth::Key,
                "connections_ui.ssh_options.auth_key",
                "key",
                "key",
            ),
            (
                UiAuth::Agent,
                "connections_ui.ssh_options.auth_agent",
                "user-secret",
                "agent",
            ),
            (
                UiAuth::Interactive,
                "connections_ui.ssh_options.auth_interactive",
                "keyboard",
                "interactive",
            ),
        ];
        let mut auth_group = div()
            .flex()
            .items_center()
            .w_full()
            .h(rp(50.))
            .rounded(rp(RADIUS_MD))
            .border_1()
            .border_color(p.border_subtle)
            .overflow_hidden();
        for (idx, (auth, key, icon_name, id)) in auth_options.into_iter().enumerate() {
            let selected = modal.auth == auth;
            let auth_id = SharedString::from(format!("ui-auth-{id}"));
            let mut btn = div()
                .id(auth_id.clone())
                .accessibility_id(auth_id)
                .test_support()
                .role(Role::Button)
                .aria_label(t(key))
                .aria_selected(selected)
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(rp(4.))
                .flex_1()
                .h_full()
                .bg(if selected { p.bg_active } else { p.bg_surface })
                .cursor_pointer()
                .hover(|s| s.bg(p.bg_active))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    if let Some(m) = this.connections_ui.modal.as_mut() {
                        m.auth = auth;
                        m.password_editor_open = false;
                        m.error = None;
                    }
                    this.connections_ui.inputs.remove("modal.password");
                    this.connections_ui.sync_inputs = true;
                    cx.notify();
                }))
                .child(icon(
                    icon_name,
                    16.0,
                    if selected { p.text_primary } else { p.text_secondary },
                ))
                .child(
                    div()
                        .text_size(p.text(13.))
                        .line_height(p.text(17.))
                        .text_color(if selected {
                            p.text_primary
                        } else {
                            p.text_secondary
                        })
                        .child(SharedString::from(t(key))),
                );
            if idx + 1 < auth_options.len() {
                btn = btn.border_r_1().border_color(p.border_subtle);
            }
            auth_group = auth_group.child(btn);
        }
        rows.push(
            div()
                .flex()
                .flex_col()
                .gap(rp(6.))
                .w_full()
                .child(field_label(t("connections_ui.ssh_options.auth_method"), p))
                .child(auth_group)
                .into_any_element(),
        );

        if matches!(modal.auth, UiAuth::Auto | UiAuth::Password) {
            let saved = modal.has_saved_password;
            let label = if saved {
                t("connections_ui.ssh_options.forget")
            } else {
                t("connections_ui.ssh_options.set_password")
            };
            let desc = if saved {
                t("connections_ui.ssh_options.password_saved_hint")
            } else {
                t("connections_ui.ssh_options.password_save_hint")
            };
            let btn = button(
                p,
                "ui-ssh-password-button",
                label,
                ButtonOptions {
                    variant: if saved {
                        ButtonVariant::Danger
                    } else {
                        ButtonVariant::Primary
                    },
                    icon: Some(if saved { "trash" } else { "key" }),
                    ..Default::default()
                },
                cx,
                move |this, _window, cx| {
                    if saved {
                        this.ui_forget_password(cx);
                    } else {
                        this.ui_open_password_editor(cx);
                        this.connections_ui.sync_inputs = true;
                        cx.notify();
                    }
                },
            );
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(rp(16.))
                    .w_full()
                    .py(rp(2.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(rp(2.))
                            .flex_1()
                            .min_w(rp(0.))
                            .child(
                                div()
                                    .text_size(p.text(14.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text_primary)
                                    .child(SharedString::from(t(
                                        "connections_ui.ssh_options.password",
                                    ))),
                            )
                            .child(
                                div()
                                    .text_size(p.text(13.))
                                    .text_color(p.text_muted)
                                    .child(SharedString::from(desc)),
                            ),
                    )
                    .child(btn)
                    .into_any_element(),
            );
            if modal.password_editor_open {
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(rp(8.))
                        .w_full()
                        .child(
                            div()
                                .flex_1()
                                .min_w(rp(0.))
                                .child(self.ui_text_input(p, "modal.password", 36., false)),
                        )
                        .child(primary_button(
                            p,
                            "ui-ssh-password-save",
                            t("connection.ok"),
                            None,
                            true,
                            cx,
                            |this, window, cx| {
                                this.ui_set_password(window, cx);
                            },
                        ))
                        .child(secondary_button(
                            p,
                            "ui-ssh-password-cancel",
                            t("connection.cancel"),
                            None,
                            cx,
                            |this, window, cx| {
                                if let Some(entity) = this.connections_ui.inputs.get("modal.password") {
                                    entity.update(cx, |state, cx| {
                                        state.set_value(String::new(), window, cx)
                                    });
                                }
                                this.connections_ui.inputs.remove("modal.password");
                                if let Some(m) = this.connections_ui.modal.as_mut() {
                                    m.password_editor_open = false;
                                }
                                this.connections_ui.sync_inputs = true;
                                cx.notify();
                            },
                        ))
                        .into_any_element(),
                );
            }
        }

        if matches!(modal.auth, UiAuth::Auto | UiAuth::Key) {
            let mut col = div()
                .flex()
                .flex_col()
                .gap(rp(8.))
                .w_full()
                .child(field_label(t("connections_ui.ssh_options.private_keys"), p));
            for (idx, _) in modal.private_keys.iter().enumerate() {
                let key = format!("modal.privkey.{idx}");
                col = col.child(
                    div()
                        .id(SharedString::from(format!("ui-private-key-row-{idx}")))
                        .flex()
                        .items_center()
                        .gap(rp(6.))
                        .w_full()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(rp(20.))
                                .child(icon("key", 14.0, p.text_secondary)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(rp(0.))
                                .child(self.ui_text_input(p, &key, 34., true)),
                        )
                        .child(icon_button(
                            p,
                            SharedString::from(format!("ui-private-key-del-{idx}")),
                            "trash",
                            IconButtonOptions {
                                width: 32.0,
                                height: 34.0,
                                icon_size: 14.0,
                                tooltip: Some(t("connections_ui.delete")),
                                aria_label: Some(t("connections_ui.delete")),
                                ..Default::default()
                            },
                            cx,
                            move |this, _window, cx| {
                                if let Some(m) = this.connections_ui.modal.as_mut() {
                                    if idx < m.private_keys.len() {
                                        m.private_keys.remove(idx);
                                    }
                                }
                                this.connections_ui.sync_inputs = true;
                                cx.notify();
                            },
                        )),
                );
            }
            col = col.child(div().flex().child(secondary_button(
                p,
                "ui-ssh-add-key",
                t("connections_ui.ssh_options.add_private_key"),
                Some("plus"),
                cx,
                |this, _, cx| {
                    if let Some(m) = this.connections_ui.modal.as_mut() {
                        m.private_keys.push(String::new());
                    }
                    this.connections_ui.sync_inputs = true;
                    cx.notify();
                },
            )));
            rows.push(col.into_any_element());
        }
        rows
    }

    fn ui_ssh_ports_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        if !modal.forwards.is_empty() {
            let mut list = div().flex().flex_col().gap(rp(8.)).w_full();
            for (idx, fwd) in modal.forwards.iter().enumerate() {
                let kind_label = t(fwd.kind.label_key());
                let base = format!("modal.forward.{idx}");
                let host_key = format!("{base}.host");
                let port_key = format!("{base}.port");
                let target_host_key = format!("{base}.target_host");
                let target_port_key = format!("{base}.target_port");
                let desc_key = format!("{base}.description");
                let mut line = div()
                    .flex()
                    .items_center()
                    .gap(rp(4.))
                    .w_full()
                    .child(
                        div()
                            .w(rp(52.))
                            .flex_shrink_0()
                            .text_size(p.text(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(SharedString::from(kind_label)),
                    )
                    .child(
                        div()
                            .w(rp(118.))
                            .flex_shrink_0()
                            .child(self.ui_text_input(p, &host_key, 32., false)),
                    )
                    .child(
                        div()
                            .text_size(p.text(13.))
                            .text_color(p.text_muted)
                            .child(SharedString::from(":")),
                    )
                    .child(
                        div()
                            .w(rp(66.))
                            .flex_shrink_0()
                            .child(self.ui_text_input(p, &port_key, 32., false)),
                    );
                if fwd.kind == UiForwardType::Dynamic {
                    line = line
                        .child(
                            div()
                                .text_size(p.text(13.))
                                .text_color(p.text_muted)
                                .child(SharedString::from("→")),
                        )
                        .child(
                            div()
                                .text_size(p.text(13.))
                                .text_color(p.text_primary)
                                .child(SharedString::from(t("connections_ui.ports.socks_proxy"))),
                        );
                } else {
                    line = line
                        .child(
                            div()
                                .text_size(p.text(13.))
                                .text_color(p.text_muted)
                                .child(SharedString::from("→")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(rp(0.))
                                .child(self.ui_text_input(p, &target_host_key, 32., false)),
                        )
                        .child(
                            div()
                                .text_size(p.text(13.))
                                .text_color(p.text_muted)
                                .child(SharedString::from(":")),
                        )
                        .child(
                            div()
                                .w(rp(62.))
                                .flex_shrink_0()
                                .child(self.ui_text_input(p, &target_port_key, 32., false)),
                        );
                }
                line = line.child(icon_button(
                    p,
                    SharedString::from(format!("ui-forward-del-{idx}")),
                    "trash",
                    IconButtonOptions {
                        width: 30.0,
                        height: 32.0,
                        icon_size: 14.0,
                        tooltip: Some(t("connections_ui.delete")),
                        aria_label: Some(t("connections_ui.delete")),
                        ..Default::default()
                    },
                    cx,
                    move |this, _window, cx| {
                        if let Some(m) = this.connections_ui.modal.as_mut() {
                            if idx < m.forwards.len() {
                                m.forwards.remove(idx);
                            }
                        }
                        this.connections_ui.sync_inputs = true;
                        cx.notify();
                    },
                ));
                list = list
                    .child(line)
                    .child(div().w_full().child(self.ui_text_input(p, &desc_key, 30., false)));
            }
            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(rp(6.))
                    .w_full()
                    .p(rp(10.))
                    .rounded(rp(RADIUS_LG))
                    .bg(p.bg_surface)
                    .border_1()
                    .border_color(p.border_subtle)
                    .child(list)
                    .into_any_element(),
            );
        }
        rows.push(
            div()
                .text_size(p.text(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text_primary)
                .mt(rp(4.))
                .child(SharedString::from(t("connections_ui.ports.add_title")))
                .into_any_element(),
        );
        let dynamic = modal.new_forward_type == UiForwardType::Dynamic;
        let mut add_row = div()
            .flex()
            .items_center()
            .gap(rp(4.))
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w(rp(0.))
                    .child(self.ui_text_input(p, "modal.new_forward.host", 34., false)),
            )
            .child(
                div()
                    .text_size(p.text(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(":")),
            )
            .child(
                div()
                    .w(rp(66.))
                    .flex_shrink_0()
                    .child(self.ui_text_input(p, "modal.new_forward.port", 34., false)),
            );
        if dynamic {
            add_row = add_row
                .child(
                    div()
                        .text_size(p.text(13.))
                        .text_color(p.text_muted)
                        .child(SharedString::from("→")),
                )
                .child(
                    div().flex_1().min_w(rp(0.)).child(readonly_field(
                        p,
                        &t("connections_ui.ports.socks_proxy"),
                        "",
                        None,
                        34.0,
                        false,
                        false,
                    )),
                );
        } else {
            add_row = add_row
                .child(
                    div()
                        .text_size(p.text(13.))
                        .text_color(p.text_muted)
                        .child(SharedString::from("→")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(rp(0.))
                        .child(self.ui_text_input(p, "modal.new_forward.target_host", 34., false)),
                )
                .child(
                    div()
                        .text_size(p.text(13.))
                        .text_color(p.text_muted)
                        .child(SharedString::from(":")),
                )
                .child(
                    div()
                        .w(rp(62.))
                        .flex_shrink_0()
                        .child(self.ui_text_input(p, "modal.new_forward.target_port", 34., false)),
                );
        }
        rows.push(add_row.into_any_element());
        rows.push(
            div()
                .w_full()
                .child(self.ui_text_input(p, "modal.new_forward.description", 34., false))
                .into_any_element(),
        );
        let seg = segmented_control(
            p,
            "ui-forward-type",
            [
                UiForwardType::Local,
                UiForwardType::Remote,
                UiForwardType::Dynamic,
            ]
            .into_iter()
            .map(|kind| (t(kind.label_key()), modal.new_forward_type == kind))
            .collect(),
            cx,
            |this, idx, cx| {
                let kind = match idx {
                    0 => UiForwardType::Local,
                    1 => UiForwardType::Remote,
                    _ => UiForwardType::Dynamic,
                };
                if let Some(m) = this.connections_ui.modal.as_mut() {
                    m.new_forward_type = kind;
                }
                cx.notify();
            },
        );
        rows.push(
            div()
                .flex()
                .items_center()
                .justify_between()
                .w_full()
                .mt(rp(2.))
                .child(div().w(rp(240.)).child(seg))
                .child(primary_button(
                    p,
                    "ui-forward-add",
                    t("connections_ui.ports.forward"),
                    Some("check"),
                    true,
                    cx,
                    |this, _, cx| this.ui_add_forward(cx),
                ))
                .into_any_element(),
        );
        rows
    }

    fn ui_ssh_advanced_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        vec![
            FormRow::new(t("connections_ui.advanced.x11"))
                .width(MODAL_CONTROL_W)
                .control(ui_toggle_modal(p, "ui-ssh-x11", modal.x11, |m| {
                    m.x11 = !m.x11;
                }, cx))
                .render(p),
            FormRow::new(t("connections_ui.advanced.agent_forward"))
                .width(MODAL_CONTROL_W)
                .control(ui_toggle_modal(
                    p,
                    "ui-ssh-agent-forward",
                    modal.agent_forward,
                    |m| {
                        m.agent_forward = !m.agent_forward;
                    },
                    cx,
                ))
                .render(p),
            FormRow::new(t("connections_ui.advanced.skip_banner"))
                .description(t("connections_ui.advanced.skip_banner_desc"))
                .width(MODAL_CONTROL_W)
                .control(ui_toggle_modal(
                    p,
                    "ui-ssh-skip-banner",
                    modal.skip_banner,
                    |m| {
                        m.skip_banner = !m.skip_banner;
                    },
                    cx,
                ))
                .render(p),
            FormRow::new(t("connections_ui.advanced.reuse_session"))
                .description(t("connections_ui.advanced.reuse_session_desc"))
                .width(MODAL_CONTROL_W)
                .control(ui_toggle_modal(
                    p,
                    "ui-ssh-reuse-session",
                    modal.reuse_session,
                    |m| {
                        m.reuse_session = !m.reuse_session;
                    },
                    cx,
                ))
                .render(p),
            FormRow::new(t("connections_ui.advanced.remember_cwd"))
                .description(t("connections_ui.advanced.remember_cwd_desc"))
                .width(MODAL_CONTROL_W)
                .control(ui_toggle_modal(
                    p,
                    "ui-ssh-remember-cwd",
                    modal.remember_cwd,
                    |m| {
                        m.remember_cwd = !m.remember_cwd;
                    },
                    cx,
                ))
                .render(p),
            FormRow::new(t("connections_ui.advanced.terminal_type"))
                .description(t("connections_ui.advanced.terminal_type_desc"))
                .width(MODAL_CONTROL_W)
                .control(self.ui_text_input(p, "modal.term", 36., false))
                .render(p),
            FormRow::new(t("connections_ui.advanced.keepalive_interval"))
                .width(MODAL_CONTROL_W)
                .control(self.ui_text_input(p, "modal.keepalive_interval", 36., false))
                .render(p),
            FormRow::new(t("connections_ui.advanced.keepalive_count"))
                .width(MODAL_CONTROL_W)
                .control(self.ui_text_input(p, "modal.keepalive_count", 36., false))
                .render(p),
            FormRow::new(t("connections_ui.advanced.ready_timeout"))
                .width(MODAL_CONTROL_W)
                .control(self.ui_text_input(p, "modal.ready_timeout", 36., false))
                .render(p),
        ]
    }

    fn ui_ssh_ciphers_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        for (title_key, all) in [
            ("connections_ui.ciphers.ciphers", CIPHERS),
            ("connections_ui.ciphers.kex", KEX_ALGS),
            ("connections_ui.ciphers.hmac", HMAC_ALGS),
            ("connections_ui.ciphers.host_key", HOSTKEY_ALGS),
            ("connections_ui.ciphers.compression", COMPRESSION_ALGS),
        ] {
            let mut checks = div().flex().flex_col().gap(rp(2.)).w_full();
            for alg in all {
                let alg_name = (*alg).to_string();
                let checked = modal.checked_algs.contains(*alg);
                let id = SharedString::from(format!(
                    "ui-alg-{}",
                    alg_name.replace('@', "_").replace('.', "_").replace('-', "_")
                ));
                let toggle = checkbox(
                    p,
                    id,
                    alg_name.clone(),
                    checked,
                    cx,
                    move |this, _window, _cx| {
                        if let Some(m) = this.connections_ui.modal.as_mut() {
                            if m.checked_algs.contains(&alg_name) {
                                m.checked_algs.remove(&alg_name);
                            } else {
                                m.checked_algs.insert(alg_name.clone());
                            }
                        }
                    },
                );
                checks = checks.child(toggle);
            }
            rows.push(
                div()
                    .flex()
                    .items_start()
                    .gap(rp(12.))
                    .w_full()
                    .py(rp(4.))
                    .child(
                        div()
                            .w(rp(120.))
                            .flex_shrink_0()
                            .child(field_label(t(title_key), p)),
                    )
                    .child(div().flex_1().min_w(rp(0.)).child(checks))
                    .into_any_element(),
            );
        }
        rows
    }

    fn ui_colors_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let current = if modal.theme.trim().is_empty() {
            t("connections_ui.colors.default")
        } else {
            self.theme_registry
                .get(modal.theme.trim())
                .map(|def| def.name.clone())
                .unwrap_or_else(|| modal.theme.clone())
        };
        let control = self.ui_select_control(
            p,
            "ui-select-Theme",
            current,
            MODAL_CONTROL_W,
            DropdownKind::Theme,
            false,
            cx,
        );
        vec![
            FormRow::new(t("connections_ui.colors.scheme"))
                .width(MODAL_CONTROL_W)
                .control(control)
                .render(p),
        ]
    }

    fn ui_login_scripts_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut col = div().flex().flex_col().gap(rp(6.)).w_full();
        for (idx, script) in modal.scripts.iter().enumerate() {
            let expect_key = format!("modal.script.{idx}.expect");
            let send_key = format!("modal.script.{idx}.send");
            let menu_kind = DropdownKind::ScriptMenu(idx);
            let open = self.connections_ui.dropdown == Some(menu_kind);
            let anchors = self.connections_ui.anchors.clone();
            let cog = div()
                .on_children_prepainted(move |bounds, _window, _cx| {
                    if let Some(b) = bounds.first() {
                        anchors.borrow_mut().insert(menu_kind, *b);
                    }
                })
                .child(icon_button(
                    p,
                    SharedString::from(format!("ui-script-menu-{idx}")),
                    "gear",
                    IconButtonOptions {
                        width: 30.0,
                        height: 34.0,
                        icon_size: 14.0,
                        tooltip: Some(t("connections_ui.scripts.options")),
                        aria_label: Some(t("connections_ui.scripts.options")),
                        outlined: open,
                        ..Default::default()
                    },
                    cx,
                    move |this, _window, cx| {
                        this.connections_ui.dropdown = if this.connections_ui.dropdown == Some(menu_kind) {
                            None
                        } else {
                            Some(menu_kind)
                        };
                        cx.notify();
                    },
                ));
            let mut row = div()
                .flex()
                .items_center()
                .gap(rp(4.))
                .w_full()
                .child(
                    div()
                        .flex_1()
                        .min_w(rp(0.))
                        .child(self.ui_text_input(p, &expect_key, 34., true)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(rp(0.))
                        .child(self.ui_text_input(p, &send_key, 34., true)),
                )
                .child(cog)
                .child(icon_button(
                    p,
                    SharedString::from(format!("ui-script-del-{idx}")),
                    "trash",
                    IconButtonOptions {
                        width: 30.0,
                        height: 34.0,
                        icon_size: 14.0,
                        tooltip: Some(t("connections_ui.delete")),
                        aria_label: Some(t("connections_ui.delete")),
                        ..Default::default()
                    },
                    cx,
                    move |this, _window, cx| {
                        if let Some(m) = this.connections_ui.modal.as_mut() {
                            if idx < m.scripts.len() {
                                m.scripts.remove(idx);
                            }
                        }
                        this.connections_ui.sync_inputs = true;
                        cx.notify();
                    },
                ));
            if script.is_regex || script.optional {
                let mut badges = div().flex().items_center().gap(rp(4.)).child(
                    div().text_size(p.text(13.)).text_color(p.text_muted).child(
                        SharedString::from(if script.is_regex {
                            t("connections_ui.scripts.regex")
                        } else {
                            String::new()
                        }),
                    ),
                );
                if script.optional {
                    badges = badges.child(
                        div()
                            .text_size(p.text(13.))
                            .text_color(p.text_muted)
                            .child(SharedString::from(t("connections_ui.scripts.optional"))),
                    );
                }
                row = row.child(badges);
            }
            col = col.child(row);
        }
        col = col.child(div().flex().child(secondary_button(
            p,
            "ui-script-add",
            t("connections_ui.scripts.new_item"),
            Some("plus"),
            cx,
            |this, _, cx| {
                if let Some(m) = this.connections_ui.modal.as_mut() {
                    m.scripts.push(UiScript {
                        expect: String::new(),
                        send: String::new(),
                        is_regex: false,
                        optional: false,
                    });
                }
                this.connections_ui.sync_inputs = true;
                cx.notify();
            },
        )));
        rows.push(col.into_any_element());
        rows
    }

    fn ui_input_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let backspace_label = t(modal.backspace.label_key());
        let backspace_control = self.ui_select_control(
            p,
            "ui-select-Backspace",
            backspace_label,
            MODAL_CONTROL_W,
            DropdownKind::Backspace,
            false,
            cx,
        );
        vec![FormRow::new(t("connections_ui.input.backspace"))
            .width(MODAL_CONTROL_W)
            .control(backspace_control)
            .render(p)]
    }

    fn ui_serial_general_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = vec![div()
            .flex()
            .items_start()
            .gap(rp(12.))
            .w_full()
            .child(
                div().flex_1().min_w(rp(0.)).child(modal_field(
                    p,
                    t("connections_ui.serial_options.device"),
                    self.ui_text_input(p, "modal.device", 36., false),
                )),
            )
            .child(
                div().flex_1().min_w(rp(0.)).child(modal_field(
                    p,
                    t("connections_ui.serial_options.baud"),
                    self.ui_text_input(p, "modal.baud", 36., false),
                )),
            )
            .into_any_element()];
        rows.extend(self.ui_stream_processing_rows(modal, p, cx));
        rows
    }

    fn ui_stream_processing_rows(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let input_mode = self.ui_select_control(
            p,
            "ui-select-InputMode",
            t(modal.input_mode.label_key()),
            MODAL_CONTROL_W,
            DropdownKind::InputMode,
            false,
            cx,
        );
        let input_newlines = self.ui_select_control(
            p,
            "ui-select-InputNewlines",
            newline_label(modal.input_newlines),
            MODAL_CONTROL_W,
            DropdownKind::InputNewlines,
            false,
            cx,
        );
        let output_mode = self.ui_select_control(
            p,
            "ui-select-OutputMode",
            t(modal.output_mode.label_key()),
            MODAL_CONTROL_W,
            DropdownKind::OutputMode,
            false,
            cx,
        );
        let output_newlines = self.ui_select_control(
            p,
            "ui-select-OutputNewlines",
            newline_label(modal.output_newlines),
            MODAL_CONTROL_W,
            DropdownKind::OutputNewlines,
            false,
            cx,
        );
        vec![
            FormRow::new(t("connections_ui.serial_options.input_mode"))
                .width(MODAL_CONTROL_W)
                .control(input_mode)
                .render(p),
            FormRow::new(t("connections_ui.serial_options.input_newlines"))
                .width(MODAL_CONTROL_W)
                .control(input_newlines)
                .render(p),
            FormRow::new(t("connections_ui.serial_options.output_mode"))
                .width(MODAL_CONTROL_W)
                .control(output_mode)
                .render(p),
            FormRow::new(t("connections_ui.serial_options.output_newlines"))
                .width(MODAL_CONTROL_W)
                .control(output_newlines)
                .render(p),
        ]
    }

    fn ui_serial_advanced_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let parity_label = t(modal.parity.label_key());
        let parity_select = self.ui_select_control(
            p,
            "ui-select-Parity",
            parity_label,
            MODAL_CONTROL_W,
            DropdownKind::Parity,
            false,
            cx,
        );
        vec![
            FormRow::new(t("connections_ui.serial_options.data_bits"))
                .width(MODAL_CONTROL_W)
                .control(self.ui_text_input(p, "modal.data_bits", 36., false))
                .render(p),
            FormRow::new(t("connections_ui.serial_options.stop_bits"))
                .width(MODAL_CONTROL_W)
                .control(self.ui_text_input(p, "modal.stop_bits", 36., false))
                .render(p),
            FormRow::new(t("connections_ui.serial_options.parity"))
                .width(MODAL_CONTROL_W)
                .control(parity_select)
                .render(p),
            FormRow::new(t("connections_ui.serial_options.rtscts"))
                .width(MODAL_CONTROL_W)
                .control(ui_toggle_modal(
                    p,
                    "ui-serial-rtscts",
                    modal.rtscts,
                    |m| {
                        m.rtscts = !m.rtscts;
                        if m.rtscts {
                            m.xon = false;
                        }
                    },
                    cx,
                ))
                .render(p),
            FormRow::new(t("connections_ui.serial_options.xon"))
                .width(MODAL_CONTROL_W)
                .control(ui_toggle_modal(
                    p,
                    "ui-serial-xon",
                    modal.xon,
                    |m| {
                        m.xon = !m.xon;
                        if m.xon {
                            m.rtscts = false;
                        }
                    },
                    cx,
                ))
                .render(p),
            FormRow::new(t("connections_ui.serial_options.xoff"))
                .width(MODAL_CONTROL_W)
                .control(ui_toggle_modal(
                    p,
                    "ui-serial-xoff",
                    modal.xoff,
                    |m| {
                        m.xoff = !m.xoff;
                    },
                    cx,
                ))
                .render(p),
            FormRow::new(t("connections_ui.serial_options.xany"))
                .width(MODAL_CONTROL_W)
                .control(ui_toggle_modal(
                    p,
                    "ui-serial-xany",
                    modal.xany,
                    |m| {
                        m.xany = !m.xany;
                    },
                    cx,
                ))
                .render(p),
            FormRow::new(t("connections_ui.serial_options.slow_feed"))
                .description(t("connections_ui.serial_options.slow_feed_desc"))
                .width(MODAL_CONTROL_W)
                .control(ui_toggle_modal(
                    p,
                    "ui-serial-slow-feed",
                    modal.slow_feed,
                    |m| {
                        m.slow_feed = !m.slow_feed;
                    },
                    cx,
                ))
                .render(p),
        ]
    }

    fn ui_telnet_general_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = vec![
            modal_field(
                p,
                t("connections_ui.ssh_options.host"),
                self.ui_text_input(p, "modal.host", 36., false),
            )
            .into_any_element(),
            modal_field(
                p,
                t("connections_ui.ssh_options.port"),
                self.ui_text_input(p, "modal.port", 36., false),
            )
            .into_any_element(),
        ];
        rows.extend(self.ui_stream_processing_rows(modal, p, cx));
        rows
    }

    fn ui_env_editor_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut rows = div().flex().flex_col().gap(rp(8.)).w_full();
        for (idx, _) in modal.env.iter().enumerate() {
            let key_field = format!("modal.env.{idx}.key");
            let value_field = format!("modal.env.{idx}.value");
            rows = rows.child(
                div()
                    .id(SharedString::from(format!("ui-env-row-{idx}")))
                    .flex()
                    .items_center()
                    .gap(rp(6.))
                    .w_full()
                    .child(
                        div()
                            .w(rp(130.))
                            .flex_shrink_0()
                            .child(self.ui_text_input(p, &key_field, 36., true)),
                    )
                    .child(
                        div()
                            .text_size(p.text(13.))
                            .text_color(p.text_muted)
                            .child(SharedString::from("=")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(rp(0.))
                            .child(self.ui_text_input(p, &value_field, 36., true)),
                    )
                    .child(icon_button(
                        p,
                        SharedString::from(format!("ui-env-del-{idx}")),
                        "trash",
                        IconButtonOptions {
                            width: 34.0,
                            height: 36.0,
                            icon_size: 14.0,
                            outlined: true,
                            tooltip: Some(t("connections_ui.delete")),
                            aria_label: Some(t("connections_ui.delete")),
                            ..Default::default()
                        },
                        cx,
                        move |this, _window, cx| {
                            if let Some(m) = this.connections_ui.modal.as_mut() {
                                if idx < m.env.len() {
                                    m.env.remove(idx);
                                }
                            }
                            this.connections_ui.sync_inputs = true;
                            cx.notify();
                        },
                    )),
            );
        }
        let add_row = div()
            .flex()
            .items_center()
            .justify_between()
            .w_full()
            .mt(rp(2.))
            .child(div().flex().child(secondary_button(
                p,
                "ui-env-add",
                t("connections_ui.local.add"),
                Some("plus"),
                cx,
                |this, _, cx| {
                    if let Some(m) = this.connections_ui.modal.as_mut() {
                        m.env.push((String::new(), String::new()));
                    }
                    this.connections_ui.sync_inputs = true;
                    cx.notify();
                },
            )))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rp(4.))
                    .text_size(p.text(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("connections_ui.local.substitutions")))
                    .child(SharedString::from(t("connections_ui.local.example")))
                    .child(
                        div()
                            .text_color(p.text_muted)
                            .child(SharedString::from(t("connections_ui.local.extend_path"))),
                    ),
            );
        rows.child(add_row).into_any_element()
    }

    fn ui_local_general_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        if !modal.local_argv_mode {
            let prefix = icon_button(
                p,
                "ui-local-switch-argv",
                "caret-right",
                IconButtonOptions {
                    width: 36.0,
                    height: 36.0,
                    icon_size: 14.0,
                    outlined: true,
                    aria_label: Some("argv".to_string()),
                    ..Default::default()
                },
                cx,
                |this, _window, cx| {
                    this.ui_collect_inputs_into_modal(cx);
                    if let Some(m) = this.connections_ui.modal.as_mut() {
                        let tokens = split_command_line(m.local_command.trim());
                        if !tokens.is_empty() {
                            m.local_program = tokens[0].clone();
                            m.local_args = tokens[1..].to_vec();
                        }
                        m.local_argv_mode = true;
                    }
                    this.connections_ui.sync_inputs = true;
                    cx.notify();
                },
            );
            rows.push(
                modal_field(
                    p,
                    t("connections_ui.local.command_line"),
                    div()
                        .flex()
                        .items_center()
                        .gap(rp(6.))
                        .w_full()
                        .child(prefix)
                        .child(
                            div()
                                .flex_1()
                                .min_w(rp(0.))
                                .child(self.ui_text_input(p, "modal.local_command", 36., true)),
                        ),
                )
                .into_any_element(),
            );
        } else {
            let prefix = icon_button(
                p,
                "ui-local-switch-command",
                "caret-down",
                IconButtonOptions {
                    width: 36.0,
                    height: 36.0,
                    icon_size: 14.0,
                    outlined: true,
                    aria_label: Some("command".to_string()),
                    ..Default::default()
                },
                cx,
                |this, _window, cx| {
                    this.ui_collect_inputs_into_modal(cx);
                    if let Some(m) = this.connections_ui.modal.as_mut() {
                        m.local_command = join_command_line(&m.local_program, &m.local_args);
                        m.local_argv_mode = false;
                    }
                    this.connections_ui.sync_inputs = true;
                    cx.notify();
                },
            );
            rows.push(
                modal_field(
                    p,
                    t("connections_ui.local.program"),
                    div()
                        .flex()
                        .items_center()
                        .gap(rp(6.))
                        .w_full()
                        .child(prefix)
                        .child(
                            div()
                                .flex_1()
                                .min_w(rp(0.))
                                .child(self.ui_text_input(p, "modal.local_program", 36., true)),
                        ),
                )
                .into_any_element(),
            );
            let mut args_col = div()
                .flex()
                .flex_col()
                .gap(rp(6.))
                .w_full()
                .child(field_label(t("connections_ui.local.arguments"), p));
            for (idx, _) in modal.local_args.iter().enumerate() {
                let key = format!("modal.local_arg.{idx}");
                args_col = args_col.child(
                    div()
                        .id(SharedString::from(format!("ui-local-arg-{idx}")))
                        .flex()
                        .items_center()
                        .gap(rp(6.))
                        .w_full()
                        .child(
                            div()
                                .flex_1()
                                .min_w(rp(0.))
                                .child(self.ui_text_input(p, &key, 36., true)),
                        )
                        .child(icon_button(
                            p,
                            SharedString::from(format!("ui-local-arg-del-{idx}")),
                            "trash",
                            IconButtonOptions {
                                width: 34.0,
                                height: 36.0,
                                icon_size: 14.0,
                                outlined: true,
                                aria_label: Some(t("connections_ui.delete")),
                                ..Default::default()
                            },
                            cx,
                            move |this, _window, cx| {
                                if let Some(m) = this.connections_ui.modal.as_mut() {
                                    if idx < m.local_args.len() {
                                        m.local_args.remove(idx);
                                    }
                                }
                                this.connections_ui.sync_inputs = true;
                                cx.notify();
                            },
                        )),
                );
            }
            args_col = args_col.child(div().flex().child(secondary_button(
                p,
                "ui-local-arg-add",
                t("connections_ui.local.add"),
                Some("plus"),
                cx,
                |this, _, cx| {
                    if let Some(m) = this.connections_ui.modal.as_mut() {
                        m.local_args.push(String::new());
                    }
                    this.connections_ui.sync_inputs = true;
                    cx.notify();
                },
            )));
            rows.push(args_col.into_any_element());
        }
        rows.push(
            FormRow::new(t("connections_ui.local.run_as_admin"))
                .width(MODAL_CONTROL_W)
                .control(ui_toggle_modal(
                    p,
                    "ui-local-run-admin",
                    modal.run_as_admin,
                    |m| {
                        m.run_as_admin = !m.run_as_admin;
                    },
                    cx,
                ))
                .render(p),
        );
        let cwd_input = div()
            .flex()
            .items_center()
            .gap(rp(6.))
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w(rp(0.))
                    .child(self.ui_text_input(p, "modal.cwd", 36., false)),
            )
            .child(icon_button(
                p,
                "ui-local-cwd-browse",
                "folder-open",
                IconButtonOptions {
                    width: 36.0,
                    height: 36.0,
                    icon_size: 15.0,
                    outlined: true,
                    tooltip: Some(t("connections_ui.local.browse")),
                    aria_label: Some(t("connections_ui.local.browse")),
                    ..Default::default()
                },
                cx,
                |this, _window, cx| this.ui_choose_modal_cwd(cx),
            ));
        rows.push(
            modal_field(p, t("connections_ui.local.cwd"), cwd_input).into_any_element(),
        );
        let env_control = self.ui_env_editor_real(modal, p, cx);
        rows.push(modal_field(p, t("connections_ui.local.env"), env_control).into_any_element());
        rows
    }

    fn ui_choose_modal_cwd(&mut self, cx: &mut Context<Self>) {
        self.ui_collect_inputs_into_modal(cx);
        let options = PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(SharedString::from(t("connections_ui.local.cwd_placeholder"))),
        };
        let receiver = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let dir = dir.to_string_lossy().to_string();
            let _ = this.update(cx, |this, cx| {
                if let Some(modal) = this.connections_ui.modal.as_mut() {
                    modal.cwd = dir;
                }
                this.connections_ui.sync_inputs = true;
                cx.notify();
            });
        })
        .detach();
    }

    fn ui_wsl_general_rows_real(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let shell_label = if modal.wsl_shell.trim().is_empty() {
            t("connections_ui.wsl.shell_auto")
        } else if modal.wsl_shell == "auto" {
            t("connections_ui.wsl.shell_auto")
        } else {
            modal.wsl_shell.clone()
        };
        let shell_control = self.ui_select_control(
            p,
            "ui-select-WslShell",
            shell_label,
            MODAL_CONTROL_W,
            DropdownKind::WslShell,
            false,
            cx,
        );
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(
            modal_field(
                p,
                t("connections_ui.wsl.distro"),
                self.ui_text_input(p, "modal.wsl_distro", 36., false),
            )
            .into_any_element(),
        );
        rows.push(
            modal_field(
                p,
                t("connections_ui.wsl.username"),
                self.ui_text_input(p, "modal.wsl_user", 36., false),
            )
            .into_any_element(),
        );
        rows.push(
            modal_field(p, t("connections_ui.wsl.shell_preset"), shell_control).into_any_element(),
        );
        rows.push(
            modal_field(
                p,
                t("connections_ui.wsl.shell_program"),
                self.ui_text_input(p, "modal.wsl_program", 36., true),
            )
            .into_any_element(),
        );
        rows.push(
            modal_field(
                p,
                t("connections_ui.wsl.shell_args"),
                self.ui_text_input(p, "modal.wsl_args", 36., true),
            )
            .into_any_element(),
        );
        rows.push(
            modal_field(
                p,
                t("connections_ui.wsl.cwd"),
                self.ui_text_input(p, "modal.cwd", 36., false),
            )
            .into_any_element(),
        );
        let env_control = self.ui_env_editor_real(modal, p, cx);
        rows.push(modal_field(p, t("connections_ui.wsl.env"), env_control).into_any_element());
        rows
    }
}

// ---------------------------------------------------------------------------
// Headless test probes (gpu-test feature only)
// ---------------------------------------------------------------------------

#[cfg(all(test, feature = "gpu-test"))]
impl GuiApp {
    pub(super) fn test_connections_picker_open(&self) -> bool {
        self.connections_ui.picker_open
    }

    pub(super) fn test_connections_new_menu_open(&self) -> bool {
        self.connections_ui.new_menu_open
    }

    pub(super) fn test_connections_dropdown(&self) -> Option<String> {
        self.connections_ui.dropdown.map(|d| format!("{d:?}"))
    }

    pub(super) fn test_connections_filter(&self) -> &str {
        &self.connections_ui.filter
    }

    pub(super) fn test_connections_advanced_recent_error(&self) -> Option<String> {
        self.connections_ui.advanced_recent_error.clone()
    }

    pub(super) fn test_connections_picker_profile_ids(&self) -> Vec<String> {
        self.ui_picker_entries()
            .into_iter()
            .filter_map(|entry| entry.profile_id)
            .collect()
    }

    pub(super) fn test_connections_default_profile_option_ids(&self) -> (Vec<String>, Vec<String>) {
        let custom = self
            .profile_summaries
            .iter()
            .filter(|s| !s.auto && !super::hidden_compat_profile(&s.id))
            .map(|s| s.id.clone())
            .collect();
        let builtin = self
            .profile_summaries
            .iter()
            .filter(|s| s.auto && !super::hidden_compat_profile(&s.id))
            .map(|s| s.id.clone())
            .collect();
        (custom, builtin)
    }

    pub(super) fn test_connections_picker_query(&self) -> &str {
        &self.connections_ui.picker_query
    }

    pub(super) fn test_connections_modal_present(&self) -> bool {
        self.connections_ui.modal.is_some()
    }

    pub(super) fn test_connections_modal_kind(&self) -> Option<&'static str> {
        self.connections_ui.modal.as_ref().map(|m| m.kind.id())
    }

    pub(super) fn test_connections_modal_tab(&self) -> Option<&'static str> {
        self.connections_ui
            .modal
            .as_ref()
            .map(|m| m.current_tab().id())
    }

    pub(super) fn test_connections_modal_defaults_mode(&self) -> bool {
        self.connections_ui
            .modal
            .as_ref()
            .is_some_and(|m| m.defaults_mode)
    }

    pub(super) fn test_connections_modal_error(&self) -> Option<String> {
        self.connections_ui
            .modal
            .as_ref()
            .and_then(|m| m.error.clone())
    }

    pub(super) fn test_connections_modal_password_editor(&self) -> bool {
        self.connections_ui
            .modal
            .as_ref()
            .is_some_and(|m| m.password_editor_open)
    }

    pub(super) fn test_connections_modal_has_saved_password(&self) -> bool {
        self.connections_ui
            .modal
            .as_ref()
            .is_some_and(|m| m.has_saved_password)
    }

    pub(super) fn test_connections_modal_auth(&self) -> Option<&'static str> {
        self.connections_ui
            .modal
            .as_ref()
            .map(|m| ui_auth_str(m.auth))
    }

    pub(super) fn test_connections_modal_session_end(&self) -> Option<&'static str> {
        self.connections_ui
            .modal
            .as_ref()
            .map(|m| ui_session_end_str(m.session_end))
    }

    pub(super) fn test_connections_modal_connection_mode(&self) -> Option<&'static str> {
        self.connections_ui.modal.as_ref().map(|m| match m.connection_mode {
            UiConnMode::Direct => "direct",
            UiConnMode::JumpHost => "jump_host",
            UiConnMode::ProxyCommand => "proxy_command",
            UiConnMode::Socks => "socks",
            UiConnMode::Http => "http",
        })
    }

    pub(super) fn test_connections_modal_forwards(&self) -> Vec<(String, String, String, String)> {
        self.connections_ui
            .modal
            .as_ref()
            .map(|m| {
                m.forwards
                    .iter()
                    .map(|f| {
                        let kind = match f.kind {
                            UiForwardType::Local => "local",
                            UiForwardType::Remote => "remote",
                            UiForwardType::Dynamic => "dynamic",
                        };
                        (
                            kind.to_string(),
                            f.host.clone(),
                            f.port.clone(),
                            format!("{}:{}", f.target_host, f.target_port),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn test_connections_modal_scripts(&self) -> Vec<(String, String, bool, bool)> {
        self.connections_ui
            .modal
            .as_ref()
            .map(|m| {
                m.scripts
                    .iter()
                    .map(|s| (s.expect.clone(), s.send.clone(), s.is_regex, s.optional))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn test_connections_modal_private_keys(&self) -> Vec<String> {
        self.connections_ui
            .modal
            .as_ref()
            .map(|m| m.private_keys.clone())
            .unwrap_or_default()
    }

    pub(super) fn test_connections_modal_env(&self) -> Vec<(String, String)> {
        self.connections_ui
            .modal
            .as_ref()
            .map(|m| m.env.clone())
            .unwrap_or_default()
    }

    pub(super) fn test_connections_modal_local_argv_mode(&self) -> bool {
        self.connections_ui
            .modal
            .as_ref()
            .is_some_and(|m| m.local_argv_mode)
    }

    pub(super) fn test_connections_modal_clear_terminal(&self) -> Option<bool> {
        self.connections_ui.modal.as_ref().map(|m| m.clear_terminal)
    }

    pub(super) fn test_connections_modal_disable_dynamic_title(&self) -> Option<bool> {
        self.connections_ui
            .modal
            .as_ref()
            .map(|m| m.disable_dynamic_title)
    }

    pub(super) fn test_connections_modal_field(&self, key: &str) -> Option<String> {
        let modal = self.connections_ui.modal.as_ref()?;
        match key {
            "name" => Some(modal.name.clone()),
            "group" => Some(modal.group.clone()),
            "icon" => Some(modal.icon.clone()),
            "color" => Some(modal.color.clone()),
            "host" => Some(modal.host.clone()),
            "port" => Some(modal.port.clone()),
            "username" => Some(modal.username.clone()),
            "jump_host_id" => Some(modal.jump_host_id.clone()),
            "term" => Some(modal.term.clone()),
            "keepalive_interval" => Some(modal.keepalive_interval.clone()),
            "keepalive_count" => Some(modal.keepalive_count.clone()),
            "ready_timeout" => Some(modal.ready_timeout.clone()),
            "device" => Some(modal.device.clone()),
            "baud" => Some(modal.baud.clone()),
            "data_bits" => Some(modal.data_bits.clone()),
            "stop_bits" => Some(modal.stop_bits.clone()),
            "local_command" => Some(modal.local_command.clone()),
            "local_program" => Some(modal.local_program.clone()),
            "cwd" => Some(modal.cwd.clone()),
            "wsl_distro" => Some(modal.wsl_distro.clone()),
            "wsl_user" => Some(modal.wsl_user.clone()),
            "wsl_shell" => Some(modal.wsl_shell.clone()),
            "wsl_program" => Some(modal.wsl_program.clone()),
            "wsl_args" => Some(modal.wsl_args.clone()),
            "password_secret" => Some(modal.password_secret.clone()),
            "passphrase_secret" => Some(modal.passphrase_secret.clone()),
            "parity" => Some(ui_parity_str(modal.parity).to_string()),
            "flow_control" => Some(ui_flow_control_value(modal.rtscts, modal.xon).to_string()),
            "slow_send" => Some(modal.slow_feed.to_string()),
            "proxy_command" => Some(modal.proxy_command.clone()),
            "socks_host" => Some(modal.socks_host.clone()),
            "socks_port" => Some(modal.socks_port.clone()),
            "http_host" => Some(modal.http_host.clone()),
            "http_port" => Some(modal.http_port.clone()),
            "theme" => Some(modal.theme.clone()),
            "input_mode" => Some(match modal.input_mode {
                UiInputMode::Normal => "normal",
                UiInputMode::LocalEcho => "local-echo",
                UiInputMode::Readline => "readline",
                UiInputMode::Hex => "readline-hex",
            }
            .to_string()),
            "output_mode" => Some(match modal.output_mode {
                UiOutputMode::Normal => "normal",
                UiOutputMode::Hex => "hex",
            }
            .to_string()),
            "input_newlines" => Some(
                ui_newline_str(modal.input_newlines)
                    .unwrap_or("keep")
                    .to_string(),
            ),
            "output_newlines" => Some(
                ui_newline_str(modal.output_newlines)
                    .unwrap_or("keep")
                    .to_string(),
            ),
            "backspace" => Some(ui_backspace_str(modal.backspace).to_string()),
            "x11" => Some(modal.x11.to_string()),
            "agent_forward" => Some(modal.agent_forward.to_string()),
            "skip_banner" => Some(modal.skip_banner.to_string()),
            "reuse_session" => Some(modal.reuse_session.to_string()),
            "remember_cwd" => Some(modal.remember_cwd.to_string()),
            "xoff" => Some(modal.xoff.to_string()),
            "xany" => Some(modal.xany.to_string()),
            "run_as_admin" => Some(modal.run_as_admin.to_string()),
            "scripts" => Some(format!(
                "{}:{}:{}:{}",
                modal.scripts.len(),
                modal
                    .scripts
                    .iter()
                    .map(|s| format!(
                        "{}|{}|{}|{}",
                        s.expect, s.send, s.is_regex, s.optional
                    ))
                    .collect::<Vec<_>>()
                    .join(";"),
                modal
                    .scripts
                    .iter()
                    .map(|s| s.expect.as_str())
                    .collect::<Vec<_>>()
                    .join(","),
                modal
                    .scripts
                    .iter()
                    .map(|s| s.send.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            )),
            _ => None,
        }
    }

    pub(super) fn test_connections_input_value(&self, key: &str, app: &gpui::App) -> Option<String> {
        self.connections_ui
            .inputs
            .get(key)
            .map(|entity| entity.read(app).value().to_string())
    }

    pub(super) fn test_connections_group_modal(&self) -> Option<(String, String, String, String, bool)> {
        self.connections_ui.group_modal.as_ref().map(|g| {
            (
                g.name.clone(),
                g.parent.clone(),
                g.icon.clone(),
                g.color.clone(),
                g.is_new,
            )
        })
    }

    pub(super) fn test_connections_delete_profile(&self) -> Option<(String, String)> {
        self.connections_ui
            .delete_profile
            .as_ref()
            .map(|d| (d.id.clone(), d.name.clone()))
    }

    pub(super) fn test_connections_delete_group(&self) -> Option<(String, String, bool)> {
        self.connections_ui
            .delete_group
            .as_ref()
            .map(|d| (d.id.clone(), d.name.clone(), d.has_profiles))
    }
}
