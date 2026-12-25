//! Crisp monochrome inline SVG icons for the GUI chrome (Tabby-style line
//! icons). GPUI renders the SVG alpha mask tinted with the element's text
//! color, so every icon follows the active theme token without image assets.

use gpui::{px, svg, Rgba, Styled, Svg};

fn bytes(name: &str) -> &'static [u8] {
    match name {
        "plus" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 3.25v9.5M3.25 8h9.5" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round"/></svg>"#,
        "panel-left" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="2.25" y="2.25" width="11.5" height="11.5" rx="2" fill="none" stroke="black" stroke-width="1.4"/><path d="M6.25 2.25v11.5" fill="none" stroke="black" stroke-width="1.4"/></svg>"#,
        "panel-bottom" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="2.25" y="2.25" width="11.5" height="11.5" rx="2" fill="none" stroke="black" stroke-width="1.4"/><path d="M2.25 9.75h11.5" fill="none" stroke="black" stroke-width="1.4"/></svg>"#,
        "gear" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="2.15" fill="none" stroke="black" stroke-width="1.35"/><path d="M9.05 1.95l.25 1.5a4.55 4.55 0 011.32.76l1.43-.49.88 1.53-1.11 1.04a4.55 4.55 0 010 1.62l1.11 1.04-.88 1.53-1.43-.49a4.55 4.55 0 01-1.32.76l-.25 1.5H6.95l-.25-1.5a4.55 4.55 0 01-1.32-.76l-1.43.49-.88-1.53 1.11-1.04a4.55 4.55 0 010-1.62L3.07 5.29l.88-1.53 1.43.49a4.55 4.55 0 011.32-.76l.25-1.5h1.1z" fill="none" stroke="black" stroke-width="1.25" stroke-linejoin="round"/></svg>"#,
        "min" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3 8.25h10" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round"/></svg>"#,
        "max" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="3.1" y="3.1" width="9.8" height="9.8" rx="1" fill="none" stroke="black" stroke-width="1.4"/></svg>"#,
        "close" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3.6 3.6l8.8 8.8M12.4 3.6l-8.8 8.8" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round"/></svg>"#,
        "terminal" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3 4.4l3.4 3.6L3 11.6M7.6 11.6h5.2" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "git" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="4.6" cy="3.7" r="1.55" fill="none" stroke="black" stroke-width="1.35"/><circle cx="4.6" cy="12.3" r="1.55" fill="none" stroke="black" stroke-width="1.35"/><circle cx="11.4" cy="6.2" r="1.55" fill="none" stroke="black" stroke-width="1.35"/><path d="M4.6 5.25v5.5M4.6 9.4c0-1.9 2.1-2.9 5.3-2.9" fill="none" stroke="black" stroke-width="1.35" stroke-linecap="round"/></svg>"#,
        "windows" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2.6 3l5-.7v5.1H2.6V3zM8.5 2.2l4.9-.7v6H8.5V2.2zM2.6 8.4h5v4.9l-5-.7V8.4zM8.5 8.4h4.9v5.8l-4.9-.7V8.4z" fill="black"/></svg>"#,
        "linux" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.4" fill="none" stroke="black" stroke-width="1.3"/><circle cx="8" cy="3.9" r="1.15" fill="black"/><circle cx="4.5" cy="9.5" r="1.15" fill="black"/><circle cx="11.5" cy="9.5" r="1.15" fill="black"/></svg>"#,
        "folder" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2.25 4.5a1.5 1.5 0 011.5-1.5h2.4c.4 0 .78.16 1.06.44l.8.8h4.24a1.5 1.5 0 011.5 1.5v5.76a1.5 1.5 0 01-1.5 1.5h-8.5a1.5 1.5 0 01-1.5-1.5V4.5z" fill="none" stroke="black" stroke-width="1.35" stroke-linejoin="round"/></svg>"#,
        "browsers" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="5.15" y="2.15" width="8.7" height="9.7" rx="1.6" fill="none" stroke="black" stroke-width="1.4"/><path d="M3.15 4.6v7.3a1.6 1.6 0 001.6 1.6h6.6" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round"/></svg>"#,
        "ssh" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3 5.5h10M11 3.5l2 2-2 2M13 10.5H3M5 8.5l-2 2 2 2" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "wsl" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="2.25" y="3.25" width="11.5" height="8" rx="1.6" fill="none" stroke="black" stroke-width="1.4"/><path d="M5.5 13.25h5M8 11.25v2" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round"/></svg>"#,
        "serial" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="4.25" y="4.25" width="7.5" height="7.5" rx="1.2" fill="none" stroke="black" stroke-width="1.4"/><path d="M6 2.25v2M10 2.25v2M6 11.75v2M10 11.75v2M2.25 6h2M2.25 10h2M11.75 6h2M11.75 10h2" fill="none" stroke="black" stroke-width="1.35" stroke-linecap="round"/></svg>"#,
        "telnet" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5" fill="none" stroke="black" stroke-width="1.35"/><path d="M2.5 8h11M8 2.5c2 1.6 2 9.4 0 11M8 2.5c-2 1.6-2 9.4 0 11" fill="none" stroke="black" stroke-width="1.25"/></svg>"#,
        "play" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M5.25 3.85c0-.58.63-.94 1.13-.64l6.2 3.95c.48.3.48 1 0 1.3l-6.2 3.95a.75.75 0 01-1.13-.64V3.85z" fill="black"/></svg>"#,
        "edit" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3 13l.8-2.8 7.4-7.4a1.4 1.4 0 012 2L5.8 12.2 3 13z" fill="none" stroke="black" stroke-width="1.4" stroke-linejoin="round"/><path d="M10.4 3.6l2 2" fill="none" stroke="black" stroke-width="1.4"/></svg>"#,
        "external" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M6.5 3.5H3.75A1.25 1.25 0 002.5 4.75v7.5A1.25 1.25 0 003.75 13.5h7.5a1.25 1.25 0 001.25-1.25V9.5" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round"/><path d="M9.25 2.75h4v4M13 3l-6.2 6.2" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "copy" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="5.25" y="5.25" width="7.5" height="7.5" rx="1.4" fill="none" stroke="black" stroke-width="1.4"/><path d="M10.75 5.25V4A1.25 1.25 0 009.5 2.75H4A1.25 1.25 0 002.75 4v5.5A1.25 1.25 0 004 10.75h1.25" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round"/></svg>"#,
        "rotate" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M13 8a5 5 0 11-1.45-3.5M13 2.75v2.5h-2.5" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "search" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="7" cy="7" r="4.25" fill="none" stroke="black" stroke-width="1.4"/><path d="M10.25 10.25L13.5 13.5" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round"/></svg>"#,
        "send" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 12.5V3.75M4.5 7.25L8 3.75l3.5 3.5" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "chevron-down" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3.75 6l4.25 4.25L12.25 6" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "chevron-up" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3.75 10L8 5.75 12.25 10" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "check" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3 8.5l3.2 3.2L13 4.8" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "paste" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="3.25" y="3.25" width="8.25" height="10" rx="1.4" fill="none" stroke="black" stroke-width="1.4"/><path d="M5.75 2.5h3.5v2.25h-3.5z" fill="none" stroke="black" stroke-width="1.35" stroke-linejoin="round"/><path d="M5.5 7.4h4M5.5 9.9h2.8" fill="none" stroke="black" stroke-width="1.35" stroke-linecap="round"/></svg>"#,
        "select-all" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="2.5" y="2.5" width="11" height="11" rx="1.6" fill="none" stroke="black" stroke-width="1.4" stroke-dasharray="2.4 1.8"/><path d="M5 8l2 2 4-4.2" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "clear" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3.6 3.6l8.8 8.8M12.4 3.6l-8.8 8.8" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round"/><path d="M2.5 13.25h11" fill="none" stroke="black" stroke-width="1.3" stroke-linecap="round"/></svg>"#,
        "record" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="4.35" fill="black"/></svg>"#,
        "record-ring" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.1" fill="none" stroke="black" stroke-width="1.35"/><circle cx="8" cy="8" r="2.35" fill="black"/></svg>"#,
        "pause" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="4.85" y="3.7" width="2.25" height="8.6" rx="1.12" fill="black"/><rect x="8.9" y="3.7" width="2.25" height="8.6" rx="1.12" fill="black"/></svg>"#,
        "alert" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 2.6l5.6 10H2.4L8 2.6z" fill="none" stroke="black" stroke-width="1.4" stroke-linejoin="round"/><path d="M8 6.2v3.1M8 11.3h.01" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round"/></svg>"#,
        _ => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3 4.4l3.4 3.6L3 11.6M7.6 11.6h5.2" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
    }
}

/// Render a monochrome line icon at `size` (logical px) tinted `color`.
pub(super) fn icon(name: &str, size: f32, color: Rgba) -> Svg {
    svg()
        .data(bytes(name))
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
        .text_color(color)
}

/// Render a validated custom SVG from Core (`icon: custom:<name>`), tinted
/// `color` as a monochrome alpha mask like the built-in icons.
pub(super) fn custom_svg(data: &str, size: f32, color: Rgba) -> Svg {
    svg()
        .data(data.as_bytes())
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
        .text_color(color)
}
