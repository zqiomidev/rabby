//! Theme import: Rabby `kind: theme` YAML validation and conversion of
//! common terminal colour-scheme JSON/YAML files into Rabby theme YAML.
//!
//! Pure logic (GPUI-free) so it is unit-testable in `--no-default-features`
//! builds. File access is limited to ordinary files ≤ 1 MiB with a `.yaml`,
//! `.yml` or `.json` extension and UTF-8 content; all saving goes through Core
//! (`profile.create` / `profile.save`) in the GUI layer.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use rabby_theme::{
    AnsiColor, Color, IconKey, MetricsKey, ResolvedTheme, ThemeDef, ThemeError, ThemeMode,
    ThemeRegistry, TokenKey,
};

/// Maximum imported file size (1 MiB).
pub const MAX_THEME_IMPORT_BYTES: u64 = 1024 * 1024;
/// Maximum Profile id length (mirrors `config_file_edit::MAX_PROFILE_ID_LEN`).
pub const MAX_THEME_ID_LEN: usize = 128;
/// Supported theme import extensions (lowercase, without the leading dot).
pub const THEME_IMPORT_EXTENSIONS: &[&str] = &["yaml", "yml", "json"];
/// Fallback display name for color-scheme files without a usable name/stem.
pub const DEFAULT_IMPORTED_THEME_NAME: &str = "Imported Theme";

/// Supported import file formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeImportFormat {
    Yaml,
    Json,
}

impl ThemeImportFormat {
    /// Resolve the format from a path extension (case-insensitive, trimmed).
    pub fn from_path(path: &Path) -> Result<Self, ThemeImportError> {
        let ext = path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::trim)
            .unwrap_or("");
        Self::from_extension(ext)
    }

    /// Resolve the format from a bare extension (`.yaml`, `YML`, `Json`, ...).
    pub fn from_extension(extension: &str) -> Result<Self, ThemeImportError> {
        let ext = extension.trim();
        if ext.is_empty() {
            return Err(ThemeImportError::MissingExtension);
        }
        match ext.to_ascii_lowercase().as_str() {
            "yaml" | "yml" => Ok(Self::Yaml),
            "json" => Ok(Self::Json),
            _ => Err(ThemeImportError::UnsupportedExtension(ext.to_string())),
        }
    }
}

/// Whether `path` has one of the supported theme import extensions.
///
/// `gpui-pre` 0.3.12's `PathPromptOptions` cannot restrict the native file
/// picker by extension, so callers validate selections with this predicate
/// (or `ThemeImportFormat::from_path` for error details) before reading them.
pub fn is_supported_theme_import_path(path: &Path) -> bool {
    ThemeImportFormat::from_path(path).is_ok()
}

/// Import/validation errors (mapped to localized messages by the GUI).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeImportError {
    TooLarge { size: u64, max: u64 },
    NotRegularFile,
    InvalidUtf8,
    Io(String),
    MissingExtension,
    UnsupportedExtension(String),
    InvalidYaml(String),
    InvalidJson(String),
    UnsupportedFormat(String),
    MissingKind,
    MissingField(String),
    UnknownField(String),
    UnsupportedSchemaVersion(u32),
    InvalidKind(String),
    InvalidMode(String),
    InvalidId(String),
    InvalidColor(String),
    MissingToken(String),
    MissingAnsi(String),
    MissingMetric(String),
    UnknownToken(String),
    UnknownAnsi(String),
    UnknownIcon(String),
    UnknownMetric(String),
    InvalidMetric(String),
    MissingParent(String),
    InheritanceCycle(String),
    InheritanceTooDeep(usize),
    InvalidTheme(String),
}

/// A validated, normalized theme ready to be saved as a `kind: theme` Profile.
#[derive(Debug, Clone)]
pub struct PreparedTheme {
    pub id: String,
    pub name: String,
    pub mode: ThemeMode,
    pub def: ThemeDef,
    pub resolved: ResolvedTheme,
}

impl PreparedTheme {
    /// Canonical Rabby theme YAML (deterministic key order, no comments).
    pub fn yaml(&self) -> String {
        theme_def_to_yaml(&self.def)
    }

    /// Return a copy with a new id/name, re-validated against `registry`.
    pub fn with_identity(
        &self,
        id: String,
        name: String,
        registry: &ThemeRegistry,
    ) -> Result<Self, ThemeImportError> {
        let mut def = self.def.clone();
        def.id = id;
        def.name = name;
        validate_theme_def(def, registry)
    }
}

