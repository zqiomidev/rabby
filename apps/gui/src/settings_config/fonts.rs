//! System font discovery and font-choice ordering (shared by the terminal and
//! UI font dropdowns).
//!
//! Windows enumerates installed fonts from the `Fonts` registry keys
//! (`HKLM` / `HKCU`) through `windows-sys`; the parsed family list is cached
//! once per process (`OnceLock`) so rendering never touches the registry.
//! Non-Windows platforms and registry failures fall back to the curated font
//! lists owned by the settings choices module.

use std::collections::HashSet;
use std::sync::OnceLock;

/// Parse raw Windows registry value names into cleaned, deduplicated and
/// sorted font family names.
///
/// Registry value names look like `"Cascadia Code (TrueType)"`,
/// `"Microsoft YaHei & Microsoft YaHei UI (TrueType)"` or `"@SimSun"`.
/// Combined names are split on ` & `, trailing font-format suffixes in
/// parentheses are removed and leading `@` vertical-font markers are stripped.
pub fn parse_font_registry_names<I, S>(names: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for raw in names {
        for family in clean_font_value_name(raw.as_ref()) {
            let key = family.to_ascii_lowercase();
            if seen.insert(key) {
                out.push(family);
            }
        }
    }
    out.sort_by(|a, b| {
        a.to_ascii_lowercase()
            .cmp(&b.to_ascii_lowercase())
            .then_with(|| a.cmp(b))
    });
    out
}

/// Clean one registry value name into zero or more family names.
pub fn clean_font_value_name(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in strip_font_suffix(raw).split('&') {
        let name = part.trim().trim_start_matches('@').trim();
        let family = strip_style_suffix(name);
        if !family.is_empty() {
            out.push(family);
        }
    }
    out
}

/// Registry entries are recorded per face (e.g. `"Segoe UI Semibold"`,
/// `"Cascadia Code Regular"`); collapse trailing common style/weight suffixes
/// so the family dropdown lists families rather than individual faces.
fn strip_style_suffix(name: &str) -> String {
    const STYLE_SUFFIXES: &[&str] = &[
        "bold italic",
        "bold oblique",
        "semi light",
        "semi bold",
        "extra light",
        "extra bold",
        "regular",
        "bold",
        "italic",
        "oblique",
        "light",
        "semilight",
        "semibold",
        "medium",
        "thin",
        "extralight",
        "extrabold",
    ];
    let mut current = name.trim().to_string();
    loop {
        let lower = current.to_ascii_lowercase();
        let mut stripped = false;
        for suffix in STYLE_SUFFIXES {
            if let Some(prefix) = lower.strip_suffix(suffix) {
                if prefix.ends_with(' ') {
                    let keep = prefix.trim_end().len();
                    let candidate = current[..keep].trim_end().to_string();
                    if !candidate.is_empty() {
                        current = candidate;
                        stripped = true;
                        break;
                    }
                }
            }
        }
        if !stripped {
            break;
        }
    }
    current
}

fn strip_font_suffix(raw: &str) -> String {
    let trimmed = raw.trim();
    // Registry display names append a parenthesised format tag such as
    // "(TrueType)", "(OpenType)" or "(All res)". Only strip a trailing
    // parenthesised group so names with internal parentheses are preserved.
    if trimmed.ends_with(')') {
        if let Some(open) = trimmed.rfind('(') {
            let inner = trimmed[open + 1..trimmed.len() - 1].trim();
            let lower = inner.to_ascii_lowercase();
            if lower.contains("truetype")
                || lower.contains("opentype")
                || lower.contains("all res")
                || lower.contains("type 1")
                || lower.contains("bitmap")
            {
                return trimmed[..open].trim_end().to_string();
            }
        }
    }
    trimmed.to_string()
}

fn push_unique(out: &mut Vec<String>, seen: &mut HashSet<String>, name: &str) {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return;
    }
    let key = trimmed.to_ascii_lowercase();
    if seen.insert(key) {
        out.push(trimmed.to_string());
    }
}

