//! Centralized Rabby runtime data layout (docs/09 §4).
//!
//! All binaries (Core, CLI, GUI, MCP Server) share this single resolver so the
//! Profile directory, logs, runtime state and plugins always live under the
//! same data root:
//!
//! ```text
//! <data-root>/
//!   profiles/   # user Profile YAML (the folder "Open profiles folder" opens)
//!   logs/       # debug + session logs
//!   state/      # runtime-state.json
//!   runtime/    # per-user daemon lock + discovery file (daemon.json)
//!   plugins/    # installed plugins (each child dir has plugin.yaml)
//! ```
//!
//! Resolution order for `<data-root>`:
//!
//! 1. `RABBY_DATA_DIR` (explicit override; `~` is expanded).
//! 2. Portable layout `<install-root>/data` only when explicitly requested:
//!    a `.portable` marker file exists in the install root or
//!    `RABBY_PORTABLE=1` is set, and the install root is writable (read-only
//!    locations and read-only media fall back to the per-user directory).
//!    `RABBY_PORTABLE=0` forces the per-user directory even when a marker is
//!    present. Installed builds without a portable request never write into
//!    the install directory.
//! 3. Per-user data directory:
//!    - Windows: `%APPDATA%\rabby` (Roaming AppData; or
//!      `<home>\AppData\Roaming\rabby` when APPDATA is not under the active
//!      USERPROFILE/HOME, which also keeps isolated test HOME directories
//!      isolated);
//!    - macOS: `~/Library/Application Support/rabby`;
//!    - Linux/BSD: `$XDG_DATA_HOME/rabby` or `~/.local/share/rabby`.
//!
//! `install-root` is the directory containing the GUI/Core executable, or the
//! parent of `bin/` when the executable lives in `<install-root>/bin` (CLI).

use std::{
    env,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

/// Environment variable overriding the entire data root.
pub const DATA_DIR_ENV: &str = rabby_brand::ENV_DATA_DIR;
/// Environment variable forcing (`1`) or disabling (`0`) portable mode.
pub const PORTABLE_ENV: &str = rabby_brand::ENV_PORTABLE;
/// Optional marker file in the install root that requests portable mode.
pub const PORTABLE_MARKER: &str = ".portable";

pub const PROFILES_SUBDIR: &str = "profiles";
pub const LOGS_SUBDIR: &str = "logs";
pub const STATE_SUBDIR: &str = "state";
pub const RUNTIME_SUBDIR: &str = "runtime";
pub const PLUGINS_SUBDIR: &str = "plugins";

/// Safe plugin id for plugin data directories: 1–128 chars of `[a-z0-9._-]`
/// starting with a lowercase alphanumeric (same rule as protocol plugin ids;
/// kept local so `paths` stays dependency-free).
pub fn is_valid_plugin_data_id(plugin_id: &str) -> bool {
    let id = plugin_id.trim();
    let mut chars = id.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit() => {}
        _ => return false,
    }
    id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

/// Where the active data root came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataRootKind {
    /// `RABBY_DATA_DIR` was set.
    Explicit,
    /// `<install-root>/data` (explicit `.portable` marker or `RABBY_PORTABLE=1`
    /// with a writable install root).
    Portable,
    /// Per-user data directory (default for installed/dev binaries, read-only
    /// installs, or `RABBY_PORTABLE=0`).
    User,
}

/// Resolved data layout for the current process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataLayout {
    pub root: PathBuf,
    pub kind: DataRootKind,
    /// Install root derived from the executable path, when available.
    pub install_root: Option<PathBuf>,
}

impl DataLayout {
    pub fn profiles_dir(&self) -> PathBuf {
        self.root.join(PROFILES_SUBDIR)
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.root.join(LOGS_SUBDIR)
    }

    pub fn state_dir(&self) -> PathBuf {
        self.root.join(STATE_SUBDIR)
    }

    /// Per-user runtime directory holding the unique daemon lock and endpoint
    /// discovery file (never contains secrets).
    pub fn runtime_dir(&self) -> PathBuf {
        self.root.join(RUNTIME_SUBDIR)
    }

