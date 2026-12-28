//! `secret://<namespace>/<id>/<field>` parsing and OS keychain resolver.
//!
//! Design (docs/03 §14, docs/02):
//! - Service name is fixed to [`SERVICE_NAME`] (the application ID).
//! - Account name is `<namespace>/<id>/<field>`, matching the `secret://` URI.
//! - Values are wrapped in [`secrecy::SecretString`]; `Debug` never leaks plaintext.
//! - Every desktop platform uses its **native persistent** keychain backend:
//!   Windows Credential Manager (`windows-native`), macOS/iOS Keychain
//!   (`apple-native`), Linux/BSD D-Bus Secret Service (`sync-secret-service`).
//!   A mock/in-memory backend is detected and refused with
//!   [`SecretsError::BackendUnavailable`]; there is **no** plaintext fallback and
//!   no silent "saved successfully" on a non-persistent store.
//! - All keyring calls are serialized through one dedicated blocking worker
//!   thread ([`SerializedSecretStore`]), because Windows Credential Manager does
//!   not guarantee ordering under concurrency and the Linux Secret Service call
//!   is a synchronous D-Bus round trip.
//! - Errors never contain secret values.

use std::{
    fmt,
    str::FromStr,
    sync::{mpsc, OnceLock},
    thread,
};

use keyring::credential::{CredentialBuilder, CredentialPersistence};
use keyring::Entry;
use secrecy::{ExposeSecret, SecretString};

/// Fixed keyring service name (application ID).
pub const SERVICE_NAME: &str = rabby_brand::KEYRING_SERVICE;

/// Label used in [`SecretsError::BackendUnavailable`] when no concrete
/// `secret://` reference is involved (e.g. backend self-check).
const KEYCHAIN_SCOPE: &str = "<keychain>";

#[derive(Debug, Clone, thiserror::Error)]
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

/// Concrete keychain backend selected for this build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretBackend {
    /// Windows Credential Manager (`windows-native`).
    WindowsCredentialManager,
    /// macOS / iOS Keychain (`apple-native`).
    AppleKeychain,
    /// Linux / *BSD D-Bus Secret Service (`sync-secret-service`).
    SecretService,
    /// keyring in-memory mock store (never persistent; refused at runtime).
    MemoryMock,
    /// Platform without a native backend (refused at runtime).
    Unsupported,
}

impl SecretBackend {
    /// Stable identifier used in errors/diagnostics.
    pub const fn name(self) -> &'static str {
        match self {
            Self::WindowsCredentialManager => "windows-credential-manager",
            Self::AppleKeychain => "apple-keychain",
            Self::SecretService => "secret-service",
            Self::MemoryMock => "memory-mock",
            Self::Unsupported => "unsupported",
        }
    }

    /// Whether credentials written to this backend survive process exit.
    pub const fn is_persistent(self) -> bool {
        matches!(
            self,
            Self::WindowsCredentialManager | Self::AppleKeychain | Self::SecretService
        )
    }
}

/// Backend expected for the target this crate was compiled for.
///
/// The actual keyring credential builder is chosen explicitly in
/// [`platform_builder`], so a missing platform feature is a compile error
/// rather than a silent fallback to the mock store.
pub const fn compiled_backend() -> SecretBackend {
    #[cfg(target_os = "windows")]
    {
        SecretBackend::WindowsCredentialManager
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        SecretBackend::AppleKeychain
    }
    #[cfg(any(
        target_os = "linux",
        target_os = "freebsd",
        target_os = "openbsd"
    ))]
    {
        SecretBackend::SecretService
    }
    #[cfg(not(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "ios",
        target_os = "linux",
        target_os = "freebsd",
        target_os = "openbsd"
    )))]
    {
        SecretBackend::MemoryMock
    }
}

