//! Documentation metadata validator and index generator for Rabby.
//!
//! Usage:
//!   cargo run -p rabby-docs -- --write
//!   cargo run -p rabby-docs -- --check
//!   cargo run -p rabby-docs -- --check --root <repo-root>

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::Deserialize;

mod theme;

const DOC_INDEX_START: &str = "<!-- DOC_INDEX:START -->";
const DOC_INDEX_END: &str = "<!-- DOC_INDEX:END -->";
const ADR_INDEX_START: &str = "<!-- ADR_INDEX:START -->";
const ADR_INDEX_END: &str = "<!-- ADR_INDEX:END -->";
const INDEX_FILE: &str = "00-index.md";
const ROOT_INDEX_ID: &str = "docs-index";
const ADR_INDEX_ID: &str = "adr-index";

const LIVING_KINDS: &[&str] = &["spec", "guide", "reference", "process", "progress"];
const LIVING_STATUSES: &[&str] = &["current", "draft", "deprecated"];
const ADR_STATUSES: &[&str] = &["proposed", "accepted", "deprecated", "superseded"];
const SUMMARY_MAX_CHARS: usize = 160;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Meta {
    id: String,
    title: String,
    summary: String,
    #[serde(rename = "type")]
    kind: String,
    status: String,
    #[serde(default)]
    order: Option<i32>,
    updated: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    related: Vec<String>,
    #[serde(default)]
    decision_date: Option<String>,
    #[serde(default)]
    supersedes: Option<String>,
    #[serde(default)]
    superseded_by: Option<String>,
    #[serde(default)]
    status_note: Option<String>,
}

