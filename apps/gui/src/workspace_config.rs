//! Pure parsing and conservative patching of the `global` Profile's GUI
//! settings (`app.*`, `workspace.*`).
//!
//! Patching edits only the affected lines so comments and unrelated sections
//! survive round-trips. Nothing here performs IO or touches GPUI, so it is
//! unit-tested without the `gpu` feature.

use rabby_profile::SftpSidebarSide;
use serde_yaml::Value;
use rabby_ui_kit::{WorkspaceLayout, layout};

use crate::highlight_defaults::default_highlight_rules;

pub const DEFAULT_UI_FONT: &str = ".SystemUIFont";
pub const DEFAULT_MONO_FONT: &str = "JetBrains Mono";
pub const DEFAULT_MONO_FALLBACKS: &[&str] = &["Cascadia Code", "Consolas", "Courier New"];
pub const DEFAULT_CJK_FALLBACKS: &[&str] = &[
    "Microsoft YaHei UI",
    "Microsoft YaHei",
    "Noto Sans CJK SC",
    "PingFang SC",
    "SimSun",
];

/// GUI-side view of `global.yaml`.
#[derive(Debug, Clone, PartialEq)]
pub struct GuiSettings {
    pub theme: Option<String>,
    /// `app.locale` (e.g. `zh-CN` / `en-US`); `None` lets the system locale decide.
    pub locale: Option<String>,
    pub layout: WorkspaceLayout,
    pub restore_layout: bool,
    /// `workspace.restore_sessions` (default `true`): restore the sessions
    /// recorded in `workspace.open_profiles` on GUI startup.
    pub restore_sessions: bool,
    /// `workspace.sftp_sidebar_side` (default `right`): SFTP sidebar dock side.
    pub sftp_sidebar_side: SftpSidebarSide,
    /// `workspace.bottom_bar_visible_sessions`: per-session command-dock
    /// visibility keyed by immutable session id (ISSUE-003; survives restart
    /// and restored sessions keep the same id).
    pub bottom_bar_visible_sessions: Vec<String>,
    /// `app.auto_update`: check for new releases automatically.
    pub auto_update: bool,
    pub ui_font: String,
    pub mono_font: String,
    pub cjk_fallback: Vec<String>,
    pub ui_size: f32,
    pub mono_size: f32,
    pub line_height: f32,
    pub ligatures: bool,
    /// Normal terminal text weight (100–900, default 400).
    pub font_weight: u32,
    /// Bold terminal text weight (100–900, default 700).
    pub font_weight_bold: u32,
    /// Highlight rules from `logging.highlights` (default group, docs/08 §5).
    /// Parsed once per global document load; invalid entries are skipped here
    /// and reported by Core Profile diagnostics.
    pub highlights: Vec<rabby_logging::HighlightRule>,
    /// Master switch for terminal highlighting (`logging.highlights_enabled`).
    pub highlights_enabled: bool,
    /// Feature master switch for native session logging
    /// (`logging.sessions.feature_enabled`, default `false`). When off, the
    /// status bar recording segment is hidden and Core does not auto-record.
    pub session_logging_enabled: bool,
    /// Named highlight groups from `logging.highlight_groups.<id>`, bound to
    /// non-builtin session (Profile) ids.
    pub highlight_groups: std::collections::BTreeMap<String, rabby_logging::HighlightGroupConfig>,
    /// Default highlight group (`logging.highlight_default_group`): the
    /// implicit default group id (`"default"`) or an existing named group id.
    pub highlight_default_group: String,
    /// Optional display name of the implicit default group
    /// (`logging.highlight_default_name`); empty falls back to the localized
    /// "默认组"/"Default group" label.
    pub highlight_default_name: String,
    /// Profile group ids whose sessions explicitly disable highlighting.
    pub highlight_disabled_groups: Vec<String>,
    /// Profile ids whose sessions explicitly disable highlighting.
    pub highlight_disabled_sessions: Vec<String>,
    /// Profile ids with terminal highlighting enabled
    /// (`logging.highlight_enabled_profiles`; default off for all profiles).
    pub highlight_enabled_profiles: Vec<String>,
    /// Per-profile scheme binding (`logging.highlight_bindings`):
    /// profile id -> `"default"` or a named scheme id.
    pub highlight_bindings: std::collections::BTreeMap<String, String>,
    /// `keymap.bindings` entries from the global Profile (`action`, `keys`).
    pub keymap_bindings: Vec<(String, String)>,
    /// `keymap.disabled_bindings` entries: built-in defaults hidden/disabled
    /// by the user, same `action` + `keys` shape as `keymap_bindings`.
    pub keymap_disabled_bindings: Vec<(String, String)>,
}

