//! SDK client: connection options, version negotiation and handles to the
//! operation/event modules.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use dotterm_core_client::{
    AsyncClient, AsyncEventConnection, ClientError, HelloInfo, DEFAULT_CALL_TIMEOUT,
    DEFAULT_CONNECT_TIMEOUT,
};
use dotterm_protocol::{ClientSource, CAP_SDK_HANDSHAKE, CAP_SDK_SOURCE};
use tokio::sync::watch;

use crate::error::{ErrorCode, SdkError};
use crate::events::{Events, SDK_VERSION};
use crate::ops::{CommandOps, ProfileOps, SessionOps, SystemOps};
use crate::plugin::PluginOps;

/// Retry policy for explicit idempotent reads and `session.reconnect`.
/// Default is disabled (`max_retries = 0`); write operations are never retried
/// automatically regardless of this setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    pub max_retries: u32,
    pub base_delay_ms: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 0,
            base_delay_ms: 100,
        }
    }
}

impl RetryPolicy {
    /// Create a policy allowing `max_retries` retries for transient errors.
    pub fn new(max_retries: u32) -> Self {
        Self {
            max_retries,
            ..Self::default()
        }
    }

    pub fn with_base_delay_ms(mut self, base_delay_ms: u64) -> Self {
        self.base_delay_ms = base_delay_ms;
        self
    }

    pub(crate) fn delay_for_attempt(&self, attempt: u32) -> Duration {
        if self.base_delay_ms == 0 {
            return Duration::ZERO;
        }
        let shift = attempt.min(10);
        let factor = 1u64.checked_shl(shift).unwrap_or(u64::MAX);
        Duration::from_millis(self.base_delay_ms.saturating_mul(factor))
    }
}

/// Options controlling [`Client::connect`].
///
/// `auto_start_core` defaults to **false**: like the MCP Server, the SDK never
/// launches a Core daemon implicitly (no hidden side effects); a missing Core
/// returns the stable `core_unavailable` error. Set `auto_start_core(true)`
/// explicitly for desktop/tooling embeds that want ordinary CLI-like
/// auto-start semantics (`dotterm-core` located via `DOTTERM_CORE`/sibling).
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ClientOptions {
    /// Explicit socket/pipe name; `None` uses `DOTTERM_SOCKET` or the default
    /// per-user local socket.
    pub socket: Option<String>,
    /// `client_name` reported in `system.hello`/`system.negotiate`.
    pub client_name: String,
    /// Per-request IPC timeout (default 60s).
    pub call_timeout: Duration,
    /// Local connection timeout (default 10s).
    pub connect_timeout: Duration,
    /// Bounded event queue capacity per subscription (default 256).
    pub event_queue_capacity: usize,
    /// Opt-in Core auto-start; default false (no hidden process spawning).
    pub auto_start_core: bool,
    /// Retry policy for idempotent reads/reconnect; default disabled.
    pub retry: RetryPolicy,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            socket: None,
            client_name: "dotterm-sdk".to_string(),
            call_timeout: DEFAULT_CALL_TIMEOUT,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            event_queue_capacity: 256,
            auto_start_core: false,
            retry: RetryPolicy::default(),
        }
    }
}

impl ClientOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn socket(mut self, socket: impl Into<String>) -> Self {
        self.socket = Some(socket.into());
        self
    }

    pub fn client_name(mut self, name: impl Into<String>) -> Self {
        self.client_name = name.into();
        self
    }

    pub fn call_timeout(mut self, timeout: Duration) -> Self {
        self.call_timeout = timeout;
        self
    }

    pub fn connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }

    pub fn event_queue_capacity(mut self, capacity: usize) -> Self {
        self.event_queue_capacity = capacity.max(1);
        self
    }

    /// Explicitly opt into launching Core when the socket is unreachable.
    pub fn auto_start_core(mut self, enabled: bool) -> Self {
        self.auto_start_core = enabled;
        self
    }

    pub fn retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }
}

/// Negotiated handshake result captured at [`Client::connect`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Handshake {
    /// Wire protocol version spoken by Core (must match SDK support).
    pub protocol_version: u32,
    /// Capabilities advertised by Core.
    pub capabilities: Vec<String>,
    /// Core crate version (`system.status`).
    pub core_version: String,
    /// SDK crate version reported to Core.
    pub client_version: String,
    /// Whether the capability-gated `system.negotiate` extension was used.
    pub negotiated: bool,
}

impl Handshake {
    pub fn supports(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|cap| cap == capability)
    }
}

/// Cooperative cancellation token for long-running SDK operations (e.g.
/// [`crate::SessionOps::wait_with`]). Cloneable; calling [`Self::cancel`] wakes
/// every waiter.
#[derive(Debug, Clone)]
pub struct Cancellation {
    tx: Arc<watch::Sender<bool>>,
}

impl Default for Cancellation {
    fn default() -> Self {
        Self::new()
    }
}

