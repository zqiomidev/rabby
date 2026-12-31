//! Built-in default highlight scheme rules (docs/08 §6, issue #32 feature 3).

use super::{
    HighlightAction, HighlightColor, HighlightMatchMode, HighlightRule, HighlightScope,
    HighlightStyle,
};

/// Built-in default highlight scheme rules in list/precedence order: IPv4,
/// version, ERROR/WARN/INFO/DEBUG log levels, timestamp and hexadecimal
/// address. They are ordinary editable rules; an explicit `highlights: []`
/// clears them.
pub fn default_highlight_rules() -> Vec<HighlightRule> {
    const IPV4: &str =
        r"\b(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\b";
    // Avoids nested quantifiers (which the unsafe-regex guard rejects): at
    // most four numeric segments (1.2 / 1.2.3 / 1.2.3.4) plus build metadata.
    const VERSION: &str =
        r"\bv?\d+\.\d+(?:\.\d+)?(?:\.\d+)?(?:[-+][0-9A-Za-z.-]+)?\b";
    const TIMESTAMP: &str = r"(?:\b\d{4}[-/]\d{2}[-/]\d{2}[ T]\d{2}:\d{2}:\d{2}(?:[.,]\d{1,6})?(?:Z|[+-]\d{2}:?\d{2})?\b|\b\d{2}:\d{2}:\d{2}(?:[.,]\d{1,6})?\b)";
    const HEX: &str = r"(?i)\b0x[0-9a-f]+\b";
    fn rule(
        id: &str,
        name: &str,
        pattern: &str,
        fg: &str,
        bold: bool,
        underline: bool,
        priority: i64,
    ) -> HighlightRule {
        HighlightRule {
            id: id.to_string(),
            name: Some(name.to_string()),
            enabled: true,
            match_mode: HighlightMatchMode::Regex,
            case_sensitive: false,
            whole_word: false,
            pattern: pattern.to_string(),
            scope: HighlightScope::Both,
            style: HighlightStyle {
                fg: Some(HighlightColor::parse(fg)),
                bg: None,
                bold: bold.then_some(true),
                italic: None,
                underline: underline.then_some(true),
                strikethrough: None,
                invert: None,
            },
            priority,
            action: HighlightAction::Highlight,
        }
    }
    vec![
        rule("ipv4", "IPv4", IPV4, "#5CC8FF", false, false, 80),
        rule("version", "Version", VERSION, "#C792EA", false, false, 70),
        rule(
            "error",
            "ERROR",
            r"(?i)\b(?:ERROR|ERR|FATAL|PANIC|CRITICAL)\b",
            "#F85149",
            true,
            false,
            60,
        ),
        rule("warn", "WARN", r"(?i)\b(?:WARN|WARNING)\b", "#D29922", true, false, 50),
        rule("info", "INFO", r"(?i)\b(?:INFO|NOTICE)\b", "#3794FF", false, false, 40),
        rule("debug", "DEBUG", r"(?i)\b(?:DEBUG|TRACE)\b", "#8A8F98", false, false, 30),
        rule("timestamp", "Timestamp", TIMESTAMP, "#8A8F98", false, false, 20),
        rule("hex", "Hex", HEX, "#D19A66", false, false, 10),
    ]
}
