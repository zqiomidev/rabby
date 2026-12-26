//! Pure logic for the Tabby-style quick-connect flow:
//!
//! - parsing `ssh user@host[:port]` / `user@host` / `[ipv6]:port`,
//!   `telnet user@host[:port]` and `COM3@115200` / `COM3:115200` /
//!   `serial COM3@115200` / `COM3` (addresses without a baud rate prompt the
//!   baud-rate selector later);
//! - generating minimal, comment-friendly user Profile YAML for quick connects
//!   (SSH uses `auth.method: password` + `password_secret:
//!   secret://ssh/<id>/password`) and patching auto-detected serial YAML with
//!   the chosen baud rate while preserving comments;
//! - safe, readable, unique profile id generation;
//! - reading SSH/serial/connection metadata from a Profile document and
//!   deciding when `session.open` failures need the SSH password prompt.
//!
//! No GPUI types live here so every rule is unit-testable.

use std::collections::HashSet;

use dotterm_secrets::SecretRef;

/// Tabby's serial baud-rate list (`tabby-serial/src/api.ts`).
pub const BAUD_RATES: &[u32] = &[
    110, 150, 300, 1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600,
    1500000,
];

/// Default baud rate highlighted in the baud-rate selector.
pub const DEFAULT_BAUD_RATE: u32 = 115200;
pub const DEFAULT_SSH_PORT: u16 = 22;
pub const DEFAULT_TELNET_PORT: u16 = 23;

pub fn default_baud_index() -> usize {
    BAUD_RATES
        .iter()
        .position(|rate| *rate == DEFAULT_BAUD_RATE)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuickKind {
    Ssh,
    Telnet,
    Serial,
}

impl QuickKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ssh => "ssh",
            Self::Telnet => "telnet",
            Self::Serial => "serial",
        }
    }

    pub fn from_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ssh" => Some(Self::Ssh),
            "telnet" => Some(Self::Telnet),
            "serial" => Some(Self::Serial),
            _ => None,
        }
    }
}

/// One parsed quick-connect target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickConnect {
    pub kind: QuickKind,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub device: Option<String>,
    pub baud_rate: Option<u32>,
}

impl QuickConnect {
    pub fn serial(device: impl Into<String>, baud_rate: u32) -> Self {
        Self {
            kind: QuickKind::Serial,
            host: None,
            port: None,
            user: None,
            device: Some(device.into()),
            baud_rate: Some(baud_rate),
        }
    }

    fn effective_user(&self) -> String {
        self.user
            .as_deref()
            .map(str::trim)
            .filter(|user| !user.is_empty())
            .map(str::to_string)
            .unwrap_or_else(default_os_user)
    }

    /// Suggested display name (Tabby-style `user@host[:port]` / `host[:port]` /
    /// device name).
    pub fn display_name(&self) -> String {
        match self.kind {
            QuickKind::Ssh => {
                let host = self.host.as_deref().unwrap_or("").trim();
                let mut out = String::new();
                let user = self.effective_user();
                if !user.is_empty() {
                    out.push_str(&user);
                    out.push('@');
                }
                push_host(&mut out, host);
                let port = self.port.unwrap_or(DEFAULT_SSH_PORT);
                if port != DEFAULT_SSH_PORT {
                    out.push(':');
                    out.push_str(&port.to_string());
                }
                out
            }
            QuickKind::Telnet => {
                let host = self.host.as_deref().unwrap_or("").trim();
                let mut out = String::new();
                push_host(&mut out, host);
                let port = self.port.unwrap_or(DEFAULT_TELNET_PORT);
                if port != DEFAULT_TELNET_PORT {
                    out.push(':');
                    out.push_str(&port.to_string());
                }
                out
            }
            QuickKind::Serial => self.device.clone().unwrap_or_default(),
        }
    }

    /// Base profile id (`ssh-<user>-<host>` / `telnet-<host>` / `serial-<port>`).
    pub fn base_id(&self) -> String {
        let raw = match self.kind {
            QuickKind::Ssh => format!(
                "ssh-{}-{}",
                slug(&self.effective_user()),
                slug(self.host.as_deref().unwrap_or(""))
            ),
            QuickKind::Telnet => format!("telnet-{}", slug(self.host.as_deref().unwrap_or(""))),
            QuickKind::Serial => format!("serial-{}", slug(self.device.as_deref().unwrap_or(""))),
        };
        truncate_id(&raw)
    }
}

fn push_host(out: &mut String, host: &str) {
    if host.contains(':') {
        out.push('[');
        out.push_str(host);
        out.push(']');
    } else {
        out.push_str(host);
    }
}

/// Connection fields extracted from a Profile document (GUI-side metadata).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileConnection {
    pub kind: Option<QuickKind>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub device: Option<String>,
    pub baud_rate: Option<u32>,
    pub name: Option<String>,
    pub auth_method: Option<String>,
    pub password_secret: Option<String>,
}

/// A user Profile that still needs to be created through Core `profile.create`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileDraft {
    /// SSH / Telnet / Serial quick connect.
    Quick(QuickConnect),
    /// Auto-detected serial Profile patched with the chosen baud rate; the id is
    /// materialized into a new writable user Profile.
    SerialFromAuto {
        base_content: String,
        device: String,
        name: String,
        baud_rate: u32,
    },
}

impl ProfileDraft {
    pub fn base_id(&self) -> String {
        match self {
            Self::Quick(quick) => quick.base_id(),
            Self::SerialFromAuto { device, .. } => {
                truncate_id(&format!("serial-{}", slug(device)))
            }
        }
    }

