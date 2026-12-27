//! Colored shell/profile badges inspired by Tabby's shell icons.
//!
//! GPUI's `svg()` element paints a monochrome alpha mask, so multi-color
//! icons are composed from a colored rounded badge plus a line glyph.
//!
//! Precedence for the badge color (docs/07 §2.6, docs/03 §4):
//!   1. Profile explicit `icon_color` (`#RRGGBB` / `#RRGGBBAA`)
//!   2. active theme `icons.shell.*` palette entry
//!   3. built-in default color per shell/connection family
//!
//! The glyph itself can be tinted by the theme's `icons.icon.foreground`
//! (default white). The Profile's explicit `icon` overrides the shell/profile
//! kind using built-in semantic names (`git-bash`, `bash`, `cmd`,
//! `powershell`, `pwsh`, `wsl`, `ubuntu`, `debian`, `ssh`, `serial`, `telnet`,
//! `terminal`, `local`, `server`); unknown names fall back to auto-detection.

use gpui::{div, AnyElement, IntoElement, ParentElement, Styled as _};
use dotterm_theme::{Color, IconKey, MetricsKey, ResolvedTheme, TokenKey};

use super::icons::{ui_custom_svg, ui_icon_inline};
use super::util::{to_gpui, Palette};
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
    /// Built-in badge glyph and shape; colors come from [`IconKey::default_color`]
    /// (or the active theme's `icons:` palette).
    fn glyph(self) -> &'static str {
        match self {
            Self::GitBash => "git",
            Self::Bash => "terminal",
            Self::Cmd => "windows",
            Self::PowerShell => "terminal",
            Self::PowerShellCore => "terminal",
            Self::Local => "terminal",
            Self::Wsl => "linux",
            Self::Ubuntu => "linux",
            Self::Debian => "linux",
            Self::Ssh => "ssh",
            Self::Serial => "serial",
            Self::Telnet => "telnet",
        }
    }

    fn circular(self) -> bool {
        matches!(self, Self::Wsl | Self::Ubuntu | Self::Debian)
    }

    /// Theme `icons:` palette key controlling this badge's background.
    fn palette_key(self) -> IconKey {
        match self {
            Self::GitBash => IconKey::ShellGitBash,
            Self::Bash => IconKey::ShellBash,
            Self::Cmd => IconKey::ShellCmd,
            Self::PowerShell => IconKey::ShellPowerShell,
            Self::PowerShellCore => IconKey::ShellPwsh,
            Self::Local => IconKey::ShellLocal,
            Self::Wsl => IconKey::ShellWsl,
            Self::Ubuntu => IconKey::ShellUbuntu,
            Self::Debian => IconKey::ShellDebian,
            Self::Ssh => IconKey::ShellSsh,
            Self::Serial => IconKey::ShellSerial,
            Self::Telnet => IconKey::ShellTelnet,
        }
    }
}

/// Palette for the active theme (or the built-in Graphite Dark fallback when
/// called without a theme, e.g. state-only tests).
fn palette_for(theme: Option<&ResolvedTheme>) -> Palette {
    match theme {
        Some(theme) => Palette::from_theme(theme),
        None => {
            let registry = dotterm_theme::ThemeRegistry::with_builtins();
            let resolved = registry
                .resolve("graphite-dark")
                .expect("builtin graphite-dark theme");
            Palette::from_theme(&resolved)
        }
    }
}

/// Map a Profile `icon:` semantic name (case-insensitive) to a built-in kind.
pub(super) fn semantic_kind(name: &str) -> Option<ShellIconKind> {
    let trimmed = name.trim();
    if trimmed.starts_with("custom:") {
        return None;
    }
    let key = trimmed.to_ascii_lowercase().replace('_', "-");
    match key.as_str() {
        "git-bash" | "gitbash" => Some(ShellIconKind::GitBash),
        "bash" | "shell" | "zsh" | "sh" => Some(ShellIconKind::Bash),
        "cmd" | "cmd.exe" | "command-prompt" => Some(ShellIconKind::Cmd),
        "powershell" | "powershell.exe" => Some(ShellIconKind::PowerShell),
        "pwsh" | "powershell-core" | "powershell-7" => Some(ShellIconKind::PowerShellCore),
        "local" | "terminal" => Some(ShellIconKind::Local),
        "wsl" => Some(ShellIconKind::Wsl),
        "ubuntu" => Some(ShellIconKind::Ubuntu),
        "debian" => Some(ShellIconKind::Debian),
        "ssh" | "server" | "remote" => Some(ShellIconKind::Ssh),
        "serial" | "uart" => Some(ShellIconKind::Serial),
        "telnet" => Some(ShellIconKind::Telnet),
        _ => None,
    }
}