/// Reject mock / non-persistent credential stores.
///
/// `persistence` comes from the actual keyring credential builder via
/// `CredentialBuilderApi::persistence()`; the keyring mock store reports
/// `EntryOnly` while all native stores report `UntilDelete`.
pub fn validate_backend(
    backend: SecretBackend,
    persistence: CredentialPersistence,
) -> Result<(), SecretsError> {
    if !backend.is_persistent() || !matches!(persistence, CredentialPersistence::UntilDelete) {
        return Err(non_persistent_backend_error(
            backend.name(),
            persistence_label(persistence),
        ));
    }
    Ok(())
}

fn persistence_label(persistence: CredentialPersistence) -> &'static str {
    match persistence {
        CredentialPersistence::UntilDelete => "until-delete",
        CredentialPersistence::UntilReboot => "until-reboot",
        CredentialPersistence::ProcessOnly => "process-only",
        CredentialPersistence::EntryOnly => "entry-only",
        _ => "unknown",
    }
}

fn non_persistent_backend_error(backend: &str, persistence: &str) -> SecretsError {
    SecretsError::BackendUnavailable {
        reference: KEYCHAIN_SCOPE.to_string(),
        detail: format!(
            "non-persistent keychain backend '{backend}' (persistence: {persistence}) refused; \
             a native OS keychain is required and mock/plaintext fallback is prohibited"
        ),
    }
}

/// Stable backend abstraction used by the resolver and injectable in tests.
///
/// Implementations are account-addressed and must not leak secret values in
/// returned errors. The default implementation [`KeyringStore`] wraps the
/// platform-native `keyring` credential store.
pub trait SecretStore: Send + Sync {
    fn backend(&self) -> SecretBackend;
    fn get(&self, service: &str, reference: &SecretRef) -> Result<SecretValue, SecretsError>;
    fn set(
        &self,
        service: &str,
        reference: &SecretRef,
        value: &SecretValue,
    ) -> Result<(), SecretsError>;
    fn delete(&self, service: &str, reference: &SecretRef) -> Result<(), SecretsError>;
}

/// Platform-native keychain store backed by `keyring` 3.x.
pub struct KeyringStore {
    builder: Box<CredentialBuilder>,
    backend: SecretBackend,
}

impl KeyringStore {
    /// Create the store for the current platform, refusing mock backends.
    pub fn system() -> Result<Self, SecretsError> {
        let backend = compiled_backend();
        let Some(builder) = platform_builder() else {
            return Err(non_persistent_backend_error(
                backend.name(),
                "unsupported-platform",
            ));
        };
        Self::from_builder(builder, backend)
    }

    fn from_builder(
        builder: Box<CredentialBuilder>,
        backend: SecretBackend,
    ) -> Result<Self, SecretsError> {
        validate_backend(backend, builder.persistence())?;
        Ok(Self { builder, backend })
    }

    fn entry(&self, service: &str, reference: &SecretRef) -> Result<Entry, SecretsError> {
        let credential = self
            .builder
            .build(None, service, &reference.account())
            .map_err(|e| map_keyring_error(e, &reference.uri()))?;
        Ok(Entry::new_with_credential(credential))
    }
}

impl fmt::Debug for KeyringStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyringStore")
            .field("backend", &self.backend)
            .finish()
    }
}

impl SecretStore for KeyringStore {
    fn backend(&self) -> SecretBackend {
        self.backend
    }

    fn get(&self, service: &str, reference: &SecretRef) -> Result<SecretValue, SecretsError> {
        let uri = reference.uri();
        let entry = self.entry(service, reference)?;
        let password = entry
            .get_password()
            .map_err(|e| map_keyring_error(e, &uri))?;
        Ok(SecretValue::from_plain(password))
    }

    fn set(
        &self,
        service: &str,
        reference: &SecretRef,
        value: &SecretValue,
    ) -> Result<(), SecretsError> {
        let uri = reference.uri();
        let entry = self.entry(service, reference)?;
        entry
            .set_password(value.expose())
            .map_err(|e| map_keyring_error(e, &uri))
    }

    fn delete(&self, service: &str, reference: &SecretRef) -> Result<(), SecretsError> {
        let uri = reference.uri();
        let entry = self.entry(service, reference)?;
        entry
            .delete_credential()
            .map_err(|e| map_keyring_error(e, &uri))
    }
}

