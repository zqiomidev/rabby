//! YAML comment coverage and comment-retention tests for GUI pure helpers.
//!
//! Runs without the `gpu` feature: `cargo test -p dotterm-gui --no-default-features --test yaml_comments`.

use dotterm_gui::profile_templates::{
    new_connection_template, new_profile_template, CONNECTION_TEMPLATES,
};
use dotterm_gui::quickbar_logic::{add_quick_command_yaml, update_quick_command_yaml};
use dotterm_gui::workspace_config::{
    global_template_with_theme, parse_global_settings, patch_global_theme, patch_global_workspace,
};
use dotterm_ui_kit::WorkspaceLayout;

fn validate(yaml: &str, file: &str) {
    let report = dotterm_profile::validate_text(
        yaml,
        dotterm_profile::Format::Yaml,
        file,
        &dotterm_profile::SemanticContext::default(),
    );
    assert!(
        !report.has_errors(),
        "{file} has validation errors: {:?}\n---\n{yaml}",
        report.diagnostics
    );
}

fn assert_comment_free(yaml: &str, label: &str) {
    assert!(
        !yaml.lines().any(|line| line.trim_start().starts_with('#')),
        "{label} must not contain YAML comment lines:\n{yaml}"
    );
}

#[test]
fn profile_templates_are_comment_free_and_valid() {
    let local = new_profile_template("demo");
    assert_comment_free(&local, "local template");
    assert!(local.contains("schema_version: 1"));
    for (kind, _, _) in CONNECTION_TEMPLATES {
        let template = new_connection_template("demo", kind);
        assert_comment_free(&template, &format!("{kind} template"));
        // Parse + full dotterm_profile validation (L1/L2/L3).
        let parsed = dotterm_profile::parse::parse(
            &template,
            dotterm_profile::Format::Yaml,
            &format!("{kind}.yaml"),
        )
        .unwrap_or_else(|e| panic!("template {kind} failed L1 parse: {e:?}"));
        assert_eq!(parsed.value["connection"]["type"], *kind);
        validate(&template, &format!("{kind}.yaml"));
    }
}

#[test]
fn global_template_is_comment_free_and_valid() {
    let template = global_template_with_theme("graphite-dark");
    assert_comment_free(&template, "global template");
    validate(&template, "global.yaml");
    assert_eq!(
        parse_global_settings(&template).theme.as_deref(),
        Some("graphite-dark")
    );
}

#[test]
fn workspace_and_theme_patches_keep_template_comment_free_and_valid() {
    let template = global_template_with_theme("graphite-dark");
    let layout = WorkspaceLayout {
        bottom_bar_height: 150,
        bottom_bar_hidden: true,
        default_profile: Some("gui-local".into()),
        open_profiles: vec!["gui-local".into()],
    };
    let patched = patch_global_theme(&patch_global_workspace(&template, &layout), "paper-light");
    assert_comment_free(&patched, "patched global template");
    validate(&patched, "global.yaml");
    let parsed = parse_global_settings(&patched);
    assert_eq!(parsed.theme.as_deref(), Some("paper-light"));
    assert_eq!(parsed.layout.bottom_bar_height, 150);
    assert!(parsed.layout.bottom_bar_hidden);
    assert_eq!(parsed.layout.default_profile.as_deref(), Some("gui-local"));
    assert_eq!(parsed.layout.open_profiles, vec!["gui-local".to_string()]);
}

#[test]
fn commented_global_with_section_headers_keeps_comments_after_patches() {
    let yaml = r#"# ============================================================================
# Global profile header
# ============================================================================
schema_version: 1
id: global
kind: global
# app header comment
app:
  theme: graphite-dark # theme inline comment
# workspace header comment
workspace:
  bottom_bar_height: 108 # height inline comment
  restore_layout: true
# next section header comment
logging:
  level: info # logging inline comment
# eof comment
"#;
    let layout = WorkspaceLayout {
        bottom_bar_height: 160,
        bottom_bar_hidden: true,
        default_profile: Some("gui-local".into()),
        open_profiles: vec!["gui-local".into()],
    };
    let patched = patch_global_workspace(yaml, &layout);
    let patched = patch_global_theme(&patched, "paper-light");
    for comment in [
        "# Global profile header",
        "# app header comment",
        "# theme inline comment",
        "# workspace header comment",
        "# height inline comment",
        "# next section header comment",
        "# logging inline comment",
        "# eof comment",
    ] {
        assert!(patched.contains(comment), "lost comment {comment}:\n{patched}");
    }
    // Inserted workspace keys must stay before the next section's header comment.
    let next_header = patched.find("# next section header comment").unwrap();
    let inserted = patched.find("bottom_bar_hidden: true").unwrap();
    assert!(inserted < next_header, "{patched}");
    validate(&patched, "global.yaml");
    let parsed = parse_global_settings(&patched);
    assert_eq!(parsed.theme.as_deref(), Some("paper-light"));
    assert_eq!(parsed.layout.bottom_bar_height, 160);
    assert_eq!(parsed.layout.default_profile.as_deref(), Some("gui-local"));
}

#[test]
fn quick_command_yaml_helpers_preserve_existing_comments() {
    let yaml = r#"# ============================================================================
# Profile header comment
# ============================================================================
schema_version: 1
id: dev
kind: terminal
name: Dev
# connection section comment
connection:
  type: local # connection inline comment
  shell:
    preset: auto
# quick commands section comment
quick_commands:
  # logs entry comment
  - id: logs
    name: 查看日志
    command: tail -f app.log
# appearance section comment
appearance:
  theme: graphite-dark
# tail comment
"#;

    let added = add_quick_command_yaml(yaml, "greet", "问候", "echo hello");
    for comment in [
        "# Profile header comment",
        "# connection section comment",
        "# connection inline comment",
        "# quick commands section comment",
        "# logs entry comment",
        "# appearance section comment",
        "# tail comment",
    ] {
        assert!(added.contains(comment), "add_quick_command_yaml lost comment {comment}:\n{added}");
    }
    validate(&added, "dev.yaml");
    let parsed = dotterm_profile::parse::parse(
        &added,
        dotterm_profile::Format::Yaml,
        "dev.yaml",
    )
    .unwrap();
    let commands = parsed.value["quick_commands"].as_array().unwrap();
    assert!(commands.iter().any(|c| c["id"] == "logs"));
    assert!(commands.iter().any(|c| c["id"] == "greet"));

    let updated = update_quick_command_yaml(&added, "logs", "日志", "tail -n 50 app.log")
        .expect("existing quick command updates");
    for comment in [
        "# Profile header comment",
        "# connection section comment",
        "# quick commands section comment",
        "# logs entry comment",
        "# appearance section comment",
        "# tail comment",
    ] {
        assert!(updated.contains(comment), "update_quick_command_yaml lost comment {comment}:\n{updated}");
    }
    validate(&updated, "dev.yaml");
    let parsed = dotterm_profile::parse::parse(
        &updated,
        dotterm_profile::Format::Yaml,
        "dev.yaml",
    )
    .unwrap();
    let logs = parsed.value["quick_commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "logs")
        .unwrap();
    assert_eq!(logs["name"], "日志");
    assert_eq!(logs["command"], "tail -n 50 app.log");
}
