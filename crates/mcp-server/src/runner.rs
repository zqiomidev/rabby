//! MCP Server runners (stdio + Streamable HTTP) shared by the `mcp-server`
//! binary, `cli mcp`, and Core's embedded Streamable HTTP listener.

#[cfg(feature = "http")]
use std::net::SocketAddr;
use std::sync::Arc;
#[cfg(feature = "http")]
use std::sync::Mutex;

#[cfg(feature = "http")]
use axum::Router;
#[cfg(feature = "http")]
use rabby_core_client::AsyncClient;
use rabby_core_client::ClientError;
#[cfg(feature = "http")]
use rabby_profile::McpServerSettings;
use rmcp::{transport::stdio, ServiceExt};
#[cfg(feature = "http")]
use rmcp::transport::{
    streamable_http_server::{session::local::LocalSessionManager, tower::StreamableHttpService},
    StreamableHttpServerConfig,
};
#[cfg(feature = "http")]
use tokio_util::sync::CancellationToken;

#[cfg(feature = "http")]
use crate::auth;
#[cfg(feature = "http")]
use crate::config::fetch_global_settings;
#[cfg(feature = "http")]
use crate::connections::{ConnectionInfo, ConnectionTracker};
#[cfg(feature = "http")]
use crate::security::{self, HttpRuntimeConfig};
use crate::server::{McpServer, ServerContext, TransportMode};

/// Maximum accepted Streamable HTTP request body size (bytes) used by
/// [`build_http_router`] without explicit configuration.
#[cfg(feature = "http")]
pub const MAX_HTTP_REQUEST_BYTES: usize = 2 * 1024 * 1024;

/// Transport to serve MCP on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportKind {
    Stdio,
    Http,
}

/// Options for [`run_stdio`] / [`run_http`] / [`run_stdio_blocking`].
#[derive(Debug, Clone)]
pub struct ServerOptions {
    /// Core IPC socket / named pipe name.
    pub socket: String,
    /// Transport to serve.
    pub transport: TransportKind,
    /// Optional `--bind` override for Streamable HTTP (`IP:PORT`).
    pub bind: Option<String>,
    /// Profile to open on startup and use as the default session.
    pub profile: Option<String>,
    /// Close sessions opened by this server when it exits.
    pub close_on_exit: bool,
    /// Background / non-focusing mode: never change Core's focused session or
    /// activate a GUI tab for this server's startup profile and tool calls
    /// (an explicit `session_focus` call still focuses).
    pub background: bool,
}

impl ServerOptions {
    pub fn stdio(socket: impl Into<String>) -> Self {
        Self {
            socket: socket.into(),
            transport: TransportKind::Stdio,
            bind: None,
            profile: None,
            close_on_exit: false,
            background: false,
        }
    }
}

/// Build the shared server context and, when `--profile` is given, open the
/// Profile through Core and make it the default session.
///
/// Never launches Core: connection failures return `core_unavailable`.
pub async fn prepare_context(
    options: &ServerOptions,
    transport: TransportMode,
) -> Result<Arc<ServerContext>, ClientError> {
    let ctx = Arc::new(
        ServerContext::new(options.socket.clone(), transport)
            .with_close_on_exit(options.close_on_exit)
            .with_background(options.background),
    );
    if let Some(profile_id) = options
        .profile
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        let session_id = ctx.open_default_profile(profile_id, options.background).await?;
        tracing::info!(
            profile_id = %profile_id,
            session_id = %session_id,
            "opened default Profile session for MCP Server"
        );
    }
    Ok(ctx)
}

