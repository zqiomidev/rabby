//! Shared palette conversion and small widgets for the GPUI views.

use gpui::{
    div, rgb, AppContext as _, Div, IntoElement, ParentElement,
    Render, Rgba, SharedString, StatefulInteractiveElement, Styled, Window,
};
use rabby_theme::{Color, MetricsKey, ResolvedTheme, TokenKey};

/// Base design px per rem (matches `window.set_rem_size(13 * app.ui_scale)`).
pub(super) const REM_BASE_PX: f32 = 13.0;

/// Compact, non-authoritative session id suffix for tooltips (full ids are
/// generated with a startup namespace so the last 8 chars disambiguate).
pub(super) fn short_session_id(id: &str) -> String {
    let trimmed = id.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 12 {
        trimmed.to_string()
    } else {
        let tail: String = chars[chars.len() - 8..].iter().collect();
        format!("…{tail}")
    }
}

/// Convert a base design px (13px rem baseline) to rem so layout/chrome sizes
/// scale with the global UI zoom (`window.set_rem_size(13 * app.ui_scale)`)
/// and stay independent of the UI font size (`app.font.ui_size`).
pub(super) fn rp(base_px: f32) -> gpui::Rems {
    gpui::rems(base_px / REM_BASE_PX)
}

pub fn to_gpui(color: Color) -> Rgba {
    rgb((color.r as u32) << 16 | (color.g as u32) << 8 | color.b as u32)
}

pub fn to_gpui_alpha(color: Color, alpha: f32) -> Rgba {
    Rgba {
        r: f32::from(color.r) / 255.0,
        g: f32::from(color.g) / 255.0,
        b: f32::from(color.b) / 255.0,
        a: alpha.clamp(0.0, 1.0),
    }
}

/// Project the Rabby theme into gpui-base's global theme tokens.
///
/// `gpui-base` resolves unstyled input text/selection/caret colours from its
/// own `Theme` global (which defaults to a light palette). Without this the
/// caret resolves to near-black and becomes invisible on dark themes.
pub(super) fn sync_gpui_base_theme(theme: &ResolvedTheme, cx: &mut gpui::App) {
    let convert = |key: TokenKey| -> gpui::Hsla { to_gpui(theme.token(key)).into() };
    let base = gpui_kit::base::Theme::global_mut(cx);
    base.appearance = match theme.mode {
        rabby_theme::ThemeMode::Dark => gpui_kit::base::ThemeAppearance::Dark,
        rabby_theme::ThemeMode::Light => gpui_kit::base::ThemeAppearance::Light,
    };
    let colors = &mut base.tokens.colors;
    colors.background = convert(TokenKey::BgCanvas);
    colors.foreground = convert(TokenKey::TextPrimary);
    colors.surface = convert(TokenKey::BgSurface);
    colors.surface_foreground = convert(TokenKey::TextPrimary);
    colors.muted = convert(TokenKey::BgHover);
    colors.muted_foreground = convert(TokenKey::TextMuted);
    colors.primary = convert(TokenKey::AccentPrimary);
    colors.primary_foreground = convert(TokenKey::TextInverse);
    colors.accent = convert(TokenKey::AccentPrimary);
    colors.accent_foreground = convert(TokenKey::TextInverse);
    colors.border = convert(TokenKey::BorderDefault);
    colors.input = convert(TokenKey::BorderDefault);
    colors.ring = convert(TokenKey::FocusRing);
}

/// Theme tokens converted to GPUI colors once per render.
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub(crate) struct Palette {
    pub bg_canvas: Rgba,
    pub bg_surface: Rgba,
    pub bg_elevated: Rgba,
    pub bg_card: Rgba,
    pub bg_terminal: Rgba,
    pub bg_hover: Rgba,
    pub bg_active: Rgba,
    pub bg_selection: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_muted: Rgba,
    pub text_inverse: Rgba,
    pub text_link: Rgba,
    pub border_subtle: Rgba,
    pub border_default: Rgba,
    pub border_strong: Rgba,
    pub focus_ring: Rgba,
    pub accent: Rgba,
    pub accent_secondary: Rgba,
    pub success: Rgba,
    pub warning: Rgba,
    pub danger: Rgba,
    pub info: Rgba,
    pub selection_tint: Rgba,
    pub hover_tint: Rgba,
    pub danger_tint: Rgba,
    pub warning_tint: Rgba,
    pub success_tint: Rgba,
    pub accent_tint: Rgba,
    /// UI text scale (`(app.font.ui_size / 13) * app.ui_scale`). Layout sizes
    /// are rem-based and follow only `app.ui_scale`; UI text and its line
    /// height follow both so changing the UI font size never rescales chrome.
    pub text_scale: f32,
    /// Resolved `metrics:` tokens indexed by [`MetricsKey::index`]. Stored as a
    /// fixed array so `Palette` stays `Copy`.
    metrics: [f32; MetricsKey::COUNT],
}

