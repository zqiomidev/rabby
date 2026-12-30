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
  # Tabby-style neutral dark chrome (docs/07 §3).
  bg.canvas: "#0D0D0D"
  bg.surface: "#121212"
  bg.elevated: "#1F1F1F"
  bg.card: "#1F1F1F"
  bg.terminal: "#171717"
  bg.selection: "#0954A0"
  bg.hover: "#242424"
  bg.active: "#2D2D2D"

  text.primary: "#D6D6D6"
  text.secondary: "#A0A0A0"
  text.muted: "#6E6E6E"
  text.inverse: "#FFFFFF"
  text.link: "#3794FF"

  border.subtle: "#1E1E1E"
  border.default: "#2E2E2E"
  border.strong: "#454545"
  focus.ring: "#3794FF"

  accent.primary: "#3794FF"
  accent.secondary: "#C586C0"
  status.success: "#3FB950"
  status.warning: "#D29922"
  status.danger: "#F85149"
  status.info: "#3794FF"

  syntax.key: "#3794FF"
  syntax.string: "#98C379"
  syntax.number: "#D19A66"
  syntax.comment: "#6A737D"
  syntax.punctuation: "#D6D6D6"
  syntax.invalid: "#F85149"
  syntax.secret: "#D19A66"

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
mod tests {
    use super::*;

    #[test]
    fn builtin_themes_resolve_and_match_docs() {
        let registry = ThemeRegistry::with_builtins();
        assert_eq!(registry.ids(), vec!["graphite-dark", "paper-light"]);

        let dark = registry.resolve("graphite-dark").unwrap();
        assert_eq!(dark.mode, ThemeMode::Dark);
        assert_eq!(dark.token(TokenKey::BgCanvas), "#0D0D0D".parse().unwrap());
        assert_eq!(dark.token(TokenKey::BgCard), "#1F1F1F".parse().unwrap());
        assert_eq!(dark.token(TokenKey::BgCard), dark.token(TokenKey::BgElevated));
        assert_eq!(dark.token(TokenKey::BgTerminal), "#171717".parse().unwrap());
        assert_eq!(dark.token(TokenKey::FocusRing), "#3794FF".parse().unwrap());
        assert_eq!(dark.token(TokenKey::SyntaxSecret), "#D19A66".parse().unwrap());
        assert_eq!(dark.ansi.black, "#15161E".parse().unwrap());
        assert_eq!(dark.ansi.bright_white, "#C0CAF5".parse().unwrap());
        assert_eq!(dark.ansi.get(0), Some(dark.ansi.black));
        assert_eq!(dark.ansi.get(15), Some(dark.ansi.bright_white));
        assert_eq!(dark.ansi.get(16), None);

        let light = registry.resolve("paper-light").unwrap();
        assert_eq!(light.mode, ThemeMode::Light);
        assert_eq!(light.token(TokenKey::BgCanvas), "#F4F3EF".parse().unwrap());
        assert_eq!(light.token(TokenKey::BgCard), "#FFFFFF".parse().unwrap());
        assert_eq!(light.token(TokenKey::BgCard), light.token(TokenKey::BgElevated));
        assert_eq!(light.token(TokenKey::TextPrimary), "#20242A".parse().unwrap());
        assert_eq!(light.ansi.red, "#C0344C".parse().unwrap());
        assert_eq!(light.ansi.bright_white, "#F4F3EF".parse().unwrap());
    }

