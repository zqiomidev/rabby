//! Read-only MCP tool implementations added for Agent workflows:
//! visible-grid read, scrollback history, session stats and recorded log
//! queries. All calls go through Core RPC via the shared core-client layer.

use rabby_core_client::{
    history_lines, LogReadParams, LogSearchParams, SessionHistoryParams as CoreSessionHistoryParams,
    SessionReadParams as CoreSessionReadParams, SessionStatsParams as CoreSessionStatsParams,
};
use serde_json::{json, Value};

use crate::server::McpServer;
use crate::util::{dto_value, parse_args, ToolError};

const DEFAULT_HISTORY_LINES: u32 = 200;
const MAX_HISTORY_LINES: u32 = 2000;
const MAX_FILTER_BYTES: usize = 256;

impl McpServer {
    pub(crate) async fn do_session_read(&self, args: serde_json::Map<String, Value>) -> Result<Value, ToolError> {
        let settings = self.authorize("session_read").await?;
        let params: crate::params::SessionReadParams = parse_args(args)?;
        let background = self.ctx.effective_background(params.background);
        let session_id = self
            .resolve_session_for(params.session_id.as_deref(), background)
            .await?;
        self.enforce_session_allowed(&settings, &session_id).await?;
        let result = self
            .ctx
            .client()
            .session_read(CoreSessionReadParams {
                session_id,
                max_lines: params.max_lines,
                max_bytes: params.max_bytes,
                filter: params.filter,
            })
            .await?;
        dto_value(&result)
    }

    pub(crate) async fn do_session_history(
        &self,
        args: serde_json::Map<String, Value>,
    ) -> Result<Value, ToolError> {
        let settings = self.authorize("session_history").await?;
        let params: crate::params::SessionHistoryParams = parse_args(args)?;
        let max_lines = params.max_lines.unwrap_or(DEFAULT_HISTORY_LINES);
        if max_lines == 0 || max_lines > MAX_HISTORY_LINES {
            return Err(ToolError::new(
                "invalid_argument",
                format!("max_lines must be between 1 and {MAX_HISTORY_LINES} (default {DEFAULT_HISTORY_LINES})"),
            ));
        }
        let filter = params
            .filter
            .as_deref()
            .map(str::trim)
            .filter(|f| !f.is_empty());
        if filter.is_some_and(|f| f.len() > MAX_FILTER_BYTES) {
            return Err(ToolError::new(
                "invalid_argument",
                format!("filter must be at most {MAX_FILTER_BYTES} bytes"),
            ));
        }
        let background = self.ctx.effective_background(params.background);
        let session_id = self
            .resolve_session_for(params.session_id.as_deref(), background)
            .await?;
        self.enforce_session_allowed(&settings, &session_id).await?;
        let history = self
            .ctx
            .client()
            .session_history(CoreSessionHistoryParams {
                session_id,
                max_lines: Some(max_lines),
            })
            .await?;
        let mut lines = history_lines(&history);
        let fetched = lines.len();
        let filtered = filter.is_some();
        if let Some(needle) = filter {
            lines.retain(|line| line.contains(needle));
        }
        let truncated = history.truncated || (filtered && lines.len() < fetched);
        Ok(json!({
            "session_id": history.session_id,
            "seq": history.seq,
            "revision": history.revision,
            "cols": history.cols,
            "total_lines": history.total_lines,
            "truncated": truncated,
            "line_count": lines.len(),
            "text": lines.join("\n"),
        }))
    }

    pub(crate) async fn do_session_stats(
        &self,
        args: serde_json::Map<String, Value>,
    ) -> Result<Value, ToolError> {
        let settings = self.authorize("session_stats").await?;
        let params: crate::params::SessionStatsParams = parse_args(args)?;
        let background = self.ctx.effective_background(params.background);
        let session_id = self
            .resolve_session_for(params.session_id.as_deref(), background)
            .await?;
        self.enforce_session_allowed(&settings, &session_id).await?;
        let result = self
            .ctx
            .client()
            .session_stats(CoreSessionStatsParams { session_id })
            .await?;
        dto_value(&result)
    }

