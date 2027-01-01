//! MCP server settings model, parsing, form conversion and validation.

use serde_yaml::Value;

use super::yaml_patch::{list_to_text, text_to_list};

pub const DEFAULT_MCP_BIND: &str = "127.0.0.1:8787";
pub const DEFAULT_MCP_HTTP_ALLOW: &[&str] = &["127.0.0.1/32", "::1/128"];

/// Split an `IP:PORT` bind string into editable host and port fields.
pub fn split_mcp_bind(raw: &str) -> (String, String) {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix('[') {
        if let Some((host, tail)) = rest.split_once("]:") {
            return (format!("[{host}]"), tail.to_string());
        }
    }
    if let Some((host, port)) = raw.rsplit_once(':') {
        if !host.contains(':') {
            return (host.to_string(), port.to_string());
        }
    }
    (raw.to_string(), String::new())
}

/// Combine edited host/port fields into the `mcp_server.http.bind` value.
pub fn join_mcp_bind(ip: &str, port: &str) -> String {
    let ip = ip.trim();
    let port = port.trim();
    if ip.is_empty() && port.is_empty() {
        return String::new();
    }
    if ip.contains(':') && !ip.starts_with('[') {
        format!("[{ip}]:{port}")
    } else if port.is_empty() {
        ip.to_string()
    } else {
        format!("{ip}:{port}")
    }
}

/// Mask an MCP token showing only the first/last 4 characters.
pub fn masked_mcp_token(token: &str) -> String {
    let trimmed = token.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "••••••••".to_string();
    }
    let head: String = chars.iter().take(4).collect();
    let tail: String = chars.iter().rev().take(4).collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{head}••••••••{tail}")
}

