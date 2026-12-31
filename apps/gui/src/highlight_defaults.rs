//! Default highlight rules for the built-in "default" scheme
//! (`logging.highlights` when the key is absent from `global.yaml`).
//!
//! Single source of truth lives in `rabby_logging::default_highlight_rules`
//! so Core middleware and the GUI config page share the same eight built-in
//! rules (IPv4, version, ERROR/WARN/INFO/DEBUG, timestamp, hex address).

use rabby_logging::HighlightRule;

pub fn default_highlight_rules() -> Vec<HighlightRule> {
    rabby_logging::default_highlight_rules()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_logging::compile_highlight_rule_pattern;

    #[test]
    fn default_rules_have_unique_ids_and_valid_patterns() {
        let rules = default_highlight_rules();
        let ids: Vec<&str> = rules.iter().map(|rule| rule.id.as_str()).collect();
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len());
        assert_eq!(rules.len(), 8);
        for expected in [
            "ipv4", "version", "error", "warn", "info", "debug", "timestamp", "hex",
        ] {
            assert!(ids.contains(&expected), "missing built-in rule {expected}");
        }
        for rule in &rules {
            assert!(
                compile_highlight_rule_pattern(rule).is_ok(),
                "invalid default pattern {}: {}",
                rule.id,
                rule.pattern
            );
            assert!(rule.pattern.chars().count() <= rabby_logging::MAX_HIGHLIGHT_PATTERN_LEN);
            if let Some(fg) = rule.style.fg.as_ref() {
                assert!(fg.resolve().is_ok(), "bad fg for {}", rule.id);
            }
        }
    }
}