    pub fn yaml_for_id(&self, id: &str) -> String {
        match self {
            Self::Quick(quick) => build_profile_yaml(quick, id),
            Self::SerialFromAuto {
                base_content,
                baud_rate,
                ..
            } => patch_serial_baud_and_id(base_content, id, *baud_rate),
        }
    }
}

/// Decision returned by [`password_prompt_for_error`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordPromptInfo {
    pub secret_ref: String,
    pub user: String,
    pub host: String,
    /// True when the password was already supplied and rejected by the server.
    pub wrong_password: bool,
}

/// Default local username, matching `adapter-ssh`'s fallback (`USER` /
/// `USERNAME`, else `root`).
pub fn default_os_user() -> String {
    for key in ["USER", "USERNAME", "LOGNAME"] {
        if let Ok(value) = std::env::var(key) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    "root".to_string()
}

/// Parse a quick-connect query using the active OS user as the SSH fallback.
#[allow(dead_code)]
pub fn parse_quick_connect(query: &str) -> Option<QuickConnect> {
    parse_quick_connect_with_default_user(query, None, &default_os_user())
}

/// Parse a quick-connect query forcing a specific provider (the selector's
/// `连接到 "<输入>"...` rows carry their own connection kind).
pub fn parse_quick_connect_as(query: &str, kind: QuickKind) -> Option<QuickConnect> {
    parse_quick_connect_with_default_user(query, Some(kind), &default_os_user())
}

/// Deterministic variant used by tests and reusable pure logic.
pub fn parse_quick_connect_with_default_user(
    query: &str,
    forced: Option<QuickKind>,
    default_user: &str,
) -> Option<QuickConnect> {
    let trimmed = query.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("ssh")
        || trimmed.eq_ignore_ascii_case("telnet")
        || trimmed.eq_ignore_ascii_case("serial")
    {
        return None;
    }
    let kind = forced
        .or_else(|| detect_prefix_kind(trimmed))
        .unwrap_or_else(|| default_kind_for(trimmed));
    match kind {
        QuickKind::Ssh => parse_ssh(trimmed, default_user),
        QuickKind::Telnet => parse_telnet(trimmed),
        QuickKind::Serial => parse_serial(trimmed),
    }
}

/// Default provider for a query without an explicit `ssh `/`telnet `/`serial `
/// prefix: serial-looking devices (`COM3`, `/dev/ttyUSB0`) default to serial,
/// everything else (`user@host`, `host:port`, `host`) defaults to SSH.
pub fn default_quick_kind(query: &str) -> QuickKind {
    let trimmed = query.trim();
    detect_prefix_kind(trimmed).unwrap_or_else(|| default_kind_for(trimmed))
}

fn detect_prefix_kind(raw: &str) -> Option<QuickKind> {
    if starts_with_ci(raw, "ssh ") || starts_with_ci(raw, "ssh://") {
        Some(QuickKind::Ssh)
    } else if starts_with_ci(raw, "telnet ") || starts_with_ci(raw, "telnet://") {
        Some(QuickKind::Telnet)
    } else if starts_with_ci(raw, "serial ") || starts_with_ci(raw, "serial://") {
        Some(QuickKind::Serial)
    } else {
        None
    }
}

fn default_kind_for(raw: &str) -> QuickKind {
    if looks_like_serial(raw) {
        QuickKind::Serial
    } else {
        QuickKind::Ssh
    }
}

fn looks_like_serial(raw: &str) -> bool {
    let base = raw
        .split(['@', ':'])
        .next()
        .unwrap_or(raw)
        .trim();
    is_com_port(base) || base.starts_with("/dev/")
}

fn parse_ssh(raw: &str, default_user: &str) -> Option<QuickConnect> {
    let rest = strip_keyword(raw, "ssh").trim();
    if rest.is_empty() {
        return None;
    }
    let (user_part, host_part) = match rest.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, rest),
    };
    let user = match user_part {
        Some(raw_user) => {
            let trimmed = raw_user.trim();
            if trimmed.is_empty() {
                None
            } else {
                validate_user(trimmed)?;
                Some(trimmed.to_string())
            }
        }
        None => None,
    };
    let (host, port) = split_host_port(host_part, DEFAULT_SSH_PORT)?;
    Some(QuickConnect {
        kind: QuickKind::Ssh,
        host: Some(host),
        port: Some(port),
        user: Some(user.unwrap_or_else(|| default_user.to_string())),
        device: None,
        baud_rate: None,
    })
}

fn parse_telnet(raw: &str) -> Option<QuickConnect> {
    let rest = strip_keyword(raw, "telnet").trim();
    if rest.is_empty() {
        return None;
    }
    let (user_part, host_part) = match rest.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, rest),
    };
    let user = match user_part {
        Some(raw_user) => {
            let trimmed = raw_user.trim();
            if trimmed.is_empty() {
                None
            } else {
                validate_user(trimmed)?;
                Some(trimmed.to_string())
            }
        }
        None => None,
    };
    let (host, port) = split_host_port(host_part, DEFAULT_TELNET_PORT)?;
    Some(QuickConnect {
        kind: QuickKind::Telnet,
        host: Some(host),
        port: Some(port),
        user,
        device: None,
        baud_rate: None,
    })
}

