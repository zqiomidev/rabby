//! Semantic token names and the 16-color ANSI palette keys.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Semantic UI tokens from `docs/07-theme-design.md` §2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TokenKey {
    #[serde(rename = "bg.canvas")]
    BgCanvas,
    #[serde(rename = "bg.surface")]
    BgSurface,
    #[serde(rename = "bg.elevated")]
    BgElevated,
    #[serde(rename = "bg.card")]
    BgCard,
    #[serde(rename = "bg.terminal")]
    BgTerminal,
    #[serde(rename = "bg.selection")]
    BgSelection,
    #[serde(rename = "bg.hover")]
    BgHover,
    #[serde(rename = "bg.active")]
    BgActive,

    #[serde(rename = "text.primary")]
    TextPrimary,
    #[serde(rename = "text.secondary")]
    TextSecondary,
    #[serde(rename = "text.muted")]
    TextMuted,
    #[serde(rename = "text.inverse")]
    TextInverse,
    #[serde(rename = "text.link")]
    TextLink,

    #[serde(rename = "border.subtle")]
    BorderSubtle,
    #[serde(rename = "border.default")]
    BorderDefault,
    #[serde(rename = "border.strong")]
    BorderStrong,
    #[serde(rename = "focus.ring")]
    FocusRing,

    #[serde(rename = "accent.primary")]
    AccentPrimary,
    #[serde(rename = "accent.secondary")]
    AccentSecondary,

    #[serde(rename = "status.success")]
    StatusSuccess,
    #[serde(rename = "status.warning")]
    StatusWarning,
    #[serde(rename = "status.danger")]
    StatusDanger,
    #[serde(rename = "status.info")]
    StatusInfo,
    #[serde(rename = "tab.selected_indicator")]
    TabSelectedIndicator,

    #[serde(rename = "syntax.key")]
    SyntaxKey,
    #[serde(rename = "syntax.string")]
    SyntaxString,
    #[serde(rename = "syntax.number")]
    SyntaxNumber,
    #[serde(rename = "syntax.comment")]
    SyntaxComment,
    #[serde(rename = "syntax.punctuation")]
    SyntaxPunctuation,
    #[serde(rename = "syntax.invalid")]
    SyntaxInvalid,
    #[serde(rename = "syntax.secret")]
    SyntaxSecret,
}

impl TokenKey {
    /// Every required semantic token, in documented order.
    pub const ALL: [Self; 31] = [
        Self::BgCanvas,
        Self::BgSurface,
        Self::BgElevated,
        Self::BgCard,
        Self::BgTerminal,
        Self::BgSelection,
        Self::BgHover,
        Self::BgActive,
        Self::TextPrimary,
        Self::TextSecondary,
        Self::TextMuted,
        Self::TextInverse,
        Self::TextLink,
        Self::BorderSubtle,
        Self::BorderDefault,
        Self::BorderStrong,
        Self::FocusRing,
        Self::AccentPrimary,
        Self::AccentSecondary,
        Self::StatusSuccess,
        Self::StatusWarning,
        Self::StatusDanger,
        Self::StatusInfo,
        Self::TabSelectedIndicator,
        Self::SyntaxKey,
        Self::SyntaxString,
        Self::SyntaxNumber,
        Self::SyntaxComment,
        Self::SyntaxPunctuation,
        Self::SyntaxInvalid,
        Self::SyntaxSecret,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BgCanvas => "bg.canvas",
            Self::BgSurface => "bg.surface",
            Self::BgElevated => "bg.elevated",
            Self::BgCard => "bg.card",
            Self::BgTerminal => "bg.terminal",
            Self::BgSelection => "bg.selection",
            Self::BgHover => "bg.hover",
            Self::BgActive => "bg.active",
            Self::TextPrimary => "text.primary",
            Self::TextSecondary => "text.secondary",
            Self::TextMuted => "text.muted",
            Self::TextInverse => "text.inverse",
            Self::TextLink => "text.link",
            Self::BorderSubtle => "border.subtle",
            Self::BorderDefault => "border.default",
            Self::BorderStrong => "border.strong",
            Self::FocusRing => "focus.ring",
            Self::AccentPrimary => "accent.primary",
            Self::AccentSecondary => "accent.secondary",
            Self::StatusSuccess => "status.success",
            Self::StatusWarning => "status.warning",
            Self::StatusDanger => "status.danger",
            Self::StatusInfo => "status.info",
            Self::TabSelectedIndicator => "tab.selected_indicator",
            Self::SyntaxKey => "syntax.key",
            Self::SyntaxString => "syntax.string",
            Self::SyntaxNumber => "syntax.number",
            Self::SyntaxComment => "syntax.comment",
            Self::SyntaxPunctuation => "syntax.punctuation",
            Self::SyntaxInvalid => "syntax.invalid",
            Self::SyntaxSecret => "syntax.secret",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|k| k.as_str() == name)
    }
}

