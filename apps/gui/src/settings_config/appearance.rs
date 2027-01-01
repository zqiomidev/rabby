//! Appearance, font, density and UI-scale settings plus their YAML patches.

use serde_yaml::Value;

use super::terminal::{CursorShapePref, RightClickMode, TerminalUiSettings};
use super::wasm::{parse_wasm_defaults, WasmDefaults};
use super::yaml_patch::{patch_yaml_path, PatchValue};

/// `app.theme_mode` selection (defaults to `auto`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeModePref {
    #[default]
    Auto,
    Dark,
    Light,
}

impl ThemeModePref {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            _ => None,
        }
    }

    pub fn as_yaml(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }
}

/// `app.density`: UI spacing preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiDensity {
    #[default]
    Compact,
    Cozy,
    Comfortable,
}

impl UiDensity {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "compact" => Some(Self::Compact),
            "cozy" => Some(Self::Cozy),
            "comfortable" => Some(Self::Comfortable),
            _ => None,
        }
    }

    pub fn as_yaml(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Cozy => "cozy",
            Self::Comfortable => "comfortable",
        }
    }

    /// Default terminal inner padding (logical px) when a Profile does not set
    /// `appearance.padding`. `compact` keeps the historical 12px default.
    pub fn terminal_padding(self) -> f32 {
        match self {
            Self::Compact => 12.0,
            Self::Cozy => 16.0,
            Self::Comfortable => 20.0,
        }
    }

    /// Vertical spacing used by the settings pages.
    pub fn settings_gap(self) -> f32 {
        match self {
            Self::Compact => 12.0,
            Self::Cozy => 16.0,
            Self::Comfortable => 20.0,
        }
    }

    /// Height of a settings navigation item.
    pub fn nav_item_height(self) -> f32 {
        match self {
            Self::Compact => 34.0,
            Self::Cozy => 38.0,
            Self::Comfortable => 42.0,
        }
    }
}

/// Main-window close behaviour (`app.close_behavior`, docs/03 §5):
/// `Tray` hides the window to the system tray and keeps sessions running;
/// `Exit` quits the GUI process (default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CloseBehavior {
    Tray,
    #[default]
    Exit,
}

impl CloseBehavior {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "tray" => Some(Self::Tray),
            "exit" => Some(Self::Exit),
            _ => None,
        }
    }

    pub fn as_yaml(self) -> &'static str {
        match self {
            Self::Tray => "tray",
            Self::Exit => "exit",
        }
    }
}

/// Default overall UI zoom (`app.ui_scale`, 100%). Missing/invalid values
/// fall back to this default.
pub const DEFAULT_UI_SCALE: f32 = 1.0;

/// Extra global settings not covered by `workspace_config::GuiSettings`.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtraSettings {
    pub theme_light: Option<String>,
    pub theme_mode: ThemeModePref,
    pub reduce_motion: bool,
    /// `app.show_fps`: show the rendered-frame FPS readout in the status bar.
    pub show_fps: bool,
    /// `app.show_tab_icons`: show profile/shell icons in top session tabs
    /// (default false).
    pub show_tab_icons: bool,
    pub density: UiDensity,
    /// `app.ui_scale` zoom factor (1.0 standard, up to 1.5; default 1.0).
    pub ui_scale: f32,
    /// `app.close_behavior` (default `exit`).
    pub close_behavior: CloseBehavior,
    /// `app.exit_daemon_on_gui_close` (default `true`): gracefully stop the
    /// Core daemon when the GUI exits.
    pub exit_daemon_on_gui_close: bool,
    pub terminal: TerminalUiSettings,
    pub wasm_defaults: WasmDefaults,
}

impl Default for ExtraSettings {
    fn default() -> Self {
        Self {
            theme_light: None,
            theme_mode: ThemeModePref::Auto,
            reduce_motion: false,
            show_fps: false,
            show_tab_icons: false,
            density: UiDensity::Compact,
            ui_scale: DEFAULT_UI_SCALE,
            close_behavior: CloseBehavior::Exit,
            exit_daemon_on_gui_close: true,
            terminal: TerminalUiSettings::default(),
            wasm_defaults: WasmDefaults::default(),
        }
    }
}