    pub(crate) async fn do_log_list(&self) -> Result<Value, ToolError> {
        self.authorize("log_list").await?;
        let result = self.ctx.client().log_list().await?;
        dto_value(&result)
    }

    pub(crate) async fn do_log_read(
        &self,
        args: serde_json::Map<String, Value>,
    ) -> Result<(Value, String), ToolError> {
        self.authorize("log_read").await?;
        let params: LogReadParams = parse_args(args)?;
        let result = self.ctx.client().log_read(params).await?;
        let text = result.text.clone();
        let value = dto_value(&result)?;
        Ok((value, text))
    }

    pub(crate) async fn do_log_search(
        &self,
        args: serde_json::Map<String, Value>,
    ) -> Result<Value, ToolError> {
        self.authorize("log_search").await?;
        let params: LogSearchParams = parse_args(args)?;
        let result = self.ctx.client().log_search(params).await?;
        dto_value(&result)
    }
}

/// Mask plaintext secret values in a Profile's YAML before it is returned to
/// an MCP client. `secret://` references are left intact (they are not
/// secrets); any other value for a secret-bearing key is replaced with
/// `"***REDACTED***"`. Returns `(redacted_content, redacted_field_keys)`.
pub(crate) fn redact_profile_content(content: &str) -> (String, Vec<String>) {
    let mut out: Vec<String> = Vec::new();
    let mut redacted: Vec<String> = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim_start();
        let indent_len = line.len() - trimmed.len();
        if trimmed.starts_with('#') || !line.contains(':') {
            out.push(line.to_string());
            continue;
        }
        let Some(colon) = line.find(':') else {
            out.push(line.to_string());
            continue;
        };
        let key = line[indent_len..colon].trim();
        let lower = key.to_ascii_lowercase();
        let is_secret_key = lower == "token_secret"
            || lower == "password_secret"
            || lower == "passphrase_secret"
            || lower == "password"
            || lower == "passphrase"
            || lower.ends_with("_secret");
        if !is_secret_key {
            out.push(line.to_string());
            continue;
        }
        let value = line[colon + 1..].trim();
        // Strip an optional inline comment only for the secret reference check;
        // any non-`secret://` scalar is considered plaintext.
        let unquoted = value
            .trim_start_matches(['"', '\''])
            .trim_start();
        let is_reference = unquoted.starts_with("secret://");
        if value.is_empty() || is_reference {
            out.push(line.to_string());
            continue;
        }
        out.push(format!(
            "{}{}: \"***REDACTED***\"",
            &line[..indent_len],
            key
        ));
        if !redacted.iter().any(|k: &String| k == &lower) {
            redacted.push(lower);
        }
    }
    let mut result = out.join("\n");
    if content.ends_with('\n') && !result.is_empty() {
        result.push('\n');
    }
    (result, redacted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_plaintext_token_but_keeps_secret_references() {
        let yaml = "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  http:\n    auth:\n      token_secret: \"plain-token-value\"\n";
        let (redacted, fields) = redact_profile_content(yaml);
        assert!(!redacted.contains("plain-token-value"));
        assert!(redacted.contains("token_secret: \"***REDACTED***\""));
        assert_eq!(fields, vec!["token_secret"]);

        let reference = "mcp_server:\n  http:\n    auth:\n      token_secret: secret://mcp/server/token\n";
        let (kept, fields) = redact_profile_content(reference);
        assert_eq!(kept, reference);
        assert!(fields.is_empty());
    }

    #[test]
    fn redacts_other_secret_keys_and_preserves_unrelated_fields() {
        let yaml = "connection:\n  password: hunter2\n  port: 22\n  password_secret: secret://ssh/x/password\n";
        let (redacted, fields) = redact_profile_content(yaml);
        assert!(redacted.contains("password: \"***REDACTED***\""));
        assert!(redacted.contains("port: 22"));
        assert!(redacted.contains("password_secret: secret://ssh/x/password"));
        assert_eq!(fields, vec!["password"]);
    }
}
