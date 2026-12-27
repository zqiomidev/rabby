//! `extends` inheritance: cycle detection, topological order and controlled deep merge.
//!
//! Rules (docs/03 §13, docs/04 §5):
//! - Scalars: later wins.
//! - Maps: recursive deep merge.
//! - Lists: replaced wholesale, except `quick_commands` and `mcp.servers` which merge by `id`.
//! - `connection` is a discriminated union and must be replaced as a whole.
//! - Cycles error out; chain depth is capped at 16.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Map, Value};

use crate::model::{from_value, Profile};

pub const MAX_INHERIT_DEPTH: usize = 16;

#[derive(Debug, Clone)]
pub struct ProfileNode {
    pub id: String,
    pub file: String,
    pub value: Value,
}

#[derive(Debug, Clone)]
pub struct ResolvedProfile {
    pub profile: Profile,
    pub value: Value,
    /// JSON Pointer -> origin file of the winning value.
    ///
    /// Keys cover the root (`""`) and every container / scalar of the merged
    /// document, so a diagnostic pointer can always be attributed to the file
    /// that defines it (longest-prefix lookup via [`Self::origin_of`]).
    pub sources: BTreeMap<String, String>,
    /// Ordered inheritance chain, from outermost base to the profile itself.
    pub chain: Vec<String>,
}

