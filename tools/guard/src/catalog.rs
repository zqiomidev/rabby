//! Catalog parity checks across the single operation catalog
//! (`crates/profile/src/operations.rs`) and its adapters / documentation
//! (docs/06 §5, docs/15, CLI, MCP router, core-client).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use rabby_profile::operations::{is_secret_like, OperationKind, OPERATIONS};
use regex::Regex;

use crate::read_utf8;

pub(crate) fn check(root: &Path, errors: &mut Vec<String>, warnings: &mut Vec<String>) {
    let ops = OPERATIONS;
    let mut canonical_set = BTreeSet::new();
    let mut tool_set = BTreeSet::new();
    let mut tool_to_method: BTreeMap<&str, String> = BTreeMap::new();
    for op in ops {
        if !canonical_set.insert(op.canonical) {
            errors.push(format!(
                "crates/profile/src/operations.rs: duplicate canonical operation `{}`",
                op.canonical
            ));
        }
        if !tool_set.insert(op.tool) {
            errors.push(format!(
                "crates/profile/src/operations.rs: duplicate tool name `{}`",
                op.tool
            ));
        }
        if is_secret_like(op.canonical) || is_secret_like(op.tool) {
            errors.push(format!(
                "crates/profile/src/operations.rs: operation `{}` / tool `{}` matches a hard-forbidden secret pattern",
                op.canonical, op.tool
            ));
        }
        let method = if op.tool == "terminal_status" {
            "system_status".to_string()
        } else {
            op.tool.to_string()
        };
        tool_to_method.insert(op.tool, method);
    }

    // 1. MCP router tools must match the catalog exactly.
    match read_utf8(&root.join("crates/mcp-server/src/server.rs")) {
        Ok(server) => {
            let tool_re = Regex::new(r#"#\[tool\(\s*name\s*=\s*"([a-z0-9_]+)""#)
                .expect("valid tool attribute regex");
            let mut router = BTreeSet::new();
            for caps in tool_re.captures_iter(&server) {
                let name = caps[1].to_string();
                if !router.insert(name.clone()) {
                    errors.push(format!(
                        "crates/mcp-server/src/server.rs: duplicate #[tool] name `{name}`"
                    ));
                }
            }
            compare_sets(
                "MCP router tools (crates/mcp-server/src/server.rs)",
                &router,
                &tool_set,
                errors,
            );
        }
        Err(err) => errors.push(err),
    }

    // 2. docs/06 §5.4.2 tool table must match the catalog exactly.
    let doc06 = match read_utf8(&root.join("docs/06-mcp-server.md")) {
        Ok(text) => text,
        Err(err) => {
            errors.push(err);
            String::new()
        }
    };
    let tool_table_section = section(&doc06, "#### 5.4.2");
    let mut doc_tools = BTreeSet::new();
    for line in &tool_table_section {
        let Some(cells) = parse_table_cells(line) else {
            continue;
        };
        let Some(first) = cells.first() else { continue };
        let Some(tool) = strip_backticks(first) else {
            continue;
        };
        if !doc_tools.insert(tool.clone()) {
            errors.push(format!(
                "docs/06-mcp-server.md §5.4.2: duplicate tool table row `{tool}`"
            ));
        }
    }
    compare_sets(
        "docs/06-mcp-server.md §5.4.2 tool table",
        &doc_tools,
        &tool_set,
        errors,
    );

    // 3. docs/06 §5.1 canonical operation mapping table.
    let mut mapped_cli: BTreeMap<String, String> = BTreeMap::new();
    let op_by_canonical: BTreeMap<&str, &rabby_profile::operations::OperationInfo> =
        ops.iter().map(|op| (op.canonical, op)).collect();
    for line in &section(&doc06, "### 5.1") {
        let Some(cells) = parse_table_cells(line) else {
            continue;
        };
        if cells.len() < 4 {
            continue;
        }
        let (Some(canonical), Some(tool), Some(cli)) = (
            strip_backticks(&cells[0]),
            strip_backticks(&cells[1]),
            strip_backticks(&cells[2]),
        ) else {
            continue;
        };
        let Some(op) = op_by_canonical.get(canonical.as_str()) else {
            errors.push(format!(
                "docs/06-mcp-server.md §5.1: unknown canonical operation `{canonical}` (not in crates/profile/src/operations.rs)"
            ));
            continue;
        };
        if tool != op.tool {
            errors.push(format!(
                "docs/06-mcp-server.md §5.1: `{canonical}` maps to MCP tool `{tool}` but catalog says `{}`",
                op.tool
            ));
        }
        let expected_kind = match op.kind {
            OperationKind::Read => "读",
            OperationKind::Write => "写",
        };
        if cells[3].trim() != expected_kind {
            errors.push(format!(
                "docs/06-mcp-server.md §5.1: `{canonical}` is documented as `{}` but catalog kind is `{expected_kind}`",
                cells[3].trim()
            ));
        }
        if mapped_cli.insert(canonical.clone(), cli).is_some() {
            errors.push(format!(
                "docs/06-mcp-server.md §5.1: duplicate canonical operation row `{canonical}`"
            ));
        }
    }

    let doc15 = match read_utf8(&root.join("docs/15-sftp.md")) {
        Ok(text) => text,
        Err(err) => {
            errors.push(err);
            String::new()
        }
    };
    for op in ops {
        if mapped_cli.contains_key(op.canonical) {
            continue;
        }
        let needle = format!("`{}`", op.canonical);
        if !doc15.contains(&needle) {
            errors.push(format!(
                "operation `{}` is missing from docs/06-mcp-server.md §5.1 and not documented as {needle} in docs/15-sftp.md",
                op.canonical
            ));
        }
    }

    // 4. CLI subcommands: documented mapping must exist in the clap tree.
    let cli_tree = match read_utf8(&root.join("apps/cli/src/main.rs")) {
        Ok(source) => parse_cli_tree(&source),
        Err(err) => {
            errors.push(err);
            BTreeSet::new()
        }
    };
    if cli_tree.is_empty() {
        errors.push("apps/cli/src/main.rs: failed to parse CLI subcommand tree".to_string());
    } else {
        for (canonical, cli) in &mapped_cli {
            if !cli_tree.contains(cli) {
                errors.push(format!(
                    "docs/06-mcp-server.md §5.1: `{canonical}` documents CLI `rabby {cli}` but no such subcommand exists in apps/cli/src/main.rs"
                ));
            }
        }
        for op in ops {
            if !op.canonical.starts_with("sftp.") && !op.canonical.starts_with("scp.") {
                continue;
            }
            let group = &op.canonical[..op.canonical.find('.').unwrap_or(op.canonical.len())];
            let action = &op.canonical[op.canonical.find('.').map_or(op.canonical.len(), |i| i + 1)..];
            let expected = format!("{group} {action}");
            if !cli_tree.contains(&expected) {
                errors.push(format!(
                    "operation `{}` expects CLI subcommand `rabby {expected}` but it is missing from apps/cli/src/main.rs",
                    op.canonical
                ));
            }
        }
    }

    // 5. core-client async/blocking clients must expose a method per tool.
    let async_methods = match read_utf8(&root.join("crates/core-client/src/client_async.rs")) {
        Ok(src) => regex_methods(&src, r"pub\s+async\s+fn\s+([a-z0-9_]+)"),
        Err(err) => {
            errors.push(err);
            BTreeSet::new()
        }
    };
    let blocking_methods = match read_utf8(&root.join("crates/core-client/src/client_blocking.rs")) {
        Ok(src) => regex_methods(&src, r"pub\s+fn\s+([a-z0-9_]+)"),
        Err(err) => {
            errors.push(err);
            BTreeSet::new()
        }
    };
    for op in ops {
        let Some(method) = tool_to_method.get(op.tool) else {
            continue;
        };
        if !async_methods.contains(method.as_str()) {
            errors.push(format!(
                "crates/core-client/src/client_async.rs: missing method `{method}` for operation `{}`",
                op.canonical
            ));
        }
        if !blocking_methods.contains(method.as_str()) {
            errors.push(format!(
                "crates/core-client/src/client_blocking.rs: missing method `{method}` for operation `{}`",
                op.canonical
            ));
        }
    }

    // 6. Tool count mentioned in docs/06 must match the catalog length.
    let count_re = Regex::new(r"共\s*(\d+)\s*个工具").expect("valid count regex");
    for caps in count_re.captures_iter(&doc06) {
        let stated: usize = caps[1].parse().unwrap_or(0);
        if stated != ops.len() {
            errors.push(format!(
                "docs/06-mcp-server.md: states `共 {stated} 个工具` but the catalog has {} operations",
                ops.len()
            ));
        }
    }

    let _ = warnings;
}

fn compare_sets(
    label: &str,
    actual: &BTreeSet<String>,
    expected: &BTreeSet<&str>,
    errors: &mut Vec<String>,
) {
    let expected_owned: BTreeSet<String> = expected.iter().map(|s| (*s).to_string()).collect();
    for missing in expected_owned.difference(actual) {
        errors.push(format!("{label}: missing `{missing}`"));
    }
    for extra in actual.difference(&expected_owned) {
        errors.push(format!("{label}: `{extra}` is not in the operation catalog"));
    }
}

fn regex_methods(source: &str, pattern: &str) -> BTreeSet<String> {
    let re = Regex::new(pattern).expect("valid method regex");
    re.captures_iter(source)
        .map(|caps| caps[1].to_string())
        .collect()
}

fn section<'a>(doc: &'a str, marker: &str) -> Vec<&'a str> {
    let mut lines = Vec::new();
    let mut in_section = false;
    for line in doc.lines() {
        let trimmed = line.trim_start();
        if !in_section {
            if trimmed.starts_with(marker) {
                in_section = true;
            }
            continue;
        }
        if trimmed.starts_with("## ") || trimmed.starts_with("### ") || trimmed.starts_with("#### ")
        {
            break;
        }
        lines.push(line);
    }
    lines
}

