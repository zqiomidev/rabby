//! Pure helpers for Core SFTP: stable error mapping, local path validation and
//! staging path construction. No secrets are ever handled here.

use std::path::{Component, Path, PathBuf};

use rabby_adapter_ssh::AdapterError as SshAdapterError;
use rabby_protocol::Response;

/// Error returned by SFTP RPC handlers; `code` is a stable snake_case string.
#[derive(Debug, Clone)]
pub(crate) struct SftpRpcError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

impl SftpRpcError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn into_response(self) -> Response {
        Response::Error {
            code: self.code.to_string(),
            message: self.message,
            details: None,
        }
    }
}

impl From<SshAdapterError> for SftpRpcError {
    fn from(e: SshAdapterError) -> Self {
        Self {
            code: e.code(),
            message: e.to_string(),
        }
    }
}

/// Reject NUL / control characters and Windows-invalid characters in local paths.
pub(crate) fn validate_local_path(path: &str) -> Result<PathBuf, SftpRpcError> {
    if path.trim().is_empty()
        || path.chars().any(|c| c.is_control())
        || path.contains('"')
        || path.contains('<')
        || path.contains('>')
        || path.contains('|')
        || path.contains('?')
        || path.contains('*')
    {
        return Err(SftpRpcError::new(
            "sftp_invalid_path",
            "invalid local file path",
        ));
    }
    Ok(PathBuf::from(path))
}

/// Ensure `base.join(child)` stays inside `base` (no `..` escapes) and has no
/// absolute / prefix components. Returns `None` on any suspicious child name.
pub(crate) fn safe_local_join(base: &Path, child: &str) -> Option<PathBuf> {
    if child.is_empty()
        || child.contains('/')
        || child.contains('\\')
        || child.contains('\0')
        || child == "."
        || child == ".."
    {
        return None;
    }
    let candidate = base.join(child);
    let mut base_iter = base.components();
    let mut cand_iter = candidate.components();
    loop {
        match (base_iter.next(), cand_iter.next()) {
            (None, None) => return Some(candidate),
            (Some(b), Some(c)) if b == c => {}
            (None, Some(Component::Normal(_))) => return Some(candidate),
            _ => return None,
        }
    }
}

/// Sanitize a remote basename for use in a local staging filename.
pub(crate) fn sanitize_filename(name: &str) -> String {
    let mut out = String::with_capacity(name.len().min(128));
    for c in name.chars() {
        if c.is_control()
            || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        {
            out.push('_');
        } else {
            out.push(c);
        }
    }
    let trimmed = out.trim().trim_start_matches('.');
    if trimmed.is_empty() {
        "file".to_string()
    } else {
        trimmed.chars().take(120).collect()
    }
}

/// Short deterministic hex hash of a remote path (FNV-1a 64-bit) to avoid
/// staging filename collisions between directories with identical basenames.
pub(crate) fn path_hash(path: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in path.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Stable staging root: `<data-root>/cache/sftp-drag`.
pub(crate) fn staging_root() -> PathBuf {
    rabby_paths::data_root().join("cache").join("sftp-drag")
}

/// Relative local path for a staged remote entry: `<staging_root>/<session-hash>/<name>-<hash>`.
pub(crate) fn staging_target(root: &Path, session_id: &str, remote_path: &str) -> PathBuf {
    let name = remote_path.rsplit('/').next().unwrap_or("file");
    let filename = format!("{}-{}", sanitize_filename(name), path_hash(remote_path));
    let session_dir = format!("s-{}", path_hash(session_id));
    root.join(session_dir).join(filename)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_path_validation_rejects_controls() {
        assert!(validate_local_path("C:/tmp/a.txt").is_ok());
        assert!(validate_local_path("/tmp/a\0b").is_err());
        assert!(validate_local_path("C:/tmp/a|b").is_err());
        assert!(validate_local_path("   ").is_err());
    }

    #[test]
    fn safe_local_join_blocks_traversal() {
        let base = Path::new("C:/cache/sftp-drag/s-1");
        assert_eq!(
            safe_local_join(base, "report.txt"),
            Some(base.join("report.txt"))
        );
        assert_eq!(safe_local_join(base, "../escape"), None);
        assert_eq!(safe_local_join(base, "a/b"), None);
        assert_eq!(safe_local_join(base, ""), None);
    }

    #[test]
    fn staging_helpers_are_stable_and_sanitized() {
        let a = staging_target(Path::new("/cache"), "s-1", "/home/u/a:b.txt");
        let b = staging_target(Path::new("/cache"), "s-1", "/home/u/a:b.txt");
        assert_eq!(a, b);
        assert!(a.to_string_lossy().contains("a_b.txt-"));
        assert!(!a.to_string_lossy().contains(':'));
        assert_ne!(
            staging_target(Path::new("/cache"), "s-1", "/dir1/a.txt"),
            staging_target(Path::new("/cache"), "s-1", "/dir2/a.txt")
        );
    }
}