    pub fn plugins_dir(&self) -> PathBuf {
        self.root.join(PLUGINS_SUBDIR)
    }

    /// Per-plugin private data directory (`<data-root>/plugins/<plugin_id>`).
    /// Returns `None` for unsafe/invalid plugin ids (path traversal guard).
    pub fn plugin_data_dir(&self, plugin_id: &str) -> Option<PathBuf> {
        if !is_valid_plugin_data_id(plugin_id) {
            return None;
        }
        Some(self.plugins_dir().join(plugin_id.trim()))
    }
}

/// Snapshot of the environment variables used for path resolution.
///
/// Taking a snapshot keeps [`resolve_with_env`] pure and unit-testable without
/// mutating process-global environment variables.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvSnapshot {
    pub data_dir: Option<OsString>,
    pub portable: Option<OsString>,
    pub home: Option<OsString>,
    pub userprofile: Option<OsString>,
    pub appdata: Option<OsString>,
    /// Kept for callers that still snapshot it; Windows data resolution uses
    /// Roaming `APPDATA`, never `LOCALAPPDATA`.
    pub localappdata: Option<OsString>,
    pub xdg_data_home: Option<OsString>,
}

fn non_empty(value: Option<OsString>) -> Option<OsString> {
    value.filter(|v| !v.is_empty())
}

impl EnvSnapshot {
    pub fn from_process() -> Self {
        Self {
            data_dir: non_empty(env::var_os(DATA_DIR_ENV)),
            portable: non_empty(env::var_os(PORTABLE_ENV)),
            home: non_empty(env::var_os("HOME")),
            userprofile: non_empty(env::var_os("USERPROFILE")),
            appdata: non_empty(env::var_os("APPDATA")),
            localappdata: non_empty(env::var_os("LOCALAPPDATA")),
            xdg_data_home: non_empty(env::var_os("XDG_DATA_HOME")),
        }
    }
}

fn platform_home(env: &EnvSnapshot) -> Option<PathBuf> {
    non_empty(env.userprofile.clone())
        .or_else(|| non_empty(env.home.clone()))
        .map(PathBuf::from)
}

fn expand_tilde(raw: &OsString, home: Option<&Path>) -> PathBuf {
    let Some(home) = home else {
        return PathBuf::from(raw);
    };
    let text = raw.to_string_lossy();
    if text == "~" {
        return home.to_path_buf();
    }
    if let Some(rest) = text
        .strip_prefix("~/")
        .or_else(|| text.strip_prefix("~\\"))
    {
        return home.join(rest);
    }
    PathBuf::from(raw)
}

/// Install root for an executable path.
///
/// - `<install-root>/bin/rabby(.exe)` -> `<install-root>`
/// - `<install-root>/rabby-gui(.exe)` / `rabby-daemon(.exe)` -> `<install-root>`
pub fn install_root_from(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    if dir.as_os_str().is_empty() {
        return None;
    }
    let is_bin = dir
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.eq_ignore_ascii_case("bin"))
        .unwrap_or(false);
    if is_bin {
        dir.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
    } else {
        Some(dir.to_path_buf())
    }
}

/// Whether `exe` is a Cargo/development build (target/debug|release), which
/// must never write runtime data into the build tree or target dir.
pub fn is_dev_binary(exe: &Path) -> bool {
    if let Some(dir) = exe.parent() {
        if let Some(name) = dir.file_name().and_then(|n| n.to_str()) {
            if name.eq_ignore_ascii_case("debug") || name.eq_ignore_ascii_case("release") {
                return true;
            }
        }
    }
    for ancestor in exe.ancestors().skip(1).take(5) {
        if ancestor.join("CACHEDIR.TAG").is_file() {
            return true;
        }
        if let Some(name) = ancestor.file_name().and_then(|n| n.to_str()) {
            let lower = name.to_ascii_lowercase();
            if lower == "target"
                && ancestor
                    .parent()
                    .map(|p| p.join("Cargo.toml").is_file())
                    .unwrap_or(false)
            {
                return true;
            }
        }
    }
    false
}

