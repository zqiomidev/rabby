//! Release asset download with progress/cancellation and SHA-256 verification.
//!
//! Downloads run in a background thread (never on the GPUI main thread) using
//! the system `curl` binary. The checksum list (`SHA256SUMS.txt`) from the same
//! release is fetched first; an asset is never handed to the installer unless
//! its SHA-256 matches.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::release::{expected_sha256, parse_sha256sums, DownloadTarget};
use super::{curl_programs, unique_temp_path};

/// Progress/stage notification sent from the download worker thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadNotice {
    Progress { downloaded: u64, total: Option<u64> },
    Verifying,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadError {
    Cancelled,
    /// Network / curl / IO failure.
    Failed(String),
    /// The checksum list downloaded from the release is missing or malformed.
    ChecksumMissing,
    /// The downloaded artifact's SHA-256 did not match the release checksum.
    ChecksumMismatch { expected: String, actual: String },
}

impl DownloadError {
    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled)
    }
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => write!(f, "download cancelled"),
            Self::Failed(reason) => write!(f, "download failed: {reason}"),
            Self::ChecksumMissing => write!(f, "release checksum entry missing"),
            Self::ChecksumMismatch { expected, actual } => {
                write!(f, "checksum mismatch (expected {expected}, got {actual})")
            }
        }
    }
}

impl std::error::Error for DownloadError {}

/// Result of a verified download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadedArtifact {
    pub path: PathBuf,
    pub file_name: String,
    pub sha256: String,
}

/// Compute the lower-case hex SHA-256 of a file using streaming IO.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Verify a file against a 64-hex SHA-256 string (case-insensitive).
pub fn verify_sha256_file(path: &Path, expected: &str) -> Result<String, DownloadError> {
    let expected = expected.trim().to_ascii_lowercase();
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(DownloadError::ChecksumMissing);
    }
    let actual = sha256_file(path).map_err(|err| DownloadError::Failed(err.to_string()))?;
    if actual == expected {
        Ok(actual)
    } else {
        Err(DownloadError::ChecksumMismatch { expected, actual })
    }
}

fn curl_progress_interval() -> Duration {
    Duration::from_millis(80)
}

/// Download a URL to `dest` with cancellable progress polling.
///
/// `on_curl_start` is only used internally; tests call this function directly
/// with local HTTP URLs. Production callers obtain URLs from validated
/// [`DownloadTarget`]s.
pub fn download_to_file(
    url: &str,
    dest: &Path,
    expected_size: u64,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<(), DownloadError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(DownloadError::Cancelled);
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|err| DownloadError::Failed(err.to_string()))?;
    }
    let _ = fs::remove_file(dest);
    let total = (expected_size > 0).then_some(expected_size);
    let mut last_error = DownloadError::Failed("curl unavailable".into());
    for program in curl_programs() {
        let mut cmd = std::process::Command::new(program);
        cmd.args([
            "-sS",
            "-L",
            "--fail",
            "--max-time",
            "600",
            "--connect-timeout",
            "20",
            "--output",
        ])
        .arg(dest)
        .arg("-H")
        .arg(format!("User-Agent: {}", rabby_brand::USER_AGENT))
        .arg("-H")
        .arg("Accept: application/octet-stream")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(error) => {
                last_error = DownloadError::Failed(error.to_string());
                continue;
            }
        };
        on_progress(0, total);
        let mut last_reported = 0u64;
        let mut last_emit = Instant::now()
            .checked_sub(curl_progress_interval())
            .unwrap_or_else(Instant::now);
        let status = loop {
            if cancel.load(Ordering::SeqCst) {
                let _ = child.kill();
                let _ = child.wait();
                let _ = fs::remove_file(dest);
                return Err(DownloadError::Cancelled);
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    let downloaded = fs::metadata(dest).map(|meta| meta.len()).unwrap_or(0);
                    if downloaded != last_reported
                        && last_emit.elapsed() >= curl_progress_interval()
                    {
                        last_reported = downloaded;
                        last_emit = Instant::now();
                        on_progress(downloaded, total);
                    }
                    std::thread::sleep(Duration::from_millis(40));
                }
                Err(error) => {
                    last_error = DownloadError::Failed(error.to_string());
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = fs::remove_file(dest);
                    return Err(last_error);
                }
            }
        };
        if status.success() {
            let downloaded = fs::metadata(dest).map(|meta| meta.len()).unwrap_or(0);
            on_progress(downloaded, total.or(Some(downloaded)));
            return Ok(());
        }
        let _ = fs::remove_file(dest);
        last_error = DownloadError::Failed(format!(
            "curl exit {}",
            status.code().unwrap_or(-1)
        ));
    }
    Err(last_error)
}