fn parse_serial(raw: &str) -> Option<QuickConnect> {
    let rest = strip_keyword(raw, "serial").trim();
    if rest.is_empty() {
        return None;
    }
    let (device_part, baud_part) = if let Some((device, baud)) = rest.rsplit_once('@') {
        (device, Some(baud))
    } else if let Some((device, baud)) = rest.rsplit_once(':') {
        (device, Some(baud))
    } else {
        (rest, None)
    };
    let device = device_part.trim();
    if device.is_empty()
        || device
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let device = if is_com_port(device) {
        device.to_ascii_uppercase()
    } else {
        device.to_string()
    };
    let baud_rate = match baud_part {
        Some(raw_baud) => {
            let raw_baud = raw_baud.trim();
            if raw_baud.is_empty() || !raw_baud.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let rate: u32 = raw_baud.parse().ok()?;
            if rate == 0 {
                return None;
            }
            Some(rate)
        }
        None => None,
    };
    Some(QuickConnect {
        kind: QuickKind::Serial,
        host: None,
        port: None,
        user: None,
        device: Some(device),
        baud_rate,
    })
}

fn is_com_port(value: &str) -> bool {
    let Some(rest) = value.get(..3).filter(|p| p.eq_ignore_ascii_case("com")) else {
        return false;
    };
    let _ = rest;
    let digits = &value[3..];
    !digits.is_empty() && digits.len() <= 6 && digits.chars().all(|c| c.is_ascii_digit())
}

fn validate_user(user: &str) -> Option<()> {
    if user.is_empty() || user.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    Some(())
}

fn validate_host(host: &str) -> Option<()> {
    if host.is_empty()
        || host.starts_with('-')
        || host
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '/')
    {
        return None;
    }
    Some(())
}

fn split_host_port(raw: &str, default_port: u16) -> Option<(String, u16)> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some(after) = raw.strip_prefix('[') {
        let end = after.find(']')?;
        let host = &after[..end];
        let rest = &after[end + 1..];
        validate_host(host)?;
        let port = if rest.is_empty() {
            default_port
        } else if let Some(raw_port) = rest.strip_prefix(':') {
            parse_port(raw_port)?
        } else {
            return None;
        };
        return Some((host.to_string(), port));
    }
    // Unbracketed IPv6 literal without a port (`fe80::1`).
    if raw.matches(':').count() > 1 && raw.parse::<std::net::Ipv6Addr>().is_ok() {
        validate_host(raw)?;
        return Some((raw.to_string(), default_port));
    }
    match raw.rsplit_once(':') {
        Some((host, raw_port)) if !host.contains(':') => {
            validate_host(host)?;
            let port = parse_port(raw_port)?;
            Some((host.to_string(), port))
        }
        Some(_) => None,
        None => {
            validate_host(raw)?;
            Some((raw.to_string(), default_port))
        }
    }
}

fn parse_port(raw: &str) -> Option<u16> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let port: u32 = trimmed.parse().ok()?;
    if (1..=65535).contains(&port) {
        Some(port as u16)
    } else {
        None
    }
}

fn starts_with_ci(raw: &str, prefix: &str) -> bool {
    raw.get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

fn strip_ci<'a>(raw: &'a str, prefix: &str) -> Option<&'a str> {
    raw.get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .map(|_| &raw[prefix.len()..])
}

/// Strip an optional `ssh ` / `ssh://` style prefix for the given keyword.
fn strip_keyword<'a>(raw: &'a str, keyword: &str) -> &'a str {
    let scheme = format!("{keyword}://");
    if let Some(rest) = strip_ci(raw, &scheme) {
        return rest;
    }
    let spaced = format!("{keyword} ");
    if let Some(rest) = strip_ci(raw, &spaced) {
        return rest.trim_start();
    }
    raw
}

/// Convert a profile back into its Tabby-style quick-connect string (used by
/// BACKSPACE on a selected convertible row).
pub fn quick_connect_string(conn: &ProfileConnection) -> Option<String> {
    match conn.kind? {
        QuickKind::Ssh => {
            let host = conn
                .host
                .as_deref()
                .map(str::trim)
                .filter(|host| !host.is_empty())?;
            let mut out = String::new();
            if let Some(user) = conn
                .user
                .as_deref()
                .map(str::trim)
                .filter(|user| !user.is_empty() && *user != "root")
            {
                out.push_str(user);
                out.push('@');
            }
            push_host(&mut out, host);
            let port = conn.port.unwrap_or(DEFAULT_SSH_PORT);
            if port != DEFAULT_SSH_PORT {
                out.push(':');
                out.push_str(&port.to_string());
            }
            Some(out)
        }
        QuickKind::Telnet => {
            let host = conn
                .host
                .as_deref()
                .map(str::trim)
                .filter(|host| !host.is_empty())?;
            let mut out = String::new();
            push_host(&mut out, host);
            let port = conn.port.unwrap_or(DEFAULT_TELNET_PORT);
            if port != DEFAULT_TELNET_PORT {
                out.push(':');
                out.push_str(&port.to_string());
            }
            Some(out)
        }
        QuickKind::Serial => {
            let device = conn
                .device
                .as_deref()
                .map(str::trim)
                .filter(|device| !device.is_empty())?;
            match conn.baud_rate {
                Some(rate) if rate != DEFAULT_BAUD_RATE => Some(format!("{device}@{rate}")),
                _ => Some(device.to_string()),
            }
        }
    }
}

