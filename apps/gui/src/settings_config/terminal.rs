//! Terminal UI preferences and their YAML patches.

use super::yaml_patch::{patch_yaml_path, PatchValue};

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
    pub scroll_on_input: bool,
    pub scroll_on_output: bool,
    pub cursor_shape: CursorShapePref,
    pub cursor_blink: bool,
}

impl Default for TerminalUiSettings {
    fn default() -> Self {
        Self {
            copy_on_select: false,
            right_click: RightClickMode::Menu,
            paste_on_middle_click: false,
            scroll_on_input: true,
            scroll_on_output: true,
            cursor_shape: CursorShapePref::Block,
            cursor_blink: true,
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