#[derive(Debug)]
struct Doc {
    rel: String,
    filename: String,
    meta: Meta,
    h1: Option<String>,
    preamble_nonempty: bool,
    body_headings: Vec<String>,
    is_adr: bool,
    is_index: bool,
    number: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Write,
    Check,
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

fn run() -> Result<(), Vec<String>> {
    let (mode, root) = parse_args().map_err(|msg| {
        eprintln!("{msg}\nusage: rabby-docs (--write | --check) [--root <dir>]");
        vec![]
    })?;
    let docs_dir = root.join("docs");
    if !docs_dir.is_dir() {
        return Err(vec![format!("docs directory not found: {}", docs_dir.display())]);
    }

    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut docs = Vec::new();
    collect_docs(&docs_dir, &mut docs, &mut errors);
    validate_docs(&docs, &mut errors, &mut warnings);

    if !errors.is_empty() {
        return Err(errors);
    }

    let living = build_living_table(&docs);
    let adr = build_adr_table(&docs);
    let matrix_path = docs_dir.join(INDEX_FILE);
    let adr_index_path = docs_dir.join("adr").join(INDEX_FILE);

    let matrix_expected = replace_region(
        &read_utf8(&matrix_path)?,
        DOC_INDEX_START,
        DOC_INDEX_END,
        &living,
    )
    .map_err(|e| vec![e])?;
    let adr_expected = replace_region(
        &read_utf8(&adr_index_path)?,
        ADR_INDEX_START,
        ADR_INDEX_END,
        &adr,
    )
    .map_err(|e| vec![e])?;
    let theme_path = docs_dir.join(theme::DOC_FILE);
    let theme_current = read_utf8(&theme_path)?;
    let theme_expected = theme::regenerate(&theme_current)
        .map_err(|e| vec![e])?;

    match mode {
        Mode::Write => {
            fs::write(&matrix_path, &matrix_expected)
                .map_err(|e| vec![format!("failed to write {}: {e}", matrix_path.display())])?;
            fs::write(&adr_index_path, &adr_expected)
                .map_err(|e| vec![format!("failed to write {}: {e}", adr_index_path.display())])?;
            fs::write(&theme_path, &theme_expected)
                .map_err(|e| vec![format!("failed to write {}: {e}", theme_path.display())])?;
        }
        Mode::Check => {
            let matrix_current = read_utf8(&matrix_path)?;
            let adr_current = read_utf8(&adr_index_path)?;
            if matrix_current != matrix_expected {
                errors.push(format!(
                    "stale index: {} (run `cargo run -p rabby-docs -- --write`)",
                    rel_path(&root, &matrix_path)
                ));
            }
            if adr_current != adr_expected {
                errors.push(format!(
                    "stale index: {} (run `cargo run -p rabby-docs -- --write`)",
                    rel_path(&root, &adr_index_path)
                ));
            }
            if theme_current != theme_expected {
                errors.push(format!(
                    "stale theme block: {} (run `cargo run -p rabby-docs -- --write`)",
                    rel_path(&root, &theme_path)
                ));
            }
        }
    }

    theme::validate(&docs_dir, false, &mut errors);
    validate_links(&docs_dir, &mut errors);
    for warning in warnings {
        eprintln!("warning: {warning}");
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    let living_count = docs.iter().filter(|d| !d.is_adr && !d.is_index).count();
    let adr_count = docs.iter().filter(|d| d.is_adr).count();
    match mode {
        Mode::Write => println!(
            "docs: validated {living_count} living docs + {adr_count} ADRs, theme tables and updated indexes"
        ),
        Mode::Check => println!(
            "docs: validated {living_count} living docs + {adr_count} ADRs and theme tables, indexes up to date"
        ),
    }
    Ok(())
}

fn parse_args() -> Result<(Mode, PathBuf), String> {
    let mut mode = None;
    let mut root = env::current_dir().map_err(|e| format!("cannot get current dir: {e}"))?;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--write" => {
                if mode.replace(Mode::Write).is_some() {
                    return Err("only one of --write/--check may be given".into());
                }
            }
            "--check" => {
                if mode.replace(Mode::Check).is_some() {
                    return Err("only one of --write/--check may be given".into());
                }
            }
            "--root" => {
                let value = args.next().ok_or("--root requires a path")?;
                root = PathBuf::from(value);
            }
            "-h" | "--help" => return Err("Rabby docs validator/index generator".into()),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok((mode.unwrap_or(Mode::Check), root))
}

fn collect_docs(docs_dir: &Path, docs: &mut Vec<Doc>, errors: &mut Vec<String>) {
    let entries = match fs::read_dir(docs_dir) {
        Ok(entries) => entries,
        Err(err) => {
            errors.push(format!("cannot read {}: {err}", docs_dir.display()));
            return;
        }
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    paths.sort();
    for path in paths {
        load_doc(docs_dir, &path, false, docs, errors);
    }

    let adr_dir = docs_dir.join("adr");
    let entries = match fs::read_dir(&adr_dir) {
        Ok(entries) => entries,
        Err(err) => {
            errors.push(format!("cannot read {}: {err}", adr_dir.display()));
            return;
        }
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    paths.sort();
    for path in paths {
        load_doc(docs_dir, &path, true, docs, errors);
    }
}

fn load_doc(docs_dir: &Path, path: &Path, is_adr_dir: bool, docs: &mut Vec<Doc>, errors: &mut Vec<String>) {
    let rel = rel_path(docs_dir, path);
    let filename = match path.file_name().and_then(|n| n.to_str()) {
        Some(name) => name.to_string(),
        None => {
            errors.push(format!("{rel}: invalid file name"));
            return;
        }
    };
    let is_index = filename == INDEX_FILE;
    let is_adr = is_adr_dir && !is_index;
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) => {
            errors.push(format!("{rel}: cannot read file: {err}"));
            return;
        }
    };
    match parse_front_matter(&content) {
        Ok((meta, body)) => {
            let number = number_prefix(&filename);
            let mut h1 = None;
            let mut body_headings = Vec::new();
            let mut preamble_nonempty = false;
            let mut seen_h1 = false;
            let mut seen_h2 = false;
            for line in body.lines() {
                let trimmed = line.trim();
                if !seen_h1 {
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Some(title) = line.strip_prefix("# ") {
                        h1 = Some(title.trim().to_string());
                        seen_h1 = true;
                    } else {
                        preamble_nonempty = true;
                    }
                    continue;
                }
                if let Some(heading) = line.strip_prefix("## ") {
                    body_headings.push(heading.trim().to_string());
                    seen_h2 = true;
                } else if !seen_h2 && !trimmed.is_empty() {
                    preamble_nonempty = true;
                }
            }
            docs.push(Doc {
                rel,
                filename,
                meta,
                h1,
                preamble_nonempty,
                body_headings,
                is_adr,
                is_index,
                number,
            });
        }
        Err(err) => errors.push(format!("{rel}: {err}")),
    }
}

fn parse_front_matter(content: &str) -> Result<(Meta, String), String> {
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut lines = content.lines();
    if lines.next().map(str::trim) != Some("---") {
        return Err("missing YAML front matter (must start with `---`)".into());
    }
    let mut header = String::new();
    let mut closed = false;
    for line in &mut lines {
        if line.trim() == "---" {
            closed = true;
            break;
        }
        header.push_str(line);
        header.push('\n');
    }
    if !closed {
        return Err("unterminated YAML front matter (missing closing `---`)".into());
    }
    let meta = serde_yaml::from_str::<Meta>(&header)
        .map_err(|e| format!("invalid front matter: {e}"))?;
    let mut body = String::new();
    for line in lines {
        body.push_str(line);
        body.push('\n');
    }
    Ok((meta, body))
}

fn validate_docs(docs: &[Doc], errors: &mut Vec<String>, warnings: &mut Vec<String>) {
    let ids: Vec<&str> = docs.iter().map(|d| d.meta.id.as_str()).collect();
    let mut seen_ids = std::collections::HashSet::new();
    let mut seen_orders = std::collections::HashMap::new();

    for doc in docs {
        let rel = &doc.rel;
        let meta = &doc.meta;
        if !seen_ids.insert(meta.id.as_str()) {
            errors.push(format!("{rel}: duplicate id `{}`", meta.id));
        }
        if !doc.is_index && meta.id != file_stem(&doc.filename) {
            errors.push(format!(
                "{rel}: id `{}` must equal file stem `{}`",
                meta.id,
                file_stem(&doc.filename)
            ));
        }
        if meta.title.trim().is_empty() || meta.title.contains('\n') {
            errors.push(format!("{rel}: title must be a non-empty single line"));
        }
        let summary_chars = meta.summary.chars().count();
        if meta.summary.trim().is_empty() || meta.summary.contains('\n') {
            errors.push(format!("{rel}: summary must be a non-empty single line"));
        } else if summary_chars > SUMMARY_MAX_CHARS {
            errors.push(format!(
                "{rel}: summary is {summary_chars} chars (max {SUMMARY_MAX_CHARS})"
            ));
        } else if summary_chars < 6 {
            warnings.push(format!("{rel}: summary is very short ({summary_chars} chars)"));
        }
        if !is_date(&meta.updated) {
            errors.push(format!("{rel}: updated `{}` must be YYYY-MM-DD", meta.updated));
        }
        if let Some(date) = &meta.decision_date {
            if !is_date(date) {
                errors.push(format!("{rel}: decision_date `{date}` must be YYYY-MM-DD"));
            }
        }
        if let Some(note) = &meta.status_note {
            if note.trim().is_empty() || note.contains('\n') {
                errors.push(format!("{rel}: status_note must be a non-empty single line"));
            }
        }
        let mut tags = std::collections::HashSet::new();
        for tag in &meta.tags {
            if tag.trim().is_empty() {
                errors.push(format!("{rel}: empty tag"));
            } else if !tags.insert(tag.as_str()) {
                errors.push(format!("{rel}: duplicate tag `{tag}`"));
            }
        }

        match &doc.h1 {
            Some(h1) if h1 == &meta.title => {}
            Some(h1) => errors.push(format!(
                "{rel}: H1 `# {h1}` must equal front matter title `{}`",
                meta.title
            )),
            None => errors.push(format!("{rel}: missing H1 heading")),
        }
        if doc.preamble_nonempty {
            errors.push(format!(
                "{rel}: no preamble content is allowed between H1 and the first `## 1.` section"
            ));
        }
        for (index, heading) in doc.body_headings.iter().enumerate() {
            let prefix = format!("{}. ", index + 1);
            if !heading.starts_with(&prefix) {
                errors.push(format!(
                    "{rel}: H2 headings must be numbered sequentially starting at `## 1.` (expected `{prefix}...`, got `## {heading}`)"
                ));
                break;
            }
        }
        if doc.body_headings.is_empty() {
            errors.push(format!("{rel}: missing `## 1.` section"));
        }

        if doc.is_index {
            let expected_id = if rel.starts_with("adr/") {
                ADR_INDEX_ID
            } else {
                ROOT_INDEX_ID
            };
            if meta.id != expected_id {
                errors.push(format!(
                    "{rel}: index id must be `{expected_id}` (got `{}`)",
                    meta.id
                ));
            }
            if meta.kind != "index" {
                errors.push(format!("{rel}: index type must be `index`"));
            }
            if !LIVING_STATUSES.contains(&meta.status.as_str()) {
                errors.push(format!(
                    "{rel}: invalid index status `{}` (expected {})",
                    meta.status,
                    LIVING_STATUSES.join("/")
                ));
            }
            if meta.order.is_some() {
                errors.push(format!("{rel}: index docs must not set `order`"));
            }
        } else if doc.is_adr {
            if meta.kind != "adr" {
                errors.push(format!("{rel}: ADR type must be `adr`"));
            }
            if !ADR_STATUSES.contains(&meta.status.as_str()) {
                errors.push(format!(
                    "{rel}: invalid ADR status `{}` (expected {})",
                    meta.status,
                    ADR_STATUSES.join("/")
                ));
            }
            match &doc.number {
                Some(number) if number.len() == 2 && doc.filename.starts_with(&format!("{number}-")) => {}
                _ => errors.push(format!(
                    "{rel}: ADR filename must be NN-kebab-case.md (01-...)"
                )),
            }
            let expected = ["1. 背景", "2. 决策", "3. 后果", "4. 验证"];
            let actual: Vec<&str> = doc.body_headings.iter().map(String::as_str).collect();
            if actual.as_slice() != expected {
                errors.push(format!(
                    "{rel}: ADR sections must be exactly `## 1. 背景`, `## 2. 决策`, `## 3. 后果`, `## 4. 验证` in order (found: {actual:?})"
                ));
            }
        } else {
            if meta.kind == "adr" || !LIVING_KINDS.contains(&meta.kind.as_str()) {
                errors.push(format!(
                    "{rel}: invalid type `{}` (expected {})",
                    meta.kind,
                    LIVING_KINDS.join("/")
                ));
            }
            if !LIVING_STATUSES.contains(&meta.status.as_str()) {
                errors.push(format!(
                    "{rel}: invalid status `{}` (expected {})",
                    meta.status,
                    LIVING_STATUSES.join("/")
                ));
            }
            if doc.filename != "PROGRESS.md" {
                match &doc.number {
                    Some(number)
                        if number.len() == 2 && doc.filename.starts_with(&format!("{number}-")) => {}
                    _ => errors.push(format!(
                        "{rel}: filename must be NN-kebab-case.md (e.g. 03-profile-spec.md)"
                    )),
                }
            }
            if let Some(order) = meta.order {
                if let Some(existing) = seen_orders.insert(order, rel.clone()) {
                    errors.push(format!(
                        "{rel}: duplicate order {order} (already used by {existing})"
                    ));
                }
            } else if doc.filename != "PROGRESS.md" {
                errors.push(format!("{rel}: living docs must set `order`"));
            }
        }

        for related in &meta.related {
            if !ids.contains(&related.as_str()) {
                errors.push(format!("{rel}: related `{related}` is not a known document id"));
            }
        }
        for (field, value) in [
            ("supersedes", meta.supersedes.as_deref()),
            ("superseded_by", meta.superseded_by.as_deref()),
        ] {
            if let Some(value) = value {
                if !ids.contains(&value) {
                    errors.push(format!("{rel}: {field} `{value}` is not a known document id"));
                }
            }
        }
    }
}

fn build_living_table(docs: &[Doc]) -> String {
    let mut living: Vec<&Doc> = docs.iter().filter(|d| !d.is_adr && !d.is_index).collect();
    living.sort_by(|a, b| {
        a.meta
            .order
            .unwrap_or(i32::MAX)
            .cmp(&b.meta.order.unwrap_or(i32::MAX))
            .then_with(|| a.filename.cmp(&b.filename))
    });
    let mut out = String::from("| 编号 | 文档 | 摘要 | 状态 | 更新 |\n| --- | --- | --- | --- | --- |\n");
    for doc in living {
        let number = doc.number.as_deref().unwrap_or("—");
        let title = escape_cell(&doc.meta.title);
        let summary = escape_cell(&doc.meta.summary);
        let status = status_label(&doc.meta.status, doc.meta.status_note.as_deref());
        out.push_str(&format!(
            "| {number} | [{title}]({}) | {summary} | {status} | {} |\n",
            doc.filename,
            doc.meta.updated
        ));
    }
    out
}

fn build_adr_table(docs: &[Doc]) -> String {
    let mut adrs: Vec<&Doc> = docs.iter().filter(|d| d.is_adr).collect();
    adrs.sort_by(|a, b| a.filename.cmp(&b.filename));
    let mut out = String::from("| 编号 | 文档 | 摘要 | 状态 | 更新 |\n| --- | --- | --- | --- | --- |\n");
    for doc in adrs {
        let number = doc.number.as_deref().unwrap_or("—");
        let title = escape_cell(&doc.meta.title);
        let summary = escape_cell(&doc.meta.summary);
        let status = status_label(&doc.meta.status, doc.meta.status_note.as_deref());
        out.push_str(&format!(
            "| {number} | [{title}]({}) | {summary} | {status} | {} |\n",
            doc.filename, doc.meta.updated
        ));
    }
    out
}

fn status_label(status: &str, note: Option<&str>) -> String {
    let label = match status {
        "current" => "当前",
        "draft" => "草稿",
        "deprecated" => "已废弃",
        "proposed" => "提议中",
        "accepted" => "已接受",
        "superseded" => "已被替代",
        other => other,
    };
    match note {
        Some(note) => format!("{label}（{}）", escape_cell(note)),
        None => label.to_string(),
    }
}

fn escape_cell(value: &str) -> String {
    value.replace('|', "\\|").replace('\r', "").replace('\n', " ")
}

pub(crate) fn replace_region(text: &str, start_marker: &str, end_marker: &str, body: &str) -> Result<String, String> {
    let start = text
        .find(start_marker)
        .ok_or_else(|| format!("missing marker `{start_marker}`"))?;
    let after_start = start + start_marker.len();
    let end_rel = text[after_start..]
        .find(end_marker)
        .ok_or_else(|| format!("missing marker `{end_marker}`"))?;
    let end = after_start + end_rel;
    let mut out = String::new();
    out.push_str(&text[..after_start]);
    out.push_str("\n\n");
    out.push_str(body);
    out.push_str("\n");
    out.push_str(&text[end..]);
    Ok(out)
}

fn validate_links(docs_dir: &Path, errors: &mut Vec<String>) {
    let mut files = Vec::new();
    collect_markdown_files(docs_dir, &mut files);
    files.sort();
    for path in files {
        let content = match fs::read_to_string(&path) {
            Ok(content) => content,
            Err(err) => {
                errors.push(format!("{}: cannot read file: {err}", path.display()));
                continue;
            }
        };
        let rel = rel_path(docs_dir, &path);
        let mut in_fence = false;
        let mut fence_char = '\0';
        for (idx, line) in content.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                let ch = trimmed.chars().next().unwrap_or('`');
                if !in_fence {
                    in_fence = true;
                    fence_char = ch;
                } else if ch == fence_char {
                    in_fence = false;
                }
                continue;
            }
            if in_fence {
                continue;
            }
            let mut rest = line;
            while let Some(pos) = rest.find("](") {
                let after = &rest[pos + 2..];
                let Some(close) = after.find(')') else {
                    break;
                };
                validate_link_target(&rel, idx + 1, &after[..close], &path, errors);
                rest = &after[close + 1..];
            }
        }
    }
}

