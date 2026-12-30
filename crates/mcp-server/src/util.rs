//! MCP-specific helpers: structured tool errors and JSON schema helpers.
//!
//! Shared parameter parsing / target / snapshot / input logic lives in
//! `crates/core-client`.

use rabby_core_client::ClientError;
use rmcp::{
    handler::server::common::schema_for_input,
    model::{CallToolResult, ContentBlock, JsonObject},
};
use serde_json::{json, Map, Value};

/// Structured tool error (`code` + human readable `message` + optional details).
///
/// Rendered as an MCP tool result with `isError == true`, a JSON text content
/// block and the same object as `structuredContent`.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolError {
    pub code: String,
    pub message: String,
    pub extra: Option<Map<String, Value>>,
}

impl ToolError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            extra: None,
        }
    }

    pub fn with_extra(code: impl Into<String>, message: impl Into<String>, extra: Value) -> Self {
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

    pub fn to_result(&self) -> CallToolResult {
        CallToolResult::structured_error(self.to_value())
    }
}

impl From<ClientError> for ToolError {
    fn from(error: ClientError) -> Self {
        Self {
            code: error.code,
            message: error.message,
            extra: error.extra,
        }
    }
}

impl std::fmt::Display for ToolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ToolError {}

impl From<ToolError> for CallToolResult {
    fn from(error: ToolError) -> Self {
        error.to_result()
    }
}

/// Build a successful tool result (`isError == false`, JSON text + structuredContent).
pub fn ok_result(value: Value) -> CallToolResult {
    CallToolResult::structured(value)
}

/// Build a successful tool result that additionally carries a plain-text content block.
pub fn ok_result_with_text(value: Value, plain_text: String) -> CallToolResult {
    let mut result = CallToolResult::structured(value);
    result.content.push(ContentBlock::text(plain_text));
    result
}

/// Convert a `Result<Value, ToolError>` returned by tool implementations into an MCP result.
pub fn finish(result: Result<Value, ToolError>) -> CallToolResult {
    match result {
        Ok(value) => ok_result(value),
        Err(error) => error.to_result(),
    }
}

/// Parse tool arguments (already a JSON object) into a typed parameter struct.
/// Unknown/missing/invalid fields map to a structured `invalid_argument` tool error.
pub fn parse_args<T: serde::de::DeserializeOwned>(args: JsonObject) -> Result<T, ToolError> {
    serde_json::from_value(Value::Object(args))
        .map_err(|e| ToolError::new("invalid_argument", format!("invalid arguments: {e}")))
}

/// JSON schema helper for tools that parse their arguments manually (so that
/// argument errors become structured `is_error` results instead of JSON-RPC errors).
pub fn schema_for<T: rmcp::schemars::JsonSchema + 'static>() -> std::sync::Arc<JsonObject> {
    schema_for_input::<T>().unwrap_or_else(|e| {
        panic!(
            "invalid input schema for {}: {e}",
            std::any::type_name::<T>()
        )
    })
}

/// Serialize a shared result DTO into a JSON tool result payload.
pub fn dto_value<T: serde::Serialize>(value: &T) -> Result<Value, ToolError> {
    serde_json::to_value(value)
        .map_err(|e| ToolError::new("serialization_error", format!("cannot serialize result: {e}")))
}