fn env_toggle(raw: Option<&OsString>) -> Option<bool> {
    let text = raw?.to_string_lossy().trim().to_ascii_lowercase();
    match text.as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn path_within(child: &Path, parent: &Path) -> bool {
    let normalize = |path: &Path| {
        path.to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase()
            .trim_end_matches('/')
            .to_string()
    };
    let child = normalize(child);
    let parent = normalize(parent);
    !parent.is_empty() && (child == parent || child.starts_with(&format!("{parent}/")))
}

/// Per-user data directory (`<user-data>/rabby`).
pub fn user_data_root_from(env: &EnvSnapshot) -> PathBuf {
    #[cfg(windows)]
    {
        let home = platform_home(env);
        let roaming = env.appdata.clone().map(PathBuf::from);
        let base = match (&roaming, &home) {
            // Standard Windows: Roaming APPDATA lives under the active profile.
            (Some(appdata), Some(home)) if path_within(appdata, home) => appdata.clone(),
            // Isolated test/portable HOME override: keep data inside it instead
            // of leaking into the real user's Roaming AppData.
            (Some(_), Some(home)) => home.join("AppData").join("Roaming"),
            (Some(appdata), None) => appdata.clone(),
            (None, Some(home)) => home.join("AppData").join("Roaming"),
            (None, None) => env::temp_dir(),
        };
        base.join(rabby_brand::DATA_DIR_NAME)
    }
    #[cfg(target_os = "macos")]
    {
        platform_home(env)
            .unwrap_or_else(env::temp_dir)
            .join("Library")
            .join("Application Support")
            .join(rabby_brand::DATA_DIR_NAME)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let base = env
            .xdg_data_home
            .clone()
            .map(PathBuf::from)
            .or_else(|| platform_home(env).map(|h| h.join(".local").join("share")))
            .unwrap_or_else(env::temp_dir);
        base.join(rabby_brand::DATA_DIR_NAME)
    }
    #[cfg(not(any(windows, unix, target_os = "macos")))]
    {
        let _ = env;
        env::temp_dir().join(rabby_brand::DATA_DIR_NAME)
    }
}

fn probe_writable(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let probe = dir.join(format!(
        ".{}-write-probe-{}-{nanos}",
        rabby_brand::SLUG,
        std::process::id()
    ));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Resolve the data layout from an executable path and an environment snapshot.
///
/// This is the pure core of [`data_layout`], exposed for tests and embedders.
pub fn resolve_with_env(exe: Option<&Path>, env: &EnvSnapshot) -> DataLayout {
    let install_root = exe.and_then(install_root_from);
    let home = platform_home(env);

    if let Some(raw) = env.data_dir.as_ref().filter(|v| !v.is_empty()) {
        return DataLayout {
            root: expand_tilde(raw, home.as_deref()),
            kind: DataRootKind::Explicit,
            install_root,
        };
    }

    let portable_flag = env_toggle(env.portable.as_ref());
    if portable_flag != Some(false) {
        if let Some(root) = install_root.as_deref() {
            let marker = root.join(PORTABLE_MARKER).is_file();
            // Portable mode is strictly opt-in: `.portable` next to the exe or
            // `RABBY_PORTABLE=1`. An installed build without either stays on
            // the per-user (Roaming AppData) data directory even when the
            // install root is writable. `RABBY_PORTABLE=0` disables both.
            let explicit = portable_flag == Some(true) || marker;
            if explicit && probe_writable(root) {
                return DataLayout {
                    root: root.join("data"),
                    kind: DataRootKind::Portable,
                    install_root: Some(root.to_path_buf()),
                };
            }
        }
    }

    DataLayout {
        root: user_data_root_from(env),
        kind: DataRootKind::User,
        install_root,
    }
}

/// Resolve the data layout for the current process.
pub fn data_layout() -> DataLayout {
    let exe = env::current_exe().ok();
    resolve_with_env(exe.as_deref(), &EnvSnapshot::from_process())
}

pub fn data_root() -> PathBuf {
    data_layout().root
}

pub fn profiles_dir() -> PathBuf {
    data_layout().profiles_dir()
}

pub fn logs_dir() -> PathBuf {
    data_layout().logs_dir()
}

pub fn state_dir() -> PathBuf {
    data_layout().state_dir()
}

/// Per-user runtime directory (`<data-root>/runtime`): daemon lock +
/// discovery file. Isolated alongside the data root (e.g. `RABBY_DATA_DIR`).
pub fn runtime_dir() -> PathBuf {
    data_layout().runtime_dir()
}

pub fn plugins_dir() -> PathBuf {
    data_layout().plugins_dir()
}

/// User Profile directory, kept as an `Option` for existing callers.
pub fn user_profiles_dir() -> Option<PathBuf> {
    Some(profiles_dir())
}

/// User plugin directory.
pub fn user_plugin_dir() -> Option<PathBuf> {
    Some(plugins_dir())
}

/// Private data directory for a plugin: `<data-root>/plugins/<plugin_id>`
/// (builtin GUI/Core plugin state such as command-bar quick commands).
/// Returns `None` when `plugin_id` is not a safe plugin id.
pub fn plugin_data_dir(plugin_id: &str) -> Option<PathBuf> {
    data_layout().plugin_data_dir(plugin_id)
}

/// Same as [`plugin_data_dir`] but resolves against an explicit layout.
pub fn plugin_data_dir_in_layout(layout: &DataLayout, plugin_id: &str) -> Option<PathBuf> {
    layout.plugin_data_dir(plugin_id)
}

/// Create (if needed) and return the private data directory for a plugin.
pub fn ensure_plugin_data_dir(plugin_id: &str) -> io::Result<Option<PathBuf>> {
    let Some(dir) = plugin_data_dir(plugin_id) else {
        return Ok(None);
    };
    fs::create_dir_all(&dir)?;
    Ok(Some(dir))
}

/// Install/system plugin directory (`<install-root>/plugins`), if resolvable.
pub fn install_plugin_dir() -> Option<PathBuf> {
    env::current_exe()
        .ok()
        .and_then(|exe| install_root_from(&exe))
        .map(|root| root.join(PLUGINS_SUBDIR))
}

/// Create the standard data subdirectories (`profiles`, `logs`, `state`,
/// `runtime`, `plugins`) under the active data root.
pub fn ensure_data_dirs() -> io::Result<DataLayout> {
    let layout = data_layout();
    for dir in [
        layout.profiles_dir(),
        layout.logs_dir(),
        layout.state_dir(),
        layout.runtime_dir(),
        layout.plugins_dir(),
    ] {
        fs::create_dir_all(&dir)?;
    }
    Ok(layout)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(parts: &[(&str, &str)]) -> EnvSnapshot {
        let mut out = EnvSnapshot::default();
        for (key, value) in parts {
            match *key {
                "data_dir" => out.data_dir = Some(OsString::from(value)),
                "portable" => out.portable = Some(OsString::from(value)),
                "home" => out.home = Some(OsString::from(value)),
                "userprofile" => out.userprofile = Some(OsString::from(value)),
                "appdata" => out.appdata = Some(OsString::from(value)),
                "localappdata" => out.localappdata = Some(OsString::from(value)),
                "xdg_data_home" => out.xdg_data_home = Some(OsString::from(value)),
                _ => panic!("unknown test env key {key}"),
            }
        }
        out
    }

    fn temp_root(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "dt-paths-test-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn install_root_handles_install_and_bin_layouts() {
        assert_eq!(
            install_root_from(Path::new("/opt/Rabby/rabby-gui.exe")),
            Some(PathBuf::from("/opt/Rabby"))
        );
        assert_eq!(
            install_root_from(Path::new("/opt/Rabby/bin/rabby.exe")),
            Some(PathBuf::from("/opt/Rabby"))
        );
        assert_eq!(
            install_root_from(Path::new("/opt/Rabby/rabby-daemon")),
            Some(PathBuf::from("/opt/Rabby"))
        );
    }

    #[test]
    fn dev_binary_detection_covers_target_and_deps() {
        let root = temp_root("dev");
        fs::write(root.join("Cargo.toml"), "[workspace]\n").unwrap();
        let target = root.join("target");
        fs::create_dir_all(target.join("debug").join("deps")).unwrap();
        assert!(is_dev_binary(&target.join("debug").join("rabby-daemon.exe")));
        assert!(is_dev_binary(
            &target.join("debug").join("deps").join("rabby_paths-test.exe")
        ));
        // An external target dir (CARGO_TARGET_DIR) is detected via CACHEDIR.TAG.
        let external = root.join("custom-target");
        fs::create_dir_all(external.join("debug").join("deps")).unwrap();
        fs::write(external.join("CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55").unwrap();
        assert!(is_dev_binary(
            &external.join("debug").join("deps").join("rabby_paths-test.exe")
        ));
        // A packaged install layout is not a dev binary.
        let install = root.join("Rabby");
        fs::create_dir_all(install.join("bin")).unwrap();
        assert!(!is_dev_binary(&install.join("rabby-gui.exe")));
        assert!(!is_dev_binary(&install.join("bin").join("rabby.exe")));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn explicit_data_dir_wins_and_expands_tilde() {
        let env = snap(&[
            ("data_dir", "~/custom-data"),
            ("home", "/home/demo"),
            ("portable", "1"),
        ]);
        let layout = resolve_with_env(Some(Path::new("/opt/Rabby/rabby-gui.exe")), &env);
        assert_eq!(layout.kind, DataRootKind::Explicit);
        assert_eq!(layout.root, PathBuf::from("/home/demo/custom-data"));
        assert_eq!(layout.profiles_dir(), PathBuf::from("/home/demo/custom-data/profiles"));
        assert_eq!(layout.logs_dir(), PathBuf::from("/home/demo/custom-data/logs"));
        assert_eq!(layout.state_dir(), PathBuf::from("/home/demo/custom-data/state"));
        assert_eq!(layout.runtime_dir(), PathBuf::from("/home/demo/custom-data/runtime"));
        assert_eq!(layout.plugins_dir(), PathBuf::from("/home/demo/custom-data/plugins"));
    }

    #[test]
    fn installed_build_without_marker_uses_roaming_user_data() {
        let root = temp_root("installed-roaming");
        let install = root.join("Rabby");
        fs::create_dir_all(install.join("bin")).unwrap();
        let home = root.join("home");
        let env = snap(&[
            ("home", home.to_str().unwrap()),
            ("userprofile", home.to_str().unwrap()),
        ]);
        let layout = resolve_with_env(Some(&install.join("rabby-gui.exe")), &env);
        assert_eq!(layout.kind, DataRootKind::User);
        assert_eq!(layout.root, user_data_root_from(&env));
        assert_eq!(layout.root, home.join("AppData").join("Roaming").join("rabby"));
        // Even though the install root is writable, nothing is auto-portable.
        assert_ne!(layout.root, install.join("data"));
        // CLI inside bin/ resolves the same install root and user data root.
        let cli_layout = resolve_with_env(Some(&install.join("bin").join("rabby.exe")), &env);
        assert_eq!(cli_layout.kind, DataRootKind::User);
        assert_eq!(cli_layout.root, layout.root);
        assert_eq!(cli_layout.install_root, Some(install));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn portable_marker_on_installed_build_selects_install_root_data() {
        let root = temp_root("portable-marker-installed");
        let install = root.join("Rabby");
        fs::create_dir_all(install.join("bin")).unwrap();
        fs::write(install.join(PORTABLE_MARKER), "portable\n").unwrap();
        let home = root.join("home");
        let env = snap(&[
            ("home", home.to_str().unwrap()),
            ("userprofile", home.to_str().unwrap()),
        ]);
        let layout = resolve_with_env(Some(&install.join("rabby-gui.exe")), &env);
        assert_eq!(layout.kind, DataRootKind::Portable);
        assert_eq!(layout.root, install.join("data"));
        let cli_layout = resolve_with_env(Some(&install.join("bin").join("rabby.exe")), &env);
        assert_eq!(cli_layout.kind, DataRootKind::Portable);
        assert_eq!(cli_layout.root, install.join("data"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn portable_env_one_selects_install_root_data() {
        let root = temp_root("portable-env-on");
        let install = root.join("Rabby");
        fs::create_dir_all(&install).unwrap();
        let home = root.join("home");
        let env = snap(&[
            ("portable", "1"),
            ("home", home.to_str().unwrap()),
            ("userprofile", home.to_str().unwrap()),
        ]);
        let layout = resolve_with_env(Some(&install.join("rabby-gui.exe")), &env);
        assert_eq!(layout.kind, DataRootKind::Portable);
        assert_eq!(layout.root, install.join("data"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn portable_request_falls_back_when_install_root_is_missing() {
        let root = temp_root("portable-missing");
        let install = root.join("Missing");
        let home = root.join("home");
        let env = snap(&[
            ("portable", "1"),
            ("home", home.to_str().unwrap()),
            ("userprofile", home.to_str().unwrap()),
        ]);
        let layout = resolve_with_env(Some(&install.join("rabby-gui.exe")), &env);
        assert_eq!(layout.kind, DataRootKind::User);
        assert_eq!(layout.root, user_data_root_from(&env));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn portable_env_zero_forces_user_data_dir_even_with_marker() {
        let root = temp_root("portable-off");
        let install = root.join("Rabby");
        fs::create_dir_all(&install).unwrap();
        fs::write(install.join(PORTABLE_MARKER), "portable\n").unwrap();
        let home = root.join("home");
        let env = snap(&[
            ("portable", "0"),
            ("home", home.to_str().unwrap()),
            ("userprofile", home.to_str().unwrap()),
        ]);
        let layout = resolve_with_env(Some(&install.join("rabby-gui.exe")), &env);
        assert_eq!(layout.kind, DataRootKind::User);
        assert_eq!(layout.root, user_data_root_from(&env));
        assert!(layout.root.starts_with(&home));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn explicit_portable_marker_selects_portable_mode_even_for_dev_binaries() {
        let root = temp_root("portable-marker");
        let target = root.join("target");
        let debug = target.join("debug");
        fs::create_dir_all(&debug).unwrap();
        fs::write(target.join("CACHEDIR.TAG"), "sig").unwrap();
        let env = snap(&[
            ("home", root.join("home").to_str().unwrap()),
            ("userprofile", root.join("home").to_str().unwrap()),
        ]);
        let exe = debug.join("rabby-daemon.exe");
        // No marker: dev binary uses the per-user directory.
        let auto = resolve_with_env(Some(&exe), &env);
        assert_eq!(auto.kind, DataRootKind::User);
        // Explicit `.portable` marker next to the exe requests portable mode.
        fs::write(debug.join(PORTABLE_MARKER), "portable\n").unwrap();
        let explicit = resolve_with_env(Some(&exe), &env);
        assert_eq!(explicit.kind, DataRootKind::Portable);
        assert_eq!(explicit.root, debug.join("data"));
        // RABBY_PORTABLE=0 still wins over the marker.
        let env_off = snap(&[
            ("home", root.join("home").to_str().unwrap()),
            ("userprofile", root.join("home").to_str().unwrap()),
            ("portable", "0"),
        ]);
        let forced_user = resolve_with_env(Some(&exe), &env_off);
        assert_eq!(forced_user.kind, DataRootKind::User);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn dev_binaries_never_use_the_build_tree_or_install_data_dir() {
        let root = temp_root("dev-layout");
        let target = root.join("target");
        fs::create_dir_all(target.join("debug").join("deps")).unwrap();
        fs::write(target.join("CACHEDIR.TAG"), "sig").unwrap();
        let env = snap(&[
            ("home", root.join("home").to_str().unwrap()),
            ("userprofile", root.join("home").to_str().unwrap()),
            ("appdata", "C:\\Users\\someone\\AppData\\Roaming"),
        ]);
        let exe = target.join("debug").join("rabby-daemon.exe");
        let layout = resolve_with_env(Some(&exe), &env);
        assert_eq!(layout.kind, DataRootKind::User);
        assert!(!layout.root.starts_with(&target));
        assert!(!layout.root.to_string_lossy().contains("C:\\Users\\someone"));
        assert!(layout.root.starts_with(root.join("home")));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn windows_native_roaming_appdata_is_used_when_under_user_profile() {
        if !cfg!(windows) {
            return;
        }
        let env = snap(&[
            ("home", "C:\\Users\\demo"),
            ("userprofile", "C:\\Users\\demo"),
            ("appdata", "C:\\Users\\demo\\AppData\\Roaming"),
            ("localappdata", "C:\\Users\\demo\\AppData\\Local"),
        ]);
        let root = user_data_root_from(&env);
        assert_eq!(
            root,
            PathBuf::from("C:\\Users\\demo\\AppData\\Roaming").join("rabby")
        );
    }

    #[test]
    fn windows_isolated_home_uses_home_roaming_appdata() {
        if !cfg!(windows) {
            return;
        }
        let env = snap(&[
            ("home", "D:\\isolated\\home"),
            ("userprofile", "D:\\isolated\\home"),
            ("appdata", "C:\\Users\\someone\\AppData\\Roaming"),
            ("localappdata", "C:\\Users\\someone\\AppData\\Local"),
        ]);
        let root = user_data_root_from(&env);
        assert_eq!(
            root,
            PathBuf::from("D:\\isolated\\home")
                .join("AppData")
                .join("Roaming")
                .join(rabby_brand::DATA_DIR_NAME)
        );
    }

    #[test]
    fn unix_home_and_xdg_data_home_resolution() {
        if cfg!(windows) {
            return;
        }
        let env = snap(&[("home", "/home/demo")]);
        let root = user_data_root_from(&env);
        if cfg!(target_os = "macos") {
            assert_eq!(root, PathBuf::from("/home/demo/Library/Application Support/rabby"));
        } else {
            assert_eq!(root, PathBuf::from("/home/demo/.local/share/rabby"));
        }
        let env_xdg = snap(&[("home", "/home/demo"), ("xdg_data_home", "/data/xdg")]);
        if !cfg!(target_os = "macos") {
            assert_eq!(user_data_root_from(&env_xdg), PathBuf::from("/data/xdg").join("rabby"));
        }
    }

    #[test]
    fn ensure_data_dirs_creates_layout_under_explicit_root() {
        let root = temp_root("ensure");
        let install = root.join("install");
        fs::create_dir_all(&install).unwrap();
        let env_snapshot = snap(&[("data_dir", root.join("data").to_str().unwrap())]);
        let layout = resolve_with_env(Some(&install.join("rabby-gui.exe")), &env_snapshot);
        for dir in [
            layout.profiles_dir(),
            layout.logs_dir(),
            layout.state_dir(),
            layout.runtime_dir(),
            layout.plugins_dir(),
        ] {
            fs::create_dir_all(&dir).unwrap();
            assert!(dir.is_dir());
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn plugin_data_dir_uses_plugins_subdir_and_rejects_unsafe_ids() {
        let layout = DataLayout {
            root: PathBuf::from("/data/rabby"),
            kind: DataRootKind::Explicit,
            install_root: None,
        };
        assert_eq!(
            layout.plugin_data_dir("com.example.command-bar"),
            Some(PathBuf::from("/data/rabby").join("plugins").join("com.example.command-bar"))
        );
        for bad in ["", "../escape", "Bad ID", "com/example", "..", "a\0b", "-leading"] {
            assert_eq!(layout.plugin_data_dir(bad), None, "id {bad:?} must be rejected");
        }
        assert!(is_valid_plugin_data_id("com.example.logging"));
        assert!(!is_valid_plugin_data_id("UPPER"));
    }
}