/// Parse the additive app/terminal fields from a `global.yaml` document.
pub fn parse_extra_settings(yaml: &str) -> ExtraSettings {
    let Ok(value) = serde_yaml::from_str::<Value>(yaml) else {
        return ExtraSettings::default();
    };
    parse_extra_settings_from_value(&value, yaml)
}

/// Parse `ExtraSettings` from an already-parsed `global.yaml` document.
/// `yaml` is still needed by the wasm defaults sub-parser.
pub fn parse_extra_settings_from_value(value: &Value, yaml: &str) -> ExtraSettings {
    let mut extra = ExtraSettings::default();
    if let Some(app) = value.get("app") {
        extra.theme_light = app
            .get("theme_light")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        extra.theme_mode = app
            .get("theme_mode")
            .and_then(Value::as_str)
            .and_then(ThemeModePref::parse)
            .unwrap_or_default();
        extra.reduce_motion = app
            .get("reduce_motion")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        extra.show_fps = app
            .get("show_fps")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        extra.show_tab_icons = app
            .get("show_tab_icons")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        extra.density = app
            .get("density")
            .and_then(Value::as_str)
            .and_then(UiDensity::parse)
            .unwrap_or_default();
        extra.ui_scale = app
            .get("ui_scale")
            .and_then(Value::as_f64)
            .filter(|scale| (1.0..=1.5).contains(scale))
            .map(|scale| scale as f32)
            .unwrap_or(DEFAULT_UI_SCALE);
        extra.close_behavior = app
            .get("close_behavior")
            .and_then(Value::as_str)
            .and_then(CloseBehavior::parse)
            .unwrap_or_default();
        extra.exit_daemon_on_gui_close = app
            .get("exit_daemon_on_gui_close")
            .and_then(Value::as_bool)
            .unwrap_or(true);
    }
    if let Some(terminal) = value.get("terminal") {
        extra.terminal.copy_on_select = terminal
            .get("copy_on_select")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        extra.terminal.right_click = terminal
            .get("right_click")
            .and_then(Value::as_str)
            .and_then(RightClickMode::parse)
            .unwrap_or_default();
        extra.terminal.paste_on_middle_click = terminal
            .get("paste_on_middle_click")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        extra.terminal.warn_on_multiline_paste = terminal
            .get("warn_on_multiline_paste")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        extra.terminal.trim_whitespace_on_paste = terminal
            .get("trim_whitespace_on_paste")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        extra.terminal.bracketed_paste = terminal
            .get("bracketed_paste")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        extra.terminal.scroll_on_input = terminal
            .get("scroll_on_input")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        extra.terminal.scroll_on_output = terminal
            .get("scroll_on_output")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        extra.terminal.cursor_shape = terminal
            .get("cursor_shape")
            .and_then(Value::as_str)
            .and_then(CursorShapePref::parse)
            .unwrap_or_default();
        extra.terminal.cursor_blink = terminal
            .get("cursor_blink")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        extra.terminal.scrollback_lines =
            super::terminal::parse_scrollback_lines_yaml(terminal.get("scrollback_lines"));
    }
    extra.wasm_defaults = parse_wasm_defaults(yaml);
    extra
}

pub fn patch_app_locale(yaml: &str, locale: Option<&str>) -> String {
    patch_yaml_path(
        yaml,
        &["app", "locale"],
        match locale.map(str::trim).filter(|s| !s.is_empty()) {
            Some(value) => PatchValue::Str(value.to_string()),
            None => PatchValue::Null,
        },
    )
}

pub fn patch_app_theme(yaml: &str, theme: &str) -> String {
    patch_yaml_path(yaml, &["app", "theme"], PatchValue::Str(theme.to_string()))
}

