//! GitHub Releases API requests via the system `curl` binary.
//!
//! The GUI already relies on `curl` for HTTP(S) (Windows 11 ships it and the
//! previous update check used the same approach), avoiding a heavy HTTP/TLS
//! dependency in the GUI crate. Requests are public, read-only and always
//! target `api.github.com`; no tokens are sent or logged.

use std::fs;
use std::path::Path;
use std::time::Duration;

use super::{curl_programs, unique_temp_path};

/// Result of one conditional GET request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchOutcome {
    Modified { body: String, etag: Option<String> },
    NotModified,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// Neither `curl.exe` nor `curl` could be executed.
    CurlUnavailable,
    /// curl exited with a non-zero status (network/HTTP failure).
    CommandFailed(Option<i32>),
    /// Unexpected or error HTTP status code.
    HttpStatus(u16),
    /// Response exceeded the safety cap.
    TooLarge,
    /// Response body could not be read/decoded.
    InvalidResponse,
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CurlUnavailable => write!(f, "curl unavailable"),
            Self::CommandFailed(Some(code)) => write!(f, "curl exit {code}"),
            Self::CommandFailed(None) => write!(f, "curl terminated"),
            Self::HttpStatus(status) => write!(f, "HTTP status {status}"),
            Self::TooLarge => write!(f, "response too large"),
            Self::InvalidResponse => write!(f, "invalid response"),
        }
    }
}

const MAX_RESPONSE_BYTES: u64 = 2 * 1024 * 1024;

/// GitHub Releases API URL for the configured repository (newest 30 releases,
/// including pre-releases which are filtered by SemVer channel in
/// [`super::release::parse_releases`]).
pub fn releases_api_url(repo_slug: &str) -> String {
    format!("https://api.github.com/repos/{repo_slug}/releases?per_page=30")
}

/// Extract an ETag header value from raw HTTP response headers.
pub fn parse_etag_header(headers: &str) -> Option<String> {
    let mut found = None;
    for line in headers.lines() {
        let line = line.trim_end_matches('\r');
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("etag") {
                let value = value.trim();
                if !value.is_empty() {
                    found = Some(value.to_string());
                }
            }
        }
    }
    found
}

/// Perform a GET request against `url`, optionally conditional on `etag`, using
/// `curl` and writing scratch files under `temp_dir`.
pub fn fetch_url(
    url: &str,
    etag: Option<&str>,
    timeout: Duration,
    temp_dir: &Path,
) -> Result<FetchOutcome, FetchError> {
    if url.trim().is_empty() {
        return Err(FetchError::InvalidResponse);
    }
    fs::create_dir_all(temp_dir).map_err(|_| FetchError::InvalidResponse)?;
    let headers_path = unique_temp_path(temp_dir, "fetch-headers", "txt");
    let body_path = unique_temp_path(temp_dir, "fetch-body", "json");
    let max_time = timeout.as_secs().max(1).to_string();
    let result = (|| {
        let mut last_error = FetchError::CurlUnavailable;
        for program in curl_programs() {
            let mut cmd = std::process::Command::new(program);
            cmd.args([
                "-sS",
                "-L",
                "--max-time",
                &max_time,
                "--connect-timeout",
                "10",
                "-D",
            ])
            .arg(&headers_path)
            .arg("-o")
            .arg(&body_path)
            .arg("-w")
            .arg("%{http_code}")
            .arg("-H")
            .arg(format!("User-Agent: {}", rabby_brand::USER_AGENT))
            .arg("-H")
            .arg("Accept: application/vnd.github+json");
            if let Some(etag) = etag.map(str::trim).filter(|value| !value.is_empty()) {
                cmd.arg("-H").arg(format!("If-None-Match: {etag}"));
            }
            cmd.arg(url);
            cmd.stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                cmd.creation_flags(CREATE_NO_WINDOW);
            }
            let output = match cmd.output() {
                Ok(output) => output,
                Err(error) => {
                    last_error = if error.kind() == std::io::ErrorKind::NotFound {
                        FetchError::CurlUnavailable
                    } else {
                        FetchError::CommandFailed(None)
                    };
                    continue;
                }
            };
            if !output.status.success() {
                return Err(FetchError::CommandFailed(output.status.code()));
            }
            let status_text = String::from_utf8_lossy(&output.stdout);
            let status = status_text.trim().parse::<u16>().map_err(|_| FetchError::InvalidResponse)?;
            match status {
                200 => {
                    let size = fs::metadata(&body_path)
                        .map(|meta| meta.len())
                        .unwrap_or(0);
                    if size > MAX_RESPONSE_BYTES {
                        return Err(FetchError::TooLarge);
                    }
                    let body = fs::read_to_string(&body_path)
                        .map_err(|_| FetchError::InvalidResponse)?;
                    let headers = fs::read_to_string(&headers_path).unwrap_or_default();
                    return Ok(FetchOutcome::Modified {
                        body,
                        etag: parse_etag_header(&headers),
                    });
                }
                304 => return Ok(FetchOutcome::NotModified),
                other => return Err(FetchError::HttpStatus(other)),
            }
        }
        Err(last_error)
    })();
    let _ = fs::remove_file(&headers_path);
    let _ = fs::remove_file(&body_path);
    result
}

