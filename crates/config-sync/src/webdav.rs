//! WebDAV backend (HTTP/HTTPS + Basic auth, Rustls TLS).
//!
//! Supports the operations needed by config sync: PROPFIND list, GET
//! download, PUT upload, DELETE delete and MKCOL directory creation. The
//! password is only kept in memory for Basic auth and is never included in
//! errors or logs.

use std::collections::BTreeSet;
use std::time::Duration;

use rabby_profile::{validate_sync_remote_path, validate_sync_webdav_url};
use reqwest::blocking::{Client, Response};
use reqwest::header::{HeaderValue, CONTENT_TYPE};
use reqwest::{Method, StatusCode, Url};

use crate::folder::RemoteBackend;
use crate::{SyncError, MANIFEST_FILE, MAX_SYNC_FILE_BYTES};

struct Auth {
    username: String,
    password: String,
}

pub(crate) struct WebDavBackend {
    client: Client,
    base: Url,
    remote_segments: Vec<String>,
    auth: Option<Auth>,
}

impl WebDavBackend {
    pub fn new(
        url: &str,
        username: Option<&str>,
        remote_path: Option<&str>,
        password: Option<&str>,
    ) -> Result<Self, SyncError> {
        let url = url.trim();
        validate_sync_webdav_url(url).map_err(SyncError::invalid_config)?;
        let base = Url::parse(url).map_err(|_| {
            SyncError::invalid_config("sync.webdav.url is not a valid HTTP(S) URL")
        })?;
        if base.scheme() != "http" && base.scheme() != "https" {
            return Err(SyncError::invalid_config(
                "sync.webdav.url must use http:// or https://",
            ));
        }
        if !base.username().is_empty() || base.password().is_some() {
            return Err(SyncError::invalid_config(
                "do not embed credentials in sync.webdav.url; use the username and keychain password fields",
            ));
        }
        let remote_raw = remote_path.unwrap_or("").trim();
        validate_sync_remote_path(remote_raw).map_err(|reason| {
            SyncError::invalid_config(format!("sync.webdav.remote_path is invalid: {reason}"))
        })?;
        let remote_segments: Vec<String> = remote_raw
            .trim_matches('/')
            .split('/')
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .collect();
        let username = username.unwrap_or("").trim();
        let password = password.unwrap_or("");
        let auth = if username.is_empty() {
            None
        } else if password.is_empty() {
            return Err(SyncError::new(
                "sync_password_missing",
                "WebDAV password is not configured; enter it in Settings > Config Sync (stored in the system keychain)",
            ));
        } else {
            Some(Auth {
                username: username.to_string(),
                password: password.to_string(),
            })
        };
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()
            .map_err(|_| {
                SyncError::new(
                    "sync_network_error",
                    "failed to initialize WebDAV HTTP client",
                )
            })?;
        let backend = Self {
            client,
            base,
            remote_segments,
            auth,
        };
        backend.ensure_remote_dir()?;
        Ok(backend)
    }

    fn origin_base(&self) -> Result<Url, SyncError> {
        let mut url = self.base.clone();
        url.set_query(None);
        url.set_fragment(None);
        url.set_path("/");
        Ok(url)
    }

