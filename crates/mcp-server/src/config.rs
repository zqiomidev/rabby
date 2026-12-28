//! Loads `mcp_server` settings from Core's `global` Profile.
//!
//! The MCP Server never reads Profile files directly: every call fetches the
//! `global` Profile document through Core RPC (`profile.show`) and parses the
//! `mcp_server` section client-side, so configuration changes made to the
//! Profile take effect on the next tool call without restarting the server.

use dotterm_core_client::{AsyncClient, ClientError, ProfileIdParams};
use dotterm_profile::{Format, McpServerSettings};

/// Profile id holding the global settings.
pub const GLOBAL_PROFILE_ID: &str = "global";

/// Fetch and parse `global.mcp_server`. A missing `global` Profile yields the
/// default settings (allow-all tools, stdio only, no HTTP).
pub async fn fetch_global_settings(client: &AsyncClient) -> Result<McpServerSettings, ClientError> {
    let shown = match client
        .profile_show(ProfileIdParams {
            id: GLOBAL_PROFILE_ID.to_string(),
        })
        .await
    {
        Ok(shown) => shown,
        Err(error) if error.code == "not_found" => return Ok(McpServerSettings::default()),
        Err(error) => return Err(error),
    };
    let document = shown.profile;
    parse_settings(&document.content, &document.format, &document.path)
}

/// Fetch a Profile's effective session-binding group from Core
/// (`profile.show`): explicit `group:` for user Profiles, or the reserved
/// virtual group (`__builtin__` / `__sshconfig__`) for built-in and
/// auto-detected Profiles. Returns `None` for truly ungrouped/temporary
/// Profiles or when the Profile cannot be resolved.
pub async fn fetch_profile_group(
    client: &AsyncClient,
    profile_id: &str,
) -> Result<Option<String>, ClientError> {
    let profile_id = profile_id.trim();
    if profile_id.is_empty() {
        return Ok(None);
    }
    let shown = match client
        .profile_show(ProfileIdParams {
            id: profile_id.to_string(),
        })
        .await
    {
        Ok(shown) => shown,
        Err(error) if error.code == "not_found" => return Ok(None),
        Err(error) => return Err(error),
    };
    if let Some(group) = profile_group_from_content(
        &shown.profile.content,
        &shown.profile.format,
        &shown.profile.path,
    ) {
        return Ok(Some(group));
    }
    Ok(
        dotterm_profile::profile_binding_group_from_path(
            profile_id,
            Some(&shown.profile.path),
        )
        .map(str::to_string),
    )
}

/// Parse the root `group` field from raw YAML Profile text.
pub fn profile_group_from_content(content: &str, format: &str, file: &str) -> Option<String> {
    let format = match format.to_ascii_lowercase().as_str() {
        "yaml" | "yml" => Format::Yaml,
        _ => return None,
    };
    let parsed = dotterm_profile::parse::parse(content, format, file).ok()?;
    parsed
        .value
        .get("group")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|group| !group.is_empty())
        .map(str::to_string)
}

