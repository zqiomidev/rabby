//! Canonical operation catalog shared by the CLI and MCP Server adapters.
//!
//! The catalog is the single source of truth for operation names, MCP tool
//! names and read/write classification (docs/06 §5.1). Permission checks in
//! `core-client` / `mcp-server` and Profile validation (`mcp_server.permissions`)
//! all resolve names through this module, so tool names and canonical operation
//! names stay equivalent.

/// Whether an operation only reads state or can mutate terminal / profile state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationKind {
    Read,
    Write,
}

/// Metadata for one canonical operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperationInfo {
    /// Canonical operation name (`<group>.<action>`, snake_case action).
    pub canonical: &'static str,
    /// Exposed MCP tool name (also accepted in `mcp_server.permissions`).
    pub tool: &'static str,
    /// Read or write classification.
    pub kind: OperationKind,
}

/// All canonical operations exposed by Core / CLI / MCP Server.
pub const OPERATIONS: &[OperationInfo] = &[
    OperationInfo { canonical: "system.status", tool: "terminal_status", kind: OperationKind::Read },
    OperationInfo { canonical: "profile.list", tool: "profile_list", kind: OperationKind::Read },
    OperationInfo { canonical: "profile.show", tool: "profile_show", kind: OperationKind::Read },
    OperationInfo { canonical: "profile.validate", tool: "profile_validate", kind: OperationKind::Read },
    OperationInfo { canonical: "profile.save", tool: "profile_save", kind: OperationKind::Write },
    OperationInfo { canonical: "session.open", tool: "session_open", kind: OperationKind::Write },
    OperationInfo { canonical: "session.list", tool: "session_list", kind: OperationKind::Read },
    OperationInfo { canonical: "session.close", tool: "session_close", kind: OperationKind::Write },
    OperationInfo { canonical: "session.focus", tool: "session_focus", kind: OperationKind::Write },
    OperationInfo { canonical: "session.reconnect", tool: "session_reconnect", kind: OperationKind::Write },
    OperationInfo { canonical: "session.logging", tool: "session_logging", kind: OperationKind::Write },
    OperationInfo { canonical: "session.input", tool: "session_input", kind: OperationKind::Write },
    OperationInfo { canonical: "session.resize", tool: "session_resize", kind: OperationKind::Write },
    OperationInfo { canonical: "session.snapshot", tool: "session_snapshot", kind: OperationKind::Read },
    OperationInfo { canonical: "session.wait", tool: "session_wait", kind: OperationKind::Read },
    OperationInfo { canonical: "session.read", tool: "session_read", kind: OperationKind::Read },
    OperationInfo { canonical: "session.history", tool: "session_history", kind: OperationKind::Read },
    OperationInfo { canonical: "session.stats", tool: "session_stats", kind: OperationKind::Read },
    OperationInfo { canonical: "session.logs.list", tool: "log_list", kind: OperationKind::Read },
    OperationInfo { canonical: "session.logs.read", tool: "log_read", kind: OperationKind::Read },
    OperationInfo { canonical: "session.logs.search", tool: "log_search", kind: OperationKind::Read },
    OperationInfo { canonical: "command.run", tool: "command_run", kind: OperationKind::Write },
    // SFTP file management (SSH sessions only; docs/15)
    OperationInfo { canonical: "sftp.open", tool: "sftp_open", kind: OperationKind::Read },
    OperationInfo { canonical: "sftp.close", tool: "sftp_close", kind: OperationKind::Write },
    OperationInfo { canonical: "sftp.list", tool: "sftp_list", kind: OperationKind::Read },
    OperationInfo { canonical: "sftp.mkdir", tool: "sftp_mkdir", kind: OperationKind::Write },
    OperationInfo { canonical: "sftp.rename", tool: "sftp_rename", kind: OperationKind::Write },
    OperationInfo { canonical: "sftp.delete", tool: "sftp_delete", kind: OperationKind::Write },
    OperationInfo { canonical: "sftp.upload", tool: "sftp_upload", kind: OperationKind::Write },
    OperationInfo { canonical: "sftp.download", tool: "sftp_download", kind: OperationKind::Write },
    OperationInfo { canonical: "sftp.transfers", tool: "sftp_transfers", kind: OperationKind::Read },
    OperationInfo { canonical: "sftp.cancel", tool: "sftp_cancel", kind: OperationKind::Write },
    // SCP file copy (SSH sessions only; no GUI; docs/15)
    OperationInfo { canonical: "scp.upload", tool: "scp_upload", kind: OperationKind::Write },
    OperationInfo { canonical: "scp.download", tool: "scp_download", kind: OperationKind::Write },
];