impl ResolvedProfile {
    /// Origin file that defines `pointer` (exact match or nearest ancestor,
    /// falling back to the root profile file).
    pub fn origin_of(&self, pointer: &str) -> Option<&str> {
        let mut candidate = pointer;
        loop {
            if let Some(file) = self.sources.get(candidate) {
                return Some(file.as_str());
            }
            match candidate.rfind('/') {
                Some(idx) => candidate = &candidate[..idx],
                None => break,
            }
        }
        self.sources.get("").map(String::as_str).or_else(|| {
            // Fallback: the profile itself (last node in the chain) via any
            // pointer, preferring a file listed for `/id`.
            self.sources.get("/id").map(String::as_str)
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum InheritError {
    #[error("cyclic extends detected: {}", .0.join(" -> "))]
    Cycle(Vec<String>),
    #[error("extends target '{0}' not found")]
    Missing(String),
    #[error("extends depth {0} exceeds maximum {MAX_INHERIT_DEPTH}")]
    TooDeep(usize),
    #[error("invalid merged Profile: {0}")]
    Model(#[from] serde_json::Error),
}

/// Resolve `id` against a set of known raw Profile documents.
pub fn resolve(
    id: &str,
    nodes: &HashMap<String, ProfileNode>,
) -> Result<ResolvedProfile, InheritError> {
    let mut stack = Vec::new();
    let chain = topo_order(id, nodes, &mut stack)?;
    if chain.len() > MAX_INHERIT_DEPTH {
        return Err(InheritError::TooDeep(chain.len()));
    }

    let mut merged = Value::Object(Map::new());
    let mut chain_values: Vec<(Value, String)> = Vec::new();
    for node_id in &chain {
        let node = nodes.get(node_id).ok_or_else(|| InheritError::Missing(node_id.clone()))?;
        let mut scratch = BTreeMap::new();
        merge_into(
            &mut merged,
            &node.value,
            "",
            &node.file,
            &mut scratch,
        );
        chain_values.push((node.value.clone(), node.file.clone()));
    }
    // Recompute field origins against the final merged document so by-id
    // merged arrays (`quick_commands`, `mcp.servers`) and multi-level
    // inheritance map every resulting pointer to the file that actually won.
    let mut sources = BTreeMap::new();
    let refs: Vec<(&Value, &str)> = chain_values
        .iter()
        .map(|(v, f)| (v, f.as_str()))
        .collect();
    compute_sources(&refs, "", &mut sources);
    let profile = from_value(merged.clone())?;
    Ok(ResolvedProfile {
        profile,
        value: merged,
        sources,
        chain,
    })
}

fn topo_order(
    id: &str,
    nodes: &HashMap<String, ProfileNode>,
    stack: &mut Vec<String>,
) -> Result<Vec<String>, InheritError> {
    if stack.iter().any(|x| x == id) {
        let mut cycle = stack.clone();
        cycle.push(id.to_string());
        return Err(InheritError::Cycle(cycle));
    }
    let node = nodes.get(id).ok_or_else(|| InheritError::Missing(id.to_string()))?;
    if stack.len() >= MAX_INHERIT_DEPTH {
        return Err(InheritError::TooDeep(stack.len() + 1));
    }
    stack.push(id.to_string());
    let mut out = Vec::new();
    if let Some(extends) = node.value.get("extends").and_then(Value::as_array) {
        for parent in extends {
            if let Some(parent_id) = parent.as_str() {
                out.extend(topo_order(parent_id, nodes, stack)?);
            }
        }
    }
    stack.pop();
    out.push(id.to_string());
    Ok(out)
}

/// Deep-merge `overlay` into `base`, tracking the winning source file per pointer.
pub fn merge_into(
    base: &mut Value,
    overlay: &Value,
    pointer: &str,
    source_file: &str,
    sources: &mut BTreeMap<String, String>,
) {
    match (&mut *base, overlay) {
        (Value::Object(base_map), Value::Object(overlay_map)) => {
            for (key, value) in overlay_map {
                let child_ptr = format!("{pointer}/{key}");
                match key.as_str() {
                    "quick_commands" => {
                        if let (Some(b), Some(o)) = (base_map.get_mut(key), Some(value)) {
                            merge_by_id(b, o, &child_ptr, source_file, sources);
                            continue;
                        }
                    }
                    "mcp" => {
                        if let (Some(Value::Object(b)), Some(o)) =
                            (base_map.get_mut(key), value.as_object())
                        {
                            if let Some(servers) = o.get("servers") {
                                let servers_ptr = format!("{child_ptr}/servers");
                                match b.get_mut("servers") {
                                    Some(b_servers) => merge_by_id(
                                        b_servers,
                                        servers,
                                        &servers_ptr,
                                        source_file,
                                        sources,
                                    ),
                                    None => {
                                        stamp_sources(servers, &servers_ptr, source_file, sources);
                                        b.insert("servers".into(), servers.clone());
                                    }
                                }
                            }
                            for (k, v) in o {
                                if k != "servers" {
                                    let ptr = format!("{child_ptr}/{k}");
                                    stamp_sources(v, &ptr, source_file, sources);
                                    b.insert(k.clone(), v.clone());
                                }
                            }
                            continue;
                        }
                    }
                    // `connection` is a discriminated union: replace as a whole.
                    "connection" => {
                        stamp_sources(value, &child_ptr, source_file, sources);
                        base_map.insert(key.clone(), value.clone());
                        continue;
                    }
                    _ => {}
                }
                if let Some(existing) = base_map.get_mut(key) {
                    if existing.is_object() && value.is_object() {
                        merge_into(existing, value, &child_ptr, source_file, sources);
                        continue;
                    }
                }
                stamp_sources(value, &child_ptr, source_file, sources);
                base_map.insert(key.clone(), value.clone());
            }
        }
        _ => {
            stamp_sources(overlay, pointer, source_file, sources);
            *base = overlay.clone();
        }
    }
}

/// Record the source file for every concrete pointer in `value`.
fn stamp_sources(
    value: &Value,
    pointer: &str,
    source_file: &str,
    sources: &mut BTreeMap<String, String>,
) {
    sources.insert(pointer.to_string(), source_file.into());
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                stamp_sources(v, &format!("{pointer}/{k}"), source_file, sources);
            }
        }
        Value::Array(items) => {
            for (i, v) in items.iter().enumerate() {
                stamp_sources(v, &format!("{pointer}/{i}"), source_file, sources);
            }
        }
        _ => {}
    }
}

fn merge_by_id(
    base: &mut Value,
    overlay: &Value,
    pointer: &str,
    source_file: &str,
    sources: &mut BTreeMap<String, String>,
) {
    let (Some(base_arr), Some(overlay_arr)) = (base.as_array_mut(), overlay.as_array()) else {
        stamp_sources(overlay, pointer, source_file, sources);
        *base = overlay.clone();
        return;
    };
    for (i, item) in overlay_arr.iter().enumerate() {
        let item_ptr = format!("{pointer}/{i}");
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            stamp_sources(item, &item_ptr, source_file, sources);
            base_arr.push(item.clone());
            continue;
        };
        if let Some(existing) = base_arr
            .iter_mut()
            .find(|x| x.get("id").and_then(Value::as_str) == Some(id))
        {
            merge_into(existing, item, &item_ptr, source_file, sources);
        } else {
            stamp_sources(item, &item_ptr, source_file, sources);
            base_arr.push(item.clone());
        }
    }
}

/// Recompute accurate `pointer -> origin file` attribution for the merged
/// document produced by a chain of Profile values (outermost base first).
///
/// Follows the merge rules exactly: objects deep-merge, `connection` is
/// replaced as a whole, lists are replaced except `quick_commands` and
/// `mcp.servers` which merge by `id`. Every container and leaf pointer is
/// recorded so diagnostics can be attributed to the defining file.
pub fn compute_sources(
    chain: &[(&Value, &str)],
    pointer: &str,
    out: &mut BTreeMap<String, String>,
) {
    if chain.is_empty() {
        return;
    }
    let (last, last_file) = chain[chain.len() - 1];
    if last.is_object() {
        // Deep merge only applies between objects; anything before the last
        // non-object value was replaced wholesale.
        let start = chain
            .iter()
            .rposition(|(v, _)| !v.is_object() && !v.is_null())
            .map(|i| i + 1)
            .unwrap_or(0);
        let effective = &chain[start..];
        let effective_file = effective[effective.len() - 1].1;
        out.insert(pointer.to_string(), effective_file.to_string());
        let mut keys: Vec<&String> = Vec::new();
        for (value, _) in effective {
            if let Some(map) = value.as_object() {
                for key in map.keys() {
                    if !keys.iter().any(|k| *k == key) {
                        keys.push(key);
                    }
                }
            }
        }
        for key in keys {
            let child_ptr = if pointer.is_empty() {
                format!("/{key}")
            } else {
                format!("{pointer}/{key}")
            };
            let child_values: Vec<(&Value, &str)> = effective
                .iter()
                .filter_map(|(value, file)| {
                    value.as_object().and_then(|m| m.get(key)).map(|cv| (cv, *file))
                })
                .collect();
            if child_values.is_empty() {
                continue;
            }
            if key == "connection" {
                let (lv, lf) = child_values[child_values.len() - 1];
                stamp_sources(lv, &child_ptr, lf, out);
            } else if key == "quick_commands" || (key == "servers" && pointer == "/mcp") {
                compute_merge_by_id_sources(&child_values, &child_ptr, out);
            } else {
                compute_sources(&child_values, &child_ptr, out);
            }
        }
        return;
    }
    stamp_sources(last, pointer, last_file, out);
}

fn compute_merge_by_id_sources(
    chain: &[(&Value, &str)],
    pointer: &str,
    out: &mut BTreeMap<String, String>,
) {
    // Each final array item: optional `id` plus every contributing value in
    // chain order (later contributions override earlier ones).
    let mut items: Vec<(Option<String>, Vec<(&Value, &str)>)> = Vec::new();
    let mut last_file = "";
    for (value, file) in chain {
        last_file = file;
        let Some(arr) = value.as_array() else {
            // A non-array value replaces the whole list.
            items.clear();
            out.insert(pointer.to_string(), (*file).to_string());
            stamp_sources(value, pointer, file, out);
            continue;
        };
        for item in arr {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                if let Some((_, contribs)) = items
                    .iter_mut()
                    .find(|(existing, _)| existing.as_deref() == Some(id))
                {
                    contribs.push((item, *file));
                } else {
                    items.push((Some(id.to_string()), vec![(item, *file)]));
                }
            } else {
                items.push((None, vec![(item, *file)]));
            }
        }
    }
    if !last_file.is_empty() {
        out.insert(pointer.to_string(), last_file.to_string());
    }
    for (index, (_, contribs)) in items.iter().enumerate() {
        let item_ptr = format!("{pointer}/{index}");
        compute_sources(contribs, &item_ptr, out);
    }
}

