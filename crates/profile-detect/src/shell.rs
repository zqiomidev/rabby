//! Local shell auto-detection.
//!
//! The static built-ins (`windows-pwsh`, `git-bash`, `local-bash`) cover the
//! primary shells; this module adds *extra* shells that are actually present
//! on the machine:
//!
//! - Windows: Windows PowerShell (`powershell.exe`), PowerShell 7
//!   (`pwsh.exe`) and Command Prompt (`cmd.exe`). Each shell maps to its own
//!   preset and executable so cmd / Windows PowerShell / PowerShell 7 launch
//!   distinct shells and are never duplicated.
//! - Unix: `zsh` and `fish` found in `PATH` or common bin directories (Bash is
//!   already covered by the built-in `local-bash` Profile).

use std::path::Path;

use crate::{yaml_str, AutoOrigin, AutoProfile};

struct ShellCandidate {
    id: &'static str,
    name: &'static str,
    icon: &'static str,
    preset: &'static str,
    command: &'static str,
}

const WINDOWS_SHELLS: &[ShellCandidate] = &[
    ShellCandidate {
        id: "auto-shell-powershell",
        name: "Windows PowerShell",
        icon: "powershell",
        preset: "powershell",
        command: "powershell.exe",
    },
    ShellCandidate {
        id: "auto-shell-pwsh",
        name: "PowerShell 7",
        icon: "pwsh",
        preset: "pwsh",
        command: "pwsh.exe",
    },
    ShellCandidate {
        id: "auto-shell-cmd",
        name: "Command Prompt",
        icon: "cmd",
        preset: "cmd",
        command: "cmd.exe",
    },
];

const UNIX_SHELLS: &[ShellCandidate] = &[
    ShellCandidate {
        id: "auto-shell-zsh",
        name: "Zsh",
        icon: "zsh",
        preset: "zsh",
        command: "zsh",
    },
    ShellCandidate {
        id: "auto-shell-fish",
        name: "Fish",
        icon: "bash",
        preset: "fish",
        command: "fish",
    },
];

/// Detect available local shells for the current platform.
pub fn detect_shells() -> Vec<AutoProfile> {
    #[cfg(windows)]
    {
        detect_shells_with(windows_executable_exists, true)
    }
    #[cfg(not(windows))]
    {
        detect_shells_with(unix_executable_exists, false)
    }
}

/// Pure detection helper: `exists` decides whether a shell command is
/// available; `windows` selects the candidate list. Used by unit tests.
pub fn detect_shells_with(exists: impl Fn(&str) -> bool, windows: bool) -> Vec<AutoProfile> {
    let candidates = if windows { WINDOWS_SHELLS } else { UNIX_SHELLS };
    candidates
        .iter()
        .filter(|c| exists(c.command))
        .map(shell_profile)
        .collect()
}

fn shell_profile(candidate: &ShellCandidate) -> AutoProfile {
    let mut yaml = String::new();
    yaml.push_str("schema_version: 1\n");
    yaml.push_str(&format!("id: {}\n", yaml_str(candidate.id)));
    yaml.push_str("kind: terminal\n");
    yaml.push_str(&format!("name: {}\n", yaml_str(candidate.name)));
    yaml.push_str(&format!("icon: {}\n", yaml_str(candidate.icon)));
    yaml.push_str("connection:\n  type: local\n  shell:\n");
    yaml.push_str(&format!("    preset: {}\n", candidate.preset));
    yaml.push_str("terminal:\n  encoding: utf-8\n");
    AutoProfile {
        id: candidate.id.to_string(),
        name: candidate.name.to_string(),
        origin: AutoOrigin::Shell,
        content: yaml,
    }
}

