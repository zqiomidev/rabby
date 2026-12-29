//! Minimal OpenSSH SCP v1 wire protocol helpers (legacy `scp -t` / `scp -f`).
//!
//! SCP v1 exchanges ASCII control lines terminated by `\n` and single-byte
//! acknowledgements:
//! - `C<mode:04o> <size:u64> <name>\n` — file header
//! - `D<mode:04o> 0 <name>\n` — directory header
//! - `T<mtime> 0 <atime> 0\n` — timestamps (only with `-p`)
//! - `E\n` — end of directory
//! - ACK `0` = ok, `1` = warning, `2` = fatal (error text follows on stderr)
//!
//! After a `C` header is acknowledged, exactly `size` raw bytes are sent,
//! followed by a single `\0` byte and a final ACK. All parsing is bounded and
//! never includes secrets.

use crate::AdapterError;

pub(crate) const ACK_OK: u8 = 0;
pub(crate) const ACK_WARN: u8 = 1;
pub(crate) const ACK_ERROR: u8 = 2;

/// Maximum length of a control line accepted from the remote side.
pub(crate) const MAX_CONTROL_LINE: usize = 8 * 1024;
/// Maximum recursion depth for directory transfers.
pub(crate) const MAX_DEPTH: usize = 32;
/// Maximum number of entries processed in one transfer.
pub(crate) const MAX_ENTRIES: usize = 20_000;

/// A decoded SCP control message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Control {
    File {
        mode: u32,
        size: u64,
        name: String,
    },
    Dir {
        mode: u32,
        name: String,
    },
    Time {
        mtime: u64,
        atime: u64,
    },
    EndDir,
}

pub(crate) fn scp_err(code: &'static str, message: impl Into<String>) -> AdapterError {
    AdapterError::Scp {
        code,
        message: message.into(),
    }
}

/// Parse one SCP control line (including trailing `\n`).
pub(crate) fn parse_control(line: &[u8]) -> Result<Control, AdapterError> {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    if line.len() > MAX_CONTROL_LINE {
        return Err(scp_err("scp_protocol_error", "SCP control line too long"));
    }
    let text = std::str::from_utf8(line)
        .map_err(|_| scp_err("scp_protocol_error", "SCP control line is not UTF-8"))?;
    let mut parts = text.splitn(3, ' ');
    let tag = parts.next().unwrap_or("");
    match tag.chars().next() {
        Some('C') => {
            let mode = parse_octal_mode(&text[1..5])?;
            let size = parts
                .next()
                .ok_or_else(|| scp_err("scp_protocol_error", "missing size in SCP file header"))?
                .parse::<u64>()
                .map_err(|_| scp_err("scp_protocol_error", "invalid size in SCP file header"))?;
            let name = parts
                .next()
                .ok_or_else(|| scp_err("scp_protocol_error", "missing name in SCP file header"))?;
            validate_entry_name(name)?;
            Ok(Control::File {
                mode,
                size,
                name: name.to_string(),
            })
        }
        Some('D') => {
            let mode = parse_octal_mode(&text[1..5])?;
            let rest = parts
                .nth(1)
                .ok_or_else(|| scp_err("scp_protocol_error", "missing name in SCP dir header"))?;
            validate_entry_name(rest)?;
            Ok(Control::Dir {
                mode,
                name: rest.to_string(),
            })
        }
        Some('T') => {
            let mut tparts = text[1..].split(' ');
            let mtime = tparts
                .next()
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or_else(|| scp_err("scp_protocol_error", "invalid mtime in SCP time header"))?;
            let _zero = tparts.next();
            let atime = tparts
                .next()
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or_else(|| scp_err("scp_protocol_error", "invalid atime in SCP time header"))?;
            Ok(Control::Time { mtime, atime })
        }
        Some('E') if text.len() == 1 => Ok(Control::EndDir),
        _ => Err(scp_err(
            "scp_protocol_error",
            "unexpected SCP control message",
        )),
    }
}

fn parse_octal_mode(field: &str) -> Result<u32, AdapterError> {
    if field.len() != 4 {
        return Err(scp_err("scp_protocol_error", "invalid mode in SCP header"));
    }
    u32::from_str_radix(field, 8)
        .map_err(|_| scp_err("scp_protocol_error", "invalid mode in SCP header"))
}

/// Format a file/dir header (`C0644 123 name\n` or `D0755 0 name\n`).
pub(crate) fn format_entry_header(dir: bool, mode: u32, size: u64, name: &str) -> String {
    let mode = mode & 0o7777;
    if dir {
        format!("D{mode:04o} 0 {name}\n")
    } else {
        format!("C{mode:04o} {size} {name}\n")
    }
}

