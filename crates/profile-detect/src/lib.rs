//! Dynamic, read-only auto-detection of connectable Profiles (Tabby-style).
//!
//! Core calls this crate from the Profile Registry to surface local shells,
//! `~/.ssh/config` hosts, WSL distributions and serial devices as clickable
//! Profiles without writing anything to disk:
//!
//! - Local shells (`auto-shell-*`): Windows PowerShell / cmd on Windows,
//!   zsh / fish on Unix (the static built-ins `windows-pwsh`, `git-bash`,
//!   `local-bash` remain available as concrete shell Profiles).
//! - `~/.ssh/config` (`auto-ssh-*`): concrete `Host` aliases with HostName /
//!   User / Port / IdentityFile (path only, existence check, never contents) /
//!   ProxyJump mapped to another auto-detected SSH Profile when resolvable.
//! - WSL (`auto-wsl-*`): Windows only, `wsl.exe --list --quiet` with UTF-16LE
//!   decoding and a `--list --verbose` fallback.
//! - Serial (`auto-serial-*`): Windows COM ports (friendly name from SetupAPI)
//!   and Unix `/dev/ttyUSB*` / `/dev/ttyACM*` (macOS `/dev/cu.*`).
//!
//! Detection is best-effort and silent: missing files, unreadable devices,
//! malformed lines, timeouts and OS errors simply produce no Profile. Secrets
//! never leave this module (only counts are logged; private key files are
//! never opened).
//!
//! Environment overrides:
//! - `RABBY_SSH_CONFIG`: explicit ssh config path (tests / custom setups).
//! - `RABBY_AUTO_DETECT=0|false|off`: disable all auto-detection.
//! - `RABBY_WSL_LIST_VERBOSE=1`: skip `--list --quiet` and only run the
//!   verbose fallback (diagnostics).

mod serial;
mod shell;
mod ssh_config;
mod wsl;

use std::collections::HashSet;

pub use serial::{enumerate_serial_devices, parse_serial_records, serial_profiles_from_devices, SerialDevice};
pub use shell::{detect_shells, detect_shells_with};
pub use ssh_config::{
    load_ssh_hosts_from_path, parse_ssh_config_text, ssh_config_path, ssh_profiles_from_config_text,
    ssh_profiles_from_hosts, SshHost,
};
pub use wsl::{decode_wsl_output, detect_wsl_profiles, parse_wsl_quiet_output, parse_wsl_verbose_output, wsl_profiles_from_distros};

/// Which detector produced an auto Profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoOrigin {
    Shell,
    SshConfig,
    Wsl,
    Serial,
}

impl AutoOrigin {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::SshConfig => "ssh-config",
            Self::Wsl => "wsl",
            Self::Serial => "serial",
        }
    }
}

/// One dynamically detected, read-only Profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoProfile {
    /// Stable id (`auto-shell-*`, `auto-ssh-*`, `auto-wsl-*`, `auto-serial-*`).
    pub id: String,
    pub name: String,
    pub origin: AutoOrigin,
    /// Complete Profile document (YAML), valid against the Profile schema.
    pub content: String,
}

/// Resolve the local home directory used for `~/.ssh/config`.
///
/// Windows prefers `USERPROFILE` (native path) and falls back to `HOME`; Unix
/// prefers `HOME`. Empty values are ignored.
pub fn home_dir() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("HOME").filter(|v| !v.is_empty());
    let userprofile = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty());
    #[cfg(windows)]
    let chosen = userprofile.or(home);
    #[cfg(not(windows))]
    let chosen = home.or(userprofile);
    chosen.map(std::path::PathBuf::from)
}

/// Run every detector. Never fails: each detector silently degrades to empty.
///
/// Includes WSL (`wsl.exe --list`, up to 2.5s × 2 worst case). Startup paths
/// must use [`detect_all_without_wsl`] and defer WSL detection to a background
/// refresh so a slow/hung WSL service can never block Core/GUI startup.
pub fn detect_all() -> Vec<AutoProfile> {
    if auto_detect_disabled() {
        return Vec::new();
    }
    let mut out = detect_all_without_wsl();
    out.extend(detect_wsl_profiles());
    dedupe_profiles(out)
}