    #[test]
    fn builtin_themes_meet_wcag_body_contrast() {
        let registry = ThemeRegistry::with_builtins();
        for id in ["graphite-dark", "paper-light"] {
            let theme = registry.resolve(id).unwrap();
            let fg = theme.token(TokenKey::TextPrimary);
            for bg in [TokenKey::BgCanvas, TokenKey::BgSurface, TokenKey::BgTerminal] {
                let ratio = fg.contrast_ratio(theme.token(bg));
                assert!(ratio >= 4.5, "{id}: text.primary vs {} = {ratio:.2}", bg.as_str());
            }
            let secondary = theme.token(TokenKey::TextSecondary);
            for bg in [TokenKey::BgCanvas, TokenKey::BgSurface, TokenKey::BgTerminal] {
                let ratio = secondary.contrast_ratio(theme.token(bg));
                assert!(ratio >= 4.5, "{id}: text.secondary vs {} = {ratio:.2}", bg.as_str());
            }
            // Active tab surface must be distinct from the canvas and keep
            // primary text/indicator contrast across every built-in theme.
            let active_bg = theme.token(TokenKey::BgActive);
            let canvas = theme.token(TokenKey::BgCanvas);
            assert_ne!(active_bg, canvas, "{id}: bg.active equals bg.canvas");
            let active_text = theme.token(TokenKey::TextPrimary).contrast_ratio(active_bg);
            assert!(
                active_text >= 4.5,
                "{id}: active tab text/background contrast = {active_text:.2}"
            );
            let indicator = theme.token(TokenKey::AccentPrimary).contrast_ratio(active_bg);
            assert!(
                indicator >= 3.0,
                "{id}: active tab indicator contrast = {indicator:.2}"
            );
            // Non-text UI focus indicator needs >= 3:1 against adjacent surfaces.
            let ring = theme.token(TokenKey::FocusRing);
            for bg in [TokenKey::BgCanvas, TokenKey::BgSurface, TokenKey::BgTerminal] {
                let ratio = ring.contrast_ratio(theme.token(bg));
                assert!(ratio >= 3.0, "{id}: focus.ring vs {} = {ratio:.2}", bg.as_str());
            }
        }
    }

    #[test]
    fn unknown_token_is_rejected() {
        let yaml = r##"
schema_version: 1
id: bad
kind: theme
name: Bad
mode: dark
tokens:
  bg.canvass: "#000000"
"##;
        let err = ThemeDef::from_yaml(yaml).unwrap_err();
        assert!(matches!(err, ThemeError::UnknownToken(name) if name == "bg.canvass"));
    }

    #[test]
    fn unknown_ansi_color_is_rejected() {
        let yaml = r##"
schema_version: 1
id: bad
kind: theme
name: Bad
mode: dark
ansi:
  bright_purple: "#123456"
"##;
        let err = ThemeDef::from_yaml(yaml).unwrap_err();
        assert!(matches!(err, ThemeError::UnknownAnsiColor(name) if name == "bright_purple"));
    }

    #[test]
    fn icon_palette_is_optional_and_merges_through_extends() {
        let mut registry = ThemeRegistry::with_builtins();
        // Built-in themes declare no `icons:` section; missing keys fall back to
        // the built-in palette in the GUI.
        assert!(registry.resolve("graphite-dark").unwrap().icons.is_empty());

        let base = r##"
schema_version: 1
id: icon-base
kind: theme
name: Icon Base
mode: dark
extends: graphite-dark
icons:
  shell.git_bash: "#AA1111"
  shell.ssh: "#22AA22"
  icon.foreground: "#FFFFFF"
"##;
        registry.register_yaml(base).unwrap();
        let child = r##"
schema_version: 1
id: icon-child
kind: theme
name: Icon Child
mode: dark
extends: icon-base
icons:
  shell.ssh: "#00AAFF"
  shell.cmd: "#123456"
"##;
        registry.register_yaml(child).unwrap();
        let resolved = registry.resolve("icon-child").unwrap();
        assert_eq!(resolved.icons[&IconKey::ShellGitBash], "#AA1111".parse().unwrap());
        assert_eq!(resolved.icons[&IconKey::ShellSsh], "#00AAFF".parse().unwrap());
        assert_eq!(resolved.icons[&IconKey::ShellCmd], "#123456".parse().unwrap());
        assert_eq!(resolved.icons[&IconKey::IconForeground], "#FFFFFF".parse().unwrap());
        assert_eq!(resolved.icons.len(), 4);
    }

    #[test]
    fn unknown_icon_key_is_rejected() {
        let yaml = r##"
schema_version: 1
id: bad
kind: theme
name: Bad
mode: dark
icons:
  shell.unknown: "#123456"
"##;
        let err = ThemeDef::from_yaml(yaml).unwrap_err();
        assert!(matches!(err, ThemeError::UnknownIconKey(name) if name == "shell.unknown"));
    }

