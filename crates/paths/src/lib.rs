//! Centralized Dotterm runtime data layout (docs/10 §4).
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
//!   plugins/    # installed plugins (each child dir has plugin.yaml)
//! ```
//!
//! Resolution order for `<data-root>`:
//!
//! 1. `DOTTERM_DATA_DIR` (explicit override; `~` is expanded).
//! 2. Portable layout `<install-root>/data` when the binary is an installed
//!    build (not a Cargo/`target` debug/release binary) and the install root is
//!    writable (or `DOTTERM_PORTABLE=1` / a `.portable` marker next to the exe
//!    requests it). Read-only install locations (e.g. Program Files) fall back
//!    to the per-user data directory. `DOTTERM_PORTABLE=0` forces the user
//!    directory even when the install root is writable.
//! 3. Per-user data directory:
//!    - Windows: `%LOCALAPPDATA%\dotterm` (or `<home>\AppData\Local\dotterm`
//!      when LOCALAPPDATA is not under the active USERPROFILE/HOME, which also
//!      keeps isolated test HOME directories isolated);
//!    - macOS: `~/Library/Application Support/dotterm`;
//!    - Linux/BSD: `$XDG_DATA_HOME/dotterm` or `~/.local/share/dotterm`.
//!
//! `install-root` is the directory containing the GUI/Core executable, or the
//! parent of `bin/` when the executable lives in `<install-root>/bin` (CLI).
//!
//! Legacy user data under `~/.config/dotterm/{profiles,plugins}` is copied
//! (never moved or overwritten) into the new data root on first run by
//! [`migrate_legacy_data`].

use std::{
    env,
    ffi::OsString,
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

/// Environment variable overriding the entire data root.
pub const DATA_DIR_ENV: &str = "DOTTERM_DATA_DIR";
/// Environment variable forcing (`1`) or disabling (`0`) portable mode.
pub const PORTABLE_ENV: &str = "DOTTERM_PORTABLE";
/// Optional marker file in the install root that requests portable mode.
pub const PORTABLE_MARKER: &str = ".portable";

pub const PROFILES_SUBDIR: &str = "profiles";
pub const LOGS_SUBDIR: &str = "logs";
pub const STATE_SUBDIR: &str = "state";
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

/// Relative legacy config directory under the user home (`~/.config/dotterm`).
pub const LEGACY_CONFIG_RELATIVE: &str = ".config/dotterm";
/// Marker written into the data root once legacy migration has been attempted.
pub const LEGACY_MIGRATION_MARKER: &str = ".legacy-migration-v1";

/// Where the active data root came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataRootKind {
    /// `DOTTERM_DATA_DIR` was set.
    Explicit,
    /// `<install-root>/data` (writable install root or explicit portable flag).
    Portable,
    /// Per-user data directory (dev binaries, read-only installs, or `DOTTERM_PORTABLE=0`).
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
            localappdata: non_empty(env::var_os("LOCALAPPDATA")),
            xdg_data_home: non_empty(env::var_os("XDG_DATA_HOME")),
        }
    }
}

/// `HOME` first, then `USERPROFILE` (matches legacy path resolution).
pub fn home_dir() -> Option<PathBuf> {
    home_dir_from(&EnvSnapshot::from_process())
}

