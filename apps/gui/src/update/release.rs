//! GitHub Release payload parsing, asset selection and `SHA256SUMS.txt`
//! verification helpers (`docs/09-naming-and-packaging.md` §5).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::semver::{is_offerable, Version};

/// One downloadable release asset from the GitHub Releases API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    #[serde(rename = "browser_download_url", alias = "url")]
    pub url: String,
    #[serde(default)]
    pub size: u64,
}

/// Update metadata for the newest offerable release, cached in the state file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateInfo {
    /// Canonical version without a leading `v` (e.g. `0.2.0-beta.1`).
    pub version: String,
    /// Original release tag (e.g. `v0.2.0-beta.1`).
    pub tag: String,
    pub html_url: String,
    #[serde(default)]
    pub installer: Option<ReleaseAsset>,
    #[serde(default)]
    pub portable: Option<ReleaseAsset>,
    #[serde(default)]
    pub checksums: Option<ReleaseAsset>,
}

/// Package form to install.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArtifactKind {
    /// `Rabby-<ver>-windows-x64-setup.exe` (NSIS per-user installer).
    Installer,
    /// `Rabby-<ver>-windows-x64-portable.zip` (portable layout replacement).
    PortableZip,
}

impl ArtifactKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Installer => "installer",
            Self::PortableZip => "portable",
        }
    }
}

/// Fully resolved download target (asset + checksum file + validated metadata).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadTarget {
    pub kind: ArtifactKind,
    pub asset: ReleaseAsset,
    pub checksum_asset: ReleaseAsset,
    pub file_name: String,
}

/// Why a release cannot be installed for the current installation type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetError {
    MissingAsset,
    MissingChecksums,
    InvalidAssetName,
    InvalidUrl,
}

impl TargetError {
    pub fn message_code(self) -> &'static str {
        match self {
            Self::MissingAsset | Self::MissingChecksums => "settings.about.asset_unavailable",
            Self::InvalidAssetName | Self::InvalidUrl => "settings.about.update_failed",
        }
    }
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

const SETUP_SUFFIX: &str = "-windows-x64-setup.exe";
const PORTABLE_SUFFIX: &str = "-windows-x64-portable.zip";
const CHECKSUM_FILE: &str = "SHA256SUMS.txt";

/// Parse the GitHub `/releases` response and return the best offerable update.
///
/// Draft releases are ignored, malformed tags are skipped, stable installs
/// never receive pre-releases, and older/equal releases are not offered.
pub fn parse_releases(
    body: &str,
    current_version: &str,
    repo_slug: &str,
) -> Result<Option<UpdateInfo>, String> {
    let current = Version::parse(current_version)
        .ok_or_else(|| format!("invalid current version: {current_version}"))?;
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|err| format!("invalid release JSON: {err}"))?;
    let releases: Vec<GitHubRelease> = match value {
        serde_json::Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(
                    serde_json::from_value(item)
                        .map_err(|err| format!("invalid release entry: {err}"))?,
                );
            }
            out
        }
        serde_json::Value::Object(_) => vec![serde_json::from_value(value)
            .map_err(|err| format!("invalid release object: {err}"))?],
        _ => return Err("unexpected release JSON payload".to_string()),
    };

    let mut best: Option<(Version, UpdateInfo)> = None;
    for release in releases {
        if release.draft {
            continue;
        }
        let Some(version) = Version::parse(&release.tag_name) else {
            continue;
        };
        if !is_offerable(&version, &current) {
            continue;
        }
        // The `prerelease` flag is informational; version ordering already
        // distinguishes pre-release tags.
        let _ = release.prerelease;
        let (installer, portable, checksums) = select_assets(&release.assets, &release.tag_name);
        let normalized_tag = strip_tag_prefix(&release.tag_name);
        let info = UpdateInfo {
            version: version.normalized(),
            tag: release.tag_name.clone(),
            html_url: release.html_url.unwrap_or_else(|| {
                format!(
                    "https://github.com/{repo_slug}/releases/tag/{}",
                    normalized_tag
                )
            }),
            installer,
            portable,
            checksums,
        };
        let replace = match &best {
            Some((best_version, _)) => version > *best_version,
            None => true,
        };
        if replace {
            best = Some((version, info));
        }
    }
    Ok(best.map(|(_, info)| info))
}

fn strip_tag_prefix(tag: &str) -> &str {
    tag.trim()
        .strip_prefix('v')
        .or_else(|| tag.trim().strip_prefix('V'))
        .unwrap_or_else(|| tag.trim())
}

