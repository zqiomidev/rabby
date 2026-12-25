//! WSL distribution auto-detection (Windows only).
//!
//! Runs `wsl.exe --list --quiet` (with `WSL_UTF8=1`) and decodes either UTF-8
//! or the legacy UTF-16LE output; falls back to `wsl.exe --list --verbose` when
//! the quiet command yields nothing. Each installed distribution becomes a
//! read-only Profile with `connection.type: wsl`, `distro: <name>` and
//! `shell.preset: auto`.
//!
//! `docker-desktop*` distributions are filtered out (they are WSL2 backend
//! utility distros, not interactive shells). Names are validated with the same
//! rule as `adapter-wsl` (ASCII letters/digits plus `. _ -`, max 64 chars), so
//! localized notices and header lines are ignored. Subprocess calls are bounded
//! by a short timeout and any error silently yields no Profiles.

use std::time::Duration;

use crate::{clean_name, slug, unique_id, yaml_str, AutoOrigin, AutoProfile};

#[cfg_attr(not(windows), allow(dead_code))]
const WSL_LIST_TIMEOUT: Duration = Duration::from_millis(2500);

/// Decode `wsl.exe` output: UTF-16LE when a BOM or NUL bytes are present,
/// otherwise UTF-8 (lossy) with any BOM stripped.
pub fn decode_wsl_output(bytes: &[u8]) -> String {
    let utf16_bom = bytes.starts_with(&[0xFF, 0xFE]);
    let utf8_bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
    if utf16_bom || (!utf8_bom && bytes.contains(&0)) {
        let start = if utf16_bom { 2 } else { 0 };
        let units: Vec<u16> = bytes[start..]
            .chunks_exact(2)
            .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
            .collect();
        String::from_utf16_lossy(&units)
            .trim_start_matches('\u{feff}')
            .to_string()
    } else {
        String::from_utf8_lossy(bytes)
            .trim_start_matches('\u{feff}')
            .to_string()
    }
}

fn is_valid_distro_name(line: &str) -> bool {
    !line.is_empty()
        && line.len() <= 64
        && !line.starts_with('-')
        && line
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn is_filtered_distro(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("docker-desktop")
}

fn push_distro(out: &mut Vec<String>, raw: &str) {
    let name = raw.trim().trim_start_matches('\u{feff}').trim();
    if !is_valid_distro_name(name) || is_filtered_distro(name) {
        return;
    }
    if !out.iter().any(|existing| existing.eq_ignore_ascii_case(name)) {
        out.push(name.to_string());
    }
}

/// Parse `wsl.exe --list --quiet` output (UTF-16LE or UTF-8).
pub fn parse_wsl_quiet_output(bytes: &[u8]) -> Vec<String> {
    parse_wsl_quiet_text(&decode_wsl_output(bytes))
}

fn parse_wsl_quiet_text(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        push_distro(&mut out, line);
    }
    out
}

/// Parse `wsl.exe --list --verbose` output (already decoded text):
/// `NAME  STATE  VERSION`, optional leading `*` marking the default distro,
/// header row `NAME STATE VERSION` ignored.
pub fn parse_wsl_verbose_output(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}').trim();
        let line = line.strip_prefix('*').unwrap_or(line).trim();
        if line.is_empty() {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.is_empty() {
            continue;
        }
        if tokens[0].eq_ignore_ascii_case("name") {
            continue; // header row
        }
        if tokens.len() >= 3 && tokens[2].chars().all(|c| c.is_ascii_digit()) {
            push_distro(&mut out, tokens[0]);
        } else if tokens.len() == 1 {
            // Some WSL builds print only names.
            push_distro(&mut out, tokens[0]);
        }
    }
    out
}

/// Detect WSL distributions on the current platform (empty on non-Windows).
pub fn detect_wsl_profiles() -> Vec<AutoProfile> {
    #[cfg(windows)]
    {
        let distros = list_wsl_distros();
        let profiles = wsl_profiles_from_distros(&distros);
        if !profiles.is_empty() {
            tracing::debug!(count = profiles.len(), "auto-detected wsl profiles");
        }
        profiles
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(windows)]
fn list_wsl_distros() -> Vec<String> {
    let skip_quiet = std::env::var("DOTTERM_WSL_LIST_VERBOSE")
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on"))
        .unwrap_or(false);
    if !skip_quiet {
        if let Some(bytes) = run_wsl(&["--list", "--quiet"], WSL_LIST_TIMEOUT) {
            let distros = parse_wsl_quiet_output(&bytes);
            if !distros.is_empty() {
                return distros;
            }
        }
    }
    if let Some(bytes) = run_wsl(&["--list", "--verbose"], WSL_LIST_TIMEOUT) {
        let text = decode_wsl_output(&bytes);
        let distros = parse_wsl_verbose_output(&text);
        if !distros.is_empty() {
            return distros;
        }
    }
    Vec::new()
}

#[cfg(windows)]
fn run_wsl(args: &[&str], timeout: Duration) -> Option<Vec<u8>> {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = Command::new("wsl.exe")
        .args(args)
        .env("WSL_UTF8", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let mut combined = Vec::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_end(&mut combined);
    }
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_end(&mut combined);
    }
    if !status.success() && combined.is_empty() {
        return None;
    }
    Some(combined)
}

