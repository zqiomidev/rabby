//! Validation tests for `global.sync` (docs/03 §5, docs/14-config-sync).

use rabby_profile::{
    sync_config_from_value, validate_text, Format, SemanticContext, SyncMode,
    SYNC_WEBDAV_PASSWORD_SECRET,
};

fn validate(yaml: &str) -> rabby_profile::ValidationReport {
    validate_text(yaml, Format::Yaml, "test.yaml", &SemanticContext::default())
}

fn has_code(report: &rabby_profile::ValidationReport, code: &str) -> bool {
    report.diagnostics.iter().any(|d| d.code == code)
}

#[test]
fn accepts_valid_folder_and_webdav_sync() {
    let folder = "schema_version: 1\nid: global\nkind: global\nname: Global\nsync:\n  enabled: true\n  mode: folder\n  auto_sync: false\n  folder: /tmp/rabby-sync\n";
    let report = validate(folder);
    assert!(!report.has_errors(), "{:?}", report.diagnostics);
    let profile = report.profile.as_ref().expect("profile");
    let sync = profile.sync.as_ref().expect("sync");
    assert!(sync.enabled);
    assert_eq!(sync.mode, SyncMode::Folder);
    assert!(!sync.auto_sync);
    assert_eq!(sync.folder.as_deref(), Some("/tmp/rabby-sync"));

    let webdav = format!(
        "schema_version: 1\nid: global\nkind: global\nname: Global\nsync:\n  enabled: true\n  mode: webdav\n  webdav:\n    url: https://dav.example.com/rabby\n    username: alice\n    remote_path: rabby/config\n    password_secret: {SYNC_WEBDAV_PASSWORD_SECRET}\n"
    );
    let report = validate(&webdav);
    assert!(!report.has_errors(), "{:?}", report.diagnostics);
    let profile = report.profile.as_ref().expect("profile");
    let sync = profile.sync.as_ref().expect("sync");
    assert_eq!(sync.mode, SyncMode::Webdav);
    let dav = sync.webdav.as_ref().expect("webdav");
    assert_eq!(dav.url, "https://dav.example.com/rabby");
    assert_eq!(dav.username.as_deref(), Some("alice"));
    assert_eq!(dav.remote_path.as_deref(), Some("rabby/config"));
    assert_eq!(dav.password_secret.as_deref(), Some(SYNC_WEBDAV_PASSWORD_SECRET));

    let value: serde_json::Value = serde_yaml::from_str(&webdav).unwrap();
    let parsed = sync_config_from_value(&value).expect("sync_config_from_value");
    assert_eq!(parsed.mode, SyncMode::Webdav);
}

#[test]
fn sync_section_is_only_allowed_in_global_profiles() {
    let terminal = "schema_version: 1\nid: term\nkind: terminal\nconnection:\n  type: local\nsync:\n  enabled: false\n  mode: folder\n";
    let report = validate(terminal);
    assert!(has_code(&report, "profile.semantic.sync_kind"), "{:?}", report.diagnostics);
}

#[test]
fn enabled_sync_requires_transport_sections() {
    let folder = "schema_version: 1\nid: global\nkind: global\nsync:\n  enabled: true\n  mode: folder\n";
    let report = validate(folder);
    assert!(has_code(&report, "profile.semantic.sync_folder_required"), "{:?}", report.diagnostics);

    let webdav_missing = "schema_version: 1\nid: global\nkind: global\nsync:\n  enabled: true\n  mode: webdav\n";
    let report = validate(webdav_missing);
    assert!(has_code(&report, "profile.semantic.sync_webdav_required"), "{:?}", report.diagnostics);

    let webdav_empty_url = "schema_version: 1\nid: global\nkind: global\nsync:\n  enabled: true\n  mode: webdav\n  webdav:\n    url: \"\"\n";
    let report = validate(webdav_empty_url);
    assert!(has_code(&report, "profile.semantic.sync_webdav_url"), "{:?}", report.diagnostics);
}

#[test]
fn rejects_invalid_folder_and_webdav_fields() {
    let blank_folder = "schema_version: 1\nid: global\nkind: global\nsync:\n  folder: \"   \"\n";
    let report = validate(blank_folder);
    assert!(has_code(&report, "profile.semantic.sync_folder_invalid"), "{:?}", report.diagnostics);

    for bad_url in [
        "ftp://example.com/dav",
        "https://user:pass@example.com/dav",
        "https://example.com/dav?token=1",
        "https://example.com/dav#frag",
        "https://example.com/dav with space",
        "not-a-url",
    ] {
        let yaml = format!(
            "schema_version: 1\nid: global\nkind: global\nsync:\n  enabled: true\n  mode: webdav\n  webdav:\n    url: \"{bad_url}\"\n"
        );
        let report = validate(&yaml);
        assert!(
            has_code(&report, "profile.semantic.sync_webdav_url"),
            "expected URL rejection for {bad_url}: {:?}",
            report.diagnostics
        );
        assert!(report.has_errors());
    }

    for bad_path in ["/abs", "a/../b", "a\\b", "./rel"] {
        let yaml = format!(
            "schema_version: 1\nid: global\nkind: global\nsync:\n  enabled: true\n  mode: webdav\n  webdav:\n    url: https://example.com/dav\n    remote_path: '{bad_path}'\n"
        );
        let report = validate(&yaml);
        assert!(
            has_code(&report, "profile.semantic.sync_webdav_remote_path"),
            "expected remote_path rejection for {bad_path}: {:?}",
            report.diagnostics
        );
    }
}

#[test]
fn rejects_plaintext_password_secret_without_echoing_value() {
    let secret = "hunter2-should-not-leak";
    let yaml = format!(
        "schema_version: 1\nid: global\nkind: global\nsync:\n  enabled: true\n  mode: webdav\n  webdav:\n    url: https://example.com/dav\n    username: alice\n    password_secret: \"{secret}\"\n"
    );
    let report = validate(&yaml);
    let matching: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == "profile.semantic.sync_webdav_password_secret")
        .collect();
    assert!(!matching.is_empty(), "{:?}", report.diagnostics);
    for diagnostic in &report.diagnostics {
        assert!(
            !diagnostic.message.contains(secret),
            "diagnostic leaked plaintext password: {diagnostic:?}"
        );
    }

    let malformed_ref = "schema_version: 1\nid: global\nkind: global\nsync:\n  enabled: true\n  mode: webdav\n  webdav:\n    url: https://example.com/dav\n    password_secret: secret://only-one\n";
    let report = validate(malformed_ref);
    assert!(has_code(&report, "profile.semantic.sync_webdav_password_secret"));
}

#[test]
fn strict_sync_parser_reports_malformed_sections_instead_of_none() {
    let bad = serde_yaml::from_str::<serde_json::Value>(
        "schema_version: 1\nid: global\nkind: global\nsync:\n  enabled: true\n  mode: bogus\n",
    )
    .unwrap();
    assert!(sync_config_from_value(&bad).is_none());
    assert!(rabby_profile::parse_sync_config_strict(&bad).is_err());

    let unknown = serde_yaml::from_str::<serde_json::Value>(
        "sync:\n  enabled: true\n  unknown_field: 1\n",
    )
    .unwrap();
    assert!(rabby_profile::parse_sync_config_strict(&unknown).is_err());

    let absent = serde_yaml::from_str::<serde_json::Value>("schema_version: 1\nid: global\n").unwrap();
    assert!(rabby_profile::parse_sync_config_strict(&absent).unwrap().is_none());
}
