//! Per-user daemon lock and endpoint discovery (docs/02 §5.1, docs/09 §4).
//!
//! The daemon holds an exclusive OS file lock for its whole lifetime in the
//! per-user runtime directory (`<data-root>/runtime/daemon.lock`), so at most
//! one daemon can run per user/data root regardless of `--socket`. After the
//! IPC endpoint is bound it atomically publishes `daemon.json` with the
//! endpoint name, PID, protocol version and start time (no secrets).
//!
//! Clients resolve an endpoint in this order:
//! 1. explicit `--socket` / `RABBY_SOCKET` (test/development override);
//! 2. the published discovery endpoint (after a live handshake probe);
//! 3. the default per-user socket.
//!
//! Test-only isolation: setting `RABBY_TEST_ISOLATED=1` suffixes the lock and
//! discovery files with the sanitized socket name, allowing several isolated
//! daemons inside one data root for e2e/parallel tests. Production behavior
//! (default) never reads this variable and is strictly one daemon per user.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use fs2::FileExt;
use serde::{Deserialize, Serialize};

/// Hidden test-only isolation switch (see module docs). Not part of the
/// documented user-facing environment; e2e scripts set it explicitly.
pub const TEST_ISOLATED_ENV: &str = "RABBY_TEST_ISOLATED";
/// Lock file base name inside the runtime directory.
pub const LOCK_FILE_NAME: &str = "daemon.lock";
/// Discovery file name inside the runtime directory.
pub const DISCOVERY_FILE_NAME: &str = "daemon.json";

/// Published endpoint information for the running daemon (never contains
/// secrets). Written atomically after the IPC endpoint is bound.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonEndpoint {
    /// Socket / named-pipe name the daemon is listening on.
    pub socket: String,
    /// Daemon process id (diagnostics and stale-file ownership checks).
    pub pid: u32,
    /// IPC protocol version spoken by this daemon.
    pub protocol_version: u32,
    /// Daemon build version.
    pub version: String,
    /// Unix epoch milliseconds when the daemon started.
    pub started_at_ms: u64,
}

