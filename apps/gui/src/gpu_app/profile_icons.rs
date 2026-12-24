//! Colored shell/profile badges inspired by Tabby's shell icons.
//!
//! GPUI's `svg()` element paints a monochrome alpha mask, so multi-color
//! icons are composed from a colored rounded badge plus a white line glyph.
//! Each local shell family (Git Bash / Bash / CMD / PowerShell 7 / WSL / ...)
//! and remote connection type gets a distinct color and glyph so the sidebar,
//! connection picker and tabs are visually distinguishable at a glance.

use gpui::{
    div, px, rgb, AnyElement, IntoElement, ParentElement, Styled as _,
};

use super::icons::icon;
use crate::profile_parse::ProfileMeta;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ShellIconKind {
    GitBash,
    Bash,
    Cmd,
    PowerShell,
    PowerShellCore,
    Local,
    Wsl,
    Ubuntu,
    Debian,
    Ssh,
    Serial,
    Telnet,
}

impl ShellIconKind {
    fn colors(self) -> (u32, &'static str, bool) {
        // (background, glyph, circular)
        match self {
            Self::GitBash => (0xF05032, "git", false),
            Self::Bash => (0x3F9B42, "terminal", false),
            Self::Cmd => (0x2E6BD6, "windows", false),
            Self::PowerShell => (0x3F7FD6, "terminal", false),
            Self::PowerShellCore => (0x2459A6, "terminal", false),
            Self::Local => (0x4B5563, "terminal", false),
            Self::Wsl => (0x6C7A89, "linux", true),
            Self::Ubuntu => (0xE95420, "linux", true),
            Self::Debian => (0xA80030, "linux", true),
            Self::Ssh => (0x2F855A, "ssh", false),
            Self::Serial => (0x7C5CD6, "serial", false),
            Self::Telnet => (0x0E8FB3, "telnet", false),
        }
    }
}

/// Pick a shell/profile icon kind from stable profile fields and parsed YAML
/// metadata. `badge` is the connection badge (`SSH` / `WSL` / ... / `LOCAL`).
pub(super) fn kind_for(
    profile_id: &str,
    name: &str,
    badge: &str,
    meta: Option<&ProfileMeta>,
    kind: Option<&str>,
) -> ShellIconKind {
    let badge = badge.to_ascii_uppercase();
    match badge.as_str() {
        "SSH" => return ShellIconKind::Ssh,
        "SERIAL" => return ShellIconKind::Serial,
        "TELNET" => return ShellIconKind::Telnet,
        "WSL" => {
            let text = format!(
                "{} {} {}",
                profile_id,
                name,
                meta.and_then(|m| m.shell.as_deref()).unwrap_or("")
            )
            .to_ascii_lowercase();
            if text.contains("ubuntu") {
                return ShellIconKind::Ubuntu;
            }
            if text.contains("debian") {
                return ShellIconKind::Debian;
            }
            return ShellIconKind::Wsl;
        }
        "PWSH" => return ShellIconKind::PowerShellCore,
        _ => {}
    }

    if matches!(kind, Some("ssh")) {
        return ShellIconKind::Ssh;
    }

    let shell_text = meta
        .map(|m| {
            format!(
                "{} {}",
                m.shell.as_deref().unwrap_or(""),
                m.shell_program.as_deref().unwrap_or("")
            )
        })
        .unwrap_or_default();
    let text = format!("{profile_id} {name} {shell_text}").to_ascii_lowercase();
    if text.contains("git-bash") || text.contains("git bash") || (text.contains("git") && text.contains("bash")) {
        ShellIconKind::GitBash
    } else if text.contains("ubuntu") {
        ShellIconKind::Ubuntu
    } else if text.contains("debian") {
        ShellIconKind::Debian
    } else if text.contains("pwsh") || text.contains("powershell core") || text.contains("powershell 7") || text.contains("windows-pwsh") {
        ShellIconKind::PowerShellCore
    } else if text.contains("powershell") || text.contains("powershell.exe") {
        ShellIconKind::PowerShell
    } else if text.contains("cmd") || text.contains("clink") {
        ShellIconKind::Cmd
    } else if text.contains("wsl") {
        ShellIconKind::Wsl
    } else if text.contains("bash") || text.contains("zsh") || text.contains("sh.exe") || text.contains("/sh") {
        ShellIconKind::Bash
    } else {
        ShellIconKind::Local
    }
}

/// Colored shell badge rendered at `size` logical pixels (square, ~19px for
/// sidebar/picker rows and 15px for tabs).
pub(super) fn badge(kind: ShellIconKind, size: f32) -> AnyElement {
    let (bg, glyph, circular) = kind.colors();
    let glyph_size = (size * 0.66).max(9.0);
    let mut el = div()
        .flex()
        .items_center()
        .justify_center()
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
        .bg(rgb(bg))
        .child(icon(glyph, glyph_size, rgb(0xffffff)));
    el = if circular { el.rounded_full() } else { el.rounded(px(4.0)) };
    el.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile_parse::parse_profile_meta;

    #[test]
    fn shell_icon_kinds_follow_profile_id_shell_and_connection() {
        let git = parse_profile_meta(
            "connection:\n  type: local\n  shell:\n    preset: git-bash\n",
        );
        assert_eq!(
            kind_for("git-bash", "Git Bash", "LOCAL", Some(&git), Some("terminal")),
            ShellIconKind::GitBash
        );
        let cmd = parse_profile_meta(
            "connection:\n  type: local\n  shell:\n    program: cmd.exe\n",
        );
        assert_eq!(
            kind_for("my-cmd", "My CMD", "LOCAL", Some(&cmd), Some("terminal")),
            ShellIconKind::Cmd
        );
        let pwsh = parse_profile_meta("connection:\n  type: local\n  shell:\n    preset: pwsh\n");
        assert_eq!(
            kind_for("windows-pwsh", "PowerShell 7", "LOCAL", Some(&pwsh), Some("terminal")),
            ShellIconKind::PowerShellCore
        );
        assert_eq!(
            kind_for("local-bash", "Bash", "LOCAL", None, Some("terminal")),
            ShellIconKind::Bash
        );
        assert_eq!(
            kind_for("local-default", "Local Shell (Auto)", "LOCAL", None, Some("terminal")),
            ShellIconKind::Local
        );
        assert_eq!(
            kind_for("ubuntu", "ubuntu", "WSL", None, Some("terminal")),
            ShellIconKind::Ubuntu
        );
        assert_eq!(
            kind_for("prod", "Prod", "SSH", None, Some("terminal")),
            ShellIconKind::Ssh
        );
        assert_eq!(
            kind_for("uart", "UART", "SERIAL", None, Some("terminal")),
            ShellIconKind::Serial
        );
        assert_eq!(
            kind_for("bbs", "BBS", "TELNET", None, Some("terminal")),
            ShellIconKind::Telnet
        );
    }
}
