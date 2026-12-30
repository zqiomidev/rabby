//! Rust source file size guard (repo-wide ratchet).
//!
//! New files must stay at or below [`MAX_LINES`]. Files that were already
//! over the limit when the guard landed are frozen in
//! `tools/guard/line-baseline.txt` at their then-current size and may only
//! shrink; updating the baseline is an explicit `--write` action.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::{collect_files, read_utf8, rel_path, Mode};

pub(crate) const MAX_LINES: usize = 1200;
const BASELINE_REL: &str = "tools/guard/line-baseline.txt";

const BASELINE_HEADER: &str = "\
# Files above the 1200-line guard limit (ratchet baseline).
# Format: <repo-relative path>\\t<max allowed lines>.
# Existing entries may only shrink; regenerate intentionally with:
#   cargo run -p rabby-guard -- --write
";

pub(crate) fn check(
    root: &Path,
    mode: Mode,
    errors: &mut Vec<String>,
    warnings: &mut Vec<String>,
) -> String {
    let mut files = Vec::new();
    for top in ["crates", "apps", "tools"] {
        collect_files(&root.join(top), "rs", &mut files);
    }
    files.sort();

    let mut sizes: BTreeMap<String, usize> = BTreeMap::new();
    for path in &files {
        let rel = rel_path(root, path);
        let content = match read_utf8(path) {
            Ok(content) => content,
            Err(err) => {
                errors.push(err);
                continue;
            }
        };
        sizes.insert(rel, content.lines().count());
    }

    if mode == Mode::Write {
        let mut out = String::from(BASELINE_HEADER);
        let mut count = 0usize;
        for (rel, lines) in &sizes {
            if *lines > MAX_LINES {
                out.push_str(&format!("{rel}\t{lines}\n"));
                count += 1;
            }
        }
        let path = root.join(BASELINE_REL);
        if let Some(parent) = path.parent() {
            if let Err(err) = fs::create_dir_all(parent) {
                errors.push(format!("cannot create {}: {err}", parent.display()));
                return format!("{count} oversized files");
            }
        }
        if let Err(err) = fs::write(&path, out) {
            errors.push(format!("cannot write {}: {err}", path.display()));
            return format!("{count} oversized files");
        }
        return format!("{count} oversized files baselined");
    }

    let baseline_path = root.join(BASELINE_REL);
    let baseline = match read_utf8(&baseline_path) {
        Ok(text) => match parse_baseline(&text) {
            Ok(map) => map,
            Err(err) => {
                errors.push(format!("{BASELINE_REL}: {err}"));
                BTreeMap::new()
            }
        },
        Err(err) => {
            errors.push(err);
            BTreeMap::new()
        }
    };

    for (rel, lines) in &sizes {
        if let Some(limit) = baseline.get(rel) {
            if lines > limit {
                errors.push(format!(
                    "{rel}: {lines} lines exceeds frozen baseline {limit} (split the file; baseline may only shrink)"
                ));
            } else if *lines <= MAX_LINES {
                warnings.push(format!(
                    "{rel}: baseline entry no longer needed ({lines} lines <= {MAX_LINES}); run `cargo run -p rabby-guard -- --write`"
                ));
            }
        } else if *lines > MAX_LINES {
            errors.push(format!(
                "{rel}: {lines} lines exceeds {MAX_LINES}-line limit (split by responsibility; do not add files over the limit)"
            ));
        }
    }

    for rel in baseline.keys() {
        if !sizes.contains_key(rel) {
            warnings.push(format!(
                "{rel}: baseline entry refers to a missing file; run `cargo run -p rabby-guard -- --write`"
            ));
        }
    }

    format!(
        "{} files checked, {} baselined",
        sizes.len(),
        baseline.len()
    )
}

fn parse_baseline(text: &str) -> Result<BTreeMap<String, usize>, String> {
    let mut map = BTreeMap::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((rel, value)) = line.split_once('\t') else {
            return Err(format!(
                "line {}: expected `<path>\\t<max-lines>`, got `{raw}`",
                idx + 1
            ));
        };
        let lines: usize = value
            .trim()
            .parse()
            .map_err(|_| format!("line {}: invalid line count `{value}`", idx + 1))?;
        if lines <= MAX_LINES {
            return Err(format!(
                "line {}: baseline `{rel}` is <= {MAX_LINES}; remove it or run `--write`",
                idx + 1
            ));
        }
        if map.insert(rel.trim().replace('\\', "/"), lines).is_some() {
            return Err(format!("line {}: duplicate baseline entry `{rel}`", idx + 1));
        }
    }
    Ok(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baseline_parser_validates_format() {
        let parsed = parse_baseline("# comment\napps/a.rs\t1300\ncrates/b.rs\t1500\n").expect("parse");
        assert_eq!(parsed["apps/a.rs"], 1300);
        assert_eq!(parsed["crates/b.rs"], 1500);
        assert!(parse_baseline("apps/a.rs 1300").is_err());
        assert!(parse_baseline("apps/a.rs\t1200").is_err());
        assert!(parse_baseline("apps/a.rs\t1300\napps/a.rs\t1400").is_err());
    }
}
