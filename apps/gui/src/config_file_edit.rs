//! Pure logic behind the GUI "配置和连接" management page and the
//! new/edit connection modal.
//!
//! Everything here is IO-free and GPUI-free so it can be unit-tested without
//! the `gpu` feature:
//!
//! - connection kind / origin inference and grouped, filtered list building;
//! - comment-preserving YAML field patching (`profile.save` keeps man-style
//!   comments intact);
//! - top-level `id` replacement for duplicates;
//! - safe unique profile id generation / validation;
//! - `ConnectionForm` ⇄ YAML conversion and form validation.
//!
//! Core stays the source of truth: validation here only guards obviously bad
//! form input so the GUI never writes fields outside the Profile schema.

use std::collections::{BTreeMap, HashMap, HashSet};

use dotterm_protocol::ProfileSummary;
use serde_yaml::{Mapping, Value};

use crate::profile_parse::{is_terminal_kind, ProfileMeta};
use crate::profile_templates::{new_connection_template, validate_profile_id};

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

// ---------------------------------------------------------------------------
// Comment-preserving YAML patching
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum PatchValue {
    /// YAML scalar string (quoted when needed).
    Scalar(String),
    /// Already-validated unsigned integer scalar (never quoted).
    Number(String),
    /// YAML boolean scalar (`true` / `false`).
    Bool(bool),
    /// YAML flow sequence of strings (`[a, "b c"]`).
    List(Vec<String>),
    /// Block mapping (`KEY: value` lines).
    Map(Vec<(String, String)>),
    /// Arbitrary YAML value rendered as an indented block (lists of maps etc.).
    Yaml(serde_yaml::Value),
    /// Remove the key (and its value block) when present.
    Remove,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FieldPatch {
    pub path: String,
    pub value: PatchValue,
}

impl FieldPatch {
    pub fn at(path: impl Into<String>, value: PatchValue) -> Self {
        Self { path: path.into(), value }
    }

    pub fn scalar(path: impl Into<String>, value: impl Into<String>) -> Self {
        Self { path: path.into(), value: PatchValue::Scalar(value.into()) }
    }

    pub fn number(path: impl Into<String>, value: impl Into<String>) -> Self {
        Self { path: path.into(), value: PatchValue::Number(value.into()) }
    }

    pub fn bool(path: impl Into<String>, value: bool) -> Self {
        Self { path: path.into(), value: PatchValue::Bool(value) }
    }

    pub fn list(path: impl Into<String>, items: Vec<String>) -> Self {
        Self { path: path.into(), value: PatchValue::List(items) }
    }

    pub fn map(path: impl Into<String>, entries: Vec<(String, String)>) -> Self {
        Self { path: path.into(), value: PatchValue::Map(entries) }
    }

    pub fn yaml(path: impl Into<String>, value: serde_yaml::Value) -> Self {
        Self { path: path.into(), value: PatchValue::Yaml(value) }
    }

    pub fn remove(path: impl Into<String>) -> Self {
        Self { path: path.into(), value: PatchValue::Remove }
    }
}

/// Patch fields in a Profile YAML document while preserving comments and
/// untouched lines. Falls back to a comment-less re-serialization only when
/// the document is flow-style / structurally unpatchable.
pub fn patch_yaml_fields(content: &str, patches: &[FieldPatch]) -> String {
    // Never touch malformed or non-mapping documents: Core keeps its previous
    // valid state for unparseable files, and rebuilding from garbage would
    // destroy user content.
    match serde_yaml::from_str::<Value>(content) {
        Ok(Value::Mapping(_)) => {}
        _ => return content.to_string(),
    }
    let mut doc = DocLines::parse(content);
    if try_patch_lines(&mut doc, patches) {
        return doc.render();
    }
    rebuild_with_patches(content, patches)
}

/// Replace the top-level `id:` while preserving all comments. Returns `None`
/// when the document has no top-level `id` mapping entry.
pub fn replace_top_level_id(content: &str, new_id: &str) -> Option<String> {
    let mut doc = DocLines::parse(content);
    let (idx, _, _) = find_child_key(&doc.lines, 0, doc.lines.len(), 0, "id")?;
    let (_, key, rest) = key_of_line(&doc.lines[idx])?;
    let (_, comment) = split_value_comment(&rest);
    let rendered = yaml_scalar_kind(new_id, false);
    doc.lines[idx] = render_key_line(0, &key, Some(&rendered), &comment);
    Some(doc.render())
}

struct DocLines {
    lines: Vec<String>,
    crlf: bool,
    trailing_newline: bool,
}

impl DocLines {
    fn parse(content: &str) -> Self {
        let crlf = content.contains("\r\n");
        let trailing_newline = content.ends_with('\n');
        let mut lines: Vec<String> = content
            .split('\n')
            .map(|line| line.trim_end_matches('\r').to_string())
            .collect();
        if trailing_newline {
            lines.pop();
        }
        if content.is_empty() {
            lines.clear();
        }
        Self { lines, crlf, trailing_newline }
    }

    fn render(&self) -> String {
        let sep = if self.crlf { "\r\n" } else { "\n" };
        let mut out = self.lines.join(sep);
        if self.trailing_newline && !out.is_empty() {
            out.push_str(sep);
        } else if !self.trailing_newline {
            // keep the original absence of a trailing newline
        }
        out
    }
}

fn line_indent(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ' || *c == '\t').count()
}

fn is_ignorable(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty() || trimmed.starts_with('#')
}

/// Parse a block mapping key line into `(indent, key, rest_after_colon)`,
/// ignoring comments, sequence entries and flow collections.
fn key_of_line(line: &str) -> Option<(usize, String, String)> {
    let trimmed = line.trim_start();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("- ") || trimmed == "-" {
        return None;
    }
    let indent = line_indent(line);
    let colon = find_mapping_colon(trimmed)?;
    let key_raw = trimmed[..colon].trim();
    if key_raw.is_empty() {
        return None;
    }
    let key = strip_quotes(key_raw);
    let rest = trimmed[colon + 1..].trim_start().to_string();
    Some((indent, key, rest))
}

fn find_mapping_colon(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, &byte) in bytes.iter().enumerate() {
        if in_double {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if byte == b'\'' {
                in_single = false;
            }
            continue;
        }
        match byte {
            b'"' => in_double = true,
            b'\'' => in_single = true,
            b':' => {
                let next = bytes.get(idx + 1).copied();
                if next.is_none() || next.is_some_and(|b| b == b' ' || b == b'\t' || b == b'\r') {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_quotes(raw: &str) -> String {
    let raw = raw.trim();
    if raw.len() >= 2 {
        let bytes = raw.as_bytes();
        if (bytes[0] == b'"' && bytes[raw.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[raw.len() - 1] == b'\'')
        {
            let inner = &raw[1..raw.len() - 1];
            if bytes[0] == b'"' {
                return serde_json::from_str::<String>(raw).unwrap_or_else(|_| inner.to_string());
            }
            return inner.replace("''", "'");
        }
    }
    raw.to_string()
}

/// Split `rest` (text after `key:`) into the value part and trailing comment.
/// The comment preserves its original leading whitespace (or starts with `#`
/// when the value was empty).
fn split_value_comment(rest: &str) -> (String, String) {
    let bytes = rest.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, &byte) in bytes.iter().enumerate() {
        if in_double {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if byte == b'\'' {
                in_single = false;
            }
            continue;
        }
        match byte {
            b'"' => in_double = true,
            b'\'' => in_single = true,
            b'#' if idx == 0 || bytes[idx - 1].is_ascii_whitespace() => {
                let value = rest[..idx].trim_end().to_string();
                let comment = rest[value.len()..].trim_end().to_string();
                return (value, comment);
            }
            _ => {}
        }
    }
    (rest.trim_end().to_string(), String::new())
}

fn render_key_line(indent: usize, key: &str, rendered: Option<&str>, comment: &str) -> String {
    let mut line = format!("{}{}:", " ".repeat(indent), key);
    if let Some(value) = rendered {
        if !value.is_empty() {
            line.push(' ');
            line.push_str(value);
        }
    }
    if !comment.is_empty() {
        if comment.starts_with('#') {
            line.push(' ');
        }
        line.push_str(comment);
    }
    line
}

/// Locate a mapping key at `indent` within `[start, end)`. Returns
/// `(key_line_idx, child_start, child_end)` where child_* covers the lines
/// nested below the key until the next sibling at `<= indent`.
fn find_child_key(
    lines: &[String],
    start: usize,
    end: usize,
    indent: usize,
    key: &str,
) -> Option<(usize, usize, usize)> {
    let end = end.min(lines.len());
    for idx in start..end {
        if is_ignorable(&lines[idx]) {
            continue;
        }
        let ind = line_indent(&lines[idx]);
        if ind < indent {
            break;
        }
        if ind == indent {
            if let Some((_, found, _)) = key_of_line(&lines[idx]) {
                if found == key {
                    let mut child_end = end;
                    for (j, line) in lines.iter().enumerate().skip(idx + 1).take(end.saturating_sub(idx + 1)) {
                        if is_ignorable(line) {
                            continue;
                        }
                        if line_indent(line) <= indent {
                            child_end = j;
                            break;
                        }
                    }
                    return Some((idx, idx + 1, child_end));
                }
            }
        }
    }
    None
}

fn mapping_child_indent(
    lines: &[String],
    key_idx: usize,
    child_start: usize,
    child_end: usize,
    parent_indent: usize,
) -> usize {
    for line in lines.iter().take(child_end).skip(child_start) {
        if is_ignorable(line) {
            continue;
        }
        let ind = line_indent(line);
        if ind > parent_indent {
            return ind;
        }
    }
    let _ = key_idx;
    parent_indent + 2
}

fn last_content_index(lines: &[String], start: usize, end: usize) -> Option<usize> {
    let end = end.min(lines.len());
    (start..end).rev().find(|idx| !is_ignorable(&lines[*idx]))
}

fn root_insert_index(lines: &[String]) -> usize {
    match last_content_index(lines, 0, lines.len()) {
        Some(idx) => idx + 1,
        None => 0,
    }
}

/// Insert a new mapping key at the end of the mapping covered by
/// `(start, end)` at `indent`, returning the inserted line index.
fn insert_mapping_key(lines: &mut Vec<String>, start: usize, end: usize, indent: usize, key: &str) -> usize {
    let end = end.min(lines.len());
    let insert_at = match last_content_index(lines, start, end) {
        Some(idx) => idx + 1,
        None => start.min(lines.len()),
    };
    lines.insert(insert_at, format!("{}{}:", " ".repeat(indent), key));
    insert_at
}

/// Try to apply all patches line-by-line. Returns `false` when the document
/// uses unsupported flow style or malformed structure (caller falls back).
fn try_patch_lines(doc: &mut DocLines, patches: &[FieldPatch]) -> bool {
    // Whole-document flow mapping is not patchable line-by-line.
    if let Some(first) = doc.lines.iter().find(|l| !is_ignorable(l)) {
        if first.trim_start().starts_with('{') {
            return false;
        }
    }
    for patch in patches {
        if !apply_field_patch(&mut doc.lines, patch) {
            return false;
        }
    }
    true
}

fn apply_field_patch(lines: &mut Vec<String>, patch: &FieldPatch) -> bool {
    let segments: Vec<&str> = patch.path.split('.').filter(|s| !s.is_empty()).collect();
    if segments.is_empty() {
        return false;
    }
    // Walk / create parent mappings. `range` is the child range of the current
    // mapping; `key_indent` is the indentation of keys inside it.
    let mut range_start = 0usize;
    let mut range_end = lines.len();
    let mut key_indent = 0usize;
    let mut root_created = false;
    for seg in &segments[..segments.len() - 1] {
        if let Some((key_idx, child_start, child_end, _indent, rest)) =
            find_child_key_full(lines, range_start, range_end, key_indent, seg)
        {
            let (value, _) = split_value_comment(&rest);
            if !value.is_empty() {
                // `parent: {...}` / `parent: scalar` — cannot append children.
                return false;
            }
            let child_indent = mapping_child_indent(lines, key_idx, child_start, child_end, key_indent);
            range_start = child_start;
            range_end = child_end;
            key_indent = child_indent;
        } else {
            let insert_at = if root_created || (range_start == 0 && range_end == lines.len() && key_indent == 0) {
                let idx = root_insert_index(lines);
                lines.insert(idx, format!("{}{}:", " ".repeat(key_indent), seg));
                root_created = true;
                idx
            } else {
                insert_mapping_key(lines, range_start, range_end, key_indent, seg)
            };
            // Newly created mapping is empty: subsequent children live at +2.
            range_start = insert_at + 1;
            range_end = insert_at + 1;
            key_indent += 2;
        }
    }

    let leaf = segments[segments.len() - 1];
    let found = find_child_key_full(lines, range_start, range_end, key_indent, leaf);
    let remove = match &patch.value {
        PatchValue::Remove => true,
        PatchValue::List(items) => items.is_empty(),
        PatchValue::Map(entries) => entries.is_empty(),
        _ => false,
    };

    match found {
        Some((idx, child_start, child_end, indent, rest)) => {
            let (_, comment) = split_value_comment(&rest);
            if remove {
                remove_key_block(lines, idx, child_start, child_end, indent);
                return true;
            }
            // Remove old non-comment child lines (block value) before writing.
            remove_non_ignorable_children(lines, idx, indent);
            // Indices after child_start may have shifted; recompute idx/comment intact.
            for removed in 0.. {
                // no-op placeholder to keep structure clear
                let _ = removed;
                break;
            }
            write_value_at(lines, idx, indent, leaf, &patch.value, &comment, true);
            true
        }
        None => {
            if remove {
                return true;
            }
            let insert_at = match last_content_index(lines, range_start, range_end) {
                Some(idx) => idx + 1,
                None => range_start.min(lines.len()),
            };
            let placeholder = render_key_line(key_indent, leaf, None, "");
            lines.insert(insert_at, placeholder);
            write_value_at(lines, insert_at, key_indent, leaf, &patch.value, "", false);
            true
        }
    }
}

fn find_child_key_full(
    lines: &[String],
    start: usize,
    end: usize,
    indent: usize,
    key: &str,
) -> Option<(usize, usize, usize, usize, String)> {
    let (idx, child_start, child_end) = find_child_key(lines, start, end, indent, key)?;
    let (ind, _, rest) = key_of_line(&lines[idx])?;
    Some((idx, child_start, child_end, ind, rest))
}

/// Remove a key line and all non-comment nested value lines beneath it.
fn remove_key_block(lines: &mut Vec<String>, key_idx: usize, child_start: usize, child_end: usize, key_indent: usize) {
    let end = child_end.min(lines.len());
    let mut remove_indices: Vec<usize> = vec![key_idx];
    for idx in child_start..end {
        if is_ignorable(&lines[idx]) {
            continue;
        }
        if line_indent(&lines[idx]) > key_indent {
            remove_indices.push(idx);
        }
    }
    remove_indices.sort_unstable();
    remove_indices.dedup();
    for idx in remove_indices.into_iter().rev() {
        if idx < lines.len() {
            lines.remove(idx);
        }
    }
}

/// Remove non-comment lines nested under `key_idx` (its block value).
fn remove_non_ignorable_children(lines: &mut Vec<String>, key_idx: usize, key_indent: usize) {
    let mut end = lines.len();
    for (j, line) in lines.iter().enumerate().skip(key_idx + 1) {
        if is_ignorable(line) {
            continue;
        }
        if line_indent(line) <= key_indent {
            end = j;
            break;
        }
    }
    let mut remove_indices: Vec<usize> = Vec::new();
    for idx in (key_idx + 1)..end {
        if !is_ignorable(&lines[idx]) && line_indent(&lines[idx]) > key_indent {
            remove_indices.push(idx);
        }
    }
    for idx in remove_indices.into_iter().rev() {
        lines.remove(idx);
    }
}

fn write_value_at(
    lines: &mut Vec<String>,
    key_idx: usize,
    key_indent: usize,
    key: &str,
    value: &PatchValue,
    comment: &str,
    _replacing: bool,
) {
    match value {
        PatchValue::Scalar(raw) => {
            let rendered = yaml_scalar(raw);
            lines[key_idx] = render_key_line(key_indent, key, Some(&rendered), comment);
        }
        PatchValue::Number(raw) => {
            let rendered = raw.trim();
            lines[key_idx] = render_key_line(key_indent, key, Some(rendered), comment);
        }
        PatchValue::Bool(value) => {
            lines[key_idx] = render_key_line(
                key_indent,
                key,
                Some(if *value { "true" } else { "false" }),
                comment,
            );
        }
        PatchValue::Yaml(value) => {
            lines[key_idx] = render_key_line(key_indent, key, None, comment);
            let rendered = serde_yaml::to_string(value).unwrap_or_default();
            let child_indent = key_indent + 2;
            let new_lines: Vec<String> = rendered
                .trim_end_matches('\n')
                .lines()
                .map(|line| format!("{}{}", " ".repeat(child_indent), line))
                .collect();
            lines.splice(key_idx + 1..key_idx + 1, new_lines);
        }
        PatchValue::List(items) => {
            let rendered = if items.is_empty() {
                "[]".to_string()
            } else {
                let inner: Vec<String> = items.iter().map(|item| yaml_scalar(item)).collect();
                format!("[{}]", inner.join(", "))
            };
            lines[key_idx] = render_key_line(key_indent, key, Some(&rendered), comment);
        }
        PatchValue::Map(entries) => {
            if entries.is_empty() {
                lines[key_idx] = render_key_line(key_indent, key, Some("{}"), comment);
                return;
            }
            lines[key_idx] = render_key_line(key_indent, key, None, comment);
            let child_indent = key_indent + 2;
            let new_lines: Vec<String> = entries
                .iter()
                .map(|(k, v)| {
                    format!(
                        "{}{}: {}",
                        " ".repeat(child_indent),
                        yaml_key(k),
                        yaml_scalar(v)
                    )
                })
                .collect();
            lines.splice(key_idx + 1..key_idx + 1, new_lines);
        }
        PatchValue::Remove => {
            // Handled before write_value_at.
        }
    }
}

fn yaml_key(key: &str) -> String {
    let safe = !key.is_empty()
        && key.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '(' | ')')
        })
        && !key.chars().next().is_some_and(|c| c.is_ascii_digit());
    if safe {
        key.to_string()
    } else {
        serde_json::to_string(key).unwrap_or_else(|_| key.to_string())
    }
}

fn yaml_scalar(raw: &str) -> String {
    yaml_scalar_kind(raw, false)
}

/// Render a string as a YAML scalar. `numeric` values (ports, baud rates)
/// must be emitted unquoted; all strings that look like numbers/booleans/null
/// are quoted so they deserialize as `String`.
fn yaml_scalar_kind(raw: &str, numeric: bool) -> String {
    if numeric {
        return raw.trim().to_string();
    }
    if is_safe_plain_scalar(raw) {
        return raw.to_string();
    }
    serde_json::to_string(raw).unwrap_or_else(|_| format!("\"{}\"", raw.replace('"', "\\\"")))
}

fn is_safe_plain_scalar(raw: &str) -> bool {
    if raw.is_empty() || raw.trim() != raw {
        return false;
    }
    if raw.contains('\n') || raw.contains('\r') || raw.contains('\t') {
        return false;
    }
    if raw.contains(": ") || raw.contains(":\t") || raw.contains(" #") || raw.contains('#') {
        return false;
    }
    // A colon is fine inside URLs / secret:// refs unless it ends the scalar or
    // starts it (`:port` / `::1` would be ambiguous in some YAML contexts).
    if raw.ends_with(':') || raw == ":" {
        return false;
    }
    if raw.starts_with('-') || raw.starts_with('?') || raw.starts_with(':') || raw.starts_with('&')
        || raw.starts_with('*') || raw.starts_with('!') || raw.starts_with('|') || raw.starts_with('>')
        || raw.starts_with('\'') || raw.starts_with('"') || raw.starts_with('%')
        || raw.starts_with('@') || raw.starts_with('`') || raw.starts_with('[') || raw.starts_with(']')
        || raw.starts_with('{') || raw.starts_with('}') || raw.starts_with(',') || raw.starts_with(' ')
    {
        return false;
    }
    // Reserved YAML words and numeric-looking strings must be quoted so they
    // never deserialize as bool/null/number when a String field is expected.
    let lower = raw.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "true" | "false" | "null" | "~" | "yes" | "no" | "on" | "off" | "y" | "n" | ".inf" | "-.inf" | ".nan"
    ) {
        return false;
    }
    if raw.parse::<i64>().is_ok() || raw.parse::<f64>().is_ok() {
        return false;
    }
    if raw.chars().any(|c| {
        c.is_control() || matches!(c, '[' | ']' | '{' | '}' | ',' | '"' | '\'' | '\\')
    }) {
        return false;
    }
    true
}

fn rebuild_with_patches(content: &str, patches: &[FieldPatch]) -> String {
    let Ok(mut root) = serde_yaml::from_str::<Value>(content) else {
        return content.to_string();
    };
    if !root.is_mapping() {
        return content.to_string();
    }
    for patch in patches {
        let segments: Vec<&str> = patch.path.split('.').filter(|s| !s.is_empty()).collect();
        if segments.is_empty() {
            continue;
        }
        let mut cur = &mut root;
        let mut failed = false;
        for seg in &segments[..segments.len() - 1] {
            let Value::Mapping(map) = cur else {
                failed = true;
                break;
            };
            let entry = map
                .entry(Value::String((*seg).to_string()))
                .or_insert_with(|| Value::Mapping(Mapping::new()));
            if !entry.is_mapping() {
                *entry = Value::Mapping(Mapping::new());
            }
            cur = entry;
        }
        if failed {
            continue;
        }
        let Value::Mapping(map) = cur else {
            continue;
        };
        let leaf_key = Value::String(segments[segments.len() - 1].to_string());
        match &patch.value {
            PatchValue::Remove => {
                map.remove(&leaf_key);
            }
            PatchValue::Scalar(s) => {
                map.insert(leaf_key, Value::String(s.clone()));
            }
            PatchValue::Number(n) => {
                if let Ok(v) = n.trim().parse::<u64>() {
                    map.insert(leaf_key, Value::Number(v.into()));
                } else {
                    map.insert(leaf_key, Value::String(n.clone()));
                }
            }
            PatchValue::Bool(value) => {
                map.insert(leaf_key, Value::Bool(*value));
            }
            PatchValue::Yaml(value) => {
                map.insert(leaf_key, value.clone());
            }
            PatchValue::List(items) => {
                map.insert(
                    leaf_key,
                    Value::Sequence(items.iter().map(|s| Value::String(s.clone())).collect()),
                );
            }
            PatchValue::Map(entries) => {
                let mut m = Mapping::new();
                for (k, v) in entries {
                    m.insert(Value::String(k.clone()), Value::String(v.clone()));
                }
                map.insert(leaf_key, Value::Mapping(m));
            }
        }
    }
    serde_yaml::to_string(&root).unwrap_or_else(|_| content.to_string())
}

// ---------------------------------------------------------------------------
// Connection form
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FormField {
    Id,
    Name,
    Tags,
    Icon,
    IconColor,
    Host,
    Port,
    Username,
    AuthMethod,
    PrivateKey,
    PassphraseSecret,
    PasswordSecret,
    KnownHostsPolicy,
    KnownHostsPath,
    Device,
    BaudRate,
    DataBits,
    Parity,
    StopBits,
    FlowControl,
    Encoding,
    LineEnding,
    ShellPreset,
    ShellProgram,
    ShellArgs,
    Cwd,
    Env,
    Distro,
}

impl FormField {
    /// Every form field rendered by the connection modal.
    pub const ALL: &'static [FormField] = &[
        FormField::Id,
        FormField::Name,
        FormField::Tags,
        FormField::Icon,
        FormField::IconColor,
        FormField::Host,
        FormField::Port,
        FormField::Username,
        FormField::AuthMethod,
        FormField::PrivateKey,
        FormField::PassphraseSecret,
        FormField::PasswordSecret,
        FormField::KnownHostsPolicy,
        FormField::KnownHostsPath,
        FormField::Device,
        FormField::BaudRate,
        FormField::DataBits,
        FormField::Parity,
        FormField::StopBits,
        FormField::FlowControl,
        FormField::Encoding,
        FormField::LineEnding,
        FormField::ShellPreset,
        FormField::ShellProgram,
        FormField::ShellArgs,
        FormField::Cwd,
        FormField::Env,
        FormField::Distro,
    ];

    /// Every field that has a text input or textarea (choice chips set the
    /// same form fields directly without an input entity).
    pub const INPUT_FIELDS: &'static [FormField] = &[
        FormField::Id,
        FormField::Name,
        FormField::Tags,
        FormField::Icon,
        FormField::IconColor,
        FormField::Host,
        FormField::Port,
        FormField::Username,
        FormField::PrivateKey,
        FormField::PassphraseSecret,
        FormField::PasswordSecret,
        FormField::KnownHostsPath,
        FormField::Device,
        FormField::BaudRate,
        FormField::DataBits,
        FormField::Encoding,
        FormField::ShellProgram,
        FormField::ShellArgs,
        FormField::Cwd,
        FormField::Env,
        FormField::Distro,
    ];

    pub fn is_choice(self) -> bool {
        matches!(
            self,
            FormField::AuthMethod
                | FormField::KnownHostsPolicy
                | FormField::Parity
                | FormField::StopBits
                | FormField::FlowControl
                | FormField::LineEnding
                | FormField::ShellPreset
        )
    }

    pub fn is_multiline(self) -> bool {
        matches!(self, FormField::ShellArgs | FormField::Env)
    }

    pub fn label_key(self) -> &'static str {
        match self {
            FormField::Id => "connections.field.id",
            FormField::Name => "connections.field.name",
            FormField::Tags => "connections.field.tags",
            FormField::Icon => "connections.field.icon",
            FormField::IconColor => "connections.field.icon_color",
            FormField::Host => "connections.field.host",
            FormField::Port => "connections.field.port",
            FormField::Username => "connections.field.username",
            FormField::AuthMethod => "connections.field.auth_method",
            FormField::PrivateKey => "connections.field.private_key",
            FormField::PassphraseSecret => "connections.field.passphrase_secret",
            FormField::PasswordSecret => "connections.field.password_secret",
            FormField::KnownHostsPolicy => "connections.field.known_hosts_policy",
            FormField::KnownHostsPath => "connections.field.known_hosts_path",
            FormField::Device => "connections.field.device",
            FormField::BaudRate => "connections.field.baud_rate",
            FormField::DataBits => "connections.field.data_bits",
            FormField::Parity => "connections.field.parity",
            FormField::StopBits => "connections.field.stop_bits",
            FormField::FlowControl => "connections.field.flow_control",
            FormField::Encoding => "connections.field.encoding",
            FormField::LineEnding => "connections.field.line_ending",
            FormField::ShellPreset => "connections.field.shell_preset",
            FormField::ShellProgram => "connections.field.shell_program",
            FormField::ShellArgs => "connections.field.shell_args",
            FormField::Cwd => "connections.field.cwd",
            FormField::Env => "connections.field.env",
            FormField::Distro => "connections.field.distro",
        }
    }

    pub fn hint_key(self) -> &'static str {
        match self {
            FormField::Id => "connections.hint.id",
            FormField::Name => "connections.hint.name",
            FormField::Tags => "connections.hint.tags",
            FormField::Icon => "connections.hint.icon",
            FormField::IconColor => "connections.hint.icon_color",
            FormField::Port => "connections.hint.port",
            FormField::Username => "connections.hint.username",
            FormField::PrivateKey => "connections.hint.private_key",
            FormField::PassphraseSecret => "connections.hint.secret",
            FormField::PasswordSecret => "connections.hint.password_secret",
            FormField::KnownHostsPath => "connections.hint.known_hosts_path",
            FormField::Device => "connections.hint.device",
            FormField::BaudRate => "connections.hint.baud_rate",
            FormField::Encoding => "connections.hint.encoding",
            FormField::ShellProgram => "connections.hint.shell_program",
            FormField::ShellArgs => "connections.hint.shell_args",
            FormField::Cwd => "connections.hint.cwd",
            FormField::Env => "connections.hint.env",
            FormField::Distro => "connections.hint.distro",
            _ => "",
        }
    }
}

