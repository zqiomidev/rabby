//! Canonical operation parameter structs and validation.
//!
//! Shared by the MCP Server (JSON args deserialized + schema generated from
//! these structs) and the CLI (constructed from argv). Parameter names are
//! snake_case, unknown fields are rejected, and every validation rule lives
//! here so CLI and MCP cannot drift.

use std::collections::BTreeMap;

use dotterm_protocol::Target;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::error::ClientError;
use crate::input::encode_session_input;
use crate::target::{parse_target, resolve_command_target};

pub fn require_non_empty(field: &str, value: &str) -> Result<(), ClientError> {
    if value.trim().is_empty() {
        Err(ClientError::invalid_argument(format!(
            "{field} must not be empty"
        )))
    } else {
        Ok(())
    }
}

/// Parameters for `profile_show` / `profile_validate`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileIdParams {
    /// Profile id (without file extension), e.g. `local-dev`.
    pub id: String,
}

impl ProfileIdParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("id", &self.id)
    }
}

/// Parameters for `profile_save`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileSaveParams {
    /// Profile id to save.
    pub id: String,
    /// Revision observed via `profile_show` (optimistic lock).
    pub expected_revision: u64,
    /// Full new Profile file content (YAML, matching the file format).
    pub content: String,
}

impl ProfileSaveParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("id", &self.id)
    }
}

/// Parameters for `session_open`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionOpenParams {
    /// Profile id declaring the connection (local PTY / SSH / Telnet / Serial).
    pub profile_id: String,
    /// Non-focusing/background mode (default false): must not change Core's
    /// focused session or activate a GUI tab. Read-only operations never change
    /// focus; `session_open` uses this to skip automatic focusing.
    #[serde(default)]
    pub background: bool,
}

impl SessionOpenParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("profile_id", &self.profile_id)
    }
}

/// Parameters for `session_close`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionCloseParams {
    /// Session id returned by `session_open` / `session_list`.
    pub session_id: String,
    /// Non-focusing/background mode (default false): must not change Core's
    /// focused session or activate a GUI tab. Read-only operations never change
    /// focus; `session_open` uses this to skip automatic focusing.
    #[serde(default)]
    pub background: bool,
}

impl SessionCloseParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)
    }
}

/// Parameters for `session_focus` (omit `session_id` to query current focus).
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionFocusParams {
    /// Session id to focus; omit to query the currently focused session.
    #[serde(default)]
    pub session_id: Option<String>,
}

impl SessionFocusParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        if let Some(session_id) = &self.session_id {
            require_non_empty("session_id", session_id)?;
        }
        Ok(())
    }
}

/// Parameters for `session_reconnect`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionReconnectParams {
    /// Session id to reconnect in place (same id, terminal history preserved).
    pub session_id: String,
}

impl SessionReconnectParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)
    }
}

/// Parameters for `session_logging` (omit `enabled` to query the live state).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionLoggingParams {
    /// Session id whose live recorder should be queried/toggled.
    pub session_id: String,
    /// `Some(true)` start recording, `Some(false)` stop, `None` query.
    #[serde(default)]
    pub enabled: Option<bool>,
}

impl SessionLoggingParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)
    }
}

/// Parameters for `session_input`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionInputParams {
    /// Target session id (also used as the routing hint for `target: "active"`).
    #[serde(default)]
    pub session_id: String,
    /// Literal text to send; a trailing CR (`\r`) is appended unless `append_cr` is false.
    #[serde(default)]
    pub data: Option<String>,
    /// Base64-encoded raw bytes, sent verbatim (no CR appended). Mutually exclusive with `data`.
    #[serde(default)]
    pub base64: Option<String>,
    /// Routing target: `session` (default, this session), `active`, `all-splits` or `session:<id>`.
    #[serde(default)]
    pub target: Option<String>,
    /// Append a trailing CR to `data` (default true). Ignored for `base64`.
    #[serde(default)]
    pub append_cr: Option<bool>,
    /// Non-focusing/background mode (default false): must not change Core's
    /// focused session or activate a GUI tab. Read-only operations never change
    /// focus; `session_open` uses this to skip automatic focusing.
    #[serde(default)]
    pub background: bool,
}

/// Validated `session_input` parameters ready for the Core RPC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedSessionInput {
    pub session_id: String,
    pub target: Target,
    pub bytes: Vec<u8>,
}

