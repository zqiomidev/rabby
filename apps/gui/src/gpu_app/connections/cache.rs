//! Cached parse of `global.yaml` for the connections/settings pages (PERF-10).
//!
//! Rendering the configs tab and several overlays previously re-parsed the
//! whole `global.yaml` YAML document up to three times per frame (for
//! `GlobalProfilesUi`, `profiles.groups` and `defaults`). A single content-keyed
//! cache serves all of them and invalidates automatically on any edit or Core
//! reload because the exact desired/document YAML string is the cache key.

use std::collections::BTreeMap;

use serde_yaml::Value as YamlValue;

use crate::profile_parse::{parse_global_profiles_ui_from_value, GlobalProfilesUi};

use super::editor::{yaml_str, UiGroupDef};

#[derive(Debug, Default)]
pub(in crate::gpu_app) struct GlobalYamlCache {
    content: String,
    value: YamlValue,
    profiles_ui: GlobalProfilesUi,
    groups: BTreeMap<String, UiGroupDef>,
}

impl GlobalYamlCache {
    /// Return `(parsed YAML, GlobalProfilesUi, groups)` for `content`,
    /// re-parsing only when the exact YAML string changed.
    pub(in crate::gpu_app) fn resolve(
        &mut self,
        content: &str,
    ) -> (&YamlValue, &GlobalProfilesUi, &BTreeMap<String, UiGroupDef>) {
        if self.content != content {
            self.content = content.to_string();
            self.value = serde_yaml::from_str::<YamlValue>(content).unwrap_or(YamlValue::Null);
            self.profiles_ui = parse_global_profiles_ui_from_value(&self.value);
            self.groups = parse_groups(&self.value);
        }
        (&self.value, &self.profiles_ui, &self.groups)
    }
}

fn parse_groups(value: &YamlValue) -> BTreeMap<String, UiGroupDef> {
    let Some(groups) = value
        .get("profiles")
        .and_then(|p| p.get("groups"))
        .and_then(YamlValue::as_mapping)
    else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for (key, group) in groups {
        let Some(id) = key.as_str() else { continue };
        let name = yaml_str(group, "name").unwrap_or("").to_string();
        if name.trim().is_empty() {
            continue;
        }
        out.insert(
            id.to_string(),
            UiGroupDef {
                id: id.to_string(),
                name,
                parent: yaml_str(group, "parent").unwrap_or("").to_string(),
                icon: yaml_str(group, "icon")
                    .unwrap_or("far fa-folder")
                    .to_string(),
                color: yaml_str(group, "color").unwrap_or("").to_string(),
            },
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const YAML: &str = r#"
profiles:
  blacklist: ["secret"]
  show_builtin: false
  groups:
    work:
      name: Work
      icon: "fas fa-briefcase"
    sub:
      name: Sub
      parent: work
"#;

    #[test]
    fn resolve_caches_by_content_and_invalidates_on_edit() {
        let mut cache = GlobalYamlCache::default();
        let (value, ui, groups) = cache.resolve(YAML);
        assert_eq!(ui.blacklist, vec!["secret".to_string()]);
        assert!(!ui.show_builtin);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups["sub"].parent, "work");
        assert_eq!(value.get("profiles").is_some(), true);

        let edited = YAML.replace("Work", "Office");
        let (_, _, groups) = cache.resolve(&edited);
        assert_eq!(groups["work"].name, "Office");

        let (_, _, groups) = cache.resolve("profiles: {}");
        assert!(groups.is_empty());
    }
}
