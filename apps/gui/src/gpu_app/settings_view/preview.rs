//! Settings view rendering — preview.

use super::*;

// Terminal previews / theme swatches
// ---------------------------------------------------------------------------

pub(super) struct PreviewStyle {
    font_family: String,
    font_size: f32,
    line_height: f32,
    ligatures: bool,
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

pub(super) fn render_preview(style: &PreviewStyle, p: &Palette) -> AnyElement {
    let line_h = (style.font_size * style.line_height).max(style.font_size + 3.0);
    let cell_w = (style.font_size * 0.6).max(2.0);
    let (cursor_dx, cursor_dy, cursor_w, cursor_h) =
        cursor_rect(style.cursor_shape, cell_w, line_h);
    let cursor_visible = !style.cursor_blink || style.cursor_blink_visible;
    let cursor = if cursor_visible {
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
        div()
            .w(px(cell_w))
            .h(px(line_h))
            .flex_shrink_0()
            .into_any_element()
    };
    let mut container = div()
        .flex()
        .flex_col()
        .w_full()
        .rounded(p.metric_rem(MetricsKey::RadiusMd))
        .p(p.metric_rem(MetricsKey::PreviewPadding))
        .bg(style.bg)
        .font_family(style.font_family.clone())
        .font_weight(FontWeight(style.font_weight.clamp(100, 900) as f32))
        .text_size(px(style.font_size))
        .text_color(style.fg);
    if !style.ligatures {
        container = container.font_features(gpui::FontFeatures::disable_ligatures());
    }
    let line = |segments: Vec<(String, gpui::Rgba, bool)>| -> AnyElement {
        div()
            .flex()
            .items_center()
            .h(px(line_h))
            .children(segments.into_iter().map(|(text, color, bold)| {
                div()
                    .text_size(px(style.font_size))
                    .text_color(color)
                    .font_weight(FontWeight(if bold {
                        style.font_weight_bold.clamp(100, 900) as f32
                    } else {
                        style.font_weight.clamp(100, 900) as f32
                    }))
                    .child(SharedString::from(text))
                    .into_any_element()
            }))
            .into_any_element()
    };
    container
        .child(line(vec![
            ("john@doe-pc".to_string(), style.green, true),
            ("$ ".to_string(), style.fg, false),
            ("ls".to_string(), style.fg, false),
        ]))
        .child(line(vec![
            ("-rwxr-xr-x 1 root ".to_string(), style.fg, false),
            ("Documents".to_string(), style.yellow, true),
        ]))
        .child(line(vec![
            ("-rwxr-xr-x 1 root ".to_string(), style.fg, false),
            ("Downloads".to_string(), style.green, true),
        ]))
        .child(line(vec![
            ("-rwxr-xr-x 1 root ".to_string(), style.fg, false),
            ("Pictures".to_string(), style.magenta, true),
        ]))
        .child(line(vec![
            ("-rwxr-xr-x 1 root ".to_string(), style.fg, false),
            ("Music".to_string(), style.cyan, true),
        ]))
        .child(
            div()
                .flex()
                .items_center()
                .h(px(line_h))
                .child(
                    div()
                        .text_size(px(style.font_size))
                        .text_color(style.prompt)
                        .font_weight(FontWeight(style.font_weight_bold.clamp(100, 900) as f32))
                        .child(SharedString::from("> ".to_string())),
                )
                .child(cursor),
        )
        .into_any_element()
}

pub(super) fn render_font_preview(
    settings: GuiSettings,
    cursor_shape: CursorShapePref,
    cursor_blink: bool,
    cursor_blink_visible: bool,
    theme: &dotterm_theme::ResolvedTheme,
    p: &Palette,
) -> AnyElement {
    let style = PreviewStyle {
        font_family: settings.mono_font,
        font_size: settings.mono_size,
        line_height: settings.line_height,
        ligatures: settings.ligatures,
        font_weight: settings.font_weight,
        font_weight_bold: settings.font_weight_bold,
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
    };
    render_preview(&style, p)
}

pub(super) fn render_theme_preview(
    theme: &dotterm_theme::ResolvedTheme,
    settings: &GuiSettings,
    cursor_shape: CursorShapePref,
    p: &Palette,
) -> AnyElement {
    let style = PreviewStyle {
        font_family: settings.mono_font.clone(),
        font_size: settings.mono_size.clamp(11.0, 16.0),
        line_height: settings.line_height.clamp(1.1, 1.6),
        ligatures: settings.ligatures,
        font_weight: settings.font_weight,
        font_weight_bold: settings.font_weight_bold,
        cursor_shape,
        cursor_blink: false,
        cursor_blink_visible: true,
        bg: to_gpui(theme.token(TokenKey::BgTerminal)),
        fg: to_gpui(theme.token(TokenKey::TextPrimary)),
        prompt: to_gpui(theme.token(TokenKey::AccentPrimary)),
        green: to_gpui(theme.ansi.green),
        yellow: to_gpui(theme.ansi.yellow),
        cyan: to_gpui(theme.ansi.cyan),
        magenta: to_gpui(theme.ansi.magenta),
    };
    render_preview(&style, p)
}

pub(super) fn render_theme_swatches(theme: &dotterm_theme::ResolvedTheme, p: &Palette) -> AnyElement {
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

