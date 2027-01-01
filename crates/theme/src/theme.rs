//! Theme profile parsing, inheritance and resolution.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{AnsiColor, Color, IconKey, MetricsKey, TokenKey};

/// Built-in Graphite Dark theme, exact values from `docs/07-theme-design.md` §3.
pub const GRAPHITE_DARK_YAML: &str = r##"
schema_version: 1
id: graphite-dark
kind: theme
name: Graphite Dark
mode: dark

tokens:
  # Soft neutral graphite chrome (docs/07 §3).
  bg.canvas: "#16181C"
  bg.surface: "#1B1E23"
  bg.elevated: "#22262D"
  bg.card: "#22262D"
  bg.terminal: "#131518"
  bg.selection: "#2B4A73"
  bg.hover: "#2A2E35"
  bg.active: "#2F343D"

  text.primary: "#E1E4E8"
  text.secondary: "#AAB1BC"
  text.muted: "#7B838F"
  text.inverse: "#FFFFFF"
  text.link: "#6EA8F7"

  border.subtle: "#262A31"
  border.default: "#353B45"
  border.strong: "#4A5361"
  focus.ring: "#5B8FE6"

  accent.primary: "#5B8FE6"
  accent.secondary: "#B48BC4"
  status.success: "#5FA97A"
  status.warning: "#D0A157"
  status.danger: "#E06C75"
  status.info: "#6EA8F7"
  tab.selected_indicator: "#528F70"

  syntax.key: "#6EA8F7"
  syntax.string: "#8FBF8A"
  syntax.number: "#D2A374"
  syntax.comment: "#7B838F"
  syntax.punctuation: "#C4C9D1"
  syntax.invalid: "#E06C75"
  syntax.secret: "#D2A374"

ansi:
  black: "#15161E"
  red: "#F7768E"
  green: "#9ECE6A"
  yellow: "#E0AF68"
  blue: "#7AA2F7"
  magenta: "#BB9AF7"
  cyan: "#7DCFFF"
  white: "#A9B1D6"
  bright_black: "#414868"
  bright_red: "#FF9E64"
  bright_green: "#B9F27C"
  bright_yellow: "#FFDA8A"
  bright_blue: "#8AB4F8"
  bright_magenta: "#C7A9FF"
  bright_cyan: "#9ABDFF"
  bright_white: "#C0CAF5"

metrics:
  icon.size.nav: 24
  icon.size.inline: 16
  icon.size.nav_item: 20
  space.xxs: 2
  space.xs: 4
  space.sm: 8
  space.md: 16
  space.lg: 24
  space.xl: 32
  radius.sm: 6
  radius.md: 8
  radius.lg: 12
  radius.full: 999
  border.width: 1
  scrollbar.width: 10
  content.max_width: 680
  nav.width: 200
  nav.item_height: 42
  nav.padding_x: 12
  nav.gap: 4
  row.min_height: 54
  row.padding_y: 16
  card.padding_x: 20
  card.padding_y: 8
  card.gap: 20
  control.height: 36
  control.width: 320
  control.width_wide: 400
  control.width_numeric: 160
  select.width: 200
  input.padding_x: 12
  input.padding_y: 8
  input.gap: 8
  textarea.min_height: 120
  button.padding_x: 12
  icon_button.size: 36
  icon_button.size_small: 32
  icon_button.size_large: 42
  toggle.width: 44
  toggle.height: 26
  toggle.knob: 20
  toggle.inset: 3
  checkbox.size: 24
  checkbox.gap: 8
  checkbox.row_height: 32
  dropdown.row_height: 36
  dropdown.row_height_description: 44
  dropdown.row_padding_x: 8
  dropdown.row_padding_y: 4
  dropdown.padding: 4
  dropdown.offset_y: 4
  dropdown.max_height: 240
  tab.height: 40
  tab.font_size: 14
  tab.gap: 20
  tab.padding_x: 4
  tab.underline_height: 2
  tab.dot: 6
  badge.height: 20
  badge.padding_x: 6
  badge.font_size: 12
  key_badge.height: 26
  key_badge.padding_x: 8
  key_badge.gap: 4
  key_badge.font_size: 12
  chip.height: 28
  chip.padding_x: 10
  chip.gap: 6
  chip.font_size: 13
  list.row_height: 44
  list.group_height: 44
  list.row_padding_x: 12
  list.card_padding: 10
  list.action_size: 32
  list.action_gap: 4
  dialog.width_small: 420
  dialog.width_medium: 640
  dialog.width_large: 800
  dialog.max_height: 720
  dialog.padding_x: 24
  dialog.padding_y: 20
  dialog.header_height: 56
  dialog.footer_height: 64
  dialog.gap: 16
  dialog.title_size: 18
  overlay.width: 520
  overlay.dim_alpha: 0.48
  tooltip.padding_x: 8
  tooltip.padding_y: 4
  tooltip.font_size: 13
  preview.height: 180
  sftp.sidebar_width: 320
  sftp.sidebar_min_width: 240
  sftp.sidebar_max_width: 560
  preview.padding: 16
  link_card.height: 56
  link_card.padding_x: 12
  link_card.gap: 12
  empty_state.max_width: 520
  empty_state.padding_x: 24
  empty_state.padding_y: 32
  empty_state.gap: 10
  text.body: 14
  text.desc: 13
  text.title: 24
  text.section: 16
  text.heading: 18
  text.small: 12
  line_height.body: 20
  line_height.desc: 18
  line_height.title: 32
  line_height.section: 22
  line_height.heading: 24
  line_height.small: 16
  top_bar.height: 38
  top_bar.action_width: 38
  top_bar.pill_height: 32
  top_bar.pill_picker_width: 128
  top_bar.pill_settings_width: 96
  window_control.width: 46
  status_bar.height: 26
  menu.width: 236
  menu.row_height: 36
  menu.padding: 4
  toast.height: 36
  toast.max_width: 320
  progress.height: 6
