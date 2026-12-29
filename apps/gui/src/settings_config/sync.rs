//! Pure parsing, validation and comment-preserving patching of the `sync`
//! section in the `global` Profile (`docs/03-profile-spec.md` §5).
//!
//! Passwords never live in `SyncForm`: the GUI sends them to Core via
//! `sync.setPassword`, and Core stores them in the OS keychain.

use serde_yaml::Value;

use rabby_profile::validate_sync_webdav_url;

use super::yaml_patch::{patch_yaml_path, PatchValue};

pub const SYNC_FIELD_FOLDER: &str = "sync_folder";
pub const SYNC_FIELD_WEBDAV_URL: &str = "sync_webdav_url";
pub const SYNC_FIELD_WEBDAV_USERNAME: &str = "sync_webdav_username";
pub const SYNC_FIELD_WEBDAV_REMOTE_PATH: &str = "sync_webdav_remote_path";
pub const SYNC_FIELD_WEBDAV_PASSWORD: &str = "sync_webdav_password";

/// Configuration sync transport (`sync.mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyncMethod {
    #[default]
    Folder,
    Webdav,
}

impl SyncMethod {
    pub const ALL: [SyncMethod; 2] = [SyncMethod::Folder, SyncMethod::Webdav];

    pub fn id(self) -> &'static str {
        match self {
            SyncMethod::Folder => "folder",
            SyncMethod::Webdav => "webdav",
        }
    }

    pub fn from_id(raw: &str) -> SyncMethod {
        match raw.trim().to_ascii_lowercase().as_str() {
            "webdav" => SyncMethod::Webdav,
            _ => SyncMethod::Folder,
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            SyncMethod::Folder => "settings.config_sync.method.folder",
            SyncMethod::Webdav => "settings.config_sync.method.webdav",
        }
    }
}

/// GUI-side form state for `global.sync`. The WebDAV password is intentionally
/// absent: it is write-only through the OS keychain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncForm {
    pub enabled: bool,
    pub auto_sync: bool,
    pub mode: SyncMethod,
    pub folder: String,
    pub webdav_url: String,
    pub webdav_username: String,
    pub webdav_remote_path: String,
}

impl Default for SyncForm {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_sync: true,
            mode: SyncMethod::Folder,
            folder: String::new(),
            webdav_url: String::new(),
            webdav_username: String::new(),
            webdav_remote_path: String::new(),
        }
    }
}

/// Validation problem for a single sync form field. `code` maps to
/// `settings.config_sync.errors.<code>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncIssue {
    pub field: &'static str,
    pub code: &'static str,
}

impl SyncIssue {
    pub fn key(self) -> &'static str {
        match self.code {
            "invalid_folder" => "settings.config_sync.errors.invalid_folder",
            "folder_required" => "settings.config_sync.errors.folder_required",
            "webdav_url_required" => "settings.config_sync.errors.webdav_url_required",
            "invalid_webdav_url" => "settings.config_sync.errors.invalid_webdav_url",
            "invalid_remote_path" => "settings.config_sync.errors.invalid_remote_path",
            _ => "settings.config_sync.errors.invalid_webdav_url",
        }
    }
}

fn issue(field: &'static str, code: &'static str) -> SyncIssue {
    SyncIssue { field, code }
}

/// Validate a WebDAV remote sub-directory using the shared Profile rule
/// (relative, forward slashes only, no `.`/`..` segments or control chars).
pub fn validate_sync_remote_path(raw: &str) -> bool {
    rabby_profile::validate_sync_remote_path(raw).is_ok()
}

/// Parse `global.yaml` into a `SyncForm`; missing or malformed sections fall
/// back to defaults instead of failing the page.
pub fn parse_sync_settings(yaml: &str) -> SyncForm {
    let mut form = SyncForm::default();
    let Ok(root) = serde_yaml::from_str::<Value>(yaml) else {
        return form;
    };
    let Some(sync) = root.get("sync").and_then(Value::as_mapping) else {
        return form;
    };
    let get = |key: &str| sync.get(Value::String(key.to_string()));
    form.enabled = get("enabled").and_then(Value::as_bool).unwrap_or(false);
    form.auto_sync = get("auto_sync").and_then(Value::as_bool).unwrap_or(true);
    if let Some(mode) = get("mode").and_then(Value::as_str) {
        form.mode = SyncMethod::from_id(mode);
    }
    if let Some(folder) = get("folder").and_then(Value::as_str) {
        form.folder = folder.to_string();
    }
    if let Some(webdav) = get("webdav").and_then(Value::as_mapping) {
        let field = |key: &str| webdav.get(Value::String(key.to_string()));
        if let Some(url) = field("url").and_then(Value::as_str) {
            form.webdav_url = url.to_string();
        }
        if let Some(username) = field("username").and_then(Value::as_str) {
            form.webdav_username = username.to_string();
        }
        if let Some(remote_path) = field("remote_path").and_then(Value::as_str) {
            form.webdav_remote_path = remote_path.to_string();
        }
    }
    form
}

