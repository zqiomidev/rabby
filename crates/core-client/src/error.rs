//! Structured error shared by CLI, MCP Server and the shared operation layer.
//!
//! Serializes to the canonical `{ "code": "...", "message": "...", ... }`
//! object; optional extra fields (e.g. `wait_timeout` details) are flattened
//! before `code`/`message` so they can never override them.

use serde_json::{Map, Value};

/// Code used when Core cannot be reached / is not running.
pub const CORE_UNAVAILABLE: &str = "core_unavailable";
/// Code for invalid arguments / parameter validation failures.
pub const INVALID_ARGUMENT: &str = "invalid_argument";
/// Structured MCP permission denial code (docs/06 §6.1).
pub const MCP_TOOL_NOT_ALLOWED: &str = "mcp_tool_not_allowed";
/// A single Core IPC request exceeded the client call timeout.
pub const IPC_TIMEOUT: &str = "ipc_timeout";

#[derive(Debug, Clone, PartialEq)]
pub struct ClientError {
    pub code: String,
    pub message: String,
    pub extra: Option<Map<String, Value>>,
}

impl ClientError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            extra: None,
        }
    }

    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new(INVALID_ARGUMENT, message)
    }

    pub fn with_extra(
        code: impl Into<String>,
        message: impl Into<String>,
        extra: Value,
    ) -> Self {
        let extra = match extra {
            Value::Object(map) => Some(map),
            _ => None,
        };
        Self {
            code: code.into(),
            message: message.into(),
            extra,
        }
    }

    /// Core unreachable error with the standard hint.
    pub fn core_unavailable(socket: &str, detail: impl std::fmt::Display) -> Self {
        Self::new(
            CORE_UNAVAILABLE,
            format!(
                "cannot connect to Core at '{socket}' (is `rabby-daemon` running? start it via the GUI or a normal CLI command such as `rabby daemon status`): {detail}"
            ),
        )
    }

    pub fn ipc_error(detail: impl std::fmt::Display) -> Self {
        Self::new("ipc_error", format!("IPC error: {detail}"))
    }

    /// Convert a Core `Response::Error` payload.
    pub fn from_core(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(code, message)
    }

    /// Convert a Core `Response::Error` payload with structured details.
    /// `details` is flattened into `extra` (never overriding `code`/`message`).
    pub fn from_core_details(
        code: impl Into<String>,
        message: impl Into<String>,
        details: Option<Value>,
    ) -> Self {
        let extra = details.and_then(|d| d.as_object().cloned());
        Self {
            code: code.into(),
            message: message.into(),
            extra,
        }
    }

    /// Canonical `{code, message, ...extra}` JSON object.
    pub fn to_value(&self) -> Value {
        let mut object = Map::new();
        if let Some(extra) = &self.extra {
            for (key, value) in extra {
                object.insert(key.clone(), value.clone());
            }
        }
        object.insert("code".into(), Value::String(self.code.clone()));
        object.insert("message".into(), Value::String(self.message.clone()));
        Value::Object(object)
    }
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ClientError {}

impl From<ClientError> for Value {
    fn from(error: ClientError) -> Self {
        error.to_value()
    }
}

/// Human-readable wire name of a [`rabby_protocol::Response`] variant.
pub fn response_name(resp: &rabby_protocol::Response) -> &'static str {
    use rabby_protocol::Response;
    match resp {
        Response::Ok => "ok",
        Response::Error { .. } => "error",
        Response::Hello { .. } => "hello",
        Response::Status { .. } => "status",
        Response::Profiles(_) => "profiles",
        Response::Profile(_) => "profile",
        Response::ProfileRevision { .. } => "profileRevision",
        Response::Diagnostics(_) => "diagnostics",
        Response::Saved { .. } => "saved",
        Response::ProfileImport(_) => "profileImport",
        Response::Session(_) => "session",
        Response::SessionRenamed(_) => "sessionRenamed",
        Response::Sessions(_) => "sessions",
        Response::SessionFocus { .. } => "sessionFocus",
        Response::SessionReconnect { .. } => "sessionReconnect",
        Response::SessionStats { .. } => "sessionStats",
        Response::SessionLogging { .. } => "sessionLogging",
        Response::Delta(_) => "delta",
        Response::Snapshot(_) => "snapshot",
        Response::SnapshotSlice(_) => "snapshotSlice",
        Response::History(_) => "history",
        Response::Metrics(_) => "metrics",
        Response::McpHttpStatus { .. } => "mcpHttpStatus",
        Response::SyncStatus(_) => "syncStatus",
        Response::DataPlane(_) => "dataPlane",
        Response::PluginHello { .. } => "pluginHello",
        Response::PluginList { .. } => "pluginList",
        Response::PluginStatus(_) => "pluginStatus",
        Response::PluginAction(_) => "pluginAction",
        Response::SessionRead(_) => "sessionRead",
        Response::SessionLogsList(_) => "sessionLogsList",
        Response::SessionLogsRead(_) => "sessionLogsRead",
        Response::SessionLogsSearch(_) => "sessionLogsSearch",
        Response::HooksSubscribed { .. } => "hooksSubscribed",
        Response::SftpListed { .. } => "sftpListed",
        Response::SftpTransfer { .. } => "sftpTransfer",
        Response::SftpStaged { .. } => "sftpStaged",
        Response::SftpTransfers { .. } => "sftpTransfers",
    }
}

pub fn unexpected_response(expected: &str, actual: &rabby_protocol::Response) -> ClientError {
    ClientError::new(
        "unexpected_response",
        format!(
            "unexpected '{}' response from Core (expected '{}')",
            response_name(actual),
            expected
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn error_serializes_code_message_and_extra() {
        let err = ClientError::with_extra(
            "wait_timeout",
            "text not found",
            json!({"session_id": "s1", "timeout_ms": 5}),
        );
        let value = err.to_value();
        assert_eq!(value["code"], "wait_timeout");
        assert_eq!(value["message"], "text not found");
        assert_eq!(value["session_id"], "s1");
        assert_eq!(value["timeout_ms"], 5);
    }

    #[test]
    fn extra_cannot_override_code_or_message() {
        let err = ClientError::with_extra(
            "real",
            "msg",
            json!({"code": "fake", "message": "fake", "detail": 1}),
        );
        let value = err.to_value();
        assert_eq!(value["code"], "real");
        assert_eq!(value["message"], "msg");
        assert_eq!(value["detail"], 1);
    }

    #[test]
    fn core_unavailable_mentions_socket_and_hint() {
        let err = ClientError::core_unavailable("my-sock", "not found");
        assert_eq!(err.code, CORE_UNAVAILABLE);
        assert!(err.message.contains("my-sock"));
        assert!(err.message.contains("not found"));
        assert!(err.message.contains("rabby daemon status"));
    }

    #[test]
    fn response_name_covers_all_variants() {
        use rabby_protocol::Response;
        assert_eq!(response_name(&Response::Ok), "ok");
        assert_eq!(response_name(&Response::McpHttpStatus { servers: vec![] }), "mcpHttpStatus");
        assert_eq!(
            response_name(&Response::Error { code: "x".into(), message: "y".into(), details: None }),
            "error"
        );
        let err = unexpected_response("profiles", &Response::Ok);
        assert_eq!(err.code, "unexpected_response");
        assert!(err.message.contains("profiles"));
    }
}
