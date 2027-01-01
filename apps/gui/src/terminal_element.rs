//! Custom GPUI terminal Element.
//!
//! Consumes `rabby_terminal_render::Frame` (pure draw data) and paints background,
//! selection/search highlights, glyph runs and cursor using cell metrics
//! measured from the GPUI text system. CJK/emoji glyphs use the configured
//! fallback chain; high-DPI cell sizes are snapped to device pixels.

use gpui::{
    fill, point, px, relative, size, App, Bounds, Element, ElementId, ElementInputHandler, Entity,
    FocusHandle, Font, FontFallbacks, FontFeatures, FontStyle, FontWeight, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, PaintQuad, Pixels, Point, Rgba, Role, ShapedLine,
    SharedString, StrikethroughStyle, Style, TextAlign, TextRun, UnderlineStyle, Window,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::Instant;
use rabby_logging::HighlightRuleSet;
use rabby_terminal_render::{
    highlighted_line, DrawLine, Frame, HighlightOverlay, HighlightSpan, Selection,
};
use rabby_theme::{Color, ResolvedTheme, TokenKey};

use crate::frame_pipeline::FrameTiming;
use crate::gpu_app::GuiApp;
use crate::settings_config::CursorShapePref;
use crate::terminal_layout::{cursor_rect, TerminalFontSpec};
use crate::terminal_style::{resolve_highlight_overlay, resolve_paint};

/// Pick the first installed monospace family from the configured chain.
///
/// GPUI resolves a missing family to its global system fallback (which may be
/// a proportional UI font), ignoring `Font.fallbacks` for the primary face,
/// and logs a "failed to load font" warning for every missing family probed.
/// Filter candidates against the installed font set first so we neither render
/// proportional glyphs nor emit spurious warnings (e.g. when JetBrains Mono is
/// not installed), then validate by advance equality to keep the cell grid
/// aligned.
fn resolve_mono_family(window: &Window, spec: &TerminalFontSpec) -> (String, gpui::FontId) {
    let text_system = window.text_system();
    let font_size = px(spec.size);
    let installed: std::collections::HashSet<String> = text_system
        .all_font_names()
        .into_iter()
        .map(|name| name.to_lowercase())
        .collect();
    let mut candidates: Vec<String> = Vec::new();
    let mut push = |name: &str| {
        if !name.is_empty() && !candidates.iter().any(|c| c == name) {
            candidates.push(name.to_string());
        }
    };
    push(&spec.family);
    for fallback in &spec.fallbacks {
        push(fallback);
    }
    for common in ["Cascadia Code", "Cascadia Mono", "Consolas", "Courier New"] {
        push(common);
    }
    let mut first_installed: Option<(String, gpui::FontId)> = None;
    for family in candidates {
        if !installed.contains(&family.to_lowercase()) {
            continue;
        }
        let probe = Font { family: family.clone().into(), ..Default::default() };
        let id = text_system.resolve_font(&probe);
        if first_installed.is_none() {
            first_installed = Some((family.clone(), id));
        }
        let wm = f32::from(text_system.layout_width(id, font_size, 'M'));
        let wi = f32::from(text_system.layout_width(id, font_size, 'i'));
        let w0 = f32::from(text_system.layout_width(id, font_size, '0'));
        let mono = wm > 1.0 && (wm - wi).abs() <= 0.6 && (wm - w0).abs() <= 0.6;
        if mono {
            return (family, id);
        }
    }
    // Fall back to the first installed candidate instead of resolving the
    // configured family again (which may be missing and log a warning).
    if let Some((family, id)) = first_installed {
        return (family, id);
    }
    let fallback = Font { family: spec.family.clone().into(), ..Default::default() };
    let id = text_system.resolve_font(&fallback);
    (spec.family.clone(), id)
}

/// Cell geometry derived from the GPUI text system for one terminal font/size.
#[derive(Debug, Clone)]
pub struct TerminalMetrics {
    pub font: Font,
    pub bold_weight: FontWeight,
    pub font_size: Pixels,
    pub cell_width: Pixels,
    pub line_height: Pixels,
}

impl TerminalMetrics {
    /// Measure a monospace cell with the GPU text system: cell width from the
    /// shaped advance of 'M', line height from the configured ratio, both
    /// snapped to whole device pixels.
    pub fn measure(window: &Window, spec: &TerminalFontSpec) -> Self {
        let (family, font_id) = resolve_mono_family(window, spec);
        let font = Font {
            family: SharedString::from(family),
            features: if spec.ligatures {
                FontFeatures::default()
            } else {
                FontFeatures::disable_ligatures()
            },
            fallbacks: Some(FontFallbacks::from_fonts(spec.fallbacks.clone())),
            weight: FontWeight(spec.font_weight.clamp(100, 900) as f32),
            ..Default::default()
        };
        let font_size = px(spec.size);
        let text_system = window.text_system();
        let measured = text_system.layout_width(font_id, font_size, 'M');
        let sample = text_system.shape_line(
            SharedString::from("M"),
            font_size,
            &[TextRun {
                len: 1,
                font: font.clone(),
                // The sample glyph is only shaped for its ascent/descent; its
                // color is never painted, so use a transparent placeholder
                // instead of a hardcoded palette value.
                color: gpui::transparent_black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }],
            None,
        );
        let font_extent = f32::from(sample.ascent + sample.descent);
        let (cell_w, line_h) = crate::terminal_layout::cell_metrics_with_font_extent(
            f32::from(measured),
            spec,
            window.scale_factor(),
            font_extent,
        );
        Self {
            font,
            bold_weight: FontWeight(spec.font_weight_bold.clamp(100, 900) as f32),
            font_size,
            cell_width: px(cell_w),
            line_height: px(line_h),
        }
    }

    /// Number of full terminal cells that fit in `size` (logical pixels).
    pub fn grid_size_for(&self, width: Pixels, height: Pixels) -> (u16, u16) {
        crate::terminal_layout::grid_size(
            f32::from(width),
            f32::from(height),
            f32::from(self.cell_width),
            f32::from(self.line_height),
        )
    }
}

/// Bounded cache of measured terminal metrics keyed by `(TerminalFontSpec,
/// scale)`. The settings font preview reuses this so its periodic repaint
/// (cursor blink and stats timers) does not re-measure fonts or rebuild the
/// shaped sample; any font/size/line-height/weight/ligature/scale change
/// produces a different key and measures freshly (PERF-12).
#[derive(Default)]
pub struct TerminalMetricsCache {
    entries: Vec<(String, TerminalMetrics)>,
}

impl TerminalMetricsCache {
    const MAX_ENTRIES: usize = 8;

    pub fn new() -> Self {
        Self::default()
    }

    pub fn get_or_measure(
        &mut self,
        window: &Window,
        spec: &TerminalFontSpec,
    ) -> TerminalMetrics {
        let key = crate::terminal_layout::font_spec_cache_key(spec, window.scale_factor());
        if let Some(index) = self.entries.iter().position(|(cached, _)| *cached == key) {
            let entry = self.entries.remove(index);
            let metrics = entry.1.clone();
            self.entries.push(entry);
            return metrics;
        }
        let metrics = TerminalMetrics::measure(window, spec);
        if self.entries.len() >= Self::MAX_ENTRIES {
            self.entries.remove(0);
        }
        self.entries.push((key, metrics.clone()));
        metrics
    }
}

/// Cached shaped glyph runs for unchanged terminal rows (P0 performance):
/// a terminal delta only damages some rows, so re-shaping every visible row
/// each frame wastes several milliseconds per paint. Entries are keyed by the
/// grid row version and a style epoch (theme/font/highlight fingerprint);
/// positions are stored relative to the row origin so layout moves only
/// re-offset cached items.
/// Maximum distinct CJK/wide cluster shapes retained across unchanged rows.
const MAX_CLUSTER_CACHE: usize = 2048;

/// Key for a single non-ASCII cluster shape. `TextRun` styling is folded in so
/// cached `ShapedLine`s never leak colors/underlines across differently styled
/// cells; font family/size/weights are covered by the shape cache epoch.
#[derive(Clone, PartialEq, Eq, Hash)]
struct ClusterShapeKey {
    text: String,
    bold: bool,
    italic: bool,
    fg: [u8; 3],
    bg: Option<[u8; 3]>,
    underline: bool,
    wavy: bool,
    strike: bool,
}

#[derive(Default)]
pub struct TerminalShapeCache {
    epoch: Option<u64>,
    rows: Vec<Option<CachedShapedRow>>,
    /// Paint-time highlight overlay cache keyed by the same style epoch as the
    /// shaped rows, invalidated together when theme/font/rules change.
    highlight_epoch: Option<u64>,
    highlight_rows: Vec<Option<CachedHighlightRow>>,
    highlight_content: HashMap<u64, CachedHighlightContent>,
    highlight_content_order: Vec<u64>,
    clusters: HashMap<ClusterShapeKey, ShapedLine>,
}

impl ClusterShapeKey {
    fn new(text: String, paint: crate::terminal_style::TerminalPaint) -> Self {
        Self {
            text,
            bold: paint.bold,
            italic: paint.italic,
            fg: [paint.fg.r, paint.fg.g, paint.fg.b],
            bg: paint.bg.map(|c| [c.r, c.g, c.b]),
            underline: paint.underline && !paint.double_underline,
            wavy: paint.wavy_underline,
            strike: paint.strikethrough,
        }
    }
}

struct CachedHighlightRow {
    version: u64,
    line: DrawLine,
}

struct CachedHighlightContent {
    source: DrawLine,
    line: DrawLine,
}

/// Bound for the content-addressed highlight cache used when row versions are
/// unavailable (e.g. viewing local scrollback history).
const MAX_HIGHLIGHT_CONTENT_ENTRIES: usize = 256;

struct CachedShapedRow {
    version: u64,
    spans: Vec<CachedShapedSpan>,
}

struct CachedShapedSpan {
    column: u16,
    /// Background quad: (cell width in columns, color).
    bg: Option<(u16, Rgba)>,
    /// Double-underline quad: (cell width in columns, color).
    double_underline: Option<(u16, Rgba)>,
    /// Shaped glyph runs as (column offset inside span, shaped text).
    items: Vec<(u16, ShapedLine)>,
}

impl TerminalShapeCache {
    fn prepare(&mut self, epoch: u64, rows: usize) {
        if self.epoch != Some(epoch) {
            self.rows.clear();
            self.clusters.clear();
            self.epoch = Some(epoch);
        }
        if self.rows.len() != rows {
            self.rows.resize_with(rows, || None);
        }
    }

    fn get(&self, row: usize, version: u64) -> Option<&CachedShapedRow> {
        self.rows.get(row).and_then(|slot| slot.as_ref()).filter(|entry| entry.version == version)
    }

    fn put(&mut self, row: usize, version: u64, spans: Vec<CachedShapedSpan>) {
        if let Some(slot) = self.rows.get_mut(row) {
            *slot = Some(CachedShapedRow { version, spans });
        }
    }

    fn prepare_highlight(&mut self, epoch: u64, rows: usize) {
        if self.highlight_epoch != Some(epoch) {
            self.highlight_epoch = Some(epoch);
            self.highlight_rows.clear();
            self.highlight_content.clear();
            self.highlight_content_order.clear();
        }
        if self.highlight_rows.len() != rows {
            self.highlight_rows.resize_with(rows, || None);
        }
    }

    fn lookup_highlight(
        &self,
        row: usize,
        version: Option<u64>,
        source: &DrawLine,
    ) -> Option<DrawLine> {
        match version {
            Some(version) => self
                .highlight_rows
                .get(row)
                .and_then(|slot| slot.as_ref())
                .filter(|entry| entry.version == version)
                .map(|entry| entry.line.clone()),
            None => {
                let key = highlight_line_key(source);
                self.highlight_content
                    .get(&key)
                    .filter(|entry| entry.source == *source)
                    .map(|entry| entry.line.clone())
            }
        }
    }

    fn store_highlight(
        &mut self,
        row: usize,
        version: Option<u64>,
        source: &DrawLine,
        line: &DrawLine,
    ) {
        match version {
            Some(version) => {
                if let Some(slot) = self.highlight_rows.get_mut(row) {
                    *slot = Some(CachedHighlightRow { version, line: line.clone() });
                }
            }
            None => {
                let key = highlight_line_key(source);
                if !self.highlight_content.contains_key(&key) {
                    if self.highlight_content.len() >= MAX_HIGHLIGHT_CONTENT_ENTRIES {
                        if let Some(oldest) = self.highlight_content_order.first().copied() {
                            self.highlight_content_order.remove(0);
                            self.highlight_content.remove(&oldest);
                        }
                    }
                    self.highlight_content_order.push(key);
                }
                self.highlight_content.insert(
                    key,
                    CachedHighlightContent { source: source.clone(), line: line.clone() },
                );
            }
        }
    }
}

fn highlight_line_key(line: &DrawLine) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    line.row.hash(&mut hasher);
    line.spans.len().hash(&mut hasher);
    for span in line.spans.iter() {
        span.column.hash(&mut hasher);
        span.style.hash(&mut hasher);
        span.resolved.hash(&mut hasher);
        span.text.hash(&mut hasher);
    }
    hasher.finish()
}

