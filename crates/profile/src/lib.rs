//! Profile model, JSON Schema, L1/L2/L3 diagnostics, inheritance and
//! controlled variable expansion (docs/03, docs/04).

pub mod assets;
pub mod builtin;
pub mod diagnostic;
pub mod inherit;
mod logging_checks;
pub mod model;
pub mod operations;
pub mod parse;
pub mod validate;
pub mod variables;

pub use assets::{is_safe_svg, is_valid_custom_icon_name, MAX_CUSTOM_ICON_BYTES};
pub use builtin::{builtin_profile_ids, BUILTIN_PROFILES};
pub use diagnostic::{diagnostic, Diagnostic, Format, SourceRange, SpanMap};
pub use inherit::{
    apply_profile_defaults, merge_into, resolve, InheritError, ProfileNode, ResolvedProfile,
    MAX_INHERIT_DEPTH,
};
pub use model::{
    from_value, json_schema, normalize_mcp_origin, parse_ip_cidr, parse_mcp_bind_addr,
    parse_mcp_host_pattern, AppearanceConfig, AppConfig, AuthMethod, BehaviorOnSessionEnd, BellMode,
    ConnectionConfig, CursorShape, DynamicForwardConfig, GlobalLoggingConfig,
    GlobalProfilesConfig, IpCidr, JumpHostConfig, KeepaliveConfig, KeyBinding, KeymapConfig,
    KnownHostsConfig, KnownHostsPolicy, BackspaceMode, InputProcessingConfig,
    LoginScriptConfig, NewlineMode, StreamInputMode, StreamOutputMode,
    KEYMAP_ACTIONS,
    LogLevel, McpHostPattern, McpHttpAccessConfig, McpHttpAuthConfig, McpHttpConfig,
    McpHttpLimitsConfig, McpPermissionDefault,
    McpServerEnvelope, McpServerPermissions, McpServerSettings,
    McpServerToolPermissions, McpSessionAccessConfig, McpTransport, MouseReporting, PortForwardConfig, Profile,
    ProfileGroupConfig, ProfileKind, TerminalIdentification, SyncEnvelope,
    GlobalPluginEntry, GlobalPluginsConfig, GlobalWasmConfig, PluginsEnvelope,
    SyncConfig, SyncMode, WebDavSyncConfig, SYNC_WEBDAV_PASSWORD_SECRET,
    DEFAULT_WASM_TIMEOUT_MS, MIN_WASM_TIMEOUT_MS, MAX_WASM_TIMEOUT_MS,
    DEFAULT_WASM_MAX_MEMORY_BYTES, MIN_WASM_MAX_MEMORY_BYTES, MAX_WASM_MAX_MEMORY_BYTES,
    DEFAULT_WASM_MAX_FUEL, MIN_WASM_MAX_FUEL, MAX_WASM_MAX_FUEL,
    is_valid_profile_id, QuickCommand, QuickCommandGroupConfig, QuickCommandParam, QuickCommandTarget, ReconnectConfig, RestoreConfig, MAX_PROFILE_ID_LEN,
    MAX_QUICK_COMMANDS_PER_GROUP, MAX_QUICK_COMMAND_CHARS, MAX_QUICK_COMMAND_DESCRIPTION_CHARS,
    MAX_QUICK_COMMAND_GROUPS, MAX_QUICK_COMMAND_GROUP_NAME_CHARS, MAX_QUICK_COMMAND_ID_CHARS,
    TriggerMatchStart, TriggerMatchType, TriggerRule,
    MAX_TRIGGER_DELAY_MS, MAX_TRIGGER_ID_CHARS, MAX_TRIGGER_NAME_CHARS,
    MAX_TRIGGER_PATTERN_CHARS, MAX_TRIGGER_RULES, MAX_TRIGGER_SEND_CHARS,
    MAX_TRIGGER_SESSIONS,
    RestartOnProfileChange, RuntimeConfig, RuntimeLoggingConfig, ShellConfig, ShellPreset,
    SftpSidebarSide, SshForwardsConfig, TerminalConfig, WorkspaceConfig,
    DEFAULT_MCP_HTTP_ALLOW, DEFAULT_MCP_HTTP_BIND, DEFAULT_MCP_HTTP_MAX_BODY_BYTES,
    DEFAULT_MCP_HTTP_MAX_CONCURRENT_REQUESTS, DEFAULT_MCP_HTTP_RATE_LIMIT_PER_MINUTE,
    DEFAULT_MCP_HTTP_REQUEST_TIMEOUT_MS, MAX_MCP_HTTP_MAX_BODY_BYTES,
    MAX_MCP_HTTP_MAX_CONCURRENT_REQUESTS, MAX_MCP_HTTP_RATE_LIMIT_PER_MINUTE,
    MAX_MCP_HTTP_REQUEST_TIMEOUT_MS, MIN_MCP_HTTP_MAX_BODY_BYTES,
    MIN_MCP_HTTP_MAX_CONCURRENT_REQUESTS, MIN_MCP_HTTP_REQUEST_TIMEOUT_MS, SUPPORTED_SCHEMA_VERSION,
    DEFAULT_SCROLLBACK_LINES, MAX_SCROLLBACK_LINES, MIN_SCROLLBACK_LINES,
    VIRTUAL_PROFILE_GROUP_BUILTIN, VIRTUAL_PROFILE_GROUP_SSHCONFIG,
    effective_scrollback_lines, is_virtual_profile_group, profile_binding_group_from_path,
};
pub use model::{
    mcp_server_from_value, parse_mcp_server_strict, parse_plugins_strict, parse_sync_config_strict,
    plugins_config_from_value, sync_config_from_value,
};
pub use operations::{
    find_operation, is_hard_forbidden, is_secret_like, OperationInfo, OperationKind, OPERATIONS,
    HARD_FORBIDDEN_PATTERNS,
};
pub use parse::{format_from_path, parse, ParsedDocument};
pub use validate::{
    is_valid_mcp_token, is_valid_secret_ref, kind_of, normalize_key_combo,
    validate_resolved, validate_sync_remote_path, validate_sync_webdav_url, validate_text,
    validate_value, SemanticContext, ValidationReport,
};
#[cfg(feature = "validation")]
pub use validate::schema_validator;
pub use variables::{expand_profile, expand_variables, std_env, template_parameters, VariableError};

#[cfg(test)]
mod tests;
