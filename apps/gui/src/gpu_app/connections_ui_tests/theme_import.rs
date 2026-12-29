//! Headless GUI tests for Settings -> Appearance -> Color scheme theme import:
//! entry visibility, valid import through Core, localized syntax/extension
//! errors without writes, and the conflict dialog rename/cancel flow.

use super::harness::HeadlessConnectionsEnv;
use super::super::settings::{AppearanceTab, SettingsPage};
use super::super::NoticeKind;
use gpui_kit::TestAppContext;

fn open_appearance_colors(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) {
    env.wait_ready(cx);
    if !env.app_read(cx, |app, _| app.settings_ui.is_open()) {
        env.click(cx, "open-global");
        env.wait_app(cx, 8000, "settings open", |app, _| app.settings_ui.is_open());
    }
    if !env.app_read(cx, |app, _| app.settings_ui.page == SettingsPage::Appearance) {
        env.click(cx, "settings-nav-appearance");
        env.wait_app(cx, 5000, "appearance page", |app, _| {
            app.settings_ui.page == SettingsPage::Appearance
        });
    }
    if !env.app_read(cx, |app, _| app.settings_ui.appearance_tab == AppearanceTab::Colors) {
        env.click(cx, "settings-appearance-tab-colors");
        env.wait_app(cx, 5000, "colors tab", |app, _| {
            app.settings_ui.appearance_tab == AppearanceTab::Colors
        });
    }
    env.wait_element(cx, "settings-theme-import", true, 4000, "theme import button");
}

fn start_import(
    env: &HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    path: std::path::PathBuf,
) {
    cx.update(|cx| {
        env.app.update(cx, |app, cx| {
            app.start_theme_import_from_path(path, cx);
        });
    });
}

fn wait_error_notice_contains(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    needle: &'static str,
    what: &'static str,
) -> String {
    let app = env.app.clone();
    env.wait_until(cx, 4000, what, move |cx| {
        cx.read(|app_cx| {
            app.read(app_cx)
                .notice
                .as_ref()
                .is_some_and(|notice| notice.kind == NoticeKind::Error && notice.text.contains(needle))
        })
    });
    env.app_read(cx, |app, _| {
        app.notice
            .as_ref()
            .map(|notice| notice.text.clone())
            .unwrap_or_default()
    })
}

#[gpui_kit::test]
fn theme_import_entry_validates_files_and_saves_valid_scheme_through_core(
    cx: &mut TestAppContext,
) {
    let mut env = HeadlessConnectionsEnv::new(cx);
    open_appearance_colors(&mut env, cx);

    let dir = tempfile::tempdir().expect("tempdir");

    // Valid color scheme with `.theme.yaml` suffix chain -> normalized id/name.
    let valid = dir.path().join("Ocean Breeze.theme.yaml");
    std::fs::write(
        &valid,
        "background: \"#101418\"\nforeground: \"#D8DEE9\"\nblue: \"#5E81AC\"\n",
    )
    .unwrap();
    start_import(&env, cx, valid);
    env.wait_app(cx, 8000, "imported theme registered", |app, _| {
        app.theme_registry.get("ocean-breeze").is_some()
    });
    let content = env
        .profile_content("ocean-breeze")
        .expect("imported theme profile content");
    assert!(content.contains("id: ocean-breeze"), "{content}");
    assert!(content.contains("name: Ocean Breeze"), "{content}");
    assert!(content.contains("kind: theme"), "{content}");

    // Invalid YAML syntax -> localized error notice, nothing written to Core.
    let broken = dir.path().join("broken.yaml");
    std::fs::write(&broken, "kind: theme\nschema_version: [unclosed\n").unwrap();
    start_import(&env, cx, broken);
    let notice = wait_error_notice_contains(&mut env, cx, "YAML", "invalid YAML notice");
    assert!(notice.contains("YAML"), "expected YAML error notice: {notice}");
    assert!(!env.profile_ids().iter().any(|id| id == "broken"));

    // Unsupported extension -> rejected at the selection boundary before read.
    let wrong = dir.path().join("theme.txt");
    std::fs::write(
        &wrong,
        "background: \"#101418\"\nforeground: \"#D8DEE9\"\n",
    )
    .unwrap();
    start_import(&env, cx, wrong);
    let notice = wait_error_notice_contains(&mut env, cx, "txt", "unsupported extension notice");
    assert!(notice.contains(".yaml"), "expected extension hint: {notice}");
    assert!(!env.profile_ids().iter().any(|id| id == "theme.txt"));
}

#[gpui_kit::test]
fn theme_import_conflict_dialog_renames_and_cancels_without_overwriting(
    cx: &mut TestAppContext,
) {
    let mut env = HeadlessConnectionsEnv::new(cx);
    open_appearance_colors(&mut env, cx);

    let dir = tempfile::tempdir().expect("tempdir");
    let conflict = dir.path().join("graphite-clone.yaml");
    std::fs::write(
        &conflict,
        r##"schema_version: 1
id: my-graphite-dark
kind: theme
name: Graphite Dark
mode: dark
extends: graphite-dark
tokens:
  accent.primary: "#112233"
"##,
    )
    .unwrap();

    start_import(&env, cx, conflict.clone());
    env.wait_app(cx, 6000, "conflict dialog opened", |app, _| {
        app.settings_ui.theme_import.is_some()
    });
    env.wait_element(cx, "theme-import-rename", true, 4000, "conflict dialog rendered");
    assert!(env.exists(cx, "theme-import-overwrite"));
    assert!(env.exists(cx, "theme-import-cancel"));

    // Conflict dialog cancels without writing.
    env.click(cx, "theme-import-cancel");
    env.wait_app(cx, 4000, "conflict dialog closed", |app, _| {
        app.settings_ui.theme_import.is_none()
    });
    assert!(!env.profile_ids().iter().any(|id| id == "my-graphite-dark"));
    assert!(env.profile_ids().iter().any(|id| id == "graphite-dark"));

    // Reopen conflict and resolve via rename -> unique id/name suffix.
    start_import(&env, cx, conflict);
    env.wait_app(cx, 6000, "conflict dialog reopened", |app, _| {
        app.settings_ui.theme_import.is_some()
    });
    env.wait_element(cx, "theme-import-rename", true, 4000, "conflict dialog rendered again");
    env.click(cx, "theme-import-rename");
    env.wait_app(cx, 8000, "renamed theme saved", |app, _| {
        app.settings_ui.theme_import.is_none()
            && app.theme_registry.get("my-graphite-dark-2").is_some()
    });
    let content = env
        .profile_content("my-graphite-dark-2")
        .expect("renamed theme profile content");
    assert!(content.contains("id: my-graphite-dark-2"), "{content}");
    assert!(content.contains("name: Graphite Dark 2"), "{content}");
    // Built-in theme stays intact.
    let builtin = env
        .profile_content("graphite-dark")
        .expect("builtin theme profile content");
    assert!(builtin.contains("id: graphite-dark"), "{builtin}");
    assert!(!builtin.contains("#112233"), "{builtin}");
}
