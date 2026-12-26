//! Shell integration: Explorer "Open Dotterm here" context menu + folder launch
//! handoff to an existing GUI window.
//!
//! Windows only for the registry part; the CLI argument parser and GUI handoff
//! socket work on every platform (the UI toggle is hidden off Windows).

use std::io::{BufRead, BufReader, Write};
use std::thread;
use std::time::Duration;

/// Default registry label shown in Explorer's classic context menu.
pub const MENU_LABEL: &str = "Open Dotterm here";

#[cfg(windows)]
const MENU_KEYS: &[&str] = &[
    r"Software\Classes\Directory\Background\shell\Dotterm",
    r"Software\Classes\Directory\shell\Dotterm",
];

/// Parse `--open-dir <path>` / `--open-dir=<path>` / `open <path>` from GUI
/// args. Returns the first non-empty directory path.
pub fn parse_open_directory<I: IntoIterator<Item = String>>(args: I) -> Option<String> {
    let args: Vec<String> = args.into_iter().collect();
    let normalize = |raw: &str| -> Option<String> {
        let value = raw.trim().trim_matches('"').trim();
        (!value.is_empty()).then(|| value.to_string())
    };
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "--open-dir" || arg == "open" {
            if let Some(value) = args.get(index + 1).and_then(|raw| normalize(raw)) {
                return Some(value);
            }
        } else if let Some(value) = arg
            .strip_prefix("--open-dir=")
            .and_then(normalize)
        {
            return Some(value);
        }
        index += 1;
    }
    None
}

/// Deterministic local socket name used for GUI-to-GUI folder handoffs. Keyed
/// off the same socket name as Core's IPC so isolated data roots stay isolated.
pub fn gui_socket_name() -> String {
    format!("{}-gui", dotterm_ipc::resolve_socket_name(None))
}

fn sanitize_dir(dir: &str) -> String {
    dir.replace(['\r', '\n'], " ").trim().to_string()
}

/// Forward an open-folder request to an already-running GUI instance. Returns
/// true when a listener accepted the request.
pub fn forward_open_directory(directory: &str) -> bool {
    use interprocess::local_socket::traits::Stream as _;
    use interprocess::local_socket::ConnectOptions;
    let directory = sanitize_dir(directory);
    if directory.is_empty() {
        return false;
    }
    let Ok(name) = dotterm_ipc::to_socket_name(&gui_socket_name()) else {
        return false;
    };
    let Ok(mut stream) = ConnectOptions::new().name(name).connect_sync() else {
        return false;
    };
    let _ = stream.set_send_timeout(Some(Duration::from_millis(400)));
    let payload = format!("open-dir\t{directory}\n");
    if stream.write_all(payload.as_bytes()).is_err() {
        return false;
    }
    let _ = stream.flush();
    true
}

/// Start the single-instance handoff listener. Returns true when this process
/// owns the GUI handoff socket (false when another instance already listens).
pub fn start_gui_listener(tx: tokio::sync::mpsc::UnboundedSender<String>) -> bool {
    use interprocess::local_socket::traits::ListenerExt as _;
    use interprocess::local_socket::ListenerOptions;
    let Ok(name) = dotterm_ipc::to_socket_name(&gui_socket_name()) else {
        return false;
    };
    let Ok(listener) = ListenerOptions::new().name(name).create_sync() else {
        return false;
    };
    thread::Builder::new()
        .name("dotterm-gui-handoff".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else {
                    continue;
                };
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                if reader.read_line(&mut line).is_ok() {
                    if let Some(dir) = line.trim_end().strip_prefix("open-dir\t") {
                        let dir = sanitize_dir(dir);
                        if !dir.is_empty() {
                            let _ = tx.send(dir);
                        }
                    }
                }
            }
        })
        .is_ok()
}

