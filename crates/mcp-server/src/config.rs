//! Loads `mcp_server` settings from Core's `global` Profile.
//!
//! The MCP Server never reads Profile files directly: it fetches Profile
//! documents through Core RPC (`profile.show`) and parses sections
//! client-side. [`ConfigCache`] caches the parsed settings / session groups
//! keyed by Core's Profile revision: each tool call checks the lightweight
//! `profile.revision` RPC, and only re-fetches/re-parses when the revision
//! changed, so configuration edits take effect on the very next tool call
//! without paying a full document transfer + YAML parse every time.

use std::{
    collections::HashMap,
    sync::Mutex,
};

use rabby_core_client::{AsyncClient, ClientError, ProfileIdParams};
use rabby_profile::{Format, McpServerSettings};

/// Profile id holding the global settings.
pub const GLOBAL_PROFILE_ID: &str = "global";
/// Sentinel revision used for an absent Profile (Core revisions start at 1).
const ABSENT_REVISION: u64 = 0;

#[derive(Debug, Clone)]
struct CachedGlobal {
    revision: u64,
    settings: McpServerSettings,
}

#[derive(Debug, Clone)]
struct CachedGroup {
    revision: u64,
    group: Option<String>,
}

#[derive(Debug, Default)]
struct ConfigCacheInner {
    global: Option<CachedGlobal>,
    groups: HashMap<String, CachedGroup>,
}

/// Revision-validated cache of parsed MCP configuration.
#[derive(Debug, Default)]
pub struct ConfigCache {
    inner: Mutex<ConfigCacheInner>,
}

