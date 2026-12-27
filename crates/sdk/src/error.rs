//! Strict SDK error model (`SdkError { code, message, details?, retryable? }`).
//!
//! Codes match CLI/MCP semantics (docs/06 §5.4.5). Only the known error codes
//! of this protocol version are accepted; unknown codes are rejected as a
//! structured `InternalError` with the original wire code preserved in
//! `details.wire_code`.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// Known error codes of the current protocol version.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorCode {
    InvalidArgument,
    InvalidBase64,
    NotFound,
    RevisionConflict,
    WaitTimeout,
    Cancelled,
    SessionNotConnected,
    CoreUnavailable,
    CoreNotFound,
    CoreStartFailed,
    CoreStartTimeout,
    IpcTimeout,
    IpcError,
    IpcStreamError,
    UnexpectedResponse,
    UnsupportedCapability,
    UnsupportedProtocolVersion,
    UnsupportedConnection,
    PermissionDenied,
    UnknownCommand,
    MissingParameter,
    UnknownParameter,
    DataPlaneUnavailable,
    DataPlaneError,
    SessionLogError,
    BuiltinReadOnly,
    ExtendsError,
    InternalError,
    IoError,
    RuntimeError,
    SerializationError,
    HttpBindFailed,
    McpConfigInvalid,
    McpHttpConfigInvalid,
    PluginNotFound,
    PluginInvalid,
    PluginDisabled,
    PluginDigestMismatch,
    PluginApiIncompatible,
    PluginActionUnknown,
    PluginNotRunning,
    PluginBusy,
    PluginTimeout,
    PluginCrashed,
    PluginProtocolError,
    /// WASM module compile/load failure or missing ABI export.
    PluginWasmLoadFailed,
    /// WASM trap / panic / invalid response.
    PluginWasmTrap,
    /// WASM resource limit exceeded (memory / stack).
    PluginWasmLimit,
    SshConfigError,
    SshKnownHostsError,
    SshConnectFailed,
    SshHostKeyMismatch,
    SshHostKeyRevoked,
    SshHostKeyUnknown,
    SshHostKeyConfirmationRequired,
    SshHostKeyCertificateRejected,
    SshHostKeyUnsupported,
    SshJumpFailed,
    SshForwardFailed,
    SshSecretError,
    SshAuthFailed,
    SshSessionFailed,
    SshIoError,
}

