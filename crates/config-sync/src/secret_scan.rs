//! Detect plaintext secrets in Profile YAML before syncing.
//!
//! Secret material must never leave the machine via a sync folder or WebDAV.
//! Any sensitive field that is not a valid `secret://<namespace>/<id>/<field>`
//! reference blocks the entire sync before any file is uploaded/downloaded.
//! Errors only report the file name and YAML pointer, never the value.

use rabby_profile::is_valid_secret_ref;
use serde_yaml::Value;

use crate::SyncError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretFinding {
    pub file: String,
    pub pointer: String,
}

impl SecretFinding {
    pub fn message(&self) -> String {
        format!(
            "file '{}' contains a plaintext secret at {}; replace it with a secret://<namespace>/<id>/<field> reference before syncing",
            self.file, self.pointer
        )
    }
}

fn sensitive_key(key: &str) -> bool {
    let lower = key.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    let exact = matches!(
        lower.as_str(),
        "password"
            | "passwd"
            | "passphrase"
            | "pwd"
            | "secret"
            | "token"
            | "api_key"
            | "apikey"
            | "access_token"
            | "refresh_token"
            | "auth_token"
            | "bearer_token"
            | "client_secret"
            | "private_key"
            | "http_password"
            | "webdav_password"
    );
    exact
        || lower.ends_with("_secret")
        || lower.ends_with("_password")
        || lower.ends_with("_passwd")
        || lower.ends_with("_passphrase")
        || lower.ends_with("_token")
        || lower.ends_with("_api_key")
}

fn escape_pointer(segment: &str) -> String {
    segment.replace('~', "~0").replace('/', "~1")
}

fn walk(value: &Value, pointer: &mut String, findings: &mut Vec<String>) {
    match value {
        Value::Mapping(map) => {
            for (k, v) in map {
                let key = match k {
                    Value::String(s) => s.clone(),
                    other => serde_yaml::to_string(other)
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                };
                let old_len = pointer.len();
                pointer.push('/');
                pointer.push_str(&escape_pointer(&key));
                if sensitive_key(&key) {
                    match v {
                        Value::String(raw) if !raw.trim().is_empty() => {
                            if !is_valid_secret_ref(raw.trim()) {
                                findings.push(pointer.clone());
                            }
                        }
                        Value::Null => {}
                        // Non-string values in a credential field are suspicious
                        // (e.g. a numeric token); block them as well.
                        _ => findings.push(pointer.clone()),
                    }
                }
                walk(v, pointer, findings);
                pointer.truncate(old_len);
            }
        }
        Value::Sequence(items) => {
            for (idx, item) in items.iter().enumerate() {
                let old_len = pointer.len();
                pointer.push('/');
                pointer.push_str(&idx.to_string());
                walk(item, pointer, findings);
                pointer.truncate(old_len);
            }
        }
        _ => {}
    }
}

/// Find plaintext secret fields in one YAML document. Parse failures are
/// returned as structured errors because the document cannot be verified.
pub fn find_plaintext_secrets(file_name: &str, content: &str) -> Result<Vec<SecretFinding>, SyncError> {
    let value: Value = serde_yaml::from_str(content).map_err(|_| {
        SyncError::new(
            "sync_file_invalid",
            format!("file '{file_name}' is not valid YAML; refusing to sync until it is fixed"),
        )
    })?;
    let mut pointers = Vec::new();
    let mut pointer = String::new();
    walk(&value, &mut pointer, &mut pointers);
    Ok(pointers
        .into_iter()
        .map(|pointer| SecretFinding {
            file: file_name.to_string(),
            pointer,
        })
        .collect())
}

pub(crate) fn ensure_no_plaintext_secrets(
    file_name: &str,
    content: &str,
) -> Result<(), SyncError> {
    let findings = find_plaintext_secrets(file_name, content)?;
    if let Some(first) = findings.first() {
        return Err(SyncError::new("sync_plaintext_secret", first.message()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_plaintext_mcp_token_and_allows_secret_ref() {
        let plain = "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  http:\n    auth:\n      token_secret: super-secret-token-value\n";
        let findings = find_plaintext_secrets("global.yaml", plain).unwrap();
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].pointer, "/mcp_server/http/auth/token_secret");
        let err = ensure_no_plaintext_secrets("global.yaml", plain).unwrap_err();
        assert_eq!(err.code, "sync_plaintext_secret");
        assert!(!err.message.contains("super-secret-token-value"));

        let safe = "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  http:\n    auth:\n      token_secret: secret://mcp/server/token\nsync:\n  webdav:\n    password_secret: secret://sync/webdav/password\n";
        assert!(find_plaintext_secrets("global.yaml", safe).unwrap().is_empty());
    }

    #[test]
    fn blocks_plaintext_password_passphrase_and_secrets_map() {
        let yaml = "schema_version: 1\nid: x\nkind: terminal\nconnection:\n  auth:\n    password_secret: hunter2\n    passphrase_secret: pass\nsecrets:\n  api_key: raw-key\n";
        let findings = find_plaintext_secrets("x.yaml", yaml).unwrap();
        let pointers: Vec<&str> = findings.iter().map(|f| f.pointer.as_str()).collect();
        assert!(pointers.contains(&"/connection/auth/password_secret"));
        assert!(pointers.contains(&"/connection/auth/passphrase_secret"));
        assert!(pointers.contains(&"/secrets/api_key"));
        for finding in &findings {
            assert!(!finding.message().contains("hunter2"));
            assert!(!finding.message().contains("raw-key"));
        }
    }

    #[test]
    fn ignores_non_secret_fields_and_null_passwords() {
        let yaml = "schema_version: 1\nid: x\nkind: terminal\nname: normal\nterminal:\n  cursor_shape: block\nsecrets:\n  token: null\n";
        assert!(find_plaintext_secrets("x.yaml", yaml).unwrap().is_empty());
    }
}