/// Generate auto Profiles for WSL distribution names.
pub fn wsl_profiles_from_distros(distros: &[String]) -> Vec<AutoProfile> {
    let mut used_ids = std::collections::HashSet::new();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for distro in distros {
        let distro = distro.trim();
        if !is_valid_distro_name(distro) || is_filtered_distro(distro) {
            continue;
        }
        if !seen.insert(distro.to_ascii_lowercase()) {
            continue;
        }
        let id = unique_id(format!("auto-wsl-{}", slug(distro)), &mut used_ids);
        let name = clean_name(&format!("WSL · {distro}"), 120);
        let icon = if distro.to_ascii_lowercase().contains("ubuntu") {
            "ubuntu"
        } else if distro.to_ascii_lowercase().contains("debian") {
            "debian"
        } else {
            "wsl"
        };
        let mut yaml = String::new();
        yaml.push_str("schema_version: 1\n");
        yaml.push_str(&format!("id: {}\n", yaml_str(&id)));
        yaml.push_str("kind: terminal\n");
        yaml.push_str(&format!("name: {}\n", yaml_str(&name)));
        yaml.push_str(&format!("icon: {}\n", yaml_str(icon)));
        yaml.push_str("connection:\n  type: wsl\n");
        yaml.push_str(&format!("  distro: {}\n", yaml_str(distro)));
        yaml.push_str("  shell:\n    preset: auto\n");
        yaml.push_str("terminal:\n  scrollback_lines: 10000\n  encoding: utf-8\n");
        out.push(AutoProfile {
            id,
            name,
            origin: AutoOrigin::Wsl,
            content: yaml,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16le(text: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    fn validate(profile: &AutoProfile) {
        let report = dotterm_profile::validate_text(
            &profile.content,
            dotterm_profile::Format::Yaml,
            &format!("auto://{}", profile.id),
            &dotterm_profile::SemanticContext::default(),
        );
        assert!(!report.has_errors(), "invalid {}: {:?}", profile.id, report.diagnostics);
    }

    #[test]
    fn decodes_utf16le_and_utf8_output() {
        let text = "Ubuntu-24.04\r\nDebian\r\n";
        assert_eq!(decode_wsl_output(&utf16le(text)), "Ubuntu-24.04\r\nDebian\r\n");
        let mut bom = vec![0xFF, 0xFE];
        bom.extend_from_slice(&utf16le("Ubuntu"));
        assert_eq!(decode_wsl_output(&bom), "Ubuntu");
        assert_eq!(decode_wsl_output(b"\xEF\xBB\xBFUbuntu-24.04\n"), "Ubuntu-24.04\n");

        let distros = parse_wsl_quiet_output(&utf16le("Ubuntu-24.04\r\n\r\ndocker-desktop\r\ndocker-desktop-data\r\nWindows Subsystem for Linux has no installed distributions.\r\n"));
        assert_eq!(distros, vec!["Ubuntu-24.04"]);
    }

    #[test]
    fn filters_docker_and_invalid_lines_from_quiet_output() {
        let raw = "Ubuntu-24.04\n  \ndocker-desktop\ndocker-desktop-data\n-fake\nbad name\n名字\nubuntu-24.04\nAlpine\n";
        let distros = parse_wsl_quiet_output(raw.as_bytes());
        assert_eq!(distros, vec!["Ubuntu-24.04", "Alpine"]);
    }

    #[test]
    fn parses_verbose_output_with_default_marker_and_header() {
        let text = "  NAME                   STATE           VERSION\r\n* Ubuntu-24.04          Running         2\r\n  Debian                 Stopped         1\r\n  docker-desktop         Running         2\r\n  a b                    Running         2\r\n";
        let distros = parse_wsl_verbose_output(text);
        assert_eq!(distros, vec!["Ubuntu-24.04", "Debian"]);
        assert!(parse_wsl_verbose_output("Windows Subsystem for Linux has no installed distributions.\n").is_empty());
    }

    #[test]
    fn generates_valid_unique_wsl_profiles() {
        let profiles = wsl_profiles_from_distros(&[
            "Ubuntu-24.04".into(),
            "Debian".into(),
            "Ubuntu-24.04".into(),
            "my distro".into(),
        ]);
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0].id, "auto-wsl-ubuntu-24-04");
        assert_eq!(profiles[0].name, "WSL · Ubuntu-24.04");
        assert_eq!(profiles[1].id, "auto-wsl-debian");
        assert_eq!(profiles[1].name, "WSL · Debian");
        for p in &profiles {
            validate(p);
            assert_eq!(p.origin, AutoOrigin::Wsl);
        }
        assert!(profiles[0].content.contains("type: wsl"));
        assert!(profiles[0].content.contains("distro: \"Ubuntu-24.04\""));
        assert!(profiles[0].content.contains("preset: auto"));
    }

    #[test]
    fn slug_collisions_get_numeric_suffix() {
        let profiles = wsl_profiles_from_distros(&["a.b".into(), "a-b".into()]);
        // Both slug to `a-b`; dedupe happens in the caller for duplicate names,
        // but unique ids are still produced for distinct real names.
        let ids: Vec<&str> = profiles.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, vec!["auto-wsl-a-b", "auto-wsl-a-b-2"]);
    }
}