/// Lookup or compute the highlighted draw line for one visible row. Cache hits
/// skip regex/layout and overlay resolution; misses resolve overlays lazily once
/// per frame and store the result under the row version (or line content hash
/// for scrollback rows without versions).
fn cached_highlighted_line(
    original_line: &DrawLine,
    rules: &HighlightRuleSet,
    theme: &ResolvedTheme,
    overlays: &mut Option<Vec<HighlightOverlay>>,
    shape_cache: &Option<Rc<RefCell<TerminalShapeCache>>>,
    row: usize,
    version: Option<u64>,
) -> DrawLine {
    if let Some(cache) = shape_cache {
        if let Some(line) = cache.borrow().lookup_highlight(row, version, original_line) {
            return line;
        }
    }
    let overlays = overlays.get_or_insert_with(|| {
        rules
            .rules()
            .iter()
            .map(|rule| resolve_highlight_overlay(&rule.style, theme))
            .collect()
    });
    let line = highlighted_line(original_line, rules, overlays);
    if let Some(cache) = shape_cache {
        cache.borrow_mut().store_highlight(row, version, original_line, &line);
    }
    line
}

/// Everything the element needs to paint one frame.
pub struct TerminalElement {
    frame: Frame,
    theme: ResolvedTheme,
    metrics: TerminalMetrics,
    selection: Option<Selection>,
    /// Visible-row highlight spans for all non-current search matches.
    search_highlights: Vec<HighlightSpan>,
    /// Visible-row highlight spans for the current search match.
    current_search_highlights: Vec<HighlightSpan>,
    cursor_visible: bool,
    cursor_shape: CursorShapePref,
    /// Precompiled `terminal_output` log highlight rules (display overlay only).
    highlight_rules: Option<std::sync::Arc<HighlightRuleSet>>,
    timing: Option<Rc<RefCell<FrameTiming>>>,
    a11y_id: Option<SharedString>,
    a11y_label: Option<SharedString>,
    a11y_state: Option<SharedString>,
    preedit: Option<SharedString>,
    input_view: Option<(Entity<GuiApp>, FocusHandle)>,
    probe: Option<(std::sync::Arc<crate::perf_probe::PerfProbe>, SharedString)>,
    shape_cache: Option<Rc<RefCell<TerminalShapeCache>>>,
    shape_epoch: u64,
    row_versions: Vec<u64>,
    /// Terminal background opacity from `appearance.opacity` (0.5–1.0; text stays opaque).
    background_opacity: f32,
}