"##;

/// Built-in Paper Light theme, exact values from `docs/07-theme-design.md` §4.
pub const PAPER_LIGHT_YAML: &str = r##"
schema_version: 1
id: paper-light
kind: theme
name: Paper Light
mode: light

tokens:
  bg.canvas: "#F4F3EF"
  bg.surface: "#FBFAF7"
  bg.elevated: "#FFFFFF"
  bg.card: "#FFFFFF"
  bg.terminal: "#FCFBF8"
  bg.selection: "#D6E4FF"
  bg.hover: "#F0EFEA"
  bg.active: "#E6ECF7"

  text.primary: "#20242A"
  text.secondary: "#59616D"
  text.muted: "#89919C"
  text.inverse: "#FFFFFF"
  text.link: "#2F66C7"

  border.subtle: "#E4E2DC"
  border.default: "#C9C7C0"
  border.strong: "#9C9A93"
  focus.ring: "#2F66C7"

  accent.primary: "#2F66C7"
  accent.secondary: "#7651B5"
  status.success: "#2F7D4F"
  status.warning: "#9A6700"
  status.danger: "#C0344C"
  status.info: "#0969A8"
  tab.selected_indicator: "#2F7D4F"

  syntax.key: "#2F66C7"
  syntax.string: "#2F7D4F"
  syntax.number: "#A15C18"
  syntax.comment: "#8A8F98"
  syntax.punctuation: "#59616D"
  syntax.invalid: "#C0344C"
  syntax.secret: "#9A6700"

ansi:
  black: "#20242A"
  red: "#C0344C"
  green: "#2F7D4F"
  yellow: "#9A6700"
  blue: "#2F66C7"
  magenta: "#7651B5"
  cyan: "#0969A8"
  white: "#59616D"
  bright_black: "#89919C"
  bright_red: "#E05A6F"
  bright_green: "#3A9A63"
  bright_yellow: "#C58A1B"
  bright_blue: "#4D82DC"
  bright_magenta: "#946FCB"
  bright_cyan: "#2A8AB8"
  bright_white: "#F4F3EF"