impl GuiSettings {
    /// Resolve the effective highlight rules for a session by its profile id.
    pub fn resolve_highlight_rules(
        &self,
        profile_id: &str,
    ) -> Vec<rabby_logging::HighlightRule> {
        self.resolve_highlight_rules_for(profile_id, None)
    }

    /// Resolve highlight rules for a Profile id + profile group id.
    pub fn resolve_highlight_rules_for(
        &self,
        profile_id: &str,
        profile_group: Option<&str>,
    ) -> Vec<rabby_logging::HighlightRule> {
        if !self.highlights_enabled {
            return Vec::new();
        }
        let cfg = rabby_logging::LoggingConfig {
            highlights_enabled: self.highlights_enabled,
            highlights: self.highlights.clone(),
            highlight_groups: self.highlight_groups.clone(),
            highlight_default_group: self.highlight_default_group.clone(),
            highlight_default_name: self.highlight_default_name.clone(),
            highlight_disabled_groups: self.highlight_disabled_groups.clone(),
            highlight_disabled_sessions: self.highlight_disabled_sessions.clone(),
            ..Default::default()
        };
        cfg.resolve_highlight_rules_for(profile_id, profile_group)
    }

    /// Resolve terminal stream highlight rules for a profile (issue #32
    /// feature 3: three-level enable, per-profile default off, scheme binding).
    pub fn resolve_terminal_highlight_rules_for(
        &self,
        profile_id: &str,
        profile_group: Option<&str>,
    ) -> Vec<rabby_logging::HighlightRule> {
        let cfg = rabby_logging::LoggingConfig {
            highlights_enabled: self.highlights_enabled,
            highlights: self.highlights.clone(),
            highlight_groups: self.highlight_groups.clone(),
            highlight_default_group: self.highlight_default_group.clone(),
            highlight_default_name: self.highlight_default_name.clone(),
            highlight_disabled_groups: self.highlight_disabled_groups.clone(),
            highlight_disabled_sessions: self.highlight_disabled_sessions.clone(),
            highlight_enabled_profiles: self.highlight_enabled_profiles.clone(),
            highlight_bindings: self.highlight_bindings.clone(),
            ..Default::default()
        };
        cfg.resolve_terminal_highlight_rules_for(profile_id, profile_group)
    }

    /// Restore only the built-in default scheme/rules; user-created named
    /// schemes and their rules are preserved.
    pub fn restore_builtin_highlight_defaults(&mut self) {
        self.highlights = default_highlight_rules();
        self.highlight_default_group =
            rabby_logging::DEFAULT_HIGHLIGHT_GROUP.to_string();
        self.highlight_default_name.clear();
    }

    /// Existing named highlight group currently acting as the default group,
    /// or `None` when the implicit `logging.highlights` group is the default.
    pub fn named_default_highlight_group(&self) -> Option<&str> {
        let raw = self.highlight_default_group.trim();
        if raw.is_empty() || raw == rabby_logging::DEFAULT_HIGHLIGHT_GROUP {
            return None;
        }
        self.highlight_groups.contains_key(raw).then_some(raw)
    }
}

impl Default for GuiSettings {
    fn default() -> Self {
        Self {
            theme: None,
            locale: None,
            layout: WorkspaceLayout::default(),
            restore_layout: true,
            restore_sessions: true,
            sftp_sidebar_side: SftpSidebarSide::Right,
            bottom_bar_visible_sessions: Vec::new(),
            auto_update: false,
            ui_font: DEFAULT_UI_FONT.to_string(),
            mono_font: DEFAULT_MONO_FONT.to_string(),
            cjk_fallback: DEFAULT_CJK_FALLBACKS.iter().map(|s| s.to_string()).collect(),
            ui_size: 14.0,
            mono_size: 14.0,
            line_height: 1.25,
            ligatures: true,
            font_weight: 400,
            font_weight_bold: 700,
            highlights: default_highlight_rules(),
            highlights_enabled: false,
            session_logging_enabled: false,
            highlight_groups: std::collections::BTreeMap::new(),
            highlight_default_group: rabby_logging::DEFAULT_HIGHLIGHT_GROUP.to_string(),
            highlight_default_name: String::new(),
            highlight_disabled_groups: Vec::new(),
            highlight_disabled_sessions: Vec::new(),
            highlight_enabled_profiles: Vec::new(),
            highlight_bindings: std::collections::BTreeMap::new(),
            keymap_bindings: Vec::new(),
            keymap_disabled_bindings: Vec::new(),
        }
    }
}

