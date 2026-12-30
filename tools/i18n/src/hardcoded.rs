//! Hardcoded-CJK UI string guard for the GUI crate (docs/11 §1, §6).
//!
//! Production GUI sources (before `#[cfg(test)]`, excluding test modules)
//! must not contain string literals with CJK characters unless they are
//! listed in `tools/i18n/hardcoded-allowlist.txt` (legacy debt). Migrated
//! strings are removed from the allowlist; stale entries are reported as
//! warnings.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

const ALLOWLIST_REL: &str = "tools/i18n/hardcoded-allowlist.txt";

pub(crate) fn check(root: &Path, errors: &mut Vec<String>, warnings: &mut Vec<String>) {
    let allowlist = match fs::read_to_string(root.join(ALLOWLIST_REL)) {
        Ok(text) => parse_allowlist(&text, errors),
        Err(err) => {
            errors.push(format!("{ALLOWLIST_REL}: cannot read file: {err}"));
            BTreeSet::new()
        }
    };

    let src_root = root.join("apps").join("gui").join("src");
    let mut files = Vec::new();
    collect_rs(&src_root, &mut files);
    files.sort();

    let mut used: BTreeSet<(String, String)> = BTreeSet::new();
    for path in &files {
        let rel = path
            .strip_prefix(&src_root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        if is_test_path(&rel) {
            continue;
        }
        let source = match fs::read_to_string(path) {
            Ok(source) => source,
            Err(err) => {
                errors.push(format!("apps/gui/src/{rel}: cannot read file: {err}"));
                continue;
            }
        };
        let prod = source
            .split_once("#[cfg(test)]")
            .map_or(source.as_str(), |(head, _)| head);
        for (line, literal) in string_literals(prod) {
            if !contains_cjk(&literal) {
                continue;
            }
            let key = (rel.clone(), literal.clone());
            if allowlist.contains(&key) {
                used.insert(key);
                continue;
            }
            errors.push(format!(
                "apps/gui/src/{rel}:{line}: hardcoded CJK string literal `{}` (move it to apps/gui/locales/*.yaml and use t(\"...\"))",
                escape_literal(&literal)
            ));
        }
    }

    for (rel, literal) in allowlist.difference(&used) {
        warnings.push(format!(
            "{ALLOWLIST_REL}: stale allowlist entry `{rel}` -> `{}` (string no longer present; remove it)",
            escape_literal(literal)
        ));
    }
}

fn parse_allowlist(
    text: &str,
    errors: &mut Vec<String>,
) -> BTreeSet<(String, String)> {
    let mut set = BTreeSet::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let Some((rel, literal)) = line.split_once('\t') else {
            errors.push(format!(
                "{ALLOWLIST_REL}:{}: expected `<path>\\t<literal>`, got `{line}`",
                idx + 1
            ));
            continue;
        };
        set.insert((
            rel.trim().replace('\\', "/"),
            unescape_literal(literal),
        ));
    }
    set
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn is_test_path(rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    let file = parts.last().copied().unwrap_or(rel);
    parts
        .iter()
        .any(|part| *part == "tests" || part.ends_with("_tests"))
        || file == "tests.rs"
        || file.ends_with("_tests.rs")
}

fn contains_cjk(value: &str) -> bool {
    value
        .chars()
        .any(|ch| matches!(ch, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}'))
}

fn escape_literal(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

fn unescape_literal(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Extract string literals (including raw strings) from Rust source, skipping
/// comments and char literals. Returns `(line, content)`.
fn string_literals(source: &str) -> Vec<(usize, String)> {
    let chars: Vec<char> = source.chars().collect();
    let len = chars.len();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut line = 1usize;
    while i < len {
        let ch = chars[i];
        if ch == '\n' {
            line += 1;
            i += 1;
            continue;
        }
        if ch == '/' && i + 1 < len {
            if chars[i + 1] == '/' {
                i += 2;
                while i < len && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            if chars[i + 1] == '*' {
                i += 2;
                let mut depth = 1usize;
                while i < len && depth > 0 {
                    if chars[i] == '/' && i + 1 < len && chars[i + 1] == '*' {
                        depth += 1;
                        i += 2;
                    } else if chars[i] == '*' && i + 1 < len && chars[i + 1] == '/' {
                        depth -= 1;
                        i += 2;
                    } else {
                        if chars[i] == '\n' {
                            line += 1;
                        }
                        i += 1;
                    }
                }
                continue;
            }
        }
        // Raw string: r"..." / r#"..."# / br"..." / br#"..."#
        let raw_prefix = if ch == 'r' {
            Some(i)
        } else if ch == 'b' && i + 1 < len && chars[i + 1] == 'r' {
            Some(i + 1)
        } else {
            None
        };
        if let Some(r_pos) = raw_prefix {
            let mut k = r_pos + 1;
            let mut hashes = 0usize;
            while k < len && chars[k] == '#' {
                hashes += 1;
                k += 1;
            }
            if k < len && chars[k] == '"' {
                let start_line = line;
                k += 1;
                let mut content = String::new();
                while k < len {
                    let c = chars[k];
                    if c == '"' {
                        let mut h = 0usize;
                        let mut m = k + 1;
                        while h < hashes && m < len && chars[m] == '#' {
                            h += 1;
                            m += 1;
                        }
                        if h == hashes {
                            k = m;
                            break;
                        }
                    }
                    if c == '\n' {
                        line += 1;
                    }
                    content.push(c);
                    k += 1;
                }
                out.push((start_line, content));
                i = k;
                continue;
            }
        }
        // Byte string prefix b"..."
        if ch == 'b' && i + 1 < len && chars[i + 1] == '"' {
            i += 1;
            continue;
        }
        if ch == '"' {
            let start_line = line;
            let mut k = i + 1;
            let mut content = String::new();
            while k < len {
                let c = chars[k];
                if c == '\\' {
                    if k + 1 < len {
                        let next = chars[k + 1];
                        if next == '\n' {
                            line += 1;
                        }
                        content.push(c);
                        content.push(next);
                        k += 2;
                    } else {
                        k += 1;
                        break;
                    }
                    continue;
                }
                if c == '"' {
                    k += 1;
                    break;
                }
                if c == '\n' {
                    line += 1;
                }
                content.push(c);
                k += 1;
            }
            out.push((start_line, content));
            i = k;
            continue;
        }
        // Char literal `'x'` / `'\n'` / `'\u{...}'`; lifetimes are skipped.
        if ch == '\'' {
            if i + 1 < len && chars[i + 1] == '\\' {
                let mut k = i + 2;
                let mut steps = 0usize;
                while k < len && steps < 12 {
                    if chars[k] == '\'' {
                        k += 1;
                        break;
                    }
                    if chars[k] == '\n' {
                        break;
                    }
                    k += 1;
                    steps += 1;
                }
                i = k.max(i + 1);
                continue;
            }
            if i + 2 < len && chars[i + 2] == '\'' {
                i += 3;
                continue;
            }
            i += 1;
            continue;
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scanner_skips_comments_and_handles_raw_strings() {
        let src = r####"
// "注释中文"
let a = t("common.ok");
let b = "硬编码";
let c = r#"原始 "字符串" 中文"#;
let d = 'x';
let e: &'static str = "ok";
"####;
        let found = string_literals(src);
        let literals: Vec<&str> = found.iter().map(|(_, s)| s.as_str()).collect();
        assert!(literals.contains(&"硬编码"));
        assert!(literals.contains(&"原始 \"字符串\" 中文"));
        assert!(!literals.contains(&"注释中文"));
        assert!(found.iter().any(|(line, s)| *line == 4 && s == "硬编码"));
    }

    #[test]
    fn allowlist_roundtrip_handles_escapes() {
        let raw = r#"a\nb\tc\\d"#;
        let escaped = escape_literal(raw);
        assert_eq!(unescape_literal(&escaped), raw);
    }

    #[test]
    fn cjk_detection_covers_basic_chinese() {
        assert!(contains_cjk("确定"));
        assert!(!contains_cjk("OK"));
    }
}