impl ErrorCode {
    /// Parse a wire error code; returns `None` for unknown codes.
    pub fn parse(code: &str) -> Option<Self> {
        Some(match code {
            "invalid_argument" => Self::InvalidArgument,
            "invalid_base64" => Self::InvalidBase64,
            "not_found" => Self::NotFound,
            "revision_conflict" => Self::RevisionConflict,
            "wait_timeout" => Self::WaitTimeout,
            "cancelled" => Self::Cancelled,
            "session_not_connected" => Self::SessionNotConnected,
            "core_unavailable" => Self::CoreUnavailable,
            "core_not_found" => Self::CoreNotFound,
            "core_start_failed" => Self::CoreStartFailed,
            "core_start_timeout" => Self::CoreStartTimeout,
            "ipc_timeout" => Self::IpcTimeout,
            "ipc_error" => Self::IpcError,
            "ipc_stream_error" => Self::IpcStreamError,
            "unexpected_response" => Self::UnexpectedResponse,
            "unsupported_capability" => Self::UnsupportedCapability,
            "unsupported_protocol_version" => Self::UnsupportedProtocolVersion,
            "unsupported_connection" => Self::UnsupportedConnection,
            "permission_denied" => Self::PermissionDenied,
            "unknown_command" => Self::UnknownCommand,
            "missing_parameter" => Self::MissingParameter,
            "unknown_parameter" => Self::UnknownParameter,
            "data_plane_unavailable" => Self::DataPlaneUnavailable,
            "data_plane_error" => Self::DataPlaneError,
            "session_log_error" => Self::SessionLogError,
            "builtin_read_only" => Self::BuiltinReadOnly,
            "extends_error" => Self::ExtendsError,
            "internal_error" => Self::InternalError,
            "io_error" => Self::IoError,
            "runtime_error" => Self::RuntimeError,
            "serialization_error" => Self::SerializationError,
            "http_bind_failed" => Self::HttpBindFailed,
            "mcp_config_invalid" => Self::McpConfigInvalid,
            "mcp_http_config_invalid" => Self::McpHttpConfigInvalid,
            "plugin_not_found" => Self::PluginNotFound,
            "plugin_invalid" => Self::PluginInvalid,
            "plugin_disabled" => Self::PluginDisabled,
            "plugin_digest_mismatch" => Self::PluginDigestMismatch,
            "plugin_api_incompatible" => Self::PluginApiIncompatible,
            "plugin_action_unknown" => Self::PluginActionUnknown,
            "plugin_not_running" => Self::PluginNotRunning,
            "plugin_busy" => Self::PluginBusy,
            "plugin_timeout" => Self::PluginTimeout,
            "plugin_crashed" => Self::PluginCrashed,
            "plugin_protocol_error" => Self::PluginProtocolError,
            "plugin_wasm_load_failed" => Self::PluginWasmLoadFailed,
            "plugin_wasm_trap" => Self::PluginWasmTrap,
            "plugin_wasm_limit" => Self::PluginWasmLimit,
            "ssh_config_error" => Self::SshConfigError,
            "ssh_known_hosts_error" => Self::SshKnownHostsError,
            "ssh_connect_failed" => Self::SshConnectFailed,
            "ssh_host_key_mismatch" => Self::SshHostKeyMismatch,
            "ssh_host_key_revoked" => Self::SshHostKeyRevoked,
            "ssh_host_key_unknown" => Self::SshHostKeyUnknown,
            "ssh_host_key_confirmation_required" => Self::SshHostKeyConfirmationRequired,
            "ssh_host_key_certificate_rejected" => Self::SshHostKeyCertificateRejected,
            "ssh_host_key_unsupported" => Self::SshHostKeyUnsupported,
            "ssh_jump_failed" => Self::SshJumpFailed,
            "ssh_forward_failed" => Self::SshForwardFailed,
            "ssh_secret_error" => Self::SshSecretError,
            "ssh_auth_failed" => Self::SshAuthFailed,
            "ssh_session_failed" => Self::SshSessionFailed,
            "ssh_io_error" => Self::SshIoError,
            _ => return None,
        })
    }

