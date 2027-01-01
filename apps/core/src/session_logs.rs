//! Read-only queries over recorded session logs (docs/08 §5, docs/06 §5.4).
//!
//! All paths are validated relative to the Core-resolved session log root;
//! arbitrary filesystem paths are never accepted. Text is normalized for
//! Agents: ANSI/OSC control sequences are stripped by default and records are
//! bounded (lines, bytes scanned, matches, context) so a large log directory
//! cannot exhaust memory or the IPC frame budget.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Component, Path, PathBuf};

use flate2::read::GzDecoder;
use rabby_logging::AnsiStripper;
use rabby_protocol::{
    SessionLogFile, SessionLogLine, SessionLogListResult, SessionLogMatch, SessionLogReadResult,
    SessionLogSearchResult,
};

pub const MAX_LIST_FILES: usize = 500;
pub const DEFAULT_READ_LINES: u32 = 200;
pub const MAX_READ_LINES: u32 = 2000;
pub const DEFAULT_SEARCH_MATCHES: u32 = 50;
pub const MAX_SEARCH_MATCHES: u32 = 500;
pub const DEFAULT_CONTEXT_LINES: u32 = 0;
pub const MAX_CONTEXT_LINES: u32 = 20;
pub const MAX_QUERY_BYTES: usize = 512;
pub const MAX_SCAN_BYTES: u64 = 64 * 1024 * 1024;
const MAX_DIR_DEPTH: usize = 4;

/// Structured query error (`code`, `message`) matching RPC error responses.
pub type LogQueryError = (String, String);

fn invalid(message: impl Into<String>) -> LogQueryError {
    ("invalid_argument".to_string(), message.into())
}

fn io_err(message: impl Into<String>) -> LogQueryError {
    ("io_error".to_string(), message.into())
}

/// Validate a user-supplied relative log path: no absolute paths, drive
/// prefixes, `..` traversal or empty components; only `.log` / `.log.gz`.
pub fn normalize_log_path(input: &str) -> Result<String, LogQueryError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(invalid("file must not be empty"));
    }
    if trimmed.len() > 1024 || trimmed.contains('\0') {
        return Err(invalid("file path is invalid"));
    }
    let mut parts: Vec<String> = Vec::new();
    for component in Path::new(trimmed).components() {
        match component {
            Component::Normal(part) => {
                let part = part.to_string_lossy();
                if part.is_empty() || part.starts_with('.') {
                    return Err(invalid(
                        "file must name a recorded log below the session log directory",
                    ));
                }
                parts.push(part.into_owned());
            }
            Component::CurDir => {}
            _ => {
                return Err(invalid(
                    "file must be a relative path without '.' or '..' components",
                ));
            }
        }
    }
    if parts.is_empty() {
        return Err(invalid("file must name a recorded log file"));
    }
    let rel = parts.join("/");
    if !(rel.ends_with(".log") || rel.ends_with(".log.gz")) {
        return Err(invalid("file must end with .log or .log.gz"));
    }
    Ok(rel)
}

fn is_log_name(name: &str) -> bool {
    !name.starts_with('.') && (name.ends_with(".log") || name.ends_with(".log.gz"))
}

