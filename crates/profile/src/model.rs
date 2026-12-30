//! Profile data model derived from docs/03-profile-spec.md.
//!
//! All structs are `Serialize + Deserialize + JsonSchema` so that the single
//! Rust definition drives runtime parsing and the generated JSON Schema 2020-12.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const SUPPORTED_SCHEMA_VERSION: u32 = 1;

/// Default scrollback capacity for a single terminal when neither the Profile
/// nor `global.terminal.scrollback_lines` specifies one.
pub const DEFAULT_SCROLLBACK_LINES: u32 = 10_000;
/// Minimum accepted `terminal.scrollback_lines` value (docs/03 §7).
pub const MIN_SCROLLBACK_LINES: u32 = 1_000;
/// Maximum accepted `terminal.scrollback_lines` value (docs/03 §7).
pub const MAX_SCROLLBACK_LINES: u32 = 100_000;

/// Virtual session-binding group key reserved for built-in and auto-detected
/// Profiles (docs/03 §5, docs/08 §6). Prefixed so it cannot collide with
/// user-defined `profiles.groups.<id>` ids.
pub const VIRTUAL_PROFILE_GROUP_BUILTIN: &str = "__builtin__";
/// Virtual session-binding group key reserved for `~/.ssh/config` imports.
pub const VIRTUAL_PROFILE_GROUP_SSHCONFIG: &str = "__sshconfig__";

/// True when `group` is one of the reserved virtual binding group keys.
pub fn is_virtual_profile_group(group: &str) -> bool {
    matches!(
        group.trim(),
        VIRTUAL_PROFILE_GROUP_BUILTIN | VIRTUAL_PROFILE_GROUP_SSHCONFIG
    )
}

/// Resolve the effective scrollback line capacity from the global default and
/// an optional explicit Profile override. Out-of-range values are ignored and
/// fall back to [`DEFAULT_SCROLLBACK_LINES`].
pub fn effective_scrollback_lines(global: Option<u32>, profile: Option<u32>) -> usize {
    let in_range = |value: Option<u32>| {
        value.filter(|v| (MIN_SCROLLBACK_LINES..=MAX_SCROLLBACK_LINES).contains(v))
    };
    in_range(profile)
        .or_else(|| in_range(global))
        .unwrap_or(DEFAULT_SCROLLBACK_LINES) as usize
}

/// Map a terminal Profile's id + document path to its virtual binding group
/// (built-in / auto-detected vs `~/.ssh/config` import). User profiles with a
/// real file path return `None` so their explicit `group` field applies.
pub fn profile_binding_group_from_path(
    profile_id: &str,
    path: Option<&str>,
) -> Option<&'static str> {
    if let Some(path) = path.map(str::trim).filter(|p| !p.is_empty()) {
        if let Some(rest) = path.strip_prefix("auto://") {
            return Some(if rest.starts_with("auto-ssh-") {
                VIRTUAL_PROFILE_GROUP_SSHCONFIG
            } else {
                VIRTUAL_PROFILE_GROUP_BUILTIN
            });
        }
        if path.starts_with("builtin://") {
            return Some(VIRTUAL_PROFILE_GROUP_BUILTIN);
        }
        return None;
    }
    if profile_id.starts_with("auto-ssh-") {
        Some(VIRTUAL_PROFILE_GROUP_SSHCONFIG)
    } else if profile_id.starts_with("auto-")
        || matches!(profile_id, "windows-pwsh" | "git-bash" | "local-bash")
    {
        Some(VIRTUAL_PROFILE_GROUP_BUILTIN)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ProfileKind {
    Global,
    Terminal,
    Theme,
    QuickCommands,
}

impl ProfileKind {
    /// Canonical lowercase wire name used by `kind:` and `ProfileSummary.kind`.
    pub fn as_str(self) -> &'static str {
        match self {
            ProfileKind::Global => "global",
            ProfileKind::Terminal => "terminal",
            ProfileKind::Theme => "theme",
            ProfileKind::QuickCommands => "quick-commands",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ShellPreset {
    Auto,
    Powershell,
    Pwsh,
    GitBash,
    Bash,
    Zsh,
    Fish,
    Cmd,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShellConfig {
    #[serde(default)]
    pub preset: Option<ShellPreset>,
    #[serde(default)]
    pub program: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
}

/// SSH authentication method (docs/03 §6.3).
///
/// Serialized names: `auto`, `agent`, `private_key`, `password`,
/// `keyboard-interactive`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum AuthMethod {
    /// Automatic method selection (Tabby `Auto`; adapter currently uses agent).
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "agent")]
    Agent,
    #[serde(rename = "private_key")]
    PrivateKey,
    #[serde(rename = "password")]
    Password,
    #[serde(rename = "keyboard-interactive")]
    KeyboardInteractive,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SshAuthConfig {
    pub method: AuthMethod,
    /// Ordered private key paths (Tabby-style).
    #[serde(default)]
    pub private_keys: Vec<String>,
    #[serde(default)]
    pub password_secret: Option<String>,
    /// Passphrase for an encrypted private key, referenced as
    /// `secret://<namespace>/<id>/<field>`; the plaintext passphrase is never
    /// stored in a Profile (docs/03 §6.3).
    #[serde(default)]
    pub passphrase_secret: Option<String>,
}

/// Reference to another SSH Profile used as a ProxyJump bastion (docs/03 §6.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JumpHostConfig {
    pub id: String,
}

fn default_keepalive_interval_seconds() -> u32 {
    30
}

fn default_keepalive_count() -> u32 {
    3
}

/// SSH transport keepalive settings (docs/03 §6.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeepaliveConfig {
    #[serde(default = "default_keepalive_interval_seconds")]
    pub interval_seconds: u32,
    #[serde(default = "default_keepalive_count")]
    pub count: u32,
}

impl Default for KeepaliveConfig {
    fn default() -> Self {
        Self {
            interval_seconds: default_keepalive_interval_seconds(),
            count: default_keepalive_count(),
        }
    }
}

/// Local (`-L`) or remote (`-R`) TCP port forward entry.
///
/// `bind` is `host:port` on the client (local) or on the server (remote);
/// `destination` is the `host:port` reachable from the remote SSH server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PortForwardConfig {
    pub bind: String,
    pub destination: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// Dynamic (`-D`) SOCKS5 forward entry; `bind` is `host:port` on the client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DynamicForwardConfig {
    pub bind: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// SSH port forwarding declarations (docs/03 §6.3, docs/05 §6.5).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SshForwardsConfig {
    #[serde(default)]
    pub local: Vec<PortForwardConfig>,
    #[serde(default)]
    pub remote: Vec<PortForwardConfig>,
    #[serde(default)]
    pub dynamic: Vec<DynamicForwardConfig>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum KnownHostsPolicy {
    Strict,
    AcceptNew,
    Ask,
}

impl Default for KnownHostsPolicy {
    /// Record first-seen host keys and reject any later change (docs/02 §8,
    /// docs/05 §6.4). `insecure` is intentionally not representable.
    fn default() -> Self {
        Self::AcceptNew
    }
}

/// Known-hosts verification settings. `policy` defaults to `accept-new`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KnownHostsConfig {
    #[serde(default)]
    pub policy: KnownHostsPolicy,
    #[serde(default)]
    pub path: Option<String>,
}

impl Default for KnownHostsConfig {
    fn default() -> Self {
        Self {
            policy: KnownHostsPolicy::default(),
            path: None,
        }
    }
}

/// Stream input mode (Tabby `inputMode`); `normal` means raw pass-through.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum StreamInputMode {
    #[default]
    Normal,
    LocalEcho,
    Readline,
    ReadlineHex,
}

/// Stream output mode (Tabby `outputMode`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum StreamOutputMode {
    #[default]
    Normal,
    Hex,
}

/// Newline translation mode (Tabby `inputNewlines` / `outputNewlines`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NewlineMode {
    #[default]
    Keep,
    Strip,
    Cr,
    Lf,
    Crlf,
    ImplicitCr,
    ImplicitLf,
}

/// Backspace key translation mode (Tabby `input.backspace`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum BackspaceMode {
    #[default]
    Backspace,
    CtrlH,
    #[serde(rename = "ctrl-?")]
    CtrlQ,
    Delete,
}

/// Input processing options (Tabby `options.input`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InputProcessingConfig {
    #[serde(default)]
    pub backspace: BackspaceMode,
}

/// One login script entry (Tabby `options.scripts[]`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoginScriptConfig {
    #[serde(default)]
    pub expect: String,
    #[serde(default)]
    pub send: String,
    #[serde(default)]
    pub is_regex: bool,
    #[serde(default)]
    pub optional: bool,
}

/// SSH algorithm preferences (Tabby `options.algorithms`); empty lists mean
/// the adapter's built-in default ordering.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SshAlgorithmsConfig {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ciphers: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kex: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hmac: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub host_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compression: Vec<String>,
}

