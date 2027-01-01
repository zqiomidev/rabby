//! Streamable HTTP access control and abuse protection (docs/06 §4.1).
//!
//! All checks run before authentication so disallowed peers never reach bearer
//! verification. Nothing in this module logs or returns policy details or
//! secret values.

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, Request, State},
    http::{header, HeaderMap, StatusCode},
    middleware::{self, Next},
    response::Response,
    Router,
};
use rabby_core_client::ClientError;
use rabby_profile::{
    normalize_mcp_origin, parse_mcp_bind_addr, parse_mcp_host_pattern, IpCidr, McpHostPattern,
    McpServerSettings, DEFAULT_MCP_HTTP_BIND, MAX_MCP_HTTP_MAX_BODY_BYTES,
    MAX_MCP_HTTP_MAX_CONCURRENT_REQUESTS, MAX_MCP_HTTP_RATE_LIMIT_PER_MINUTE,
    MAX_MCP_HTTP_REQUEST_TIMEOUT_MS, MIN_MCP_HTTP_MAX_BODY_BYTES,
    MIN_MCP_HTTP_MAX_CONCURRENT_REQUESTS, MIN_MCP_HTTP_REQUEST_TIMEOUT_MS,
};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::connections::ConnectionTracker;

/// Resolved HTTP access policy (IP/CIDR, Host/Origin, trusted proxies).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessPolicy {
    pub allow: Vec<IpCidr>,
    pub deny: Vec<IpCidr>,
    pub allowed_hosts: Vec<McpHostPattern>,
    pub allowed_origins: Vec<String>,
    pub trusted_proxies: Vec<IpCidr>,
}

impl AccessPolicy {
    pub fn loopback_only(addr: SocketAddr) -> Self {
        let mut allowed_hosts = vec![McpHostPattern {
            host: addr.ip().to_string(),
            port: None,
        }];
        if addr.ip().is_loopback() && addr.ip().to_string() != "localhost" {
            allowed_hosts.push(McpHostPattern {
                host: "localhost".to_string(),
                port: None,
            });
        }
        Self {
            allow: default_loopback_rules(),
            deny: Vec::new(),
            allowed_hosts,
            allowed_origins: Vec::new(),
            trusted_proxies: Vec::new(),
        }
    }

    /// Resolve the effective client IP. `X-Forwarded-For` is only consulted
    /// when the TCP peer itself is a configured trusted proxy; the chain is
    /// walked from right to left, skipping trusted proxies, and the first
    /// untrusted hop is the client (prevents leftmost spoofing). A malformed
    /// chain rejects the request (fail closed).
    pub fn effective_client_ip(&self, peer: IpAddr, headers: &HeaderMap) -> Option<IpAddr> {
        if !self.trusted_proxies.iter().any(|rule| rule.matches(peer)) {
            return Some(peer);
        }
        let mut hops: Vec<IpAddr> = Vec::new();
        for value in headers.get_all("x-forwarded-for") {
            let text = value.to_str().ok()?;
            for part in text.split(',') {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                hops.push(part.parse::<IpAddr>().ok()?);
            }
        }
        if hops.is_empty() {
            return Some(peer);
        }
        for hop in hops.iter().rev() {
            if !self.trusted_proxies.iter().any(|rule| rule.matches(*hop)) {
                return Some(*hop);
            }
        }
        // Every hop is a trusted proxy: the leftmost entry is the origin.
        hops.first().copied()
    }

    /// IP check: deny wins over allow; non-matching falls back to deny.
    pub fn is_ip_allowed(&self, ip: IpAddr) -> bool {
        if self.deny.iter().any(|rule| rule.matches(ip)) {
            return false;
        }
        self.allow.iter().any(|rule| rule.matches(ip))
    }

    pub fn is_host_allowed(&self, host: &McpHostPattern) -> bool {
        self.allowed_hosts.iter().any(|pattern| pattern.matches(host))
    }

    pub fn is_origin_allowed(&self, origin: &str) -> bool {
        normalize_mcp_origin(origin)
            .map(|normalized| self.allowed_origins.iter().any(|allowed| allowed == &normalized))
            .unwrap_or(false)
    }
}