impl TerminalElement {
    pub fn new(frame: Frame, theme: ResolvedTheme, metrics: TerminalMetrics) -> Self {
        Self {
            frame,
            theme,
            metrics,
            selection: None,
            search_highlights: Vec::new(),
            current_search_highlights: Vec::new(),
            cursor_visible: true,
            cursor_shape: CursorShapePref::Block,
            highlight_rules: None,
            timing: None,
            a11y_id: None,
            a11y_label: None,
            a11y_state: None,
            preedit: None,
            input_view: None,
            probe: None,
            shape_cache: None,
            shape_epoch: 0,
            row_versions: Vec::new(),
            background_opacity: 1.0,
        }
    }

    /// Attach the per-session shaped-row cache plus the current style epoch
    /// and row versions (`row_versions` empty disables caching, e.g. when
    /// viewing local scrollback history).
    pub fn with_shape_cache(
        mut self,
        cache: Rc<RefCell<TerminalShapeCache>>,
        epoch: u64,
        row_versions: Vec<u64>,
    ) -> Self {
        self.shape_cache = Some(cache);
        self.shape_epoch = epoch;
        self.row_versions = row_versions;
        self
    }

    /// Attach the opt-in latency probe (records a `paint` row after each paint).
    pub fn with_probe(
        mut self,
        probe: std::sync::Arc<crate::perf_probe::PerfProbe>,
        session_id: impl Into<SharedString>,
    ) -> Self {
        self.probe = Some((probe, session_id.into()));
        self
    }