/// Parse `icon_color` (`#RRGGBB` / `#RRGGBBAA`), ignoring invalid values.
pub(super) fn parse_icon_color(meta: Option<&ProfileMeta>) -> Option<Color> {
    meta.and_then(|m| m.icon_color.as_deref())
        .and_then(|raw| raw.trim().parse::<Color>().ok())
}

/// Pick a shell/profile icon kind from explicit Profile `icon:` first, then
/// stable profile fields and parsed YAML metadata. `badge` is the connection
/// badge (`SSH` / `WSL` / ... / `LOCAL`).
pub(super) fn kind_for(
    profile_id: &str,
    name: &str,
    badge: &str,
    meta: Option<&ProfileMeta>,
    kind: Option<&str>,
) -> ShellIconKind {
    if let Some(explicit) = meta.and_then(|m| m.icon.as_deref()).and_then(semantic_kind) {
        return explicit;
    }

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

/// Resolve badge colors: Profile `icon_color` > theme `icons.shell.*` >
/// [`IconKey::default_color`]. Returns `(background, glyph color, circular)`.
pub(super) fn colors_for(
    kind: ShellIconKind,
    theme: Option<&ResolvedTheme>,
    icon_color: Option<Color>,
) -> (Color, Color, bool) {
    let background = icon_color
        .or_else(|| theme.and_then(|t| t.icons.get(&kind.palette_key()).copied()))
        .unwrap_or_else(|| kind.palette_key().default_color());
    let foreground = theme
        .and_then(|t| t.icons.get(&IconKey::IconForeground).copied())
        .unwrap_or_else(|| IconKey::IconForeground.default_color());
    (background, foreground, kind.circular())
}

/// Colored shell badge. Visual size comes from the active theme metrics
/// (`metrics.badge.height` for the badge box and `metrics.icon.size.inline` for
/// the glyph; custom SVGs use `metrics.icon.size.nav` through
/// [`ui_custom_svg`]). The `_size` argument is retained only for callers that
/// still pass a legacy hint; metrics decide the rendered dimensions.
///
/// When `custom_svg` is present (Profile `icon: custom:<name>`, validated and
/// loaded by Core), the custom SVG is drawn as a monochrome glyph tinted with
/// explicit `icon_color` > theme `icon.foreground` > `text.secondary`.
pub(super) fn badge(
    kind: ShellIconKind,
    _size: f32,
    theme: Option<&ResolvedTheme>,
    icon_color: Option<Color>,
    custom_svg: Option<&str>,
) -> AnyElement {
    let p = palette_for(theme);
    if let Some(data) = custom_svg {
        let color = icon_color
            .map(to_gpui)
            .or_else(|| {
                theme.and_then(|t| t.icons.get(&IconKey::IconForeground).copied().map(to_gpui))
            })
            .or_else(|| theme.map(|t| to_gpui(t.token(TokenKey::TextSecondary))))
            .unwrap_or(p.text_secondary);
        return div()
            .flex()
            .items_center()
            .justify_center()
            .w(p.metric_rem(MetricsKey::IconSizeNav))
            .h(p.metric_rem(MetricsKey::IconSizeNav))
            .flex_shrink_0()
            .child(ui_custom_svg(data, &p, color))
            .into_any_element();
    }
    let (bg, fg, circular) = colors_for(kind, theme, icon_color);
    let mut el = div()
        .flex()
        .items_center()
        .justify_center()
        .w(p.metric_rem(MetricsKey::BadgeHeight))
        .h(p.metric_rem(MetricsKey::BadgeHeight))
        .flex_shrink_0()
        .bg(to_gpui(bg))
        .child(ui_icon_inline(kind.glyph(), &p, to_gpui(fg)));
    el = if circular {
        el.rounded_full()
    } else {
        el.rounded(p.metric_rem(MetricsKey::RadiusSm))
    };
    el.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile_parse::parse_profile_meta;
    use dotterm_theme::{ThemeRegistry, GRAPHITE_DARK_YAML};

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

    #[test]
    fn explicit_profile_icon_overrides_auto_detection() {
        let meta = parse_profile_meta(
            "icon: ubuntu\nconnection:\n  type: ssh\n  host: example.com\n",
        );
        assert_eq!(meta.icon.as_deref(), Some("ubuntu"));
        // Explicit semantic icon wins over the SSH connection badge.
        assert_eq!(
            kind_for("prod", "Prod", "SSH", Some(&meta), Some("terminal")),
            ShellIconKind::Ubuntu
        );
        // Unknown icon name falls back to auto-detection instead of breaking the UI.
        let unknown = parse_profile_meta(
            "icon: does-not-exist\nconnection:\n  type: ssh\n  host: example.com\n",
        );
        assert_eq!(
            kind_for("prod", "Prod", "SSH", Some(&unknown), Some("terminal")),
            ShellIconKind::Ssh
        );
        for (name, expected) in [
            ("git-bash", ShellIconKind::GitBash),
            ("BASH", ShellIconKind::Bash),
            ("cmd", ShellIconKind::Cmd),
            ("powershell", ShellIconKind::PowerShell),
            ("pwsh", ShellIconKind::PowerShellCore),
            ("wsl", ShellIconKind::Wsl),
            ("ubuntu", ShellIconKind::Ubuntu),
            ("debian", ShellIconKind::Debian),
            ("ssh", ShellIconKind::Ssh),
            ("server", ShellIconKind::Ssh),
            ("serial", ShellIconKind::Serial),
            ("telnet", ShellIconKind::Telnet),
            ("terminal", ShellIconKind::Local),
            ("local", ShellIconKind::Local),
        ] {
            assert_eq!(semantic_kind(name), Some(expected), "{name}");
        }
        assert_eq!(semantic_kind("nope"), None);
        assert_eq!(semantic_kind("custom:logo"), None);
        let custom_meta = parse_profile_meta("icon: custom:logo\n");
        assert_eq!(custom_meta.icon.as_deref(), Some("custom:logo"));
        assert_eq!(custom_meta.custom_icon_svg, None);
    }

    #[test]
    fn badge_colors_prefer_profile_then_theme_then_builtin() {
        let mut registry = ThemeRegistry::with_builtins();
        registry
            .register_yaml(
                r##"
schema_version: 1
id: blue-icons
kind: theme
name: Blue Icons
mode: dark
extends: graphite-dark
icons:
  shell.ssh: "#112233"
  icon.foreground: "#F0F0F0"
"##,
            )
            .unwrap();
        let theme = registry.resolve("blue-icons").unwrap();
        let builtin = registry.resolve("graphite-dark").unwrap();

        // Theme palette overrides builtin default for the SSH badge.
        let (bg, fg, circular) = colors_for(ShellIconKind::Ssh, Some(&theme), None);
        assert_eq!(bg, Color::rgb(0x11, 0x22, 0x33));
        assert_eq!(fg, Color::rgb(0xF0, 0xF0, 0xF0));
        assert!(!circular);

        // Theme without icons falls back to `IconKey::default_color` and the
        // default badge foreground.
        let (bg, fg, _) = colors_for(ShellIconKind::Ssh, Some(&builtin), None);
        assert_eq!(bg, IconKey::ShellSsh.default_color());
        assert_eq!(fg, IconKey::IconForeground.default_color());

        // Explicit Profile icon_color beats both theme and builtin.
        let meta = parse_profile_meta("id: prod\nicon_color: \"#ABCDEF\"\n");
        let explicit = parse_icon_color(Some(&meta));
        assert_eq!(explicit, Some(Color::rgb(0xAB, 0xCD, 0xEF)));
        let (bg, fg, _) = colors_for(ShellIconKind::Ssh, Some(&theme), explicit);
        assert_eq!(bg, Color::rgb(0xAB, 0xCD, 0xEF));
        assert_eq!(fg, Color::rgb(0xF0, 0xF0, 0xF0));

        // 8-digit hex with alpha is accepted; malformed colors are ignored.
        let meta = parse_profile_meta("id: prod\nicon_color: \"#ABCDEF80\"\n");
        assert_eq!(parse_icon_color(Some(&meta)), Some(Color::rgba(0xAB, 0xCD, 0xEF, 0x80)));
        let meta = parse_profile_meta("id: prod\nicon_color: \"orange\"\n");
        assert_eq!(parse_icon_color(Some(&meta)), None);
    }

    #[test]
    fn theme_icons_can_be_defined_on_top_of_builtin_yaml() {
        // The built-in theme yaml must still parse without any `icons:` section
        // and every key resolves through the theme-crate fallback palette.
        let theme = dotterm_theme::ThemeDef::from_yaml(GRAPHITE_DARK_YAML).unwrap();
        assert!(theme.icons.is_empty());
        // Fallback colors live in the theme crate; GUI keeps no local table.
        assert_eq!(IconKey::ShellGitBash.default_color().to_hex(), "#F05032");
        assert_eq!(IconKey::ShellSsh.default_color().to_hex(), "#2F855A");
        assert_eq!(IconKey::IconForeground.default_color().to_hex(), "#FFFFFF");
    }
}