impl ConfigCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fetch `global.mcp_server` with revision-based cache invalidation.
    pub async fn global_settings(
        &self,
        client: &AsyncClient,
    ) -> Result<McpServerSettings, ClientError> {
        let cached = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .global
            .clone();
        if let Some(cached) = &cached {
            let revision = profile_revision_or_absent(client, GLOBAL_PROFILE_ID).await?;
            if revision == cached.revision {
                return Ok(cached.settings.clone());
            }
        }
        let (settings, revision) = fetch_global_settings_with_revision(client).await?;
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.global = Some(CachedGlobal {
            revision,
            settings: settings.clone(),
        });
        Ok(settings)
    }

    /// Fetch a Profile's effective session-binding group with revision-based
    /// cache invalidation.
    pub async fn profile_group(
        &self,
        client: &AsyncClient,
        profile_id: &str,
    ) -> Result<Option<String>, ClientError> {
        let profile_id = profile_id.trim();
        if profile_id.is_empty() {
            return Ok(None);
        }
        let cached = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .groups
            .get(profile_id)
            .cloned();
        if let Some(cached) = &cached {
            let revision = profile_revision_or_absent(client, profile_id).await?;
            if revision == cached.revision {
                return Ok(cached.group.clone());
            }
        }
        let shown = match client
            .profile_show(ProfileIdParams {
                id: profile_id.to_string(),
            })
            .await
        {
            Ok(shown) => shown,
            Err(error) if error.code == "not_found" => {
                let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                inner.groups.insert(
                    profile_id.to_string(),
                    CachedGroup {
                        revision: ABSENT_REVISION,
                        group: None,
                    },
                );
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let revision = shown.profile.revision;
        let group = profile_group_from_content(
            &shown.profile.content,
            &shown.profile.format,
            &shown.profile.path,
        )
        .or_else(|| {
            rabby_profile::profile_binding_group_from_path(
                profile_id,
                Some(&shown.profile.path),
            )
            .map(str::to_string)
        });
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.groups.insert(
            profile_id.to_string(),
            CachedGroup {
                revision,
                group: group.clone(),
            },
        );
        Ok(group)
    }
}

async fn profile_revision_or_absent(
    client: &AsyncClient,
    profile_id: &str,
) -> Result<u64, ClientError> {
    match client.profile_revision(profile_id).await {
        Ok(revision) => Ok(revision),
        Err(error) if error.code == "not_found" => Ok(ABSENT_REVISION),
        Err(error) => Err(error),
    }
}

async fn fetch_global_settings_with_revision(
    client: &AsyncClient,
) -> Result<(McpServerSettings, u64), ClientError> {
    let shown = match client
        .profile_show(ProfileIdParams {
            id: GLOBAL_PROFILE_ID.to_string(),
        })
        .await
    {
        Ok(shown) => shown,
        Err(error) if error.code == "not_found" => {
            return Ok((McpServerSettings::default(), ABSENT_REVISION));
        }
        Err(error) => return Err(error),
    };
    let document = shown.profile;
    let settings = parse_settings(&document.content, &document.format, &document.path)?;
    Ok((settings, document.revision))
}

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
        rabby_profile::profile_binding_group_from_path(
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
    let parsed = rabby_profile::parse::parse(content, format, file).ok()?;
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
    let parsed = rabby_profile::parse::parse(content, format, file).map_err(|diagnostics| {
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
    let settings = rabby_profile::parse_mcp_server_strict(&parsed.value).map_err(|e| {
        ClientError::new("mcp_config_invalid", format!("invalid global Profile: {e}"))
    })?;
    Ok(settings.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_profile::McpPermissionDefault;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    #[tokio::test]
    async fn config_cache_reuses_parse_until_profile_revision_changes() {
        use rabby_core_client::AsyncClient;
        use rabby_protocol::{ClientSource, Message, ProfileDocument, Request, Response};
        use std::time::{SystemTime, UNIX_EPOCH};

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let socket = format!("pt-mcp-config-cache-{}-{nanos}", std::process::id());
        let state = Arc::new(Mutex::new((
            1u64,
            "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: true\n"
                .to_string(),
        )));
        let reads = Arc::new(AtomicUsize::new(0));
        let revisions = Arc::new(AtomicUsize::new(0));
        let listener = rabby_ipc::IpcListener::bind(&socket).await.unwrap();
        let server = {
            let state = Arc::clone(&state);
            let reads = Arc::clone(&reads);
            let revisions = Arc::clone(&revisions);
            tokio::spawn(async move {
                loop {
                    let Ok(mut conn) = listener.accept().await else {
                        break;
                    };
                    let state = Arc::clone(&state);
                    let reads = Arc::clone(&reads);
                    let revisions = Arc::clone(&revisions);
                    tokio::spawn(async move {
                        while let Ok(Message::Request { id, body }) = conn.read_message().await {
                            let response = match body {
                                Request::ProfileRead { id: pid } if pid == GLOBAL_PROFILE_ID => {
                                    reads.fetch_add(1, Ordering::SeqCst);
                                    let (revision, content) = {
                                        let state = state.lock().unwrap();
                                        (state.0, state.1.clone())
                                    };
                                    Response::Profile(ProfileDocument {
                                        id: GLOBAL_PROFILE_ID.into(),
                                        path: "profiles/global.yaml".into(),
                                        format: "yaml".into(),
                                        content,
                                        revision,
                                        icon_svg: None,
                                    })
                                }
                                Request::ProfileRevision { id: pid }
                                    if pid == GLOBAL_PROFILE_ID =>
                                {
                                    revisions.fetch_add(1, Ordering::SeqCst);
                                    let revision = state.lock().unwrap().0;
                                    Response::ProfileRevision { revision }
                                }
                                _ => Response::Error {
                                    code: "unexpected".into(),
                                    message: "unexpected request".into(),
                                    details: None,
                                },
                            };
                            if conn
                                .write_message(&Message::Response { id, body: response })
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                    });
                }
            })
        };

        let client = AsyncClient::new(socket, ClientSource::Mcp);
        let cache = ConfigCache::new();
        let first = cache.global_settings(&client).await.unwrap();
        assert!(first.enabled);
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert_eq!(revisions.load(Ordering::SeqCst), 0);

        // Unchanged revision: one lightweight revision RPC, no re-fetch/parse.
        let second = cache.global_settings(&client).await.unwrap();
        assert!(second.enabled);
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert_eq!(revisions.load(Ordering::SeqCst), 1);

        // Revision changes: the next tool call re-fetches and sees the edit.
        {
            let mut state = state.lock().unwrap();
            state.0 = 2;
            state.1 =
                "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: false\n"
                    .to_string();
        }
        let third = cache.global_settings(&client).await.unwrap();
        assert!(!third.enabled);
        assert_eq!(reads.load(Ordering::SeqCst), 2);
        assert_eq!(revisions.load(Ordering::SeqCst), 2);
        server.abort();
    }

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
        assert!(!settings.enabled);
        assert!(settings.stdio_enabled());
        assert!(!settings.http_enabled());
        assert!(settings.transports.is_empty());
        assert_eq!(settings.bind(), rabby_profile::DEFAULT_MCP_HTTP_BIND);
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
            rabby_profile::profile_binding_group_from_path(
                "windows-pwsh",
                Some("builtin://windows-pwsh.yaml")
            ),
            Some(rabby_profile::VIRTUAL_PROFILE_GROUP_BUILTIN)
        );
        assert_eq!(
            rabby_profile::profile_binding_group_from_path(
                "auto-ssh-dev",
                Some("auto://auto-ssh-dev")
            ),
            Some(rabby_profile::VIRTUAL_PROFILE_GROUP_SSHCONFIG)
        );
        assert_eq!(
            rabby_profile::profile_binding_group_from_path(
                "auto-shell-cmd",
                Some("auto://auto-shell-cmd")
            ),
            Some(rabby_profile::VIRTUAL_PROFILE_GROUP_BUILTIN)
        );
        assert_eq!(
            rabby_profile::profile_binding_group_from_path("dev", Some("/profiles/dev.yaml")),
            None
        );
    }

}