    /// Stable string form.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::InvalidArgument => "invalid_argument",
            Self::InvalidBase64 => "invalid_base64",
            Self::NotFound => "not_found",
            Self::RevisionConflict => "revision_conflict",
            Self::WaitTimeout => "wait_timeout",
            Self::Cancelled => "cancelled",
            Self::SessionNotConnected => "session_not_connected",
            Self::CoreUnavailable => "core_unavailable",
            Self::CoreNotFound => "core_not_found",
            Self::CoreStartFailed => "core_start_failed",
            Self::CoreStartTimeout => "core_start_timeout",
            Self::IpcTimeout => "ipc_timeout",
            Self::IpcError => "ipc_error",
            Self::IpcStreamError => "ipc_stream_error",
            Self::UnexpectedResponse => "unexpected_response",
            Self::UnsupportedCapability => "unsupported_capability",
            Self::UnsupportedProtocolVersion => "unsupported_protocol_version",
            Self::UnsupportedConnection => "unsupported_connection",
            Self::PermissionDenied => "permission_denied",
            Self::UnknownCommand => "unknown_command",
            Self::MissingParameter => "missing_parameter",
            Self::UnknownParameter => "unknown_parameter",
            Self::DataPlaneUnavailable => "data_plane_unavailable",
            Self::DataPlaneError => "data_plane_error",
            Self::SessionLogError => "session_log_error",
            Self::BuiltinReadOnly => "builtin_read_only",
            Self::ExtendsError => "extends_error",
            Self::InternalError => "internal_error",
            Self::IoError => "io_error",
            Self::RuntimeError => "runtime_error",
            Self::SerializationError => "serialization_error",
            Self::HttpBindFailed => "http_bind_failed",
            Self::McpConfigInvalid => "mcp_config_invalid",
            Self::McpHttpConfigInvalid => "mcp_http_config_invalid",
            Self::PluginNotFound => "plugin_not_found",
            Self::PluginInvalid => "plugin_invalid",
            Self::PluginDisabled => "plugin_disabled",
            Self::PluginDigestMismatch => "plugin_digest_mismatch",
            Self::PluginApiIncompatible => "plugin_api_incompatible",
            Self::PluginActionUnknown => "plugin_action_unknown",
            Self::PluginNotRunning => "plugin_not_running",
            Self::PluginBusy => "plugin_busy",
            Self::PluginTimeout => "plugin_timeout",
            Self::PluginCrashed => "plugin_crashed",
            Self::PluginProtocolError => "plugin_protocol_error",
            Self::PluginWasmLoadFailed => "plugin_wasm_load_failed",
            Self::PluginWasmTrap => "plugin_wasm_trap",
            Self::PluginWasmLimit => "plugin_wasm_limit",
            Self::SshConfigError => "ssh_config_error",
            Self::SshKnownHostsError => "ssh_known_hosts_error",
            Self::SshConnectFailed => "ssh_connect_failed",
            Self::SshHostKeyMismatch => "ssh_host_key_mismatch",
            Self::SshHostKeyRevoked => "ssh_host_key_revoked",
            Self::SshHostKeyUnknown => "ssh_host_key_unknown",
            Self::SshHostKeyConfirmationRequired => "ssh_host_key_confirmation_required",
            Self::SshHostKeyCertificateRejected => "ssh_host_key_certificate_rejected",
            Self::SshHostKeyUnsupported => "ssh_host_key_unsupported",
            Self::SshJumpFailed => "ssh_jump_failed",
            Self::SshForwardFailed => "ssh_forward_failed",
            Self::SshSecretError => "ssh_secret_error",
            Self::SshAuthFailed => "ssh_auth_failed",
            Self::SshSessionFailed => "ssh_session_failed",
            Self::SshIoError => "ssh_io_error",
        }
    }

    /// Whether this code denotes a transient transport condition that a
    /// caller *may* retry. The SDK itself never auto-retries write operations.
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::CoreUnavailable | Self::IpcTimeout | Self::IpcError)
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for ErrorCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ErrorCode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).ok_or_else(|| serde::de::Error::custom(format!("unknown error code '{raw}'")))
    }
}

/// Structured SDK error. `retryable` is informational: the SDK never retries
/// write operations automatically; it only retries opt-in idempotent reads
/// and `session.reconnect`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SdkError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
    pub retryable: bool,
}

impl SdkError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        let retryable = code.is_transient();
        Self {
            code,
            message: message.into(),
            details: None,
            retryable,
        }
    }

    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }

    /// Stable string code (`err.code.as_str()`).
    pub fn code_str(&self) -> &str {
        self.code.as_str()
    }

    /// Structured `{code, message, details?, retryable}` JSON value.
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| {
            serde_json::json!({
                "code": self.code.as_str(),
                "message": self.message,
                "retryable": self.retryable,
            })
        })
    }

    pub(crate) fn unsupported_capability(capability: &str) -> Self {
        Self {
            code: ErrorCode::UnsupportedCapability,
            message: format!(
                "Core does not advertise required capability '{capability}'"
            ),
            details: Some(serde_json::json!({"capability": capability})),
            retryable: false,
        }
    }

    pub(crate) fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidArgument, message)
    }
}

impl fmt::Display for SdkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for SdkError {}

