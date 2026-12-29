//! Minimal SemVer parser/comparator for GitHub release tags.
//!
//! Supports optional leading `v`/`V`, 1–3 numeric core fields, pre-release
//! identifiers (`alpha`/`beta`/`rc`/numeric) with the SemVer 2.0 precedence
//! rules and ignores build metadata (`+...`). Numeric identifiers are
//! compared by value (never lexicographically), without overflowing even for
//! arbitrarily long digit strings.

use std::cmp::Ordering;

#[derive(Debug, Clone, PartialEq, Eq)]
enum PreId {
    /// Canonical decimal string without leading zeros (e.g. `0`, `2`, `999...`).
    Numeric(String),
    Alpha(String),
}

impl PreId {
    fn parse(raw: &str) -> Option<Self> {
        if raw.is_empty() {
            return None;
        }
        if !raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return None;
        }
        if raw.bytes().all(|b| b.is_ascii_digit()) {
            let trimmed = raw.trim_start_matches('0');
            let normalized = if trimmed.is_empty() { "0" } else { trimmed };
            Some(Self::Numeric(normalized.to_string()))
        } else {
            Some(Self::Alpha(raw.to_string()))
        }
    }
}

impl Ord for PreId {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Numeric(a), Self::Numeric(b)) => {
                // Canonical decimal strings: longer means larger; same length
                // compares lexicographically by ASCII digits.
                a.len().cmp(&b.len()).then_with(|| a.cmp(b))
            }
            // Numeric identifiers always have lower precedence than
            // alphanumeric identifiers.
            (Self::Numeric(_), Self::Alpha(_)) => Ordering::Less,
            (Self::Alpha(_), Self::Numeric(_)) => Ordering::Greater,
            (Self::Alpha(a), Self::Alpha(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Parsed semantic version. Build metadata is accepted and ignored for
/// precedence (per SemVer 2.0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pre: Vec<PreId>,
}

impl Version {
    /// Parse a release tag (`v0.2.0`, `0.2.0-beta.1`, ...). Returns `None` for
    /// empty or malformed tags so callers can ignore unrelated tags.
    pub fn parse(raw: &str) -> Option<Self> {
        let text = raw.trim();
        let text = text
            .strip_prefix('v')
            .or_else(|| text.strip_prefix('V'))
            .unwrap_or(text);
        if text.is_empty() {
            return None;
        }
        let (without_build, build) = match text.split_once('+') {
            Some((left, right)) => (left, Some(right)),
            None => (text, None),
        };
        if let Some(build) = build {
            if build.is_empty()
                || !build
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
            {
                return None;
            }
        }
        let (core, pre_raw) = match without_build.split_once('-') {
            Some((left, right)) => (left, Some(right)),
            None => (without_build, None),
        };
        let parts: Vec<&str> = core.split('.').collect();
        if parts.is_empty() || parts.len() > 3 {
            return None;
        }
        let mut nums = [0u64; 3];
        for (index, part) in parts.iter().enumerate() {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            nums[index] = part.parse::<u64>().ok()?;
        }
        let pre = match pre_raw {
            Some(raw) => {
                if raw.is_empty() {
                    return None;
                }
                let mut ids = Vec::new();
                for part in raw.split('.') {
                    ids.push(PreId::parse(part)?);
                }
                ids
            }
            None => Vec::new(),
        };
        Some(Self {
            major: nums[0],
            minor: nums[1],
            patch: nums[2],
            pre,
        })
    }

    pub fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }

    /// Canonical version string without a leading `v` (build metadata dropped).
    pub fn normalized(&self) -> String {
        let mut text = format!("{}.{}.{}", self.major, self.minor, self.patch);
        if !self.pre.is_empty() {
            text.push('-');
            let parts: Vec<String> = self
                .pre
                .iter()
                .map(|id| match id {
                    PreId::Numeric(value) | PreId::Alpha(value) => value.clone(),
                })
                .collect();
            text.push_str(&parts.join("."));
        }
        text
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                // A release has higher precedence than any pre-release.
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    for (a, b) in self.pre.iter().zip(other.pre.iter()) {
                        let ord = a.cmp(b);
                        if ord != Ordering::Equal {
                            return ord;
                        }
                    }
                    // All shared identifiers equal: the longer list has higher
                    // precedence.
                    self.pre.len().cmp(&other.pre.len())
                }
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Compare two raw version strings. Returns `None` when either is invalid.
pub fn compare_raw(candidate: &str, current: &str) -> Option<Ordering> {
    Some(Version::parse(candidate)?.cmp(&Version::parse(current)?))
}

/// Whether `candidate` should be offered as an update for `current`:
/// - candidate must be strictly newer;
/// - stable (non-prerelease) installs only receive stable releases, while a
///   pre-release install may upgrade to a newer pre-release or to the final
///   stable release.
pub fn is_offerable(candidate: &Version, current: &Version) -> bool {
    if candidate <= current {
        return false;
    }
    if !current.is_prerelease() && candidate.is_prerelease() {
        return false;
    }
    true
}

/// Convenience wrapper over [`is_offerable`] using raw strings.
pub fn is_newer_version(candidate: &str, current: &str) -> bool {
    match (Version::parse(candidate), Version::parse(current)) {
        (Some(candidate), Some(current)) => is_offerable(&candidate, &current),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &str) -> Version {
        Version::parse(raw).unwrap_or_else(|| panic!("failed to parse {raw}"))
    }

    #[test]
    fn accepts_v_prefix_and_ignores_build_metadata() {
        assert_eq!(parse("v0.2.0"), parse("0.2.0"));
        assert_eq!(parse("V1.2.3"), parse("1.2.3"));
        assert_eq!(parse("1.2.3+build.5"), parse("1.2.3"));
        assert_eq!(parse("v1.2").normalized(), "1.2.0");
        assert_eq!(parse("v1").normalized(), "1.0.0");
        assert_eq!(parse("v1.2.3-beta.1+build.9").normalized(), "1.2.3-beta.1");
    }

    #[test]
    fn rejects_malformed_versions() {
        for raw in [
            "", "v", "abc", "1.2.3.4", "1..2", ".1", "1.2.", "1.x.0", "v1.2.3-", "v1.2.3+",
            "1.2.3-+build", "1.2.3-beta..1", "1.2.3-beta_1",
        ] {
            assert!(Version::parse(raw).is_none(), "{raw} should be invalid");
        }
        // Numeric core overflow is rejected instead of wrapping.
        assert!(Version::parse("18446744073709551616.0.0").is_none());
    }

    #[test]
    fn compares_numeric_fields_not_lexicographically() {
        assert!(parse("0.10.0") > parse("0.9.0"));
        assert!(parse("0.1.10") > parse("0.1.9"));
        assert!(parse("10.0.0") > parse("9.99.99"));
        assert!(parse("0.0.100") > parse("0.0.99"));
        assert_eq!(parse("1.2.3"), parse("v1.2.3"));
    }

    #[test]
    fn pre_release_ordering_follows_semver() {
        let ordered = [
            "0.1.0-alpha",
            "0.1.0-alpha.1",
            "0.1.0-alpha.2",
            "0.1.0-alpha.10",
            "0.1.0-alpha.beta",
            "0.1.0-beta",
            "0.1.0-beta.1",
            "0.1.0-beta.2",
            "0.1.0-beta.10",
            "0.1.0-rc.1",
            "0.1.0-rc.2",
            "0.1.0",
        ];
        for pair in ordered.windows(2) {
            assert!(
                parse(pair[0]) < parse(pair[1]),
                "{} should be < {}",
                pair[0],
                pair[1]
            );
            assert!(parse(pair[1]) > parse(pair[0]));
        }
    }

    #[test]
    fn numeric_pre_release_identifiers_do_not_overflow() {
        let huge_a = format!("1.0.0-alpha.{}", "9".repeat(80));
        let huge_b = format!("1.0.0-alpha.1{}", "0".repeat(80));
        assert!(parse(&huge_a) < parse(&huge_b));
        assert!(parse("1.0.0-alpha.0002") == parse("1.0.0-alpha.2"));
        assert!(parse("1.0.0-alpha.2") < parse("1.0.0-alpha.10"));
    }

    #[test]
    fn offerable_policy_only_offers_newer_versions() {
        let current_stable = parse("0.1.0");
        assert!(is_newer_version("v0.2.0", "0.1.0"));
        assert!(is_newer_version("0.1.1", "0.1.0"));
        assert!(!is_newer_version("0.1.0", "0.1.0"));
        assert!(!is_newer_version("0.0.9", "0.1.0"));
        // A stable install is not offered a newer pre-release.
        assert!(!is_offerable(&parse("0.2.0-beta.1"), &current_stable));
        // A pre-release install upgrades to its final release and to newer
        // pre-releases.
        let current_pre = parse("0.1.0-beta.1");
        assert!(is_offerable(&parse("0.1.0"), &current_pre));
        assert!(is_offerable(&parse("0.1.0-rc.1"), &current_pre));
        assert!(!is_offerable(&parse("0.1.0-alpha.1"), &current_pre));
        assert!(!is_offerable(&parse("0.1.0-beta.1"), &current_pre));
        // Invalid current/candidate never offers updates.
        assert!(!is_newer_version("not-a-version", "0.1.0"));
        assert!(!is_newer_version("0.2.0", "not-a-version"));
        assert_eq!(compare_raw("v0.2.0", "0.1.0"), Some(Ordering::Greater));
    }
}
