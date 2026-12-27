//! Connection kinds, origins, grouped list building and id generation for the
//! "配置和连接" management page.

use std::collections::{BTreeMap, HashMap, HashSet};

use dotterm_protocol::ProfileSummary;

use crate::profile_parse::{is_terminal_kind, ProfileMeta};
use crate::profile_templates::validate_profile_id;

pub const MAX_PROFILE_ID_LEN: usize = 128;

/// Serial baud rates offered by the serial form autocomplete (Tabby parity).
pub const SERIAL_BAUD_RATES: &[u32] = &[
    110, 150, 300, 1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600,
    1500000,
];

/// Built-in semantic icon names accepted by Core (`docs/03` §4, `docs/07`).
pub const SEMANTIC_ICONS: &[&str] = &[
    "terminal", "local", "ssh", "serial", "telnet", "wsl", "ubuntu", "debian", "git-bash",
    "bash", "cmd", "powershell", "pwsh", "server",
];

pub const LOCAL_SHELL_PRESETS: &[&str] =
    &["auto", "powershell", "pwsh", "cmd", "git-bash", "bash", "zsh", "fish"];
pub const WSL_SHELL_PRESETS: &[&str] = &["auto", "bash", "zsh", "fish"];
pub const AUTH_METHODS: &[&str] = &["agent", "private_key", "password", "keyboard-interactive"];
pub const KNOWN_HOSTS_POLICIES: &[&str] = &["accept-new", "strict", "ask"];
pub const PARITIES: &[&str] = &["none", "odd", "even"];
pub const STOP_BITS: &[&str] = &["one", "two"];
pub const FLOW_CONTROLS: &[&str] = &["none", "software", "hardware"];
pub const LINE_ENDINGS: &[&str] = &["auto", "lf", "crlf", "cr"];

