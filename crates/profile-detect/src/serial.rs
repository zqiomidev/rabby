//! Serial device auto-detection.
//!
//! - Windows: COM ports from `HKLM\HARDWARE\DEVICEMAP\SERIALCOMM` (falling back
//!   to the SetupAPI `Ports` class) with friendly names such as
//!   `USB-SERIAL CH340 (COM3)` from `SPDRP_FRIENDLYNAME`.
//! - Linux: `/dev/ttyUSB*` and `/dev/ttyACM*` character devices (legacy
//!   `/dev/ttyS*` ports are intentionally excluded to avoid clutter).
//! - macOS: `/dev/cu.*` character devices.
//!
//! Each device becomes a read-only Profile with 115200 8N1, no flow control,
//! UTF-8 and CRLF line endings. Unreadable/abnormal devices and invalid names
//! are skipped silently; device contents are never read here.

use std::collections::HashMap;

use crate::{clean_name, slug, unique_id, yaml_str, AutoOrigin, AutoProfile};

/// One detected serial device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SerialDevice {
    /// `COM3` on Windows or `/dev/ttyUSB0` on Unix.
    pub port: String,
    /// Friendly description, e.g. `USB-SERIAL CH340 (COM3)`.
    pub friendly: Option<String>,
}

fn is_com_port(port: &str) -> bool {
    let upper = port.to_ascii_uppercase();
    let Some(digits) = upper.strip_prefix("COM") else {
        return false;
    };
    !digits.is_empty() && digits.len() <= 6 && digits.chars().all(|c| c.is_ascii_digit())
}

fn is_unix_device(port: &str) -> bool {
    port.starts_with("/dev/")
        && port.len() > 5
        && port.len() <= 128
        && port.chars().all(|c| c.is_ascii_graphic() && c != '\0')
        && port[5..].chars().any(|c| c.is_ascii_alphanumeric())
}

fn normalize_port(raw: &str, windows: bool) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    if windows {
        is_com_port(trimmed).then(|| trimmed.to_ascii_uppercase())
    } else {
        is_unix_device(trimmed).then(|| trimmed.to_string())
    }
}

fn port_sort_key(port: &str) -> (u8, u32, String) {
    if let Some(digits) = port.strip_prefix("COM").and_then(|d| d.parse::<u32>().ok()) {
        (0, digits, port.to_string())
    } else {
        (1, 0, port.to_string())
    }
}

/// Validate, normalize, dedupe and sort raw serial records. On Windows entries
/// are required to be `COM<n>`; on Unix they must be `/dev/...` paths.
pub fn parse_serial_records(records: &[(String, Option<String>)], windows: bool) -> Vec<SerialDevice> {
    let mut by_port: HashMap<String, SerialDevice> = HashMap::new();
    for (raw_port, friendly) in records {
        let Some(port) = normalize_port(raw_port, windows) else {
            continue;
        };
        let friendly = friendly
            .as_deref()
            .map(|f| clean_name(f, 120))
            .filter(|f| !f.is_empty());
        let key = if windows { port.to_ascii_uppercase() } else { port.clone() };
        by_port
            .entry(key)
            .and_modify(|existing| {
                if existing.friendly.is_none() && friendly.is_some() {
                    existing.friendly = friendly.clone();
                }
            })
            .or_insert(SerialDevice { port, friendly });
    }
    let mut devices: Vec<SerialDevice> = by_port.into_values().collect();
    devices.sort_by(|a, b| port_sort_key(&a.port).cmp(&port_sort_key(&b.port)));
    devices
}