metrics:
  icon.size.nav: 24
  icon.size.inline: 16
  icon.size.nav_item: 20
  space.xxs: 2
  space.xs: 4
  space.sm: 8
  space.md: 16
  space.lg: 24
  space.xl: 32
  radius.sm: 6
  radius.md: 8
  radius.lg: 12
  radius.full: 999
  border.width: 1
  scrollbar.width: 10
  content.max_width: 680
  nav.width: 200
  nav.item_height: 42
  nav.padding_x: 12
  nav.gap: 4
  row.min_height: 54
  row.padding_y: 16
  card.padding_x: 20
  card.padding_y: 8
  card.gap: 20
  control.height: 36
  control.width: 320
  control.width_wide: 400
  control.width_numeric: 160
  select.width: 200
  input.padding_x: 12
  input.padding_y: 8
  input.gap: 8
  textarea.min_height: 120
  button.padding_x: 12
  icon_button.size: 36
  icon_button.size_small: 32
  icon_button.size_large: 42
  toggle.width: 44
  toggle.height: 26
  toggle.knob: 20
  toggle.inset: 3
  checkbox.size: 24
  checkbox.gap: 8
  checkbox.row_height: 32
  dropdown.row_height: 36
  dropdown.row_height_description: 44
  dropdown.row_padding_x: 8
  dropdown.row_padding_y: 4
  dropdown.padding: 4
  dropdown.offset_y: 4
  dropdown.max_height: 240
  tab.height: 40
  tab.font_size: 14
  tab.gap: 20
  tab.padding_x: 4
  tab.underline_height: 2
  tab.dot: 6
  badge.height: 20
  badge.padding_x: 6
  badge.font_size: 12
  key_badge.height: 26
  key_badge.padding_x: 8
  key_badge.gap: 4
  key_badge.font_size: 12
  chip.height: 28
  chip.padding_x: 10
  chip.gap: 6
  chip.font_size: 13
  list.row_height: 44
  list.group_height: 44
  list.row_padding_x: 12
  list.card_padding: 10
  list.action_size: 32
  list.action_gap: 4
  dialog.width_small: 420
  dialog.width_medium: 640
  dialog.width_large: 800
  dialog.max_height: 720
  dialog.padding_x: 24
  dialog.padding_y: 20
  dialog.header_height: 56
  dialog.footer_height: 64
  dialog.gap: 16
  dialog.title_size: 18
  overlay.width: 520
  overlay.dim_alpha: 0.48
  tooltip.padding_x: 8
  tooltip.padding_y: 4
  tooltip.font_size: 13
  preview.height: 180
  sftp.sidebar_width: 320
  sftp.sidebar_min_width: 240
  sftp.sidebar_max_width: 560
  preview.padding: 16
  link_card.height: 56
  link_card.padding_x: 12
  link_card.gap: 12
  empty_state.max_width: 520
  empty_state.padding_x: 24
  empty_state.padding_y: 32
  empty_state.gap: 10
  text.body: 14
  text.desc: 13
  text.title: 24
  text.section: 16
  text.heading: 18
  text.small: 12
  line_height.body: 20
  line_height.desc: 18
  line_height.title: 32
  line_height.section: 22
  line_height.heading: 24
  line_height.small: 16
  top_bar.height: 38
  top_bar.action_width: 38
  top_bar.pill_height: 32
  top_bar.pill_picker_width: 128
  top_bar.pill_settings_width: 96
  window_control.width: 46
  status_bar.height: 26
  menu.width: 236
  menu.row_height: 36
  menu.padding: 4
  toast.height: 36
  toast.max_width: 320
  progress.height: 6
"##;

/// Maximum inheritance chain length (cycle protection).
pub const MAX_INHERITANCE_DEPTH: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Dark,
    Light,
}

#[derive(Debug, Error)]
pub enum ThemeError {
    #[error("invalid theme YAML: {0}")]
    InvalidYaml(#[from] serde_yaml::Error),
    #[error("invalid color `{0}` (expected #RRGGBB or #RRGGBBAA)")]
    InvalidColor(String),
    #[error("expected kind: theme, got `{0}`")]
    InvalidKind(String),
    #[error("unsupported schema_version: {0}")]
    UnsupportedSchemaVersion(u32),
    #[error("theme id must not be empty")]
    EmptyId,
    #[error("unknown token `{0}`")]
    UnknownToken(String),
    #[error("unknown ANSI color `{0}`")]
    UnknownAnsiColor(String),
    #[error("unknown icon palette key `{0}`")]
    UnknownIconKey(String),
    #[error("unknown metric `{0}`")]
    UnknownMetric(String),
    #[error("invalid metric `{key}` value `{value}` (expected a positive finite number)")]
    InvalidMetricValue { key: String, value: String },
    #[error("metric `{key}` value {value} is below minimum {min}")]
    MetricBelowMinimum { key: String, value: f32, min: f32 },
    #[error("metric `{key}` value {value} is above maximum {max}")]
    MetricAboveMaximum { key: String, value: f32, max: f32 },
    #[error("missing required token `{0}`")]
    MissingToken(TokenKey),
    #[error("missing required ANSI color `{0}`")]
    MissingAnsiColor(AnsiColor),
    #[error("missing required metric `{0}`")]
    MissingMetric(MetricsKey),
    #[error("parent theme `{0}` not found")]
    MissingParent(String),
    #[error("theme inheritance cycle detected at `{0}`")]
    InheritanceCycle(String),
    #[error("theme inheritance depth exceeds {0}")]
    InheritanceTooDeep(usize),
}

/// A parsed `kind: theme` Profile. A child theme may override a subset of tokens/ANSI colors.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThemeDef {
    pub schema_version: u32,
    pub kind: String,
    pub id: String,
    pub name: String,
    pub mode: ThemeMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extends: Option<String>,
    #[serde(default)]
    pub tokens: BTreeMap<TokenKey, Color>,
    #[serde(default)]
    pub ansi: BTreeMap<AnsiColor, Color>,
    /// Optional icon palette (shell badge / glyph colors); missing keys fall
    /// back to the GUI built-in palette.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub icons: BTreeMap<IconKey, Color>,
    /// Optional numeric size/typography tokens (`metrics:`); missing keys fall
    /// back to [`MetricsKey::default_value`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metrics: BTreeMap<MetricsKey, f32>,
}

