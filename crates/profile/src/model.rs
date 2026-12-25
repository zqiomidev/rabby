//! Profile data model derived from docs/04-profile-spec.md.
//!
//! All structs are `Serialize + Deserialize + JsonSchema` so that the single
//! Rust definition drives both runtime parsing and the generated JSON Schema
//! 2020-12 used by Core and the editor.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const SUPPORTED_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ProfileKind {
    Global,
    Terminal,
    Theme,
    Mcp,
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

/// SSH authentication method.
///
/// Canonical serialized names follow docs/04 §6.3: `agent`, `private_key`,
/// `password`, `keyboard-interactive`. Legacy `rename_all = "lowercase"` names
/// (`privatekey`, `keyboardinteractive`) remain accepted as deserialization
/// aliases so existing fixtures keep working; serialization always emits the
/// canonical form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum AuthMethod {
    #[serde(rename = "agent")]
    Agent,
    #[serde(rename = "private_key", alias = "privatekey", alias = "private-key")]
    PrivateKey,
    #[serde(rename = "password")]
    Password,
    #[serde(
        rename = "keyboard-interactive",
        alias = "keyboardinteractive",
        alias = "keyboard_interactive"
    )]
    KeyboardInteractive,
}

/// Schema-only mirror of [`AuthMethod`] that also lists the legacy lowercase
/// aliases accepted by serde, so L2 JSON Schema validation keeps accepting
/// existing fixtures that use `privatekey` / `keyboardinteractive`.
#[derive(JsonSchema)]
#[allow(dead_code)]
#[serde(rename_all = "lowercase")]
enum AuthMethodSchema {
    Agent,
    #[serde(rename = "private_key")]
    PrivateKey,
    #[serde(rename = "privatekey")]
    PrivateKeyLegacy,
    Password,
    #[serde(rename = "keyboard-interactive")]
    KeyboardInteractive,
    #[serde(rename = "keyboardinteractive")]
    KeyboardInteractiveLegacy,
    #[serde(rename = "keyboard_interactive")]
    KeyboardInteractiveUnderscore,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SshAuthConfig {
    #[schemars(with = "AuthMethodSchema")]
    pub method: AuthMethod,
    #[serde(default)]
    pub private_key: Option<String>,
    #[serde(default)]
    pub password_secret: Option<String>,
    /// Passphrase for an encrypted `private_key`, referenced as
    /// `secret://<namespace>/<id>/<field>`; the plaintext passphrase is never
    /// stored in a Profile (docs/04 §6.3). `password_secret` is still accepted
    /// for private-key auth as the legacy generic field.
    #[serde(default)]
    pub passphrase_secret: Option<String>,
}

/// Reference to another SSH Profile used as a ProxyJump bastion (docs/04 §6.3).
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

/// SSH transport keepalive settings (docs/04 §6.3).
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
}

/// Dynamic (`-D`) SOCKS5 forward entry; `bind` is `host:port` on the client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DynamicForwardConfig {
    pub bind: String,
}

/// SSH port forwarding declarations (docs/04 §6.3, docs/07 §6.5).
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
    /// docs/07 §6.4). `insecure` is intentionally not representable.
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
    },
    Ssh {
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
    },
    Telnet {
        host: String,
        #[serde(default)]
        port: Option<u16>,
        #[serde(default)]
        connect_timeout_seconds: Option<u32>,
        #[serde(default)]
        encoding: Option<String>,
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
    #[serde(default = "default_scrollback_lines")]
    pub scrollback_lines: u32,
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
}