    /// Paint the terminal background with the Profile's `appearance.opacity`
    /// (0.5–1.0). Glyphs/selection remain fully opaque.
    pub fn with_background_opacity(mut self, opacity: f32) -> Self {
        self.background_opacity = opacity.clamp(0.5, 1.0);
        self
    }

    /// Apply display-layer log highlight rules (`scope: terminal_output` | `both`).
    /// Rules only affect painting; the underlying grid/model is never modified.
    pub fn with_highlights(mut self, rules: std::sync::Arc<HighlightRuleSet>) -> Self {
        self.highlight_rules = if rules.is_empty() { None } else { Some(rules) };
        self
    }

    /// Register the view as GPUI's text input handler so the platform IME can
    /// compose (preedit) over the terminal and commit UTF-8 bytes.
    pub fn with_input_handler(mut self, view: Entity<GuiApp>, focus: FocusHandle) -> Self {
        self.input_view = Some((view, focus));
        self
    }

    /// Show in-flight IME composition text at the cursor cell.
    pub fn with_preedit(mut self, preedit: impl Into<SharedString>) -> Self {
        let text = preedit.into();
        self.preedit = if text.is_empty() { None } else { Some(text) };
        self
    }

    /// Record prepaint+paint duration (ms) into a shared p95 tracker.
    pub fn with_timing(mut self, timing: Rc<RefCell<FrameTiming>>) -> Self {
        self.timing = Some(timing);
        self
    }

