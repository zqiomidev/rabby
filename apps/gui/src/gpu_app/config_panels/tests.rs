//! Unit tests for config-panel destructive delete confirmations.

use super::*;
use crate::quick_commands::{
    QuickCommandGroup, QuickCommandItem, QuickCommandsProfile, DEFAULT_GROUP_ID,
};
use crate::workspace_config::GuiSettings;
use rabby_logging::{
    HighlightAction, HighlightGroupConfig, HighlightMatchMode, HighlightRule, HighlightScope,
    HighlightStyle,
};

fn hl_rule(id: &str, name: Option<&str>) -> HighlightRule {
    HighlightRule {
        id: id.to_string(),
        name: name.map(str::to_string),
        enabled: true,
        match_mode: HighlightMatchMode::Literal,
        case_sensitive: false,
        whole_word: false,
        pattern: "error".to_string(),
        scope: HighlightScope::parse("both"),
        style: HighlightStyle::default(),
        priority: 0,
        action: HighlightAction::Highlight,
    }
}

fn quick_command(id: &str, name: Option<&str>) -> QuickCommandItem {
    QuickCommandItem {
        id: id.to_string(),
        name: name.map(str::to_string),
        command: "echo hi".to_string(),
        description: None,
        enabled: true,
        auto_newline: true,
        extra: Default::default(),
    }
}

#[test]
fn highlight_delete_waits_for_confirmation_and_cancel_keeps_rules() {
    let mut settings = GuiSettings::default();
    settings.highlights = vec![hl_rule("r1", Some("Rule One")), hl_rule("r2", None)];
    settings.highlight_groups.insert(
        "grp".to_string(),
        HighlightGroupConfig {
            name: "My Group".to_string(),
            rules: vec![hl_rule("gr1", Some("Group Rule"))],
            ..Default::default()
        },
    );
    let mut panels = ConfigPanelsUi::new();

    // Clicking delete records the pending target without touching the rules.
    let pending = pending_highlight_rule_delete(&settings, "", "r1").expect("pending rule");
    assert_eq!(
        pending,
        PendingPanelDelete::HighlightRule {
            group: String::new(),
            rule_id: "r1".to_string(),
            name: "Rule One".to_string(),
        }
    );
    panels.pending_delete = Some(pending);
    assert!(panels.pending_delete.is_some());
    assert_eq!(settings.highlights.len(), 2);

    // Cancel clears the confirm and leaves configuration untouched.
    let cancelled = panels.pending_delete.take();
    assert!(cancelled.is_some());
    assert!(panels.pending_delete.is_none());
    assert_eq!(settings.highlights.len(), 2);

    // A nameless rule falls back to the first 30 pattern chars as display name.
    let pending = pending_highlight_rule_delete(&settings, "", "r2").expect("pending rule");
    match &pending {
        PendingPanelDelete::HighlightRule { name, .. } => assert_eq!(name, "error"),
        other => panic!("unexpected pending delete: {other:?}"),
    }

    // Confirm applies the original delete logic.
    panels.pending_delete = Some(pending);
    match panels.pending_delete.take().expect("confirmed delete") {
        PendingPanelDelete::HighlightRule {
            group, rule_id, ..
        } => {
            assert!(apply_highlight_rule_delete(&mut settings, &group, &rule_id));
        }
        other => panic!("unexpected pending delete: {other:?}"),
    }
    assert_eq!(settings.highlights.len(), 1);
    assert_eq!(settings.highlights[0].id, "r1");

    // Named-group rule delete + highlight-group delete.
    let pending = pending_highlight_rule_delete(&settings, "grp", "gr1").expect("pending rule");
    match &pending {
        PendingPanelDelete::HighlightRule {
            group,
            rule_id,
            name,
        } => {
            assert_eq!(group, "grp");
            assert_eq!(rule_id, "gr1");
            assert_eq!(name, "Group Rule");
        }
        other => panic!("unexpected pending delete: {other:?}"),
    }
    assert!(apply_highlight_rule_delete(&mut settings, "grp", "gr1"));
    assert!(settings.highlight_groups["grp"].rules.is_empty());

    let pending = pending_highlight_group_delete(&settings, "grp").expect("pending group");
    assert_eq!(
        pending,
        PendingPanelDelete::HighlightGroup {
            group_id: "grp".to_string(),
            name: "My Group".to_string(),
        }
    );
    panels.pending_delete = Some(pending);
    assert!(settings.highlight_groups.contains_key("grp"));
    match panels.pending_delete.take().expect("confirmed group") {
        PendingPanelDelete::HighlightGroup { group_id, .. } => {
            assert!(apply_highlight_group_delete(&mut settings, &group_id));
        }
        other => panic!("unexpected pending delete: {other:?}"),
    }
    assert!(!settings.highlight_groups.contains_key("grp"));

    // Stale/changed targets never open a confirm and never panic on apply.
    assert!(pending_highlight_rule_delete(&settings, "", "missing").is_none());
    assert!(pending_highlight_group_delete(&settings, "grp").is_none());
    assert!(!apply_highlight_rule_delete(&mut settings, "", "missing"));
    assert!(!apply_highlight_rule_delete(&mut settings, "grp", "gr1"));
    assert!(!apply_highlight_group_delete(&mut settings, "grp"));
}