fn default_scrollback_lines() -> u32 {
    10_000
}
fn default_encoding() -> String {
    "utf-8".into()
}
fn default_true() -> bool {
    true
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            cwd: None,
            env: BTreeMap::new(),
            scrollback_lines: default_scrollback_lines(),
            encoding: default_encoding(),
            local_echo: false,
            line_ending: LineEnding::Auto,
            cursor_shape: CursorShape::Block,
            cursor_blink: true,
            bracketed_paste: true,
            mouse_reporting: MouseReporting::Auto,
            bell: BellMode::Visual,
            copy_on_select: false,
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

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuickCommand {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    pub command: String,
    #[serde(default)]
    pub parameters: Vec<QuickCommandParam>,
    #[serde(default)]
    pub confirm: bool,
    #[serde(default)]
    pub target: Option<QuickCommandTarget>,
    #[serde(default)]
    pub shortcut: Option<String>,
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

/// Terminal `runtime.logging` overrides (docs/13 §4.2). The type lives in
/// `crates/logging` (`TerminalLoggingConfig`) so the runtime and Profile share
/// one definition; every field is optional and falls back to `global.logging`.
pub type RuntimeLoggingConfig = dotterm_logging::TerminalLoggingConfig;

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

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum McpServerRef {
    Id(String),
    Server(McpServerConfig),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum McpTransport {
    Stdio,
    StreamableHttp,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolPermissions {
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub deny: Vec<String>,
    #[serde(default)]
    pub ask: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpPermissions {
    #[serde(default)]
    pub tools: ToolPermissions,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "transport", rename_all = "kebab-case", deny_unknown_fields)]
pub enum McpServerConfig {
    Stdio {
        id: String,
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
        #[serde(default)]
        enabled: bool,
        #[serde(default)]
        startup_timeout_seconds: Option<u32>,
        #[serde(default)]
        permissions: Option<McpPermissions>,
    },
    StreamableHttp {
        id: String,
        url: String,
        #[serde(default)]
        headers: BTreeMap<String, String>,
        #[serde(default)]
        enabled: bool,
        #[serde(default)]
        startup_timeout_seconds: Option<u32>,
        #[serde(default)]
        permissions: Option<McpPermissions>,
    },
}

impl McpServerConfig {
    pub fn id(&self) -> &str {
        match self {
            Self::Stdio { id, .. } | Self::StreamableHttp { id, .. } => id,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub servers: Vec<McpServerRef>,
}

/// Default `mcp_server.permissions.default` policy (docs/08 §6.1): all read /
/// write tools are allowed unless restricted; secret access is always denied.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum McpPermissionDefault {
    #[default]
    Allow,
    Deny,
}

/// `mcp_server.permissions.tools`: tool allow/deny lists. Entries accept MCP
/// tool names or canonical operation names (docs/08 §5.1); `deny` wins.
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

/// `mcp_server.http`: bind address and bearer auth reference.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpHttpConfig {
    #[serde(default)]
    pub bind: Option<String>,
    #[serde(default)]
    pub auth: Option<McpHttpAuthConfig>,
}

/// Default Streamable HTTP bind address (loopback only, docs/08 §3).
pub const DEFAULT_MCP_HTTP_BIND: &str = "127.0.0.1:8787";

/// `kind: global` `mcp_server` section (docs/04 §5/§12, docs/08 §6.2).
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
}

impl Default for McpServerSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            transports: Vec::new(),
            http: None,
            permissions: None,
        }
    }
}

