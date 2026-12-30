//! Native single-file picker with an exact extension filter for theme import
//! (`docs/07` §10, `docs/12` §4).
//!
//! `gpui-pre` 0.3.12's `PathPromptOptions` has no extension filter API and
//! Windows' default Open dialog falls back to a broad "custom files" list. On
//! Windows we call `GetOpenFileNameW` directly with a precise filter built from
//! [`THEME_IMPORT_EXTENSIONS`] (`.yaml` / `.yml` / `.json`); other platforms
//! keep the shared picker and validate the selected extension before reading.

use std::path::PathBuf;

use crate::settings_config::THEME_IMPORT_EXTENSIONS;

/// Human-readable filter name shown in the native file dialog.
pub const THEME_FILE_DIALOG_FILTER_NAME: &str = "Theme files";

/// Build the Win32 double-NUL terminated filter string for supported theme
/// formats: `Theme files (*.yaml;*.yml;*.json)\0*.yaml;*.yml;*.json\0\0`.
pub fn theme_file_dialog_filter() -> String {
    let patterns = THEME_IMPORT_EXTENSIONS
        .iter()
        .map(|ext| format!("*.{ext}"))
        .collect::<Vec<_>>()
        .join(";");
    format!("{THEME_FILE_DIALOG_FILTER_NAME} ({patterns})\0{patterns}\0\0")
}

fn theme_file_dialog_filter_wide() -> Vec<u16> {
    theme_file_dialog_filter()
        .encode_utf16()
        .collect::<Vec<u16>>()
}

/// Open the native single-file theme picker with the precise theme filter.
/// Returns `Ok(None)` when the user cancels.
#[cfg(windows)]
pub fn pick_theme_file(
    parent_hwnd: Option<isize>,
    title: &str,
) -> Result<Option<PathBuf>, String> {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
    };
    use windows_sys::Win32::UI::Controls::Dialogs::{
        CommDlgExtendedError, GetOpenFileNameW, OPENFILENAMEW, OFN_EXPLORER, OFN_FILEMUSTEXIST,
        OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
    };

    let filter = theme_file_dialog_filter_wide();
    let title_wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let mut file_buf = vec![0u16; 4096];
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = parent_hwnd.unwrap_or(0) as HWND;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.nFilterIndex = 1;
    ofn.lpstrFile = file_buf.as_mut_ptr();
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.lpstrTitle = title_wide.as_ptr();
    ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;

    // Common dialogs run their own modal loop; initialize an STA on this
    // worker thread like the platform picker does.
    let hr = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
    let ok = unsafe { GetOpenFileNameW(&mut ofn) };
    if hr >= 0 {
        unsafe { CoUninitialize() };
    }
    if ok == 0 {
        let err = unsafe { CommDlgExtendedError() };
        if err == 0 {
            // User cancelled without an error.
            return Ok(None);
        }
        return Err(format!("native file dialog failed (code {err})"));
    }
    let len = file_buf.iter().position(|&c| c == 0).unwrap_or(0);
    if len == 0 {
        return Ok(None);
    }
    Ok(Some(PathBuf::from(String::from_utf16_lossy(
        &file_buf[..len],
    ))))
}

/// Non-Windows builds use the shared `gpui` path prompt and validate the
/// selected extension afterwards; this helper is never called there.
#[cfg(not(windows))]
pub fn pick_theme_file(
    _parent_hwnd: Option<isize>,
    _title: &str,
) -> Result<Option<PathBuf>, String> {
    Err("native theme file dialog is only implemented on Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_filter_lists_exact_supported_extensions_only() {
        assert_eq!(
            THEME_IMPORT_EXTENSIONS,
            &["yaml", "yml", "json"],
            "supported theme import extensions drifted"
        );
        let filter = theme_file_dialog_filter();
        assert_eq!(
            filter,
            "Theme files (*.yaml;*.yml;*.json)\0*.yaml;*.yml;*.json\0\0"
        );
        // No broad generic file-type list / all-files entry.
        for forbidden in [
            "*.pdf", "*.txt", "*.csv", "*.docx", "*.png", "*.mp4", "*.*",
        ] {
            assert!(
                !filter.contains(forbidden),
                "generic file filter leaked into theme dialog: {forbidden}"
            );
        }
        let wide = theme_file_dialog_filter_wide();
        assert!(wide.ends_with(&[0, 0]));
        assert!(wide.contains(&0));
    }
}
