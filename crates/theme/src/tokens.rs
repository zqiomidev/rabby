//! Semantic token names and the 16-color ANSI palette keys.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Semantic UI tokens from `docs/09-theme-design.md` §2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TokenKey {
    #[serde(rename = "bg.canvas")]
    BgCanvas,
    #[serde(rename = "bg.surface")]
    BgSurface,
    #[serde(rename = "bg.elevated")]
    BgElevated,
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
    pub const ALL: [Self; 29] = [
        Self::BgCanvas,
        Self::BgSurface,
        Self::BgElevated,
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

/// The 16 ANSI palette entries defined by `docs/09-theme-design.md`.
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
        assert_eq!(TokenKey::ALL.len(), 29);
        for key in TokenKey::ALL {
            assert_eq!(TokenKey::from_name(key.as_str()), Some(key));
        }
        assert_eq!(TokenKey::from_name("bg.typo"), None);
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