/// Connection is a discriminated union; inheritance replaces it as a whole.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub enum ConnectionConfig {
    Local {
        #[serde(default)]
        shell: Option<ShellConfig>,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
        /// Run the local shell elevated (Tabby `runAsAdministrator`, Windows).
        #[serde(default, skip_serializing_if = "is_false")]
        run_as_administrator: bool,
    },
    Ssh {
        #[serde(default)]
        host: String,
        #[serde(default)]
        port: Option<u16>,
        #[serde(default)]
        username: Option<String>,
        #[serde(default)]
        auth: Option<SshAuthConfig>,
        #[serde(default)]
        known_hosts: Option<KnownHostsConfig>,
        #[serde(default)]
        jump_hosts: Vec<JumpHostConfig>,
        #[serde(default)]
        keepalive: Option<KeepaliveConfig>,
        #[serde(default)]
        forwards: Option<SshForwardsConfig>,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
        #[serde(default)]
        connect_timeout_seconds: Option<u32>,
        /// Value of `$TERM` requested from the remote host (default `xterm-256color`).
        #[serde(default)]
        term: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        proxy_command: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        socks_proxy_host: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        socks_proxy_port: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        http_proxy_host: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        http_proxy_port: Option<u16>,
        #[serde(default, skip_serializing_if = "is_false")]
        x11: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        agent_forward: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        skip_banner: bool,
        #[serde(default = "default_true", skip_serializing_if = "is_true")]
        reuse_session: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        remember_cwd: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        scripts: Vec<LoginScriptConfig>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input: Option<InputProcessingConfig>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        algorithms: Option<SshAlgorithmsConfig>,
    },
    Wsl {
        #[serde(default)]
        distro: Option<String>,
        #[serde(default)]
        username: Option<String>,
        #[serde(default)]
        shell: Option<ShellConfig>,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    Serial {
        device: String,
        baud_rate: u32,
        #[serde(default)]
        data_bits: Option<u8>,
        #[serde(default)]
        parity: Option<String>,
        #[serde(default)]
        stop_bits: Option<String>,
        #[serde(default)]
        flow_control: Option<String>,
        #[serde(default)]
        encoding: Option<String>,
        #[serde(default)]
        line_ending: Option<String>,
        /// Send terminal input one byte at a time (Tabby "Slow feed").
        #[serde(default)]
        slow_send: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_mode: Option<StreamInputMode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_newlines: Option<NewlineMode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_mode: Option<StreamOutputMode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_newlines: Option<NewlineMode>,
        #[serde(default, skip_serializing_if = "is_false")]
        xoff: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        xany: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        scripts: Vec<LoginScriptConfig>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input: Option<InputProcessingConfig>,
    },
    Telnet {
        host: String,
        #[serde(default)]
        port: Option<u16>,
        #[serde(default)]
        connect_timeout_seconds: Option<u32>,
        #[serde(default)]
        encoding: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_mode: Option<StreamInputMode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_newlines: Option<NewlineMode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_mode: Option<StreamOutputMode>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_newlines: Option<NewlineMode>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        scripts: Vec<LoginScriptConfig>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input: Option<InputProcessingConfig>,
    },
}

impl ConnectionConfig {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Local { .. } => "local",
            Self::Ssh { .. } => "ssh",
            Self::Wsl { .. } => "wsl",
            Self::Serial { .. } => "serial",
            Self::Telnet { .. } => "telnet",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LineEnding {
    #[default]
    Auto,
    Lf,
    Crlf,
    Cr,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CursorShape {
    #[default]
    Block,
    Beam,
    Underline,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MouseReporting {
    #[default]
    Auto,
    Always,
    Never,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum BellMode {
    #[default]
    Visual,
    Audible,
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TerminalConfig {
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Explicit scrollback override. `None` inherits the global
    /// `terminal.scrollback_lines` value (default 10000, range 1000–100000).
    #[serde(default)]
    pub scrollback_lines: Option<u32>,
    #[serde(default = "default_encoding")]
    pub encoding: String,
    #[serde(default)]
    pub local_echo: bool,
    #[serde(default)]
    pub line_ending: LineEnding,
    #[serde(default)]
    pub cursor_shape: CursorShape,
    #[serde(default = "default_true")]
    pub cursor_blink: bool,
    #[serde(default = "default_true")]
    pub bracketed_paste: bool,
    #[serde(default)]
    pub mouse_reporting: MouseReporting,
    #[serde(default)]
    pub bell: BellMode,
    #[serde(default)]
    pub copy_on_select: bool,
    /// Right-click action on the terminal surface (GUI; default context menu).
    #[serde(default)]
    pub right_click: TerminalRightClick,
    /// Paste the clipboard on middle mouse button click (GUI; default false).
    #[serde(default)]
    pub paste_on_middle_click: bool,
    /// Scroll the terminal to the bottom on user input (GUI; default true).
    #[serde(default = "default_true")]
    pub scroll_on_input: bool,
    /// Scroll the terminal to the bottom when new output arrives (GUI; default true).
    #[serde(default = "default_true")]
    pub scroll_on_output: bool,
}

/// Terminal right-click behaviour (`docs/03-profile-spec.md` §5; GUI settings UI).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TerminalRightClick {
    Off,
    #[default]
    Menu,
    Paste,
    Clipboard,
}

fn default_encoding() -> String {
    "utf-8".into()
}
fn default_true() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            cwd: None,
            env: BTreeMap::new(),
            scrollback_lines: None,
            encoding: default_encoding(),
            local_echo: false,
            line_ending: LineEnding::Auto,
            cursor_shape: CursorShape::Block,
            cursor_blink: true,
            bracketed_paste: true,
            mouse_reporting: MouseReporting::Auto,
            bell: BellMode::Visual,
            copy_on_select: false,
            right_click: TerminalRightClick::Menu,
            paste_on_middle_click: false,
            scroll_on_input: true,
            scroll_on_output: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppearanceConfig {
    #[serde(default)]
    pub theme: Option<String>,
    #[serde(default)]
    pub font_family: Option<String>,
    #[serde(default)]
    pub font_size: Option<f64>,
    #[serde(default)]
    pub line_height: Option<f64>,
    #[serde(default)]
    pub opacity: Option<f64>,
    #[serde(default)]
    pub padding: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuickCommandParam {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub choices: Vec<String>,
    #[serde(default)]
    pub default: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum QuickCommandTarget {
    Active,
    AllSplits,
    Ask,
}

/// Limits shared with the GUI quick-commands editor (`kind: quick-commands`).
pub const MAX_QUICK_COMMAND_ID_CHARS: usize = 128;
pub const MAX_QUICK_COMMAND_CHARS: usize = 8192;
pub const MAX_QUICK_COMMAND_GROUPS: usize = 64;
pub const MAX_QUICK_COMMANDS_PER_GROUP: usize = 100;
pub const MAX_QUICK_COMMAND_GROUP_NAME_CHARS: usize = 128;
pub const MAX_QUICK_COMMAND_DESCRIPTION_CHARS: usize = 512;
pub const MAX_TRIGGERS_PER_COMMAND: usize = 16;
pub const MAX_TRIGGER_PATTERN_CHARS: usize = 512;
pub const MAX_TRIGGER_COOLDOWN_MS: u64 = 3_600_000;
pub const MAX_TRIGGER_WINDOW_MS: u64 = 86_400_000;

/// Event source that a command's automatic trigger listens to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TriggerEvent {
    /// Session output (raw byte stream matched by the Core automation engine).
    Output,
}

impl Default for TriggerEvent {
    fn default() -> Self {
        Self::Output
    }
}

/// Pattern matching mode for an automatic trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TriggerMatchMode {
    Regex,
    Literal,
}

impl Default for TriggerMatchMode {
    fn default() -> Self {
        Self::Regex
    }
}

/// Firing cadence of an automatic trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TriggerScope {
    /// Fire on every match subject to cooldown.
    Always,
    /// Fire at most once per session.
    OncePerSession,
    /// Fire at most once per `window_ms` interval.
    OncePerWindow,
}

impl Default for TriggerScope {
    fn default() -> Self {
        Self::Always
    }
}

/// One automatic trigger attached to a quick command.
///
/// When session output matches `pattern`, the Core automation engine executes
/// the owning quick command (its `command` text or raw bytes) against that
/// session. Triggers are declarative only — no scripting / expressions.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuickCommandTrigger {
    pub id: String,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub enabled: bool,
    #[serde(default)]
    pub event: TriggerEvent,
    #[serde(default)]
    pub match_mode: TriggerMatchMode,
    pub pattern: String,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub strip_ansi: bool,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub line_buffered: bool,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default)]
    pub scope: TriggerScope,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub cooldown_ms: u64,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub max_fires: u32,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub window_ms: u64,
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}
fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuickCommand {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// False marks a "sleeping" command: persisted, but not rendered as a
    /// bottom command-bar chip.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub enabled: bool,
    #[serde(default)]
    pub parameters: Vec<QuickCommandParam>,
    #[serde(default)]
    pub confirm: bool,
    #[serde(default)]
    pub target: Option<QuickCommandTarget>,
    #[serde(default)]
    pub shortcut: Option<String>,
    /// Send `command` as escaped raw bytes without `${}` expansion or trailing
    /// CR (e.g. `"\x15"` for Ctrl+U to interrupt uboot autoboot).
    #[serde(default, skip_serializing_if = "is_false")]
    pub raw: bool,
    /// Automatic triggers that execute this command on session output.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub triggers: Vec<QuickCommandTrigger>,
}