impl fmt::Display for TokenKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The 16 ANSI palette entries defined by `docs/07-theme-design.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnsiColor {
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    BrightBlack,
    BrightRed,
    BrightGreen,
    BrightYellow,
    BrightBlue,
    BrightMagenta,
    BrightCyan,
    BrightWhite,
}

impl AnsiColor {
    pub const ALL: [Self; 16] = [
        Self::Black,
        Self::Red,
        Self::Green,
        Self::Yellow,
        Self::Blue,
        Self::Magenta,
        Self::Cyan,
        Self::White,
        Self::BrightBlack,
        Self::BrightRed,
        Self::BrightGreen,
        Self::BrightYellow,
        Self::BrightBlue,
        Self::BrightMagenta,
        Self::BrightCyan,
        Self::BrightWhite,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Black => "black",
            Self::Red => "red",
            Self::Green => "green",
            Self::Yellow => "yellow",
            Self::Blue => "blue",
            Self::Magenta => "magenta",
            Self::Cyan => "cyan",
            Self::White => "white",
            Self::BrightBlack => "bright_black",
            Self::BrightRed => "bright_red",
            Self::BrightGreen => "bright_green",
            Self::BrightYellow => "bright_yellow",
            Self::BrightBlue => "bright_blue",
            Self::BrightMagenta => "bright_magenta",
            Self::BrightCyan => "bright_cyan",
            Self::BrightWhite => "bright_white",
        }
    }

    pub const fn index(self) -> u8 {
        self as u8
    }

    pub fn from_index(index: u8) -> Option<Self> {
        Self::ALL.get(index as usize).copied()
    }
}

impl fmt::Display for AnsiColor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_count_and_lookup() {
        assert_eq!(TokenKey::ALL.len(), 31);
        for key in TokenKey::ALL {
            assert_eq!(TokenKey::from_name(key.as_str()), Some(key));
        }
        assert_eq!(TokenKey::from_name("bg.typo"), None);
        assert_eq!(TokenKey::from_name("bg.card"), Some(TokenKey::BgCard));
    }

    #[test]
    fn ansi_index_roundtrip() {
        for (i, color) in AnsiColor::ALL.iter().enumerate() {
            assert_eq!(color.index(), i as u8);
            assert_eq!(AnsiColor::from_index(i as u8), Some(*color));
        }
        assert_eq!(AnsiColor::from_index(16), None);
    }
}

/// Optional theme-level icon palette keys (`kind: theme` → `icons:`).
///
/// Shell badge colors map to [`IconKey`] entries; themes may override any
/// subset (missing entries fall back to the GUI built-in palette). `extends`
/// deep-merges the map like `tokens`/`ansi`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum IconKey {
    #[serde(rename = "shell.git_bash")]
    ShellGitBash,
    #[serde(rename = "shell.bash")]
    ShellBash,
    #[serde(rename = "shell.cmd")]
    ShellCmd,
    #[serde(rename = "shell.powershell")]
    ShellPowerShell,
    #[serde(rename = "shell.pwsh")]
    ShellPwsh,
    #[serde(rename = "shell.local")]
    ShellLocal,
    #[serde(rename = "shell.wsl")]
    ShellWsl,
    #[serde(rename = "shell.ubuntu")]
    ShellUbuntu,
    #[serde(rename = "shell.debian")]
    ShellDebian,
    #[serde(rename = "shell.ssh")]
    ShellSsh,
    #[serde(rename = "shell.serial")]
    ShellSerial,
    #[serde(rename = "shell.telnet")]
    ShellTelnet,
    /// Glyph color painted on top of shell/profile badges.
    #[serde(rename = "icon.foreground")]
    IconForeground,
}

impl IconKey {
    /// All icon palette keys, in documented order.
    pub const ALL: [Self; 13] = [
        Self::ShellGitBash,
        Self::ShellBash,
        Self::ShellCmd,
        Self::ShellPowerShell,
        Self::ShellPwsh,
        Self::ShellLocal,
        Self::ShellWsl,
        Self::ShellUbuntu,
        Self::ShellDebian,
        Self::ShellSsh,
        Self::ShellSerial,
        Self::ShellTelnet,
        Self::IconForeground,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ShellGitBash => "shell.git_bash",
            Self::ShellBash => "shell.bash",
            Self::ShellCmd => "shell.cmd",
            Self::ShellPowerShell => "shell.powershell",
            Self::ShellPwsh => "shell.pwsh",
            Self::ShellLocal => "shell.local",
            Self::ShellWsl => "shell.wsl",
            Self::ShellUbuntu => "shell.ubuntu",
            Self::ShellDebian => "shell.debian",
            Self::ShellSsh => "shell.ssh",
            Self::ShellSerial => "shell.serial",
            Self::ShellTelnet => "shell.telnet",
            Self::IconForeground => "icon.foreground",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|k| k.as_str() == name)
    }

    /// Built-in fallback color used when the active theme's `icons:` palette
    /// does not override this key (`docs/07-theme-design.md` §2.6).
    pub const fn default_color(self) -> crate::Color {
        use crate::Color;
        match self {
            Self::ShellGitBash => Color::rgb(0xF0, 0x50, 0x32),
            Self::ShellBash => Color::rgb(0x3F, 0x9B, 0x42),
            Self::ShellCmd => Color::rgb(0x2E, 0x6B, 0xD6),
            Self::ShellPowerShell => Color::rgb(0x3F, 0x7F, 0xD6),
            Self::ShellPwsh => Color::rgb(0x24, 0x59, 0xA6),
            Self::ShellLocal => Color::rgb(0x4B, 0x55, 0x63),
            Self::ShellWsl => Color::rgb(0x6C, 0x7A, 0x89),
            Self::ShellUbuntu => Color::rgb(0xE9, 0x54, 0x20),
            Self::ShellDebian => Color::rgb(0xA8, 0x00, 0x30),
            Self::ShellSsh => Color::rgb(0x2F, 0x85, 0x5A),
            Self::ShellSerial => Color::rgb(0x7C, 0x5C, 0xD6),
            Self::ShellTelnet => Color::rgb(0x0E, 0x8F, 0xB3),
            Self::IconForeground => Color::rgb(0xFF, 0xFF, 0xFF),
        }
    }
}

impl fmt::Display for IconKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod icon_key_tests {
    use super::*;

    #[test]
    fn icon_key_defaults_match_docs() {
        use crate::Color;
        assert_eq!(IconKey::ShellGitBash.default_color(), Color::rgb(0xF0, 0x50, 0x32));
        assert_eq!(IconKey::ShellUbuntu.default_color(), Color::rgb(0xE9, 0x54, 0x20));
        assert_eq!(IconKey::ShellSsh.default_color(), Color::rgb(0x2F, 0x85, 0x5A));
        assert_eq!(IconKey::IconForeground.default_color(), Color::rgb(0xFF, 0xFF, 0xFF));
        for key in IconKey::ALL {
            let hex = key.default_color().to_hex();
            assert_eq!(hex.len(), 7, "{key} default should be #RRGGBB");
        }
    }
}