/// Serve MCP over stdio (stdout carries only MCP JSON-RPC frames).
pub async fn run_stdio(options: ServerOptions) -> Result<(), ClientError> {
    let ctx = prepare_context(&options, TransportMode::Stdio).await?;
    let server = McpServer::from_context(Arc::clone(&ctx));
    tracing::info!(
        core_socket = %server.socket(),
        close_on_exit = options.close_on_exit,
        "mcp-server starting on stdio transport (logs on stderr)"
    );
    let running = server.serve(stdio()).await.map_err(|e| {
        ClientError::new(
            "mcp_server_start_failed",
            format!("MCP stdio handshake failed: {e}"),
        )
    })?;
    let reason = running.waiting().await.map_err(|e| {
        ClientError::new(
            "mcp_server_runtime_failed",
            format!("MCP stdio service join failed: {e}"),
        )
    })?;
    tracing::info!(?reason, "mcp-server stdio session ended");
    ctx.close_opened_sessions().await;
    Ok(())
}

/// Blocking convenience wrapper used by `cli mcp` (creates its own runtime).
pub fn run_stdio_blocking(options: ServerOptions) -> Result<(), ClientError> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| ClientError::new("runtime_error", format!("failed to start Tokio runtime: {e}")))?;
    runtime.block_on(run_stdio(options))
}

/// Resolve Streamable HTTP settings from Core and validate them:
/// `mcp_server.enabled`, `transports` contains `streamable-http`, a valid
/// token (`secret://` keychain reference or a generated high-entropy base64
/// token), a valid bind address (`--bind` overrides `mcp_server.http.bind`),
/// explicit non-loopback opt-in and all access/limit settings.
#[cfg(feature = "http")]
pub async fn resolve_http_settings(
    client: &AsyncClient,
    bind_override: Option<&str>,
) -> Result<(HttpRuntimeConfig, McpServerSettings, rabby_secrets::SecretValue), ClientError> {
    let settings = fetch_global_settings(client).await?;
    let config = security::resolve_runtime_config(&settings, bind_override)?;
    let token_ref = settings.token_secret().ok_or_else(|| {
        ClientError::new(
            "mcp_http_token_required",
            "Streamable HTTP requires global.mcp_server.http.auth.token_secret (secret://... or a generated base64 token)",
        )
    })?;
    let token = auth::resolve_bearer_token(token_ref)?;
    if !config.addr.ip().is_loopback() {
        tracing::warn!(
            bind = %config.addr,
            "MCP Server Streamable HTTP is binding a non-loopback address; \
             requests are protected only by the bearer token and should sit behind TLS / a reverse proxy"
        );
    }
    Ok((config, settings, token))
}

/// Build the Streamable HTTP router with the full access/limits guard and
/// bearer authentication (docs/06 §4.1).
#[cfg(feature = "http")]
pub fn build_http_router_with_config(
    ctx: Arc<ServerContext>,
    token: rabby_secrets::SecretValue,
    config: &HttpRuntimeConfig,
) -> Router {
    build_http_router_with_tracker(ctx, token, config, None)
}

/// Build the Streamable HTTP router with an optional authenticated-client
/// tracker layered inside bearer authentication.
#[cfg(feature = "http")]
pub fn build_http_router_with_tracker(
    ctx: Arc<ServerContext>,
    token: rabby_secrets::SecretValue,
    config: &HttpRuntimeConfig,
    tracker: Option<Arc<ConnectionTracker>>,
) -> Router {
    let service: StreamableHttpService<McpServer, LocalSessionManager> = StreamableHttpService::new(
        move || Ok(McpServer::from_context(Arc::clone(&ctx))),
        Default::default(),
        StreamableHttpServerConfig::default()
            .with_sse_keep_alive(None)
            .with_max_request_body_bytes(config.max_body_bytes),
    );
    let router = Router::new().route_service("/mcp", service);
    let router = security::apply_body_limit(router, config);
    let router = match tracker {
        Some(tracker) => security::with_connection_tracker(router, tracker),
        None => router,
    };
    let router = auth::with_bearer_auth(router, token);
    security::apply_guard(router, config)
}

