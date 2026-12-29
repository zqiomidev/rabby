//! Single-source Rabby brand constants.
//!
//! This Rust file is the only place that defines the product display name,
//! slug, environment prefix, binary names, data directory name, keyring/IPC
//! identifiers and repository metadata. Runtime code should reference these
//! constants instead of hardcoding product names or identifiers. Literal
//! occurrences in Cargo manifests, scripts, docs and packaging are kept in
//! sync through [`tool`] (`check` / `rename`).

#![forbid(unsafe_code)]

pub mod tool;

pub const DISPLAY_NAME: &str = "Rabby";
pub const SLUG: &str = "rabby";
pub const ENV_PREFIX: &str = "RABBY";
pub const DATA_DIR_NAME: &str = "rabby";

pub const REPOSITORY: &str = "https://github.com/zqiomidev/rabby";
pub const HOMEPAGE: &str = "https://github.com/zqiomidev/rabby";
pub const AUTHORS: &str = "Rabby Contributors";
pub const DESCRIPTION: &str =
    "Rabby — a lightweight, file-centric terminal workspace driven by Profile manifests";
pub const KEYWORDS: &str = "rabby,terminal,profile,pty,ssh,mcp";

pub const CLI_BIN: &str = "rabby";
pub const CLI_BIN_EXE: &str = "rabby.exe";
pub const DAEMON_BIN: &str = "rabby-daemon";
pub const DAEMON_BIN_EXE: &str = "rabby-daemon.exe";
pub const GUI_BIN: &str = "rabby-gui";
pub const GUI_BIN_EXE: &str = "rabby-gui.exe";
pub const PIPE_BASE_NAME: &str = "rabby";
pub const KEYRING_SERVICE: &str = "rabby";
pub const USER_AGENT: &str = "rabby";

pub const PROJECT_DIR_NAME: &str = ".rabby";
pub const PROJECT_PROFILES_DIR: &str = ".rabby/profiles";

pub const ENV_DATA_DIR: &str = "RABBY_DATA_DIR";
pub const ENV_PORTABLE: &str = "RABBY_PORTABLE";
pub const ENV_SOCKET: &str = "RABBY_SOCKET";
pub const ENV_CORE: &str = "RABBY_CORE";
pub const ENV_GUI: &str = "RABBY_GUI";
pub const ENV_STATE_DIR: &str = "RABBY_STATE_DIR";
pub const ENV_LOG_DIR: &str = "RABBY_LOG_DIR";
pub const ENV_PLUGIN_ID: &str = "RABBY_PLUGIN_ID";
pub const ENV_PLUGIN_DIR: &str = "RABBY_PLUGIN_DIR";
pub const ENV_PLUGIN_DIRS: &str = "RABBY_PLUGIN_DIRS";
pub const ENV_PLUGIN_API_VERSION: &str = "RABBY_PLUGIN_API_VERSION";
pub const ENV_NO_MCP_AUTOSTART: &str = "RABBY_NO_MCP_AUTOSTART";
pub const ENV_SSH_CONFIG: &str = "RABBY_SSH_CONFIG";
pub const ENV_AUTO_DETECT: &str = "RABBY_AUTO_DETECT";
pub const ENV_WSL_LIST_VERBOSE: &str = "RABBY_WSL_LIST_VERBOSE";
pub const ENV_DATA_PLANE: &str = "RABBY_DATA_PLANE";
pub const ENV_GUI_PROBE_REPORT: &str = "RABBY_GUI_PROBE_REPORT";
pub const ENV_E2E_BIN_DIR: &str = "RABBY_E2E_BIN_DIR";
pub const ENV_EDITOR: &str = "RABBY_EDITOR";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_brand_constants_are_well_formed() {
        assert!(!DISPLAY_NAME.is_empty());
        assert_eq!(SLUG, SLUG.to_ascii_lowercase());
        assert_eq!(ENV_PREFIX, ENV_PREFIX.to_ascii_uppercase());
        assert_eq!(CLI_BIN, SLUG);
        assert_eq!(CLI_BIN_EXE, format!("{CLI_BIN}.exe"));
        assert_eq!(DAEMON_BIN, format!("{SLUG}-daemon"));
        assert_eq!(DAEMON_BIN_EXE, format!("{DAEMON_BIN}.exe"));
        assert_eq!(GUI_BIN, format!("{SLUG}-gui"));
        assert_eq!(GUI_BIN_EXE, format!("{GUI_BIN}.exe"));
        assert_eq!(DATA_DIR_NAME, SLUG);
        assert_eq!(PIPE_BASE_NAME, SLUG);
        assert_eq!(KEYRING_SERVICE, SLUG);
        assert_eq!(PROJECT_DIR_NAME, format!(".{SLUG}"));
        assert_eq!(PROJECT_PROFILES_DIR, format!(".{SLUG}/profiles"));
        assert_eq!(ENV_DATA_DIR, format!("{ENV_PREFIX}_DATA_DIR"));
        assert_eq!(ENV_PORTABLE, format!("{ENV_PREFIX}_PORTABLE"));
        assert_eq!(ENV_SOCKET, format!("{ENV_PREFIX}_SOCKET"));
        assert_eq!(ENV_CORE, format!("{ENV_PREFIX}_CORE"));
        assert_eq!(REPOSITORY, HOMEPAGE);
    }
}
