//! Three-way manifest sync engine shared by folder and WebDAV backends.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use rabby_profile::{validate_sync_webdav_url, SyncConfig, SyncMode};
use rabby_protocol::SyncConflict;

use crate::folder::{
    delete_local_profile, write_local_profile, FolderBackend, RemoteBackend,
};
use crate::manifest::{
    encode_manifest, is_sync_file_name, parse_manifest, sha256_hex, Manifest, MANIFEST_FILE,
    MAX_SYNC_FILE_BYTES,
};
use crate::secret_scan::ensure_no_plaintext_secrets;
use crate::webdav::WebDavBackend;
use crate::{SyncError, SyncReport};

enum Action {
    None,
    Download(Vec<u8>),
    Upload(Vec<u8>),
    DeleteLocal,
    DeleteRemote,
}

fn read_local_profiles(profiles_dir: &Path) -> Result<BTreeMap<String, Vec<u8>>, SyncError> {
    let entries = fs::read_dir(profiles_dir).map_err(|_| {
        SyncError::new(
            "sync_io_error",
            "user Profile directory is not accessible; open Settings > Config Sync after Core has initialized",
        )
    })?;
    let mut files = BTreeMap::new();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if !is_sync_file_name(name) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() || file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        let metadata = fs::metadata(&path).map_err(|_| {
            SyncError::new(
                "sync_io_error",
                format!("failed to inspect Profile file '{name}'"),
            )
        })?;
        if metadata.len() > MAX_SYNC_FILE_BYTES {
            return Err(SyncError::new(
                "sync_file_invalid",
                format!("Profile file '{name}' exceeds the sync size limit"),
            ));
        }
        let bytes = fs::read(&path).map_err(|_| {
            SyncError::new("sync_io_error", format!("failed to read Profile file '{name}'"))
        })?;
        let text = std::str::from_utf8(&bytes).map_err(|_| {
            SyncError::new(
                "sync_file_invalid",
                format!("Profile file '{name}' is not valid UTF-8 YAML"),
            )
        })?;
        // Local plaintext secrets block sync before touching the remote side.
        ensure_no_plaintext_secrets(name, text)?;
        files.insert(name.to_string(), bytes);
    }
    Ok(files)
}

fn validate_mode_config(config: &SyncConfig) -> Result<(), SyncError> {
    if !config.enabled {
        return Err(SyncError::new(
            "sync_disabled",
            "configuration sync is disabled; enable it in Settings > Config Sync",
        ));
    }
    match config.mode {
        SyncMode::Folder => {
            let Some(folder) = config.folder.as_deref() else {
                return Err(SyncError::invalid_config(
                    "sync.folder is not configured for folder sync mode",
                ));
            };
            if folder.trim().is_empty() {
                return Err(SyncError::invalid_config(
                    "sync.folder is empty; choose a local sync folder",
                ));
            }
        }
        SyncMode::Webdav => {
            let Some(webdav) = config.webdav.as_ref() else {
                return Err(SyncError::invalid_config(
                    "sync.webdav is not configured for WebDAV sync mode",
                ));
            };
            validate_sync_webdav_url(webdav.url.trim()).map_err(|reason| {
                SyncError::invalid_config(format!("sync.webdav.url is invalid: {reason}"))
            })?;
        }
    }
    Ok(())
}

fn build_backend(
    profiles_dir: &Path,
    config: &SyncConfig,
    password: Option<&str>,
) -> Result<Box<dyn RemoteBackend>, SyncError> {
    match config.mode {
        SyncMode::Folder => {
            let folder = config
                .folder
                .as_deref()
                .ok_or_else(|| SyncError::invalid_config("sync.folder is not configured"))?;
            Ok(Box::new(FolderBackend::new(folder, profiles_dir)?))
        }
        SyncMode::Webdav => {
            let webdav = config
                .webdav
                .as_ref()
                .ok_or_else(|| SyncError::invalid_config("sync.webdav is not configured"))?;
            Ok(Box::new(WebDavBackend::new(
                &webdav.url,
                webdav.username.as_deref(),
                webdav.remote_path.as_deref(),
                password,
            )?))
        }
    }
}

fn read_remote_profiles(
    backend: &dyn RemoteBackend,
) -> Result<BTreeMap<String, Vec<u8>>, SyncError> {
    let names: Vec<String> = backend.list_files()?.into_iter().collect();
    let mut files = BTreeMap::new();
    for (name, bytes) in backend.read_many(&names)? {
        let Some(bytes) = bytes else {
            continue;
        };
        if bytes.len() as u64 > MAX_SYNC_FILE_BYTES {
            return Err(SyncError::new(
                "sync_file_invalid",
                format!("remote file '{name}' exceeds the sync size limit"),
            ));
        }
        let text = std::str::from_utf8(&bytes).map_err(|_| {
            SyncError::new(
                "sync_file_invalid",
                format!("remote file '{name}' is not valid UTF-8 YAML"),
            )
        })?;
        // Never download or propagate a remote file containing plaintext
        // secrets; report the pointer without echoing any value.
        ensure_no_plaintext_secrets(&name, text)?;
        files.insert(name, bytes);
    }
    Ok(files)
}

