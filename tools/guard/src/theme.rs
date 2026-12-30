//! Theme token consumption guard (docs/07, OPT-004).
//!
//! Every `TokenKey` / `AnsiColor` / `IconKey` must be consumed by the GUI
//! exactly as the theme API exposes; `MetricsKey` variants that are currently
//! unconsumed are frozen in [`KNOWN_UNUSED_METRICS`] so new dead tokens fail.

use std::collections::BTreeSet;
use std::path::Path;

use rabby_theme::{AnsiColor, IconKey, MetricsKey, TokenKey};

use crate::{collect_files, read_utf8};

/// Metrics keys currently not referenced by `apps/gui` sources (open OPT-004
/// cleanup: dead / duplicate tokens). Do not add new entries here; remove keys
/// from `crates/theme` or consume them in the GUI instead.
pub(crate) const KNOWN_UNUSED_METRICS: &[&str] = &["ChipGap", "TextSmall", "LineHeightSection"];

pub(crate) fn check_unused_tokens(root: &Path, errors: &mut Vec<String>) {
    let src_root = root.join("apps").join("gui").join("src");
    let mut files = Vec::new();
    collect_files(&src_root, "rs", &mut files);
    files.sort();

    let mut combined = String::new();
    for path in &files {
        match read_utf8(path) {
            Ok(text) => {
                combined.push_str(&text);
                combined.push('\n');
            }
            Err(err) => errors.push(err),
        }
    }

    let allowed: BTreeSet<&str> = KNOWN_UNUSED_METRICS.iter().copied().collect();
    let mut check = |enum_name: &str, variants: Vec<String>, allowed: &BTreeSet<&str>| {
        for variant in variants {
            let needle = format!("{enum_name}::{variant}");
            if combined.contains(&needle) {
                continue;
            }
            if allowed.contains(variant.as_str()) {
                continue;
            }
            errors.push(format!(
                "crates/theme: {enum_name}::{variant} is not consumed by apps/gui (remove the token or use it; do not add dead tokens)"
            ));
        }
    };

    check(
        "TokenKey",
        TokenKey::ALL.iter().map(|k| format!("{k:?}")).collect(),
        &BTreeSet::new(),
    );
    check(
        "IconKey",
        IconKey::ALL.iter().map(|k| format!("{k:?}")).collect(),
        &BTreeSet::new(),
    );
    check(
        "AnsiColor",
        AnsiColor::ALL.iter().map(|k| format!("{k:?}")).collect(),
        &BTreeSet::new(),
    );
    check(
        "MetricsKey",
        MetricsKey::ALL.iter().map(|k| format!("{k:?}")).collect(),
        &allowed,
    );
}

#[cfg(test)]
mod tests {
    use super::KNOWN_UNUSED_METRICS;
    use rabby_theme::MetricsKey;

    #[test]
    fn frozen_unused_metrics_are_real_variants() {
        for variant in KNOWN_UNUSED_METRICS {
            assert!(
                MetricsKey::ALL.iter().any(|k| format!("{k:?}") == *variant),
                "unknown frozen metric variant `{variant}`"
            );
        }
    }
}
