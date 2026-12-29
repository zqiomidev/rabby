//! MCP tool permission evaluation (docs/06 §6).
//!
//! Precedence: **hard-forbidden secret access / unregistered tools > deny >
//! non-empty allow whitelist > `default` policy (allow)**.
//!
//! Both MCP tool names and canonical operation names are accepted in the
//! allow/deny lists (mapped through [`rabby_profile::operations`]). Secret access is
//! hard-forbidden: no permission configuration can enable it, and unknown or
//! non-catalog names are always rejected so no backdoor tool can be allowed.

use rabby_profile::{
    find_operation, is_hard_forbidden, is_secret_like, McpPermissionDefault, McpServerPermissions,
    OperationInfo,
};

use crate::error::{ClientError, MCP_TOOL_NOT_ALLOWED};

/// Why a tool call was rejected (both variants map to `mcp_tool_not_allowed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionDenied {
    /// Secret-related or unregistered tool: never allowed by any config.
    Forbidden,
    /// Explicitly denied / excluded by the configured policy.
    Denied,
}

/// Effective permission policy for one MCP Server request.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PermissionPolicy {
    pub default: McpPermissionDefault,
    pub allow: Vec<String>,
    pub deny: Vec<String>,
}

impl PermissionPolicy {
    /// Default policy: allow all registered read/write tools.
    pub fn allow_all() -> Self {
        Self::default()
    }

    /// Build from `global.mcp_server.permissions` (missing = allow all).
    pub fn from_permissions(permissions: &McpServerPermissions) -> Self {
        Self {
            default: permissions.default,
            allow: permissions.tools.allow.clone(),
            deny: permissions.tools.deny.clone(),
        }
    }

    /// Build from a resolved `McpServerSettings`.
    pub fn from_settings(settings: &rabby_profile::McpServerSettings) -> Self {
        Self::from_permissions(&settings.permissions())
    }

    fn matches(list: &[String], op: &OperationInfo) -> bool {
        list.iter().any(|entry| {
            find_operation(entry)
                .map(|candidate| candidate.canonical == op.canonical)
                .unwrap_or(false)
        })
    }