impl GuiSettings {
    /// Terminal font family chain: configured mono font first, then CJK /
    /// symbol fallbacks (deduplicated, empty names dropped).
    pub fn terminal_font_fallbacks(&self) -> Vec<String> {
        let mut out = Vec::new();
        for name in DEFAULT_MONO_FALLBACKS
            .iter()
            .map(|s| s.to_string())
            .chain(self.cjk_fallback.iter().cloned())
            .chain(["Segoe UI Emoji".to_string(), "Segoe UI Symbol".to_string()])
        {
            if !name.is_empty() && name != self.mono_font && !out.contains(&name) {
                out.push(name);
            }
        }
        out
    }
}

/// Per-Profile `appearance` override (`docs/03` §8).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Appearance {
    pub theme: Option<String>,
    pub font_family: Option<String>,
    pub font_size: Option<f32>,
    pub line_height: Option<f32>,
    /// Terminal surface background opacity (0.5–1.0, default 1.0).
    pub opacity: Option<f32>,
    /// Terminal inner padding in logical px (0–64, default 12).
    pub padding: Option<f32>,
}

/// Parse the `global` Profile document.
pub fn parse_global_settings(yaml: &str) -> GuiSettings {
    let Ok(value) = serde_yaml::from_str::<Value>(yaml) else {
        return GuiSettings::default();
    };
    parse_global_settings_from_value(&value)
}