fn ordered_installed_fonts(installed: &[String], curated: &[&str]) -> Vec<String> {
    if installed.is_empty() {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for family in curated {
            push_unique(&mut out, &mut seen, family);
        }
        return out;
    }
    let mut sorted: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for family in installed {
        push_unique(&mut sorted, &mut seen, family);
    }
    sorted.sort_by(|a, b| {
        a.to_ascii_lowercase()
            .cmp(&b.to_ascii_lowercase())
            .then_with(|| a.cmp(b))
    });

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    // Pin the curated well-known families first when they are installed so
    // common monospace/UI fonts stay easy to find in a long list.
    let mut matched_curated: Vec<String> = Vec::new();
    for family in curated {
        if let Some(actual) = sorted
            .iter()
            .find(|candidate| candidate.eq_ignore_ascii_case(family))
        {
            let lower = actual.to_ascii_lowercase();
            if matched_curated.iter().all(|name| name.to_ascii_lowercase() != lower) {
                matched_curated.push(actual.clone());
            }
            push_unique(&mut out, &mut seen, actual);
        }
    }
    for family in sorted {
        push_unique(&mut out, &mut seen, &family);
    }
    // Keep curated presets as a supplement even when the registry names a
    // family differently (e.g. face-style entries) so known choices remain
    // selectable.
    for family in curated {
        if matched_curated
            .iter()
            .all(|name| !name.eq_ignore_ascii_case(family))
        {
            push_unique(&mut out, &mut seen, family);
        }
    }
    out
}

/// Ordered terminal font choices (stored value == display label): the current
/// configured family first, then installed system fonts (curated monospace
/// families pinned first) or the curated fallback list when enumeration is
/// unavailable.
pub fn merge_font_family_choices(
    current: &str,
    installed: &[String],
    curated: &[&str],
) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let current = current.trim();
    if !current.is_empty() {
        push_unique(&mut out, &mut seen, current);
    }
    for family in ordered_installed_fonts(installed, curated) {
        push_unique(&mut out, &mut seen, &family);
    }
    out
}

/// Ordered UI font choices `(label, stored value)`: system default first
/// (stored as empty), then the current custom family and the installed list
/// (or curated fallback).
pub fn merge_ui_font_choices(
    current: &str,
    installed: &[String],
    curated: &[&str],
    system_default_label: &str,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen_values = HashSet::new();
    out.push((system_default_label.to_string(), String::new()));
    seen_values.insert(String::new());
    let current = current.trim();
    let current_is_system = current.is_empty() || current == ".SystemUIFont";
    if !current_is_system {
        let key = current.to_ascii_lowercase();
        if seen_values.insert(key) {
            out.push((current.to_string(), current.to_string()));
        }
    }
    let base_current = if current_is_system { "" } else { current };
    for family in merge_font_family_choices(base_current, installed, curated) {
        let key = family.to_ascii_lowercase();
        if seen_values.insert(key) {
            out.push((family.clone(), family));
        }
    }
    out
}

/// Cached list of installed system font families. Empty on non-Windows or
/// when both registry keys cannot be read (callers fall back to curated
/// presets).
pub fn installed_system_fonts() -> &'static [String] {
    static CACHE: OnceLock<Vec<String>> = OnceLock::new();
    CACHE.get_or_init(read_system_font_names).as_slice()
}

fn read_system_font_names() -> Vec<String> {
    #[cfg(windows)]
    {
        let mut raw = Vec::new();
        raw.extend(windows_font_registry_names(
            windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE,
        ));
        raw.extend(windows_font_registry_names(
            windows_sys::Win32::System::Registry::HKEY_CURRENT_USER,
        ));
        parse_font_registry_names(raw)
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(windows)]
fn windows_font_registry_names(
    root: windows_sys::Win32::System::Registry::HKEY,
) -> Vec<String> {
    use std::ptr;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumValueW, RegOpenKeyExW, RegQueryInfoKeyW, HKEY, KEY_READ,
    };

    const FONTS_KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts";

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(Some(0)).collect()
    }

    let subkey = wide(FONTS_KEY);
    let mut hkey: HKEY = ptr::null_mut();
    let open = unsafe { RegOpenKeyExW(root, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
    if open != ERROR_SUCCESS {
        return Vec::new();
    }

    let mut value_count: u32 = 0;
    let query = unsafe {
        RegQueryInfoKeyW(
            hkey,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut value_count,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };

    let mut out = Vec::new();
    if query == ERROR_SUCCESS {
        for index in 0..value_count {
            let mut name_buf = vec![0u16; 512];
            let mut name_len = name_buf.len() as u32;
            let read = unsafe {
                RegEnumValueW(
                    hkey,
                    index,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    ptr::null(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            if read == ERROR_SUCCESS {
                let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
                if !name.trim().is_empty() {
                    out.push(name);
                }
            }
        }
    }

    unsafe {
        RegCloseKey(hkey);
    }
    out
}