/// Download a small text file (checksum list) with a size cap.
fn download_small_text(
    url: &str,
    cancel: &AtomicBool,
    temp_dir: &Path,
    max_bytes: u64,
) -> Result<String, DownloadError> {
    fs::create_dir_all(temp_dir).map_err(|err| DownloadError::Failed(err.to_string()))?;
    let path = unique_temp_path(temp_dir, "checksums", "txt");
    let result = (|| {
        download_to_file(url, &path, 0, cancel, |_, _| {})?;
        let size = fs::metadata(&path)
            .map(|meta| meta.len())
            .map_err(|err| DownloadError::Failed(err.to_string()))?;
        if size > max_bytes {
            return Err(DownloadError::Failed("checksum file too large".into()));
        }
        fs::read_to_string(&path).map_err(|err| DownloadError::Failed(err.to_string()))
    })();
    let _ = fs::remove_file(&path);
    result
}

/// Download the release checksum list, fetch the target asset to the updates
/// cache dir, and verify its SHA-256. On any failure or cancellation the
/// partial/complete artifact is removed and never returned.
pub fn download_and_verify(
    target: &DownloadTarget,
    updates_dir: &Path,
    cancel: &AtomicBool,
    mut notify: impl FnMut(DownloadNotice),
) -> Result<DownloadedArtifact, DownloadError> {
    fs::create_dir_all(updates_dir).map_err(|err| DownloadError::Failed(err.to_string()))?;
    if cancel.load(Ordering::SeqCst) {
        return Err(DownloadError::Cancelled);
    }
    let checksums_text = download_small_text(
        &target.checksum_asset.url,
        cancel,
        updates_dir,
        1024 * 1024,
    )?;
    let checksums = parse_sha256sums(&checksums_text);
    let expected = expected_sha256(&checksums, &target.file_name).ok_or(DownloadError::ChecksumMissing)?;

    let final_path = updates_dir.join(&target.file_name);
    let part_path = updates_dir.join(format!("{}.part", target.file_name));
    let _ = fs::remove_file(&final_path);
    let _ = fs::remove_file(&part_path);
    let result = (|| {
        download_to_file(
            &target.asset.url,
            &part_path,
            target.asset.size,
            cancel,
            |downloaded, total| {
                notify(DownloadNotice::Progress { downloaded, total });
            },
        )?;
        if cancel.load(Ordering::SeqCst) {
            return Err(DownloadError::Cancelled);
        }
        if !part_path.is_file() {
            return Err(DownloadError::Failed("downloaded file missing".into()));
        }
        fs::rename(&part_path, &final_path)
            .map_err(|err| DownloadError::Failed(err.to_string()))?;
        notify(DownloadNotice::Verifying);
        verify_sha256_file(&final_path, &expected)
    })();
    match result {
        Ok(actual) => Ok(DownloadedArtifact {
            path: final_path,
            file_name: target.file_name.clone(),
            sha256: actual,
        }),
        Err(error) => {
            let _ = fs::remove_file(&part_path);
            let _ = fs::remove_file(&final_path);
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::release::{ArtifactKind, ReleaseAsset};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::thread;

    struct TestServer {
        base: String,
        handle: Option<thread::JoinHandle<()>>,
        stop: Arc<AtomicBool>,
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn spawn_server(routes: Vec<(String, Vec<u8>, u16)>) -> TestServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            while !stop_flag.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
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
                        let request_line = String::from_utf8_lossy(&request);
                        let path = request_line
                            .lines()
                            .next()
                            .and_then(|line| line.split_whitespace().nth(1))
                            .unwrap_or("/");
                        let (status, body) = routes
                            .iter()
                            .find(|(route, _, _)| route == path)
                            .map(|(_, body, status)| (*status, body.clone()))
                            .unwrap_or((404, Vec::new()));
                        let reason = match status {
                            200 => "OK",
                            404 => "Not Found",
                            _ => "Error",
                        };
                        let head = format!(
                            "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(head.as_bytes());
                        let _ = stream.write_all(&body);
                        let _ = stream.flush();
                    }
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        TestServer {
            base: format!("http://{}", addr),
            handle: Some(handle),
            stop,
        }
    }

    #[test]
    fn sha256_file_matches_known_vector_and_verifies() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hello.txt");
        fs::write(&path, b"hello").unwrap();
        let hash = sha256_file(&path).unwrap();
        assert_eq!(
            hash,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        assert_eq!(verify_sha256_file(&path, &hash.to_uppercase()).unwrap(), hash);
        let err = verify_sha256_file(&path, &"0".repeat(64)).unwrap_err();
        assert!(matches!(err, DownloadError::ChecksumMismatch { .. }));
        assert_eq!(
            verify_sha256_file(&path, "not-a-hash").unwrap_err(),
            DownloadError::ChecksumMissing
        );
    }

    #[test]
    fn download_to_file_reports_progress_and_removes_partial_on_failure() {
        let payload = vec![b'x'; 128 * 1024];
        let server = spawn_server(vec![
            ("/ok".into(), payload.clone(), 200),
            ("/missing".into(), Vec::new(), 404),
        ]);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("asset.bin");
        let cancel = AtomicBool::new(false);
        let mut last = (0u64, None);
        download_to_file(
            &format!("{}/ok", server.base),
            &dest,
            payload.len() as u64,
            &cancel,
            |done, total| last = (done, total),
        )
        .unwrap();
        assert_eq!(fs::read(&dest).unwrap(), payload);
        assert_eq!(last.0, payload.len() as u64);
        assert_eq!(last.1, Some(payload.len() as u64));

        let missing = dir.path().join("missing.bin");
        let err = download_to_file(
            &format!("{}/missing", server.base),
            &missing,
            10,
            &cancel,
            |_, _| {},
        )
        .unwrap_err();
        assert!(matches!(err, DownloadError::Failed(_)));
        assert!(!missing.exists());
    }

    #[test]
    fn download_cancels_before_start_and_removes_partial_file() {
        let server = spawn_server(vec![("/ok".into(), vec![b'y'; 4096], 200)]);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("cancelled.bin");
        let cancel = AtomicBool::new(true);
        let err = download_to_file(
            &format!("{}/ok", server.base),
            &dest,
            4096,
            &cancel,
            |_, _| {},
        )
        .unwrap_err();
        assert_eq!(err, DownloadError::Cancelled);
        assert!(!dest.exists());

        // Cancel triggered from the progress callback mid-download.
        let payload = vec![b'z'; 2 * 1024 * 1024];
        let server = spawn_server(vec![("/big".into(), payload, 200)]);
        let cancel = AtomicBool::new(false);
        let err = download_to_file(
            &format!("{}/big", server.base),
            &dest,
            2 * 1024 * 1024,
            &cancel,
            |downloaded, _| {
                if downloaded > 0 {
                    cancel.store(true, Ordering::SeqCst);
                }
            },
        );
        // The server writes the response quickly, so the download may complete
        // before the poll observes the flag; both outcomes are valid but a
        // cancelled result must not leave a partial file behind.
        match err {
            Ok(()) => assert_eq!(fs::metadata(&dest).unwrap().len(), 2 * 1024 * 1024),
            Err(DownloadError::Cancelled) => assert!(!dest.exists()),
            other => panic!("unexpected result: {other:?}"),
        }
    }

    #[test]
    fn download_and_verify_succeeds_and_rejects_checksum_mismatch() {
        let payload = vec![b'q'; 30_000];
        let hash = {
            let mut hasher = Sha256::new();
            hasher.update(&payload);
            format!("{:x}", hasher.finalize())
        };
        let good_sums = format!("{hash}  Rabby-0.2.0-windows-x64-setup.exe\n");
        let server = spawn_server(vec![
            ("/SHA256SUMS.txt".into(), good_sums.clone().into_bytes(), 200),
            ("/asset.exe".into(), payload.clone(), 200),
        ]);
        let target = DownloadTarget {
            kind: ArtifactKind::Installer,
            asset: ReleaseAsset {
                name: "Rabby-0.2.0-windows-x64-setup.exe".into(),
                url: format!("{}/asset.exe", server.base),
                size: payload.len() as u64,
            },
            checksum_asset: ReleaseAsset {
                name: "SHA256SUMS.txt".into(),
                url: format!("{}/SHA256SUMS.txt", server.base),
                size: 0,
            },
            file_name: "Rabby-0.2.0-windows-x64-setup.exe".into(),
        };
        let dir = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        let mut notices = Vec::new();
        let artifact = download_and_verify(&target, dir.path(), &cancel, |notice| {
            notices.push(notice);
        })
        .unwrap();
        assert_eq!(artifact.path, dir.path().join("Rabby-0.2.0-windows-x64-setup.exe"));
        assert_eq!(artifact.sha256, hash);
        assert!(notices.iter().any(|n| matches!(n, DownloadNotice::Verifying)));
        assert!(notices.iter().any(|n| matches!(
            n,
            DownloadNotice::Progress { downloaded, total: Some(_) } if *downloaded > 0
        )));

        // Wrong checksum: file must be removed and install refused.
        let bad_sums = format!("{}  Rabby-0.2.0-windows-x64-setup.exe\n", "0".repeat(64));
        let server = spawn_server(vec![
            ("/SHA256SUMS.txt".into(), bad_sums.into_bytes(), 200),
            ("/asset.exe".into(), payload.clone(), 200),
        ]);
        let bad_target = DownloadTarget {
            asset: ReleaseAsset {
                name: target.asset.name.clone(),
                url: format!("{}/asset.exe", server.base),
                size: payload.len() as u64,
            },
            checksum_asset: ReleaseAsset {
                name: "SHA256SUMS.txt".into(),
                url: format!("{}/SHA256SUMS.txt", server.base),
                size: 0,
            },
            ..target.clone()
        };
        let dir2 = tempfile::tempdir().unwrap();
        let err = download_and_verify(&bad_target, dir2.path(), &cancel, |_| {}).unwrap_err();
        assert!(matches!(err, DownloadError::ChecksumMismatch { .. }));
        assert!(!dir2.path().join("Rabby-0.2.0-windows-x64-setup.exe").exists());
        let leftovers: Vec<_> = fs::read_dir(dir2.path()).unwrap().collect();
        assert!(leftovers.is_empty(), "partial files leaked: {leftovers:?}");

        // Checksum list without an entry for the asset: refuse before download.
        let missing_entry_sums = format!("{}  other.exe\n", "1".repeat(64));
        let server = spawn_server(vec![("/SHA256SUMS.txt".into(), missing_entry_sums.into_bytes(), 200)]);
        let missing_target = DownloadTarget {
            asset: ReleaseAsset {
                name: target.asset.name.clone(),
                url: format!("{}/asset.exe", server.base),
                size: 10,
            },
            checksum_asset: ReleaseAsset {
                name: "SHA256SUMS.txt".into(),
                url: format!("{}/SHA256SUMS.txt", server.base),
                size: 0,
            },
            ..target.clone()
        };
        let dir3 = tempfile::tempdir().unwrap();
        let err = download_and_verify(&missing_target, dir3.path(), &cancel, |_| {}).unwrap_err();
        assert_eq!(err, DownloadError::ChecksumMissing);
        assert!(fs::read_dir(dir3.path()).unwrap().next().is_none());
    }
}