/// Explicitly select the platform credential builder. Missing features fail to
/// compile here, preventing keyring's implicit mock fallback.
#[cfg(target_os = "windows")]
fn platform_builder() -> Option<Box<CredentialBuilder>> {
    Some(keyring::windows::default_credential_builder())
}

#[cfg(target_os = "macos")]
fn platform_builder() -> Option<Box<CredentialBuilder>> {
    Some(keyring::macos::default_credential_builder())
}

#[cfg(target_os = "ios")]
fn platform_builder() -> Option<Box<CredentialBuilder>> {
    Some(keyring::ios::default_credential_builder())
}

#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd"
))]
fn platform_builder() -> Option<Box<CredentialBuilder>> {
    Some(keyring::secret_service::default_credential_builder())
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd"
)))]
fn platform_builder() -> Option<Box<CredentialBuilder>> {
    None
}

/// Keyring call serialized onto a single dedicated worker thread.
///
/// All requests are processed in FIFO order by one OS thread named
/// `rabby-keychain`, so concurrent callers cannot race inside Windows
/// Credential Manager or the synchronous D-Bus Secret Service client.
pub struct SerializedSecretStore {
    tx: mpsc::Sender<Request>,
    backend: SecretBackend,
}

enum Request {
    Get {
        service: String,
        reference: SecretRef,
        reply: mpsc::SyncSender<Result<SecretValue, SecretsError>>,
    },
    Set {
        service: String,
        reference: SecretRef,
        value: SecretValue,
        reply: mpsc::SyncSender<Result<(), SecretsError>>,
    },
    Delete {
        service: String,
        reference: SecretRef,
        reply: mpsc::SyncSender<Result<(), SecretsError>>,
    },
}

impl fmt::Debug for SerializedSecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SerializedSecretStore")
            .field("backend", &self.backend)
            .finish()
    }
}

impl SerializedSecretStore {
    /// Start the dedicated worker for `store`.
    ///
    /// Refuses non-persistent stores (e.g. the keyring mock or a test double
    /// that declares [`SecretBackend::MemoryMock`]) before any operation runs.
    pub fn new(store: Box<dyn SecretStore>) -> Result<Self, SecretsError> {
        let backend = store.backend();
        if !backend.is_persistent() {
            return Err(non_persistent_backend_error(backend.name(), "non-persistent"));
        }
        let (tx, rx) = mpsc::channel::<Request>();
        thread::Builder::new()
            .name(format!("{}-keychain", rabby_brand::SLUG))
            .spawn(move || worker_loop(store, rx))
            .map_err(|e| SecretsError::BackendUnavailable {
                reference: KEYCHAIN_SCOPE.to_string(),
                detail: format!("failed to start keychain worker thread: {e}"),
            })?;
        Ok(Self { tx, backend })
    }

    /// Backend used by this worker.
    pub fn backend(&self) -> SecretBackend {
        self.backend
    }

    /// Resolve a secret reference.
    pub fn get(&self, service: &str, reference: &SecretRef) -> Result<SecretValue, SecretsError> {
        self.request(reference, |reply| Request::Get {
            service: service.to_string(),
            reference: reference.clone(),
            reply,
        })
    }

    /// Store a secret value.
    pub fn set(
        &self,
        service: &str,
        reference: &SecretRef,
        value: &SecretValue,
    ) -> Result<(), SecretsError> {
        self.request(reference, |reply| Request::Set {
            service: service.to_string(),
            reference: reference.clone(),
            value: value.clone(),
            reply,
        })
    }

    /// Delete a stored secret.
    pub fn delete(&self, service: &str, reference: &SecretRef) -> Result<(), SecretsError> {
        self.request(reference, |reply| Request::Delete {
            service: service.to_string(),
            reference: reference.clone(),
            reply,
        })
    }

    fn request<T>(
        &self,
        reference: &SecretRef,
        build: impl FnOnce(mpsc::SyncSender<Result<T, SecretsError>>) -> Request,
    ) -> Result<T, SecretsError> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.tx
            .send(build(reply_tx))
            .map_err(|_| worker_unavailable(&reference.uri()))?;
        reply_rx
            .recv()
            .map_err(|_| worker_unavailable(&reference.uri()))?
    }
}

