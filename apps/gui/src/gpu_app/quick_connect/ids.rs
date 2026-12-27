//! Safe, readable, unique profile id generation.

use std::collections::HashSet;

/// Lowercase ASCII slug used in profile ids.
pub fn slug(raw: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !out.is_empty() && !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "conn".to_string()
    } else {
        out
    }
}

pub(super) fn truncate_id(raw: &str) -> String {
    let max = 100usize;
    if raw.len() <= max {
        return raw.to_string();
    }
    let mut out = raw[..max].to_string();
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "profile".to_string()
    } else {
        out
    }
}

/// First free id: `base`, `base-2`, `base-3`, ...
pub fn unique_profile_id(base: &str, existing: &HashSet<String>) -> String {
    next_suffixed_id(base, existing, 1)
}

/// Free id starting at `start_suffix` (1 => base, 2 => base-2, ...).
pub fn next_suffixed_id(base: &str, existing: &HashSet<String>, start_suffix: u32) -> String {
    let base = truncate_id(base);
    for suffix in start_suffix.max(1)..10_000 {
        let candidate = if suffix == 1 {
            base.clone()
        } else {
            format!("{base}-{suffix}")
        };
        if !existing.contains(&candidate) {
            return candidate;
        }
    }
    format!("{base}-{}", start_suffix.max(1) + 10_000)
}