    /// Check whether `name` (MCP tool name, canonical name or alias) may run.
    ///
    /// Returns the resolved catalog entry on success.
    pub fn check(&self, name: &str) -> Result<&'static OperationInfo, PermissionDenied> {
        // 1. Hard-forbidden: secret-like names or anything not in the catalog.
        if is_secret_like(name) {
            return Err(PermissionDenied::Forbidden);
        }
        let Some(op) = find_operation(name) else {
            return Err(PermissionDenied::Forbidden);
        };
        if is_hard_forbidden(op.tool) || is_hard_forbidden(op.canonical) {
            return Err(PermissionDenied::Forbidden);
        }
        // 2. deny always wins.
        if Self::matches(&self.deny, op) {
            return Err(PermissionDenied::Denied);
        }
        // 3. non-empty allow whitelist: only listed tools are allowed (this
        //    takes precedence over `default`, so an explicitly allowed tool is
        //    permitted even with `default: deny`). Blank entries keep the
        //    whitelist active but match nothing.
        let whitelist_active = self.allow.iter().any(|entry| !entry.trim().is_empty());
        if whitelist_active {
            return if Self::matches(&self.allow, op) {
                Ok(op)
            } else {
                Err(PermissionDenied::Denied)
            };
        }
        // 4. default policy (only applies when no allow whitelist is active).
        match self.default {
            McpPermissionDefault::Allow => Ok(op),
            McpPermissionDefault::Deny => Err(PermissionDenied::Denied),
        }
    }

    /// Map a denial to the canonical structured error (`mcp_tool_not_allowed`,
    /// no sensitive details about configuration contents).
    pub fn denial_error(tool_name: &str) -> ClientError {
        ClientError::new(
            MCP_TOOL_NOT_ALLOWED,
            format!("tool '{tool_name}' is not allowed"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_profile::{McpServerToolPermissions, OperationKind};

    fn policy(default: McpPermissionDefault, allow: &[&str], deny: &[&str]) -> PermissionPolicy {
        PermissionPolicy {
            default,
            allow: allow.iter().map(|s| s.to_string()).collect(),
            deny: deny.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn default_policy_allows_all_read_write_tools() {
        let p = PermissionPolicy::allow_all();
        for name in [
            "terminal_status",
            "profile_list",
            "profile_show",
            "profile_validate",
            "profile_save",
            "session_open",
            "session_list",
            "session_focus",
            "session_reconnect",
            "session_logging",
            "session_close",
            "session_input",
            "session_resize",
            "session_snapshot",
            "session_wait",
            "command_run",
            "sftp_open", "sftp_close", "sftp_list", "sftp_mkdir", "sftp_rename",
            "sftp_delete", "sftp_upload", "sftp_download", "sftp_transfers", "sftp_cancel",
            "scp_upload", "scp_download",
        ] {
            let op = p.check(name).unwrap_or_else(|e| panic!("{name} denied: {e:?}"));
            assert_eq!(op.tool, name);
        }
        assert_eq!(p.check("profile.save").unwrap().kind, OperationKind::Write);
    }

    #[test]
    fn deny_overrides_allow_and_default() {
        let p = policy(McpPermissionDefault::Allow, &["session_list"], &["session_list"]);
        assert_eq!(p.check("session_list"), Err(PermissionDenied::Denied));
        // canonical name in deny also blocks the tool name
        let p = policy(McpPermissionDefault::Allow, &[], &["session.close"]);
        assert_eq!(p.check("session_close"), Err(PermissionDenied::Denied));
        // deny listed as tool name blocks canonical lookup
        let p = policy(McpPermissionDefault::Allow, &["profile.list"], &["profile_list"]);
        assert_eq!(p.check("profile.list"), Err(PermissionDenied::Denied));
    }

    #[test]
    fn allow_whitelist_restricts_when_non_empty() {
        let p = policy(McpPermissionDefault::Allow, &["session_list", "session.snapshot"], &[]);
        assert!(p.check("session_list").is_ok());
        assert!(p.check("session_snapshot").is_ok());
        assert_eq!(p.check("profile_list"), Err(PermissionDenied::Denied));
        assert_eq!(p.check("command_run"), Err(PermissionDenied::Denied));
        // unknown entries never allow anything
        let p = policy(McpPermissionDefault::Allow, &["no_such_tool"], &[]);
        assert_eq!(p.check("session_list"), Err(PermissionDenied::Denied));
    }

    #[test]
    fn default_deny_requires_whitelist_entry() {
        let p = policy(McpPermissionDefault::Deny, &[], &[]);
        assert_eq!(p.check("session_list"), Err(PermissionDenied::Denied));
        let p = policy(McpPermissionDefault::Deny, &["terminal_status"], &[]);
        assert!(p.check("terminal_status").is_ok());
        // documented alias + canonical accepted
        assert!(p.check("system.status").is_ok());
        assert_eq!(p.check("session_list"), Err(PermissionDenied::Denied));
    }

    #[test]
    fn secret_access_and_unknown_tools_are_always_hard_forbidden() {
        // Even allow-all + explicit whitelist/deny tricks cannot enable secrets.
        let p = policy(McpPermissionDefault::Allow, &[], &[]);
        for name in [
            "secret_get",
            "secret_read",
            "secret.resolve",
            "keychain_read",
            "read_password",
            "get_token",
            "secret://a/b/c",
            "backdoor_tool",
        ] {
            assert_eq!(
                p.check(name),
                Err(PermissionDenied::Forbidden),
                "name {name} must be hard-forbidden"
            );
        }
        // Registered tools still work under the same allow-all policy.
        assert!(p.check("profile_show").is_ok());
        assert!(p.check("session_list").is_ok());

        // Whitelisting a secret tool never enables it, and the whitelist still
        // restricts other tools normally.
        let p = policy(
            McpPermissionDefault::Allow,
            &["secret_get", "secret://a/b/c", "keychain_read", "profile_show"],
            &[],
        );
        assert_eq!(p.check("secret_get"), Err(PermissionDenied::Forbidden));
        assert_eq!(p.check("secret://a/b/c"), Err(PermissionDenied::Forbidden));
        assert_eq!(p.check("keychain_read"), Err(PermissionDenied::Forbidden));
        assert!(p.check("profile_show").is_ok());
        assert_eq!(p.check("session_list"), Err(PermissionDenied::Denied));
    }

    #[test]
    fn policy_built_from_profile_permissions_matches_semantics() {
        let perms = McpServerPermissions {
            default: McpPermissionDefault::Deny,
            tools: McpServerToolPermissions {
                allow: vec!["session_list".into()],
                deny: vec!["session_list".into()],
            },
        };
        let p = PermissionPolicy::from_permissions(&perms);
        assert_eq!(p.check("session_list"), Err(PermissionDenied::Denied));
        let err = PermissionPolicy::denial_error("session_list");
        assert_eq!(err.code, MCP_TOOL_NOT_ALLOWED);
        assert!(err.message.contains("session_list"));
    }
}