fn modified_ms(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

struct LogEntry {
    name: String,
    path: PathBuf,
    bytes: u64,
    modified_ms: u64,
}

fn collect_entries(root: &Path) -> Result<(Vec<LogEntry>, bool), LogQueryError> {
    let mut files = Vec::new();
    let mut truncated = false;
    if !root.exists() {
        return Ok((files, false));
    }
    let mut stack: Vec<(PathBuf, String, usize)> = vec![(root.to_path_buf(), String::new(), 0)];
    while let Some((dir, prefix, depth)) = stack.pop() {
        let rd = match std::fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(io_err(format!("cannot read session log directory: {e}"))),
        };
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            // Never follow symlinks out of the log root.
            if file_type.is_symlink() {
                continue;
            }
            let path = entry.path();
            if file_type.is_dir() {
                if depth + 1 > MAX_DIR_DEPTH {
                    truncated = true;
                    continue;
                }
                let child = if prefix.is_empty() {
                    name
                } else {
                    format!("{prefix}/{name}")
                };
                stack.push((path, child, depth + 1));
                continue;
            }
            if !file_type.is_file() || !is_log_name(&name) {
                continue;
            }
            if files.len() >= MAX_LIST_FILES {
                truncated = true;
                break;
            }
            // Windows directory enumeration can cache a stale size for files
            // that are still open (e.g. an active session log), so query the
            // path directly instead of using `DirEntry::metadata`.
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            let rel = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            files.push(LogEntry {
                name: rel,
                path,
                bytes: meta.len(),
                modified_ms: modified_ms(&meta),
            });
        }
    }
    files.sort_by(|a, b| {
        b.modified_ms
            .cmp(&a.modified_ms)
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok((files, truncated))
}

fn resolve_file(root: &Path, file: &str) -> Result<(String, PathBuf), LogQueryError> {
    let rel = normalize_log_path(file)?;
    let root_canon = root
        .canonicalize()
        .map_err(|e| io_err(format!("cannot resolve session log directory: {e}")))?;
    let full = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    let canon = full
        .canonicalize()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => ("not_found".to_string(), format!("log file '{rel}' not found")),
            _ => io_err(format!("cannot resolve log file '{rel}': {e}")),
        })?;
    if !canon.starts_with(&root_canon) {
        return Err(invalid("file must stay inside the session log directory"));
    }
    let meta = std::fs::metadata(&canon).map_err(|e| io_err(format!("cannot read log file: {e}")))?;
    if !meta.is_file() {
        return Err(("not_found".to_string(), format!("log file '{rel}' not found")));
    }
    Ok((rel, canon))
}

fn open_reader(path: &Path) -> Result<Box<dyn BufRead>, LogQueryError> {
    let file = File::open(path).map_err(|e| io_err(format!("cannot open log file: {e}")))?;
    if path
        .file_name()
        .map(|n| n.to_string_lossy().ends_with(".gz"))
        .unwrap_or(false)
    {
        Ok(Box::new(BufReader::new(GzDecoder::new(file))))
    } else {
        Ok(Box::new(BufReader::new(file)))
    }
}

/// Normalize one raw log line: lossy UTF-8, trim line ending, optionally strip
/// ANSI/OSC control sequences using a streaming stripper shared across lines.
fn normalize_line(stripper: &mut AnsiStripper, raw: &[u8], strip: bool) -> String {
    let text = String::from_utf8_lossy(raw);
    let mut line = text.as_ref();
    if let Some(stripped) = line.strip_suffix('\n') {
        line = stripped;
    }
    if let Some(stripped) = line.strip_suffix('\r') {
        line = stripped;
    }
    if !strip {
        return line.trim_end_matches('\r').to_string();
    }
    let mut out = stripper.push(line);
    while out.ends_with('\r') {
        out.pop();
    }
    out
}

/// List recorded session logs below `root` (metadata only).
pub fn list_session_logs(root: &Path, limit: Option<usize>) -> SessionLogListResult {
    let limit = limit.unwrap_or(100).clamp(1, MAX_LIST_FILES);
    let exists = root.is_dir();
    let (entries, mut truncated) = match collect_entries(root) {
        Ok((entries, dir_truncated)) => (entries, dir_truncated),
        Err(_) => (Vec::new(), false),
    };
    if entries.len() > limit {
        truncated = true;
    }
    let files = entries
        .into_iter()
        .take(limit)
        .map(|e| SessionLogFile {
            name: e.name,
            bytes: e.bytes,
            modified_ms: e.modified_ms,
        })
        .collect();
    SessionLogListResult {
        dir: root.to_string_lossy().into_owned(),
        exists,
        files,
        truncated,
    }
}

