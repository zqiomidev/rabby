//! Pure terminal geometry helpers: cell rounding for high-DPI, grid sizing
//! and mouse-to-cell mapping. Shared by the GPUI `TerminalElement` and tests.

use rabby_terminal_render::CellPos;

use crate::settings_config::CursorShapePref;
use crate::workspace_config::{effective_terminal_font, Appearance, GuiSettings};

/// Font configuration for terminal metrics (`app.font` + Profile appearance).
#[derive(Debug, Clone, PartialEq)]
pub struct TerminalFontSpec {
    pub family: String,
    pub fallbacks: Vec<String>,
    pub size: f32,
    pub line_height_ratio: f32,
    pub ligatures: bool,
    /// Normal terminal text weight (100–900).
    pub font_weight: u16,
    /// Bold terminal text weight (100–900).
    pub font_weight_bold: u16,
}

impl Default for TerminalFontSpec {
    fn default() -> Self {
        Self {
            family: "JetBrains Mono".into(),
            fallbacks: vec![
                "Cascadia Code".into(),
                "Consolas".into(),
                "Microsoft YaHei UI".into(),
                "Segoe UI Emoji".into(),
            ],
            size: 13.0,
            line_height_ratio: 1.25,
            ligatures: true,
            font_weight: 400,
            font_weight_bold: 700,
        }
    }
}

/// Build the effective terminal font spec from GUI settings + the active
/// Profile appearance override. Shared by the terminal surface and the
/// settings font preview so both resolve identical family/fallbacks/size/
/// line-height/weights/ligatures.
pub fn terminal_font_spec(
    settings: &GuiSettings,
    appearance: Option<&Appearance>,
) -> TerminalFontSpec {
    let (family, size, line_height) = effective_terminal_font(settings, appearance);
    TerminalFontSpec {
        family,
        fallbacks: settings.terminal_font_fallbacks(),
        size,
        line_height_ratio: line_height,
        ligatures: settings.ligatures,
        font_weight: settings.font_weight.clamp(100, 900) as u16,
        font_weight_bold: settings.font_weight_bold.clamp(100, 900) as u16,
    }
}

/// Stable cache key for measured terminal metrics, keyed by the full font spec
/// (including ligatures) and DPI scale. Shared by the terminal surface cache
/// and the settings font preview cache (PERF-12).
pub fn font_spec_cache_key(spec: &TerminalFontSpec, scale: f32) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{:.3}",
        spec.family,
        spec.size,
        spec.line_height_ratio,
        spec.fallbacks.join(","),
        spec.ligatures,
        spec.font_weight,
        spec.font_weight_bold,
        scale
    )
}

/// Cursor geometry relative to the top-left of the cursor cell:
/// `(dx, dy, width, height)` in logical pixels.
///
/// - `block`: full cell.
/// - `beam`: thin vertical bar at the cell's left edge.
/// - `underline`: full-width bar along the cell's bottom edge.
pub fn cursor_rect(
    shape: CursorShapePref,
    cell_width: f32,
    line_height: f32,
) -> (f32, f32, f32, f32) {
    let cell_w = cell_width.max(2.0);
    let line_h = line_height.max(2.0);
    match shape {
        CursorShapePref::Block => (0.0, 0.0, cell_w, line_h),
        CursorShapePref::Beam => {
            let beam_w = (cell_w * 0.14).clamp(2.0, cell_w);
            (0.0, 0.0, beam_w, line_h)
        }
        CursorShapePref::Underline => {
            let thickness = (line_h * 0.12).clamp(2.0, 3.0).min(line_h);
            (0.0, line_h - thickness, cell_w, thickness)
        }
    }
}