/// Parse `mcp_server` settings from raw YAML Profile text.
pub fn parse_settings(
    content: &str,
    format: &str,
    file: &str,
) -> Result<McpServerSettings, ClientError> {
    // Profiles are YAML-only: any other format (including legacy `toml`) is rejected.
    let format = match format.to_ascii_lowercase().as_str() {
        "yaml" | "yml" => Format::Yaml,
        other => {
            return Err(ClientError::new(
                "mcp_config_invalid",
                format!("unsupported global Profile format '{other}': only YAML (.yaml/.yml) is supported"),
            ))
        }
    };
    let parsed = dotterm_profile::parse::parse(content, format, file).map_err(|diagnostics| {
        ClientError::new(
            "mcp_config_invalid",
            format!(
                "invalid global Profile: {}",
                diagnostics
                    .first()
                    .map(|d| d.message.clone())
                    .unwrap_or_else(|| "parse error".to_string())
            ),
        )
    })?;
    let settings = dotterm_profile::parse_mcp_server_strict(&parsed.value).map_err(|e| {
        ClientError::new("mcp_config_invalid", format!("invalid global Profile: {e}"))
    })?;
    Ok(settings.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotterm_profile::McpPermissionDefault;

    #[test]
    fn parse_settings_reads_mcp_server_section() {
        let yaml = r#"
schema_version: 1
id: global
kind: global
mcp_server:
  enabled: true
  transports: [stdio, streamable-http]
  http:
    bind: 127.0.0.1:8787
    auth:
      token_secret: secret://mcp/server/token
  permissions:
    default: allow
    tools:
      allow: [session_list]
      deny: [profile_save]
"#;
        let settings = parse_settings(yaml, "yaml", "global.yaml").unwrap();
        assert!(settings.enabled);
        assert!(settings.stdio_enabled());
        assert!(settings.http_enabled());
        assert_eq!(settings.bind(), "127.0.0.1:8787");
        assert_eq!(settings.token_secret(), Some("secret://mcp/server/token"));
        let perms = settings.permissions();
        assert_eq!(perms.default, McpPermissionDefault::Allow);
        assert_eq!(perms.tools.allow, vec!["session_list"]);
        assert_eq!(perms.tools.deny, vec!["profile_save"]);
    }

    #[test]
    fn parse_settings_defaults_when_section_missing() {
        let yaml = "schema_version: 1\nid: global\nkind: global\napp:\n  locale: zh-CN\n";
        let settings = parse_settings(yaml, "yaml", "global.yaml").unwrap();
        assert!(settings.enabled);
        assert!(settings.stdio_enabled());
        assert!(!settings.http_enabled());
        assert!(settings.transports.is_empty());
        assert_eq!(settings.bind(), dotterm_profile::DEFAULT_MCP_HTTP_BIND);
        assert_eq!(settings.token_secret(), None);
        assert_eq!(settings.permissions().default, McpPermissionDefault::Allow);
    }

    #[test]
    fn parse_settings_rejects_non_yaml_formats() {
        let toml = "schema_version = 1\nid = \"global\"\nkind = \"global\"\n";
        let err = parse_settings(toml, "toml", "global.toml").unwrap_err();
        assert_eq!(err.code, "mcp_config_invalid");
        assert!(err.message.contains("only YAML"));
    }

    #[test]
    fn parse_settings_reports_invalid_content() {
        let err = parse_settings("id: [global", "yaml", "global.yaml").unwrap_err();
        assert_eq!(err.code, "mcp_config_invalid");
        let err = parse_settings("schema_version: 1\nid: global\nkind: global\nmcp_server: 42\n", "yaml", "global.yaml")
            .unwrap_err();
        assert_eq!(err.code, "mcp_config_invalid");
        let err = parse_settings("schema_version = 1\n", "unknown", "global.xyz").unwrap_err();
        assert_eq!(err.code, "mcp_config_invalid");
        assert!(err.message.contains("only YAML"));
    }

    #[test]
    fn parses_profile_group_for_session_access() {
        let yaml = "schema_version: 1\nid: prod-ssh\nkind: terminal\ngroup: prod\nconnection:\n  type: ssh\n";
        assert_eq!(
            profile_group_from_content(yaml, "yaml", "prod.yaml").as_deref(),
            Some("prod")
        );
        assert_eq!(
            profile_group_from_content("schema_version: 1\nid: local\nkind: terminal\n", "yaml", "local.yaml"),
            None
        );
        // Built-in / auto-detected Profiles map to reserved virtual groups;
        // user Profiles with real paths stay ungrouped unless `group` is set.
        assert_eq!(
            dotterm_profile::profile_binding_group_from_path(
                "windows-pwsh",
                Some("builtin://windows-pwsh.yaml")
            ),
            Some(dotterm_profile::VIRTUAL_PROFILE_GROUP_BUILTIN)
        );
        assert_eq!(
            dotterm_profile::profile_binding_group_from_path(
                "auto-ssh-dev",
                Some("auto://auto-ssh-dev")
            ),
            Some(dotterm_profile::VIRTUAL_PROFILE_GROUP_SSHCONFIG)
        );
        assert_eq!(
            dotterm_profile::profile_binding_group_from_path(
                "auto-shell-cmd",
                Some("auto://auto-shell-cmd")
            ),
            Some(dotterm_profile::VIRTUAL_PROFILE_GROUP_BUILTIN)
        );
        assert_eq!(
            dotterm_profile::profile_binding_group_from_path("dev", Some("/profiles/dev.yaml")),
            None
        );
    }

}
