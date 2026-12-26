//! Shared palette conversion and small widgets for the GPUI views.

use gpui::{
    div, rgb, AppContext as _, Div, IntoElement, ParentElement,
    Render, Rgba, SharedString, StatefulInteractiveElement, Styled, Window,
};
use dotterm_theme::{Color, ResolvedTheme, TokenKey};

/// Unified corner radius scale (`docs/12-ui-design.md` §2):
/// small inputs/badges, medium buttons/list rows, large cards/dialogs/floating
/// panels. Every corner radius in the GUI must come from these tokens.
pub(super) const RADIUS_SM: f32 = 4.0;
pub(super) const RADIUS_MD: f32 = 6.0;
pub(super) const RADIUS_LG: f32 = 8.0;

/// Convert a base design px (13px rem baseline) to rem so layout/chrome sizes
/// scale with the global UI zoom (`window.set_rem_size(13 * app.ui_scale)`)
/// and stay independent of the UI font size (`app.font.ui_size`).
pub(super) fn rp(base_px: f32) -> gpui::Rems {
    gpui::rems(base_px / 13.0)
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

/// Project the Dotterm theme into gpui-base's global theme tokens.
///
/// `gpui-base` resolves unstyled input text/selection/caret colours from its
/// own `Theme` global (which defaults to a light palette). Without this the
/// caret resolves to near-black and becomes invisible on dark themes.
pub(super) fn sync_gpui_base_theme(theme: &ResolvedTheme, cx: &mut gpui::App) {
    let convert = |key: TokenKey| -> gpui::Hsla { to_gpui(theme.token(key)).into() };
    let base = gpui_kit::base::Theme::global_mut(cx);
    base.appearance = match theme.mode {
        dotterm_theme::ThemeMode::Dark => gpui_kit::base::ThemeAppearance::Dark,
        dotterm_theme::ThemeMode::Light => gpui_kit::base::ThemeAppearance::Light,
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
}

impl Palette {
    /// Theme palette with the default 1.0 text scale (used by tests and
    /// standalone helpers); [`super::GuiApp::palette`] applies the live scale.
    pub fn from_theme(theme: &ResolvedTheme) -> Self {
        let token = |key: TokenKey| to_gpui(theme.token(key));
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
        }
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
    text_scale: f32,
}

impl DragGhost {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self { label: label.into(), accent: false, text_scale: 1.0 }
    }

    pub fn resize() -> Self {
        Self { label: "⇔".into(), accent: true, text_scale: 1.0 }
    }

    pub fn with_text_scale(mut self, text_scale: f32) -> Self {
        self.text_scale = text_scale;
        self
    }
}

impl Render for DragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(gpui::rems(RADIUS_MD / 13.0))
            .bg(if self.accent { rgb(0x3b6fd4) } else { rgb(0x2a303a) })
            .text_color(rgb(0xffffff))
            .text_size(gpui::px(13.0 * self.text_scale))
            .opacity(0.92)
            .shadow_md()
            .child(self.label.clone())
    }
}

/// Lightweight tooltip body so icon-only controls stay self-explanatory.
pub(super) struct TooltipView {
    text: SharedString,
    bg: Rgba,
    fg: Rgba,
    border: Rgba,
    text_scale: f32,
}

impl Render for TooltipView {
    fn render(&mut self, _window: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .px(gpui::rems(8.0 / 13.0))
            .py(gpui::rems(4.0 / 13.0))
            .rounded(gpui::rems(RADIUS_LG / 13.0))
            .bg(self.bg)
            .border_1()
            .border_color(self.border)
            .text_color(self.fg)
            .text_size(gpui::px(13.0 * self.text_scale))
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
    let bg = p.bg_elevated;
    let fg = p.text_primary;
    let border = p.border_default;
    let text_scale = p.text_scale;
    el.tooltip(move |_window, cx| {
        cx.new(|_| TooltipView { text: text.clone(), bg, fg, border, text_scale })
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

/// A dot paired with text so state is never conveyed by color alone.
pub(super) fn status_dot(color: Rgba, size: f32) -> Div {
    div()
        .w(gpui::rems(size / 13.0))
        .h(gpui::rems(size / 13.0))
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
