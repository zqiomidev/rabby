//! Fixture-based validation of the `global.mcp_server` section (YAML).

use dotterm_profile::{
    mcp_server_from_value, parse_mcp_bind_addr, validate_text, Format, McpPermissionDefault,
    McpTransport, SemanticContext, DEFAULT_MCP_HTTP_BIND,
};

const YAML_FIXTURE: &str = include_str!("fixtures/global-mcp-server.yaml");

#[test]
fn yaml_fixture_validates_and_parses_mcp_server() {
    let report = validate_text(
        YAML_FIXTURE,
        Format::Yaml,
        "global-mcp-server.yaml",
        &SemanticContext::default(),
    );
    assert!(!report.has_errors(), "{:?}", report.diagnostics);
    let settings = mcp_server_from_value(report.value.as_ref().unwrap()).expect("mcp_server");
    assert!(settings.enabled);
    assert!(settings.stdio_enabled());
    assert!(settings.http_enabled());
    assert_eq!(settings.bind(), "127.0.0.1:8787");
    assert_eq!(settings.token_secret(), Some("secret://mcp/server/token"));
    let perms = settings.permissions();
    assert_eq!(perms.default, McpPermissionDefault::Allow);
    assert_eq!(perms.tools.allow.len(), 5);
    assert_eq!(perms.tools.deny, vec!["profile_save"]);
    assert!(settings.transports.contains(&McpTransport::Stdio));
    assert!(settings
        .transports
        .contains(&McpTransport::StreamableHttp));
    // Profile typed model accepts the document (mcp_server tolerated on input).
    assert!(report.profile.is_some());
}

#[test]
fn defaults_and_bind_helpers() {
    let defaults = dotterm_profile::McpServerSettings::default();
    assert!(defaults.enabled);
    assert!(defaults.stdio_enabled());
    assert!(!defaults.http_enabled());
    assert_eq!(defaults.bind(), DEFAULT_MCP_HTTP_BIND);
    assert_eq!(defaults.token_secret(), None);
    assert_eq!(defaults.permissions().default, McpPermissionDefault::Allow);

    assert!(parse_mcp_bind_addr("127.0.0.1:8787").is_ok());
    assert!(parse_mcp_bind_addr("[::1]:8787").is_ok());
    assert!(parse_mcp_bind_addr("0.0.0.0:8787").is_ok());
    assert!(parse_mcp_bind_addr("127.0.0.1:0").is_err());
    assert!(parse_mcp_bind_addr("localhost:8787").is_err());
    assert!(parse_mcp_bind_addr("nonsense").is_err());
}
