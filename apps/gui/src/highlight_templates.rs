//! Built-in highlight templates (docs/08 §6).
//!
//! Templates are pure rule presets: selecting one materializes a regular
//! `logging.highlight_groups.<id>` entry that can be bound to sessions/profile
//! groups and edited afterwards. Keeping the presets in code avoids shipping
//! hidden rules that users cannot inspect or turn off.

use dotterm_logging::{
    HighlightAction, HighlightColor, HighlightGroupConfig, HighlightMatchMode, HighlightRule,
    HighlightScope, HighlightStyle,
};

use crate::i18n::t;

pub struct TemplateRuleSpec {
    pub id: &'static str,
    pub name_key: &'static str,
    pub pattern: &'static str,
    pub fg: Option<&'static str>,
    pub bg: Option<&'static str>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub priority: i64,
}

pub struct HighlightTemplate {
    pub id: &'static str,
    pub name_key: &'static str,
    pub rules: &'static [TemplateRuleSpec],
}

impl HighlightTemplate {
    pub fn display_name(&self) -> String {
        t(self.name_key)
    }

    pub fn materialize(&self) -> HighlightGroupConfig {
        HighlightGroupConfig {
            name: self.display_name(),
            enabled: true,
            sessions: Vec::new(),
            groups: Vec::new(),
            rules: self.compiled_rules(),
        }
    }

    pub fn compiled_rules(&self) -> Vec<HighlightRule> {
        self.rules
            .iter()
            .map(|spec| HighlightRule {
                id: spec.id.to_string(),
                name: Some(t(spec.name_key)),
                enabled: true,
                match_mode: HighlightMatchMode::Regex,
                pattern: spec.pattern.to_string(),
                scope: HighlightScope::Both,
                style: HighlightStyle {
                    fg: spec.fg.map(HighlightColor::parse),
                    bg: spec.bg.map(HighlightColor::parse),
                    bold: spec.bold.then_some(true),
                    italic: spec.italic.then_some(true),
                    underline: spec.underline.then_some(true),
                    strikethrough: None,
                    invert: None,
                },
                priority: spec.priority,
                action: HighlightAction::Highlight,
            })
            .collect()
    }
}

const IPV4_PATTERN: &str =
    r"\b(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\b";
const IPV6_PATTERN: &str =
    r"(?i)(?:\b(?:[0-9a-f]{1,4}:){2,7}[0-9a-f]{1,4}\b|\b(?:[0-9a-f]{1,4}:){7}[0-9a-f]{1,4}\b|::1\b)";
const TIMESTAMP_PATTERN: &str = r"(?:\b\d{4}[-/]\d{2}[-/]\d{2}[ T]\d{2}:\d{2}:\d{2}(?:[.,]\d{1,6})?(?:Z|[+-]\d{2}:?\d{2})?\b|\b\d{2}:\d{2}:\d{2}(?:[.,]\d{1,6})?\b)";
const MAC_PATTERN: &str = r"(?i)\b(?:[0-9a-f]{2}[:-]){5}[0-9a-f]{2}\b";
const URL_PATTERN: &str = r#"(?i)\bhttps?://[^\s<>"']+"#;
const UUID_PATTERN: &str =
    r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b";

