//! Sync folder backend: validates the user-selected directory and performs
//! atomic local file writes.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{SyncError, MANIFEST_FILE, MAX_SYNC_FILE_BYTES};

pub(crate) trait RemoteBackend {
    fn list_files(&self) -> Result<BTreeSet<String>, SyncError>;
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, SyncError>;
    /// Batch read, returning `(name, bytes)` in input order. Backends with
    /// per-file network RTT override this with bounded concurrency.
    fn read_many(&self, names: &[String]) -> Result<Vec<(String, Option<Vec<u8>>)>, SyncError> {
        names
            .iter()
            .map(|name| self.read(name).map(|bytes| (name.clone(), bytes)))
            .collect()
    }
    fn write(&mut self, name: &str, bytes: &[u8]) -> Result<(), SyncError>;
    fn delete(&mut self, name: &str) -> Result<(), SyncError>;
}

fn expand_tilde(raw: &str) -> PathBuf {
    if raw == "~" {
        if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
            return PathBuf::from(home);
        }
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(raw)
}

pub(crate) struct FolderBackend {
    root: PathBuf,
}

impl FolderBackend {
    pub fn new(folder: &str, profiles_dir: &Path) -> Result<Self, SyncError> {
        let raw = folder.trim();
        if raw.is_empty() {
            return Err(SyncError::invalid_config(
                "sync.folder is empty; choose a local sync folder",
            ));
        }
        let root = expand_tilde(raw);
        let meta = fs::metadata(&root).map_err(|_| {
            SyncError::new(
                "sync_folder_missing",
                format!("sync folder '{}' does not exist or is not accessible", root.display()),
            )
        })?;
        if !meta.is_dir() {
            return Err(SyncError::new(
                "sync_folder_missing",
                format!("sync folder '{}' is not a directory", root.display()),
            ));
        }
        let root_canon = fs::canonicalize(&root).map_err(|_| {
            SyncError::new(
                "sync_folder_missing",
                format!("sync folder '{}' cannot be resolved", root.display()),
            )
        })?;
        if let Ok(profiles_canon) = fs::canonicalize(profiles_dir) {
            if root_canon == profiles_canon
                || root_canon.starts_with(&profiles_canon)
                || profiles_canon.starts_with(&root_canon)
            {
                return Err(SyncError::new(
                    "sync_folder_invalid",
                    "sync folder must be a separate directory from the user Profile directory (not the same, nested or parent)",
                ));
            }
        }
        Ok(Self { root: root_canon })
    }

    fn path_for(&self, name: &str) -> Result<PathBuf, SyncError> {
        if name == MANIFEST_FILE || crate::is_sync_file_name(name) {
            return Ok(self.root.join(name));
        }
        Err(SyncError::new(
            "sync_file_invalid",
            format!("invalid sync file name '{name}'"),
        ))
    }
}

impl RemoteBackend for FolderBackend {
    fn list_files(&self) -> Result<BTreeSet<String>, SyncError> {
        let entries = fs::read_dir(&self.root).map_err(|_| {
            SyncError::new(
                "sync_folder_missing",
                "sync folder is no longer readable; check that it exists",
            )
        })?;
        let mut names = BTreeSet::new();
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            if !crate::is_sync_file_name(name) {
                continue;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_file() && !file_type.is_symlink() {
                names.insert(name.to_string());
            }
        }
        Ok(names)
    }

    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, SyncError> {
        let path = self.path_for(name)?;
        match fs::read(&path) {
            Ok(bytes) => {
                let limit = if name == MANIFEST_FILE { 256 * 1024 } else { MAX_SYNC_FILE_BYTES };
                if bytes.len() as u64 > limit {
                    return Err(SyncError::new(
                        "sync_file_invalid",
                        format!("file '{name}' exceeds the sync size limit"),
                    ));
                }
                Ok(Some(bytes))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(SyncError::new(
                "sync_io_error",
                format!("failed to read sync file '{name}'"),
            )),
        }
    }

    fn write(&mut self, name: &str, bytes: &[u8]) -> Result<(), SyncError> {
        let path = self.path_for(name)?;
        atomic_write(&path, bytes).map_err(|_| {
            SyncError::new(
                "sync_io_error",
                format!("failed to write sync file '{name}'"),
            )
        })
    }

    fn delete(&mut self, name: &str) -> Result<(), SyncError> {
        let path = self.path_for(name)?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(SyncError::new(
                "sync_io_error",
                format!("failed to delete sync file '{name}'"),
            )),
        }
    }
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Write a file atomically: temporary sibling file + rename (replace on Windows
/// via `MoveFileEx` semantics of `std::fs::rename`).
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "missing parent dir"))?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("profile.yaml");
    let temp = parent.join(format!(
        ".rabby-sync-tmp-{}-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed),
        file_name
    ));
    let mut file = fs::File::create(&temp)?;
    if let Err(e) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        let _ = fs::remove_file(&temp);
        return Err(e);
    }
    drop(file);
    if let Err(e) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(e);
    }
    Ok(())
}

/// Atomically publish one downloaded Profile to the user Profile directory.
pub(crate) fn write_local_profile(profiles_dir: &Path, name: &str, bytes: &[u8]) -> Result<(), SyncError> {
    if !crate::is_sync_file_name(name) {
        return Err(SyncError::new(
            "sync_file_invalid",
            format!("refusing to write invalid Profile file name '{name}'"),
        ));
    }
    let path = profiles_dir.join(name);
    if !profiles_dir.is_dir() {
        return Err(SyncError::new(
            "sync_io_error",
            "user Profile directory is not accessible",
        ));
    }
    atomic_write(&path, bytes).map_err(|_| {
        SyncError::new(
            "sync_io_error",
            format!("failed to write downloaded Profile '{name}'"),
        )
    })
}

/// Remove one local Profile when the remote deleted it.
pub(crate) fn delete_local_profile(profiles_dir: &Path, name: &str) -> Result<(), SyncError> {
    if !crate::is_sync_file_name(name) {
        return Err(SyncError::new(
            "sync_file_invalid",
            format!("refusing to delete invalid Profile file name '{name}'"),
        ));
    }
    match fs::remove_file(profiles_dir.join(name)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(SyncError::new(
            "sync_io_error",
            format!("failed to delete local Profile '{name}'"),
        )),
    }
}
