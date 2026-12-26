//! Tabby-style "Configs & connections" UI preview (GUI presentation layer only).
//!
//! This module intentionally renders a local preview/demo state so the page,
//! template picker, edit modals and group modal can be reviewed 1:1 against
//! Tabby. No Core RPC, profile schema, persistence or runtime logic is wired
//! here yet; the previous Core-backed implementation in `connections.rs`
//! remains compiled and untouched for the follow-up logic phase.

#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dotterm_theme::{Color, ResolvedTheme};
use gpui::{
    anchored, deferred, div, point, px, Anchor, AnyElement, Bounds, ClickEvent, Context, Div,
    FontWeight, InteractiveElement as _, IntoElement, MouseButton, ParentElement, Pixels, Rgba,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};

use super::icons::icon;
use super::profile_icons::{badge as shell_badge, ShellIconKind};
use super::settings_widgets::{tab_strip, TabStripItem};
use super::util::{mono_font, tip, to_gpui, Palette};
use super::GuiApp;
use crate::i18n::{t, t_args};

const CONTENT_MAX_W: f32 = 660.0;
const CONTENT_PAD_X: f32 = 30.0;
const PAGE_TOP: f32 = 18.0;
const LIST_ROW_H: f32 = 30.0;
const LIST_GROUP_H: f32 = 32.0;
const MODAL_W: f32 = 840.0;
const MODAL_PAD_X: f32 = 24.0;
const MODAL_LEFT_W: f32 = 250.0;
const MODAL_GAP: f32 = 24.0;
const MODAL_CONTROL_W: f32 = 200.0;
const MODAL_HEADER_H: f32 = 58.0;
const MODAL_FOOTER_H: f32 = 58.0;
const PICKER_W: f32 = 520.0;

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
            Self::Wsl => "connections_ui.provider_local",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum UiModalTab {
    General,
    Ports,
    Advanced,
    Ciphers,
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
        UiModalTab::LoginScripts,
        UiModalTab::Input,
    ];
    const SERIAL_TABS: &[UiModalTab] = &[
        UiModalTab::General,
        UiModalTab::Advanced,
        UiModalTab::LoginScripts,
        UiModalTab::Input,
    ];
    const TELNET_TABS: &[UiModalTab] = &[
        UiModalTab::General,
        UiModalTab::LoginScripts,
        UiModalTab::Input,
    ];
    const GENERAL_ONLY: &[UiModalTab] = &[UiModalTab::General];
    match kind {
        UiKind::Ssh => SSH_TABS,
        UiKind::Serial => SERIAL_TABS,
        UiKind::Telnet => TELNET_TABS,
        UiKind::Local | UiKind::Wsl => GENERAL_ONLY,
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

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum UiForwardType {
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
enum UiBadge {
    Ssh,
    Serial,
    Telnet,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum TerminalId {
    Wt,
    Cygwin,
}

impl TerminalId {
    fn label_key(self) -> &'static str {
        match self {
            Self::Wt => "connections_ui.ident_wt",
            Self::Cygwin => "connections_ui.ident_cygwin",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum QuickKind {
    Ssh,
    Telnet,
    Serial,
}

impl QuickKind {
    fn label_key(self) -> &'static str {
        match self {
            Self::Ssh => "connections.badge.ssh",
            Self::Telnet => "connections.badge.telnet",
            Self::Serial => "connections.badge.serial",
        }
    }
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
    ProfileGroup,
    ParentGroup,
    DefaultProfile,
    TerminalId,
    QuickConnect,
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

#[derive(Clone)]
struct UiModal {
    kind: UiKind,
    defaults_mode: bool,
    defaults_from_group: bool,
    active_tab: UiModalTab,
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
    host: String,
    port: String,
    username: String,
    proxy_command: String,
    proxy_host: String,
    proxy_port: String,
    auth: UiAuth,
    has_saved_password: bool,
    private_keys: Vec<String>,
    forwards: Vec<UiForward>,
    new_forward_type: UiForwardType,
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
    rtscts: bool,
    xon: bool,
    xoff: bool,
    xany: bool,
    slow_feed: bool,
    // Local
    local_argv_mode: bool,
    local_command: String,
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
    editing_id: Option<&'static str>,
    name: String,
    parent: String,
    icon: String,
    color: String,
}

#[derive(Clone)]
struct UiAdvanced {
    default_config: String,
    show_recent: String,
    show_builtin: bool,
    terminal_id: TerminalId,
    quick_connect: QuickKind,
}

impl Default for UiAdvanced {
    fn default() -> Self {
        Self {
            default_config: "Bash".to_string(),
            show_recent: "3".to_string(),
            show_builtin: true,
            terminal_id: TerminalId::Wt,
            quick_connect: QuickKind::Ssh,
        }
    }
}

#[derive(Clone)]
struct UiDeleteProfile {
    id: String,
    name: String,
}

#[derive(Clone)]
struct UiDeleteGroup {
    id: &'static str,
    name: String,
    has_profiles: bool,
}

pub(super) struct ConnectionsUi {
    page_tab: UiPageTab,
    new_menu_open: bool,
    picker_open: bool,
    picker_selected: usize,
    modal: Option<UiModal>,
    group_modal: Option<UiGroupModal>,
    delete_profile: Option<UiDeleteProfile>,
    delete_group: Option<UiDeleteGroup>,
    hidden: HashSet<String>,
    deleted: HashSet<String>,
    collapsed: HashSet<String>,
    advanced: UiAdvanced,
    dropdown: Option<DropdownKind>,
    anchors: Rc<RefCell<HashMap<DropdownKind, Bounds<Pixels>>>>,
    new_button_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
}

impl Default for ConnectionsUi {
    fn default() -> Self {
        Self {
            page_tab: UiPageTab::Configs,
            new_menu_open: false,
            picker_open: false,
            picker_selected: 0,
            modal: None,
            group_modal: None,
            delete_profile: None,
            delete_group: None,
            hidden: HashSet::new(),
            deleted: HashSet::new(),
            collapsed: HashSet::new(),
            advanced: UiAdvanced::default(),
            dropdown: None,
            anchors: Rc::new(RefCell::new(HashMap::new())),
            new_button_bounds: Rc::new(RefCell::new(None)),
        }
    }
}

// ---------------------------------------------------------------------------
// Static preview data (matches the Tabby reference screenshots)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct PreviewProfile {
    id: &'static str,
    name_key: &'static str,
    description: &'static str,
    icon: ShellIconKind,
    badge: Option<UiBadge>,
    group: &'static str,
    builtin: bool,
    template: bool,
    kind: UiKind,
    icon_text: &'static str,
    color: &'static str,
    host: &'static str,
    port: &'static str,
    username: &'static str,
    target: &'static str,
    device: &'static str,
    connectable: bool,
}

const fn p(
    id: &'static str,
    name_key: &'static str,
    description: &'static str,
    icon: ShellIconKind,
    badge: Option<UiBadge>,
    group: &'static str,
    builtin: bool,
    template: bool,
    kind: UiKind,
    icon_text: &'static str,
) -> PreviewProfile {
    PreviewProfile {
        id,
        name_key,
        description,
        icon,
        badge,
        group,
        builtin,
        template,
        kind,
        icon_text,
        color: "#000000",
        host: "",
        port: "",
        username: "",
        target: "",
        device: "",
        connectable: matches!(kind, UiKind::Ssh | UiKind::Serial | UiKind::Telnet),
    }
}

const PROFILES: &[PreviewProfile] = &[
    // PC (editable user group)
    PreviewProfile {
        host: "",
        port: "",
        username: "",
        target: "C:\\Program Files\\Git\\bin\\bash.exe --login -i",
        device: "",
        connectable: false,
        ..p(
            "pc-bash",
            "connections_ui.demo.pc_bash",
            "C:\\Program Files\\Git\\bin\\bash.exe",
            ShellIconKind::GitBash,
            None,
            "pc",
            false,
            false,
            UiKind::Local,
            "fab fa-git-alt",
        )
    },
    PreviewProfile {
        target: "C:\\WINDOWS\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
        connectable: false,
        ..p(
            "pc-powershell",
            "connections_ui.demo.pc_powershell",
            "C:\\WINDOWS\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
            ShellIconKind::PowerShell,
            None,
            "pc",
            false,
            false,
            UiKind::Local,
            "fas fa-terminal",
        )
    },
    PreviewProfile {
        target: "C:\\WINDOWS\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
        connectable: false,
        ..p(
            "pc-powershell-root",
            "connections_ui.demo.pc_powershell_root",
            "C:\\WINDOWS\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
            ShellIconKind::PowerShell,
            None,
            "pc",
            false,
            false,
            UiKind::Local,
            "fas fa-terminal",
        )
    },
    PreviewProfile {
        host: "115.159.92.210",
        port: "22831",
        username: "ubuntu",
        connectable: true,
        ..p(
            "pc-ubuntu",
            "connections_ui.demo.pc_ubuntu",
            "115.159.92.210",
            ShellIconKind::Ubuntu,
            Some(UiBadge::Ssh),
            "pc",
            false,
            false,
            UiKind::Ssh,
            "fab fa-linux",
        )
    },
    PreviewProfile {
        target: "wsl.exe",
        host: "Ubuntu",
        connectable: false,
        ..p(
            "pc-wsl",
            "connections_ui.demo.pc_wsl",
            "C:\\WINDOWS\\system32\\wsl.exe",
            ShellIconKind::Wsl,
            None,
            "pc",
            false,
            false,
            UiKind::Wsl,
            "fab fa-linux",
        )
    },
    // Imported from .ssh/config (read-only)
    PreviewProfile {
        host: "8.220.150.125",
        port: "22",
        username: "root",
        connectable: true,
        ..p(
            "ssh-aliyun",
            "connections_ui.demo.ssh_aliyun",
            "8.220.150.125",
            ShellIconKind::Ssh,
            Some(UiBadge::Ssh),
            "sshconfig",
            true,
            false,
            UiKind::Ssh,
            "fas fa-terminal",
        )
    },
    PreviewProfile {
        host: "115.159.92.210",
        port: "22",
        username: "root",
        connectable: true,
        ..p(
            "ssh-ubuntu",
            "connections_ui.demo.ssh_ubuntu",
            "115.159.92.210",
            ShellIconKind::Ssh,
            Some(UiBadge::Ssh),
            "sshconfig",
            true,
            false,
            UiKind::Ssh,
            "fas fa-terminal",
        )
    },
    // Built-in
    PreviewProfile {
        target: "cmd.exe /K clink inject",
        connectable: false,
        ..p(
            "builtin-cmd-clink",
            "connections_ui.demo.cmd_clink",
            "cmd.exe",
            ShellIconKind::Cmd,
            None,
            "builtin",
            true,
            false,
            UiKind::Local,
            "fas fa-terminal",
        )
    },
    PreviewProfile {
        target: "cmd.exe",
        connectable: false,
        ..p(
            "builtin-cmd-stock",
            "connections_ui.demo.cmd_stock",
            "cmd.exe",
            ShellIconKind::Cmd,
            None,
            "builtin",
            true,
            false,
            UiKind::Local,
            "fas fa-terminal",
        )
    },
    PreviewProfile {
        target: "C:\\Program Files\\Git\\bin\\bash.exe --login -i",
        connectable: false,
        ..p(
            "builtin-git-bash",
            "connections_ui.demo.git_bash",
            "C:\\Program Files\\Git\\bin\\bash.exe",
            ShellIconKind::GitBash,
            None,
            "builtin",
            true,
            false,
            UiKind::Local,
            "fab fa-git-alt",
        )
    },
    PreviewProfile {
        target: "powershell.exe",
        connectable: false,
        ..p(
            "builtin-powershell",
            "connections_ui.demo.builtin_powershell",
            "C:\\WINDOWS\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
            ShellIconKind::PowerShell,
            None,
            "builtin",
            true,
            false,
            UiKind::Local,
            "fas fa-terminal",
        )
    },
    PreviewProfile {
        host: "",
        port: "22",
        username: "root",
        connectable: true,
        ..p(
            "tpl-ssh",
            "connections_ui.tpl_ssh",
            "",
            ShellIconKind::Ssh,
            Some(UiBadge::Ssh),
            "builtin",
            true,
            true,
            UiKind::Ssh,
            "fas fa-desktop",
        )
    },
    PreviewProfile {
        host: "",
        port: "23",
        connectable: true,
        ..p(
            "tpl-telnet",
            "connections_ui.tpl_telnet",
            "",
            ShellIconKind::Telnet,
            Some(UiBadge::Telnet),
            "builtin",
            true,
            true,
            UiKind::Telnet,
            "fas fa-network-wired",
        )
    },
    PreviewProfile {
        target: "wsl.exe",
        connectable: false,
        ..p(
            "wsl-default",
            "connections_ui.demo_wsl_default",
            "C:\\WINDOWS\\system32\\wsl.exe",
            ShellIconKind::Wsl,
            None,
            "builtin",
            true,
            false,
            UiKind::Wsl,
            "fab fa-linux",
        )
    },
    PreviewProfile {
        host: "Ubuntu-24.04",
        target: "wsl.exe",
        connectable: false,
        ..p(
            "wsl-ubuntu",
            "connections_ui.demo_wsl_ubuntu",
            "C:\\WINDOWS\\system32\\wsl.exe",
            ShellIconKind::Ubuntu,
            None,
            "builtin",
            true,
            false,
            UiKind::Wsl,
            "fab fa-linux",
        )
    },
    PreviewProfile {
        device: "COM1",
        connectable: true,
        ..p(
            "serial-std",
            "connections_ui.demo_serial_std",
            "COM1",
            ShellIconKind::Serial,
            Some(UiBadge::Serial),
            "builtin",
            true,
            false,
            UiKind::Serial,
            "fas fa-microchip",
        )
    },
    PreviewProfile {
        device: "COM3",
        connectable: true,
        ..p(
            "serial-wch",
            "connections_ui.demo_serial_wch",
            "COM3",
            ShellIconKind::Serial,
            Some(UiBadge::Serial),
            "builtin",
            true,
            false,
            UiKind::Serial,
            "fas fa-microchip",
        )
    },
    PreviewProfile {
        device: "",
        connectable: true,
        ..p(
            "tpl-serial",
            "connections_ui.tpl_serial",
            "",
            ShellIconKind::Serial,
            Some(UiBadge::Serial),
            "builtin",
            true,
            true,
            UiKind::Serial,
            "fas fa-microchip",
        )
    },
    PreviewProfile {
        host: "",
        port: "1234",
        connectable: true,
        ..p(
            "tpl-raw",
            "connections_ui.tpl_raw",
            "",
            ShellIconKind::Telnet,
            Some(UiBadge::Telnet),
            "builtin",
            true,
            true,
            UiKind::Telnet,
            "fas fa-network-wired",
        )
    },
    PreviewProfile {
        host: "Ubuntu-24.04",
        target: "wsl.exe",
        connectable: false,
        ..p(
            "wsl-system",
            "connections_ui.demo_system_default",
            "C:\\WINDOWS\\system32\\wsl.exe",
            ShellIconKind::Ubuntu,
            None,
            "builtin",
            true,
            false,
            UiKind::Wsl,
            "fab fa-linux",
        )
    },
];

#[derive(Clone, Copy)]
struct PreviewGroup {
    id: &'static str,
    name_key: &'static str,
    editable: bool,
}

const GROUPS: &[PreviewGroup] = &[
    PreviewGroup {
        id: "ungrouped",
        name_key: "connections.group_ungrouped",
        editable: false,
    },
    PreviewGroup {
        id: "pc",
        name_key: "connections_ui.demo.group_pc",
        editable: true,
    },
    PreviewGroup {
        id: "sshconfig",
        name_key: "connections_ui.group_ssh_config",
        editable: false,
    },
    PreviewGroup {
        id: "builtin",
        name_key: "connections_ui.group_builtin",
        editable: false,
    },
];

fn profile_by_id(id: &str) -> Option<&'static PreviewProfile> {
    PROFILES.iter().find(|p| p.id == id)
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
        active_tab: UiModalTab::General,
        name: String::new(),
        group: String::new(),
        icon: "fas fa-terminal".to_string(),
        color: "#000000".to_string(),
        disable_dynamic_title: false,
        session_end: UiSessionEnd::Auto,
        clear_terminal: matches!(kind, UiKind::Ssh),
        connectable: matches!(kind, UiKind::Ssh | UiKind::Serial | UiKind::Telnet),
        connection_mode: UiConnMode::Direct,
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
        proxy_host: String::new(),
        proxy_port: "5000".to_string(),
        auth: UiAuth::Auto,
        has_saved_password: false,
        private_keys: Vec::new(),
        forwards: Vec::new(),
        new_forward_type: UiForwardType::Local,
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
        rtscts: false,
        xon: false,
        xoff: false,
        xany: false,
        slow_feed: false,
        local_argv_mode: false,
        local_command: String::new(),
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

fn modal_from_profile(profile: &PreviewProfile) -> UiModal {
    let mut modal = default_modal(profile.kind);
    modal.name = t(profile.name_key);
    modal.group = match profile.group {
        "pc" => t("connections_ui.demo.group_pc"),
        _ => String::new(),
    };
    modal.icon = profile.icon_text.to_string();
    modal.color = profile.color.to_string();
    modal.connectable = profile.connectable;
    modal.clear_terminal = matches!(profile.kind, UiKind::Ssh) && profile.id != "tpl-ssh";
    modal.disable_dynamic_title = profile.id == "pc-ubuntu";
    match profile.kind {
        UiKind::Ssh => {
            modal.host = profile.host.to_string();
            modal.port = profile.port.to_string();
            modal.username = profile.username.to_string();
            modal.auth = if profile.id == "pc-ubuntu" {
                UiAuth::Key
            } else {
                UiAuth::Auto
            };
            if profile.id == "pc-ubuntu" {
                modal.private_keys = vec!["C:\\Users\\admin\\.ssh\\id_ed25519".to_string()];
            }
            modal.forwards = vec![
                UiForward {
                    kind: UiForwardType::Local,
                    host: "127.0.0.1".into(),
                    port: "8000".into(),
                    target_host: "127.0.0.1".into(),
                    target_port: "80".into(),
                    description: "Web app".into(),
                },
                UiForward {
                    kind: UiForwardType::Remote,
                    host: "0.0.0.0".into(),
                    port: "9000".into(),
                    target_host: "127.0.0.1".into(),
                    target_port: "9000".into(),
                    description: "Debug".into(),
                },
            ];
            modal.scripts = vec![
                UiScript {
                    expect: "login:".into(),
                    send: "ubuntu".into(),
                    is_regex: false,
                    optional: false,
                },
                UiScript {
                    expect: "^Welcome".into(),
                    send: "echo ready".into(),
                    is_regex: true,
                    optional: false,
                },
            ];
        }
        UiKind::Serial => {
            modal.device = profile.device.to_string();
            modal.icon = "fas fa-microchip".to_string();
        }
        UiKind::Telnet => {
            modal.host = profile.host.to_string();
            modal.port = profile.port.to_string();
            modal.input_mode = UiInputMode::Readline;
            modal.output_newlines = UiNewline::Crlf;
            if profile.id == "tpl-raw" {
                modal.input_mode = UiInputMode::Normal;
                modal.output_newlines = UiNewline::Keep;
            }
        }
        UiKind::Local => {
            modal.local_command = profile.target.to_string();
            modal.env = vec![("TERM".into(), "xterm-256color".into())];
        }
        UiKind::Wsl => {
            modal.wsl_distro = if profile.host.is_empty() {
                modal.wsl_distro
            } else {
                profile.host.to_string()
            };
            modal.wsl_user = if profile.id == "wsl-system" {
                "pttest".to_string()
            } else {
                String::new()
            };
            modal.wsl_program = "/bin/bash".to_string();
            modal.wsl_args = "--login".to_string();
            modal.env = vec![("TERM".into(), "xterm-256color".into())];
        }
    }
    modal
}

fn defaults_modal(kind: UiKind, from_group: bool) -> UiModal {
    let mut modal = default_modal(kind);
    modal.defaults_mode = true;
    modal.defaults_from_group = from_group;
    modal.icon = match kind {
        UiKind::Ssh => "fas fa-desktop".into(),
        UiKind::Serial => "fas fa-microchip".into(),
        UiKind::Telnet => "fas fa-network-wired".into(),
        _ => "fas fa-terminal".into(),
    };
    if kind == UiKind::Local {
        modal.env = Vec::new();
    }
    modal
}

fn group_modal_pc() -> UiGroupModal {
    UiGroupModal {
        editing_id: Some("pc"),
        name: t("connections_ui.demo.group_pc"),
        parent: String::new(),
        icon: "far fa-folder".to_string(),
        color: "#0275d8".to_string(),
    }
}

fn group_modal_new() -> UiGroupModal {
    UiGroupModal {
        editing_id: None,
        name: String::new(),
        parent: String::new(),
        icon: "far fa-folder".to_string(),
        color: "#000000".to_string(),
    }
}

// ---------------------------------------------------------------------------
// State transitions (local preview only; no Core / persistence)
// ---------------------------------------------------------------------------

impl ConnectionsUi {
    pub(super) fn apply_scene(&mut self, scene: &str) {
        *self = Self::default();
        match scene {
            "new-menu" => {
                self.new_menu_open = true;
            }
            "picker" => {
                self.picker_open = true;
                self.picker_selected = 0;
            }
            "advanced" => {
                self.page_tab = UiPageTab::Advanced;
            }
            "ssh-general" | "ssh-ports" | "ssh-advanced" | "ssh-ciphers" | "ssh-scripts"
            | "ssh-input" => {
                let profile = profile_by_id("pc-ubuntu").expect("pc-ubuntu");
                let mut modal = modal_from_profile(profile);
                modal.active_tab = match scene {
                    "ssh-ports" => UiModalTab::Ports,
                    "ssh-advanced" => UiModalTab::Advanced,
                    "ssh-ciphers" => UiModalTab::Ciphers,
                    "ssh-scripts" => UiModalTab::LoginScripts,
                    "ssh-input" => UiModalTab::Input,
                    _ => UiModalTab::General,
                };
                self.modal = Some(modal);
            }
            "serial-general" | "serial-advanced" => {
                let profile = profile_by_id("serial-wch").expect("serial-wch");
                let mut modal = modal_from_profile(profile);
                modal.active_tab = if scene == "serial-advanced" {
                    UiModalTab::Advanced
                } else {
                    UiModalTab::General
                };
                self.modal = Some(modal);
            }
            "local-general" => {
                let profile = profile_by_id("pc-bash").expect("pc-bash");
                self.modal = Some(modal_from_profile(profile));
            }
            "telnet-general" => {
                let mut modal = default_modal(UiKind::Telnet);
                modal.name = "192.168.1.10".into();
                modal.host = "192.168.1.10".into();
                modal.port = "23".into();
                modal.input_mode = UiInputMode::Readline;
                modal.output_newlines = UiNewline::Crlf;
                modal.output_mode = UiOutputMode::Normal;
                modal.icon = "fas fa-network-wired".into();
                self.modal = Some(modal);
            }
            "group-edit" => {
                self.group_modal = Some(group_modal_pc());
            }
            "new-group" => {
                self.group_modal = Some(group_modal_new());
            }
            "defaults-ssh" => {
                self.page_tab = UiPageTab::Advanced;
                self.modal = Some(defaults_modal(UiKind::Ssh, false));
            }
            "delete-group" => {
                self.delete_group = Some(UiDeleteGroup {
                    id: "pc",
                    name: t("connections_ui.demo.group_pc"),
                    has_profiles: true,
                });
            }
            _ => {}
        }
    }
}

impl GuiApp {
    pub(super) fn ui_picker_indices(&self) -> Vec<usize> {
        let ui = &self.connections_ui;
        let mut out: Vec<usize> = Vec::new();
        for (idx, profile) in PROFILES.iter().enumerate() {
            if profile.template && !ui.hidden.contains(profile.id) && !ui.deleted.contains(profile.id)
            {
                out.push(idx);
            }
        }
        for (idx, profile) in PROFILES.iter().enumerate() {
            if !profile.template
                && !ui.hidden.contains(profile.id)
                && !ui.deleted.contains(profile.id)
            {
                out.push(idx);
            }
        }
        out
    }

    fn ui_open_modal(&mut self, modal: UiModal, cx: &mut Context<Self>) {
        self.connections_ui.modal = Some(modal);
        self.connections_ui.picker_open = false;
        self.connections_ui.new_menu_open = false;
        self.connections_ui.dropdown = None;
        cx.notify();
    }

    fn ui_open_profile_edit(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(profile) = profile_by_id(id) {
            let modal = modal_from_profile(profile);
            self.ui_open_modal(modal, cx);
        }
    }

    fn ui_open_profile_from_picker(&mut self, idx: usize, cx: &mut Context<Self>) {
        let indices = self.ui_picker_indices();
        let Some(&profile_idx) = indices.get(idx) else {
            return;
        };
        let profile = &PROFILES[profile_idx];
        let mut modal = modal_from_profile(profile);
        if profile.template {
            modal.name.clear();
        } else if !profile.builtin {
            let base = modal.name.clone();
            modal.name = t_args("connections.copy_name", &[("name", base)]);
        }
        self.ui_open_modal(modal, cx);
    }

    fn ui_close_modal(&mut self, cx: &mut Context<Self>) {
        self.connections_ui.modal = None;
        self.connections_ui.dropdown = None;
        cx.notify();
    }

    fn ui_close_picker(&mut self, cx: &mut Context<Self>) {
        self.connections_ui.picker_open = false;
        self.connections_ui.picker_selected = 0;
        cx.notify();
    }

    fn ui_confirm_picker(&mut self, cx: &mut Context<Self>) {
        let idx = self.connections_ui.picker_selected;
        self.ui_open_profile_from_picker(idx, cx);
    }

    fn ui_open_group_modal(&mut self, group_id: Option<&'static str>, cx: &mut Context<Self>) {
        let modal = match group_id {
            Some("pc") => group_modal_pc(),
            Some(_) => group_modal_pc(),
            None => group_modal_new(),
        };
        self.connections_ui.group_modal = Some(modal);
        self.connections_ui.delete_group = None;
        self.connections_ui.dropdown = None;
        cx.notify();
    }

    fn ui_open_defaults(&mut self, kind: UiKind, from_group: bool, cx: &mut Context<Self>) {
        self.connections_ui.modal = Some(defaults_modal(kind, from_group));
        self.connections_ui.dropdown = None;
        cx.notify();
    }

    fn ui_toggle_hidden(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.connections_ui.hidden.remove(id) {
            self.connections_ui.hidden.insert(id.to_string());
        }
        cx.notify();
    }

    fn ui_toggle_collapsed(&mut self, group_id: &str, cx: &mut Context<Self>) {
        if !self.connections_ui.collapsed.remove(group_id) {
            self.connections_ui.collapsed.insert(group_id.to_string());
        }
        cx.notify();
    }

    fn ui_ask_delete_profile(&mut self, profile: &PreviewProfile, cx: &mut Context<Self>) {
        self.connections_ui.delete_profile = Some(UiDeleteProfile {
            id: profile.id.to_string(),
            name: t(profile.name_key),
        });
        cx.notify();
    }

    fn ui_confirm_delete_profile(&mut self, cx: &mut Context<Self>) {
        if let Some(confirm) = self.connections_ui.delete_profile.take() {
            self.connections_ui.deleted.insert(confirm.id);
        }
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
                    modal.output_mode = if idx == 0 {
                        UiOutputMode::Normal
                    } else {
                        UiOutputMode::Hex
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
            DropdownKind::Parity => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.parity = match idx {
                        0 => UiParity::None,
                        1 => UiParity::Even,
                        2 => UiParity::Odd,
                        3 => UiParity::Mark,
                        _ => UiParity::Space,
                    };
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
            DropdownKind::ProfileGroup => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    modal.group = if idx == 0 {
                        String::new()
                    } else {
                        t("connections_ui.demo.group_pc")
                    };
                }
            }
            DropdownKind::ParentGroup => {
                if let Some(group) = self.connections_ui.group_modal.as_mut() {
                    group.parent = if idx == 0 {
                        String::new()
                    } else {
                        t("connections_ui.demo.group_pc")
                    };
                }
            }
            DropdownKind::DefaultProfile => {
                self.connections_ui.advanced.default_config = label.to_string();
            }
            DropdownKind::TerminalId => {
                self.connections_ui.advanced.terminal_id = if idx == 0 {
                    TerminalId::Wt
                } else {
                    TerminalId::Cygwin
                };
            }
            DropdownKind::QuickConnect => {
                self.connections_ui.advanced.quick_connect = match idx {
                    0 => QuickKind::Ssh,
                    1 => QuickKind::Telnet,
                    _ => QuickKind::Serial,
                };
            }
            DropdownKind::ScriptMenu(script_idx) => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    if let Some(script) = modal.scripts.get_mut(script_idx) {
                        match idx {
                            0 => script.is_regex = false,
                            1 => script.is_regex = true,
                            2 => script.optional = !script.optional,
                            _ => {}
                        }
                    }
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
                self.ui_close_modal(cx);
                return Some(true);
            }
            return Some(false);
        }
        if self.connections_ui.group_modal.is_some() {
            if key == "escape" {
                self.connections_ui.group_modal = None;
                cx.notify();
                return Some(true);
            }
            return Some(false);
        }
        if self.connections_ui.picker_open {
            let count = self.ui_picker_indices().len();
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
                    self.ui_confirm_picker(cx);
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

fn label_div(text: impl Into<String>, p: &Palette) -> Div {
    div()
        .text_size(px(13.))
        .line_height(px(18.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text_primary)
        .child(SharedString::from(text.into()))
}

fn static_input(p: &Palette, value: &str, placeholder: &str, mono: bool) -> Div {
    let (text, color) = if value.is_empty() {
        (placeholder.to_string(), p.text_muted)
    } else {
        (value.to_string(), p.text_primary)
    };
    let mut el = div()
        .flex()
        .items_center()
        .w_full()
        .h(px(36.))
        .px(px(10.))
        .rounded(px(4.))
        .bg(p.bg_canvas)
        .border_1()
        .border_color(p.border_default)
        .overflow_hidden()
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(13.))
                .text_color(color)
                .child(SharedString::from(text)),
        );
    if mono {
        el = el.font_family(mono_font());
    }
    el
}

fn select_box(p: &Palette, value: &str, width: f32, height: f32) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .w(px(width))
        .h(px(height))
        .px(px(10.))
        .rounded(px(4.))
        .bg(p.bg_canvas)
        .border_1()
        .border_color(p.border_default)
        .text_size(px(13.))
        .text_color(p.text_primary)
        .child(
            div()
                .min_w(px(0.))
                .truncate()
                .child(SharedString::from(value.to_string())),
        )
        .child(icon("chevron-down", 13.0, p.text_secondary))
}

fn toggle_switch_ui(
    p: &Palette,
    id: String,
    checked: bool,
    cx: &mut Context<GuiApp>,
    on_toggle: impl Fn(&mut GuiApp) + 'static,
) -> AnyElement {
    let knob = if checked {
        div()
            .absolute()
            .right(px(3.))
            .top(px(2.))
            .w(px(14.))
            .h(px(14.))
            .rounded_full()
            .bg(p.text_inverse)
    } else {
        div()
            .absolute()
            .left(px(3.))
            .top(px(2.))
            .w(px(14.))
            .h(px(14.))
            .rounded_full()
            .bg(p.text_secondary)
    };
    div()
        .id(SharedString::from(id))
        .role(Role::Button)
        .aria_selected(checked)
        .relative()
        .flex()
        .items_center()
        .w(px(38.))
        .h(px(20.))
        .flex_shrink_0()
        .rounded_full()
        .bg(if checked { p.accent } else { p.bg_active })
        .border_1()
        .border_color(if checked { p.accent } else { p.border_default })
        .cursor_pointer()
        .hover(|s| s.opacity(0.9))
        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
            on_toggle(this);
            cx.notify();
        }))
        .child(knob)
        .into_any_element()
}