pub fn default_loopback_rules() -> Vec<IpCidr> {
    rabby_profile::DEFAULT_MCP_HTTP_ALLOW
        .iter()
        .filter_map(|raw| IpCidr::parse(raw).ok())
        .collect()
}

/// Fully resolved runtime configuration for one HTTP listener instance.
/// Equality drives hot-reload decisions (identical config keeps the listener).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRuntimeConfig {
    pub addr: SocketAddr,
    pub max_body_bytes: usize,
    pub max_concurrent_requests: usize,
    pub request_timeout: Duration,
    pub rate_limit_per_minute: u32,
    pub access: AccessPolicy,
}

impl HttpRuntimeConfig {
    /// Secure default used by [`crate::build_http_router`] (loopback host check,
    /// default limits). Production paths use [`resolve_runtime_config`].
    pub fn default_loopback() -> Self {
        let addr: SocketAddr = DEFAULT_MCP_HTTP_BIND
            .parse()
            .expect("default MCP HTTP bind is a valid SocketAddr");
        Self {
            addr,
            max_body_bytes: rabby_profile::DEFAULT_MCP_HTTP_MAX_BODY_BYTES as usize,
            max_concurrent_requests: rabby_profile::DEFAULT_MCP_HTTP_MAX_CONCURRENT_REQUESTS
                as usize,
            request_timeout: Duration::from_millis(
                rabby_profile::DEFAULT_MCP_HTTP_REQUEST_TIMEOUT_MS,
            ),
            rate_limit_per_minute: 0,
            access: AccessPolicy::loopback_only(addr),
        }
    }
}

