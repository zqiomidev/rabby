//! L3 quick-commands Profile validation (groups, commands, bindings, UI prefs).

use std::collections::HashSet;

use rabby_protocol::Diagnostic;

/// Validate a `kind: quick-commands` Profile document (docs/03 §5.1).
pub(super) fn validate_quick_commands_profile(
    p: &crate::model::Profile,
    push: &impl Fn(&'static str, String, &str, &mut Vec<Diagnostic>),
    out: &mut Vec<Diagnostic>,
) {
    if p.groups.is_empty() {
        push(
            "profile.semantic.quick_commands_groups_required",
            "a kind: quick-commands Profile requires at least one entry in 'groups'".into(),
            "/groups",
            out,
        );
    }
    if p.groups.len() > crate::model::MAX_QUICK_COMMAND_GROUPS {
        push(
            "profile.semantic.quick_commands_too_many_groups",
            format!(
                "too many quick-command groups (max {})",
                crate::model::MAX_QUICK_COMMAND_GROUPS
            ),
            "/groups",
            out,
        );
    }
    let mut group_ids = HashSet::new();
    for (gi, group) in p.groups.iter().enumerate() {
        let gptr = format!("/groups/{gi}");
        let id = group.id.trim();
        if id.is_empty() || id.chars().count() > crate::model::MAX_QUICK_COMMAND_ID_CHARS {
            push(
                "profile.semantic.quick_command_group_id",
                format!(
                    "command group id must be 1..={} characters",
                    crate::model::MAX_QUICK_COMMAND_ID_CHARS
                ),
                &format!("{gptr}/id"),
                out,
            );
        } else if !group_ids.insert(id.to_string()) {
            push(
                "profile.semantic.duplicate_quick_command_group",
                format!("duplicate command group id '{id}'"),
                &format!("{gptr}/id"),
                out,
            );
        }
        if group.name.chars().count() > crate::model::MAX_QUICK_COMMAND_GROUP_NAME_CHARS {
            push(
                "profile.semantic.quick_command_group_name",
                format!(
                    "command group name too long (max {})",
                    crate::model::MAX_QUICK_COMMAND_GROUP_NAME_CHARS
                ),
                &format!("{gptr}/name"),
                out,
            );
        }
        if group.commands.len() > crate::model::MAX_QUICK_COMMANDS_PER_GROUP {
            push(
                "profile.semantic.quick_commands_too_many_commands",
                format!(
                    "too many commands in group '{id}' (max {})",
                    crate::model::MAX_QUICK_COMMANDS_PER_GROUP
                ),
                &format!("{gptr}/commands"),
                out,
            );
        }
        let mut cmd_ids = HashSet::new();
        for (ci, cmd) in group.commands.iter().enumerate() {
            let cptr = format!("{gptr}/commands/{ci}");
            let cmd_id = cmd.id.trim();
            if cmd_id.is_empty()
                || cmd_id.chars().count() > crate::model::MAX_QUICK_COMMAND_ID_CHARS
            {
                push(
                    "profile.semantic.quick_command_id",
                    format!(
                        "quick command id must be 1..={} characters",
                        crate::model::MAX_QUICK_COMMAND_ID_CHARS
                    ),
                    &format!("{cptr}/id"),
                    out,
                );
            } else if !cmd_ids.insert(cmd_id.to_string()) {
                push(
                    "profile.semantic.duplicate_quick_command",
                    format!("duplicate quick command id '{cmd_id}'"),
                    &format!("{cptr}/id"),
                    out,
                );
            }
            if cmd.command.trim().is_empty()
                || cmd.command.chars().count() > crate::model::MAX_QUICK_COMMAND_CHARS
            {
                push(
                    "profile.semantic.quick_command_text",
                    format!(
                        "quick command '{cmd_id}' requires a non-empty command (max {} characters)",
                        crate::model::MAX_QUICK_COMMAND_CHARS
                    ),
                    &format!("{cptr}/command"),
                    out,
                );
            }
            if let Some(name) = cmd.name.as_deref() {
                if name.chars().count() > crate::model::MAX_QUICK_COMMAND_GROUP_NAME_CHARS {
                    push(
                        "profile.semantic.quick_command_name",
                        "quick command name is too long".into(),
                        &format!("{cptr}/name"),
                        out,
                    );
                }
            }
            if let Some(desc) = cmd.description.as_deref() {
                if desc.chars().count() > crate::model::MAX_QUICK_COMMAND_DESCRIPTION_CHARS {
                    push(
                        "profile.semantic.quick_command_description",
                        "quick command description is too long".into(),
                        &format!("{cptr}/description"),
                        out,
                    );
                }
            }
        }
    }
    match p.default_group.as_deref().map(str::trim) {
        Some(default_group)
            if !default_group.is_empty()
                && group_ids.contains(default_group) => {}
        Some(default_group) if !default_group.is_empty() => push(
            "profile.semantic.quick_command_default_group",
            format!("default_group '{default_group}' does not match any command group id"),
            "/default_group",
            out,
        ),
        _ => {
            if !p.groups.is_empty() {
                push(
                    "profile.semantic.quick_command_default_group",
                    "a kind: quick-commands Profile requires 'default_group' to reference a group id".into(),
                    "/default_group",
                    out,
                );
            }
        }
    }
    if let Some(ui) = &p.ui {
        for (i, profile_id) in ui.expanded_profiles.iter().enumerate() {
            let id = profile_id.trim();
            if id.is_empty() || id.chars().count() > crate::model::MAX_QUICK_COMMAND_ID_CHARS {
                push(
                    "profile.semantic.quick_command_ui_profile",
                    "command bar ui profile ids must be 1..=128 characters".into(),
                    &format!("/ui/expanded_profiles/{i}"),
                    out,
                );
            }
        }
        for (i, profile_id) in ui.send_input_expanded_profiles.iter().enumerate() {
            let id = profile_id.trim();
            if id.is_empty() || id.chars().count() > crate::model::MAX_QUICK_COMMAND_ID_CHARS {
                push(
                    "profile.semantic.quick_command_ui_profile",
                    "command bar ui profile ids must be 1..=128 characters".into(),
                    &format!("/ui/send_input_expanded_profiles/{i}"),
                    out,
                );
            }
        }
        for (profile_id, height) in &ui.input_heights {
            let id = profile_id.trim();
            if id.is_empty() || id.chars().count() > crate::model::MAX_QUICK_COMMAND_ID_CHARS {
                push(
                    "profile.semantic.quick_command_ui_profile",
                    "command bar ui profile ids must be 1..=128 characters".into(),
                    &format!("/ui/input_heights/{profile_id}"),
                    out,
                );
            }
            if !(96..=480).contains(height) {
                push(
                    "profile.semantic.quick_command_ui_height",
                    format!("command input height {height} is outside 96..=480"),
                    &format!("/ui/input_heights/{profile_id}"),
                    out,
                );
            }
        }
    }
}