fn primary_button(
    p: &Palette,
    id: impl Into<SharedString>,
    label: String,
    icon_name: Option<&'static str>,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let mut el = div()
        .id(id.into())
        .role(Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(px(36.))
        .px(px(16.))
        .rounded(px(6.))
        .bg(p.accent)
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text_inverse)
        .cursor_pointer()
        .hover(|s| s.opacity(0.92))
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            on_click(this, window, cx)
        }));
    if let Some(icon_name) = icon_name {
        el = el.child(icon(icon_name, 13.0, p.text_inverse));
    }
    el.child(SharedString::from(label)).into_any_element()
}

fn danger_button(
    p: &Palette,
    id: impl Into<SharedString>,
    label: String,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    div()
        .id(id.into())
        .role(Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .justify_center()
        .h(px(36.))
        .px(px(16.))
        .rounded(px(6.))
        .bg(p.danger)
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text_inverse)
        .cursor_pointer()
        .hover(|s| s.opacity(0.92))
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            on_click(this, window, cx)
        }))
        .child(SharedString::from(label))
        .into_any_element()
}

fn secondary_button(
    p: &Palette,
    id: impl Into<SharedString>,
    label: String,
    icon_name: Option<&'static str>,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let mut el = div()
        .id(id.into())
        .role(Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .h(px(34.))
        .px(px(12.))
        .rounded(px(5.))
        .bg(p.bg_surface)
        .border_1()
        .border_color(p.border_default)
        .text_size(px(13.))
        .text_color(p.text_primary)
        .cursor_pointer()
        .hover(|s| s.bg(p.bg_hover).border_color(p.border_strong))
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            on_click(this, window, cx)
        }));
    if let Some(icon_name) = icon_name {
        el = el.child(icon(icon_name, 13.0, p.text_secondary));
    }
    el.child(SharedString::from(label)).into_any_element()
}