pub const HIGHLIGHT_TEMPLATES: &[HighlightTemplate] = &[
    HighlightTemplate {
        id: "builtin-common",
        name_key: "settings.highlights.template.common",
        rules: &[
            TemplateRuleSpec {
                id: "error",
                name_key: "settings.highlights.template_rule.error",
                pattern: r"(?i)\b(?:ERROR|ERR|FATAL|PANIC|CRITICAL)\b",
                fg: Some("#F85149"),
                bg: None,
                bold: true,
                italic: false,
                underline: false,
                priority: 60,
            },
            TemplateRuleSpec {
                id: "warn",
                name_key: "settings.highlights.template_rule.warn",
                pattern: r"(?i)\b(?:WARN|WARNING)\b",
                fg: Some("#D29922"),
                bg: None,
                bold: true,
                italic: false,
                underline: false,
                priority: 50,
            },
            TemplateRuleSpec {
                id: "info",
                name_key: "settings.highlights.template_rule.info",
                pattern: r"(?i)\b(?:INFO|NOTICE)\b",
                fg: Some("#3794FF"),
                bg: None,
                bold: false,
                italic: false,
                underline: false,
                priority: 40,
            },
            TemplateRuleSpec {
                id: "debug",
                name_key: "settings.highlights.template_rule.debug",
                pattern: r"(?i)\b(?:DEBUG|TRACE)\b",
                fg: Some("#8A8F98"),
                bg: None,
                bold: false,
                italic: false,
                underline: false,
                priority: 30,
            },
            TemplateRuleSpec {
                id: "ipv4",
                name_key: "settings.highlights.template_rule.ipv4",
                pattern: IPV4_PATTERN,
                fg: Some("#5CC8FF"),
                bg: None,
                bold: false,
                italic: false,
                underline: false,
                priority: 25,
            },
            TemplateRuleSpec {
                id: "ipv6",
                name_key: "settings.highlights.template_rule.ipv6",
                pattern: IPV6_PATTERN,
                fg: Some("#5CC8FF"),
                bg: None,
                bold: false,
                italic: false,
                underline: false,
                priority: 25,
            },
            TemplateRuleSpec {
                id: "mac",
                name_key: "settings.highlights.template_rule.mac",
                pattern: MAC_PATTERN,
                fg: Some("#D19A66"),
                bg: None,
                bold: false,
                italic: false,
                underline: false,
                priority: 25,
            },
            TemplateRuleSpec {
                id: "url",
                name_key: "settings.highlights.template_rule.url",
                pattern: URL_PATTERN,
                fg: Some("#3794FF"),
                bg: None,
                bold: false,
                italic: false,
                underline: true,
                priority: 20,
            },
            TemplateRuleSpec {
                id: "timestamp",
                name_key: "settings.highlights.template_rule.timestamp",
                pattern: TIMESTAMP_PATTERN,
                fg: Some("#8A8F98"),
                bg: None,
                bold: false,
                italic: false,
                underline: false,
                priority: 10,
            },
        ],
    },
    HighlightTemplate {
        id: "builtin-timestamp",
        name_key: "settings.highlights.template.timestamp",
        rules: &[TemplateRuleSpec {
            id: "timestamp",
            name_key: "settings.highlights.template_rule.timestamp",
            pattern: TIMESTAMP_PATTERN,
            fg: Some("#8A8F98"),
            bg: None,
            bold: false,
            italic: false,
            underline: false,
            priority: 20,
        }],
    },
    HighlightTemplate {
        id: "builtin-ip",
        name_key: "settings.highlights.template.ip",
        rules: &[
            TemplateRuleSpec {
                id: "ipv4",
                name_key: "settings.highlights.template_rule.ipv4",
                pattern: IPV4_PATTERN,
                fg: Some("#5CC8FF"),
                bg: None,
                bold: false,
                italic: false,
                underline: false,
                priority: 30,
            },
            TemplateRuleSpec {
                id: "ipv6",
                name_key: "settings.highlights.template_rule.ipv6",
                pattern: IPV6_PATTERN,
                fg: Some("#5CC8FF"),
                bg: None,
                bold: false,
                italic: false,
                underline: false,
                priority: 30,
            },
        ],
    },
    HighlightTemplate {
        id: "builtin-mac",
        name_key: "settings.highlights.template.mac",
        rules: &[TemplateRuleSpec {
            id: "mac",
            name_key: "settings.highlights.template_rule.mac",
            pattern: MAC_PATTERN,
            fg: Some("#D19A66"),
            bg: None,
            bold: false,
            italic: false,
            underline: false,
            priority: 30,
        }],
    },
    HighlightTemplate {
        id: "builtin-loglevels",
        name_key: "settings.highlights.template.loglevels",
        rules: &[
            TemplateRuleSpec {
                id: "error",
                name_key: "settings.highlights.template_rule.error",
                pattern: r"(?i)\b(?:ERROR|ERR|FATAL|PANIC|CRITICAL)\b",
                fg: Some("#F85149"),
                bg: None,
                bold: true,
                italic: false,
                underline: false,
                priority: 50,
            },
            TemplateRuleSpec {
                id: "warn",
                name_key: "settings.highlights.template_rule.warn",
                pattern: r"(?i)\b(?:WARN|WARNING)\b",
                fg: Some("#D29922"),
                bg: None,
                bold: true,
                italic: false,
                underline: false,
                priority: 40,
            },
            TemplateRuleSpec {
                id: "info",
                name_key: "settings.highlights.template_rule.info",
                pattern: r"(?i)\b(?:INFO|NOTICE)\b",
                fg: Some("#3794FF"),
                bg: None,
                bold: false,
                italic: false,
                underline: false,
                priority: 30,
            },
            TemplateRuleSpec {
                id: "debug",
                name_key: "settings.highlights.template_rule.debug",
                pattern: r"(?i)\b(?:DEBUG|TRACE)\b",
                fg: Some("#8A8F98"),
                bg: None,
                bold: false,
                italic: false,
                underline: false,
                priority: 20,
            },
        ],
    },
    HighlightTemplate {
        id: "builtin-url",
        name_key: "settings.highlights.template.url",
        rules: &[TemplateRuleSpec {
            id: "url",
            name_key: "settings.highlights.template_rule.url",
            pattern: URL_PATTERN,
            fg: Some("#3794FF"),
            bg: None,
            bold: false,
            italic: false,
            underline: true,
            priority: 20,
        }],
    },
    HighlightTemplate {
        id: "builtin-uuid",
        name_key: "settings.highlights.template.uuid",
        rules: &[TemplateRuleSpec {
            id: "uuid",
            name_key: "settings.highlights.template_rule.uuid",
            pattern: UUID_PATTERN,
            fg: Some("#BB9AF7"),
            bg: None,
            bold: false,
            italic: false,
            underline: false,
            priority: 20,
        }],
    },
];

pub fn find_template(id: &str) -> Option<&'static HighlightTemplate> {
    HIGHLIGHT_TEMPLATES.iter().find(|template| template.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotterm_logging::compile_highlight_pattern_for;

    #[test]
    fn builtin_templates_have_unique_ids_and_valid_rules() {
        let mut ids: Vec<&str> = HIGHLIGHT_TEMPLATES.iter().map(|t| t.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), HIGHLIGHT_TEMPLATES.len());

        for template in HIGHLIGHT_TEMPLATES {
            let mut rule_ids: Vec<&str> = template.rules.iter().map(|r| r.id).collect();
            rule_ids.sort();
            rule_ids.dedup();
            assert_eq!(rule_ids.len(), template.rules.len());
            for rule in template.rules {
                assert!(
                    compile_highlight_pattern_for(rule.pattern, HighlightMatchMode::Regex).is_ok(),
                    "invalid builtin pattern {}: {}",
                    rule.id,
                    rule.pattern
                );
                assert!(rule.pattern.chars().count() <= dotterm_logging::MAX_HIGHLIGHT_PATTERN_LEN);
                if let Some(fg) = rule.fg {
                    assert!(HighlightColor::parse(fg).resolve().is_ok(), "bad fg {fg}");
                }
                if let Some(bg) = rule.bg {
                    assert!(HighlightColor::parse(bg).resolve().is_ok(), "bad bg {bg}");
                }
            }
        }
    }
}
