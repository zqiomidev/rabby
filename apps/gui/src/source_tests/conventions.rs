//! Source assertion tests: production UI strings must go through `t()` and
//! UI colors must come from theme tokens (`docs/12-ui-design.md` §1–§2).
//!
//! Unlike the per-page assertions in `widgets.rs`, these tests scan every
//! non-test GUI source file, so new modules cannot bypass the rules by not
//! being listed in an allow-list.

use super::*;

/// Reads the repository's legacy hardcoded-string allowlist
/// (`tools/i18n/hardcoded-allowlist.txt`) so this scan and `rabby-i18n
/// --check` share a single source of truth. Entries are
/// `<path relative to apps/gui/src>\t<literal>`; `--check` reports stale
/// entries once a literal has been migrated to `t()`.
fn allowed_cjk_literals() -> Vec<(String, String)> {
    let raw = file("../../tools/i18n/hardcoded-allowlist.txt");
    let mut out = Vec::new();
    for line in raw.lines() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((path, escaped)) = line.split_once('\t') else {
            continue;
        };
        let lit = escaped
            .replace("\\n", "\n")
            .replace("\\t", "\t")
            .replace("\\\\", "\\");
        out.push((path.to_string(), lit));
    }
    out
}

/// Files allowed to contain a raw color token and the exact token allowed:
/// the `Color` -> GPUI `Rgba` conversion lives in `util.rs`, and the persisted
/// default icon color is user data (see `DEFAULT_ICON_COLOR`).
const ALLOWED_RAW_COLOR_TOKENS: &[(&str, &str)] = &[
    ("gpu_app/util.rs", "rgb("),
    ("gpu_app/connections/model.rs", "#000000"),
];

fn is_test_source(rel: &str) -> bool {
    rel.split('/').any(|seg| {
        seg == "tests" || seg == "source_tests" || seg == "connections_ui_tests"
    }) || rel
        .rsplit('/')
        .next()
        .is_some_and(|name| name.contains("test"))
}

fn production_part(source: &str) -> &str {
    source.split("#[cfg(test)]").next().unwrap_or(source)
}

fn is_cjk(ch: char) -> bool {
    matches!(ch, '\u{4e00}'..='\u{9fff}' | '\u{3400}'..='\u{4dbf}')
}

