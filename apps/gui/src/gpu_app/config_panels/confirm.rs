//! Config panels — destructive delete confirmation.
//!
//! Every config-panel delete first stores a [`PendingPanelDelete`] target and
//! only mutates/persists after the shared `Dialog` confirm action runs. The
//! pure pending/apply helpers keep the safety rules (default command group,
//! stale targets) unit-testable without a GPUI context.

use super::*;
use crate::workspace_config::GuiSettings;

fn non_empty_label(name: Option<&str>, fallback: &str) -> String {
    name.map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| fallback.to_string())
}

fn highlight_rule_display_name(rule: &HighlightRule) -> String {
    if let Some(name) = rule.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        return name.to_string();
    }
    let pattern: String = rule.pattern.chars().take(30).collect();
    let pattern = pattern.trim();
    if pattern.is_empty() {
        rule.id.clone()
    } else {
        pattern.to_string()
    }
}

fn highlight_groups_label(name: &str, fallback: &str) -> String {
    non_empty_label(Some(name), fallback)
}

pub(super) fn pending_highlight_rule_delete(
    settings: &GuiSettings,
    group: &str,
    rule_id: &str,
) -> Option<PendingPanelDelete> {
    let rules: &[HighlightRule] = if group.is_empty() {
        &settings.highlights
    } else {
        settings
            .highlight_groups
            .get(group)
            .map(|cfg| cfg.rules.as_slice())
            .unwrap_or(&[])
    };
    let rule = rules.iter().find(|rule| rule.id == rule_id)?;
    Some(PendingPanelDelete::HighlightRule {
        group: group.to_string(),
        rule_id: rule_id.to_string(),
        name: highlight_rule_display_name(rule),
    })
}

pub(super) fn is_default_highlight_group(settings: &GuiSettings, group: &str) -> bool {
    settings.named_default_highlight_group() == Some(group)
}

pub(super) fn pending_highlight_group_delete(
    settings: &GuiSettings,
    group_id: &str,
) -> Option<PendingPanelDelete> {
    if is_default_highlight_group(settings, group_id) {
        return None;
    }
    let cfg = settings.highlight_groups.get(group_id)?;
    Some(PendingPanelDelete::HighlightGroup {
        group_id: group_id.to_string(),
        name: highlight_groups_label(&cfg.name, group_id),
    })
}

pub(super) fn pending_quick_command_delete(
    file: &QuickCommandsProfile,
    group: &str,
    command_id: &str,
) -> Option<PendingPanelDelete> {
    let command = file
        .groups
        .iter()
        .find(|group_cfg| group_cfg.id == group)?
        .commands
        .iter()
        .find(|command| command.id == command_id)?;
    Some(PendingPanelDelete::QuickCommand {
        group: group.to_string(),
        command_id: command_id.to_string(),
        name: non_empty_label(command.name.as_deref(), &command.id),
    })
}

pub(super) fn is_default_command_group(file: &QuickCommandsProfile, group: &str) -> bool {
    group == file.default_group
}

pub(super) fn pending_command_group_delete(
    file: &QuickCommandsProfile,
    group: &str,
) -> Option<PendingPanelDelete> {
    if is_default_command_group(file, group) {
        return None;
    }
    let group_cfg = file.groups.iter().find(|group_cfg| group_cfg.id == group)?;
    Some(PendingPanelDelete::CommandGroup {
        group_id: group.to_string(),
        name: highlight_groups_label(&group_cfg.name, group),
    })
}

pub(super) fn apply_highlight_rule_delete(
    settings: &mut GuiSettings,
    group: &str,
    rule_id: &str,
) -> bool {
    if group.is_empty() {
        let before = settings.highlights.len();
        settings.highlights.retain(|rule| rule.id != rule_id);
        settings.highlights.len() != before
    } else if let Some(cfg) = settings.highlight_groups.get_mut(group) {
        let before = cfg.rules.len();
        cfg.rules.retain(|rule| rule.id != rule_id);
        cfg.rules.len() != before
    } else {
        false
    }
}

pub(super) fn apply_highlight_group_delete(settings: &mut GuiSettings, group_id: &str) -> bool {
    if is_default_highlight_group(settings, group_id) {
        return false;
    }
    if settings.highlight_groups.remove(group_id).is_none() {
        return false;
    }
    // Deleting a bound scheme disables and unbinds affected profiles so their
    // session highlight middleware is flushed and removed (zero residue).
    let affected: Vec<String> = settings
        .highlight_bindings
        .iter()
        .filter(|(_, scheme)| scheme.as_str() == group_id)
        .map(|(profile, _)| profile.clone())
        .collect();
    for profile in affected {
        settings.highlight_bindings.remove(&profile);
        settings
            .highlight_enabled_profiles
            .retain(|id| id != &profile);
    }
    true
}

