//! Pattern compilation shared by runtime scanning and editor validation.

use std::fmt;

use regex::Regex;

/// Maximum pattern length (Unicode scalar values); longer rules are skipped.
pub const MAX_PATTERN_CHARS: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompileError {
    EmptyPattern,
    PatternTooLong,
    InvalidRegex(String),
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPattern => write!(f, "pattern must not be empty"),
            Self::PatternTooLong => write!(f, "pattern exceeds {MAX_PATTERN_CHARS} characters"),
            Self::InvalidRegex(message) => write!(f, "invalid regular expression: {message}"),
        }
    }
}

impl std::error::Error for CompileError {}

/// Capture-group metadata exposed to the editor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PatternInfo {
    /// Number of positional capture groups (excluding group 0).
    pub group_count: usize,
    /// Named capture groups in declaration order.
    pub named_groups: Vec<String>,
}

/// A compiled trigger pattern.
///
/// Regex rules always compile in multi-line mode so `^`/`$` match line
/// boundaries instead of the whole stream. Line-start rules automatically get
/// a leading `^`; literal rules are escaped and matched with the same regex
/// engine (so runtime and test match share identical semantics).
#[derive(Debug, Clone)]
pub struct CompiledPattern {
    regex: Regex,
    line_start: bool,
    is_regex: bool,
    case_sensitive: bool,
    info: PatternInfo,
}

impl CompiledPattern {
    pub fn compile(
        pattern: &str,
        is_regex: bool,
        line_start: bool,
        case_sensitive: bool,
    ) -> Result<Self, CompileError> {
        if pattern.is_empty() {
            return Err(CompileError::EmptyPattern);
        }
        if pattern.chars().count() > MAX_PATTERN_CHARS {
            return Err(CompileError::PatternTooLong);
        }
        let body = if is_regex {
            pattern.to_string()
        } else {
            regex::escape(pattern)
        };
        let mut expr = String::with_capacity(body.len() + 16);
        expr.push_str("(?m)");
        if !case_sensitive {
            expr.push_str("(?i)");
        }
        if line_start {
            expr.push_str("^(?:");
            expr.push_str(&body);
            expr.push(')');
        } else {
            expr.push_str("(?:");
            expr.push_str(&body);
            expr.push(')');
        }
        let regex = Regex::new(&expr).map_err(|e| CompileError::InvalidRegex(e.to_string()))?;
        let mut named_groups = Vec::new();
        let mut total = 0usize;
        for (idx, name) in regex.capture_names().enumerate() {
            total += 1;
            if idx > 0 {
                if let Some(name) = name {
                    named_groups.push(name.to_string());
                }
            }
        }
        let info = PatternInfo {
            group_count: total.saturating_sub(1),
            named_groups,
        };
        Ok(Self {
            regex,
            line_start,
            is_regex,
            case_sensitive,
            info,
        })
    }

    pub fn regex(&self) -> &Regex {
        &self.regex
    }

    pub fn line_start(&self) -> bool {
        self.line_start
    }

    pub fn is_regex(&self) -> bool {
        self.is_regex
    }

    pub fn case_sensitive(&self) -> bool {
        self.case_sensitive
    }

    pub fn info(&self) -> &PatternInfo {
        &self.info
    }

    pub fn group_count(&self) -> usize {
        self.info.group_count
    }
}

/// Compile only to obtain capture metadata (used by the editor to list
/// available variables and highlight undeclared references).
pub fn pattern_info(
    pattern: &str,
    is_regex: bool,
    line_start: bool,
    case_sensitive: bool,
) -> Result<PatternInfo, CompileError> {
    let compiled = CompiledPattern::compile(pattern, is_regex, line_start, case_sensitive)?;
    Ok(compiled.info().clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_patterns_escape_regex_metacharacters() {
        let p = CompiledPattern::compile("a+b[0]", false, false, true).unwrap();
        assert!(p.regex().is_match("xx a+b[0] yy"));
        assert!(!p.regex().is_match("aaab0"));
    }

    #[test]
    fn line_start_adds_anchor_and_multiline_anchors_work() {
        let p = CompiledPattern::compile("Password:", false, true, false).unwrap();
        assert!(p.regex().is_match("Password:"));
        assert!(p.regex().is_match("boot\nPassword: "));
        assert!(!p.regex().is_match("enter password: "));
        assert!(p.line_start());

        let anywhere = CompiledPattern::compile("Password:", false, false, false).unwrap();
        assert!(anywhere.regex().is_match("enter password: "));
    }

    #[test]
    fn regex_inline_flags_survive_wrapping() {
        for pattern in [
            "(?i)error[^\\n]*\\n(?:\\s+at\\s+[^\\n]*\\n?)+",
            "(?m)^foo$",
            "(?P<file>[^\\s]+)",
        ] {
            let p = CompiledPattern::compile(pattern, true, true, false).unwrap();
            let _ = p.group_count();
        }
    }

    #[test]
    fn reports_named_groups_and_group_count() {
        let info = pattern_info(r"(?P<file>\S+)\s+(?P<size>\d+)", true, false, false).unwrap();
        assert_eq!(info.group_count, 2);
        assert_eq!(info.named_groups, vec!["file", "size"]);
        let text = pattern_info("plain", false, false, false).unwrap();
        assert_eq!(text.group_count, 0);
        assert!(text.named_groups.is_empty());
    }

    #[test]
    fn rejects_empty_overlong_and_invalid_patterns() {
        assert_eq!(
            CompiledPattern::compile("", false, false, false).unwrap_err(),
            CompileError::EmptyPattern
        );
        let long = "a".repeat(MAX_PATTERN_CHARS + 1);
        assert_eq!(
            CompiledPattern::compile(&long, false, false, false).unwrap_err(),
            CompileError::PatternTooLong
        );
        assert!(matches!(
            CompiledPattern::compile("[unclosed", true, false, false).unwrap_err(),
            CompileError::InvalidRegex(_)
        ));
    }

    #[test]
    fn case_insensitive_by_default_and_case_sensitive_when_enabled() {
        let ci = CompiledPattern::compile("PaNiC:", false, false, false).unwrap();
        assert!(ci.regex().is_match("kernel panic: fatal"));
        let cs = CompiledPattern::compile("PaNiC:", false, false, true).unwrap();
        assert!(cs.regex().is_match("PaNiC:"));
        assert!(!cs.regex().is_match("panic:"));
    }
}
