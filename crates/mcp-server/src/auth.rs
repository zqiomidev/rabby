//! Streamable HTTP Bearer token authentication (docs/06 §3–§4).
//!
//! - The token comes from `global.mcp_server.http.auth.token_secret`
//!   resolved through `rabby_secrets::SecretResolver` (OS keychain) at startup and
//!   held only in memory.
//! - Verification is a constant-time comparison of the `Authorization:
//!   Bearer <token>` value; missing/invalid credentials always return the same
//!   401 response without revealing whether a token exists.
//! - The token is never logged, echoed in errors or included in responses.

use axum::{
    body::Body,
    extract::State,
    http::{header, Request, StatusCode},
    middleware::Next,
    response::Response,
};
use rabby_core_client::ClientError;
use rabby_secrets::{SecretResolver, SecretValue};

/// Constant-time byte comparison. Length differences are folded into the
/// accumulator and the loop still scans the longer input so timing does not
/// depend on a matching prefix.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let max = a.len().max(b.len());
    let mut diff = (a.len() ^ b.len()) as u8;
    for i in 0..max {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= x ^ y;
    }
    diff == 0
}

/// Extract the token from an `Authorization` header value (`Bearer <token>`).
pub fn parse_bearer(header: &str) -> Option<&str> {
    let header = header.trim();
    let (scheme, rest) = header.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = rest.trim();
    (!token.is_empty()).then_some(token)
}

/// Bearer token authenticator. `Debug` is redacted.
#[derive(Clone)]
pub struct BearerAuth {
    token: SecretValue,
}

impl std::fmt::Debug for BearerAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BearerAuth(<redacted>)")
    }
}

impl BearerAuth {
    pub fn new(token: SecretValue) -> Self {
        Self { token }
    }

    /// Validate an `Authorization` header value against the expected token.
    pub fn is_authorized(&self, header: Option<&str>) -> bool {
        match header.and_then(parse_bearer) {
            Some(provided) => {
                constant_time_eq(provided.as_bytes(), self.token.expose().as_bytes())
            }
            None => false,
        }
    }
}

/// Axum middleware enforcing `Authorization: Bearer <token>`.
pub async fn require_bearer(
    State(auth): State<BearerAuth>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let header = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok());
    if auth.is_authorized(header) {
        next.run(request).await
    } else {
        unauthorized_response()
    }
}

/// The single generic 401 response (never reveals token details).
pub fn unauthorized_response() -> Response {
    let body = serde_json::json!({
        "code": "unauthorized",
        "message": "missing or invalid bearer token"
    })
    .to_string();
    let mut response = Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::WWW_AUTHENTICATE, "Bearer")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(body))
        .expect("static 401 response is valid");
    // Defensive: make sure no cached/leaky headers exist.
    response.headers_mut().remove(header::SET_COOKIE);
    response
}

/// Protect an axum router with bearer authentication.
pub fn with_bearer_auth(router: axum::Router, token: SecretValue) -> axum::Router {
    router.layer(axum::middleware::from_fn_with_state(
        BearerAuth::new(token),
        require_bearer,
    ))
}