fn worker_unavailable(reference: &str) -> SecretsError {
    SecretsError::BackendUnavailable {
        reference: reference.to_string(),
        detail: "keychain worker thread is not running".to_string(),
    }
}

fn worker_loop(store: Box<dyn SecretStore>, rx: mpsc::Receiver<Request>) {
    while let Ok(request) = rx.recv() {
        match request {
            Request::Get {
                service,
                reference,
                reply,
            } => {
                let result = guarded(&reference, || store.get(&service, &reference));
                let _ = reply.send(result);
            }
            Request::Set {
                service,
                reference,
                value,
                reply,
            } => {
                let result = guarded(&reference, || store.set(&service, &reference, &value));
                let _ = reply.send(result);
            }
            Request::Delete {
                service,
                reference,
                reply,
            } => {
                let result = guarded(&reference, || store.delete(&service, &reference));
                let _ = reply.send(result);
            }
        }
    }
}

/// Catch panics from the underlying keychain library so one failure does not
/// kill the serialized worker for later requests.
fn guarded<T>(
    reference: &SecretRef,
    operation: impl FnOnce() -> Result<T, SecretsError>,
) -> Result<T, SecretsError> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(operation)) {
        Ok(result) => result,
        Err(_) => Err(SecretsError::Keychain {
            reference: reference.uri(),
            detail: "keychain backend panicked".to_string(),
        }),
    }
}