/// Detect cycles across an entire registry without requiring full resolution.
pub fn detect_cycles(nodes: &HashMap<String, ProfileNode>) -> Vec<Vec<String>> {
    let mut cycles = Vec::new();
    let mut visited = HashSet::new();
    for id in nodes.keys() {
        let mut stack = Vec::new();
        dfs_cycles(id, nodes, &mut stack, &mut visited, &mut cycles);
    }
    cycles
}

fn dfs_cycles(
    id: &str,
    nodes: &HashMap<String, ProfileNode>,
    stack: &mut Vec<String>,
    visited: &mut HashSet<String>,
    cycles: &mut Vec<Vec<String>>,
) {
    if stack.iter().any(|x| x == id) {
        let mut cycle = stack.clone();
        cycle.push(id.to_string());
        if !cycles.contains(&cycle) {
            cycles.push(cycle);
        }
        return;
    }
    if !visited.insert(id.to_string()) {
        return;
    }
    let Some(node) = nodes.get(id) else { return };
    stack.push(id.to_string());
    if let Some(extends) = node.value.get("extends").and_then(Value::as_array) {
        for parent in extends.iter().filter_map(Value::as_str) {
            dfs_cycles(parent, nodes, stack, visited, cycles);
        }
    }
    stack.pop();
}

