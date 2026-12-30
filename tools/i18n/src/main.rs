//! GUI locale resource validator for Rabby (docs/11-i18n.md §6).
//!
//! Usage:
//!   cargo run -p rabby-i18n -- --check [--root <repo-root>]
//!   cargo run -p rabby-i18n -- [--root <repo-root>]
//!
//! Checks:
//!   - restricted YAML subset style (LF, 2-space indent, double-quoted values,
//!     valid escapes, no tabs/CRLF/trailing whitespace/BOM/missing final newline)
//!   - duplicate keys and empty mappings
//!   - identical key sets across `apps/gui/locales/*.yaml` (missing/extra keys)
//!   - non-empty values, matching `%{placeholder}` sets, untranslated CJK in en-US
//!   - unused keys (not referenced by any Rust string literal or dynamic key prefix)
//!   - literal `t("...")` / `t_args("...")` keys missing from the base locale
//!   - `locales/*.yaml` must match `SUPPORTED_LOCALES` in `apps/gui/src/i18n.rs`
//!   - hardcoded CJK string literals in production GUI sources (allowlisted
//!     legacy entries live in `tools/i18n/hardcoded-allowlist.txt`)

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use regex::Regex;

mod hardcoded;

const BASE_LOCALE: &str = "zh-CN";

#[derive(Debug)]
struct ValueInfo {
    value: String,
    line: usize,
}

#[derive(Debug, Default)]
struct Locale {
    keys: BTreeMap<String, ValueInfo>,
}

struct Usage {
    unused: Vec<String>,
    missing_refs: Vec<String>,
    source_count: usize,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(errors) => {
            for error in errors {
                eprintln!("error: {error}");
            }
            ExitCode::FAILURE
        }
    }
}

fn parse_args() -> Result<PathBuf, String> {
    let mut root = env::current_dir().map_err(|e| format!("cannot get current dir: {e}"))?;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--check" => {}
            "--root" => {
                let value = args.next().ok_or("--root requires a path")?;
                root = PathBuf::from(value);
            }
            "-h" | "--help" => {
                return Err("Rabby locale YAML validator".into());
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(root)
}

fn run() -> Result<(), Vec<String>> {
    let root = parse_args().map_err(|msg| {
        eprintln!("{msg}\nusage: rabby-i18n [--check] [--root <dir>]");
        vec![]
    })?;
    let locale_dir = root.join("apps").join("gui").join("locales");
    let entries = fs::read_dir(&locale_dir)
        .map_err(|e| vec![format!("cannot read {}: {e}", locale_dir.display())])?;
    let mut locale_files: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "yaml"))
        .collect();
    locale_files.sort();
    if !locale_files
        .iter()
        .any(|path| path.file_name().is_some_and(|name| name == "zh-CN.yaml"))
    {
        return Err(vec!["missing base locale zh-CN.yaml".into()]);
    }

    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut parsed: BTreeMap<String, Locale> = BTreeMap::new();
    for path in &locale_files {
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_string();
        let rel = format!("apps/gui/locales/{name}.yaml");
        let content = match fs::read_to_string(path) {
            Ok(content) => content,
            Err(err) => {
                errors.push(format!("{rel}: cannot read file: {err}"));
                continue;
            }
        };
        parsed.insert(name, parse_locale_text(&content, &rel, &mut errors));
    }

    let base = match parsed.get(BASE_LOCALE) {
        Some(base) => base,
        None => return Err(vec!["failed to parse base locale zh-CN.yaml".into()]),
    };
    let mut counts = Vec::new();
    for (locale, data) in &parsed {
        counts.push(format!("{locale}={}", data.keys.len()));
        if locale == BASE_LOCALE {
            continue;
        }
        let rel = format!("apps/gui/locales/{locale}.yaml");
        for (key, info) in &base.keys {
            match data.keys.get(key) {
                None => errors.push(format!(
                    "{rel}: missing translation for `{key}` (from {BASE_LOCALE}.yaml:{})",
                    info.line
                )),
                Some(other) => {
                    let base_placeholders = placeholders(&info.value);
                    let other_placeholders = placeholders(&other.value);
                    if base_placeholders != other_placeholders {
                        errors.push(format!(
                            "{rel}:{}: placeholder mismatch for `{key}` ({BASE_LOCALE}: {{{}}}, {locale}: {{{}}})",
                            other.line,
                            join_set(&base_placeholders),
                            join_set(&other_placeholders)
                        ));
                    }
                    if locale == "en-US" && contains_cjk(&other.value) {
                        errors.push(format!(
                            "{rel}:{}: en-US value for `{key}` contains untranslated CJK text",
                            other.line
                        ));
                    }
                }
            }
        }
        for (key, info) in &data.keys {
            if !base.keys.contains_key(key) {
                errors.push(format!(
                    "{rel}:{}: extra key `{key}` not present in {BASE_LOCALE}.yaml",
                    info.line
                ));
            }
        }
    }

    validate_supported_locales(&root, &parsed, &mut errors);
    hardcoded::check(&root, &mut errors, &mut warnings);

    let usage = analyze_usage(&root, &base.keys)?;
    errors.extend(usage.missing_refs);
    for key in &usage.unused {
        errors.push(format!(
            "unused locale key `{key}` (not referenced by Rust source)"
        ));
    }

    for warning in &warnings {
        eprintln!("warning: {warning}");
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    println!(
        "i18n: validated {} locales ({}) across {} Rust files",
        parsed.len(),
        counts.join(", "),
        usage.source_count
    );
    Ok(())
}

