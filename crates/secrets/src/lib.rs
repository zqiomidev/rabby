//! `secret://<namespace>/<id>/<field>` parsing and OS keychain resolver.
//!
//! - Service name is fixed to [`SERVICE_NAME`] (the application ID).
//! - Account name is `<namespace>/<id>/<field>`, matching the `secret://` URI.
//! - Values are wrapped in [`secrecy::SecretString`]; `Debug` never leaks plaintext.
//! - Missing backends produce explicit errors instead of panicking or falling back
//!   to plaintext files (docs/04 §14, docs/05 §10).

use std::{fmt, str::FromStr};

use keyring::Entry;
use secrecy::{ExposeSecret, SecretString};

/// Fixed keyring service name (application ID).
pub const SERVICE_NAME: &str = "dotterm";

#[derive(Debug, thiserror::Error)]
pub enum SecretsError {
    #[error("invalid secret reference '{0}', expected secret://<namespace>/<id>/<field>")]
    InvalidFormat(String),
    #[error("secret '{0}' not found in OS keychain")]
    NotFound(String),
    #[error("OS keychain backend unavailable or inaccessible for '{reference}': {detail}")]
    BackendUnavailable { reference: String, detail: String },
    #[error("keychain error for '{reference}': {detail}")]
    Keychain { reference: String, detail: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretRef {
    pub namespace: String,
    pub id: String,
    pub field: String,
}

impl SecretRef {
    /// Parse `secret://<namespace>/<id>/<field>`.
    pub fn parse(raw: &str) -> Result<Self, SecretsError> {
        let Some(rest) = raw.strip_prefix("secret://") else {
            return Err(SecretsError::InvalidFormat(raw.to_string()));
        };
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() != 3 || parts.iter().any(|p| !valid_segment(p)) {
            return Err(SecretsError::InvalidFormat(raw.to_string()));
        }
        Ok(Self {
            namespace: parts[0].to_string(),
            id: parts[1].to_string(),
            field: parts[2].to_string(),
        })
    }

    /// Keyring account name `<namespace>/<id>/<field>`.
    pub fn account(&self) -> String {
        format!("{}/{}/{}", self.namespace, self.id, self.field)
    }

    /// Canonical `secret://` URI.
    pub fn uri(&self) -> String {
        format!("secret://{}", self.account())
    }
}

fn valid_segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

impl fmt::Display for SecretRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.uri())
    }
}

impl FromStr for SecretRef {
    type Err = SecretsError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// A secret value whose `Debug` and `Display` are always redacted.
#[derive(Clone)]
pub struct SecretValue(SecretString);

impl SecretValue {
    pub fn from_plain(value: impl Into<String>) -> Self {
        Self(SecretString::new(value.into().into_boxed_str()))
    }

    pub fn expose(&self) -> &str {
        self.0.expose_secret()
    }

    pub fn into_inner(self) -> SecretString {
        self.0
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretValue(<redacted>)")
    }
}

impl fmt::Display for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// Resolves `secret://` references against the OS keychain.
#[derive(Debug, Clone)]
pub struct SecretResolver {
    service_name: String,
}

impl Default for SecretResolver {
    fn default() -> Self {
        Self::new(SERVICE_NAME)
    }
}

impl SecretResolver {
    pub fn new(service_name: impl Into<String>) -> Self {
        Self {
            service_name: service_name.into(),
        }
    }

    pub fn service_name(&self) -> &str {
        &self.service_name
    }

    /// Resolve a `secret://` URI to a `SecretString`-backed value.
    pub fn resolve(&self, uri: &str) -> Result<SecretValue, SecretsError> {
        let reference = SecretRef::parse(uri)?;
        self.resolve_ref(&reference)
    }

    /// Resolve a parsed [`SecretRef`].
    pub fn resolve_ref(&self, reference: &SecretRef) -> Result<SecretValue, SecretsError> {
        let uri = reference.uri();
        let entry = Entry::new(&self.service_name, &reference.account()).map_err(|e| {
            map_keyring_error(e, &uri)
        })?;
        let password = entry.get_password().map_err(|e| map_keyring_error(e, &uri))?;
        Ok(SecretValue::from_plain(password))
    }