/// Process-wide serialized system keychain store (lazily started).
fn system_store() -> Result<&'static SerializedSecretStore, SecretsError> {
    static STORE: OnceLock<Result<SerializedSecretStore, SecretsError>> = OnceLock::new();
    STORE
        .get_or_init(|| {
            let store = KeyringStore::system()?;
            SerializedSecretStore::new(Box::new(store))
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Validate the system keychain backend without touching any entry.
pub fn check_system_backend() -> Result<SecretBackend, SecretsError> {
    system_store().map(|store| store.backend())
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
///
/// Calls are synchronous from the caller's point of view but execute on the
/// dedicated `rabby-keychain` worker thread (serialized FIFO). Async callers
/// should wrap them in `spawn_blocking` (as `adapter-ssh` does).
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

    /// Active backend, or [`SecretsError::BackendUnavailable`] if none is usable.
    pub fn backend(&self) -> Result<SecretBackend, SecretsError> {
        check_system_backend()
    }

    /// Self-check used at startup: verifies a persistent native keychain exists
    /// and the serialized worker is running.
    pub fn self_check(&self) -> Result<SecretBackend, SecretsError> {
        self.backend()
    }

    /// Resolve a `secret://` URI to a `SecretString`-backed value.
    pub fn resolve(&self, uri: &str) -> Result<SecretValue, SecretsError> {
        let reference = SecretRef::parse(uri)?;
        self.resolve_ref(&reference)
    }

    /// Resolve a parsed [`SecretRef`].
    pub fn resolve_ref(&self, reference: &SecretRef) -> Result<SecretValue, SecretsError> {
        system_store()?.get(&self.service_name, reference)
    }

    /// Store a secret value referenced by `uri`.
    pub fn set(&self, uri: &str, value: &str) -> Result<(), SecretsError> {
        let reference = SecretRef::parse(uri)?;
        let secret = SecretValue::from_plain(value);
        system_store()?.set(&self.service_name, &reference, &secret)
    }

    /// Delete a secret entry.
    pub fn delete(&self, uri: &str) -> Result<(), SecretsError> {
        let reference = SecretRef::parse(uri)?;
        system_store()?.delete(&self.service_name, &reference)
    }

    /// Check whether an entry is configured without exposing its value to the caller.
    /// GUI uses this to display "已配置 / 未配置".
    pub fn is_configured(&self, uri: &str) -> bool {
        self.resolve(uri).is_ok()
    }
}

/// Map keyring errors to stable `SecretsError`s without leaking values.
pub fn map_keyring_error(err: keyring::Error, reference: &str) -> SecretsError {
    match err {
        keyring::Error::NoEntry => SecretsError::NotFound(reference.to_string()),
        keyring::Error::PlatformFailure(e) | keyring::Error::NoStorageAccess(e) => {
            SecretsError::BackendUnavailable {
                reference: reference.to_string(),
                detail: e.to_string(),
            }
        }
        keyring::Error::BadEncoding(_) => SecretsError::Keychain {
            reference: reference.to_string(),
            detail: "stored secret is not valid UTF-8".to_string(),
        },
        keyring::Error::TooLong(name, limit) => SecretsError::Keychain {
            reference: reference.to_string(),
            detail: format!("keychain attribute '{name}' exceeds platform limit of {limit}"),
        },
        keyring::Error::Invalid(attribute, reason) => SecretsError::Keychain {
            reference: reference.to_string(),
            detail: format!("invalid keychain attribute '{attribute}': {reason}"),
        },
        keyring::Error::Ambiguous(_) => SecretsError::Keychain {
            reference: reference.to_string(),
            detail: "multiple keychain entries matched".to_string(),
        },
        _ => SecretsError::Keychain {
            reference: reference.to_string(),
            detail: "unexpected keychain error".to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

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
        assert_eq!(
            "secret://mcp/github/token".parse::<SecretRef>().unwrap(),
            r.with("mcp", "github", "token")
        );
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
            assert!(
                matches!(SecretRef::parse(bad), Err(SecretsError::InvalidFormat(_))),
                "{bad}"
            );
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
    fn compiled_backend_is_native_and_persistent() {
        let backend = compiled_backend();
        if cfg!(any(
            target_os = "windows",
            target_os = "macos",
            target_os = "ios",
            target_os = "linux",
            target_os = "freebsd",
            target_os = "openbsd"
        )) {
            assert!(backend.is_persistent(), "{backend:?}");
        } else {
            assert_eq!(backend, SecretBackend::MemoryMock);
            assert!(!backend.is_persistent());
        }
        #[cfg(target_os = "windows")]
        assert_eq!(backend, SecretBackend::WindowsCredentialManager);
        #[cfg(all(any(target_os = "macos", target_os = "ios")))]
        assert_eq!(backend, SecretBackend::AppleKeychain);
        #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd"))]
        assert_eq!(backend, SecretBackend::SecretService);
    }

    #[test]
    fn mock_backend_is_refused() {
        // The compiled keyring mock builder reports EntryOnly persistence.
        let mock_persistence = keyring::mock::default_credential_builder().persistence();
        let err = validate_backend(SecretBackend::MemoryMock, mock_persistence).unwrap_err();
        assert!(matches!(err, SecretsError::BackendUnavailable { .. }));
        let msg = err.to_string();
        assert!(msg.contains("non-persistent"));
        assert!(msg.contains("memory-mock"));

        // Even a store that labels itself native but uses a mock persistence is refused.
        let err = validate_backend(
            SecretBackend::WindowsCredentialManager,
            keyring::credential::CredentialPersistence::ProcessOnly,
        )
        .unwrap_err();
        assert!(matches!(err, SecretsError::BackendUnavailable { .. }));

        // Native backends with on-disk persistence are accepted.
        validate_backend(
            SecretBackend::WindowsCredentialManager,
            keyring::credential::CredentialPersistence::UntilDelete,
        )
        .unwrap();
        validate_backend(
            SecretBackend::SecretService,
            keyring::credential::CredentialPersistence::UntilDelete,
        )
        .unwrap();
        validate_backend(
            SecretBackend::AppleKeychain,
            keyring::credential::CredentialPersistence::UntilDelete,
        )
        .unwrap();

        // A mock-backed KeyringStore cannot be constructed.
        let err = KeyringStore::from_builder(
            keyring::mock::default_credential_builder(),
            SecretBackend::MemoryMock,
        )
        .unwrap_err();
        assert!(matches!(err, SecretsError::BackendUnavailable { .. }));
    }

    #[test]
    fn serialized_store_refuses_mock_store_before_running_ops() {
        let store = FakeStore::new(SecretBackend::MemoryMock);
        let calls = store.calls.clone();
        let err = SerializedSecretStore::new(Box::new(store)).unwrap_err();
        assert!(matches!(err, SecretsError::BackendUnavailable { .. }));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn error_mapping_is_stable_and_safe() {
        let reference = "secret://team/id/field";
        assert!(matches!(
            map_keyring_error(keyring::Error::NoEntry, reference),
            SecretsError::NotFound(r) if r == reference
        ));
        let platform: Box<dyn std::error::Error + Send + Sync> =
            Box::new(std::io::Error::new(std::io::ErrorKind::Other, "no dbus"));
        assert!(matches!(
            map_keyring_error(keyring::Error::PlatformFailure(platform), reference),
            SecretsError::BackendUnavailable { .. }
        ));
        let access: Box<dyn std::error::Error + Send + Sync> =
            Box::new(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "locked"));
        assert!(matches!(
            map_keyring_error(keyring::Error::NoStorageAccess(access), reference),
            SecretsError::BackendUnavailable { .. }
        ));
        let bad = map_keyring_error(
            keyring::Error::BadEncoding(b"super-secret-bytes".to_vec()),
            reference,
        );
        assert!(matches!(bad, SecretsError::Keychain { .. }));
        assert!(!bad.to_string().contains("super-secret-bytes"));
        let too_long = map_keyring_error(keyring::Error::TooLong("user".into(), 512), reference);
        assert!(too_long.to_string().contains("exceeds platform limit"));
        let invalid = map_keyring_error(
            keyring::Error::Invalid("user".into(), "contains NUL".into()),
            reference,
        );
        assert!(invalid.to_string().contains("contains NUL"));
    }

    /// Test double implementing the stable `SecretStore` abstraction.
    #[derive(Clone)]
    struct FakeStore {
        backend: SecretBackend,
        values: Arc<Mutex<Vec<(String, String)>>>,
        calls: Arc<AtomicUsize>,
        active: Arc<AtomicUsize>,
        max_active: Arc<AtomicUsize>,
        worker_threads: Arc<Mutex<Vec<thread::ThreadId>>>,
    }

    impl FakeStore {
        fn new(backend: SecretBackend) -> Self {
            Self {
                backend,
                values: Arc::new(Mutex::new(Vec::new())),
                calls: Arc::new(AtomicUsize::new(0)),
                active: Arc::new(AtomicUsize::new(0)),
                max_active: Arc::new(AtomicUsize::new(0)),
                worker_threads: Arc::new(Mutex::new(Vec::new())),
            }
        }

        fn enter(&self) {
            let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_active.fetch_max(active, Ordering::SeqCst);
            self.worker_threads
                .lock()
                .unwrap()
                .push(thread::current().id());
            self.calls.fetch_add(1, Ordering::SeqCst);
        }

        fn leave(&self) {
            self.active.fetch_sub(1, Ordering::SeqCst);
        }
    }

    impl SecretStore for FakeStore {
        fn backend(&self) -> SecretBackend {
            self.backend
        }

        fn get(&self, service: &str, reference: &SecretRef) -> Result<SecretValue, SecretsError> {
            self.enter();
            thread::sleep(Duration::from_millis(15));
            let key = format!("{service}|{}", reference.account());
            let found = self
                .values
                .lock()
                .unwrap()
                .iter()
                .rev()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.clone());
            self.leave();
            match found {
                Some(value) => Ok(SecretValue::from_plain(value)),
                None => Err(SecretsError::NotFound(reference.uri())),
            }
        }

        fn set(
            &self,
            service: &str,
            reference: &SecretRef,
            value: &SecretValue,
        ) -> Result<(), SecretsError> {
            self.enter();
            thread::sleep(Duration::from_millis(15));
            self.values
                .lock()
                .unwrap()
                .push((format!("{service}|{}", reference.account()), value.expose().to_string()));
            self.leave();
            Ok(())
        }

        fn delete(&self, service: &str, reference: &SecretRef) -> Result<(), SecretsError> {
            self.enter();
            let key = format!("{service}|{}", reference.account());
            let mut values = self.values.lock().unwrap();
            let before = values.len();
            values.retain(|(k, _)| *k != key);
            let existed = values.len() != before;
            drop(values);
            self.leave();
            if existed {
                Ok(())
            } else {
                Err(SecretsError::NotFound(reference.uri()))
            }
        }
    }

    #[test]
    fn serialized_store_runs_all_ops_on_one_dedicated_thread_in_order() {
        let fake = FakeStore::new(SecretBackend::WindowsCredentialManager);
        let values = fake.values.clone();
        let max_active = fake.max_active.clone();
        let worker_threads = fake.worker_threads.clone();
        let store = Arc::new(SerializedSecretStore::new(Box::new(fake)).unwrap());

        let ref_a = SecretRef::parse("secret://ssh/a/password").unwrap();
        let ref_b = SecretRef::parse("secret://ssh/b/token").unwrap();
        let caller = thread::current().id();

        // Concurrent writers across different accounts must not overlap inside
        // the backend and must execute FIFO on the dedicated worker thread.
        let mut handles = Vec::new();
        for i in 0..8 {
            let store = store.clone();
            let reference = if i % 2 == 0 { ref_a.clone() } else { ref_b.clone() };
            handles.push(thread::spawn(move || {
                store
                    .set(
                        SERVICE_NAME,
                        &reference,
                        &SecretValue::from_plain(format!("value-{i}")),
                    )
                    .unwrap();
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }

        assert_eq!(max_active.load(Ordering::SeqCst), 1, "keychain calls must be serialized");
        let ids = worker_threads.lock().unwrap();
        assert!(!ids.is_empty());
        assert!(ids.iter().all(|id| *id != caller), "ops must leave caller thread");
        assert!(ids.windows(2).all(|w| w[0] == w[1]), "all ops share one worker thread");
        drop(ids);

        // Concurrent writers across accounts may enqueue in any thread order,
        // but the worker must still apply them strictly serially; the last
        // enqueued write for each account wins (the fake stores a stack).
        // Derive the expected winners from actual execution order rather than
        // assuming OS thread spawn order.
        let (expected_a, expected_b) = {
            let stored = values.lock().unwrap();
            let last_for = |suffix: &str| {
                stored
                    .iter()
                    .rev()
                    .find(|(k, _)| k.ends_with(suffix))
                    .map(|(_, v)| v.clone())
                    .expect("every account was written")
            };
            (last_for("ssh/a/password"), last_for("ssh/b/token"))
        };
        assert!(expected_a.starts_with("value-"));
        assert!(expected_b.starts_with("value-"));
        assert_eq!(store.get(SERVICE_NAME, &ref_a).unwrap().expose(), expected_a.as_str());
        assert_eq!(store.get(SERVICE_NAME, &ref_b).unwrap().expose(), expected_b.as_str());

        store.delete(SERVICE_NAME, &ref_a).unwrap();
        assert!(matches!(
            store.get(SERVICE_NAME, &ref_a),
            Err(SecretsError::NotFound(_))
        ));
        assert_eq!(
            values
                .lock()
                .unwrap()
                .iter()
                .filter(|(k, _)| k.ends_with("ssh/a/password"))
                .count(),
            0
        );
        assert_eq!(store.get(SERVICE_NAME, &ref_b).unwrap().expose(), expected_b.as_str());
    }

    #[test]
    fn backend_self_check_shape() {
        // On a real desktop this returns the native backend; in headless Linux
        // CI without a Secret Service it may return BackendUnavailable. Either
        // way it must never report a non-persistent backend as usable.
        match check_system_backend() {
            Ok(backend) => assert!(backend.is_persistent(), "{backend:?}"),
            Err(SecretsError::BackendUnavailable { .. }) => {}
            Err(other) => panic!("unexpected self-check error: {other:?}"),
        }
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