/// One named command group in a `kind: quick-commands` Profile.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuickCommandGroupConfig {
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// Bound non-builtin session (Profile) ids.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sessions: Vec<String>,
    /// Bound profile group ids (`profiles.groups.<id>` in `global`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
    #[serde(default)]
    pub commands: Vec<QuickCommand>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum RestartOnProfileChange {
    None,
    NewSessionsOnly,
    Restart,
    Prompt,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReconnectConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub max_retries: u32,
    #[serde(default)]
    pub initial_backoff_ms: u64,
    #[serde(default)]
    pub max_backoff_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RestoreConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub include_scrollback: bool,
    #[serde(default)]
    pub max_scrollback_mb: u32,
}

/// Terminal `runtime.logging` overrides (docs/08 §4.2). The type lives in
/// `crates/logging` (`TerminalLoggingConfig`) so the runtime and Profile share
/// one definition; every field is optional and falls back to `global.logging`.
pub type RuntimeLoggingConfig = rabby_logging::TerminalLoggingConfig;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuntimeConfig {
    #[serde(default)]
    pub restart_on_profile_change: Option<RestartOnProfileChange>,
    #[serde(default)]
    pub reconnect: Option<ReconnectConfig>,
    #[serde(default)]
    pub restore: Option<RestoreConfig>,
    #[serde(default)]
    pub logging: Option<RuntimeLoggingConfig>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum McpTransport {
    Stdio,
    StreamableHttp,
}

/// Default `mcp_server.permissions.default` policy (docs/06 §6.1): all read /
/// write tools are allowed unless restricted; secret access is always denied.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum McpPermissionDefault {
    #[default]
    Allow,
    Deny,
}

/// `mcp_server.permissions.tools`: tool allow/deny lists. Entries accept MCP
/// tool names or canonical operation names (docs/06 §5.1); `deny` wins.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpServerToolPermissions {
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub deny: Vec<String>,
}

/// `mcp_server.permissions`: default policy + tool allow/deny lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpServerPermissions {
    #[serde(default)]
    pub default: McpPermissionDefault,
    #[serde(default)]
    pub tools: McpServerToolPermissions,
}

impl Default for McpServerPermissions {
    fn default() -> Self {
        Self {
            default: McpPermissionDefault::Allow,
            tools: McpServerToolPermissions::default(),
        }
    }
}

/// `mcp_server.http.auth`: bearer token is referenced as `secret://...`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpHttpAuthConfig {
    #[serde(default)]
    pub token_secret: Option<String>,
}

/// `mcp_server.http.access`: TCP peer IP/CIDR filtering plus Host/Origin and
/// trusted proxy controls (docs/03 §12, docs/06 §4.1).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpHttpAccessConfig {
    /// Allowed client IPs / CIDRs. Empty (default) means loopback only:
    /// `127.0.0.1/32` and `::1/128`.
    #[serde(default)]
    pub allow: Vec<String>,
    /// Denied client IPs / CIDRs. Deny always wins over allow.
    #[serde(default)]
    pub deny: Vec<String>,
    /// Accepted `Host` header values (host or host:port). Empty (default)
    /// derives the bind host plus `localhost` for loopback binds.
    #[serde(default)]
    pub allowed_hosts: Vec<String>,
    /// Accepted browser `Origin` header values (`http(s)://host[:port]`).
    /// Empty (default) rejects every cross-origin request; requests without an
    /// `Origin` header are unaffected. CORS is never enabled/reflected.
    #[serde(default)]
    pub allowed_origins: Vec<String>,
    /// Proxy IPs / CIDRs whose `X-Forwarded-For` chain is trusted. Empty
    /// (default) ignores `X-Forwarded-For` entirely.
    #[serde(default)]
    pub trusted_proxies: Vec<String>,
}

/// `mcp_server.http.limits`: request size / concurrency / timeout / rate limits.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpHttpLimitsConfig {
    /// Maximum accepted request body size in bytes (default 2 MiB; range
    /// 1 KiB – 16 MiB).
    #[serde(default)]
    pub max_body_bytes: Option<u64>,
    /// Maximum concurrent in-flight requests (default 32; range 1–1024).
    #[serde(default)]
    pub max_concurrent_requests: Option<u32>,
    /// Per-request timeout in milliseconds (default 120000; range
    /// 1000–600000).
    #[serde(default)]
    pub request_timeout_ms: Option<u64>,
    /// Optional per-client-IP request rate limit per minute (0 = disabled,
    /// default; range 0–60000). Burst capacity equals the per-minute limit.
    #[serde(default)]
    pub rate_limit_per_minute: Option<u32>,
}

/// `mcp_server.http`: bind address, bearer auth reference and embedded Core
/// HTTP controls (auto-start / access / limits).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpHttpConfig {
    #[serde(default)]
    pub bind: Option<String>,
    #[serde(default)]
    pub auth: Option<McpHttpAuthConfig>,
    /// Start the Streamable HTTP listener inside Core automatically when Core
    /// starts (default false; Core embedded HTTP is the only HTTP listener;
    /// unaffected).
    #[serde(default)]
    pub auto_start: bool,
    /// Explicit opt-in required before binding a non-loopback address (which
    /// must still be paired with a valid bearer token and TLS/reverse proxy).
    #[serde(default)]
    pub allow_non_loopback: bool,
    #[serde(default)]
    pub access: Option<McpHttpAccessConfig>,
    #[serde(default)]
    pub limits: Option<McpHttpLimitsConfig>,
}

/// Default Streamable HTTP bind address (loopback only, docs/06 §3).
pub const DEFAULT_MCP_HTTP_BIND: &str = "127.0.0.1:8787";

/// Default IP access allow list (loopback only, docs/06 §4.1).
pub const DEFAULT_MCP_HTTP_ALLOW: &[&str] = &["127.0.0.1/32", "::1/128"];

pub const DEFAULT_MCP_HTTP_MAX_BODY_BYTES: u64 = 2 * 1024 * 1024;
pub const MIN_MCP_HTTP_MAX_BODY_BYTES: u64 = 1024;
pub const MAX_MCP_HTTP_MAX_BODY_BYTES: u64 = 16 * 1024 * 1024;

pub const DEFAULT_MCP_HTTP_MAX_CONCURRENT_REQUESTS: u32 = 32;
pub const MIN_MCP_HTTP_MAX_CONCURRENT_REQUESTS: u32 = 1;
pub const MAX_MCP_HTTP_MAX_CONCURRENT_REQUESTS: u32 = 1024;

pub const DEFAULT_MCP_HTTP_REQUEST_TIMEOUT_MS: u64 = 120_000;
pub const MIN_MCP_HTTP_REQUEST_TIMEOUT_MS: u64 = 1_000;
pub const MAX_MCP_HTTP_REQUEST_TIMEOUT_MS: u64 = 600_000;

pub const DEFAULT_MCP_HTTP_RATE_LIMIT_PER_MINUTE: u32 = 0;
pub const MAX_MCP_HTTP_RATE_LIMIT_PER_MINUTE: u32 = 60_000;

/// `mcp_server.session_access`: which sessions/profile groups MCP tools may
/// control. `profiles` maps individual session Profile ids to allowed (explicit
/// session override); `groups` maps profile group ids to allowed (unlisted
/// groups default to denied); `allow_temporary` (default false) gates sessions
/// whose Profile belongs to no group (built-in / quick-connect / temporary
/// profiles).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpSessionAccessConfig {
    #[serde(default)]
    pub groups: BTreeMap<String, bool>,
    #[serde(default)]
    pub profiles: BTreeMap<String, bool>,
    #[serde(default)]
    pub allow_temporary: bool,
}

/// `kind: global` `mcp_server` section (docs/03 §5/§12, docs/06 §6.2).
///
/// `transports` empty defaults to `[stdio]` only; Streamable HTTP must be
/// enabled explicitly (and then requires `http.auth.token_secret`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpServerSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub transports: Vec<McpTransport>,
    #[serde(default)]
    pub http: Option<McpHttpConfig>,
    #[serde(default)]
    pub permissions: Option<McpServerPermissions>,
    #[serde(default)]
    pub session_access: Option<McpSessionAccessConfig>,
}

impl Default for McpServerSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            transports: Vec::new(),
            http: None,
            permissions: None,
            session_access: None,
        }
    }
}

impl McpServerSettings {
    /// Session access policy (defaults: all groups denied, temporary sessions
    /// rejected, explicit `profiles` overrides win).
    pub fn session_access(&self) -> McpSessionAccessConfig {
        self.session_access.clone().unwrap_or_default()
    }

    /// Whether MCP tools may operate on a session belonging to
    /// `profile_group` (None = temporary / ungrouped Profile). Only groups
    /// explicitly set to `true` are allowed.
    pub fn allows_session_group(&self, profile_group: Option<&str>) -> bool {
        let access = self.session_access();
        match profile_group.map(str::trim).filter(|g| !g.is_empty()) {
            Some(group) => access.groups.get(group).copied().unwrap_or(false),
            None => access.allow_temporary,
        }
    }

    /// Whether MCP tools may operate on a specific session Profile. Explicit
    /// per-profile overrides win over the profile-group switch; ungrouped
    /// profiles fall back to `allow_temporary`.
    pub fn allows_session(&self, profile_id: &str, profile_group: Option<&str>) -> bool {
        let access = self.session_access();
        let profile_id = profile_id.trim();
        if !profile_id.is_empty() {
            if let Some(allowed) = access.profiles.get(profile_id) {
                return *allowed;
            }
        }
        self.allows_session_group(profile_group)
    }
    /// stdio is allowed when transports is empty (default) or lists `stdio`.
    pub fn stdio_enabled(&self) -> bool {
        self.transports.is_empty() || self.transports.contains(&McpTransport::Stdio)
    }