    #[test]
    fn missing_required_tokens_fail_resolution() {
        let mut registry = ThemeRegistry::with_builtins();
        let yaml = r##"
schema_version: 1
id: partial
kind: theme
name: Partial
mode: dark
tokens:
  bg.canvas: "#000000"
"##;
        let id = registry.register_yaml(yaml).unwrap();
        let err = registry.resolve(&id).unwrap_err();
        assert!(matches!(err, ThemeError::MissingToken(TokenKey::BgSurface)), "unexpected: {err:?}");
    }

    #[test]
    fn inheritance_deep_merges_tokens_and_ansi() {
        let mut registry = ThemeRegistry::with_builtins();
        let child = r##"
schema_version: 1
id: graphite-iced
kind: theme
name: Graphite Iced
mode: dark
extends: graphite-dark
tokens:
  accent.primary: "#88CCFF"
ansi:
  blue: "#88CCFF"
"##;
        registry.register_yaml(child).unwrap();
        let resolved = registry.resolve("graphite-iced").unwrap();
        assert_eq!(resolved.token(TokenKey::AccentPrimary), "#88CCFF".parse().unwrap());
        assert_eq!(resolved.token(TokenKey::BgCanvas), "#0D0D0D".parse().unwrap());
        assert_eq!(resolved.ansi.blue, "#88CCFF".parse().unwrap());
        assert_eq!(resolved.ansi.red, "#F7768E".parse().unwrap());
        resolved.validate_required().unwrap();
    }

    #[test]
    fn inheritance_cycle_and_missing_parent_are_detected() {
        let mut registry = ThemeRegistry::with_builtins();
        registry
            .register_yaml(
                r##"
schema_version: 1
id: a
kind: theme
name: A
mode: dark
extends: b
"##,
            )
            .unwrap();
        registry
            .register_yaml(
                r##"
schema_version: 1
id: b
kind: theme
name: B
mode: dark
extends: a
"##,
            )
            .unwrap();
        assert!(matches!(registry.resolve("a"), Err(ThemeError::InheritanceCycle(_))));
        assert!(matches!(registry.resolve("nope"), Err(ThemeError::MissingParent(_))));
    }

    #[test]
    fn builtin_themes_carry_full_default_metrics_matching_docs_12() {
        let registry = ThemeRegistry::with_builtins();
        for id in ["graphite-dark", "paper-light"] {
            let theme = registry.resolve(id).unwrap();
            for key in MetricsKey::ALL {
                assert_eq!(theme.metric(key), key.default_value(), "{id}: {}", key.as_str());
                assert_eq!(theme.metrics.get(&key), Some(&key.default_value()), "{id}: {}", key.as_str());
            }
            assert_eq!(theme.metrics.len(), MetricsKey::ALL.len());
            // The docs/12 §2.1 baseline table.
            assert_eq!(theme.metric(MetricsKey::IconSizeNav), 24.0);
            assert_eq!(theme.metric(MetricsKey::IconSizeInline), 16.0);
            assert_eq!(theme.metric(MetricsKey::IconSizeNavItem), 20.0);
            assert_eq!(theme.metric(MetricsKey::NavItemHeight), 42.0);
            assert_eq!(theme.metric(MetricsKey::ControlHeight), 36.0);
            assert_eq!(theme.metric(MetricsKey::RowMinHeight), 54.0);
            assert_eq!(theme.metric(MetricsKey::ContentMaxWidth), 680.0);
            assert_eq!(theme.metric(MetricsKey::NavWidth), 200.0);
            assert_eq!(theme.metric(MetricsKey::CardPaddingX), 20.0);
            assert_eq!(theme.metric(MetricsKey::CardPaddingY), 8.0);
            assert_eq!(theme.metric(MetricsKey::CardGap), 20.0);
            assert_eq!(theme.metric(MetricsKey::RadiusSm), 6.0);
            assert_eq!(theme.metric(MetricsKey::RadiusMd), 8.0);
            assert_eq!(theme.metric(MetricsKey::RadiusLg), 12.0);
            assert_eq!(theme.metric(MetricsKey::SpaceSm), 8.0);
            assert_eq!(theme.metric(MetricsKey::SpaceMd), 16.0);
            assert_eq!(theme.metric(MetricsKey::SpaceLg), 24.0);
            assert_eq!(theme.metric(MetricsKey::SpaceXl), 32.0);
            assert_eq!(theme.metric(MetricsKey::TextBody), 14.0);
            assert_eq!(theme.metric(MetricsKey::TextDesc), 13.0);
            assert_eq!(theme.metric(MetricsKey::TextTitle), 24.0);
        }
        // Built-in YAML must spell out every default metric (not rely on fallback).
        for yaml in [GRAPHITE_DARK_YAML, PAPER_LIGHT_YAML] {
            let def = ThemeDef::from_yaml(yaml).unwrap();
            assert_eq!(def.metrics.len(), MetricsKey::ALL.len());
            for key in MetricsKey::ALL {
                assert_eq!(def.metrics.get(&key), Some(&key.default_value()), "{}", key.as_str());
            }
        }
    }

