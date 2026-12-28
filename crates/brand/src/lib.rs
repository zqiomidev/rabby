//! Single-source brand constants generated from repository-root `brand.toml`.
//!
//! Runtime code should reference these constants instead of hardcoding the
//! product name, binary names, environment prefix, data directory name or
//! keyring/pipe service identifiers. Literal occurrences in Cargo manifests,
//! scripts, docs and packaging are maintained through `brand-tool`.

#![forbid(unsafe_code)]

include!(concat!(env!("OUT_DIR"), "/brand.rs"));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_brand_constants_are_well_formed() {
        assert!(!DISPLAY_NAME.is_empty());
        assert_eq!(SLUG, SLUG.to_ascii_lowercase());
        assert_eq!(ENV_PREFIX, ENV_PREFIX.to_ascii_uppercase());
        assert_eq!(CLI_BIN, SLUG);
        assert_eq!(DAEMON_BIN, format!("{SLUG}-daemon"));
        assert_eq!(DAEMON_BIN_EXE, format!("{SLUG}-daemon.exe"));
        assert_eq!(GUI_BIN, format!("{SLUG}-gui"));
        assert_eq!(DATA_DIR_NAME, SLUG);
        assert_eq!(PIPE_BASE_NAME, SLUG);
        assert_eq!(KEYRING_SERVICE, SLUG);
        assert_eq!(PROJECT_DIR_NAME, format!(".{SLUG}"));
        assert_eq!(PROJECT_PROFILES_DIR, format!(".{SLUG}/profiles"));
        assert_eq!(ENV_DATA_DIR, format!("{ENV_PREFIX}_DATA_DIR"));
        assert!(ENV_DATA_DIR.ends_with("_DATA_DIR"));
    }
}