/// Static built-in terminal Profile ids (`profile-store` `BUILTIN_PROFILES`).
/// Only used as a fallback before `ProfileDocument.path` arrives; a user
/// override of a built-in id has a real file path and is therefore editable.
pub const BUILTIN_TERMINAL_IDS: &[&str] = &["local-default", "windows-pwsh", "git-bash", "local-bash"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnectionKind {
    Local,
    Ssh,
    Wsl,
    Serial,
    Telnet,
}

impl ConnectionKind {
    pub const ALL: [ConnectionKind; 5] = [
        ConnectionKind::Local,
        ConnectionKind::Ssh,
        ConnectionKind::Serial,
        ConnectionKind::Telnet,
        ConnectionKind::Wsl,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Ssh => "ssh",
            Self::Wsl => "wsl",
            Self::Serial => "serial",
            Self::Telnet => "telnet",
        }
    }

    /// Accepts both connection types and legacy terminal kinds
    /// (`powershell` / `pwsh` are local shells).
    pub fn from_connection_type(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "local" | "powershell" | "pwsh" => Some(Self::Local),
            "ssh" => Some(Self::Ssh),
            "wsl" => Some(Self::Wsl),
            "serial" => Some(Self::Serial),
            "telnet" => Some(Self::Telnet),
            _ => None,
        }
    }

    /// Lowercase id prefix used when creating a new config.
    pub fn id_prefix(self) -> &'static str {
        self.as_str()
    }

    /// Default semantic icon used for the preview/labels when `icon:` is empty.
    pub fn default_icon(self) -> &'static str {
        match self {
            Self::Local => "terminal",
            Self::Ssh => "ssh",
            Self::Wsl => "wsl",
            Self::Serial => "serial",
            Self::Telnet => "telnet",
        }
    }

    /// Extra filter keywords (English + Chinese) for the search box.
    pub fn filter_keywords(self) -> &'static [&'static str] {
        match self {
            Self::Local => &["local", "shell", "本地"],
            Self::Ssh => &["ssh"],
            Self::Wsl => &["wsl"],
            Self::Serial => &["serial", "串口"],
            Self::Telnet => &["telnet"],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionOrigin {
    User,
    AutoShell,
    AutoSsh,
    AutoWsl,
    AutoSerial,
    AutoOther,
    Builtin,
}

impl ConnectionOrigin {
    pub fn is_read_only(self) -> bool {
        !matches!(self, Self::User)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ConnectionGroupKind {
    User,
    Pc,
    SshConfig,
    Wsl,
    Serial,
    Autodetect,
    Builtin,
}

/// One row in the "配置和连接" list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionItem {
    pub id: String,
    pub name: String,
    pub kind: Option<ConnectionKind>,
    pub description: String,
    pub origin: ConnectionOrigin,
    pub group: ConnectionGroupKind,
    /// First tag of a user Profile (used as the group folder title).
    pub tag: Option<String>,
    pub favorite: bool,
    pub icon: Option<String>,
    pub icon_color: Option<String>,
    pub diagnostic_errors: usize,
    pub diagnostic_warnings: usize,
}

impl ConnectionItem {
    pub fn is_read_only(&self) -> bool {
        self.origin.is_read_only()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionGroup {
    pub kind: ConnectionGroupKind,
    /// User tag group name (`None` for the ungrouped folder / fixed groups).
    pub tag: Option<String>,
    pub items: Vec<ConnectionItem>,
}

/// Infer the read-only/user origin of a Profile from `ProfileSummary.auto`
/// and the raw document path (`builtin://…`, `auto://…`, or a user file).
pub fn profile_origin(id: &str, auto: bool, path: Option<&str>) -> ConnectionOrigin {
    if let Some(path) = path.map(str::trim).filter(|p| !p.is_empty()) {
        if let Some(rest) = path.strip_prefix("auto://") {
            return auto_origin_from_id(rest);
        }
        if path.starts_with("builtin://") {
            return ConnectionOrigin::Builtin;
        }
        return ConnectionOrigin::User;
    }
    if auto || id.starts_with("auto-") {
        return auto_origin_from_id(id);
    }
    if BUILTIN_TERMINAL_IDS.contains(&id) {
        ConnectionOrigin::Builtin
    } else {
        ConnectionOrigin::User
    }
}

fn auto_origin_from_id(id: &str) -> ConnectionOrigin {
    if id.starts_with("auto-shell-") {
        ConnectionOrigin::AutoShell
    } else if id.starts_with("auto-ssh-") {
        ConnectionOrigin::AutoSsh
    } else if id.starts_with("auto-wsl-") {
        ConnectionOrigin::AutoWsl
    } else if id.starts_with("auto-serial-") {
        ConnectionOrigin::AutoSerial
    } else {
        ConnectionOrigin::AutoOther
    }
}

/// Infer connection kind from GUI-parsed Profile metadata.
pub fn connection_kind_from_meta(meta: Option<&ProfileMeta>) -> Option<ConnectionKind> {
    meta.and_then(|m| m.connection_type.as_deref())
        .and_then(ConnectionKind::from_connection_type)
}

/// Row description shown next to the config name (Tabby `getDescription`):
/// `user@host:port`, `COM3`, shell executable, distro, …
pub fn describe_connection(
    meta: Option<&ProfileMeta>,
    kind: Option<ConnectionKind>,
    id: &str,
) -> String {
    let Some(meta) = meta else {
        return String::new();
    };
    let kind = kind.or_else(|| connection_kind_from_meta(Some(meta)));
    match kind {
        Some(ConnectionKind::Ssh) => {
            let host = meta
                .host
                .as_deref()
                .map(str::trim)
                .filter(|h| !h.is_empty())
                .unwrap_or(id);
            let user = meta
                .username
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty());
            let port = meta.port.filter(|p| *p != 22);
            let mut out = String::new();
            if let Some(user) = user {
                out.push_str(user);
                out.push('@');
            }
            out.push_str(host);
            if let Some(port) = port {
                out.push(':');
                out.push_str(&port.to_string());
            }
            out
        }
        Some(ConnectionKind::Telnet) => {
            let host = meta
                .host
                .as_deref()
                .map(str::trim)
                .filter(|h| !h.is_empty())
                .unwrap_or(id);
            match meta.port.filter(|p| *p != 23) {
                Some(port) => format!("{host}:{port}"),
                None => host.to_string(),
            }
        }
        Some(ConnectionKind::Serial) => meta
            .device
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .map(str::to_string)
            .unwrap_or_default(),
        Some(ConnectionKind::Wsl) => meta
            .distro
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| "wsl.exe".to_string()),
        Some(ConnectionKind::Local) => {
            if let Some(program) = meta
                .shell_program
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())
            {
                return program.to_string();
            }
            match meta.shell.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some("auto") | None => String::new(),
                Some("powershell") => "powershell.exe".to_string(),
                Some("cmd") => "cmd.exe".to_string(),
                Some("git-bash") => "bash.exe".to_string(),
                Some("pwsh") => "pwsh".to_string(),
                Some(other) => other.to_string(),
            }
        }
        None => meta
            .host
            .clone()
            .or_else(|| meta.device.clone())
            .or_else(|| meta.distro.clone())
            .unwrap_or_default(),
    }
}

/// Build the grouped, filtered list for the "配置和连接" page.
pub fn build_connection_groups(
    summaries: &[ProfileSummary],
    meta: &HashMap<String, ProfileMeta>,
    filter: &str,
) -> Vec<ConnectionGroup> {
    let query = filter.trim().to_ascii_lowercase();
    let mut buckets: BTreeMap<(u8, ConnectionGroupKind, Option<String>), Vec<ConnectionItem>> =
        BTreeMap::new();

    for summary in summaries {
        if !is_terminal_kind(&summary.kind) {
            continue;
        }
        let meta = meta.get(&summary.id);
        let kind = connection_kind_from_meta(meta);
        let origin = profile_origin(
            &summary.id,
            summary.auto,
            meta.and_then(|m| m.path.as_deref()),
        );
        let description = describe_connection(meta, kind, &summary.id);
        let group = match origin {
            ConnectionOrigin::User => ConnectionGroupKind::User,
            ConnectionOrigin::AutoShell => ConnectionGroupKind::Pc,
            ConnectionOrigin::AutoSsh => ConnectionGroupKind::SshConfig,
            ConnectionOrigin::AutoWsl => ConnectionGroupKind::Wsl,
            ConnectionOrigin::AutoSerial => ConnectionGroupKind::Serial,
            ConnectionOrigin::AutoOther => ConnectionGroupKind::Autodetect,
            ConnectionOrigin::Builtin => ConnectionGroupKind::Builtin,
        };
        let tag = if origin == ConnectionOrigin::User {
            meta.and_then(|m| m.tags.first())
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
        } else {
            None
        };
        let item = ConnectionItem {
            id: summary.id.clone(),
            name: summary.name.clone(),
            kind,
            description,
            origin,
            group,
            tag: tag.clone(),
            favorite: summary.favorite,
            icon: meta.and_then(|m| m.icon.clone()),
            icon_color: meta.and_then(|m| m.icon_color.clone()),
            diagnostic_errors: summary.diagnostic_error_count,
            diagnostic_warnings: summary.diagnostic_warning_count,
        };
        if !matches_connection_filter(&item, &query) {
            continue;
        }
        // User groups sort first: ungrouped, then tag groups alphabetically;
        // auto-detected groups follow; built-ins come last.
        let order = match group {
            ConnectionGroupKind::User if tag.is_none() => 0,
            ConnectionGroupKind::User => 1,
            ConnectionGroupKind::Pc => 2,
            ConnectionGroupKind::SshConfig => 3,
            ConnectionGroupKind::Wsl => 4,
            ConnectionGroupKind::Serial => 5,
            ConnectionGroupKind::Autodetect => 6,
            ConnectionGroupKind::Builtin => 7,
        };
        buckets
            .entry((order, group, tag))
            .or_default()
            .push(item);
    }

    buckets
        .into_iter()
        .map(|((_, kind, tag), mut items)| {
            items.sort_by(|a, b| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
                    .then_with(|| a.id.cmp(&b.id))
            });
            ConnectionGroup { kind, tag, items }
        })
        .collect()
}