/// Move a highlight rule up (`delta < 0`) or down (`delta > 0`) inside its
/// scheme. List order is precedence order; moving also carries priorities so
/// priority-sorted matching preserves the new order.
pub(super) fn move_highlight_rule_in_group(
    settings: &mut GuiSettings,
    group: &str,
    rule_id: &str,
    delta: i32,
) -> bool {
    let rules: &mut Vec<HighlightRule> = if group.is_empty() {
        &mut settings.highlights
    } else if let Some(cfg) = settings.highlight_groups.get_mut(group) {
        &mut cfg.rules
    } else {
        return false;
    };
    let Some(index) = rules.iter().position(|rule| rule.id == rule_id) else {
        return false;
    };
    let target = index as i32 + delta;
    if target < 0 || target >= rules.len() as i32 {
        return false;
    }
    rules.swap(index, target as usize);
    true
}

/// Duplicate a scheme (built-in default or named) with the copy suffix appended
/// to its name. Returns the new named scheme id.
pub(super) fn duplicate_highlight_group(
    settings: &mut GuiSettings,
    group_id: &str,
    fallback_default_name: &str,
    copy_suffix: &str,
) -> Option<String> {
    let (source_name, rules, enabled) = if group_id.is_empty()
        || group_id == rabby_logging::DEFAULT_HIGHLIGHT_GROUP
    {
        let name = if settings.highlight_default_name.trim().is_empty() {
            fallback_default_name.to_string()
        } else {
            settings.highlight_default_name.clone()
        };
        (name, settings.highlights.clone(), true)
    } else {
        let cfg = settings.highlight_groups.get(group_id)?;
        let name = if cfg.name.trim().is_empty() {
            group_id.to_string()
        } else {
            cfg.name.clone()
        };
        (name, cfg.rules.clone(), cfg.enabled)
    };
    let new_name = format!("{source_name}{copy_suffix}");
    let new_id = unique_id_from_name(&new_name, "hl-group", |candidate| {
        settings.highlight_groups.contains_key(candidate)
    });
    settings.highlight_groups.insert(
        new_id.clone(),
        rabby_logging::HighlightGroupConfig {
            name: new_name,
            enabled,
            rules,
            ..Default::default()
        },
    );
    Some(new_id)
}

pub(super) fn highlight_profile_enabled(settings: &GuiSettings, profile_id: &str) -> bool {
    settings
        .highlight_enabled_profiles
        .iter()
        .any(|id| id == profile_id)
}

pub(super) fn set_highlight_profile_enabled(
    settings: &mut GuiSettings,
    profile_id: &str,
    enabled: bool,
) -> bool {
    let before = settings.highlight_enabled_profiles.clone();
    settings.highlight_enabled_profiles.retain(|id| id != profile_id);
    if enabled {
        settings.highlight_enabled_profiles.push(profile_id.to_string());
    }
    before != settings.highlight_enabled_profiles
}

pub(super) fn set_highlight_profile_binding(
    settings: &mut GuiSettings,
    profile_id: &str,
    scheme_id: &str,
) -> bool {
    let before = settings.highlight_bindings.clone();
    let scheme = scheme_id.trim();
    if scheme.is_empty() || scheme == rabby_logging::DEFAULT_HIGHLIGHT_GROUP {
        settings.highlight_bindings.remove(profile_id);
    } else {
        settings
            .highlight_bindings
            .insert(profile_id.to_string(), scheme.to_string());
    }
    before != settings.highlight_bindings
}

pub(super) fn apply_quick_command_delete(
    file: &mut QuickCommandsProfile,
    group: &str,
    command_id: &str,
) -> bool {
    let Some(group_cfg) = file.groups.iter_mut().find(|group_cfg| group_cfg.id == group) else {
        return false;
    };
    let before = group_cfg.commands.len();
    group_cfg.commands.retain(|command| command.id != command_id);
    group_cfg.commands.len() != before
}

pub(super) fn pending_trigger_rule_delete(
    profile: &crate::triggers::TriggersProfile,
    rule_id: &str,
) -> Option<PendingPanelDelete> {
    let rule = profile.rules.iter().find(|rule| rule.id == rule_id)?;
    Some(PendingPanelDelete::TriggerRule {
        rule_id: rule.id.clone(),
        name: crate::triggers::rule_display_name(rule),
    })
}

pub(super) fn apply_trigger_rule_delete(
    profile: &mut crate::triggers::TriggersProfile,
    rule_id: &str,
) -> bool {
    let before = profile.rules.len();
    profile.rules.retain(|rule| rule.id != rule_id);
    profile.rules.len() != before
}

pub(super) fn apply_command_group_delete(file: &mut QuickCommandsProfile, group: &str) -> bool {
    if is_default_command_group(file, group) {
        return false;
    }
    let before = file.groups.len();
    file.groups.retain(|group_cfg| group_cfg.id != group);
    file.groups.len() != before
}