/// Enumerate serial devices on the current platform.
pub fn enumerate_serial_devices() -> Vec<SerialDevice> {
    #[cfg(windows)]
    {
        let ports = windows_serial_ports();
        let friendly = windows_friendly_ports();
        let mut map: HashMap<String, String> = HashMap::new();
        for (port, name) in friendly {
            map.entry(port.to_ascii_uppercase()).or_insert(name);
        }
        let records: Vec<(String, Option<String>)> = ports
            .into_iter()
            .map(|port| {
                let friendly = map.get(&port.to_ascii_uppercase()).cloned();
                (port, friendly)
            })
            .collect();
        parse_serial_records(&records, true)
    }
    #[cfg(unix)]
    {
        let mut records: Vec<(String, Option<String>)> = Vec::new();
        if let Ok(entries) = std::fs::read_dir("/dev") {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let wanted = {
                    #[cfg(target_os = "macos")]
                    {
                        name.starts_with("cu.")
                    }
                    #[cfg(not(target_os = "macos"))]
                    {
                        name.starts_with("ttyUSB") || name.starts_with("ttyACM")
                    }
                };
                if !wanted {
                    continue;
                }
                let path = entry.path();
                let Ok(meta) = std::fs::metadata(&path) else {
                    continue;
                };
                use std::os::unix::fs::FileTypeExt;
                if !meta.file_type().is_char_device() {
                    continue;
                }
                records.push((path.to_string_lossy().into_owned(), None));
            }
        }
        parse_serial_records(&records, false)
    }
    #[cfg(not(any(unix, windows)))]
    {
        Vec::new()
    }
}

#[cfg(windows)]
fn windows_serial_ports() -> Vec<String> {
    use windows_sys::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ,
    };

    let subkey: Vec<u16> = "HARDWARE\\DEVICEMAP\\SERIALCOMM"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut hkey: HKEY = std::ptr::null_mut();
    let rc = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
    if rc != ERROR_SUCCESS || hkey.is_null() {
        return Vec::new();
    }
    let mut ports = Vec::new();
    let mut index = 0u32;
    loop {
        let mut name_buf = [0u16; 256];
        let mut name_len = name_buf.len() as u32;
        let mut data_buf = [0u8; 512];
        let mut data_len = data_buf.len() as u32;
        let mut value_type = 0u32;
        let rc = unsafe {
            RegEnumValueW(
                hkey,
                index,
                name_buf.as_mut_ptr(),
                &mut name_len,
                std::ptr::null(),
                &mut value_type,
                data_buf.as_mut_ptr(),
                &mut data_len,
            )
        };
        if rc == ERROR_NO_MORE_ITEMS {
            break;
        }
        if rc == ERROR_SUCCESS && value_type == REG_SZ && data_len >= 2 {
            let units: Vec<u16> = data_buf[..data_len as usize]
                .chunks_exact(2)
                .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
                .collect();
            let text = String::from_utf16_lossy(&units);
            let port = text.trim_matches(|c: char| c == '\0' || c.is_whitespace());
            if !port.is_empty() {
                ports.push(port.to_string());
            }
        }
        index += 1;
        if index > 4096 {
            break;
        }
    }
    unsafe {
        RegCloseKey(hkey);
    }
    ports
}

/// Extract `(COM3)` (or a bare `COM3` token) from a device friendly name.
#[cfg_attr(not(windows), allow(dead_code))]
fn extract_com_port(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    if let Some(start) = lower.find("(com") {
        let rest = &text[start + 1..];
        let end = rest.find(')').unwrap_or(rest.len());
        let port = rest[..end].trim();
        if is_com_port(port) {
            return Some(port.to_ascii_uppercase());
        }
    }
    for token in text.split(|c: char| !c.is_ascii_alphanumeric()) {
        if is_com_port(token) {
            return Some(token.to_ascii_uppercase());
        }
    }
    None
}