impl ThemeDef {
    pub fn from_yaml(yaml: &str) -> Result<Self, ThemeError> {
        // Validate unknown keys explicitly to give an actionable error message,
        // since serde_yaml's enum variant error can be opaque for map keys.
        let value: serde_yaml::Value = serde_yaml::from_str(yaml)?;
        if let Some(tokens) = value.get("tokens").and_then(|v| v.as_mapping()) {
            for (key, val) in tokens {
                if let Some(name) = key.as_str() {
                    if TokenKey::from_name(name).is_none() {
                        return Err(ThemeError::UnknownToken(name.to_owned()));
                    }
                }
                if let Some(color) = val.as_str() {
                    color.parse::<Color>()?;
                }
            }
        }
        if let Some(ansi) = value.get("ansi").and_then(|v| v.as_mapping()) {
            for (key, val) in ansi {
                if let Some(name) = key.as_str() {
                    if !AnsiColor::ALL.iter().any(|c| c.as_str() == name) {
                        return Err(ThemeError::UnknownAnsiColor(name.to_owned()));
                    }
                }
                if let Some(color) = val.as_str() {
                    color.parse::<Color>()?;
                }
            }
        }

        if let Some(icons) = value.get("icons").and_then(|v| v.as_mapping()) {
            for (key, val) in icons {
                if let Some(name) = key.as_str() {
                    if IconKey::from_name(name).is_none() {
                        return Err(ThemeError::UnknownIconKey(name.to_owned()));
                    }
                }
                if let Some(color) = val.as_str() {
                    color.parse::<Color>()?;
                }
            }
        }

        if let Some(metrics_val) = value.get("metrics") {
            if !metrics_val.is_null() {
                let metrics = metrics_val.as_mapping().ok_or_else(|| {
                    ThemeError::InvalidMetricValue {
                        key: "*".to_owned(),
                        value: format!("{metrics_val:?}"),
                    }
                })?;
                for (key, val) in metrics {
                    let Some(name) = key.as_str() else {
                        return Err(ThemeError::UnknownMetric(format!("{key:?}")));
                    };
                    let Some(metric_key) = MetricsKey::from_name(name) else {
                        return Err(ThemeError::UnknownMetric(name.to_owned()));
                    };
                    let Some(raw) = val.as_f64() else {
                        return Err(ThemeError::InvalidMetricValue {
                            key: name.to_owned(),
                            value: format!("{val:?}"),
                        });
                    };
                    let value = raw as f32;
                    if !value.is_finite() || value <= 0.0 {
                        return Err(ThemeError::InvalidMetricValue {
                            key: name.to_owned(),
                            value: format!("{val:?}"),
                        });
                    }
                    metric_key.validate_value(value)?;
                }
            }
        }

        let def: Self = serde_yaml::from_value(value)?;
        if def.kind != "theme" {
            return Err(ThemeError::InvalidKind(def.kind));
        }
        if def.schema_version != 1 {
            return Err(ThemeError::UnsupportedSchemaVersion(def.schema_version));
        }
        if def.id.trim().is_empty() {
            return Err(ThemeError::EmptyId);
        }
        Ok(def)
    }
}