    /// Streamable HTTP must be explicitly listed in `transports`.
    pub fn http_enabled(&self) -> bool {
        self.transports.contains(&McpTransport::StreamableHttp)
    }

    /// Configured `secret://` reference for the HTTP bearer token, if any.
    pub fn token_secret(&self) -> Option<&str> {
        self.http
            .as_ref()
            .and_then(|h| h.auth.as_ref())
            .and_then(|a| a.token_secret.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    /// Raw configured bind string, falling back to [`DEFAULT_MCP_HTTP_BIND`].
    pub fn bind(&self) -> &str {
        self.http
            .as_ref()
            .and_then(|h| h.bind.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_MCP_HTTP_BIND)
    }

    /// Effective permission policy (defaults to allow-all read/write tools).
    pub fn permissions(&self) -> McpServerPermissions {
        self.permissions.clone().unwrap_or_default()
    }

    /// Whether Core should auto-start the embedded Streamable HTTP listener
    /// (default false; requires enabled + streamable-http + token).
    pub fn auto_start(&self) -> bool {
        self.http.as_ref().map(|h| h.auto_start).unwrap_or(false)
    }

    /// Explicit opt-in allowing a non-loopback `http.bind` (default false).
    pub fn allow_non_loopback(&self) -> bool {
        self.http
            .as_ref()
            .map(|h| h.allow_non_loopback)
            .unwrap_or(false)
    }

    /// Access policy section (defaults to loopback-only, no trusted proxies).
    pub fn access(&self) -> McpHttpAccessConfig {
        self.http
            .as_ref()
            .and_then(|h| h.access.clone())
            .unwrap_or_default()
    }

    /// Limits section (defaults are applied by the accessors below).
    pub fn limits(&self) -> McpHttpLimitsConfig {
        self.http
            .as_ref()
            .and_then(|h| h.limits.clone())
            .unwrap_or_default()
    }

    /// Effective allow list: empty configured list falls back to loopback.
    pub fn effective_allow_rules(&self) -> Vec<String> {
        let allow = self.access().allow;
        if allow.is_empty() {
            DEFAULT_MCP_HTTP_ALLOW.iter().map(|s| (*s).to_string()).collect()
        } else {
            allow
        }
    }

    pub fn max_body_bytes(&self) -> u64 {
        self.limits()
            .max_body_bytes
            .unwrap_or(DEFAULT_MCP_HTTP_MAX_BODY_BYTES)
    }

    pub fn max_concurrent_requests(&self) -> u32 {
        self.limits()
            .max_concurrent_requests
            .unwrap_or(DEFAULT_MCP_HTTP_MAX_CONCURRENT_REQUESTS)
    }

    pub fn request_timeout_ms(&self) -> u64 {
        self.limits()
            .request_timeout_ms
            .unwrap_or(DEFAULT_MCP_HTTP_REQUEST_TIMEOUT_MS)
    }

    pub fn rate_limit_per_minute(&self) -> u32 {
        self.limits()
            .rate_limit_per_minute
            .unwrap_or(DEFAULT_MCP_HTTP_RATE_LIMIT_PER_MINUTE)
    }
}

/// Parse an MCP Server HTTP bind string (`IP:PORT`).
///
/// Only literal IP addresses are accepted; port 0 is rejected so the bound
/// endpoint is always predictable.
pub fn parse_mcp_bind_addr(raw: &str) -> Result<std::net::SocketAddr, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("bind address must not be empty (expected IP:PORT, e.g. 127.0.0.1:8787)".into());
    }
    let addr: std::net::SocketAddr = raw.parse().map_err(|_| {
        format!("invalid bind address '{raw}': expected IP:PORT (e.g. 127.0.0.1:8787)")
    })?;
    if addr.port() == 0 {
        return Err(format!("invalid bind address '{raw}': port must be between 1 and 65535"));
    }
    Ok(addr)
}

/// Parsed IPv4/IPv6 CIDR rule (`10.0.0.0/8`, `::1/128`, or a bare IP which is
/// treated as `/32` or `/128`). Used for HTTP IP allow/deny and trusted-proxy
/// lists in both Profile diagnostics and the runtime access guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpCidr {
    pub addr: std::net::IpAddr,
    pub prefix: u8,
}

impl IpCidr {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Err("IP/CIDR entry must not be empty".into());
        }
        let (addr_raw, prefix_raw) = match raw.split_once('/') {
            Some((a, p)) => {
                if p.contains('/') {
                    return Err(format!("invalid CIDR '{raw}': too many '/' separators"));
                }
                (a, Some(p))
            }
            None => (raw, None),
        };
        let addr: std::net::IpAddr = addr_raw.parse().map_err(|_| {
            format!("invalid IP/CIDR '{raw}': expected an IPv4/IPv6 address or CIDR")
        })?;
        let max_prefix = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix_raw {
            Some(p) => {
                if p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()) {
                    return Err(format!("invalid CIDR prefix in '{raw}'"));
                }
                let value: u32 = p
                    .parse()
                    .map_err(|_| format!("invalid CIDR prefix in '{raw}'"))?;
                if value > max_prefix as u32 {
                    return Err(format!(
                        "invalid CIDR '{raw}': prefix must be between 0 and {max_prefix}"
                    ));
                }
                value as u8
            }
            None => max_prefix as u8,
        };
        Ok(Self { addr, prefix })
    }

    /// True when `ip` falls inside this rule (same address family).
    pub fn contains(&self, ip: std::net::IpAddr) -> bool {
        match (self.addr, ip) {
            (std::net::IpAddr::V4(net), std::net::IpAddr::V4(ip)) => {
                let mask = if self.prefix == 0 {
                    0
                } else {
                    u32::MAX << (32 - self.prefix as u32)
                };
                (u32::from(net) & mask) == (u32::from(ip) & mask)
            }
            (std::net::IpAddr::V6(net), std::net::IpAddr::V6(ip)) => {
                let mask = if self.prefix == 0 {
                    0
                } else {
                    u128::MAX << (128 - self.prefix as u32)
                };
                (u128::from(net) & mask) == (u128::from(ip) & mask)
            }
            _ => false,
        }
    }

    /// Match `ip`, also mapping IPv4-mapped IPv6 peers (`::ffff:a.b.c.d`) to
    /// their IPv4 address so `127.0.0.1/32` works on dual-stack listeners.
    pub fn matches(&self, ip: std::net::IpAddr) -> bool {
        if self.contains(ip) {
            return true;
        }
        match ip {
            std::net::IpAddr::V6(v6) => v6
                .to_ipv4_mapped()
                .map(|v4| self.contains(std::net::IpAddr::V4(v4)))
                .unwrap_or(false),
            _ => false,
        }
    }
}

/// Parse an HTTP IP/CIDR rule used by `mcp_server.http.access`.
pub fn parse_ip_cidr(raw: &str) -> Result<IpCidr, String> {
    IpCidr::parse(raw)
}

/// Parsed `Host` header / allowed-host pattern (lowercase host + optional port).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpHostPattern {
    pub host: String,
    pub port: Option<u16>,
}

impl McpHostPattern {
    /// Compare a `Host` header against this pattern. A pattern without a port
    /// matches any port for that host; a pattern with a port requires equality.
    pub fn matches(&self, header: &McpHostPattern) -> bool {
        self.host == header.host && self.port.map_or(true, |p| Some(p) == header.port)
    }
}

/// Parse a `Host` header or `allowed_hosts` entry: `host`, `host:port`,
/// `[v6]` or `[v6]:port`. IPv6 literals must be bracketed when a port is used.
pub fn parse_mcp_host_pattern(raw: &str) -> Result<McpHostPattern, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("host entry must not be empty".into());
    }
    if raw.chars().any(|c| c.is_whitespace() || c == '/' || c == '@' || c == '?' || c == '#') {
        return Err(format!("invalid host entry '{raw}'"));
    }
    let (host, port) = if let Some(rest) = raw.strip_prefix('[') {
        let end = rest
            .find(']')
            .ok_or_else(|| format!("invalid IPv6 host '{raw}': missing ']'"))?;
        let host = &rest[..end];
        host.parse::<std::net::Ipv6Addr>()
            .map_err(|_| format!("invalid IPv6 host '{raw}'"))?;
        let after = &rest[end + 1..];
        let port = if after.is_empty() {
            None
        } else if let Some(p) = after.strip_prefix(':') {
            Some(parse_port(p, raw)?)
        } else {
            return Err(format!("invalid host entry '{raw}'"));
        };
        (host.to_ascii_lowercase(), port)
    } else if raw.matches(':').count() > 1 {
        return Err(format!(
            "invalid host entry '{raw}': IPv6 literals must be bracketed as [addr]"
        ));
    } else if let Some((host, p)) = raw.rsplit_once(':') {
        if p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!("invalid host entry '{raw}': invalid port"));
        }
        (host.to_ascii_lowercase(), Some(parse_port(p, raw)?))
    } else {
        (raw.to_ascii_lowercase(), None)
    };
    if host.is_empty()
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
    {
        return Err(format!("invalid host entry '{raw}'"));
    }
    Ok(McpHostPattern { host, port })
}