/// Parse `GuiSettings` from an already-parsed `global.yaml` document.
pub fn parse_global_settings_from_value(value: &Value) -> GuiSettings {
    let mut settings = GuiSettings::default();

    let app = value.get("app");
    settings.theme = app
        .and_then(|a| a.get("theme"))
        .and_then(Value::as_str)
        .map(str::to_string);
    settings.locale = app
        .and_then(|a| a.get("locale"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    settings.auto_update = app
        .and_then(|a| a.get("auto_update"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Some(font) = app.and_then(|a| a.get("font")) {
        if let Some(ui) = font.get("ui").and_then(Value::as_str) {
            if !ui.is_empty() {
                settings.ui_font = ui.to_string();
            }
        }
        if let Some(mono) = font.get("mono").and_then(Value::as_str) {
            if !mono.is_empty() {
                settings.mono_font = mono.to_string();
            }
        }
        if let Some(list) = font.get("cjk_fallback").and_then(Value::as_sequence) {
            let parsed: Vec<String> = list
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .filter(|s| !s.is_empty())
                .collect();
            if !parsed.is_empty() {
                settings.cjk_fallback = parsed;
            }
        }
        if let Some(size) = font.get("ui_size").and_then(Value::as_f64) {
            if (8.0..=20.0).contains(&size) {
                settings.ui_size = size as f32;
            }
        }
        if let Some(size) = font.get("mono_size").and_then(Value::as_f64) {
            if (6.0..=48.0).contains(&size) {
                settings.mono_size = size as f32;
            }
        }
        if let Some(lh) = font.get("line_height").and_then(Value::as_f64) {
            if (0.8..=2.5).contains(&lh) {
                settings.line_height = lh as f32;
            }
        }
        if let Some(ligatures) = font.get("ligatures").and_then(Value::as_bool) {
            settings.ligatures = ligatures;
        }
        if let Some(weight) = font.get("font_weight").and_then(Value::as_u64) {
            if (100..=900).contains(&weight) {
                settings.font_weight = weight as u32;
            }
        }
        if let Some(weight) = font.get("font_weight_bold").and_then(Value::as_u64) {
            if (100..=900).contains(&weight) {
                settings.font_weight_bold = weight as u32;
            }
        }
    }

    if let Some(ws) = value.get("workspace") {
        if let Some(h) = ws.get("bottom_bar_height").and_then(Value::as_u64) {
            settings.layout.bottom_bar_height = WorkspaceLayout::clamp_bottom_bar(h as u32);
        }
        if let Some(hidden) = ws.get("bottom_bar_hidden").and_then(Value::as_bool) {
            settings.layout.bottom_bar_hidden = hidden;
        }
        if let Some(profile) = ws
            .get("default_profile")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            settings.layout.default_profile = Some(profile.to_string());
        }
        if let Some(list) = ws.get("open_profiles").and_then(Value::as_sequence) {
            settings.layout.open_profiles = list
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_string)
                .collect();
        }
        if let Some(r) = ws.get("restore_layout").and_then(Value::as_bool) {
            settings.restore_layout = r;
        }
        if let Some(r) = ws.get("restore_sessions").and_then(Value::as_bool) {
            settings.restore_sessions = r;
        }
        settings.sftp_sidebar_side = match ws
            .get("sftp_sidebar_side")
            .and_then(Value::as_str)
            .map(str::trim)
        {
            Some("left") => SftpSidebarSide::Left,
            _ => SftpSidebarSide::Right,
        };
        if let Some(list) = ws
            .get("bottom_bar_visible_sessions")
            .and_then(Value::as_sequence)
        {
            settings.bottom_bar_visible_sessions = list
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_string)
                .collect();
        }
        // `restore_layout: false` means: keep app settings but start from
        // default bottom-bar geometry instead of the last saved size.
        // The default terminal and open-session list are not geometry, so they
        // are preserved.
        if !settings.restore_layout {
            let default_profile = settings.layout.default_profile.clone();
            let open_profiles = settings.layout.open_profiles.clone();
            settings.layout = WorkspaceLayout {
                default_profile,
                open_profiles,
                ..Default::default()
            };
        }
    }

    if let Some(logging) = value.get("logging") {
        settings.highlights = match logging.get("highlights") {
            Some(_) => parse_highlights_value(logging.get("highlights")),
            None => default_highlight_rules(),
        };
        settings.highlights_enabled = logging
            .get("highlights_enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        settings.session_logging_enabled = logging
            .get("sessions")
            .and_then(|sessions| sessions.get("feature_enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        settings.highlight_groups = parse_highlight_groups_value(
            logging.get("highlight_groups"),
        );
        let raw_default = logging
            .get("highlight_default_group")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        settings.highlight_default_group = if raw_default.is_empty()
            || raw_default == rabby_logging::DEFAULT_HIGHLIGHT_GROUP
            || !settings.highlight_groups.contains_key(raw_default)
        {
            rabby_logging::DEFAULT_HIGHLIGHT_GROUP.to_string()
        } else {
            raw_default.to_string()
        };
        settings.highlight_default_name = logging
            .get("highlight_default_name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("")
            .to_string();
        settings.highlight_disabled_groups = string_values(logging.get("highlight_disabled_groups"));
        settings.highlight_disabled_sessions = string_values(logging.get("highlight_disabled_sessions"));
        settings.highlight_enabled_profiles = string_values(logging.get("highlight_enabled_profiles"));
        settings.highlight_bindings = parse_string_map(logging.get("highlight_bindings"));
    } else {
        settings.highlights = default_highlight_rules();
        settings.highlights_enabled = false;
        settings.session_logging_enabled = false;
        settings.highlight_groups.clear();
        settings.highlight_default_group =
            rabby_logging::DEFAULT_HIGHLIGHT_GROUP.to_string();
        settings.highlight_default_name.clear();
        settings.highlight_disabled_groups.clear();
        settings.highlight_disabled_sessions.clear();
        settings.highlight_enabled_profiles.clear();
        settings.highlight_bindings.clear();
    }
    if let Some(keymap) = value.get("keymap") {
        settings.keymap_bindings = parse_key_binding_entries(keymap.get("bindings"));
        settings.keymap_disabled_bindings =
            parse_key_binding_entries(keymap.get("disabled_bindings"));
    }
    settings
}

fn parse_key_binding_entries(value: Option<&Value>) -> Vec<(String, String)> {
    value
        .and_then(Value::as_sequence)
        .map(|bindings| {
            bindings
                .iter()
                .filter_map(|item| {
                    let action = item.get("action").and_then(Value::as_str)?.trim();
                    let keys = item.get("keys").and_then(Value::as_str)?.trim();
                    if action.is_empty() || keys.is_empty() {
                        return None;
                    }
                    Some((action.to_string(), keys.to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_string_map(value: Option<&Value>) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    let Some(map) = value.and_then(Value::as_mapping) else {
        return out;
    };
    for (key, val) in map {
        let Some(key) = key.as_str().map(str::trim).filter(|k| !k.is_empty()) else {
            continue;
        };
        let Some(val) = val.as_str().map(str::trim).filter(|v| !v.is_empty()) else {
            continue;
        };
        out.insert(key.to_string(), val.to_string());
    }
    out
}

fn string_values(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_sequence)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn parse_highlights_value(value: Option<&Value>) -> Vec<rabby_logging::HighlightRule> {
    let Some(items) = value.and_then(Value::as_sequence) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| serde_yaml::from_value::<rabby_logging::HighlightRule>(item.clone()).ok())
        .collect()
}

fn parse_highlight_groups_value(
    value: Option<&Value>,
) -> std::collections::BTreeMap<String, rabby_logging::HighlightGroupConfig> {
    let Some(map) = value.and_then(Value::as_mapping) else {
        return std::collections::BTreeMap::new();
    };
    let mut out = std::collections::BTreeMap::new();
    for (id, group) in map {
        let Some(id) = id.as_str() else { continue };
        let Ok(mut cfg) = serde_yaml::from_value::<rabby_logging::HighlightGroupConfig>(
            group.clone(),
        ) else {
            continue;
        };
        if cfg.name.trim().is_empty() {
            cfg.name = id.to_string();
        }
        out.insert(id.to_string(), cfg);
    }
    out
}

/// Parse only `logging.highlights` from a global Profile document (used for
/// hot-reloading the renderer after saves/events). Missing `highlights` uses
/// the default-group rules; an explicit list (including `[]`) is respected.
pub fn parse_global_highlights(yaml: &str) -> Vec<rabby_logging::HighlightRule> {
    let Ok(value) = serde_yaml::from_str::<Value>(yaml) else {
        return Vec::new();
    };
    let highlights = value
        .get("logging")
        .and_then(|logging| logging.get("highlights"));
    match highlights {
        Some(_) => parse_highlights_value(highlights),
        None => default_highlight_rules(),
    }
}

/// Parse a Profile's `appearance` section from YAML text (YAML only).
pub fn parse_appearance(content: &str) -> Appearance {
    let Ok(value) = serde_yaml::from_str::<Value>(content) else {
        return Appearance::default();
    };
    let Some(appearance) = value.get("appearance") else {
        return Appearance::default();
    };
    Appearance {
        theme: appearance.get("theme").and_then(Value::as_str).map(str::to_string),
        font_family: appearance
            .get("font_family")
            .and_then(Value::as_str)
            .map(str::to_string),
        font_size: appearance.get("font_size").and_then(Value::as_f64).map(|v| v as f32),
        line_height: appearance.get("line_height").and_then(Value::as_f64).map(|v| v as f32),
        opacity: appearance.get("opacity").and_then(Value::as_f64).map(|v| v as f32),
        padding: appearance
            .get("padding")
            .and_then(Value::as_u64)
            .and_then(|v| u16::try_from(v).ok())
            .map(f32::from),
    }
}

/// Effective terminal background opacity, clamped to the documented 0.5–1.0 range.
pub fn effective_terminal_opacity(appearance: Option<&Appearance>) -> f32 {
    appearance
        .and_then(|a| a.opacity)
        .filter(|o| o.is_finite())
        .unwrap_or(1.0)
        .clamp(0.5, 1.0)
}

/// Effective terminal inner padding in logical px (0–64, default from ui-kit).
pub fn effective_terminal_padding(appearance: Option<&Appearance>) -> f32 {
    appearance
        .and_then(|a| a.padding)
        .filter(|p| p.is_finite())
        .unwrap_or(layout::TERMINAL_PADDING as f32)
        .clamp(0.0, 64.0)
}

/// Clamp a parsed font size and line height for terminal metrics.
pub fn effective_terminal_font(settings: &GuiSettings, appearance: Option<&Appearance>) -> (String, f32, f32) {
    let family = appearance
        .and_then(|a| a.font_family.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| settings.mono_font.clone());
    let size = appearance
        .and_then(|a| a.font_size)
        .filter(|s| (6.0..=48.0).contains(s))
        .unwrap_or(settings.mono_size)
        .clamp(6.0, 48.0);
    let line_height = appearance
        .and_then(|a| a.line_height)
        .filter(|h| (0.8..=2.5).contains(h))
        .unwrap_or(settings.line_height)
        .clamp(0.8, 2.5);
    (family, size, line_height)
}

// ---------------------------------------------------------------------------
// Conservative line-based patching
// ---------------------------------------------------------------------------

/// Byte/line span `[start, end)` of a top-level mapping block (`key:` at
/// column 0) including its nested lines.
fn block_span(lines: &[&str], key: &str) -> Option<(usize, usize)> {
    let prefix = format!("{key}:");
    let start = lines
        .iter()
        .position(|line| line.starts_with(&prefix) && !line.starts_with('#'))?;
    let mut end = lines.len();
    for (idx, line) in lines.iter().enumerate().skip(start + 1) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if !line.starts_with(' ') && !line.starts_with('\t') {
            end = idx;
            break;
        }
    }
    Some((start, end))
}

fn line_indent(line: &str) -> usize {
    line.chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .count()
}

/// Split a YAML line into its code part and trailing `#` comment (outside
/// quotes). Returns `(line, "")` when there is no comment.
fn split_inline_comment(line: &str) -> (&str, &str) {
    let bytes = line.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, &byte) in bytes.iter().enumerate() {
        if in_double {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if byte == b'\'' {
                in_single = false;
            }
            continue;
        }
        match byte {
            b'"' => in_double = true,
            b'\'' => in_single = true,
            b'#' if idx == 0 || bytes[idx - 1].is_ascii_whitespace() => {
                return (&line[..idx], &line[idx..]);
            }
            _ => {}
        }
    }
    (line, "")
}

/// Insertion index for a missing key inside a block: after the last indented
/// line (content or indented comment), so new keys never land between a
/// following section's header comment and its key, nor after trailing blank
/// lines that separate sections.
fn block_insert_index(lines: &[String], start: usize, end: usize) -> usize {
    let limit = end.min(lines.len());
    let mut last_indented = None;
    for idx in (start + 1)..limit {
        let line = &lines[idx];
        if line.starts_with(' ') || line.starts_with('\t') {
            last_indented = Some(idx);
        }
    }
    match last_indented {
        Some(idx) => idx + 1,
        None => (start + 1).min(limit),
    }
}

/// Replace or insert `child_key: value` inside top-level block `block`.
fn patch_block_value(yaml: &str, block: &str, child_key: &str, value: &str, default_indent: usize) -> String {
    let mut lines: Vec<String> = yaml.lines().map(str::to_string).collect();
    let trailing_newline = yaml.ends_with('\n') || yaml.is_empty();
    let new_line = || format!("{}: {}", child_key, value);

    match block_span(&lines.iter().map(String::as_str).collect::<Vec<_>>(), block) {
        Some((start, end)) => {
            let mut found = None;
            let mut indent = default_indent;
            for (idx, line) in lines.iter().enumerate().take(end).skip(start + 1) {
                let trimmed = line.trim_start();
                if trimmed.starts_with('#') {
                    continue;
                }
                if let Some(rest) = trimmed.strip_prefix(child_key) {
                    if rest.trim_start().starts_with(':') {
                        found = Some(idx);
                        indent = line_indent(line).max(1);
                        break;
                    }
                }
            }
            match found {
                Some(idx) => {
                    let (_, comment) = split_inline_comment(&lines[idx]);
                    let mut replacement = format!(
                        "{}{}: {}",
                        " ".repeat(indent),
                        child_key,
                        value
                    );
                    let comment = comment.trim_end();
                    if !comment.is_empty() {
                        replacement.push(' ');
                        replacement.push_str(comment);
                    }
                    lines[idx] = replacement;
                }
                None => {
                    let insert_at = block_insert_index(&lines, start, end);
                    lines.insert(insert_at, format!("{}{}", " ".repeat(default_indent), new_line()));
                }
            }
        }
        None => {
            if !lines.is_empty() && !lines.last().is_some_and(|l| l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push(format!("{block}:"));
            lines.push(format!("{}{}", " ".repeat(default_indent), new_line()));
        }
    }
    let mut out = lines.join("\n");
    if trailing_newline || !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Update `workspace.bottom_bar_height`, `workspace.bottom_bar_hidden`,
/// `workspace.default_profile` and `workspace.open_profiles` in a
/// `global.yaml` document while preserving all other lines and comments.
pub fn patch_global_workspace(yaml: &str, layout: &WorkspaceLayout) -> String {
    let layout = layout.clone().normalized();
    let mut out = patch_block_value(
        yaml,
        "workspace",
        "bottom_bar_height",
        &layout.bottom_bar_height.to_string(),
        2,
    );
    out = patch_block_value(
        &out,
        "workspace",
        "bottom_bar_hidden",
        if layout.bottom_bar_hidden { "true" } else { "false" },
        2,
    );
    if let Some(default_profile) = layout.default_profile.as_deref().filter(|id| !id.trim().is_empty()) {
        out = patch_block_value(&out, "workspace", "default_profile", default_profile.trim(), 2);
    }
    let list = layout
        .open_profiles
        .iter()
        .map(|id| format!("\"{}\"", id.replace('\\', "\\\\").replace('"', "\\\"")))
        .collect::<Vec<_>>()
        .join(", ");
    out = patch_block_value(
        &out,
        "workspace",
        "open_profiles",
        &format!("[{list}]"),
        2,
    );
    out
}

/// Update `workspace.bottom_bar_visible_sessions` (session ids whose bottom
/// command dock is visible) while preserving comments and other lines.
pub fn patch_workspace_bottom_bar_visible_sessions(yaml: &str, sessions: &[String]) -> String {
    let list = sessions
        .iter()
        .filter(|id| !id.trim().is_empty())
        .map(|id| format!("\"{}\"", id.trim().replace('\\', "\\\\").replace('"', "\\\"")))
        .collect::<Vec<_>>()
        .join(", ");
    patch_block_value(
        yaml,
        "workspace",
        "bottom_bar_visible_sessions",
        &format!("[{list}]"),
        2,
    )
}

/// Update `workspace.restore_sessions` in a `global.yaml` document while
/// preserving comments and other lines.
pub fn patch_workspace_restore_sessions(yaml: &str, restore: bool) -> String {
    patch_block_value(
        yaml,
        "workspace",
        "restore_sessions",
        if restore { "true" } else { "false" },
        2,
    )
}

/// Update `workspace.sftp_sidebar_side` in a `global.yaml` document while
/// preserving comments and other lines.
pub fn patch_workspace_sftp_sidebar_side(yaml: &str, side: SftpSidebarSide) -> String {
    patch_block_value(
        yaml,
        "workspace",
        "sftp_sidebar_side",
        match side {
            SftpSidebarSide::Left => "left",
            SftpSidebarSide::Right => "right",
        },
        2,
    )
}

/// Update `app.theme` in a `global.yaml` document.
pub fn patch_global_theme(yaml: &str, theme: &str) -> String {
    patch_block_value(yaml, "app", "theme", theme, 2)
}

/// Authoritative default `global.yaml` template (matching Core's built-in
/// `global` Profile plus `workspace.restore_sessions`). Comment-free so a
/// "restore default settings" reset never retains stale user comments.
pub fn default_global_template() -> String {
    r#"schema_version: 1
id: global
kind: global
app:
  locale: zh-CN
  theme: graphite-dark
  density: compact
  close_behavior: exit
  exit_daemon_on_gui_close: true
workspace:
  restore_layout: true
  restore_sessions: true
  sftp_sidebar_side: right
logging:
  level: info
"#
    .to_string()
}

/// Update `app.theme` to `theme`, falling back to a minimal global
/// skeleton when the `global` Profile does not exist yet.
pub fn global_template_with_theme(theme: &str) -> String {
    format!(
        r#"schema_version: 1
id: global
kind: global
app:
  theme: {theme}
  close_behavior: exit
  exit_daemon_on_gui_close: true
workspace:
  restore_layout: true
  restore_sessions: true
  sftp_sidebar_side: right
  bottom_bar_height: {bottom}
  bottom_bar_hidden: false
"#,
        theme = theme,
        bottom = layout::BOTTOM_BAR_DEFAULT_HEIGHT
    )
}

#[cfg(test)]
mod tests;
