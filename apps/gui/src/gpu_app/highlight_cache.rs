//! GUI-side highlight rule resolution cache (PERF-04).
//!
//! The render loop resolves effective highlight rules per visible session on
//! every frame. Resolving clones the configured rule sets into a temporary
//! `LoggingConfig` and re-hashes them; this cache keys the compiled
//! [`HighlightRuleSet`] by `(profile_id, profile_group)` and reuses it until
//! the global settings are reloaded/saved ([`GuiHighlightCache::invalidate`]).

use std::collections::HashMap;
use std::sync::Arc;

use rabby_logging::{HighlightRuleCache, HighlightRuleSet, HighlightScopeKind};

use crate::workspace_config::GuiSettings;

#[derive(Debug, Default)]
#[allow(dead_code)]
pub(crate) struct GuiHighlightCache {
    compiled: HighlightRuleCache,
    resolved: HashMap<(String, Option<String>), (u64, u64, Arc<HighlightRuleSet>)>,
    generation: u64,
    tick: u64,
    hits: u64,
    misses: u64,
}

#[allow(dead_code)]
impl GuiHighlightCache {
    const MAX_RESOLVED: usize = 64;

    pub(super) fn new() -> Self {
        Self { generation: 1, ..Self::default() }
    }

    /// Drop every cached resolution and compiled rule set. Called whenever the
    /// global Profile's highlight configuration is applied locally or reloaded.
    pub(super) fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.resolved.clear();
        self.compiled.invalidate();
    }

    /// Resolve (or reuse) the compiled `terminal_output` rule set for a session
    /// profile id + profile group. Returns an empty shared rule set when
    /// highlighting is disabled or no rules apply.
    pub(super) fn resolve(
        &mut self,
        settings: &GuiSettings,
        profile_id: &str,
        profile_group: Option<&str>,
    ) -> Arc<HighlightRuleSet> {
        let key = (profile_id.to_string(), profile_group.map(str::to_string));
        if let Some((generation, tick, rules)) = self.resolved.get_mut(&key) {
            if *generation == self.generation {
                self.tick = self.tick.wrapping_add(1);
                *tick = self.tick;
                self.hits += 1;
                return rules.clone();
            }
        }
        let resolved = settings.resolve_highlight_rules_for(profile_id, profile_group);
        let rules = self.compiled.get(&resolved, HighlightScopeKind::TerminalOutput);
        self.tick = self.tick.wrapping_add(1);
        self.resolved
            .insert(key, (self.generation, self.tick, rules.clone()));
        if self.resolved.len() > Self::MAX_RESOLVED {
            if let Some(oldest) = self
                .resolved
                .iter()
                .min_by_key(|(_, (_, tick, _))| *tick)
                .map(|(key, _)| key.clone())
            {
                self.resolved.remove(&oldest);
            }
        }
        self.misses += 1;
        rules
    }

    #[cfg(test)]
    pub(super) fn hits(&self) -> u64 {
        self.hits
    }

    #[cfg(test)]
    pub(super) fn misses(&self) -> u64 {
        self.misses
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_logging::{
        HighlightAction, HighlightRule, HighlightScope, HighlightStyle,
    };

    fn rule(id: &str, pattern: &str) -> HighlightRule {
        HighlightRule {
            id: id.into(),
            name: None,
            enabled: true,
            match_mode: Default::default(),
            case_sensitive: false,
            whole_word: false,
            pattern: pattern.into(),
            scope: HighlightScope::TerminalOutput,
            style: HighlightStyle { bold: Some(true), ..Default::default() },
            priority: 0,
            action: HighlightAction::Highlight,
        }
    }

    #[test]
    fn caches_resolution_by_profile_and_group_until_invalidated() {
        use rabby_logging::HighlightGroupConfig;
        let mut settings = GuiSettings::default();
        settings.highlights_enabled = true;
        settings.highlight_groups.insert(
            "prod".into(),
            HighlightGroupConfig {
                name: "Prod".into(),
                enabled: true,
                groups: vec!["prod".into()],
                rules: vec![rule("p1", "ERROR")],
                ..Default::default()
            },
        );
        settings.highlight_groups.insert(
            "dev".into(),
            HighlightGroupConfig {
                name: "Dev".into(),
                enabled: true,
                groups: vec!["dev".into()],
                rules: vec![rule("d1", "WARN"), rule("d2", "DEBUG")],
                ..Default::default()
            },
        );
        let mut cache = GuiHighlightCache::new();
        let first = cache.resolve(&settings, "web-app", Some("prod"));
        assert_eq!(first.len(), 1);
        let second = cache.resolve(&settings, "web-app", Some("prod"));
        assert!(Arc::ptr_eq(&first, &second), "repeated frame reuses compiled rules");
        assert_eq!(cache.hits(), 1);
        assert_eq!(cache.misses(), 1);

        // Other profile/group keys resolve independently and are cached too.
        let other = cache.resolve(&settings, "web-app", Some("dev"));
        assert_eq!(other.len(), 2);
        assert!(!Arc::ptr_eq(&first, &other));
        assert_eq!(cache.misses(), 2);
        let repeated = cache.resolve(&settings, "web-app", Some("dev"));
        assert!(Arc::ptr_eq(&other, &repeated));
        assert_eq!(cache.hits(), 2);
    }

    #[test]
    fn invalidation_picks_up_changed_rules() {
        let mut settings = GuiSettings::default();
        settings.highlights_enabled = true;
        settings.highlights = vec![rule("r1", "ERROR")];
        let mut cache = GuiHighlightCache::new();
        let before = cache.resolve(&settings, "web-app", None);
        assert_eq!(before.len(), 1);

        // Changing rules without invalidation would still hit the cache; the
        // settings apply/reload paths always call invalidate().
        settings.highlights = vec![rule("r2", "WARN"), rule("r3", "DEBUG")];
        cache.invalidate();
        let after = cache.resolve(&settings, "web-app", None);
        assert_eq!(after.len(), 2);
        assert_eq!(after.rules()[0].id, "r2");
        assert!(!Arc::ptr_eq(&before, &after));
        assert_eq!(cache.misses(), 2);
        assert_eq!(cache.hits(), 0);
    }

    #[test]
    fn disabled_highlights_resolve_empty_without_compiling() {
        let mut settings = GuiSettings::default();
        settings.highlights_enabled = false;
        let mut cache = GuiHighlightCache::new();
        let rules = cache.resolve(&settings, "web-app", None);
        assert!(rules.is_empty());
        let again = cache.resolve(&settings, "web-app", None);
        assert!(Arc::ptr_eq(&rules, &again));
        assert_eq!(cache.hits(), 1);
    }
}