/// Minimal Rust lexer: returns the code with comments removed/string and char
/// literals replaced by spaces (newlines kept) plus every string literal body.
fn scan_rust(source: &str) -> (String, Vec<String>) {
    let chars: Vec<char> = source.chars().collect();
    let n = chars.len();
    let mut code = String::with_capacity(source.len());
    let mut literals = Vec::new();
    let mut i = 0;
    while i < n {
        let ch = chars[i];
        if ch == '/' && i + 1 < n && chars[i + 1] == '/' {
            i += 2;
            while i < n && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if ch == '/' && i + 1 < n && chars[i + 1] == '*' {
            let mut depth = 1usize;
            i += 2;
            while i < n && depth > 0 {
                if chars[i] == '/' && i + 1 < n && chars[i + 1] == '*' {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '*' && i + 1 < n && chars[i + 1] == '/' {
                    depth -= 1;
                    i += 2;
                } else {
                    if chars[i] == '\n' {
                        code.push('\n');
                    }
                    i += 1;
                }
            }
            continue;
        }
        // Raw strings: r"..." / r#"..."# / br#"..."#
        let raw_prefix = if ch == 'r' {
            Some(1)
        } else if ch == 'b' && i + 1 < n && chars[i + 1] == 'r' {
            Some(2)
        } else {
            None
        };
        if let Some(prefix) = raw_prefix {
            let mut j = i + prefix;
            let mut hashes = 0usize;
            while j < n && chars[j] == '#' {
                hashes += 1;
                j += 1;
            }
            if j < n && chars[j] == '"' {
                j += 1;
                let mut lit = String::new();
                while j < n {
                    if chars[j] == '"' {
                        let mut k = j + 1;
                        let mut seen = 0usize;
                        while seen < hashes && k < n && chars[k] == '#' {
                            seen += 1;
                            k += 1;
                        }
                        if seen == hashes {
                            j = k;
                            break;
                        }
                    }
                    lit.push(chars[j]);
                    j += 1;
                }
                literals.push(lit);
                code.push(' ');
                i = j;
                continue;
            }
        }
        if ch == '"' {
            let mut lit = String::new();
            i += 1;
            while i < n {
                let cc = chars[i];
                if cc == '\\' && i + 1 < n {
                    lit.push(cc);
                    lit.push(chars[i + 1]);
                    i += 2;
                } else if cc == '"' {
                    i += 1;
                    break;
                } else {
                    lit.push(cc);
                    i += 1;
                }
            }
            literals.push(lit);
            code.push(' ');
            continue;
        }
        if ch == '\'' {
            // Char literal (`'x'`, `'\n'`, `'\''`) vs lifetime (`'a`, `'static`).
            if i + 1 < n && chars[i + 1] == '\\' {
                let mut j = i + 2;
                while j < n && chars[j] != '\'' && chars[j] != '\n' {
                    j += 1;
                }
                if j < n && chars[j] == '\'' {
                    i = j + 1;
                    code.push(' ');
                    continue;
                }
            } else if i + 2 < n && chars[i + 2] == '\'' {
                i += 3;
                code.push(' ');
                continue;
            }
            code.push(ch);
            i += 1;
            continue;
        }
        if ch == '\n' {
            code.push('\n');
        } else {
            code.push(ch);
        }
        i += 1;
    }
    (code, literals)
}

fn numeric_rel(root: &Path, file: &Path) -> String {
    file.strip_prefix(root)
        .unwrap_or(file)
        .to_string_lossy()
        .replace('\\', "/")
}

fn is_hex_color_literal(lit: &str) -> bool {
    let Some(hex) = lit.strip_prefix('#') else {
        return false;
    };
    matches!(hex.len(), 3 | 4 | 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit())
}

#[test]
fn gui_production_sources_have_no_untranslated_cjk_literals() {
    let root = manifest_dir().join("src");
    let mut files = Vec::new();
    collect_rs_files(&root, &mut files);
    let allowed = allowed_cjk_literals();
    let mut violations = Vec::new();
    for file in files {
        let rel = numeric_rel(&root, &file);
        if is_test_source(&rel) {
            continue;
        }
        let source = read_file(&file);
        let (_code, literals) = scan_rust(production_part(&source));
        for lit in literals {
            if !lit.chars().any(is_cjk) {
                continue;
            }
            let is_allowed = allowed
                .iter()
                .any(|(path, text)| path == &rel && text == &lit);
            if !is_allowed {
                violations.push(format!("{rel}: {lit:?}"));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "production UI strings must go through t() (or be allow-listed with a reason):\n{}",
        violations.join("\n")
    );
}

#[test]
fn gui_gpu_sources_use_theme_colors_instead_of_raw_rgb_tokens() {
    let root = manifest_dir().join("src");
    let mut files = Vec::new();
    collect_rs_files(&root.join("gpu_app"), &mut files);
    let mut violations = Vec::new();
    for file in files {
        let rel = numeric_rel(&root, &file);
        if is_test_source(&rel) {
            continue;
        }
        let source = read_file(&file);
        let (code, literals) = scan_rust(production_part(&source));
        for token in ["rgb(", "rgba("] {
            if !code.contains(token) {
                continue;
            }
            let allowed = ALLOWED_RAW_COLOR_TOKENS
                .iter()
                .any(|(path, allowed_token)| *path == rel && *allowed_token == token);
            if !allowed {
                violations.push(format!("{rel}: raw `{token}` in production code"));
            }
        }
        for lit in literals {
            if !is_hex_color_literal(&lit) {
                continue;
            }
            let allowed = ALLOWED_RAW_COLOR_TOKENS
                .iter()
                .any(|(path, allowed_token)| *path == rel && *allowed_token == lit);
            if !allowed {
                violations.push(format!("{rel}: raw color literal {lit:?}"));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "production UI colors must come from theme tokens/Palette:\n{}",
        violations.join("\n")
    );
}