#[test]
fn highlight_default_name_uses_custom_name_or_localized_fallback() {
    let _guard = crate::i18n::test_locale_guard();
    crate::i18n::apply_locale(Some("zh-CN"));
    let mut app = GuiApp::new();
    assert_eq!(app.highlight_default_group_name(), "默认组");
    app.settings.highlight_default_name = "常用规则".to_string();
    assert_eq!(app.highlight_default_group_name(), "常用规则");
    app.settings.highlight_default_name = "   ".to_string();
    assert_eq!(app.highlight_default_group_name(), "默认组");
}

#[test]
fn highlight_default_named_group_cannot_be_deleted() {
    let mut settings = GuiSettings::default();
    settings.highlight_groups.insert(
        "prod".to_string(),
        HighlightGroupConfig {
            name: "Prod".to_string(),
            rules: vec![hl_rule("p1", Some("Prod rule"))],
            ..Default::default()
        },
    );
    settings.highlight_groups.insert(
        "ops".to_string(),
        HighlightGroupConfig {
            name: "Ops".to_string(),
            rules: vec![hl_rule("o1", Some("Ops rule"))],
            ..Default::default()
        },
    );
    settings.highlight_default_group = "prod".to_string();
    assert!(is_default_highlight_group(&settings, "prod"));
    assert!(!is_default_highlight_group(&settings, "ops"));
    assert!(pending_highlight_group_delete(&settings, "prod").is_none());
    assert!(!apply_highlight_group_delete(&mut settings, "prod"));
    assert!(settings.highlight_groups.contains_key("prod"));

    // Non-default named groups still delete with confirmation and become
    // eligible once the implicit group is the default again.
    assert!(pending_highlight_group_delete(&settings, "ops").is_some());
    settings.highlight_default_group = "default".to_string();
    assert!(!is_default_highlight_group(&settings, "prod"));
    assert!(apply_highlight_group_delete(&mut settings, "prod"));
    assert!(!settings.highlight_groups.contains_key("prod"));
}

#[test]
fn pending_delete_state_mounts_the_config_panel_dialog() {
    let mut app = GuiApp::new();
    assert!(!app.has_config_panel_dialog());
    app.settings_ui.config_panels.pending_delete = Some(PendingPanelDelete::QuickCommand {
        group: DEFAULT_GROUP_ID.to_string(),
        command_id: "clear".to_string(),
        name: "清屏".to_string(),
    });
    assert!(app.has_config_panel_dialog());
    app.settings_ui.config_panels.pending_delete = None;
    assert!(!app.has_config_panel_dialog());
}

