//! Crisp monochrome inline SVG icons for the GUI chrome (Tabby-style line
//! icons). GPUI renders the SVG alpha mask tinted with the element's text
//! color, so every icon follows the active theme token without image assets.

use rabby_theme::MetricsKey;
use gpui::{svg, Rgba, Styled, Svg};

use super::util::Palette;

/// Shared icon names for folder/import actions (docs/12 §3.3):
/// - open existing folder: `folder-open`;
/// - select/choose a folder: `folder`;
/// - import a file: `upload`.
pub(super) const FOLDER_OPEN_ICON: &str = "folder-open";
pub(super) const FOLDER_CHOOSE_ICON: &str = "folder";
pub(super) const IMPORT_ICON: &str = "upload";

fn bytes(name: &str) -> &'static [u8] {
    match name {
        "plus" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 3.25v9.5M3.25 8h9.5" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round"/></svg>"#,
        "panel-left" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="2.25" y="2.25" width="11.5" height="11.5" rx="2" fill="none" stroke="black" stroke-width="1.4"/><path d="M6.25 2.25v11.5" fill="none" stroke="black" stroke-width="1.4"/></svg>"#,
        "panel-bottom" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="2.25" y="2.25" width="11.5" height="11.5" rx="2" fill="none" stroke="black" stroke-width="1.4"/><path d="M2.25 9.75h11.5" fill="none" stroke="black" stroke-width="1.4"/></svg>"#,
        "gear" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="2.15" fill="none" stroke="black" stroke-width="1.35"/><path d="M9.05 1.95l.25 1.5a4.55 4.55 0 011.32.76l1.43-.49.88 1.53-1.11 1.04a4.55 4.55 0 010 1.62l1.11 1.04-.88 1.53-1.43-.49a4.55 4.55 0 01-1.32.76l-.25 1.5H6.95l-.25-1.5a4.55 4.55 0 01-1.32-.76l-1.43.49-.88-1.53 1.11-1.04a4.55 4.55 0 010-1.62L3.07 5.29l.88-1.53 1.43.49a4.55 4.55 0 011.32-.76l.25-1.5h1.1z" fill="none" stroke="black" stroke-width="1.25" stroke-linejoin="round"/></svg>"#,
        "bolt" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M9.1 1.8 3.7 8.9h3.5L6.7 14.2 12.3 7.1H8.8l.3-5.3z" fill="none" stroke="black" stroke-width="1.3" stroke-linejoin="round"/></svg>"#,
        "bolt-fill" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M9.1 1.8 3.7 8.9h3.5L6.7 14.2 12.3 7.1H8.8l.3-5.3z" fill="black" stroke="black" stroke-width="0.8" stroke-linejoin="round"/></svg>"#,
        "min" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3 8.25h10" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round"/></svg>"#,
        "max" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="3.1" y="3.1" width="9.8" height="9.8" rx="1" fill="none" stroke="black" stroke-width="1.4"/></svg>"#,
        "close" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3.6 3.6l8.8 8.8M12.4 3.6l-8.8 8.8" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round"/></svg>"#,
        "history" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3.15 8a4.85 4.85 0 1 0 1.42-3.43M3.15 2.8v2.45h2.45" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/><path d="M8 4.95v3.3l2.15 1.3" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "terminal" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3 4.4l3.4 3.6L3 11.6M7.6 11.6h5.2" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "git" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="4.6" cy="3.7" r="1.55" fill="none" stroke="black" stroke-width="1.35"/><circle cx="4.6" cy="12.3" r="1.55" fill="none" stroke="black" stroke-width="1.35"/><circle cx="11.4" cy="6.2" r="1.55" fill="none" stroke="black" stroke-width="1.35"/><path d="M4.6 5.25v5.5M4.6 9.4c0-1.9 2.1-2.9 5.3-2.9" fill="none" stroke="black" stroke-width="1.35" stroke-linecap="round"/></svg>"#,
        "windows" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2.6 3l5-.7v5.1H2.6V3zM8.5 2.2l4.9-.7v6H8.5V2.2zM2.6 8.4h5v4.9l-5-.7V8.4zM8.5 8.4h4.9v5.8l-4.9-.7V8.4z" fill="black"/></svg>"#,
        "linux" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.4" fill="none" stroke="black" stroke-width="1.3"/><circle cx="8" cy="3.9" r="1.15" fill="black"/><circle cx="4.5" cy="9.5" r="1.15" fill="black"/><circle cx="11.5" cy="9.5" r="1.15" fill="black"/></svg>"#,
        "folder" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2.25 4.5a1.5 1.5 0 011.5-1.5h2.4c.4 0 .78.16 1.06.44l.8.8h4.24a1.5 1.5 0 011.5 1.5v5.76a1.5 1.5 0 01-1.5 1.5h-8.5a1.5 1.5 0 01-1.5-1.5V4.5z" fill="none" stroke="black" stroke-width="1.35" stroke-linejoin="round"/></svg>"#,
        "browsers" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="5.15" y="2.15" width="8.7" height="9.7" rx="1.6" fill="none" stroke="black" stroke-width="1.4"/><path d="M3.15 4.6v7.3a1.6 1.6 0 001.6 1.6h6.6" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round"/></svg>"#,
        "plug" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M6.1 2.25v2.9M9.9 2.25v2.9M4.35 5.15h7.3v1.6a3.65 3.65 0 01-7.3 0V5.15zM8 10.4v1.65c0 .95-.75 1.7-1.7 1.7H5.1" fill="none" stroke="black" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "highlighter" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M9.35 2.85l3.8 3.8-5.15 5.15H4.2V7.95l5.15-5.1z" fill="none" stroke="black" stroke-width="1.35" stroke-linejoin="round"/><path d="M7.35 4.95l3.7 3.7M2.5 13.4h11" fill="none" stroke="black" stroke-width="1.35" stroke-linecap="round"/></svg>"#,
        "ssh" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3 5.5h10M11 3.5l2 2-2 2M13 10.5H3M5 8.5l-2 2 2 2" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "wsl" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="2.25" y="3.25" width="11.5" height="8" rx="1.6" fill="none" stroke="black" stroke-width="1.4"/><path d="M5.5 13.25h5M8 11.25v2" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round"/></svg>"#,
        "serial" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="4.25" y="4.25" width="7.5" height="7.5" rx="1.2" fill="none" stroke="black" stroke-width="1.4"/><path d="M6 2.25v2M10 2.25v2M6 11.75v2M10 11.75v2M2.25 6h2M2.25 10h2M11.75 6h2M11.75 10h2" fill="none" stroke="black" stroke-width="1.35" stroke-linecap="round"/></svg>"#,
        "telnet" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5" fill="none" stroke="black" stroke-width="1.35"/><path d="M2.5 8h11M8 2.5c2 1.6 2 9.4 0 11M8 2.5c-2 1.6-2 9.4 0 11" fill="none" stroke="black" stroke-width="1.25"/></svg>"#,
        "play" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M5.25 3.85c0-.58.63-.94 1.13-.64l6.2 3.95c.48.3.48 1 0 1.3l-6.2 3.95a.75.75 0 01-1.13-.64V3.85z" fill="black"/></svg>"#,
        "edit" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3 13l.8-2.8 7.4-7.4a1.4 1.4 0 012 2L5.8 12.2 3 13z" fill="none" stroke="black" stroke-width="1.4" stroke-linejoin="round"/><path d="M10.4 3.6l2 2" fill="none" stroke="black" stroke-width="1.4"/></svg>"#,
        "copy" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="5.25" y="5.25" width="7.5" height="7.5" rx="1.4" fill="none" stroke="black" stroke-width="1.4"/><path d="M10.75 5.25V4A1.25 1.25 0 009.5 2.75H4A1.25 1.25 0 002.75 4v5.5A1.25 1.25 0 004 10.75h1.25" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round"/></svg>"#,
        "trash" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3 4.5h10M6.25 4.5V3.25a.75.75 0 01.75-.75h2a.75.75 0 01.75.75V4.5M4.25 4.5l.55 8.1a1.25 1.25 0 001.25 1.15h3.9a1.25 1.25 0 001.25-1.15l.55-8.1M6.6 7v4.1M9.4 7v4.1" fill="none" stroke="black" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "rotate" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M13 8a5 5 0 11-1.45-3.5M13 2.75v2.5h-2.5" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "refresh" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M13 8a5 5 0 11-1.45-3.5M13 2.75v2.5h-2.5" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "eye" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M1.75 8s2.3-4.1 6.25-4.1S14.25 8 14.25 8s-2.3 4.1-6.25 4.1S1.75 8 1.75 8z" fill="none" stroke="black" stroke-width="1.35" stroke-linejoin="round"/><circle cx="8" cy="8" r="1.9" fill="none" stroke="black" stroke-width="1.35"/></svg>"#,
        "eye-off" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M1.75 8s2.3-4.1 6.25-4.1S14.25 8 14.25 8s-2.3 4.1-6.25 4.1S1.75 8 1.75 8z" fill="none" stroke="black" stroke-width="1.35" stroke-linejoin="round"/><circle cx="8" cy="8" r="1.9" fill="none" stroke="black" stroke-width="1.35"/><path d="M2.55 2.55l10.9 10.9" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round"/></svg>"#,
        "search" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="7" cy="7" r="4.25" fill="none" stroke="black" stroke-width="1.4"/><path d="M10.25 10.25L13.5 13.5" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round"/></svg>"#,
        "send" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 12.5V3.75M4.5 7.25L8 3.75l3.5 3.5" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "send-message" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M14.4 1.6L9.7 14.4 7.2 8.8 1.6 6.3 14.4 1.6z" fill="none" stroke="black" stroke-width="1.4" stroke-linejoin="round" stroke-linecap="round"/><path d="M14.4 1.6L7.2 8.8" fill="none" stroke="black" stroke-width="1.3" stroke-linecap="round"/></svg>"#,
        "chevron-down" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3.75 6l4.25 4.25L12.25 6" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "caret-down" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M4 6l4 4 4-4z" fill="black"/></svg>"#,
        "caret-right" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M6 4l4 4-4 4z" fill="black"/></svg>"#,
        "eye-slash" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M1.5 8s2.35-4.2 6.5-4.2S14.5 8 14.5 8s-2.35 4.2-6.5 4.2S1.5 8 1.5 8z" fill="none" stroke="black" stroke-width="1.35" stroke-linejoin="round"/><circle cx="8" cy="8" r="1.9" fill="none" stroke="black" stroke-width="1.35"/><path d="M2.4 2.4l11.2 11.2" fill="none" stroke="black" stroke-width="1.45" stroke-linecap="round"/></svg>"#,
        "folder-open" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2.25 11.2V4.5a1.5 1.5 0 011.5-1.5h2.3c.4 0 .78.16 1.06.44l.8.8h3.34a1.5 1.5 0 011.5 1.5v1.1" fill="none" stroke="black" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/><path d="M2.4 12.3l1.35-4a1.25 1.25 0 011.18-.86h8.55a.9.9 0 01.86 1.16l-1.25 3.84a1.25 1.25 0 01-1.18.86H3.55a1.2 1.2 0 01-1.15-1z" fill="none" stroke="black" stroke-width="1.35" stroke-linejoin="round"/></svg>"#,
        "lightbulb" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M5.55 10.35a4.1 4.1 0 112.9 0c-.4.42-.62.95-.62 1.55H6.17c0-.6-.22-1.13-.62-1.55z" fill="none" stroke="black" stroke-width="1.35" stroke-linejoin="round"/><path d="M6.5 13.1h3M6.95 14.5h2.1" fill="none" stroke="black" stroke-width="1.35" stroke-linecap="round"/></svg>"#,
        "user-secret" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="5.1" r="2.1" fill="none" stroke="black" stroke-width="1.35"/><path d="M3.4 13.2c.55-2.55 2.35-3.95 4.6-3.95s4.05 1.4 4.6 3.95" fill="none" stroke="black" stroke-width="1.35" stroke-linecap="round"/><path d="M4.1 5.05h7.8" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round"/></svg>"#,
        "desktop" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="2" y="2.5" width="12" height="8" rx="1.5" fill="none" stroke="black" stroke-width="1.35"/><path d="M5.5 13.2h5M8 10.5v2.7" fill="none" stroke="black" stroke-width="1.35" stroke-linecap="round"/></svg>"#,
        "network-wired" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="5.5" y="1.75" width="5" height="3.5" rx=".9" fill="none" stroke="black" stroke-width="1.3"/><rect x="1.75" y="10.75" width="5" height="3.5" rx=".9" fill="none" stroke="black" stroke-width="1.3"/><rect x="9.25" y="10.75" width="5" height="3.5" rx=".9" fill="none" stroke="black" stroke-width="1.3"/><path d="M8 5.25v2.5M4.25 10.75V7.75h7.5v3" fill="none" stroke="black" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "pencil" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3 13l.8-2.8 7.4-7.4a1.4 1.4 0 012 2L5.8 12.2 3 13z" fill="none" stroke="black" stroke-width="1.4" stroke-linejoin="round"/><path d="M10.4 3.6l2 2" fill="none" stroke="black" stroke-width="1.4"/></svg>"#,
        "arrow-right" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2.25 8h11.25M9.5 4.25L13.25 8l-3.75 3.75" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "chevron-up" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3.75 10L8 5.75 12.25 10" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "chevron-right" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M6 3.75L10.25 8 6 12.25" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "star" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 2.1l1.83 3.7 4.08.59-2.95 2.88.7 4.07L8 11.42l-3.66 1.92.7-4.07-2.95-2.88 4.08-.59L8 2.1z" fill="none" stroke="black" stroke-width="1.3" stroke-linejoin="round"/></svg>"#,
        "star-fill" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 2.1l1.83 3.7 4.08.59-2.95 2.88.7 4.07L8 11.42l-3.66 1.92.7-4.07-2.95-2.88 4.08-.59L8 2.1z" fill="black"/></svg>"#,
        "check" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3 8.5l3.2 3.2L13 4.8" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "paste" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="3.25" y="3.25" width="8.25" height="10" rx="1.4" fill="none" stroke="black" stroke-width="1.4"/><path d="M5.75 2.5h3.5v2.25h-3.5z" fill="none" stroke="black" stroke-width="1.35" stroke-linejoin="round"/><path d="M5.5 7.4h4M5.5 9.9h2.8" fill="none" stroke="black" stroke-width="1.35" stroke-linecap="round"/></svg>"#,
        "select-all" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="2.5" y="2.5" width="11" height="11" rx="1.6" fill="none" stroke="black" stroke-width="1.4" stroke-dasharray="2.4 1.8"/><path d="M5 8l2 2 4-4.2" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "clear" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3.6 3.6l8.8 8.8M12.4 3.6l-8.8 8.8" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round"/><path d="M2.5 13.25h11" fill="none" stroke="black" stroke-width="1.3" stroke-linecap="round"/></svg>"#,
        "record" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="4.35" fill="black"/></svg>"#,
        "record-ring" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.1" fill="none" stroke="black" stroke-width="1.35"/><circle cx="8" cy="8" r="2.35" fill="black"/></svg>"#,
        "pause" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="4.85" y="3.7" width="2.25" height="8.6" rx="1.12" fill="black"/><rect x="8.9" y="3.7" width="2.25" height="8.6" rx="1.12" fill="black"/></svg>"#,
        "alert" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 2.6l5.6 10H2.4L8 2.6z" fill="none" stroke="black" stroke-width="1.4" stroke-linejoin="round"/><path d="M8 6.2v3.1M8 11.3h.01" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round"/></svg>"#,
        // Settings navigation / Tabby-style FontAwesome-compatible glyphs.
        "window-maximize" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512"><path d="M.3 89.5C.1 91.6 0 93.8 0 96L0 224 0 416c0 35.3 28.7 64 64 64l384 0c35.3 0 64-28.7 64-64l0-192 0-128c0-35.3-28.7-64-64-64L64 32c-2.2 0-4.4 .1-6.5 .3c-9.2 .9-17.8 3.8-25.5 8.2C21.8 46.5 13.4 55.1 7.7 65.5c-3.9 7.3-6.5 15.4-7.4 24zM48 224l416 0 0 192c0 8.8-7.2 16-16 16L64 432c-8.8 0-16-7.2-16-16l0-192z"/></svg>"#,
        "font" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 448 512"><path d="M254 52.8C249.3 40.3 237.3 32 224 32s-25.3 8.3-30 20.8L57.8 416 32 416c-17.7 0-32 14.3-32 32s14.3 32 32 32l96 0c17.7 0 32-14.3 32-32s-14.3-32-32-32l-1.8 0 18-48 159.6 0 18 48-1.8 0c-17.7 0-32 14.3-32 32s14.3 32 32 32l96 0c17.7 0 32-14.3 32-32s-14.3-32-32-32l-25.8 0L254 52.8zM279.8 304l-111.6 0L224 155.1 279.8 304z"/></svg>"#,
        "palette" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 2.2a5.8 5.8 0 100 11.6c1.1 0 1.8-.7 1.8-1.5 0-.5-.2-.8-.2-1.1 0-.5.4-.8 1-.8h1.2c.9 0 1.8-.7 1.8-1.9A6.1 6.1 0 008 2.2z" fill="none" stroke="black" stroke-width="1.3" stroke-linejoin="round"/><circle cx="5.2" cy="7" r=".85" fill="black"/><circle cx="7.3" cy="5.1" r=".85" fill="black"/><circle cx="10" cy="5.9" r=".85" fill="black"/></svg>"#,
        "cloud" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M4.6 12.4h6.9a2.5 2.5 0 00.4-5 3.7 3.7 0 00-7.1-.8A3 3 0 004.6 12.4z" fill="none" stroke="black" stroke-width="1.3" stroke-linejoin="round"/></svg>"#,
        "keyboard" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="1.9" y="3.75" width="12.2" height="8.5" rx="1.5" fill="none" stroke="black" stroke-width="1.35"/><circle cx="4.5" cy="6.2" r=".55" fill="black"/><circle cx="6.8" cy="6.2" r=".55" fill="black"/><circle cx="9.2" cy="6.2" r=".55" fill="black"/><circle cx="11.5" cy="6.2" r=".55" fill="black"/><circle cx="4.5" cy="8.5" r=".55" fill="black"/><circle cx="6.8" cy="8.5" r=".55" fill="black"/><circle cx="9.2" cy="8.5" r=".55" fill="black"/><circle cx="11.5" cy="8.5" r=".55" fill="black"/><path d="M5.2 10.55h5.6" fill="none" stroke="black" stroke-width="1.35" stroke-linecap="round"/></svg>"#,
        "list" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M5.6 3.8h8M5.6 8h8M5.6 12.2h8" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round"/><circle cx="2.7" cy="3.8" r="1" fill="black"/><circle cx="2.7" cy="8" r="1" fill="black"/><circle cx="2.7" cy="12.2" r="1" fill="black"/></svg>"#,
        "puzzle" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3.2 6.3V3.4c0-.4.3-.7.7-.7h2.5c0-.9.6-1.5 1.5-1.5s1.5.6 1.5 1.5h2.4c.4 0 .7.3.7.7v2.5c.9 0 1.5.6 1.5 1.5s-.6 1.5-1.5 1.5v2.4c0 .4-.3.7-.7.7h-2.5c0 .9-.6 1.5-1.5 1.5s-1.5-.6-1.5-1.5H3.9c-.4 0-.7-.3-.7-.7v-2.4c-.9 0-1.5-.6-1.5-1.5s.6-1.5 1.5-1.5z" fill="none" stroke="black" stroke-width="1.25" stroke-linejoin="round"/></svg>"#,
        "bars" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2.5 4.2h11M2.5 8h11M2.5 11.8h11" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round"/></svg>"#,
        "globe" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5" fill="none" stroke="black" stroke-width="1.35"/><path d="M2.5 8h11M8 2.5c2 1.6 2 9.4 0 11M8 2.5c-2 1.6-2 9.4 0 11" fill="none" stroke="black" stroke-width="1.25"/></svg>"#,
        "key" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512"><path d="M336 352c97.2 0 176-78.8 176-176S433.2 0 336 0S160 78.8 160 176c0 18.7 2.9 36.8 8.3 53.7L7 391c-4.5 4.5-7 10.6-7 17l0 80c0 13.3 10.7 24 24 24l80 0c13.3 0 24-10.7 24-24l0-40 40 0c13.3 0 24-10.7 24-24l0-40 40 0c6.4 0 12.5-2.5 17-7l33.3-33.3c16.9 5.4 35 8.3 53.7 8.3zM376 96a40 40 0 1 1 0 80 40 40 0 1 1 0-80z"/></svg>"#,
        "window" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="2.25" y="2.75" width="11.5" height="10.5" rx="1.6" fill="none" stroke="black" stroke-width="1.35"/><path d="M2.25 6h11.5" fill="none" stroke="black" stroke-width="1.35"/><circle cx="4.4" cy="4.4" r=".55" fill="black"/><circle cx="6.2" cy="4.4" r=".55" fill="black"/></svg>"#,
        "code" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M5.6 4.4L2.15 8l3.45 3.6M10.4 4.4L13.85 8l-3.45 3.6M9.1 3.15L6.9 12.85" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "bug" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512"><path d="M256 0c53 0 96 43 96 96l0 3.6c0 15.7-12.7 28.4-28.4 28.4l-135.1 0c-15.7 0-28.4-12.7-28.4-28.4l0-3.6c0-53 43-96 96-96zM41.4 105.4c12.5-12.5 32.8-12.5 45.3 0l64 64c.7 .7 1.3 1.4 1.9 2.1c14.2-7.3 30.4-11.4 47.5-11.4l112 0c17.1 0 33.2 4.1 47.5 11.4c.6-.7 1.2-1.4 1.9-2.1l64-64c12.5-12.5 32.8-12.5 45.3 0s12.5 32.8 0 45.3l-64 64c-.7 .7-1.4 1.3-2.1 1.9c6.2 12 10.1 25.3 11.1 39.5l64.3 0c17.7 0 32 14.3 32 32s-14.3 32-32 32l-64 0c0 24.6-5.5 47.8-15.4 68.6c2.2 1.3 4.2 2.9 6 4.8l64 64c12.5 12.5 12.5 32.8 0 45.3s-32.8 12.5-45.3 0l-63.1-63.1c-24.5 21.8-55.8 36.2-90.3 39.6L272 240c0-8.8-7.2-16-16-16s-16 7.2-16 16l0 239.2c-34.5-3.4-65.8-17.8-90.3-39.6L86.6 502.6c-12.5 12.5-32.8 12.5-45.3 0s-12.5-32.8 0-45.3l64-64c1.9-1.9 3.9-3.4 6-4.8C101.5 367.8 96 344.6 96 320l-64 0c-17.7 0-32-14.3-32-32s14.3-32 32-32l64.3 0c1.1-14.1 5-27.5 11.1-39.5c-.7-.6-1.4-1.2-2.1-1.9l-64-64c-12.5-12.5-12.5-32.8 0-45.3z"/></svg>"#,
        "book" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 448 512"><path d="M96 0C43 0 0 43 0 96L0 416c0 53 43 96 96 96l288 0 32 0c17.7 0 32-14.3 32-32s-14.3-32-32-32l0-64c17.7 0 32-14.3 32-32l0-320c0-17.7-14.3-32-32-32L384 0 96 0zm0 384l256 0 0 64L96 448c-17.7 0-32-14.3-32-32s14.3-32 32-32zm32-240c0-8.8 7.2-16 16-16l192 0c8.8 0 16 7.2 16 16s-7.2 16-16 16l-192 0c-8.8 0-16-7.2-16-16zm16 48l192 0c8.8 0 16 7.2 16 16s-7.2 16-16 16l-192 0c-8.8 0-16-7.2-16-16s7.2-16 16-16z"/></svg>"#,
        "github" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 496 512"><path d="M165.9 397.4c0 2-2.3 3.6-5.2 3.6-3.3.3-5.6-1.3-5.6-3.6 0-2 2.3-3.6 5.2-3.6 3-.3 5.6 1.3 5.6 3.6zm-31.1-4.5c-.7 2 1.3 4.3 4.3 4.9 2.6 1 5.6 0 6.2-2s-1.3-4.3-4.3-5.2c-2.6-.7-5.5.3-6.2 2.3zm44.2-1.7c-2.9.7-4.9 2.6-4.6 4.9.3 2 2.9 3.3 5.9 2.6 2.9-.7 4.9-2.6 4.6-4.6-.3-1.9-3-3.2-5.9-2.9zM244.8 8C106.1 8 0 113.3 0 252c0 110.9 69.8 205.8 169.5 239.2 12.8 2.3 17.3-5.6 17.3-12.1 0-6.2-.3-40.4-.3-61.4 0 0-70 15-84.7-29.8 0 0-11.4-29.1-27.8-36.6 0 0-22.9-15.7 1.6-15.4 0 0 24.9 2 38.6 25.8 21.9 38.6 58.6 27.5 72.9 20.9 2.3-16 8.8-27.1 16-33.7-55.9-6.2-112.3-14.3-112.3-110.5 0-27.5 7.6-41.3 23.6-58.9-2.6-6.5-11.1-33.3 2.6-67.9 20.9-6.5 69 27 69 27 20-5.6 41.5-8.5 62.8-8.5s42.8 2.9 62.8 8.5c0 0 48.1-33.6 69-27 13.7 34.7 5.2 61.4 2.6 67.9 16 17.7 25.8 31.5 25.8 58.9 0 96.5-58.9 104.2-114.8 110.5 9.2 7.9 17 22.9 17 46.4 0 33.7-.3 75.4-.3 83.6 0 6.5 4.6 14.4 17.3 12.1C428.2 457.8 496 362.9 496 252 496 113.3 383.5 8 244.8 8zM97.2 352.9c-1.3 1-1 3.3.7 5.2 1.6 1.6 3.9 2.3 5.2 1 1.3-1 1-3.3-.7-5.2-1.6-1.6-3.9-2.3-5.2-1zm-10.8-8.1c-.7 1.3.3 2.9 2.3 3.9 1.6 1 3.6.7 4.3-.7.7-1.3-.3-2.9-2.3-3.9-2-.6-3.6-.3-4.3.7zm32.4 35.6c-1.6 1.3-1 4.3 1.3 6.2 2.3 2.3 5.2 2.6 6.5 1 1.3-1.3.7-4.3-1.3-6.2-2.2-2.3-5.2-2.6-6.5-1zm-11.4-14.7c-1.6 1-1.6 3.6 0 5.9 1.6 2.3 4.3 3.3 5.6 2.3 1.6-1.3 1.6-3.9 0-6.2-1.4-2.3-4-3.3-5.6-2z"/></svg>"#,
        "external-link" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M9.2 2.5h4.3v4.3M13.5 2.5L7.4 8.6M7.6 3.8H4.2c-.9 0-1.7.8-1.7 1.7v6.3c0 .9.8 1.7 1.7 1.7h6.3c.9 0 1.7-.8 1.7-1.7V8.4" fill="none" stroke="black" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "help" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5" fill="none" stroke="black" stroke-width="1.35"/><path d="M6.15 6.2a1.9 1.9 0 113.1 1.5c-.75.55-1.2 1-1.2 1.9" fill="none" stroke="black" stroke-width="1.35" stroke-linecap="round"/><circle cx="8" cy="11.45" r=".75" fill="black"/></svg>"#,
        "file-text" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M4 2.25h4.8L12.75 6.2v7.55a1 1 0 01-1 1H4a1 1 0 01-1-1V3.25a1 1 0 011-1z" fill="none" stroke="black" stroke-width="1.35" stroke-linejoin="round"/><path d="M8.8 2.25v3.55a.5.5 0 00.5.5h3.45" fill="none" stroke="black" stroke-width="1.3" stroke-linejoin="round"/><path d="M5.3 8.35h5.4M5.3 10.75h3.5" fill="none" stroke="black" stroke-width="1.35" stroke-linecap="round"/></svg>"#,
        "upload" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 10.6V2.9M4.85 5.95L8 2.8l3.15 3.15M2.9 12.1v.7a1.45 1.45 0 001.45 1.45h7.3a1.45 1.45 0 001.45-1.45v-.7" fill="none" stroke="black" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "download" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8 2.8v7.7M4.85 7.35L8 10.5l3.15-3.15M2.9 12.1v.7a1.45 1.45 0 001.45 1.45h7.3a1.45 1.45 0 001.45-1.45v-.7" fill="none" stroke="black" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "fullscreen" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2.75 6V3.5c0-.4.3-.75.75-.75H6M10 2.75h2.5c.4 0 .75.3.75.75V6M13.25 10v2.5c0 .4-.3.75-.75.75H10M6 13.25H3.5c-.4 0-.75-.3-.75-.75V10" fill="none" stroke="black" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
        "panel-right" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="2.25" y="2.25" width="11.5" height="11.5" rx="2" fill="none" stroke="black" stroke-width="1.4"/><path d="M9.75 2.25v11.5" fill="none" stroke="black" stroke-width="1.4"/></svg>"#,
        "zap" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M8.8 1.9L3.4 8.9h3.9L7.2 14.1l5.4-7H8.7l.1-5.2z" fill="none" stroke="black" stroke-width="1.35" stroke-linejoin="round"/></svg>"#,
        _ => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3 4.4l3.4 3.6L3 11.6M7.6 11.6h5.2" fill="none" stroke="black" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
    }
}