// ---------------------------------------------------------------------------
// Windows Explorer context-menu registry integration (HKCU, no admin)
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod win {
    use std::ffi::OsStr;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    use windows_sys::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR,
    };
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyW, RegDeleteTreeW, RegOpenKeyExW, RegSetValueExW,
        HKEY, HKEY_CURRENT_USER, KEY_READ, REG_SZ,
    };

    fn wide(value: &str) -> Vec<u16> {
        OsStr::new(value).encode_wide().chain(Some(0)).collect()
    }

    fn check(code: WIN32_ERROR, context: &str) -> Result<(), String> {
        if code == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("{context}: {}", io::Error::from_raw_os_error(code as i32)))
        }
    }

    fn set_string(subkey: &str, name: Option<&str>, value: &str) -> Result<(), String> {
        let mut key: HKEY = ptr::null_mut();
        let subkey_w = wide(subkey);
        // RegCreateKeyW creates missing intermediate keys under HKCU.
        check(
            unsafe { RegCreateKeyW(HKEY_CURRENT_USER, subkey_w.as_ptr(), &mut key) },
            &format!("create registry key {subkey}"),
        )?;
        let name_w = name.map(wide);
        let value_w = wide(value);
        let mut bytes = Vec::with_capacity(value_w.len() * 2);
        for unit in &value_w {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let result = check(
            unsafe {
                RegSetValueExW(
                    key,
                    name_w.as_ref().map_or(ptr::null(), |n| n.as_ptr()),
                    0,
                    REG_SZ,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                )
            },
            &format!("write registry value {subkey}"),
        );
        unsafe {
            RegCloseKey(key);
        }
        result
    }

    fn delete_tree(subkey: &str) -> Result<(), String> {
        let subkey_w = wide(subkey);
        let code = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, subkey_w.as_ptr()) };
        if code == ERROR_SUCCESS || code == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(format!(
                "delete registry key {subkey}: {}",
                io::Error::from_raw_os_error(code as i32)
            ))
        }
    }

    fn key_exists(subkey: &str) -> bool {
        let mut key: HKEY = ptr::null_mut();
        let subkey_w = wide(subkey);
        let code =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey_w.as_ptr(), 0, KEY_READ, &mut key) };
        if code == ERROR_SUCCESS {
            unsafe {
                RegCloseKey(key);
            }
            true
        } else {
            false
        }
    }

    pub fn is_installed() -> bool {
        super::MENU_KEYS.iter().any(|key| key_exists(key))
    }

    pub fn install(gui_exe: &str) -> Result<(), String> {
        let command = format!("\"{}\" --open-dir \"%V\"", gui_exe.replace('"', ""));
        for key in super::MENU_KEYS {
            set_string(key, None, super::MENU_LABEL)?;
            set_string(key, Some("Icon"), gui_exe)?;
            set_string(&format!(r"{key}\command"), None, &command)?;
        }
        Ok(())
    }

    pub fn uninstall() -> Result<(), String> {
        for key in super::MENU_KEYS {
            delete_tree(key)?;
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn registry_string_values_roundtrip_in_temp_key() {
            let base = format!(
                r"Software\DottermShellIntegrationTest\{}-{}",
                std::process::id(),
                line!()
            );
            let _ = delete_tree(&base);
            set_string(&base, None, super::super::MENU_LABEL).unwrap();
            set_string(
                &format!(r"{base}\command"),
                None,
                r#""C:\Dotterm\dotterm-gui.exe" --open-dir "%V""#,
            )
            .unwrap();
            assert!(key_exists(&base));
            assert!(key_exists(&format!(r"{base}\command")));
            delete_tree(&base).unwrap();
            assert!(!key_exists(&base));
        }
    }
}

/// Whether the current platform supports Explorer shell integration.
pub fn is_supported() -> bool {
    cfg!(windows)
}

/// Whether the Explorer context menu entries are currently installed.
pub fn is_installed() -> bool {
    #[cfg(windows)]
    {
        win::is_installed()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Install the Explorer context menu entries pointing at the current GUI exe.
pub fn install() -> Result<(), String> {
    #[cfg(windows)]
    {
        let exe = std::env::current_exe()
            .map_err(|e| format!("cannot locate the Dotterm GUI executable: {e}"))?;
        let exe = exe.to_string_lossy().to_string();
        win::install(&exe)
    }
    #[cfg(not(windows))]
    {
        Err("Explorer shell integration is only available on Windows".into())
    }
}

/// Remove the Explorer context menu entries.
pub fn uninstall() -> Result<(), String> {
    #[cfg(windows)]
    {
        win::uninstall()
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

/// Helper used by tests/other modules to know whether the GUI listener channel
/// is alive (avoids unused import warnings on some cfgs).
pub fn new_handoff_channel() -> (tokio::sync::mpsc::UnboundedSender<String>, tokio::sync::mpsc::UnboundedReceiver<String>) {
    tokio::sync::mpsc::unbounded_channel()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_open_directory_cli_arguments() {
        let args = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            parse_open_directory(args(&["--open-dir", "C:/work/proj"])),
            Some("C:/work/proj".into())
        );
        assert_eq!(
            parse_open_directory(args(&["--open-dir=\"C:/a b\""])),
            Some("C:/a b".into())
        );
        assert_eq!(
            parse_open_directory(args(&["open", "\"D:/demo\""])),
            Some("D:/demo".into())
        );
        assert_eq!(
            parse_open_directory(args(&["--open-dir", "\"\"", "open", "C:/x"])),
            Some("C:/x".into())
        );
        assert_eq!(parse_open_directory(args(&[])), None);
        assert_eq!(parse_open_directory(args(&["--open-dir"])), None);
    }

    #[test]
    fn gui_socket_name_is_derived_from_core_socket() {
        let name = gui_socket_name();
        assert!(name.ends_with("-gui"));
        assert!(name.len() > "-gui".len());
    }

    #[test]
    fn handoff_channel_carries_directory() {
        let (tx, mut rx) = new_handoff_channel();
        tx.send("C:/work".into()).unwrap();
        assert_eq!(rx.try_recv().unwrap(), "C:/work");
    }
}
