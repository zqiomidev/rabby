//! Pure parsing and conservative patching of the `global` Profile's GUI
//! settings (`app.*`, `workspace.*`, `status_bar.fields`).
//!
//! Patching edits only the affected lines so comments and unrelated sections
//! survive round-trips. Nothing here performs IO or touches GPUI, so it is
//! unit-tested without the `gpu` feature.

use serde_yaml::Value;
use dotterm_ui_kit::{WorkspaceLayout, layout};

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
    /// `app.editor`: external editor command template for opening Profile files
    /// (`{path}` placeholder, or the file path is appended).
    pub editor: Option<String>,
    pub layout: WorkspaceLayout,
    pub restore_layout: bool,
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
    pub status_bar_fields: Vec<String>,
    /// Highlight rules from `logging.highlights` (default group, docs/08 §5).
    /// Parsed once per global document load; invalid entries are skipped here
    /// and reported by Core Profile diagnostics.
    pub highlights: Vec<dotterm_logging::HighlightRule>,
    /// Master switch for terminal highlighting (`logging.highlights_enabled`).
    pub highlights_enabled: bool,
    /// Named highlight groups from `logging.highlight_groups.<id>`, bound to
    /// non-builtin session (Profile) ids.
    pub highlight_groups: std::collections::BTreeMap<String, dotterm_logging::HighlightGroupConfig>,
    /// Profile group ids whose sessions explicitly disable highlighting.
    pub highlight_disabled_groups: Vec<String>,
    /// Profile ids whose sessions explicitly disable highlighting.
    pub highlight_disabled_sessions: Vec<String>,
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
    ) -> Vec<dotterm_logging::HighlightRule> {
        self.resolve_highlight_rules_for(profile_id, None)
    }

    /// Resolve highlight rules for a Profile id + profile group id.
    pub fn resolve_highlight_rules_for(
        &self,
        profile_id: &str,
        profile_group: Option<&str>,
    ) -> Vec<dotterm_logging::HighlightRule> {
        if !self.highlights_enabled {
            return Vec::new();
        }
        let cfg = dotterm_logging::LoggingConfig {
            highlights_enabled: self.highlights_enabled,
            highlights: self.highlights.clone(),
            highlight_groups: self.highlight_groups.clone(),
            highlight_disabled_groups: self.highlight_disabled_groups.clone(),
            highlight_disabled_sessions: self.highlight_disabled_sessions.clone(),
            ..Default::default()
        };
        cfg.resolve_highlight_rules_for(profile_id, profile_group)
    }
}

