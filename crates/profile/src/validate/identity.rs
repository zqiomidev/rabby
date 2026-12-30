//! Profile identity/group validation helpers for semantic checks.

use rabby_protocol::Diagnostic;

use crate::model::{GlobalProfilesConfig, Profile, ProfileGroupConfig};

use super::SemanticContext;

pub(super) fn validate_profile_identity(
    p: &Profile,
    ctx: &SemanticContext<'_>,
    push: &impl Fn(&'static str, String, &str, &mut Vec<Diagnostic>),
    out: &mut Vec<Diagnostic>,
) {
    if p.id.trim().is_empty() {
        push("profile.semantic.empty_id", "id must not be empty".into(), "/id", out);
    } else if !crate::model::is_valid_profile_id(&p.id) {
        push(
            "profile.semantic.id_invalid",
            format!(
                "Profile id '{}' must be 1–{} ASCII letters, digits, '-' or '_' and start with a letter or digit",
                p.id,
                crate::model::MAX_PROFILE_ID_LEN
            ),
            "/id",
            out,
        );
    }
    if let Some(group) = p
        .group
        .as_deref()
        .map(str::trim)
        .filter(|group| !group.is_empty())
    {
        if crate::model::is_virtual_profile_group(group) {
            push(
                "profile.semantic.group_virtual",
                format!(
                    "profile group '{group}' is reserved for built-in virtual groups and cannot be assigned"
                ),
                "/group",
                out,
            );
        } else if ctx
            .known_groups
            .is_some_and(|groups| !groups.contains(group))
        {
            push(
                "profile.semantic.group_unknown",
                format!("profile group '{group}' is not defined in global profiles.groups"),
                "/group",
                out,
            );
        }
    }
}

pub(super) fn validate_group_entry(
    id: &String,
    group: &ProfileGroupConfig,
    cfg: &GlobalProfilesConfig,
    push: &impl Fn(&'static str, String, &str, &mut Vec<Diagnostic>),
    out: &mut Vec<Diagnostic>,
) {
    if crate::model::is_virtual_profile_group(id) {
        let ptr = format!("/profiles/groups/{id}");
        push(
            "profile.semantic.group_virtual",
            format!("group id '{id}' is reserved for built-in virtual groups"),
            &ptr,
            out,
        );
    } else if !crate::model::is_valid_profile_id(id) {
        let ptr = format!("/profiles/groups/{id}");
        push(
            "profile.semantic.group_id_invalid",
            format!(
                "profile group id '{id}' must be 1–{} ASCII letters, digits, '-' or '_' and start with a letter or digit",
                crate::model::MAX_PROFILE_ID_LEN
            ),
            &ptr,
            out,
        );
    }
    let name = group.name.trim();
    if name.is_empty()
        || name.chars().count() > 128
        || name.chars().any(char::is_control)
    {
        let ptr = format!("/profiles/groups/{id}/name");
        push(
            "profile.semantic.group_name_invalid",
            format!(
                "profile group '{id}' requires a non-empty name of at most 128 characters without control characters"
            ),
            &ptr,
            out,
        );
    }
    if let Some(parent) = group
        .parent
        .as_deref()
        .map(str::trim)
        .filter(|parent| !parent.is_empty())
    {
        let ptr = format!("/profiles/groups/{id}/parent");
        if crate::model::is_virtual_profile_group(parent) {
            push(
                "profile.semantic.group_virtual",
                format!("parent group '{parent}' is reserved for built-in virtual groups"),
                &ptr,
                out,
            );
        } else if !cfg.groups.contains_key(parent) {
            push(
                "profile.semantic.group_parent_unknown",
                format!("parent group '{parent}' is not defined in profiles.groups"),
                &ptr,
                out,
            );
        }
    }
}