fn parse_port(raw_port: &str, raw: &str) -> Result<u16, String> {
    let port: u16 = raw_port
        .parse()
        .map_err(|_| format!("invalid port in host entry '{raw}'"))?;
    if port == 0 {
        return Err(format!("invalid port 0 in host entry '{raw}'"));
    }
    Ok(port)
}

/// Normalize an `Origin` header / `allowed_origins` entry to
/// `scheme://host[:port]`. Only `http` and `https` origins are accepted; paths,
/// queries, fragments, userinfo and `null` origins are rejected.
pub fn normalize_mcp_origin(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("null") {
        return Err(format!("invalid origin '{raw}'"));
    }
    let without_slash = raw.strip_suffix('/').unwrap_or(raw);
    let (scheme, rest) = without_slash
        .split_once("://")
        .ok_or_else(|| format!("invalid origin '{raw}': expected http(s)://host[:port]"))?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(format!(
            "invalid origin '{raw}': only http:// and https:// origins are supported"
        ));
    }
    if rest.is_empty()
        || rest.contains('/')
        || rest.contains('?')
        || rest.contains('#')
        || rest.contains('@')
    {
        return Err(format!(
            "invalid origin '{raw}': expected http(s)://host[:port] without path"
        ));
    }
    let parsed = parse_mcp_host_pattern(rest)
        .map_err(|_| format!("invalid origin '{raw}': expected http(s)://host[:port]"))?;
    let host = if parsed.host.contains(':') {
        format!("[{}]", parsed.host)
    } else {
        parsed.host
    };
    Ok(match parsed.port {
        Some(port) => format!("{scheme}://{host}:{port}"),
        None => format!("{scheme}://{host}"),
    })
}

/// `global.plugins.entries.<id>`: user enablement + explicit grants for one
/// plugin (docs/03 §5, docs/10 §6.2/§6.4). Default deny: a plugin only gets the
/// operations/events explicitly listed here (intersected with its manifest).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GlobalPluginEntry {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub operations: Vec<String>,
    #[serde(default)]
    pub events: Vec<String>,
}

/// Default sandbox limits for in-Core WASM plugins (`global.plugins.wasm`).
///
/// Each field is optional; omitted values fall back to the built-in defaults
/// below. A WASM plugin's own `plugin.yaml` `runtime.*` value overrides the
/// corresponding default when it is explicitly present.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GlobalWasmConfig {
    /// Default wall-clock timeout per WASM action call (ms, 100–60000).
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// Default linear-memory cap per WASM plugin (bytes, 1–64 MiB).
    #[serde(default)]
    pub max_memory_bytes: Option<u64>,
    /// Default Wasmtime fuel (CPU budget) per WASM action call
    /// (1000–10000000000).
    #[serde(default)]
    pub max_fuel: Option<u64>,
}

/// Built-in WASM sandbox limit defaults shared with `plugin.yaml` parsing.
pub const DEFAULT_WASM_TIMEOUT_MS: u64 = 5_000;
pub const MIN_WASM_TIMEOUT_MS: u64 = 100;
pub const MAX_WASM_TIMEOUT_MS: u64 = 60_000;
pub const DEFAULT_WASM_MAX_MEMORY_BYTES: u64 = 16 * 1024 * 1024;
pub const MIN_WASM_MAX_MEMORY_BYTES: u64 = 1024 * 1024;
pub const MAX_WASM_MAX_MEMORY_BYTES: u64 = 64 * 1024 * 1024;
pub const DEFAULT_WASM_MAX_FUEL: u64 = 500_000_000;
pub const MIN_WASM_MAX_FUEL: u64 = 1_000;
pub const MAX_WASM_MAX_FUEL: u64 = 10_000_000_000;

/// `kind: global` `plugins` section. Empty by default (all plugins disabled,
/// no grants). Secret/keychain capabilities are rejected by validation and
/// hard-filtered by Core even if a file is hand-edited.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GlobalPluginsConfig {
    /// Default WASM runtime resource limits (optional; per-plugin manifest
    /// explicit values take precedence).
    #[serde(default)]
    pub wasm: GlobalWasmConfig,
    #[serde(default)]
    pub entries: BTreeMap<String, GlobalPluginEntry>,
}

/// Schema-only / value helper envelope for the `plugins` section, merged into
/// the generated Profile schema like `mcp_server`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct PluginsEnvelope {
    #[serde(default)]
    pub plugins: Option<GlobalPluginsConfig>,
}

/// Extract the `plugins` section from a raw Profile JSON value.
pub fn plugins_config_from_value(value: &serde_json::Value) -> Option<GlobalPluginsConfig> {
    value
        .get("plugins")
        .and_then(|section| serde_json::from_value::<GlobalPluginsConfig>(section.clone()).ok())
}

/// Strictly deserialize the `plugins` section from a raw Profile JSON value.
pub fn parse_plugins_strict(
    value: &serde_json::Value,
) -> Result<Option<GlobalPluginsConfig>, serde_json::Error> {
    serde_json::from_value::<PluginsEnvelope>(value.clone()).map(|envelope| envelope.plugins)
}

/// Schema-only / value helper envelope for the `mcp_server` section.
///
/// `mcp_server` is a `kind: global` section that is intentionally kept out of
/// the [`Profile`] struct fields while remaining part of the model, JSON
/// Schema and validation through this envelope and [`mcp_server_from_value`].
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct McpServerEnvelope {
    #[serde(default)]
    pub mcp_server: Option<McpServerSettings>,
}

/// Extract `mcp_server` settings from a raw Profile JSON value.
///
/// Returns `None` when the section is absent or malformed (malformed sections
/// are reported by L2 schema validation / [`parse_mcp_server_strict`]).
pub fn mcp_server_from_value(value: &serde_json::Value) -> Option<McpServerSettings> {
    value
        .get("mcp_server")
        .and_then(|section| serde_json::from_value::<McpServerSettings>(section.clone()).ok())
}

/// Strictly deserialize `mcp_server` from a raw Profile JSON value.
pub fn parse_mcp_server_strict(
    value: &serde_json::Value,
) -> Result<Option<McpServerSettings>, serde_json::Error> {
    serde_json::from_value::<McpServerEnvelope>(value.clone()).map(|envelope| envelope.mcp_server)
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppFontConfig {
    #[serde(default)]
    pub ui: Option<String>,
    #[serde(default)]
    pub mono: Option<String>,
    #[serde(default)]
    pub cjk_fallback: Vec<String>,
    #[serde(default)]
    pub ui_size: Option<f64>,
    #[serde(default)]
    pub mono_size: Option<f64>,
    #[serde(default)]
    pub line_height: Option<f64>,
    #[serde(default)]
    pub ligatures: bool,
    /// Normal terminal text weight (100–900, default 400).
    #[serde(default)]
    pub font_weight: Option<u32>,
    /// Bold terminal text weight (100–900, default 700).
    #[serde(default)]
    pub font_weight_bold: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppConfig {
    #[serde(default)]
    pub locale: Option<String>,
    #[serde(default)]
    pub theme: Option<String>,
    /// Light-mode theme id used when `app.theme_mode` selects `light` or
    /// `auto` on a light OS appearance (default `paper-light`).
    #[serde(default)]
    pub theme_light: Option<String>,
    /// Colour scheme mode: `auto` (follow OS) | `dark` | `light`. Absent is
    /// treated as `auto`.
    #[serde(default)]
    pub theme_mode: Option<ThemeModePreference>,
    #[serde(default)]
    pub font: Option<AppFontConfig>,
    #[serde(default)]
    pub density: Option<String>,
    /// Overall UI zoom factor for large displays (`1.0` | `1.1` | `1.25` | `1.5`).
    /// Scales UI text and chrome/control dimensions together.
    #[serde(default)]
    pub ui_scale: Option<f64>,
    #[serde(default)]
    pub reduce_motion: bool,
    /// Main-window close button behaviour: `tray` (default; hide to the
    /// system tray and keep sessions running) or `exit` (quit the GUI).
    #[serde(default)]
    pub close_behavior: Option<CloseBehaviorPreference>,
    /// When the GUI process exits (window close with `close_behavior: exit`
    /// or tray "Quit"), gracefully shut down the Core daemon first (default
    /// `true`). When `false`, only the GUI exits and Core/sessions keep running.
    #[serde(default = "default_true")]
    pub exit_daemon_on_gui_close: bool,
    /// Check GitHub Releases for updates automatically after GUI startup
    /// (`app.auto_update`, default false; throttled to once per 24 hours).
    #[serde(default)]
    pub auto_update: bool,
}

/// Fixed `secret://` reference used by the GUI/Core for the WebDAV sync
/// password when `sync.webdav.password_secret` is not explicitly overridden.
pub const SYNC_WEBDAV_PASSWORD_SECRET: &str = "secret://sync/webdav/password";

/// Configuration sync transport (`global.sync.mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SyncMode {
    #[default]
    Folder,
    Webdav,
}

/// WebDAV transport settings (`global.sync.webdav`). Credentials are never
/// stored here: `password_secret` must be a `secret://` reference resolved via
/// the OS keychain (docs/03 §5, docs/14-config-sync).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WebDavSyncConfig {
    /// Base collection URL (`http://` or `https://`; inline credentials are rejected).
    pub url: String,
    #[serde(default)]
    pub username: Option<String>,
    /// Optional remote sub-directory under the base URL.
    #[serde(default)]
    pub remote_path: Option<String>,
    /// `secret://<namespace>/<id>/<field>` reference to the WebDAV password.
    #[serde(default)]
    pub password_secret: Option<String>,
}