/// Run the fast, non-blocking detectors (local shells, `~/.ssh/config` and
/// serial devices) without invoking `wsl.exe`. Safe for startup paths and
/// stale-while-revalidate caches.
pub fn detect_all_without_wsl() -> Vec<AutoProfile> {
    if auto_detect_disabled() {
        return Vec::new();
    }
    let mut out = Vec::new();
    out.extend(detect_shells());
    out.extend(detect_ssh_profiles());
    out.extend(detect_serial_profiles());
    dedupe_profiles(out)
}

fn auto_detect_disabled() -> bool {
    std::env::var(rabby_brand::ENV_AUTO_DETECT)
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no"))
        .unwrap_or(false)
}

fn dedupe_profiles(profiles: Vec<AutoProfile>) -> Vec<AutoProfile> {
    let mut seen = HashSet::new();
    profiles.into_iter().filter(|p| seen.insert(p.id.clone())).collect()
}

/// Detect profiles from `~/.ssh/config` (or `RABBY_SSH_CONFIG`).
pub fn detect_ssh_profiles() -> Vec<AutoProfile> {
    let Some(path) = ssh_config_path() else {
        return Vec::new();
    };
    let home = home_dir();
    let hosts = load_ssh_hosts_from_path(&path, home.as_deref());
    let profiles = ssh_profiles_from_hosts(&hosts);
    if !profiles.is_empty() {
        tracing::debug!(count = profiles.len(), "auto-detected ssh profiles");
    }
    profiles
}

/// Detect serial devices (Windows COM ports / Unix tty devices).
pub fn detect_serial_profiles() -> Vec<AutoProfile> {
    let devices = enumerate_serial_devices();
    let profiles = serial_profiles_from_devices(&devices);
    if !profiles.is_empty() {
        tracing::debug!(count = profiles.len(), "auto-detected serial profiles");
    }
    profiles
}

/// Lowercase ASCII slug used for auto Profile ids (`Ubuntu-24.04` ->
/// `ubuntu-24-04`, `/dev/ttyUSB0` -> `ttyusb0`). Never empty.
pub(crate) fn slug(raw: &str) -> String {
    let mut out = String::new();
    let mut pending_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_dash && !out.is_empty() {
                out.push('-');
            }
            pending_dash = false;
            out.push(ch.to_ascii_lowercase());
        } else {
            pending_dash = true;
        }
    }
    if out.is_empty() {
        return "unknown".to_string();
    }
    if out.len() > 48 {
        out.truncate(48);
        while out.ends_with('-') {
            out.pop();
        }
    }
    out
}

/// Ensure `base` is unique within `used` by appending `-2`, `-3`, ...
pub(crate) fn unique_id(base: String, used: &mut HashSet<String>) -> String {
    if used.insert(base.clone()) {
        return base;
    }
    let mut n = 2u32;
    loop {
        let candidate = format!("{base}-{n}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        n += 1;
    }
}

/// Quote a dynamic string as a YAML/JSON double-quoted scalar.
pub(crate) fn yaml_str(raw: &str) -> String {
    serde_json::to_string(raw).unwrap_or_else(|_| "\"\"".to_string())
}

/// Sanitize a single-line display name (strip control characters, collapse
/// whitespace, bound length).
pub(crate) fn clean_name(raw: &str, max_len: usize) -> String {
    let mut out = String::new();
    let mut last_space = false;
    for ch in raw.chars() {
        if ch.is_control() {
            continue;
        }
        if ch.is_whitespace() {
            if !last_space && !out.is_empty() {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(ch);
            last_space = false;
        }
    }
    let trimmed = out.trim();
    if trimmed.chars().count() > max_len {
        trimmed.chars().take(max_len).collect()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_and_unique_ids_are_stable() {
        assert_eq!(slug("Ubuntu-24.04"), "ubuntu-24-04");
        assert_eq!(slug("/dev/ttyUSB0"), "dev-ttyusb0");
        assert_eq!(slug("COM3"), "com3");
        assert_eq!(slug("!!!"), "unknown");
        let mut used = HashSet::new();
        assert_eq!(unique_id("auto-ssh-dev".into(), &mut used), "auto-ssh-dev");
        assert_eq!(unique_id("auto-ssh-dev".into(), &mut used), "auto-ssh-dev-2");
        assert_eq!(unique_id("auto-ssh-dev".into(), &mut used), "auto-ssh-dev-3");
    }

    #[test]
    fn yaml_quote_escapes_special_characters() {
        assert_eq!(yaml_str("COM3"), "\"COM3\"");
        assert_eq!(yaml_str("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(clean_name(" USB  Serial\n Device ", 80), "USB Serial Device");
    }
}
