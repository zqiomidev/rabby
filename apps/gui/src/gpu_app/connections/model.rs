//! Connections page state, enums, modal structs and YAML conversion.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, Entity, Pixels, Subscription,
};
use gpui_kit::base::input::InputState;
use serde_yaml::Value as YamlValue;

use super::super::profile_icons::ShellIconKind;
use super::super::widgets::*;
use super::super::util::Palette;
use crate::i18n::{t, t_args};

use super::*;

pub(in crate::gpu_app) const BUILTIN_SSH_TEMPLATE_ID: &str = "builtin-template:ssh";
pub(in crate::gpu_app) const BUILTIN_TELNET_TEMPLATE_ID: &str = "builtin-template:telnet";
pub(in crate::gpu_app) const BUILTIN_SERIAL_TEMPLATE_ID: &str = "builtin-template:serial";
pub(in crate::gpu_app) const BUILTIN_RAW_TEMPLATE_ID: &str = "builtin-template:raw";

/// Persisted default colour for connection/group icon badges. This is user
/// data stored in Profile YAML (an empty value means unset and falls back to
/// the theme icon colour at render time), not a UI style token.
pub(in crate::gpu_app) const DEFAULT_ICON_COLOR: &str = "#000000";

/// Built-in "template" entries shown in the Configs list and profile selector,
/// mirroring Tabby `getBuiltinProfiles()` (SSH / Telnet / Serial / Raw socket).
pub(in crate::gpu_app) struct BuiltinTemplate {
    pub id: &'static str,
    pub kind: UiKind,
    pub name_key: &'static str,
    pub icon: ShellIconKind,
    pub badge: &'static str,
    pub badge_kind: UiBadge,
    pub port: Option<&'static str>,
    pub raw_socket: bool,
}

pub(in crate::gpu_app) const BUILTIN_TEMPLATES: &[BuiltinTemplate] = &[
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

pub(in crate::gpu_app) fn builtin_template_by_id(id: &str) -> Option<&'static BuiltinTemplate> {
    BUILTIN_TEMPLATES.iter().find(|tpl| tpl.id == id)
}