/// Validate and resolve `mcp_server` + `mcp_server.http` into runtime settings.
/// `bind_override` is the external `--bind` flag (still subject to the same
/// non-loopback opt-in and token requirements).
pub fn resolve_runtime_config(
    settings: &McpServerSettings,
    bind_override: Option<&str>,
) -> Result<HttpRuntimeConfig, ClientError> {
    if !settings.enabled {
        return Err(ClientError::new(
            "mcp_server_disabled",
            "MCP Server is disabled by global.mcp_server.enabled = false",
        ));
    }
    if !settings.http_enabled() {
        return Err(ClientError::new(
            "mcp_transport_disabled",
            "transport 'streamable-http' is not listed in global.mcp_server.transports",
        ));
    }
    let token_ref = settings.token_secret().ok_or_else(|| {
        ClientError::new(
            "mcp_http_token_required",
            "Streamable HTTP requires global.mcp_server.http.auth.token_secret (secret://... or a generated base64 token); refusing to start without bearer authentication",
        )
    })?;
    if !rabby_profile::is_valid_mcp_token(token_ref) {
        return Err(ClientError::new(
            "mcp_http_token_required",
            "mcp_server.http.auth.token_secret must be a valid secret://<namespace>/<id>/<field> reference or a generated high-entropy base64 token",
        ));
    }

    let bind_raw = bind_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| settings.bind());
    let addr = parse_mcp_bind_addr(bind_raw)
        .map_err(|message| ClientError::new("mcp_http_config_invalid", message))?;
    if !addr.ip().is_loopback() && !settings.allow_non_loopback() {
        return Err(ClientError::new(
            "mcp_http_non_loopback_not_allowed",
            format!(
                "mcp_server.http.bind '{bind_raw}' is not a loopback address; set mcp_server.http.allow_non_loopback: true (and use TLS / a reverse proxy) to allow it"
            ),
        ));
    }

    // Limits: out-of-range values are rejected (never silently clamped).
    const LIMITS_CODE: &str = "mcp_http_config_invalid";
    let max_body = settings.max_body_bytes();
    if !(MIN_MCP_HTTP_MAX_BODY_BYTES..=MAX_MCP_HTTP_MAX_BODY_BYTES).contains(&max_body) {
        return Err(ClientError::new(
            LIMITS_CODE,
            format!(
                "mcp_server.http.limits.max_body_bytes must be between {MIN_MCP_HTTP_MAX_BODY_BYTES} and {MAX_MCP_HTTP_MAX_BODY_BYTES}"
            ),
        ));
    }
    let max_concurrent = settings.max_concurrent_requests();
    if !(MIN_MCP_HTTP_MAX_CONCURRENT_REQUESTS..=MAX_MCP_HTTP_MAX_CONCURRENT_REQUESTS)
        .contains(&max_concurrent)
    {
        return Err(ClientError::new(
            LIMITS_CODE,
            format!(
                "mcp_server.http.limits.max_concurrent_requests must be between {MIN_MCP_HTTP_MAX_CONCURRENT_REQUESTS} and {MAX_MCP_HTTP_MAX_CONCURRENT_REQUESTS}"
            ),
        ));
    }
    let timeout_ms = settings.request_timeout_ms();
    if !(MIN_MCP_HTTP_REQUEST_TIMEOUT_MS..=MAX_MCP_HTTP_REQUEST_TIMEOUT_MS).contains(&timeout_ms) {
        return Err(ClientError::new(
            LIMITS_CODE,
            format!(
                "mcp_server.http.limits.request_timeout_ms must be between {MIN_MCP_HTTP_REQUEST_TIMEOUT_MS} and {MAX_MCP_HTTP_REQUEST_TIMEOUT_MS}"
            ),
        ));
    }
    let rate_limit = settings.rate_limit_per_minute();
    if rate_limit > MAX_MCP_HTTP_RATE_LIMIT_PER_MINUTE {
        return Err(ClientError::new(
            LIMITS_CODE,
            format!(
                "mcp_server.http.limits.rate_limit_per_minute must be between 0 and {MAX_MCP_HTTP_RATE_LIMIT_PER_MINUTE}"
            ),
        ));
    }

    let access_cfg = settings.access();
    let parse_rules = |field: &str, list: &[String]| -> Result<Vec<IpCidr>, ClientError> {
        list.iter()
            .map(|raw| {
                IpCidr::parse(raw).map_err(|message| {
                    ClientError::new(
                        LIMITS_CODE,
                        format!("mcp_server.http.access.{field}: {message}"),
                    )
                })
            })
            .collect()
    };
    let allow = parse_rules("allow", &settings.effective_allow_rules())?;
    let deny = parse_rules("deny", &access_cfg.deny)?;
    let trusted_proxies = parse_rules("trusted_proxies", &access_cfg.trusted_proxies)?;
    let allowed_hosts = if access_cfg.allowed_hosts.is_empty() {
        AccessPolicy::loopback_only(addr).allowed_hosts
    } else {
        access_cfg
            .allowed_hosts
            .iter()
            .map(|raw| {
                parse_mcp_host_pattern(raw).map_err(|message| {
                    ClientError::new(
                        LIMITS_CODE,
                        format!("mcp_server.http.access.allowed_hosts: {message}"),
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    let allowed_origins = access_cfg
        .allowed_origins
        .iter()
        .map(|raw| {
            normalize_mcp_origin(raw).map_err(|message| {
                ClientError::new(
                    LIMITS_CODE,
                    format!("mcp_server.http.access.allowed_origins: {message}"),
                )
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    Ok(HttpRuntimeConfig {
        addr,
        max_body_bytes: max_body as usize,
        max_concurrent_requests: max_concurrent as usize,
        request_timeout: Duration::from_millis(timeout_ms),
        rate_limit_per_minute: rate_limit,
        access: AccessPolicy {
            allow,
            deny,
            allowed_hosts,
            allowed_origins,
            trusted_proxies,
        },
    })
}

// ---------------------------------------------------------------------------
// Guard middleware
// ---------------------------------------------------------------------------

struct RateLimiter {
    limit_per_minute: u32,
    buckets: Mutex<HashMap<IpAddr, Bucket>>,
}

struct Bucket {
    tokens: f64,
    last: Instant,
}

impl RateLimiter {
    fn new(limit_per_minute: u32) -> Self {
        Self {
            limit_per_minute,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    fn allow(&self, ip: IpAddr) -> bool {
        if self.limit_per_minute == 0 {
            return true;
        }
        let now = Instant::now();
        let mut buckets = self.buckets.lock().expect("rate limiter lock");
        if buckets.len() > 4096 {
            buckets.retain(|_, bucket| now.duration_since(bucket.last) < Duration::from_secs(120));
            if buckets.len() > 4096 {
                buckets.clear();
            }
        }
        let capacity = self.limit_per_minute as f64;
        let refill_per_sec = capacity / 60.0;
        let bucket = buckets.entry(ip).or_insert(Bucket {
            tokens: capacity,
            last: now,
        });
        let elapsed = now.duration_since(bucket.last).as_secs_f64();
        bucket.tokens = (bucket.tokens + elapsed * refill_per_sec).min(capacity);
        bucket.last = now;
        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[derive(Clone)]
struct GuardState {
    policy: Arc<AccessPolicy>,
    semaphore: Arc<Semaphore>,
    limiter: Arc<RateLimiter>,
    timeout: Duration,
}

/// Attach access (IP/Host/Origin), rate limit, concurrency and timeout
/// protection around an already-authenticated router.
pub fn apply_guard(router: Router, config: &HttpRuntimeConfig) -> Router {
    let state = GuardState {
        policy: Arc::new(config.access.clone()),
        semaphore: Arc::new(Semaphore::new(config.max_concurrent_requests.max(1))),
        limiter: Arc::new(RateLimiter::new(config.rate_limit_per_minute)),
        timeout: config.request_timeout,
    };
    router.layer(middleware::from_fn_with_state(state, guard_middleware))
}

/// Attach body-size limiting to a router (used together with `apply_guard`).
pub fn apply_body_limit(router: Router, config: &HttpRuntimeConfig) -> Router {
    router.layer(DefaultBodyLimit::max(config.max_body_bytes))
}

async fn guard_middleware(
    State(state): State<GuardState>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let Some(peer) = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip())
    else {
        return error_response(StatusCode::FORBIDDEN, "forbidden", "request is not allowed");
    };
    let Some(client_ip) = state.policy.effective_client_ip(peer, request.headers()) else {
        return error_response(StatusCode::FORBIDDEN, "forbidden", "request is not allowed");
    };
    if !state.policy.is_ip_allowed(client_ip) {
        return error_response(StatusCode::FORBIDDEN, "forbidden", "request is not allowed");
    }

    // Host validation (DNS rebinding protection).
    let Some(host_value) = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        return error_response(
            StatusCode::BAD_REQUEST,
            "bad_request",
            "missing or invalid Host header",
        );
    };
    let Ok(host_header) = parse_mcp_host_pattern(host_value) else {
        return error_response(
            StatusCode::BAD_REQUEST,
            "bad_request",
            "missing or invalid Host header",
        );
    };
    if !state.policy.is_host_allowed(&host_header) {
        return error_response(StatusCode::FORBIDDEN, "forbidden", "request is not allowed");
    }

    // Origin validation (browser cross-site protection; no CORS reflection).
    if let Some(origin) = request.headers().get(header::ORIGIN) {
        let allowed = origin
            .to_str()
            .map(|value| state.policy.is_origin_allowed(value))
            .unwrap_or(false);
        if !allowed {
            return error_response(StatusCode::FORBIDDEN, "forbidden", "request is not allowed");
        }
    }

    if !state.limiter.allow(client_ip) {
        return error_response(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "too many requests",
        );
    }

    let Ok(_permit) = state.semaphore.clone().try_acquire_owned() else {
        return error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "overloaded",
            "server is busy, retry later",
        );
    };

    match tokio::time::timeout(state.timeout, next.run(request)).await {
        Ok(response) => response,
        Err(_) => error_response(
            StatusCode::REQUEST_TIMEOUT,
            "request_timeout",
            "request timed out",
        ),
    }
}

pub fn error_response(status: StatusCode, code: &str, message: &str) -> Response {
    let body = serde_json::json!({ "code": code, "message": message }).to_string();
    let mut response = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(body))
        .expect("static error response is valid");
    response.headers_mut().remove(header::SET_COOKIE);
    response
}

/// Attach authenticated-client tracking middleware to a router. Intended to be
/// layered inside bearer authentication so only authenticated requests are
/// recorded (never unauthenticated probes or rejected peers).
pub fn with_connection_tracker(router: Router, tracker: Arc<ConnectionTracker>) -> Router {
    router.layer(middleware::from_fn_with_state(tracker, connection_tracker_middleware))
}

async fn connection_tracker_middleware(
    State(tracker): State<Arc<ConnectionTracker>>,
    request: Request<Body>,
    next: Next,
) -> Response {
    if let Some(peer) = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0)
    {
        let user_agent = request
            .headers()
            .get(header::USER_AGENT)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("");
        tracker.record(&peer.ip().to_string(), &peer.to_string(), user_agent);
    }
    next.run(request).await
}

/// Serve `router` on `listener` until `shutdown` is cancelled, exposing real
/// TCP peer addresses to the access guard.
pub async fn serve_http(
    listener: tokio::net::TcpListener,
    router: Router,
    shutdown: CancellationToken,
) -> Result<(), String> {
    let app = router.into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown.cancelled().await;
        })
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_profile::{McpHttpAccessConfig, McpHttpConfig, McpHttpLimitsConfig, McpTransport};

    fn settings_with_http(http: McpHttpConfig) -> McpServerSettings {
        McpServerSettings {
            enabled: true,
            transports: vec![McpTransport::StreamableHttp],
            http: Some(http),
            permissions: None,
            session_access: None,
            log_access: None,
        }
    }

    fn base_http() -> McpHttpConfig {
        McpHttpConfig {
            bind: Some("127.0.0.1:8787".into()),
            auth: Some(rabby_profile::McpHttpAuthConfig {
                token_secret: Some("secret://mcp/test/token".into()),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn default_allow_is_loopback_and_deny_wins() {
        let policy = AccessPolicy::loopback_only("127.0.0.1:8787".parse().unwrap());
        assert!(policy.is_ip_allowed("127.0.0.1".parse().unwrap()));
        assert!(policy.is_ip_allowed("::1".parse().unwrap()));
        assert!(policy.is_ip_allowed("::ffff:127.0.0.1".parse().unwrap()));
        assert!(!policy.is_ip_allowed("192.168.1.20".parse().unwrap()));
        assert!(!policy.is_ip_allowed("10.0.0.1".parse().unwrap()));

        let mut denied = policy.clone();
        denied.deny = vec![IpCidr::parse("127.0.0.0/8").unwrap()];
        assert!(!denied.is_ip_allowed("127.0.0.1".parse().unwrap()));
    }

    #[test]
    fn default_hosts_match_bind_and_origin_is_rejected_by_default() {
        let policy = AccessPolicy::loopback_only("127.0.0.1:8787".parse().unwrap());
        assert!(policy.is_host_allowed(&parse_mcp_host_pattern("127.0.0.1:8787").unwrap()));
        assert!(policy.is_host_allowed(&parse_mcp_host_pattern("localhost:8787").unwrap()));
        assert!(policy.is_host_allowed(&parse_mcp_host_pattern("localhost").unwrap()));
        assert!(!policy.is_host_allowed(&parse_mcp_host_pattern("evil.example:8787").unwrap()));
        assert!(!policy.is_origin_allowed("http://evil.example"));
        assert!(!policy.is_origin_allowed("http://localhost:3000"));

        let mut with_origin = policy.clone();
        with_origin.allowed_origins = vec!["http://localhost:3000".into()];
        assert!(with_origin.is_origin_allowed("http://localhost:3000"));
        assert!(with_origin.is_origin_allowed("HTTP://LOCALHOST:3000/"));
        assert!(!with_origin.is_origin_allowed("http://localhost:3001"));
        assert!(!with_origin.is_origin_allowed("null"));
    }

    #[test]
    fn forwarded_for_is_only_trusted_for_configured_proxies_and_right_to_left() {
        let mut policy = AccessPolicy::loopback_only("127.0.0.1:8787".parse().unwrap());
        let peer: IpAddr = "127.0.0.1".parse().unwrap();
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "203.0.113.9".parse().unwrap());
        // Not trusted: header is ignored, peer address is used.
        assert_eq!(policy.effective_client_ip(peer, &headers), Some(peer));

        policy.trusted_proxies = vec![IpCidr::parse("127.0.0.1/32").unwrap()];
        assert_eq!(
            policy.effective_client_ip(peer, &headers),
            Some("203.0.113.9".parse().unwrap())
        );

        // Spoofed leftmost value is ignored: rightmost untrusted hop wins.
        headers.insert(
            "x-forwarded-for",
            "198.51.100.7, 203.0.113.9".parse().unwrap(),
        );
        assert_eq!(
            policy.effective_client_ip(peer, &headers),
            Some("203.0.113.9".parse().unwrap())
        );

        // Chained trusted proxies: skip trusted hops from the right.
        policy.trusted_proxies = vec![
            IpCidr::parse("127.0.0.1/32").unwrap(),
            IpCidr::parse("10.0.0.0/8").unwrap(),
        ];
        headers.insert("x-forwarded-for", "203.0.113.9, 10.1.2.3".parse().unwrap());
        assert_eq!(
            policy.effective_client_ip(peer, &headers),
            Some("203.0.113.9".parse().unwrap())
        );

        // Malformed chain fails closed.
        headers.insert("x-forwarded-for", "not-an-ip".parse().unwrap());
        assert_eq!(policy.effective_client_ip(peer, &headers), None);
    }

    #[test]
    fn resolve_runtime_config_defaults_and_rejections() {
        let cfg = resolve_runtime_config(&settings_with_http(base_http()), None).unwrap();
        assert_eq!(cfg.addr, "127.0.0.1:8787".parse().unwrap());
        assert_eq!(
            cfg.max_body_bytes,
            rabby_profile::DEFAULT_MCP_HTTP_MAX_BODY_BYTES as usize
        );
        assert_eq!(cfg.max_concurrent_requests, 32);
        assert_eq!(cfg.request_timeout, Duration::from_millis(120_000));
        assert_eq!(cfg.rate_limit_per_minute, 0);
        assert!(cfg.access.is_ip_allowed("127.0.0.1".parse().unwrap()));
        assert!(!cfg.access.is_ip_allowed("10.0.0.1".parse().unwrap()));
        assert!(cfg
            .access
            .is_host_allowed(&parse_mcp_host_pattern("127.0.0.1:8787").unwrap()));

        // Disabled / transport missing / token missing / invalid reference.
        let mut s = settings_with_http(base_http());
        s.enabled = false;
        assert_eq!(resolve_runtime_config(&s, None).unwrap_err().code, "mcp_server_disabled");
        let mut s = settings_with_http(base_http());
        s.transports = vec![McpTransport::Stdio];
        assert_eq!(
            resolve_runtime_config(&s, None).unwrap_err().code,
            "mcp_transport_disabled"
        );
        let mut s = settings_with_http(base_http());
        s.http.as_mut().unwrap().auth = None;
        assert_eq!(
            resolve_runtime_config(&s, None).unwrap_err().code,
            "mcp_http_token_required"
        );
        let mut s = settings_with_http(base_http());
        s.http.as_mut().unwrap().auth =
            Some(rabby_profile::McpHttpAuthConfig { token_secret: Some("plain".into()) });
        assert_eq!(
            resolve_runtime_config(&s, None).unwrap_err().code,
            "mcp_http_token_required"
        );

        // Non-loopback requires explicit opt-in.
        let mut non_loopback = base_http();
        non_loopback.bind = Some("0.0.0.0:8787".into());
        assert_eq!(
            resolve_runtime_config(&settings_with_http(non_loopback.clone()), None)
                .unwrap_err()
                .code,
            "mcp_http_non_loopback_not_allowed"
        );
        non_loopback.allow_non_loopback = true;
        let cfg = resolve_runtime_config(&settings_with_http(non_loopback), None).unwrap();
        assert_eq!(cfg.addr.ip().to_string(), "0.0.0.0");
        // Override bind is subject to the same opt-in.
        assert_eq!(
            resolve_runtime_config(&settings_with_http(base_http()), Some("192.168.1.5:8787"))
                .unwrap_err()
                .code,
            "mcp_http_non_loopback_not_allowed"
        );
    }

    #[test]
    fn resolve_runtime_config_rejects_invalid_access_and_limits() {
        let mut s = settings_with_http(base_http());
        s.http.as_mut().unwrap().limits = Some(McpHttpLimitsConfig {
            max_body_bytes: Some(10),
            ..Default::default()
        });
        assert_eq!(
            resolve_runtime_config(&s, None).unwrap_err().code,
            "mcp_http_config_invalid"
        );

        let mut s = settings_with_http(base_http());
        s.http.as_mut().unwrap().limits = Some(McpHttpLimitsConfig {
            max_concurrent_requests: Some(0),
            ..Default::default()
        });
        assert_eq!(
            resolve_runtime_config(&s, None).unwrap_err().code,
            "mcp_http_config_invalid"
        );

        let mut s = settings_with_http(base_http());
        s.http.as_mut().unwrap().limits = Some(McpHttpLimitsConfig {
            request_timeout_ms: Some(999_999),
            ..Default::default()
        });
        assert_eq!(
            resolve_runtime_config(&s, None).unwrap_err().code,
            "mcp_http_config_invalid"
        );

        let mut s = settings_with_http(base_http());
        s.http.as_mut().unwrap().limits = Some(McpHttpLimitsConfig {
            rate_limit_per_minute: Some(999_999),
            ..Default::default()
        });
        assert_eq!(
            resolve_runtime_config(&s, None).unwrap_err().code,
            "mcp_http_config_invalid"
        );

        let mut s = settings_with_http(base_http());
        s.http.as_mut().unwrap().access = Some(McpHttpAccessConfig {
            allow: vec!["127.0.0.1/99".into()],
            ..Default::default()
        });
        assert_eq!(
            resolve_runtime_config(&s, None).unwrap_err().code,
            "mcp_http_config_invalid"
        );

        let mut s = settings_with_http(base_http());
        s.http.as_mut().unwrap().access = Some(McpHttpAccessConfig {
            allowed_origins: vec!["http://ok/path".into()],
            ..Default::default()
        });
        assert_eq!(
            resolve_runtime_config(&s, None).unwrap_err().code,
            "mcp_http_config_invalid"
        );
    }

    #[test]
    fn rate_limiter_buckets_per_ip() {
        let limiter = RateLimiter::new(2);
        let a: IpAddr = "127.0.0.1".parse().unwrap();
        let b: IpAddr = "127.0.0.2".parse().unwrap();
        assert!(limiter.allow(a));
        assert!(limiter.allow(a));
        assert!(!limiter.allow(a));
        assert!(limiter.allow(b), "limits are per client IP");
        let disabled = RateLimiter::new(0);
        for _ in 0..1000 {
            assert!(disabled.allow(a));
        }
    }

    mod guard_tests {
        use super::*;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        fn runtime_config(max_body: usize, rate: u32, timeout_ms: u64, concurrent: usize) -> HttpRuntimeConfig {
            let addr: SocketAddr = "127.0.0.1:8787".parse().unwrap();
            let mut access = AccessPolicy::loopback_only(addr);
            access.allowed_origins = vec!["http://allowed.example".into()];
            HttpRuntimeConfig {
                addr,
                max_body_bytes: max_body,
                max_concurrent_requests: concurrent,
                request_timeout: Duration::from_millis(timeout_ms),
                rate_limit_per_minute: rate,
                access,
            }
        }

        async fn start_dummy(cfg: &HttpRuntimeConfig, delay_ms: u64) -> (SocketAddr, CancellationToken, tokio::task::JoinHandle<()>) {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let router = Router::new().route(
                "/mcp",
                axum::routing::post(move |_body: axum::body::Bytes| async move {
                    if delay_ms > 0 {
                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                    }
                    "ok"
                }),
            );
            let router = apply_body_limit(router, cfg);
            let router = apply_guard(router, cfg);
            let token = CancellationToken::new();
            let shutdown = token.clone();
            let task = tokio::spawn(async move {
                let _ = serve_http(listener, router, shutdown).await;
            });
            (addr, token, task)
        }

        async fn raw(addr: SocketAddr, request: &str) -> String {
            let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
            let _ = stream.write_all(request.as_bytes()).await;
            let mut buf = vec![0u8; 4096];
            let n = tokio::time::timeout(Duration::from_secs(3), stream.read(&mut buf))
                .await
                .expect("HTTP response timeout")
                .unwrap_or(0);
            String::from_utf8_lossy(&buf[..n]).to_string()
        }

        fn status_code(response: &str) -> u16 {
            response
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|c| c.parse().ok())
                .unwrap_or(0)
        }

        fn post(host: &str, origin: Option<&str>, body: &str) -> String {
            let mut req = format!(
                "POST /mcp HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            if let Some(origin) = origin {
                req.push_str(&format!("Origin: {origin}\r\n"));
            }
            req.push_str("\r\n");
            req.push_str(body);
            req
        }

        #[tokio::test]
        async fn guard_rejects_bad_host_origin_and_oversized_body() {
            let cfg = runtime_config(64, 0, 5000, 8);
            let (addr, token, task) = start_dummy(&cfg, 0).await;
            let host = format!("127.0.0.1:{}", addr.port());

            let bad_host = raw(addr, &post("evil.example", None, "{}")).await;
            assert_eq!(status_code(&bad_host), 403, "{bad_host}");
            assert!(!bad_host.contains("allowed_hosts"));

            let ok = raw(addr, &post(&host, None, "{}")).await;
            assert_eq!(status_code(&ok), 200, "{ok}");

            // Requests without Origin pass; disallowed Origin is rejected; allowed passes.
            let bad_origin = raw(addr, &post(&host, Some("http://evil.example"), "{}")).await;
            assert_eq!(status_code(&bad_origin), 403, "{bad_origin}");
            let ok_origin = raw(addr, &post(&host, Some("http://allowed.example"), "{}")).await;
            assert_eq!(status_code(&ok_origin), 200, "{ok_origin}");

            let big = "x".repeat(128);
            let too_large = raw(addr, &post(&host, None, &big)).await;
            assert_eq!(status_code(&too_large), 413, "{too_large}");

            // Missing Host header -> 400 (hyper may also reject before middleware).
            let missing_host = raw(
                addr,
                "POST /mcp HTTP/1.1\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
            )
            .await;
            assert_eq!(status_code(&missing_host), 400, "{missing_host}");

            token.cancel();
            let _ = task.await;
        }

        #[tokio::test]
        async fn guard_enforces_rate_limit_timeout_and_concurrency() {
            // Rate limit: burst capacity = per-minute limit (1), second request 429.
            let cfg = runtime_config(1024, 1, 5000, 8);
            let (addr, token, task) = start_dummy(&cfg, 0).await;
            let host = format!("127.0.0.1:{}", addr.port());
            assert_eq!(status_code(&raw(addr, &post(&host, None, "{}")).await), 200);
            let limited = raw(addr, &post(&host, None, "{}")).await;
            assert_eq!(status_code(&limited), 429, "{limited}");
            token.cancel();
            let _ = task.await;

            // Timeout: slow handler exceeds request_timeout -> 408.
            let cfg = runtime_config(1024, 0, 100, 8);
            let (addr, token, task) = start_dummy(&cfg, 500).await;
            let host = format!("127.0.0.1:{}", addr.port());
            let timed_out = raw(addr, &post(&host, None, "{}")).await;
            assert_eq!(status_code(&timed_out), 408, "{timed_out}");
            token.cancel();
            let _ = task.await;

            // Concurrency: one in-flight slot; second concurrent request -> 503.
            let cfg = runtime_config(1024, 0, 5000, 1);
            let (addr, token, task) = start_dummy(&cfg, 400).await;
            let host = format!("127.0.0.1:{}", addr.port());
            let first_req = post(&host, None, "{}");
            let first = tokio::spawn(async move { raw(addr, &first_req).await });
            tokio::time::sleep(Duration::from_millis(80)).await;
            let second = raw(addr, &post(&host, None, "{}")).await;
            assert_eq!(status_code(&second), 503, "{second}");
            let first = first.await.unwrap();
            assert_eq!(status_code(&first), 200, "{first}");
            token.cancel();
            let _ = task.await;
        }
    }
}