    /// Store a secret value referenced by `uri`.
    pub fn set(&self, uri: &str, value: &str) -> Result<(), SecretsError> {
        let reference = SecretRef::parse(uri)?;
        let uri = reference.uri();
        let entry = Entry::new(&self.service_name, &reference.account())
            .map_err(|e| map_keyring_error(e, &uri))?;
        entry
            .set_password(value)
            .map_err(|e| map_keyring_error(e, &uri))
    }

    /// Delete a secret entry.
    pub fn delete(&self, uri: &str) -> Result<(), SecretsError> {
        let reference = SecretRef::parse(uri)?;
        let uri = reference.uri();
        let entry = Entry::new(&self.service_name, &reference.account())
            .map_err(|e| map_keyring_error(e, &uri))?;
        entry
            .delete_credential()
            .map_err(|e| map_keyring_error(e, &uri))
    }

    /// Check whether an entry is configured without exposing its value to the caller.
    /// GUI uses this to display "已配置 / 未配置".
    pub fn is_configured(&self, uri: &str) -> bool {
        self.resolve(uri).is_ok()
    }
}

fn map_keyring_error(err: keyring::Error, reference: &str) -> SecretsError {
    match err {
        keyring::Error::NoEntry => SecretsError::NotFound(reference.to_string()),
        keyring::Error::PlatformFailure(e) | keyring::Error::NoStorageAccess(e) => {
            SecretsError::BackendUnavailable {
                reference: reference.to_string(),
                detail: e.to_string(),
            }
        }
        other => SecretsError::Keychain {
            reference: reference.to_string(),
            detail: other.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_valid_secret_ref() {
        let r = SecretRef::parse("secret://ssh/dev-server/password").unwrap();
        assert_eq!(r.namespace, "ssh");
        assert_eq!(r.id, "dev-server");
        assert_eq!(r.field, "password");
        assert_eq!(r.account(), "ssh/dev-server/password");
        assert_eq!(r.uri(), "secret://ssh/dev-server/password");
        assert_eq!(r.to_string(), r.uri());
        assert_eq!("secret://mcp/github/token".parse::<SecretRef>().unwrap(), r.with("mcp", "github", "token"));
    }

    impl SecretRef {
        fn with(&self, namespace: &str, id: &str, field: &str) -> Self {
            Self {
                namespace: namespace.into(),
                id: id.into(),
                field: field.into(),
            }
        }
    }

    #[test]
    fn parse_invalid_formats() {
        for bad in [
            "",
            "ssh/dev-server/password",
            "secret://ssh/dev-server",
            "secret://ssh/dev-server/password/extra",
            "secret:///dev-server/password",
            "secret://ssh//password",
            "secret://ssh/dev-server/",
            "secret://ssh/dev server/password",
            "secret://ssh/dev-server/p@ss",
        ] {
            assert!(matches!(SecretRef::parse(bad), Err(SecretsError::InvalidFormat(_))), "{bad}");
        }
    }

    #[test]
    fn debug_and_display_are_redacted() {
        let v = SecretValue::from_plain("super-secret-token");
        let debug = format!("{v:?}");
        let display = format!("{v}");
        assert!(!debug.contains("super-secret-token"));
        assert!(!display.contains("super-secret-token"));
        assert_eq!(v.expose(), "super-secret-token");
    }

    #[test]
    fn resolver_returns_error_without_panic_on_missing_backend_or_entry() {
        let resolver = SecretResolver::default();
        assert_eq!(resolver.service_name(), SERVICE_NAME);
        let result = resolver.resolve("secret://ssh/nonexistent-id/password");
        assert!(matches!(
            result,
            Err(SecretsError::NotFound(_)) | Err(SecretsError::BackendUnavailable { .. })
        ));
        assert!(matches!(
            resolver.resolve("not-a-secret"),
            Err(SecretsError::InvalidFormat(_))
        ));
        assert!(!resolver.is_configured("secret://ssh/nonexistent-id/password"));
    }
}