/// Bounded tail read of one recorded log file (default: last 200 lines).
pub fn read_session_log(
    root: &Path,
    file: &str,
    max_lines: Option<u32>,
    strip_ansi: Option<bool>,
) -> Result<SessionLogReadResult, LogQueryError> {
    let max_lines = max_lines.unwrap_or(DEFAULT_READ_LINES);
    if max_lines == 0 || max_lines > MAX_READ_LINES {
        return Err(invalid(format!(
            "max_lines must be between 1 and {MAX_READ_LINES} (default {DEFAULT_READ_LINES})"
        )));
    }
    let strip = strip_ansi.unwrap_or(true);
    let (rel, path) = resolve_file(root, file)?;
    let mut reader = open_reader(&path)?;
    let mut stripper = AnsiStripper::new();
    let mut tail: VecDeque<SessionLogLine> = VecDeque::with_capacity(max_lines as usize);
    let mut total_lines: u32 = 0;
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = reader
            .read_until(b'\n', &mut buf)
            .map_err(|e| io_err(format!("cannot read log file '{rel}': {e}")))?;
        if n == 0 {
            break;
        }
        total_lines = total_lines.saturating_add(1);
        let text = normalize_line(&mut stripper, &buf, strip);
        if tail.len() >= max_lines as usize {
            tail.pop_front();
        }
        tail.push_back(SessionLogLine {
            line: total_lines,
            text,
        });
    }
    let truncated = total_lines > tail.len() as u32;
    let lines: Vec<SessionLogLine> = tail.into_iter().collect();
    let text = lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let line_count = lines.len() as u32;
    Ok(SessionLogReadResult {
        file: rel,
        lines,
        text,
        line_count,
        total_lines,
        truncated,
    })
}