/// Extract connection metadata from a raw Profile YAML document.
pub fn parse_profile_connection(yaml: &str) -> ProfileConnection {
    let Ok(value) = serde_yaml::from_str::<serde_yaml::Value>(yaml) else {
        return ProfileConnection::default();
    };
    let connection = value.get("connection");
    let kind = connection
        .and_then(|c| c.get("type"))
        .and_then(|v| v.as_str())
        .and_then(QuickKind::from_str);
    let host = connection
        .and_then(|c| c.get("host"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let port = connection
        .and_then(|c| c.get("port"))
        .and_then(|v| v.as_u64())
        .and_then(|p| u16::try_from(p).ok());
    let user = connection
        .and_then(|c| c.get("username"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let device = connection
        .and_then(|c| c.get("device"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let baud_rate = connection
        .and_then(|c| c.get("baud_rate"))
        .and_then(|v| v.as_u64())
        .and_then(|b| u32::try_from(b).ok())
        .filter(|b| *b > 0);
    let auth = connection.and_then(|c| c.get("auth"));
    let auth_method = auth
        .and_then(|a| a.get("method"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase());
    let password_secret = auth
        .and_then(|a| a.get("password_secret"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let name = value
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    ProfileConnection {
        kind,
        host,
        port,
        user,
        device,
        baud_rate,
        name,
        auth_method,
        password_secret,
    }
}

/// Build a minimal, valid user Profile document for a quick connect.
pub fn build_profile_yaml(quick: &QuickConnect, id: &str) -> String {
    match quick.kind {
        QuickKind::Ssh => {
            let host = quick.host.as_deref().unwrap_or("");
            let port = quick.port.unwrap_or(DEFAULT_SSH_PORT);
            let user = quick.effective_user();
            let name = quick.display_name();
            let secret = format!("secret://ssh/{id}/password");
            format!(
                "# Dotterm 快速连接配置（SSH）\n\
schema_version: 1\n\
id: {id_yaml}\n\
kind: terminal\n\
name: {name_yaml}\n\
icon: \"ssh\"\n\
connection:\n\
\x20 type: ssh\n\
\x20 host: {host_yaml}\n\
\x20 port: {port}\n\
\x20 username: {user_yaml}\n\
\x20 auth:\n\
\x20   method: password\n\
\x20   password_secret: {secret_yaml}\n\
\x20 known_hosts:\n\
\x20   policy: accept-new\n",
                id_yaml = yaml_quote(id),
                name_yaml = yaml_quote(&name),
                host_yaml = yaml_quote(host),
                user_yaml = yaml_quote(&user),
                secret_yaml = yaml_quote(&secret),
            )
        }
        QuickKind::Telnet => {
            let host = quick.host.as_deref().unwrap_or("");
            let port = quick.port.unwrap_or(DEFAULT_TELNET_PORT);
            let name = quick.display_name();
            format!(
                "# Dotterm 快速连接配置（Telnet）\n\
schema_version: 1\n\
id: {id_yaml}\n\
kind: terminal\n\
name: {name_yaml}\n\
icon: \"telnet\"\n\
connection:\n\
\x20 type: telnet\n\
\x20 host: {host_yaml}\n\
\x20 port: {port}\n",
                id_yaml = yaml_quote(id),
                name_yaml = yaml_quote(&name),
                host_yaml = yaml_quote(host),
            )
        }
        QuickKind::Serial => {
            let device = quick.device.as_deref().unwrap_or("");
            let baud_rate = quick.baud_rate.unwrap_or(DEFAULT_BAUD_RATE);
            let name = quick.display_name();
            format!(
                "# Dotterm 快速连接配置（串口）\n\
schema_version: 1\n\
id: {id_yaml}\n\
kind: terminal\n\
name: {name_yaml}\n\
icon: \"serial\"\n\
connection:\n\
\x20 type: serial\n\
\x20 device: {device_yaml}\n\
\x20 baud_rate: {baud_rate}\n\
\x20 data_bits: 8\n\
\x20 parity: none\n\
\x20 stop_bits: one\n\
\x20 flow_control: none\n\
\x20 encoding: utf-8\n\
\x20 line_ending: crlf\n",
                id_yaml = yaml_quote(id),
                name_yaml = yaml_quote(&name),
                device_yaml = yaml_quote(device),
            )
        }
    }
}

fn yaml_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Replace the root `id:` line and the `baud_rate:` line of a serial Profile
/// YAML, preserving comments and every other field. If `baud_rate` is missing
/// it is inserted under `type: serial`.
pub fn patch_serial_baud_and_id(yaml: &str, new_id: &str, baud_rate: u32) -> String {
    let mut lines: Vec<String> = yaml.lines().map(str::to_string).collect();
    let mut replaced_id = false;
    let mut replaced_baud = false;
    for line in &mut lines {
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            continue;
        }
        let indent_len = line.len() - trimmed.len();
        let indent = &line[..indent_len];
        if indent_len == 0 && has_key(trimmed, "id") && !replaced_id {
            *line = format!("id: {}", yaml_quote(new_id));
            replaced_id = true;
        } else if has_key(trimmed, "baud_rate") && !replaced_baud {
            *line = format!("{}baud_rate: {}", indent, baud_rate);
            replaced_baud = true;
        }
    }
    if !replaced_baud {
        if let Some(pos) = lines
            .iter()
            .position(|line| line.trim_start().starts_with("type: serial"))
        {
            let trimmed = lines[pos].trim_start();
            let indent = &lines[pos][..lines[pos].len() - trimmed.len()];
            lines.insert(pos + 1, format!("{}baud_rate: {}", indent, baud_rate));
        }
    }
    if !replaced_id {
        lines.insert(0, format!("id: {}", yaml_quote(new_id)));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn has_key(trimmed: &str, key: &str) -> bool {
    trimmed
        .strip_prefix(key)
        .is_some_and(|rest| rest.trim_start().starts_with(':'))
}

/// Lowercase ASCII slug used in profile ids.
pub fn slug(raw: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !out.is_empty() && !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "conn".to_string()
    } else {
        out
    }
}

fn truncate_id(raw: &str) -> String {
    let max = 100usize;
    if raw.len() <= max {
        return raw.to_string();
    }
    let mut out = raw[..max].to_string();
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "profile".to_string()
    } else {
        out
    }
}

/// First free id: `base`, `base-2`, `base-3`, ...
pub fn unique_profile_id(base: &str, existing: &HashSet<String>) -> String {
    next_suffixed_id(base, existing, 1)
}

/// Free id starting at `start_suffix` (1 => base, 2 => base-2, ...).
pub fn next_suffixed_id(base: &str, existing: &HashSet<String>, start_suffix: u32) -> String {
    let base = truncate_id(base);
    for suffix in start_suffix.max(1)..10_000 {
        let candidate = if suffix == 1 {
            base.clone()
        } else {
            format!("{base}-{suffix}")
        };
        if !existing.contains(&candidate) {
            return candidate;
        }
    }
    format!("{base}-{}", start_suffix.max(1) + 10_000)
}

/// Whether an existing Profile matches a parsed quick-connect target and can
/// be reused instead of creating a new user Profile.
pub fn matches_quick(conn: &ProfileConnection, quick: &QuickConnect) -> bool {
    if conn.kind != Some(quick.kind) {
        return false;
    }
    match quick.kind {
        QuickKind::Ssh => {
            let conn_host = conn.host.as_deref().unwrap_or("").trim();
            let quick_host = quick.host.as_deref().unwrap_or("").trim();
            if conn_host.is_empty() || !conn_host.eq_ignore_ascii_case(quick_host) {
                return false;
            }
            if conn.port.unwrap_or(DEFAULT_SSH_PORT)
                != quick.port.unwrap_or(DEFAULT_SSH_PORT)
            {
                return false;
            }
            let conn_user = conn
                .user
                .as_deref()
                .map(str::trim)
                .filter(|user| !user.is_empty());
            let quick_user = quick
                .user
                .as_deref()
                .map(str::trim)
                .filter(|user| !user.is_empty());
            conn_user == quick_user
        }
        QuickKind::Telnet => {
            let conn_host = conn.host.as_deref().unwrap_or("").trim();
            let quick_host = quick.host.as_deref().unwrap_or("").trim();
            if conn_host.is_empty() || !conn_host.eq_ignore_ascii_case(quick_host) {
                return false;
            }
            conn.port.unwrap_or(DEFAULT_TELNET_PORT)
                == quick.port.unwrap_or(DEFAULT_TELNET_PORT)
        }
        QuickKind::Serial => {
            let conn_device = conn.device.as_deref().unwrap_or("").trim();
            let quick_device = quick.device.as_deref().unwrap_or("").trim();
            if conn_device.is_empty() || !device_eq(conn_device, quick_device) {
                return false;
            }
            conn.baud_rate == quick.baud_rate
        }
    }
}

fn device_eq(a: &str, b: &str) -> bool {
    if is_com_port(a) && is_com_port(b) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// Find the first `secret://...` URI embedded in an error message.
pub fn extract_secret_ref(message: &str) -> Option<String> {
    let mut search = message;
    while let Some(idx) = search.find("secret://") {
        let candidate_start = &search[idx..];
        let end = candidate_start
            .char_indices()
            .find(|(_, ch)| {
                !(ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '/' | ':'))
            })
            .map(|(i, _)| i)
            .unwrap_or(candidate_start.len());
        let candidate = &candidate_start[..end];
        if SecretRef::parse(candidate).is_ok() {
            return Some(candidate.to_string());
        }
        search = &candidate_start["secret://".len()..];
    }
    None
}

/// Decide whether a failed `session.open` should open the SSH password prompt.
///
/// - `ssh_secret_error`: the Core error carries the missing `secret://` ref;
///   only prompt when it matches this profile's `password_secret` (or is a
///   password field for a password / keyboard-interactive profile when the
///   message is not about a jump host).
/// - `ssh_auth_failed`: the server rejected an already-supplied password; only
///   prompt again for password-based auth with a configured `password_secret`.
pub fn password_prompt_for_error(
    conn: &ProfileConnection,
    default_user: &str,
    code: &str,
    message: &str,
) -> Option<PasswordPromptInfo> {
    if conn.kind != Some(QuickKind::Ssh) {
        return None;
    }
    let method = conn.auth_method.as_deref().unwrap_or("");
    let expected = conn.password_secret.clone()?;
    let user = conn
        .user
        .clone()
        .filter(|user| !user.trim().is_empty())
        .unwrap_or_else(|| default_user.to_string());
    let host = conn.host.clone()?;
    match code {
        "ssh_secret_error" => {
            if method != "password" && method != "keyboard-interactive" {
                return None;
            }
            let referenced = extract_secret_ref(message)?;
            if message.contains("jump host") && referenced != expected {
                return None;
            }
            let referenced_is_password = SecretRef::parse(&referenced)
                .ok()
                .is_some_and(|reference| reference.field == "password");
            let matches_expected = referenced == expected;
            if !matches_expected && !referenced_is_password {
                return None;
            }
            Some(PasswordPromptInfo {
                secret_ref: if matches_expected { expected } else { referenced },
                user,
                host,
                wrong_password: false,
            })
        }
        "ssh_auth_failed" => {
            if method != "password" && method != "keyboard-interactive" {
                return None;
            }
            if !message.contains("(password)") && !message.contains("(keyboard-interactive)") {
                return None;
            }
            Some(PasswordPromptInfo {
                secret_ref: expected,
                user,
                host,
                wrong_password: true,
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotterm_profile::{validate_text, Format, SemanticContext};

    fn parse(query: &str) -> Option<QuickConnect> {
        parse_quick_connect_with_default_user(query, None, "dev")
    }

    fn parse_kind(query: &str, kind: QuickKind) -> Option<QuickConnect> {
        parse_quick_connect_with_default_user(query, Some(kind), "dev")
    }

    fn assert_valid(profile_id: &str, yaml: &str) {
        assert!(
            crate::profile_templates::validate_profile_id(profile_id),
            "invalid id {profile_id}"
        );
        let report = validate_text(
            yaml,
            Format::Yaml,
            &format!("{profile_id}.yaml"),
            &SemanticContext::default(),
        );
        let errors: Vec<_> = report
            .diagnostics
            .iter()
            .filter(|d| d.severity == "error")
            .collect();
        assert!(errors.is_empty(), "YAML diagnostics: {errors:?}\n{yaml}");
        assert!(report.profile.is_some(), "profile failed to parse:\n{yaml}");
    }

    #[test]
    fn parses_ssh_queries_and_ipv6() {
        let q = parse("ssh deploy@example.com:2222").unwrap();
        assert_eq!(q.kind, QuickKind::Ssh);
        assert_eq!(q.host.as_deref(), Some("example.com"));
        assert_eq!(q.port, Some(2222));
        assert_eq!(q.user.as_deref(), Some("deploy"));
        assert_eq!(q.display_name(), "deploy@example.com:2222");
        assert_eq!(q.base_id(), "ssh-deploy-example-com");

        let bare = parse("deploy@example.com").unwrap();
        assert_eq!(bare.port, Some(22));
        assert_eq!(bare.user.as_deref(), Some("deploy"));
        assert_eq!(bare.display_name(), "deploy@example.com");

        // No user falls back to the local OS user (`root` when unknown).
        let no_user = parse("example.com").unwrap();
        assert_eq!(no_user.kind, QuickKind::Ssh);
        assert_eq!(no_user.user.as_deref(), Some("dev"));
        assert_eq!(no_user.port, Some(22));

        let ipv6 = parse("[2001:db8::1]:2200").unwrap();
        assert_eq!(ipv6.host.as_deref(), Some("2001:db8::1"));
        assert_eq!(ipv6.port, Some(2200));
        assert_eq!(ipv6.display_name(), "dev@[2001:db8::1]:2200");

        let ipv6_no_port = parse("[::1]").unwrap();
        assert_eq!(ipv6_no_port.host.as_deref(), Some("::1"));
        assert_eq!(ipv6_no_port.port, Some(22));

        let raw_ipv6 = parse("fe80::1").unwrap();
        assert_eq!(raw_ipv6.host.as_deref(), Some("fe80::1"));
        assert_eq!(raw_ipv6.port, Some(22));

        for bad in [
            "",
            "ssh ",
            "ssh user@",
            "user@host:0",
            "host:abc",
            "host:99999",
            "host:",
            "[::1]x",
            "-badhost",
            "a b",
            "[::1]:",
        ] {
            assert!(parse(bad).is_none(), "expected invalid: {bad:?}");
        }
        // Forced provider ignores a foreign prefix and rejects mismatched syntax.
        assert!(parse_kind("ssh a@b:22", QuickKind::Ssh).is_some());
        assert!(parse_kind("serial COM3@9600", QuickKind::Ssh).is_none());
    }

    #[test]
    fn parses_telnet_and_serial_queries() {
        let telnet = parse("telnet admin@switch.local:2323").unwrap();
        assert_eq!(telnet.kind, QuickKind::Telnet);
        assert_eq!(telnet.host.as_deref(), Some("switch.local"));
        assert_eq!(telnet.port, Some(2323));
        assert_eq!(telnet.display_name(), "switch.local:2323");
        assert_eq!(telnet.base_id(), "telnet-switch-local");
        let telnet_default = parse("telnet 127.0.0.1").unwrap();
        assert_eq!(telnet_default.port, Some(23));
        assert_eq!(telnet_default.display_name(), "127.0.0.1");
        assert!(parse("telnet").is_none());

        let serial = parse("COM3@115200").unwrap();
        assert_eq!(serial.kind, QuickKind::Serial);
        assert_eq!(serial.device.as_deref(), Some("COM3"));
        assert_eq!(serial.baud_rate, Some(115_200));
        assert_eq!(serial.base_id(), "serial-com3");

        let colon = parse("com3:9600").unwrap();
        assert_eq!(colon.device.as_deref(), Some("COM3"));
        assert_eq!(colon.baud_rate, Some(9600));

        let prefixed = parse("serial COM3@9600").unwrap();
        assert_eq!(prefixed.device.as_deref(), Some("COM3"));
        assert_eq!(prefixed.baud_rate, Some(9600));

        let bare = parse("COM3").unwrap();
        assert_eq!(bare.kind, QuickKind::Serial);
        assert_eq!(bare.device.as_deref(), Some("COM3"));
        assert_eq!(bare.baud_rate, None);
        assert_eq!(bare.display_name(), "COM3");

        let unix = parse("/dev/ttyUSB0@9600").unwrap();
        assert_eq!(unix.kind, QuickKind::Serial);
        assert_eq!(unix.device.as_deref(), Some("/dev/ttyUSB0"));
        assert_eq!(unix.baud_rate, Some(9600));
        assert_eq!(unix.base_id(), "serial-dev-ttyusb0");

        for bad in ["COM3@", "COM3@abc", "COM3:0", "serial ", "COM3 9600"] {
            assert!(parse(bad).is_none(), "expected invalid serial: {bad:?}");
        }
        assert_eq!(default_quick_kind("COM4"), QuickKind::Serial);
        assert_eq!(default_quick_kind("user@host"), QuickKind::Ssh);
        assert_eq!(default_quick_kind("telnet host"), QuickKind::Telnet);
        assert_eq!(
            parse_quick_connect_as("COM3", QuickKind::Serial)
                .unwrap()
                .baud_rate,
            None
        );
    }

    #[test]
    fn builds_valid_profile_yaml_for_every_kind() {
        let ssh = parse("ssh deploy@example.com:2222").unwrap();
        let ssh_yaml = build_profile_yaml(&ssh, "ssh-deploy-example-com");
        assert_valid("ssh-deploy-example-com", &ssh_yaml);
        assert!(ssh_yaml.contains("method: password"));
        assert!(ssh_yaml.contains("secret://ssh/ssh-deploy-example-com/password"));
        assert!(ssh_yaml.contains("host: \"example.com\""));
        assert!(ssh_yaml.contains("port: 2222"));
        assert!(ssh_yaml.contains("username: \"deploy\""));

        let telnet = parse("telnet switch.local:2323").unwrap();
        let telnet_yaml = build_profile_yaml(&telnet, "telnet-switch-local");
        assert_valid("telnet-switch-local", &telnet_yaml);
        assert!(telnet_yaml.contains("type: telnet"));
        assert!(telnet_yaml.contains("host: \"switch.local\""));
        assert!(telnet_yaml.contains("port: 2323"));

        let serial = parse("COM3@9600").unwrap();
        let serial_yaml = build_profile_yaml(&serial, "serial-com3");
        assert_valid("serial-com3", &serial_yaml);
        assert!(serial_yaml.contains("type: serial"));
        assert!(serial_yaml.contains("device: \"COM3\""));
        assert!(serial_yaml.contains("baud_rate: 9600"));

        // Parsing the generated YAML round-trips connection metadata.
        let conn = parse_profile_connection(&ssh_yaml);
        assert_eq!(conn.kind, Some(QuickKind::Ssh));
        assert_eq!(conn.host.as_deref(), Some("example.com"));
        assert_eq!(conn.port, Some(2222));
        assert_eq!(conn.user.as_deref(), Some("deploy"));
        assert_eq!(conn.auth_method.as_deref(), Some("password"));
        assert_eq!(
            conn.password_secret.as_deref(),
            Some("secret://ssh/ssh-deploy-example-com/password")
        );
    }

    #[test]
    fn patches_auto_serial_yaml_preserving_comments() {
        let auto = "# auto header comment\nschema_version: 1\nid: auto-serial-com3\nkind: terminal\nname: USB-SERIAL CH340 (COM3)\nicon: \"serial\"\nconnection:\n  type: serial\n  device: COM3\n  baud_rate: 115200\n  data_bits: 8\n# keep this comment\nterminal:\n  encoding: utf-8\n";
        let patched = patch_serial_baud_and_id(auto, "serial-com3", 9600);
        assert!(patched.contains("# auto header comment"));
        assert!(patched.contains("# keep this comment"));
        assert!(patched.contains("id: \"serial-com3\""));
        assert!(patched.contains("  baud_rate: 9600"));
        assert!(patched.contains("  device: COM3"));
        assert!(!patched.contains("baud_rate: 115200"));
        assert_valid("serial-com3", &patched);
        let conn = parse_profile_connection(&patched);
        assert_eq!(conn.device.as_deref(), Some("COM3"));
        assert_eq!(conn.baud_rate, Some(9600));

        let no_baud =
            "schema_version: 1\nid: auto-serial-com4\nkind: terminal\nconnection:\n  type: serial\n  device: COM4\n";
        let inserted = patch_serial_baud_and_id(no_baud, "serial-com4", 57600);
        assert!(inserted.contains("  baud_rate: 57600"));
        assert_valid("serial-com4", &inserted);

        let draft = ProfileDraft::SerialFromAuto {
            base_content: auto.to_string(),
            device: "COM3".to_string(),
            name: "USB-SERIAL CH340 (COM3)".to_string(),
            baud_rate: 9600,
        };
        assert_eq!(draft.base_id(), "serial-com3");
        let yaml = draft.yaml_for_id("serial-com3-2");
        assert!(yaml.contains("id: \"serial-com3-2\""));
        assert_valid("serial-com3-2", &yaml);
    }

    #[test]
    fn generates_safe_unique_ids() {
        assert_eq!(slug("Dev@Example.COM"), "dev-example-com");
        assert_eq!(slug("100%"), "100");
        assert_eq!(slug("中文"), "conn");
        assert_eq!(parse("ssh a@b.c").unwrap().base_id(), "ssh-a-b-c");
        let base = parse("ssh b.c").unwrap().base_id();
        assert_eq!(base, "ssh-dev-b-c");
        let mut existing = HashSet::new();
        existing.insert(base.clone());
        existing.insert(format!("{base}-2"));
        assert_eq!(unique_profile_id(&base, &existing), format!("{base}-3"));
        assert_eq!(next_suffixed_id(&base, &existing, 3), format!("{base}-3"));
        // Long hosts are truncated to stay within Core's 128-char id limit.
        let long_host = format!("{}.example.com", "a".repeat(180));
        let long = parse(&format!("user@{long_host}")).unwrap();
        let id = long.base_id();
        assert!(id.len() <= 100, "{}", id.len());
        assert_valid(&id, &build_profile_yaml(&long, &id));
    }

    #[test]
    fn round_trips_connections_to_quick_strings() {
        let conn = parse_profile_connection(
            "connection:\n  type: ssh\n  host: example.com\n  port: 2222\n  username: dev\n",
        );
        assert_eq!(quick_connect_string(&conn).as_deref(), Some("dev@example.com:2222"));
        let root = parse_profile_connection(
            "connection:\n  type: ssh\n  host: example.com\n  username: root\n",
        );
        assert_eq!(quick_connect_string(&root).as_deref(), Some("example.com"));
        let ipv6 = parse_profile_connection(
            "connection:\n  type: ssh\n  host: \"2001:db8::1\"\n  port: 2200\n  username: root\n",
        );
        assert_eq!(quick_connect_string(&ipv6).as_deref(), Some("[2001:db8::1]:2200"));
        let telnet = parse_profile_connection(
            "connection:\n  type: telnet\n  host: switch.local\n  port: 23\n",
        );
        assert_eq!(quick_connect_string(&telnet).as_deref(), Some("switch.local"));
        let serial_default = parse_profile_connection(
            "connection:\n  type: serial\n  device: COM3\n  baud_rate: 115200\n",
        );
        assert_eq!(quick_connect_string(&serial_default).as_deref(), Some("COM3"));
        let serial_custom = parse_profile_connection(
            "connection:\n  type: serial\n  device: COM3\n  baud_rate: 9600\n",
        );
        assert_eq!(quick_connect_string(&serial_custom).as_deref(), Some("COM3@9600"));
        let local = parse_profile_connection("connection:\n  type: local\n");
        assert_eq!(quick_connect_string(&local), None);
    }

    #[test]
    fn matches_existing_profiles_for_reuse() {
        let ssh = parse("ssh dev@example.com:2222").unwrap();
        let conn = parse_profile_connection(
            "connection:\n  type: ssh\n  host: EXAMPLE.com\n  port: 2222\n  username: dev\n",
        );
        assert!(matches_quick(&conn, &ssh));
        let other_user = parse_profile_connection(
            "connection:\n  type: ssh\n  host: example.com\n  port: 2222\n  username: root\n",
        );
        assert!(!matches_quick(&other_user, &ssh));
        let other_port = parse("dev@example.com").unwrap();
        assert!(!matches_quick(&conn, &other_port));

        let serial = parse("COM3@9600").unwrap();
        let serial_conn = parse_profile_connection(
            "connection:\n  type: serial\n  device: com3\n  baud_rate: 9600\n",
        );
        assert!(matches_quick(&serial_conn, &serial));
        let other_baud = parse("COM3@115200").unwrap();
        assert!(!matches_quick(&serial_conn, &other_baud));

        let telnet = parse("telnet host:23").unwrap();
        let telnet_conn =
            parse_profile_connection("connection:\n  type: telnet\n  host: host\n");
        assert!(matches_quick(&telnet_conn, &telnet));
    }

    #[test]
    fn password_prompt_decisions_and_secret_ref_extraction() {
        let conn = parse_profile_connection(
            "connection:\n  type: ssh\n  host: example.com\n  username: dev\n  auth:\n    method: password\n    password_secret: secret://ssh/dev-example/password\n",
        );
        let missing = "cannot resolve SSH secret 'secret://ssh/dev-example/password': secret 'secret://ssh/dev-example/password' not found in OS keychain";
        let info = password_prompt_for_error(&conn, "fallback", "ssh_secret_error", missing)
            .expect("missing password prompts");
        assert_eq!(info.secret_ref, "secret://ssh/dev-example/password");
        assert_eq!(info.user, "dev");
        assert_eq!(info.host, "example.com");
        assert!(!info.wrong_password);

        let wrong = "SSH authentication failed for dev@example.com:22 (password): server rejected the credentials";
        let info = password_prompt_for_error(&conn, "fallback", "ssh_auth_failed", wrong)
            .expect("wrong password re-prompts");
        assert!(info.wrong_password);

        // Jump-host secret errors do not prompt for the target profile's password.
        let jump = "cannot resolve SSH secret 'secret://ssh/bastion/password (jump host 'bastion')': not found";
        assert!(password_prompt_for_error(&conn, "fallback", "ssh_secret_error", jump).is_none());

        // Agent / private-key auth never prompts for an SSH password.
        let agent = parse_profile_connection(
            "connection:\n  type: ssh\n  host: example.com\n  auth:\n    method: agent\n",
        );
        assert!(password_prompt_for_error(&agent, "fallback", "ssh_secret_error", missing).is_none());
        assert!(password_prompt_for_error(&agent, "fallback", "ssh_auth_failed", wrong).is_none());
        let key = parse_profile_connection(
            "connection:\n  type: ssh\n  host: example.com\n  auth:\n    method: private_key\n    passphrase_secret: secret://ssh/key/passphrase\n",
        );
        assert!(password_prompt_for_error(&key, "fallback", "ssh_secret_error", missing).is_none());

        // Other error codes and non-SSH connections never prompt.
        assert!(
            password_prompt_for_error(&conn, "fallback", "ssh_connect_failed", "refused").is_none()
        );
        let serial = parse_profile_connection(
            "connection:\n  type: serial\n  device: COM3\n  baud_rate: 115200\n",
        );
        assert!(
            password_prompt_for_error(&serial, "fallback", "ssh_secret_error", missing).is_none()
        );

        assert_eq!(
            extract_secret_ref("prefix 'secret://ssh/a/b' suffix").as_deref(),
            Some("secret://ssh/a/b")
        );
        assert_eq!(extract_secret_ref("no secret here"), None);
    }
}