/// Read and validate a theme file from disk.
pub fn read_theme_import(
    path: &Path,
    registry: &ThemeRegistry,
) -> Result<PreparedTheme, ThemeImportError> {
    // Validate extension/metadata before reading bytes: the native picker has
    // no extension filter, so unsupported or non-regular files are rejected
    // without reading their contents.
    let meta = std::fs::symlink_metadata(path).map_err(|err| ThemeImportError::Io(err.to_string()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(ThemeImportError::NotRegularFile);
    }
    let format = ThemeImportFormat::from_path(path)?;
    if meta.len() > MAX_THEME_IMPORT_BYTES {
        return Err(ThemeImportError::TooLarge {
            size: meta.len(),
            max: MAX_THEME_IMPORT_BYTES,
        });
    }
    let bytes = std::fs::read(path).map_err(|err| ThemeImportError::Io(err.to_string()))?;
    if bytes.len() as u64 > MAX_THEME_IMPORT_BYTES {
        return Err(ThemeImportError::TooLarge {
            size: bytes.len() as u64,
            max: MAX_THEME_IMPORT_BYTES,
        });
    }
    let content = String::from_utf8(bytes).map_err(|_| ThemeImportError::InvalidUtf8)?;
    let content = content.strip_prefix('\u{feff}').unwrap_or(&content);
    let file_stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("")
        .trim();
    parse_theme_import(content, file_stem, format, registry)
}

/// Detect the document kind and validate/convert it.
pub fn parse_theme_import(
    content: &str,
    file_stem: &str,
    format: ThemeImportFormat,
    registry: &ThemeRegistry,
) -> Result<PreparedTheme, ThemeImportError> {
    let value = parse_document(content, format)?;
    let serde_yaml::Value::Mapping(mapping) = &value else {
        return Err(ThemeImportError::UnsupportedFormat(
            "expected a YAML/JSON object".to_string(),
        ));
    };
    if mapping.contains_key(serde_yaml::Value::String("kind".into())) {
        return parse_rabby_theme(value, registry);
    }
    if mapping.contains_key(serde_yaml::Value::String("schemes".into()))
        && !has_color_fields(mapping)
    {
        let scheme = extract_single_scheme(&value)?;
        return convert_color_scheme(&scheme, file_stem, registry);
    }
    if ["tokens", "ansi", "icons", "metrics"]
        .iter()
        .any(|key| mapping.contains_key(serde_yaml::Value::String((*key).into())))
    {
        return Err(ThemeImportError::MissingKind);
    }
    convert_color_scheme(&value, file_stem, registry)
}

fn parse_document(
    content: &str,
    format: ThemeImportFormat,
) -> Result<serde_yaml::Value, ThemeImportError> {
    match format {
        ThemeImportFormat::Yaml => {
            serde_yaml::from_str::<serde_yaml::Value>(content)
                .map_err(|err| ThemeImportError::InvalidYaml(err.to_string()))
        }
        ThemeImportFormat::Json => {
            let json: serde_json::Value = serde_json::from_str(content)
                .map_err(|err| ThemeImportError::InvalidJson(err.to_string()))?;
            serde_yaml::to_value(json)
                .map_err(|err| ThemeImportError::InvalidJson(err.to_string()))
        }
    }
}

fn str_key(key: &serde_yaml::Value) -> Option<&str> {
    key.as_str()
}

fn parse_rabby_theme(
    value: serde_yaml::Value,
    registry: &ThemeRegistry,
) -> Result<PreparedTheme, ThemeImportError> {
    let serde_yaml::Value::Mapping(mapping) = &value else {
        return Err(ThemeImportError::UnsupportedFormat(
            "expected a YAML object".to_string(),
        ));
    };
    const ALLOWED_TOP_LEVEL: &[&str] = &[
        "schema_version",
        "id",
        "kind",
        "name",
        "mode",
        "extends",
        "tokens",
        "ansi",
        "icons",
        "metrics",
    ];
    for key in mapping.keys() {
        let Some(name) = str_key(key) else {
            return Err(ThemeImportError::UnknownField(format!("{key:?}")));
        };
        if !ALLOWED_TOP_LEVEL.contains(&name) {
            return Err(ThemeImportError::UnknownField(name.to_string()));
        }
    }

    let get = |key: &str| mapping.get(serde_yaml::Value::String(key.into()));

    let kind = match get("kind") {
        Some(serde_yaml::Value::String(kind)) => kind.trim().to_string(),
        Some(other) => return Err(ThemeImportError::InvalidKind(format!("{other:?}"))),
        None => return Err(ThemeImportError::MissingKind),
    };
    if kind != "theme" {
        return Err(ThemeImportError::InvalidKind(kind));
    }

    let schema_version = match get("schema_version") {
        Some(value) => match value.as_u64() {
            Some(version) => version,
            None => {
                return Err(ThemeImportError::InvalidTheme(
                    "schema_version must be a positive integer".into(),
                ))
            }
        },
        None => return Err(ThemeImportError::MissingField("schema_version".into())),
    };
    if schema_version != 1 {
        return Err(ThemeImportError::UnsupportedSchemaVersion(
            schema_version.min(u32::MAX as u64) as u32,
        ));
    }

    let id = match get("id") {
        Some(serde_yaml::Value::String(id)) => id.trim().to_string(),
        Some(_) => return Err(ThemeImportError::InvalidId("id must be a string".into())),
        None => return Err(ThemeImportError::MissingField("id".into())),
    };
    if id.is_empty() || id.len() > MAX_THEME_ID_LEN || !is_valid_theme_id(&id) {
        return Err(ThemeImportError::InvalidId(id));
    }

    let name = match get("name") {
        Some(serde_yaml::Value::String(name)) => name.trim().to_string(),
        Some(_) => return Err(ThemeImportError::InvalidTheme("name must be a string".into())),
        None => return Err(ThemeImportError::MissingField("name".into())),
    };
    if name.is_empty() {
        return Err(ThemeImportError::MissingField("name".into()));
    }

    let extends = normalize_extends(get("extends"))?;
    let explicit_mode = match get("mode") {
        Some(serde_yaml::Value::String(raw)) => Some(match raw.trim().to_ascii_lowercase().as_str() {
            "dark" => ThemeMode::Dark,
            "light" => ThemeMode::Light,
            other => return Err(ThemeImportError::InvalidMode(other.to_string())),
        }),
        Some(other) => return Err(ThemeImportError::InvalidMode(format!("{other:?}"))),
        None => None,
    };
    let mode = match explicit_mode {
        Some(mode) => mode,
        None => infer_mode(mapping, extends.as_deref(), registry),
    };

    // Validate section shapes before handing the document to `ThemeDef`: this
    // keeps schema errors actionable (mapping/colour type) instead of falling
    // through as generic serde/YAML type errors.
    for key in ["tokens", "ansi", "icons", "metrics"] {
        let Some(section) = get(key) else { continue };
        if section.is_null() {
            continue;
        }
        let Some(entries) = section.as_mapping() else {
            return Err(ThemeImportError::InvalidTheme(format!(
                "{key} must be a mapping"
            )));
        };
        if matches!(key, "tokens" | "ansi" | "icons") {
            for (entry_key, entry_value) in entries {
                let Some(entry_name) = entry_key.as_str() else {
                    return Err(ThemeImportError::InvalidTheme(format!(
                        "{key} keys must be strings"
                    )));
                };
                if !entry_value.is_string() {
                    return Err(ThemeImportError::InvalidColor(format!(
                        "{key}.{entry_name}: expected a hex color string"
                    )));
                }
            }
        }
    }

    let mut normalized = serde_yaml::Mapping::new();
    let mut put = |key: &str, value: serde_yaml::Value| {
        normalized.insert(serde_yaml::Value::String(key.into()), value);
    };
    put("schema_version", serde_yaml::Value::Number(1u64.into()));
    put("id", serde_yaml::Value::String(id));
    put("kind", serde_yaml::Value::String("theme".into()));
    put("name", serde_yaml::Value::String(name));
    put(
        "mode",
        serde_yaml::Value::String(
            match mode {
                ThemeMode::Dark => "dark",
                ThemeMode::Light => "light",
            }
            .into(),
        ),
    );
    if let Some(parent) = extends {
        put("extends", serde_yaml::Value::String(parent));
    }
    for key in ["tokens", "ansi", "icons", "metrics"] {
        if let Some(section) = get(key) {
            if !section.is_null() {
                put(key, section.clone());
            }
        }
    }

    let yaml = serde_yaml::to_string(&serde_yaml::Value::Mapping(normalized))
        .map_err(|err| ThemeImportError::InvalidYaml(err.to_string()))?;
    let def = ThemeDef::from_yaml(&yaml).map_err(map_theme_error)?;
    validate_theme_def(def, registry)
}

fn normalize_extends(
    value: Option<&serde_yaml::Value>,
) -> Result<Option<String>, ThemeImportError> {
    match value {
        None | Some(serde_yaml::Value::Null) => Ok(None),
        Some(serde_yaml::Value::String(parent)) => {
            let trimmed = parent.trim();
            Ok((!trimmed.is_empty()).then(|| trimmed.to_string()))
        }
        Some(serde_yaml::Value::Sequence(items)) => {
            if items.is_empty() {
                return Ok(None);
            }
            if items.len() == 1 {
                if let Some(parent) = items[0].as_str() {
                    let trimmed = parent.trim();
                    return Ok((!trimmed.is_empty()).then(|| trimmed.to_string()));
                }
            }
            Err(ThemeImportError::InvalidTheme(
                "extends must be a single parent theme id".into(),
            ))
        }
        Some(other) => Err(ThemeImportError::InvalidTheme(format!(
            "invalid extends value {other:?}"
        ))),
    }
}

fn infer_mode(
    mapping: &serde_yaml::Mapping,
    extends: Option<&str>,
    registry: &ThemeRegistry,
) -> ThemeMode {
    if let Some(parent) = extends {
        if let Some(def) = registry.get(parent) {
            return def.mode;
        }
    }
    let background = mapping
        .get(serde_yaml::Value::String("tokens".into()))
        .and_then(|tokens| tokens.as_mapping())
        .and_then(|tokens| {
            tokens
                .get(serde_yaml::Value::String("bg.canvas".into()))
                .or_else(|| tokens.get(serde_yaml::Value::String("bg.terminal".into())))
        })
        .and_then(|value| value.as_str())
        .and_then(|raw| raw.parse::<Color>().ok());
    match background {
        Some(color) if color.relative_luminance() >= 0.5 => ThemeMode::Light,
        _ => ThemeMode::Dark,
    }
}

fn validate_theme_def(
    def: ThemeDef,
    registry: &ThemeRegistry,
) -> Result<PreparedTheme, ThemeImportError> {
    let mut temp = registry.clone();
    temp.register(def.clone()).map_err(map_theme_error)?;
    let resolved = temp.resolve(&def.id).map_err(map_theme_error)?;
    Ok(PreparedTheme {
        id: def.id.clone(),
        name: def.name.clone(),
        mode: def.mode,
        def,
        resolved,
    })
}

fn map_theme_error(err: ThemeError) -> ThemeImportError {
    match err {
        ThemeError::InvalidYaml(err) => ThemeImportError::InvalidYaml(err.to_string()),
        ThemeError::InvalidColor(raw) => ThemeImportError::InvalidColor(raw),
        ThemeError::InvalidKind(kind) => ThemeImportError::InvalidKind(kind),
        ThemeError::UnsupportedSchemaVersion(version) => {
            ThemeImportError::UnsupportedSchemaVersion(version)
        }
        ThemeError::EmptyId => ThemeImportError::InvalidId(String::new()),
        ThemeError::UnknownToken(name) => ThemeImportError::UnknownToken(name),
        ThemeError::UnknownAnsiColor(name) => ThemeImportError::UnknownAnsi(name),
        ThemeError::UnknownIconKey(name) => ThemeImportError::UnknownIcon(name),
        ThemeError::UnknownMetric(name) => ThemeImportError::UnknownMetric(name),
        ThemeError::InvalidMetricValue { key, value } => {
            ThemeImportError::InvalidMetric(format!("{key}: {value}"))
        }
        ThemeError::MetricBelowMinimum { key, value, min } => {
            ThemeImportError::InvalidMetric(format!("{key}: {value} < {min}"))
        }
        ThemeError::MetricAboveMaximum { key, value, max } => {
            ThemeImportError::InvalidMetric(format!("{key}: {value} > {max}"))
        }
        ThemeError::MissingToken(key) => ThemeImportError::MissingToken(key.as_str().to_string()),
        ThemeError::MissingAnsiColor(color) => {
            ThemeImportError::MissingAnsi(color.as_str().to_string())
        }
        ThemeError::MissingMetric(key) => ThemeImportError::MissingMetric(key.as_str().to_string()),
        ThemeError::MissingParent(parent) => ThemeImportError::MissingParent(parent),
        ThemeError::InheritanceCycle(cycle) => ThemeImportError::InheritanceCycle(cycle),
        ThemeError::InheritanceTooDeep(depth) => ThemeImportError::InheritanceTooDeep(depth),
    }
}

// ---------------------------------------------------------------------------
// External colour-scheme conversion (Windows Terminal / Tabby style)
// ---------------------------------------------------------------------------

fn extract_single_scheme(value: &serde_yaml::Value) -> Result<serde_yaml::Value, ThemeImportError> {
    let Some(schemes) = value
        .as_mapping()
        .and_then(|map| map.get(serde_yaml::Value::String("schemes".into())))
    else {
        return Err(ThemeImportError::MissingKind);
    };
    match schemes {
        serde_yaml::Value::Sequence(items) if items.len() == 1 => {
            if items[0].is_mapping() {
                Ok(items[0].clone())
            } else {
                Err(ThemeImportError::UnsupportedFormat(
                    "scheme entry is not an object".into(),
                ))
            }
        }
        serde_yaml::Value::Sequence(items) if items.is_empty() => Err(ThemeImportError::UnsupportedFormat(
            "schemes list is empty".into(),
        )),
        serde_yaml::Value::Sequence(_) => Err(ThemeImportError::UnsupportedFormat(
            "file contains multiple color schemes; keep a single scheme".into(),
        )),
        _ => Err(ThemeImportError::UnsupportedFormat(
            "schemes must be a list".into(),
        )),
    }
}

fn has_color_fields(mapping: &serde_yaml::Mapping) -> bool {
    mapping.keys().filter_map(str_key).any(|key| {
        let norm = normalize_scheme_key(key);
        is_background_key(&norm) || is_foreground_key(&norm) || ansi_key(&norm).is_some()
    })
}

fn normalize_scheme_key(raw: &str) -> String {
    raw.chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

fn is_background_key(key: &str) -> bool {
    matches!(key, "background" | "bg" | "backgroundcolor")
}

fn is_foreground_key(key: &str) -> bool {
    matches!(key, "foreground" | "fg" | "foregroundcolor")
}

fn is_cursor_key(key: &str) -> bool {
    matches!(key, "cursor" | "cursorcolor" | "caret" | "caretcolor")
}

fn is_selection_key(key: &str) -> bool {
    matches!(
        key,
        "selection" | "selectionbackground" | "selectioncolor" | "selectionbg"
    )
}

fn ansi_key(key: &str) -> Option<AnsiColor> {
    Some(match key {
        "black" => AnsiColor::Black,
        "red" => AnsiColor::Red,
        "green" => AnsiColor::Green,
        "yellow" => AnsiColor::Yellow,
        "blue" => AnsiColor::Blue,
        "magenta" => AnsiColor::Magenta,
        "cyan" => AnsiColor::Cyan,
        "white" => AnsiColor::White,
        "brightblack" => AnsiColor::BrightBlack,
        "brightred" => AnsiColor::BrightRed,
        "brightgreen" => AnsiColor::BrightGreen,
        "brightyellow" => AnsiColor::BrightYellow,
        "brightblue" => AnsiColor::BrightBlue,
        "brightmagenta" => AnsiColor::BrightMagenta,
        "brightcyan" => AnsiColor::BrightCyan,
        "brightwhite" => AnsiColor::BrightWhite,
        _ => return None,
    })
}

fn convert_color_scheme(
    value: &serde_yaml::Value,
    file_stem: &str,
    registry: &ThemeRegistry,
) -> Result<PreparedTheme, ThemeImportError> {
    let serde_yaml::Value::Mapping(mapping) = value else {
        return Err(ThemeImportError::UnsupportedFormat(
            "expected a color scheme object".into(),
        ));
    };

    let name = match mapping.get(serde_yaml::Value::String("name".into())) {
        Some(serde_yaml::Value::String(name)) if !name.trim().is_empty() => name.trim().to_string(),
        _ => humanize_stem(file_stem),
    };
    let name = if name.is_empty() {
        DEFAULT_IMPORTED_THEME_NAME.to_string()
    } else {
        name
    };
    let id = generate_theme_id(&name, file_stem);

    let mut background: Option<Color> = None;
    let mut foreground: Option<Color> = None;
    let mut cursor: Option<Color> = None;
    let mut selection: Option<Color> = None;
    let mut ansi_override: BTreeMap<AnsiColor, Color> = BTreeMap::new();

    let mut read_layer = |layer: &serde_yaml::Mapping| -> Result<(), ThemeImportError> {
        for (key, value) in layer {
            let Some(key_str) = str_key(key) else { continue };
            let norm = normalize_scheme_key(key_str);
            let target = if is_background_key(&norm) {
                Some((&mut background, "background"))
            } else if is_foreground_key(&norm) {
                Some((&mut foreground, "foreground"))
            } else if is_cursor_key(&norm) {
                Some((&mut cursor, "cursor"))
            } else if is_selection_key(&norm) {
                Some((&mut selection, "selection"))
            } else {
                None
            };
            if let Some((slot, _)) = target {
                let color = parse_scheme_color(key_str, value)?;
                *slot = Some(color);
                continue;
            }
            if let Some(ansi) = ansi_key(&norm) {
                let color = parse_scheme_color(key_str, value)?;
                ansi_override.insert(ansi, color);
            }
        }
        Ok(())
    };

    read_layer(mapping)?;
    if let Some(serde_yaml::Value::Mapping(colors)) =
        mapping.get(serde_yaml::Value::String("colors".into()))
    {
        read_layer(colors)?;
    }

    if background.is_none() && foreground.is_none() && ansi_override.len() < 8 {
        return Err(ThemeImportError::UnsupportedFormat(
            "missing background/foreground or ANSI color fields".into(),
        ));
    }

    let base_id = match background {
        Some(bg) if bg.relative_luminance() >= 0.5 => "paper-light",
        Some(_) => "graphite-dark",
        None => match foreground {
            Some(fg) if fg.relative_luminance() >= 0.5 => "graphite-dark",
            Some(_) => "paper-light",
            None => "graphite-dark",
        },
    };
    let base = ThemeRegistry::with_builtins()
        .resolve(base_id)
        .map_err(map_theme_error)?;
    let mode = base.mode;
    let bg = background.unwrap_or_else(|| base.token(TokenKey::BgTerminal));
    let fg = foreground.unwrap_or_else(|| base.token(TokenKey::TextPrimary));

    let mut ansi: BTreeMap<AnsiColor, Color> = AnsiColor::ALL
        .iter()
        .map(|key| (*key, base.ansi.get(key.index()).unwrap_or(Color::rgb(0, 0, 0))))
        .collect();
    ansi.extend(ansi_override);

    let accent = cursor.unwrap_or_else(|| ansi[&AnsiColor::Blue]);
    let secondary_text = blend(fg, bg, 0.25);
    let muted_text = blend(fg, bg, 0.50);
    let selection_color = selection.unwrap_or_else(|| base.token(TokenKey::BgSelection));

    let mut tokens: BTreeMap<TokenKey, Color> = base.tokens.clone();
    let mut set = |key: TokenKey, color: Color| {
        tokens.insert(key, color);
    };
    set(TokenKey::BgCanvas, bg);
    set(TokenKey::BgSurface, blend(bg, fg, 0.04));
    set(TokenKey::BgElevated, blend(bg, fg, 0.07));
    set(TokenKey::BgCard, blend(bg, fg, 0.07));
    set(TokenKey::BgTerminal, bg);
    set(TokenKey::BgSelection, selection_color);
    set(TokenKey::BgHover, blend(bg, fg, 0.09));
    set(TokenKey::BgActive, blend(bg, fg, 0.14));
    set(TokenKey::TextPrimary, fg);
    set(TokenKey::TextSecondary, secondary_text);
    set(TokenKey::TextMuted, muted_text);
    set(TokenKey::TextLink, accent);
    set(TokenKey::BorderSubtle, blend(bg, fg, 0.12));
    set(TokenKey::BorderDefault, blend(bg, fg, 0.20));
    set(TokenKey::BorderStrong, blend(bg, fg, 0.34));
    set(TokenKey::FocusRing, accent);
    set(TokenKey::AccentPrimary, accent);
    set(TokenKey::AccentSecondary, ansi[&AnsiColor::Magenta]);
    set(TokenKey::StatusSuccess, ansi[&AnsiColor::Green]);
    set(TokenKey::StatusWarning, ansi[&AnsiColor::Yellow]);
    set(TokenKey::StatusDanger, ansi[&AnsiColor::Red]);
    set(TokenKey::StatusInfo, ansi[&AnsiColor::Cyan]);
    set(TokenKey::SyntaxKey, ansi[&AnsiColor::Blue]);
    set(TokenKey::SyntaxString, ansi[&AnsiColor::Green]);
    set(TokenKey::SyntaxNumber, ansi[&AnsiColor::Yellow]);
    set(TokenKey::SyntaxComment, ansi[&AnsiColor::BrightBlack]);
    set(TokenKey::SyntaxPunctuation, secondary_text);
    set(TokenKey::SyntaxInvalid, ansi[&AnsiColor::Red]);
    set(TokenKey::SyntaxSecret, ansi[&AnsiColor::Yellow]);

    let def = ThemeDef {
        schema_version: 1,
        kind: "theme".into(),
        id,
        name,
        mode,
        extends: None,
        tokens,
        ansi,
        icons: BTreeMap::new(),
        metrics: BTreeMap::new(),
    };
    validate_theme_def(def, registry)
}

fn parse_scheme_color(key: &str, value: &serde_yaml::Value) -> Result<Color, ThemeImportError> {
    let raw = match value {
        serde_yaml::Value::String(raw) => raw.trim().to_string(),
        _ => {
            return Err(ThemeImportError::InvalidColor(format!(
                "{key}: expected a hex color string"
            )))
        }
    };
    raw.parse::<Color>()
        .map_err(|_| ThemeImportError::InvalidColor(format!("{key}: {raw}")))
}

fn blend(from: Color, to: Color, amount: f32) -> Color {
    let t = amount.clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| -> u8 {
        let value = f32::from(a) * (1.0 - t) + f32::from(b) * t;
        value.round().clamp(0.0, 255.0) as u8
    };
    Color::rgb(mix(from.r, to.r), mix(from.g, to.g), mix(from.b, to.b))
}

/// Known suffix segments stripped from the right of a file name before
/// deriving a fallback display name / theme id (`my.theme.yaml` -> `my`).
const KNOWN_STEM_SUFFIXES: &[&str] = &["yaml", "yml", "json", "theme"];

fn strip_known_stem_suffixes(stem: &str) -> &str {
    let mut current = stem.trim();
    loop {
        let Some((head, ext)) = current.rsplit_once('.') else {
            break;
        };
        let head = head.trim_end();
        if head.is_empty() {
            break;
        }
        let ext = ext.trim();
        if !KNOWN_STEM_SUFFIXES
            .iter()
            .any(|known| ext.eq_ignore_ascii_case(known))
        {
            break;
        }
        current = head;
    }
    current
}

fn humanize_stem(stem: &str) -> String {
    let stripped = strip_known_stem_suffixes(stem);
    let mut out = String::new();
    let mut pending_space = false;
    for ch in stripped.chars() {
        if ch.is_whitespace() || ch.is_control() || matches!(ch, '-' | '_' | '.') {
            pending_space = !out.is_empty();
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out.trim().to_string()
}

// ---------------------------------------------------------------------------
// IDs and conflict renaming helpers
// ---------------------------------------------------------------------------

/// Whether `id` is a valid Profile id (ASCII letters/digits/'-'/'_', starting
/// with a letter or digit and within `MAX_THEME_ID_LEN`).
pub fn is_valid_theme_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_THEME_ID_LEN && crate::profile_templates::validate_profile_id(id)
}

/// Lowercase ASCII slug for theme ids.
pub fn theme_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut pending_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_dash && !out.is_empty() {
                out.push('-');
            }
            pending_dash = false;
            out.push(ch.to_ascii_lowercase());
        } else {
            pending_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

/// Generate a valid Profile id from the theme name (falling back to the file
/// stem and finally `"theme"`).
pub fn generate_theme_id(name: &str, file_stem: &str) -> String {
    let mut slug = theme_slug(name);
    if slug.is_empty() {
        slug = theme_slug(&humanize_stem(file_stem));
    }
    if slug.is_empty() {
        slug = "theme".to_string();
    }
    if slug.len() > 96 {
        slug.truncate(96);
        while slug.ends_with('-') {
            slug.pop();
        }
    }
    if !is_valid_theme_id(&slug) {
        slug = format!("theme-{slug}");
    }
    slug
}

/// Append a numeric suffix until `base` is unique among `existing` ids.
pub fn unique_theme_id(base: &str, existing: &HashSet<String>) -> String {
    let base = if is_valid_theme_id(base) {
        base.to_string()
    } else {
        let fallback = generate_theme_id(base, "");
        if is_valid_theme_id(&fallback) {
            fallback
        } else {
            "theme".to_string()
        }
    };
    if !existing.contains(&base) {
        return base;
    }
    let mut n = 2u32;
    loop {
        let suffix = format!("-{n}");
        let keep = MAX_THEME_ID_LEN.saturating_sub(suffix.len());
        let trimmed: String = base.chars().take(keep).collect();
        let trimmed = trimmed.trim_end_matches('-');
        let candidate = format!("{trimmed}{suffix}");
        if !existing.contains(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Append ` 2`, ` 3`, ... until the display name is unique (case-insensitive).
pub fn unique_theme_name(base: &str, existing: &[String]) -> String {
    let base = base.trim();
    let base = if base.is_empty() {
        DEFAULT_IMPORTED_THEME_NAME
    } else {
        base
    };
    let taken = |name: &str| {
        existing
            .iter()
            .any(|existing| existing.trim().eq_ignore_ascii_case(name))
    };
    if !taken(base) {
        return base.to_string();
    }
    let mut n = 2u32;
    loop {
        let candidate = format!("{base} {n}");
        if !taken(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Generate a unique `(id, name)` pair for the "rename" conflict action: both
/// receive a matching numeric suffix (`my-theme-2` / `My Theme 2`).
pub fn unique_theme_identity(
    base_id: &str,
    base_name: &str,
    existing_ids: &HashSet<String>,
    existing_names: &[String],
) -> (String, String) {
    let base_id = if is_valid_theme_id(base_id) {
        base_id.to_string()
    } else {
        generate_theme_id(base_name, base_id)
    };
    let base_name = {
        let trimmed = base_name.trim();
        if trimmed.is_empty() {
            base_id.clone()
        } else {
            trimmed.to_string()
        }
    };
    let name_taken = |name: &str| {
        existing_names
            .iter()
            .any(|existing| existing.trim().eq_ignore_ascii_case(name))
    };
    let mut n = 2u32;
    loop {
        let suffix = format!("-{n}");
        let keep = MAX_THEME_ID_LEN.saturating_sub(suffix.len());
        let trimmed: String = base_id.chars().take(keep).collect();
        let trimmed = trimmed.trim_end_matches('-');
        let candidate_id = format!("{trimmed}{suffix}");
        let candidate_name = format!("{base_name} {n}");
        if !existing_ids.contains(&candidate_id) && !name_taken(&candidate_name) {
            return (candidate_id, candidate_name);
        }
        n += 1;
    }
}

// ---------------------------------------------------------------------------
// Canonical YAML serialization
// ---------------------------------------------------------------------------

fn color_map(entries: Vec<(&str, Color)>) -> serde_yaml::Value {
    let mut map = serde_yaml::Mapping::new();
    for (key, color) in entries {
        map.insert(
            serde_yaml::Value::String(key.into()),
            serde_yaml::Value::String(color.to_hex()),
        );
    }
    serde_yaml::Value::Mapping(map)
}

/// Serialize a `ThemeDef` as deterministic Rabby theme YAML.
pub fn theme_def_to_yaml(def: &ThemeDef) -> String {
    let mut map = serde_yaml::Mapping::new();
    let mut put = |key: &str, value: serde_yaml::Value| {
        map.insert(serde_yaml::Value::String(key.into()), value);
    };
    put(
        "schema_version",
        serde_yaml::Value::Number(def.schema_version.into()),
    );
    put("id", serde_yaml::Value::String(def.id.clone()));
    put("kind", serde_yaml::Value::String(def.kind.clone()));
    put("name", serde_yaml::Value::String(def.name.clone()));
    put(
        "mode",
        serde_yaml::Value::String(
            match def.mode {
                ThemeMode::Dark => "dark",
                ThemeMode::Light => "light",
            }
            .into(),
        ),
    );
    if let Some(parent) = &def.extends {
        put("extends", serde_yaml::Value::String(parent.clone()));
    }
    let tokens: Vec<(&str, Color)> = TokenKey::ALL
        .iter()
        .filter_map(|key| def.tokens.get(key).map(|color| (key.as_str(), *color)))
        .collect();
    if !tokens.is_empty() {
        put("tokens", color_map(tokens));
    }
    let ansi: Vec<(&str, Color)> = AnsiColor::ALL
        .iter()
        .filter_map(|key| def.ansi.get(key).map(|color| (key.as_str(), *color)))
        .collect();
    if !ansi.is_empty() {
        put("ansi", color_map(ansi));
    }
    let icons: Vec<(&str, Color)> = IconKey::ALL
        .iter()
        .filter_map(|key| def.icons.get(key).map(|color| (key.as_str(), *color)))
        .collect();
    if !icons.is_empty() {
        put("icons", color_map(icons));
    }
    if !def.metrics.is_empty() {
        let mut metrics = serde_yaml::Mapping::new();
        for key in MetricsKey::ALL {
            if let Some(value) = def.metrics.get(&key) {
                metrics.insert(
                    serde_yaml::Value::String(key.as_str().into()),
                    serde_yaml::Value::Number(f64::from(*value).into()),
                );
            }
        }
        if !metrics.is_empty() {
            put("metrics", serde_yaml::Value::Mapping(metrics));
        }
    }
    serde_yaml::to_string(&serde_yaml::Value::Mapping(map)).unwrap_or_default()
}