/// Deep-merge `overlay` over `base` for profile default settings: maps merge
/// recursively, scalars/arrays are replaced by the overlay (the concrete
/// Profile always wins over defaults).
fn merge_default_value(base: &mut Value, overlay: &Value) {
    match (&mut *base, overlay) {
        (Value::Object(base_map), Value::Object(overlay_map)) => {
            for (key, value) in overlay_map {
                match base_map.get_mut(key) {
                    Some(existing) if existing.is_object() && value.is_object() => {
                        merge_default_value(existing, value);
                    }
                    _ => {
                        base_map.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        _ => *base = overlay.clone(),
    }
}

/// Apply global and group default settings (`kind: global` `profiles.defaults`
/// and `profiles.groups.<id>.defaults`) to a resolved raw Profile value.
///
/// The concrete Profile always wins; defaults only fill missing fields. Group
/// defaults override global defaults, and child groups override parent groups.
/// Returns `true` when `value` changed.
pub fn apply_profile_defaults(
    value: &mut Value,
    cfg: &crate::model::GlobalProfilesConfig,
    kind: &str,
) -> bool {
    let Some(profile_obj) = value.as_object() else {
        return false;
    };
    if kind == "global" || kind == "theme" || kind == "mcp" {
        return false;
    }
    let mut base = Value::Object(Map::new());
    if let Some(defaults) = cfg.defaults.get(kind) {
        merge_default_value(&mut base, defaults);
    }
    if let Some(group_id) = profile_obj.get("group").and_then(Value::as_str) {
        // Collect ancestor chain (outermost parent first) with a small cycle guard.
        let mut chain: Vec<String> = Vec::new();
        let mut seen = HashSet::new();
        let mut current = Some(group_id.to_string());
        while let Some(id) = current {
            if !seen.insert(id.clone()) || chain.len() >= 16 {
                break;
            }
            chain.push(id.clone());
            current = cfg
                .groups
                .get(&id)
                .and_then(|g| g.parent.clone())
                .filter(|p| !p.trim().is_empty());
        }
        chain.reverse();
        for id in chain {
            if let Some(group) = cfg.groups.get(&id) {
                if let Some(defaults) = group.defaults.get(kind) {
                    merge_default_value(&mut base, defaults);
                }
            }
        }
    }
    if !base.as_object().is_some_and(|m| !m.is_empty()) {
        return false;
    }
    merge_default_value(&mut base, value);
    if &base == value {
        return false;
    }
    *value = base;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{GlobalProfilesConfig, ProfileGroupConfig};
    use serde_json::json;

    fn theme_node(file: &str, text: &str) -> ProfileNode {
        let parsed = crate::parse::parse(text, crate::Format::Yaml, file).unwrap();
        ProfileNode {
            id: parsed.value["id"].as_str().unwrap().to_string(),
            file: file.to_string(),
            value: parsed.value,
        }
    }

    #[test]
    fn theme_extends_deep_merges_icons_and_metrics() {
        let base = r##"
schema_version: 1
id: base-theme
kind: theme
name: Base
icons:
  shell.ssh: "#111111"
  shell.cmd: "#222222"
metrics:
  icon.size.nav: 24
  icon.size.inline: 16
  radius.lg: 10
"##;
        let child = r##"
schema_version: 1
id: child-theme
kind: theme
name: Child
extends: [base-theme]
icons:
  shell.ssh: "#AAAAAA"
metrics:
  radius.lg: 14
  overlay.dim_alpha: 0.5
"##;
        let nodes = HashMap::from([
            ("base-theme".to_string(), theme_node("base.yaml", base)),
            ("child-theme".to_string(), theme_node("child.yaml", child)),
        ]);
        let resolved = resolve("child-theme", &nodes).unwrap();
        let profile = &resolved.profile;
        assert_eq!(profile.icons.get("shell.ssh").map(String::as_str), Some("#AAAAAA"));
        assert_eq!(profile.icons.get("shell.cmd").map(String::as_str), Some("#222222"));
        assert_eq!(profile.metrics.get("icon.size.nav"), Some(&24.0));
        assert_eq!(profile.metrics.get("icon.size.inline"), Some(&16.0));
        assert_eq!(profile.metrics.get("radius.lg"), Some(&14.0));
        assert_eq!(profile.metrics.get("overlay.dim_alpha"), Some(&0.5));
        assert_eq!(resolved.sources.get("/icons/shell.ssh").map(String::as_str), Some("child.yaml"));
        assert_eq!(resolved.sources.get("/icons/shell.cmd").map(String::as_str), Some("base.yaml"));
        assert_eq!(resolved.sources.get("/metrics/radius.lg").map(String::as_str), Some("child.yaml"));
        assert_eq!(resolved.sources.get("/metrics/icon.size.nav").map(String::as_str), Some("base.yaml"));
    }

    #[test]
    fn defaults_merge_global_then_group_ancestors_then_profile() {
        let mut cfg = GlobalProfilesConfig::default();
        cfg.defaults.insert(
            "ssh".into(),
            json!({
                "disable_dynamic_title": true,
                "connection": { "username": "global", "port": 2222 }
            }),
        );
        cfg.groups.insert(
            "parent".into(),
            ProfileGroupConfig {
                name: "Parent".into(),
                parent: None,
                icon: None,
                color: None,
                defaults: [(
                    "ssh".into(),
                    json!({ "connection": { "username": "parent", "port": 2200 } }),
                )]
                .into_iter()
                .collect(),
            },
        );
        cfg.groups.insert(
            "child".into(),
            ProfileGroupConfig {
                name: "Child".into(),
                parent: Some("parent".into()),
                icon: None,
                color: None,
                defaults: [(
                    "ssh".into(),
                    json!({ "connection": { "username": "child" } }),
                )]
                .into_iter()
                .collect(),
            },
        );
        let mut profile = json!({
            "group": "child",
            "connection": { "type": "ssh", "host": "concrete.example" }
        });
        assert!(apply_profile_defaults(&mut profile, &cfg, "ssh"));
        assert_eq!(profile["disable_dynamic_title"], json!(true));
        assert_eq!(profile["connection"]["host"], json!("concrete.example"));
        assert_eq!(profile["connection"]["port"], json!(2200));
        assert_eq!(profile["connection"]["username"], json!("child"));

        // Profiles outside a group still receive global defaults only, and
        // non-terminal kinds are left untouched.
        let mut plain = json!({ "connection": { "type": "ssh", "host": "h" } });
        assert!(apply_profile_defaults(&mut plain, &cfg, "ssh"));
        assert_eq!(plain["connection"]["username"], json!("global"));
        assert_eq!(plain["connection"]["port"], json!(2222));

        let mut global = json!({ "foo": "bar" });
        assert!(!apply_profile_defaults(&mut global, &cfg, "global"));
    }
}