/// Resolved 16-color ANSI palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnsiPalette {
    pub black: Color,
    pub red: Color,
    pub green: Color,
    pub yellow: Color,
    pub blue: Color,
    pub magenta: Color,
    pub cyan: Color,
    pub white: Color,
    pub bright_black: Color,
    pub bright_red: Color,
    pub bright_green: Color,
    pub bright_yellow: Color,
    pub bright_blue: Color,
    pub bright_magenta: Color,
    pub bright_cyan: Color,
    pub bright_white: Color,
}

impl AnsiPalette {
    pub fn get(&self, index: u8) -> Option<Color> {
        let key = AnsiColor::from_index(index)?;
        Some(match key {
            AnsiColor::Black => self.black,
            AnsiColor::Red => self.red,
            AnsiColor::Green => self.green,
            AnsiColor::Yellow => self.yellow,
            AnsiColor::Blue => self.blue,
            AnsiColor::Magenta => self.magenta,
            AnsiColor::Cyan => self.cyan,
            AnsiColor::White => self.white,
            AnsiColor::BrightBlack => self.bright_black,
            AnsiColor::BrightRed => self.bright_red,
            AnsiColor::BrightGreen => self.bright_green,
            AnsiColor::BrightYellow => self.bright_yellow,
            AnsiColor::BrightBlue => self.bright_blue,
            AnsiColor::BrightMagenta => self.bright_magenta,
            AnsiColor::BrightCyan => self.bright_cyan,
            AnsiColor::BrightWhite => self.bright_white,
        })
    }

    fn from_map(map: &BTreeMap<AnsiColor, Color>) -> Result<Self, ThemeError> {
        let mut result = Self {
            black: Color::rgb(0, 0, 0),
            red: Color::rgb(0, 0, 0),
            green: Color::rgb(0, 0, 0),
            yellow: Color::rgb(0, 0, 0),
            blue: Color::rgb(0, 0, 0),
            magenta: Color::rgb(0, 0, 0),
            cyan: Color::rgb(0, 0, 0),
            white: Color::rgb(0, 0, 0),
            bright_black: Color::rgb(0, 0, 0),
            bright_red: Color::rgb(0, 0, 0),
            bright_green: Color::rgb(0, 0, 0),
            bright_yellow: Color::rgb(0, 0, 0),
            bright_blue: Color::rgb(0, 0, 0),
            bright_magenta: Color::rgb(0, 0, 0),
            bright_cyan: Color::rgb(0, 0, 0),
            bright_white: Color::rgb(0, 0, 0),
        };
        for key in AnsiColor::ALL {
            let color = *map.get(&key).ok_or(ThemeError::MissingAnsiColor(key))?;
            result.set(key, color);
        }
        Ok(result)
    }

    fn set(&mut self, key: AnsiColor, color: Color) {
        match key {
            AnsiColor::Black => self.black = color,
            AnsiColor::Red => self.red = color,
            AnsiColor::Green => self.green = color,
            AnsiColor::Yellow => self.yellow = color,
            AnsiColor::Blue => self.blue = color,
            AnsiColor::Magenta => self.magenta = color,
            AnsiColor::Cyan => self.cyan = color,
            AnsiColor::White => self.white = color,
            AnsiColor::BrightBlack => self.bright_black = color,
            AnsiColor::BrightRed => self.bright_red = color,
            AnsiColor::BrightGreen => self.bright_green = color,
            AnsiColor::BrightYellow => self.bright_yellow = color,
            AnsiColor::BrightBlue => self.bright_blue = color,
            AnsiColor::BrightMagenta => self.bright_magenta = color,
            AnsiColor::BrightCyan => self.bright_cyan = color,
            AnsiColor::BrightWhite => self.bright_white = color,
        }
    }
}

/// A fully resolved theme with all required tokens and ANSI colors present.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedTheme {
    pub id: String,
    pub name: String,
    pub mode: ThemeMode,
    pub tokens: BTreeMap<TokenKey, Color>,
    pub ansi: AnsiPalette,
    /// Icon palette resolved through the `extends` chain (may be empty; missing
    /// keys fall back to `IconKey::default_color()`).
    pub icons: BTreeMap<IconKey, Color>,
    /// Resolved numeric metrics (every key present after resolution).
    pub metrics: BTreeMap<MetricsKey, f32>,
}

impl ResolvedTheme {
    pub fn token(&self, key: TokenKey) -> Color {
        self.tokens[&key]
    }

    /// Resolved numeric metric value. Resolution fills every key and the
    /// current serialized format always carries the full map.
    pub fn metric(&self, key: MetricsKey) -> f32 {
        self.metrics[&key]
    }