impl SessionInputParams {
    pub fn prepare(&self) -> Result<PreparedSessionInput, ClientError> {
        require_non_empty("session_id", &self.session_id)?;
        let append_cr = self.append_cr.unwrap_or(true);
        let bytes = encode_session_input(self.data.as_deref(), self.base64.as_deref(), append_cr)?;
        if bytes.is_empty() {
            return Err(ClientError::invalid_argument("input is empty"));
        }
        let target = parse_target(self.target.as_deref().unwrap_or("session"), &self.session_id)?;
        Ok(PreparedSessionInput {
            session_id: self.session_id.clone(),
            target,
            bytes,
        })
    }
}

/// Parameters for `session_resize`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionResizeParams {
    /// Session id to resize.
    #[serde(default)]
    pub session_id: String,
    /// New grid width in columns (> 0).
    pub cols: u16,
    /// New grid height in rows (> 0).
    pub rows: u16,
    /// Optional pixel width (default 0).
    #[serde(default)]
    pub pixel_width: Option<u16>,
    /// Optional pixel height (default 0).
    #[serde(default)]
    pub pixel_height: Option<u16>,
    /// Non-focusing/background mode (default false): must not change Core's
    /// focused session or activate a GUI tab. Read-only operations never change
    /// focus; `session_open` uses this to skip automatic focusing.
    #[serde(default)]
    pub background: bool,
}

impl SessionResizeParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)?;
        if self.cols == 0 || self.rows == 0 {
            return Err(ClientError::invalid_argument(
                "cols and rows must be greater than 0",
            ));
        }
        Ok(())
    }

    pub fn pixel_width(&self) -> u16 {
        self.pixel_width.unwrap_or(0)
    }

    pub fn pixel_height(&self) -> u16 {
        self.pixel_height.unwrap_or(0)
    }
}

/// Snapshot rendering format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SnapshotFormat {
    /// Plain rendered text plus metadata (default).
    Text,
    /// Plain rendered text plus metadata and raw `lines` / `styles` structures.
    Json,
}

/// Parameters for `session_snapshot`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionSnapshotParams {
    /// Session id to snapshot.
    #[serde(default)]
    pub session_id: String,
    /// `text` (default) or `json` (also returns raw `lines` / `styles`).
    #[serde(default)]
    pub format: Option<SnapshotFormat>,
    /// Non-focusing/background mode (default false): must not change Core's
    /// focused session or activate a GUI tab. Read-only operations never change
    /// focus; `session_open` uses this to skip automatic focusing.
    #[serde(default)]
    pub background: bool,
}

impl SessionSnapshotParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("session_id", &self.session_id)?;
        Ok(())
    }

    pub fn include_lines(&self) -> bool {
        matches!(self.format, Some(SnapshotFormat::Json))
    }
}

/// Parameters for `session_wait`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionWaitParams {
    /// Session id to poll.
    #[serde(default)]
    pub session_id: String,
    /// Plain substring to look for in the rendered snapshot text.
    pub text: String,
    /// Overall timeout in milliseconds (default 10000, max 3600000).
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// Poll interval in milliseconds (default 100, minimum 1).
    #[serde(default)]
    pub interval_ms: Option<u64>,
    /// Non-focusing/background mode (default false): must not change Core's
    /// focused session or activate a GUI tab. Read-only operations never change
    /// focus; `session_open` uses this to skip automatic focusing.
    #[serde(default)]
    pub background: bool,
}

/// Resolved wait parameters (defaults applied and validated).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaitOptions {
    pub timeout_ms: u64,
    pub interval_ms: u64,
}

impl SessionWaitParams {
    pub fn resolve(&self) -> Result<WaitOptions, ClientError> {
        require_non_empty("session_id", &self.session_id)?;
        if self.text.is_empty() {
            return Err(ClientError::invalid_argument("text must not be empty"));
        }
        let timeout_ms = self.timeout_ms.unwrap_or(10_000);
        if timeout_ms > 3_600_000 {
            return Err(ClientError::invalid_argument(
                "timeout_ms must be <= 3600000 (1 hour)",
            ));
        }
        let interval_ms = self.interval_ms.unwrap_or(100).max(1);
        Ok(WaitOptions {
            timeout_ms,
            interval_ms,
        })
    }
}