fn validate_link_target(rel: &str, line_no: usize, raw: &str, source: &Path, errors: &mut Vec<String>) {
    let raw = raw.trim();
    if raw.is_empty() || raw.starts_with('#') || raw.starts_with('/') {
        return;
    }
    let target = raw
        .split_whitespace()
        .next()
        .unwrap_or(raw)
        .split('#')
        .next()
        .unwrap_or("")
        .split('?')
        .next()
        .unwrap_or("");
    if target.is_empty()
        || target.starts_with("http://")
        || target.starts_with("https://")
        || target.starts_with("mailto:")
        || target.starts_with("tel:")
    {
        return;
    }
    let Some(base) = source.parent() else {
        return;
    };
    let resolved = base.join(target);
    if !resolved.exists() {
        errors.push(format!("{rel}:{line_no}: broken link `{target}`"));
    }
}

fn collect_markdown_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_markdown_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "md") {
            out.push(path);
        }
    }
}

fn is_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let (Ok(year), Ok(month), Ok(day)) = (
        value[0..4].parse::<u32>(),
        value[5..7].parse::<u32>(),
        value[8..10].parse::<u32>(),
    ) else {
        return false;
    };
    if !(1..=12).contains(&month) || day == 0 {
        return false;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    day <= max_day
}

fn number_prefix(filename: &str) -> Option<String> {
    let prefix = filename.split('-').next()?;
    if prefix.len() == filename.len() || !prefix.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(prefix.to_string())
}

