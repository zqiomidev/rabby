//! Embedded MCP Streamable HTTP listener lifecycle (docs/06 §4).
//!
//! Core owns the listener inside its own process, reusing `rabby-mcp-server`
//! (the same rmcp tools, `core-client` operation layer, permission policy and
//! bearer auth as the external binary). Tool calls self-connect to Core over
//! the local IPC socket with the fixed `source=mcp`, so audit semantics and
//! parameter/error behavior cannot drift from CLI/MCP.
//!
//! The manager never panics Core: invalid config, missing keychain token, bind
//! failures and unexpected server exits are recorded as structured status
//! (`mcp.httpStatus`, CLI `daemon status`) plus redacted logs. Graceful Core
//! shutdown stops the listener and releases the port.

use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use rabby_mcp_server::config::parse_settings;
use rabby_mcp_server::{
    auth, resolve_runtime_config, start_http_listener, HttpListenerHandle, HttpRuntimeConfig,
    ServerContext, TransportMode,
};
use rabby_profile::McpServerSettings;
use rabby_profile_store::{ProfileStore, StoreError};
use rabby_protocol::{McpHttpConnection, McpServerStatus, McpState};

/// Identifier used for the embedded listener in `Response::McpHttpStatus`.
pub const EMBEDDED_MCP_HTTP_ID: &str = "embedded";
/// Upper bound for graceful MCP HTTP shutdown during Core exit. After this
/// the listener task is aborted (and its socket released) so a stuck
/// long-poll/in-flight request can never hang Core `system.shutdown`.
pub const MCP_HTTP_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

struct Running {
    config: HttpRuntimeConfig,
    handle: HttpListenerHandle,
}

/// Owns the optional embedded Streamable HTTP listener and its read-only status.
pub struct McpHttpManager {
    socket: Option<String>,
    disabled_by_override: bool,
    reload_lock: tokio::sync::Mutex<()>,
    /// Manual service control override: `Some(true)` keeps the listener
    /// running even when `auto_start` is false, `Some(false)` keeps it stopped
    /// until an explicit start/restart, `None` follows `auto_start`.
    manual_override: Mutex<Option<bool>>,
    running: Mutex<Option<Running>>,
    status: Mutex<McpServerStatus>,
    shutdown_timeouts: AtomicU64,
}

impl std::fmt::Debug for McpHttpManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpHttpManager")
            .field("socket", &self.socket)
            .field("disabled_by_override", &self.disabled_by_override)
            .finish()
    }
}

fn base_status() -> McpServerStatus {
    McpServerStatus {
        id: EMBEDDED_MCP_HTTP_ID.to_string(),
        transport: "streamable-http".to_string(),
        enabled: true,
        state: McpState::Stopped,
        connected: false,
        tools: Vec::new(),
        error: None,
        source_profile: Some("global".to_string()),
        bind: None,
        auto_start: Some(false),
        connections: Vec::new(),
    }
}

impl McpHttpManager {
    /// Create a manager bound to Core's IPC socket. `disabled_by_override`
    /// corresponds to `--no-mcp-autostart` / `RABBY_NO_MCP_AUTOSTART`. A
    /// manager without a socket (in-memory CoreState test fixtures) never
    /// listens.
    pub fn new(socket: Option<String>, disabled_by_override: bool) -> Self {
        Self {
            socket,
            disabled_by_override,
            reload_lock: tokio::sync::Mutex::new(()),
            manual_override: Mutex::new(None),
            running: Mutex::new(None),
            status: Mutex::new(base_status()),
            shutdown_timeouts: AtomicU64::new(0),
        }
    }

