//! Minimal SFTP v3 wire protocol (draft-ietf-secsh-filexfer-02).
//!
//! Only the primitives needed by the file panel are implemented: init/version,
//! open/close/read/write, opendir/readdir, stat/lstat, mkdir/rmdir/remove,
//! rename, realpath, readlink. All packets are framed as `uint32 length` +
//! `uint8 type` + payload; integers are big-endian. No secrets are ever part
//! of these packets.

use crate::AdapterError;

/// Maximum SFTP packet payload accepted from the server (bounded memory).
pub(crate) const MAX_PACKET_LEN: usize = 1024 * 1024;
/// Chunk size for read/write operations (64 KiB, bounded memory).
/// SFTP protocol version requested by this client.
pub(crate) const PROTOCOL_VERSION: u32 = 3;

pub(crate) const SSH_FXP_INIT: u8 = 1;
pub(crate) const SSH_FXP_VERSION: u8 = 2;
pub(crate) const SSH_FXP_OPEN: u8 = 3;
pub(crate) const SSH_FXP_CLOSE: u8 = 4;
pub(crate) const SSH_FXP_READ: u8 = 5;
pub(crate) const SSH_FXP_WRITE: u8 = 6;
pub(crate) const SSH_FXP_LSTAT: u8 = 7;
pub(crate) const SSH_FXP_OPENDIR: u8 = 11;
pub(crate) const SSH_FXP_READDIR: u8 = 12;
pub(crate) const SSH_FXP_REMOVE: u8 = 13;
pub(crate) const SSH_FXP_MKDIR: u8 = 14;
pub(crate) const SSH_FXP_RMDIR: u8 = 15;
pub(crate) const SSH_FXP_REALPATH: u8 = 16;
pub(crate) const SSH_FXP_STAT: u8 = 17;
pub(crate) const SSH_FXP_RENAME: u8 = 18;
pub(crate) const SSH_FXP_READLINK: u8 = 19;
pub(crate) const SSH_FXP_STATUS: u8 = 101;
pub(crate) const SSH_FXP_HANDLE: u8 = 102;
pub(crate) const SSH_FXP_DATA: u8 = 103;
pub(crate) const SSH_FXP_NAME: u8 = 104;
pub(crate) const SSH_FXP_ATTRS: u8 = 105;

pub(crate) const SSH_FX_OK: u32 = 0;
pub(crate) const SSH_FX_EOF: u32 = 1;
pub(crate) const SSH_FX_NO_SUCH_FILE: u32 = 2;
pub(crate) const SSH_FX_PERMISSION_DENIED: u32 = 3;
pub(crate) const SSH_FX_BAD_MESSAGE: u32 = 5;
pub(crate) const SSH_FX_NO_CONNECTION: u32 = 6;
pub(crate) const SSH_FX_CONNECTION_LOST: u32 = 7;
pub(crate) const SSH_FX_OP_UNSUPPORTED: u32 = 8;


const ATTR_SIZE: u32 = 0x0000_0001;
const ATTR_UIDGID: u32 = 0x0000_0002;
const ATTR_PERMISSIONS: u32 = 0x0000_0004;
const ATTR_ACMODTIME: u32 = 0x0000_0008;
const ATTR_EXTENDED: u32 = 0x8000_0000;

const S_IFMT: u32 = 0o170_000;
const S_IFREG: u32 = 0o100_000;
const S_IFDIR: u32 = 0o040_000;
const S_IFLNK: u32 = 0o120_000;

/// File attributes decoded from an SFTP v3 ATTRS structure.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileAttrs {
    pub size: u64,
    pub uid: u32,
    pub gid: u32,
    pub permissions: u32,
    pub atime: u32,
    pub mtime: u32,
}

impl FileAttrs {
    pub fn is_dir(&self) -> bool {
        self.permissions & S_IFMT == S_IFDIR
    }

    pub fn is_symlink(&self) -> bool {
        self.permissions & S_IFMT == S_IFLNK
    }

    pub fn is_regular(&self) -> bool {
        let kind = self.permissions & S_IFMT;
        kind == 0 || kind == S_IFREG
    }