fn validate_supported_locales(
    root: &Path,
    parsed: &BTreeMap<String, Locale>,
    errors: &mut Vec<String>,
) {
    let rel = "apps/gui/src/i18n.rs";
    let path = root.join(rel);
    let source = match fs::read_to_string(&path) {
        Ok(source) => source,
        Err(err) => {
            errors.push(format!("{rel}: cannot read file: {err}"));
            return;
        }
    };
    let list_re = Regex::new(r"pub const SUPPORTED_LOCALES: &\[&str\] = &\[([^\]]*)\]")
        .expect("valid SUPPORTED_LOCALES regex");
    let Some(caps) = list_re.captures(&source) else {
        errors.push(format!("{rel}: cannot find SUPPORTED_LOCALES declaration"));
        return;
    };
    let locale_re = Regex::new(r#""([^"]+)""#).expect("valid locale string regex");
    let mut supported: BTreeSet<String> = BTreeSet::new();
    for cap in locale_re.captures_iter(&caps[1]) {
        let locale = cap[1].to_string();
        if !supported.insert(locale.clone()) {
            errors.push(format!("{rel}: duplicate SUPPORTED_LOCALES entry `{locale}`"));
        }
    }
    let files: BTreeSet<String> = parsed.keys().cloned().collect();
    for missing in files.difference(&supported) {
        errors.push(format!(
            "apps/gui/locales/{missing}.yaml exists but `{missing}` is missing from SUPPORTED_LOCALES ({rel})"
        ));
    }
    for extra in supported.difference(&files) {
        errors.push(format!(
            "SUPPORTED_LOCALES lists `{extra}` ({rel}) but apps/gui/locales/{extra}.yaml does not exist"
        ));
    }
    let default_re = Regex::new(r#"pub const DEFAULT_LOCALE: &str = "([^"]+)";"#)
        .expect("valid DEFAULT_LOCALE regex");
    let Some(default_caps) = default_re.captures(&source) else {
        errors.push(format!("{rel}: cannot find DEFAULT_LOCALE declaration"));
        return;
    };
    let default_locale = default_caps[1].to_string();
    if default_locale != BASE_LOCALE {
        errors.push(format!(
            "{rel}: DEFAULT_LOCALE `{default_locale}` must equal the base locale `{BASE_LOCALE}`"
        ));
    }
    if !supported.contains(&default_locale) {
        errors.push(format!(
            "{rel}: DEFAULT_LOCALE `{default_locale}` is not listed in SUPPORTED_LOCALES"
        ));
    }
}

fn parse_locale_text(text: &str, rel: &str, errors: &mut Vec<String>) -> Locale {
    let mut keys = BTreeMap::new();
    if text.starts_with('\u{feff}') {
        errors.push(format!("{rel}:1: UTF-8 BOM is not allowed"));
    }
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    if body.contains('\r') {
        errors.push(format!(
            "{rel}: CRLF/CR line endings are not allowed (use LF)"
        ));
    }
    if !body.ends_with('\n') {
        errors.push(format!(
            "{rel}:{}: missing final newline",
            body.split('\n').count()
        ));
    }
    let normalized = body.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<&str> = normalized.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }

    struct Frame {
        indent: usize,
        path: String,
        line: usize,
        children: usize,
    }
    let mut stack: Vec<Frame> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for (idx, line) in lines.iter().enumerate() {
        let line_no = idx + 1;
        let line = *line;
        if line.is_empty() {
            continue;
        }
        if line.trim().is_empty() {
            errors.push(format!("{rel}:{line_no}: whitespace-only line"));
            continue;
        }
        if line.contains('\t') {
            errors.push(format!("{rel}:{line_no}: tab indentation is not allowed"));
            continue;
        }
        if line != line.trim_end() {
            errors.push(format!("{rel}:{line_no}: trailing whitespace"));
        }
        if line.trim_start().starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start_matches(' ').len();
        if indent % 2 != 0 {
            errors.push(format!(
                "{rel}:{line_no}: indentation must be a multiple of 2 spaces"
            ));
            continue;
        }
        while stack.last().is_some_and(|top| top.indent >= indent) {
            let node = stack.pop().expect("checked last");
            if node.children == 0 {
                errors.push(format!(
                    "{rel}:{}: empty mapping \"{}\"",
                    node.line, node.path
                ));
            }
        }
        if indent != stack.len() * 2 {
            errors.push(format!(
                "{rel}:{line_no}: unexpected indentation (expected {} spaces, got {indent})",
                stack.len() * 2
            ));
            continue;
        }
        let rest = &line[indent..];
        let Some(colon) = rest.find(':') else {
            errors.push(format!("{rel}:{line_no}: invalid locale YAML syntax: {rest}"));
            continue;
        };
        let key = &rest[..colon];
        if !is_valid_key(key) {
            errors.push(format!("{rel}:{line_no}: invalid key segment \"{key}\""));
            continue;
        }
        let after = &rest[colon + 1..];
        let parent_path = stack
            .last()
            .map(|frame| frame.path.as_str())
            .unwrap_or_default();
        let full = if parent_path.is_empty() {
            key.to_string()
        } else {
            format!("{parent_path}.{key}")
        };
        if !seen.insert(full.clone()) {
            errors.push(format!("{rel}:{line_no}: duplicate key \"{full}\""));
            continue;
        }
        if let Some(frame) = stack.last_mut() {
            frame.children += 1;
        }

        if after.is_empty() {
            stack.push(Frame {
                indent,
                path: full,
                line: line_no,
                children: 0,
            });
            continue;
        }
        let Some(raw) = after.strip_prefix(" \"").and_then(|s| s.strip_suffix('"')) else {
            errors.push(format!(
                "{rel}:{line_no}: leaf values must be double-quoted: {rest}"
            ));
            continue;
        };
        if stack.is_empty() {
            errors.push(format!(
                "{rel}:{line_no}: top-level key \"{key}\" must be a mapping"
            ));
            continue;
        }
        let value = match decode_string(raw) {
            Ok(value) => value,
            Err(()) => {
                errors.push(format!(
                    "{rel}:{line_no}: invalid string escape in \"{full}\""
                ));
                continue;
            }
        };
        if value.trim().is_empty() {
            errors.push(format!(
                "{rel}:{line_no}: empty translation for \"{full}\""
            ));
        }
        keys.insert(full, ValueInfo { value, line: line_no });
    }
    while let Some(node) = stack.pop() {
        if node.children == 0 {
            errors.push(format!(
                "{rel}:{}: empty mapping \"{}\"",
                node.line, node.path
            ));
        }
    }
    Locale { keys }
}

fn is_valid_key(key: &str) -> bool {
    let mut chars = key.chars();
    match chars.next() {
        Some(first) if first.is_ascii_lowercase() => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
}

fn decode_string(raw: &str) -> Result<String, ()> {
    let mut out = String::new();
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Err(()),
            '\\' => match chars.next().ok_or(())? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'b' => out.push('\u{0008}'),
                'f' => out.push('\u{000c}'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let mut hex = String::new();
                    for _ in 0..4 {
                        hex.push(chars.next().ok_or(())?);
                    }
                    let code = u16::from_str_radix(&hex, 16).map_err(|_| ())?;
                    out.push(char::from_u32(u32::from(code)).ok_or(())?);
                }
                _ => return Err(()),
            },
            ch if (ch as u32) < 0x20 => return Err(()),
            ch => out.push(ch),
        }
    }
    Ok(out)
}