/// Validate the whole sync form against the same rules as the Profile schema.
pub fn validate_sync_form(form: &SyncForm) -> Vec<SyncIssue> {
    let mut issues = Vec::new();
    if !form.folder.is_empty()
        && (form.folder.trim().is_empty() || form.folder.contains('\0'))
    {
        issues.push(issue(SYNC_FIELD_FOLDER, "invalid_folder"));
    }
    let url = form.webdav_url.trim();
    if !url.is_empty() {
        if validate_sync_webdav_url(url).is_err() {
            issues.push(issue(SYNC_FIELD_WEBDAV_URL, "invalid_webdav_url"));
        }
    } else if form.enabled && form.mode == SyncMethod::Webdav {
        issues.push(issue(SYNC_FIELD_WEBDAV_URL, "webdav_url_required"));
    } else if !form.webdav_username.trim().is_empty()
        || !form.webdav_remote_path.trim().is_empty()
    {
        // The WebDAV block requires a valid base URL before other fields can
        // be persisted; never write `webdav` without `url`.
        issues.push(issue(SYNC_FIELD_WEBDAV_URL, "webdav_url_required"));
    }
    if !form.webdav_remote_path.is_empty()
        && !validate_sync_remote_path(&form.webdav_remote_path)
    {
        issues.push(issue(
            SYNC_FIELD_WEBDAV_REMOTE_PATH,
            "invalid_remote_path",
        ));
    }
    if form.enabled && form.mode == SyncMethod::Folder && form.folder.trim().is_empty() {
        issues.push(issue(SYNC_FIELD_FOLDER, "folder_required"));
    }
    issues
}

/// Returns the validation issue for a single field, if any.
pub fn sync_field_issue(form: &SyncForm, field: &str) -> Option<SyncIssue> {
    validate_sync_form(form)
        .into_iter()
        .find(|issue| issue.field == field)
}

/// True when `yaml` already carries a WebDAV base URL that passes validation;
/// the GUI must not write `sync.webdav.username`/`remote_path` otherwise.
pub fn webdav_url_persisted(yaml: &str) -> bool {
    let url = parse_sync_settings(yaml).webdav_url;
    let trimmed = url.trim();
    !trimmed.is_empty() && validate_sync_webdav_url(trimmed).is_ok()
}

// ---------------------------------------------------------------------------
// Comment-preserving patches
// ---------------------------------------------------------------------------

pub fn patch_sync_enabled(yaml: &str, enabled: bool) -> String {
    patch_yaml_path(yaml, &["sync", "enabled"], PatchValue::Bool(enabled))
}

pub fn patch_sync_auto_sync(yaml: &str, auto_sync: bool) -> String {
    patch_yaml_path(yaml, &["sync", "auto_sync"], PatchValue::Bool(auto_sync))
}

pub fn patch_sync_mode(yaml: &str, mode: SyncMethod) -> String {
    patch_yaml_path(
        yaml,
        &["sync", "mode"],
        PatchValue::Str(mode.id().to_string()),
    )
}

pub fn patch_sync_folder(yaml: &str, folder: Option<&str>) -> String {
    let value = match folder.map(str::trim).filter(|s| !s.is_empty()) {
        Some(path) => PatchValue::Str(path.to_string()),
        None => PatchValue::Null,
    };
    patch_yaml_path(yaml, &["sync", "folder"], value)
}

pub fn patch_sync_webdav_url(yaml: &str, url: &str) -> String {
    patch_yaml_path(
        yaml,
        &["sync", "webdav", "url"],
        PatchValue::Str(url.trim().to_string()),
    )
}

pub fn patch_sync_webdav_username(yaml: &str, username: &str) -> String {
    let value = match username.trim() {
        "" => PatchValue::Null,
        name => PatchValue::Str(name.to_string()),
    };
    patch_yaml_path(yaml, &["sync", "webdav", "username"], value)
}

pub fn patch_sync_webdav_remote_path(yaml: &str, remote_path: &str) -> String {
    let value = match remote_path.trim() {
        "" => PatchValue::Null,
        path => PatchValue::Str(path.to_string()),
    };
    patch_yaml_path(yaml, &["sync", "webdav", "remote_path"], value)
}

/// Format a UTC UNIX timestamp as `YYYY-MM-DD HH:MM UTC` without pulling in a
/// date/time dependency.
pub fn format_sync_timestamp(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let secs = unix_secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        secs / 3600,
        (secs % 3600) / 60
    )
}

/// Howard Hinnant's days-from-civil inverse (UTC, proleptic Gregorian).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}
