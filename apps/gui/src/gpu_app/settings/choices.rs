//! Settings state, persistence & interactions — choices.

use super::*;

/// Curated monospace families offered by the Appearance font dropdown.
pub(super) const FONT_FAMILY_CHOICES: &[&str] = &[
    "Cascadia Code",
    "Cascadia Mono",
    "Consolas",
    "Courier New",
    "DejaVu Sans Mono",
    "Fira Code",
    "Hack",
    "IBM Plex Mono",
    "Iosevka",
    "JetBrains Mono",
    "Lucida Console",
    "Menlo",
    "MesloLGS NF",
    "Monaco",
    "Noto Sans Mono",
    "Source Code Pro",
    "Ubuntu Mono",
];

pub(super) const FONT_SIZE_CHOICES: &[f32] = &[
    6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 18.0, 20.0, 22.0, 24.0, 26.0,
    28.0, 30.0, 32.0, 36.0, 40.0, 44.0, 48.0,
];

pub(super) const LINE_HEIGHT_CHOICES: &[f32] = &[
    0.8, 0.9, 1.0, 1.1, 1.2, 1.25, 1.3, 1.4, 1.5, 1.6, 1.75, 1.8, 2.0, 2.2, 2.5,
];

/// Font weight choices (`app.font.font_weight` / `font_weight_bold`).
pub(super) const FONT_WEIGHT_CHOICES: &[u32] = &[100, 200, 300, 400, 500, 600, 700, 800, 900];

pub(super) fn weight_choices(current: u32) -> Vec<(String, bool)> {
    let current = current.clamp(100, 900);
    let mut choices: Vec<u32> = FONT_WEIGHT_CHOICES.to_vec();
    if !choices.contains(&current) {
        choices.push(current);
        choices.sort_unstable();
    }
    choices
        .into_iter()
        .map(|weight| (weight.to_string(), weight == current))
        .collect()
}

/// Curated UI font families (`app.font.ui`); the first option is the system
/// default (stored as null).
pub(super) const UI_FONT_CHOICES: &[&str] = &[
    "Inter",
    "Segoe UI",
    "Microsoft YaHei UI",
    "PingFang SC",
    "Noto Sans SC",
    "Arial",
    "Helvetica Neue",
    "Roboto",
];

pub(super) const UI_SIZE_CHOICES: &[f32] = &[
    8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 17.0, 18.0, 19.0, 20.0,
];

/// Preset levels for the overall UI zoom (`app.ui_scale`). 100% is the
/// default; 110/115/125/150% remain selectable.
pub(super) const UI_SCALE_CHOICES: &[f32] = &[1.0, 1.1, 1.15, 1.25, 1.5];

pub(in crate::gpu_app) fn pixel_label(value: f32) -> String {
    format!("{} px", format_float(value))
}

pub(in crate::gpu_app) fn cursor_shape_label(shape: CursorShapePref) -> String {
    match shape {
        CursorShapePref::Block => t("settings.appearance.cursor_shape_option.block"),
        CursorShapePref::Beam => t("settings.appearance.cursor_shape_option.beam"),
        CursorShapePref::Underline => t("settings.appearance.cursor_shape_option.underline"),
    }
}

pub(super) fn cursor_shape_choices() -> Vec<(String, CursorShapePref)> {
    [
        CursorShapePref::Block,
        CursorShapePref::Beam,
        CursorShapePref::Underline,
    ]
    .into_iter()
    .map(|shape| (cursor_shape_label(shape), shape))
    .collect()
}

pub(in crate::gpu_app) fn ui_scale_label(scale: f32) -> String {
    if (scale - 1.0).abs() < 1e-4 {
        t("settings.window.ui_scale_standard")
    } else {
        format!("{}%", (scale * 100.0).round() as i32)
    }
}

pub(super) fn ui_scale_choices() -> Vec<(String, f32)> {
    UI_SCALE_CHOICES
        .iter()
        .map(|scale| (ui_scale_label(*scale), *scale))
        .collect()
}