/// Parameters for `command_run`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CommandRunParams {
    /// Profile id declaring the quick command.
    pub profile_id: String,
    /// Quick command id inside the Profile.
    pub command_id: String,
    /// Template parameters as a JSON object of string values.
    #[serde(default)]
    pub args: Option<BTreeMap<String, String>>,
    /// Routing target: `active` (default), `all-splits`, `session` or `session:<id>`.
    #[serde(default)]
    pub target: Option<String>,
    /// Session id hint; when `target` is omitted it routes to `session:<session_id>`.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Non-focusing/background mode (default false): must not change Core's
    /// focused session or activate a GUI tab. Read-only operations never change
    /// focus; `session_open` uses this to skip automatic focusing.
    #[serde(default)]
    pub background: bool,
}

impl CommandRunParams {
    pub fn validate(&self) -> Result<(), ClientError> {
        require_non_empty("profile_id", &self.profile_id)?;
        require_non_empty("command_id", &self.command_id)?;
        Ok(())
    }

    pub fn resolve_target(&self) -> Result<Target, ClientError> {
        self.validate()?;
        resolve_command_target(self.target.as_deref(), self.session_id.as_deref())
    }

    pub fn args_or_default(&self) -> BTreeMap<String, String> {
        self.args.clone().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_defaults_false_and_parses_on_all_session_params() {
        let open: SessionOpenParams =
            serde_json::from_value(serde_json::json!({"profile_id": "p"})).unwrap();
        assert!(!open.background);
        let open: SessionOpenParams =
            serde_json::from_value(serde_json::json!({"profile_id": "p", "background": true})).unwrap();
        assert!(open.background);

        let input: SessionInputParams =
            serde_json::from_value(serde_json::json!({"session_id": "s", "data": "x"})).unwrap();
        assert!(!input.background);
        let input: SessionInputParams = serde_json::from_value(
            serde_json::json!({"session_id": "s", "data": "x", "background": true}),
        )
        .unwrap();
        assert!(input.background);

        let cmd: CommandRunParams = serde_json::from_value(
            serde_json::json!({"profile_id": "p", "command_id": "c", "background": true}),
        )
        .unwrap();
        assert!(cmd.background);

        let snapshot: SessionSnapshotParams = serde_json::from_value(serde_json::json!({
            "session_id": "s",
            "background": true
        }))
        .unwrap();
        assert!(snapshot.background);
        let wait: SessionWaitParams = serde_json::from_value(serde_json::json!({
            "session_id": "s",
            "text": "x",
            "background": true
        }))
        .unwrap();
        assert!(wait.background);
        let resize: SessionResizeParams = serde_json::from_value(serde_json::json!({
            "session_id": "s",
            "cols": 80,
            "rows": 24,
            "background": true
        }))
        .unwrap();
        assert!(resize.background);
        let close: SessionCloseParams = serde_json::from_value(serde_json::json!({
            "session_id": "s",
            "background": true
        }))
        .unwrap();
        assert!(close.background);
    }

    #[test]
    fn profile_id_validation() {
        assert!(ProfileIdParams { id: "demo".into() }.validate().is_ok());
        let err = ProfileIdParams { id: "  ".into() }.validate().unwrap_err();
        assert_eq!(err.code, "invalid_argument");
        let err = SessionOpenParams { profile_id: String::new(), background: false }.validate().unwrap_err();
        assert_eq!(err.code, "invalid_argument");
    }

    #[test]
    fn session_input_prepare_validates_and_encodes() {
        let params = SessionInputParams {
            session_id: "s1".into(),
            data: Some("echo hi".into()),
            base64: None,
            target: None,
            append_cr: None,
            background: false,
        };
        let prepared = params.prepare().unwrap();
        assert_eq!(prepared.bytes, b"echo hi\r");
        assert_eq!(prepared.target, Target::Session("s1".into()));

        let params = SessionInputParams {
            session_id: "s1".into(),
            data: None,
            base64: Some("ZWNobyBoaQ==".into()),
            target: Some("active".into()),
            append_cr: Some(true),
            background: false,
        };
        let prepared = params.prepare().unwrap();
        assert_eq!(prepared.bytes, b"echo hi");
        assert_eq!(prepared.target, Target::Active);

        // Both / neither / empty / bad base64 / bad target / empty session.
        let bad = |data: Option<&str>, b64: Option<&str>, target: Option<&str>, sid: &str| {
            SessionInputParams {
                session_id: sid.into(),
                data: data.map(str::to_string),
                base64: b64.map(str::to_string),
                target: target.map(str::to_string),
                append_cr: None,
                background: false,
            }
            .prepare()
            .unwrap_err()
        };
        assert_eq!(bad(Some("x"), Some("eA=="), None, "s1").code, "invalid_argument");
        assert_eq!(bad(None, None, None, "s1").code, "invalid_argument");
        assert_eq!(bad(None, Some(""), None, "s1").code, "invalid_argument");
        assert_eq!(bad(None, Some("!!!"), None, "s1").code, "invalid_base64");
        assert_eq!(bad(Some("x"), None, Some("bogus"), "s1").code, "invalid_argument");
        assert_eq!(bad(Some("x"), None, None, " ").code, "invalid_argument");
    }

    #[test]
    fn session_resize_validation() {
        let ok = SessionResizeParams {
            session_id: "s1".into(),
            cols: 80,
            rows: 24,
            pixel_width: Some(800),
            pixel_height: None,
            background: false,
        };
        ok.validate().unwrap();
        assert_eq!(ok.pixel_width(), 800);
        assert_eq!(ok.pixel_height(), 0);
        let zero = SessionResizeParams {
            session_id: "s1".into(),
            cols: 0,
            rows: 24,
            pixel_width: None,
            pixel_height: None,
            background: false,
        };
        assert_eq!(zero.validate().unwrap_err().code, "invalid_argument");
        let mut empty = zero.clone();
        empty.cols = 10;
        empty.session_id = "".into();
        assert_eq!(empty.validate().unwrap_err().code, "invalid_argument");
    }

    #[test]
    fn session_wait_resolution_defaults_and_bounds() {
        let params = SessionWaitParams {
            session_id: "s1".into(),
            text: "READY".into(),
            timeout_ms: None,
            interval_ms: None,
            background: false,
        };
        assert_eq!(
            params.resolve().unwrap(),
            WaitOptions {
                timeout_ms: 10_000,
                interval_ms: 100
            }
        );
        let params = SessionWaitParams {
            session_id: "s1".into(),
            text: "READY".into(),
            timeout_ms: Some(500),
            interval_ms: Some(0),
            background: false,
        };
        assert_eq!(
            params.resolve().unwrap(),
            WaitOptions {
                timeout_ms: 500,
                interval_ms: 1
            }
        );
        for bad in [
            SessionWaitParams { session_id: "s1".into(), text: "".into(), timeout_ms: None, interval_ms: None, background: false },
            SessionWaitParams { session_id: "".into(), text: "x".into(), timeout_ms: None, interval_ms: None, background: false },
            SessionWaitParams { session_id: "s1".into(), text: "x".into(), timeout_ms: Some(3_600_001), interval_ms: None, background: false },
        ] {
            assert_eq!(bad.resolve().unwrap_err().code, "invalid_argument");
        }
    }

    #[test]
    fn command_run_params_resolution_and_deserialization() {
        let params: CommandRunParams = serde_json::from_value(serde_json::json!({
            "profile_id": "p",
            "command_id": "c",
            "args": {"name": "world"},
            "session_id": "s1"
        }))
        .unwrap();
        assert_eq!(params.resolve_target().unwrap(), Target::Session("s1".into()));
        assert_eq!(params.args_or_default().get("name").map(String::as_str), Some("world"));

        let err = serde_json::from_value::<CommandRunParams>(serde_json::json!({
            "profile_id": "p",
            "command_id": "c",
            "unexpected": 1
        }))
        .unwrap_err();
        assert!(err.to_string().contains("unexpected"));

        let missing = serde_json::from_value::<CommandRunParams>(serde_json::json!({
            "profile_id": "p"
        }))
        .unwrap_err();
        assert!(missing.to_string().contains("command_id"));
    }

    #[test]
    fn snapshot_params_deserialization() {
        let parsed: SessionSnapshotParams = serde_json::from_value(serde_json::json!({
            "session_id": "s1",
            "format": "json"
        }))
        .unwrap();
        assert_eq!(parsed.format, Some(SnapshotFormat::Json));
        assert!(parsed.include_lines());
        assert!(serde_json::from_value::<SessionSnapshotParams>(serde_json::json!({
            "session_id": "s1",
            "format": "yaml"
        }))
        .is_err());
    }
}