impl Cancellation {
    pub fn new() -> Self {
        let (tx, _rx) = watch::channel(false);
        Self {
            tx: Arc::new(tx),
        }
    }

    /// Request cancellation; idempotent.
    pub fn cancel(&self) {
        // `send` fails when no receiver is currently subscribed, so use
        // `send_replace` to update the stored value unconditionally.
        let _ = self.tx.send_replace(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.tx.borrow()
    }

    /// Resolves once [`Self::cancel`] has been called (immediately when already
    /// cancelled).
    pub async fn cancelled(&self) {
        let mut rx = self.tx.subscribe();
        loop {
            if *rx.borrow() {
                return;
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    }
}

/// Resolve the socket/pipe name for `options` (explicit > `DOTTERM_SOCKET` >
/// default per-user local socket).
pub(crate) fn resolve_socket(options: &ClientOptions) -> String {
    dotterm_core_client::resolve_socket_name(options.socket.as_deref())
}

/// Explicitly opt-in Core auto-start (`ensure_core_running`); default no-op.
pub(crate) async fn maybe_auto_start_core(
    options: &ClientOptions,
    socket: &str,
) -> Result<(), SdkError> {
    if !options.auto_start_core {
        return Ok(());
    }
    let probe_socket = socket.to_string();
    tokio::task::spawn_blocking(move || dotterm_core_client::ensure_core_running(&probe_socket))
        .await
        .map_err(|e| {
            SdkError::new(
                ErrorCode::CoreUnavailable,
                format!("Core auto-start worker failed: {e}"),
            )
        })?
        .map_err(SdkError::from)
        .map(|_| ())
}

/// Open a long-lived event connection, run the SDK handshake and verify the
/// Core speaks a compatible protocol version.
///
/// For `ClientSource::Plugin`, only `system.hello` is sent: Core requires
/// `plugin.hello` to be the very next request on a plugin connection, so the
/// capability-gated `system.negotiate` step is skipped (the hello response
/// already carries capabilities).
pub(crate) async fn connect_event_connection(
    socket: &str,
    options: &ClientOptions,
    source: ClientSource,
) -> Result<(AsyncEventConnection, HelloInfo), SdkError> {
    let mut conn = AsyncEventConnection::connect_with_timeouts(
        socket,
        source,
        options.connect_timeout,
        options.call_timeout,
    )
    .await
    .map_err(SdkError::from)?;
    conn = conn.with_client_name(options.client_name.clone());
    let hello = if source == ClientSource::Plugin {
        conn.handshake_hello_only().await
    } else {
        conn.handshake(SDK_VERSION).await
    }
    .map_err(SdkError::from)?;
    Ok((conn, hello))
}

/// Dotterm SDK client. Cheap to clone; operations are safe to call
/// concurrently (each request uses its own IPC connection in the shared
/// operation layer, matching the MCP Server; event subscriptions hold a
/// dedicated long-lived connection).
#[derive(Debug, Clone)]
pub struct Client {
    inner: AsyncClient,
    socket: String,
    options: ClientOptions,
    handshake: Handshake,
}

impl Client {
    /// Connect to Core, negotiate capabilities and return a ready client.
    ///
    /// Fails with `core_unavailable` when Core is not reachable; Core is not
    /// launched unless [`ClientOptions::auto_start_core`] is explicitly enabled.
    pub async fn connect(options: ClientOptions) -> Result<Self, SdkError> {
        let socket = resolve_socket(&options);
        maybe_auto_start_core(&options, &socket).await?;
        let inner = AsyncClient::new(socket.clone(), ClientSource::Sdk)
            .with_call_timeout(options.call_timeout)
            .with_connect_timeout(options.connect_timeout)
            .with_client_name(options.client_name.clone());

        let inner_for_retry = inner.clone();
        let status = retry_policy_read(options.retry, move || {
            let inner = inner_for_retry.clone();
            async move { inner.handshake(SDK_VERSION).await.map_err(SdkError::from) }
        })
        .await?;

        if !status
            .capabilities
            .iter()
            .any(|cap| cap == CAP_SDK_SOURCE)
        {
            return Err(SdkError::unsupported_capability(CAP_SDK_SOURCE));
        }
        let negotiated = status
            .capabilities
            .iter()
            .any(|cap| cap == CAP_SDK_HANDSHAKE);
        let handshake = Handshake {
            protocol_version: status.protocol_version,
            capabilities: status.capabilities,
            core_version: status.version,
            client_version: SDK_VERSION.to_string(),
            negotiated,
        };
        Ok(Self {
            inner,
            socket,
            options,
            handshake,
        })
    }

    /// Handshake captured at connect time.
    pub fn handshake(&self) -> &Handshake {
        &self.handshake
    }

    /// Capabilities advertised by the connected Core.
    pub fn capabilities(&self) -> &[String] {
        &self.handshake.capabilities
    }

    /// Whether Core advertised `capability`.
    pub fn supports(&self, capability: &str) -> bool {
        self.handshake.supports(capability)
    }

    /// Resolved local IPC socket/pipe name.
    pub fn socket(&self) -> &str {
        &self.socket
    }

    /// Fixed audit source name (`"sdk"`; cannot be overridden).
    pub fn source(&self) -> &'static str {
        "sdk"
    }

    pub fn options(&self) -> &ClientOptions {
        &self.options
    }

    /// `system.*` operations handle.
    pub fn system(&self) -> SystemOps<'_> {
        SystemOps::new(self)
    }

    /// `profile.*` operations handle.
    pub fn profiles(&self) -> ProfileOps<'_> {
        ProfileOps::new(self)
    }