#[test]
fn quick_command_deletes_require_confirmation_and_default_group_never_confirms() {
    let mut file = QuickCommandsProfile::default();
    file.default_group = DEFAULT_GROUP_ID.to_string();
    file.groups = vec![
        QuickCommandGroup {
            id: DEFAULT_GROUP_ID.to_string(),
            name: "默认".to_string(),
            commands: vec![quick_command("clear", Some("清屏"))],
            ..Default::default()
        },
        QuickCommandGroup {
            id: "work".to_string(),
            name: "Work".to_string(),
            commands: vec![quick_command("deploy", Some("Deploy"))],
            ..Default::default()
        },
    ];
    let mut panels = ConfigPanelsUi::new();

    // The default command group never opens a confirm and is never removed.
    assert!(is_default_command_group(&file, DEFAULT_GROUP_ID));
    assert!(pending_command_group_delete(&file, DEFAULT_GROUP_ID).is_none());
    panels.pending_delete = pending_command_group_delete(&file, DEFAULT_GROUP_ID);
    assert!(panels.pending_delete.is_none());
    assert!(!apply_command_group_delete(&mut file, DEFAULT_GROUP_ID));
    assert!(file
        .groups
        .iter()
        .any(|group| group.id == DEFAULT_GROUP_ID));

    // Deleting a command inside the default group still requires a confirm,
    // and cancelling keeps it.
    let pending =
        pending_quick_command_delete(&file, DEFAULT_GROUP_ID, "clear").expect("pending command");
    assert_eq!(
        pending,
        PendingPanelDelete::QuickCommand {
            group: DEFAULT_GROUP_ID.to_string(),
            command_id: "clear".to_string(),
            name: "清屏".to_string(),
        }
    );
    panels.pending_delete = Some(pending);
    assert!(panels.pending_delete.is_some());
    assert_eq!(file.groups[0].commands.len(), 1);
    assert!(panels.pending_delete.take().is_some());
    assert_eq!(file.groups[0].commands.len(), 1);

    // Confirm a quick command delete in a named group.
    let pending = pending_quick_command_delete(&file, "work", "deploy").expect("pending command");
    panels.pending_delete = Some(pending);
    match panels.pending_delete.take().expect("confirmed command") {
        PendingPanelDelete::QuickCommand {
            group, command_id, ..
        } => {
            assert!(apply_quick_command_delete(&mut file, &group, &command_id));
        }
        other => panic!("unexpected pending delete: {other:?}"),
    }
    assert!(file.groups[1].commands.is_empty());

    // Confirm deleting a non-default command group.
    let pending = pending_command_group_delete(&file, "work").expect("pending group");
    assert_eq!(
        pending,
        PendingPanelDelete::CommandGroup {
            group_id: "work".to_string(),
            name: "Work".to_string(),
        }
    );
    panels.pending_delete = Some(pending);
    assert_eq!(file.groups.len(), 2);
    match panels.pending_delete.take().expect("confirmed group") {
        PendingPanelDelete::CommandGroup { group_id, .. } => {
            assert!(apply_command_group_delete(&mut file, &group_id));
        }
        other => panic!("unexpected pending delete: {other:?}"),
    }
    assert_eq!(file.groups.len(), 1);
    assert_eq!(file.groups[0].id, DEFAULT_GROUP_ID);

    // Stale/changed targets: no pending target, no-op apply, no panic.
    assert!(pending_quick_command_delete(&file, "work", "deploy").is_none());
    assert!(pending_command_group_delete(&file, "work").is_none());
    assert!(!apply_quick_command_delete(&mut file, "work", "deploy"));
    assert!(!apply_command_group_delete(&mut file, "work"));
}

#[test]
fn highlight_scheme_copy_move_and_profile_binding_helpers() {
    let mut settings = GuiSettings::default();
    settings.highlights = vec![hl_rule("a", Some("A")), hl_rule("b", Some("B"))];
    settings.highlight_groups.insert(
        "prod".into(),
        HighlightGroupConfig {
            name: "Prod".into(),
            rules: vec![hl_rule("p1", Some("P1")), hl_rule("p2", Some("P2"))],
            ..Default::default()
        },
    );
    // Move up/down swaps list order and carries priorities.
    assert!(move_highlight_rule_in_group(&mut settings, "", "b", -1));
    assert_eq!(settings.highlights[0].id, "b");
    assert_eq!(settings.highlights[1].id, "a");
    assert!(!move_highlight_rule_in_group(&mut settings, "", "b", -1));
    assert!(move_highlight_rule_in_group(&mut settings, "prod", "p1", 1));
    assert_eq!(settings.highlight_groups["prod"].rules[1].id, "p1");

    // Duplicate appends the localized suffix and preserves user schemes.
    let new_id = duplicate_highlight_group(&mut settings, "prod", "默认组", " 副本")
        .expect("duplicate named scheme");
    assert_eq!(settings.highlight_groups[&new_id].name, "Prod 副本");
    assert_eq!(settings.highlight_groups[&new_id].rules.len(), 2);
    let default_copy = duplicate_highlight_group(&mut settings, "", "默认组", " 副本")
        .expect("duplicate default scheme");
    assert_eq!(settings.highlight_groups[&default_copy].name, "默认组 副本");
    assert_eq!(settings.highlight_groups[&default_copy].rules.len(), 2);

    // Per-profile switch defaults off; binding selects default or named scheme.
    assert!(!highlight_profile_enabled(&settings, "web"));
    assert!(set_highlight_profile_enabled(&mut settings, "web", true));
    assert!(highlight_profile_enabled(&settings, "web"));
    assert!(set_highlight_profile_binding(&mut settings, "web", "prod"));
    assert_eq!(
        settings.highlight_bindings.get("web").map(String::as_str),
        Some("prod")
    );
    assert!(set_highlight_profile_binding(&mut settings, "web", "default"));
    assert!(!settings.highlight_bindings.contains_key("web"));
    assert!(set_highlight_profile_enabled(&mut settings, "web", false));
    assert!(!highlight_profile_enabled(&settings, "web"));

    // Restore built-in rules touches only the built-in default scheme.
    settings.highlight_default_name = "自定义".into();
    settings.restore_builtin_highlight_defaults();
    assert_eq!(settings.highlights.len(), 8);
    assert!(settings.highlights.iter().any(|r| r.id == "ipv4"));
    assert!(settings.highlight_default_name.is_empty());
    assert_eq!(settings.highlight_groups["prod"].name, "Prod");
    assert!(settings.highlight_groups.contains_key(&new_id));
}