impl McpServerSettings {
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

/// `global.plugins.entries.<id>`: user enablement + explicit grants for one
/// plugin (docs/04 §5, docs/15 §6.2/§6.4). Default deny: a plugin only gets the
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

/// `kind: global` `plugins` section. Empty by default (all plugins disabled,
/// no grants). Secret/keychain capabilities are rejected by validation and
/// hard-filtered by Core even if a file is hand-edited.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GlobalPluginsConfig {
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
/// the [`Profile`] struct fields (the legacy `kind: mcp` crate constructs
/// `Profile` literals) while remaining part of the model, JSON Schema and
/// validation through this envelope and [`mcp_server_from_value`].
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
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppConfig {
    #[serde(default)]
    pub locale: Option<String>,
    #[serde(default)]
    pub theme: Option<String>,
    /// External editor command template for opening Profile files from the GUI
    /// (`{path}` placeholder; otherwise the path is appended).
    #[serde(default)]
    pub editor: Option<String>,
    #[serde(default)]
    pub font: Option<AppFontConfig>,
    #[serde(default)]
    pub density: Option<String>,
    #[serde(default)]
    pub reduce_motion: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceConfig {
    #[serde(default)]
    pub restore_layout: bool,
    #[serde(default)]
    pub sidebar_width: Option<u32>,
    /// Whether the sidebar starts collapsed/hidden (default true).
    #[serde(default = "default_sidebar_collapsed")]
    pub sidebar_collapsed: bool,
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

fn default_sidebar_collapsed() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StatusBarConfig {
    #[serde(default)]
    pub fields: Vec<String>,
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
}

/// Canonical keymap actions accepted in `keymap.bindings[].action`
/// (docs/04 §5). Kept in sync with the GUI `Shortcut::action_name` mapping.
pub const KEYMAP_ACTIONS: &[&str] = &[
    "profile.open",
    "session.new_local",
    "profile.new",
    "profile.edit",
    "profile.save",
    "profile.save_connect",
    "profile.validate",
    "editor.format",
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
    "view.toggle_sidebar",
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

pub use dotterm_logging::LogLevel;

/// Global `logging` section (docs/13 §4.1, docs/04 §5). Defined in
/// `crates/logging` (`LoggingConfig`): `level`, `terminal_input`, `environment`,
/// `timezone`, `app`, `sessions`, `highlights` (typed rules, docs/13 §5).
pub type GlobalLoggingConfig = dotterm_logging::LoggingConfig;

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
    #[serde(default)]
    pub metadata: BTreeMap<String, serde_json::Value>,

    // kind: global
    #[serde(default)]
    pub app: Option<AppConfig>,
    #[serde(default)]
    pub workspace: Option<WorkspaceConfig>,
    #[serde(default)]
    pub status_bar: Option<StatusBarConfig>,
    #[serde(default)]
    pub keymap: Option<KeymapConfig>,
    #[serde(default)]
    pub logging: Option<GlobalLoggingConfig>,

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
    pub mcp: Option<McpConfig>,
    #[serde(default)]
    pub runtime: Option<RuntimeConfig>,
    #[serde(default)]
    pub secrets: BTreeMap<String, String>,

    // kind: theme
    #[serde(default)]
    pub tokens: BTreeMap<String, String>,
    #[serde(default)]
    pub ansi: BTreeMap<String, String>,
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
    metadata: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    app: Option<AppConfig>,
    #[serde(default)]
    workspace: Option<WorkspaceConfig>,
    #[serde(default)]
    status_bar: Option<StatusBarConfig>,
    #[serde(default)]
    keymap: Option<KeymapConfig>,
    #[serde(default)]
    logging: Option<GlobalLoggingConfig>,
    #[serde(default)]
    mcp_server: Option<McpServerSettings>,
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
    mcp: Option<McpConfig>,
    #[serde(default)]
    runtime: Option<RuntimeConfig>,
    #[serde(default)]
    secrets: BTreeMap<String, String>,
    #[serde(default)]
    tokens: BTreeMap<String, String>,
    #[serde(default)]
    ansi: BTreeMap<String, String>,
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
            metadata: de.metadata,
            app: de.app,
            workspace: de.workspace,
            status_bar: de.status_bar,
            keymap: de.keymap,
            logging: de.logging,
            connection: de.connection,
            terminal: de.terminal,
            appearance: de.appearance,
            quick_commands: de.quick_commands,
            mcp: de.mcp,
            runtime: de.runtime,
            secrets: de.secrets,
            tokens: de.tokens,
            ansi: de.ansi,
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
    fn auth_method_accepts_canonical_and_legacy_names() {
        // Canonical names from docs/04 §6.3.
        assert_eq!(parse_method("agent"), AuthMethod::Agent);
        assert_eq!(parse_method("private_key"), AuthMethod::PrivateKey);
        assert_eq!(parse_method("password"), AuthMethod::Password);
        assert_eq!(parse_method("keyboard-interactive"), AuthMethod::KeyboardInteractive);
        // Legacy `rename_all = "lowercase"` aliases stay accepted.
        assert_eq!(parse_method("privatekey"), AuthMethod::PrivateKey);
        assert_eq!(parse_method("keyboardinteractive"), AuthMethod::KeyboardInteractive);
        assert_eq!(parse_method("keyboard_interactive"), AuthMethod::KeyboardInteractive);
        assert_eq!(parse_method("private-key"), AuthMethod::PrivateKey);
        assert!(serde_json::from_value::<AuthMethod>(serde_json::Value::String("nope".into())).is_err());
    }

    #[test]
    fn auth_method_serializes_canonical_names() {
        let cases = [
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
            serde_json::from_value(serde_json::json!({"method": "privatekey", "private_key": "~/.ssh/id_ed25519"}))
                .unwrap();
        assert_eq!(auth.method, AuthMethod::PrivateKey);
        let out = serde_json::to_value(&auth).unwrap();
        assert_eq!(out["method"], "private_key");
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

        // `insecure` is not a valid policy (docs/04 §6.3).
        assert!(serde_json::from_value::<KnownHostsPolicy>(serde_json::Value::String("insecure".into())).is_err());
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
}
