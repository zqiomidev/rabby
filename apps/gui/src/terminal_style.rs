//! Pure mapping from `dotterm_terminal_render::ResolvedStyle` to concrete theme colors
//! and paint attributes. No GPUI or window types, so it is unit-tested without
//! the `gpu` feature.

use dotterm_logging::HighlightStyle;
use dotterm_terminal_render::{
    resolve_highlight_color, xterm_256_color, HighlightOverlay, ResolvedStyle, StyleColor,
    StyleFlags,
};
use dotterm_theme::{Color, ResolvedTheme, TokenKey};

/// Concrete colors and attributes used to paint one terminal span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalPaint {
    pub fg: Color,
    /// Explicit background; `None` means the terminal's default background.
    pub bg: Option<Color>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// Double underline (SGR 4:2).
    pub double_underline: bool,
    /// Curly/wave underline (SGR 4:3; dotted/dashed approximated as wavy).
    pub wavy_underline: bool,
    pub strikethrough: bool,
}

/// Resolve a protocol color against the theme. `None` means "use the default"
/// (terminal foreground for fg, transparent/default background for bg).
pub fn resolve_color(color: StyleColor, theme: &ResolvedTheme) -> Option<Color> {
    match color {
        StyleColor::Default => None,
        StyleColor::Ansi(index) => Some(palette_color(index, theme)),
        StyleColor::Indexed(index) => Some(palette_color(index, theme)),
        StyleColor::Rgb(r, g, b) => Some(Color::rgb(r, g, b)),
    }
}

/// ANSI indices 0..=15 come from the active theme's palette; 256-color
/// indices 16..=255 use the standard xterm palette.
fn palette_color(index: u8, theme: &ResolvedTheme) -> Color {
    if index < 16 {
        if let Some(color) = theme.ansi.get(index) {
            return color;
        }
    }
    let rgb = xterm_256_color(index);
    Color::rgb(rgb.r, rgb.g, rgb.b)
}

/// Map a resolved cell style to concrete paint colors and attributes.
///
/// - Default fg/bg fall back to `text.primary` / `bg.terminal`.
/// - `inverse` swaps fg and bg (a default side uses the theme default).
/// - `dim` blends fg 60% toward the effective background.
/// - `hidden` paints fg with the effective background (invisible text).
pub fn resolve_paint(style: ResolvedStyle, theme: &ResolvedTheme) -> TerminalPaint {
    let default_fg = theme.token(TokenKey::TextPrimary);
    let default_bg = theme.token(TokenKey::BgTerminal);
    let flags = style.flags;
    let bold = flags.contains(StyleFlags::BOLD);
    // Bold + one of the 8 base ANSI colors maps to the bright variant, matching
    // common terminal emulators (e.g. `ls` highlighting with bold).
    let fg_color = match style.fg {
        StyleColor::Ansi(index) if bold && index < 8 => StyleColor::Ansi(index + 8),
        other => other,
    };
    let fg = resolve_color(fg_color, theme).unwrap_or(default_fg);
    let bg = resolve_color(style.bg, theme);

    let (mut paint_fg, paint_bg) = if flags.contains(StyleFlags::INVERSE) {
        let inverse_fg = bg.unwrap_or(default_bg);
        let inverse_bg = Some(fg);
        (inverse_fg, inverse_bg)
    } else {
        (fg, bg)
    };

    let effective_bg = paint_bg.unwrap_or(default_bg);
    if flags.contains(StyleFlags::DIM) {
        paint_fg = blend(paint_fg, effective_bg, 0.6);
    }
    if flags.contains(StyleFlags::HIDDEN) {
        paint_fg = effective_bg;
    }

    let underline = flags.has_underline();
    let double_underline =
        flags.contains(StyleFlags::ALL_UNDERLINES) && !flags.contains(StyleFlags::UNDERLINE);
    let wavy_underline =
        flags.contains(StyleFlags::ALL_UNDERLINES) && flags.contains(StyleFlags::UNDERLINE);

    TerminalPaint {
        fg: paint_fg,
        bg: paint_bg,
        bold,
        italic: flags.contains(StyleFlags::ITALIC),
        underline,
        double_underline,
        wavy_underline,
        strikethrough: flags.contains(StyleFlags::STRIKEOUT),
    }
}

/// Blend `a` toward `b`; `weight` is the fraction of `a` kept (`0.0..=1.0`).
pub fn blend(a: Color, b: Color, weight: f32) -> Color {
    let w = weight.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 {
        (f32::from(x) * w + f32::from(y) * (1.0 - w)).round().clamp(0.0, 255.0) as u8
    };
    Color::rgb(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b))
}