fn ui_tight_rows(rows: Vec<AnyElement>) -> Vec<AnyElement> {
    vec![div()
        .flex()
        .flex_col()
        .gap(px(0.))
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
        .child(toggle_switch_ui(p, id.to_string(), checked, cx, move |this| {
            if let Some(m) = this.connections_ui.modal.as_mut() {
                toggle(m);
            }
        }))
        .into_any_element()
}

fn anchor_wrap(
    child: AnyElement,
    width: Option<f32>,
    anchors: Rc<RefCell<HashMap<DropdownKind, Bounds<Pixels>>>>,
    kind: DropdownKind,
) -> AnyElement {
    let mut wrapper = div().flex_shrink_0();
    wrapper = match width {
        Some(w) => wrapper.w(px(w)),
        None => wrapper.w_full(),
    };
    wrapper
        .child(child)
        .on_children_prepainted(move |bounds, _window, _cx| {
            if let Some(b) = bounds.first() {
                anchors.borrow_mut().insert(kind, *b);
            }
        })
        .into_any_element()
}

fn badge_element(label: String, bg: Rgba, fg: Rgba) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .h(px(18.))
        .px(px(6.))
        .rounded(px(4.))
        .bg(bg)
        .text_size(px(11.))
        .line_height(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .flex_shrink_0()
        .child(SharedString::from(label))
        .into_any_element()
}

fn profile_badge(profile: &PreviewProfile, p: &Palette) -> Option<AnyElement> {
    profile.badge.map(|badge| match badge {
        UiBadge::Ssh => badge_element(t("connections_ui.badge_ssh"), p.bg_active, p.text_primary),
        UiBadge::Serial => {
            badge_element(t("connections_ui.badge_serial"), p.success, p.text_inverse)
        }
        UiBadge::Telnet => {
            badge_element(t("connections_ui.badge_telnet"), p.info, p.text_inverse)
        }
    })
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
        .w(px(36.))
        .h(px(36.))
        .flex_shrink_0()
        .rounded(px(4.))
        .bg(p.bg_canvas)
        .border_1()
        .border_color(p.border_default)
        .child(shell_badge(shell_kind, 22.0, Some(theme), None, None))
        .into_any_element()
}

fn form_row(
    p: &Palette,
    title: String,
    desc: Option<String>,
    control_width: f32,
    control: AnyElement,
) -> AnyElement {
    let mut left = div().flex().flex_col().gap(px(2.)).flex_1().min_w(px(0.)).child(
        div()
            .text_size(px(14.))
            .line_height(px(20.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.text_primary)
            .child(SharedString::from(title)),
    );
    if let Some(desc) = desc {
        if !desc.is_empty() {
            left = left.child(
                div()
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(desc)),
            );
        }
    }
    div()
        .flex()
        .items_center()
        .gap(px(20.))
        .w_full()
        .min_h(px(56.))
        .py(px(8.))
        .child(left)
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .w(px(control_width))
                .flex_shrink_0()
                .child(control),
        )
        .into_any_element()
}

fn required_checkbox(
    p: &Palette,
    id: String,
    label: &'static str,
    checked: bool,
    cx: &mut Context<GuiApp>,
    on_toggle: impl Fn(&mut GuiApp) + 'static,
) -> AnyElement {
    div()
        .id(SharedString::from(id))
        .role(Role::Button)
        .aria_label(label.to_string())
        .aria_selected(checked)
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(26.))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
            on_toggle(this);
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .w(px(15.))
                .h(px(15.))
                .rounded(px(3.))
                .bg(if checked { p.accent } else { p.bg_canvas })
                .border_1()
                .border_color(if checked { p.accent } else { p.border_strong })
                .child(if checked {
                    icon("check", 10.0, p.text_inverse).into_any_element()
                } else {
                    div().into_any_element()
                }),
        )
        .child(
            div()
                .text_size(px(13.))
                .text_color(p.text_primary)
                .child(SharedString::from(label)),
        )
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Page rendering
// ---------------------------------------------------------------------------

impl GuiApp {
    pub(super) fn render_connections_ui_page(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::from_theme(&self.theme);
        let page_tab = self.connections_ui.page_tab;

        let title = div()
            .id("connections-title")
            .flex()
            .items_center()
            .h(px(32.))
            .mb(px(8.))
            .text_size(px(24.))
            .line_height(px(30.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(p.text_primary)
            .child(SharedString::from(t("connections_ui.page_title")));

        let tabs = tab_strip(
            &p,
            vec![
                TabStripItem {
                    id: "connections-tab-configs",
                    label: t("connections_ui.tab_profiles"),
                    active: page_tab == UiPageTab::Configs,
                    on_click: Box::new(|this, cx| {
                        this.connections_ui.page_tab = UiPageTab::Configs;
                        this.connections_ui.new_menu_open = false;
                        this.connections_ui.dropdown = None;
                        cx.notify();
                    }),
                },
                TabStripItem {
                    id: "connections-tab-advanced",
                    label: t("connections_ui.tab_advanced"),
                    active: page_tab == UiPageTab::Advanced,
                    on_click: Box::new(|this, cx| {
                        this.connections_ui.page_tab = UiPageTab::Advanced;
                        this.connections_ui.new_menu_open = false;
                        this.connections_ui.dropdown = None;
                        cx.notify();
                    }),
                },
            ],
            cx,
        );

        let body = match page_tab {
            UiPageTab::Configs => self.render_ui_configs_tab(&p, cx),
            UiPageTab::Advanced => self.render_ui_advanced_tab(&p, cx),
        };

        div()
            .id("connections-page")
            .size_full()
            .min_w(px(0.))
            .min_h(px(0.))
            .flex()
            .flex_col()
            .bg(p.bg_canvas)
            .child(
                div()
                    .w_full()
                    .max_w(px(CONTENT_MAX_W))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.))
                    .px(px(CONTENT_PAD_X))
                    .pt(px(PAGE_TOP))
                    .pb(px(16.))
                    .child(title)
                    .child(tabs)
                    .child(body),
            )
            .into_any_element()
    }