/// Tabs of the Tabby-style edit modal. Only tabs with real Dotterm fields
/// exist; unsupported Tabby tabs (ports, login scripts, colors, input) are
/// intentionally absent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnectionTab {
    General,
    Auth,
    Security,
    Environment,
    SerialParams,
    Connection,
}

impl ConnectionTab {
    pub const ALL: [ConnectionTab; 6] = [
        ConnectionTab::General,
        ConnectionTab::Auth,
        ConnectionTab::Security,
        ConnectionTab::Environment,
        ConnectionTab::SerialParams,
        ConnectionTab::Connection,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Auth => "auth",
            Self::Security => "security",
            Self::Environment => "environment",
            Self::SerialParams => "serial-params",
            Self::Connection => "connection",
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            Self::General => "connections.tab.general",
            Self::Auth => "connections.tab.auth",
            Self::Security => "connections.tab.security",
            Self::Environment => "connections.tab.environment",
            Self::SerialParams => "connections.tab.serial_params",
            Self::Connection => "connections.tab.connection",
        }
    }
}

/// Fields pinned in the modal's left base-information column.
pub const BASE_FIELDS: &[FormField] = &[
    FormField::Id,
    FormField::Name,
    FormField::Tags,
    FormField::Icon,
    FormField::IconColor,
];