    /// Number of listener shutdowns that exceeded
    /// [`MCP_HTTP_SHUTDOWN_TIMEOUT`] and had to abort the listener task.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn shutdown_timeout_count(&self) -> u64 {
        self.shutdown_timeouts.load(Ordering::Relaxed)
    }

    /// Read-only current status (never contains token values).
    pub fn status(&self) -> McpServerStatus {
        let running = self.running.lock().expect("mcp http running lock");
        let mut connections = Vec::new();
        if let Some(running) = running.as_ref() {
            if running.handle.is_finished() {
                let mut status = self.status.lock().expect("mcp http status lock");
                if status.connected {
                    status.connected = false;
                    status.state = McpState::Failed;
                    status.error = Some(
                        running
                            .handle
                            .unexpected_error()
                            .unwrap_or_else(|| {
                                "mcp_http_server_error: server stopped unexpectedly".to_string()
                            }),
                    );
                }
            } else {
                connections = running
                    .handle
                    .connections()
                    .into_iter()
                    .map(|c| McpHttpConnection {
                        id: c.id,
                        remote_addr: c.remote_addr,
                        user_agent: c.user_agent,
                        duration_seconds: c.duration_seconds,
                        idle_seconds: c.idle_seconds,
                        requests: c.requests,
                    })
                    .collect();
            }
        }
        let mut status = self.status.lock().expect("mcp http status lock").clone();
        status.connections = connections;
        status
    }

    /// Explicit operator service control (`start`/`stop`/`restart`).
    pub async fn control(
        self: &Arc<Self>,
        store: &ProfileStore,
        action: &str,
    ) -> Result<McpServerStatus, (&'static str, String)> {
        let action = action.trim().to_ascii_lowercase();
        match action.as_str() {
            "start" | "restart" => {
                *self.manual_override.lock().expect("mcp http override lock") = Some(true);
                let force = action == "restart";
                self.apply_reload(store, force).await;
                Ok(self.status())
            }
            "stop" => {
                *self.manual_override.lock().expect("mcp http override lock") = Some(false);
                let _guard = self.reload_lock.lock().await;
                self.stop_running().await;
                let (enabled, auto_start, bind, error) = match load_settings(store) {
                    Ok(settings) => {
                        let http_enabled = settings.http_enabled();
                        (
                            settings.enabled,
                            settings.auto_start(),
                            http_enabled.then(|| settings.bind().to_string()),
                            None,
                        )
                    }
                    Err((code, message)) => (
                        true,
                        false,
                        None,
                        Some(format!("{code}: {message}")),
                    ),
                };
                self.set_status(McpStatusUpdate {
                    enabled,
                    auto_start: Some(auto_start),
                    state: McpState::Stopped,
                    connected: false,
                    bind,
                    error,
                });
                Ok(self.status())
            }
            other => Err((
                "invalid_action",
                format!("unsupported MCP HTTP control action '{other}' (expected start, stop or restart)"),
            )),
        }
    }

    /// Re-evaluate `global.mcp_server` and start/stop/restart the listener.
    /// Serialized so concurrent watcher events cannot race bind/unbind.
    pub async fn reload(self: &Arc<Self>, store: &ProfileStore) {
        self.apply_reload(store, false).await;
    }

    async fn apply_reload(self: &Arc<Self>, store: &ProfileStore, force_restart: bool) {
        let _guard = self.reload_lock.lock().await;
        let settings = match load_settings(store) {
            Ok(settings) => settings,
            Err((code, message)) => {
                self.stop_running().await;
                self.record_failure(
                    true,
                    false,
                    None,
                    Some(code),
                    Some(message),
                    "embedded MCP HTTP configuration invalid; listener stopped",
                );
                return;
            }
        };

        let configured_bind = settings.bind().to_string();
        let enabled = settings.enabled;
        let auto_start = settings.auto_start();
        let http_enabled = settings.http_enabled();
        let bind_value = http_enabled.then(|| configured_bind.clone());

        // Auto-start is opt-in: disabled server / transport / auto_start (or the
        // CLI/env override) never changes existing external HTTP behavior. When
        // auto_start is requested, invalid combinations still flow through the
        // resolver below so they surface as `Failed` with a structured error.
        if self.disabled_by_override || !enabled {
            self.stop_running().await;
            self.set_status(McpStatusUpdate {
                enabled,
                auto_start: Some(auto_start),
                state: McpState::Disabled,
                connected: false,
                bind: bind_value,
                error: None,
            });
            return;
        }
        let manual = *self.manual_override.lock().expect("mcp http override lock");
        let should_run = match manual {
            Some(value) => value,
            None => auto_start,
        };
        if !should_run {
            self.stop_running().await;
            self.set_status(McpStatusUpdate {
                enabled,
                auto_start: Some(auto_start),
                state: McpState::Stopped,
                connected: false,
                bind: bind_value,
                error: None,
            });
            return;
        }

        let config = match resolve_runtime_config(&settings, None) {
            Ok(config) => config,
            Err(error) => {
                self.stop_running().await;
                self.record_failure(
                    enabled,
                    auto_start,
                    bind_value,
                    Some(&error.code),
                    Some(error.message),
                    "embedded MCP HTTP configuration invalid; listener stopped",
                );
                return;
            }
        };
        let token_ref = settings.token_secret().unwrap_or_default().to_string();
        let token = match tokio::task::spawn_blocking(move || auth::resolve_bearer_token(&token_ref))
            .await
        {
            Ok(Ok(token)) => token,
            Ok(Err(error)) => {
                self.stop_running().await;
                self.record_failure(
                    enabled,
                    auto_start,
                    bind_value,
                    Some(&error.code),
                    Some(error.message),
                    "embedded MCP HTTP bearer token unavailable; listener skipped",
                );
                return;
            }
            Err(join_error) => {
                self.stop_running().await;
                self.record_failure(
                    enabled,
                    auto_start,
                    bind_value,
                    Some("mcp_http_token_unavailable"),
                    Some(format!("token resolution worker failed: {join_error}")),
                    "embedded MCP HTTP bearer token resolution failed; listener skipped",
                );
                return;
            }
        };

        // Unchanged, healthy listener: keep it (permissions are re-read per call).
        let reuse = {
            let running = self.running.lock().expect("mcp http running lock");
            !force_restart
                && running.as_ref().map_or(false, |current| {
                    current.config == config && !current.handle.is_finished()
                })
        };
        if reuse {
            let local_bind = self
                .running
                .lock()
                .expect("mcp http running lock")
                .as_ref()
                .map(|current| current.handle.local_addr().to_string());
            self.set_status(McpStatusUpdate {
                enabled,
                auto_start: Some(auto_start),
                state: McpState::Connected,
                connected: true,
                bind: local_bind.or(bind_value),
                error: None,
            });
            return;
        }

        // Stop the previous listener first so a rebind never fails on our own
        // socket, and the old port is released before the new one is bound.
        self.stop_running().await;

        let Some(socket) = self.socket.clone() else {
            self.record_failure(
                enabled,
                auto_start,
                bind_value,
                Some("mcp_http_socket_unavailable"),
                Some("Core IPC socket name is not configured for embedded MCP HTTP".to_string()),
                "embedded MCP HTTP listener skipped: IPC socket unavailable",
            );
            return;
        };
        self.set_status(McpStatusUpdate {
            enabled,
            auto_start: Some(auto_start),
            state: McpState::Starting,
            connected: false,
            bind: bind_value.clone(),
            error: None,
        });
        let ctx = Arc::new(ServerContext::new(socket.clone(), TransportMode::Http));
        match start_http_listener(ctx, token, config.clone()).await {
            Ok(handle) => {
                let local = handle.local_addr();
                tracing::info!(
                    address = %local,
                    core_socket = %socket,
                    max_body_bytes = config.max_body_bytes,
                    max_concurrent_requests = config.max_concurrent_requests,
                    "embedded MCP Streamable HTTP listening (bearer auth required)"
                );
                *self.running.lock().expect("mcp http running lock") = Some(Running {
                    config,
                    handle,
                });
                self.set_status(McpStatusUpdate {
                    enabled,
                    auto_start: Some(auto_start),
                    state: McpState::Connected,
                    connected: true,
                    bind: Some(local.to_string()),
                    error: None,
                });
            }
            Err(error) => {
                self.record_failure(
                    enabled,
                    auto_start,
                    bind_value,
                    Some(&error.code),
                    Some(error.message),
                    "embedded MCP Streamable HTTP failed to bind/start",
                );
            }
        }
    }

    /// Stop the listener without changing the configured status beyond
    /// clearing the active connection (Core graceful shutdown).
    pub async fn stop(&self) {
        let _guard = self.reload_lock.lock().await;
        self.stop_running().await;
        let mut status = self.status.lock().expect("mcp http status lock");
        status.connected = false;
        if status.state == McpState::Connected {
            status.state = McpState::Stopped;
        }
    }

    async fn stop_running(&self) {
        let running = self.running.lock().expect("mcp http running lock").take();
        if let Some(running) = running {
            let address = running.handle.local_addr();
            let abort = running.handle.abort_handle();
            tracing::info!(
                %address,
                "stopping embedded MCP Streamable HTTP listener"
            );
            match tokio::time::timeout(MCP_HTTP_SHUTDOWN_TIMEOUT, running.handle.shutdown()).await {
                Ok(()) => {}
                Err(_) => {
                    // Force-release the listener/socket; the handler's own
                    // 3s drain deadline must never outlive Core shutdown.
                    abort.abort();
                    let total = self.shutdown_timeouts.fetch_add(1, Ordering::Relaxed) + 1;
                    tracing::warn!(
                        %address,
                        timeout_ms = MCP_HTTP_SHUTDOWN_TIMEOUT.as_millis() as u64,
                        total,
                        "embedded MCP Streamable HTTP listener shutdown timed out; listener aborted"
                    );
                }
            }
        }
    }

    fn set_status(&self, update: McpStatusUpdate) {
        if let Ok(mut status) = self.status.lock() {
            status.enabled = update.enabled;
            status.auto_start = update.auto_start;
            status.state = update.state;
            status.connected = update.connected;
            status.bind = update.bind;
            status.error = update.error;
        }
    }

    fn record_failure(
        &self,
        enabled: bool,
        auto_start: bool,
        bind: Option<String>,
        code: Option<&str>,
        message: Option<String>,
        log_message: &'static str,
    ) {
        let error = match (code, message) {
            (Some(code), Some(message)) => Some(format!("{code}: {message}")),
            (Some(code), None) => Some(code.to_string()),
            (None, Some(message)) => Some(message),
            (None, None) => None,
        };
        if let Some(code) = code {
            tracing::warn!(
                code = %code,
                error = %error.as_deref().unwrap_or_default(),
                "embedded MCP HTTP listener unavailable"
            );
        } else {
            tracing::warn!("{log_message}");
        }
        self.set_status(McpStatusUpdate {
            enabled,
            auto_start: Some(auto_start),
            state: McpState::Failed,
            connected: false,
            bind,
            error,
        });
    }
}

