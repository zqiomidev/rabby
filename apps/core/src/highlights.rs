//! Core-side terminal highlight compiler and hot-reload (issue #32 feature 3).
//!
//! Terminal highlight schemes, rules and per-profile bindings are stored in
//! the global Profile (`global.logging.highlights*`, docs/08 §6). Core compiles
//! the effective rules for a session and mounts them on that session's
//! [`SessionMiddleware`] at output-chain end. The middleware is mounted only
//! when the module master switch is on, the profile is explicitly enabled and
//! the resolved scheme has at least one valid effective rule. Rule changes hot
//! replace compiled rules (preserving stream state); disabling/deleting the
//! scheme flushes carry and removes the middleware.

use std::sync::Arc;

use rabby_logging::{HighlightRuleSet, HighlightScopeKind, HighlightStyle, LoggingConfig};
use rabby_profile::model::Profile;
use rabby_profile_store::ProfileStore;
use rabby_session::SessionMiddleware;

use crate::rpc::CoreState;

/// Whether a style produces an actual terminal visual change (rules with no
/// visual attributes are not considered "effective" for mounting).
fn style_has_visual_effect(style: &HighlightStyle) -> bool {
    style.fg.is_some()
        || style.bg.is_some()
        || style.bold == Some(true)
        || style.italic == Some(true)
        || style.underline == Some(true)
        || style.strikethrough == Some(true)
        || style.invert == Some(true)
}

/// Store-free compiler core (exercised directly by unit tests).
pub fn compile_terminal_highlight_rules(
    config: &LoggingConfig,
    profile_id: &str,
    profile_group: Option<&str>,
) -> Option<Arc<HighlightRuleSet>> {
    let rules = config.resolve_terminal_highlight_rules_for(profile_id, profile_group);
    if rules.is_empty() {
        return None;
    }
    let compiled = HighlightRuleSet::compile(&rules, HighlightScopeKind::TerminalOutput);
    if compiled.is_empty() {
        return None;
    }
    if !compiled
        .rules()
        .iter()
        .any(|rule| style_has_visual_effect(&rule.style))
    {
        return None;
    }
    Some(Arc::new(compiled))
}

/// Compile the terminal highlight rule set for one session from `global`.
/// Returns `None` when the middleware must not be mounted.
pub fn compile_terminal_highlights(
    store: &ProfileStore,
    profile_id: &str,
    profile_group: Option<&str>,
) -> Option<Arc<HighlightRuleSet>> {
    let Ok(resolved) = store.resolve("global") else {
        return None;
    };
    let config = resolved.profile.logging.unwrap_or_default();
    compile_terminal_highlight_rules(&config, profile_id, profile_group)
}

impl CoreState {
    /// Effective binding group for the terminal Profile backing a session.
    fn highlight_binding_group_for_profile(&self, profile_id: &str) -> Option<String> {
        let profile = self.store.resolve(profile_id).ok().map(|r| r.profile)?;
        self.effective_profile_binding_group(&profile)
    }

    /// Build the middleware for a new session, mounting terminal highlighting
    /// when the three-level enable condition holds.
    pub(crate) fn session_middleware_for(
        &self,
        profile_id: &str,
        profile: &Profile,
    ) -> SessionMiddleware {
        let mut middleware = SessionMiddleware::from_profile(profile);
        let group = self.effective_profile_binding_group(profile);
        if let Some(rules) =
            compile_terminal_highlights(&self.store, profile_id, group.as_deref())
        {
            middleware.mount_highlights(rules);
        }
        middleware
    }

    /// Synchronously enqueue the session's highlight rules on session open
    /// (fills/updates any middleware created without highlight config).
    pub fn inject_session_highlights(self: &Arc<Self>, session_id: &str) {
        let Some(info) = self.supervisor.get_info(session_id) else {
            return;
        };
        let group = self.highlight_binding_group_for_profile(&info.profile_id);
        let rules = compile_terminal_highlights(&self.store, &info.profile_id, group.as_deref());
        if let Some(actor) = self.supervisor.actor(session_id) {
            actor.update_highlights_now(rules);
        }
    }

