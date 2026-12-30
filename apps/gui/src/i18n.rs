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

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, OnceLock, RwLock};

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

/// Resolved `(locale, key) -> &'static str` translation cache.
///
/// All embedded translations come from rust-i18n's static backend, so the
/// values have `'static` lifetime. Keying by locale means hot `set_locale`
/// switches (`apply_locale`) are visible immediately with no invalidation.
fn translation_cache() -> &'static RwLock<HashMap<String, HashMap<String, &'static str>>> {
    static CACHE: OnceLock<RwLock<HashMap<String, HashMap<String, &'static str>>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Translate `key` as a zero-allocation `&'static str` (cached by locale).
/// Missing keys fall back to `zh-CN` inside rust-i18n; if still missing the
/// key itself is returned and recorded once for diagnostics.
pub fn t_static(key: &str) -> &'static str {
    let locale = rust_i18n::locale();
    let cache = translation_cache();
    if let Ok(guard) = cache.read() {
        if let Some(text) = guard.get(&*locale).and_then(|m| m.get(key)).copied() {
            return text;
        }
    }
    // `_rust_i18n_try_translate` borrows from the static embedded backend, so
    // a hit is always `Cow::Borrowed(&'static str)`. The `Owned` arm handles
    // any hypothetical custom backend value without leaking repeatedly (the
    // leaked string is inserted in the cache below, bounded by key count).
    // Type annotation fixes `'static` without a late-bound lifetime turbofish.
    let resolved: Option<Cow<'static, str>> =
        crate::_rust_i18n_try_translate(&locale, key);
    let resolved = resolved.map(|cow| match cow {
        Cow::Borrowed(s) => s,
        Cow::Owned(s) => Box::leak(s.into_boxed_str()),
    });
    let missing = resolved.is_none();
    let text = resolved.unwrap_or_else(|| Box::leak(key.to_string().into_boxed_str()));
    if let Ok(mut guard) = cache.write() {
        guard
            .entry((*locale).to_string())
            .or_default()
            .insert(key.to_string(), text);
    }
    if missing {
        if let Ok(mut missing_set) = missing_registry().lock() {
            if missing_set.insert(key.to_string()) {
                tracing::warn!(key, locale = %*locale, "i18n.missing_key");
            }
        }
    }
    text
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
/// a diagnostic once. Uses the `(locale, key)` cache to avoid repeated backend
/// lookups on hot render paths.
pub fn t(key: &str) -> String {
    t_static(key).to_owned()
}

/// Translate `key` and interpolate `%{name}` placeholders with `args`.
/// Single-pass substitution with one output allocation for common templates.
pub fn t_args(key: &str, args: &[(&str, String)]) -> String {
    let text = t_static(key);
    if args.is_empty() || !text.contains("%{") {
        return text.to_owned();
    }
    // Values containing `%{` can introduce further placeholders under the
    // original sequential-replace semantics; keep that behaviour for safety.
    if args.iter().any(|(_, value)| value.contains("%{")) {
        let mut text = text.to_owned();
        for (name, value) in args {
            text = text.replace(&format!("%{{{name}}}"), value);
        }
        return text;
    }
    let capacity = text.len() + args.iter().map(|(_, v)| v.len()).sum::<usize>();
    let mut out = String::with_capacity(capacity);
    let mut rest = text;
    while let Some(start) = rest.find("%{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else { break };
        let name = &after[..end];
        if let Some((_, value)) = args.iter().find(|(n, _)| *n == name) {
            out.push_str(value);
        } else {
            out.push_str("%{");
            out.push_str(name);
            out.push('}');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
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
    fn static_cache_follows_locale_hot_switch() {
        let _guard = locale_guard();
        apply_locale(Some("zh-CN"));
        assert_eq!(t_static("common.retry"), "重试");
        assert_eq!(t("common.retry"), "重试");
        apply_locale(Some("en-US"));
        assert_eq!(t_static("common.retry"), "Retry");
        assert_eq!(t("common.retry"), "Retry");
        apply_locale(Some("zh-CN"));
        assert_eq!(t_static("common.retry"), "重试");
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