impl DaemonEndpoint {
    pub fn new(socket: impl Into<String>, pid: u32, protocol_version: u32) -> Self {
        let started_at_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
            .unwrap_or(0);
        Self {
            socket: socket.into(),
            pid,
            protocol_version,
            version: env!("CARGO_PKG_VERSION").to_string(),
            started_at_ms,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LockError {
    #[error("another rabby daemon is already running (lock: {})", path.display())]
    AlreadyRunning { path: PathBuf },
    #[error("failed to open daemon lock file {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// Exclusive daemon lock guard. The lock is released when the file handle is
/// dropped or the process exits (including crashes).
#[derive(Debug)]
pub struct DaemonLock {
    _file: File,
    path: PathBuf,
}

impl DaemonLock {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

fn env_truthy(name: &str) -> bool {
    std::env::var(name)
        .map(|value| {
            let value = value.trim().to_ascii_lowercase();
            matches!(value.as_str(), "1" | "true" | "yes" | "on")
        })
        .unwrap_or(false)
}

fn sanitize_socket_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(96));
    for ch in raw.chars().take(96) {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "default".to_string()
    } else {
        out
    }
}

/// File stem for the current instance. Production always uses `daemon`;
/// `RABBY_TEST_ISOLATED=1` keys by socket name (test-only).
pub fn instance_key(isolated: bool, socket_hint: Option<&str>) -> String {
    if isolated {
        format!(
            "daemon-{}",
            sanitize_socket_name(socket_hint.unwrap_or("default"))
        )
    } else {
        "daemon".to_string()
    }
}

fn isolated() -> bool {
    env_truthy(TEST_ISOLATED_ENV)
}

/// Lock file path for the current process environment.
pub fn daemon_lock_path(socket_hint: Option<&str>) -> PathBuf {
    let dir = rabby_paths::runtime_dir();
    path_in(&dir, &instance_key(isolated(), socket_hint), "lock")
}

/// Discovery file path for the current process environment.
pub fn daemon_discovery_path(socket_hint: Option<&str>) -> PathBuf {
    let dir = rabby_paths::runtime_dir();
    path_in(&dir, &instance_key(isolated(), socket_hint), "json")
}

fn path_in(dir: &Path, key: &str, extension: &str) -> PathBuf {
    dir.join(format!("{key}.{extension}"))
}

/// Acquire the exclusive daemon lock for this user/data root.
pub fn acquire_daemon_lock(socket_hint: Option<&str>) -> Result<DaemonLock, LockError> {
    let path = daemon_lock_path(socket_hint);
    acquire_daemon_lock_at(&path)
}

/// Acquire an exclusive lock at an explicit path (shared by the daemon and
/// tests; the parent directory is created when missing).
pub fn acquire_daemon_lock_at(path: &Path) -> Result<DaemonLock, LockError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|source| LockError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path)
        .map_err(|source| LockError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    match file.try_lock_exclusive() {
        Ok(()) => {
            // Record the owning PID for diagnostics (best effort).
            let _ = file.set_len(0);
            let _ = writeln!(file, "{}", std::process::id());
            let _ = file.flush();
            Ok(DaemonLock {
                _file: file,
                path: path.to_path_buf(),
            })
        }
        Err(_) => Err(LockError::AlreadyRunning {
            path: path.to_path_buf(),
        }),
    }
}

/// Read the published endpoint for this runtime scope. Missing, unreadable or
/// malformed files are treated as "no discovery" (clients fall back).
pub fn read_discovery(socket_hint: Option<&str>) -> Option<DaemonEndpoint> {
    let path = daemon_discovery_path(socket_hint);
    let text = fs::read_to_string(&path).ok()?;
    let endpoint: DaemonEndpoint = serde_json::from_str(&text).ok()?;
    if endpoint.socket.trim().is_empty() || endpoint.pid == 0 {
        return None;
    }
    Some(endpoint)
}

/// Publish the discovery file atomically (temp file + rename; Windows replaces
/// the destination when needed).
pub fn write_discovery(
    endpoint: &DaemonEndpoint,
    socket_hint: Option<&str>,
) -> io::Result<PathBuf> {
    let path = daemon_discovery_path(socket_hint);
    write_discovery_at(&path, endpoint)?;
    Ok(path)
}

/// Write a discovery file at an explicit path (shared by the daemon/tests).
pub fn write_discovery_at(path: &Path, endpoint: &DaemonEndpoint) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let payload = serde_json::to_vec_pretty(endpoint)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let tmp = path.with_file_name(format!(
        ".{}.tmp-{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("daemon.json"),
        std::process::id()
    ));
    fs::write(&tmp, &payload)?;
    let result = match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(_) if cfg!(windows) && path.exists() => {
            // Windows rename does not replace an existing destination. The
            // daemon holds the exclusive lock, so no concurrent writer exists.
            let _ = fs::remove_file(path);
            fs::rename(&tmp, path)
        }
        Err(e) => Err(e),
    };
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Remove the discovery file when it matches `pid` (graceful shutdown and
/// stale-file cleanup). Silently ignores missing files.
pub fn remove_discovery_if_pid(socket_hint: Option<&str>, pid: u32) -> bool {
    let path = daemon_discovery_path(socket_hint);
    remove_discovery_at_if_pid(&path, pid)
}

/// Remove an explicit discovery file only when it belongs to `pid` (or when it
/// is unreadable/stale). Returns true when a file was removed.
pub fn remove_discovery_at_if_pid(path: &Path, pid: u32) -> bool {
    match fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<DaemonEndpoint>(&text).ok())
    {
        Some(existing) if existing.pid != pid => false,
        _ => fs::remove_file(path).is_ok(),
    }
}

/// Remove a discovery file unconditionally (daemon startup after acquiring
/// the exclusive lock: whatever was there is stale).
pub fn remove_discovery(socket_hint: Option<&str>) -> bool {
    fs::remove_file(daemon_discovery_path(socket_hint)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rabby-ipc-discovery-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn instance_key_is_fixed_in_production_and_isolated_in_tests() {
        assert_eq!(instance_key(false, Some("custom-sock")), "daemon");
        assert_eq!(instance_key(false, None), "daemon");
        let isolated = instance_key(true, Some("custom/sock"));
        assert!(isolated.starts_with("daemon-custom_sock"), "{isolated}");
        assert_eq!(instance_key(true, None), "daemon-default");
        // Production lock/discovery names are identical regardless of socket.
        assert_eq!(
            path_in(Path::new("/run/rabby"), &instance_key(false, Some("a")), "lock"),
            PathBuf::from("/run/rabby/daemon.lock")
        );
        assert_eq!(
            path_in(Path::new("/run/rabby"), &instance_key(false, Some("b")), "json"),
            PathBuf::from("/run/rabby/daemon.json")
        );
    }

    #[test]
    fn exclusive_lock_rejects_a_second_daemon_until_released() {
        let dir = temp_dir("lock");
        let path = dir.join("daemon.lock");
        let first = acquire_daemon_lock_at(&path).expect("first lock");
        match acquire_daemon_lock_at(&path) {
            Err(LockError::AlreadyRunning { path: reported }) => assert_eq!(reported, path),
            other => panic!("second lock must be rejected, got {other:?}"),
        }
        drop(first);
        let second = acquire_daemon_lock_at(&path).expect("lock released after drop");
        drop(second);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn discovery_roundtrip_is_atomic_and_stale_ware_is_removed_by_pid() {
        let dir = temp_dir("discovery");
        let path = dir.join("daemon.json");
        let endpoint = DaemonEndpoint {
            socket: "rabby-test".into(),
            pid: 4242,
            protocol_version: 1,
            version: "0.1.0".into(),
            started_at_ms: 123,
        };
        write_discovery_at(&path, &endpoint).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let parsed: DaemonEndpoint = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed, endpoint);
        // Overwrite replaces the old file cleanly and leaves no temp files.
        let updated = DaemonEndpoint { pid: 5151, ..endpoint.clone() };
        write_discovery_at(&path, &updated).unwrap();
        let parsed: DaemonEndpoint = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(parsed, updated);
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with('.'))
            .collect();
        assert!(leftovers.is_empty(), "temp files left behind: {leftovers:?}");
        // Another PID never removes a live discovery file.
        assert!(!remove_discovery_at_if_pid(&path, 4242));
        assert!(path.exists());
        // The owner removes it on graceful shutdown.
        assert!(remove_discovery_at_if_pid(&path, 5151));
        assert!(!path.exists());
        // Stale/unreadable files are removed by cleanup.
        fs::write(&path, b"{not json").unwrap();
        assert!(remove_discovery_at_if_pid(&path, 1));
        assert!(!path.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn discovery_parsing_rejects_missing_socket_or_pid() {
        assert!(serde_json::from_str::<DaemonEndpoint>(r#"{"socket":"","pid":1,"protocol_version":1,"version":"v","started_at_ms":0}"#).is_ok());
        // Validation happens in read_discovery; missing required fields fail parse.
        assert!(serde_json::from_str::<DaemonEndpoint>(r#"{"socket":"s"}"#).is_err());
    }
}