impl GuiApp {
    pub(super) fn request_delete_highlight_rule(
        &mut self,
        group: &str,
        rule_id: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(pending) = pending_highlight_rule_delete(&self.settings, group, rule_id) {
            self.settings_ui.config_panels.pending_delete = Some(pending);
            cx.notify();
        }
    }

    pub(super) fn request_delete_highlight_group(&mut self, group: &str, cx: &mut Context<Self>) {
        if is_default_highlight_group(&self.settings, group) {
            self.notice_warning(t("settings.highlights.cannot_delete_default_group"), cx);
            return;
        }
        if let Some(pending) = pending_highlight_group_delete(&self.settings, group) {
            self.settings_ui.config_panels.pending_delete = Some(pending);
            cx.notify();
        }
    }

    pub(in crate::gpu_app) fn request_delete_quick_command(
        &mut self,
        group: &str,
        command_id: &str,
        cx: &mut Context<Self>,
    ) {
        let file = self.quick_commands_store.profile();
        if let Some(pending) = pending_quick_command_delete(&file, group, command_id) {
            self.settings_ui.config_panels.pending_delete = Some(pending);
            cx.notify();
        }
    }

    pub(super) fn request_delete_command_group(&mut self, group: &str, cx: &mut Context<Self>) {
        let file = self.quick_commands_store.profile();
        if is_default_command_group(&file, group) {
            self.notice_warning(t("settings.quick_commands.cannot_delete_default"), cx);
            return;
        }
        if let Some(pending) = pending_command_group_delete(&file, group) {
            self.settings_ui.config_panels.pending_delete = Some(pending);
            cx.notify();
        }
    }

    pub(in crate::gpu_app) fn request_delete_trigger_rule(
        &mut self,
        rule_id: &str,
        cx: &mut Context<Self>,
    ) {
        let profile = self.triggers_store.profile();
        if let Some(pending) = pending_trigger_rule_delete(&profile, rule_id) {
            self.settings_ui.config_panels.pending_delete = Some(pending);
            cx.notify();
        }
    }

    pub(super) fn cancel_pending_panel_delete(&mut self, cx: &mut Context<Self>) {
        if self.settings_ui.config_panels.pending_delete.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn confirm_pending_panel_delete(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.settings_ui.config_panels.pending_delete.take() else {
            return;
        };
        match pending {
            PendingPanelDelete::HighlightRule { group, rule_id, .. } => {
                self.delete_highlight_rule(&group, &rule_id, cx);
            }
            PendingPanelDelete::HighlightGroup { group_id, .. } => {
                self.delete_highlight_group(&group_id, cx);
            }
            PendingPanelDelete::QuickCommand {
                group,
                command_id,
                ..
            } => {
                self.delete_quick_command(&group, &command_id, cx);
            }
            PendingPanelDelete::CommandGroup { group_id, .. } => {
                self.delete_command_group(&group_id, cx);
            }
            PendingPanelDelete::TriggerRule { rule_id, .. } => {
                self.delete_trigger_rule(&rule_id, cx);
            }
        }
        cx.notify();
    }

    /// Root key capture wrapper: the pending delete confirm owns Escape (cancel)
    /// and swallows other shortcuts while open so settings actions cannot fire
    /// underneath the modal.
    pub(in crate::gpu_app) fn on_root_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The multiline paste confirmation owns the entire keyboard at the
        // root capture layer: Esc cancels, Enter confirms, everything else is
        // swallowed so keys never leak into the terminal or UI underneath.
        if self.paste_confirm.is_some() {
            let ks = &event.keystroke;
            let plain = !ks.modifiers.control
                && !ks.modifiers.alt
                && !ks.modifiers.shift
                && !ks.modifiers.platform;
            if plain && ks.key.eq_ignore_ascii_case("escape") {
                self.cancel_paste_confirm(cx);
                cx.stop_propagation();
            } else if plain && ks.key.eq_ignore_ascii_case("enter") {
                self.confirm_paste_confirm(cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.settings_ui.config_panels.pending_delete.is_some() {
            let ks = &event.keystroke;
            let plain = !ks.modifiers.control
                && !ks.modifiers.alt
                && !ks.modifiers.shift
                && !ks.modifiers.platform;
            if plain && ks.key.eq_ignore_ascii_case("escape") {
                self.cancel_pending_panel_delete(cx);
                cx.stop_propagation();
            }
            return;
        }
        // Closed SSH/Serial/Telnet terminal: any key reconnects (higher priority
        // than terminal shortcuts like Ctrl+C/scroll; never steals keys from
        // inputs, dialogs, menus or settings).
        if self.maybe_reconnect_on_any_key(window, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        self.on_global_key_down(event, window, cx);
    }
}