fn parse_table_cells(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim();
    if trimmed.len() < 2 || !trimmed.starts_with('|') || !trimmed.ends_with('|') {
        return None;
    }
    let inner = &trimmed[1..trimmed.len() - 1];
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if chars.peek() == Some(&'|') {
                current.push('|');
                chars.next();
            } else {
                current.push(ch);
            }
        } else if ch == '|' {
            cells.push(current.trim().to_string());
            current.clear();
        } else {
            current.push(ch);
        }
    }
    cells.push(current.trim().to_string());
    Some(cells)
}

fn strip_backticks(cell: &str) -> Option<String> {
    let trimmed = cell.trim();
    let inner = trimmed.strip_prefix('`')?.strip_suffix('`')?;
    if inner.is_empty() {
        return None;
    }
    Some(inner.to_string())
}

fn parse_cli_tree(source: &str) -> BTreeSet<String> {
    let mut enums: BTreeMap<String, Vec<(String, Option<String>)>> = BTreeMap::new();
    let header_re = Regex::new(r"(?m)^enum\s+([A-Za-z0-9_]+)\s*\{").expect("valid enum regex");
    for caps in header_re.captures_iter(source) {
        let name = caps[1].to_string();
        let body_start = caps.get(0).expect("match").end();
        let Some(rel_end) = source[body_start..].find("\n}") else {
            continue;
        };
        let body = &source[body_start..body_start + rel_end];
        let mut variants: Vec<(String, Option<String>)> = Vec::new();
        let mut current: Option<(String, Option<String>)> = None;
        for line in body.lines() {
            if line.starts_with("    ") && !line.starts_with("        ") {
                let trimmed = line.trim_start();
                if trimmed
                    .chars()
                    .next()
                    .is_some_and(|ch| ch.is_ascii_uppercase())
                {
                    let variant: String = trimmed
                        .chars()
                        .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                        .collect();
                    if !variant.is_empty() {
                        if let Some(prev) = current.take() {
                            variants.push(prev);
                        }
                        current = Some((variant, None));
                    }
                }
            } else if let Some((_, child)) = current.as_mut() {
                if let Some(rest) = line.trim().strip_prefix("command:") {
                    let ty = rest.trim().trim_end_matches(',').trim().to_string();
                    if ty.ends_with("Commands") {
                        *child = Some(ty);
                    }
                }
            }
        }
        if let Some(last) = current.take() {
            variants.push(last);
        }
        enums.insert(name, variants);
    }

    let mut paths = BTreeSet::new();
    let Some(top) = enums.get("Commands") else {
        return paths;
    };
    add_cli_paths("", top, &enums, &mut paths);
    paths
}

