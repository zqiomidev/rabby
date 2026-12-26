//! Theme profile parsing, inheritance and resolution.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{AnsiColor, Color, IconKey, TokenKey};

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
    #[error("missing required token `{0}`")]
    MissingToken(TokenKey),
    #[error("missing required ANSI color `{0}`")]
    MissingAnsiColor(AnsiColor),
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedTheme {
    pub id: String,
    pub name: String,
    pub mode: ThemeMode,
    pub tokens: BTreeMap<TokenKey, Color>,
    pub ansi: AnsiPalette,
    /// Optional icon palette resolved through the `extends` chain.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub icons: BTreeMap<IconKey, Color>,
}

impl ResolvedTheme {
    pub fn token(&self, key: TokenKey) -> Color {
        self.tokens[&key]
    }

    /// Ensures every required token and ANSI color is present.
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
        for def in chain.iter().rev() {
            tokens.extend(def.tokens.iter().map(|(k, v)| (*k, *v)));
            ansi.extend(def.ansi.iter().map(|(k, v)| (*k, *v)));
            icons.extend(def.icons.iter().map(|(k, v)| (*k, *v)));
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
        // Built-in themes need no `icons` section; old themes stay valid.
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