fn placeholders(value: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut rest = value;
    while let Some(start) = rest.find("%{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else { break };
        let name = &after[..end];
        if is_valid_key(name) {
            out.insert(name.to_string());
        }
        rest = &after[end + 1..];
    }
    out
}

fn join_set(set: &BTreeSet<String>) -> String {
    set.iter().cloned().collect::<Vec<_>>().join(", ")
}

fn contains_cjk(value: &str) -> bool {
    value
        .chars()
        .any(|ch| matches!(ch, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}'))
}

fn collect_rust_sources(dir: &Path, files: &mut Vec<PathBuf>) {
    const SKIP_DIRS: &[&str] = &[
        ".git",
        "target",
        "node_modules",
        "dist",
        "tools",
        ".workbuddy",
        ".qoder",
        ".agents",
    ];
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name = entry.file_name();
            if !SKIP_DIRS.iter().any(|skip| name == *skip) {
                collect_rust_sources(&path, files);
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
}

fn string_literals(source: &str) -> Vec<String> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'"' {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        let mut buf = Vec::new();
        while j < bytes.len() {
            if bytes[j] == b'\\' && j + 1 < bytes.len() {
                buf.push(bytes[j]);
                buf.push(bytes[j + 1]);
                j += 2;
            } else if bytes[j] == b'"' {
                out.push(String::from_utf8_lossy(&buf).into_owned());
                j += 1;
                break;
            } else {
                buf.push(bytes[j]);
                j += 1;
            }
        }
        i = j;
    }
    out
}

fn analyze_usage(
    root: &Path,
    locale_keys: &BTreeMap<String, ValueInfo>,
) -> Result<Usage, Vec<String>> {
    let mut files = Vec::new();
    collect_rust_sources(root, &mut files);
    files.sort();

    let format_re = Regex::new(r#"format!\(\s*"([^"]*\{[^"]*)""#).expect("valid regex");
    let prefix_re = Regex::new(r"^[a-z][a-z0-9_.]*[._]$").expect("valid regex");
    let literal_t_re =
        Regex::new(r#"\b(?:t|t_args)\s*\(\s*"([a-z][a-z0-9_.]*)"\s*"#).expect("valid regex");

    let mut literals: HashSet<String> = HashSet::new();
    let mut dynamic_prefixes: BTreeSet<String> = BTreeSet::new();
    let mut missing_refs = Vec::new();
    for file in &files {
        let source = match fs::read_to_string(file) {
            Ok(source) => source,
            Err(_) => continue,
        };
        for literal in string_literals(&source) {
            literals.insert(literal);
        }
        for captures in format_re.captures_iter(&source) {
            let lit = &captures[1];
            if let Some(idx) = lit.find('{') {
                let prefix = &lit[..idx];
                if prefix_re.is_match(prefix) {
                    dynamic_prefixes.insert(prefix.to_string());
                }
            }
        }
        for captures in literal_t_re.captures_iter(&source) {
            let key = &captures[1];
            if !locale_keys.contains_key(key) {
                let rel = file
                    .strip_prefix(root)
                    .unwrap_or(file)
                    .to_string_lossy()
                    .replace('\\', "/");
                missing_refs.push(format!("{rel}: t(\"{key}\") is not defined"));
            }
        }
    }
    missing_refs.sort();
    missing_refs.dedup();

    let mut unused = Vec::new();
    for key in locale_keys.keys() {
        if literals.contains(key) {
            continue;
        }
        if dynamic_prefixes.iter().any(|prefix| key.starts_with(prefix)) {
            continue;
        }
        unused.push(key.clone());
    }

    Ok(Usage {
        unused,
        missing_refs,
        source_count: files.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_locale_subset() {
        let mut errors = Vec::new();
        let locale = parse_locale_text(
            "common:\n  ok: \"确定\"\n  greet: \"你好 %{name}\"\n",
            "zh-CN.yaml",
            &mut errors,
        );
        assert!(errors.is_empty(), "unexpected errors: {errors:?}");
        assert_eq!(locale.keys.len(), 2);
        assert_eq!(locale.keys["common.ok"].value, "确定");
        assert_eq!(locale.keys["common.greet"].line, 3);
    }

    #[test]
    fn rejects_style_and_structure_violations() {
        let mut errors = Vec::new();
        let _ = parse_locale_text(
            "common:\n\tbad: \"x\"\n  dup: \"a\"\n  dup: \"b\"\n  raw: unquoted\n  empty: \"\"\n  bad_escape: \"\\q\"\n",
            "zh-CN.yaml",
            &mut errors,
        );
        let joined = errors.join("\n");
        assert!(joined.contains("tab indentation"), "{joined}");
        assert!(joined.contains("duplicate key"), "{joined}");
        assert!(joined.contains("double-quoted"), "{joined}");
        assert!(joined.contains("empty translation"), "{joined}");
        assert!(joined.contains("invalid string escape"), "{joined}");
    }

    #[test]
    fn detects_empty_mappings_and_missing_final_newline() {
        let mut errors = Vec::new();
        let _ = parse_locale_text("empty:", "zh-CN.yaml", &mut errors);
        let joined = errors.join("\n");
        assert!(joined.contains("empty mapping \"empty\""), "{joined}");
        assert!(joined.contains("missing final newline"), "{joined}");
    }

    #[test]
    fn placeholders_are_extracted_and_compared() {
        let left = placeholders("上传 %{uploaded} · 下载 %{downloaded}");
        let right = placeholders("Uploaded %{uploaded} · downloaded %{downloaded}");
        assert_eq!(left, right);
        assert_eq!(
            left,
            ["downloaded", "uploaded"]
                .into_iter()
                .map(String::from)
                .collect()
        );
        assert!(!placeholders("no placeholder").contains("name"));
        assert!(contains_cjk("中文"));
        assert!(!contains_cjk("English"));
    }

    #[test]
    fn rust_usage_scanning_handles_literals_and_dynamic_prefixes() {
        let dir = env::temp_dir().join(format!("rabby-i18n-test-{}", std::process::id()));
        let src = dir.join("apps/gui/src");
        fs::create_dir_all(&src).expect("create temp src");
        fs::write(
            src.join("lib.rs"),
            "fn demo() { let _ = t(\"common.ok\"); let _ = format!(\"settings.mcp.error.{}\", \"x\"); }\n",
        )
        .expect("write temp source");
        let mut keys = BTreeMap::new();
        for key in ["common.ok", "settings.mcp.error.invalid_bind", "unused.key"] {
            keys.insert(
                key.to_string(),
                ValueInfo {
                    value: "v".into(),
                    line: 1,
                },
            );
        }
        let usage = analyze_usage(&dir, &keys).expect("usage scan");
        assert_eq!(usage.unused, vec!["unused.key".to_string()]);
        assert!(usage.missing_refs.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn decode_string_rejects_unescaped_quotes_and_accepts_escapes() {
        assert_eq!(decode_string(r#"a \"b\" \n"#).expect("decode"), "a \"b\" \n");
        assert!(decode_string("a \"b\"").is_err());
        assert!(decode_string("\\q").is_err());
    }
}