    fn render_ui_configs_tab(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        // Default config row
        let default_label = self.connections_ui.advanced.default_config.clone();
        let default_trigger = select_box(p, &default_label, 195., 36.);
        let default_anchor = anchor_wrap(
            default_trigger.into_any_element(),
            Some(195.),
            self.connections_ui.anchors.clone(),
            DropdownKind::DefaultProfile,
        );
        let default_row = div()
            .flex()
            .items_center()
            .gap(px(20.))
            .w_full()
            .h(px(36.))
            .mb(px(10.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(SharedString::from(t("connections_ui.default_profile"))),
            )
            .child(
                div()
                    .id("connections-default-profile")
                    .w(px(195.))
                    .flex_shrink_0()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.connections_ui.new_menu_open = false;
                        this.connections_ui.dropdown =
                            if this.connections_ui.dropdown == Some(DropdownKind::DefaultProfile) {
                                None
                            } else {
                                Some(DropdownKind::DefaultProfile)
                            };
                        cx.notify();
                    }))
                    .child(default_anchor),
            );

        // Filter row + New button
        let search = div()
            .id("connections-filter-box")
            .flex()
            .items_center()
            .gap(px(8.))
            .flex_1()
            .min_w(px(0.))
            .h(px(36.))
            .px(px(10.))
            .rounded(px(4.))
            .bg(p.bg_canvas)
            .border_1()
            .border_color(p.border_default)
            .child(icon("search", 15.0, p.text_secondary))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(14.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("connections_ui.filter"))),
            );

        let new_bounds = self.connections_ui.new_button_bounds.clone();
        let open_new_menu = self.connections_ui.new_menu_open;
        let new_button = div()
            .id("connections-new")
            .role(Role::Button)
            .aria_label(t("connections_ui.new"))
            .aria_expanded(open_new_menu)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .h(px(36.))
            .px(px(12.))
            .rounded(px(6.))
            .bg(p.accent)
            .cursor_pointer()
            .hover(|s| s.opacity(0.92))
            .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                this.connections_ui.dropdown = None;
                this.connections_ui.new_menu_open = !this.connections_ui.new_menu_open;
                cx.notify();
            }))
            .child(icon("plus", 13.0, p.text_inverse))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_inverse)
                    .child(SharedString::from(t("connections_ui.new"))),
            )
            .child(icon("caret-down", 10.0, p.text_inverse));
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
            .gap(px(12.))
            .w_full()
            .mb(px(12.))
            .child(search)
            .child(new_wrap);

        // Group tree card
        let list = self.render_ui_profile_tree(p, cx);

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .child(default_row)
            .child(filter_row)
            .child(list)
            .into_any_element()
    }

    fn render_ui_profile_tree(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let collapsed = self.connections_ui.collapsed.clone();
        let mut children: Vec<AnyElement> = Vec::new();
        for group in GROUPS {
            children.push(self.render_ui_group_header(group, p, cx));
            if collapsed.contains(group.id) {
                continue;
            }
            for (idx, profile) in PROFILES.iter().enumerate() {
                if profile.group != group.id {
                    continue;
                }
                if self.connections_ui.deleted.contains(profile.id) {
                    continue;
                }
                children.push(self.render_ui_profile_row(idx, profile, p, cx));
            }
        }
        if children.is_empty() {
            div()
                .id("connections-list")
                .flex()
                .flex_1()
                .min_h(px(160.))
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .rounded(px(8.))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.border_subtle)
                .child(icon("terminal", 26.0, p.text_muted))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(p.text_muted)
                        .child(SharedString::from(t("connections.empty"))),
                )
                .into_any_element()
        } else {
            div()
                .id("connections-list")
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .rounded(px(8.))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.border_subtle)
                .overflow_y_scroll()
                .py(px(4.))
                .children(children)
                .into_any_element()
        }
    }

    fn render_ui_group_header(
        &mut self,
        group: &'static PreviewGroup,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let collapsed = self.connections_ui.collapsed.contains(group.id);
        let hover_group: &'static str = match group.id {
            "pc" => "conn-grp-pc",
            "sshconfig" => "conn-grp-sshconfig",
            "builtin" => "conn-grp-builtin",
            _ => "conn-grp-ungrouped",
        };
        let mut row = div()
            .id(SharedString::from(format!("conn-ui-group-{}", group.id)))
            .group(hover_group)
            .role(Role::Button)
            .aria_label(t(group.name_key))
            .flex()
            .items_center()
            .gap(px(8.))
            .w_full()
            .h(px(LIST_GROUP_H))
            .px(px(12.))
            .rounded(px(4.))
            .cursor_pointer()
            .hover(|s| s.bg(p.bg_hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                this.ui_toggle_collapsed(group.id, cx);
            }))
            .child(icon(
                if collapsed { "folder" } else { "folder-open" },
                15.0,
                p.text_muted,
            ))
            .child(
                div()
                    .text_size(px(14.))
                    .line_height(px(18.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(SharedString::from(t(group.name_key))),
            )
            .child(div().flex_1());

        if group.editable {
            let group_id = group.id;
            row = row.child(tip(
                div()
                    .id(SharedString::from(format!("conn-edit-group-{}", group.id)))
                    .role(Role::Button)
                    .aria_label(t("connections.edit"))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(24.))
                    .h(px(24.))
                    .rounded(px(4.))
                    .opacity(0.)
                    .group_hover(hover_group, |s| s.opacity(1.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_active))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        cx.stop_propagation();
                        this.ui_open_group_modal(Some(group_id), cx);
                    }))
                    .child(icon("pencil", 13.0, p.text_secondary)),
                t("connections.edit"),
                p,
            ));
            let group_name = t(group.name_key);
            row = row.child(tip(
                div()
                    .id(SharedString::from(format!("conn-del-group-{}", group.id)))
                    .role(Role::Button)
                    .aria_label(t("connections_ui.delete"))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(24.))
                    .h(px(24.))
                    .rounded(px(4.))
                    .opacity(0.)
                    .group_hover(hover_group, |s| s.opacity(1.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_active))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        cx.stop_propagation();
                        this.connections_ui.delete_group = Some(UiDeleteGroup {
                            id: group_id,
                            name: group_name.clone(),
                            has_profiles: PROFILES.iter().any(|p| p.group == group_id),
                        });
                        cx.notify();
                    }))
                    .child(icon("trash", 13.0, p.text_secondary)),
                t("connections_ui.delete"),
                p,
            ));
        }
        row.into_any_element()
    }

    fn render_ui_profile_row(
        &mut self,
        _idx: usize,
        profile: &'static PreviewProfile,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hidden = self.connections_ui.hidden.contains(profile.id);
        let read_only = profile.builtin || profile.template;
        let name = t(profile.name_key);
        let mut row = div()
            .id(SharedString::from(format!("conn-row-{}", profile.id)))
            .group("conn-row")
            .role(Role::Button)
            .aria_label(name.clone())
            .flex()
            .items_center()
            .gap(px(8.))
            .w_full()
            .h(px(LIST_ROW_H))
            .pl(px(28.))
            .pr(px(10.))
            .rounded(px(4.))
            .opacity(if hidden { 0.55 } else { 1.0 })
            .hover(|s| s.bg(p.bg_hover));

        if !read_only {
            let id = profile.id.to_string();
            row = row.cursor_pointer().on_click(cx.listener(
                move |this, _: &ClickEvent, _window, cx| {
                    this.ui_open_profile_edit(&id.clone(), cx);
                },
            ));
        }

        row = row
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(18.))
                    .h(px(18.))
                    .flex_shrink_0()
                    .child(shell_badge(profile.icon, 18.0, Some(&self.theme), None, None)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(px(170.))
                    .truncate()
                    .text_size(px(14.))
                    .line_height(px(18.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(SharedString::from(name)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(profile.description.to_string())),
            );

        let mut actions = div().flex().items_center().gap(px(0.)).flex_shrink_0();

        if !profile.template {
            let pid = profile.id.to_string();
            let play = tip(
                div()
                    .id(SharedString::from(format!("conn-play-{}", profile.id)))
                    .role(Role::Button)
                    .aria_label(t("connections_ui.launch"))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(24.))
                    .h(px(24.))
                    .rounded(px(4.))
                    .opacity(0.)
                    .group_hover("conn-row", |s| s.opacity(1.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_active))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        cx.stop_propagation();
                        this.open_session_for_profile(&pid.clone(), cx);
                    }))
                    .child(icon("play", 12.0, p.text_secondary)),
                t("connections_ui.launch"),
                p,
            );
            actions = actions.child(play);
        }

        let duplicate = tip(
            div()
                .id(SharedString::from(format!("conn-dup-{}", profile.id)))
                .role(Role::Button)
                .aria_label(t("connections_ui.duplicate"))
                .flex()
                .items_center()
                .justify_center()
                .w(px(24.))
                .h(px(24.))
                .rounded(px(4.))
                .opacity(0.)
                .group_hover("conn-row", |s| s.opacity(1.))
                .cursor_pointer()
                .hover(|s| s.bg(p.bg_active))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    cx.stop_propagation();
                    let mut modal = modal_from_profile(profile);
                    modal.name = t_args(
                        "connections.copy_name",
                        &[("name", t(profile.name_key))],
                    );
                    this.ui_open_modal(modal, cx);
                }))
                .child(icon("copy", 12.0, p.text_secondary)),
            t("connections_ui.duplicate"),
            p,
        );
        actions = actions.child(duplicate);

        let eye_id = profile.id.to_string();
        let eye_label = if hidden {
            t("connections_ui.show")
        } else {
            t("connections_ui.hide")
        };
        let eye = tip(
            div()
                .id(SharedString::from(format!("conn-eye-{}", profile.id)))
                .role(Role::Button)
                .aria_label(eye_label.clone())
                .flex()
                .items_center()
                .justify_center()
                .w(px(24.))
                .h(px(24.))
                .rounded(px(4.))
                .opacity(0.)
                .group_hover("conn-row", |s| s.opacity(1.))
                .cursor_pointer()
                .hover(|s| s.bg(p.bg_active))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    cx.stop_propagation();
                    this.ui_toggle_hidden(&eye_id.clone(), cx);
                }))
                .child(icon(
                    if hidden { "eye" } else { "eye-slash" },
                    13.0,
                    p.text_secondary,
                )),
            eye_label,
            p,
        );
        actions = actions.child(eye);

        if !profile.builtin {
            let del_id = profile.id.to_string();
            let delete = tip(
                div()
                    .id(SharedString::from(format!("conn-del-{}", profile.id)))
                    .role(Role::Button)
                    .aria_label(t("connections_ui.delete"))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(24.))
                    .h(px(24.))
                    .rounded(px(4.))
                    .opacity(0.)
                    .group_hover("conn-row", |s| s.opacity(1.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_active))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        cx.stop_propagation();
                        if let Some(profile) = profile_by_id(&del_id) {
                            this.ui_ask_delete_profile(profile, cx);
                        }
                    }))
                    .child(icon("trash", 12.0, p.text_secondary)),
                t("connections_ui.delete"),
                p,
            );
            actions = actions.child(delete);
        }

        row = row.child(actions);
        if hidden {
            row = row.child(icon("eye-slash", 13.0, p.text_muted));
        }
        if let Some(badge) = profile_badge(profile, p) {
            row = row.child(badge);
        }
        row.into_any_element()
    }

    fn render_ui_advanced_tab(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let recent = self.connections_ui.advanced.show_recent.clone();
        let recent_input = div()
            .w(px(MODAL_CONTROL_W))
            .child(static_input(p, &recent, "0", false).into_any_element())
            .into_any_element();
        let row_recent = form_row(
            p,
            t("connections_ui.advanced_recent"),
            Some(t("connections_ui.advanced_recent_desc")),
            MODAL_CONTROL_W,
            recent_input,
        );

        let show_builtin = self.connections_ui.advanced.show_builtin;
        let row_builtin = form_row(
            p,
            t("connections_ui.advanced_builtin"),
            Some(t("connections_ui.advanced_builtin_desc")),
            MODAL_CONTROL_W,
            div()
                .flex()
                .justify_end()
                .w_full()
                .child(toggle_switch_ui(
                    p,
                    "ui-advanced-builtin".into(),
                    show_builtin,
                    cx,
                    |this| this.connections_ui.advanced.show_builtin = !this.connections_ui.advanced.show_builtin,
                ))
                .into_any_element(),
        );

        let ident_label = t(self.connections_ui.advanced.terminal_id.label_key());
        let ident = select_box(p, &ident_label, MODAL_CONTROL_W, 36.);
        let ident = div()
            .id("ui-advanced-ident")
            .w(px(MODAL_CONTROL_W))
            .cursor_pointer()
            .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                this.connections_ui.dropdown = if this.connections_ui.dropdown
                    == Some(DropdownKind::TerminalId)
                {
                    None
                } else {
                    Some(DropdownKind::TerminalId)
                };
                cx.notify();
            }))
            .child(anchor_wrap(
                ident.into_any_element(),
                Some(MODAL_CONTROL_W),
                self.connections_ui.anchors.clone(),
                DropdownKind::TerminalId,
            ));
        let row_ident = if cfg!(target_os = "windows") {
            form_row(
                p,
                t("connections_ui.advanced_ident"),
                Some(t("connections_ui.advanced_ident_desc")),
                MODAL_CONTROL_W,
                ident.into_any_element(),
            )
        } else {
            div().into_any_element()
        };

        let quick_label = t(self.connections_ui.advanced.quick_connect.label_key());
        let quick = select_box(p, &quick_label, MODAL_CONTROL_W, 36.);
        let quick = div()
            .id("ui-advanced-quick")
            .w(px(MODAL_CONTROL_W))
            .cursor_pointer()
            .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                this.connections_ui.dropdown = if this.connections_ui.dropdown
                    == Some(DropdownKind::QuickConnect)
                {
                    None
                } else {
                    Some(DropdownKind::QuickConnect)
                };
                cx.notify();
            }))
            .child(anchor_wrap(
                quick.into_any_element(),
                Some(MODAL_CONTROL_W),
                self.connections_ui.anchors.clone(),
                DropdownKind::QuickConnect,
            ));
        let row_quick = form_row(
            p,
            t("connections_ui.advanced_quick"),
            Some(t("connections_ui.advanced_quick_desc")),
            MODAL_CONTROL_W,
            quick.into_any_element(),
        );

        let defaults_header = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .w_full()
            .mt(px(12.))
            .mb(px(12.))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(SharedString::from(t("connections_ui.defaults_title"))),
            )
            .child(
                div()
                    .text_size(px(13.))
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
        ];
        let mut rows: Vec<AnyElement> = Vec::new();
        for (kind, group_name, key) in providers {
            let label = t(key);
            rows.push(
                div()
                    .id(SharedString::from(format!("ui-default-row-{}", kind.id())))
                    .group(group_name)
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .flex()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .h(px(38.))
                    .px(px(14.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.ui_open_defaults(kind, false, cx);
                    }))
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(p.text_primary)
                            .child(SharedString::from(label)),
                    )
                    .child(tip(
                        div()
                            .id(SharedString::from(format!("ui-default-restore-{}", kind.id())))
                            .role(Role::Button)
                            .aria_label(t("connections_ui.restore_defaults"))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(24.))
                            .h(px(24.))
                            .rounded(px(4.))
                            .opacity(0.)
                            .group_hover(group_name, |s| s.opacity(1.))
                            .cursor_pointer()
                            .hover(|s| s.bg(p.bg_active))
                            .on_click(cx.listener(|_, _: &ClickEvent, _window, cx| {
                                cx.stop_propagation();
                            }))
                            .child(icon("trash", 13.0, p.text_secondary)),
                        t("connections_ui.restore_defaults"),
                        p,
                    ))
                    .into_any_element(),
            );
        }
        let defaults_list = div()
            .flex()
            .flex_col()
            .w_full()
            .py(px(4.))
            .rounded(px(6.))
            .bg(p.bg_surface)
            .border_1()
            .border_color(p.border_subtle)
            .children(rows);

        div()
            .id("connections-advanced-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .overflow_y_scroll()
            .child(row_recent)
            .child(row_builtin)
            .child(row_ident)
            .child(row_quick)
            .child(defaults_header)
            .child(defaults_list)
            .child(div().h(px(24.)))
            .into_any_element()
    }
}

// ---------------------------------------------------------------------------
// Overlays (modals, picker, dropdowns, new menu)
// ---------------------------------------------------------------------------

impl GuiApp {
    pub(super) fn render_connections_ui_overlays(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = Palette::from_theme(&self.theme);
        let (vw, vh) = self.viewport;

        // Render the topmost overlay directly as a root child (like the other
        // window overlays). Lower modal layers stay in state and reappear when
        // the topmost one closes.
        if self.connections_ui.dropdown.is_some() {
            return Some(self.render_ui_dropdown_layer(&p, vw, vh, cx));
        }
        if self.connections_ui.new_menu_open {
            return Some(self.render_ui_new_menu_layer(&p, vw, vh, cx));
        }
        if self.connections_ui.picker_open {
            return Some(self.render_ui_picker_layer(&p, vw, vh, cx));
        }
        if let Some(confirm) = self.connections_ui.delete_profile.clone() {
            return Some(self.render_ui_delete_profile_layer(&confirm, &p, vw, vh, cx));
        }
        if let Some(confirm) = self.connections_ui.delete_group.clone() {
            return Some(self.render_ui_delete_group_layer(&confirm, &p, vw, vh, cx));
        }
        if let Some(modal) = self.connections_ui.modal.clone() {
            return Some(self.render_ui_edit_modal_layer(&modal, &p, vw, vh, cx));
        }
        if let Some(group) = self.connections_ui.group_modal.clone() {
            return Some(self.render_ui_group_modal_layer(&group, &p, vw, vh, cx));
        }
        None
    }

    fn overlay_backdrop(vw: f32, vh: f32, dim: bool) -> Div {
        let bg = if dim {
            Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.48,
            }
        } else {
            Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }
        };
        div()
            .absolute()
            .left(px(0.))
            .top(px(0.))
            .w(px(vw))
            .h(px(vh))
            .bg(bg)
    }

    fn render_ui_new_menu_layer(
        &mut self,
        p: &Palette,
        vw: f32,
        vh: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = *self.connections_ui.new_button_bounds.borrow();
        let panel = div()
            .id("connections-new-menu")
            .w(px(176.))
            .p(px(4.))
            .flex()
            .flex_col()
            .rounded(px(6.))
            .bg(p.bg_elevated)
            .border_1()
            .border_color(p.border_default)
            .shadow_md()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("connections-new-profile")
                    .role(Role::Button)
                    .aria_label(t("connections_ui.new_config"))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(34.))
                    .px(px(10.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .text_color(p.text_primary)
                    .hover(|s| s.bg(p.bg_hover))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.connections_ui.new_menu_open = false;
                        this.connections_ui.picker_open = true;
                        this.connections_ui.picker_selected = 0;
                        cx.notify();
                    }))
                    .child(icon("plus", 13.0, p.text_secondary))
                    .child(SharedString::from(t("connections_ui.new_config"))),
            )
            .child(
                div()
                    .id("connections-new-group")
                    .role(Role::Button)
                    .aria_label(t("connections_ui.new_group"))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(34.))
                    .px(px(10.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .text_color(p.text_primary)
                    .hover(|s| s.bg(p.bg_hover))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.connections_ui.new_menu_open = false;
                        this.ui_open_group_modal(None, cx);
                    }))
                    .child(icon("plus", 13.0, p.text_secondary))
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

        let backdrop = Self::overlay_backdrop(vw, vh, false)
            .id("connections-new-menu-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.connections_ui.new_menu_open = false;
                    cx.notify();
                }),
            )
            .child(menu);
        backdrop.into_any_element()
    }

    fn render_ui_picker_layer(
        &mut self,
        p: &Palette,
        vw: f32,
        vh: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let indices = self.ui_picker_indices();
        let selected = self.connections_ui.picker_selected.min(indices.len().saturating_sub(1));
        let width = PICKER_W.min((vw - 32.).max(320.));
        let height = (vh - 48.).clamp(360., 760.);
        let left = ((vw - width) / 2.).max(8.);
        let top = ((vh - height) / 2.).max(12.);
        let theme = self.theme.clone();

        let search = div()
            .flex()
            .items_center()
            .w_full()
            .h(px(46.))
            .px(px(16.))
            .bg(p.bg_elevated)
            .border_1()
            .border_color(p.accent)
            .rounded_t(px(6.))
            .text_size(px(15.))
            .text_color(p.text_muted)
            .child(SharedString::from(t("connections_ui.picker_placeholder")));

        let templates: Vec<usize> = indices
            .iter()
            .copied()
            .filter(|&i| PROFILES[i].template)
            .collect();
        let duplicates: Vec<usize> = indices
            .iter()
            .copied()
            .filter(|&i| !PROFILES[i].template)
            .collect();

        let mut list_children: Vec<AnyElement> = Vec::new();
        let mut global_idx = 0usize;
        if !templates.is_empty() {
            list_children.push(
                div()
                    .px(px(16.))
                    .pt(px(12.))
                    .pb(px(8.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from(t("connections_ui.picker_template")))
                    .into_any_element(),
            );
            for profile_idx in templates {
                list_children.push(self.render_ui_picker_row(
                    profile_idx,
                    global_idx,
                    selected,
                    false,
                    &theme,
                    p,
                    cx,
                ));
                global_idx += 1;
            }
        }
        if !duplicates.is_empty() {
            list_children.push(
                div()
                    .px(px(16.))
                    .pt(px(16.))
                    .pb(px(8.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from(t("connections_ui.picker_duplicate")))
                    .into_any_element(),
            );
            for profile_idx in duplicates {
                list_children.push(self.render_ui_picker_row(
                    profile_idx,
                    global_idx,
                    selected,
                    true,
                    &theme,
                    p,
                    cx,
                ));
                global_idx += 1;
            }
        }

        let card = div()
            .id("connections-picker")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .flex()
            .flex_col()
            .rounded(px(6.))
            .bg(p.bg_elevated)
            .border_1()
            .border_color(p.border_default)
            .shadow_md()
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
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .px(px(8.))
                    .pb(px(8.))
                    .children(list_children),
            );

        Self::overlay_backdrop(vw, vh, false)
            .id("connections-picker-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.ui_close_picker(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.ui_close_picker(cx);
                }),
            )
            .child(card)
            .into_any_element()
    }

    fn render_ui_picker_row(
        &mut self,
        profile_idx: usize,
        selected_idx: usize,
        selected: usize,
        duplicate: bool,
        theme: &ResolvedTheme,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let profile = &PROFILES[profile_idx];
        let base_name = t(profile.name_key);
        let title = if duplicate {
            match profile.group {
                "pc" => format!("{} / {}", t("connections_ui.demo.group_pc"), base_name),
                "sshconfig" => {
                    format!("{} / {}", t("connections_ui.group_ssh_config"), base_name)
                }
                _ => base_name,
            }
        } else {
            base_name
        };
        let is_selected = selected_idx == selected;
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
        let mut row = div()
            .id(SharedString::from(format!("connections-picker-row-{}", profile.id)))
            .role(Role::Button)
            .aria_label(title.clone())
            .aria_selected(is_selected)
            .flex()
            .items_center()
            .gap(px(8.))
            .w_full()
            .h(px(32.))
            .px(px(10.))
            .rounded(px(5.))
            .cursor_pointer()
            .bg(if is_selected { p.accent } else { p.bg_elevated })
            .hover(|s| {
                if is_selected {
                    s
                } else {
                    s.bg(p.bg_hover)
                }
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                this.connections_ui.picker_selected = selected_idx;
                this.ui_open_profile_from_picker(selected_idx, cx);
            }))
            .child(shell_badge(profile.icon, 16.0, Some(theme), None, None))
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(px(300.))
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(text_color)
                    .child(SharedString::from(title)),
            );
        if !profile.description.is_empty() {
            row = row.child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(13.))
                    .text_color(desc_color)
                    .child(SharedString::from(profile.description.to_string())),
            );
        } else {
            row = row.child(div().flex_1());
        }
        if is_selected {
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .h(px(19.))
                    .px(px(8.))
                    .rounded(px(10.))
                    .bg(p.bg_canvas)
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from("ENTER"))
                    .child(icon("arrow-right", 10.0, p.text_primary)),
            );
        }
        row.into_any_element()
    }

    fn render_ui_delete_profile_layer(
        &mut self,
        confirm: &UiDeleteProfile,
        p: &Palette,
        vw: f32,
        vh: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = 400.0_f32.min((vw - 32.).max(280.));
        let left = ((vw - width) / 2.).max(8.);
        let top = ((vh - 190.) / 2.).max(12.);
        let title = t_args("connections_ui.remove.title", &[("name", confirm.name.clone())]);
        let card = div()
            .id("connection-delete-dialog")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .flex()
            .flex_col()
            .gap(px(14.))
            .p(px(22.))
            .rounded(px(10.))
            .bg(p.bg_elevated)
            .border_1()
            .border_color(p.border_default)
            .shadow_md()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from(title)),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(t("connections_ui.remove.hint"))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(10.))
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
        Self::overlay_backdrop(vw, vh, true)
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
        let width = 440.0_f32.min((vw - 32.).max(300.));
        let left = ((vw - width) / 2.).max(8.);
        let top = ((vh - 220.) / 2.).max(12.);
        let title = t_args(
            "connections_ui.remove.group_title",
            &[("name", confirm.name.clone())],
        );
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from(title)),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(t("connections_ui.remove.group_hint"))),
            );
        if confirm.has_profiles {
            body = body.child(
                div()
                    .text_size(px(13.))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(t("connections_ui.remove.group_nonempty"))),
            );
        }
        let has_profiles = confirm.has_profiles;
        let actions = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(10.))
            .mt(px(4.))
            .child(if has_profiles {
                primary_button(
                    p,
                    "group-delete-move",
                    t("connections_ui.remove.move_ungrouped"),
                    None,
                    cx,
                    |this, _, cx| {
                        this.connections_ui.delete_group = None;
                        cx.notify();
                    },
                )
            } else {
                secondary_button(
                    p,
                    "group-delete-keep",
                    t("connections_ui.remove.keep"),
                    None,
                    cx,
                    |this, _, cx| {
                        this.connections_ui.delete_group = None;
                        cx.notify();
                    },
                )
            })
            .child(danger_button(
                p,
                "group-delete-confirm",
                t("connections_ui.remove.delete"),
                cx,
                |this, _, cx| {
                    this.connections_ui.delete_group = None;
                    this.connections_ui.group_modal = None;
                    cx.notify();
                },
            ));
        let card = div()
            .id("group-delete-dialog")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .flex()
            .flex_col()
            .gap(px(14.))
            .p(px(22.))
            .rounded(px(10.))
            .bg(p.bg_elevated)
            .border_1()
            .border_color(p.border_default)
            .shadow_md()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(body)
            .child(actions);
        Self::overlay_backdrop(vw, vh, true)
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