/// Resolve a highlight rule style against the active theme into a concrete
/// paint overlay (`#hex` colors and `token:<name>` theme tokens).
pub fn resolve_highlight_overlay(style: &HighlightStyle, theme: &ResolvedTheme) -> HighlightOverlay {
    HighlightOverlay::from_style(style, &mut |color| {
        resolve_highlight_color(color, |name| {
            let key = TokenKey::from_name(name).unwrap_or(TokenKey::TextPrimary);
            let resolved = theme.token(key);
            (resolved.r, resolved.g, resolved.b)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotterm_terminal_render::EXTENDED_STYLE_FLAG;
    use dotterm_theme::ThemeRegistry;

    fn theme() -> ResolvedTheme {
        ThemeRegistry::with_builtins()
            .resolve("graphite-dark")
            .expect("built-in graphite-dark theme")
    }

    fn resolved(fg: StyleColor, bg: StyleColor, flags: StyleFlags) -> ResolvedStyle {
        ResolvedStyle::new(fg, bg, flags)
    }

    #[test]
    fn default_style_uses_theme_tokens() {
        let theme = theme();
        let paint = resolve_paint(resolved(StyleColor::Default, StyleColor::Default, StyleFlags::NONE), &theme);
        assert_eq!(paint.fg, theme.token(TokenKey::TextPrimary));
        assert_eq!(paint.bg, None);
        assert!(!paint.bold && !paint.italic && !paint.underline && !paint.strikethrough);
    }

    #[test]
    fn ansi_16_uses_theme_palette() {
        let theme = theme();
        for index in 0..16u8 {
            let paint = resolve_paint(resolved(StyleColor::Ansi(index), StyleColor::Default, StyleFlags::NONE), &theme);
            assert_eq!(paint.fg, theme.ansi.get(index).unwrap(), "ansi {index}");
        }
        let bg = resolve_paint(resolved(StyleColor::Default, StyleColor::Ansi(4), StyleFlags::NONE), &theme);
        assert_eq!(bg.bg, theme.ansi.get(4));
    }

    #[test]
    fn indexed_256_and_rgb_colors() {
        let theme = theme();
        let red = resolve_paint(resolved(StyleColor::Indexed(196), StyleColor::Default, StyleFlags::NONE), &theme);
        assert_eq!(red.fg, Color::rgb(255, 0, 0));
        let grey = resolve_paint(resolved(StyleColor::Default, StyleColor::Indexed(232), StyleFlags::NONE), &theme);
        assert_eq!(grey.bg, Some(Color::rgb(8, 8, 8)));
        let blue = resolve_paint(resolved(StyleColor::Default, StyleColor::Indexed(21), StyleFlags::NONE), &theme);
        assert_eq!(blue.bg, Some(Color::rgb(0, 0, 255)));
        // Indexed 0..=15 still comes from the theme palette for consistency.
        let ansi_like = resolve_paint(resolved(StyleColor::Indexed(1), StyleColor::Default, StyleFlags::NONE), &theme);
        assert_eq!(ansi_like.fg, theme.ansi.get(1).unwrap());
        let rgb = resolve_paint(resolved(StyleColor::Rgb(1, 2, 3), StyleColor::Rgb(4, 5, 6), StyleFlags::NONE), &theme);
        assert_eq!(rgb.fg, Color::rgb(1, 2, 3));
        assert_eq!(rgb.bg, Some(Color::rgb(4, 5, 6)));
    }

    #[test]
    fn inverse_swaps_foreground_and_background() {
        let theme = theme();
        let swapped = resolve_paint(
            resolved(StyleColor::Rgb(10, 20, 30), StyleColor::Rgb(40, 50, 60), StyleFlags::INVERSE),
            &theme,
        );
        assert_eq!(swapped.fg, Color::rgb(40, 50, 60));
        assert_eq!(swapped.bg, Some(Color::rgb(10, 20, 30)));

        // Default background under inverse becomes the terminal background color.
        let with_default_bg = resolve_paint(
            resolved(StyleColor::Ansi(2), StyleColor::Default, StyleFlags::INVERSE),
            &theme,
        );
        assert_eq!(with_default_bg.fg, theme.token(TokenKey::BgTerminal));
        assert_eq!(with_default_bg.bg, theme.ansi.get(2));
    }

    #[test]
    fn attribute_flags_map_to_paint_attributes() {
        let theme = theme();
        let all = StyleFlags::BOLD
            | StyleFlags::ITALIC
            | StyleFlags::UNDERLINE
            | StyleFlags::STRIKEOUT;
        let paint = resolve_paint(resolved(StyleColor::Default, StyleColor::Default, all), &theme);
        assert!(paint.bold && paint.italic && paint.underline && paint.strikethrough);

        // Single = UNDERLINE, double = ALL_UNDERLINES, curly/wavy = both.
        let curly = resolve_paint(
            resolved(
                StyleColor::Default,
                StyleColor::Default,
                StyleFlags::UNDERLINE.union(StyleFlags::ALL_UNDERLINES),
            ),
            &theme,
        );
        assert!(curly.underline);
        assert!(curly.wavy_underline);
        assert!(!curly.double_underline);
        assert!(!curly.bold && !curly.italic && !curly.strikethrough);

        let double = resolve_paint(
            resolved(StyleColor::Default, StyleColor::Default, StyleFlags::ALL_UNDERLINES),
            &theme,
        );
        assert!(double.underline && double.double_underline);
        assert!(!double.wavy_underline, "double underline must be distinct from wavy");

        let single = resolve_paint(
            resolved(StyleColor::Default, StyleColor::Default, StyleFlags::UNDERLINE),
            &theme,
        );
        assert!(single.underline && !single.wavy_underline && !single.double_underline);
    }

    #[test]
    fn bold_base_ansi_promotes_to_bright_palette() {
        let theme = theme();
        let bold_red = resolve_paint(
            resolved(StyleColor::Ansi(1), StyleColor::Default, StyleFlags::BOLD),
            &theme,
        );
        assert_eq!(bold_red.fg, theme.ansi.get(9).unwrap());
        assert!(bold_red.bold);
        // Bright color stays as-is, default color is untouched.
        let bold_bright = resolve_paint(
            resolved(StyleColor::Ansi(12), StyleColor::Default, StyleFlags::BOLD),
            &theme,
        );
        assert_eq!(bold_bright.fg, theme.ansi.get(12).unwrap());
        let bold_default = resolve_paint(
            resolved(StyleColor::Default, StyleColor::Default, StyleFlags::BOLD),
            &theme,
        );
        assert_eq!(bold_default.fg, theme.token(TokenKey::TextPrimary));
    }

    #[test]
    fn dim_and_hidden_adjust_foreground() {
        let theme = theme();
        assert_eq!(blend(Color::rgb(200, 200, 200), Color::rgb(0, 0, 0), 0.6), Color::rgb(120, 120, 120));

        let dim = resolve_paint(
            resolved(StyleColor::Rgb(200, 200, 200), StyleColor::Rgb(0, 0, 0), StyleFlags::DIM),
            &theme,
        );
        assert_eq!(dim.fg, Color::rgb(120, 120, 120));
        assert_eq!(dim.bg, Some(Color::rgb(0, 0, 0)));

        let hidden = resolve_paint(
            resolved(StyleColor::Rgb(200, 200, 200), StyleColor::Rgb(1, 1, 1), StyleFlags::HIDDEN),
            &theme,
        );
        assert_eq!(hidden.fg, Color::rgb(1, 1, 1));
        let hidden_default = resolve_paint(
            resolved(StyleColor::Rgb(200, 200, 200), StyleColor::Default, StyleFlags::HIDDEN),
            &theme,
        );
        assert_eq!(hidden_default.fg, theme.token(TokenKey::BgTerminal));
    }

    #[test]
    fn extended_style_flag_is_opaque_to_the_paint_mapper() {
        // Sanity: extended ids are resolved by terminal-render before reaching
        // resolve_paint; the flag constant itself is re-exported for callers.
        assert_eq!(EXTENDED_STYLE_FLAG, 1 << 31);
    }

    #[test]
    fn highlight_overlay_resolves_hex_and_theme_tokens() {
        let theme = theme();
        let style = HighlightStyle {
            fg: Some(dotterm_logging::HighlightColor::parse("#FF6B6B")),
            bg: Some(dotterm_logging::HighlightColor::parse("token:status.danger")),
            bold: Some(true),
            invert: Some(false),
            ..Default::default()
        };
        let overlay = resolve_highlight_overlay(&style, &theme);
        assert_eq!(overlay.fg, Some(StyleColor::Rgb(0xFF, 0x6B, 0x6B)));
        let danger = theme.token(TokenKey::StatusDanger);
        assert_eq!(overlay.bg, Some(StyleColor::Rgb(danger.r, danger.g, danger.b)));
        assert_eq!(overlay.bold, Some(true));
        assert_eq!(overlay.invert, Some(false));
        assert_eq!(overlay.italic, None);

        // Overlay applies on top of an existing cell style using resolved paint.
        let base = ResolvedStyle::new(
            StyleColor::Ansi(2),
            StyleColor::Default,
            StyleFlags::ITALIC | StyleFlags::INVERSE,
        );
        let applied = resolve_paint(overlay.apply(base), &theme);
        assert_eq!(applied.fg, Color::rgb(0xFF, 0x6B, 0x6B));
        assert_eq!(applied.bg, Some(danger));
        assert!(applied.bold && applied.italic);
        assert!(!applied.wavy_underline && !applied.strikethrough);
    }
}