pub(crate) fn run(
    profiles_dir: &Path,
    config: &SyncConfig,
    password: Option<&str>,
) -> Result<SyncReport, SyncError> {
    validate_mode_config(config)?;
    // 1. Read and validate local files before any remote access.
    let local = read_local_profiles(profiles_dir)?;
    // 2. Connect/create remote directory and list/read remote files.
    let mut backend = build_backend(profiles_dir, config, password)?;
    let remote = read_remote_profiles(backend.as_ref())?;
    // 3. Load remote manifest.
    let manifest_bytes = backend.read(MANIFEST_FILE)?;
    let manifest_existed = manifest_bytes.is_some();
    let manifest = match manifest_bytes {
        Some(bytes) => parse_manifest(&bytes)?,
        None => Manifest::default(),
    };
    let original_manifest = manifest.clone();
    let mut next_manifest = manifest.clone();
    let mut report = SyncReport::default();

    let all_names: BTreeSet<&String> = local.keys().chain(remote.keys()).collect();

    // Prune manifest entries for files that no longer exist on either side.
    next_manifest
        .files
        .retain(|name, _| all_names.contains(name));

    for name in all_names {
        let local_bytes = local.get(name).map(|v| v.as_slice());
        let remote_bytes = remote.get(name).map(|v| v.as_slice());
        let local_hash = local_bytes.map(sha256_hex);
        let remote_hash = remote_bytes.map(sha256_hex);
        let base_hash = manifest.files.get(name).cloned();

        let action: Action;
        let mut conflict: Option<SyncConflict> = None;
        match (local_bytes, remote_bytes, base_hash.as_deref()) {
            (Some(l), Some(r), base) => {
                if local_hash == remote_hash {
                    action = Action::None;
                    if next_manifest.files.get(name) != local_hash.as_ref() {
                        next_manifest
                            .files
                            .insert(name.clone(), local_hash.clone().unwrap());
                    }
                } else {
                    match base {
                        Some(base) if local_hash.as_deref() == Some(base) => {
                            action = Action::Download(r.to_vec());
                        }
                        Some(base) if remote_hash.as_deref() == Some(base) => {
                            action = Action::Upload(l.to_vec());
                        }
                        _ => {
                            action = Action::None;
                            conflict = Some(SyncConflict {
                                file: name.clone(),
                                base_hash: base_hash.clone(),
                                local_hash: local_hash.clone().unwrap_or_default(),
                                remote_hash: remote_hash.clone().unwrap_or_default(),
                            });
                        }
                    }
                }
            }
            (Some(_), None, Some(base)) => {
                if local_hash.as_deref() == Some(base) {
                    action = Action::DeleteLocal;
                } else {
                    action = Action::None;
                    conflict = Some(SyncConflict {
                        file: name.clone(),
                        base_hash: base_hash.clone(),
                        local_hash: local_hash.clone().unwrap_or_default(),
                        remote_hash: String::new(),
                    });
                }
            }
            (Some(l), None, None) => {
                action = Action::Upload(l.to_vec());
            }
            (None, Some(_), Some(base)) => {
                if remote_hash.as_deref() == Some(base) {
                    action = Action::DeleteRemote;
                } else {
                    action = Action::None;
                    conflict = Some(SyncConflict {
                        file: name.clone(),
                        base_hash: base_hash.clone(),
                        local_hash: String::new(),
                        remote_hash: remote_hash.clone().unwrap_or_default(),
                    });
                }
            }
            (None, Some(r), None) => {
                action = Action::Download(r.to_vec());
            }
            (None, None, _) => {
                action = Action::None;
            }
        }

        if let Some(conflict) = conflict {
            report.conflicts.push(conflict);
            // Keep the previous base entry so the conflict stays visible
            // until the user resolves it; never change either side.
            continue;
        }

        match action {
            Action::None => {}
            Action::Download(bytes) => {
                write_local_profile(profiles_dir, name, &bytes)?;
                report.downloaded += 1;
                next_manifest
                    .files
                    .insert(name.clone(), remote_hash.clone().unwrap_or_default());
            }
            Action::Upload(bytes) => {
                backend.write(name, &bytes)?;
                report.uploaded += 1;
                next_manifest
                    .files
                    .insert(name.clone(), local_hash.clone().unwrap_or_default());
            }
            Action::DeleteLocal => {
                delete_local_profile(profiles_dir, name)?;
                report.deleted_local += 1;
                next_manifest.files.remove(name);
            }
            Action::DeleteRemote => {
                backend.delete(name)?;
                report.deleted_remote += 1;
                next_manifest.files.remove(name);
            }
        }
    }

    let manifest_changed = next_manifest != original_manifest;
    if manifest_changed || (!manifest_existed && !next_manifest.files.is_empty()) {
        let encoded = encode_manifest(&next_manifest)?;
        backend.write(MANIFEST_FILE, &encoded)?;
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write(path: &Path, text: &str) {
        fs::write(path, text).unwrap();
    }

    fn minimal_profile(id: &str) -> String {
        format!("schema_version: 1\nid: {id}\nkind: terminal\nname: {id}\n")
    }

    #[test]
    fn rejects_disabled_and_missing_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let config = SyncConfig::default();
        let err = run(dir.path(), &config, None).unwrap_err();
        assert_eq!(err.code, "sync_disabled");

        let config = SyncConfig {
            enabled: true,
            mode: SyncMode::Folder,
            folder: Some(dir.path().join("missing").display().to_string()),
            ..SyncConfig::default()
        };
        let profiles = tempfile::tempdir().unwrap();
        let err = run(profiles.path(), &config, None).unwrap_err();
        assert_eq!(err.code, "sync_folder_missing");

        let config = SyncConfig {
            enabled: true,
            mode: SyncMode::Webdav,
            ..SyncConfig::default()
        };
        let err = run(profiles.path(), &config, None).unwrap_err();
        assert_eq!(err.code, "sync_invalid_config");
    }

    #[test]
    fn folder_sync_rejects_same_or_nested_directory() {
        let profiles = tempfile::tempdir().unwrap();
        let config = SyncConfig {
            enabled: true,
            mode: SyncMode::Folder,
            folder: Some(profiles.path().display().to_string()),
            ..SyncConfig::default()
        };
        let err = run(profiles.path(), &config, None).unwrap_err();
        assert_eq!(err.code, "sync_folder_invalid");

        let nested = profiles.path().join("nested");
        fs::create_dir(&nested).unwrap();
        let config = SyncConfig {
            enabled: true,
            mode: SyncMode::Folder,
            folder: Some(nested.display().to_string()),
            ..SyncConfig::default()
        };
        let err = run(profiles.path(), &config, None).unwrap_err();
        assert_eq!(err.code, "sync_folder_invalid");
    }

    #[test]
    fn folder_roundtrip_upload_download_delete_and_conflict() {
        let profiles = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        write(&profiles.path().join("global.yaml"), &minimal_profile("global"));
        let config = SyncConfig {
            enabled: true,
            mode: SyncMode::Folder,
            folder: Some(folder.path().display().to_string()),
            ..SyncConfig::default()
        };
        // First sync uploads local Profiles and writes a manifest.
        let report = run(profiles.path(), &config, None).unwrap();
        assert_eq!(report.uploaded, 1);
        assert_eq!(
            fs::read_to_string(folder.path().join("global.yaml")).unwrap(),
            minimal_profile("global")
        );
        assert!(folder.path().join(MANIFEST_FILE).is_file());

        // Second sync with no changes is a no-op.
        let report = run(profiles.path(), &config, None).unwrap();
        assert_eq!((report.uploaded, report.downloaded), (0, 0));

        // Remote change downloads to local.
        write(&folder.path().join("global.yaml"), &minimal_profile("from-remote"));
        let report = run(profiles.path(), &config, None).unwrap();
        assert_eq!(report.downloaded, 1);
        assert_eq!(
            fs::read_to_string(profiles.path().join("global.yaml")).unwrap(),
            minimal_profile("from-remote")
        );

        // Local change uploads to remote.
        write(&profiles.path().join("work.yaml"), &minimal_profile("work"));
        let report = run(profiles.path(), &config, None).unwrap();
        assert_eq!(report.uploaded, 1);
        assert!(folder.path().join("work.yaml").is_file());

        // Remote-only new file downloads.
        write(&folder.path().join("remote-new.yaml"), &minimal_profile("remote-new"));
        let report = run(profiles.path(), &config, None).unwrap();
        assert_eq!(report.downloaded, 1);
        assert!(profiles.path().join("remote-new.yaml").is_file());

        // Deletion propagates both ways only when the other side is unchanged.
        write(&folder.path().join("global.yaml"), &minimal_profile("from-remote"));
        fs::remove_file(profiles.path().join("work.yaml")).unwrap();
        let report = run(profiles.path(), &config, None).unwrap();
        assert_eq!(report.deleted_remote, 1);
        assert!(!folder.path().join("work.yaml").exists());
        fs::remove_file(folder.path().join("remote-new.yaml")).unwrap();
        let report = run(profiles.path(), &config, None).unwrap();
        assert_eq!(report.deleted_local, 1);
        assert!(!profiles.path().join("remote-new.yaml").exists());

        // Both sides changed differently -> conflict, neither overwritten.
        let local_text = minimal_profile("local-edit");
        let remote_text = minimal_profile("remote-edit");
        write(&profiles.path().join("global.yaml"), &local_text);
        write(&folder.path().join("global.yaml"), &remote_text);
        let report = run(profiles.path(), &config, None).unwrap();
        assert_eq!(report.conflicts.len(), 1);
        assert_eq!(report.conflicts[0].file, "global.yaml");
        assert_eq!(report.uploaded, 0);
        assert_eq!(report.downloaded, 0);
        assert_eq!(
            fs::read_to_string(profiles.path().join("global.yaml")).unwrap(),
            local_text
        );
        assert_eq!(
            fs::read_to_string(folder.path().join("global.yaml")).unwrap(),
            remote_text
        );

        // Re-running keeps reporting the conflict (explicit state).
        let report = run(profiles.path(), &config, None).unwrap();
        assert_eq!(report.conflicts.len(), 1);

        // Resolving by making both sides equal clears the conflict.
        write(&folder.path().join("global.yaml"), &local_text);
        let report = run(profiles.path(), &config, None).unwrap();
        assert!(report.conflicts.is_empty());
        assert_eq!((report.uploaded, report.downloaded), (0, 0));
    }

    #[test]
    fn folder_sync_blocks_plaintext_secrets_on_either_side() {
        let profiles = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let secret_yaml = "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  http:\n    auth:\n      token_secret: plaintext-token-xyz\n";
        write(&profiles.path().join("global.yaml"), secret_yaml);
        let config = SyncConfig {
            enabled: true,
            mode: SyncMode::Folder,
            folder: Some(folder.path().display().to_string()),
            ..SyncConfig::default()
        };
        let err = run(profiles.path(), &config, None).unwrap_err();
        assert_eq!(err.code, "sync_plaintext_secret");
        assert!(!err.message.contains("plaintext-token-xyz"));
        assert!(!folder.path().join("global.yaml").exists());
        assert!(!folder.path().join(MANIFEST_FILE).exists());

        // Remote plaintext secret blocks download too (no local write).
        write(&profiles.path().join("global.yaml"), &minimal_profile("global"));
        write(&folder.path().join("bad.yaml"), secret_yaml);
        let err = run(profiles.path(), &config, None).unwrap_err();
        assert_eq!(err.code, "sync_plaintext_secret");
        assert!(err.message.contains("bad.yaml"));
        assert!(!profiles.path().join("bad.yaml").exists());
        assert!(!folder.path().join(MANIFEST_FILE).exists());
    }

    #[test]
    fn invalid_manifest_is_structured_and_non_destructive() {
        let profiles = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        write(&profiles.path().join("global.yaml"), &minimal_profile("local"));
        write(&folder.path().join("global.yaml"), &minimal_profile("remote"));
        write(&folder.path().join(MANIFEST_FILE), "{ not valid json");
        let config = SyncConfig {
            enabled: true,
            mode: SyncMode::Folder,
            folder: Some(folder.path().display().to_string()),
            ..SyncConfig::default()
        };
        let err = run(profiles.path(), &config, None).unwrap_err();
        assert_eq!(err.code, "sync_manifest_invalid");
        assert_eq!(
            fs::read_to_string(profiles.path().join("global.yaml")).unwrap(),
            minimal_profile("local")
        );
        assert_eq!(
            fs::read_to_string(folder.path().join("global.yaml")).unwrap(),
            minimal_profile("remote")
        );
    }

    #[test]
    fn both_missing_when_one_side_deleted_but_other_modified_is_conflict() {
        let profiles = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        write(&profiles.path().join("global.yaml"), &minimal_profile("global"));
        let config = SyncConfig {
            enabled: true,
            mode: SyncMode::Folder,
            folder: Some(folder.path().display().to_string()),
            ..SyncConfig::default()
        };
        run(profiles.path(), &config, None).unwrap();
        // Remote deleted, local modified -> conflict; local preserved.
        fs::remove_file(folder.path().join("global.yaml")).unwrap();
        write(&profiles.path().join("global.yaml"), &minimal_profile("local-edit"));
        let report = run(profiles.path(), &config, None).unwrap();
        assert_eq!(report.conflicts.len(), 1);
        assert_eq!(
            fs::read_to_string(profiles.path().join("global.yaml")).unwrap(),
            minimal_profile("local-edit")
        );
        assert!(!folder.path().join("global.yaml").exists());
    }
}