impl Palette {
    /// Theme palette with the default 1.0 text scale (used by tests and
    /// standalone helpers); [`super::GuiApp::palette`] applies the live scale.
    pub fn from_theme(theme: &ResolvedTheme) -> Self {
        let token = |key: TokenKey| to_gpui(theme.token(key));
        let metrics = std::array::from_fn(|idx| theme.metric(MetricsKey::ALL[idx]));
        let accent = token(TokenKey::AccentPrimary);
        let danger = token(TokenKey::StatusDanger);
        let warning = token(TokenKey::StatusWarning);
        let success = token(TokenKey::StatusSuccess);
        let selection = token(TokenKey::BgSelection);
        let hover = token(TokenKey::BgHover);
        Self {
            bg_canvas: token(TokenKey::BgCanvas),
            bg_surface: token(TokenKey::BgSurface),
            bg_elevated: token(TokenKey::BgElevated),
            bg_card: token(TokenKey::BgCard),
            bg_terminal: token(TokenKey::BgTerminal),
            bg_hover: hover,
            bg_active: token(TokenKey::BgActive),
            bg_selection: selection,
            text_primary: token(TokenKey::TextPrimary),
            text_secondary: token(TokenKey::TextSecondary),
            text_muted: token(TokenKey::TextMuted),
            text_inverse: token(TokenKey::TextInverse),
            text_link: token(TokenKey::TextLink),
            border_subtle: token(TokenKey::BorderSubtle),
            border_default: token(TokenKey::BorderDefault),
            border_strong: token(TokenKey::BorderStrong),
            focus_ring: token(TokenKey::FocusRing),
            accent,
            accent_secondary: token(TokenKey::AccentSecondary),
            success,
            warning,
            danger,
            info: token(TokenKey::StatusInfo),
            selection_tint: to_gpui_alpha(theme.token(TokenKey::BgSelection), 0.35),
            hover_tint: to_gpui_alpha(theme.token(TokenKey::BgHover), 0.75),
            danger_tint: to_gpui_alpha(theme.token(TokenKey::StatusDanger), 0.16),
            warning_tint: to_gpui_alpha(theme.token(TokenKey::StatusWarning), 0.18),
            success_tint: to_gpui_alpha(theme.token(TokenKey::StatusSuccess), 0.16),
            accent_tint: to_gpui_alpha(theme.token(TokenKey::AccentPrimary), 0.16),
            text_scale: 1.0,
            metrics,
        }
    }

    /// Resolved metric value in base logical px (not scaled).
    pub fn metric(&self, key: MetricsKey) -> f32 {
        self.metrics[key.index()]
    }

    /// Metric size converted to rem so layout/chrome scales with `ui_scale`
    /// and stays independent of the UI font size.
    pub fn metric_rem(&self, key: MetricsKey) -> gpui::Rems {
        rp(self.metric(key))
    }

    /// Metric font size / line height in logical px, scaled with `text_scale`.
    pub fn text_metric(&self, key: MetricsKey) -> gpui::Pixels {
        self.text(self.metric(key))
    }

    /// Scaled UI text size in logical pixels: `base_px * text_scale`.
    /// Use for every UI `.text_size(...)` and `.line_height(...)` so the UI
    /// font size changes text only (chrome/layout stays on rem + ui_scale).
    pub fn text(&self, base_px: f32) -> gpui::Pixels {
        gpui::px(base_px * self.text_scale)
    }
}

