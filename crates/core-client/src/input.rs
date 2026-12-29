//! Shared `session_input` byte encoding (`data` text vs `base64` raw bytes).

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};

use crate::error::ClientError;

/// Encode `session_input` arguments into raw bytes.
///
/// Exactly one of `data` / `base64` must be provided. `data` gets a trailing
/// CR appended when `append_cr` is true (default, matching the CLI); `base64`
/// is decoded verbatim without any extra bytes.
pub fn encode_session_input(
    data: Option<&str>,
    base64: Option<&str>,
    append_cr: bool,
) -> Result<Vec<u8>, ClientError> {
    match (data, base64) {
        (Some(_), Some(_)) => Err(ClientError::invalid_argument(
            "provide only one of 'data' or 'base64'",
        )),
        (None, None) => Err(ClientError::invalid_argument(
            "provide one of 'data' or 'base64'",
        )),
        (Some(text), None) => {
            let mut bytes = text.as_bytes().to_vec();
            if append_cr {
                bytes.push(b'\r');
            }
            Ok(bytes)
        }
        (None, Some(encoded)) => BASE64.decode(encoded.as_bytes()).map_err(|e| {
            ClientError::new("invalid_base64", format!("invalid base64 input: {e}"))
        }),
    }
}

/// Base64-encode raw bytes for `Request::SessionInput::data_base64`.
pub fn encode_base64(bytes: &[u8]) -> String {
    BASE64.encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_appends_cr_by_default() {
        assert_eq!(
            encode_session_input(Some("echo hi"), None, true).unwrap(),
            b"echo hi\r"
        );
        assert_eq!(
            encode_session_input(Some("echo hi"), None, false).unwrap(),
            b"echo hi"
        );
        assert_eq!(encode_session_input(Some(""), None, true).unwrap(), b"\r");
    }

    #[test]
    fn base64_is_verbatim() {
        assert_eq!(
            encode_session_input(None, Some("ZWNobyBoaQ=="), true).unwrap(),
            b"echo hi"
        );
        assert!(encode_session_input(None, Some(""), true).unwrap().is_empty());
    }

    #[test]
    fn encoding_errors_are_structured() {
        assert_eq!(
            encode_session_input(Some("x"), Some("eA=="), true)
                .unwrap_err()
                .code,
            "invalid_argument"
        );
        assert_eq!(
            encode_session_input(None, None, true).unwrap_err().code,
            "invalid_argument"
        );
        assert_eq!(
            encode_session_input(None, Some("!!!not-base64!!!"), true)
                .unwrap_err()
                .code,
            "invalid_base64"
        );
    }
}