    /// Expose the terminal to AccessKit/assistive tech (role + name + state).
    pub fn with_a11y(
        mut self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        state: impl Into<SharedString>,
    ) -> Self {
        self.a11y_id = Some(id.into());
        self.a11y_label = Some(label.into());
        self.a11y_state = Some(state.into());
        self
    }

    pub fn with_selection(mut self, selection: Option<Selection>) -> Self {
        self.selection = selection.filter(|s| !s.is_empty());
        self
    }

    /// Attach visible-row search highlight spans already mapped through the
    /// terminal scroll offset (normal matches + current match).
    pub fn with_search_highlights(
        mut self,
        normal: Vec<HighlightSpan>,
        current: Vec<HighlightSpan>,
    ) -> Self {
        self.search_highlights = normal;
        self.current_search_highlights = current;
        self
    }

    pub fn with_cursor(mut self, visible: bool) -> Self {
        self.cursor_visible = visible;
        self
    }

    pub fn with_cursor_shape(mut self, shape: CursorShapePref) -> Self {
        self.cursor_shape = shape;
        self
    }
}

fn to_gpui(color: Color) -> Rgba {
    Rgba {
        r: f32::from(color.r) / 255.0,
        g: f32::from(color.g) / 255.0,
        b: f32::from(color.b) / 255.0,
        a: 1.0,
    }
}

fn to_gpui_alpha(color: Color, alpha: f32) -> Rgba {
    let mut rgba = to_gpui(color);
    rgba.a = alpha.clamp(0.0, 1.0);
    rgba
}

pub struct PrepaintState {
    background_quads: Vec<PaintQuad>,
    selection_quads: Vec<PaintQuad>,
    search_quads: Vec<PaintQuad>,
    current_search_quads: Vec<PaintQuad>,
    double_underline_quads: Vec<PaintQuad>,
    lines: Vec<(Point<Pixels>, ShapedLine)>,
    preedit_line: Option<(Point<Pixels>, ShapedLine)>,
    cursor: Option<PaintQuad>,
    started: Instant,
    prepaint_ms: f64,
}