/// Icon visual tier (`docs/12-ui-design.md` §2.3): standalone primary icons
/// are 24px, settings sidebar navigation items are 20px and inline/auxiliary
/// icons are 16px. Visual size is independent of the clickable hit area
/// (inline hit targets stay ≥32×32 / 36px affix cells).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum IconTier {
    /// Standalone primary icons (About logo, empty states, `ui_custom_svg`
    /// semantics; `metrics.icon.size.nav`, lower bound 24).
    Nav,
    /// Settings sidebar navigation item icons
    /// (`metrics.icon.size.nav_item`, default 20, lower bound 16).
    NavItem,
    /// Input affixes, button icons, row actions and dropdown chevrons
    /// (`metrics.icon.size.inline`, lower bound 16, hit area ≥32).
    #[default]
    Inline,
}

impl IconTier {
    pub(super) fn metric_key(self) -> MetricsKey {
        match self {
            Self::Nav => MetricsKey::IconSizeNav,
            Self::NavItem => MetricsKey::IconSizeNavItem,
            Self::Inline => MetricsKey::IconSizeInline,
        }
    }
}

/// Render a monochrome line icon at the size of `tier` (tokens
/// `metrics.icon.size.nav` / `metrics.icon.size.nav_item` /
/// `metrics.icon.size.inline`) tinted `color`.
pub(super) fn ui_icon(name: &str, tier: IconTier, p: &Palette, color: Rgba) -> Svg {
    svg()
        .data(bytes(name))
        .w(p.metric_rem(tier.metric_key()))
        .h(p.metric_rem(tier.metric_key()))
        .flex_shrink_0()
        .text_color(color)
}

