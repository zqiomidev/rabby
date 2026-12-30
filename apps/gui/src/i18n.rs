//! Runtime internationalization for the GUI (`zh-CN` default, `en-US`).
//!
//! Resources live in `apps/gui/locales/{zh-CN,en-US}.yaml` and are embedded
//! into the binary at compile time by `rust-i18n` (no runtime files to ship).
//!
//! Locale resolution (docs/11-i18n.md):
//!   1. `global.app.locale`
//!   2. system locale (`sys-locale`)
//!   3. `zh-CN` fallback
//!
//! Missing keys fall back to `zh-CN` inside rust-i18n; if both locales miss
//! the key we return the key itself and record it once for diagnostics.

use std::collections::BTreeSet;
use std::sync::{Mutex, OnceLock};

// The `rust_i18n::i18n!("locales", ...)` macro is invoked at the crate root
// (`lib.rs`) so generated lookup helpers live in `crate::_rust_i18n_t`.

/// Supported canonical locales.
pub const SUPPORTED_LOCALES: &[&str] = &["zh-CN", "en-US"];
/// Default and fallback locale.
pub const DEFAULT_LOCALE: &str = "zh-CN";

fn missing_registry() -> &'static Mutex<BTreeSet<String>> {
    static MISSING: OnceLock<Mutex<BTreeSet<String>>> = OnceLock::new();
    MISSING.get_or_init(|| Mutex::new(BTreeSet::new()))
}

/// Normalize a user/system locale tag (`zh`, `zh_CN`, `en-GB`, ...) to a
/// supported canonical tag, or `None` when unsupported.
pub fn normalize_locale(raw: &str) -> Option<&'static str> {
    let lower = raw.trim().replace('_', "-").to_ascii_lowercase();
    match lower.as_str() {
        "zh" | "zh-cn" | "zh-hans" | "zh-hans-cn" | "zh-sg" | "zh-tw" | "zh-hant" => Some("zh-CN"),
        "en" | "en-us" | "en-gb" | "en-au" | "en-ca" | "en-nz" => Some("en-US"),
        _ => None,
    }
}

/// System locale mapped onto a supported tag, if any.
pub fn system_locale() -> Option<&'static str> {
    sys_locale::get_locale().and_then(|raw| normalize_locale(&raw))
}

/// Resolve the active locale: `global.app.locale` > system locale > `zh-CN`.
pub fn resolve_locale(profile_locale: Option<&str>) -> &'static str {
    profile_locale
        .and_then(normalize_locale)
        .or_else(system_locale)
        .unwrap_or(DEFAULT_LOCALE)
}

/// Apply the resolved locale to rust-i18n. Returns the canonical locale used.
pub fn apply_locale(profile_locale: Option<&str>) -> &'static str {
    let locale = resolve_locale(profile_locale);
    rust_i18n::set_locale(locale);
    locale
}

/// Initialize with the system locale (called once at GUI startup before the
/// `global` Profile is loaded; the Profile locale is applied on load).
pub fn init() -> &'static str {
    apply_locale(None)
}

/// Current active canonical locale.
pub fn current_locale() -> String {
    rust_i18n::locale().to_string()
}

/// Translate `key` in the active locale. Missing keys fall back to `zh-CN`
/// inside rust-i18n and, if still missing, return `key` itself while recording
/// a diagnostic once.
pub fn t(key: &str) -> String {
    let text = rust_i18n::t!(key).to_string();
    if text == key {
        if let Ok(mut missing) = missing_registry().lock() {
            if missing.insert(key.to_string()) {
                tracing::warn!(key, locale = %current_locale(), "i18n.missing_key");
            }
        }
    }
    text
}

/// Translate `key` and interpolate `%{name}` placeholders with `args`.
pub fn t_args(key: &str, args: &[(&str, String)]) -> String {
    let mut text = t(key);
    for (name, value) in args {
        text = text.replace(&format!("%{{{name}}}"), value);
    }
    text
}