impl IntoElement for TerminalElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.a11y_id.clone().map(ElementId::Name)
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn a11y_role(&self) -> Option<Role> {
        self.a11y_id.as_ref().map(|_| Role::Terminal)
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        if let Some(label) = &self.a11y_label {
            node.set_label(label.to_string());
        }
        if let Some(state) = &self.a11y_state {
            node.set_description(state.to_string());
        }
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let started = Instant::now();
        let cell_width = self.metrics.cell_width;
        let line_height = self.metrics.line_height;
        let font_size = self.metrics.font_size;
        let font = self.metrics.font.clone();
        let cell_w = f32::from(cell_width);
        let line_h = f32::from(line_height);
        let visible_rows = ((f32::from(bounds.size.height) / line_h.max(1.0)).ceil() as usize).max(1);

        let mut background_quads = Vec::new();
        let mut selection_quads = Vec::new();
        let mut search_quads = Vec::new();
        let mut current_search_quads = Vec::new();
        let mut double_underline_quads = Vec::new();
        let mut lines = Vec::new();

        let selection_color = self.theme.token(TokenKey::BgSelection);
        let search_color = self.theme.token(TokenKey::StatusWarning);
        let current_color = self.theme.token(TokenKey::AccentPrimary);

        let push_spans = |quads: &mut Vec<PaintQuad>,
                          spans: &[rabby_terminal_render::HighlightSpan],
                          color: Color,
                          alpha: f32| {
            for span in spans {
                if (span.row as usize) >= visible_rows {
                    continue;
                }
                let y = bounds.top() + line_height * (span.row as f32);
                let x = bounds.left() + px(cell_w * f32::from(span.start_col));
                let width = cell_w * f32::from(span.end_col.saturating_sub(span.start_col));
                quads.push(fill(
                    Bounds::new(point(x, y), size(px(width), line_height)),
                    to_gpui_alpha(color, alpha),
                ));
            }
        };
        if let Some(selection) = self.selection {
            let spans = rabby_terminal_render::selection_highlights(&self.frame, &selection);
            push_spans(&mut selection_quads, &spans, selection_color, 0.55);
        }
        push_spans(&mut search_quads, &self.search_highlights, search_color, 0.28);
        push_spans(
            &mut current_search_quads,
            &self.current_search_highlights,
            current_color,
            0.5,
        );

        let cache_enabled = self.shape_cache.is_some() && !self.row_versions.is_empty();
        if let Some(cache) = &self.shape_cache {
            let mut cache = cache.borrow_mut();
            if cache_enabled {
                cache.prepare(self.shape_epoch, self.row_versions.len());
            }
            let highlight_rows = if cache_enabled { self.row_versions.len() } else { 0 };
            cache.prepare_highlight(self.shape_epoch, highlight_rows);
        }
        let mut highlight_overlays: Option<Vec<HighlightOverlay>> = None;

        for original_line in self.frame.lines.iter().take(visible_rows) {
            let row = original_line.row;
            if (row as usize) >= visible_rows {
                continue;
            }
            let y = bounds.top() + line_height * (row as f32);
            let version = if cache_enabled {
                self.row_versions.get(row as usize).copied()
            } else {
                None
            };

            // Fast path: reuse shaped glyphs for an unchanged row. This runs
            // before highlight matching so clean rows skip both regex and
            // shaping work (PERF-04).
            let mut cache_hit = false;
            if let (Some(cache), Some(version)) = (&self.shape_cache, version) {
                let cache_ref = cache.borrow();
                if let Some(cached) = cache_ref.get(row as usize, version) {
                    cache_hit = true;
                    for cs in &cached.spans {
                        let x = bounds.left() + cell_width * (cs.column as f32);
                        if let Some((width, bg)) = cs.bg {
                            background_quads.push(fill(
                                Bounds::new(
                                    point(x, y),
                                    size(cell_width * f32::from(width), line_height),
                                ),
                                bg,
                            ));
                        }
                        if let Some((width, color)) = cs.double_underline {
                            let w = cell_width * f32::from(width);
                            let base_y = y + line_height - px(2.5);
                            for offset in [px(0.0), px(2.0)] {
                                double_underline_quads.push(fill(
                                    Bounds::new(point(x, base_y + offset), size(w, px(1.0))),
                                    color,
                                ));
                            }
                        }
                        for (offset, shaped) in &cs.items {
                            let px_x = bounds.left()
                                + cell_width * (cs.column as f32 + f32::from(*offset));
                            lines.push((point(px_x, y), shaped.clone()));
                        }
                    }
                }
            }
            if cache_hit {
                continue;
            }

            // Highlights are a paint-time overlay on visible rows only and are
            // resolved/cached lazily on the shape-cache miss path.
            let highlighted;
            let draw_line = if let Some(rules) = &self.highlight_rules {
                highlighted = cached_highlighted_line(
                    original_line,
                    rules,
                    &self.theme,
                    &mut highlight_overlays,
                    &self.shape_cache,
                    row as usize,
                    version,
                );
                &highlighted
            } else {
                original_line
            };

            let mut shaped_spans: Vec<CachedShapedSpan> = Vec::new();
            for span in draw_line.spans.iter() {
                if span.text.is_empty() {
                    continue;
                }
                let paint = resolve_paint(span.resolved, &self.theme);
                let span_width = span.width().max(1) as f32;
                let x = bounds.left() + cell_width * (span.column as f32);
                if let Some(bg) = paint.bg {
                    background_quads.push(fill(
                        Bounds::new(point(x, y), size(cell_width * span_width, line_height)),
                        to_gpui(bg),
                    ));
                }
                if span.text.trim().is_empty()
                    && paint.bg.is_none()
                    && !paint.underline
                    && !paint.strikethrough
                {
                    continue;
                }
                let mut run_font = font.clone();
                if paint.bold {
                    run_font.weight = self.metrics.bold_weight;
                }
                if paint.italic {
                    run_font.style = FontStyle::Italic;
                }
                let fg: gpui::Hsla = to_gpui(paint.fg).into();
                if paint.double_underline {
                    // GPUI's TextRun underline supports single/wavy only; paint
                    // the double line as two thin rules below the glyphs.
                    let width = cell_width * span_width;
                    let base_y = y + line_height - px(2.5);
                    for offset in [px(0.0), px(2.0)] {
                        double_underline_quads.push(fill(
                            Bounds::new(point(x, base_y + offset), size(width, px(1.0))),
                            to_gpui(paint.fg),
                        ));
                    }
                }
                let has_bg = paint.bg;
                let underline_on = paint.underline && !paint.double_underline;
                let wavy = paint.wavy_underline;
                let strike_on = paint.strikethrough;
                let bold = paint.bold;
                let run_for = move |len: usize, font: gpui::Font| TextRun {
                    len,
                    font,
                    color: fg,
                    background_color: has_bg.map(|c| to_gpui(c).into()),
                    underline: underline_on.then(|| UnderlineStyle {
                        thickness: if bold { px(1.5) } else { px(1.0) },
                        color: Some(fg),
                        wavy,
                    }),
                    strikethrough: strike_on.then(|| StrikethroughStyle {
                        thickness: px(1.0),
                        color: Some(fg),
                    }),
                };
                let mut cached_items: Vec<(u16, ShapedLine)> = Vec::new();
                if span.text.is_ascii() {
                    let run = run_for(span.text.len(), run_font);
                    let shaped = window.text_system().shape_line(
                        SharedString::from(span.text.clone()),
                        font_size,
                        &[run],
                        None,
                    );
                    lines.push((point(x, y), shaped.clone()));
                    cached_items.push((0, shaped));
                } else {
                    // Wide (CJK/emoji) and combining clusters are placed by
                    // cell column so text never drifts from the model cursor.
                    // Repeated clusters (e.g. CJK text redrawn on a changed row)
                    // reuse cached shaped glyphs instead of re-shaping every
                    // cluster on every frame.
                    for (offset, _width, cluster) in
                        rabby_terminal_render::cell_clusters(&span.text)
                    {
                        let cluster_x =
                            bounds.left() + cell_width * (span.column as f32 + offset as f32);
                        let key = ClusterShapeKey::new(cluster.clone(), paint);
                        let shaped = if cache_enabled {
                            let hit = self
                                .shape_cache
                                .as_ref()
                                .and_then(|cache| cache.borrow().clusters.get(&key).cloned());
                            match hit {
                                Some(shaped) => shaped,
                                None => {
                                    let run = run_for(cluster.len(), run_font.clone());
                                    let shaped = window.text_system().shape_line(
                                        SharedString::from(cluster),
                                        font_size,
                                        &[run],
                                        None,
                                    );
                                    if let Some(cache) = &self.shape_cache {
                                        let mut cache = cache.borrow_mut();
                                        if cache.clusters.len() < MAX_CLUSTER_CACHE {
                                            cache.clusters.insert(key, shaped.clone());
                                        }
                                    }
                                    shaped
                                }
                            }
                        } else {
                            let run = run_for(cluster.len(), run_font.clone());
                            window.text_system().shape_line(
                                SharedString::from(cluster),
                                font_size,
                                &[run],
                                None,
                            )
                        };
                        lines.push((point(cluster_x, y), shaped.clone()));
                        cached_items.push((offset, shaped));
                    }
                }
                if cache_enabled && version.is_some() {
                    let span_cols = span_width.round().max(1.0) as u16;
                    shaped_spans.push(CachedShapedSpan {
                        column: span.column,
                        bg: paint.bg.map(|bg| (span_cols, to_gpui(bg))),
                        double_underline: paint
                            .double_underline
                            .then(|| (span_cols, to_gpui(paint.fg))),
                        items: cached_items,
                    });
                }
            }
            if let (Some(cache), Some(version)) = (&self.shape_cache, version) {
                cache
                    .borrow_mut()
                    .put(row as usize, version, shaped_spans);
            }
        }

        let cursor_row = self.frame.cursor_row as usize;
        let cursor_quad = if self.cursor_visible
            && cursor_row < visible_rows
            && cursor_row < self.frame.lines.len()
        {
            let x = bounds.left() + cell_width * (self.frame.cursor_column as f32);
            let y = bounds.top() + line_height * (self.frame.cursor_row as f32);
            if y < bounds.bottom() {
                let (dx, dy, width, height) = cursor_rect(self.cursor_shape, cell_w, line_h);
                let color = self.theme.token(TokenKey::AccentPrimary);
                Some(fill(
                    Bounds::new(point(x + px(dx), y + px(dy)), size(px(width), px(height))),
                    to_gpui_alpha(color, 0.85),
                ))
            } else {
                None
            }
        } else {
            None
        };

        // IME preedit overlay at the cursor cell (not yet sent to the session).
        let preedit_line = self.preedit.as_ref().map(|text| {
            let px_x = bounds.left() + cell_width * (self.frame.cursor_column as f32);
            let px_y = bounds.top() + line_height * (self.frame.cursor_row as f32);
            let mut run_font = font.clone();
            run_font.weight = FontWeight::MEDIUM;
            let fg: gpui::Hsla = to_gpui(self.theme.token(TokenKey::AccentPrimary)).into();
            let run = TextRun {
                len: text.len(),
                font: run_font,
                color: fg,
                background_color: Some(to_gpui_alpha(self.theme.token(TokenKey::BgSelection), 0.55).into()),
                underline: Some(UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(fg),
                    wavy: false,
                }),
                strikethrough: None,
            };
            let shaped = window.text_system().shape_line(
                text.clone(),
                font_size,
                &[run],
                None,
            );
            (point(px_x, px_y), shaped)
        });

        let prepaint_ms = started.elapsed().as_secs_f64() * 1000.0;
        PrepaintState {
            background_quads,
            selection_quads,
            search_quads,
            current_search_quads,
            double_underline_quads,
            lines,
            preedit_line,
            cursor: cursor_quad,
            started,
            prepaint_ms,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let paint_t0 = Instant::now();
        window.paint_quad(fill(
            bounds,
            to_gpui_alpha(self.theme.token(TokenKey::BgTerminal), self.background_opacity),
        ));
        for quad in prepaint.background_quads.drain(..) {
            window.paint_quad(quad);
        }
        for quad in prepaint.selection_quads.drain(..) {
            window.paint_quad(quad);
        }
        for quad in prepaint.search_quads.drain(..) {
            window.paint_quad(quad);
        }
        for quad in prepaint.current_search_quads.drain(..) {
            window.paint_quad(quad);
        }
        let quads_ms = paint_t0.elapsed().as_secs_f64() * 1000.0;
        let t_lines = Instant::now();
        for (pos, line) in prepaint.lines.drain(..) {
            let _ = line.paint(pos, self.metrics.line_height, TextAlign::Left, None, window, cx);
        }
        let lines_ms = t_lines.elapsed().as_secs_f64() * 1000.0;
        let t_rest = Instant::now();
        if let Some((pos, line)) = prepaint.preedit_line.take() {
            let _ = line.paint(pos, self.metrics.line_height, TextAlign::Left, None, window, cx);
        }
        for quad in prepaint.double_underline_quads.drain(..) {
            window.paint_quad(quad);
        }
        if let Some(cursor) = prepaint.cursor.take() {
            window.paint_quad(cursor);
        }
        if let Some((view, focus)) = &self.input_view {
            window.handle_input(focus, ElementInputHandler::new(bounds, view.clone()), cx);
        }
        let rest_ms = t_rest.elapsed().as_secs_f64() * 1000.0;
        let paint_only_ms = (prepaint.started.elapsed().as_secs_f64() * 1000.0) - prepaint.prepaint_ms;
        if let Some(timing) = &self.timing {
            timing
                .borrow_mut()
                .record_ms(prepaint.started.elapsed().as_secs_f64() * 1000.0);
        }
        if let Some((probe, session_id)) = &self.probe {
            if probe.enabled() {
                let paint_ms = prepaint.started.elapsed().as_secs_f64() * 1000.0;
                let text = rabby_terminal_render::frame_text(&self.frame);
                probe.paint(
                    session_id.as_ref(),
                    self.frame.seq,
                    self.frame.cursor_row,
                    self.frame.cursor_column,
                    paint_ms,
                    prepaint.prepaint_ms,
                    paint_only_ms,
                    quads_ms,
                    lines_ms,
                    rest_ms,
                    self.cursor_visible,
                    &text,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_terminal_render::{DrawSpan, ResolvedStyle};

    fn line(row: u16, text: &str) -> DrawLine {
        DrawLine {
            row,
            spans: vec![DrawSpan {
                column: 0,
                text: text.into(),
                style: 0,
                resolved: ResolvedStyle::default(),
            }]
            .into(),
        }
    }

    #[test]
    fn shape_cache_reuses_highlighted_rows_by_version_and_invalidates_on_epoch() {
        let mut cache = TerminalShapeCache::default();
        cache.prepare_highlight(7, 2);
        let source = line(0, "ERROR one");
        let highlighted = line(0, "ERROR one");
        assert!(cache.lookup_highlight(0, Some(3), &source).is_none());
        cache.store_highlight(0, Some(3), &source, &highlighted);
        assert_eq!(cache.lookup_highlight(0, Some(3), &source), Some(highlighted.clone()));
        assert!(cache.lookup_highlight(0, Some(4), &source).is_none(), "row version mismatch misses");
        assert!(cache.lookup_highlight(1, Some(3), &source).is_none());

        // A style/rule/theme epoch change clears cached highlighted rows.
        cache.prepare_highlight(8, 2);
        assert!(cache.lookup_highlight(0, Some(3), &source).is_none());
        cache.store_highlight(0, Some(3), &source, &highlighted);
        assert!(cache.lookup_highlight(0, Some(3), &source).is_some());
        cache.prepare_highlight(8, 2);
        assert!(cache.lookup_highlight(0, Some(3), &source).is_some(), "same epoch retains cache");
    }

    #[test]
    fn shape_cache_reuses_scrollback_highlights_by_content_and_rejects_stale_source() {
        let mut cache = TerminalShapeCache::default();
        cache.prepare_highlight(1, 0);
        let source = line(2, "WARN two");
        let highlighted = line(2, "WARN two");
        assert!(cache.lookup_highlight(2, None, &source).is_none());
        cache.store_highlight(2, None, &source, &highlighted);
        assert_eq!(cache.lookup_highlight(2, None, &source), Some(highlighted.clone()));
        let changed = line(2, "WARN three");
        assert!(cache.lookup_highlight(2, None, &changed).is_none());

        // Epoch change clears content entries as well.
        cache.prepare_highlight(2, 0);
        assert!(cache.lookup_highlight(2, None, &source).is_none());
    }
}