/// Ordered tabs shown for a connection type.
pub fn tabs_for_kind(kind: ConnectionKind) -> &'static [ConnectionTab] {
    match kind {
        ConnectionKind::Local => &[ConnectionTab::General],
        ConnectionKind::Ssh => &[
            ConnectionTab::General,
            ConnectionTab::Auth,
            ConnectionTab::Security,
        ],
        ConnectionKind::Wsl => &[ConnectionTab::General, ConnectionTab::Environment],
        ConnectionKind::Serial => &[ConnectionTab::General, ConnectionTab::SerialParams],
        ConnectionKind::Telnet => &[ConnectionTab::General, ConnectionTab::Connection],
    }
}

/// Right-panel fields rendered inside each tab for a connection type.
pub fn fields_for_tab(kind: ConnectionKind, tab: ConnectionTab) -> &'static [FormField] {
    use ConnectionTab::*;
    match (kind, tab) {
        (ConnectionKind::Ssh, General) => &[FormField::Host, FormField::Port, FormField::Username],
        (ConnectionKind::Ssh, Auth) => &[
            FormField::AuthMethod,
            FormField::PrivateKey,
            FormField::PassphraseSecret,
            FormField::PasswordSecret,
        ],
        (ConnectionKind::Ssh, Security) => {
            &[FormField::KnownHostsPolicy, FormField::KnownHostsPath]
        }
        (ConnectionKind::Local, General) => &[
            FormField::ShellPreset,
            FormField::ShellProgram,
            FormField::ShellArgs,
            FormField::Cwd,
            FormField::Env,
        ],
        (ConnectionKind::Wsl, General) => &[FormField::Distro, FormField::Username],
        (ConnectionKind::Wsl, Environment) => &[
            FormField::ShellPreset,
            FormField::ShellProgram,
            FormField::ShellArgs,
            FormField::Cwd,
            FormField::Env,
        ],
        (ConnectionKind::Serial, General) => &[FormField::Device],
        (ConnectionKind::Serial, SerialParams) => &[
            FormField::BaudRate,
            FormField::DataBits,
            FormField::Parity,
            FormField::StopBits,
            FormField::FlowControl,
            FormField::Encoding,
            FormField::LineEnding,
        ],
        (ConnectionKind::Telnet, General) => &[FormField::Host, FormField::Port],
        (ConnectionKind::Telnet, Connection) => &[FormField::Encoding],
        _ => &[],
    }
}

/// Every field valid for a connection type (base column + all right tabs).
pub fn fields_for_kind(kind: ConnectionKind) -> Vec<FormField> {
    let mut out = BASE_FIELDS.to_vec();
    for tab in tabs_for_kind(kind) {
        out.extend_from_slice(fields_for_tab(kind, *tab));
    }
    out
}

