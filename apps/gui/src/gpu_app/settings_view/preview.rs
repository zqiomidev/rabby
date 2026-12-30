//! Settings view rendering — preview.

use super::*;
use std::cell::RefCell;
use crate::terminal_element::{TerminalMetrics, TerminalMetricsCache};
use crate::terminal_layout::{terminal_font_spec, TerminalFontSpec};
use crate::workspace_config::Appearance;

std::thread_local! {
    /// Font metrics cache for the live preview keyed by `(TerminalFontSpec,
    /// scale)`; bounded and invalidated automatically by key changes (PERF-12).
    static PREVIEW_METRICS_CACHE: RefCell<TerminalMetricsCache> =
        RefCell::new(TerminalMetricsCache::new());
}

// Terminal previews / theme swatches
// ---------------------------------------------------------------------------

/// Preview typography is resolved from the same terminal font spec and GPUI
/// text-system measurement as the terminal surface (resolved monospace family,
/// CJK/emoji fallbacks, ligatures, weights and shaped cell/line metrics).
pub(super) struct PreviewStyle {
    font: gpui::Font,
    font_size: f32,
    line_height: f32,
    cell_width: f32,
    font_weight: u32,
    font_weight_bold: u32,
    cursor_shape: CursorShapePref,
    cursor_blink: bool,
    cursor_blink_visible: bool,
    bg: gpui::Rgba,
    fg: gpui::Rgba,
    prompt: gpui::Rgba,
    green: gpui::Rgba,
    yellow: gpui::Rgba,
    cyan: gpui::Rgba,
    magenta: gpui::Rgba,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreviewColor {
    Foreground,
    Prompt,
    Green,
    Yellow,
    Cyan,
    Magenta,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PreviewSegment {
    text: String,
    color: PreviewColor,
    bold: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PreviewLine {
    segments: Vec<PreviewSegment>,
}

/// Fixed sample line that exercises CJK + symbol + emoji fallback glyphs and
/// ligature-capable sequences (`=>`, `!=`) in every UI locale.
const FALLBACK_SAMPLE: &str = "中文 符号 → => != ★ 日本語 🚀 🎉";
/// Total rendered preview lines (five sample lines + prompt/cursor line).
pub(super) const FONT_PREVIEW_LINES: usize = 6;

fn preview_segment(text: impl Into<String>, color: PreviewColor, bold: bool) -> PreviewSegment {
    PreviewSegment { text: text.into(), color, bold }
}

/// Pure sample model: normal-weight command/metadata/locale lines contrast
/// with bold username/filenames/prompt, ANSI colors cover green/yellow/cyan/
/// magenta and the locale sample comes from i18n (`preview_sample_locale`).
fn font_preview_lines(locale_sample: &str) -> Vec<PreviewLine> {
    vec![
        PreviewLine {
            segments: vec![
                preview_segment("john@doe-pc", PreviewColor::Green, true),
                preview_segment("$ ", PreviewColor::Foreground, false),
                preview_segment("ls -la", PreviewColor::Foreground, false),
            ],
        },
        PreviewLine {
            segments: vec![
                preview_segment("-rw-r--r-- 1 root 4.0K ", PreviewColor::Foreground, false),
                preview_segment("Documents", PreviewColor::Yellow, true),
                preview_segment("  ", PreviewColor::Foreground, false),
                preview_segment("Downloads", PreviewColor::Green, true),
            ],
        },
        PreviewLine {
            segments: vec![
                preview_segment("drwxr-xr-x 2 root 4.0K ", PreviewColor::Foreground, false),
                preview_segment("Music", PreviewColor::Cyan, true),
                preview_segment("  ", PreviewColor::Foreground, false),
                preview_segment("Pictures", PreviewColor::Magenta, true),
            ],
        },
        PreviewLine { segments: vec![preview_segment(locale_sample, PreviewColor::Foreground, false)] },
        PreviewLine {
            segments: vec![preview_segment(FALLBACK_SAMPLE, PreviewColor::Foreground, false)],
        },
        PreviewLine {
            segments: vec![preview_segment("> ", PreviewColor::Prompt, true)],
        },
    ]
}

/// Map a preview run to the configured normal/bold weight (clamped 100–900).
/// Fonts without the matching weight face render what the font provides; the
/// preview never fabricates a synthetic weight.
fn preview_font_weight(bold: bool, normal_weight: u32, bold_weight: u32) -> gpui::FontWeight {
    let weight = if bold { bold_weight } else { normal_weight };
    gpui::FontWeight(weight.clamp(100, 900) as f32)
}

fn preview_weight_value(weight: gpui::FontWeight) -> u32 {
    weight.0.round().clamp(100.0, 900.0) as u32
}

impl PreviewStyle {
    fn from_metrics(
        metrics: &TerminalMetrics,
        cursor_shape: CursorShapePref,
        cursor_blink: bool,
        cursor_blink_visible: bool,
        theme: &rabby_theme::ResolvedTheme,
    ) -> Self {
        Self {
            font: metrics.font.clone(),
            font_size: f32::from(metrics.font_size),
            line_height: f32::from(metrics.line_height).max(2.0),
            cell_width: f32::from(metrics.cell_width).max(2.0),
            font_weight: preview_weight_value(metrics.font.weight),
            font_weight_bold: preview_weight_value(metrics.bold_weight),
            cursor_shape,
            cursor_blink,
            cursor_blink_visible,
            bg: to_gpui(theme.token(TokenKey::BgTerminal)),
            fg: to_gpui(theme.token(TokenKey::TextPrimary)),
            prompt: to_gpui(theme.token(TokenKey::AccentPrimary)),
            green: to_gpui(theme.ansi.green),
            yellow: to_gpui(theme.ansi.yellow),
            cyan: to_gpui(theme.ansi.cyan),
            magenta: to_gpui(theme.ansi.magenta),
        }
    }

    fn color(&self, color: PreviewColor) -> gpui::Rgba {
        match color {
            PreviewColor::Foreground => self.fg,
            PreviewColor::Prompt => self.prompt,
            PreviewColor::Green => self.green,
            PreviewColor::Yellow => self.yellow,
            PreviewColor::Cyan => self.cyan,
            PreviewColor::Magenta => self.magenta,
        }
    }
}

fn preview_segment_el(segment: &PreviewSegment, style: &PreviewStyle) -> gpui::Div {
    div()
        .flex_shrink_0()
        .text_size(px(style.font_size))
        .text_color(style.color(segment.color))
        .font_weight(preview_font_weight(
            segment.bold,
            style.font_weight,
            style.font_weight_bold,
        ))
        .whitespace_nowrap()
        .child(SharedString::from(segment.text.clone()))
}

fn preview_cursor(style: &PreviewStyle, cell_w: f32, line_h: f32) -> AnyElement {
    let (cursor_dx, cursor_dy, cursor_w, cursor_h) =
        cursor_rect(style.cursor_shape, cell_w, line_h);
    let cursor_visible = !style.cursor_blink || style.cursor_blink_visible;
    if cursor_visible {
        div()
            .relative()
            .w(px(cell_w))
            .h(px(line_h))
            .flex_shrink_0()
            .child(
                div()
                    .absolute()
                    .left(px(cursor_dx))
                    .top(px(cursor_dy))
                    .w(px(cursor_w))
                    .h(px(cursor_h))
                    .bg(style.prompt)
                    .into_any_element(),
            )
            .into_any_element()
    } else {
        div().w(px(cell_w)).h(px(line_h)).flex_shrink_0().into_any_element()
    }
}

pub(super) fn render_preview(style: &PreviewStyle, p: &Palette) -> AnyElement {
    let line_h = style.line_height.max(2.0);
    let line_height_px = px(line_h);
    let cell_w = style.cell_width.max(2.0);
    let lines = font_preview_lines(&t("settings.appearance.preview_sample_locale"));
    debug_assert_eq!(lines.len(), FONT_PREVIEW_LINES);
    let last_index = lines.len().saturating_sub(1);
    let mut cursor_slot = Some(preview_cursor(style, cell_w, line_h));
    let mut surface = div()
        .flex()
        .flex_col()
        .w_full()
        .rounded(p.metric_rem(MetricsKey::RadiusMd))
        .p(p.metric_rem(MetricsKey::PreviewPadding))
        .bg(style.bg)
        .text_color(style.fg)
        .font(style.font.clone())
        .text_size(px(style.font_size))
        .line_height(line_height_px)
        .whitespace_nowrap()
        .overflow_hidden();
    for (index, line) in lines.iter().enumerate() {
        let mut row = div()
            .flex()
            .items_center()
            .h(px(line_h))
            .w_full()
            .flex_shrink_0()
            .whitespace_nowrap();
        for segment in &line.segments {
            row = row.child(preview_segment_el(segment, style));
        }
        if index == last_index {
            if let Some(cursor) = cursor_slot.take() {
                row = row.child(cursor);
            }
        }
        surface = surface.child(row);
    }
    surface.into_any_element()
}

/// Build the preview font spec through the shared terminal resolver so the
/// preview and terminal surface never diverge.
pub(super) fn preview_font_spec(
    settings: &GuiSettings,
    appearance: Option<&Appearance>,
) -> TerminalFontSpec {
    terminal_font_spec(settings, appearance)
}

/// Measure (or reuse cached) terminal metrics for preview surfaces, keyed by
/// `(TerminalFontSpec, scale)` so repeated timer-driven repaints and theme
/// previews do not re-measure fonts.
pub(super) fn cached_terminal_metrics(
    window: &Window,
    spec: &TerminalFontSpec,
) -> TerminalMetrics {
    PREVIEW_METRICS_CACHE.with(|cache| cache.borrow_mut().get_or_measure(window, spec))
}

pub(super) fn render_font_preview(
    settings: &GuiSettings,
    appearance: Option<&Appearance>,
    cursor_shape: CursorShapePref,
    cursor_blink: bool,
    cursor_blink_visible: bool,
    theme: &rabby_theme::ResolvedTheme,
    window: &Window,
    p: &Palette,
) -> AnyElement {
    let spec = preview_font_spec(settings, appearance);
    let metrics = cached_terminal_metrics(window, &spec);
    let style = PreviewStyle::from_metrics(
        &metrics,
        cursor_shape,
        cursor_blink,
        cursor_blink_visible,
        theme,
    );
    let summary = t_args(
        "settings.appearance.preview_summary",
        &[
            ("family", style.font.family.to_string()),
            ("size", format_float(style.font_size)),
            ("weight", style.font_weight.to_string()),
            ("bold", style.font_weight_bold.to_string()),
            ("line_height", format_float(spec.line_height_ratio)),
        ],
    );
    div()
        .flex()
        .flex_col()
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .w_full()
        .child(
            div()
                .w_full()
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                .text_color(p.text_secondary)
                .whitespace_nowrap()
                .child(SharedString::from(summary)),
        )
        .child(render_preview(&style, p))
        .into_any_element()
}

pub(super) fn render_theme_preview(
    metrics: &TerminalMetrics,
    theme: &rabby_theme::ResolvedTheme,
    cursor_shape: CursorShapePref,
    p: &Palette,
) -> AnyElement {
    let style = PreviewStyle::from_metrics(metrics, cursor_shape, false, true, theme);
    render_preview(&style, p)
}

pub(super) fn render_theme_swatches(theme: &rabby_theme::ResolvedTheme, p: &Palette) -> AnyElement {
    let colors = [
        theme.ansi.black,
        theme.ansi.red,
        theme.ansi.green,
        theme.ansi.yellow,
        theme.ansi.blue,
        theme.ansi.magenta,
        theme.ansi.cyan,
        theme.ansi.white,
        theme.ansi.bright_black,
        theme.ansi.bright_red,
        theme.ansi.bright_green,
        theme.ansi.bright_yellow,
        theme.ansi.bright_blue,
        theme.ansi.bright_magenta,
        theme.ansi.bright_cyan,
        theme.ansi.bright_white,
    ];
    div()
        .flex()
        .flex_wrap()
        .gap(p.metric_rem(MetricsKey::SpaceXxs))
        .w(p.metric_rem(MetricsKey::ControlWidthNumeric))
        .children(colors.into_iter().map(|color| {
            div()
                .w(p.metric_rem(MetricsKey::SpaceSm))
                .h(p.metric_rem(MetricsKey::SpaceSm))
                .rounded_full()
                .bg(to_gpui(color))
                .into_any_element()
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{apply_locale, t, test_locale_guard};
    use crate::workspace_config::GuiSettings;

    fn preview_settings() -> GuiSettings {
        GuiSettings {
            mono_font: "Consolas".into(),
            cjk_fallback: vec!["Microsoft YaHei UI".into(), "SimSun".into()],
            mono_size: 14.0,
            line_height: 1.4,
            ligatures: false,
            font_weight: 500,
            font_weight_bold: 800,
            ..Default::default()
        }
    }

    #[test]
    fn preview_font_spec_matches_terminal_font_spec() {
        let settings = preview_settings();
        let appearance = Appearance {
            font_family: Some("Cascadia Mono".into()),
            font_size: Some(16.0),
            line_height: Some(1.5),
            ..Default::default()
        };
        for appearance in [None, Some(&appearance)] {
            let preview = preview_font_spec(&settings, appearance);
            let terminal = crate::terminal_layout::terminal_font_spec(&settings, appearance);
            assert_eq!(preview, terminal, "preview/terminal font spec must match");
            assert_eq!(preview.family, if appearance.is_some() { "Cascadia Mono" } else { "Consolas" });
            assert_eq!(preview.size, if appearance.is_some() { 16.0 } else { 14.0 });
            assert_eq!(preview.line_height_ratio, if appearance.is_some() { 1.5 } else { 1.4 });
            assert_eq!(preview.ligatures, false);
            assert_eq!(preview.font_weight, 500);
            assert_eq!(preview.font_weight_bold, 800);
            // Fallbacks include default mono/CJK/emoji chains and never repeat the primary family.
            assert!(preview.fallbacks.contains(&"Cascadia Code".to_string()));
            assert!(preview.fallbacks.contains(&"Microsoft YaHei UI".to_string()));
            assert!(preview.fallbacks.contains(&"Segoe UI Emoji".to_string()));
            assert!(!preview.fallbacks.contains(&preview.family));
        }

        // GuiApp::terminal_font_spec() delegates to the same shared resolver.
        let mut app = GuiApp::new();
        app.settings = settings;
        assert_eq!(preview_font_spec(&app.settings, None), app.terminal_font_spec());
        let appearance = Appearance {
            font_family: Some("Consolas".into()),
            font_size: Some(15.0),
            line_height: Some(1.25),
            ..Default::default()
        };
        assert_eq!(
            preview_font_spec(&app.settings, Some(&appearance)),
            crate::terminal_layout::terminal_font_spec(&app.settings, Some(&appearance))
        );
    }

    #[test]
    fn preview_font_weight_maps_normal_and_bold_runs() {
        let normal = preview_font_weight(false, 400, 700);
        let bold = preview_font_weight(true, 400, 700);
        assert_eq!(normal, gpui::FontWeight(400.0));
        assert_eq!(bold, gpui::FontWeight(700.0));
        assert_eq!(preview_font_weight(false, 500, 800), gpui::FontWeight(500.0));
        assert_eq!(preview_font_weight(true, 500, 800), gpui::FontWeight(800.0));
        // Out-of-range values clamp to 100–900 instead of producing invalid weights.
        assert_eq!(preview_font_weight(false, 0, 1000), gpui::FontWeight(100.0));
        assert_eq!(preview_font_weight(true, 0, 1000), gpui::FontWeight(900.0));
        assert_eq!(preview_weight_value(gpui::FontWeight(700.0)), 700);
    }

    #[test]
    fn preview_samples_separate_normal_and_bold_runs_with_colors_and_fallback() {
        let lines = font_preview_lines("The quick brown fox 0123");
        assert_eq!(lines.len(), FONT_PREVIEW_LINES);
        // Prompt line: normal `$ ls -la` contrasts with bold username.
        assert!(lines[0].segments.iter().any(|s| s.bold && s.text == "john@doe-pc" && s.color == PreviewColor::Green));
        assert!(lines[0].segments.iter().any(|s| !s.bold && s.text.contains("ls -la") && s.color == PreviewColor::Foreground));
        // Metadata stays normal while highlighted filenames are bold and colored.
        for (line_index, filename, color) in [
            (1, "Documents", PreviewColor::Yellow),
            (1, "Downloads", PreviewColor::Green),
            (2, "Music", PreviewColor::Cyan),
            (2, "Pictures", PreviewColor::Magenta),
        ] {
            let line = &lines[line_index];
            assert!(line.segments.iter().any(|s| !s.bold && s.text.contains("root 4.0K")));
            assert!(line.segments.iter().any(|s| s.bold && s.text == filename && s.color == color));
        }
        // Locale sample is present in the foreground at normal weight.
        assert!(lines[3].segments.iter().any(|s| !s.bold && s.text == "The quick brown fox 0123"));
        // Fixed CJK/symbol/emoji fallback sample remains independent of locale.
        let fallback = &lines[4].segments[0];
        assert_eq!(fallback.text, FALLBACK_SAMPLE);
        assert!(fallback.text.contains('中') && fallback.text.contains('→') && fallback.text.contains('🚀'));
        // Prompt uses bold weight.
        assert!(lines[5].segments.iter().all(|s| s.bold && s.color == PreviewColor::Prompt));
    }

    #[test]
    fn preview_locale_sample_follows_active_i18n_locale() {
        let _guard = test_locale_guard();
        apply_locale(Some("zh-CN"));
        let zh_sample = t("settings.appearance.preview_sample_locale");
        let zh_summary = t_args(
            "settings.appearance.preview_summary",
            &[
                ("family", "Consolas".into()),
                ("size", "14".into()),
                ("weight", "400".into()),
                ("bold", "700".into()),
                ("line_height", "1.25".into()),
            ],
        );
        assert!(zh_sample.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)), "zh sample: {zh_sample}");
        assert!(zh_summary.contains("字体") && zh_summary.contains("Consolas") && zh_summary.contains("粗体"));

        apply_locale(Some("en-US"));
        let en_sample = t("settings.appearance.preview_sample_locale");
        let en_summary = t_args(
            "settings.appearance.preview_summary",
            &[
                ("family", "Consolas".into()),
                ("size", "14".into()),
                ("weight", "400".into()),
                ("bold", "700".into()),
                ("line_height", "1.25".into()),
            ],
        );
        assert_ne!(zh_sample, en_sample);
        assert!(en_sample.is_ascii(), "en sample: {en_sample}");
        assert!(en_summary.contains("Font") && en_summary.contains("Normal") && en_summary.contains("Bold"));
        assert_eq!(en_summary.matches("Consolas").count(), 1);
        apply_locale(Some("zh-CN"));
    }

    #[test]
    fn preview_metrics_cache_key_changes_on_font_size_line_height_and_scale() {
        let mut settings = preview_settings();
        let key = |settings: &GuiSettings, scale: f32| {
            crate::terminal_layout::font_spec_cache_key(
                &preview_font_spec(settings, None),
                scale,
            )
        };
        let base = key(&settings, 1.0);
        assert_eq!(base, key(&settings, 1.0), "unchanged settings reuse the cached metrics");
        assert_ne!(base, key(&settings, 1.5), "scale change measures again");
        settings.mono_size += 1.0;
        assert_ne!(base, key(&settings, 1.0), "font size change invalidates preview cache");
        settings.mono_size -= 1.0;
        settings.line_height = 1.6;
        assert_ne!(base, key(&settings, 1.0), "line height change invalidates preview cache");
        settings.line_height = 1.4;
        settings.ligatures = !settings.ligatures;
        assert_ne!(base, key(&settings, 1.0), "ligature toggle invalidates cached font features");
        // Appearance profile override participates in the same key.
        let appearance = Appearance {
            font_size: Some(18.0),
            ..Default::default()
        };
        let overridden = crate::terminal_layout::font_spec_cache_key(
            &preview_font_spec(&preview_settings(), Some(&appearance)),
            1.0,
        );
        assert_ne!(base, overridden);
    }
}
