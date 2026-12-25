//! Stable SDK error model (`SdkError { code, message, details?, retryable? }`).
//!
//! Codes match CLI/MCP semantics (docs/08 §5.4.5); unknown future codes are
//! preserved as [`ErrorCode::Other`] instead of panicking (docs/15 §3.2).

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// Stable operation/transport error codes.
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
    IpcTimeout,
    IpcError,
    UnexpectedResponse,
    UnsupportedCapability,
    UnsupportedProtocolVersion,
    /// Any code this SDK build does not know yet (original string preserved).
    Other(String),
}

impl ErrorCode {
    /// Parse a wire error code; unknown values become [`ErrorCode::Other`].
    pub fn parse(code: &str) -> Self {
        match code {
            "invalid_argument" => Self::InvalidArgument,
            "invalid_base64" => Self::InvalidBase64,
            "not_found" => Self::NotFound,
            "revision_conflict" => Self::RevisionConflict,
            "wait_timeout" => Self::WaitTimeout,
            "cancelled" => Self::Cancelled,
            "session_not_connected" => Self::SessionNotConnected,
            "core_unavailable" => Self::CoreUnavailable,
            "ipc_timeout" => Self::IpcTimeout,
            "ipc_error" => Self::IpcError,
            "unexpected_response" => Self::UnexpectedResponse,
            "unsupported_capability" => Self::UnsupportedCapability,
            "unsupported_protocol_version" => Self::UnsupportedProtocolVersion,
            other => Self::Other(other.to_string()),
        }
    }

    /// Stable string form (unknown codes keep their original wording).
    pub fn as_str(&self) -> &str {
        match self {
            Self::InvalidArgument => "invalid_argument",
            Self::InvalidBase64 => "invalid_base64",
            Self::NotFound => "not_found",
            Self::RevisionConflict => "revision_conflict",
            Self::WaitTimeout => "wait_timeout",
            Self::Cancelled => "cancelled",
            Self::SessionNotConnected => "session_not_connected",
            Self::CoreUnavailable => "core_unavailable",
            Self::IpcTimeout => "ipc_timeout",
            Self::IpcError => "ipc_error",
            Self::UnexpectedResponse => "unexpected_response",
            Self::UnsupportedCapability => "unsupported_capability",
            Self::UnsupportedProtocolVersion => "unsupported_protocol_version",
            Self::Other(code) => code,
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
        Ok(Self::parse(&raw))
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
                "Core does not advertise required capability '{capability}' (upgrade Core or avoid this option)"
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
        let code = ErrorCode::parse(&error.code);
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn known_and_unknown_codes_map_without_panicking() {
        assert_eq!(ErrorCode::parse("invalid_argument"), ErrorCode::InvalidArgument);
        assert_eq!(ErrorCode::parse("core_unavailable"), ErrorCode::CoreUnavailable);
        assert_eq!(
            ErrorCode::parse("future_code"),
            ErrorCode::Other("future_code".into())
        );
        assert_eq!(ErrorCode::parse("future_code").as_str(), "future_code");
        assert_eq!(serde_json::to_value(ErrorCode::NotFound).unwrap(), json!("not_found"));
        let parsed: ErrorCode = serde_json::from_value(json!("future_code")).unwrap();
        assert_eq!(parsed, ErrorCode::Other("future_code".into()));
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
        assert_eq!(unknown.code, ErrorCode::Other("future_code".into()));
        assert_eq!(unknown.code_str(), "future_code");
        assert!(!unknown.retryable);

        let value = sdk_value(&unknown);
        assert_eq!(value["code"], "future_code");
    }

    fn sdk_value(error: &SdkError) -> Value {
        error.to_value()
    }
}