fn asset_matches(asset: &ReleaseAsset, expected: &str, suffix: &str) -> bool {
    asset.name.eq_ignore_ascii_case(expected)
        || (asset.name.len() > "rabby-".len()
            && asset.name.len() >= suffix.len()
            && asset
                .name
                .get(.."rabby-".len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("Rabby-"))
            && asset
                .name
                .get(asset.name.len() - suffix.len()..)
                .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix)))
}

/// Select installer, portable zip and checksum assets from a release list,
/// preferring the exact expected artifact name first and falling back to the
/// documented suffix/prefix conventions.
pub fn select_assets(
    assets: &[ReleaseAsset],
    tag: &str,
) -> (Option<ReleaseAsset>, Option<ReleaseAsset>, Option<ReleaseAsset>) {
    let version = strip_tag_prefix(tag);
    let expected_installer = format!("Rabby-{version}-windows-x64-setup.exe");
    let expected_portable = format!("Rabby-{version}-windows-x64-portable.zip");
    let pick = |expected: &str, suffix: &str| -> Option<ReleaseAsset> {
        assets
            .iter()
            .find(|asset| asset.name.eq_ignore_ascii_case(expected))
            .or_else(|| {
                assets
                    .iter()
                    .find(|asset| asset_matches(asset, expected, suffix))
            })
            .cloned()
    };
    let installer = pick(&expected_installer, SETUP_SUFFIX);
    let portable = pick(&expected_portable, PORTABLE_SUFFIX);
    let checksums = assets
        .iter()
        .find(|asset| asset.name.eq_ignore_ascii_case(CHECKSUM_FILE))
        .cloned();
    (installer, portable, checksums)
}

/// Resolve the download target for the current installation type.
///
/// Portable installations prefer the portable ZIP; installed builds prefer the
/// NSIS setup exe. A missing matching asset or checksum list is an error so the
/// UI never offers an unverifiable install.
pub fn select_download_target(
    info: &UpdateInfo,
    portable_layout: bool,
) -> Result<DownloadTarget, TargetError> {
    let (kind, asset) = if portable_layout {
        (ArtifactKind::PortableZip, info.portable.as_ref())
    } else {
        (ArtifactKind::Installer, info.installer.as_ref())
    };
    let asset = asset.cloned().ok_or(TargetError::MissingAsset)?;
    let checksum_asset = info.checksums.clone().ok_or(TargetError::MissingChecksums)?;
    let file_name = safe_asset_file_name(&asset.name).ok_or(TargetError::InvalidAssetName)?;
    validate_release_url(&asset.url).map_err(|_| TargetError::InvalidUrl)?;
    validate_release_url(&checksum_asset.url).map_err(|_| TargetError::InvalidUrl)?;
    let checksum_name = safe_asset_file_name(&checksum_asset.name).ok_or(TargetError::InvalidAssetName)?;
    if !checksum_name.eq_ignore_ascii_case(CHECKSUM_FILE) {
        return Err(TargetError::InvalidAssetName);
    }
    Ok(DownloadTarget {
        kind,
        asset,
        checksum_asset,
        file_name,
    })
}

/// Only https://github.com release URLs are accepted (no custom mirrors or
/// insecure plain-HTTP downloads).
pub fn validate_release_url(url: &str) -> Result<(), ()> {
    if !url.starts_with("https://github.com/") {
        return Err(());
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(());
    }
    Ok(())
}

/// Accept only a simple file name (no path separators or traversal).
pub fn safe_asset_file_name(name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 200 {
        return None;
    }
    if trimmed == "." || trimmed == ".." || trimmed.contains('/') || trimmed.contains('\\') {
        return None;
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return None;
    }
    Some(trimmed.to_string())
}

/// Parse a `sha256sum`-style checksum list (`<64 hex>  <filename>` per line).
/// Keys are lower-cased file names; malformed lines are ignored.
pub fn parse_sha256sums(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((hash, rest)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let name = rest.trim().trim_start_matches('*').trim();
        if name.is_empty() {
            continue;
        }
        out.insert(name.to_lowercase(), hash.to_ascii_lowercase());
    }
    out
}