    /// POSIX-style permission + type string (e.g. `drwxr-xr-x`, `-rw-r--r--`).
    /// Unknown file types render as `-`.
    pub(crate) fn mode_string(&self) -> String {
        let mut out = String::with_capacity(10);
        out.push(match self.permissions & S_IFMT {
            S_IFDIR => 'd',
            S_IFLNK => 'l',
            _ => '-',
        });
        let perm = self.permissions;
        for (read, write, exec) in [
            (0o400, 0o200, 0o100),
            (0o040, 0o020, 0o010),
            (0o004, 0o002, 0o001),
        ] {
            out.push(if perm & read != 0 { 'r' } else { '-' });
            out.push(if perm & write != 0 { 'w' } else { '-' });
            out.push(if perm & exec != 0 { 'x' } else { '-' });
        }
        out
    }
}

/// A directory entry returned by `SSH_FXP_READDIR` / `SSH_FXP_NAME`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NameEntry {
    pub(crate) filename: String,
    pub(crate) longname: String,
    pub(crate) attrs: FileAttrs,
}

/// A decoded SFTP status response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Status {
    pub(crate) code: u32,
    pub(crate) message: String,
    pub(crate) language: String,
}

impl Status {
    pub(crate) fn is_ok(&self) -> bool {
        self.code == SSH_FX_OK
    }

    pub(crate) fn is_eof(&self) -> bool {
        self.code == SSH_FX_EOF
    }

    /// Map an SFTP status code to the stable RPC error code (never leaks secrets).
    pub(crate) fn error_code(&self) -> &'static str {
        match self.code {
            SSH_FX_OK | SSH_FX_EOF => "sftp_ok",
            SSH_FX_NO_SUCH_FILE => "sftp_not_found",
            SSH_FX_PERMISSION_DENIED => "sftp_permission_denied",
            SSH_FX_OP_UNSUPPORTED => "sftp_unsupported",
            SSH_FX_BAD_MESSAGE => "sftp_protocol_error",
            SSH_FX_NO_CONNECTION | SSH_FX_CONNECTION_LOST => "sftp_connection_lost",
            _ => "sftp_io_error",
        }
    }
}

/// Encode a single SFTP packet (excluding the 4-byte frame length).
pub(crate) fn encode_packet(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + payload.len());
    out.push(kind);
    out.extend_from_slice(payload);
    out
}

/// Read one framed SFTP packet from an async byte stream.
pub(crate) async fn read_packet<S: tokio::io::AsyncRead + Unpin>(
    stream: &mut S,
) -> Result<(u8, Vec<u8>), AdapterError> {
    use tokio::io::AsyncReadExt;
    let len = stream.read_u32().await.map_err(sftp_io_error)? as usize;
    if len < 1 || len > MAX_PACKET_LEN {
        return Err(sftp_err(
            "sftp_protocol_error",
            "invalid SFTP packet length",
        ));
    }
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf).await.map_err(sftp_io_error)?;
    Ok((buf[0], buf[1..].to_vec()))
}

/// Write one framed SFTP packet to an async byte stream.
pub(crate) async fn write_packet<S: tokio::io::AsyncWrite + Unpin>(
    stream: &mut S,
    kind: u8,
    payload: &[u8],
) -> Result<(), AdapterError> {
    use tokio::io::AsyncWriteExt;
    let body = encode_packet(kind, payload);
    let len = u32::try_from(body.len()).map_err(|_| {
        sftp_err("sftp_protocol_error", "SFTP packet too large")
    })?;
    stream.write_all(&len.to_be_bytes()).await.map_err(sftp_io_error)?;
    stream.write_all(&body).await.map_err(sftp_io_error)?;
    stream.flush().await.map_err(sftp_io_error)?;
    Ok(())
}

// ---- payload builders ----

pub(crate) fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

pub(crate) fn put_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_be_bytes());
}

pub(crate) fn put_str(out: &mut Vec<u8>, s: &str) {
    put_bytes(out, s.as_bytes());
}

pub(crate) fn put_bytes(out: &mut Vec<u8>, b: &[u8]) {
    put_u32(out, b.len() as u32);
    out.extend_from_slice(b);
}

pub(crate) fn put_empty_attrs(out: &mut Vec<u8>) {
    put_u32(out, 0);
}

// ---- payload parsers ----

struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn u32(&mut self) -> Result<u32, AdapterError> {
        let end = self.pos + 4;
        let slice = self.buf.get(self.pos..end).ok_or_else(short_payload)?;
        self.pos = end;
        Ok(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    fn u64(&mut self) -> Result<u64, AdapterError> {
        let end = self.pos + 8;
        let slice = self.buf.get(self.pos..end).ok_or_else(short_payload)?;
        self.pos = end;
        Ok(u64::from_be_bytes([
            slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
        ]))
    }

    fn bytes(&mut self) -> Result<&'a [u8], AdapterError> {
        let len = self.u32()? as usize;
        let end = self.pos.checked_add(len).ok_or_else(short_payload)?;
        let slice = self.buf.get(self.pos..end).ok_or_else(short_payload)?;
        self.pos = end;
        Ok(slice)
    }

    fn string(&mut self) -> Result<String, AdapterError> {
        String::from_utf8(self.bytes()?.to_vec()).map_err(|_| {
            sftp_err(
                "sftp_protocol_error",
                "non-UTF-8 string in SFTP response",
            )
        })
    }

    fn attrs(&mut self) -> Result<FileAttrs, AdapterError> {
        let flags = self.u32()?;
        let mut attrs = FileAttrs::default();
        if flags & ATTR_SIZE != 0 {
            attrs.size = self.u64()?;
        }
        if flags & ATTR_UIDGID != 0 {
            attrs.uid = self.u32()?;
            attrs.gid = self.u32()?;
        }
        if flags & ATTR_PERMISSIONS != 0 {
            attrs.permissions = self.u32()?;
        }
        if flags & ATTR_ACMODTIME != 0 {
            attrs.atime = self.u32()?;
            attrs.mtime = self.u32()?;
        }
        if flags & ATTR_EXTENDED != 0 {
            let count = self.u32()?;
            for _ in 0..count.min(64) {
                let _kind = self.string()?;
                let _data = self.bytes()?;
            }
        }
        Ok(attrs)
    }
}

pub(crate) fn short_payload() -> AdapterError {
    sftp_err(
        "sftp_protocol_error",
        "truncated SFTP payload",
    )
}

pub(crate) fn sftp_err(code: &'static str, message: impl Into<String>) -> AdapterError {
    AdapterError::Sftp {
        code,
        message: message.into(),
    }
}

pub(crate) fn sftp_io_error(e: std::io::Error) -> AdapterError {
    sftp_err("sftp_connection_lost", format!("SFTP channel error: {e}"))
}

pub(crate) fn parse_version(payload: &[u8]) -> Result<u32, AdapterError> {
    let mut cur = Cursor::new(payload);
    cur.u32()
}

pub(crate) fn parse_status(payload: &[u8]) -> Result<Status, AdapterError> {
    let mut cur = Cursor::new(payload);
    let id = cur.u32()?;
    let code = cur.u32()?;
    let message = cur.string()?;
    let language = cur.string()?;
    let _ = id;
    Ok(Status {
        code,
        message,
        language,
    })
}

pub(crate) fn status_to_error(status: &Status) -> AdapterError {
    sftp_err(
        status.error_code(),
        if status.message.trim().is_empty() {
            format!("SFTP operation failed (status {})", status.code)
        } else {
            status.message.clone()
        },
    )
}

pub(crate) fn parse_handle(payload: &[u8]) -> Result<String, AdapterError> {
    let mut cur = Cursor::new(payload);
    let _id = cur.u32()?;
    cur.string()
}

pub(crate) fn parse_data(payload: &[u8]) -> Result<Vec<u8>, AdapterError> {
    let mut cur = Cursor::new(payload);
    let _id = cur.u32()?;
    Ok(cur.bytes()?.to_vec())
}

pub(crate) fn parse_attrs(payload: &[u8]) -> Result<FileAttrs, AdapterError> {
    let mut cur = Cursor::new(payload);
    let _id = cur.u32()?;
    cur.attrs()
}

pub(crate) fn parse_names(payload: &[u8]) -> Result<Vec<NameEntry>, AdapterError> {
    let mut cur = Cursor::new(payload);
    let _id = cur.u32()?;
    let count = cur.u32()?;
    // Bound work per response; a malicious server cannot force unbounded CPU.
    let count = count.min(4096);
    let mut entries = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let filename = cur.string()?;
        let longname = cur.string()?;
        let attrs = cur.attrs()?;
        entries.push(NameEntry {
            filename,
            longname,
            attrs,
        });
    }
    Ok(entries)
}