/// Compute logical cell width/height from the shaped advance of 'M'.
///
/// The cell width keeps the exact measured advance (no integer snapping):
/// GPUI shapes glyph advances at that fractional width, so rounding the grid
/// cell up/down would make the cursor drift away from the end of long lines
/// (e.g. a 7.8px advance rounded to 8px floats the cursor ~10px right of a
/// shell prompt). The line height is still snapped to whole device pixels so
/// vertical rhythm stays crisp on fractional DPI scales.
pub fn cell_metrics(measured_m: f32, spec: &TerminalFontSpec, scale_factor: f32) -> (f32, f32) {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 { scale_factor } else { 1.0 };
    let raw_width = if measured_m.is_finite() && measured_m > 0.5 {
        measured_m
    } else {
        spec.size * 0.6
    };
    let snap = |value: f32| -> f32 {
        let device = (value * scale).round().max(1.0);
        device / scale
    };
    let cell_width = raw_width;
    let line_height = snap(spec.size * spec.line_height_ratio.max(0.8));
    (cell_width, line_height)
}

/// Like [`cell_metrics`], but guarantees the line height can contain the
/// font's actual ascent+descent so GPUI's line paint bounds never clip the top
/// of the first row (e.g. shell prompts). `font_extent` is in logical px.
pub fn cell_metrics_with_font_extent(
    measured_m: f32,
    spec: &TerminalFontSpec,
    scale_factor: f32,
    font_extent: f32,
) -> (f32, f32) {
    let (cell_width, line_height) = cell_metrics(measured_m, spec, scale_factor);
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 { scale_factor } else { 1.0 };
    let extent = if font_extent.is_finite() && font_extent > 0.0 { font_extent } else { 0.0 };
    let min_line = ((extent * scale).ceil() / scale).max(line_height);
    (cell_width, min_line)
}

/// Number of full cells visible in a logical-pixel area.
pub fn grid_size(width: f32, height: f32, cell_width: f32, line_height: f32) -> (u16, u16) {
    let cols = (width.max(0.0) / cell_width.max(1.0)).floor();
    let rows = (height.max(0.0) / line_height.max(1.0)).floor();
    (
        cols.clamp(1.0, u16::MAX as f32) as u16,
        rows.clamp(1.0, u16::MAX as f32) as u16,
    )
}

/// Map a point relative to the terminal content origin to a clamped cell.
pub fn cell_at(
    x: f32,
    y: f32,
    cell_width: f32,
    line_height: f32,
    cols: u16,
    rows: u16,
) -> CellPos {
    let col = (x.max(0.0) / cell_width.max(1.0)).floor() as u32;
    let row = (y.max(0.0) / line_height.max(1.0)).floor() as u32;
    CellPos {
        row: row.min(rows.saturating_sub(1) as u32) as u16,
        col: col.min(cols.saturating_sub(1) as u32) as u16,
    }
}