    /// `session.*` operations handle.
    pub fn sessions(&self) -> SessionOps<'_> {
        SessionOps::new(self)
    }

    /// `command.run` operations handle.
    pub fn commands(&self) -> CommandOps<'_> {
        CommandOps::new(self)
    }

    /// `plugin.list` / `plugin.status` / `plugin.action` management handle.
    pub fn plugins(&self) -> PluginOps<'_> {
        PluginOps::new(self)
    }

    /// Event subscription handle.
    pub fn events(&self) -> Events<'_> {
        Events::new(self)
    }

    pub(crate) fn async_client(&self) -> &AsyncClient {
        &self.inner
    }

    pub(crate) fn require_capability(&self, capability: &str) -> Result<(), SdkError> {
        if self.supports(capability) {
            Ok(())
        } else {
            Err(SdkError::unsupported_capability(capability))
        }
    }

    pub(crate) async fn open_event_connection(&self) -> Result<AsyncEventConnection, SdkError> {
        let (conn, hello) =
            connect_event_connection(&self.socket, &self.options, ClientSource::Sdk).await?;
        if !hello
            .capabilities
            .iter()
            .any(|cap| cap == CAP_SDK_SOURCE)
        {
            return Err(SdkError::unsupported_capability(CAP_SDK_SOURCE));
        }
        Ok(conn)
    }

    /// Idempotent read with optional retry from [`RetryPolicy`]. The factory
    /// receives a fresh clone of the shared client for each attempt.
    pub(crate) async fn read_call<T, F>(&self, mut operation: F) -> Result<T, SdkError>
    where
        F: FnMut(AsyncClient) -> std::pin::Pin<Box<dyn Future<Output = Result<T, ClientError>> + Send>>,
    {
        retry_policy_read(self.options.retry, move || {
            let future = operation(self.inner.clone());
            async move { future.await.map_err(SdkError::from) }
        })
        .await
    }

    /// Write operation: never retried automatically.
    pub(crate) async fn write_call<T, F, Fut>(&self, operation: F) -> Result<T, SdkError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T, ClientError>>,
    {
        operation().await.map_err(SdkError::from)
    }
}

async fn retry_policy_read<T, F, Fut>(policy: RetryPolicy, mut operation: F) -> Result<T, SdkError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, SdkError>>,
{
    let mut attempt = 0u32;
    loop {
        match operation().await {
            Ok(value) => return Ok(value),
            Err(error) => {
                if attempt >= policy.max_retries || !error.retryable {
                    return Err(error);
                }
                let delay = policy.delay_for_attempt(attempt);
                attempt += 1;
                if !delay.is_zero() {
                    tokio::time::sleep(delay).await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_options_never_auto_start_and_disable_retry() {
        let options = ClientOptions::default();
        assert!(!options.auto_start_core);
        assert_eq!(options.retry.max_retries, 0);
        assert_eq!(options.call_timeout, DEFAULT_CALL_TIMEOUT);
        assert_eq!(options.connect_timeout, DEFAULT_CONNECT_TIMEOUT);
        assert!(options.event_queue_capacity > 0);
    }

    #[test]
    fn retry_policy_backoff_is_bounded() {
        let policy = RetryPolicy::new(3).with_base_delay_ms(100);
        assert_eq!(policy.delay_for_attempt(0), Duration::from_millis(100));
        assert_eq!(policy.delay_for_attempt(1), Duration::from_millis(200));
        assert_eq!(policy.delay_for_attempt(2), Duration::from_millis(400));
        assert_eq!(policy.delay_for_attempt(50), Duration::from_millis(100 * 1024));
        let fast = RetryPolicy::new(2).with_base_delay_ms(0);
        assert_eq!(fast.delay_for_attempt(1), Duration::ZERO);
    }

    #[tokio::test]
    async fn missing_core_returns_stable_core_unavailable_without_spawning() {
        let socket = format!(
            "dotterm-sdk-missing-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let err = Client::connect(ClientOptions::default().socket(socket))
            .await
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::CoreUnavailable);
        assert_eq!(err.code_str(), "core_unavailable");
        assert!(err.retryable);
    }
}
