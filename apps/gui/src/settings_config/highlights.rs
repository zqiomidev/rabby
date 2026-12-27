//! Highlight YAML block serialization helpers (`logging.highlights*`).

/// Serialize a string -> bool override map as a YAML block (empty object when empty).
pub fn render_bool_map_yaml(map: &std::collections::BTreeMap<String, bool>) -> String {
    if map.is_empty() {
        "{}".to_string()
    } else {
        serde_yaml::to_string(map).unwrap_or_else(|_| "{}".to_string())
    }
}

/// Serialize `logging.highlights` (default group rules) as a YAML block.
pub fn render_highlight_rules_yaml(rules: &[dotterm_logging::HighlightRule]) -> String {
    serde_yaml::to_string(rules).unwrap_or_else(|_| "[]".to_string())
}

/// Serialize `logging.highlight_groups` as a YAML block.
pub fn render_highlight_groups_yaml(
    groups: &std::collections::BTreeMap<String, dotterm_logging::HighlightGroupConfig>,
) -> String {
    if groups.is_empty() {
        return "{}".to_string();
    }
    serde_yaml::to_string(groups).unwrap_or_else(|_| "{}".to_string())
}