pub(in crate::gpu_app) fn is_system_ui_font(family: &str) -> bool {
    let trimmed = family.trim();
    trimmed.is_empty() || trimmed == ".SystemUIFont"
}

pub(in crate::gpu_app) fn ui_font_label(current: &str) -> String {
    if is_system_ui_font(current) {
        t("settings.window.ui_font_system")
    } else {
        current.trim().to_string()
    }
}

/// `(display label, stored value)` pairs: system default first, then the
/// current custom value, then installed system fonts (curated UI fonts pinned
/// first; curated fallback when enumeration is unavailable).
pub(super) fn ui_font_choices(current: &str) -> Vec<(String, String)> {
    let installed = crate::settings_config::installed_system_fonts();
    let system_label = t("settings.window.ui_font_system");
    crate::settings_config::merge_ui_font_choices(
        current,
        installed,
        UI_FONT_CHOICES,
        &system_label,
    )
}

pub(super) fn density_choices() -> Vec<(String, UiDensity)> {
    vec![
        (t("settings.window.density_option.compact"), UiDensity::Compact),
        (t("settings.window.density_option.cozy"), UiDensity::Cozy),
        (t("settings.window.density_option.comfortable"), UiDensity::Comfortable),
    ]
}

pub(in crate::gpu_app) fn density_label(density: UiDensity) -> String {
    match density {
        UiDensity::Compact => t("settings.window.density_option.compact"),
        UiDensity::Cozy => t("settings.window.density_option.cozy"),
        UiDensity::Comfortable => t("settings.window.density_option.comfortable"),
    }
}

/// Main-window close behavior labels/choices (`app.close_behavior`).
pub(in crate::gpu_app) fn close_behavior_label(behavior: CloseBehavior) -> String {
    match behavior {
        CloseBehavior::Tray => t("settings.general.close_behavior_option.tray"),
        CloseBehavior::Exit => t("settings.general.close_behavior_option.exit"),
    }
}

pub(in crate::gpu_app) fn close_behavior_choices() -> Vec<(String, CloseBehavior)> {
    [CloseBehavior::Tray, CloseBehavior::Exit]
        .into_iter()
        .map(|behavior| (close_behavior_label(behavior), behavior))
        .collect()
}

/// Current configured family first (so the selected row is visible in the
/// anchored panel), followed by installed system fonts (common monospace
/// families pinned first, sorted) or the curated fallback list.
pub(super) fn font_family_choices(current: &str) -> Vec<String> {
    let installed = crate::settings_config::installed_system_fonts();
    crate::settings_config::merge_font_family_choices(current, installed, FONT_FAMILY_CHOICES)
}

pub(super) fn numeric_choices(presets: &[f32], current: f32) -> Vec<String> {
    let mut out = vec![format_float(current)];
    for value in presets {
        let label = format_float(*value);
        if label != out[0] {
            out.push(label);
        }
    }
    out
}

pub(super) fn pixel_choices(presets: &[f32], current: f32) -> Vec<String> {
    numeric_choices(presets, current)
        .into_iter()
        .map(|value| format!("{value} px"))
        .collect()
}

pub(super) fn parse_range_f32(raw: &str, min: f32, max: f32) -> Option<f32> {
    let value: f32 = raw.trim().parse().ok()?;
    if value.is_finite() && (min..=max).contains(&value) {
        Some(value)
    } else {
        None
    }
}

pub(super) fn parse_px_f32(raw: &str, min: f32, max: f32) -> Option<f32> {
    let trimmed = raw.trim();
    let number = if trimmed.len() >= 2
        && trimmed
            .get(trimmed.len() - 2..)
            .is_some_and(|unit| unit.eq_ignore_ascii_case("px"))
    {
        trimmed[..trimmed.len() - 2].trim_end()
    } else {
        trimmed
    };
    parse_range_f32(number, min, max)
}