/// Look up the expected SHA-256 for `file_name` in a checksum list.
pub fn expected_sha256(checksums: &BTreeMap<String, String>, file_name: &str) -> Option<String> {
    checksums
        .get(&file_name.to_lowercase())
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(name: &str) -> ReleaseAsset {
        ReleaseAsset {
            name: name.to_string(),
            url: format!("https://github.com/example/rabby/releases/download/v0.2.0/{name}"),
            size: 1234,
        }
    }

    fn release_json(tag: &str, draft: bool, assets: &[&str]) -> serde_json::Value {
        serde_json::json!({
            "tag_name": tag,
            "html_url": format!("https://github.com/example/rabby/releases/tag/{tag}"),
            "draft": draft,
            "prerelease": tag.contains("beta") || tag.contains("rc") || tag.contains("alpha"),
            "assets": assets.iter().map(|name| serde_json::json!({
                "name": name,
                "browser_download_url": format!("https://github.com/example/rabby/releases/download/{tag}/{name}"),
                "size": 100
            })).collect::<Vec<_>>()
        })
    }

    #[test]
    fn selects_newest_offerable_release_and_skips_drafts_and_old_tags() {
        let body = serde_json::to_string(&vec![
            release_json("v0.1.0", false, &[]),
            release_json("v0.2.0", false, &["Rabby-0.2.0-windows-x64-setup.exe"]),
            release_json("v0.3.0", true, &["Rabby-0.3.0-windows-x64-setup.exe"]),
            release_json("not-a-version", false, &[]),
        ])
        .unwrap();
        let info = parse_releases(&body, "0.1.0", "example/rabby")
            .unwrap()
            .expect("update available");
        assert_eq!(info.version, "0.2.0");
        assert_eq!(info.tag, "v0.2.0");
        assert_eq!(info.html_url, "https://github.com/example/rabby/releases/tag/v0.2.0");
        assert!(info.installer.is_some());
    }

    #[test]
    fn stable_install_skips_newer_prerelease_and_prerelease_install_accepts_stable() {
        let body = serde_json::to_string(&vec![
            release_json("v0.3.0-beta.1", false, &[]),
            release_json("v0.2.0", false, &[]),
        ])
        .unwrap();
        let stable = parse_releases(&body, "0.1.0", "example/rabby").unwrap().unwrap();
        assert_eq!(stable.version, "0.2.0");

        // Only a pre-release available for a pre-release install can upgrade.
        let pre_only = serde_json::to_string(&vec![
            release_json("v0.2.0-rc.1", false, &[]),
            release_json("v0.2.0-beta.2", false, &[]),
        ])
        .unwrap();
        let pre = parse_releases(&pre_only, "0.2.0-beta.1", "example/rabby")
            .unwrap()
            .unwrap();
        assert_eq!(pre.version, "0.2.0-rc.1");

        // The final release supersedes an installed pre-release.
        let final_release = serde_json::to_string(&vec![release_json("v0.2.0", false, &[])]).unwrap();
        let fin = parse_releases(&final_release, "0.2.0-beta.1", "example/rabby")
            .unwrap()
            .unwrap();
        assert_eq!(fin.version, "0.2.0");
    }

    #[test]
    fn returns_none_when_no_release_is_newer() {
        let body = serde_json::to_string(&vec![
            release_json("v0.1.0", false, &[]),
            release_json("v0.0.9", false, &[]),
        ])
        .unwrap();
        assert!(parse_releases(&body, "0.1.0", "example/rabby").unwrap().is_none());
        // Single object responses are accepted too.
        let single = serde_json::to_string(&release_json("v0.2.0", false, &[])).unwrap();
        assert!(parse_releases(&single, "0.1.0", "example/rabby").unwrap().is_some());
    }

    #[test]
    fn rejects_invalid_json_and_current_version() {
        assert!(parse_releases("not json", "0.1.0", "example/rabby").is_err());
        assert!(parse_releases("[]", "not-semver", "example/rabby").is_err());
        assert!(parse_releases("42", "0.1.0", "example/rabby").is_err());
    }

    #[test]
    fn asset_selection_prefers_exact_name_and_falls_back_to_suffix() {
        let assets = vec![
            asset("SHA256SUMS.txt"),
            asset("Rabby-0.2.0-windows-x64-portable.zip"),
            asset("Rabby-0.2.0-windows-x64-setup.exe"),
        ];
        let (installer, portable, checksums) = select_assets(&assets, "v0.2.0");
        assert_eq!(installer.unwrap().name, "Rabby-0.2.0-windows-x64-setup.exe");
        assert_eq!(portable.unwrap().name, "Rabby-0.2.0-windows-x64-portable.zip");
        assert_eq!(checksums.unwrap().name, "SHA256SUMS.txt");

        // Version encoded in the tag may differ in prefix/case; suffix match still works.
        let odd = vec![
            asset("SHA256SUMS.txt"),
            asset("Rabby-0.2.0-rc.1-windows-x64-setup.exe"),
            asset("Rabby-0.2.0-rc.1-windows-x64-portable.zip"),
        ];
        let (installer, portable, _) = select_assets(&odd, "v0.2.0-rc.1");
        assert_eq!(
            installer.unwrap().name,
            "Rabby-0.2.0-rc.1-windows-x64-setup.exe"
        );
        assert_eq!(
            portable.unwrap().name,
            "Rabby-0.2.0-rc.1-windows-x64-portable.zip"
        );
    }

    fn sample_info() -> UpdateInfo {
        let assets = vec![
            asset("SHA256SUMS.txt"),
            asset("Rabby-0.2.0-windows-x64-portable.zip"),
            asset("Rabby-0.2.0-windows-x64-setup.exe"),
        ];
        let (installer, portable, checksums) = select_assets(&assets, "v0.2.0");
        UpdateInfo {
            version: "0.2.0".into(),
            tag: "v0.2.0".into(),
            html_url: "https://github.com/example/rabby/releases/tag/v0.2.0".into(),
            installer,
            portable,
            checksums,
        }
    }

    #[test]
    fn download_target_picks_installer_or_portable_and_requires_checksums() {
        let info = sample_info();
        let installer = select_download_target(&info, false).unwrap();
        assert_eq!(installer.kind, ArtifactKind::Installer);
        assert_eq!(installer.file_name, "Rabby-0.2.0-windows-x64-setup.exe");
        let portable = select_download_target(&info, true).unwrap();
        assert_eq!(portable.kind, ArtifactKind::PortableZip);
        assert_eq!(portable.file_name, "Rabby-0.2.0-windows-x64-portable.zip");

        let mut missing_checksums = info.clone();
        missing_checksums.checksums = None;
        assert_eq!(
            select_download_target(&missing_checksums, false).unwrap_err(),
            TargetError::MissingChecksums
        );
        let mut missing_portable = info.clone();
        missing_portable.portable = None;
        assert_eq!(
            select_download_target(&missing_portable, true).unwrap_err(),
            TargetError::MissingAsset
        );
        // Installer absent also fails for installed layouts.
        let mut missing_installer = info.clone();
        missing_installer.installer = None;
        assert_eq!(
            select_download_target(&missing_installer, false).unwrap_err(),
            TargetError::MissingAsset
        );
    }

    #[test]
    fn download_target_rejects_unsafe_names_and_non_github_urls() {
        assert!(safe_asset_file_name("../evil.exe").is_none());
        assert!(safe_asset_file_name("sub/dir.exe").is_none());
        assert!(safe_asset_file_name("normal-file.exe").is_some());
        assert!(validate_release_url("http://github.com/a/b").is_err());
        assert!(validate_release_url("https://evil.example/a/b").is_err());
        assert!(validate_release_url("https://github.com/a/b\n").is_err());
        assert!(validate_release_url("https://github.com/a/b").is_ok());

        let mut info = sample_info();
        info.installer.as_mut().unwrap().name = "../Rabby.exe".into();
        assert_eq!(
            select_download_target(&info, false).unwrap_err(),
            TargetError::InvalidAssetName
        );
        let mut info = sample_info();
        info.installer.as_mut().unwrap().url = "http://github.com/a/b".into();
        assert_eq!(
            select_download_target(&info, false).unwrap_err(),
            TargetError::InvalidUrl
        );
        let mut info = sample_info();
        info.checksums.as_mut().unwrap().name = "OTHER.txt".into();
        assert_eq!(
            select_download_target(&info, false).unwrap_err(),
            TargetError::InvalidAssetName
        );
    }

    #[test]
    fn parses_sha256sums_and_looks_up_case_insensitively() {
        let hash_a = "a".repeat(64);
        let hash_b = "B".repeat(64);
        let text = format!(
            "# comment\n{hash_a}  Rabby-0.2.0-windows-x64-setup.exe\n{hash_b} *Rabby-0.2.0-windows-x64-portable.zip\nbad line\n{}  short.exe\n",
            "z".repeat(63)
        );
        let parsed = parse_sha256sums(&text);
        assert_eq!(parsed.len(), 2);
        assert_eq!(
            expected_sha256(&parsed, "rabby-0.2.0-windows-x64-setup.exe").as_deref(),
            Some(hash_a.as_str())
        );
        assert_eq!(
            expected_sha256(&parsed, "RABBY-0.2.0-WINDOWS-X64-PORTABLE.ZIP").as_deref(),
            Some(hash_b.to_lowercase().as_str())
        );
        assert_eq!(expected_sha256(&parsed, "missing.exe"), None);
    }
}