fn file_stem(filename: &str) -> String {
    filename.strip_suffix(".md").unwrap_or(filename).to_string()
}

fn read_utf8(path: &Path) -> Result<String, Vec<String>> {
    fs::read_to_string(path).map_err(|e| vec![format!("cannot read {}: {e}", path.display())])
}

fn rel_path(base: &Path, path: &Path) -> String {
    path.strip_prefix(base)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_validate_calendar_days() {
        assert!(is_date("2026-12-26"));
        assert!(is_date("2024-02-29"));
        assert!(!is_date("2025-02-29"));
        assert!(!is_date("2026-13-01"));
        assert!(!is_date("2026-1-1"));
    }

    #[test]
    fn cells_are_escaped_for_markdown_tables() {
        assert_eq!(escape_cell("a | b\nc"), "a \\| b c");
    }

    #[test]
    fn region_replacement_is_stable() {
        let input = "before\n<!-- DOC_INDEX:START -->\nold\n<!-- DOC_INDEX:END -->\nafter\n";
        let out = replace_region(input, DOC_INDEX_START, DOC_INDEX_END, "| a | b |\n")
            .expect("region replaced");
        assert_eq!(
            out,
            "before\n<!-- DOC_INDEX:START -->\n\n| a | b |\n\n<!-- DOC_INDEX:END -->\nafter\n"
        );
    }

    #[test]
    fn front_matter_parses_and_rejects_unknown_fields() {
        let (meta, _) = parse_front_matter(
            "---\nid: 01-demo\ntitle: Demo\nsummary: A short summary\ntype: guide\nstatus: current\norder: 1\nupdated: 2026-12-26\n---\n\n# Body\n",
        )
        .expect("front matter parsed");
        assert_eq!(meta.id, "01-demo");
        assert_eq!(meta.order, Some(1));
        assert!(parse_front_matter("# No front matter").is_err());
    }
}