#[cfg(windows)]
fn windows_friendly_ports() -> Vec<(String, String)> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
        SetupDiGetDeviceRegistryPropertyW, DIGCF_PRESENT, SPDRP_FRIENDLYNAME, SP_DEVINFO_DATA,
    };

    struct DevInfoGuard(isize);
    impl Drop for DevInfoGuard {
        fn drop(&mut self) {
            unsafe {
                SetupDiDestroyDeviceInfoList(self.0);
            }
        }
    }

    // GUID_DEVCLASS_PORTS = {4d36e978-e325-11ce-bfc1-08002be10318}
    const GUID_DEVCLASS_PORTS: windows_sys::core::GUID = windows_sys::core::GUID {
        data1: 0x4d36e978,
        data2: 0xe325,
        data3: 0x11ce,
        data4: [0xbf, 0xc1, 0x08, 0x00, 0x2b, 0xe1, 0x03, 0x18],
    };
    let handle = unsafe {
        SetupDiGetClassDevsW(
            &GUID_DEVCLASS_PORTS,
            std::ptr::null(),
            std::ptr::null_mut(),
            DIGCF_PRESENT,
        )
    };
    if handle == 0 || handle == -1 {
        return Vec::new();
    }
    let _guard = DevInfoGuard(handle);
    let mut out = Vec::new();
    let mut index = 0u32;
    loop {
        let mut info: SP_DEVINFO_DATA = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
        let ok = unsafe { SetupDiEnumDeviceInfo(handle, index, &mut info) };
        if ok == 0 {
            break;
        }
        index += 1;
        if index > 4096 {
            break;
        }
        let mut buf = [0u16; 256];
        let mut reg_type = 0u32;
        let mut required = 0u32;
        let got = unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                handle,
                &info,
                SPDRP_FRIENDLYNAME,
                &mut reg_type,
                buf.as_mut_ptr() as *mut u8,
                (buf.len() * std::mem::size_of::<u16>()) as u32,
                &mut required,
            )
        };
        if got == 0 {
            continue;
        }
        let len = ((required as usize) / 2).min(buf.len());
        let units = &buf[..len];
        let end = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
        let friendly = String::from_utf16_lossy(&units[..end]);
        let friendly = friendly.trim().to_string();
        if let Some(port) = extract_com_port(&friendly) {
            out.push((port, friendly));
        }
    }
    out
}