/// Fetch the repository release list using the system `curl` binary.
pub fn fetch_releases(
    repo_slug: &str,
    etag: Option<&str>,
    timeout: Duration,
    temp_dir: &Path,
) -> Result<FetchOutcome, FetchError> {
    fetch_url(&releases_api_url(repo_slug), etag, timeout, temp_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    fn spawn_http_server(responses: Vec<(u16, String)>) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                // Read the request headers so curl can finish writing.
                let mut buf = [0u8; 4096];
                let mut request = Vec::new();
                loop {
                    match stream.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            request.extend_from_slice(&buf[..n]);
                            if request.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                let reason = if status == 200 { "OK" } else if status == 304 { "Not Modified" } else { "Error" };
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nETag: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    "\"etag-123\"",
                    body
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        (format!("http://{}", addr), handle)
    }

    #[test]
    fn url_and_etag_parsing() {
        assert_eq!(
            releases_api_url("zqiomidev/rabby"),
            "https://api.github.com/repos/zqiomidev/rabby/releases?per_page=30"
        );
        let headers = "HTTP/1.1 200 OK\r\nEtag: W/\"abc123\"\r\nX-Other: 1\r\n\r\n";
        assert_eq!(parse_etag_header(headers).as_deref(), Some("W/\"abc123\""));
        assert_eq!(parse_etag_header("HTTP/1.1 304\r\n\r\n"), None);
        assert_eq!(
            parse_etag_header("ETAG:   \"x\"  \r\n"),
            Some("\"x\"".to_string())
        );
    }

    #[test]
    fn fetches_body_and_etag_and_handles_not_modified_and_http_errors() {
        let (base, handle) = spawn_http_server(vec![
            (200, r#"[{"tag_name":"v0.2.0"}]"#.to_string()),
            (304, String::new()),
            (404, "{}".to_string()),
        ]);
        let tmp = tempfile::tempdir().unwrap();
        let modified = fetch_url(
            &format!("{base}/releases"),
            Some("\"old\""),
            Duration::from_secs(5),
            tmp.path(),
        )
        .unwrap();
        match modified {
            FetchOutcome::Modified { body, etag } => {
                assert!(body.contains("v0.2.0"));
                assert_eq!(etag.as_deref(), Some("\"etag-123\""));
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
        assert_eq!(
            fetch_url(&format!("{base}/releases"), Some("\"etag-123\""), Duration::from_secs(5), tmp.path())
                .unwrap(),
            FetchOutcome::NotModified
        );
        assert_eq!(
            fetch_url(&format!("{base}/releases"), None, Duration::from_secs(5), tmp.path())
                .unwrap_err(),
            FetchError::HttpStatus(404)
        );
        handle.join().unwrap();
        // Scratch files are removed after each request.
        let leftover: Vec<_> = fs::read_dir(tmp.path()).unwrap().collect();
        assert!(leftover.is_empty(), "temp files leaked: {leftover:?}");
    }

    #[test]
    fn unreachable_url_fails_cleanly_without_leaking_files() {
        let tmp = tempfile::tempdir().unwrap();
        let err = fetch_url(
            "http://127.0.0.1:1/unreachable",
            None,
            Duration::from_secs(2),
            tmp.path(),
        )
        .unwrap_err();
        assert!(matches!(err, FetchError::CommandFailed(_)));
        let leftover: Vec<_> = fs::read_dir(tmp.path()).unwrap().collect();
        assert!(leftover.is_empty());
    }
}