/// Pixel size reported to Core for a grid (device-independent logical px
/// rounded to whole pixels, clamped to u16).
pub fn pixel_size(cols: u16, rows: u16, cell_width: f32, line_height: f32) -> (u16, u16) {
    let w = (cols as f32 * cell_width).round().clamp(1.0, u16::MAX as f32) as u16;
    let h = (rows as f32 * line_height).round().clamp(1.0, u16::MAX as f32) as u16;
    (w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_width_matches_glyph_advance_and_line_height_snaps() {
        let spec = TerminalFontSpec { size: 13.0, line_height_ratio: 1.25, ..Default::default() };
        // The cell width must stay equal to the measured advance so the shaped
        // text and cursor column never drift apart on long lines.
        let (w, h) = cell_metrics(7.8, &spec, 1.25);
        assert!((w - 7.8).abs() < 1e-4, "w={w}");
        // 16.25 * 1.25 = 20.3125 => 20 device px => 16.0 logical.
        assert!((h - 16.0).abs() < 1e-4, "h={h}");
        let (w, h) = cell_metrics(8.14, &spec, 1.0);
        assert!((w - 8.14).abs() < 1e-4);
        assert!((h - 16.0).abs() < 1e-4);
        // Invalid measurements fall back to 0.6 * font size.
        let (w, _) = cell_metrics(f32::NAN, &spec, 1.0);
        assert!((w - 7.8).abs() < 1e-4);
        let (w2, _) = cell_metrics(8.0, &spec, 0.0);
        assert!((w2 - 8.0).abs() < 1e-4);
        // The line height must fit the real font ascent+descent (17.2px here)
        // so the first terminal row's glyph tops are not clipped.
        let (_, h) = cell_metrics_with_font_extent(7.8, &spec, 1.0, 17.2);
        assert!((h - 18.0).abs() < 1e-4, "h={h}");
        let (_, h) = cell_metrics_with_font_extent(7.8, &spec, 1.25, 17.2);
        assert!((h - 17.6).abs() < 1e-4, "h={h}");
        let (_, h) = cell_metrics_with_font_extent(7.8, &spec, 1.0, 0.0);
        assert!((h - 16.0).abs() < 1e-4, "h={h}");
    }

    #[test]
    fn cursor_rect_matches_block_beam_and_underline_shapes() {
        assert_eq!(cursor_rect(CursorShapePref::Block, 8.0, 16.0), (0.0, 0.0, 8.0, 16.0));
        let (dx, dy, w, h) = cursor_rect(CursorShapePref::Beam, 10.0, 16.0);
        assert_eq!((dx, dy, h), (0.0, 0.0, 16.0));
        assert!((w - 2.0).abs() < 1e-4, "beam w={w}");
        let (dx, dy, w, h) = cursor_rect(CursorShapePref::Underline, 8.0, 16.0);
        assert_eq!((dx, w), (0.0, 8.0));
        assert!((h - 2.0).abs() < 1e-4, "underline h={h}");
        assert!((dy - 14.0).abs() < 1e-4, "underline dy={dy}");
        // Tiny cells still yield visible minimum cursor dimensions.
        let (_, _, w, h) = cursor_rect(CursorShapePref::Beam, 1.0, 1.0);
        assert!(w >= 2.0 && h >= 2.0);
    }

    #[test]
    fn grid_size_and_cell_mapping_clamp_to_bounds() {
        assert_eq!(grid_size(800.0, 400.0, 8.0, 16.0), (100, 25));
        assert_eq!(grid_size(0.0, 0.0, 8.0, 16.0), (1, 1));
        assert_eq!(grid_size(7.9, 15.9, 8.0, 16.0), (1, 1));

        let pos = cell_at(0.0, 0.0, 8.0, 16.0, 80, 24);
        assert_eq!(pos, CellPos::new(0, 0));
        let pos = cell_at(8.0 * 5.5, 16.0 * 2.9, 8.0, 16.0, 80, 24);
        assert_eq!(pos, CellPos::new(2, 5));
        // Beyond the grid clamps to the last cell; negative clamps to zero.
        let pos = cell_at(9999.0, 9999.0, 8.0, 16.0, 80, 24);
        assert_eq!(pos, CellPos::new(23, 79));
        let pos = cell_at(-50.0, -50.0, 8.0, 16.0, 80, 24);
        assert_eq!(pos, CellPos::new(0, 0));
        assert_eq!(pixel_size(80, 24, 8.0, 16.0), (640, 384));
    }

    #[test]
    fn font_spec_cache_key_tracks_all_spec_fields_and_scale() {
        let base = TerminalFontSpec::default();
        let key = font_spec_cache_key(&base, 1.25);
        assert_eq!(key, font_spec_cache_key(&base.clone(), 1.25));
        assert_ne!(key, font_spec_cache_key(&base, 1.5));

        let mut changed = base.clone();
        changed.family = "Consolas".into();
        assert_ne!(key, font_spec_cache_key(&changed, 1.25));
        let mut changed = base.clone();
        changed.fallbacks.push("Extra Fallback".into());
        assert_ne!(key, font_spec_cache_key(&changed, 1.25));
        let mut changed = base.clone();
        changed.size = 15.0;
        assert_ne!(key, font_spec_cache_key(&changed, 1.25));
        let mut changed = base.clone();
        changed.line_height_ratio = 1.5;
        assert_ne!(key, font_spec_cache_key(&changed, 1.25));
        let mut changed = base.clone();
        changed.ligatures = !base.ligatures;
        assert_ne!(key, font_spec_cache_key(&changed, 1.25));
        let mut changed = base.clone();
        changed.font_weight = 500;
        assert_ne!(key, font_spec_cache_key(&changed, 1.25));
        let mut changed = base.clone();
        changed.font_weight_bold = 800;
        assert_ne!(key, font_spec_cache_key(&changed, 1.25));
    }
}