fn newline_options() -> Vec<DropOption> {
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
    .map(|n| DropOption {
        label: t(n.label_key()),
        desc: None,
        selected: false,
        header: false,
    })
    .collect()
}

struct DropOption {
    label: String,
    desc: Option<String>,
    selected: bool,
    header: bool,
}

impl GuiApp {
    fn dropdown_options(&self, kind: DropdownKind) -> Vec<DropOption> {
        match kind {
            DropdownKind::ConnectionMode => {
                let current = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .map(|m| m.connection_mode)
                    .unwrap_or(UiConnMode::Direct);
                [
                    UiConnMode::Direct,
                    UiConnMode::ProxyCommand,
                    UiConnMode::JumpHost,
                    UiConnMode::Socks,
                    UiConnMode::Http,
                ]
                .into_iter()
                .map(|mode| DropOption {
                    label: t(mode.label_key()),
                    desc: if mode.desc_key().is_empty() {
                        None
                    } else {
                        Some(t(mode.desc_key()))
                    },
                    selected: mode == current,
                    header: false,
                })
                .collect()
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
                    .map(|v| DropOption {
                        label: t(v.label_key()),
                        desc: None,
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
                .map(|mode| DropOption {
                    label: t(mode.label_key()),
                    desc: Some(t(mode.desc_key())),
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
                    .map(|mode| DropOption {
                        label: t(mode.label_key()),
                        desc: Some(t(mode.desc_key())),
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
                let mut values = vec![UiParity::None, UiParity::Even, UiParity::Odd];
                if cfg!(target_os = "windows") {
                    values.push(UiParity::Mark);
                    values.push(UiParity::Space);
                }
                values
                    .into_iter()
                    .map(|v| DropOption {
                        label: t(v.label_key()),
                        desc: None,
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
                .map(|v| DropOption {
                    label: t(v.label_key()),
                    desc: None,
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
                let pc = t("connections_ui.demo.group_pc");
                vec![
                    DropOption {
                        label: t("connections.group_ungrouped"),
                        desc: None,
                        selected: current.is_empty(),
                        header: false,
                    },
                    DropOption {
                        label: pc.clone(),
                        desc: None,
                        selected: current == pc,
                        header: false,
                    },
                ]
            }
            DropdownKind::ParentGroup => {
                let current = self
                    .connections_ui
                    .group_modal
                    .as_ref()
                    .map(|g| g.parent.clone())
                    .unwrap_or_default();
                let pc = t("connections_ui.demo.group_pc");
                vec![
                    DropOption {
                        label: t("connections.group_ungrouped"),
                        desc: None,
                        selected: current.is_empty(),
                        header: false,
                    },
                    DropOption {
                        label: pc.clone(),
                        desc: None,
                        selected: current == pc,
                        header: false,
                    },
                ]
            }
            DropdownKind::DefaultProfile => {
                let current = self.connections_ui.advanced.default_config.clone();
                let mut options = vec![DropOption {
                    label: t("connections_ui.custom_configs"),
                    desc: None,
                    selected: false,
                    header: true,
                }];
                for profile in PROFILES.iter().filter(|p| !p.builtin) {
                    let label = t(profile.name_key);
                    options.push(DropOption {
                        label: label.clone(),
                        desc: None,
                        selected: label == current,
                        header: false,
                    });
                }
                options.push(DropOption {
                    label: t("connections_ui.builtin_configs"),
                    desc: None,
                    selected: false,
                    header: true,
                });
                for profile in PROFILES
                    .iter()
                    .filter(|p| p.builtin && !p.template)
                {
                    let label = t(profile.name_key);
                    options.push(DropOption {
                        label: label.clone(),
                        desc: None,
                        selected: label == current,
                        header: false,
                    });
                }
                options
            }
            DropdownKind::TerminalId => {
                let current = self.connections_ui.advanced.terminal_id;
                [TerminalId::Wt, TerminalId::Cygwin]
                    .into_iter()
                    .map(|v| DropOption {
                        label: t(v.label_key()),
                        desc: None,
                        selected: v == current,
                        header: false,
                    })
                    .collect()
            }
            DropdownKind::QuickConnect => {
                let current = self.connections_ui.advanced.quick_connect;
                [QuickKind::Ssh, QuickKind::Telnet, QuickKind::Serial]
                    .into_iter()
                    .map(|v| DropOption {
                        label: t(v.label_key()),
                        desc: None,
                        selected: v == current,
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
                    DropOption {
                        label: t("connections_ui.scripts.exact"),
                        desc: None,
                        selected: script.is_some_and(|s| !s.is_regex),
                        header: false,
                    },
                    DropOption {
                        label: t("connections_ui.scripts.regex"),
                        desc: None,
                        selected: script.is_some_and(|s| s.is_regex),
                        header: false,
                    },
                    DropOption {
                        label: t("connections_ui.scripts.optional"),
                        desc: None,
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
            DropdownKind::ConnectionMode => 260.,
            DropdownKind::InputMode | DropdownKind::OutputMode => 220.,
            DropdownKind::DefaultProfile => 220.,
            DropdownKind::ScriptMenu(_) => 160.,
            _ => 150.,
        };
        let width = anchor
            .map(|b| f32::from(b.size.width))
            .unwrap_or(180.)
            .clamp(min_width, 320.);

        let rows: Vec<AnyElement> = options
            .into_iter()
            .enumerate()
            .map(|(idx, option)| {
                if option.header {
                    return div()
                        .px(px(10.))
                        .pt(px(8.))
                        .pb(px(4.))
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_muted)
                        .child(SharedString::from(option.label))
                        .into_any_element();
                }
                let label = option.label.clone();
                let mut row = div()
                    .id(SharedString::from(format!("ui-dropdown-row-{idx}")))
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .aria_selected(option.selected)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .w_full()
                    .min_h(px(if option.desc.is_some() { 44. } else { 32. }))
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.ui_dropdown_select(kind, idx, &label.clone(), cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(14.))
                            .flex_shrink_0()
                            .child(if option.selected {
                                icon("check", 12.0, p.accent).into_any_element()
                            } else {
                                div().into_any_element()
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .flex_1()
                            .min_w(px(0.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(if option.selected {
                                        p.text_primary
                                    } else {
                                        p.text_secondary
                                    })
                                    .child(SharedString::from(option.label)),
                            ),
                    );
                if let Some(desc) = option.desc {
                    row = row.child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(p.text_muted)
                            .child(SharedString::from(desc)),
                    );
                }
                row.into_any_element()
            })
            .collect();

        let panel = div()
            .id("connections-ui-dropdown")
            .w(px(width))
            .max_h(px(300.))
            .overflow_y_scroll()
            .p(px(4.))
            .flex()
            .flex_col()
            .rounded(px(6.))
            .bg(p.bg_elevated)
            .border_1()
            .border_color(p.border_default)
            .shadow_md()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(rows)
            .into_any_element();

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

        Self::overlay_backdrop(vw, vh, false)
            .id("connections-ui-dropdown-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.connections_ui.dropdown = None;
                    cx.notify();
                }),
            )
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
        .gap(px(4.))
        .w_full()
        .child(label_div(label, p))
        .child(control)
}

fn compact_select_control(
    p: &Palette,
    value: String,
    width: f32,
    kind: DropdownKind,
    anchors: Rc<RefCell<HashMap<DropdownKind, Bounds<Pixels>>>>,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let trigger = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .w(px(width))
        .h(px(32.))
        .px(px(10.))
        .rounded(px(4.))
        .bg(p.bg_active)
        .border_1()
        .border_color(p.border_subtle)
        .text_size(px(13.))
        .text_color(p.text_primary)
        .child(
            div()
                .min_w(px(0.))
                .truncate()
                .child(SharedString::from(value)),
        )
        .child(icon("chevron-down", 12.0, p.text_secondary));
    clickable_anchored(
        p,
        trigger.into_any_element(),
        width,
        kind,
        anchors,
        cx,
    )
}

fn clickable_anchored(
    _p: &Palette,
    trigger: AnyElement,
    width: f32,
    kind: DropdownKind,
    anchors: Rc<RefCell<HashMap<DropdownKind, Bounds<Pixels>>>>,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    div()
        .id(SharedString::from(format!("ui-select-{:?}", kind)))
        .role(Role::Button)
        .w(px(width))
        .flex_shrink_0()
        .cursor_pointer()
        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
            this.connections_ui.dropdown = if this.connections_ui.dropdown == Some(kind) {
                None
            } else {
                Some(kind)
            };
            cx.notify();
        }))
        .child(anchor_wrap(
            trigger,
            Some(width),
            anchors,
            kind,
        ))
        .into_any_element()
}

fn anchored_select_control(
    p: &Palette,
    value: String,
    width: f32,
    height: f32,
    kind: DropdownKind,
    anchors: Rc<RefCell<HashMap<DropdownKind, Bounds<Pixels>>>>,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let trigger = select_box(p, &value, width, height).into_any_element();
    clickable_anchored(p, trigger, width, kind, anchors, cx)
}

fn anchored_input_control(
    p: &Palette,
    value: &str,
    placeholder: &str,
    width: f32,
    kind: DropdownKind,
    anchors: Rc<RefCell<HashMap<DropdownKind, Bounds<Pixels>>>>,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let trigger = static_input(p, value, placeholder, false).into_any_element();
    clickable_anchored(p, trigger, width, kind, anchors, cx)
}

impl GuiApp {
    fn ui_modal_tabs(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tabs = tabs_for_kind(modal.kind);
        let active = modal.current_tab();
        let mut strip = div()
            .id("connection-tabs")
            .flex()
            .items_center()
            .gap(px(20.))
            .w_full()
            .h(px(38.))
            .border_b_1()
            .border_color(p.border_subtle)
            .mb(px(14.))
            .flex_shrink_0();
        for tab in tabs {
            let is_active = *tab == active;
            let label = t(tab.label_key());
            let button = div()
                .id(SharedString::from(format!("connection-tab-{}", tab.id())))
                .role(Role::Button)
                .aria_label(label.clone())
                .aria_selected(is_active)
                .relative()
                .flex()
                .items_center()
                .h(px(36.))
                .px(px(2.))
                .cursor_pointer()
                .text_size(px(14.))
                .line_height(px(20.))
                .font_weight(if is_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if is_active {
                    p.text_primary
                } else {
                    p.text_secondary
                })
                .hover(|s| s.text_color(p.text_primary))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    if let Some(modal) = this.connections_ui.modal.as_mut() {
                        modal.active_tab = *tab;
                    }
                    this.connections_ui.dropdown = None;
                    cx.notify();
                }))
                .child(SharedString::from(label))
                .child(
                    div()
                        .absolute()
                        .left(px(0.))
                        .right(px(0.))
                        .bottom(px(0.))
                        .h(px(2.))
                        .rounded(px(1.))
                        .bg(if is_active { p.accent } else { p.bg_elevated }),
                );
            strip = strip.child(button);
        }
        strip.into_any_element()
    }

    fn ui_modal_left_column(
        &mut self,
        modal: &UiModal,
        theme: &ResolvedTheme,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let anchors = self.connections_ui.anchors.clone();

        let name_field = modal_field(
            p,
            t("connections_ui.modal.name"),
            static_input(p, &modal.name, "", false),
        );

        let group_control = anchored_input_control(
            p,
            &modal.group,
            "Ungrouped",
            250.,
            DropdownKind::ProfileGroup,
            anchors.clone(),
            cx,
        );
        let group_field = modal_field(p, t("connections_ui.modal.group"), group_control);

        let icon_input = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(static_input(p, &modal.icon, "", false)),
            )
            .child(modal_icon_preview(&modal.icon, modal.kind, theme, p));
        let icon_field = modal_field(p, t("connections_ui.modal.icon"), icon_input);

        let color_field = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .w_full()
            .child(label_div(t("connections_ui.modal.color"), p))
            .child(div().flex_1())
            .child(div().w(px(110.)).child(static_input(p, &modal.color, "#000000", true)));
        let color_field = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .w_full()
            .child(color_field);

        let disable_row = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .w_full()
            .min_h(px(46.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_primary)
                            .child(SharedString::from(t(
                                "connections_ui.modal.disable_dynamic_title",
                            ))),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .text_color(p.text_muted)
                            .child(SharedString::from(t(
                                "connections_ui.modal.disable_dynamic_title_desc",
                            ))),
                    ),
            )
            .child(toggle_switch_ui(
                p,
                "ui-modal-disable-dynamic".into(),
                modal.disable_dynamic_title,
                cx,
                |this| {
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
        let session_select = anchored_select_control(
            p,
            t(modal.session_end.label_key()),
            78.,
            34.,
            DropdownKind::SessionEnd,
            anchors.clone(),
            cx,
        );
        let mut session_row = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .w_full()
            .min_h(px(50.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .line_height(px(20.))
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
                .gap(px(10.))
                .w_full()
                .min_h(px(54.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .flex_1()
                        .min_w(px(0.))
                        .child(
                            div()
                                .text_size(px(14.))
                                .line_height(px(20.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_primary)
                                .child(SharedString::from(t("connections_ui.modal.session_end"))),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .line_height(px(18.))
                                .text_color(p.text_muted)
                                .child(SharedString::from(desc)),
                        ),
                )
                .child(anchored_select_control(
                    p,
                    t(modal.session_end.label_key()),
                    78.,
                    34.,
                    DropdownKind::SessionEnd,
                    anchors.clone(),
                    cx,
                ));
        }

        let clear_row = if modal.connectable {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .w_full()
                .min_h(px(40.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_primary)
                        .child(SharedString::from(t("connections_ui.modal.clear_terminal"))),
                )
                .child(toggle_switch_ui(
                    p,
                    "ui-modal-clear-terminal".into(),
                    modal.clear_terminal,
                    cx,
                    |this| {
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
            .w(px(MODAL_LEFT_W))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(12.))
            .min_h(px(0.))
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
        let width = MODAL_W.min((vw - 32.).max(340.));
        let height = (vh - 48.).clamp(420., 720.);
        let left = ((vw - width) / 2.).max(8.);
        let top = ((vh - height) / 2.).max(12.);
        let title = modal.title();

        let header = div()
            .flex()
            .items_center()
            .h(px(MODAL_HEADER_H))
            .px(px(MODAL_PAD_X))
            .flex_shrink_0()
            .child(
                div()
                    .text_size(px(20.))
                    .line_height(px(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from(title)),
            );

        let mut right_col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.));
        right_col = right_col.child(self.ui_modal_tabs(modal, p, cx));
        let rows = self.ui_modal_content(modal, &theme, p, cx);
        right_col = right_col.child(
            div()
                .id("connection-modal-tab-content")
                .flex()
                .flex_col()
                .gap(px(12.))
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scroll()
                .pb(px(6.))
                .children(rows),
        );

        let mut body = div()
            .id("connection-modal-body")
            .flex()
            .flex_1()
            .min_h(px(0.))
            .gap(px(MODAL_GAP))
            .px(px(MODAL_PAD_X))
            .pt(px(6.))
            .pb(px(6.));
        if !modal.defaults_mode {
            body = body.child(self.ui_modal_left_column(modal, &theme, p, cx));
        }
        body = body.child(right_col);

        let save_label = t("connections_ui.modal.save");
        let cancel_label = t("connections_ui.modal.cancel");
        let footer = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(10.))
            .h(px(MODAL_FOOTER_H))
            .px(px(MODAL_PAD_X))
            .flex_shrink_0()
            .child(primary_button(
                p,
                "connection-modal-save",
                save_label,
                None,
                cx,
                |this, _window, cx| {
                    this.ui_close_modal(cx);
                },
            ))
            .child(danger_button(
                p,
                "connection-modal-cancel",
                cancel_label,
                cx,
                |this, _window, cx| {
                    this.ui_close_modal(cx);
                },
            ));

        let card = div()
            .id("connection-modal")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .flex()
            .flex_col()
            .rounded(px(8.))
            .bg(p.bg_elevated)
            .border_1()
            .border_color(p.border_default)
            .shadow_md()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(body)
            .child(footer);

        Self::overlay_backdrop(vw, vh, true)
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
        let anchors = self.connections_ui.anchors.clone();
        let width = MODAL_W.min((vw - 32.).max(340.));
        let height = (vh - 48.).clamp(420., 620.);
        let left = ((vw - width) / 2.).max(8.);
        let top = ((vh - height) / 2.).max(12.);
        let title = if group.name.trim().is_empty() {
            t("connections_ui.group.new_title")
        } else {
            group.name.clone()
        };

        let header = div()
            .flex()
            .items_center()
            .h(px(MODAL_HEADER_H))
            .px(px(MODAL_PAD_X))
            .flex_shrink_0()
            .child(
                div()
                    .text_size(px(20.))
                    .line_height(px(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from(title)),
            );

        let name_field = modal_field(
            p,
            t("connections_ui.group.name"),
            static_input(p, &group.name, "", false),
        );

        let parent_control = anchored_input_control(
            p,
            &group.parent,
            "Ungrouped",
            MODAL_LEFT_W,
            DropdownKind::ParentGroup,
            anchors.clone(),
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
            .gap(px(6.))
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(static_input(p, &group.icon, "", false)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(36.))
                    .h(px(36.))
                    .flex_shrink_0()
                    .rounded(px(4.))
                    .bg(p.bg_canvas)
                    .border_1()
                    .border_color(p.border_default)
                    .child(icon("folder-open", 19.0, icon_color)),
            );
        let icon_field = modal_field(p, t("connections_ui.group.icon"), icon_input);

        let color_input = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .w_full()
            .child(
                div()
                    .w(px(38.))
                    .h(px(36.))
                    .flex_shrink_0()
                    .rounded(px(4.))
                    .bg(color_swatch)
                    .border_1()
                    .border_color(p.border_default),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(static_input(p, &group.color, "#000000", true)),
            );
        let color_field = modal_field(p, t("connections_ui.group.color"), color_input);

        let left_col = div()
            .id("group-modal-left")
            .w(px(MODAL_LEFT_W))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(12.))
            .min_h(px(0.))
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
        ];
        let mut provider_rows: Vec<AnyElement> = Vec::new();
        for (kind, group_name, key) in providers {
            let label = t(key);
            provider_rows.push(
                div()
                    .id(SharedString::from(format!("ui-group-default-{}", kind.id())))
                    .group(group_name)
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .flex()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .h(px(40.))
                    .px(px(14.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.ui_open_defaults(kind, true, cx);
                    }))
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(p.text_primary)
                            .child(SharedString::from(label)),
                    )
                    .child(tip(
                        div()
                            .id(SharedString::from(format!(
                                "ui-group-default-restore-{}",
                                kind.id()
                            )))
                            .role(Role::Button)
                            .aria_label(t("connections_ui.restore_defaults"))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(24.))
                            .h(px(24.))
                            .rounded(px(4.))
                            .opacity(0.)
                            .group_hover(group_name, |s| s.opacity(1.))
                            .cursor_pointer()
                            .hover(|s| s.bg(p.bg_active))
                            .on_click(cx.listener(|_, _: &ClickEvent, _window, cx| {
                                cx.stop_propagation();
                            }))
                            .child(icon("trash", 13.0, p.text_secondary)),
                        t("connections_ui.restore_defaults"),
                        p,
                    ))
                    .into_any_element(),
            );
        }
        let right_col = div()
            .id("group-modal-right")
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .overflow_y_scroll()
            .child(
                div()
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(SharedString::from(t("connections_ui.group.defaults_title"))),
            )
            .child(
                div()
                    .mt(px(2.))
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("connections_ui.group.defaults_desc"))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .mt(px(12.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .bg(p.bg_surface)
                    .border_1()
                    .border_color(p.border_subtle)
                    .children(provider_rows),
            )
            .into_any_element();

        let body = div()
            .id("group-modal-body")
            .flex()
            .flex_1()
            .min_h(px(0.))
            .gap(px(MODAL_GAP))
            .px(px(MODAL_PAD_X))
            .pt(px(6.))
            .pb(px(6.))
            .child(left_col)
            .child(right_col);

        let footer = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(10.))
            .h(px(MODAL_FOOTER_H))
            .px(px(MODAL_PAD_X))
            .flex_shrink_0()
            .child(primary_button(
                p,
                "group-modal-save",
                t("connections_ui.group.save"),
                None,
                cx,
                |this, _window, cx| {
                    this.connections_ui.group_modal = None;
                    this.connections_ui.dropdown = None;
                    cx.notify();
                },
            ))
            .child(danger_button(
                p,
                "group-modal-cancel",
                t("connections_ui.group.cancel"),
                cx,
                |this, _window, cx| {
                    this.connections_ui.group_modal = None;
                    this.connections_ui.dropdown = None;
                    cx.notify();
                },
            ));

        let card = div()
            .id("group-edit-modal")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .flex()
            .flex_col()
            .rounded(px(8.))
            .bg(p.bg_elevated)
            .border_1()
            .border_color(p.border_default)
            .shadow_md()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(body)
            .child(footer);

        Self::overlay_backdrop(vw, vh, true)
            .id("group-modal-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.connections_ui.group_modal = None;
                    this.connections_ui.dropdown = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.connections_ui.group_modal = None;
                    this.connections_ui.dropdown = None;
                    cx.notify();
                }),
            )
            .child(card)
            .into_any_element()
    }

    fn ui_modal_content(
        &mut self,
        modal: &UiModal,
        theme: &ResolvedTheme,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let tab = modal.current_tab();
        match modal.kind {
            UiKind::Ssh => match tab {
                UiModalTab::General => self.ui_ssh_general_rows(modal, p, cx),
                UiModalTab::Ports => self.ui_ssh_ports_rows(modal, p, cx),
                UiModalTab::Advanced => ui_tight_rows(self.ui_ssh_advanced_rows(modal, p, cx)),
                UiModalTab::Ciphers => ui_tight_rows(self.ui_ssh_ciphers_rows(modal, p, cx)),
                UiModalTab::LoginScripts => self.ui_login_scripts_rows(modal, p, cx),
                UiModalTab::Input => self.ui_input_rows(modal, p, cx),
            },
            UiKind::Serial => match tab {
                UiModalTab::General => self.ui_serial_general_rows(modal, p, cx),
                UiModalTab::Advanced => ui_tight_rows(self.ui_serial_advanced_rows(modal, p, cx)),
                UiModalTab::LoginScripts => self.ui_login_scripts_rows(modal, p, cx),
                UiModalTab::Input => self.ui_input_rows(modal, p, cx),
                _ => Vec::new(),
            },
            UiKind::Telnet => match tab {
                UiModalTab::General => self.ui_telnet_general_rows(modal, p, cx),
                UiModalTab::LoginScripts => self.ui_login_scripts_rows(modal, p, cx),
                UiModalTab::Input => self.ui_input_rows(modal, p, cx),
                _ => Vec::new(),
            },
            UiKind::Local => self.ui_local_general_rows(modal, theme, p, cx),
            UiKind::Wsl => self.ui_wsl_general_rows(modal, theme, p, cx),
        }
    }

    fn ui_ssh_general_rows(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let anchors = self.connections_ui.anchors.clone();
        let mut rows: Vec<AnyElement> = Vec::new();
        let mode = modal.connection_mode;

        let connection_field = modal_field(
            p,
            t("connections_ui.ssh_options.connection"),
            anchored_select_control(
                p,
                t(mode.label_key()),
                78.,
                36.,
                DropdownKind::ConnectionMode,
                anchors.clone(),
                cx,
            ),
        );
        let mut top_fields = div()
            .flex()
            .items_start()
            .gap(px(8.))
            .w_full()
            .child(div().w(px(78.)).flex_shrink_0().child(connection_field));
        match mode {
            UiConnMode::ProxyCommand => {
                top_fields = top_fields.child(
                    div().flex_1().min_w(px(0.)).child(modal_field(
                        p,
                        t("connections_ui.ssh_options.proxy_command"),
                        static_input(p, &modal.proxy_command, "", false),
                    )),
                );
            }
            _ => {
                top_fields = top_fields
                    .child(
                        div().flex_1().min_w(px(0.)).child(modal_field(
                            p,
                            t("connections_ui.ssh_options.host"),
                            static_input(p, &modal.host, "", false),
                        )),
                    )
                    .child(
                        div().w(px(110.)).flex_shrink_0().child(modal_field(
                            p,
                            t("connections_ui.ssh_options.port"),
                            static_input(p, &modal.port, "22", false),
                        )),
                    );
            }
        }
        rows.push(top_fields.into_any_element());

        match mode {
            UiConnMode::JumpHost => {
                let jump_trigger = select_box(
                    p,
                    &t("connections_ui.ssh_options.select"),
                    MODAL_W - 2. * MODAL_PAD_X - MODAL_LEFT_W - MODAL_GAP,
                    36.,
                );
                rows.push(
                    modal_field(p, t("connections_ui.ssh_options.jump_host"), jump_trigger)
                        .into_any_element(),
                );
            }
            UiConnMode::Socks => {
                rows.push(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .w_full()
                        .child(
                            div().flex_1().min_w(px(0.)).child(modal_field(
                                p,
                                t("connections_ui.ssh_options.socks_host"),
                                static_input(p, &modal.proxy_host, "", false),
                            )),
                        )
                        .child(
                            div().w(px(110.)).flex_shrink_0().child(modal_field(
                                p,
                                t("connections_ui.ssh_options.socks_port"),
                                static_input(p, &modal.proxy_port, "5000", false),
                            )),
                        )
                        .into_any_element(),
                );
            }
            UiConnMode::Http => {
                rows.push(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .w_full()
                        .child(
                            div().flex_1().min_w(px(0.)).child(modal_field(
                                p,
                                t("connections_ui.ssh_options.http_host"),
                                static_input(p, &modal.proxy_host, "", false),
                            )),
                        )
                        .child(
                            div().w(px(110.)).flex_shrink_0().child(modal_field(
                                p,
                                t("connections_ui.ssh_options.http_port"),
                                static_input(p, &modal.proxy_port, "5000", false),
                            )),
                        )
                        .into_any_element(),
                );
            }
            _ => {}
        }

        rows.push(
            modal_field(
                p,
                t("connections_ui.ssh_options.username"),
                static_input(
                    p,
                    &modal.username,
                    &t("connections_ui.ssh_options.username_placeholder"),
                    false,
                ),
            )
            .into_any_element(),
        );

        // Authentication method segmented control
        let auth_options = [
            (UiAuth::Auto, "connections_ui.ssh_options.auth_auto", "lightbulb", "auto"),
            (UiAuth::Password, "connections_ui.ssh_options.auth_password", "font", "password"),
            (UiAuth::Key, "connections_ui.ssh_options.auth_key", "key", "key"),
            (UiAuth::Agent, "connections_ui.ssh_options.auth_agent", "user-secret", "agent"),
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
            .h(px(50.))
            .rounded(px(4.))
            .border_1()
            .border_color(p.border_subtle)
            .overflow_hidden();
        for (idx, (auth, key, icon_name, id)) in auth_options.into_iter().enumerate() {
            let selected = modal.auth == auth;
            let mut btn = div()
                .id(SharedString::from(format!("ui-auth-{id}")))
                .role(Role::Button)
                .aria_label(t(key))
                .aria_selected(selected)
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .flex_1()
                .h_full()
                .bg(if selected { p.bg_active } else { p.bg_surface })
                .cursor_pointer()
                .hover(|s| s.bg(p.bg_active))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    if let Some(m) = this.connections_ui.modal.as_mut() {
                        m.auth = auth;
                    }
                    cx.notify();
                }))
                .child(icon(
                    icon_name,
                    16.0,
                    if selected { p.text_primary } else { p.text_secondary },
                ))
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(17.))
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
                .gap(px(6.))
                .w_full()
                .child(label_div(t("connections_ui.ssh_options.auth_method"), p))
                .child(auth_group)
                .into_any_element(),
        );

        // Password row (shown for auto/password auth when a username is present)
        if !modal.username.trim().is_empty()
            && matches!(modal.auth, UiAuth::Auto | UiAuth::Password)
        {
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
            let (bg, icon_name) = if saved {
                (p.danger, "trash")
            } else {
                (p.success, "key")
            };
            let btn = div()
                .id("ui-ssh-password-button")
                .role(Role::Button)
                .aria_label(label.clone())
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(36.))
                .px(px(14.))
                .rounded(px(6.))
                .bg(bg)
                .flex_shrink_0()
                .cursor_pointer()
                .hover(|s| s.opacity(0.92))
                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                    if let Some(m) = this.connections_ui.modal.as_mut() {
                        m.has_saved_password = !m.has_saved_password;
                    }
                    cx.notify();
                }))
                .child(icon(icon_name, 13.0, p.text_inverse))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_inverse)
                        .child(SharedString::from(label)),
                );
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .w_full()
                    .py(px(2.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .flex_1()
                            .min_w(px(0.))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text_primary)
                                    .child(SharedString::from(t("connections_ui.ssh_options.password"))),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(p.text_muted)
                                    .child(SharedString::from(desc)),
                            ),
                    )
                    .child(btn)
                    .into_any_element(),
            );
        }

        // Private keys (shown for auto/public-key auth)
        if matches!(modal.auth, UiAuth::Auto | UiAuth::Key) {
            let mut col = div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .w_full()
                .child(label_div(t("connections_ui.ssh_options.private_keys"), p));
            if !modal.private_keys.is_empty() {
                let mut list = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .rounded(px(4.))
                    .bg(p.bg_canvas)
                    .border_1()
                    .border_color(p.border_default)
                    .overflow_hidden();
                for (idx, key) in modal.private_keys.iter().enumerate() {
                    let key_text = key.clone();
                    list = list.child(
                        div()
                            .id(SharedString::from(format!("ui-private-key-{idx}")))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .w_full()
                            .h(px(34.))
                            .px(px(10.))
                            .child(icon("key", 13.0, p.text_secondary))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(13.))
                                    .text_color(p.text_primary)
                                    .child(SharedString::from(key_text)),
                            )
                            .child(tip(
                                div()
                                    .id(SharedString::from(format!("ui-private-key-del-{idx}")))
                                    .role(Role::Button)
                                    .aria_label(t("connections_ui.delete"))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(24.))
                                    .h(px(24.))
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(p.bg_active))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                        if let Some(m) = this.connections_ui.modal.as_mut() {
                                            if idx < m.private_keys.len() {
                                                m.private_keys.remove(idx);
                                            }
                                        }
                                        cx.notify();
                                    }))
                                    .child(icon("trash", 13.0, p.text_secondary)),
                                t("connections_ui.delete"),
                                p,
                            )),
                    );
                }
                col = col.child(list);
            }
            col = col.child(div().flex().child(secondary_button(
                p,
                "ui-ssh-add-key",
                t("connections_ui.ssh_options.add_private_key"),
                Some("folder-open"),
                cx,
                |this, _, cx| {
                    if let Some(m) = this.connections_ui.modal.as_mut() {
                        let path = "C:\\Users\\admin\\.ssh\\id_rsa".to_string();
                        if !m.private_keys.contains(&path) {
                            m.private_keys.push(path);
                        }
                    }
                    cx.notify();
                },
            )));
            rows.push(col.into_any_element());
        }
        rows
    }

    fn ui_stream_rows(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let anchors = self.connections_ui.anchors.clone();
        let input_mode = compact_select_control(
            p,
            t(modal.input_mode.label_key()),
            88.,
            DropdownKind::InputMode,
            anchors.clone(),
            cx,
        );
        let input_newlines = anchored_select_control(
            p,
            t(modal.input_newlines.label_key()),
            160.,
            36.,
            DropdownKind::InputNewlines,
            anchors.clone(),
            cx,
        );
        let output_mode = compact_select_control(
            p,
            t(modal.output_mode.label_key()),
            88.,
            DropdownKind::OutputMode,
            anchors.clone(),
            cx,
        );
        let output_newlines = anchored_select_control(
            p,
            t(modal.output_newlines.label_key()),
            160.,
            36.,
            DropdownKind::OutputNewlines,
            anchors,
            cx,
        );
        let right = |child: AnyElement| -> AnyElement {
            div()
                .flex()
                .items_center()
                .justify_end()
                .w_full()
                .child(child)
                .into_any_element()
        };
        vec![
            form_row(
                p,
                t("connections_ui.serial_options.input_mode"),
                None,
                MODAL_CONTROL_W,
                right(input_mode),
            ),
            form_row(
                p,
                t("connections_ui.serial_options.input_newlines"),
                None,
                MODAL_CONTROL_W,
                right(input_newlines),
            ),
            form_row(
                p,
                t("connections_ui.serial_options.output_mode"),
                None,
                MODAL_CONTROL_W,
                right(output_mode),
            ),
            form_row(
                p,
                t("connections_ui.serial_options.output_newlines"),
                None,
                MODAL_CONTROL_W,
                right(output_newlines),
            ),
        ]
    }

    fn ui_serial_general_rows(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(
            div()
                .flex()
                .items_start()
                .gap(px(12.))
                .w_full()
                .child(
                    div().flex_1().min_w(px(0.)).child(modal_field(
                        p,
                        t("connections_ui.serial_options.device"),
                        static_input(p, &modal.device, "COM3", false),
                    )),
                )
                .child(
                    div().flex_1().min_w(px(0.)).child(modal_field(
                        p,
                        t("connections_ui.serial_options.baud"),
                        static_input(
                            p,
                            &modal.baud,
                            &t("connections_ui.serial_options.baud_placeholder"),
                            false,
                        ),
                    )),
                )
                .into_any_element(),
        );
        rows.extend(self.ui_stream_rows(modal, p, cx));
        rows
    }

    fn ui_telnet_general_rows(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(
            modal_field(
                p,
                t("connections_ui.ssh_options.host"),
                static_input(p, &modal.host, "", false),
            )
            .into_any_element(),
        );
        rows.push(
            modal_field(
                p,
                t("connections_ui.ssh_options.port"),
                static_input(p, &modal.port, "22", false),
            )
            .into_any_element(),
        );
        rows.extend(self.ui_stream_rows(modal, p, cx));
        rows
    }

    fn ui_serial_advanced_rows(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let anchors = self.connections_ui.anchors.clone();
        let input_right = |child: Div| -> AnyElement {
            div().w(px(MODAL_CONTROL_W)).child(child).into_any_element()
        };
        let parity_select = anchored_select_control(
            p,
            t(modal.parity.label_key()),
            MODAL_CONTROL_W,
            36.,
            DropdownKind::Parity,
            anchors,
            cx,
        );
        vec![
            form_row(
                p,
                t("connections_ui.serial_options.data_bits"),
                None,
                MODAL_CONTROL_W,
                input_right(static_input(p, &modal.data_bits, "8", false)),
            ),
            form_row(
                p,
                t("connections_ui.serial_options.stop_bits"),
                None,
                MODAL_CONTROL_W,
                input_right(static_input(p, &modal.stop_bits, "1", false)),
            ),
            form_row(
                p,
                t("connections_ui.serial_options.parity"),
                None,
                MODAL_CONTROL_W,
                parity_select,
            ),
            form_row(
                p,
                t("connections_ui.serial_options.rtscts"),
                None,
                MODAL_CONTROL_W,
                ui_toggle_modal(p, "ui-serial-rtscts", modal.rtscts, |m| m.rtscts = !m.rtscts, cx),
            ),
            form_row(
                p,
                t("connections_ui.serial_options.xon"),
                None,
                MODAL_CONTROL_W,
                ui_toggle_modal(p, "ui-serial-xon", modal.xon, |m| m.xon = !m.xon, cx),
            ),
            form_row(
                p,
                t("connections_ui.serial_options.xoff"),
                None,
                MODAL_CONTROL_W,
                ui_toggle_modal(p, "ui-serial-xoff", modal.xoff, |m| m.xoff = !m.xoff, cx),
            ),
            form_row(
                p,
                t("connections_ui.serial_options.xany"),
                None,
                MODAL_CONTROL_W,
                ui_toggle_modal(p, "ui-serial-xany", modal.xany, |m| m.xany = !m.xany, cx),
            ),
            form_row(
                p,
                t("connections_ui.serial_options.slow_feed"),
                Some(t("connections_ui.serial_options.slow_feed_desc")),
                MODAL_CONTROL_W,
                ui_toggle_modal(
                    p,
                    "ui-serial-slow-feed",
                    modal.slow_feed,
                    |m| m.slow_feed = !m.slow_feed,
                    cx,
                ),
            ),
        ]
    }

    fn ui_ssh_ports_rows(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        if !modal.forwards.is_empty() {
            let mut list = div()
                .flex()
                .flex_col()
                .w_full()
                .rounded(px(6.))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.border_subtle)
                .overflow_hidden();
            for (idx, fw) in modal.forwards.iter().enumerate() {
                let group_name = format!("fwd-row-{idx}");
                let type_label = t(fw.kind.label_key());
                let mut line = div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .w_full()
                    .min_h(px(28.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(SharedString::from(type_label)),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.text_primary)
                            .child(SharedString::from(format!("{}:{}", fw.host, fw.port))),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.text_muted)
                            .child(SharedString::from("→")),
                    );
                if fw.kind == UiForwardType::Dynamic {
                    line = line.child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.text_primary)
                            .child(SharedString::from(t("connections_ui.ports.socks_proxy"))),
                    );
                } else {
                    line = line.child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.text_primary)
                            .child(SharedString::from(format!(
                                "{}:{}",
                                fw.target_host, fw.target_port
                            ))),
                    );
                }
                let g1 = group_name.clone();
                list = list.child(
                    div()
                        .id(SharedString::from(format!("ui-forward-{idx}")))
                        .group(group_name)
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .w_full()
                        .px(px(12.))
                        .py(px(7.))
                        .border_b_1()
                        .border_color(p.border_subtle)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(1.))
                                .flex_1()
                                .min_w(px(0.))
                                .child(line)
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .text_color(p.text_muted)
                                        .child(SharedString::from(fw.description.clone())),
                                ),
                        )
                        .child(tip(
                            div()
                                .id(SharedString::from(format!("ui-forward-del-{idx}")))
                                .role(Role::Button)
                                .aria_label(t("connections_ui.delete"))
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(24.))
                                .h(px(24.))
                                .rounded(px(4.))
                                .opacity(0.)
                                .group_hover(g1, |s| s.opacity(1.))
                                .cursor_pointer()
                                .hover(|s| s.bg(p.bg_active))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                    if let Some(m) = this.connections_ui.modal.as_mut() {
                                        if idx < m.forwards.len() {
                                            m.forwards.remove(idx);
                                        }
                                    }
                                    cx.notify();
                                }))
                                .child(icon("trash", 13.0, p.text_secondary)),
                            t("connections_ui.delete"),
                            p,
                        )),
                );
            }
            rows.push(list.into_any_element());
        }

        rows.push(
            div()
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text_primary)
                .mt(px(4.))
                .child(SharedString::from(t("connections_ui.ports.add_title")))
                .into_any_element(),
        );

        let dynamic = modal.new_forward_type == UiForwardType::Dynamic;
        let mut form_row_el = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(static_input(p, "127.0.0.1", "127.0.0.1", false)),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(":")),
            )
            .child(div().w(px(76.)).flex_shrink_0().child(static_input(p, "8000", "8000", false)));
        if dynamic {
            form_row_el = form_row_el
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(p.text_muted)
                        .child(SharedString::from("→")),
                )
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .items_center()
                        .h(px(36.))
                        .px(px(10.))
                        .rounded(px(4.))
                        .bg(p.bg_surface)
                        .border_1()
                        .border_color(p.border_default)
                        .text_size(px(13.))
                        .text_color(p.text_secondary)
                        .child(SharedString::from(t("connections_ui.ports.socks_proxy"))),
                );
        } else {
            form_row_el = form_row_el
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(p.text_muted)
                        .child(SharedString::from("→")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(static_input(p, "127.0.0.1", "", false)),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(p.text_muted)
                        .child(SharedString::from(":")),
                )
                .child(div().w(px(68.)).flex_shrink_0().child(static_input(p, "80", "", false)));
        }
        rows.push(form_row_el.into_any_element());
        rows.push(
            div()
                .w_full()
                .child(static_input(
                    p,
                    "",
                    &t("connections_ui.ports.description_placeholder"),
                    false,
                ))
                .into_any_element(),
        );

        let mut seg = div()
            .flex()
            .items_center()
            .h(px(34.))
            .rounded(px(4.))
            .border_1()
            .border_color(p.border_default)
            .overflow_hidden();
        for (idx, kind) in [
            UiForwardType::Local,
            UiForwardType::Remote,
            UiForwardType::Dynamic,
        ]
        .into_iter()
        .enumerate()
        {
            let selected = modal.new_forward_type == kind;
            let mut btn = div()
                .id(SharedString::from(format!("ui-forward-type-{idx}")))
                .role(Role::Button)
                .aria_label(t(kind.label_key()))
                .aria_selected(selected)
                .flex()
                .items_center()
                .justify_center()
                .h_full()
                .px(px(14.))
                .bg(if selected { p.bg_active } else { p.bg_surface })
                .cursor_pointer()
                .hover(|s| s.bg(p.bg_active))
                .text_size(px(13.))
                .text_color(if selected {
                    p.text_primary
                } else {
                    p.text_secondary
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    if let Some(m) = this.connections_ui.modal.as_mut() {
                        m.new_forward_type = kind;
                    }
                    cx.notify();
                }))
                .child(SharedString::from(t(kind.label_key())));
            if idx < 2 {
                btn = btn.border_r_1().border_color(p.border_default);
            }
            seg = seg.child(btn);
        }
        rows.push(
            div()
                .flex()
                .items_center()
                .justify_between()
                .w_full()
                .mt(px(2.))
                .child(seg)
                .child(primary_button(
                    p,
                    "ui-forward-add",
                    t("connections_ui.ports.forward"),
                    Some("check"),
                    cx,
                    |this, _, cx| {
                        if let Some(m) = this.connections_ui.modal.as_mut() {
                            let kind = m.new_forward_type;
                            m.forwards.push(UiForward {
                                kind,
                                host: "127.0.0.1".into(),
                                port: "8000".into(),
                                target_host: "127.0.0.1".into(),
                                target_port: "80".into(),
                                description: String::new(),
                            });
                        }
                        cx.notify();
                    },
                ))
                .into_any_element(),
        );
        rows
    }

    fn ui_ssh_advanced_rows(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let input_right = |child: Div| -> AnyElement {
            div().w(px(MODAL_CONTROL_W)).child(child).into_any_element()
        };
        vec![
            form_row(
                p,
                t("connections_ui.advanced.x11"),
                None,
                MODAL_CONTROL_W,
                ui_toggle_modal(p, "ui-ssh-x11", modal.x11, |m| m.x11 = !m.x11, cx),
            ),
            form_row(
                p,
                t("connections_ui.advanced.agent_forward"),
                None,
                MODAL_CONTROL_W,
                ui_toggle_modal(
                    p,
                    "ui-ssh-agent-forward",
                    modal.agent_forward,
                    |m| m.agent_forward = !m.agent_forward,
                    cx,
                ),
            ),
            form_row(
                p,
                t("connections_ui.advanced.skip_banner"),
                Some(t("connections_ui.advanced.skip_banner_desc")),
                MODAL_CONTROL_W,
                ui_toggle_modal(
                    p,
                    "ui-ssh-skip-banner",
                    modal.skip_banner,
                    |m| m.skip_banner = !m.skip_banner,
                    cx,
                ),
            ),
            form_row(
                p,
                t("connections_ui.advanced.reuse_session"),
                Some(t("connections_ui.advanced.reuse_session_desc")),
                MODAL_CONTROL_W,
                ui_toggle_modal(
                    p,
                    "ui-ssh-reuse-session",
                    modal.reuse_session,
                    |m| m.reuse_session = !m.reuse_session,
                    cx,
                ),
            ),
            form_row(
                p,
                t("connections_ui.advanced.remember_cwd"),
                Some(t("connections_ui.advanced.remember_cwd_desc")),
                MODAL_CONTROL_W,
                ui_toggle_modal(
                    p,
                    "ui-ssh-remember-cwd",
                    modal.remember_cwd,
                    |m| m.remember_cwd = !m.remember_cwd,
                    cx,
                ),
            ),
            form_row(
                p,
                t("connections_ui.advanced.terminal_type"),
                Some(t("connections_ui.advanced.terminal_type_desc")),
                MODAL_CONTROL_W,
                input_right(static_input(p, &modal.term, "xterm-256color", false)),
            ),
            form_row(
                p,
                t("connections_ui.advanced.keepalive_interval"),
                None,
                MODAL_CONTROL_W,
                input_right(static_input(p, &modal.keepalive_interval, "0", false)),
            ),
            form_row(
                p,
                t("connections_ui.advanced.keepalive_count"),
                None,
                MODAL_CONTROL_W,
                input_right(static_input(p, &modal.keepalive_count, "3", false)),
            ),
            form_row(
                p,
                t("connections_ui.advanced.ready_timeout"),
                None,
                MODAL_CONTROL_W,
                input_right(static_input(p, &modal.ready_timeout, "20000", false)),
            ),
        ]
    }

    fn ui_ssh_ciphers_rows(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let groups: [(&str, &str, &[&str]); 5] = [
            ("connections_ui.ciphers.ciphers", "cipher", CIPHERS),
            ("connections_ui.ciphers.kex", "kex", KEX_ALGS),
            ("connections_ui.ciphers.hmac", "hmac", HMAC_ALGS),
            ("connections_ui.ciphers.host_key", "hostkey", HOSTKEY_ALGS),
            (
                "connections_ui.ciphers.compression",
                "compression",
                COMPRESSION_ALGS,
            ),
        ];
        let mut rows: Vec<AnyElement> = Vec::new();
        for (title_key, id_prefix, algs) in groups {
            let mut col = div().flex().flex_col().gap(px(1.)).flex_1().min_w(px(0.));
            for (idx, alg) in algs.iter().enumerate() {
                let checked = modal.checked_algs.contains(*alg);
                let alg_label: &'static str = alg;
                let id = format!("ui-alg-{id_prefix}-{idx}");
                col = col.child(required_checkbox(
                    p,
                    id,
                    alg_label,
                    checked,
                    cx,
                    move |this| {
                        if let Some(m) = this.connections_ui.modal.as_mut() {
                            if !m.checked_algs.remove(alg_label) {
                                m.checked_algs.insert(alg_label.to_string());
                            }
                        }
                    },
                ));
            }
            rows.push(
                div()
                    .flex()
                    .items_start()
                    .gap(px(20.))
                    .w_full()
                    .py(px(6.))
                    .child(
                        div()
                            .w(px(110.))
                            .flex_shrink_0()
                            .pt(px(2.))
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_primary)
                            .child(SharedString::from(t(title_key))),
                    )
                    .child(col)
                    .into_any_element(),
            );
        }
        rows
    }

    fn ui_login_scripts_rows(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let anchors = self.connections_ui.anchors.clone();
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut list = div().flex().flex_col().gap(px(8.)).w_full();
        for (idx, script) in modal.scripts.iter().enumerate() {
            let group_name = format!("script-row-{idx}");
            let gear_group = group_name.clone();
            let trash_group = group_name.clone();
            let gear_anchors = anchors.clone();
            let row = div()
                .id(SharedString::from(format!("ui-script-row-{idx}")))
                .group(group_name)
                .flex()
                .items_center()
                .gap(px(6.))
                .w_full()
                .child(
                    div().flex_1().min_w(px(0.)).child(static_input(
                        p,
                        &script.expect,
                        &t("connections_ui.scripts.expect"),
                        false,
                    )),
                )
                .child(
                    div().flex_1().min_w(px(0.)).child(static_input(
                        p,
                        &script.send,
                        &t("connections_ui.scripts.send"),
                        false,
                    )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .child(tip(
                            div()
                                .id(SharedString::from(format!("ui-script-gear-{idx}")))
                                .role(Role::Button)
                                .aria_label(t("connections_ui.scripts.exact"))
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(28.))
                                .h(px(32.))
                                .rounded(px(4.))
                                .opacity(0.)
                                .group_hover(gear_group, |s| s.opacity(1.))
                                .cursor_pointer()
                                .hover(|s| s.bg(p.bg_active))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                    let kind = DropdownKind::ScriptMenu(idx);
                                    this.connections_ui.dropdown =
                                        if this.connections_ui.dropdown == Some(kind) {
                                            None
                                        } else {
                                            Some(kind)
                                        };
                                    cx.notify();
                                }))
                                .child(anchor_wrap(
                                    icon("gear", 13.0, p.text_secondary).into_any_element(),
                                    Some(28.),
                                    gear_anchors.clone(),
                                    DropdownKind::ScriptMenu(idx),
                                )),
                            t("connections_ui.scripts.exact"),
                            p,
                        ))
                        .child(tip(
                            div()
                                .id(SharedString::from(format!("ui-script-del-{idx}")))
                                .role(Role::Button)
                                .aria_label(t("connections_ui.delete"))
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(28.))
                                .h(px(32.))
                                .rounded(px(4.))
                                .opacity(0.)
                                .group_hover(trash_group, |s| s.opacity(1.))
                                .cursor_pointer()
                                .hover(|s| s.bg(p.bg_active))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                    if let Some(m) = this.connections_ui.modal.as_mut() {
                                        if idx < m.scripts.len() {
                                            m.scripts.remove(idx);
                                        }
                                    }
                                    cx.notify();
                                }))
                                .child(icon("trash", 13.0, p.text_secondary)),
                            t("connections_ui.delete"),
                            p,
                        )),
                );
            list = list.child(row);
        }
        rows.push(list.into_any_element());
        rows.push(
            div()
                .flex()
                .child(secondary_button(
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
                        cx.notify();
                    },
                ))
                .into_any_element(),
        );
        rows
    }

    fn ui_input_rows(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let anchors = self.connections_ui.anchors.clone();
        let control = anchored_select_control(
            p,
            t(modal.backspace.label_key()),
            MODAL_CONTROL_W,
            36.,
            DropdownKind::Backspace,
            anchors,
            cx,
        );
        vec![form_row(
            p,
            t("connections_ui.input.backspace"),
            None,
            MODAL_CONTROL_W,
            control,
        )]
    }

    fn ui_env_editor(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut rows = div().flex().flex_col().gap(px(8.)).w_full();
        for (idx, (key, value)) in modal.env.iter().enumerate() {
            rows = rows.child(
                div()
                    .id(SharedString::from(format!("ui-env-row-{idx}")))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .w_full()
                    .child(
                        div()
                            .w(px(130.))
                            .flex_shrink_0()
                            .child(static_input(
                                p,
                                key,
                                &t("connections_ui.local.var_name"),
                                true,
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.text_muted)
                            .child(SharedString::from("=")),
                    )
                    .child(
                        div().flex_1().min_w(px(0.)).child(static_input(
                            p,
                            value,
                            &t("connections_ui.local.var_value"),
                            true,
                        )),
                    )
                    .child(tip(
                        div()
                            .id(SharedString::from(format!("ui-env-del-{idx}")))
                            .role(Role::Button)
                            .aria_label(t("connections_ui.delete"))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(34.))
                            .h(px(36.))
                            .flex_shrink_0()
                            .rounded(px(4.))
                            .bg(p.bg_surface)
                            .border_1()
                            .border_color(p.border_default)
                            .cursor_pointer()
                            .hover(|s| s.bg(p.bg_hover))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                if let Some(m) = this.connections_ui.modal.as_mut() {
                                    if idx < m.env.len() {
                                        m.env.remove(idx);
                                    }
                                }
                                cx.notify();
                            }))
                            .child(icon("trash", 13.0, p.text_secondary)),
                        t("connections_ui.delete"),
                        p,
                    )),
            );
        }
        let add_row = div()
            .flex()
            .items_center()
            .justify_between()
            .w_full()
            .mt(px(2.))
            .child(
                div().flex().child(secondary_button(
                    p,
                    "ui-env-add",
                    t("connections_ui.local.add"),
                    Some("plus"),
                    cx,
                    |this, _, cx| {
                        if let Some(m) = this.connections_ui.modal.as_mut() {
                            m.env.push((String::new(), String::new()));
                        }
                        cx.notify();
                    },
                )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("connections_ui.local.substitutions")))
                    .child(SharedString::from(t("connections_ui.local.example")))
                    .child(
                        div()
                            .text_color(p.text_link)
                            .child(SharedString::from(t("connections_ui.local.extend_path"))),
                    ),
            );
        rows.child(add_row).into_any_element()
    }

    fn ui_local_general_rows(
        &mut self,
        modal: &UiModal,
        theme: &ResolvedTheme,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let _ = theme;
        let mut rows: Vec<AnyElement> = Vec::new();
        if !modal.local_argv_mode {
            let prefix = div()
                .id("ui-local-switch-argv")
                .role(Role::Button)
                .aria_label("argv")
                .flex()
                .items_center()
                .justify_center()
                .w(px(36.))
                .h(px(36.))
                .flex_shrink_0()
                .rounded(px(4.))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.border_default)
                .cursor_pointer()
                .hover(|s| s.bg(p.bg_hover))
                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                    if let Some(m) = this.connections_ui.modal.as_mut() {
                        m.local_argv_mode = true;
                    }
                    cx.notify();
                }))
                .child(icon("caret-right", 12.0, p.text_secondary));
            rows.push(
                modal_field(
                    p,
                    t("connections_ui.local.command_line"),
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .w_full()
                        .child(prefix)
                        .child(
                            div().flex_1().min_w(px(0.)).child(static_input(
                                p,
                                &modal.local_command,
                                "",
                                true,
                            )),
                        ),
                )
                .into_any_element(),
            );
        } else {
            let prefix = div()
                .id("ui-local-switch-command")
                .role(Role::Button)
                .aria_label("command")
                .flex()
                .items_center()
                .justify_center()
                .w(px(36.))
                .h(px(36.))
                .flex_shrink_0()
                .rounded(px(4.))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.border_default)
                .cursor_pointer()
                .hover(|s| s.bg(p.bg_hover))
                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                    if let Some(m) = this.connections_ui.modal.as_mut() {
                        m.local_argv_mode = false;
                    }
                    cx.notify();
                }))
                .child(icon("caret-down", 12.0, p.text_secondary));
            rows.push(
                modal_field(
                    p,
                    t("connections_ui.local.program"),
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .w_full()
                        .child(prefix)
                        .child(
                            div().flex_1().min_w(px(0.)).child(static_input(
                                p,
                                &modal.local_command,
                                "",
                                true,
                            )),
                        ),
                )
                .into_any_element(),
            );
            let mut args_col = div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .w_full()
                .child(label_div(t("connections_ui.local.arguments"), p));
            for (idx, arg) in modal.local_args.iter().enumerate() {
                args_col = args_col.child(
                    div()
                        .id(SharedString::from(format!("ui-local-arg-{idx}")))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .w_full()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .child(static_input(p, arg, "", true)),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("ui-local-arg-del-{idx}")))
                                .role(Role::Button)
                                .aria_label(t("connections_ui.delete"))
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(34.))
                                .h(px(36.))
                                .flex_shrink_0()
                                .rounded(px(4.))
                                .bg(p.bg_surface)
                                .border_1()
                                .border_color(p.border_default)
                                .cursor_pointer()
                                .hover(|s| s.bg(p.bg_hover))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                    if let Some(m) = this.connections_ui.modal.as_mut() {
                                        if idx < m.local_args.len() {
                                            m.local_args.remove(idx);
                                        }
                                    }
                                    cx.notify();
                                }))
                                .child(icon("trash", 13.0, p.text_secondary)),
                        ),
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
                    cx.notify();
                },
            )));
            rows.push(args_col.into_any_element());
        }

        rows.push(form_row(
            p,
            t("connections_ui.local.run_as_admin"),
            None,
            MODAL_CONTROL_W,
            div()
                .flex()
                .justify_end()
                .w_full()
                .child(toggle_switch_ui(
                    p,
                    "ui-local-admin".into(),
                    modal.run_as_admin,
                    cx,
                    |this| {
                        if let Some(m) = this.connections_ui.modal.as_mut() {
                            m.run_as_admin = !m.run_as_admin;
                        }
                    },
                ))
                .into_any_element(),
        ));

        rows.push(
            modal_field(
                p,
                t("connections_ui.local.cwd"),
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .w_full()
                    .child(
                        div().flex_1().min_w(px(0.)).child(static_input(
                            p,
                            &modal.cwd,
                            &t("connections_ui.local.cwd_placeholder"),
                            false,
                        )),
                    )
                    .child(
                        div()
                            .id("ui-local-cwd-pick")
                            .role(Role::Button)
                            .aria_label(t("connections_ui.local.cwd"))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(38.))
                            .h(px(36.))
                            .flex_shrink_0()
                            .rounded(px(4.))
                            .bg(p.bg_surface)
                            .border_1()
                            .border_color(p.border_default)
                            .cursor_pointer()
                            .hover(|s| s.bg(p.bg_hover))
                            .child(icon("folder-open", 15.0, p.text_secondary)),
                    ),
            )
            .into_any_element(),
        );

        let env_control = self.ui_env_editor(modal, p, cx);
        rows.push(modal_field(p, t("connections_ui.local.env"), env_control).into_any_element());
        rows
    }

    fn ui_wsl_general_rows(
        &mut self,
        modal: &UiModal,
        _theme: &ResolvedTheme,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(
            modal_field(
                p,
                t("connections_ui.wsl.distro"),
                static_input(p, &modal.wsl_distro, "Ubuntu-24.04", false),
            )
            .into_any_element(),
        );
        rows.push(
            modal_field(
                p,
                t("connections_ui.wsl.username"),
                static_input(p, &modal.wsl_user, "", false),
            )
            .into_any_element(),
        );
        rows.push(
            modal_field(
                p,
                t("connections_ui.wsl.shell_preset"),
                select_box(p, &t("connections_ui.wsl.shell_auto"), MODAL_CONTROL_W, 36.),
            )
            .into_any_element(),
        );
        rows.push(
            modal_field(
                p,
                t("connections_ui.wsl.shell_program"),
                static_input(p, &modal.wsl_program, "/bin/bash", true),
            )
            .into_any_element(),
        );
        rows.push(
            modal_field(
                p,
                t("connections_ui.wsl.shell_args"),
                static_input(p, &modal.wsl_args, "", true),
            )
            .into_any_element(),
        );
        rows.push(
            modal_field(
                p,
                t("connections_ui.wsl.cwd"),
                static_input(
                    p,
                    &modal.cwd,
                    &t("connections_ui.wsl.cwd_placeholder"),
                    false,
                ),
            )
            .into_any_element(),
        );
        let env_control = self.ui_env_editor(modal, p, cx);
        rows.push(modal_field(p, t("connections_ui.wsl.env"), env_control).into_any_element());
        rows
    }
}