fn home_dir_from(env: &EnvSnapshot) -> Option<PathBuf> {
    non_empty(env.home.clone())
        .or_else(|| non_empty(env.userprofile.clone()))
        .map(PathBuf::from)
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
/// - `<install-root>/bin/dotterm(.exe)` -> `<install-root>`
/// - `<install-root>/dotterm-gui(.exe)` / `dotterm-core(.exe)` -> `<install-root>`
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
/// must never write runtime data into the build tree or shared target dir.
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
            if lower.starts_with(".cargo-target") {
                return true;
            }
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

/// Per-user data directory (`<user-data>/dotterm`).
pub fn user_data_root_from(env: &EnvSnapshot) -> PathBuf {
    #[cfg(windows)]
    {
        let home = platform_home(env);
        let local = env.localappdata.clone().map(PathBuf::from);
        let base = match (&local, &home) {
            // Standard Windows: LOCALAPPDATA lives under the active profile.
            (Some(local), Some(home)) if path_within(local, home) => local.clone(),
            // Isolated test/portable HOME override: keep data inside it instead
            // of leaking into the real user's LOCALAPPDATA.
            (Some(_), Some(home)) => home.join("AppData").join("Local"),
            (Some(local), None) => local.clone(),
            (None, Some(home)) => home.join("AppData").join("Local"),
            (None, None) => env::temp_dir(),
        };
        base.join("dotterm")
    }
    #[cfg(target_os = "macos")]
    {
        platform_home(env)
            .unwrap_or_else(env::temp_dir)
            .join("Library")
            .join("Application Support")
            .join("dotterm")
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let base = env
            .xdg_data_home
            .clone()
            .map(PathBuf::from)
            .or_else(|| platform_home(env).map(|h| h.join(".local").join("share")))
            .unwrap_or_else(env::temp_dir);
        base.join("dotterm")
    }
    #[cfg(not(any(windows, unix, target_os = "macos")))]
    {
        let _ = env;
        env::temp_dir().join("dotterm")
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
        ".dotterm-write-probe-{}-{nanos}",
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
    let dev = exe.map(is_dev_binary).unwrap_or(true);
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
            let explicit = portable_flag == Some(true) || marker;
            // Auto-portable for writable install roots; an explicit request
            // (`DOTTERM_PORTABLE=1` or `.portable` next to the exe) also
            // selects portable mode for a writable dev/target directory.
            // Read-only locations always fall back to the per-user directory.
            if (explicit || !dev) && probe_writable(root) {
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

/// Legacy `~/.config/dotterm` directory (pre data-layout, migration source).
pub fn legacy_config_dir() -> Option<PathBuf> {
    home_dir().map(|home| home.join(LEGACY_CONFIG_RELATIVE))
}

/// Create the standard data subdirectories (`profiles`, `logs`, `state`,
/// `plugins`) under the active data root.
pub fn ensure_data_dirs() -> io::Result<DataLayout> {
    let layout = data_layout();
    for dir in [
        layout.profiles_dir(),
        layout.logs_dir(),
        layout.state_dir(),
        layout.plugins_dir(),
    ] {
        fs::create_dir_all(&dir)?;
    }
    Ok(layout)
}

/// Result of attempting legacy user-data migration.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrationReport {
    /// True when migration had already run or could not be attempted.
    pub skipped: bool,
    /// Whether a legacy `~/.config/dotterm` directory existed.
    pub legacy_found: bool,
    pub profiles_copied: usize,
    pub plugins_copied: usize,
    /// Non-fatal errors (paths are safe to log; file contents never are).
    pub errors: Vec<String>,
}

/// Copy legacy user data from `legacy_root/{profiles,plugins}` into the data
/// root without overwriting existing files. Never moves or deletes anything.
pub fn migrate_legacy_data_into(
    legacy_root: &Path,
    layout: &DataLayout,
    write_marker: bool,
) -> MigrationReport {
    let mut report = MigrationReport::default();
    let marker = layout.root.join(LEGACY_MIGRATION_MARKER);
    if marker.is_file() {
        report.skipped = true;
        return report;
    }
    if path_within(&layout.root, legacy_root) || path_within(legacy_root, &layout.root) {
        // Legacy and target overlap (e.g. DOTTERM_DATA_DIR points at the legacy dir).
        report.skipped = true;
        return report;
    }
    if !legacy_root.is_dir() {
        if write_marker {
            let _ = fs::create_dir_all(&layout.root).and_then(|_| {
                fs::write(&marker, b"1\n").map_err(io::Error::from)
            });
        }
        return report;
    }
    report.legacy_found = true;
    if let Err(e) = fs::create_dir_all(&layout.root) {
        report.errors.push(format!(
            "cannot create data root '{}': {e}",
            layout.root.display()
        ));
        return report;
    }

    report.profiles_copied = copy_tree_missing(
        &legacy_root.join(PROFILES_SUBDIR),
        &layout.profiles_dir(),
        &mut report.errors,
    );
    report.plugins_copied = copy_tree_missing(
        &legacy_root.join(PLUGINS_SUBDIR),
        &layout.plugins_dir(),
        &mut report.errors,
    );

    if write_marker && report.errors.is_empty() {
        if let Err(e) = fs::write(&marker, b"1\n") {
            report
                .errors
                .push(format!("cannot write migration marker '{}': {e}", marker.display()));
        }
    }
    report
}

/// Migrate legacy user data for the current process layout.
pub fn migrate_legacy_data() -> MigrationReport {
    let layout = data_layout();
    match legacy_config_dir() {
        Some(legacy) => migrate_legacy_data_into(&legacy, &layout, true),
        None => MigrationReport {
            skipped: true,
            ..Default::default()
        },
    }
}

fn copy_tree_missing(src: &Path, dst: &Path, errors: &mut Vec<String>) -> usize {
    if !src.is_dir() {
        return 0;
    }
    let mut copied = 0usize;
    let mut stack = vec![(src.to_path_buf(), dst.to_path_buf())];
    while let Some((from_dir, to_dir)) = stack.pop() {
        if let Err(e) = fs::create_dir_all(&to_dir) {
            errors.push(format!("cannot create '{}': {e}", to_dir.display()));
            continue;
        }
        let entries = match fs::read_dir(&from_dir) {
            Ok(entries) => entries,
            Err(e) => {
                errors.push(format!("cannot read '{}': {e}", from_dir.display()));
                continue;
            }
        };
        let mut children: Vec<_> = entries.filter_map(Result::ok).collect();
        children.sort_by_key(|entry| entry.file_name());
        for entry in children {
            let name = entry.file_name();
            let name_lossy = name.to_string_lossy();
            // Skip hidden temp files (ProfileStore ignores them too) and VCS dirs.
            if name_lossy.starts_with('.') || name_lossy.ends_with(".tmp") || name_lossy.ends_with(".bak") {
                continue;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let from = entry.path();
            let to = to_dir.join(&name);
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                stack.push((from, to));
            } else if file_type.is_file() {
                if to.exists() {
                    continue;
                }
                match copy_new_file(&from, &to) {
                    Ok(true) => copied += 1,
                    Ok(false) => {}
                    Err(e) => errors.push(format!(
                        "cannot copy '{}' to '{}': {e}",
                        from.display(),
                        to.display()
                    )),
                }
            }
        }
    }
    copied
}

fn copy_new_file(from: &Path, to: &Path) -> io::Result<bool> {
    let bytes = fs::read(from)?;
    match fs::OpenOptions::new().write(true).create_new(true).open(to) {
        Ok(mut file) => {
            file.write_all(&bytes)?;
            file.sync_all()?;
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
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
            install_root_from(Path::new("/opt/Dotterm/dotterm-gui.exe")),
            Some(PathBuf::from("/opt/Dotterm"))
        );
        assert_eq!(
            install_root_from(Path::new("/opt/Dotterm/bin/dotterm.exe")),
            Some(PathBuf::from("/opt/Dotterm"))
        );
        assert_eq!(
            install_root_from(Path::new("/opt/Dotterm/dotterm-core")),
            Some(PathBuf::from("/opt/Dotterm"))
        );
    }

    #[test]
    fn dev_binary_detection_covers_shared_target_and_deps() {
        let root = temp_root("dev");
        let target = root.join(".cargo-target");
        fs::create_dir_all(target.join("debug").join("deps")).unwrap();
        fs::write(target.join("CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55").unwrap();
        assert!(is_dev_binary(&target.join("debug").join("dotterm-core.exe")));
        assert!(is_dev_binary(
            &target.join("debug").join("deps").join("dotterm_paths-test.exe")
        ));
        // A packaged install layout is not a dev binary.
        let install = root.join("Dotterm");
        fs::create_dir_all(install.join("bin")).unwrap();
        assert!(!is_dev_binary(&install.join("dotterm-gui.exe")));
        assert!(!is_dev_binary(&install.join("bin").join("dotterm.exe")));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn explicit_data_dir_wins_and_expands_tilde() {
        let env = snap(&[
            ("data_dir", "~/custom-data"),
            ("home", "/home/demo"),
            ("portable", "1"),
        ]);
        let layout = resolve_with_env(Some(Path::new("/opt/Dotterm/dotterm-gui.exe")), &env);
        assert_eq!(layout.kind, DataRootKind::Explicit);
        assert_eq!(layout.root, PathBuf::from("/home/demo/custom-data"));
        assert_eq!(layout.profiles_dir(), PathBuf::from("/home/demo/custom-data/profiles"));
        assert_eq!(layout.logs_dir(), PathBuf::from("/home/demo/custom-data/logs"));
        assert_eq!(layout.state_dir(), PathBuf::from("/home/demo/custom-data/state"));
        assert_eq!(layout.plugins_dir(), PathBuf::from("/home/demo/custom-data/plugins"));
    }

    #[test]
    fn portable_layout_is_default_for_writable_install_root() {
        let root = temp_root("portable");
        let install = root.join("Dotterm");
        fs::create_dir_all(install.join("bin")).unwrap();
        let env = snap(&[("home", root.join("home").to_str().unwrap())]);
        let layout = resolve_with_env(Some(&install.join("dotterm-gui.exe")), &env);
        assert_eq!(layout.kind, DataRootKind::Portable);
        assert_eq!(layout.root, install.join("data"));
        // CLI inside bin/ resolves the same install root and data root.
        let cli_layout = resolve_with_env(Some(&install.join("bin").join("dotterm.exe")), &env);
        assert_eq!(cli_layout.kind, DataRootKind::Portable);
        assert_eq!(cli_layout.root, install.join("data"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn portable_env_zero_forces_user_data_dir() {
        let root = temp_root("portable-off");
        let install = root.join("Dotterm");
        fs::create_dir_all(&install).unwrap();
        let env = snap(&[
            ("portable", "0"),
            ("home", root.join("home").to_str().unwrap()),
        ]);
        let layout = resolve_with_env(Some(&install.join("dotterm-gui.exe")), &env);
        assert_eq!(layout.kind, DataRootKind::User);
        assert!(layout.root.starts_with(root.join("home")));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn explicit_portable_marker_selects_portable_mode_even_for_dev_binaries() {
        let root = temp_root("portable-marker");
        let target = root.join(".cargo-target");
        let debug = target.join("debug");
        fs::create_dir_all(&debug).unwrap();
        fs::write(target.join("CACHEDIR.TAG"), "sig").unwrap();
        let env = snap(&[
            ("home", root.join("home").to_str().unwrap()),
            ("userprofile", root.join("home").to_str().unwrap()),
        ]);
        let exe = debug.join("dotterm-core.exe");
        // No marker: dev binary uses the per-user directory.
        let auto = resolve_with_env(Some(&exe), &env);
        assert_eq!(auto.kind, DataRootKind::User);
        // Explicit `.portable` marker next to the exe requests portable mode.
        fs::write(debug.join(PORTABLE_MARKER), "portable\n").unwrap();
        let explicit = resolve_with_env(Some(&exe), &env);
        assert_eq!(explicit.kind, DataRootKind::Portable);
        assert_eq!(explicit.root, debug.join("data"));
        // DOTTERM_PORTABLE=0 still wins over the marker.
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
        let target = root.join(".cargo-target");
        fs::create_dir_all(target.join("debug").join("deps")).unwrap();
        fs::write(target.join("CACHEDIR.TAG"), "sig").unwrap();
        let env = snap(&[
            ("home", root.join("home").to_str().unwrap()),
            ("userprofile", root.join("home").to_str().unwrap()),
            ("localappdata", "C:\\Users\\someone\\AppData\\Local"),
        ]);
        let exe = target.join("debug").join("dotterm-core.exe");
        let layout = resolve_with_env(Some(&exe), &env);
        assert_eq!(layout.kind, DataRootKind::User);
        assert!(!layout.root.starts_with(&target));
        assert!(!layout.root.to_string_lossy().contains("C:\\Users\\someone"));
        assert!(layout.root.starts_with(root.join("home")));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn windows_native_localappdata_is_used_when_under_user_profile() {
        if !cfg!(windows) {
            return;
        }
        let env = snap(&[
            ("home", "C:\\Users\\demo"),
            ("userprofile", "C:\\Users\\demo"),
            ("localappdata", "C:\\Users\\demo\\AppData\\Local"),
        ]);
        let root = user_data_root_from(&env);
        assert_eq!(root, PathBuf::from("C:\\Users\\demo\\AppData\\Local").join("dotterm"));
    }

    #[test]
    fn unix_home_and_xdg_data_home_resolution() {
        if cfg!(windows) {
            return;
        }
        let env = snap(&[("home", "/home/demo")]);
        let root = user_data_root_from(&env);
        if cfg!(target_os = "macos") {
            assert_eq!(root, PathBuf::from("/home/demo/Library/Application Support/dotterm"));
        } else {
            assert_eq!(root, PathBuf::from("/home/demo/.local/share/dotterm"));
        }
        let env_xdg = snap(&[("home", "/home/demo"), ("xdg_data_home", "/data/xdg")]);
        if !cfg!(target_os = "macos") {
            assert_eq!(user_data_root_from(&env_xdg), PathBuf::from("/data/xdg").join("dotterm"));
        }
    }

    #[test]
    fn ensure_data_dirs_creates_layout_under_explicit_root() {
        let root = temp_root("ensure");
        let install = root.join("install");
        fs::create_dir_all(&install).unwrap();
        let env_snapshot = snap(&[("data_dir", root.join("data").to_str().unwrap())]);
        let layout = resolve_with_env(Some(&install.join("dotterm-gui.exe")), &env_snapshot);
        for dir in [
            layout.profiles_dir(),
            layout.logs_dir(),
            layout.state_dir(),
            layout.plugins_dir(),
        ] {
            fs::create_dir_all(&dir).unwrap();
            assert!(dir.is_dir());
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn legacy_migration_copies_missing_files_without_overwriting_or_deleting() {
        let root = temp_root("migrate");
        let legacy = root.join("legacy");
        fs::create_dir_all(legacy.join("profiles").join("icons")).unwrap();
        fs::create_dir_all(legacy.join("plugins").join("hello")).unwrap();
        fs::write(legacy.join("profiles").join("dev.yaml"), "id: dev\n").unwrap();
        fs::write(legacy.join("profiles").join("global.yaml"), "old: true\n").unwrap();
        fs::write(legacy.join("profiles").join(".hidden.yaml"), "hidden: true\n").unwrap();
        fs::write(legacy.join("profiles").join("icons").join("x.svg"), "<svg/>").unwrap();
        fs::write(legacy.join("plugins").join("hello").join("plugin.yaml"), "id: hello\n").unwrap();

        let layout = DataLayout {
            root: root.join("data"),
            kind: DataRootKind::Explicit,
            install_root: None,
        };
        // Pre-existing target file must not be overwritten.
        fs::create_dir_all(layout.profiles_dir()).unwrap();
        fs::write(layout.profiles_dir().join("global.yaml"), "new: true\n").unwrap();

        let report = migrate_legacy_data_into(&legacy, &layout, true);
        assert!(report.legacy_found);
        assert!(!report.skipped);
        assert_eq!(report.profiles_copied, 2, "dev.yaml + icons/x.svg");
        assert_eq!(report.plugins_copied, 1);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(
            fs::read_to_string(layout.profiles_dir().join("global.yaml")).unwrap(),
            "new: true\n"
        );
        assert_eq!(
            fs::read_to_string(layout.profiles_dir().join("dev.yaml")).unwrap(),
            "id: dev\n"
        );
        assert!(layout.profiles_dir().join("icons").join("x.svg").is_file());
        assert!(layout.plugins_dir().join("hello").join("plugin.yaml").is_file());
        assert!(!layout.profiles_dir().join(".hidden.yaml").exists());
        // Source data is left intact.
        assert!(legacy.join("profiles").join("dev.yaml").is_file());
        assert!(layout.root.join(LEGACY_MIGRATION_MARKER).is_file());

        // Second run is a no-op.
        let second = migrate_legacy_data_into(&legacy, &layout, true);
        assert!(second.skipped);
        assert_eq!(second.profiles_copied, 0);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn plugin_data_dir_uses_plugins_subdir_and_rejects_unsafe_ids() {
        let layout = DataLayout {
            root: PathBuf::from("/data/dotterm"),
            kind: DataRootKind::Explicit,
            install_root: None,
        };
        assert_eq!(
            layout.plugin_data_dir("com.dotterm.builtin.command-bar"),
            Some(PathBuf::from("/data/dotterm").join("plugins").join("com.dotterm.builtin.command-bar"))
        );
        for bad in ["", "../escape", "Bad ID", "com/example", "..", "a\0b", "-leading"] {
            assert_eq!(layout.plugin_data_dir(bad), None, "id {bad:?} must be rejected");
        }
        assert!(is_valid_plugin_data_id("com.dotterm.builtin.logging"));
        assert!(!is_valid_plugin_data_id("UPPER"));
    }

    #[test]
    fn legacy_migration_skips_when_no_legacy_dir_and_writes_marker() {
        let root = temp_root("migrate-none");
        let legacy = root.join("missing-legacy");
        let layout = DataLayout {
            root: root.join("data"),
            kind: DataRootKind::Explicit,
            install_root: None,
        };
        let report = migrate_legacy_data_into(&legacy, &layout, true);
        assert!(!report.skipped);
        assert!(!report.legacy_found);
        assert_eq!(report.profiles_copied, 0);
        assert!(layout.root.join(LEGACY_MIGRATION_MARKER).is_file());
        let _ = fs::remove_dir_all(root);
    }
}