/// Format a timestamp header (`T<mtime> 0 <atime> 0\n`).
pub(crate) fn format_time_header(mtime: u64, atime: u64) -> String {
    format!("T{mtime} 0 {atime} 0\n")
}

/// Reject path traversal / control characters in a remote entry basename.
pub(crate) fn validate_entry_name(name: &str) -> Result<(), AdapterError> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.chars().any(|c| c.is_control())
    {
        return Err(scp_err(
            "scp_protocol_error",
            "unsafe file name in SCP control message",
        ));
    }
    Ok(())
}

/// Shell-quote a remote path for the `scp` exec command (POSIX single-quote
/// escaping). Rejects NUL / control characters and option injection (`-`).
pub(crate) fn quote_remote_path(path: &str) -> Result<String, AdapterError> {
    if path.trim().is_empty()
        || path.starts_with('-')
        || path.chars().any(|c| c.is_control())
    {
        return Err(scp_err(
            "scp_invalid_path",
            "invalid remote SCP path (must not start with '-' or contain control characters)",
        ));
    }
    Ok(format!("'{}'", path.replace('\'', "'\\''")))
}

/// Build the remote `scp` exec command for upload (`-t`) or download (`-f`).
pub(crate) fn build_scp_command(
    sink: bool,
    recursive: bool,
    preserve_times: bool,
    paths: &[String],
) -> Result<String, AdapterError> {
    if paths.is_empty() {
        return Err(scp_err("scp_invalid_path", "no remote paths provided"));
    }
    let mut cmd = String::from("scp -");
    if recursive {
        cmd.push('r');
    }
    if preserve_times {
        cmd.push('p');
    }
    cmd.push(if sink { 't' } else { 'f' });
    for path in paths {
        cmd.push(' ');
        cmd.push_str(&quote_remote_path(path)?);
    }
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_file_dir_time_and_end_controls() {
        assert_eq!(
            parse_control(b"C0644 1234 report.txt\n").unwrap(),
            Control::File {
                mode: 0o644,
                size: 1234,
                name: "report.txt".into()
            }
        );
        assert_eq!(
            parse_control(b"D0755 0 my dir\n").unwrap(),
            Control::Dir {
                mode: 0o755,
                name: "my dir".into()
            }
        );
        assert_eq!(
            parse_control(b"T1700000000 0 1700000001 0\n").unwrap(),
            Control::Time {
                mtime: 1700000000,
                atime: 1700000001
            }
        );
        assert_eq!(parse_control(b"E\n").unwrap(), Control::EndDir);
    }

    #[test]
    fn rejects_unsafe_control_names_and_modes() {
        assert!(parse_control(b"C0644 10 ../escape\n").is_err());
        assert!(parse_control(b"C0644 10 a/b\n").is_err());
        assert!(parse_control(b"D0755 0 .\n").is_err());
        assert!(parse_control(b"C064 10 a\n").is_err());
        assert!(parse_control(b"X0644 10 a\n").is_err());
        let long = format!("C0644 10 {}\n", "a".repeat(MAX_CONTROL_LINE + 1));
        assert!(parse_control(long.as_bytes()).is_err());
    }

    #[test]
    fn formats_headers_roundtrip() {
        let header = format_entry_header(false, 0o644, 42, "a b.txt");
        assert_eq!(header, "C0644 42 a b.txt\n");
        assert_eq!(
            parse_control(header.as_bytes()).unwrap(),
            Control::File {
                mode: 0o644,
                size: 42,
                name: "a b.txt".into()
            }
        );
        assert_eq!(format_entry_header(true, 0o750, 0, "dir"), "D0750 0 dir\n");
        assert_eq!(format_time_header(10, 20), "T10 0 20 0\n");
    }

    #[test]
    fn quotes_remote_paths_safely() {
        assert_eq!(quote_remote_path("/tmp/a.txt").unwrap(), "'/tmp/a.txt'");
        assert_eq!(
            quote_remote_path("/tmp/it's a file").unwrap(),
            "'/tmp/it'\\''s a file'"
        );
        assert!(quote_remote_path("-rf /").is_err());
        assert!(quote_remote_path("/tmp/a\nb").is_err());
        assert!(quote_remote_path("").is_err());
        assert_eq!(
            build_scp_command(true, true, false, &["/tmp/dir".into()]).unwrap(),
"scp -rt '/tmp/dir'"
        );
        assert_eq!(
            build_scp_command(false, false, true, &["/tmp/a".into()]).unwrap(),
            "scp -pf '/tmp/a'"
        );
    }
}