#[cfg(windows)]
fn windows_executable_exists(command: &str) -> bool {
    // Windows PowerShell lives in a versioned directory that is normally on
    // PATH; check the canonical SystemRoot location first to avoid spawning.
    let system_root = std::env::var_os("SystemRoot")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
    let canonical = match command.to_ascii_lowercase().as_str() {
        "powershell.exe" => Some(
            system_root
                .join("System32")
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe"),
        ),
        "cmd.exe" => Some(system_root.join("System32").join("cmd.exe")),
        _ => None,
    };
    if canonical.as_deref().map(|p| p.is_file()).unwrap_or(false) {
        return true;
    }
    if command.eq_ignore_ascii_case("pwsh.exe") {
        for root in [
            std::env::var_os("ProgramFiles"),
            std::env::var_os("ProgramFiles(x86)"),
            Some(std::ffi::OsString::from(r"C:\Program Files")),
        ]
        .into_iter()
        .flatten()
        {
            let candidate = std::path::PathBuf::from(root)
                .join("PowerShell")
                .join("7")
                .join("pwsh.exe");
            if candidate.is_file() {
                return true;
            }
        }
    }
    path_has_executable(command)
}

#[cfg_attr(not(unix), allow(dead_code))]
fn unix_executable_exists(command: &str) -> bool {
    path_has_executable(command)
}

fn path_search_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs: Vec<std::path::PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    for extra in ["/usr/bin", "/usr/local/bin", "/opt/homebrew/bin", "/bin"] {
        dirs.push(std::path::PathBuf::from(extra));
    }
    dirs.sort();
    dirs.dedup();
    dirs
}

fn path_has_executable(command: &str) -> bool {
    if command.is_empty() || command.contains(['/', '\\']) {
        return false;
    }
    path_search_dirs().iter().any(|dir| is_executable_file(&dir.join(command)))
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validate(profile: &AutoProfile) {
        let report = rabby_profile::validate_text(
            &profile.content,
            rabby_profile::Format::Yaml,
            &format!("auto://{}", profile.id),
            &rabby_profile::SemanticContext::default(),
        );
        assert!(!report.has_errors(), "invalid {}: {:?}", profile.id, report.diagnostics);
    }

    #[test]
    fn detects_windows_shells_only_when_present_and_keeps_each_distinct() {
        let all = detect_shells_with(
            |c| c == "powershell.exe" || c == "pwsh.exe" || c == "cmd.exe",
            true,
        );
        assert_eq!(
            all.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            vec!["auto-shell-powershell", "auto-shell-pwsh", "auto-shell-cmd"]
        );
        assert_eq!(all[0].name, "Windows PowerShell");
        assert_eq!(all[1].name, "PowerShell 7");
        assert_eq!(all[2].name, "Command Prompt");
        // Distinct presets/executables; no duplicate ids or names.
        let presets: Vec<&str> = WINDOWS_SHELLS.iter().map(|c| c.preset).collect();
        assert_eq!(presets, vec!["powershell", "pwsh", "cmd"]);
        let commands: Vec<&str> = WINDOWS_SHELLS.iter().map(|c| c.command).collect();
        assert_eq!(commands, vec!["powershell.exe", "pwsh.exe", "cmd.exe"]);
        let mut ids: Vec<&str> = WINDOWS_SHELLS.iter().map(|c| c.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), WINDOWS_SHELLS.len());
        for p in &all {
            validate(p);
        }
        // PowerShell 7 is only listed when pwsh.exe actually exists.
        let without_pwsh = detect_shells_with(|c| c == "powershell.exe" || c == "cmd.exe", true);
        assert_eq!(
            without_pwsh.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            vec!["auto-shell-powershell", "auto-shell-cmd"]
        );
        let pwsh_only = detect_shells_with(|c| c == "pwsh.exe", true);
        assert_eq!(pwsh_only.len(), 1);
        assert_eq!(pwsh_only[0].id, "auto-shell-pwsh");
        assert!(pwsh_only[0].content.contains("preset: pwsh"));
        let cmd_only = detect_shells_with(|c| c == "cmd.exe", true);
        assert_eq!(cmd_only.len(), 1);
        assert_eq!(cmd_only[0].id, "auto-shell-cmd");
        assert!(cmd_only[0].content.contains("preset: cmd"));
        assert!(detect_shells_with(|_| false, true).is_empty());
    }

    #[test]
    fn detects_unix_shells_without_duplicating_builtin_bash() {
        let unix = detect_shells_with(|c| c == "bash" || c == "zsh" || c == "fish", false);
        assert_eq!(unix.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec!["auto-shell-zsh", "auto-shell-fish"]);
        for p in &unix {
            validate(p);
        }
        assert!(detect_shells_with(|_| false, false).is_empty());
    }
}