    #[test]
    fn metrics_parse_merge_and_fall_back_to_defaults() {
        let mut registry = ThemeRegistry::with_builtins();
        // A theme Profile without `metrics:` inherits the full default set.
        let plain = r##"
schema_version: 1
id: plain-theme
kind: theme
name: Plain
mode: dark
extends: graphite-dark
tokens:
  accent.primary: "#112233"
"##;
        registry.register_yaml(plain).unwrap();
        let resolved_plain = registry.resolve("plain-theme").unwrap();
        assert_eq!(resolved_plain.metric(MetricsKey::ControlHeight), 36.0);
        assert_eq!(resolved_plain.metric(MetricsKey::RadiusLg), 12.0);
        assert_eq!(resolved_plain.metric(MetricsKey::IconSizeNav), 24.0);
        assert_eq!(resolved_plain.metric(MetricsKey::IconSizeInline), 16.0);
        assert_eq!(resolved_plain.metric(MetricsKey::IconSizeNavItem), 20.0);

        let parent = r##"
schema_version: 1
id: metric-parent
kind: theme
name: Metric Parent
mode: dark
extends: graphite-dark
metrics:
  control.height: 40
  radius.lg: 14
  space.md: 18
"##;
        registry.register_yaml(parent).unwrap();
        let child = r##"
schema_version: 1
id: metric-child
kind: theme
name: Metric Child
mode: dark
extends: metric-parent
metrics:
  radius.lg: 16
  card.gap: 28
"##;
        registry.register_yaml(child).unwrap();
        let resolved = registry.resolve("metric-child").unwrap();
        // Child overrides parent, parent overrides built-in/default.
        assert_eq!(resolved.metric(MetricsKey::RadiusLg), 16.0);
        assert_eq!(resolved.metric(MetricsKey::ControlHeight), 40.0);
        assert_eq!(resolved.metric(MetricsKey::SpaceMd), 18.0);
        assert_eq!(resolved.metric(MetricsKey::CardGap), 28.0);
        // Missing keys fall back to defaults.
        assert_eq!(resolved.metric(MetricsKey::RowMinHeight), 54.0);
        assert_eq!(resolved.metric(MetricsKey::TextBody), 14.0);
        // Decimal values are accepted.
        let decimal = r##"
schema_version: 1
id: metric-decimal
kind: theme
name: Metric Decimal
mode: dark
extends: graphite-dark
metrics:
  overlay.dim_alpha: 0.6
"##;
        registry.register_yaml(decimal).unwrap();
        assert_eq!(registry.resolve("metric-decimal").unwrap().metric(MetricsKey::OverlayDimAlpha), 0.6);
    }