pub fn patch_app_theme_light(yaml: &str, theme: &str) -> String {
    patch_yaml_path(
        yaml,
        &["app", "theme_light"],
        PatchValue::Str(theme.to_string()),
    )
}

pub fn patch_app_theme_mode(yaml: &str, mode: ThemeModePref) -> String {
    patch_yaml_path(
        yaml,
        &["app", "theme_mode"],
        PatchValue::Str(mode.as_yaml().to_string()),
    )
}

pub fn patch_app_reduce_motion(yaml: &str, reduce: bool) -> String {
    patch_yaml_path(yaml, &["app", "reduce_motion"], PatchValue::Bool(reduce))
}

pub fn patch_app_show_fps(yaml: &str, show: bool) -> String {
    patch_yaml_path(yaml, &["app", "show_fps"], PatchValue::Bool(show))
}

pub fn patch_app_show_tab_icons(yaml: &str, show: bool) -> String {
    patch_yaml_path(yaml, &["app", "show_tab_icons"], PatchValue::Bool(show))
}

pub fn patch_app_density(yaml: &str, density: UiDensity) -> String {
    patch_yaml_path(
        yaml,
        &["app", "density"],
        PatchValue::Str(density.as_yaml().to_string()),
    )
}

pub fn patch_app_ui_scale(yaml: &str, scale: f32) -> String {
    patch_yaml_path(yaml, &["app", "ui_scale"], PatchValue::Float(scale))
}

pub fn patch_app_close_behavior(yaml: &str, behavior: CloseBehavior) -> String {
    patch_yaml_path(
        yaml,
        &["app", "close_behavior"],
        PatchValue::Str(behavior.as_yaml().to_string()),
    )
}

pub fn patch_app_exit_daemon_on_gui_close(yaml: &str, enabled: bool) -> String {
    patch_yaml_path(
        yaml,
        &["app", "exit_daemon_on_gui_close"],
        PatchValue::Bool(enabled),
    )
}

pub fn patch_font_mono(yaml: &str, family: &str) -> String {
    patch_yaml_path(
        yaml,
        &["app", "font", "mono"],
        PatchValue::Str(family.trim().to_string()),
    )
}

pub fn patch_font_mono_size(yaml: &str, size: f32) -> String {
    patch_yaml_path(
        yaml,
        &["app", "font", "mono_size"],
        PatchValue::Float(size),
    )
}

pub fn patch_font_ligatures(yaml: &str, enabled: bool) -> String {
    patch_yaml_path(
        yaml,
        &["app", "font", "ligatures"],
        PatchValue::Bool(enabled),
    )
}

pub fn patch_font_weight(yaml: &str, weight: u32) -> String {
    patch_yaml_path(
        yaml,
        &["app", "font", "font_weight"],
        PatchValue::Int(i64::from(weight)),
    )
}

pub fn patch_font_weight_bold(yaml: &str, weight: u32) -> String {
    patch_yaml_path(
        yaml,
        &["app", "font", "font_weight_bold"],
        PatchValue::Int(i64::from(weight)),
    )
}

pub fn patch_font_line_height(yaml: &str, line_height: f32) -> String {
    patch_yaml_path(
        yaml,
        &["app", "font", "line_height"],
        PatchValue::Float(line_height),
    )
}

pub fn patch_font_ui(yaml: &str, family: &str) -> String {
    let trimmed = family.trim();
    patch_yaml_path(
        yaml,
        &["app", "font", "ui"],
        if trimmed.is_empty() {
            PatchValue::Null
        } else {
            PatchValue::Str(trimmed.to_string())
        },
    )
}

pub fn patch_font_ui_size(yaml: &str, size: f32) -> String {
    patch_yaml_path(yaml, &["app", "font", "ui_size"], PatchValue::Float(size))
}

pub fn patch_workspace_restore_layout(yaml: &str, restore: bool) -> String {
    patch_yaml_path(
        yaml,
        &["workspace", "restore_layout"],
        PatchValue::Bool(restore),
    )
}