    /// Host-relative path segments of the configured base URL.
    fn base_segments(&self) -> Vec<String> {
        self.base
            .path_segments()
            .map(|segments| {
                segments
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn url_for_segments(&self, segments: &[String], trailing_slash: bool) -> Result<Url, SyncError> {
        let mut url = self.origin_base()?;
        {
            let mut path = url.path_segments_mut().map_err(|_| {
                SyncError::invalid_config("sync.webdav.url cannot be used as a base URL")
            })?;
            for segment in segments {
                path.push(segment);
            }
            if trailing_slash {
                path.push("");
            }
        }
        Ok(url)
    }

    fn dir_url(&self) -> Result<Url, SyncError> {
        let mut segments = self.base_segments();
        segments.extend(self.remote_segments.iter().cloned());
        self.url_for_segments(&segments, true)
    }

    fn file_url(&self, name: &str) -> Result<Url, SyncError> {
        let mut segments = self.base_segments();
        segments.extend(self.remote_segments.iter().cloned());
        segments.push(name.to_string());
        self.url_for_segments(&segments, false)
    }

    fn send(
        &self,
        method: Method,
        url: Url,
        body: Option<Vec<u8>>,
        depth: Option<&'static str>,
    ) -> Result<Response, SyncError> {
        let mut request = self.client.request(method, url);
        if let Some(auth) = &self.auth {
            request = request.basic_auth(&auth.username, Some(&auth.password));
        }
        if let Some(depth) = depth {
            request = request.header("depth", depth);
        }
        if let Some(body) = body {
            request = request
                .header(CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"))
                .body(body);
        }
        request.send().map_err(|e| {
            let reason = if e.is_timeout() {
                "request timed out"
            } else if e.is_connect() {
                "connection failed"
            } else {
                "network/TLS error"
            };
            SyncError::new(
                "sync_network_error",
                format!("WebDAV request failed: {reason}"),
            )
        })
    }

    fn status_error(&self, status: StatusCode, action: &str) -> SyncError {
        match status.as_u16() {
            401 | 403 => SyncError::new(
                "sync_auth_failed",
                format!("WebDAV authentication failed (HTTP {})", status.as_u16()),
            ),
            404 => SyncError::new(
                "sync_remote_not_found",
                format!("WebDAV {action} failed: remote path was not found (HTTP 404)"),
            ),
            _ => SyncError::new(
                "sync_remote_error",
                format!("WebDAV {action} failed with HTTP {}", status.as_u16()),
            ),
        }
    }

    /// Create the remote directory chain if it does not exist yet.
    fn ensure_remote_dir(&self) -> Result<(), SyncError> {
        let mkcol = Method::from_bytes(b"MKCOL").map_err(|_| {
            SyncError::new("sync_remote_error", "failed to build MKCOL request")
        })?;
        let dir = self.dir_url()?;
        let response = self.send(mkcol.clone(), dir.clone(), None, None)?;
        let status = response.status();
        if mkcol_success(status) {
            return Ok(());
        }
        if status.as_u16() == 409 || status.as_u16() == 404 {
            // A parent collection is missing: create the base and remote path
            // chain from the server root, ignoring already-existing nodes.
            let mut segments = self.base_segments();
            segments.extend(self.remote_segments.iter().cloned());
            let mut prefix: Vec<String> = Vec::new();
            for segment in &segments {
                prefix.push(segment.clone());
                let url = self.url_for_segments(&prefix, true)?;
                if url == dir {
                    break;
                }
                let response = self.send(mkcol.clone(), url, None, None)?;
                let status = response.status();
                if mkcol_success(status) {
                    continue;
                }
                if status.as_u16() == 401 || status.as_u16() == 403 {
                    return Err(self.status_error(status, "creating remote directory"));
                }
                // 404/409/405 etc. on intermediate nodes: let the final
                // MKCOL determine the structured outcome below.
            }
            let response = self.send(mkcol, dir, None, None)?;
            let status = response.status();
            if mkcol_success(status) {
                return Ok(());
            }
            if status.as_u16() == 401 || status.as_u16() == 403 {
                return Err(self.status_error(status, "creating remote directory"));
            }
            return Err(SyncError::new(
                "sync_remote_not_found",
                "WebDAV remote directory does not exist and could not be created; check the base URL and remote path",
            ));
        }
        Err(self.status_error(status, "creating remote directory"))
    }

    fn list_response(&self) -> Result<Response, SyncError> {
        let propfind = Method::from_bytes(b"PROPFIND").map_err(|_| {
            SyncError::new("sync_remote_error", "failed to build PROPFIND request")
        })?;
        let dir = self.dir_url()?;
        self.send(propfind, dir, None, Some("1"))
    }
}

fn mkcol_success(status: StatusCode) -> bool {
    matches!(status.as_u16(), 200 | 201 | 204 | 405)
}

/// Maximum concurrent WebDAV GET requests during a batch read. Bounds socket
/// and server load while collapsing N serial RTTs into ~N/4 RTTs.
const READ_CONCURRENCY: usize = 4;

/// Read `names` with bounded concurrency, returning results in input order.
/// On failure, the first error in input order is returned (deterministic).
fn concurrent_read<F, T>(names: &[String], read: F) -> Result<Vec<(String, T)>, SyncError>
where
    F: Fn(&str) -> Result<T, SyncError> + Sync,
    T: Send,
{
    let mut slots: Vec<Option<Result<T, SyncError>>> = (0..names.len()).map(|_| None).collect();
    let stride = names.len().div_ceil(READ_CONCURRENCY).max(1);
    std::thread::scope(|scope| {
        // `chunks_mut` yields disjoint slices, so each worker owns its output
        // range and no mutex is needed on the results.
        for (name_chunk, out_chunk) in names.chunks(stride).zip(slots.chunks_mut(stride)) {
            let read = &read;
            scope.spawn(move || {
                for (i, name) in name_chunk.iter().enumerate() {
                    out_chunk[i] = Some(read(name));
                }
            });
        }
    });
    slots
        .into_iter()
        .enumerate()
        .map(|(i, slot)| {
            slot.unwrap_or_else(|| {
                Err(SyncError::new(
                    "sync_network_error",
                    "concurrent WebDAV read did not complete",
                ))
            })
            .map(|value| (names[i].clone(), value))
        })
        .collect()
}

impl RemoteBackend for WebDavBackend {
    fn read_many(&self, names: &[String]) -> Result<Vec<(String, Option<Vec<u8>>)>, SyncError> {
        concurrent_read(names, |name| self.read(name))
    }

    fn list_files(&self) -> Result<BTreeSet<String>, SyncError> {
        let response = self.list_response()?;
        let status = response.status();
        if !(status.is_success() || status.as_u16() == 207) {
            return Err(self.status_error(status, "listing remote files"));
        }
        let body = response.bytes().map_err(|e| {
            SyncError::new(
                "sync_network_error",
                if e.is_timeout() {
                    "WebDAV listing failed: response timed out"
                } else {
                    "WebDAV listing failed: failed to read response"
                },
            )
        })?;
        if body.len() as u64 > 2 * 1024 * 1024 {
            return Err(SyncError::new(
                "sync_remote_error",
                "WebDAV directory listing is too large",
            ));
        }
        let xml = String::from_utf8_lossy(&body);
        let mut names = BTreeSet::new();
        for href in extract_hrefs(&xml) {
            let decoded = xml_unescape(&href);
            if let Some(name) = file_name_from_href(&decoded) {
                if crate::is_sync_file_name(&name) {
                    names.insert(name);
                }
            }
        }
        Ok(names)
    }

    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, SyncError> {
        if name != MANIFEST_FILE && !crate::is_sync_file_name(name) {
            return Err(SyncError::new(
                "sync_file_invalid",
                format!("invalid sync file name '{name}'"),
            ));
        }
        let url = self.file_url(name)?;
        let response = self.send(Method::GET, url, None, None)?;
        let status = response.status();
        if status.as_u16() == 404 {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(self.status_error(status, "downloading a file"));
        }
        let limit = if name == MANIFEST_FILE {
            256 * 1024
        } else {
            MAX_SYNC_FILE_BYTES
        };
        if let Some(len) = response.content_length() {
            if len > limit {
                return Err(SyncError::new(
                    "sync_file_invalid",
                    format!("remote file '{name}' exceeds the sync size limit"),
                ));
            }
        }
        let bytes = response.bytes().map_err(|_| {
            SyncError::new(
                "sync_network_error",
                format!("WebDAV download of '{name}' failed"),
            )
        })?;
        if bytes.len() as u64 > limit {
            return Err(SyncError::new(
                "sync_file_invalid",
                format!("remote file '{name}' exceeds the sync size limit"),
            ));
        }
        Ok(Some(bytes.to_vec()))
    }

    fn write(&mut self, name: &str, bytes: &[u8]) -> Result<(), SyncError> {
        if name != MANIFEST_FILE && !crate::is_sync_file_name(name) {
            return Err(SyncError::new(
                "sync_file_invalid",
                format!("invalid sync file name '{name}'"),
            ));
        }
        if bytes.len() as u64 > MAX_SYNC_FILE_BYTES {
            return Err(SyncError::new(
                "sync_file_invalid",
                format!("file '{name}' exceeds the sync size limit"),
            ));
        }
        let url = self.file_url(name)?;
        let response = self.send(Method::PUT, url, Some(bytes.to_vec()), None)?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        if status.as_u16() == 404 {
            self.ensure_remote_dir()?;
            let retry = self.send(Method::PUT, self.file_url(name)?, Some(bytes.to_vec()), None)?;
            let status = retry.status();
            if status.is_success() {
                return Ok(());
            }
            return Err(self.status_error(status, "uploading a file"));
        }
        Err(self.status_error(status, "uploading a file"))
    }

    fn delete(&mut self, name: &str) -> Result<(), SyncError> {
        if name != MANIFEST_FILE && !crate::is_sync_file_name(name) {
            return Err(SyncError::new(
                "sync_file_invalid",
                format!("invalid sync file name '{name}'"),
            ));
        }
        let url = self.file_url(name)?;
        let response = self.send(Method::DELETE, url, None, None)?;
        let status = response.status();
        if status.is_success() || status.as_u16() == 404 {
            return Ok(());
        }
        Err(self.status_error(status, "deleting a file"))
    }
}

fn extract_hrefs(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = xml.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() {
        let Some(rel) = xml[idx..].find('<') else {
            break;
        };
        let start = idx + rel;
        let Some(end_rel) = xml[start..].find('>') else {
            break;
        };
        let tag_end = start + end_rel;
        let tag_body = &xml[start + 1..tag_end];
        idx = tag_end + 1;
        let trimmed = tag_body.trim();
        if trimmed.starts_with('/') || trimmed.starts_with('?') || trimmed.starts_with('!') {
            continue;
        }
        let self_closing = trimmed.ends_with('/');
        let name_part = trimmed
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches('/');
        let local_name = name_part.rsplit(':').next().unwrap_or(name_part);
        if local_name != "href" || self_closing {
            continue;
        }
        // Content until the matching closing tag.
        let Some(close_rel) = xml[idx..].find('<') else {
            break;
        };
        let content = xml[idx..idx + close_rel].trim();
        if !content.is_empty() {
            out.push(content.to_string());
        }
        idx += close_rel;
    }
    out
}

fn xml_unescape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        let Some(semi) = rest.find(';') else {
            out.push_str(rest);
            return out;
        };
        let entity = &rest[1..semi];
        let replacement = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => entity[1..]
                .parse::<u32>()
                .ok()
                .and_then(char::from_u32),
            _ => None,
        };
        match replacement {
            Some(ch) => out.push(ch),
            None => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &rest[semi + 1..];
    }
    out.push_str(rest);
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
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

fn file_name_from_href(href: &str) -> Option<String> {
    let trimmed = href.trim();
    // Strip scheme+host when the server returns absolute URLs.
    let after_scheme = match trimmed.find("://") {
        Some(pos) => {
            let rest = &trimmed[pos + 3..];
            match rest.find('/') {
                Some(slash) => &rest[slash..],
                None => return None,
            }
        }
        None => trimmed,
    };
    let path_only = after_scheme
        .split(['?', '#'])
        .next()
        .unwrap_or(after_scheme)
        .trim_end_matches('/');
    let last = path_only.rsplit('/').next().unwrap_or("");
    if last.is_empty() {
        return None;
    }
    Some(percent_decode(last))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_propfind_hrefs_with_namespaces_and_entities() {
        let xml = r#"<?xml version="1.0"?>
<D:multistatus xmlns:D="DAV:">
  <D:response><D:href>/dav/configs/</D:href></D:response>
  <D:response><D:href>/dav/configs/global.yaml</D:href></D:response>
  <D:response><D:href>/dav/configs/my%20work.yaml</D:href></D:response>
  <D:response><D:href>/dav/configs/.rabby-sync-manifest.json</D:href></D:response>
</D:multistatus>"#;
        let hrefs = extract_hrefs(xml);
        let names: Vec<String> = hrefs
            .iter()
            .map(|h| xml_unescape(h))
            .filter_map(|h| file_name_from_href(&h))
            .filter(|n| crate::is_sync_file_name(n))
            .collect();
        assert_eq!(names, vec!["global.yaml".to_string(), "my work.yaml".to_string()]);
    }

    #[test]
    fn rejects_url_with_embedded_credentials_and_bad_scheme() {
        let err = WebDavBackend::new("ftp://example.com/dav", None, None, None)
            .err()
            .unwrap();
        assert_eq!(err.code, "sync_invalid_config");
        let err = WebDavBackend::new("http://user:pass@example.com/dav", None, None, None)
            .err()
            .unwrap();
        assert_eq!(err.code, "sync_invalid_config");
        assert!(!err.message.contains("pass"));
    }

    #[test]
    fn requires_password_when_username_is_set() {
        let err = WebDavBackend::new("http://127.0.0.1:9/dav", Some("alice"), None, None)
            .err()
            .unwrap();
        assert_eq!(err.code, "sync_password_missing");
    }

    #[test]
    fn rejects_traversal_or_absolute_remote_paths_before_network() {
        for bad in ["../escape", "a/../b", "/abs", "a\\b", "./rel"] {
            let err = WebDavBackend::new("http://127.0.0.1:9/dav", None, Some(bad), None)
                .err()
                .unwrap();
            assert_eq!(err.code, "sync_invalid_config", "remote_path={bad}");
            assert!(!err.message.contains("127.0.0.1"));
        }
    }

    #[test]
    fn concurrent_read_preserves_order_and_first_error() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let names: Vec<String> = (0..9).map(|i| format!("f{i}.yaml")).collect();

        let active = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let out = concurrent_read(&names, |name| {
            let cur = active.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(cur, Ordering::SeqCst);
            let result: Result<u64, SyncError> = Ok(name.len() as u64);
            active.fetch_sub(1, Ordering::SeqCst);
            result
        })
        .unwrap();
        assert_eq!(
            out.iter().map(|(n, len)| (n.as_str(), *len)).collect::<Vec<_>>(),
            names.iter().map(|n| (n.as_str(), n.len() as u64)).collect::<Vec<_>>()
        );
        assert!(peak.load(Ordering::SeqCst) <= READ_CONCURRENCY);

        // Two failures: the earlier name's error wins deterministically.
        let err = concurrent_read(&names, |name| -> Result<(), SyncError> {
            if name == "f2.yaml" || name == "f6.yaml" {
                Err(SyncError::new("sync_network_error", format!("fail {name}")))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(err.message, "fail f2.yaml");
    }
}