    /// Hot-reload terminal highlight rules for one active session. Passing
    /// `None` (master switch off / profile disabled / scheme deleted or empty)
    /// flushes carry and unmounts the middleware on the actor side.
    pub async fn reload_session_highlights(self: &Arc<Self>, session_id: &str) {
        let Some(info) = self.supervisor.get_info(session_id) else {
            return;
        };
        let group = self.highlight_binding_group_for_profile(&info.profile_id);
        let rules = compile_terminal_highlights(&self.store, &info.profile_id, group.as_deref());
        if let Some(actor) = self.supervisor.actor(session_id) {
            if let Err(e) = actor.update_highlights(rules).await {
                tracing::warn!(session = %session_id, error = %e, "update session highlights failed");
            }
        }
    }

    /// Hot-reload highlight rules for all active sessions (global Profile save
    /// / config sync).
    pub async fn reload_all_session_highlights(self: &Arc<Self>) {
        let ids: Vec<String> = self
            .supervisor
            .list()
            .into_iter()
            .map(|info| info.id)
            .collect();
        for id in ids {
            self.reload_session_highlights(&id).await;
        }
    }

    /// Reload sessions whose Profile changed (`global` reloads every session;
    /// a terminal Profile change reloads only sessions using that Profile).
    pub(super) fn reload_highlights_on_profile(self: &Arc<Self>, profile_id: &str) {
        let state = Arc::clone(self);
        let profile_id = profile_id.to_string();
        tokio::spawn(async move {
            if profile_id == "global" {
                state.reload_all_session_highlights().await;
            } else {
                let ids: Vec<String> = state
                    .supervisor
                    .list()
                    .into_iter()
                    .filter(|info| info.profile_id == profile_id)
                    .map(|info| info.id)
                    .collect();
                for id in ids {
                    state.reload_session_highlights(&id).await;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_logging::{
        default_highlight_rules, HighlightAction, HighlightColor, HighlightMatchMode,
        HighlightRule, HighlightScope,
    };

    fn rule(id: &str, pattern: &str) -> HighlightRule {
        HighlightRule {
            id: id.into(),
            name: None,
            enabled: true,
            match_mode: HighlightMatchMode::Literal,
            case_sensitive: false,
            whole_word: false,
            pattern: pattern.into(),
            scope: HighlightScope::TerminalOutput,
            style: HighlightStyle {
                fg: Some(HighlightColor::parse("#FF0000")),
                ..Default::default()
            },
            priority: 0,
            action: HighlightAction::Highlight,
        }
    }

    #[test]
    fn mounts_only_when_master_profile_and_effective_rules_hold() {
        let mut config = LoggingConfig::default();
        // Default master switch is off -> no rules even for an enabled profile.
        assert!(!config.highlights_enabled);
        config.highlight_enabled_profiles.push("local-shell".into());
        assert!(compile_terminal_highlight_rules(&config, "local-shell", None).is_none());
        config.highlights_enabled = true;
        // Master on but only the enabled profile gets rules.
        let compiled = compile_terminal_highlight_rules(&config, "local-shell", None)
            .expect("default scheme has effective rules");
        assert_eq!(compiled.len(), default_highlight_rules().len());
        assert!(compile_terminal_highlight_rules(&config, "other", None).is_none());

        // Master off turns everything off.
        config.highlights_enabled = false;
        assert!(compile_terminal_highlight_rules(&config, "local-shell", None).is_none());
        config.highlights_enabled = true;

        // Empty default scheme -> no middleware; another effective named scheme works.
        config.highlights.clear();
        assert!(compile_terminal_highlight_rules(&config, "local-shell", None).is_none());
        config.highlight_groups.insert(
            "prod".into(),
            rabby_logging::HighlightGroupConfig {
                name: "Prod".into(),
                enabled: true,
                rules: vec![rule("prod-err", "ERROR")],
                ..Default::default()
            },
        );
        config
            .highlight_bindings
            .insert("local-shell".into(), "prod".into());
        let compiled = compile_terminal_highlight_rules(&config, "local-shell", None)
            .expect("bound scheme");
        assert_eq!(compiled.len(), 1);
        assert_eq!(compiled.rules()[0].id, "prod-err");
    }

    #[test]
    fn noop_style_rules_do_not_mount() {
        let mut config = LoggingConfig::default();
        config.highlights_enabled = true;
        config.highlight_enabled_profiles.push("p".into());
        config.highlights = vec![HighlightRule {
            style: HighlightStyle::default(),
            ..rule("noop", "X")
        }];
        assert!(compile_terminal_highlight_rules(&config, "p", None).is_none());
        config.highlights[0].style.bold = Some(true);
        assert!(compile_terminal_highlight_rules(&config, "p", None).is_some());
    }
}