fn add_cli_paths(
    prefix: &str,
    variants: &[(String, Option<String>)],
    enums: &BTreeMap<String, Vec<(String, Option<String>)>>,
    out: &mut BTreeSet<String>,
) {
    for (name, child) in variants {
        let kebab = to_kebab(name);
        let path = if prefix.is_empty() {
            kebab
        } else {
            format!("{prefix} {kebab}")
        };
        out.insert(path.clone());
        if let Some(child_ty) = child {
            if let Some(child_variants) = enums.get(child_ty) {
                add_cli_paths(&path, child_variants, enums, out);
            }
        }
    }
}

fn to_kebab(name: &str) -> String {
    let mut out = String::new();
    for (idx, ch) in name.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if idx > 0 {
                out.push('-');
            }
            out.extend(ch.to_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_cells_handle_escaped_pipes() {
        let cells = parse_table_cells("| `a` | b \\| c | `d` |").expect("cells");
        assert_eq!(cells, vec!["`a`", "b | c", "`d`"]);
        assert_eq!(strip_backticks(&cells[0]).as_deref(), Some("a"));
    }

    #[test]
    fn cli_tree_parses_nested_subcommands() {
        let source = r#"
enum Commands {
    /// docs
    Daemon {
        #[command(subcommand)]
        command: DaemonCommands,
    },
    Profile {
        #[command(subcommand)]
        command: ProfileCommands,
    },
    Gui,
}
enum DaemonCommands {
    Status,
    Mcp {
        #[command(subcommand)]
        command: DaemonMcpCommands,
    },
}
enum DaemonMcpCommands {
    Start,
}
enum ProfileCommands {
    List,
    OpenDir { directory: String },
}
"#;
        let tree = parse_cli_tree(source);
        assert!(tree.contains("daemon"), "{tree:?}");
        assert!(tree.contains("daemon status"));
        assert!(tree.contains("daemon mcp"));
        assert!(tree.contains("daemon mcp start"));
        assert!(tree.contains("profile list"));
        assert!(tree.contains("profile open-dir"));
        assert!(tree.contains("gui"));
    }
}