/// Monospace family for the tmux-style status strip and bracketed quick
/// commands.
pub(super) fn mono_font() -> &'static str {
    if cfg!(target_os = "windows") {
        "Consolas"
    } else if cfg!(target_os = "macos") {
        "Menlo"
    } else {
        "DejaVu Sans Mono"
    }
}

/// Small floating pill shown while dragging (tabs, profiles, resize handles).
pub(super) struct DragGhost {
    label: SharedString,
    accent: bool,
    hidden: bool,
    palette: Palette,
}

impl DragGhost {
    pub fn new(label: impl Into<SharedString>, p: &Palette) -> Self {
        Self { label: label.into(), accent: false, hidden: false, palette: *p }
    }

    pub fn resize(p: &Palette) -> Self {
        Self { label: "⇔".into(), accent: true, hidden: false, palette: *p }
    }

    /// Invisible drag payload for controls that track the pointer directly
    /// (e.g. the terminal scrollbar thumb/track).
    pub fn hidden(p: &Palette) -> Self {
        Self { label: SharedString::default(), accent: false, hidden: true, palette: *p }
    }
}

impl Render for DragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let mut root = div();
        if !self.hidden {
            root = root
                .px(p.metric_rem(MetricsKey::SpaceSm))
                .py(p.metric_rem(MetricsKey::SpaceXs))
                .rounded(p.metric_rem(MetricsKey::RadiusMd))
                .bg(if self.accent { p.accent } else { p.bg_elevated })
                .text_color(if self.accent { p.text_inverse } else { p.text_primary })
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .opacity(0.92)
                .shadow_md()
                .child(self.label.clone());
        }
        root
    }
}

/// Lightweight tooltip body so icon-only controls stay self-explanatory.
pub(super) struct TooltipView {
    text: SharedString,
    palette: Palette,
}

impl Render for TooltipView {
    fn render(&mut self, _window: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let p = self.palette;
        div()
            .px(p.metric_rem(MetricsKey::TooltipPaddingX))
            .py(p.metric_rem(MetricsKey::TooltipPaddingY))
            .rounded(p.metric_rem(MetricsKey::RadiusMd))
            .bg(p.bg_elevated)
            .border(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_default)
            .text_color(p.text_primary)
            .text_size(p.text_metric(MetricsKey::TooltipFontSize))
            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
            .whitespace_nowrap()
            .child(self.text.clone())
    }
}

/// Attach a themed tooltip to a stateful (id-bearing) element.
pub(super) fn tip<E: StatefulInteractiveElement>(
    el: E,
    text: impl Into<SharedString>,
    p: &Palette,
) -> E {
    let text = text.into();
    let palette = *p;
    el.tooltip(move |_window, cx| {
        cx.new(|_| TooltipView { text: text.clone(), palette })
            .into()
    })
}

/// Single-line input widget bound to an `InputState` entity.
pub(super) fn input_widget(
    input: &gpui::Entity<gpui_kit::base::input::InputState>,
) -> impl gpui::IntoElement {
    gpui_kit::base::input::Input::new(input)
}

/// Multi-line textarea widget bound to a `TextareaState` entity.
pub(super) fn textarea_widget(
    input: &gpui::Entity<gpui_kit::base::input::TextareaState>,
) -> impl gpui::IntoElement {
    gpui_kit::base::input::Textarea::new(input)
}

/// A dot paired with text so state is never conveyed by color alone. `size` is
/// the caller-supplied base logical px (use a metrics token or pass a metric
/// value); layout scaling matches `rp`.
pub(super) fn status_dot(color: Rgba, size: f32) -> Div {
    div()
        .w(rp(size))
        .h(rp(size))
        .rounded_full()
        .bg(color)
        .flex_shrink_0()
}

/// Human-readable connection type label used in tooltips.
pub(super) fn type_label(badge: &str) -> String {
    match badge.to_ascii_uppercase().as_str() {
        "SSH" => "SSH".to_string(),
        "WSL" => "WSL".to_string(),
        "SERIAL" => crate::i18n::t("common.serial"),
        "TELNET" => "Telnet".to_string(),
        "PWSH" | "POWERSHELL" => "PowerShell".to_string(),
        "LOCAL" => crate::i18n::t("common.local_terminal"),
        "TERM" => crate::i18n::t("common.terminal"),
        _ => crate::i18n::t("common.terminal"),
    }
}