    #[test]
    fn metrics_unknown_key_and_invalid_values_are_rejected() {
        let unknown = r##"
schema_version: 1
id: bad-metric
kind: theme
name: Bad
mode: dark
metrics:
  control.hieght: 36
"##;
        assert!(matches!(
            ThemeDef::from_yaml(unknown),
            Err(ThemeError::UnknownMetric(name)) if name == "control.hieght"
        ));

        for (metric_key, value, expect_min) in [
            ("icon.size.nav", "-4", false),
            ("icon.size.nav", "0", false),
            ("icon.size.nav", "\"36\"", false),
            ("icon.size.nav", "true", false),
            ("icon.size.nav", ".nan", false),
            ("icon.size.nav", ".inf", false),
            ("icon.size.nav", "20", true),
            ("icon.size.inline", "12", true),
            ("icon.size.inline", "0", false),
            ("icon.size.nav_item", "12", true),
            ("icon.size.nav_item", "0", false),
        ] {
            let yaml = format!(
                "schema_version: 1\nid: bad-metric\nkind: theme\nname: Bad\nmode: dark\nmetrics:\n  {metric_key}: {value}\n"
            );
            let err = ThemeDef::from_yaml(&yaml).unwrap_err();
            if expect_min {
                assert!(
                    matches!(err, ThemeError::MetricBelowMinimum { .. }),
                    "{metric_key}={value}: {err:?}"
                );
            } else {
                assert!(
                    matches!(err, ThemeError::InvalidMetricValue { .. }),
                    "{metric_key}={value}: {err:?}"
                );
            }
        }

        let alpha = "schema_version: 1\nid: bad-alpha\nkind: theme\nname: Bad\nmode: dark\nmetrics:\n  overlay.dim_alpha: 1.5\n";
        assert!(matches!(ThemeDef::from_yaml(alpha), Err(ThemeError::MetricAboveMaximum { .. })));

        let non_mapping = "schema_version: 1\nid: bad-metrics\nkind: theme\nname: Bad\nmode: dark\nmetrics:\n  - 36\n";
        assert!(matches!(ThemeDef::from_yaml(non_mapping), Err(ThemeError::InvalidMetricValue { .. })));
    }

    #[test]
    fn bg_card_inherits_and_overrides_like_other_tokens() {
        let mut registry = ThemeRegistry::with_builtins();
        let child = r##"
schema_version: 1
id: card-child
kind: theme
name: Card Child
mode: dark
extends: graphite-dark
tokens:
  bg.card: "#242424"
"##;
        registry.register_yaml(child).unwrap();
        let resolved = registry.resolve("card-child").unwrap();
        assert_eq!(resolved.token(TokenKey::BgCard), "#242424".parse().unwrap());
        // Other bg tokens are inherited from the parent.
        assert_eq!(resolved.token(TokenKey::BgElevated), "#1F1F1F".parse().unwrap());
    }

    #[test]
    fn resolved_theme_round_trips_current_format_and_requires_full_maps() {
        let registry = ThemeRegistry::with_builtins();
        let resolved = registry.resolve("graphite-dark").unwrap();
        let encoded = serde_yaml::to_string(&resolved).unwrap();
        assert!(encoded.contains("metrics:"), "current format serializes the full metrics map");
        assert!(encoded.contains("icons:"), "current format serializes the icons map even when empty");
        let back: ResolvedTheme = serde_yaml::from_str(&encoded).unwrap();
        assert_eq!(back, resolved);

        // Deserialization only accepts the current format: missing `metrics` or
        // `icons` is a hard error (no defaults/fallback).
        let mut value = serde_yaml::to_value(&resolved).unwrap();
        value.as_mapping_mut().unwrap().remove("metrics");
        assert!(serde_yaml::from_value::<ResolvedTheme>(value).is_err());

        let mut value = serde_yaml::to_value(&resolved).unwrap();
        value.as_mapping_mut().unwrap().remove("icons");
        assert!(serde_yaml::from_value::<ResolvedTheme>(value).is_err());

        // A partial metrics map deserializes structurally but fails validation.
        let mut value = serde_yaml::to_value(&resolved).unwrap();
        value
            .as_mapping_mut()
            .unwrap()
            .insert("metrics".into(), serde_yaml::Value::Mapping(Default::default()));
        let partial: ResolvedTheme = serde_yaml::from_value(value).unwrap();
        assert!(matches!(partial.validate_required(), Err(ThemeError::MissingMetric(_))));
    }

    #[test]
    fn invalid_kind_version_and_color_are_rejected() {
        assert!(matches!(
            ThemeDef::from_yaml("kind: terminal\nschema_version: 1\nid: x\nname: X\nmode: dark\n"),
            Err(ThemeError::InvalidKind(_))
        ));
        assert!(matches!(
            ThemeDef::from_yaml("kind: theme\nschema_version: 2\nid: x\nname: X\nmode: dark\n"),
            Err(ThemeError::UnsupportedSchemaVersion(2))
        ));
        assert!(matches!(
            ThemeDef::from_yaml("kind: theme\nschema_version: 1\nid: x\nname: X\nmode: dark\ntokens:\n  bg.canvas: not-a-color\n"),
            Err(ThemeError::InvalidColor(_))
        ));
    }
}