/// Convenience builder used by tests and tool errors.
pub fn error_json(code: &str, message: &str) -> Value {
    json!({ "code": code, "message": message })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_core_client::ClientError;

    #[test]
    fn tool_error_serializes_code_and_extra() {
        let err = ToolError::with_extra(
            "wait_timeout",
            "not found",
            json!({"session_id": "s1", "text": "READY", "timeout_ms": 5}),
        );
        let value = err.to_value();
        assert_eq!(value["code"], "wait_timeout");
        assert_eq!(value["message"], "not found");
        assert_eq!(value["session_id"], "s1");
        assert_eq!(value["timeout_ms"], 5);

        let result = err.to_result();
        assert_eq!(result.is_error, Some(true));
        assert_eq!(result.structured_content.as_ref().unwrap()["code"], "wait_timeout");
        assert_eq!(result.content.len(), 1);
        assert!(result.content[0].as_text().unwrap().text.contains("wait_timeout"));
    }

    #[test]
    fn error_extra_cannot_override_code_or_message() {
        let err = ToolError::with_extra(
            "real_code",
            "real message",
            json!({"code": "fake", "message": "fake", "detail": 1}),
        );
        let value = err.to_value();
        assert_eq!(value["code"], "real_code");
        assert_eq!(value["message"], "real message");
        assert_eq!(value["detail"], 1);
    }

    #[test]
    fn client_error_converts_to_tool_error_preserving_code_and_extra() {
        let client = ClientError::with_extra(
            "wait_timeout",
            "timed out",
            json!({"session_id": "s1", "timeout_ms": 10}),
        );
        let tool: ToolError = client.into();
        assert_eq!(tool.code, "wait_timeout");
        assert_eq!(tool.message, "timed out");
        assert_eq!(tool.to_value()["timeout_ms"], 10);
    }

    #[test]
    fn sftp_unsupported_error_preserves_code_and_scp_hint() {
        let message = "SFTP is not supported by host:22: the SSH server rejected the 'sftp' subsystem request; use `rabby scp` (CLI) or `scp_upload`/`scp_download` (MCP) instead";
        let client = ClientError::new("sftp_unsupported", message);
        let result = finish(Err::<Value, ToolError>(client.into()));
        assert_eq!(result.is_error, Some(true));
        let payload = result.structured_content.as_ref().unwrap();
        assert_eq!(payload["code"], "sftp_unsupported");
        assert!(payload["message"].as_str().unwrap().contains("scp_upload"));
        assert!(result.content[0].as_text().unwrap().text.contains("rabby scp"));
    }

    #[test]
    fn parse_args_rejects_missing_and_unknown_fields() {
        let empty = JsonObject::new();
        let err = parse_args::<rabby_core_client::ProfileIdParams>(empty).unwrap_err();
        assert_eq!(err.code, "invalid_argument");

        let mut args = JsonObject::new();
        args.insert("id".into(), json!("demo"));
        args.insert("typo".into(), json!(1));
        let err = parse_args::<rabby_core_client::ProfileIdParams>(args).unwrap_err();
        assert_eq!(err.code, "invalid_argument");
        assert!(err.message.contains("typo") || err.message.contains("unknown field"));
    }

    #[test]
    fn parse_args_parses_shared_snapshot_params() {
        let mut args = JsonObject::new();
        args.insert("session_id".into(), json!("s1"));
        args.insert("format".into(), json!("json"));
        let parsed = parse_args::<rabby_core_client::SessionSnapshotParams>(args).unwrap();
        assert_eq!(parsed.session_id, "s1");
        assert_eq!(parsed.format, Some(rabby_core_client::SnapshotFormat::Json));

        let mut bad = JsonObject::new();
        bad.insert("session_id".into(), json!("s1"));
        bad.insert("format".into(), json!("yaml"));
        let err = parse_args::<rabby_core_client::SessionSnapshotParams>(bad).unwrap_err();
        assert_eq!(err.code, "invalid_argument");
    }

    fn required(schema: &JsonObject) -> Vec<String> {
        schema
            .get("required")
            .and_then(|r| r.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn schema_for_generates_strict_object_schema() {
        let schema = schema_for::<rabby_core_client::ProfileSaveParams>();
        assert_eq!(schema["type"], "object");
        assert_eq!(
            required(&schema),
            vec!["id", "expected_revision", "content"]
        );
        let input = schema_for::<rabby_core_client::SessionInputParams>();
        assert!(required(&input).is_empty());
    }
}