/// Standalone primary icon (`metrics.icon.size.nav`, 24×24).
pub(super) fn ui_icon_nav(name: &str, p: &Palette, color: Rgba) -> Svg {
    ui_icon(name, IconTier::Nav, p, color)
}

/// Settings sidebar navigation item icon
/// (`metrics.icon.size.nav_item`, default 20×20, linear 16-viewBox SVG).
pub(super) fn ui_icon_nav_item(name: &str, p: &Palette, color: Rgba) -> Svg {
    ui_icon(name, IconTier::NavItem, p, color)
}

/// Inline / auxiliary icon (input affix, button icon, row action, dropdown
/// chevron; `metrics.icon.size.inline`, 16×16).
pub(super) fn ui_icon_inline(name: &str, p: &Palette, color: Rgba) -> Svg {
    ui_icon(name, IconTier::Inline, p, color)
}

/// Render a validated custom SVG from Core (`icon: custom:<name>`), tinted
/// `color` as a monochrome alpha mask like the built-in icons, at the
/// navigation tier size.
pub(super) fn ui_custom_svg(data: &str, p: &Palette, color: Rgba) -> Svg {
    svg()
        .data(data.as_bytes())
        .w(p.metric_rem(MetricsKey::IconSizeNav))
        .h(p.metric_rem(MetricsKey::IconSizeNav))
        .flex_shrink_0()
        .text_color(color)
}


#[cfg(test)]
mod tests {
    use super::*;
    use super::super::settings::SettingsPage;

    #[test]
    fn settings_nav_icons_are_unique_line16_svgs() {
        let mut seen = std::collections::HashSet::new();
        for page in SettingsPage::ALL {
            let name = page.icon();
            assert!(seen.insert(name), "duplicate settings nav icon: {name}");
            let svg = std::str::from_utf8(bytes(name)).expect("icon bytes must be utf-8");
            assert!(
                svg.contains("viewBox=\"0 0 16 16\""),
                "{name} must use the unified 16x16 viewBox"
            );
            assert!(
                svg.contains("stroke=\"black\""),
                "{name} must be a stroked line icon"
            );
            assert!(
                !svg.contains("viewBox=\"0 0 512 512\"")
                    && !svg.contains("viewBox=\"0 0 576 512\"")
                    && !svg.contains("viewBox=\"0 0 640 512\""),
                "{name} must not use a solid FontAwesome glyph"
            );
        }
        assert_eq!(seen.len(), SettingsPage::ALL.len());
    }
}