impl Default for GuiSettings {
    fn default() -> Self {
        Self {
            theme: None,
            locale: None,
            editor: None,
            layout: WorkspaceLayout::default(),
            restore_layout: true,
            auto_update: false,
            ui_font: DEFAULT_UI_FONT.to_string(),
            mono_font: DEFAULT_MONO_FONT.to_string(),
            cjk_fallback: DEFAULT_CJK_FALLBACKS.iter().map(|s| s.to_string()).collect(),
            ui_size: 13.0,
            mono_size: 13.0,
            line_height: 1.25,
            ligatures: true,
            font_weight: 400,
            font_weight_bold: 700,
            status_bar_fields: Vec::new(),
            highlights: default_highlight_rules(),
            highlights_enabled: true,
            highlight_groups: std::collections::BTreeMap::new(),
            highlight_disabled_groups: Vec::new(),
            highlight_disabled_sessions: Vec::new(),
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
    settings.editor = app
        .and_then(|a| a.get("editor"))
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

    if let Some(fields) = value
        .get("status_bar")
        .and_then(|s| s.get("fields"))
        .and_then(Value::as_sequence)
    {
        settings.status_bar_fields = fields
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
    }
    if let Some(logging) = value.get("logging") {
        settings.highlights = match logging.get("highlights") {
            Some(_) => parse_highlights_value(logging.get("highlights")),
            None => default_highlight_rules(),
        };
        settings.highlights_enabled = logging
            .get("highlights_enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        settings.highlight_groups = parse_highlight_groups_value(
            logging.get("highlight_groups"),
        );
        settings.highlight_disabled_groups = string_values(logging.get("highlight_disabled_groups"));
        settings.highlight_disabled_sessions = string_values(logging.get("highlight_disabled_sessions"));
    } else {
        settings.highlights = default_highlight_rules();
        settings.highlights_enabled = true;
        settings.highlight_groups.clear();
        settings.highlight_disabled_groups.clear();
        settings.highlight_disabled_sessions.clear();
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

fn parse_highlights_value(value: Option<&Value>) -> Vec<dotterm_logging::HighlightRule> {
    let Some(items) = value.and_then(Value::as_sequence) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| serde_yaml::from_value::<dotterm_logging::HighlightRule>(item.clone()).ok())
        .collect()
}

fn parse_highlight_groups_value(
    value: Option<&Value>,
) -> std::collections::BTreeMap<String, dotterm_logging::HighlightGroupConfig> {
    let Some(map) = value.and_then(Value::as_mapping) else {
        return std::collections::BTreeMap::new();
    };
    let mut out = std::collections::BTreeMap::new();
    for (id, group) in map {
        let Some(id) = id.as_str() else { continue };
        let Ok(mut cfg) = serde_yaml::from_value::<dotterm_logging::HighlightGroupConfig>(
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
pub fn parse_global_highlights(yaml: &str) -> Vec<dotterm_logging::HighlightRule> {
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

/// Update `app.theme` in a `global.yaml` document.
pub fn patch_global_theme(yaml: &str, theme: &str) -> String {
    patch_block_value(yaml, "app", "theme", theme, 2)
}

/// Update `app.theme` to `theme`, falling back to a self-documenting skeleton
/// when the `global` Profile does not exist yet. Comments follow the man-style
/// template convention (purpose, required keys, examples, security notes).
pub fn global_template_with_theme(theme: &str) -> String {
    format!(
        r#"# ============================================================================
# Dotterm Global Profile — 全局应用配置（kind: global）
# ============================================================================
# 用途：
#   控制 GUI 语言/主题/字体、工作区布局、快捷键、日志与高亮、对外 MCP Server
#   以及插件授权。保存或热更新后立即生效，无需重启。
# 最小必填：
#   schema_version: 1、id: global、kind: global
# 常用示例：
#   - 切换主题：app.theme（引用 kind: theme 的 Profile id，内置 graphite-dark / paper-light）
#   - 新终端默认 Profile：workspace.default_profile
#   - 终端输出高亮：logging.highlights（正则规则，详见 docs/08-logging.md）
# 安全提醒：
#   密码、Token、passphrase 只能写 secret://<namespace>/<id>/<field>，不要写明文；
#   MCP HTTP Token 通过 mcp_server.http.auth.token_secret 引用，密钥值不写入日志。
# 文档：docs/03-profile-spec.md §5、docs/08-logging.md、docs/06-mcp-server.md
# ============================================================================
schema_version: 1
id: global
kind: global

# ---------------------------------------------------------------------------
# app：界面语言、主题与字体
# ---------------------------------------------------------------------------
app:
  # 界面语言：zh-CN | en-US（缺失时回退系统 locale，再回退 zh-CN）
  # locale: zh-CN
  # 主题 Profile id（kind: theme）；内置：graphite-dark / paper-light
  theme: {theme}
  # 放大模式（默认 1.15 = 115%；整体缩放界面/控件/间距/操作栏，不影响终端字体）
  # 可选：1.0 | 1.1 | 1.15 | 1.25 | 1.5
  # ui_scale: 1.15
  # 终端字体与外观（可选；以下为默认值）：
  # font:
  #   ui_size: 13              # 界面字号（8–20；仅缩放 UI 文字与行高）
  #   mono: JetBrains Mono
  #   mono_size: 13
  #   line_height: 1.25
  #   ligatures: true
  #   font_weight: 400
  #   font_weight_bold: 700
  # terminal:
  #   scroll_on_input: true
  #   scroll_on_output: true
  #   cursor_shape: block
  #   cursor_blink: true

# ---------------------------------------------------------------------------
# workspace：GUI 布局持久化（底部命令栏 / 默认终端 / 打开会话）
# ---------------------------------------------------------------------------
workspace:
  # 启动时是否恢复上次底栏尺寸；false 时保留默认终端与打开会话列表
  restore_layout: true
  # 底部命令栏高度（96–320）与隐藏/折叠状态
  bottom_bar_height: {bottom}
  bottom_bar_hidden: false
  # 默认终端 Profile id：启动自动打开，顶部 + 也新建它（缺省回退 local-default）
  # default_profile: local-default
  # 当前打开的会话 Profile 列表（按标签顺序；重启后附着/重连恢复）
  # open_profiles: [local-default]

# ---------------------------------------------------------------------------
# 其他可选配置段（未写时继承内置默认；按需在下方追加）
# ---------------------------------------------------------------------------
# keymap：覆盖/禁用内置快捷键（动作名见 docs/03 §5 与 keymap.rs）
#   keymap:
#     preset: default
#     bindings:
#       - action: profile.open
#         keys: Ctrl+Shift+P
#       - action: terminal.copy
#         keys: Alt+C
#     disabled_bindings:          # 禁用内置默认键位（与 bindings 同结构）
#       - action: surface.switch_1
#         keys: Alt+1
#
# logging：日志轮转与正则高亮（详见 docs/08-logging.md）
#   logging:
#     level: info               # trace | debug | info | warn | error
#     terminal_input: false     # 记录终端输入（可能包含密码，默认 false）
#     environment: false
#     timezone: local           # local | utc
#     app:
#       enabled: true
#       format: text            # text | jsonl
#     sessions:
#       enabled: false          # 会话录制（可能记录敏感输出，默认关闭）
#       format: raw             # raw | text | jsonl
#     highlights:
#       - id: errors
#         pattern: '(?i)\b(ERROR|FATAL|panic)\b'
#         scope: terminal_output  # terminal_output | app_log | both
#         style: {{ fg: '#FF6B6B', bold: true }}
#         priority: 100
#
# mcp_server：对外 MCP Server 传输/认证/工具权限（详见 docs/06-mcp-server.md）
#   mcp_server:
#     enabled: true
#     transports: [stdio]       # stdio | streamable-http
#     http:
#       bind: 127.0.0.1:8787    # 默认仅 loopback；非 loopback 必须配置 token
#       auth:
#         token_secret: secret://mcp/server/token
#     permissions:
#       default: allow          # allow | deny
#       tools:
#         allow: []             # 非空时仅允许列出的工具
#         deny: []              # 永远拒绝，优先级高于 allow；密钥读取硬禁止
#
# plugins：WASM 默认资源限制与插件启用授权（默认关闭、默认拒绝；详见 docs/10-plugin-sdk.md）
#   plugins:
#     wasm:
#       timeout_ms: 5000
#       max_memory_bytes: 16777216
#       max_fuel: 500000000
#     entries:
#       com.example.notifier:
#         enabled: true
#         operations: [session.list, session.read, hooks.subscribe]
#         events: [session.opened, session.state_changed]
"#,
        theme = theme,
        bottom = layout::BOTTOM_BAR_DEFAULT_HEIGHT
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const GLOBAL: &str = r#"schema_version: 1
id: global
kind: global
# keep this comment
app:
  locale: zh-CN
  theme: graphite-dark
  font:
    ui: Inter
    mono: Cascadia Code
    cjk_fallback:
      - Microsoft YaHei
    ui_size: 14
    mono_size: 15
    line_height: 1.4
    ligatures: true
workspace:
  restore_layout: true
  bottom_bar_height: 96
status_bar:
  fields:
    - profile
    - shell
keymap:
  preset: default
  bindings:
    - action: profile.open
      keys: Ctrl+Shift+O
    - action: terminal.copy
      keys: Alt+C
  disabled_bindings:
    - action: surface.switch_1
      keys: Alt+1
"#;

    #[test]
    fn parses_global_settings_with_defaults() {
        let s = parse_global_settings(GLOBAL);
        assert_eq!(s.theme.as_deref(), Some("graphite-dark"));
        assert_eq!(s.ui_font, "Inter");
        assert_eq!(s.mono_font, "Cascadia Code");
        assert_eq!(s.cjk_fallback, vec!["Microsoft YaHei".to_string()]);
        assert_eq!(s.ui_size, 14.0);
        assert_eq!(s.mono_size, 15.0);
        assert!((s.line_height - 1.4).abs() < 1e-6);
        assert!(s.ligatures);
        assert_eq!(s.layout.bottom_bar_height, 96);
        assert!(!s.layout.bottom_bar_hidden);
        assert!(s.restore_layout);
        assert_eq!(s.status_bar_fields, vec!["profile", "shell"]);
        assert_eq!(
            s.keymap_bindings,
            vec![
                ("profile.open".to_string(), "Ctrl+Shift+O".to_string()),
                ("terminal.copy".to_string(), "Alt+C".to_string()),
            ]
        );
        assert_eq!(
            s.keymap_disabled_bindings,
            vec![("surface.switch_1".to_string(), "Alt+1".to_string())]
        );

        let fallbacks = s.terminal_font_fallbacks();
        assert!(fallbacks.contains(&"Microsoft YaHei".to_string()));
        assert!(!fallbacks.contains(&"Cascadia Code".to_string()));

        let empty = parse_global_settings(": not yaml : [");
        assert_eq!(empty, GuiSettings::default());
        assert_eq!(empty.mono_font, DEFAULT_MONO_FONT);

        // `restore_layout: false` drops saved geometry but keeps other settings.
        let no_restore = "app:\n  theme: paper-light\n  font:\n    mono: Consolas\nworkspace:\n  restore_layout: false\n  bottom_bar_height: 200\n  bottom_bar_hidden: true\n  default_profile: gui-local\n  open_profiles: [gui-local, gui-second]\n";
        let parsed = parse_global_settings(no_restore);
        assert!(!parsed.restore_layout);
        assert_eq!(parsed.theme.as_deref(), Some("paper-light"));
        assert_eq!(parsed.mono_font, "Consolas");
        assert_eq!(parsed.layout.default_profile.as_deref(), Some("gui-local"));
        assert_eq!(
            parsed.layout.open_profiles,
            vec!["gui-local".to_string(), "gui-second".to_string()]
        );
        assert_eq!(parsed.layout.bottom_bar_height, 108);
        assert!(!parsed.layout.bottom_bar_hidden);
        // Ligatures are opt-out via app.font.ligatures.
        let no_liga = parse_global_settings("app:\n  font:\n    ligatures: false\n");
        assert!(!no_liga.ligatures);
    }

    #[test]
    fn parses_app_editor_command_template() {
        let parsed = parse_global_settings(
            "app:\n  editor: '\"C:\\Program Files\\Code\\code.exe\" -g {path}'\n",
        );
        assert_eq!(
            parsed.editor.as_deref(),
            Some("\"C:\\Program Files\\Code\\code.exe\" -g {path}")
        );
        let fallback = parse_global_settings("app:\n  editor: \"  \"\n  locale: zh-CN\n");
        assert_eq!(fallback.editor, None);
        // Unknown fields remain compatible (ignored) and do not break parsing.
        let unknown = parse_global_settings("app:\n  editor: vim\n  future_flag: true\n");
        assert_eq!(unknown.editor.as_deref(), Some("vim"));
    }

    #[test]
    fn parses_app_locale_for_runtime_i18n() {
        let parsed = parse_global_settings("app:\n  locale: en-US\n");
        assert_eq!(parsed.locale.as_deref(), Some("en-US"));
        let defaulted = parse_global_settings("app:\n  theme: graphite-dark\n");
        assert_eq!(defaulted.locale, None);
        assert_eq!(crate::i18n::resolve_locale(parsed.locale.as_deref()), "en-US");
        assert_eq!(
            crate::i18n::normalize_locale(parsed.locale.as_deref().unwrap()),
            Some("en-US")
        );
    }

    #[test]
    fn parses_appearance_from_yaml_only() {
        let yaml = "appearance:\n  theme: paper-light\n  font_family: Consolas\n  font_size: 15\n  line_height: 1.3\n  opacity: 0.8\n  padding: 20\n";
        let a = parse_appearance(yaml);
        assert_eq!(a.theme.as_deref(), Some("paper-light"));
        assert_eq!(a.font_family.as_deref(), Some("Consolas"));
        assert_eq!(a.font_size, Some(15.0));
        assert_eq!(a.line_height, Some(1.3));
        assert_eq!(a.opacity, Some(0.8));
        assert_eq!(a.padding, Some(20.0));
        assert_eq!(effective_terminal_opacity(Some(&a)), 0.8);
        assert_eq!(effective_terminal_padding(Some(&a)), 20.0);
        // Out-of-range values clamp; missing values fall back to defaults.
        let low = Appearance { opacity: Some(0.1), padding: Some(999.0), ..Default::default() };
        assert_eq!(effective_terminal_opacity(Some(&low)), 0.5);
        assert_eq!(effective_terminal_padding(Some(&low)), 64.0);
        assert_eq!(effective_terminal_opacity(None), 1.0);
        assert_eq!(effective_terminal_padding(None), layout::TERMINAL_PADDING as f32);

        // TOML is no longer supported on the GUI side: it parses as unknown.
        let toml_text = "id = \"dev\"\n[appearance]\ntheme = \"paper-light\"\nfont_size = 14\n";
        assert_eq!(parse_appearance(toml_text), Appearance::default());

        let settings = GuiSettings { mono_size: 13.0, line_height: 1.25, ..Default::default() };
        let (family, size, lh) = effective_terminal_font(&settings, Some(&a));
        assert_eq!(family, "Consolas");
        assert_eq!(size, 15.0);
        assert_eq!(lh, 1.3);

        let (family, size, lh) = effective_terminal_font(&settings, None);
        assert_eq!(family, DEFAULT_MONO_FONT);
        assert_eq!(size, 13.0);
        assert_eq!(lh, 1.25);
    }

    #[test]
    fn patch_workspace_updates_existing_keys_and_preserves_rest() {
        let layout = WorkspaceLayout {
            bottom_bar_height: 180,
            bottom_bar_hidden: true,
            default_profile: Some("gui-local".into()),
            open_profiles: vec!["gui-local".into(), "gui-second".into()],
        };
        let patched = patch_global_workspace(GLOBAL, &layout);
        assert!(patched.contains("# keep this comment"));
        assert!(patched.contains("  bottom_bar_height: 180"));
        assert!(patched.contains("  bottom_bar_hidden: true"));
        assert!(patched.contains("  default_profile: gui-local"));
        assert!(patched.contains("  open_profiles: [\"gui-local\", \"gui-second\"]"));
        assert!(!patched.contains("bottom_bar_height: 96"));
        assert!(patched.contains("  restore_layout: true"));
        assert!(patched.contains("theme: graphite-dark"));

        let parsed = parse_global_settings(&patched);
        assert_eq!(parsed.layout, layout);
        // Round-trip is stable.
        assert_eq!(patch_global_workspace(&patched, &layout), patched);

        // Hidden flag can be cleared again and missing field defaults to false.
        let visible = WorkspaceLayout { bottom_bar_hidden: false, ..layout };
        let patched = patch_global_workspace(&patched, &visible);
        assert!(patched.contains("  bottom_bar_hidden: false"));
        assert!(!parse_global_settings(&patched).layout.bottom_bar_hidden);
    }

    #[test]
    fn patch_workspace_inserts_missing_block_or_keys() {
        let layout = WorkspaceLayout {
            bottom_bar_height: 10,
            bottom_bar_hidden: true,
            default_profile: None,
            open_profiles: Vec::new(),
        };
        let patched = patch_global_workspace("id: global\napp:\n  theme: paper-light\n", &layout);
        assert!(patched.contains("workspace:"));
        assert!(patched.contains("  bottom_bar_height: 96"));
        assert!(patched.contains("  bottom_bar_hidden: true"));
        assert!(!patched.contains("default_profile"));
        assert!(patched.starts_with("id: global\napp:\n  theme: paper-light"));

        // Existing block missing the bottom keys gets them inserted.
        let existing = "workspace:\n  restore_layout: true\nother:\n  x: 1\n";
        let layout = WorkspaceLayout::default();
        let patched = patch_global_workspace(existing, &layout);
        let parsed = parse_global_settings(&patched);
        assert_eq!(parsed.layout.bottom_bar_height, 108);
        assert!(!parsed.layout.bottom_bar_hidden);
        assert!(patched.contains("bottom_bar_hidden: false"));
        assert!(patched.contains("other:\n  x: 1"));
    }

    #[test]
    fn patch_theme_replaces_app_theme_only() {
        let patched = patch_global_theme(GLOBAL, "paper-light");
        assert!(patched.contains("  theme: paper-light"));
        assert!(patched.contains("  locale: zh-CN"));
        assert!(patched.contains("workspace:"));
        assert_eq!(parse_global_settings(&patched).theme.as_deref(), Some("paper-light"));

        let created = patch_global_theme("id: global\napp:\n  locale: zh-CN\n", "paper-light");
        assert!(created.contains("  theme: paper-light"));
        let template = global_template_with_theme("graphite-dark");
        assert_eq!(parse_global_settings(&template).theme.as_deref(), Some("graphite-dark"));
    }

    #[test]
    fn patch_workspace_preserves_comments_and_inserts_before_next_section_comment() {
        let yaml = r#"# header doc
schema_version: 1
id: global
kind: global
app:
  theme: graphite-dark # keep trailing theme comment
workspace:
  bottom_bar_height: 96 # keep height comment
  restore_layout: true # keep layout comment

# status_bar section comment must stay right above status_bar
status_bar:
  fields: [profile]

# logging comment
logging:
  level: info
"#;
        let layout = WorkspaceLayout {
            bottom_bar_height: 140,
            bottom_bar_hidden: true,
            default_profile: Some("local-default".into()),
            open_profiles: vec!["local-default".into()],
        };
        let patched = patch_global_workspace(yaml, &layout);
        // Every original comment (header, trailing and section header) survives.
        for comment in [
            "# header doc",
            "# keep trailing theme comment",
            "# keep height comment",
            "# keep layout comment",
            "# status_bar section comment must stay right above status_bar",
            "# logging comment",
        ] {
            assert!(patched.contains(comment), "missing comment {comment}:\n{patched}");
        }
        // Inline comments stay on the patched keys.
        assert!(patched.contains("  bottom_bar_height: 140 # keep height comment"), "{patched}");
        // Inserted keys stay inside `workspace:` before the blank line/comment
        // that precedes `status_bar:` (not after the section comment).
        let status_comment_idx = patched.find("# status_bar section comment").unwrap();
        let default_profile_idx = patched.find("default_profile: local-default").unwrap();
        let open_profiles_idx = patched.find("open_profiles: [\"local-default\"]").unwrap();
        let status_bar_idx = patched.find("status_bar:").unwrap();
        assert!(default_profile_idx < status_comment_idx, "{patched}");
        assert!(open_profiles_idx < status_comment_idx, "{patched}");
        assert!(status_comment_idx < status_bar_idx, "{patched}");
        // Output is still valid YAML and parses back to the requested layout.
        let parsed = parse_global_settings(&patched);
        assert_eq!(parsed.layout.bottom_bar_height, 140);
        assert!(parsed.layout.bottom_bar_hidden);
        assert_eq!(parsed.layout.default_profile.as_deref(), Some("local-default"));
        assert_eq!(parsed.layout.open_profiles, vec!["local-default".to_string()]);
        assert_eq!(parsed.theme.as_deref(), Some("graphite-dark"));

        // Theme patch keeps the trailing comment on the replaced line.
        let theme_patched = patch_global_theme(&patched, "paper-light");
        assert!(theme_patched.contains("  theme: paper-light # keep trailing theme comment"), "{theme_patched}");
        assert!(theme_patched.contains("# header doc"));
        assert!(theme_patched.contains("# logging comment"));
    }

    #[test]
    fn theme_and_global_templates_are_self_documenting_and_valid() {
        let template = global_template_with_theme("graphite-dark");
        assert!(template.contains("# 用途："));
        assert!(template.contains("# 最小必填："));
        assert!(template.contains("# 安全提醒："));
        assert!(template.contains("theme: graphite-dark"));
        let parsed = parse_global_settings(&template);
        assert_eq!(parsed.theme.as_deref(), Some("graphite-dark"));
        let report = dotterm_profile::validate_text(
            &template,
            dotterm_profile::Format::Yaml,
            "global.yaml",
            &dotterm_profile::SemanticContext::default(),
        );
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        // Patching the template keeps all documentation comments intact.
        let layout = WorkspaceLayout {
            bottom_bar_height: 160,
            bottom_bar_hidden: true,
            default_profile: Some("local-default".into()),
            open_profiles: vec!["local-default".into()],
        };
        let patched = patch_global_workspace(&template, &layout);
        let patched = patch_global_theme(&patched, "paper-light");
        assert!(patched.contains("# 用途："));
        assert!(patched.contains("# 安全提醒："));
        assert!(patched.contains("# 其他可选配置段"));
        let reparsed = parse_global_settings(&patched);
        assert_eq!(reparsed.theme.as_deref(), Some("paper-light"));
        assert_eq!(reparsed.layout, layout);
    }

    #[test]
    fn parses_highlight_rules_from_logging_and_skips_malformed_entries() {
        let yaml = r##"schema_version: 1
id: global
kind: global
logging:
  highlights:
    - id: errors
      pattern: '(?i)\bERROR\b'
      scope: terminal_output
      style: { fg: "#FF6B6B", bold: true }
      priority: 100
    - id: warnings
      pattern: 'WARN'
      scope: app_log
    - pattern: 'missing-id'
    - id: bad-yaml-type
      pattern: 42
"##;
        let settings = parse_global_settings(yaml);
        assert_eq!(settings.highlights.len(), 2);
        assert_eq!(settings.highlights[0].id, "errors");
        assert_eq!(settings.highlights[0].priority, 100);
        assert_eq!(
            settings.highlights[1].scope,
            dotterm_logging::HighlightScope::AppLog
        );
        // Standalone helper returns the same rules for hot reload.
        assert_eq!(parse_global_highlights(yaml), settings.highlights);
        assert!(parse_global_highlights(": not yaml : [").is_empty());
        let defaults = parse_global_settings(GLOBAL);
        assert!(defaults.highlights.iter().any(|rule| rule.id == "error"));
        assert!(defaults.highlights.iter().any(|rule| rule.id == "timestamp"));
        // An explicit empty list is respected (user cleared the default group).
        let cleared = "logging:\n  highlights: []\n";
        assert!(parse_global_settings(cleared).highlights.is_empty());
        assert!(parse_global_highlights(cleared).is_empty());
    }

    #[test]
    fn highlight_group_bindings_and_disabled_overrides_resolve() {
        let yaml = r#"schema_version: 1
id: global
kind: global
logging:
  highlights:
    - id: default
      pattern: DEFAULT
  highlight_groups:
    prod:
      name: Prod
      groups: [prod-group]
      rules:
        - id: prod
          pattern: PROD
  highlight_disabled_groups: [quiet-group]
  highlight_disabled_sessions: [web-app]
"#;
        let settings = parse_global_settings(yaml);
        assert!(settings
            .resolve_highlight_rules_for("web-app", Some("prod-group"))
            .is_empty());
        assert_eq!(
            settings.resolve_highlight_rules_for("plain", Some("prod-group"))[0].id,
            "prod"
        );
        assert!(settings
            .resolve_highlight_rules_for("plain", Some("quiet-group"))
            .is_empty());
        assert_eq!(
            settings.resolve_highlight_rules_for("plain", None)[0].id,
            "default"
        );
    }

}