/// Manual configuration sync/backup settings (`kind: global` `sync` section).
/// Scope is the user Profile YAML directory; Core is the only actor reading or
/// writing local/remote files (docs/14-config-sync).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SyncConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub mode: SyncMode,
    /// Sync automatically when user Profiles change (manual "Sync now" always works).
    #[serde(default = "default_enabled")]
    pub auto_sync: bool,
    /// Local sync folder path (OneDrive / WebDAV-mounted / cloud drive directory).
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub webdav: Option<WebDavSyncConfig>,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: SyncMode::Folder,
            auto_sync: true,
            folder: None,
            webdav: None,
        }
    }
}

/// Extract the `sync` section from a raw Profile JSON value.
///
/// Returns `None` when the section is absent or malformed; callers that must
/// distinguish a malformed section use [`parse_sync_config_strict`].
pub fn sync_config_from_value(value: &serde_json::Value) -> Option<SyncConfig> {
    value
        .get("sync")
        .and_then(|section| serde_json::from_value::<SyncConfig>(section.clone()).ok())
}

/// Schema-only / value helper envelope for the `sync` section.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncEnvelope {
    #[serde(default)]
    pub sync: Option<SyncConfig>,
}

/// Strictly deserialize the `sync` section from a raw Profile JSON value.
/// Unknown fields, invalid enum values and wrong types are reported as errors
/// so Core can surface `sync_invalid_config` instead of treating the section
/// as absent. Error text never contains field values.
pub fn parse_sync_config_strict(
    value: &serde_json::Value,
) -> Result<Option<SyncConfig>, serde_json::Error> {
    serde_json::from_value::<SyncEnvelope>(value.clone()).map(|envelope| envelope.sync)
}

/// Global colour scheme mode (`app.theme_mode`, docs/03 §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ThemeModePreference {
    Auto,
    Dark,
    Light,
}

/// Main-window close button behaviour (`app.close_behavior`, docs/03 §5):
/// `tray` hides the window to the system tray while sessions keep running
/// (default); `exit` quits the GUI process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CloseBehaviorPreference {
    Tray,
    Exit,
}

/// Appearance mode of a `kind: theme` Profile (`mode: dark | light`,
/// docs/07 §2). Optional in the Profile schema so hand-written minimal themes
/// still parse; the theme loader infers it when omitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ThemeSchemeMode {
    Dark,
    Light,
}

fn default_restore_sessions() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceConfig {
    #[serde(default)]
    pub restore_layout: bool,
    /// Whether GUI startup restores the sessions recorded in `open_profiles`
    /// (default `true`; `false` opens only the default terminal when Core has
    /// no live sessions).
    #[serde(default = "default_restore_sessions")]
    pub restore_sessions: bool,
    #[serde(default)]
    pub bottom_bar_height: Option<u32>,
    #[serde(default)]
    pub bottom_bar_hidden: bool,
    /// Profile id opened on GUI startup and by the new-terminal action.
    #[serde(default)]
    pub default_profile: Option<String>,
    /// Profile ids of GUI sessions to restore/reconnect on startup.
    #[serde(default)]
    pub open_profiles: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyBinding {
    pub action: String,
    pub keys: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeymapConfig {
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub bindings: Vec<KeyBinding>,
    /// Built-in default key combinations disabled by the user
    /// (`keymap.disabled_bindings`). Same `action` + `keys` shape and
    /// validation rules as `bindings`; custom `bindings` still take priority.
    #[serde(default)]
    pub disabled_bindings: Vec<KeyBinding>,
}

/// Canonical keymap actions accepted in `keymap.bindings[].action`
/// (docs/03 §5). Kept in sync with the GUI `Shortcut::action_name` mapping.
pub const KEYMAP_ACTIONS: &[&str] = &[
    "profile.open",
    "session.new_local",
    "surface.close",
    "surface.switch_1",
    "surface.switch_2",
    "surface.switch_3",
    "surface.switch_4",
    "surface.switch_5",
    "surface.switch_6",
    "surface.switch_7",
    "surface.switch_8",
    "surface.switch_9",
    "search.focus",
    "command.focus",
    "command.send_all",
    "view.toggle_focus_mode",
    "terminal.search",
    "terminal.copy",
    "terminal.paste",
    "theme.toggle",
    "session.retry",
    "ui.cancel",
    "picker.next",
    "picker.previous",
    "picker.confirm",
    "command.history_prev",
    "command.history_next",
    "quick_command.save",
];

pub use rabby_logging::LogLevel;

/// Global `logging` section (docs/08 §4.1, docs/03 §5). Defined in
/// `crates/logging` (`LoggingConfig`): `level`, `terminal_input`, `environment`,
/// `timezone`, `app`, `sessions`, `highlights` (typed rules, docs/08 §5).
pub type GlobalLoggingConfig = rabby_logging::LoggingConfig;

/// Tabby-style "When a session ends" behavior for a terminal Profile.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum BehaviorOnSessionEnd {
    #[default]
    Auto,
    Keep,
    Reconnect,
    Close,
}

/// Windows terminal identification used to present Rabby through env vars
/// (`wt` => `WT_SESSION=0`, `cygwin` => `TERM=cygwin`, matching Tabby).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TerminalIdentification {
    Wt,
    Cygwin,
}

fn default_enabled() -> bool {
    true
}

fn default_show_recent() -> u32 {
    3
}

/// One user-defined profile group (global `profiles.groups.<id>`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileGroupConfig {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    /// Per-provider default profile fields, merged into profiles rendered in
    /// this group (keys: local / ssh / serial / telnet / wsl).
    #[serde(default)]
    pub defaults: BTreeMap<String, serde_json::Value>,
}

/// Global profile management settings (`kind: global` `profiles` section).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GlobalProfilesConfig {
    /// User-defined groups keyed by stable group id.
    #[serde(default)]
    pub groups: BTreeMap<String, ProfileGroupConfig>,
    /// Global per-provider defaults merged into every terminal Profile of
    /// that connection type.
    #[serde(default)]
    pub defaults: BTreeMap<String, serde_json::Value>,
    /// Hidden profile ids (Tabby `profileBlacklist`); hidden profiles remain in
    /// the settings list but are filtered from the selector.
    #[serde(default)]
    pub blacklist: Vec<String>,
    #[serde(default = "default_show_recent")]
    pub show_recent: u32,
    #[serde(default = "default_enabled")]
    pub show_builtin: bool,
    #[serde(default)]
    pub terminal_identification: Option<TerminalIdentification>,
    #[serde(default)]
    pub default_quick_connect: Option<String>,
}

impl Default for GlobalProfilesConfig {
    fn default() -> Self {
        Self {
            groups: BTreeMap::new(),
            defaults: BTreeMap::new(),
            blacklist: Vec::new(),
            show_recent: default_show_recent(),
            show_builtin: true,
            terminal_identification: None,
            default_quick_connect: None,
        }
    }
}

/// A single Profile document. Unknown fields are rejected by the generated L2
/// schema (and by the derived deserializer below); `mcp_server` is accepted as
/// part of `kind: global` documents but carried outside this struct (see
/// [`McpServerEnvelope`] / [`mcp_server_from_value`]).
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Profile {
    pub schema_version: u32,
    pub id: String,
    pub kind: ProfileKind,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub extends: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub icon: Option<String>,
    /// Optional `#RRGGBB` / `#RRGGBBAA` color overriding the shell/profile badge color.
    #[serde(default)]
    pub icon_color: Option<String>,
    /// Optional profile/tab color (`#RRGGBB` / `#RRGGBBAA`).
    #[serde(default)]
    pub color: Option<String>,
    /// Parent user group id (`profiles.groups.<id>` in `global`).
    #[serde(default)]
    pub group: Option<String>,
    /// Use the connection name instead of terminal dynamic titles.
    #[serde(default)]
    pub disable_dynamic_title: bool,
    #[serde(default)]
    pub behavior_on_session_end: BehaviorOnSessionEnd,
    #[serde(default)]
    pub clear_service_messages_on_connect: Option<bool>,
    #[serde(default)]
    pub metadata: BTreeMap<String, serde_json::Value>,

    // kind: global
    #[serde(default)]
    pub app: Option<AppConfig>,
    #[serde(default)]
    pub workspace: Option<WorkspaceConfig>,
    #[serde(default)]
    pub keymap: Option<KeymapConfig>,
    #[serde(default)]
    pub logging: Option<GlobalLoggingConfig>,
    #[serde(default)]
    pub profiles: Option<GlobalProfilesConfig>,
    #[serde(default)]
    pub sync: Option<SyncConfig>,

    // kind: terminal
    #[serde(default)]
    pub connection: Option<ConnectionConfig>,
    #[serde(default)]
    pub terminal: Option<TerminalConfig>,
    #[serde(default)]
    pub appearance: Option<AppearanceConfig>,
    #[serde(default)]
    pub quick_commands: Vec<QuickCommand>,
    #[serde(default)]
    pub runtime: Option<RuntimeConfig>,
    #[serde(default)]
    pub secrets: BTreeMap<String, String>,

    // kind: quick-commands
    /// Feature master switch for quick commands / the bottom command dock
    /// (default `true`). Only valid on `kind: quick-commands` Profiles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Default command group id (`groups[].id`). Only valid on `kind: quick-commands`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_group: Option<String>,
    /// Named quick-command groups. Only valid on `kind: quick-commands`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<QuickCommandGroupConfig>,

    // kind: theme
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<ThemeSchemeMode>,
    #[serde(default)]
    pub tokens: BTreeMap<String, String>,
    #[serde(default)]
    pub ansi: BTreeMap<String, String>,
    /// Optional theme icon palette (`icons:`); missing keys fall back to
    /// `rabby_theme::IconKey::default_color()` (docs/07 §2.6).
    #[serde(default)]
    pub icons: BTreeMap<String, String>,
    /// Optional numeric design tokens (`metrics:`); `f64` accepts YAML/JSON
    /// integers and decimals and maps to JSON Schema `number` (docs/07 §2.7).
    #[serde(default)]
    pub metrics: BTreeMap<String, f64>,
}