/// Substring search across recorded logs (newest files first) with bounded
/// matches, context lines and offset pagination.
pub fn search_session_logs(
    root: &Path,
    query: &str,
    case_sensitive: bool,
    file: Option<&str>,
    max_matches: Option<u32>,
    context_lines: Option<u32>,
    offset: Option<u32>,
    strip_ansi: Option<bool>,
) -> Result<SessionLogSearchResult, LogQueryError> {
    if query.is_empty() {
        return Err(invalid("query must not be empty"));
    }
    if query.len() > MAX_QUERY_BYTES {
        return Err(invalid(format!(
            "query must be at most {MAX_QUERY_BYTES} bytes"
        )));
    }
    let max_matches = max_matches.unwrap_or(DEFAULT_SEARCH_MATCHES);
    if max_matches == 0 || max_matches > MAX_SEARCH_MATCHES {
        return Err(invalid(format!(
            "max_matches must be between 1 and {MAX_SEARCH_MATCHES} (default {DEFAULT_SEARCH_MATCHES})"
        )));
    }
    let context_lines = context_lines.unwrap_or(DEFAULT_CONTEXT_LINES);
    if context_lines > MAX_CONTEXT_LINES {
        return Err(invalid(format!(
            "context_lines must be between 0 and {MAX_CONTEXT_LINES}"
        )));
    }
    let offset = offset.unwrap_or(0);
    let strip = strip_ansi.unwrap_or(true);
    let needle = if case_sensitive {
        query.to_string()
    } else {
        query.to_lowercase()
    };

    let (candidates, files_truncated): (Vec<LogEntry>, bool) = match file {
        Some(name) => {
            let (rel, path) = resolve_file(root, name)?;
            let meta = std::fs::metadata(&path).map_err(|e| io_err(format!("cannot read log file: {e}")))?;
            (
                vec![LogEntry {
                    name: rel,
                    bytes: meta.len(),
                    modified_ms: modified_ms(&meta),
                    path,
                }],
                false,
            )
        }
        None => collect_entries(root)?,
    };

    struct Building {
        file: String,
        line: u32,
        text: String,
        before: Vec<SessionLogLine>,
        after: Vec<SessionLogLine>,
    }

    let keep = offset as usize + max_matches as usize + 1;
    let ctx = context_lines as usize;
    let mut builders: Vec<Building> = Vec::new();
    // (builder index, lines still pending for `after`)
    let mut pending_after: Vec<(usize, u32)> = Vec::new();
    let mut recent: VecDeque<SessionLogLine> = VecDeque::with_capacity(ctx);
    let mut scanned_files: u32 = 0;
    let mut scanned_bytes: u64 = 0;
    let mut scan_capped = false;
    let mut stopped_early = false;

    'files: for entry in &candidates {
        if builders.len() >= keep && pending_after.iter().all(|(_, left)| *left == 0) {
            stopped_early = true;
            break;
        }
        if scanned_bytes >= MAX_SCAN_BYTES {
            scan_capped = true;
            break;
        }
        let mut reader = open_reader(&entry.path)?;
        let mut stripper = AnsiStripper::new();
        recent.clear();
        let mut buf = Vec::new();
        let mut line_no: u32 = 0;
        loop {
            buf.clear();
            let n = reader
                .read_until(b'\n', &mut buf)
                .map_err(|e| io_err(format!("cannot read log file '{}': {e}", entry.name)))?;
            if n == 0 {
                break;
            }
            if scanned_bytes >= MAX_SCAN_BYTES {
                scan_capped = true;
                break 'files;
            }
            scanned_bytes = scanned_bytes.saturating_add(n as u64);
            line_no = line_no.saturating_add(1);
            let text = normalize_line(&mut stripper, &buf, strip);
            for (idx, left) in pending_after.iter_mut() {
                if *left > 0 {
                    builders[*idx].after.push(SessionLogLine {
                        line: line_no,
                        text: text.clone(),
                    });
                    *left -= 1;
                }
            }
            let matched = if case_sensitive {
                text.contains(&needle)
            } else {
                text.to_lowercase().contains(&needle)
            };
            if matched && builders.len() < keep {
                let idx = builders.len();
                builders.push(Building {
                    file: entry.name.clone(),
                    line: line_no,
                    text: text.clone(),
                    before: recent.iter().cloned().collect(),
                    after: Vec::new(),
                });
                if context_lines > 0 {
                    pending_after.push((idx, context_lines));
                }
            }
            if ctx > 0 {
                if recent.len() >= ctx {
                    recent.pop_front();
                }
                recent.push_back(SessionLogLine {
                    line: line_no,
                    text,
                });
            }
            if builders.len() >= keep && pending_after.iter().all(|(_, left)| *left == 0) {
                stopped_early = true;
                break 'files;
            }
        }
        scanned_files = scanned_files.saturating_add(1);
        if builders.len() >= keep && pending_after.iter().all(|(_, left)| *left == 0) {
            stopped_early = true;
            break 'files;
        }
    }

    let more_matches = builders.len() > offset as usize + max_matches as usize;
    let start = (offset as usize).min(builders.len());
    let end = (start + max_matches as usize).min(builders.len());
    let page: Vec<SessionLogMatch> = builders
        .into_iter()
        .skip(start)
        .take(end - start)
        .map(|b| SessionLogMatch {
            file: b.file,
            line: b.line,
            text: b.text,
            before: b.before,
            after: b.after,
        })
        .collect();
    let next_offset = more_matches.then(|| offset + page.len() as u32);
    let truncated = more_matches || files_truncated || scan_capped || (stopped_early && more_matches);
    Ok(SessionLogSearchResult {
        dir: root.to_string_lossy().into_owned(),
        query: query.to_string(),
        matches: page,
        scanned_files,
        scanned_bytes,
        truncated,
        next_offset,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rabby-session-logs-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn normalize_rejects_traversal_and_non_log_names() {
        assert!(normalize_log_path("local-cmd-s-1.log").is_ok());
        assert_eq!(
            normalize_log_path("group/local-cmd-s-1.2027-01-01.log.gz").unwrap(),
            "group/local-cmd-s-1.2027-01-01.log.gz"
        );
        for bad in [
            "",
            "../x.log",
            "/etc/passwd.log",
            "C:\\x.log",
            "a/../b.log",
            "a.txt",
            ".hidden.log",
        ] {
            assert!(normalize_log_path(bad).is_err(), "expected reject: {bad:?}");
        }
    }

    #[test]
    fn read_tail_normalizes_ansi_and_reports_line_numbers() {
        let root = temp_root("read");
        let content = "line one\r\n\x1b[31mERROR\x1b[0m red\r\n\x1b]0;title\x07line three\r\nfour\r\n";
        std::fs::write(root.join("p-s1.log"), content).unwrap();
        let result = read_session_log(&root, "p-s1.log", Some(2), None).unwrap();
        assert_eq!(result.total_lines, 4);
        assert_eq!(result.line_count, 2);
        assert!(result.truncated);
        assert_eq!(result.lines[0].line, 3);
        assert_eq!(result.lines[0].text, "line three");
        assert_eq!(result.lines[1].text, "four");
        // Raw, unstripped read keeps escape sequences.
        let raw = read_session_log(&root, "p-s1.log", Some(10), Some(false)).unwrap();
        assert!(raw.lines[1].text.contains("\u{1b}[31m"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn list_reports_current_size_of_open_active_log() {
        use std::io::Write;
        let root = temp_root("live-size");
        let path = root.join("p-active.log");
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .unwrap();
        let first = list_session_logs(&root, None);
        assert_eq!(first.files[0].bytes, 0);
        file.write_all(b"first line\nsecond line\n").unwrap();
        file.flush().unwrap();
        let second = list_session_logs(&root, None);
        assert_eq!(second.files[0].bytes, 23);
        drop(file);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn search_matches_with_context_pagination_and_case_rules() {
        let root = temp_root("search");
        std::fs::write(
            root.join("a.log"),
            "alpha\nERROR one\nbeta\ngamma\nERROR two\nomega\nERROR three\n",
        )
        .unwrap();
        let res = search_session_logs(&root, "error", false, None, Some(2), Some(1), None, None).unwrap();
        assert_eq!(res.matches.len(), 2);
        assert_eq!(res.matches[0].line, 2);
        assert_eq!(res.matches[0].text, "ERROR one");
        assert_eq!(res.matches[0].before[0].text, "alpha");
        assert_eq!(res.matches[0].after[0].text, "beta");
        assert_eq!(res.matches[1].line, 5);
        assert!(res.truncated);
        assert_eq!(res.next_offset, Some(2));

        let page2 = search_session_logs(&root, "error", false, None, Some(2), Some(0), Some(2), None).unwrap();
        assert_eq!(page2.matches.len(), 1);
        assert_eq!(page2.matches[0].line, 7);
        assert!(!page2.truncated);
        assert_eq!(page2.next_offset, None);

        let case = search_session_logs(&root, "Error", true, None, None, None, None, None).unwrap();
        assert!(case.matches.is_empty());
    }

    #[test]
    fn search_respects_file_filter_and_ignores_ansi() {
        let root = temp_root("filter");
        std::fs::create_dir_all(root.join("grp")).unwrap();
        std::fs::write(root.join("grp/x.log"), "\x1b[32mREADY\x1b[0m now\n").unwrap();
        std::fs::write(root.join("y.log"), "READY other\n").unwrap();
        let one = search_session_logs(&root, "READY", true, Some("grp/x.log"), None, None, None, None).unwrap();
        assert_eq!(one.matches.len(), 1);
        assert_eq!(one.matches[0].file, "grp/x.log");
        assert_eq!(one.matches[0].text, "READY now");
        let listed = list_session_logs(&root, None);
        assert_eq!(listed.files.len(), 2);
        let missing = search_session_logs(&root, "READY", true, Some("nope.log"), None, None, None, None);
        assert_eq!(missing.unwrap_err().0, "not_found");
        let _ = std::fs::remove_dir_all(&root);
    }
}
