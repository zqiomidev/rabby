//! Default highlight rules for the highlight "default group"
//! (`logging.highlights` when the key is absent from `global.yaml`).
//!
//! They are ordinary editable rules, not a separate built-in layer: once the
//! user edits or saves highlights they are written to `logging.highlights` as
//! regular configuration, and clearing the list is respected.

use dotterm_logging::{
    HighlightAction, HighlightColor, HighlightMatchMode, HighlightRule, HighlightScope,
    HighlightStyle,
};

const IPV4_PATTERN: &str =
    r"\b(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\b";
const IPV6_PATTERN: &str =
    r"(?i)(?:\b(?:[0-9a-f]{1,4}:){2,7}[0-9a-f]{1,4}\b|\b(?:[0-9a-f]{1,4}:){7}[0-9a-f]{1,4}\b|::1\b)";
const TIMESTAMP_PATTERN: &str = r"(?:\b\d{4}[-/]\d{2}[-/]\d{2}[ T]\d{2}:\d{2}:\d{2}(?:[.,]\d{1,6})?(?:Z|[+-]\d{2}:?\d{2})?\b|\b\d{2}:\d{2}:\d{2}(?:[.,]\d{1,6})?\b)";
const MAC_PATTERN: &str = r"(?i)\b(?:[0-9a-f]{2}[:-]){5}[0-9a-f]{2}\b";
const URL_PATTERN: &str = r#"(?i)\bhttps?://[^\s<>"']+"#;
const UUID_PATTERN: &str =
    r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b";

const fn rule(
    id: &'static str,
    name: &'static str,
    pattern: &'static str,
    fg: &'static str,
    bold: bool,
    underline: bool,
    priority: i64,
) -> HighlightRuleDraft {
    HighlightRuleDraft {
        id,
        name,
        pattern,
        fg,
        bold,
        underline,
        priority,
    }
}

struct HighlightRuleDraft {
    id: &'static str,
    name: &'static str,
    pattern: &'static str,
    fg: &'static str,
    bold: bool,
    underline: bool,
    priority: i64,
}

const DEFAULT_RULES: &[HighlightRuleDraft] = &[
    rule("error", "ERROR", r"(?i)\b(?:ERROR|ERR|FATAL|PANIC|CRITICAL)\b", "#F85149", true, false, 60),
    rule("warn", "WARN", r"(?i)\b(?:WARN|WARNING)\b", "#D29922", true, false, 50),
    rule("info", "INFO", r"(?i)\b(?:INFO|NOTICE)\b", "#3794FF", false, false, 40),
    rule("debug", "DEBUG", r"(?i)\b(?:DEBUG|TRACE)\b", "#8A8F98", false, false, 30),
    rule("ipv4", "IPv4", IPV4_PATTERN, "#5CC8FF", false, false, 25),
    rule("ipv6", "IPv6", IPV6_PATTERN, "#5CC8FF", false, false, 25),
    rule("mac", "MAC", MAC_PATTERN, "#D19A66", false, false, 25),
    rule("url", "URL", URL_PATTERN, "#3794FF", false, true, 20),
    rule("timestamp", "Timestamp", TIMESTAMP_PATTERN, "#8A8F98", false, false, 10),
    rule("uuid", "UUID", UUID_PATTERN, "#BB9AF7", false, false, 5),
];

pub fn default_highlight_rules() -> Vec<HighlightRule> {
    DEFAULT_RULES
        .iter()
        .map(|spec| HighlightRule {
            id: spec.id.to_string(),
            name: Some(spec.name.to_string()),
            enabled: true,
            match_mode: HighlightMatchMode::Regex,
            pattern: spec.pattern.to_string(),
            scope: HighlightScope::Both,
            style: HighlightStyle {
                fg: Some(HighlightColor::parse(spec.fg)),
                bg: None,
                bold: spec.bold.then_some(true),
                italic: None,
                underline: spec.underline.then_some(true),
                strikethrough: None,
                invert: None,
            },
            priority: spec.priority,
            action: HighlightAction::Highlight,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotterm_logging::compile_highlight_pattern_for;

    #[test]
    fn default_rules_have_unique_ids_and_valid_patterns() {
        let rules = default_highlight_rules();
        let ids: Vec<&str> = rules.iter().map(|rule| rule.id.as_str()).collect();
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len());
        assert!(ids.contains(&"timestamp"));
        assert!(ids.contains(&"ipv4"));
        assert!(ids.contains(&"mac"));
        assert!(ids.contains(&"info"));
        assert!(ids.contains(&"error"));
        for rule in &rules {
            assert!(
                compile_highlight_pattern_for(&rule.pattern, rule.match_mode).is_ok(),
                "invalid default pattern {}: {}",
                rule.id,
                rule.pattern
            );
            assert!(rule.pattern.chars().count() <= dotterm_logging::MAX_HIGHLIGHT_PATTERN_LEN);
            if let Some(fg) = rule.style.fg.as_ref() {
                assert!(fg.resolve().is_ok(), "bad fg for {}", rule.id);
            }
        }
    }
}