/// Build the Streamable HTTP router protected by bearer authentication using
/// the default loopback access/limit configuration.
#[cfg(feature = "http")]
pub fn build_http_router(ctx: Arc<ServerContext>, token: rabby_secrets::SecretValue) -> Router {
    let config = HttpRuntimeConfig::default_loopback();
    build_http_router_with_config(ctx, token, &config)
}

/// A running embedded Streamable HTTP listener (owned by Core, docs/06 §4).
#[cfg(feature = "http")]
pub struct HttpListenerHandle {
    addr: SocketAddr,
    shutdown: CancellationToken,
    task: tokio::task::JoinHandle<()>,
    last_error: Arc<Mutex<Option<String>>>,
    connections: Arc<ConnectionTracker>,
}

#[cfg(feature = "http")]
impl HttpListenerHandle {
    /// Actual bound local address.
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Active authenticated client connections snapshot.
    pub fn connections(&self) -> Vec<ConnectionInfo> {
        self.connections.snapshot()
    }

    /// True once the serve task has exited (shutdown or failure).
    pub fn is_finished(&self) -> bool {
        self.task.is_finished()
    }

    /// Redacted last server error recorded if the serve task exited
    /// unexpectedly (never contains secrets).
    pub fn unexpected_error(&self) -> Option<String> {
        self.last_error.lock().expect("http listener error lock").clone()
    }

    /// Abort handle for the serve task; used by Core's bounded shutdown
    /// timeout to force-release the listener when graceful drain stalls.
    pub fn abort_handle(&self) -> tokio::task::AbortHandle {
        self.task.abort_handle()
    }

    /// Stop accepting new connections, wait briefly for in-flight requests to
    /// finish, then abort and release the listening socket.
    pub async fn shutdown(mut self) {
        self.shutdown.cancel();
        self.connections.clear();
        if tokio::time::timeout(std::time::Duration::from_secs(3), &mut self.task)
            .await
            .is_err()
        {
            self.task.abort();
            let _ = (&mut self.task).await;
        }
    }
}

/// Bind and start a Streamable HTTP listener in a background task. Binding
/// errors are returned as structured errors (`http_bind_failed`); serve errors
/// are recorded on the handle and never panic the caller (Core).
#[cfg(feature = "http")]
pub async fn start_http_listener(
    ctx: Arc<ServerContext>,
    token: rabby_secrets::SecretValue,
    config: HttpRuntimeConfig,
) -> Result<HttpListenerHandle, ClientError> {
    let addr = config.addr;
    let listener = tokio::net::TcpListener::bind(addr).await.map_err(|e| {
        ClientError::new(
            "http_bind_failed",
            format!("failed to bind Streamable HTTP on {addr}: {e}"),
        )
    })?;
    let local = listener.local_addr().map_err(|e| {
        ClientError::new("http_bind_failed", format!("cannot read local address: {e}"))
    })?;
    let tracker = Arc::new(ConnectionTracker::new());
    let router = build_http_router_with_tracker(ctx, token, &config, Some(Arc::clone(&tracker)));
    let shutdown = CancellationToken::new();
    let last_error = Arc::new(Mutex::new(None));
    let task = {
        let shutdown = shutdown.clone();
        let last_error = Arc::clone(&last_error);
        tokio::spawn(async move {
            match security::serve_http(listener, router, shutdown.clone()).await {
                Ok(()) if !shutdown.is_cancelled() => {
                    *last_error.lock().expect("http listener error lock") =
                        Some("mcp_http_server_error: server stopped unexpectedly".to_string());
                }
                Ok(()) => {}
                Err(error) if !shutdown.is_cancelled() => {
                    *last_error.lock().expect("http listener error lock") =
                        Some(format!("mcp_http_server_error: {error}"));
                }
                Err(_) => {}
            }
        })
    };
    Ok(HttpListenerHandle {
        addr: local,
        shutdown,
        task,
        last_error,
        connections: tracker,
    })
}