/// Mirror of [`Profile`] that also accepts the `mcp_server` section (and any
/// other known section) while keeping `Profile`'s field set stable.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileDe {
    schema_version: u32,
    id: String,
    kind: ProfileKind,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    extends: Vec<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    favorite: bool,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    icon_color: Option<String>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    disable_dynamic_title: bool,
    #[serde(default)]
    behavior_on_session_end: BehaviorOnSessionEnd,
    #[serde(default)]
    clear_service_messages_on_connect: Option<bool>,
    #[serde(default)]
    metadata: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    app: Option<AppConfig>,
    #[serde(default)]
    workspace: Option<WorkspaceConfig>,
    #[serde(default)]
    keymap: Option<KeymapConfig>,
    #[serde(default)]
    logging: Option<GlobalLoggingConfig>,
    #[serde(default)]
    mcp_server: Option<McpServerSettings>,
    #[serde(default)]
    mode: Option<ThemeSchemeMode>,
    #[serde(default)]
    profiles: Option<GlobalProfilesConfig>,
    #[serde(default)]
    sync: Option<SyncConfig>,
    #[serde(default)]
    plugins: Option<GlobalPluginsConfig>,
    #[serde(default)]
    connection: Option<ConnectionConfig>,
    #[serde(default)]
    terminal: Option<TerminalConfig>,
    #[serde(default)]
    appearance: Option<AppearanceConfig>,
    #[serde(default)]
    quick_commands: Vec<QuickCommand>,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    default_group: Option<String>,
    #[serde(default)]
    groups: Vec<QuickCommandGroupConfig>,
    #[serde(default)]
    runtime: Option<RuntimeConfig>,
    #[serde(default)]
    secrets: BTreeMap<String, String>,
    #[serde(default)]
    tokens: BTreeMap<String, String>,
    #[serde(default)]
    ansi: BTreeMap<String, String>,
    #[serde(default)]
    icons: BTreeMap<String, String>,
    #[serde(default)]
    metrics: BTreeMap<String, f64>,
}

impl<'de> Deserialize<'de> for Profile {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let de = ProfileDe::deserialize(deserializer)?;
        // `mcp_server` is accepted on input but carried via `McpServerEnvelope`.
        let _ = de.mcp_server;
        // `plugins` is accepted on input but parsed from the raw value.
        let _ = de.plugins;
        Ok(Profile {
            schema_version: de.schema_version,
            id: de.id,
            kind: de.kind,
            name: de.name,
            description: de.description,
            extends: de.extends,
            tags: de.tags,
            favorite: de.favorite,
            icon: de.icon,
            icon_color: de.icon_color,
            color: de.color,
            group: de.group,
            disable_dynamic_title: de.disable_dynamic_title,
            behavior_on_session_end: de.behavior_on_session_end,
            clear_service_messages_on_connect: de.clear_service_messages_on_connect,
            metadata: de.metadata,
            app: de.app,
            workspace: de.workspace,
            keymap: de.keymap,
            logging: de.logging,
            profiles: de.profiles,
            sync: de.sync,
            connection: de.connection,
            terminal: de.terminal,
            appearance: de.appearance,
            quick_commands: de.quick_commands,
            enabled: de.enabled,
            default_group: de.default_group,
            groups: de.groups,
            runtime: de.runtime,
            secrets: de.secrets,
            mode: de.mode,
            tokens: de.tokens,
            ansi: de.ansi,
            icons: de.icons,
            metrics: de.metrics,
        })
    }
}

impl Profile {
    pub fn display_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.id)
    }
}

/// Parse a raw `serde_json::Value` into the typed model.
pub fn from_value(value: serde_json::Value) -> Result<Profile, serde_json::Error> {
    serde_json::from_value(value)
}