/// Resolve the configured token value to an in-memory `SecretValue`.
///
/// Accepts either a `secret://<namespace>/<id>/<field>` OS-keychain reference
/// (resolved at runtime) or a directly generated high-entropy base64 token
/// stored in `global.yaml`. Error messages only mention the category, never
/// any secret value.
pub fn resolve_bearer_token(reference: &str) -> Result<SecretValue, ClientError> {
    let reference = reference.trim();
    if !rabby_profile::is_valid_mcp_token(reference) {
        return Err(ClientError::new(
            "mcp_http_token_required",
            "mcp_server.http.auth.token_secret must be a valid secret://<namespace>/<id>/<field> reference or a generated high-entropy base64 token",
        ));
    }
    if !reference.starts_with("secret://") {
        // Direct high-entropy base64 token from global.yaml.
        return Ok(SecretValue::from_plain(reference.to_string()));
    }
    let resolver = SecretResolver::default();
    resolver.resolve(reference).map_err(|error| {
        let detail = match &error {
            rabby_secrets::SecretsError::NotFound(_) => {
                "secret is not configured in the OS keychain (set it with `cli secret set`)".to_string()
            }
            rabby_secrets::SecretsError::InvalidFormat(_) => "invalid secret reference".to_string(),
            rabby_secrets::SecretsError::BackendUnavailable { detail, .. } => {
                format!("OS keychain backend unavailable: {detail}")
            }
            rabby_secrets::SecretsError::Keychain { detail, .. } => {
                format!("OS keychain error: {detail}")
            }
        };
        ClientError::new(
            "mcp_http_token_unavailable",
            format!("cannot resolve MCP HTTP bearer token '{reference}': {detail}"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_eq_matches_semantics() {
        assert!(constant_time_eq(b"", b""));
        assert!(constant_time_eq(b"token-123", b"token-123"));
        assert!(!constant_time_eq(b"token-123", b"token-124"));
        assert!(!constant_time_eq(b"token-123", b"token-1234"));
        assert!(!constant_time_eq(b"", b"x"));
    }

    #[test]
    fn parse_bearer_extracts_token_case_insensitively() {
        assert_eq!(parse_bearer("Bearer abc"), Some("abc"));
        assert_eq!(parse_bearer("bearer   abc  "), Some("abc"));
        assert_eq!(parse_bearer("BEARER abc"), Some("abc"));
        assert_eq!(parse_bearer("Basic abc"), None);
        assert_eq!(parse_bearer("Bearer"), None);
        assert_eq!(parse_bearer("Bearer   "), None);
        assert_eq!(parse_bearer(""), None);
        assert_eq!(parse_bearer("abc"), None);
    }

    #[test]
    fn resolve_bearer_token_accepts_generated_plaintext_token() {
        let generated = "q8Z2mN5pL1xR7vT9wY3bC6dF0hJ4kM8nP2qS5uV8xZ1aB4cE7gI0jK3lM6nO9pQ2";
        let token = resolve_bearer_token(generated).expect("plaintext token accepted");
        assert_eq!(token.expose(), generated);
        let auth = BearerAuth::new(token);
        assert!(auth.is_authorized(Some(&format!("Bearer {generated}"))));
        assert!(!auth.is_authorized(Some("Bearer hunter2")));
        assert!(resolve_bearer_token("hunter2").is_err());
    }

    #[test]
    fn bearer_auth_checks_header_and_redacts_debug() {
        let auth = BearerAuth::new(SecretValue::from_plain("super-token"));
        assert!(auth.is_authorized(Some("Bearer super-token")));
        assert!(!auth.is_authorized(Some("Bearer wrong")));
        assert!(!auth.is_authorized(Some("super-token")));
        assert!(!auth.is_authorized(None));
        let debug = format!("{auth:?}");
        assert!(!debug.contains("super-token"));
        assert!(debug.contains("redacted"));
    }

    #[tokio::test]
    async fn bearer_middleware_returns_401_and_does_not_leak_token() {
        use axum::{
            body::Body,
            http::{header, Request, StatusCode},
            routing::get,
            Router,
        };
        use tower::ServiceExt;

        let app = with_bearer_auth(
            Router::new().route("/mcp", get(|| async { "ok" })),
            SecretValue::from_plain("expected-secret-token"),
        );

        // Missing Authorization -> 401.
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/mcp")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            response
                .headers()
                .get(header::WWW_AUTHENTICATE)
                .and_then(|v| v.to_str().ok()),
            Some("Bearer")
        );
        let body = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        assert!(text.contains("unauthorized"));
        assert!(!text.contains("expected-secret-token"));

        // Wrong token -> 401 with the same generic body.
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/mcp")
                    .header(header::AUTHORIZATION, "Bearer wrong-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let body = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        assert!(!text.contains("wrong-token"));
        assert!(!text.contains("expected-secret-token"));

        // Non-bearer scheme -> 401.
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/mcp")
                    .header(header::AUTHORIZATION, "Basic dXNlcjpwYXNz")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

        // Correct bearer token -> 200.
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/mcp")
                    .header(header::AUTHORIZATION, "Bearer expected-secret-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[test]
    fn resolve_bearer_token_rejects_plaintext_and_missing_refs() {
        for bad in ["", "plain-token", "secret://bad/format", "secret://a//b"] {
            let err = resolve_bearer_token(bad).unwrap_err();
            assert_eq!(err.code, "mcp_http_token_required", "input {bad:?}");
            assert!(!err.message.contains("plain-token"));
            assert!(!err.message.contains("secret://bad/format"));
        }
        // Valid reference but (very likely) unconfigured / backend unavailable:
        // error category must not leak any secret value.
        let err = resolve_bearer_token("secret://mcp/unit-test-missing/token").unwrap_err();
        assert_eq!(err.code, "mcp_http_token_unavailable");
        assert!(err.message.contains("secret://mcp/unit-test-missing/token"));
    }
}