/// Generate auto Profiles for serial devices.
pub fn serial_profiles_from_devices(devices: &[SerialDevice]) -> Vec<AutoProfile> {
    let mut devices: Vec<SerialDevice> = devices.to_vec();
    devices.sort_by(|a, b| port_sort_key(&a.port).cmp(&port_sort_key(&b.port)));
    let mut used_ids = std::collections::HashSet::new();
    let mut out = Vec::new();
    for device in devices {
        let port = device.port.trim();
        if port.is_empty() {
            continue;
        }
        let base = port
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(port)
            .trim();
        let id = unique_id(format!("auto-serial-{}", slug(base)), &mut used_ids);
        let name = match device.friendly.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
            Some(friendly) => {
                if friendly.eq_ignore_ascii_case(port)
                    || friendly.to_ascii_lowercase().contains(&port.to_ascii_lowercase())
                {
                    clean_name(friendly, 120)
                } else {
                    clean_name(&format!("{friendly} ({port})"), 120)
                }
            }
            None => clean_name(port, 120),
        };
        let name = if name.is_empty() { clean_name(port, 120) } else { name };
        let mut yaml = String::new();
        yaml.push_str("schema_version: 1\n");
        yaml.push_str(&format!("id: {}\n", yaml_str(&id)));
        yaml.push_str("kind: terminal\n");
        yaml.push_str(&format!("name: {}\n", yaml_str(&name)));
        yaml.push_str("icon: \"serial\"\n");
        yaml.push_str("connection:\n  type: serial\n");
        yaml.push_str(&format!("  device: {}\n", yaml_str(port)));
        yaml.push_str("  baud_rate: 115200\n");
        yaml.push_str("  data_bits: 8\n");
        yaml.push_str("  parity: none\n");
        yaml.push_str("  stop_bits: one\n");
        yaml.push_str("  flow_control: none\n");
        yaml.push_str("  encoding: utf-8\n");
        yaml.push_str("  line_ending: crlf\n");
        yaml.push_str("terminal:\n  scrollback_lines: 10000\n  encoding: utf-8\n");
        out.push(AutoProfile {
            id,
            name,
            origin: AutoOrigin::Serial,
            content: yaml,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validate(profile: &AutoProfile) {
        let report = dotterm_profile::validate_text(
            &profile.content,
            dotterm_profile::Format::Yaml,
            &format!("auto://{}", profile.id),
            &dotterm_profile::SemanticContext::default(),
        );
        assert!(!report.has_errors(), "invalid {}: {:?}\n{}", profile.id, report.diagnostics, profile.content);
    }

    #[test]
    fn extracts_com_ports_from_friendly_names() {
        assert_eq!(extract_com_port("USB-SERIAL CH340 (COM3)").as_deref(), Some("COM3"));
        assert_eq!(extract_com_port("Standard Serial over Bluetooth link (COM12)").as_deref(), Some("COM12"));
        assert_eq!(extract_com_port("Prolific USB-to-Serial Comm Port (com4)").as_deref(), Some("COM4"));
        assert_eq!(extract_com_port("something COM7 here").as_deref(), Some("COM7"));
        assert_eq!(extract_com_port("USB Printer"), None);
    }

    #[test]
    fn windows_records_are_validated_deduped_and_sorted_numerically() {
        let records = vec![
            ("COM10".to_string(), None),
            ("com3".to_string(), Some("USB-SERIAL CH340 (COM3)".to_string())),
            ("COM3".to_string(), None),
            ("not-a-port".to_string(), None),
            ("COM0x".to_string(), None),
        ];
        let devices = parse_serial_records(&records, true);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].port, "COM3");
        assert_eq!(devices[0].friendly.as_deref(), Some("USB-SERIAL CH340 (COM3)"));
        assert_eq!(devices[1].port, "COM10");
        assert_eq!(devices[1].friendly, None);

        let profiles = serial_profiles_from_devices(&devices);
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0].id, "auto-serial-com3");
        assert_eq!(profiles[0].name, "USB-SERIAL CH340 (COM3)");
        assert_eq!(profiles[1].id, "auto-serial-com10");
        assert_eq!(profiles[1].name, "COM10");
        for p in &profiles {
            validate(p);
            assert_eq!(p.origin, AutoOrigin::Serial);
            assert!(p.content.contains("type: serial"));
            assert!(p.content.contains("baud_rate: 115200"));
            assert!(p.content.contains("data_bits: 8"));
            assert!(p.content.contains("parity: none"));
            assert!(p.content.contains("stop_bits: one"));
            assert!(p.content.contains("flow_control: none"));
            assert!(p.content.contains("encoding: utf-8"));
            assert!(p.content.contains("line_ending: crlf"));
        }
        assert!(profiles[0].content.contains("device: \"COM3\""));
    }

    #[test]
    fn unix_devices_use_device_path_as_name_and_slug() {
        let records = vec![
            ("/dev/ttyUSB0".to_string(), None),
            ("/dev/ttyACM1".to_string(), Some("Board A".to_string())),
            ("/dev/not a device".to_string(), None),
            ("COM3".to_string(), None),
        ];
        let devices = parse_serial_records(&records, false);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].port, "/dev/ttyACM1");
        assert_eq!(devices[1].port, "/dev/ttyUSB0");
        let profiles = serial_profiles_from_devices(&devices);
        assert_eq!(profiles[0].id, "auto-serial-ttyacm1");
        assert_eq!(profiles[0].name, "Board A (/dev/ttyACM1)");
        assert_eq!(profiles[1].id, "auto-serial-ttyusb0");
        assert_eq!(profiles[1].name, "/dev/ttyUSB0");
        for p in &profiles {
            validate(p);
        }
    }

    #[test]
    fn friendly_name_containing_port_is_kept_verbatim() {
        let profiles = serial_profiles_from_devices(&[SerialDevice {
            port: "COM3".into(),
            friendly: Some("USB-SERIAL CH340 (COM3)".into()),
        }]);
        assert_eq!(profiles[0].name, "USB-SERIAL CH340 (COM3)");
        let no_port = serial_profiles_from_devices(&[SerialDevice {
            port: "COM4".into(),
            friendly: Some("Some UART".into()),
        }]);
        assert_eq!(no_port[0].name, "Some UART (COM4)");
    }
}
