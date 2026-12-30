//! Remote manifest: last-synced content hashes for three-way comparison.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::SyncError;

pub const MANIFEST_FILE: &str = ".rabby-sync-manifest.json";
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;
/// Maximum accepted Profile file size (mirrors `profile-store` limit).
pub const MAX_SYNC_FILE_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub schema_version: u32,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
}

impl Default for Manifest {
    fn default() -> Self {
        Self {
            schema_version: MANIFEST_SCHEMA_VERSION,
            files: BTreeMap::new(),
        }
    }
}

/// Whether `name` is a syncable user Profile filename: a direct child YAML
/// file with no path separators/traversal and not the manifest itself.
pub fn is_sync_file_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 255 || name == MANIFEST_FILE || name.starts_with('.') {
        return false;
    }
    if name.contains(['/', '\\', '\0']) || name.contains("..") {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".yaml") || lower.ends_with(".yml")
}

const HEX_CHARS: &[u8; 16] = b"0123456789abcdef";

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = vec![0u8; digest.len() * 2];
    for (i, &byte) in digest.iter().enumerate() {
        out[i * 2] = HEX_CHARS[(byte >> 4) as usize];
        out[i * 2 + 1] = HEX_CHARS[(byte & 0x0f) as usize];
    }
    // HEX_CHARS contains only ASCII hex digits, so `out` is valid UTF-8.
    String::from_utf8(out).unwrap_or_default()
}

pub(crate) fn parse_manifest(bytes: &[u8]) -> Result<Manifest, SyncError> {
    let manifest: Manifest = serde_json::from_slice(bytes).map_err(|_| {
        SyncError::new(
            "sync_manifest_invalid",
            format!("remote sync manifest '{MANIFEST_FILE}' is invalid JSON; refusing to sync"),
        )
    })?;
    if manifest.schema_version != MANIFEST_SCHEMA_VERSION {
        return Err(SyncError::new(
            "sync_manifest_invalid",
            format!(
                "remote sync manifest schema_version {} is unsupported (expected {MANIFEST_SCHEMA_VERSION})",
                manifest.schema_version
            ),
        ));
    }
    for (name, hash) in &manifest.files {
        if !is_sync_file_name(name) {
            return Err(SyncError::new(
                "sync_manifest_invalid",
                format!("remote sync manifest contains an invalid file entry '{name}'"),
            ));
        }
        if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(SyncError::new(
                "sync_manifest_invalid",
                format!("remote sync manifest contains an invalid content hash for '{name}'"),
            ));
        }
    }
    Ok(manifest)
}

pub(crate) fn encode_manifest(manifest: &Manifest) -> Result<Vec<u8>, SyncError> {
    let mut text = serde_json::to_string_pretty(manifest).map_err(|_| {
        SyncError::new("sync_manifest_invalid", "failed to encode sync manifest")
    })?;
    text.push('\n');
    Ok(text.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_hex_matches_reference_encoding() {
        for bytes in [b"".as_slice(), b"abc", b"\x00\x0f\x10\xff", &[0xab; 64]] {
            let digest = Sha256::digest(bytes);
            let reference: String = digest.iter().map(|b| format!("{b:02x}")).collect();
            assert_eq!(sha256_hex(bytes), reference);
        }
    }
}