/// Build the copy-ready Streamable HTTP MCP client JSON configuration
/// (`mcpServers` format).
pub fn mcp_install_config_json(bind: &str, token: &str) -> String {
    let url = format!("http://{}/mcp", bind.trim());
    let value = serde_json::json!({
        "mcpServers": {
            (rabby_brand::SLUG): {
                "type": "http",
                "url": url,
                "headers": {
                    "Authorization": format!("Bearer {}", token.trim()),
                }
            }
        }
    });
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

/// Build the copy-ready stdio MCP client JSON configuration (`mcpServers`
/// format). The external MCP host launches `rabby mcp --json` as a child
/// process (explicit `--json` selects stdio MCP mode; Core is never started);
/// no token, bind address or listener is involved.
pub fn mcp_stdio_config_json() -> String {
    let value = serde_json::json!({
        "mcpServers": {
            (rabby_brand::SLUG): {
                "command": rabby_brand::CLI_BIN,
                "args": ["mcp", "--json"]
            }
        }
    });
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

/// Tool permission groups, covering all 16 canonical MCP operations
/// (`crates/profile/src/operations.rs`). Each group is toggled as a single
/// switch in the GUI instead of per-tool allow/deny lists.
///
/// Order is stable and used as the group index in [`McpForm::tool_groups`].
pub const MCP_TOOL_GROUPS: &[McpToolGroup] = &[
    McpToolGroup {
        id: "session",
        label_key: "settings.mcp.groups.session",
        desc_key: "settings.mcp.groups.session_desc",
        tools: &[
            "terminal_status",
            "session_open",
            "session_list",
            "session_focus",
            "session_reconnect",
            "session_close",
            "session_resize",
            "session_snapshot",
            "session_wait",
            "session_read",
            "session_history",
            "session_stats",
            "session_logging",
        ],
    },
    McpToolGroup {
        id: "input",
        label_key: "settings.mcp.groups.input",
        desc_key: "settings.mcp.groups.input_desc",
        tools: &["session_input", "command_run"],
    },
    McpToolGroup {
        id: "config_read",
        label_key: "settings.mcp.groups.config_read",
        desc_key: "settings.mcp.groups.config_read_desc",
        tools: &["profile_list", "profile_show", "profile_validate"],
    },
    McpToolGroup {
        id: "config_write",
        label_key: "settings.mcp.groups.config_write",
        desc_key: "settings.mcp.groups.config_write_desc",
        tools: &["profile_save"],
    },
    McpToolGroup {
        id: "logs",
        label_key: "settings.mcp.groups.logs",
        desc_key: "settings.mcp.groups.logs_desc",
        // Additionally gated by mcp_server.log_access.enabled (default off).
        tools: &["log_list", "log_read", "log_search"],
    },
];

/// One tool-permission group (switch in the GUI, expanded to tool names in
/// `mcp_server.permissions.tools.allow` / `deny`).
#[derive(Debug, Clone, Copy)]
pub struct McpToolGroup {
    pub id: &'static str,
    pub label_key: &'static str,
    pub desc_key: &'static str,
    pub tools: &'static [&'static str],
}

/// Derive per-group switch states from a parsed `McpSettingsData` permissions
/// policy. A group is "on" when every tool in the group is allowed by the
/// effective policy; this mirrors `PermissionPolicy::check` precedence
/// (deny > non-empty allow whitelist > default).
pub fn mcp_group_states(data: &McpSettingsData) -> Vec<bool> {
    let allow = &data.permissions.tools_allow;
    let deny = &data.permissions.tools_deny;
    let allow_active = allow.iter().any(|e| !e.trim().is_empty());
    MCP_TOOL_GROUPS
        .iter()
        .map(|group| {
            group.tools.iter().all(|tool| {
                let matches = |list: &[String]| {
                    list.iter().any(|entry| {
                        rabby_profile::find_operation(entry)
                            .is_some_and(|op| op.tool == *tool)
                    })
                };
                if matches(deny) {
                    return false;
                }
                if allow_active {
                    matches(allow)
                } else {
                    !data.permissions.default_deny
                }
            })
        })
        .collect()
}

pub const DEFAULT_MCP_MAX_BODY_BYTES: u64 = 2 * 1024 * 1024;
pub const MIN_MCP_MAX_BODY_BYTES: u64 = 1024;
pub const MAX_MCP_MAX_BODY_BYTES: u64 = 16 * 1024 * 1024;
pub const DEFAULT_MCP_MAX_CONCURRENT_REQUESTS: u32 = 32;
pub const MIN_MCP_MAX_CONCURRENT_REQUESTS: u32 = 1;
pub const MAX_MCP_MAX_CONCURRENT_REQUESTS: u32 = 1024;
pub const DEFAULT_MCP_REQUEST_TIMEOUT_MS: u64 = 120_000;
pub const MIN_MCP_REQUEST_TIMEOUT_MS: u64 = 1_000;
pub const MAX_MCP_REQUEST_TIMEOUT_MS: u64 = 600_000;
pub const DEFAULT_MCP_RATE_LIMIT_PER_MINUTE: u32 = 0;
pub const MAX_MCP_RATE_LIMIT_PER_MINUTE: u32 = 60_000;

// ---------------------------------------------------------------------------
// MCP Server settings
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Default)]
pub struct McpAccessData {
    pub allow: Vec<String>,
    pub deny: Vec<String>,
    pub allowed_hosts: Vec<String>,
    pub allowed_origins: Vec<String>,
    pub trusted_proxies: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct McpLimitsData {
    pub max_body_bytes: u64,
    pub max_concurrent_requests: u32,
    pub request_timeout_ms: u64,
    pub rate_limit_per_minute: u32,
}

impl Default for McpLimitsData {
    fn default() -> Self {
        Self {
            max_body_bytes: DEFAULT_MCP_MAX_BODY_BYTES,
            max_concurrent_requests: DEFAULT_MCP_MAX_CONCURRENT_REQUESTS,
            request_timeout_ms: DEFAULT_MCP_REQUEST_TIMEOUT_MS,
            rate_limit_per_minute: DEFAULT_MCP_RATE_LIMIT_PER_MINUTE,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct McpPermissionsData {
    /// `permissions.default: deny` when true; default is `allow`.
    pub default_deny: bool,
    pub tools_allow: Vec<String>,
    pub tools_deny: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct McpSettingsData {
    pub enabled: bool,
    pub stdio: bool,
    pub streamable_http: bool,
    pub auto_start: bool,
    pub bind: String,
    pub allow_non_loopback: bool,
    /// `secret://...` reference only; never a plaintext token.
    pub token_secret: Option<String>,
    pub access: McpAccessData,
    pub limits: McpLimitsData,
    pub permissions: McpPermissionsData,
    /// Per-profile-group session permission overrides (`mcp_server.session_access.groups`).
    pub session_groups: std::collections::BTreeMap<String, bool>,
    /// Per-profile session permission overrides (`mcp_server.session_access.profiles`).
    pub session_profiles: std::collections::BTreeMap<String, bool>,
    /// Whether MCP tools may control ungrouped/temporary sessions.
    pub allow_temporary_sessions: bool,
}

impl Default for McpSettingsData {
    fn default() -> Self {
        Self {
            enabled: false,
            stdio: true,
            streamable_http: false,
            auto_start: false,
            bind: DEFAULT_MCP_BIND.to_string(),
            allow_non_loopback: false,
            token_secret: None,
            access: McpAccessData::default(),
            limits: McpLimitsData::default(),
            permissions: McpPermissionsData::default(),
            session_groups: std::collections::BTreeMap::new(),
            session_profiles: std::collections::BTreeMap::new(),
            allow_temporary_sessions: false,
        }
    }
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_sequence)
        .map(|seq| {
            seq.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Parse `mcp_server` from a `global.yaml` document, applying schema defaults
/// for missing fields.
pub fn parse_mcp_settings(yaml: &str) -> McpSettingsData {
    let mut data = McpSettingsData::default();
    let Ok(value) = serde_yaml::from_str::<Value>(yaml) else {
        return data;
    };
    let Some(mcp) = value.get("mcp_server").filter(|v| v.is_mapping()) else {
        return data;
    };
    if let Some(enabled) = mcp.get("enabled").and_then(Value::as_bool) {
        data.enabled = enabled;
    }
    if let Some(transports) = mcp.get("transports").and_then(Value::as_sequence) {
        if !transports.is_empty() {
            let names: Vec<&str> = transports.iter().filter_map(Value::as_str).collect();
            data.stdio = names.iter().any(|n| *n == "stdio");
            data.streamable_http = names
                .iter()
                .any(|n| *n == "streamable-http" || *n == "streamable_http");
        }
    }
    if let Some(http) = mcp.get("http") {
        if let Some(auto) = http.get("auto_start").and_then(Value::as_bool) {
            data.auto_start = auto;
        }
        if let Some(allow) = http.get("allow_non_loopback").and_then(Value::as_bool) {
            data.allow_non_loopback = allow;
        }
        if let Some(bind) = http
            .get("bind")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            data.bind = bind.to_string();
        }
        if let Some(token) = http
            .get("auth")
            .and_then(|a| a.get("token_secret"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            data.token_secret = Some(token.to_string());
        }
        if let Some(access) = http.get("access") {
            data.access.allow = string_list(access.get("allow"));
            data.access.deny = string_list(access.get("deny"));
            data.access.allowed_hosts = string_list(access.get("allowed_hosts"));
            data.access.allowed_origins = string_list(access.get("allowed_origins"));
            data.access.trusted_proxies = string_list(access.get("trusted_proxies"));
        }
        if let Some(limits) = http.get("limits") {
            if let Some(v) = limits.get("max_body_bytes").and_then(Value::as_u64) {
                data.limits.max_body_bytes = v;
            }
            if let Some(v) = limits
                .get("max_concurrent_requests")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
            {
                data.limits.max_concurrent_requests = v;
            }
            if let Some(v) = limits.get("request_timeout_ms").and_then(Value::as_u64) {
                data.limits.request_timeout_ms = v;
            }
            if let Some(v) = limits
                .get("rate_limit_per_minute")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
            {
                data.limits.rate_limit_per_minute = v;
            }
        }
    }
    if let Some(permissions) = mcp.get("permissions") {
        data.permissions.default_deny = permissions
            .get("default")
            .and_then(Value::as_str)
            .is_some_and(|d| d.eq_ignore_ascii_case("deny"));
        if let Some(tools) = permissions.get("tools") {
            data.permissions.tools_allow = string_list(tools.get("allow"));
            data.permissions.tools_deny = string_list(tools.get("deny"));
        }
    }
    if let Some(access) = mcp.get("session_access") {
        data.allow_temporary_sessions = access
            .get("allow_temporary")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Some(groups) = access.get("groups").and_then(Value::as_mapping) {
            for (key, value) in groups {
                if let (Some(id), Some(allowed)) = (key.as_str(), value.as_bool()) {
                    let id = id.trim();
                    if !id.is_empty() {
                        data.session_groups.insert(id.to_string(), allowed);
                    }
                }
            }
        }
        if let Some(profiles) = access.get("profiles").and_then(Value::as_mapping) {
            for (key, value) in profiles {
                if let (Some(id), Some(allowed)) = (key.as_str(), value.as_bool()) {
                    let id = id.trim();
                    if !id.is_empty() {
                        data.session_profiles.insert(id.to_string(), allowed);
                    }
                }
            }
        }
    }
    data
}

/// Editable text buffers for the MCP form (avoids re-patching while typing).
#[derive(Debug, Clone, PartialEq)]
pub struct McpForm {
    pub enabled: bool,
    pub stdio: bool,
    pub streamable_http: bool,
    pub auto_start: bool,
    pub bind: String,
    pub allow_non_loopback: bool,
    pub token_secret: String,
    pub access_allow: String,
    pub access_deny: String,
    pub allowed_hosts: String,
    pub allowed_origins: String,
    pub trusted_proxies: String,
    pub max_body_bytes: String,
    pub max_concurrent_requests: String,
    pub request_timeout_ms: String,
    pub rate_limit_per_minute: String,
    /// One switch per entry in `MCP_TOOL_GROUPS`.
    pub tool_groups: Vec<bool>,
    /// Per-profile-group session permission overrides; missing = allowed.
    pub session_groups: std::collections::BTreeMap<String, bool>,
    /// Per-profile session permission overrides; missing = follow group.
    pub session_profiles: std::collections::BTreeMap<String, bool>,
    /// Whether ungrouped/temporary sessions are allowed (default false).
    pub allow_temporary_sessions: bool,
}

impl Default for McpForm {
    fn default() -> Self {
        Self::from_data(&McpSettingsData::default())
    }
}

/// Default session permission for a binding group before any explicit user
/// choice. Built-in / `~/.ssh/config` virtual groups are closed by default;
/// user groups keep the existing default-allowed behaviour.
pub fn mcp_binding_group_default(group_id: &str) -> bool {
    !rabby_profile::is_virtual_profile_group(group_id)
}

/// Effective group permission toggle from the MCP form.
pub fn mcp_binding_group_allowed(form: &McpForm, group_id: &str) -> bool {
    form.session_groups
        .get(group_id)
        .copied()
        .unwrap_or_else(|| mcp_binding_group_default(group_id))
}

/// Effective profile permission toggle: explicit profile override wins, then
/// the bound group (or `allow_temporary_sessions` for ungrouped profiles).
pub fn mcp_binding_profile_allowed(
    form: &McpForm,
    group_id: Option<&str>,
    profile_id: &str,
) -> bool {
    if let Some(allowed) = form.session_profiles.get(profile_id) {
        return *allowed;
    }
    match group_id.map(str::trim).filter(|group| !group.is_empty()) {
        Some(group) => mcp_binding_group_allowed(form, group),
        None => form.allow_temporary_sessions,
    }
}

impl McpForm {
    pub fn from_data(data: &McpSettingsData) -> Self {
        Self {
            enabled: data.enabled,
            stdio: data.stdio,
            streamable_http: data.streamable_http,
            auto_start: data.auto_start,
            bind: data.bind.clone(),
            allow_non_loopback: data.allow_non_loopback,
            token_secret: data.token_secret.clone().unwrap_or_default(),
            access_allow: list_to_text(&data.access.allow),
            access_deny: list_to_text(&data.access.deny),
            allowed_hosts: list_to_text(&data.access.allowed_hosts),
            allowed_origins: list_to_text(&data.access.allowed_origins),
            trusted_proxies: list_to_text(&data.access.trusted_proxies),
            max_body_bytes: data.limits.max_body_bytes.to_string(),
            max_concurrent_requests: data.limits.max_concurrent_requests.to_string(),
            request_timeout_ms: data.limits.request_timeout_ms.to_string(),
            rate_limit_per_minute: data.limits.rate_limit_per_minute.to_string(),
            tool_groups: mcp_group_states(data),
            session_groups: data.session_groups.clone(),
            session_profiles: data.session_profiles.clone(),
            allow_temporary_sessions: data.allow_temporary_sessions,
        }
    }
}

/// One validation problem (field path + stable code + offending/range detail).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpIssue {
    pub field: &'static str,
    pub code: &'static str,
    pub detail: String,
}

fn issue(field: &'static str, code: &'static str, detail: impl Into<String>) -> McpIssue {
    McpIssue { field, code, detail: detail.into() }
}

fn parse_number<T: std::str::FromStr>(raw: &str, default: T, field: &'static str, issues: &mut Vec<McpIssue>) -> T {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return default;
    }
    match trimmed.parse::<T>() {
        Ok(v) => v,
        Err(_) => {
            issues.push(issue(field, "invalid_number", trimmed.to_string()));
            default
        }
    }
}

/// Convert form buffers into settings data plus local validation issues.
fn mcp_data_from_form(form: &McpForm) -> (McpSettingsData, Vec<McpIssue>) {
    let mut issues = Vec::new();
    let max_body_bytes = parse_number(
        &form.max_body_bytes,
        DEFAULT_MCP_MAX_BODY_BYTES,
        "limits.max_body_bytes",
        &mut issues,
    );
    let max_concurrent_requests = parse_number(
        &form.max_concurrent_requests,
        DEFAULT_MCP_MAX_CONCURRENT_REQUESTS,
        "limits.max_concurrent_requests",
        &mut issues,
    );
    let request_timeout_ms = parse_number(
        &form.request_timeout_ms,
        DEFAULT_MCP_REQUEST_TIMEOUT_MS,
        "limits.request_timeout_ms",
        &mut issues,
    );
    let rate_limit_per_minute = parse_number(
        &form.rate_limit_per_minute,
        DEFAULT_MCP_RATE_LIMIT_PER_MINUTE,
        "limits.rate_limit_per_minute",
        &mut issues,
    );
    let token = form.token_secret.trim();
    // Group switches replace the per-tool allow/deny text boxes. Default allow,
    // and deny exactly the tools belonging to disabled groups.
    let disabled_tools = mcp_disabled_tools(&form.tool_groups);
    let data = McpSettingsData {
        enabled: form.enabled,
        stdio: form.stdio,
        streamable_http: form.streamable_http,
        auto_start: form.auto_start,
        bind: form.bind.trim().to_string(),
        allow_non_loopback: form.allow_non_loopback,
        token_secret: if token.is_empty() { None } else { Some(token.to_string()) },
        access: McpAccessData {
            allow: text_to_list(&form.access_allow),
            deny: text_to_list(&form.access_deny),
            allowed_hosts: text_to_list(&form.allowed_hosts),
            allowed_origins: text_to_list(&form.allowed_origins),
            trusted_proxies: text_to_list(&form.trusted_proxies),
        },
        limits: McpLimitsData {
            max_body_bytes,
            max_concurrent_requests,
            request_timeout_ms,
            rate_limit_per_minute,
        },
        permissions: McpPermissionsData {
            default_deny: false,
            tools_allow: Vec::new(),
            tools_deny: disabled_tools,
        },
        session_groups: form.session_groups.clone(),
        session_profiles: form.session_profiles.clone(),
        allow_temporary_sessions: form.allow_temporary_sessions,
    };
    issues.extend(validate_mcp_data(&data));
    (data, issues)
}

/// Convert form buffers into validated settings data.
pub fn parse_mcp_form(form: &McpForm) -> Result<McpSettingsData, Vec<McpIssue>> {
    let (data, issues) = mcp_data_from_form(form);
    if issues.is_empty() {
        Ok(data)
    } else {
        Err(issues)
    }
}

/// Tools belonging to disabled groups (written to `permissions.tools.deny`).
pub(super) fn mcp_disabled_tools(tool_groups: &[bool]) -> Vec<String> {
    MCP_TOOL_GROUPS
        .iter()
        .zip(tool_groups.iter())
        .filter(|(_, on)| !**on)
        .flat_map(|(group, _)| group.tools.iter().map(|s| (*s).to_string()))
        .collect()
}

/// Validation candidate for the "启用 MCP 服务" switch. Enabling turns on
/// `enabled`, keeps both `stdio` and `streamable-http` transports, enables
/// `http.auto_start` and reuses the form token when it is valid (or swaps in
/// `fresh_token` so enabling can never fail token validation). Disabling only
/// clears `enabled` and `auto_start`, leaving transports and token untouched.
pub fn mcp_service_toggle_candidate(
    yaml: &str,
    form: &McpForm,
    enabled: bool,
    fresh_token: &str,
) -> (
    McpForm,
    Option<String>,
    Result<McpSettingsData, Vec<McpIssue>>,
) {
    let mut candidate = McpForm::from_data(&parse_mcp_settings(yaml));
    let mut generated = None;
    if enabled {
        candidate.enabled = true;
        candidate.stdio = true;
        candidate.streamable_http = true;
        candidate.auto_start = true;
        let current = form.token_secret.trim();
        if rabby_profile::is_valid_mcp_token(current) {
            candidate.token_secret = current.to_string();
        } else {
            let token = fresh_token.trim().to_string();
            candidate.token_secret = token.clone();
            generated = Some(token);
        }
    } else {
        candidate.enabled = false;
        candidate.auto_start = false;
    }
    let parsed = parse_mcp_form(&candidate);
    (candidate, generated, parsed)
}

/// Validation candidate for an immediate single-field edit (access list /
/// limit / tool groups / session binding): persisted document plus exactly
/// one overridden form field. Returns parsed data even when unrelated
/// persisted fields have issues so callers can filter by the edited field.
pub fn mcp_field_candidate(
    yaml: &str,
    apply: impl FnOnce(&mut McpForm),
) -> (McpSettingsData, Vec<McpIssue>) {
    let mut candidate = McpForm::from_data(&parse_mcp_settings(yaml));
    apply(&mut candidate);
    mcp_data_from_form(&candidate)
}

/// Validate MCP settings locally (mirrors `crates/profile` / docs/03 §12.1).
pub fn validate_mcp_data(data: &McpSettingsData) -> Vec<McpIssue> {
    let mut issues = Vec::new();
    if !data.stdio && !data.streamable_http {
        issues.push(issue("transports", "transport_required", String::new()));
    }
    let bind_addr = parse_bind_addr(&data.bind);
    if bind_addr.is_none() {
        issues.push(issue("bind", "invalid_bind", data.bind.clone()));
    }
    if let Some(token) = data.token_secret.as_deref() {
        if !rabby_profile::is_valid_mcp_token(token) {
            // Never echo the offending value: it may be a pasted plaintext
            // token and must not leak into UI errors/logs.
            issues.push(issue("token_secret", "invalid_secret_ref", String::new()));
        }
    }
    let token_valid = data
        .token_secret
        .as_deref()
        .is_some_and(rabby_profile::is_valid_mcp_token);
    if data.streamable_http && !token_valid {
        issues.push(issue("token_secret", "http_token_required", String::new()));
    }
    if data.auto_start {
        if !data.enabled {
            issues.push(issue("auto_start", "auto_start_requires_enabled", String::new()));
        }
        if !data.streamable_http {
            issues.push(issue(
                "auto_start",
                "auto_start_requires_transport",
                String::new(),
            ));
        }
        if !token_valid {
            issues.push(issue("auto_start", "auto_start_requires_token", String::new()));
        }
    }
    if let Some(addr) = bind_addr {
        if !addr.ip().is_loopback() && (!data.allow_non_loopback || !token_valid) {
            issues.push(issue("bind", "non_loopback", data.bind.clone()));
        }
    }
    for (field, entries) in [
        ("access.allow", &data.access.allow),
        ("access.deny", &data.access.deny),
        ("access.trusted_proxies", &data.access.trusted_proxies),
    ] {
        for entry in entries {
            if parse_ip_cidr(entry).is_none() {
                issues.push(issue(field, "invalid_access_rule", entry.clone()));
            }
        }
    }
    for entry in &data.access.allowed_hosts {
        if !is_valid_host_entry(entry) {
            issues.push(issue("access.allowed_hosts", "invalid_access_rule", entry.clone()));
        }
    }
    for entry in &data.access.allowed_origins {
        if !is_valid_origin_entry(entry) {
            issues.push(issue("access.allowed_origins", "invalid_access_rule", entry.clone()));
        }
    }
    if !(MIN_MCP_MAX_BODY_BYTES..=MAX_MCP_MAX_BODY_BYTES).contains(&data.limits.max_body_bytes) {
        issues.push(issue("limits.max_body_bytes", "out_of_range", "1024–16777216"));
    }
    if !(MIN_MCP_MAX_CONCURRENT_REQUESTS..=MAX_MCP_MAX_CONCURRENT_REQUESTS)
        .contains(&data.limits.max_concurrent_requests)
    {
        issues.push(issue("limits.max_concurrent_requests", "out_of_range", "1–1024"));
    }
    if !(MIN_MCP_REQUEST_TIMEOUT_MS..=MAX_MCP_REQUEST_TIMEOUT_MS).contains(&data.limits.request_timeout_ms) {
        issues.push(issue("limits.request_timeout_ms", "out_of_range", "1000–600000"));
    }
    if data.limits.rate_limit_per_minute > MAX_MCP_RATE_LIMIT_PER_MINUTE {
        issues.push(issue("limits.rate_limit_per_minute", "out_of_range", "0–60000"));
    }
    issues
}

fn parse_bind_addr(raw: &str) -> Option<std::net::SocketAddr> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let addr: std::net::SocketAddr = raw.parse().ok()?;
    (addr.port() != 0).then_some(addr)
}

/// Which MCP settings tab owns a local validation issue (`McpIssue.field`).
/// Tab ids match `McpTab::id()` in `gpu_app/settings.rs` and the locale keys.
pub fn mcp_tab_for_issue_field(field: &str) -> &'static str {
    match field {
        "enabled" | "bind" | "allow_non_loopback" | "token_secret" => "basic",
        "access.allow"
        | "access.deny"
        | "access.allowed_hosts"
        | "access.allowed_origins"
        | "access.trusted_proxies"
        | "limits.max_body_bytes"
        | "limits.max_concurrent_requests"
        | "limits.request_timeout_ms"
        | "limits.rate_limit_per_minute"
        | "permissions.default"
        | "permissions.tools_allow"
        | "permissions.tools_deny"
        | "permissions" => "access",
        "session_access" | "session_access.groups" | "session_access.profiles"
        | "session_access.allow_temporary" => "sessions",
        _ => "basic",
    }
}

/// Map a Core Profile diagnostic JSON pointer under `/mcp_server` to the
/// canonical form field key used for inline errors and tab switching.
pub fn mcp_issue_field_for_pointer(pointer: &str) -> Option<&'static str> {
    let p = pointer;
    let matches_path = |path: &str| p == path || p.starts_with(&format!("{path}/"));
    if matches_path("/mcp_server/enabled") {
        return Some("enabled");
    }
    if matches_path("/mcp_server/transports") {
        return Some("transports");
    }
    if matches_path("/mcp_server/http/auto_start") {
        return Some("auto_start");
    }
    if matches_path("/mcp_server/http/bind") || matches_path("/mcp_server/http/allow_non_loopback") {
        return Some("bind");
    }
    if matches_path("/mcp_server/http/auth/token_secret") {
        return Some("token_secret");
    }
    for (path, field) in [
        ("/mcp_server/http/access/allow", "access.allow"),
        ("/mcp_server/http/access/deny", "access.deny"),
        ("/mcp_server/http/access/allowed_hosts", "access.allowed_hosts"),
        ("/mcp_server/http/access/allowed_origins", "access.allowed_origins"),
        ("/mcp_server/http/access/trusted_proxies", "access.trusted_proxies"),
        ("/mcp_server/http/limits/max_body_bytes", "limits.max_body_bytes"),
        (
            "/mcp_server/http/limits/max_concurrent_requests",
            "limits.max_concurrent_requests",
        ),
        ("/mcp_server/http/limits/request_timeout_ms", "limits.request_timeout_ms"),
        (
            "/mcp_server/http/limits/rate_limit_per_minute",
            "limits.rate_limit_per_minute",
        ),
        ("/mcp_server/permissions/default", "permissions.default"),
        ("/mcp_server/permissions/tools/allow", "permissions.tools_allow"),
        ("/mcp_server/permissions/tools/deny", "permissions.tools_deny"),
        ("/mcp_server/session_access/groups", "session_access.groups"),
        ("/mcp_server/session_access/profiles", "session_access.profiles"),
        ("/mcp_server/session_access/allow_temporary", "session_access.allow_temporary"),
    ] {
        if matches_path(path) {
            return Some(field);
        }
    }
    None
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

/// Parse an IP or CIDR rule (`10.0.0.0/8`, `::1/128`, bare IP).
pub fn parse_ip_cidr(raw: &str) -> Option<(std::net::IpAddr, u8)> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some((ip_raw, prefix_raw)) = raw.split_once('/') {
        let ip: std::net::IpAddr = ip_raw.trim().parse().ok()?;
        let prefix: u8 = prefix_raw.trim().parse().ok()?;
        let max = if ip.is_ipv4() { 32 } else { 128 };
        (prefix <= max).then_some((ip, prefix))
    } else {
        let ip: std::net::IpAddr = raw.parse().ok()?;
        let prefix = if ip.is_ipv4() { 32 } else { 128 };
        Some((ip, prefix))
    }
}

pub fn is_valid_host_entry(raw: &str) -> bool {
    let raw = raw.trim();
    if raw.is_empty()
        || raw
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '/' | '@' | '?' | '#'))
    {
        return false;
    }
    let (host, port) = if let Some(rest) = raw.strip_prefix('[') {
        let Some(end) = rest.find(']') else {
            return false;
        };
        let host = &rest[..end];
        if host.parse::<std::net::Ipv6Addr>().is_err() {
            return false;
        }
        let after = &rest[end + 1..];
        if after.is_empty() {
            (host, None)
        } else if let Some(p) = after.strip_prefix(':') {
            (host, Some(p))
        } else {
            return false;
        }
    } else if raw.matches(':').count() > 1 {
        return false;
    } else if let Some((host, p)) = raw.rsplit_once(':') {
        (host, Some(p))
    } else {
        (raw, None)
    };
    if let Some(port) = port {
        if port.is_empty()
            || !port.chars().all(|c| c.is_ascii_digit())
            || port.parse::<u16>().ok().filter(|p| *p != 0).is_none()
        {
            return false;
        }
    }
    !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
}

pub fn is_valid_origin_entry(raw: &str) -> bool {
    let raw = raw.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("null") {
        return false;
    }
    let without_slash = raw.strip_suffix('/').unwrap_or(raw);
    let Some((scheme, rest)) = without_slash.split_once("://") else {
        return false;
    };
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return false;
    }
    if rest.is_empty() || rest.contains(['/', '?', '#', '@']) {
        return false;
    }
    is_valid_host_entry(rest)
}