impl From<dotterm_core_client::ClientError> for SdkError {
    fn from(error: dotterm_core_client::ClientError) -> Self {
        match ErrorCode::parse(&error.code) {
            Some(code) => {
                let retryable = code.is_transient();
                let details = error
                    .extra
                    .map(Value::Object)
                    .filter(|value| value.as_object().map(|m| !m.is_empty()).unwrap_or(false));
                Self {
                    code,
                    message: error.message,
                    details,
                    retryable,
                }
            }
            None => Self {
                code: ErrorCode::InternalError,
                message: format!("unknown error code '{}': {}", error.code, error.message),
                details: Some(serde_json::json!({"wire_code": error.code})),
                retryable: false,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn known_codes_map_strictly_and_unknown_codes_are_rejected() {
        assert_eq!(ErrorCode::parse("invalid_argument"), Some(ErrorCode::InvalidArgument));
        assert_eq!(ErrorCode::parse("core_unavailable"), Some(ErrorCode::CoreUnavailable));
        assert_eq!(ErrorCode::parse("future_code"), None);
        assert_eq!(serde_json::to_value(ErrorCode::NotFound).unwrap(), json!("not_found"));
        assert!(serde_json::from_value::<ErrorCode>(json!("future_code")).is_err());
    }

    #[test]
    fn client_error_maps_to_structured_sdk_error() {
        let err = dotterm_core_client::ClientError::with_extra(
            "wait_timeout",
            "text not found",
            json!({"session_id": "s1", "timeout_ms": 5}),
        );
        let sdk: SdkError = err.into();
        assert_eq!(sdk.code, ErrorCode::WaitTimeout);
        assert_eq!(sdk.message, "text not found");
        assert_eq!(sdk.details.as_ref().unwrap()["timeout_ms"], 5);
        assert!(!sdk.retryable);

        let transient: SdkError =
            dotterm_core_client::ClientError::new("core_unavailable", "down").into();
        assert_eq!(transient.code, ErrorCode::CoreUnavailable);
        assert!(transient.retryable);
        assert!(transient.code.is_transient());

        let unknown: SdkError =
            dotterm_core_client::ClientError::new("future_code", "later").into();
        assert_eq!(unknown.code, ErrorCode::InternalError);
        assert_eq!(unknown.details.as_ref().unwrap()["wire_code"], "future_code");
        assert!(!unknown.retryable);

        let value = sdk_value(&unknown);
        assert_eq!(value["code"], "internal_error");
    }

    #[test]
    fn extended_codes_map_stably() {
        for (wire, expected) in [
            ("permission_denied", ErrorCode::PermissionDenied),
            ("plugin_not_found", ErrorCode::PluginNotFound),
            ("plugin_invalid", ErrorCode::PluginInvalid),
            ("plugin_disabled", ErrorCode::PluginDisabled),
            ("plugin_digest_mismatch", ErrorCode::PluginDigestMismatch),
            ("plugin_api_incompatible", ErrorCode::PluginApiIncompatible),
            ("plugin_action_unknown", ErrorCode::PluginActionUnknown),
            ("plugin_not_running", ErrorCode::PluginNotRunning),
            ("plugin_busy", ErrorCode::PluginBusy),
            ("plugin_timeout", ErrorCode::PluginTimeout),
            ("plugin_crashed", ErrorCode::PluginCrashed),
            ("plugin_protocol_error", ErrorCode::PluginProtocolError),
            ("plugin_wasm_load_failed", ErrorCode::PluginWasmLoadFailed),
            ("plugin_wasm_trap", ErrorCode::PluginWasmTrap),
            ("plugin_wasm_limit", ErrorCode::PluginWasmLimit),
            ("data_plane_unavailable", ErrorCode::DataPlaneUnavailable),
            ("data_plane_error", ErrorCode::DataPlaneError),
            ("unknown_command", ErrorCode::UnknownCommand),
            ("session_log_error", ErrorCode::SessionLogError),
            ("builtin_read_only", ErrorCode::BuiltinReadOnly),
            ("extends_error", ErrorCode::ExtendsError),
            ("internal_error", ErrorCode::InternalError),
            ("unsupported_connection", ErrorCode::UnsupportedConnection),
            ("ssh_host_key_mismatch", ErrorCode::SshHostKeyMismatch),
            ("ssh_host_key_confirmation_required", ErrorCode::SshHostKeyConfirmationRequired),
        ] {
            assert_eq!(ErrorCode::parse(wire), Some(expected.clone()), "{wire}");
            assert_eq!(expected.as_str(), wire);
            assert_eq!(serde_json::to_value(&expected).unwrap(), json!(wire));
        }
    }

    fn sdk_value(error: &SdkError) -> Value {
        error.to_value()
    }
}
