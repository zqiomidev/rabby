//! WebDAV sync tests against a small in-process mock WebDAV server.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rabby_config_sync::{run_sync, SyncError};
use rabby_profile::{SyncConfig, SyncMode, WebDavSyncConfig};

#[derive(Default)]
struct MockState {
    dirs: Vec<String>,
    files: HashMap<String, Vec<u8>>,
    auth: Option<(String, String)>,
    seen_methods: Vec<String>,
}

struct MockWebDav {
    addr: String,
    state: Arc<Mutex<MockState>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockWebDav {
    fn start(auth: Option<(&str, &str)>, initial_dirs: &[&str]) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        listener.set_nonblocking(true).unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(MockState {
            dirs: initial_dirs.iter().map(|s| normalize_path(s)).collect(),
            auth: auth.map(|(u, p)| (u.to_string(), p.to_string())),
            ..MockState::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let state_clone = Arc::clone(&state);
        let stop_clone = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            while !stop_clone.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let state = Arc::clone(&state_clone);
                        thread::spawn(move || {
                            let _ = handle_connection(stream, state);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            addr,
            state,
            stop,
            handle: Some(handle),
        }
    }

    fn path(&self, path: &str) -> String {
        format!("{}{}", self.addr, path)
    }

    fn files(&self) -> HashMap<String, Vec<u8>> {
        self.state.lock().unwrap().files.clone()
    }
}

impl Drop for MockWebDav {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn normalize_path(path: &str) -> String {
    let decoded = percent_decode(path);
    let trimmed = decoded.split(['?', '#']).next().unwrap_or(&decoded);
    let trimmed = trimmed.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

fn parent_dir(path: &str) -> String {
    match path.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(idx) => path[..idx].to_string(),
    }
}

fn find_header<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key.trim().eq_ignore_ascii_case(name) {
            Some(value.trim())
        } else {
            None
        }
    })
}

fn handle_connection(mut stream: TcpStream, state: Arc<Mutex<MockState>>) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            return Ok(());
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(pos) = find_bytes(&buffer, b"\r\n\r\n") {
            break pos;
        }
        if buffer.len() > 64 * 1024 {
            return Ok(());
        }
    };
    let header_text = String::from_utf8_lossy(&buffer[..header_end]).to_string();
    let mut lines = header_text.lines();
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let raw_target = parts.next().unwrap_or("/");
    let path = normalize_path(raw_target);
    let content_length: usize = lines
        .clone()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            if key.trim().eq_ignore_ascii_case("content-length") {
                value.trim().parse().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    let body_start = header_end + 4;
    while buffer.len() < body_start + content_length {
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
    let body = buffer
        .get(body_start..body_start + content_length)
        .unwrap_or(&[])
        .to_vec();

    let mut state_guard = state.lock().unwrap();
    if let Some((user, pass)) = state_guard.auth.clone() {
        let expected = format!("Basic {}", base64_encode(format!("{user}:{pass}").as_bytes()));
        let provided = find_header(&header_text, "authorization").unwrap_or("");
        if provided != expected {
            drop(state_guard);
            write_response(
                &mut stream,
                401,
                "Unauthorized",
                b"",
                &[("WWW-Authenticate", "Basic realm=\"rabby-test\"")],
            )?;
            return Ok(());
        }
    }
    state_guard.seen_methods.push(method.clone());
    let (status, reason, response_body) = match method.as_str() {
        "MKCOL" => {
            if state_guard.dirs.contains(&path) {
                (405, "Method Not Allowed", Vec::new())
            } else if !state_guard.dirs.contains(&parent_dir(&path)) {
                (409, "Conflict", Vec::new())
            } else {
                state_guard.dirs.push(path.clone());
                (201, "Created", Vec::new())
            }
        }
        "PROPFIND" => {
            if !state_guard.dirs.contains(&path) {
                (404, "Not Found", Vec::new())
            } else {
                let prefix = if path == "/" {
                    "/".to_string()
                } else {
                    format!("{path}/")
                };
                let mut hrefs = vec![format!("{}/", path)];
                for name in state_guard.files.keys() {
                    if let Some(rest) = name.strip_prefix(&prefix) {
                        if !rest.contains('/') {
                            let encoded = rest.replace(' ', "%20");
                            hrefs.push(format!("{prefix}{encoded}"));
                        }
                    }
                }
                let mut xml = String::from(
                    "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\">",
                );
                for href in hrefs {
                    xml.push_str(&format!(
                        "<D:response><D:href>{}</D:href></D:response>",
                        xml_escape(&href)
                    ));
                }
                xml.push_str("</D:multistatus>");
                (207, "Multi-Status", xml.into_bytes())
            }
        }
        "GET" => match state_guard.files.get(&path) {
            Some(bytes) => (200, "OK", bytes.clone()),
            None => (404, "Not Found", Vec::new()),
        },
        "PUT" => {
            if !state_guard.dirs.contains(&parent_dir(&path)) {
                (409, "Conflict", Vec::new())
            } else {
                let existed = state_guard.files.insert(path.clone(), body).is_some();
                if existed {
                    (204, "No Content", Vec::new())
                } else {
                    (201, "Created", Vec::new())
                }
            }
        }
        "DELETE" => {
            if state_guard.files.remove(&path).is_some() {
                (204, "No Content", Vec::new())
            } else {
                (404, "Not Found", Vec::new())
            }
        }
        _ => (405, "Method Not Allowed", Vec::new()),
    };
    drop(state_guard);
    write_response(&mut stream, status, reason, &response_body, &[])?;
    Ok(())
}

fn write_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    body: &[u8],
    extra_headers: &[(&str, &str)],
) -> std::io::Result<()> {
    let mut response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (key, value) in extra_headers {
        response.push_str(&format!("{key}: {value}\r\n"));
    }
    response.push_str("\r\n");
    stream.write_all(response.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((hi << 4) | lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn minimal_profile(id: &str) -> String {
    format!("schema_version: 1\nid: {id}\nkind: terminal\nname: {id}\n")
}

fn webdav_config(url: &str, username: Option<&str>, remote_path: Option<&str>) -> SyncConfig {
    SyncConfig {
        enabled: true,
        mode: SyncMode::Webdav,
        folder: None,
        webdav: Some(WebDavSyncConfig {
            url: url.to_string(),
            username: username.map(|s| s.to_string()),
            remote_path: remote_path.map(|s| s.to_string()),
            password_secret: Some("secret://sync/webdav/password".to_string()),
        }),
        ..SyncConfig::default()
    }
}

fn assert_err(result: Result<rabby_config_sync::SyncReport, SyncError>, code: &str) -> SyncError {
    let err = result.expect_err("expected sync error");
    assert_eq!(err.code, code, "unexpected error: {err}");
    err
}

#[test]
fn webdav_roundtrip_auth_remote_dir_and_deletions() {
    let server = MockWebDav::start(Some(("alice", "s3cret-pass")), &["/", "/dav"]);
    let profiles = tempfile::tempdir().unwrap();
    fs::write(profiles.path().join("global.yaml"), minimal_profile("global")).unwrap();
    fs::write(profiles.path().join("my work.yaml"), minimal_profile("my work")).unwrap();
    let config = webdav_config(&server.path("/dav"), Some("alice"), Some("rabby/configs/"));
    let base = "/dav/rabby/configs";

    // First sync uploads Profiles + manifest and creates the remote path chain.
    let report = run_sync(profiles.path(), &config, Some("s3cret-pass")).unwrap();
    assert_eq!(report.uploaded, 2);
    let files = server.files();
    assert!(files.contains_key(&format!("{base}/global.yaml")));
    assert!(files.contains_key(&format!("{base}/my work.yaml")));
    assert!(files.contains_key(&format!("{base}/.rabby-sync-manifest.json")));
    // Password never appears in any remote file (manifest only hashes).
    for bytes in files.values() {
        assert!(!String::from_utf8_lossy(bytes).contains("s3cret-pass"));
    }

    // No-op second run.
    let report = run_sync(profiles.path(), &config, Some("s3cret-pass")).unwrap();
    assert_eq!((report.uploaded, report.downloaded), (0, 0));

    // Remote edit downloads.
    server
        .state
        .lock()
        .unwrap()
        .files
        .insert(format!("{base}/global.yaml"), minimal_profile("remote-edit").into_bytes());
    let report = run_sync(profiles.path(), &config, Some("s3cret-pass")).unwrap();
    assert_eq!(report.downloaded, 1);
    assert_eq!(
        fs::read_to_string(profiles.path().join("global.yaml")).unwrap(),
        minimal_profile("remote-edit")
    );

    // Local new file uploads.
    fs::write(profiles.path().join("extra.yaml"), minimal_profile("extra")).unwrap();
    let report = run_sync(profiles.path(), &config, Some("s3cret-pass")).unwrap();
    assert_eq!(report.uploaded, 1);
    assert!(server.files().contains_key(&format!("{base}/extra.yaml")));

    // Local deletion deletes remote when unchanged.
    fs::remove_file(profiles.path().join("extra.yaml")).unwrap();
    let report = run_sync(profiles.path(), &config, Some("s3cret-pass")).unwrap();
    assert_eq!(report.deleted_remote, 1);
    assert!(!server.files().contains_key(&format!("{base}/extra.yaml")));

    // Remote deletion deletes local when unchanged.
    server.state.lock().unwrap().files.remove(&format!("{base}/my work.yaml"));
    let report = run_sync(profiles.path(), &config, Some("s3cret-pass")).unwrap();
    assert_eq!(report.deleted_local, 1);
    assert!(!profiles.path().join("my work.yaml").exists());
}

#[test]
fn webdav_auth_and_configuration_errors_are_structured_and_non_destructive() {
    let server = MockWebDav::start(Some(("alice", "s3cret-pass")), &["/", "/dav"]);
    let profiles = tempfile::tempdir().unwrap();
    fs::write(profiles.path().join("global.yaml"), minimal_profile("local")).unwrap();
    let config = webdav_config(&server.path("/dav"), Some("alice"), None);

    // Missing password.
    assert_err(run_sync(profiles.path(), &config, None), "sync_password_missing");

    // Wrong password: structured auth error, no local changes, no upload.
    let err = assert_err(
        run_sync(profiles.path(), &config, Some("wrong-pass-value")),
        "sync_auth_failed",
    );
    assert!(!err.message.contains("wrong-pass-value"));
    assert!(server.files().is_empty());
    assert_eq!(
        fs::read_to_string(profiles.path().join("global.yaml")).unwrap(),
        minimal_profile("local")
    );

    // Invalid URL / embedded credentials rejected before any network call.
    let err = assert_err(
        run_sync(
            profiles.path(),
            &webdav_config("http://user:pass@127.0.0.1:1/dav", None, None),
            None,
        ),
        "sync_invalid_config",
    );
    assert!(!err.message.contains("pass"));

    // Unreachable endpoint maps to a network error without touching local files.
    let err = assert_err(
        run_sync(
            profiles.path(),
            &webdav_config("http://127.0.0.1:1/dav", None, None),
            None,
        ),
        "sync_network_error",
    );
    assert_eq!(err.code, "sync_network_error");
    assert_eq!(
        fs::read_to_string(profiles.path().join("global.yaml")).unwrap(),
        minimal_profile("local")
    );
}

#[test]
fn webdav_blocks_plaintext_secret_and_conflict() {
    let server = MockWebDav::start(None, &["/", "/dav"]);
    let profiles = tempfile::tempdir().unwrap();
    fs::write(profiles.path().join("global.yaml"), minimal_profile("global")).unwrap();
    let config = webdav_config(&server.path("/dav"), None, Some("configs"));
    let base = "/dav/configs";

    run_sync(profiles.path(), &config, None).unwrap();

    // Both sides modified differently -> conflict; neither side overwritten.
    fs::write(
        profiles.path().join("global.yaml"),
        minimal_profile("local-change"),
    )
    .unwrap();
    server.state.lock().unwrap().files.insert(
        format!("{base}/global.yaml"),
        minimal_profile("remote-change").into_bytes(),
    );
    let report = run_sync(profiles.path(), &config, None).unwrap();
    assert_eq!(report.conflicts.len(), 1);
    assert_eq!(report.conflicts[0].file, "global.yaml");
    assert_eq!(
        fs::read_to_string(profiles.path().join("global.yaml")).unwrap(),
        minimal_profile("local-change")
    );
    assert_eq!(
        String::from_utf8(server.files()[&format!("{base}/global.yaml")].clone()).unwrap(),
        minimal_profile("remote-change")
    );

    // Remote plaintext secret blocks the sync without downloading it.
    server.state.lock().unwrap().files.insert(
        format!("{base}/leak.yaml"),
        "schema_version: 1\nid: leak\nkind: terminal\nsecrets:\n  token: plaintext-remote-secret\n"
            .as_bytes()
            .to_vec(),
    );
    let err = assert_err(run_sync(profiles.path(), &config, None), "sync_plaintext_secret");
    assert!(!err.message.contains("plaintext-remote-secret"));
    assert!(err.message.contains("leak.yaml"));
    assert!(!profiles.path().join("leak.yaml").exists());

    // Plaintext secret locally blocks upload too.
    fs::remove_file(profiles.path().join("global.yaml")).unwrap();
    fs::write(
        profiles.path().join("global.yaml"),
        "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  http:\n    auth:\n      token_secret: local-plaintext-token\n",
    )
    .unwrap();
    let err = assert_err(run_sync(profiles.path(), &config, None), "sync_plaintext_secret");
    assert!(!err.message.contains("local-plaintext-token"));
}

#[test]
fn webdav_remote_dir_missing_when_base_path_absent() {
    let server = MockWebDav::start(None, &["/"]);
    let profiles = tempfile::tempdir().unwrap();
    fs::write(profiles.path().join("global.yaml"), minimal_profile("global")).unwrap();
    // /dav is created automatically by MKCOL chain; verify sync succeeds.
    let config = webdav_config(&server.path("/dav"), None, Some("nested/path"));
    let report = run_sync(profiles.path(), &config, None).unwrap();
    assert_eq!(report.uploaded, 1);
    assert!(server
        .files()
        .contains_key("/dav/nested/path/global.yaml"));
}