/// Serve MCP over Streamable HTTP with mandatory bearer authentication and
/// full access/limit controls (used by Core embedded Streamable HTTP).
#[cfg(feature = "http")]
pub async fn run_http(options: ServerOptions) -> Result<(), ClientError> {
    // 1. Open the optional default Profile first (core_unavailable surfaces here).
    let ctx = prepare_context(&options, TransportMode::Http).await?;
    // 2. Validate HTTP settings + resolve the bearer token in memory.
    let (config, _settings, token) =
        resolve_http_settings(ctx.client(), options.bind.as_deref()).await?;
    let router = build_http_router_with_config(Arc::clone(&ctx), token, &config);
    let listener = tokio::net::TcpListener::bind(config.addr).await.map_err(|e| {
        ClientError::new(
            "http_bind_failed",
            format!("failed to bind Streamable HTTP on {}: {e}", config.addr),
        )
    })?;
    let local = listener.local_addr().map_err(|e| {
        ClientError::new("http_bind_failed", format!("cannot read local address: {e}"))
    })?;
    tracing::info!(
        address = %local,
        core_socket = %ctx.socket(),
        "mcp-server Streamable HTTP listening at http://{local}/mcp (bearer auth required)"
    );
    eprintln!(
        "mcp-server: Streamable HTTP listening on http://{local}/mcp (bearer auth required; Core socket: {})",
        ctx.socket()
    );
    let shutdown = CancellationToken::new();
    let signal = {
        let shutdown = shutdown.clone();
        tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            shutdown.cancel();
        })
    };
    let served = security::serve_http(listener, router, shutdown).await;
    signal.abort();
    served.map_err(|e| {
        ClientError::new(
            "http_server_error",
            format!("Streamable HTTP server error: {e}"),
        )
    })?;
    ctx.close_opened_sessions().await;
    Ok(())
}

/// Dispatch by transport.
#[cfg(feature = "http")]
pub async fn run(options: ServerOptions) -> Result<(), ClientError> {
    match options.transport {
        TransportKind::Stdio => run_stdio(options).await,
        TransportKind::Http => run_http(options).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_options_stdio_defaults() {
        let opts = ServerOptions::stdio("sock");
        assert_eq!(opts.socket, "sock");
        assert_eq!(opts.transport, TransportKind::Stdio);
        assert!(opts.bind.is_none());
        assert!(opts.profile.is_none());
        assert!(!opts.close_on_exit);
    }

    #[tokio::test]
    async fn prepare_context_without_profile_succeeds_offline() {
        // No Core connection is attempted when no --profile is given.
        let mut opts = ServerOptions::stdio("missing-socket");
        opts.close_on_exit = true;
        let ctx = prepare_context(&opts, TransportMode::Stdio).await.unwrap();
        assert_eq!(ctx.socket(), "missing-socket");
        assert_eq!(ctx.default_session(), None);
        assert!(ctx.close_on_exit());
        // close_opened_sessions with no opened sessions is a no-op even if set.
        ctx.close_opened_sessions().await;
    }

    #[tokio::test]
    async fn prepare_context_with_profile_maps_missing_core_to_core_unavailable() {
        let socket = format!(
            "pt-mcp-runner-missing-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let mut opts = ServerOptions::stdio(socket.clone());
        opts.profile = Some("local-mcp".into());
        let err = prepare_context(&opts, TransportMode::Stdio).await.unwrap_err();
        assert_eq!(err.code, "core_unavailable");
        assert!(err.message.contains(&socket));
    }

    #[cfg(feature = "http")]
    #[tokio::test]
    async fn resolve_http_settings_rejects_missing_core() {
        let socket = format!(
            "pt-mcp-http-missing-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let client = AsyncClient::new(socket, rabby_protocol::ClientSource::Mcp);
        let err = resolve_http_settings(&client, None).await.unwrap_err();
        assert_eq!(err.code, "core_unavailable");
    }
}