/// Keys that were requested but missing in both locales (diagnostics/tests).
pub fn missing_keys() -> Vec<String> {
    missing_registry()
        .lock()
        .map(|set| set.iter().cloned().collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn flatten(value: &serde_yaml::Value, prefix: &str, out: &mut BTreeSet<String>) {
        match value {
            serde_yaml::Value::Mapping(map) => {
                for (k, v) in map {
                    let Some(key) = k.as_str() else { continue };
                    let full = if prefix.is_empty() {
                        key.to_string()
                    } else {
                        format!("{prefix}.{key}")
                    };
                    flatten(v, &full, out);
                }
            }
            serde_yaml::Value::Null => {}
            _ => {
                out.insert(prefix.to_string());
            }
        }
    }

    fn keys_of(yaml: &str) -> BTreeSet<String> {
        let value: serde_yaml::Value = serde_yaml::from_str(yaml).expect("valid locale yaml");
        let mut out = BTreeSet::new();
        flatten(&value, "", &mut out);
        out
    }

    fn placeholders(text: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let bytes = text.as_bytes();
        let mut i = 0;
        while i + 3 < bytes.len() {
            if bytes[i] == b'%' && bytes[i + 1] == b'{' {
                if let Some(end) = text[i + 2..].find('}') {
                    out.insert(text[i + 2..i + 2 + end].to_string());
                    i += 2 + end;
                }
            }
            i += 1;
        }
        out
    }

    #[test]
    fn locale_normalization_and_resolution_priority() {
        assert_eq!(normalize_locale("zh_CN"), Some("zh-CN"));
        assert_eq!(normalize_locale("ZH"), Some("zh-CN"));
        assert_eq!(normalize_locale("en-GB"), Some("en-US"));
        assert_eq!(normalize_locale("en"), Some("en-US"));
        assert_eq!(normalize_locale("fr-FR"), None);
        assert_eq!(normalize_locale("  "), None);

        // Explicit Profile locale always wins over system/default.
        assert_eq!(resolve_locale(Some("en-US")), "en-US");
        assert_eq!(resolve_locale(Some("zh-CN")), "zh-CN");
        // Unknown profile locale falls through to system or default; never panics.
        let fallback = resolve_locale(Some("xx-YY"));
        assert!(SUPPORTED_LOCALES.contains(&fallback));
    }

    #[test]
    fn apply_locale_switches_translations_immediately() {
        let _guard = locale_guard();
        let zh = apply_locale(Some("zh-CN"));
        assert_eq!(zh, "zh-CN");
        assert_eq!(current_locale(), "zh-CN");
        assert_eq!(t("common.retry"), "重试");

        let en = apply_locale(Some("en-US"));
        assert_eq!(en, "en-US");
        assert_eq!(current_locale(), "en-US");
        assert_eq!(t("common.retry"), "Retry");

        // Switching back (hot reload style) restores Chinese without restart.
        apply_locale(Some("zh-CN"));
        assert_eq!(t("common.retry"), "重试");
    }

    #[test]
    fn zh_cn_connection_copy_is_translated_and_uses_keychain_terminology() {
        let _guard = locale_guard();
        apply_locale(Some("zh-CN"));
        // Consistent UI term: 系统钥匙串 (never 密钥链).
        assert_eq!(
            t("settings.general.reset_dialog_keep"),
            "你创建的连接配置、用户主题与系统钥匙串中的密码都会保留。"
        );
        assert!(!include_str!("../locales/zh-CN.yaml").contains("密钥链"));
        assert!(!t("connections_ui.ssh_options.password_save_hint").is_empty());
        // Connection modal labels that used to stay in English are localized.
        assert_eq!(t("connections_ui.ssh_options.username_placeholder"), "每次询问");
        assert_eq!(t("connections_ui.scripts.expect"), "期望");
        assert_eq!(t("connections_ui.scripts.send"), "发送");
        assert_eq!(t("connections_ui.serial_options.parity_mark"), "标记");
        assert_eq!(t("connections_ui.serial_options.parity_space"), "空格");

        // English keeps the source terms.
        apply_locale(Some("en-US"));
        assert_eq!(t("connections_ui.ssh_options.username_placeholder"), "Ask every time");
        assert_eq!(t("connections_ui.scripts.expect"), "Expect");
        assert_eq!(t("connections_ui.scripts.send"), "Send");
        assert_eq!(t("connections_ui.serial_options.parity_mark"), "Mark");
        assert_eq!(t("connections_ui.serial_options.parity_space"), "Space");
        apply_locale(Some("zh-CN"));
    }

    #[test]
    fn arguments_are_interpolated_per_locale() {
        let _guard = locale_guard();
        apply_locale(Some("zh-CN"));
        let zh = t_args("connections.errors_count", &[("count", "3".into())]);
        assert_eq!(zh, "3 个错误");
        apply_locale(Some("en-US"));
        let en = t_args("connections.errors_count", &[("count", "3".into())]);
        assert_eq!(en, "3 errors");
        apply_locale(Some("zh-CN"));
    }

    #[test]
    fn missing_key_falls_back_to_key_and_is_recorded() {
        let _guard = locale_guard();
        apply_locale(Some("en-US"));
        let key = "test.missing_key_for_diagnostic_9f3a";
        assert_eq!(t(key), key);
        assert!(missing_keys().iter().any(|k| k == key));
        apply_locale(Some("zh-CN"));
    }

    #[test]
    fn locale_resources_have_identical_keys_and_placeholders() {
        let zh = keys_of(include_str!("../locales/zh-CN.yaml"));
        let en = keys_of(include_str!("../locales/en-US.yaml"));
        assert!(!zh.is_empty());
        let only_zh: Vec<&String> = zh.difference(&en).collect();
        let only_en: Vec<&String> = en.difference(&zh).collect();
        assert!(only_zh.is_empty(), "keys missing in en-US: {only_zh:?}");
        assert!(only_en.is_empty(), "keys missing in zh-CN: {only_en:?}");

        // Every leaf must be a non-empty string and keep the same placeholders.
        let zh_value: serde_yaml::Value = serde_yaml::from_str(include_str!("../locales/zh-CN.yaml")).unwrap();
        let en_value: serde_yaml::Value = serde_yaml::from_str(include_str!("../locales/en-US.yaml")).unwrap();
        fn leaf_map(value: &serde_yaml::Value, prefix: &str, out: &mut std::collections::BTreeMap<String, String>) {
            match value {
                serde_yaml::Value::Mapping(map) => {
                    for (k, v) in map {
                        if let Some(key) = k.as_str() {
                            let full = if prefix.is_empty() { key.to_string() } else { format!("{prefix}.{key}") };
                            leaf_map(v, &full, out);
                        }
                    }
                }
                serde_yaml::Value::String(s) => {
                    out.insert(prefix.to_string(), s.clone());
                }
                _ => {}
            }
        }
        let mut zh_leaves = std::collections::BTreeMap::new();
        let mut en_leaves = std::collections::BTreeMap::new();
        leaf_map(&zh_value, "", &mut zh_leaves);
        leaf_map(&en_value, "", &mut en_leaves);
        for (key, zh_text) in &zh_leaves {
            assert!(!zh_text.trim().is_empty(), "empty zh-CN value for {key}");
            let en_text = en_leaves.get(key).unwrap_or_else(|| panic!("missing en-US key {key}"));
            assert!(!en_text.trim().is_empty(), "empty en-US value for {key}");
            assert_eq!(
                placeholders(zh_text),
                placeholders(en_text),
                "placeholder mismatch for {key}"
            );
        }
    }

    /// Serialize tests that mutate the global rust-i18n locale.
    fn locale_guard() -> std::sync::MutexGuard<'static, ()> {
        super::LOCALE_TEST_LOCK
            .get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
static LOCALE_TEST_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

/// Shared test-only guard so tests asserting translations are not affected by
/// the locale-switching tests running concurrently.
#[cfg(test)]
pub(crate) fn test_locale_guard() -> std::sync::MutexGuard<'static, ()> {
    LOCALE_TEST_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
