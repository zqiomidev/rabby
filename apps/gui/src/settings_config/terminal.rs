//! Terminal UI preferences and their YAML patches.

use super::yaml_patch::{patch_yaml_path, PatchValue};

pub const DEFAULT_SCROLLBACK_LINES: u32 = rabby_profile::DEFAULT_SCROLLBACK_LINES;
pub const MIN_SCROLLBACK_LINES: u32 = rabby_profile::MIN_SCROLLBACK_LINES;
pub const MAX_SCROLLBACK_LINES: u32 = rabby_profile::MAX_SCROLLBACK_LINES;

/// Parse `terminal.scrollback_lines`: an integer in 1000–100000 (lines).
pub fn parse_scrollback_lines(raw: &str) -> Option<u32> {
    let value = raw.trim().parse::<u32>().ok()?;
    (MIN_SCROLLBACK_LINES..=MAX_SCROLLBACK_LINES)
        .contains(&value)
        .then_some(value)
}

/// Parse a YAML `terminal.scrollback_lines` value, accepting only the
/// documented 1000–100000 integer range (out-of-range falls back to default).
pub fn parse_scrollback_lines_yaml(value: Option<&serde_yaml::Value>) -> u32 {
    value
        .and_then(serde_yaml::Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .filter(|v| (MIN_SCROLLBACK_LINES..=MAX_SCROLLBACK_LINES).contains(v))
        .unwrap_or(DEFAULT_SCROLLBACK_LINES)
}

/// `terminal.right_click` behaviour on the GUI terminal surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RightClickMode {
    Off,
    #[default]
    Menu,
    Paste,
    Clipboard,
}

impl RightClickMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" => Some(Self::Off),
            "menu" => Some(Self::Menu),
            "paste" => Some(Self::Paste),
            "clipboard" => Some(Self::Clipboard),
            _ => None,
        }
    }

    pub fn as_yaml(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Menu => "menu",
            Self::Paste => "paste",
            Self::Clipboard => "clipboard",
        }
    }
}

/// Terminal cursor shape preference (`terminal.cursor_shape`); mirrors the
/// Profile schema values `block | beam | underline`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorShapePref {
    #[default]
    Block,
    Beam,
    Underline,
}

impl CursorShapePref {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "block" => Some(Self::Block),
            "beam" | "bar" => Some(Self::Beam),
            "underline" => Some(Self::Underline),
            _ => None,
        }
    }

    pub fn as_yaml(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Beam => "beam",
            Self::Underline => "underline",
        }
    }
}

/// GUI-consumed terminal defaults from the global `terminal` section.
#[derive(Debug, Clone, PartialEq)]
pub struct TerminalUiSettings {
    pub copy_on_select: bool,
    pub right_click: RightClickMode,
    pub paste_on_middle_click: bool,
    /// Ask for confirmation when pasted text contains line breaks
    /// (`terminal.warn_on_multiline_paste`, default true).
    pub warn_on_multiline_paste: bool,
    /// Trim surrounding whitespace / a single trailing newline on paste
    /// (`terminal.trim_whitespace_on_paste`, default true).
    pub trim_whitespace_on_paste: bool,
    /// Wrap pastes in `ESC[200~`/`ESC[201~` when the application enabled
    /// DECSET 2004 (`terminal.bracketed_paste`, default true).
    pub bracketed_paste: bool,
    pub scroll_on_input: bool,
    pub scroll_on_output: bool,
    pub cursor_shape: CursorShapePref,
    pub cursor_blink: bool,
    /// Single terminal scrollback capacity in lines (`terminal.scrollback_lines`,
    /// default 10000, range 1000–100000; applies to newly opened sessions).
    pub scrollback_lines: u32,
}

impl Default for TerminalUiSettings {
    fn default() -> Self {
        Self {
            copy_on_select: false,
            right_click: RightClickMode::Menu,
            paste_on_middle_click: false,
            warn_on_multiline_paste: true,
            trim_whitespace_on_paste: true,
            bracketed_paste: true,
            scroll_on_input: true,
            scroll_on_output: true,
            cursor_shape: CursorShapePref::Block,
            cursor_blink: true,
            scrollback_lines: DEFAULT_SCROLLBACK_LINES,
        }
    }
}

pub fn patch_terminal_copy_on_select(yaml: &str, enabled: bool) -> String {
    patch_yaml_path(
        yaml,
        &["terminal", "copy_on_select"],
        PatchValue::Bool(enabled),
    )
}

pub fn patch_terminal_right_click(yaml: &str, mode: RightClickMode) -> String {
    patch_yaml_path(
        yaml,
        &["terminal", "right_click"],
        PatchValue::Str(mode.as_yaml().to_string()),
    )
}

pub fn patch_terminal_cursor_shape(yaml: &str, shape: CursorShapePref) -> String {
    patch_yaml_path(
        yaml,
        &["terminal", "cursor_shape"],
        PatchValue::Str(shape.as_yaml().to_string()),
    )
}

pub fn patch_terminal_cursor_blink(yaml: &str, enabled: bool) -> String {
    patch_yaml_path(
        yaml,
        &["terminal", "cursor_blink"],
        PatchValue::Bool(enabled),
    )
}

pub fn patch_terminal_paste_on_middle_click(yaml: &str, enabled: bool) -> String {
    patch_yaml_path(
        yaml,
        &["terminal", "paste_on_middle_click"],
        PatchValue::Bool(enabled),
    )
}

pub fn patch_terminal_warn_on_multiline_paste(yaml: &str, enabled: bool) -> String {
    patch_yaml_path(
        yaml,
        &["terminal", "warn_on_multiline_paste"],
        PatchValue::Bool(enabled),
    )
}

pub fn patch_terminal_trim_whitespace_on_paste(yaml: &str, enabled: bool) -> String {
    patch_yaml_path(
        yaml,
        &["terminal", "trim_whitespace_on_paste"],
        PatchValue::Bool(enabled),
    )
}

pub fn patch_terminal_bracketed_paste(yaml: &str, enabled: bool) -> String {
    patch_yaml_path(
        yaml,
        &["terminal", "bracketed_paste"],
        PatchValue::Bool(enabled),
    )
}

pub fn patch_terminal_scroll_on_input(yaml: &str, enabled: bool) -> String {
    patch_yaml_path(
        yaml,
        &["terminal", "scroll_on_input"],
        PatchValue::Bool(enabled),
    )
}

pub fn patch_terminal_scroll_on_output(yaml: &str, enabled: bool) -> String {
    patch_yaml_path(
        yaml,
        &["terminal", "scroll_on_output"],
        PatchValue::Bool(enabled),
    )
}

pub fn patch_terminal_scrollback_lines(yaml: &str, lines: u32) -> String {
    patch_yaml_path(
        yaml,
        &["terminal", "scrollback_lines"],
        PatchValue::Int(i64::from(lines)),
    )
}
