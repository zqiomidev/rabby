use super::super::*;
use super::GLOBAL;

#[test]
fn parses_sync_defaults_and_values() {
    let defaults = parse_sync_settings(GLOBAL);
    assert_eq!(defaults, SyncForm::default());
    assert!(!defaults.enabled);
    assert!(defaults.auto_sync);
    assert_eq!(defaults.mode, SyncMethod::Folder);
    assert!(defaults.folder.is_empty());

    let yaml = r#"
sync:
  enabled: true
  mode: webdav
  auto_sync: false
  folder: D:\Sync\Rabby
  webdav:
    url: https://dav.example.com/rabby
    username: alice
    remote_path: devices/pc1
    password_secret: secret://sync/webdav/password
"#;
    let form = parse_sync_settings(yaml);
    assert!(form.enabled);
    assert!(!form.auto_sync);
    assert_eq!(form.mode, SyncMethod::Webdav);
    assert_eq!(form.folder, r"D:\Sync\Rabby");
    assert_eq!(form.webdav_url, "https://dav.example.com/rabby");
    assert_eq!(form.webdav_username, "alice");
    assert_eq!(form.webdav_remote_path, "devices/pc1");
}

#[test]
fn validates_sync_form_and_field_issues() {
    let mut form = SyncForm {
        enabled: true,
        mode: SyncMethod::Folder,
        ..SyncForm::default()
    };
    assert_eq!(
        sync_field_issue(&form, SYNC_FIELD_FOLDER),
        Some(SyncIssue {
            field: SYNC_FIELD_FOLDER,
            code: "folder_required"
        })
    );

    form.mode = SyncMethod::Webdav;
    assert!(sync_field_issue(&form, SYNC_FIELD_FOLDER).is_none());
    assert_eq!(
        sync_field_issue(&form, SYNC_FIELD_WEBDAV_URL).map(|i| i.code),
        Some("webdav_url_required")
    );

    form.webdav_url = "https://user:pass@dav.example.com/".into();
    assert_eq!(
        sync_field_issue(&form, SYNC_FIELD_WEBDAV_URL).map(|i| i.code),
        Some("invalid_webdav_url")
    );
    // The invalid URL must not leak into an error message.
    assert!(!sync_field_issue(&form, SYNC_FIELD_WEBDAV_URL)
        .unwrap()
        .key()
        .contains("pass"));

    form.webdav_url = "https://dav.example.com/rabby".into();
    form.webdav_remote_path = "../escape".into();
    assert_eq!(
        sync_field_issue(&form, SYNC_FIELD_WEBDAV_REMOTE_PATH).map(|i| i.code),
        Some("invalid_remote_path")
    );
    form.webdav_remote_path = "devices/pc1".into();
    assert!(validate_sync_form(&form).is_empty());

    // A WebDAV username/remote path without a persisted URL is rejected.
    let mut orphan = SyncForm {
        webdav_username: "alice".into(),
        ..SyncForm::default()
    };
    assert_eq!(
        sync_field_issue(&orphan, SYNC_FIELD_WEBDAV_URL).map(|i| i.code),
        Some("webdav_url_required")
    );
    orphan.webdav_username.clear();
    assert!(validate_sync_form(&orphan).is_empty());
}

#[test]
fn patches_sync_section_preserving_comments() {
    let yaml = concat!(
        "# top comment\n",
        "schema_version: 1\n",
        "sync:\n",
        "  enabled: false # keep me\n",
        "  mode: folder\n",
    );
    let patched = patch_sync_enabled(yaml, true);
    assert!(patched.contains("  enabled: true # keep me"));
    assert!(patched.contains("# top comment"));
    let patched = patch_sync_auto_sync(&patched, false);
    assert!(patched.contains("  auto_sync: false"));
    let patched = patch_sync_mode(&patched, SyncMethod::Webdav);
    assert!(patched.contains("  mode: webdav"));
    let patched = patch_sync_folder(&patched, Some(r"D:\Sync Dir"));
    assert!(patched.contains("folder: \"D:\\\\Sync Dir\""));
    let patched = patch_sync_webdav_username(&patched, "alice");
    let patched = patch_sync_webdav_remote_path(&patched, "devices/pc1");
    assert!(patched.contains("username: alice"));
    assert!(patched.contains("remote_path: devices/pc1"));

    // Comments and sibling sections survive.
    assert!(patched.contains("# keep me"));
    assert!(patched.contains("schema_version: 1"));
    let form = parse_sync_settings(&patched);
    assert!(form.enabled);
    assert_eq!(form.mode, SyncMethod::Webdav);
    assert_eq!(form.webdav_username, "alice");
    assert_eq!(form.webdav_remote_path, "devices/pc1");

    // Clearing username/remote path writes null (Option fields), never text.
    let cleared = patch_sync_webdav_username(&patched, "");
    assert!(cleared.contains("username: null"));
    let cleared = patch_sync_webdav_remote_path(&cleared, "  ");
    assert!(cleared.contains("remote_path: null"));
    assert_eq!(parse_sync_settings(&cleared).webdav_username, "");
}

#[test]
fn webdav_url_persisted_requires_valid_url() {
    assert!(!webdav_url_persisted(GLOBAL));
    assert!(!webdav_url_persisted("sync:\n  mode: webdav\n"));
    assert!(!webdav_url_persisted(
        "sync:\n  webdav:\n    url: ftp://bad\n"
    ));
    let patched = patch_sync_webdav_url(GLOBAL, "https://dav.example.com/rabby");
    assert!(webdav_url_persisted(&patched));
}

#[test]
fn formats_utc_timestamps() {
    assert_eq!(format_sync_timestamp(0), "1970-01-01 00:00 UTC");
    assert_eq!(format_sync_timestamp(1_700_000_000), "2023-11-14 22:13 UTC");
    assert_eq!(format_sync_timestamp(1_704_067_199), "2023-12-31 23:59 UTC");
}