struct McpStatusUpdate {
    enabled: bool,
    auto_start: Option<bool>,
    state: McpState,
    connected: bool,
    bind: Option<String>,
    error: Option<String>,
}

/// Parse `global.mcp_server` from the Profile store (same YAML-only parsing as
/// the external MCP Server). Errors are `(code, message)` without secrets.
fn load_settings(store: &ProfileStore) -> Result<McpServerSettings, (&'static str, String)> {
    match store.read_document("global") {
        Ok(document) => parse_settings(&document.content, &document.format, &document.path)
            .map_err(|error| ("mcp_config_invalid", error.message)),
        Err(StoreError::NotFound { .. }) => Ok(McpServerSettings::default()),
        Err(error) => Err((
            "mcp_config_invalid",
            format!("cannot read global Profile: {error}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn store_with_global(content: &str) -> (tempfile::TempDir, ProfileStore) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("global.yaml"), content).unwrap();
        let store = ProfileStore::with_dirs(vec![(
            PathBuf::from(dir.path()),
            rabby_profile_store::ProfileScope::Extra,
        )]);
        (dir, store)
    }

    #[tokio::test]
    async fn default_config_does_not_listen() {
        let (_dir, store) = store_with_global("schema_version: 1\nid: global\nkind: global\n");
        let mgr = Arc::new(McpHttpManager::new(Some("unit-sock".into()), false));
        mgr.reload(&store).await;
        let status = mgr.status();
        assert_eq!(status.id, EMBEDDED_MCP_HTTP_ID);
        assert!(!status.enabled);
        assert_eq!(status.auto_start, Some(false));
        assert_eq!(status.state, McpState::Disabled);
        assert!(!status.connected);
        assert!(status.error.is_none());
    }

    #[tokio::test]
    async fn override_and_disabled_states() {
        let yaml = "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: true\n  transports: [streamable-http]\n  http:\n    auto_start: true\n    auth:\n      token_secret: secret://mcp/unit/token\n";
        let (_dir, store) = store_with_global(yaml);
        let mgr = Arc::new(McpHttpManager::new(None, true));
        mgr.reload(&store).await;
        let status = mgr.status();
        assert_eq!(status.state, McpState::Disabled);
        assert_eq!(status.auto_start, Some(true));
        assert!(!status.connected);

        let disabled = "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: false\n  transports: [streamable-http]\n  http:\n    auto_start: true\n    auth:\n      token_secret: secret://mcp/unit/token\n";
        let (_dir2, store2) = store_with_global(disabled);
        let mgr = Arc::new(McpHttpManager::new(Some("unit-sock".into()), false));
        mgr.reload(&store2).await;
        let status = mgr.status();
        assert_eq!(status.state, McpState::Disabled);
        assert!(!status.enabled);
    }

    #[tokio::test]
    async fn invalid_config_and_missing_socket_record_failed_without_panicking() {
        // auto_start without enabled/transports/token -> resolve fails safely.
        let bad = "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: true\n  transports: [stdio]\n  http:\n    auto_start: true\n";
        let (_dir, store) = store_with_global(bad);
        let mgr = Arc::new(McpHttpManager::new(Some("unit-sock".into()), false));
        mgr.reload(&store).await;
        let status = mgr.status();
        assert_eq!(status.state, McpState::Failed);
        assert!(!status.connected);
        assert!(status.error.as_deref().unwrap_or_default().contains("mcp_transport_disabled"));

        // Out-of-range limit -> mcp_http_config_invalid.
        let bad_limit = "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: true\n  transports: [streamable-http]\n  http:\n    auto_start: true\n    auth:\n      token_secret: secret://mcp/unit/token\n    limits:\n      max_body_bytes: 1\n";
        let (_dir2, store2) = store_with_global(bad_limit);
        let mgr2 = Arc::new(McpHttpManager::new(Some("unit-sock".into()), false));
        mgr2.reload(&store2).await;
        let status = mgr2.status();
        assert_eq!(status.state, McpState::Failed);
        assert!(status.error.as_deref().unwrap_or_default().contains("mcp_http_config_invalid"));

        // Non-loopback without opt-in -> mcp_http_non_loopback_not_allowed.
        let non_loopback = "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: true\n  transports: [streamable-http]\n  http:\n    auto_start: true\n    bind: 0.0.0.0:8787\n    auth:\n      token_secret: secret://mcp/unit/token\n";
        let (_dir3, store3) = store_with_global(non_loopback);
        let mgr3 = Arc::new(McpHttpManager::new(Some("unit-sock".into()), false));
        mgr3.reload(&store3).await;
        let status = mgr3.status();
        assert_eq!(status.state, McpState::Failed);
        assert!(status
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("mcp_http_non_loopback_not_allowed"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stuck_http_request_shutdown_is_bounded_and_aborts_listener() {
        use std::net::SocketAddr;
        use std::time::Instant;
        use tokio::io::AsyncWriteExt;

        let addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
        let config = HttpRuntimeConfig {
            addr,
            max_body_bytes: rabby_mcp_server::MAX_HTTP_REQUEST_BYTES,
            max_concurrent_requests: 8,
            request_timeout: Duration::from_secs(30),
            rate_limit_per_minute: 0,
            access: rabby_mcp_server::AccessPolicy::loopback_only(addr),
        };
        let ctx = Arc::new(ServerContext::new("unit-sock", TransportMode::Http));
        let token = rabby_secrets::SecretValue::from_plain("test-token-shutdown-001");
        let handle = start_http_listener(ctx, token, config.clone())
            .await
            .expect("start listener");
        let local = handle.local_addr();

        // Open an authenticated request whose declared body never completes:
        // hyper considers it in-flight, so graceful shutdown would wait for
        // the 30s request timeout unless Core aborts the listener task.
        let mut stream = tokio::net::TcpStream::connect(local).await.unwrap();
        let request = format!(
            "POST /mcp HTTP/1.1\r\nHost: {local}\r\nAuthorization: Bearer test-token-shutdown-001\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: 100000\r\n\r\n{{"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        stream.flush().await.unwrap();
        tokio::time::sleep(Duration::from_millis(80)).await;

        let mgr = Arc::new(McpHttpManager::new(Some("unit-sock".into()), false));
        *mgr.running.lock().expect("running lock") = Some(Running { config, handle });
        let started = Instant::now();
        mgr.stop_running().await;
        let elapsed = started.elapsed();
        assert!(
            elapsed >= Duration::from_secs(1),
            "graceful path should be attempted before timeout: {elapsed:?}"
        );
        assert!(
            elapsed < Duration::from_secs(4),
            "shutdown waited too long: {elapsed:?}"
        );
        assert_eq!(mgr.shutdown_timeout_count(), 1);
        drop(stream);

        // The aborted listener task must release the bound port promptly.
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut rebound = false;
        while Instant::now() < deadline {
            if std::net::TcpListener::bind(local).is_ok() {
                rebound = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(rebound, "listener port {local} was not released after forced abort");
    }
}