/// Tab that owns a field so validation can focus the right tab. Base-column
/// fields belong to `General`; fields not valid for `kind` return `None`.
pub fn tab_for_field(kind: ConnectionKind, field: FormField) -> Option<ConnectionTab> {
    if BASE_FIELDS.contains(&field) {
        return Some(ConnectionTab::General);
    }
    tabs_for_kind(kind)
        .iter()
        .copied()
        .find(|tab| fields_for_tab(kind, *tab).contains(&field))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormError {
    pub field: FormField,
    pub key: &'static str,
}

impl FormError {
    fn new(field: FormField, key: &'static str) -> Self {
        Self { field, key }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConnectionForm {
    pub kind: ConnectionKind,
    pub id: String,
    pub name: String,
    pub tags: String,
    pub icon: String,
    pub icon_color: String,
    pub host: String,
    pub port: String,
    pub username: String,
    pub auth_method: String,
    pub private_key: String,
    pub passphrase_secret: String,
    pub password_secret: String,
    pub known_hosts_policy: String,
    pub known_hosts_path: String,
    pub device: String,
    pub baud_rate: String,
    pub data_bits: String,
    pub parity: String,
    pub stop_bits: String,
    pub flow_control: String,
    pub encoding: String,
    pub line_ending: String,
    pub shell_preset: String,
    pub shell_program: String,
    pub shell_args: String,
    pub cwd: String,
    pub env: String,
    pub distro: String,
}

impl ConnectionForm {
    /// Form initialized from the self-documenting template for a new config.
    pub fn from_template(kind: ConnectionKind) -> Self {
        let template = new_connection_template("new-config", kind.as_str());
        let mut form = Self::from_yaml(kind, &template);
        form.id.clear();
        form
    }

    /// Read-only extraction of form fields from an existing Profile YAML.
    pub fn from_yaml(kind: ConnectionKind, yaml: &str) -> Self {
        let value = serde_yaml::from_str::<Value>(yaml).unwrap_or(Value::Null);
        let root_str = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
        let conn = value.get("connection");
        let conn_str = |key: &str| {
            conn.and_then(|c| c.get(key))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let conn_u64 = |key: &str| {
            conn.and_then(|c| c.get(key))
                .and_then(Value::as_u64)
                .map(|v| v.to_string())
        };
        let shell = conn.and_then(|c| c.get("shell"));
        let shell_str = |key: &str| {
            shell
                .and_then(|s| s.get(key))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let shell_program = shell_str("program").unwrap_or_default();
        let shell_preset = shell_str("preset")
            .or_else(|| {
                // Legacy template form: `connection.shell: bash`.
                conn.and_then(|c| c.get("shell"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| {
                // An explicit program overrides the preset; do not inject a
                // default `preset: auto` into a program-based config on save.
                if shell_program.trim().is_empty() {
                    "auto".to_string()
                } else {
                    String::new()
                }
            });
        let shell_args = shell
            .and_then(|s| s.get("args"))
            .and_then(Value::as_sequence)
            .map(|seq| {
                seq.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        let env = conn
            .and_then(|c| c.get("env"))
            .and_then(Value::as_mapping)
            .map(|map| {
                let mut entries: BTreeMap<String, String> = BTreeMap::new();
                for (k, v) in map {
                    let Some(k) = k.as_str() else { continue };
                    let v = match v {
                        Value::String(s) => s.clone(),
                        Value::Null => String::new(),
                        other => serde_yaml::to_string(other)
                            .unwrap_or_default()
                            .trim()
                            .to_string(),
                    };
                    entries.insert(k.to_string(), v);
                }
                entries
                    .into_iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        let auth = conn.and_then(|c| c.get("auth"));
        let auth_str = |key: &str| {
            auth.and_then(|a| a.get(key))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let known_hosts = conn.and_then(|c| c.get("known_hosts"));
        let known_hosts_str = |key: &str| {
            known_hosts
                .and_then(|k| k.get(key))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let tags = value
            .get("tags")
            .and_then(Value::as_sequence)
            .map(|seq| {
                seq.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();

        let default_text = |val: Option<String>, fallback: &str| {
            val.filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| fallback.to_string())
        };

        Self {
            kind,
            id: root_str("id").unwrap_or_default(),
            name: root_str("name").unwrap_or_default(),
            tags,
            icon: root_str("icon").unwrap_or_default(),
            icon_color: root_str("icon_color").unwrap_or_default(),
            host: conn_str("host").unwrap_or_default(),
            port: conn_u64("port").unwrap_or_default(),
            username: conn_str("username").unwrap_or_default(),
            auth_method: default_text(auth_str("method"), "agent"),
            private_key: auth_str("private_key").unwrap_or_default(),
            passphrase_secret: auth_str("passphrase_secret").unwrap_or_default(),
            password_secret: auth_str("password_secret").unwrap_or_default(),
            known_hosts_policy: default_text(known_hosts_str("policy"), "accept-new"),
            known_hosts_path: known_hosts_str("path").unwrap_or_default(),
            device: conn_str("device").unwrap_or_default(),
            baud_rate: default_text(conn_u64("baud_rate"), "115200"),
            data_bits: default_text(conn_u64("data_bits"), "8"),
            parity: default_text(conn_str("parity"), "none"),
            stop_bits: default_text(conn_str("stop_bits"), "one"),
            flow_control: default_text(conn_str("flow_control"), "none"),
            encoding: default_text(conn_str("encoding"), "utf-8"),
            line_ending: default_text(conn_str("line_ending"), "auto"),
            shell_preset,
            shell_program,
            shell_args,
            cwd: conn_str("cwd").unwrap_or_default(),
            env,
            distro: conn_str("distro").unwrap_or_default(),
        }
    }

    /// Detect `connection.type` from raw YAML.
    pub fn detect_kind(yaml: &str) -> Option<ConnectionKind> {
        let value = serde_yaml::from_str::<Value>(yaml).ok()?;
        let ty = value
            .get("connection")
            .and_then(|c| c.get("type"))
            .and_then(Value::as_str)?;
        ConnectionKind::from_connection_type(ty)
    }

    pub fn field_text(&self, field: FormField) -> String {
        match field {
            FormField::Id => self.id.clone(),
            FormField::Name => self.name.clone(),
            FormField::Tags => self.tags.clone(),
            FormField::Icon => self.icon.clone(),
            FormField::IconColor => self.icon_color.clone(),
            FormField::Host => self.host.clone(),
            FormField::Port => self.port.clone(),
            FormField::Username => self.username.clone(),
            FormField::AuthMethod => self.auth_method.clone(),
            FormField::PrivateKey => self.private_key.clone(),
            FormField::PassphraseSecret => self.passphrase_secret.clone(),
            FormField::PasswordSecret => self.password_secret.clone(),
            FormField::KnownHostsPolicy => self.known_hosts_policy.clone(),
            FormField::KnownHostsPath => self.known_hosts_path.clone(),
            FormField::Device => self.device.clone(),
            FormField::BaudRate => self.baud_rate.clone(),
            FormField::DataBits => self.data_bits.clone(),
            FormField::Parity => self.parity.clone(),
            FormField::StopBits => self.stop_bits.clone(),
            FormField::FlowControl => self.flow_control.clone(),
            FormField::Encoding => self.encoding.clone(),
            FormField::LineEnding => self.line_ending.clone(),
            FormField::ShellPreset => self.shell_preset.clone(),
            FormField::ShellProgram => self.shell_program.clone(),
            FormField::ShellArgs => self.shell_args.clone(),
            FormField::Cwd => self.cwd.clone(),
            FormField::Env => self.env.clone(),
            FormField::Distro => self.distro.clone(),
        }
    }

    pub fn set_field_text(&mut self, field: FormField, value: String) {
        match field {
            FormField::Id => self.id = value,
            FormField::Name => self.name = value,
            FormField::Tags => self.tags = value,
            FormField::Icon => self.icon = value,
            FormField::IconColor => self.icon_color = value,
            FormField::Host => self.host = value,
            FormField::Port => self.port = value,
            FormField::Username => self.username = value,
            FormField::AuthMethod => self.auth_method = value,
            FormField::PrivateKey => self.private_key = value,
            FormField::PassphraseSecret => self.passphrase_secret = value,
            FormField::PasswordSecret => self.password_secret = value,
            FormField::KnownHostsPolicy => self.known_hosts_policy = value,
            FormField::KnownHostsPath => self.known_hosts_path = value,
            FormField::Device => self.device = value,
            FormField::BaudRate => self.baud_rate = value,
            FormField::DataBits => self.data_bits = value,
            FormField::Parity => self.parity = value,
            FormField::StopBits => self.stop_bits = value,
            FormField::FlowControl => self.flow_control = value,
            FormField::Encoding => self.encoding = value,
            FormField::LineEnding => self.line_ending = value,
            FormField::ShellPreset => self.shell_preset = value,
            FormField::ShellProgram => self.shell_program = value,
            FormField::ShellArgs => self.shell_args = value,
            FormField::Cwd => self.cwd = value,
            FormField::Env => self.env = value,
            FormField::Distro => self.distro = value,
        }
    }

    /// Effective endpoint used when auto-suggesting a new id.
    pub fn id_hint_endpoint(&self) -> &str {
        match self.kind {
            ConnectionKind::Ssh | ConnectionKind::Telnet => &self.host,
            ConnectionKind::Serial => &self.device,
            ConnectionKind::Wsl => &self.distro,
            ConnectionKind::Local => &self.shell_program,
        }
    }

    /// Field patches derived from the form (schema-valid fields only).
    pub fn patches(&self) -> Vec<FieldPatch> {
        let mut out = Vec::new();
        let name = self.name.trim();
        out.push(FieldPatch::scalar("name", name));
        for (path, raw) in [("icon", &self.icon), ("icon_color", &self.icon_color)] {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                out.push(FieldPatch::remove(path));
            } else {
                out.push(FieldPatch::scalar(path, trimmed));
            }
        }
        let tags = parse_tags(&self.tags);
        if tags.is_empty() {
            out.push(FieldPatch::remove("tags"));
        } else {
            out.push(FieldPatch::list("tags", tags));
        }

        match self.kind {
            ConnectionKind::Ssh => {
                out.push(FieldPatch::scalar("connection.host", self.host.trim()));
                push_optional_number(&mut out, "connection.port", &self.port);
                push_optional_scalar(&mut out, "connection.username", &self.username);
                let method = if self.auth_method.trim().is_empty() {
                    "agent"
                } else {
                    self.auth_method.trim()
                };
                out.push(FieldPatch::scalar("connection.auth.method", method));
                push_optional_scalar(&mut out, "connection.auth.private_key", &self.private_key);
                if method == "private_key" {
                    push_optional_scalar(
                        &mut out,
                        "connection.auth.passphrase_secret",
                        &self.passphrase_secret,
                    );
                } else {
                    // Core rejects passphrase_secret for non-private-key auth.
                    out.push(FieldPatch::remove("connection.auth.passphrase_secret"));
                }
                push_optional_scalar(&mut out, "connection.auth.password_secret", &self.password_secret);
                push_optional_scalar(
                    &mut out,
                    "connection.known_hosts.policy",
                    &self.known_hosts_policy,
                );
                push_optional_scalar(&mut out, "connection.known_hosts.path", &self.known_hosts_path);
            }
            ConnectionKind::Serial => {
                out.push(FieldPatch::scalar("connection.device", self.device.trim()));
                let baud = self.effective_baud_rate();
                out.push(FieldPatch::number("connection.baud_rate", baud));
                push_optional_number(&mut out, "connection.data_bits", &self.data_bits);
                push_optional_scalar(&mut out, "connection.parity", &self.parity);
                push_optional_scalar(&mut out, "connection.stop_bits", &self.stop_bits);
                push_optional_scalar(&mut out, "connection.flow_control", &self.flow_control);
                push_optional_scalar(&mut out, "connection.encoding", &self.encoding);
                push_optional_scalar(&mut out, "connection.line_ending", &self.line_ending);
            }
            ConnectionKind::Telnet => {
                out.push(FieldPatch::scalar("connection.host", self.host.trim()));
                push_optional_number(&mut out, "connection.port", &self.port);
                push_optional_scalar(&mut out, "connection.encoding", &self.encoding);
            }
            ConnectionKind::Local => {
                self.push_shell_patches(&mut out);
                push_optional_scalar(&mut out, "connection.cwd", &self.cwd);
                push_env_patch(&mut out, &self.env);
            }
            ConnectionKind::Wsl => {
                push_optional_scalar(&mut out, "connection.distro", &self.distro);
                push_optional_scalar(&mut out, "connection.username", &self.username);
                self.push_shell_patches(&mut out);
                push_optional_scalar(&mut out, "connection.cwd", &self.cwd);
                push_env_patch(&mut out, &self.env);
            }
        }
        out
    }

    fn push_shell_patches(&self, out: &mut Vec<FieldPatch>) {
        push_optional_scalar(out, "connection.shell.preset", &self.shell_preset);
        push_optional_scalar(out, "connection.shell.program", &self.shell_program);
        let args = parse_args_lines(&self.shell_args);
        if args.is_empty() {
            out.push(FieldPatch::remove("connection.shell.args"));
        } else {
            out.push(FieldPatch::list("connection.shell.args", args));
        }
    }

    /// Empty baud rate falls back to 115200 because Core's schema requires
    /// `connection.baud_rate > 0`.
    pub fn effective_baud_rate(&self) -> String {
        let trimmed = self.baud_rate.trim();
        if trimmed.is_empty() {
            "115200".to_string()
        } else {
            trimmed.to_string()
        }
    }

    /// Generate a new config from the man-style template + field patches so
    /// comments survive creation.
    pub fn to_yaml_new(&self, id: &str) -> String {
        let template = new_connection_template(id, self.kind.as_str());
        let mut content = patch_yaml_fields(&template, &self.patches());
        // Ensure the id matches even if a template ever omitted it.
        if let Some(replaced) = replace_top_level_id(&content, id) {
            content = replaced;
        }
        content
    }

    /// Apply the form to an existing Profile document preserving comments.
    pub fn apply_to_existing(&self, existing: &str) -> String {
        patch_yaml_fields(existing, &self.patches())
    }

    /// Local form validation; Core remains the final schema validator.
    pub fn validate(&self) -> Result<(), FormError> {
        if self.name.trim().is_empty() {
            return Err(FormError::new(FormField::Name, "connections.error.name_required"));
        }
        let icon = self.icon.trim();
        if !icon.is_empty() && !is_valid_icon_name(icon) {
            return Err(FormError::new(FormField::Icon, "connections.error.icon_invalid"));
        }
        let color = self.icon_color.trim();
        if !color.is_empty() && !is_valid_hex_color(color) {
            return Err(FormError::new(FormField::IconColor, "connections.error.color_invalid"));
        }
        match self.kind {
            ConnectionKind::Ssh => self.validate_ssh(),
            ConnectionKind::Serial => self.validate_serial(),
            ConnectionKind::Telnet => self.validate_telnet(),
            ConnectionKind::Local => self.validate_local(),
            ConnectionKind::Wsl => self.validate_wsl(),
        }
    }

    fn validate_ssh(&self) -> Result<(), FormError> {
        if self.host.trim().is_empty() {
            return Err(FormError::new(FormField::Host, "connections.error.host_required"));
        }
        let port = self.port.trim();
        if !port.is_empty() && parse_port(port).is_none() {
            return Err(FormError::new(FormField::Port, "connections.error.port_invalid"));
        }
        let method = if self.auth_method.trim().is_empty() {
            "agent"
        } else {
            self.auth_method.trim()
        };
        if !AUTH_METHODS.contains(&method) {
            return Err(FormError::new(FormField::AuthMethod, "connections.error.auth_invalid"));
        }
        if method == "private_key" && self.private_key.trim().is_empty() {
            return Err(FormError::new(
                FormField::PrivateKey,
                "connections.error.private_key_required",
            ));
        }
        if method == "password" && self.password_secret.trim().is_empty() {
            return Err(FormError::new(
                FormField::PasswordSecret,
                "connections.error.password_secret_required",
            ));
        }
        for (field, raw) in [
            (FormField::PasswordSecret, &self.password_secret),
            (FormField::PassphraseSecret, &self.passphrase_secret),
        ] {
            let raw = raw.trim();
            if !raw.is_empty() && !is_valid_secret_ref(raw) {
                return Err(FormError::new(field, "connections.error.secret_invalid"));
            }
        }
        let policy = self.known_hosts_policy.trim();
        if !policy.is_empty() && !KNOWN_HOSTS_POLICIES.contains(&policy) {
            return Err(FormError::new(
                FormField::KnownHostsPolicy,
                "connections.error.known_hosts_policy_invalid",
            ));
        }
        Ok(())
    }

    fn validate_serial(&self) -> Result<(), FormError> {
        if self.device.trim().is_empty() {
            return Err(FormError::new(FormField::Device, "connections.error.device_required"));
        }
        let baud = self.baud_rate.trim();
        if !baud.is_empty() && !baud.parse::<u32>().is_ok_and(|v| v > 0) {
            return Err(FormError::new(FormField::BaudRate, "connections.error.baud_invalid"));
        }
        let bits = self.data_bits.trim();
        if !bits.is_empty() && !bits.parse::<u8>().is_ok_and(|v| (5..=8).contains(&v)) {
            return Err(FormError::new(FormField::DataBits, "connections.error.data_bits_invalid"));
        }
        for (field, raw, allowed, key) in [
            (FormField::Parity, &self.parity, PARITIES, "connections.error.parity_invalid"),
            (FormField::StopBits, &self.stop_bits, STOP_BITS, "connections.error.stop_bits_invalid"),
            (
                FormField::FlowControl,
                &self.flow_control,
                FLOW_CONTROLS,
                "connections.error.flow_control_invalid",
            ),
            (
                FormField::LineEnding,
                &self.line_ending,
                LINE_ENDINGS,
                "connections.error.line_ending_invalid",
            ),
        ] {
            let raw = raw.trim();
            if !raw.is_empty() && !allowed.contains(&raw) {
                return Err(FormError::new(field, key));
            }
        }
        let encoding = self.encoding.trim();
        if !encoding.is_empty() && !is_utf8_encoding(encoding) {
            return Err(FormError::new(FormField::Encoding, "connections.error.encoding_invalid"));
        }
        Ok(())
    }

    fn validate_telnet(&self) -> Result<(), FormError> {
        if self.host.trim().is_empty() {
            return Err(FormError::new(FormField::Host, "connections.error.host_required"));
        }
        let port = self.port.trim();
        if !port.is_empty() && parse_port(port).is_none() {
            return Err(FormError::new(FormField::Port, "connections.error.port_invalid"));
        }
        let encoding = self.encoding.trim();
        if !encoding.is_empty() && !is_utf8_encoding(encoding) {
            return Err(FormError::new(FormField::Encoding, "connections.error.encoding_invalid"));
        }
        Ok(())
    }

    fn validate_local(&self) -> Result<(), FormError> {
        let preset = self.shell_preset.trim();
        if !preset.is_empty() && !LOCAL_SHELL_PRESETS.contains(&preset) {
            return Err(FormError::new(
                FormField::ShellPreset,
                "connections.error.shell_preset_invalid",
            ));
        }
        if preset.is_empty() && self.shell_program.trim().is_empty() {
            return Err(FormError::new(FormField::ShellProgram, "connections.error.shell_required"));
        }
        parse_env_lines(&self.env)
            .map_err(|_| FormError::new(FormField::Env, "connections.error.env_invalid"))?;
        Ok(())
    }

    fn validate_wsl(&self) -> Result<(), FormError> {
        let preset = self.shell_preset.trim();
        if self.shell_program.trim().is_empty() && !preset.is_empty() && !WSL_SHELL_PRESETS.contains(&preset) {
            return Err(FormError::new(
                FormField::ShellPreset,
                "connections.error.shell_preset_invalid",
            ));
        }
        if self.shell_program.trim().is_empty()
            && (preset.is_empty() || preset == "auto")
            && !parse_args_lines(&self.shell_args).is_empty()
        {
            return Err(FormError::new(
                FormField::ShellArgs,
                "connections.error.shell_args_require_shell",
            ));
        }
        parse_env_lines(&self.env)
            .map_err(|_| FormError::new(FormField::Env, "connections.error.env_invalid"))?;
        Ok(())
    }
}

fn push_optional_scalar(out: &mut Vec<FieldPatch>, path: &'static str, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        out.push(FieldPatch::remove(path));
    } else {
        out.push(FieldPatch::scalar(path, trimmed));
    }
}

fn push_optional_number(out: &mut Vec<FieldPatch>, path: &'static str, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        out.push(FieldPatch::remove(path));
    } else {
        out.push(FieldPatch::number(path, trimmed));
    }
}

fn push_env_patch(out: &mut Vec<FieldPatch>, raw: &str) {
    // `patches()` cannot fail: invalid env is rejected by `validate()` before
    // saving, so an unparsable leftover simply maps to an empty removal.
    let entries = parse_env_lines(raw).unwrap_or_default();
    if entries.is_empty() {
        out.push(FieldPatch::remove("connection.env"));
    } else {
        out.push(FieldPatch::map("connection.env", entries));
    }
}

pub fn parse_tags(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split([',', '，']) {
        let tag = part.trim();
        if !tag.is_empty() && !out.iter().any(|t| t == tag) {
            out.push(tag.to_string());
        }
    }
    out
}

/// One argument per line; blank lines are ignored.
pub fn parse_args_lines(raw: &str) -> Vec<String> {
    raw.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

/// One `KEY=VALUE` pair per line; blank lines and `#` comments are ignored.
pub fn parse_env_lines(raw: &str) -> Result<Vec<(String, String)>, ()> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            return Err(());
        };
        let key = key.trim();
        if key.is_empty()
            || key.chars().any(|c| c.is_whitespace() || c.is_control() || c == '=')
        {
            return Err(());
        }
        let value = value.trim().to_string();
        if out.iter().any(|(k, _)| k == key) {
            if let Some(entry) = out.iter_mut().find(|(k, _)| k == key) {
                entry.1 = value;
            }
        } else {
            out.push((key.to_string(), value));
        }
    }
    Ok(out)
}

pub fn is_valid_secret_ref(raw: &str) -> bool {
    let Some(rest) = raw.strip_prefix("secret://") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').collect();
    parts.len() == 3
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 128
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
}

pub fn is_valid_hex_color(raw: &str) -> bool {
    let Some(hex) = raw.strip_prefix('#') else {
        return false;
    };
    matches!(hex.len(), 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn is_valid_icon_name(raw: &str) -> bool {
    let trimmed = raw.trim();
    if let Some(name) = trimmed.strip_prefix("custom:") {
        return !name.is_empty()
            && name.len() <= 64
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    }
    let lower = trimmed.to_ascii_lowercase();
    SEMANTIC_ICONS.iter().any(|icon| *icon == lower)
}

fn parse_port(raw: &str) -> Option<u16> {
    raw.parse::<u16>().ok().filter(|p| *p > 0)
}

fn is_utf8_encoding(raw: &str) -> bool {
    let normalized: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| *c != '-' && *c != '_')
        .collect();
    normalized == "utf8"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile_parse::parse_profile_meta;

    fn summary(id: &str, name: &str, kind: &str, auto: bool) -> ProfileSummary {
        ProfileSummary {
            id: id.to_string(),
            name: name.to_string(),
            kind: kind.to_string(),
            favorite: false,
            diagnostic_error_count: 0,
            diagnostic_warning_count: 0,
            auto,
        }
    }

    fn meta_of(id: &str, yaml: &str) -> ProfileMeta {
        let mut meta = parse_profile_meta(yaml);
        meta.path = Some(format!("C:/profiles/{id}.yaml"));
        meta
    }

    #[test]
    fn groups_user_auto_and_builtin_profiles() {
        let summaries = vec![
            summary("dev", "Dev Server", "terminal", false),
            summary("auto-shell-cmd", "Command Prompt", "terminal", true),
            summary("auto-ssh-bastion", "bastion", "terminal", true),
            summary("auto-serial-com3", "CH340 (COM3)", "terminal", true),
            summary("local-default", "Local Shell (Auto)", "terminal", false),
            summary("graphite-dark", "Graphite Dark", "theme", false),
            summary("global", "Global", "global", false),
        ];
        let mut meta = HashMap::new();
        meta.insert(
            "dev".to_string(),
            meta_of(
                "dev",
                "name: Dev Server\nconnection:\n  type: ssh\n  host: dev.example.com\n  username: deploy\n  port: 2222\n",
            ),
        );
        meta.insert(
            "auto-shell-cmd".to_string(),
            {
                let mut m = meta_of("auto-shell-cmd", "name: Command Prompt\nconnection:\n  type: local\n  shell:\n    preset: cmd\n");
                m.path = Some("auto://auto-shell-cmd".to_string());
                m
            },
        );
        meta.insert(
            "auto-ssh-bastion".to_string(),
            {
                let mut m = meta_of("auto-ssh-bastion", "name: bastion\nconnection:\n  type: ssh\n  host: 10.0.0.2\n");
                m.path = Some("auto://auto-ssh-bastion".to_string());
                m
            },
        );
        meta.insert(
            "auto-serial-com3".to_string(),
            {
                let mut m = meta_of("auto-serial-com3", "name: CH340 (COM3)\nconnection:\n  type: serial\n  device: COM3\n  baud_rate: 115200\n");
                m.path = Some("auto://auto-serial-com3".to_string());
                m
            },
        );
        let mut local_meta = parse_profile_meta("name: Local Shell (Auto)\nconnection:\n  type: local\n  shell:\n    preset: auto\n");
        local_meta.path = Some("builtin://local-default.yaml".to_string());
        meta.insert("local-default".to_string(), local_meta);

        let groups = build_connection_groups(&summaries, &meta, "");
        let kinds: Vec<ConnectionGroupKind> = groups.iter().map(|g| g.kind).collect();
        assert_eq!(
            kinds,
            vec![
                ConnectionGroupKind::User,
                ConnectionGroupKind::Pc,
                ConnectionGroupKind::SshConfig,
                ConnectionGroupKind::Serial,
                ConnectionGroupKind::Builtin,
            ]
        );
        assert_eq!(groups[0].items[0].description, "deploy@dev.example.com:2222");
        assert_eq!(groups[0].items[0].origin, ConnectionOrigin::User);
        assert!(!groups[0].items[0].is_read_only());
        assert_eq!(groups[1].items[0].description, "cmd.exe");
        assert!(groups[1].items[0].is_read_only());
        assert_eq!(groups[2].items[0].description, "10.0.0.2");
        assert_eq!(groups[3].items[0].description, "COM3");
        assert_eq!(groups[4].items[0].origin, ConnectionOrigin::Builtin);
        assert!(groups[4].items[0].is_read_only());
        // Themes/global are not connectable and never listed.
        assert!(groups.iter().flat_map(|g| &g.items).all(|i| !matches!(i.id.as_str(), "graphite-dark" | "global")));
    }

    #[test]
    fn user_override_of_builtin_id_stays_editable() {
        let summaries = vec![summary("local-default", "My Local", "terminal", false)];
        let mut meta = HashMap::new();
        meta.insert(
            "local-default".to_string(),
            meta_of("local-default", "name: My Local\nconnection:\n  type: local\n  shell:\n    preset: bash\n"),
        );
        let groups = build_connection_groups(&summaries, &meta, "");
        assert_eq!(groups[0].kind, ConnectionGroupKind::User);
        assert!(!groups[0].items[0].is_read_only());
        // Without a document path fallback still recognizes the builtin id.
        assert_eq!(profile_origin("local-default", false, None), ConnectionOrigin::Builtin);
        assert_eq!(profile_origin("dev", false, Some("C:/profiles/dev.yaml")), ConnectionOrigin::User);
        assert_eq!(profile_origin("auto-ssh-dev", true, Some("auto://auto-ssh-dev")), ConnectionOrigin::AutoSsh);
        assert_eq!(profile_origin("x", true, None), ConnectionOrigin::AutoOther);
    }

    #[test]
    fn filter_matches_name_description_type_and_id() {
        let summaries = vec![
            summary("dev-server", "Dev Server", "terminal", false),
            summary("serial-board", "Board", "terminal", false),
            summary("auto-wsl-ubuntu", "Ubuntu", "terminal", true),
        ];
        let mut meta = HashMap::new();
        meta.insert(
            "dev-server".to_string(),
            meta_of("dev-server", "name: Dev Server\nconnection:\n  type: ssh\n  host: dev.example.com\n  port: 22\n"),
        );
        meta.insert(
            "serial-board".to_string(),
            meta_of("serial-board", "name: Board\nconnection:\n  type: serial\n  device: COM3\n  baud_rate: 115200\n"),
        );
        meta.insert(
            "auto-wsl-ubuntu".to_string(),
            {
                let mut m = meta_of("auto-wsl-ubuntu", "name: Ubuntu\nconnection:\n  type: wsl\n  distro: Ubuntu-24.04\n");
                m.path = Some("auto://auto-wsl-ubuntu".to_string());
                m
            },
        );
        let all: Vec<String> = build_connection_groups(&summaries, &meta, "")
            .into_iter()
            .flat_map(|g| g.items.into_iter().map(|i| i.id))
            .collect();
        assert_eq!(all.len(), 3);

        let by_name: Vec<String> = build_connection_groups(&summaries, &meta, "dev server")
            .into_iter()
            .flat_map(|g| g.items.into_iter().map(|i| i.id))
            .collect();
        assert_eq!(by_name, vec!["dev-server".to_string()]);

        let by_desc: Vec<String> = build_connection_groups(&summaries, &meta, "com3")
            .into_iter()
            .flat_map(|g| g.items.into_iter().map(|i| i.id))
            .collect();
        assert_eq!(by_desc, vec!["serial-board".to_string()]);

        let by_type: Vec<String> = build_connection_groups(&summaries, &meta, "串口")
            .into_iter()
            .flat_map(|g| g.items.into_iter().map(|i| i.id))
            .collect();
        assert_eq!(by_type, vec!["serial-board".to_string()]);

        let by_id: Vec<String> = build_connection_groups(&summaries, &meta, "auto-wsl")
            .into_iter()
            .flat_map(|g| g.items.into_iter().map(|i| i.id))
            .collect();
        assert_eq!(by_id, vec!["auto-wsl-ubuntu".to_string()]);

        assert!(build_connection_groups(&summaries, &meta, "no-such-thing").is_empty());
    }

    #[test]
    fn user_tag_groups_are_folders_after_ungrouped() {
        let summaries = vec![
            summary("b", "Beta", "terminal", false),
            summary("a", "Alpha", "terminal", false),
            summary("c", "Gamma", "terminal", false),
        ];
        let mut meta = HashMap::new();
        meta.insert("a".to_string(), meta_of("a", "name: Alpha\ntags: [work]\nconnection:\n  type: ssh\n  host: a.example.com\n"));
        meta.insert("b".to_string(), meta_of("b", "name: Beta\nconnection:\n  type: ssh\n  host: b.example.com\n"));
        meta.insert("c".to_string(), meta_of("c", "name: Gamma\ntags: [home]\nconnection:\n  type: ssh\n  host: c.example.com\n"));
        let groups = build_connection_groups(&summaries, &meta, "");
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].tag, None);
        assert_eq!(groups[0].items[0].id, "b");
        assert_eq!(groups[1].tag.as_deref(), Some("home"));
        assert_eq!(groups[2].tag.as_deref(), Some("work"));
    }

    #[test]
    fn generated_ids_are_safe_and_unique() {
        assert_eq!(suggest_connection_id(ConnectionKind::Ssh, "Dev Server", "", &HashSet::new()), "ssh-dev-server");
        assert_eq!(suggest_connection_id(ConnectionKind::Serial, "Serial", "COM3", &HashSet::new()), "serial-com3");
        assert_eq!(suggest_connection_id(ConnectionKind::Serial, "我的开发板 COM3", "", &HashSet::new()), "serial-com3");
        assert_eq!(suggest_connection_id(ConnectionKind::Serial, "开发板", "COM3", &HashSet::new()), "serial-com3");
        assert_eq!(suggest_connection_id(ConnectionKind::Ssh, "开发服务器", "dev.example.com", &HashSet::new()), "ssh-dev-example-com");
        let existing: HashSet<String> = ["ssh-dev".to_string(), "ssh-dev-2".to_string()].into_iter().collect();
        assert_eq!(suggest_connection_id(ConnectionKind::Ssh, "Dev", "", &existing), "ssh-dev-3");
        assert_eq!(duplicate_profile_id("dev", &HashSet::new()), "dev-copy");
        let existing: HashSet<String> = ["dev-copy".to_string()].into_iter().collect();
        assert_eq!(duplicate_profile_id("dev", &existing), "dev-copy-2");
        assert_eq!(duplicate_profile_id("auto-ssh-dev", &HashSet::new()), "ssh-dev-copy");
        assert!(validate_profile_id_full("ssh-dev_1"));
        assert!(!validate_profile_id_full("-bad"));
        assert!(!validate_profile_id_full("a b"));
        assert!(!validate_profile_id_full(""));
        assert!(!validate_profile_id_full(&"a".repeat(129)));
    }

    #[test]
    fn replace_top_level_id_preserves_comments_and_nested_ids() {
        let yaml = "# header comment\nschema_version: 1\nid: old-dev # keep me\nkind: terminal\nconnection:\n  type: ssh\n  host: a\n  env:\n    id: nested\n";
        let out = replace_top_level_id(yaml, "new-dev").unwrap();
        assert!(out.contains("# header comment"));
        assert!(out.contains("id: new-dev # keep me"));
        assert!(out.contains("    id: nested"));
        assert!(!out.contains("id: old-dev"));
        assert!(replace_top_level_id("kind: terminal\n", "x").is_none());
    }

    #[test]
    fn patches_update_scalars_and_keep_man_style_comments() {
        let yaml = r#"# ============================================================================
# Dotterm Profile — SSH 远程连接
# ============================================================================
schema_version: 1
id: dev
kind: terminal
name: SSH

connection:
  type: ssh
  host: example.com
  # 目标端口（默认 22；范围 1–65535）
  port: 22 # inline port note
  username: user
  auth:
    method: agent
    # private_key: ~/.ssh/id_ed25519
    # passphrase_secret: ssh passphrase
  known_hosts:
    policy: accept-new
    # path: ~/.ssh/known_hosts

# tail comment
"#;
        let form = ConnectionForm {
            name: "开发服务器".into(),
            host: "dev.example.com".into(),
            port: "2222".into(),
            username: "deploy".into(),
            auth_method: "private_key".into(),
            private_key: "~/.ssh/id_ed25519".into(),
            passphrase_secret: "secret://ssh/dev/passphrase".into(),
            password_secret: String::new(),
            known_hosts_policy: "strict".into(),
            known_hosts_path: "~/.ssh/known_hosts_custom".into(),
            icon: "ubuntu".into(),
            icon_color: "#112233".into(),
            tags: "work, linux".into(),
            ..ConnectionForm::from_template(ConnectionKind::Ssh)
        };
        let out = form.apply_to_existing(yaml);
        assert!(out.contains("# Dotterm Profile — SSH 远程连接"));
        assert!(out.contains("# 目标端口（默认 22；范围 1–65535）"));
        assert!(out.contains("port: 2222 # inline port note"));
        assert!(out.contains("name: 开发服务器"));
        assert!(out.contains("  host: dev.example.com"));
        assert!(out.contains("    method: private_key"));
        assert!(out.contains("    private_key: ~/.ssh/id_ed25519"));
        assert!(out.contains("    passphrase_secret: secret://ssh/dev/passphrase"));
        assert!(out.contains("    policy: strict"));
        assert!(out.contains("    path: ~/.ssh/known_hosts_custom"));
        assert!(out.contains("# tail comment"));
        assert!(out.contains("icon: ubuntu"));
        assert!(out.contains("icon_color: \"#112233\""));
        assert!(out.contains("tags: [work, linux]"));
        // Patched YAML must parse back to the expected values.
        let value: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(value["name"], "开发服务器");
        assert_eq!(value["connection"]["port"], 2222);
        assert_eq!(value["connection"]["auth"]["method"], "private_key");
        assert_eq!(value["connection"]["known_hosts"]["policy"], "strict");
        assert_eq!(value["tags"][1], "linux");
    }

    #[test]
    fn patches_remove_cleared_optional_fields_and_keep_comments() {
        let yaml = "schema_version: 1\nid: dev\nkind: terminal\nname: Dev\nconnection:\n  type: ssh\n  host: host\n  port: 22 # ported\n  username: bob\n  auth:\n    method: password\n    password_secret: secret://ssh/dev/password\n    passphrase_secret: secret://ssh/dev/passphrase\n  known_hosts:\n    policy: accept-new\n    path: ~/.ssh/known_hosts\n";
        let mut form = ConnectionForm::from_yaml(ConnectionKind::Ssh, yaml);
        form.auth_method = "agent".into();
        form.username.clear();
        form.port.clear();
        form.known_hosts_path.clear();
        let out = form.apply_to_existing(yaml);
        let value: Value = serde_yaml::from_str(&out).unwrap();
        assert!(value["connection"].get("port").is_none());
        assert!(value["connection"].get("username").is_none());
        assert!(value["connection"]["known_hosts"].get("path").is_none());
        // password_secret may stay (valid secret ref); passphrase_secret must
        // be removed for non-private-key auth (Core rejects it otherwise).
        assert!(value["connection"]["auth"].get("passphrase_secret").is_none());
        assert_eq!(value["connection"]["auth"]["method"], "agent");
        assert!(out.contains("schema_version: 1"));
    }

    #[test]
    fn patches_serial_fields_sequences_and_maps() {
        let yaml = "# serial header\nschema_version: 1\nid: board\nkind: terminal\nname: Serial\nconnection:\n  type: serial\n  device: COM3\n  baud_rate: 115200\n";
        let mut form = ConnectionForm::from_yaml(ConnectionKind::Serial, yaml);
        form.device = "COM9".into();
        form.baud_rate = "9600".into();
        form.data_bits = "7".into();
        form.parity = "even".into();
        form.stop_bits = "two".into();
        form.flow_control = "hardware".into();
        form.encoding = "utf-8".into();
        form.line_ending = "lf".into();
        let out = form.apply_to_existing(yaml);
        let value: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(value["connection"]["device"], "COM9");
        assert_eq!(value["connection"]["baud_rate"], 9600);
        assert_eq!(value["connection"]["data_bits"], 7);
        assert_eq!(value["connection"]["parity"], "even");
        assert_eq!(value["connection"]["stop_bits"], "two");
        assert_eq!(value["connection"]["flow_control"], "hardware");
        assert_eq!(value["connection"]["line_ending"], "lf");
        assert!(out.contains("# serial header"));

        // Local shell args/env list+map patching.
        let local = "# local header\nschema_version: 1\nid: sh\nkind: terminal\nname: Sh\nconnection:\n  type: local\n  shell:\n    preset: auto\n";
        let mut form = ConnectionForm::from_yaml(ConnectionKind::Local, local);
        form.shell_preset = "pwsh".into();
        form.shell_program = "pwsh.exe".into();
        form.shell_args = "-NoLogo\n-NoProfile".into();
        form.cwd = "~/projects".into();
        form.env = "EDITOR=nvim\nLANG=zh_CN.UTF-8".into();
        let out = form.apply_to_existing(local);
        let value: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(value["connection"]["shell"]["preset"], "pwsh");
        assert_eq!(value["connection"]["shell"]["program"], "pwsh.exe");
        assert_eq!(value["connection"]["shell"]["args"][0], "-NoLogo");
        assert_eq!(value["connection"]["shell"]["args"][1], "-NoProfile");
        assert_eq!(value["connection"]["cwd"], "~/projects");
        assert_eq!(value["connection"]["env"]["EDITOR"], "nvim");
        assert_eq!(value["connection"]["env"]["LANG"], "zh_CN.UTF-8");
        assert!(out.contains("# local header"));
        // Clearing env/args removes the keys again.
        form.shell_args.clear();
        form.env.clear();
        let out2 = form.apply_to_existing(&out);
        let value2: Value = serde_yaml::from_str(&out2).unwrap();
        assert!(value2["connection"]["shell"].get("args").is_none());
        assert!(value2["connection"].get("env").is_none());
        assert!(out2.contains("# local header"));
    }

    #[test]
    fn new_connection_yaml_is_schema_valid_and_keeps_template_comments() {
        // `dotterm-profile` is a dev-dependency; validate through Core's real
        // validator so every kind saved by the modal passes schema checks.
        for kind in ConnectionKind::ALL {
            let mut form = ConnectionForm::from_template(kind);
            form.name = match kind {
                ConnectionKind::Local => "本地开发".to_string(),
                ConnectionKind::Ssh => "开发服务器".to_string(),
                ConnectionKind::Wsl => "Ubuntu 24.04".to_string(),
                ConnectionKind::Serial => "开发板".to_string(),
                ConnectionKind::Telnet => "交换机".to_string(),
            };
            match kind {
                ConnectionKind::Ssh => {
                    form.host = "dev.example.com".into();
                    form.port = "2222".into();
                    form.username = "deploy".into();
                    form.auth_method = "private_key".into();
                    form.private_key = "~/.ssh/id_ed25519".into();
                }
                ConnectionKind::Serial => {
                    form.device = "COM3".into();
                    form.baud_rate = "9600".into();
                }
                ConnectionKind::Telnet => {
                    form.host = "10.0.0.2".into();
                    form.port = "2323".into();
                }
                ConnectionKind::Wsl => {
                    form.distro = "Ubuntu-24.04".into();
                }
                ConnectionKind::Local => {
                    form.shell_preset = "pwsh".into();
                    form.shell_args = "-NoLogo".into();
                }
            }
            form.validate().unwrap_or_else(|e| panic!("{kind:?} form invalid: {e:?}"));
            let id = suggest_connection_id(kind, &form.name, form.id_hint_endpoint(), &HashSet::new());
            assert!(validate_profile_id_full(&id), "{id}");
            let yaml = form.to_yaml_new(&id);
            assert!(yaml.contains("# ===="), "template header kept for {kind:?}");
            let report = dotterm_profile::validate_text(
                &yaml,
                dotterm_profile::Format::Yaml,
                &format!("{id}.yaml"),
                &dotterm_profile::SemanticContext::default(),
            );
            let errors: Vec<_> = report
                .diagnostics
                .iter()
                .filter(|d| d.severity == "error")
                .map(|d| format!("{}: {}", d.code, d.message))
                .collect();
            assert!(errors.is_empty(), "{kind:?} produced invalid YAML: {errors:#?}\n{yaml}");
        }
    }

    #[test]
    fn form_validation_rejects_invalid_values() {
        let mut form = ConnectionForm::from_template(ConnectionKind::Ssh);
        form.name.clear();
        assert_eq!(form.validate().unwrap_err().key, "connections.error.name_required");
        form.name = "Dev".into();
        form.host.clear();
        assert_eq!(form.validate().unwrap_err().key, "connections.error.host_required");
        form.host = "example.com".into();
        form.port = "99999".into();
        assert_eq!(form.validate().unwrap_err().key, "connections.error.port_invalid");
        form.port = "22".into();
        form.icon = "nope".into();
        assert_eq!(form.validate().unwrap_err().key, "connections.error.icon_invalid");
        form.icon = "custom:logo_1".into();
        form.icon_color = "red".into();
        assert_eq!(form.validate().unwrap_err().key, "connections.error.color_invalid");
        form.icon_color = "#112233".into();
        form.auth_method = "private_key".into();
        form.private_key.clear();
        assert_eq!(form.validate().unwrap_err().key, "connections.error.private_key_required");
        form.private_key = "~/.ssh/id_ed25519".into();
        form.passphrase_secret = "hunter2".into();
        assert_eq!(form.validate().unwrap_err().key, "connections.error.secret_invalid");
        form.passphrase_secret = "secret://ssh/dev/passphrase".into();
        form.validate().unwrap();
        form.auth_method = "password".into();
        form.password_secret.clear();
        assert_eq!(form.validate().unwrap_err().key, "connections.error.password_secret_required");
        form.password_secret = "secret://ssh/dev/password".into();
        form.validate().unwrap();

        let mut serial = ConnectionForm::from_template(ConnectionKind::Serial);
        serial.device.clear();
        assert_eq!(serial.validate().unwrap_err().key, "connections.error.device_required");
        serial.device = "COM3".into();
        serial.baud_rate = "abc".into();
        assert_eq!(serial.validate().unwrap_err().key, "connections.error.baud_invalid");
        serial.baud_rate.clear();
        // Empty baud falls back to 115200 (Core schema requires > 0).
        serial.validate().unwrap();
        assert_eq!(serial.effective_baud_rate(), "115200");
        assert_eq!(
            serial.patches().iter().find(|p| p.path == "connection.baud_rate").unwrap().value,
            PatchValue::Number("115200".into())
        );
        serial.data_bits = "9".into();
        assert_eq!(serial.validate().unwrap_err().key, "connections.error.data_bits_invalid");
        serial.data_bits = "8".into();
        serial.encoding = "gbk".into();
        assert_eq!(serial.validate().unwrap_err().key, "connections.error.encoding_invalid");

        let mut wsl = ConnectionForm::from_template(ConnectionKind::Wsl);
        wsl.shell_preset = "powershell".into();
        assert_eq!(wsl.validate().unwrap_err().key, "connections.error.shell_preset_invalid");
        wsl.shell_preset = "auto".into();
        wsl.shell_args = "--login".into();
        assert_eq!(wsl.validate().unwrap_err().key, "connections.error.shell_args_require_shell");

        let mut local = ConnectionForm::from_template(ConnectionKind::Local);
        local.shell_preset.clear();
        local.shell_program.clear();
        assert_eq!(local.validate().unwrap_err().key, "connections.error.shell_required");
        local.shell_program = "bash".into();
        local.env = "NOT_A_PAIR".into();
        assert_eq!(local.validate().unwrap_err().key, "connections.error.env_invalid");
    }

    #[test]
    fn scalar_quoting_is_safe_for_yaml() {
        assert_eq!(yaml_scalar("example.com"), "example.com");
        assert_eq!(yaml_scalar("utf-8"), "utf-8");
        assert_eq!(yaml_scalar("~/.ssh/id_ed25519"), "~/.ssh/id_ed25519");
        assert_eq!(yaml_scalar("New Profile"), "New Profile");
        assert_eq!(yaml_scalar("#112233"), "\"#112233\"");
        assert_eq!(yaml_scalar("true"), "\"true\"");
        assert_eq!(yaml_scalar("123"), "\"123\"");
        assert_eq!(yaml_scalar("a: b"), "\"a: b\"");
        assert_eq!(yaml_scalar("C:\\Windows\\System32"), "\"C:\\\\Windows\\\\System32\"");
        assert_eq!(yaml_scalar("-NoLogo"), "\"-NoLogo\"");
        assert_eq!(yaml_scalar(""), "\"\"");
        assert_eq!(yaml_scalar_kind("22", true), "22");
    }

    #[test]
    fn patches_insert_missing_parent_mappings_and_preserve_crlf() {
        // Minimal SSH profile without auth / known_hosts blocks: saving the
        // modal must create the missing nested mappings.
        let yaml = "schema_version: 1\r\nid: mini\r\nkind: terminal\r\nname: Mini\r\nconnection:\r\n  type: ssh\r\n  host: old.example.com\r\n";
        let mut form = ConnectionForm::from_yaml(ConnectionKind::Ssh, yaml);
        form.host = "new.example.com".into();
        form.auth_method = "private_key".into();
        form.private_key = "~/.ssh/id_ed25519".into();
        form.known_hosts_policy = "strict".into();
        form.known_hosts_path = "~/.ssh/known_hosts_custom".into();
        let out = form.apply_to_existing(yaml);
        assert!(out.contains("host: new.example.com\r\n"));
        assert!(out.contains("  auth:\r\n    method: private_key\r\n"));
        assert!(out.contains("    private_key: ~/.ssh/id_ed25519\r\n"));
        assert!(out.contains("  known_hosts:\r\n    policy: strict\r\n"));
        assert!(out.contains("    path: ~/.ssh/known_hosts_custom\r\n"));
        let value: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(value["connection"]["auth"]["method"], "private_key");
        assert_eq!(value["connection"]["known_hosts"]["policy"], "strict");

        // Local profile without a shell block gets one created.
        let local = "schema_version: 1\nid: sh\nkind: terminal\nname: Sh\nconnection:\n  type: local\n";
        let mut form = ConnectionForm::from_yaml(ConnectionKind::Local, local);
        form.shell_preset = "pwsh".into();
        form.shell_args = "-NoLogo".into();
        let out = form.apply_to_existing(local);
        let value: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(value["connection"]["shell"]["preset"], "pwsh");
        assert_eq!(value["connection"]["shell"]["args"][0], "-NoLogo");
    }

    #[test]
    fn flow_style_documents_fall_back_to_commentless_rebuild() {
        let yaml = "{schema_version: 1, id: flow, kind: terminal, name: Flow, connection: {type: ssh, host: old.example.com}}";
        let mut form = ConnectionForm::from_yaml(ConnectionKind::Ssh, yaml);
        form.host = "new.example.com".into();
        let out = form.apply_to_existing(yaml);
        let value: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(value["connection"]["host"], "new.example.com");
        assert_eq!(value["id"], "flow");
        // Malformed input is never destroyed.
        let broken = ": not yaml : [";
        assert_eq!(form.apply_to_existing(broken), broken);
    }

    #[test]
    fn local_and_wsl_forms_build_schema_valid_profiles() {
        for kind in [ConnectionKind::Local, ConnectionKind::Wsl] {
            let mut form = ConnectionForm::from_template(kind);
            form.name = "Shell".into();
            form.shell_preset = "pwsh".into();
            if kind == ConnectionKind::Wsl {
                form.shell_preset = "bash".into();
                form.shell_args = "-l".into();
                form.distro = "Ubuntu-24.04".into();
            } else {
                form.shell_args = "-NoLogo".into();
            }
            form.cwd = "~/projects".into();
            form.env = "EDITOR=nvim".into();
            form.validate().unwrap();
            let yaml = form.to_yaml_new("shell-test");
            let report = dotterm_profile::validate_text(
                &yaml,
                dotterm_profile::Format::Yaml,
                "shell-test.yaml",
                &dotterm_profile::SemanticContext::default(),
            );
            assert!(
                !report.has_errors(),
                "{kind:?} invalid: {:#?}\n{yaml}",
                report.diagnostics
            );
        }
    }

    #[test]
    fn connections_locale_keys_exist_in_both_locales() {
        fn flatten(value: &Value, prefix: &str, out: &mut HashSet<String>) {
            match value {
                Value::Mapping(map) => {
                    for (k, v) in map {
                        let Some(key) = k.as_str() else { continue };
                        let full = if prefix.is_empty() {
                            key.to_string()
                        } else {
                            format!("{prefix}.{key}")
                        };
                        flatten(v, &full, out);
                    }
                }
                Value::Null => {}
                _ => {
                    out.insert(prefix.to_string());
                }
            }
        }
        fn keys(yaml: &str) -> HashSet<String> {
            let value: Value = serde_yaml::from_str(yaml).unwrap();
            let mut out = HashSet::new();
            flatten(&value, "", &mut out);
            out
        }
        let zh = keys(include_str!("../locales/zh-CN.yaml"));
        let en = keys(include_str!("../locales/en-US.yaml"));

        let mut required: Vec<String> = Vec::new();
        for field in FormField::ALL {
            required.push(field.label_key().to_string());
            let hint = field.hint_key();
            if !hint.is_empty() {
                required.push(hint.to_string());
            }
        }
        for tab in ConnectionTab::ALL {
            required.push(tab.label_key().to_string());
        }
        for kind in ConnectionKind::ALL {
            required.push(format!("connections.kind.{}", kind.as_str()));
        }
        for badge in ["ssh", "serial", "telnet"] {
            required.push(format!("connections.badge.{badge}"));
        }
        for method in AUTH_METHODS {
            required.push(format!("connections.option.auth_{}", method.replace('-', "_")));
        }
        for policy in KNOWN_HOSTS_POLICIES {
            required.push(format!(
                "connections.option.known_hosts_{}",
                policy.replace('-', "_")
            ));
        }
        for parity in PARITIES {
            required.push(format!("connections.option.parity_{parity}"));
        }
        for bits in STOP_BITS {
            required.push(format!("connections.option.stop_bits_{bits}"));
        }
        for flow in FLOW_CONTROLS {
            required.push(format!("connections.option.flow_{flow}"));
        }
        for ending in LINE_ENDINGS {
            required.push(format!("connections.option.line_ending_{ending}"));
        }
        for preset in LOCAL_SHELL_PRESETS.iter().chain(WSL_SHELL_PRESETS) {
            required.push(format!("connections.option.shell_{}", preset.replace('-', "_")));
        }
        for key in [
            "title",
            "filter_placeholder",
            "new",
            "group_ungrouped",
            "group_pc",
            "group_ssh_config",
            "group_wsl",
            "group_serial",
            "group_auto",
            "group_builtin",
            "empty",
            "no_matching",
            "read_only_hint",
            "launch",
            "edit",
            "duplicate",
            "delete",
            "modal_new_title",
            "modal_edit_title",
            "type_heading",
            "cancel",
            "save",
            "saving",
            "keep",
            "copy_name",
            "created",
            "saved",
            "copied",
            "deleted",
            "validation_warning",
            "secret_set",
            "secret_not_set",
            "delete_confirm",
            "delete_confirm_hint",
        ] {
            required.push(format!("connections.{key}"));
        }
        for key in [
            "name_required",
            "icon_invalid",
            "color_invalid",
            "host_required",
            "port_invalid",
            "auth_invalid",
            "private_key_required",
            "password_secret_required",
            "secret_invalid",
            "known_hosts_policy_invalid",
            "device_required",
            "baud_invalid",
            "data_bits_invalid",
            "parity_invalid",
            "stop_bits_invalid",
            "flow_control_invalid",
            "line_ending_invalid",
            "encoding_invalid",
            "shell_preset_invalid",
            "shell_required",
            "shell_args_require_shell",
            "env_invalid",
            "id_invalid",
            "already_exists",
            "revision_conflict",
            "read_only",
            "save_failed_code",
            "delete_failed",
            "core_offline",
            "unsupported_kind",
        ] {
            required.push(format!("connections.error.{key}"));
        }
        for key in &required {
            assert!(zh.contains(key), "missing zh-CN locale key: {key}");
            assert!(en.contains(key), "missing en-US locale key: {key}");
        }
    }

    fn populated_form(kind: ConnectionKind) -> ConnectionForm {
        let mut form = ConnectionForm::from_template(kind);
        form.name = "Roundtrip".into();
        form.tags = "work, ops".into();
        form.icon = "server".into();
        form.icon_color = "#A1B2C3".into();
        match kind {
            ConnectionKind::Ssh => {
                form.host = "rt.example.com".into();
                form.port = "2200".into();
                form.username = "deploy".into();
                form.auth_method = "private_key".into();
                form.private_key = "~/.ssh/id_rsa_rt".into();
                form.passphrase_secret = "secret://ssh/rt/passphrase".into();
                form.password_secret = "secret://ssh/rt/password".into();
                form.known_hosts_policy = "strict".into();
                form.known_hosts_path = "~/.ssh/known_hosts_rt".into();
            }
            ConnectionKind::Local => {
                form.shell_preset = "pwsh".into();
                form.shell_program = "pwsh.exe".into();
                form.shell_args = "-NoLogo\n-NoProfile".into();
                form.cwd = "~/projects".into();
                form.env = "EDITOR=nvim\nLANG=zh_CN.UTF-8".into();
            }
            ConnectionKind::Wsl => {
                form.distro = "Ubuntu-24.04".into();
                form.username = "dev".into();
                form.shell_preset = "bash".into();
                form.shell_program = "/bin/bash".into();
                form.shell_args = "-l".into();
                form.cwd = "~/wsl-projects".into();
                form.env = "EDITOR=vim".into();
            }
            ConnectionKind::Serial => {
                form.device = "COM7".into();
                form.baud_rate = "57600".into();
                form.data_bits = "7".into();
                form.parity = "even".into();
                form.stop_bits = "two".into();
                form.flow_control = "hardware".into();
                form.encoding = "utf-8".into();
                form.line_ending = "lf".into();
            }
            ConnectionKind::Telnet => {
                form.host = "10.0.0.9".into();
                form.port = "2323".into();
                form.encoding = "utf-8".into();
            }
        }
        form
    }

    fn assert_schema_valid(yaml: &str, name: &str) {
        let report = dotterm_profile::validate_text(
            yaml,
            dotterm_profile::Format::Yaml,
            name,
            &dotterm_profile::SemanticContext::default(),
        );
        let errors: Vec<_> = report
            .diagnostics
            .iter()
            .filter(|d| d.severity == "error")
            .map(|d| format!("{}: {}", d.code, d.message))
            .collect();
        assert!(errors.is_empty(), "{name} produced invalid YAML: {errors:#?}\n{yaml}");
    }

    #[test]
    fn modal_tabs_only_expose_supported_fields() {
        use ConnectionTab::*;
        assert_eq!(tabs_for_kind(ConnectionKind::Local), &[General]);
        assert_eq!(
            tabs_for_kind(ConnectionKind::Ssh),
            &[General, Auth, Security]
        );
        assert_eq!(
            tabs_for_kind(ConnectionKind::Wsl),
            &[General, Environment]
        );
        assert_eq!(
            tabs_for_kind(ConnectionKind::Serial),
            &[General, SerialParams]
        );
        assert_eq!(
            tabs_for_kind(ConnectionKind::Telnet),
            &[General, Connection]
        );

        for kind in ConnectionKind::ALL {
            let tabs = tabs_for_kind(kind);
            assert_eq!(tabs[0], General, "{kind:?} starts on General");
            let mut seen: HashSet<FormField> = HashSet::new();
            for tab in tabs {
                let fields = fields_for_tab(kind, *tab);
                assert!(!fields.is_empty(), "{kind:?}/{tab:?} must not be empty");
                for field in fields {
                    assert!(!BASE_FIELDS.contains(field), "{field:?} is left-column only");
                    assert!(seen.insert(*field), "{kind:?} duplicates {field:?}");
                    assert_eq!(tab_for_field(kind, *field), Some(*tab));
                }
            }
            for base in BASE_FIELDS {
                assert_eq!(tab_for_field(kind, *base), Some(General));
                assert!(!seen.contains(base));
            }
            assert_eq!(fields_for_kind(kind).len(), BASE_FIELDS.len() + seen.len());
        }

        // Unsupported Tabby fields/tabs are never modelled for a kind.
        assert_eq!(tab_for_field(ConnectionKind::Local, FormField::Host), None);
        assert_eq!(tab_for_field(ConnectionKind::Local, FormField::Username), None);
        assert_eq!(tab_for_field(ConnectionKind::Ssh, FormField::Distro), None);
        assert_eq!(tab_for_field(ConnectionKind::Ssh, FormField::ShellPreset), None);
        assert_eq!(tab_for_field(ConnectionKind::Wsl, FormField::Host), None);
        assert_eq!(tab_for_field(ConnectionKind::Wsl, FormField::Device), None);
        assert_eq!(tab_for_field(ConnectionKind::Serial, FormField::Host), None);
        assert_eq!(tab_for_field(ConnectionKind::Telnet, FormField::Username), None);
        assert_eq!(tab_for_field(ConnectionKind::Telnet, FormField::LineEnding), None);
        assert_eq!(
            tab_for_field(ConnectionKind::Telnet, FormField::KnownHostsPolicy),
            None
        );

        for field in FormField::ALL {
            assert!(
                ConnectionKind::ALL
                    .iter()
                    .any(|kind| fields_for_kind(*kind).contains(field)),
                "field {field:?} is not rendered by any connection type"
            );
            let has_input = FormField::INPUT_FIELDS.contains(field);
            assert_eq!(has_input, !field.is_choice(), "{field:?}");
        }
        let choice_count = FormField::ALL
            .iter()
            .filter(|field| field.is_choice())
            .count();
        assert_eq!(FormField::INPUT_FIELDS.len(), FormField::ALL.len() - choice_count);
    }

    #[test]
    fn validation_errors_locate_field_tab() {
        use ConnectionTab::*;

        let mut ssh = ConnectionForm::from_template(ConnectionKind::Ssh);
        ssh.name.clear();
        let err = ssh.validate().unwrap_err();
        assert_eq!(err.field, FormField::Name);
        assert_eq!(tab_for_field(ssh.kind, err.field), Some(General));

        let mut ssh = populated_form(ConnectionKind::Ssh);
        ssh.private_key.clear();
        let err = ssh.validate().unwrap_err();
        assert_eq!(err.field, FormField::PrivateKey);
        assert_eq!(tab_for_field(ssh.kind, err.field), Some(Auth));

        let mut ssh = populated_form(ConnectionKind::Ssh);
        ssh.password_secret = "plaintext".into();
        let err = ssh.validate().unwrap_err();
        assert_eq!(err.field, FormField::PasswordSecret);
        assert_eq!(tab_for_field(ssh.kind, err.field), Some(Auth));

        let mut ssh = populated_form(ConnectionKind::Ssh);
        ssh.known_hosts_policy = "insecure".into();
        let err = ssh.validate().unwrap_err();
        assert_eq!(err.field, FormField::KnownHostsPolicy);
        assert_eq!(tab_for_field(ssh.kind, err.field), Some(Security));

        let mut wsl = ConnectionForm::from_template(ConnectionKind::Wsl);
        wsl.env = "NOT_A_PAIR".into();
        let err = wsl.validate().unwrap_err();
        assert_eq!(err.field, FormField::Env);
        assert_eq!(tab_for_field(wsl.kind, err.field), Some(Environment));

        let mut serial = ConnectionForm::from_template(ConnectionKind::Serial);
        serial.baud_rate = "abc".into();
        let err = serial.validate().unwrap_err();
        assert_eq!(err.field, FormField::BaudRate);
        assert_eq!(tab_for_field(serial.kind, err.field), Some(SerialParams));

        let mut telnet = ConnectionForm::from_template(ConnectionKind::Telnet);
        telnet.encoding = "gbk".into();
        let err = telnet.validate().unwrap_err();
        assert_eq!(err.field, FormField::Encoding);
        assert_eq!(tab_for_field(telnet.kind, err.field), Some(Connection));
    }

    #[test]
    fn every_form_field_round_trips_through_field_text() {
        // Each retained FormField must map 1:1 to a ConnectionForm field, so
        // hidden-tab drafts and validation focus can never write the wrong slot.
        let mut form = ConnectionForm::from_template(ConnectionKind::Ssh);
        for (idx, field) in FormField::ALL.iter().enumerate() {
            let value = format!("v{idx}-{}", field.label_key());
            form.set_field_text(*field, value.clone());
            assert_eq!(form.field_text(*field), value, "{field:?} text mapping");
        }
    }

    #[test]
    fn retained_fields_roundtrip_per_kind_with_yaml_and_validation() {
        for kind in ConnectionKind::ALL {
            let form = populated_form(kind);
            form.validate()
                .unwrap_or_else(|e| panic!("{kind:?} form invalid: {e:?}"));
            let id = format!("rt-{}", kind.as_str());
            let yaml = form.to_yaml_new(&id);
            assert_schema_valid(&yaml, &format!("{id}.yaml"));
            let value: Value = serde_yaml::from_str(&yaml).unwrap();
            assert_eq!(value["name"], "Roundtrip");
            assert_eq!(value["icon"], "server");
            assert_eq!(value["icon_color"], "#A1B2C3");
            assert_eq!(value["tags"][0], "work");
            assert_eq!(value["tags"][1], "ops");

            let mut expected = form.clone();
            expected.id = id.clone();
            let parsed = ConnectionForm::from_yaml(kind, &yaml);
            assert_eq!(parsed, expected, "{kind:?} new-config roundtrip");
            assert_eq!(parsed.field_text(FormField::Id), id);

            // Edit path: applying the form to the documented template preserves
            // comments and round-trips every retained field through from_yaml.
            let template = new_connection_template(&id, kind.as_str());
            let edited = form.apply_to_existing(&template);
            assert!(edited.contains("# ===="), "{kind:?} template header kept");
            assert_schema_valid(&edited, &format!("{id}-edited.yaml"));
            let parsed_edit = ConnectionForm::from_yaml(kind, &edited);
            assert_eq!(parsed_edit, expected, "{kind:?} edit roundtrip");
            let edit_value: Value = serde_yaml::from_str(&edited).unwrap();
            let conn = &edit_value["connection"];

            match kind {
                ConnectionKind::Ssh => {
                    assert_eq!(conn["host"], "rt.example.com");
                    assert_eq!(conn["port"], 2200);
                    assert_eq!(conn["username"], "deploy");
                    assert_eq!(conn["auth"]["method"], "private_key");
                    assert_eq!(conn["auth"]["private_key"], "~/.ssh/id_rsa_rt");
                    assert_eq!(conn["auth"]["passphrase_secret"], "secret://ssh/rt/passphrase");
                    assert_eq!(conn["auth"]["password_secret"], "secret://ssh/rt/password");
                    assert_eq!(conn["known_hosts"]["policy"], "strict");
                    assert_eq!(conn["known_hosts"]["path"], "~/.ssh/known_hosts_rt");
                }
                ConnectionKind::Local => {
                    assert_eq!(conn["shell"]["preset"], "pwsh");
                    assert_eq!(conn["shell"]["program"], "pwsh.exe");
                    assert_eq!(conn["shell"]["args"][0], "-NoLogo");
                    assert_eq!(conn["shell"]["args"][1], "-NoProfile");
                    assert_eq!(conn["cwd"], "~/projects");
                    assert_eq!(conn["env"]["EDITOR"], "nvim");
                    assert_eq!(conn["env"]["LANG"], "zh_CN.UTF-8");
                }
                ConnectionKind::Wsl => {
                    assert_eq!(conn["distro"], "Ubuntu-24.04");
                    assert_eq!(conn["username"], "dev");
                    assert_eq!(conn["shell"]["preset"], "bash");
                    assert_eq!(conn["shell"]["program"], "/bin/bash");
                    assert_eq!(conn["shell"]["args"][0], "-l");
                    assert_eq!(conn["cwd"], "~/wsl-projects");
                    assert_eq!(conn["env"]["EDITOR"], "vim");
                }
                ConnectionKind::Serial => {
                    assert_eq!(conn["device"], "COM7");
                    assert_eq!(conn["baud_rate"], 57600);
                    assert_eq!(conn["data_bits"], 7);
                    assert_eq!(conn["parity"], "even");
                    assert_eq!(conn["stop_bits"], "two");
                    assert_eq!(conn["flow_control"], "hardware");
                    assert_eq!(conn["encoding"], "utf-8");
                    assert_eq!(conn["line_ending"], "lf");
                }
                ConnectionKind::Telnet => {
                    assert_eq!(conn["host"], "10.0.0.9");
                    assert_eq!(conn["port"], 2323);
                    assert_eq!(conn["encoding"], "utf-8");
                }
            }
        }
    }

    #[test]
    fn unsupported_telnet_fields_are_never_written() {
        let mut form = populated_form(ConnectionKind::Telnet);
        form.username = "ignored".into();
        form.line_ending = "crlf".into();
        form.known_hosts_policy = "strict".into();
        form.validate().unwrap();
        let yaml = form.to_yaml_new("rt-telnet");
        let value: Value = serde_yaml::from_str(&yaml).unwrap();
        let conn = &value["connection"];
        assert!(conn.get("username").is_none());
        assert!(conn.get("line_ending").is_none());
        assert!(conn.get("known_hosts").is_none());
        let parsed = ConnectionForm::from_yaml(ConnectionKind::Telnet, &yaml);
        assert!(parsed.username.is_empty());
        assert_eq!(parsed.line_ending, "auto");
        assert_eq!(parsed.known_hosts_policy, "accept-new");
    }

    #[test]
    fn clearing_optional_fields_removes_keys_for_every_kind() {
        // SSH: cleared optional fields are removed, required host stays.
        let yaml = populated_form(ConnectionKind::Ssh).to_yaml_new("rt-ssh");
        let mut form = ConnectionForm::from_yaml(ConnectionKind::Ssh, &yaml);
        form.host = "other.example.com".into();
        form.port.clear();
        form.username.clear();
        form.auth_method = "agent".into();
        form.private_key.clear();
        form.passphrase_secret.clear();
        form.password_secret.clear();
        form.known_hosts_path.clear();
        form.tags.clear();
        form.icon.clear();
        form.icon_color.clear();
        let out = form.apply_to_existing(&yaml);
        assert_schema_valid(&out, "rt-ssh-cleared.yaml");
        let value: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(value["connection"]["host"], "other.example.com");
        assert!(value["connection"].get("port").is_none());
        assert!(value["connection"].get("username").is_none());
        assert!(value["connection"]["auth"].get("private_key").is_none());
        assert!(value["connection"]["auth"].get("passphrase_secret").is_none());
        assert!(value["connection"]["auth"].get("password_secret").is_none());
        assert!(value["connection"]["known_hosts"].get("path").is_none());
        assert!(value.get("tags").is_none());
        assert!(value.get("icon").is_none());
        assert!(value.get("icon_color").is_none());

        // Serial: cleared framing keys are removed; empty baud falls back to 115200.
        let yaml = populated_form(ConnectionKind::Serial).to_yaml_new("rt-serial");
        let mut form = ConnectionForm::from_yaml(ConnectionKind::Serial, &yaml);
        form.baud_rate.clear();
        form.data_bits.clear();
        form.parity.clear();
        form.stop_bits.clear();
        form.flow_control.clear();
        form.encoding.clear();
        form.line_ending.clear();
        let out = form.apply_to_existing(&yaml);
        assert_schema_valid(&out, "rt-serial-cleared.yaml");
        let value: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(value["connection"]["baud_rate"], 115200);
        for key in ["data_bits", "parity", "stop_bits", "flow_control", "encoding", "line_ending"] {
            assert!(value["connection"].get(key).is_none(), "{key} removed");
        }

        // Local/WSL: clearing args/env/cwd/program removes keys, preset remains.
        for kind in [ConnectionKind::Local, ConnectionKind::Wsl] {
            let id = format!("rt-{}", kind.as_str());
            let yaml = populated_form(kind).to_yaml_new(&id);
            let mut form = ConnectionForm::from_yaml(kind, &yaml);
            form.shell_args.clear();
            form.cwd.clear();
            form.env.clear();
            form.shell_program.clear();
            form.shell_preset = "auto".into();
            let out = form.apply_to_existing(&yaml);
            assert_schema_valid(&out, &format!("{id}-cleared.yaml"));
            let value: Value = serde_yaml::from_str(&out).unwrap();
            assert_eq!(value["connection"]["shell"]["preset"], "auto");
            assert!(value["connection"]["shell"].get("program").is_none());
            assert!(value["connection"]["shell"].get("args").is_none());
            assert!(value["connection"].get("cwd").is_none());
            assert!(value["connection"].get("env").is_none());
        }
    }

    #[test]
    fn parser_helpers_handle_tags_args_and_env() {
        assert_eq!(parse_tags(" work, linux,，work "), vec!["work", "linux"]);
        assert_eq!(parse_args_lines(" -NoLogo\n\n -NoProfile \n"), vec!["-NoLogo", "-NoProfile"]);
        assert_eq!(
            parse_env_lines("EDITOR=nvim\n# comment\nPATH=C:\\Windows;=x").unwrap(),
            vec![
                ("EDITOR".to_string(), "nvim".to_string()),
                ("PATH".to_string(), "C:\\Windows;=x".to_string())
            ]
        );
        assert!(parse_env_lines("NO_EQUALS").is_err());
        assert!(parse_env_lines("=value").is_err());
        assert!(is_valid_secret_ref("secret://ssh/dev/password"));
        assert!(!is_valid_secret_ref("secret://ssh/dev"));
        assert!(!is_valid_secret_ref("hunter2"));
        assert!(is_valid_hex_color("#A1B2C3"));
        assert!(is_valid_hex_color("#A1B2C380"));
        assert!(!is_valid_hex_color("A1B2C3"));
    }
}