/// Normalize a POSIX remote path: collapse `.` / `..`, ensure leading `/`,
/// reject NUL and ASCII control characters. Used to avoid symlink/path traversal
/// surprises in recursive operations and for stable path display.
pub(crate) fn normalize_remote_path(path: &str) -> Result<String, AdapterError> {
    if path.is_empty() || path.contains('\0') || path.chars().any(|c| c.is_control()) {
        return Err(sftp_err(
            "sftp_invalid_path",
            "invalid remote path",
        ));
    }
    let absolute = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    let mut stack: Vec<&str> = Vec::new();
    for part in absolute.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            other => stack.push(other),
        }
    }
    Ok(format!("/{}", stack.join("/")))
}

/// Join a parent directory and a child entry name in POSIX form.
pub(crate) fn join_remote_path(dir: &str, name: &str) -> Result<String, AdapterError> {
    if name.is_empty() || name.contains('/') || name.contains('\0') || name == "." || name == ".." {
        return Err(sftp_err(
            "sftp_invalid_path",
            "invalid remote file name",
        ));
    }
    let base = dir.trim_end_matches('/');
    normalize_remote_path(&format!("{base}/{name}"))
}

#[cfg(test)]
/// Format Unix epoch seconds as an ISO-like UTC timestamp (UTC).
fn format_mtime(secs: u32) -> String {
    let secs = u64::from(secs);
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    // Civil-from-days (Howard Hinnant), epoch 1970-01-01.
    let z = days as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02} {hour:02}:{minute:02}")
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_string_matches_posix_layout() {
        let mut attrs = FileAttrs::default();
        attrs.permissions = 0o100_644;
        assert_eq!(attrs.mode_string(), "-rw-r--r--");
        assert!(attrs.is_regular());
        attrs.permissions = 0o040_755;
        assert_eq!(attrs.mode_string(), "drwxr-xr-x");
        assert!(attrs.is_dir());
        attrs.permissions = 0o120_777;
        assert_eq!(attrs.mode_string(), "lrwxrwxrwx");
        assert!(attrs.is_symlink());
    }

    #[test]
    fn path_normalization_rejects_controls_and_resolves_dot_segments() {
        assert_eq!(normalize_remote_path("/a/b/../c/./d").unwrap(), "/a/c/d");
        assert_eq!(normalize_remote_path("~/x").unwrap(), "/~/x");
        assert_eq!(join_remote_path("/a/b", "file.txt").unwrap(), "/a/b/file.txt");
        assert!(normalize_remote_path("/a\0b").is_err());
        assert!(normalize_remote_path("/a\nb").is_err());
        assert!(join_remote_path("/a", "../escape").is_err());
        assert!(join_remote_path("/a", "sub/file").is_err());
    }

    #[test]
    fn status_and_name_parsing() {
        let mut payload = Vec::new();
        put_u32(&mut payload, 7);
        put_u32(&mut payload, SSH_FX_NO_SUCH_FILE);
        put_str(&mut payload, "No such file");
        put_str(&mut payload, "en");
        let status = parse_status(&payload).unwrap();
        assert_eq!(status.error_code(), "sftp_not_found");
        assert_eq!(status.message, "No such file");
        assert!(status_to_error(&status).to_string().contains("No such file"));

        let mut names = Vec::new();
        put_u32(&mut names, 9);
        put_u32(&mut names, 1);
        put_str(&mut names, "report.txt");
        put_str(&mut names, "-rw-r--r-- report.txt");
        put_u32(&mut names, ATTR_SIZE | ATTR_PERMISSIONS | ATTR_ACMODTIME);
        put_u64(&mut names, 1234);
        put_u32(&mut names, 0o100_644);
        put_u32(&mut names, 0);
        put_u32(&mut names, 0);
        let parsed = parse_names(&names).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].filename, "report.txt");
        assert_eq!(parsed[0].attrs.size, 1234);
        assert_eq!(parsed[0].attrs.mode_string(), "-rw-r--r--");
    }

    #[test]
    fn truncated_payload_is_rejected() {
        assert!(parse_status(&[0, 0]).is_err());
        assert!(parse_names(&[0, 0, 0, 1]).is_err());
        assert!(parse_attrs(&[0, 0]).is_err());
        assert!(parse_handle(&[0, 0, 0, 1]).is_err());
        assert!(parse_data(&[0, 0, 0, 1]).is_err());
    }

    #[test]
    fn format_mtime_is_stable_utc() {
        assert_eq!(format_mtime(0), "1970-01-01 00:00");
        assert_eq!(format_mtime(1_704_067_200), "2024-01-01 00:00");
    }
}
