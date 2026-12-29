//! WASM plugin default limit parsing/formatting/patching.

use serde_yaml::Value;

use super::yaml_patch::{patch_yaml_path, PatchValue};

/// Default sandbox limits for in-Core WASM plugins (`plugins.wasm`).
pub const DEFAULT_WASM_TIMEOUT_MS: u64 = 5_000;
pub const MIN_WASM_TIMEOUT_MS: u64 = 100;
pub const MAX_WASM_TIMEOUT_MS: u64 = 60_000;
pub const DEFAULT_WASM_MAX_MEMORY_MIB: u64 = 16;
pub const MIN_WASM_MAX_MEMORY_MIB: u64 = 1;
pub const MAX_WASM_MAX_MEMORY_MIB: u64 = 64;
pub const DEFAULT_WASM_MAX_MEMORY_BYTES: u64 =
    DEFAULT_WASM_MAX_MEMORY_MIB * 1024 * 1024;
pub const MIN_WASM_MAX_MEMORY_BYTES: u64 = MIN_WASM_MAX_MEMORY_MIB * 1024 * 1024;
pub const MAX_WASM_MAX_MEMORY_BYTES: u64 = MAX_WASM_MAX_MEMORY_MIB * 1024 * 1024;
pub const DEFAULT_WASM_MAX_FUEL: u64 = 500_000_000;
pub const MIN_WASM_MAX_FUEL: u64 = 1_000;
pub const MAX_WASM_MAX_FUEL: u64 = 10_000_000_000;

/// Effective WASM default limits shown on the Plugins page (built-in defaults
/// when `plugins.wasm.*` is omitted or invalid).
#[derive(Debug, Clone, PartialEq)]
pub struct WasmDefaults {
    pub timeout_ms: u64,
    pub max_memory_bytes: u64,
    pub max_fuel: u64,
}

impl Default for WasmDefaults {
    fn default() -> Self {
        Self {
            timeout_ms: DEFAULT_WASM_TIMEOUT_MS,
            max_memory_bytes: DEFAULT_WASM_MAX_MEMORY_BYTES,
            max_fuel: DEFAULT_WASM_MAX_FUEL,
        }
    }
}

pub fn parse_wasm_memory_mib(raw: &str) -> Option<u64> {
    let mib: f64 = raw.trim().parse().ok()?;
    if !mib.is_finite() {
        return None;
    }
    let bytes = (mib * 1024.0 * 1024.0).round();
    if bytes < MIN_WASM_MAX_MEMORY_BYTES as f64 || bytes > MAX_WASM_MAX_MEMORY_BYTES as f64 {
        return None;
    }
    Some(bytes as u64)
}

pub fn format_wasm_memory_mib(bytes: u64) -> String {
    let mib = bytes as f64 / (1024.0 * 1024.0);
    if (mib - mib.round()).abs() < 1e-9 {
        format!("{mib:.0}")
    } else {
        let text = format!("{mib:.2}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Parse `plugins.wasm` defaults from a `global.yaml` document. Missing or
/// out-of-range values keep the built-in defaults.
pub fn parse_wasm_defaults(yaml: &str) -> WasmDefaults {
    let mut out = WasmDefaults::default();
    let Ok(value) = serde_yaml::from_str::<Value>(yaml) else {
        return out;
    };
    let Some(wasm) = value.get("plugins").and_then(|plugins| plugins.get("wasm")) else {
        return out;
    };
    if let Some(v) = wasm.get("timeout_ms").and_then(Value::as_u64) {
        if (MIN_WASM_TIMEOUT_MS..=MAX_WASM_TIMEOUT_MS).contains(&v) {
            out.timeout_ms = v;
        }
    }
    if let Some(v) = wasm.get("max_memory_bytes").and_then(Value::as_u64) {
        if (MIN_WASM_MAX_MEMORY_BYTES..=MAX_WASM_MAX_MEMORY_BYTES).contains(&v) {
            out.max_memory_bytes = v;
        }
    }
    if let Some(v) = wasm.get("max_fuel").and_then(Value::as_u64) {
        if (MIN_WASM_MAX_FUEL..=MAX_WASM_MAX_FUEL).contains(&v) {
            out.max_fuel = v;
        }
    }
    out
}


/// Patch one global default WASM sandbox limit (`plugins.wasm.*`) while
/// preserving comments and all other plugin entries.
pub fn patch_wasm_default_timeout_ms(yaml: &str, timeout_ms: u64) -> String {
    patch_yaml_path(
        yaml,
        &["plugins", "wasm", "timeout_ms"],
        PatchValue::Int(timeout_ms as i64),
    )
}

pub fn patch_wasm_default_max_memory_bytes(yaml: &str, max_memory_bytes: u64) -> String {
    patch_yaml_path(
        yaml,
        &["plugins", "wasm", "max_memory_bytes"],
        PatchValue::Int(max_memory_bytes as i64),
    )
}

pub fn patch_wasm_default_max_fuel(yaml: &str, max_fuel: u64) -> String {
    patch_yaml_path(
        yaml,
        &["plugins", "wasm", "max_fuel"],
        PatchValue::Int(max_fuel as i64),
    )
}