/// Generate the JSON Schema 2020-12 document for `Profile`.
///
/// The `mcp_server` section (with its nested definitions) is merged into the
/// generated schema from [`McpServerEnvelope`].
pub fn json_schema() -> serde_json::Value {
    let mut schema =
        serde_json::to_value(schemars::schema_for!(Profile)).expect("Profile schema is serializable");
    // `Profile` uses a hand-written Deserialize (to accept `mcp_server`), so
    // the generated schema lacks the `deny_unknown_fields` marker; add it back.
    if let Some(object) = schema.as_object_mut() {
        object.insert("additionalProperties".into(), serde_json::Value::Bool(false));
    }
    let envelope = serde_json::to_value(schemars::schema_for!(McpServerEnvelope))
        .expect("McpServerEnvelope schema is serializable");
    let mcp_prop = envelope
        .get("properties")
        .and_then(|p| p.get("mcp_server"))
        .cloned();
    if let (Some(prop), Some(props)) = (
        mcp_prop,
        schema.get_mut("properties").and_then(|p| p.as_object_mut()),
    ) {
        props.insert("mcp_server".into(), prop);
    }
    if let Some(defs) = envelope.get("$defs").and_then(|d| d.as_object()) {
        if let Some(target) = schema.get_mut("$defs").and_then(|d| d.as_object_mut()) {
            for (name, def) in defs {
                target.entry(name.clone()).or_insert_with(|| def.clone());
            }
        }
    }
    let plugins_envelope = serde_json::to_value(schemars::schema_for!(PluginsEnvelope))
        .expect("PluginsEnvelope schema is serializable");
    let plugins_prop = plugins_envelope
        .get("properties")
        .and_then(|p| p.get("plugins"))
        .cloned();
    if let (Some(prop), Some(props)) = (
        plugins_prop,
        schema.get_mut("properties").and_then(|p| p.as_object_mut()),
    ) {
        props.insert("plugins".into(), prop);
    }
    if let Some(defs) = plugins_envelope.get("$defs").and_then(|d| d.as_object()) {
        if let Some(target) = schema.get_mut("$defs").and_then(|d| d.as_object_mut()) {
            for (name, def) in defs {
                target.entry(name.clone()).or_insert_with(|| def.clone());
            }
        }
    }
    schema
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_method(raw: &str) -> AuthMethod {
        serde_json::from_value(serde_json::Value::String(raw.to_string())).unwrap()
    }

    #[test]
    fn auth_method_accepts_only_canonical_names() {
        // Canonical names from docs/03 §6.3.
        assert_eq!(parse_method("auto"), AuthMethod::Auto);
        assert_eq!(parse_method("agent"), AuthMethod::Agent);
        assert_eq!(parse_method("private_key"), AuthMethod::PrivateKey);
        assert_eq!(parse_method("password"), AuthMethod::Password);
        assert_eq!(parse_method("keyboard-interactive"), AuthMethod::KeyboardInteractive);
        // Legacy aliases are rejected.
        for legacy in ["privatekey", "keyboardinteractive", "keyboard_interactive", "private-key", "nope"] {
            assert!(serde_json::from_value::<AuthMethod>(serde_json::Value::String(legacy.into())).is_err());
        }
    }

    #[test]
    fn auth_method_serializes_canonical_names() {
        let cases = [
            (AuthMethod::Auto, "auto"),
            (AuthMethod::Agent, "agent"),
            (AuthMethod::PrivateKey, "private_key"),
            (AuthMethod::Password, "password"),
            (AuthMethod::KeyboardInteractive, "keyboard-interactive"),
        ];
        for (method, canonical) in cases {
            assert_eq!(serde_json::to_value(method).unwrap(), serde_json::Value::String(canonical.into()));
        }
        // Round-trip through the typed auth config keeps canonical output.
        let auth: SshAuthConfig =
            serde_json::from_value(serde_json::json!({"method": "private_key", "private_keys": ["~/.ssh/id_ed25519"]}))
                .unwrap();
        assert_eq!(auth.method, AuthMethod::PrivateKey);
        assert_eq!(auth.private_keys, vec!["~/.ssh/id_ed25519"]);
        let out = serde_json::to_value(&auth).unwrap();
        assert_eq!(out["method"], "private_key");
        // Old single-value `private_key` field is rejected.
        assert!(serde_json::from_value::<SshAuthConfig>(
            serde_json::json!({"method": "private_key", "private_key": "~/.ssh/id_ed25519"})
        )
        .is_err());
    }

    #[test]
    fn known_hosts_policy_defaults_to_accept_new() {
        assert_eq!(KnownHostsPolicy::default(), KnownHostsPolicy::AcceptNew);
        let default_cfg: KnownHostsConfig = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(default_cfg.policy, KnownHostsPolicy::AcceptNew);
        assert!(default_cfg.path.is_none());

        let with_path: KnownHostsConfig =
            serde_json::from_value(serde_json::json!({"path": "~/.ssh/known_hosts"})).unwrap();
        assert_eq!(with_path.policy, KnownHostsPolicy::AcceptNew);

        let explicit: KnownHostsConfig =
            serde_json::from_value(serde_json::json!({"policy": "strict"})).unwrap();
        assert_eq!(explicit.policy, KnownHostsPolicy::Strict);

        // `insecure` is not a valid policy (docs/03 §6.3).
        assert!(serde_json::from_value::<KnownHostsPolicy>(serde_json::Value::String("insecure".into())).is_err());
    }

    #[test]
    fn settings_ui_additive_fields_parse_with_defaults() {
        // `terminal` defaults match docs/03 §6.4.
        let default_terminal: TerminalConfig = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(default_terminal.right_click, TerminalRightClick::Menu);
        assert!(!default_terminal.paste_on_middle_click);
        assert!(default_terminal.scroll_on_input);
        assert!(default_terminal.scroll_on_output);

        let terminal: TerminalConfig = serde_json::from_value(serde_json::json!({
            "copy_on_select": true,
            "right_click": "clipboard",
            "paste_on_middle_click": true,
            "scroll_on_input": false,
            "scroll_on_output": false
        }))
        .unwrap();
        assert!(terminal.copy_on_select);
        assert_eq!(terminal.right_click, TerminalRightClick::Clipboard);
        assert!(terminal.paste_on_middle_click);
        assert!(!terminal.scroll_on_input);
        assert!(!terminal.scroll_on_output);
        assert!(serde_json::from_value::<TerminalRightClick>(serde_json::json!("nope")).is_err());

        // `app.theme_mode` / `app.theme_light` are optional and typed.
        let app: AppConfig = serde_json::from_value(serde_json::json!({
            "theme": "graphite-dark",
            "theme_light": "paper-light",
            "theme_mode": "auto",
            "close_behavior": "tray",
            "auto_update": true
        }))
        .unwrap();
        assert_eq!(app.theme_mode, Some(ThemeModePreference::Auto));
        assert_eq!(app.theme_light.as_deref(), Some("paper-light"));
        assert_eq!(app.close_behavior, Some(CloseBehaviorPreference::Tray));
        assert!(app.auto_update);
        assert_eq!(
            serde_json::from_value::<CloseBehaviorPreference>(serde_json::json!("exit")).unwrap(),
            CloseBehaviorPreference::Exit
        );
        assert!(serde_json::from_value::<CloseBehaviorPreference>(serde_json::json!("minimize")).is_err());
        let minimal: AppConfig = serde_json::from_value(serde_json::json!({"theme": "graphite-dark"})).unwrap();
        // Absent theme_mode resolves to `auto` in the GUI (no legacy behaviour).
        assert!(minimal.theme_mode.is_none());
        assert!(minimal.theme_light.is_none());
        assert!(minimal.close_behavior.is_none());
        assert!(minimal.exit_daemon_on_gui_close, "defaults to shutting down Core on GUI exit");
        assert!(!minimal.reduce_motion);
        let daemon_off: AppConfig = serde_json::from_value(serde_json::json!({
            "exit_daemon_on_gui_close": false
        }))
        .unwrap();
        assert!(!daemon_off.exit_daemon_on_gui_close);
        assert!(!minimal.auto_update);
    }

    #[test]
    fn scrollback_lines_optional_override_and_effective_resolution() {
        let default_terminal: TerminalConfig =
            serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(default_terminal.scrollback_lines, None);
        let explicit: TerminalConfig =
            serde_json::from_value(serde_json::json!({"scrollback_lines": 25000})).unwrap();
        assert_eq!(explicit.scrollback_lines, Some(25000));
        assert_eq!(effective_scrollback_lines(None, None), 10_000);
        assert_eq!(effective_scrollback_lines(Some(20_000), None), 20_000);
        assert_eq!(effective_scrollback_lines(Some(20_000), Some(5_000)), 5_000);
        // Out-of-range global falls back to the default; an invalid explicit
        // Profile override falls back to the valid global value.
        assert_eq!(effective_scrollback_lines(Some(500), None), 10_000);
        assert_eq!(effective_scrollback_lines(Some(200_000), None), 10_000);
        assert_eq!(effective_scrollback_lines(Some(20_000), Some(50)), 20_000);
        assert_eq!(effective_scrollback_lines(Some(20_000), Some(500_000)), 20_000);
        assert_eq!(effective_scrollback_lines(Some(1_000), Some(100_000)), 100_000);
    }

    #[test]
    fn binding_group_maps_builtin_and_ssh_imports() {
        assert!(is_virtual_profile_group(VIRTUAL_PROFILE_GROUP_BUILTIN));
        assert!(is_virtual_profile_group(VIRTUAL_PROFILE_GROUP_SSHCONFIG));
        assert!(!is_virtual_profile_group("prod"));
        assert_eq!(
            profile_binding_group_from_path("windows-pwsh", Some("builtin://windows-pwsh.yaml")),
            Some(VIRTUAL_PROFILE_GROUP_BUILTIN)
        );
        assert_eq!(
            profile_binding_group_from_path("auto-shell-powershell", Some("auto://auto-shell-powershell")),
            Some(VIRTUAL_PROFILE_GROUP_BUILTIN)
        );
        assert_eq!(
            profile_binding_group_from_path("auto-ssh-dev", Some("auto://auto-ssh-dev")),
            Some(VIRTUAL_PROFILE_GROUP_SSHCONFIG)
        );
        // User Profiles with real files stay ungrouped (explicit `group` wins).
        assert_eq!(
            profile_binding_group_from_path("dev", Some("/data/profiles/dev.yaml")),
            None
        );
        // Fallback by id when no path is available.
        assert_eq!(
            profile_binding_group_from_path("git-bash", None),
            Some(VIRTUAL_PROFILE_GROUP_BUILTIN)
        );
        assert_eq!(
            profile_binding_group_from_path("auto-ssh-prod", None),
            Some(VIRTUAL_PROFILE_GROUP_SSHCONFIG)
        );
        assert_eq!(profile_binding_group_from_path("my-profile", None), None);
    }

    #[test]
    fn schema_treats_known_hosts_policy_as_optional() {
        let schema = json_schema();
        let defs = schema["$defs"].as_object().expect("$defs");
        let known_hosts = defs
            .iter()
            .find(|(k, _)| k.as_str() == "KnownHostsConfig")
            .map(|(_, v)| v)
            .expect("KnownHostsConfig definition");
        let required = known_hosts.get("required").and_then(|r| r.as_array());
        assert!(
            required.map(|r| !r.iter().any(|x| x == "policy")).unwrap_or(true),
            "policy must not be required in the generated schema: {known_hosts}"
        );
    }

    #[test]
    fn theme_profile_parses_icons_and_metrics() {
        let value = serde_json::json!({
            "schema_version": 1,
            "id": "my-theme",
            "kind": "theme",
            "name": "My Theme",
            "mode": "dark",
            "tokens": { "bg.card": "#1F1F1F", "accent.primary": "#3794FF" },
            "ansi": { "black": "#000000" },
            "icons": { "shell.ssh": "#2F855A", "icon.foreground": "#FFFFFF" },
            "metrics": {
                "icon.size.nav": 24,
                "icon.size.inline": 16,
                "radius.lg": 12,
                "overlay.dim_alpha": 0.48
            }
        });
        let profile: Profile = serde_json::from_value(value).unwrap();
        assert_eq!(profile.kind, ProfileKind::Theme);
        assert_eq!(profile.mode, Some(ThemeSchemeMode::Dark));
        assert_eq!(profile.tokens["bg.card"], "#1F1F1F");
        assert_eq!(profile.ansi["black"], "#000000");
        assert_eq!(profile.icons["shell.ssh"], "#2F855A");
        assert_eq!(profile.icons["icon.foreground"], "#FFFFFF");
        assert_eq!(profile.metrics["icon.size.nav"], 24.0);
        assert_eq!(profile.metrics["icon.size.inline"], 16.0);
        assert_eq!(profile.metrics["radius.lg"], 12.0);
        assert!((profile.metrics["overlay.dim_alpha"] - 0.48).abs() < 1e-9);
    }

    #[test]
    fn theme_profile_without_icons_or_metrics_still_parses() {
        let value = serde_json::json!({
            "schema_version": 1,
            "id": "minimal-theme",
            "kind": "theme",
            "name": "Minimal Theme",
            "tokens": { "bg.canvas": "#0D0D0D" },
            "ansi": { "black": "#000000" }
        });
        let profile: Profile = serde_json::from_value(value).unwrap();
        assert_eq!(profile.kind, ProfileKind::Theme);
        assert_eq!(profile.tokens["bg.canvas"], "#0D0D0D");
        assert!(profile.icons.is_empty());
        assert!(profile.metrics.is_empty());
    }

    #[test]
    fn schema_includes_theme_icons_and_metrics() {
        let schema = json_schema();
        let props = schema["properties"].as_object().expect("properties");
        assert_eq!(props["icons"]["type"], "object");
        assert_eq!(props["icons"]["additionalProperties"]["type"], "string");
        assert_eq!(props["metrics"]["type"], "object");
        assert_eq!(props["metrics"]["additionalProperties"]["type"], "number");
        let required = schema["required"].as_array().expect("required");
        assert!(!required.iter().any(|x| x == "icons" || x == "metrics"));
    }
}