/// Names that must never be reachable as an MCP tool, independent of any
/// permission configuration (docs/06 §5.3 hard-forbidden secret access).
pub const HARD_FORBIDDEN_PATTERNS: &[&str] = &[
    "secret",
    "keychain",
    "keyring",
    "credential",
    "password",
    "passphrase",
    "token",
];

/// Resolve an MCP tool name or canonical operation name to its catalog entry.
/// Matching is ASCII case-insensitive on trimmed input.
pub fn find_operation(name: &str) -> Option<&'static OperationInfo> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    OPERATIONS.iter().find(|op| {
        op.canonical.eq_ignore_ascii_case(name) || op.tool.eq_ignore_ascii_case(name)
    })
}

/// True when `name` looks like a secret-access capability. Such names are
/// always denied even if a permission list (or a future catalog entry) tries
/// to allow them.
pub fn is_secret_like(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    HARD_FORBIDDEN_PATTERNS.iter().any(|p| lower.contains(p))
}

/// True when `name` may never be invoked as a tool: either it is not a
/// registered operation or it matches a hard-forbidden secret pattern.
pub fn is_hard_forbidden(name: &str) -> bool {
    is_secret_like(name) || find_operation(name).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_exactly_34_unique_operations() {
        assert_eq!(OPERATIONS.len(), 34);
        let mut canon: Vec<&str> = OPERATIONS.iter().map(|o| o.canonical).collect();
        canon.sort_unstable();
        canon.dedup();
        assert_eq!(canon.len(), 34);
        let mut tools: Vec<&str> = OPERATIONS.iter().map(|o| o.tool).collect();
        tools.sort_unstable();
        tools.dedup();
        assert_eq!(tools.len(), 34);
    }

    #[test]
    fn find_operation_accepts_tool_and_canonical() {
        let op = find_operation("session_snapshot").unwrap();
        assert_eq!(op.canonical, "session.snapshot");
        assert_eq!(op.kind, OperationKind::Read);
        assert_eq!(find_operation("session.snapshot").unwrap().tool, "session_snapshot");
        assert_eq!(find_operation("  Session_Input  ").unwrap().canonical, "session.input");
        assert!(find_operation("system_status").is_none());
        assert_eq!(find_operation("terminal_status").unwrap().canonical, "system.status");
        assert_eq!(find_operation("command.run").unwrap().kind, OperationKind::Write);
        assert_eq!(find_operation("session_reconnect").unwrap().canonical, "session.reconnect");
        assert_eq!(find_operation("session_logging").unwrap().canonical, "session.logging");
        assert_eq!(find_operation("session.reconnect").unwrap().kind, OperationKind::Write);
        assert!(find_operation("").is_none());
        assert!(find_operation("session").is_none());
        assert!(find_operation("no_such_tool").is_none());
    }

    #[test]
    fn secret_like_and_hard_forbidden_detection() {
        assert!(is_secret_like("secret_get"));
        assert!(is_secret_like("keychain.read"));
        assert!(is_secret_like("read_password"));
        assert!(!is_secret_like("session_input"));
        assert!(is_hard_forbidden("secret_read"));
        assert!(is_hard_forbidden("secret.resolve"));
        assert!(is_hard_forbidden("backdoor_tool"));
        assert!(!is_hard_forbidden("session_input"));
        assert!(!is_hard_forbidden("session.snapshot"));
        // `profile_show` only returns raw text with `secret://` references, so
        // it is a normal catalog operation (not hard-forbidden).
        assert!(!is_hard_forbidden("profile_show"));
    }
}