    /// Ensures every required token, ANSI color and metric value is present
    /// and valid (icons ≥ 24, alpha within range, all values positive).
    pub fn validate_required(&self) -> Result<(), ThemeError> {
        for key in TokenKey::ALL {
            if !self.tokens.contains_key(&key) {
                return Err(ThemeError::MissingToken(key));
            }
        }
        for key in AnsiColor::ALL {
            if self.ansi.get(key.index()).is_none() {
                return Err(ThemeError::MissingAnsiColor(key));
            }
        }
        for key in MetricsKey::ALL {
            let value = *self.metrics.get(&key).ok_or(ThemeError::MissingMetric(key))?;
            key.validate_value(value)?;
        }
        Ok(())
    }
}

/// Registry of theme definitions, with built-in themes available by default.
#[derive(Debug, Clone)]
pub struct ThemeRegistry {
    themes: BTreeMap<String, ThemeDef>,
}

impl Default for ThemeRegistry {
    fn default() -> Self {
        Self::with_builtins()
    }
}

impl ThemeRegistry {
    pub fn with_builtins() -> Self {
        let mut registry = Self { themes: BTreeMap::new() };
        registry
            .register(ThemeDef::from_yaml(GRAPHITE_DARK_YAML).expect("built-in graphite-dark"))
            .expect("register graphite-dark");
        registry
            .register(ThemeDef::from_yaml(PAPER_LIGHT_YAML).expect("built-in paper-light"))
            .expect("register paper-light");
        registry
    }

    pub fn register(&mut self, def: ThemeDef) -> Result<(), ThemeError> {
        for key in def.tokens.keys() {
            if TokenKey::from_name(key.as_str()).is_none() {
                return Err(ThemeError::UnknownToken(key.as_str().into()));
            }
        }
        self.themes.insert(def.id.clone(), def);
        Ok(())
    }

    pub fn register_yaml(&mut self, yaml: &str) -> Result<String, ThemeError> {
        let def = ThemeDef::from_yaml(yaml)?;
        let id = def.id.clone();
        self.register(def)?;
        Ok(id)
    }

    pub fn get(&self, id: &str) -> Option<&ThemeDef> {
        self.themes.get(id)
    }

    pub fn ids(&self) -> Vec<&str> {
        self.themes.keys().map(String::as_str).collect()
    }

    /// Resolve `id` by walking its `extends` chain from root to leaf and deep-merging
    /// `tokens` and `ansi`, then validate all required entries.
    pub fn resolve(&self, id: &str) -> Result<ResolvedTheme, ThemeError> {
        let mut chain: Vec<&ThemeDef> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        let mut current = id;

        loop {
            if !seen.insert(current) {
                return Err(ThemeError::InheritanceCycle(current.to_owned()));
            }
            if chain.len() > MAX_INHERITANCE_DEPTH {
                return Err(ThemeError::InheritanceTooDeep(MAX_INHERITANCE_DEPTH));
            }
            let def = self.themes.get(current).ok_or_else(|| ThemeError::MissingParent(current.to_owned()))?;
            chain.push(def);
            match def.extends.as_deref() {
                Some(parent) => current = parent,
                None => break,
            }
        }

        let mut tokens = BTreeMap::new();
        let mut ansi = BTreeMap::new();
        let mut icons = BTreeMap::new();
        let mut metrics: BTreeMap<MetricsKey, f32> =
            MetricsKey::ALL.iter().map(|k| (*k, k.default_value())).collect();
        for def in chain.iter().rev() {
            tokens.extend(def.tokens.iter().map(|(k, v)| (*k, *v)));
            ansi.extend(def.ansi.iter().map(|(k, v)| (*k, *v)));
            icons.extend(def.icons.iter().map(|(k, v)| (*k, *v)));
            metrics.extend(def.metrics.iter().map(|(k, v)| (*k, *v)));
        }

        for key in TokenKey::ALL {
            if !tokens.contains_key(&key) {
                return Err(ThemeError::MissingToken(key));
            }
        }

        let leaf = chain.last().expect("chain is non-empty");
        let resolved = ResolvedTheme {
            id: leaf.id.clone(),
            name: leaf.name.clone(),
            mode: leaf.mode,
            tokens,
            ansi: AnsiPalette::from_map(&ansi)?,
            icons,
            metrics,
        };
        resolved.validate_required()?;
        Ok(resolved)
    }
}

#[cfg(test)]
mod tests;