// ---------------------------------------------------------------------------
// Preview enums / data
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub(in crate::gpu_app) enum UiPageTab {
    #[default]
    Configs,
    Advanced,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(in crate::gpu_app) enum UiKind {
    Local,
    Ssh,
    Serial,
    Telnet,
    Wsl,
}

impl UiKind {
    pub(in crate::gpu_app) fn id(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Ssh => "ssh",
            Self::Serial => "serial",
            Self::Telnet => "telnet",
            Self::Wsl => "wsl",
        }
    }

    pub(in crate::gpu_app) fn provider_key(self) -> &'static str {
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
pub(in crate::gpu_app) enum UiModalTab {
    General,
    Ports,
    Advanced,
    Ciphers,
    Colors,
    LoginScripts,
    Input,
}

impl UiModalTab {
    pub(in crate::gpu_app) fn id(self) -> &'static str {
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

    pub(in crate::gpu_app) fn label_key(self) -> &'static str {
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

pub(in crate::gpu_app) fn tabs_for_kind(kind: UiKind) -> &'static [UiModalTab] {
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
pub(in crate::gpu_app) enum UiAuth {
    Auto,
    Password,
    Key,
    Agent,
    Interactive,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(in crate::gpu_app) enum UiSessionEnd {
    Auto,
    Keep,
    Reconnect,
    Close,
}

impl UiSessionEnd {
    pub(in crate::gpu_app) fn label_key(self) -> &'static str {
        match self {
            Self::Auto => "connections_ui.modal.session_end_auto",
            Self::Keep => "connections_ui.modal.session_end_keep",
            Self::Reconnect => "connections_ui.modal.session_end_reconnect",
            Self::Close => "connections_ui.modal.session_end_close",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(in crate::gpu_app) enum UiConnMode {
    Direct,
    ProxyCommand,
    JumpHost,
    Socks,
    Http,
}

impl UiConnMode {
    pub(in crate::gpu_app) fn label_key(self) -> &'static str {
        match self {
            Self::Direct => "connections_ui.ssh_options.mode_direct",
            Self::ProxyCommand => "connections_ui.ssh_options.mode_proxy_command",
            Self::JumpHost => "connections_ui.ssh_options.mode_jump_host",
            Self::Socks => "connections_ui.ssh_options.mode_socks",
            Self::Http => "connections_ui.ssh_options.mode_http",
        }
    }

    pub(in crate::gpu_app) fn desc_key(self) -> &'static str {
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
pub(in crate::gpu_app) enum UiInputMode {
    Normal,
    LocalEcho,
    Readline,
    Hex,
}

impl UiInputMode {
    pub(in crate::gpu_app) fn label_key(self) -> &'static str {
        match self {
            Self::Normal => "connections_ui.serial_options.mode_normal",
            Self::LocalEcho => "connections_ui.serial_options.mode_local_echo",
            Self::Readline => "connections_ui.serial_options.mode_readline",
            Self::Hex => "connections_ui.serial_options.mode_hex",
        }
    }

    pub(in crate::gpu_app) fn desc_key(self) -> &'static str {
        match self {
            Self::Normal => "connections_ui.serial_options.mode_input_normal_desc",
            Self::LocalEcho => "connections_ui.serial_options.mode_input_local_echo_desc",
            Self::Readline => "connections_ui.serial_options.mode_input_readline_desc",
            Self::Hex => "connections_ui.serial_options.mode_input_hex_desc",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(in crate::gpu_app) enum UiOutputMode {
    Normal,
    Hex,
}

impl UiOutputMode {
    pub(in crate::gpu_app) fn label_key(self) -> &'static str {
        match self {
            Self::Normal => "connections_ui.serial_options.mode_normal",
            Self::Hex => "connections_ui.serial_options.mode_hex",
        }
    }

    pub(in crate::gpu_app) fn desc_key(self) -> &'static str {
        match self {
            Self::Normal => "connections_ui.serial_options.mode_output_normal_desc",
            Self::Hex => "connections_ui.serial_options.mode_output_hex_desc",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(in crate::gpu_app) enum UiNewline {
    Keep,
    Strip,
    Cr,
    Lf,
    Crlf,
    ImplicitCr,
    ImplicitLf,
}

impl UiNewline {
    pub(in crate::gpu_app) fn label_key(self) -> &'static str {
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
pub(in crate::gpu_app) enum UiParity {
    None,
    Even,
    Odd,
    Mark,
    Space,
}

impl UiParity {
    pub(in crate::gpu_app) fn label_key(self) -> &'static str {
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
pub(in crate::gpu_app) enum UiBackspace {
    PassThrough,
    CtrlH,
    CtrlQ,
    Delete,
}

impl UiBackspace {
    pub(in crate::gpu_app) fn label_key(self) -> &'static str {
        match self {
            Self::PassThrough => "connections_ui.input.backspace_passthrough",
            Self::CtrlH => "connections_ui.input.backspace_ctrl_h",
            Self::CtrlQ => "connections_ui.input.backspace_ctrl_q",
            Self::Delete => "connections_ui.input.backspace_delete",
        }
    }
}

pub(in crate::gpu_app) fn ui_input_mode_from_str(raw: &str) -> UiInputMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "local-echo" | "localecho" => UiInputMode::LocalEcho,
        "readline" => UiInputMode::Readline,
        "readline-hex" | "hex" => UiInputMode::Hex,
        _ => UiInputMode::Normal,
    }
}

pub(in crate::gpu_app) fn ui_input_mode_str(mode: UiInputMode) -> Option<&'static str> {
    match mode {
        UiInputMode::Normal => None,
        UiInputMode::LocalEcho => Some("local-echo"),
        UiInputMode::Readline => Some("readline"),
        UiInputMode::Hex => Some("readline-hex"),
    }
}

pub(in crate::gpu_app) fn ui_output_mode_from_str(raw: &str) -> UiOutputMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "hex" => UiOutputMode::Hex,
        _ => UiOutputMode::Normal,
    }
}

pub(in crate::gpu_app) fn ui_output_mode_str(mode: UiOutputMode) -> Option<&'static str> {
    match mode {
        UiOutputMode::Normal => None,
        UiOutputMode::Hex => Some("hex"),
    }
}

pub(in crate::gpu_app) fn ui_newline_from_str(raw: Option<&str>) -> UiNewline {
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

pub(in crate::gpu_app) fn ui_newline_str(mode: UiNewline) -> Option<&'static str> {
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

pub(in crate::gpu_app) fn ui_backspace_from_str(raw: &str) -> UiBackspace {
    match raw.trim().to_ascii_lowercase().as_str() {
        "ctrl-h" => UiBackspace::CtrlH,
        "ctrl-?" | "ctrl-q" => UiBackspace::CtrlQ,
        "delete" => UiBackspace::Delete,
        _ => UiBackspace::PassThrough,
    }
}

pub(in crate::gpu_app) fn ui_backspace_str(mode: UiBackspace) -> &'static str {
    match mode {
        UiBackspace::PassThrough => "backspace",
        UiBackspace::CtrlH => "ctrl-h",
        UiBackspace::CtrlQ => "ctrl-?",
        UiBackspace::Delete => "delete",
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub(in crate::gpu_app) enum UiForwardType {
    #[default]
    Local,
    Remote,
    Dynamic,
}

impl UiForwardType {
    pub(in crate::gpu_app) fn label_key(self) -> &'static str {
        match self {
            Self::Local => "connections_ui.ports.local",
            Self::Remote => "connections_ui.ports.remote",
            Self::Dynamic => "connections_ui.ports.dynamic",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(in crate::gpu_app) enum UiBadge {
    Ssh,
    Serial,
    Telnet,
}

impl UiBadge {
    pub(in crate::gpu_app) fn render(self, p: &Palette) -> AnyElement {
        match self {
            Self::Ssh => badge(t("connections_ui.badge_ssh"), p.bg_active, p.text_primary, p),
            Self::Serial => badge(
                t("connections_ui.badge_serial"),
                p.success,
                p.text_inverse,
                p,
            ),
            Self::Telnet => badge(t("connections_ui.badge_telnet"), p.info, p.text_inverse, p),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(in crate::gpu_app) enum DropdownKind {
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
pub(in crate::gpu_app) struct UiForward {
    pub(in crate::gpu_app) kind: UiForwardType,
    pub(in crate::gpu_app) host: String,
    pub(in crate::gpu_app) port: String,
    pub(in crate::gpu_app) target_host: String,
    pub(in crate::gpu_app) target_port: String,
    pub(in crate::gpu_app) description: String,
}

#[derive(Clone)]
pub(in crate::gpu_app) struct UiScript {
    pub(in crate::gpu_app) expect: String,
    pub(in crate::gpu_app) send: String,
    pub(in crate::gpu_app) is_regex: bool,
    pub(in crate::gpu_app) optional: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::gpu_app) enum DefaultsTarget {
    Global,
    Group(String),
}

#[derive(Clone, Default)]
pub(in crate::gpu_app) struct NewForwardDraft {
    pub(in crate::gpu_app) kind: UiForwardType,
    pub(in crate::gpu_app) host: String,
    pub(in crate::gpu_app) port: String,
    pub(in crate::gpu_app) target_host: String,
    pub(in crate::gpu_app) target_port: String,
    pub(in crate::gpu_app) description: String,
}

#[derive(Clone)]
pub(in crate::gpu_app) struct UiModal {
    pub(in crate::gpu_app) kind: UiKind,
    pub(in crate::gpu_app) defaults_mode: bool,
    pub(in crate::gpu_app) defaults_from_group: bool,
    pub(in crate::gpu_app) defaults_target: DefaultsTarget,
    pub(in crate::gpu_app) is_new: bool,
    pub(in crate::gpu_app) profile_id: String,
    pub(in crate::gpu_app) original_content: String,
    pub(in crate::gpu_app) revision: u64,
    pub(in crate::gpu_app) active_tab: UiModalTab,
    pub(in crate::gpu_app) error: Option<String>,
    pub(in crate::gpu_app) busy: bool,
    // base fields
    pub(in crate::gpu_app) name: String,
    pub(in crate::gpu_app) group: String,
    pub(in crate::gpu_app) icon: String,
    pub(in crate::gpu_app) color: String,
    pub(in crate::gpu_app) disable_dynamic_title: bool,
    pub(in crate::gpu_app) session_end: UiSessionEnd,
    pub(in crate::gpu_app) clear_terminal: bool,
    pub(in crate::gpu_app) connectable: bool,
    // SSH
    pub(in crate::gpu_app) connection_mode: UiConnMode,
    pub(in crate::gpu_app) jump_host_id: String,
    pub(in crate::gpu_app) host: String,
    pub(in crate::gpu_app) port: String,
    pub(in crate::gpu_app) username: String,
    pub(in crate::gpu_app) proxy_command: String,
    pub(in crate::gpu_app) socks_host: String,
    pub(in crate::gpu_app) socks_port: String,
    pub(in crate::gpu_app) http_host: String,
    pub(in crate::gpu_app) http_port: String,
    pub(in crate::gpu_app) theme: String,
    pub(in crate::gpu_app) auth: UiAuth,
    pub(in crate::gpu_app) has_saved_password: bool,
    pub(in crate::gpu_app) password_secret: String,
    pub(in crate::gpu_app) passphrase_secret: String,
    pub(in crate::gpu_app) password_editor_open: bool,
    pub(in crate::gpu_app) private_keys: Vec<String>,
    pub(in crate::gpu_app) forwards: Vec<UiForward>,
    pub(in crate::gpu_app) new_forward_type: UiForwardType,
    pub(in crate::gpu_app) new_forward: NewForwardDraft,
    pub(in crate::gpu_app) x11: bool,
    pub(in crate::gpu_app) agent_forward: bool,
    pub(in crate::gpu_app) skip_banner: bool,
    pub(in crate::gpu_app) reuse_session: bool,
    pub(in crate::gpu_app) remember_cwd: bool,
    pub(in crate::gpu_app) term: String,
    pub(in crate::gpu_app) keepalive_interval: String,
    pub(in crate::gpu_app) keepalive_count: String,
    pub(in crate::gpu_app) ready_timeout: String,
    pub(in crate::gpu_app) checked_algs: HashSet<String>,
    pub(in crate::gpu_app) scripts: Vec<UiScript>,
    pub(in crate::gpu_app) backspace: UiBackspace,
    // Serial / Telnet stream
    pub(in crate::gpu_app) device: String,
    pub(in crate::gpu_app) baud: String,
    pub(in crate::gpu_app) input_mode: UiInputMode,
    pub(in crate::gpu_app) input_newlines: UiNewline,
    pub(in crate::gpu_app) output_mode: UiOutputMode,
    pub(in crate::gpu_app) output_newlines: UiNewline,
    pub(in crate::gpu_app) data_bits: String,
    pub(in crate::gpu_app) stop_bits: String,
    pub(in crate::gpu_app) parity: UiParity,
    pub(in crate::gpu_app) flow_control: String,
    pub(in crate::gpu_app) rtscts: bool,
    pub(in crate::gpu_app) xon: bool,
    pub(in crate::gpu_app) xoff: bool,
    pub(in crate::gpu_app) xany: bool,
    pub(in crate::gpu_app) slow_feed: bool,
    // Local
    pub(in crate::gpu_app) local_argv_mode: bool,
    pub(in crate::gpu_app) local_preset: String,
    pub(in crate::gpu_app) local_command: String,
    pub(in crate::gpu_app) local_program: String,
    pub(in crate::gpu_app) local_args: Vec<String>,
    pub(in crate::gpu_app) run_as_admin: bool,
    pub(in crate::gpu_app) cwd: String,
    pub(in crate::gpu_app) env: Vec<(String, String)>,
    // WSL
    pub(in crate::gpu_app) wsl_distro: String,
    pub(in crate::gpu_app) wsl_user: String,
    pub(in crate::gpu_app) wsl_shell: String,
    pub(in crate::gpu_app) wsl_program: String,
    pub(in crate::gpu_app) wsl_args: String,
}

impl UiModal {
    pub(in crate::gpu_app) fn title(&self) -> String {
        if self.defaults_mode {
            let provider = t(self.kind.provider_key());
            t_args("connections_ui.defaults_for", &[("type", provider)])
        } else if self.name.trim().is_empty() {
            t("connections_ui.new_config")
        } else {
            self.name.clone()
        }
    }

    pub(in crate::gpu_app) fn current_tab(&self) -> UiModalTab {
        let tabs = tabs_for_kind(self.kind);
        if tabs.contains(&self.active_tab) {
            self.active_tab
        } else {
            tabs[0]
        }
    }
}

#[derive(Clone)]
pub(in crate::gpu_app) struct UiGroupModal {
    pub(in crate::gpu_app) editing_id: Option<String>,
    pub(in crate::gpu_app) is_new: bool,
    pub(in crate::gpu_app) name: String,
    pub(in crate::gpu_app) parent: String,
    pub(in crate::gpu_app) icon: String,
    pub(in crate::gpu_app) color: String,
}

#[derive(Clone)]
pub(in crate::gpu_app) struct UiDeleteProfile {
    pub(in crate::gpu_app) id: String,
    pub(in crate::gpu_app) name: String,
}

#[derive(Clone)]
pub(in crate::gpu_app) struct UiDeleteGroup {
    pub(in crate::gpu_app) id: String,
    pub(in crate::gpu_app) name: String,
    pub(in crate::gpu_app) has_profiles: bool,
    pub(in crate::gpu_app) profile_ids: Vec<String>,
    pub(in crate::gpu_app) group_ids: Vec<String>,
}

pub(in crate::gpu_app) struct ConnectionsUi {
    pub(in crate::gpu_app) page_tab: UiPageTab,
    pub(in crate::gpu_app) filter: String,
    pub(in crate::gpu_app) new_menu_open: bool,
    pub(in crate::gpu_app) picker_open: bool,
    pub(in crate::gpu_app) picker_query: String,
    pub(in crate::gpu_app) picker_selected: usize,
    pub(in crate::gpu_app) modal: Option<UiModal>,
    pub(in crate::gpu_app) group_modal: Option<UiGroupModal>,
    pub(in crate::gpu_app) delete_profile: Option<UiDeleteProfile>,
    pub(in crate::gpu_app) delete_group: Option<UiDeleteGroup>,
    pub(in crate::gpu_app) advanced_recent_error: Option<String>,
    pub(in crate::gpu_app) collapsed: HashSet<String>,
    pub(in crate::gpu_app) dropdown: Option<DropdownKind>,
    pub(in crate::gpu_app) anchors: Rc<RefCell<HashMap<DropdownKind, Bounds<Pixels>>>>,
    pub(in crate::gpu_app) new_button_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    pub(in crate::gpu_app) inputs: HashMap<String, Entity<InputState>>,
    pub(in crate::gpu_app) input_subs: Vec<Subscription>,
    pub(in crate::gpu_app) sync_inputs: bool,
    pub(in crate::gpu_app) syncing_inputs: bool,
    pub(in crate::gpu_app) global_synced_rev: Option<u64>,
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

pub(in crate::gpu_app) const CIPHERS: &[&str] = &[
    "chacha20-poly1305@openssh.com",
    "aes256-gcm@openssh.com",
    "aes128-gcm@openssh.com",
    "aes256-ctr",
    "aes192-ctr",
    "aes128-ctr",
    "aes256-cbc",
    "aes128-cbc",
];
pub(in crate::gpu_app) const DEFAULT_CIPHERS: &[&str] = &[
    "chacha20-poly1305@openssh.com",
    "aes256-gcm@openssh.com",
    "aes256-ctr",
    "aes192-ctr",
    "aes128-ctr",
];
pub(in crate::gpu_app) const KEX_ALGS: &[&str] = &[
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
pub(in crate::gpu_app) const DEFAULT_KEX: &[&str] = &[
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
pub(in crate::gpu_app) const HMAC_ALGS: &[&str] = &[
    "hmac-sha2-512-etm@openssh.com",
    "hmac-sha2-256-etm@openssh.com",
    "hmac-sha2-512",
    "hmac-sha2-256",
    "hmac-sha1-etm@openssh.com",
    "hmac-sha1",
];
pub(in crate::gpu_app) const DEFAULT_HMAC: &[&str] = HMAC_ALGS;
pub(in crate::gpu_app) const HOSTKEY_ALGS: &[&str] = &[
    "ssh-ed25519",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp521",
    "ecdsa-sha2-nistp384",
    "rsa-sha2-256",
    "rsa-sha2-512",
    "ssh-rsa",
];
pub(in crate::gpu_app) const DEFAULT_HOSTKEY: &[&str] = &[
    "ssh-ed25519",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp521",
    "rsa-sha2-256",
    "rsa-sha2-512",
    "ssh-rsa",
];
pub(in crate::gpu_app) const COMPRESSION_ALGS: &[&str] = &["none", "zlib@openssh.com", "zlib"];
pub(in crate::gpu_app) const DEFAULT_COMPRESSION: &[&str] = &["none"];

pub(in crate::gpu_app) fn default_checked_algs() -> HashSet<String> {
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

pub(in crate::gpu_app) fn default_modal(kind: UiKind) -> UiModal {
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
        color: DEFAULT_ICON_COLOR.to_string(),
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

pub(in crate::gpu_app) fn modal_from_yaml(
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

pub(in crate::gpu_app) fn deep_merge_yaml(base: &mut YamlValue, overlay: &YamlValue) {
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