fn matches_connection_filter(item: &ConnectionItem, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let mut haystack = format!("{} {} {}", item.name, item.description, item.id).to_ascii_lowercase();
    if let Some(kind) = item.kind {
        haystack.push(' ');
        haystack.push_str(kind.as_str());
        for keyword in kind.filter_keywords() {
            haystack.push(' ');
            haystack.push_str(keyword);
        }
    }
    haystack.push(' ');
    haystack.push_str(match item.origin {
        ConnectionOrigin::User => "user custom 自定义",
        ConnectionOrigin::AutoShell => "auto pc shell 自动",
        ConnectionOrigin::AutoSsh => "auto ssh-config 自动",
        ConnectionOrigin::AutoWsl => "auto wsl 自动",
        ConnectionOrigin::AutoSerial => "auto serial 串口 自动",
        ConnectionOrigin::AutoOther => "auto 自动",
        ConnectionOrigin::Builtin => "builtin 内置",
    });
    haystack.contains(query)
}

// ---------------------------------------------------------------------------
// IDs
// ---------------------------------------------------------------------------

pub fn validate_profile_id_full(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_PROFILE_ID_LEN && validate_profile_id(id)
}

/// Lowercase ASCII slug (`COM3` → `com3`, `Dev Server` → `dev-server`).
pub fn id_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut pending_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_dash && !out.is_empty() {
                out.push('-');
            }
            pending_dash = false;
            out.push(ch.to_ascii_lowercase());
        } else {
            pending_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

fn unique_id_with_suffix(base: &str, existing: &HashSet<String>) -> String {
    let base = if base.is_empty() { "config".to_string() } else { base.to_string() };
    if !existing.contains(&base) {
        return base;
    }
    let mut n = 2u32;
    loop {
        let suffix = format!("-{n}");
        let keep = MAX_PROFILE_ID_LEN.saturating_sub(suffix.len());
        let trimmed: String = base.chars().take(keep).collect();
        let candidate = format!("{trimmed}{suffix}");
        if !existing.contains(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Suggest a safe unique id such as `ssh-dev-server` / `serial-com3`.
pub fn suggest_connection_id(
    kind: ConnectionKind,
    name: &str,
    endpoint: &str,
    existing: &HashSet<String>,
) -> String {
    let name_trim = name.trim();
    let endpoint_trim = endpoint.trim();
    let generic = matches!(
        name_trim.to_ascii_lowercase().as_str(),
        "" | "ssh" | "serial" | "wsl" | "telnet" | "new profile" | "local"
    );
    let hint = if !generic { name_trim } else { endpoint_trim };
    let mut slug = id_slug(hint);
    if slug.is_empty() && !endpoint_trim.is_empty() {
        slug = id_slug(endpoint_trim);
    }
    let prefix = kind.id_prefix();
    let base = if slug.is_empty() {
        prefix.to_string()
    } else if slug.starts_with(&format!("{prefix}-")) {
        slug
    } else {
        format!("{prefix}-{slug}")
    };
    unique_id_with_suffix(&base, existing)
}

/// Id for a duplicated Profile: `dev` → `dev-copy` (auto prefixes stripped).
pub fn duplicate_profile_id(source_id: &str, existing: &HashSet<String>) -> String {
    let stripped = source_id
        .strip_prefix("auto-shell-")
        .map(|rest| format!("local-{rest}"))
        .or_else(|| source_id.strip_prefix("auto-").map(str::to_string))
        .unwrap_or_else(|| source_id.to_string());
    let slug = id_slug(&stripped);
    let base = if slug.is_empty() { "config".to_string() } else { slug };
    unique_id_with_suffix(&format!("{base}-copy"), existing)
}

