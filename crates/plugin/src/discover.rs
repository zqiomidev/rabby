//! Plugin directory discovery and asset/binary validation (docs/10 §6.1, §6.4).
//!
//! Discovery order: explicit `--plugin-dir` / caller directories, then
//! `DOTTERM_PLUGIN_DIRS`, then the per-user directory
//! (`<data-root>/plugins`, docs/09 §4), then the install/system directory
//! (`<install-root>/plugins`). A directory may be a plugin root itself
//! (contains `plugin.yaml`) or contain immediate child plugin directories.
//!
//! Safety limits: at most 64 plugins, manifest ≤ 256 KiB; executable and asset
//! paths must stay inside the canonical plugin directory (no absolute paths,
//! drive prefixes, `..` or escaping symlinks); SVG icons pass the shared safe
//! SVG policy (≤ 64 KiB, no active content).

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use dotterm_protocol::PluginDiagnostic;

use crate::manifest::{
    is_safe_relative_path, parse_manifest, ManifestReport, PluginManifest, MAX_MANIFEST_BYTES,
    MAX_WASM_BYTES, MANIFEST_FILE,
};
use sha2::{Digest, Sha256};

pub const MAX_PLUGINS: usize = 64;
pub const MAX_PROFILE_ASSET_BYTES: u64 = 1024 * 1024;
pub const MAX_ICON_ASSET_BYTES: u64 = dotterm_profile::MAX_CUSTOM_ICON_BYTES;

#[derive(Debug, Clone)]
pub struct DiscoveryOptions {
    pub max_plugins: usize,
    /// Also verify the configured plugin directories exist / are directories
    /// (missing directories are skipped silently to keep defaults portable).
    pub check_binary: bool,
}

impl Default for DiscoveryOptions {
    fn default() -> Self {
        Self {
            max_plugins: MAX_PLUGINS,
            check_binary: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DiscoveredPlugin {
    pub dir: PathBuf,
    pub manifest_path: PathBuf,
    /// Stable plugin id (manifest id or directory name fallback for invalid
    /// manifests).
    pub id: String,
    pub name: String,
    pub version: String,
    pub report: ManifestReport,
}

impl DiscoveredPlugin {
    /// Combined diagnostics: manifest diagnostics + discovery asset/binary
    /// diagnostics already appended to `report.diagnostics`.
    pub fn diagnostics(&self) -> &[PluginDiagnostic] {
        &self.report.diagnostics
    }

    pub fn manifest(&self) -> Option<&PluginManifest> {
        self.report.manifest.as_ref()
    }

    pub fn is_valid(&self) -> bool {
        self.report.is_valid()
    }
}

/// Per-user plugin directory (`<data-root>/plugins`, docs/09 §4).
pub fn user_plugin_dir() -> Option<PathBuf> {
    dotterm_paths::user_plugin_dir()
}

/// System/install plugin directory (`<install-root>/plugins`).
pub fn system_plugin_dir() -> Option<PathBuf> {
    dotterm_paths::install_plugin_dir()
}

/// Resolve plugin directories in priority order (first match wins on duplicate
/// ids, matching Profile Registry semantics).
pub fn default_plugin_dirs(extra: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut push = |path: PathBuf| {
        if !path.as_os_str().is_empty() && !dirs.iter().any(|d| d == &path) {
            dirs.push(path);
        }
    };
    for dir in extra {
        push(dir.clone());
    }
    if let Some(env_dirs) = std::env::var_os("DOTTERM_PLUGIN_DIRS") {
        for dir in std::env::split_paths(&env_dirs) {
            push(dir);
        }
    }
    if let Some(user) = user_plugin_dir() {
        push(user);
    }
    if let Some(system) = system_plugin_dir() {
        if system.exists() {
            push(system);
        }
    }
    dirs
}

/// Discover every plugin under the configured directories.
pub fn discover_plugins(dirs: &[PathBuf], opts: &DiscoveryOptions) -> Vec<DiscoveredPlugin> {
    let mut roots: Vec<PathBuf> = Vec::new();
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        if dir.join(MANIFEST_FILE).is_file() {
            roots.push(dir.clone());
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut children: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir() && p.join(MANIFEST_FILE).is_file())
            .collect();
        children.sort();
        roots.extend(children);
    }
    let mut seen_roots: HashSet<PathBuf> = HashSet::new();
    roots.retain(|root| {
        let key = fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        seen_roots.insert(key)
    });

    let max_plugins = opts.max_plugins.max(1);
    if roots.len() > max_plugins {
        tracing::warn!(
            found = roots.len(),
            max = max_plugins,
            "plugin discovery limit reached; extra plugin directories ignored"
        );
        roots.truncate(max_plugins);
    }

    let mut seen_ids: Vec<(String, PathBuf)> = Vec::new();
    let mut plugins = Vec::new();
    for root in roots {
        let mut discovered = load_plugin_root(&root, opts);
        if let Some((_prev_id, prev_dir)) = seen_ids
            .iter()
            .find(|(id, _)| id == &discovered.id)
            .cloned()
        {
            discovered.report.diagnostics.push(error_diag(
                "plugin.manifest.duplicate_id",
                format!(
                    "duplicate plugin id '{}': already loaded from {} (this copy ignored)",
                    discovered.id,
                    prev_dir.display()
                ),
                "/id",
            ));
        } else {
            seen_ids.push((discovered.id.clone(), discovered.dir.clone()));
        }
        plugins.push(discovered);
    }
    plugins
}

/// Load and validate a single plugin directory (or a `plugin.yaml` path).
pub fn discover_root(root: &Path) -> DiscoveredPlugin {
    let root = if root.is_file() {
        root.parent().map(Path::to_path_buf).unwrap_or_else(|| root.to_path_buf())
    } else {
        root.to_path_buf()
    };
    load_plugin_root(&root, &DiscoveryOptions::default())
}

fn load_plugin_root(root: &Path, opts: &DiscoveryOptions) -> DiscoveredPlugin {
    let manifest_path = root.join(MANIFEST_FILE);
    let fallback_id = root
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("plugin")
        .to_string();
    let mut report = ManifestReport {
        manifest: None,
        diagnostics: Vec::new(),
        digest: String::new(),
    };
    let meta = match fs::metadata(&manifest_path) {
        Ok(m) => m,
        Err(e) => {
            report.diagnostics.push(error_diag(
                "plugin.discovery.manifest_missing",
                format!("cannot read {}: {e}", manifest_path.display()),
                "",
            ));
            return DiscoveredPlugin {
                dir: root.to_path_buf(),
                manifest_path,
                id: fallback_id.clone(),
                name: fallback_id,
                version: String::new(),
                report,
            };
        }
    };
    if !meta.is_file() {
        report.diagnostics.push(error_diag(
            "plugin.discovery.manifest_missing",
            "plugin.yaml must be a regular file",
            "",
        ));
        return DiscoveredPlugin {
            dir: root.to_path_buf(),
            manifest_path,
            id: fallback_id.clone(),
            name: fallback_id,
            version: String::new(),
            report,
        };
    }
    if meta.len() > MAX_MANIFEST_BYTES {
        report.diagnostics.push(error_diag(
            "plugin.discovery.manifest_too_large",
            format!(
                "plugin.yaml is {} bytes; maximum is {MAX_MANIFEST_BYTES} bytes",
                meta.len()
            ),
            "",
        ));
        return DiscoveredPlugin {
            dir: root.to_path_buf(),
            manifest_path,
            id: fallback_id.clone(),
            name: fallback_id,
            version: String::new(),
            report,
        };
    }
    let content = match fs::read_to_string(&manifest_path) {
        Ok(c) => c,
        Err(e) => {
            report.diagnostics.push(error_diag(
                "plugin.discovery.manifest_unreadable",
                format!("cannot read plugin.yaml as UTF-8: {e}"),
                "",
            ));
            return DiscoveredPlugin {
                dir: root.to_path_buf(),
                manifest_path,
                id: fallback_id.clone(),
                name: fallback_id,
                version: String::new(),
                report,
            };
        }
    };
    report = parse_manifest(&content);
    if let Some(manifest) = &report.manifest {
        validate_assets(root, manifest, opts, &mut report.diagnostics);
    }
    let id = report
        .manifest
        .as_ref()
        .map(|m| m.id.clone())
        .filter(|id| !id.is_empty())
        .unwrap_or(fallback_id);
    let name = report
        .manifest
        .as_ref()
        .map(|m| m.name.clone())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| id.clone());
    let version = report
        .manifest
        .as_ref()
        .map(|m| m.version.clone())
        .unwrap_or_default();
    DiscoveredPlugin {
        dir: root.to_path_buf(),
        manifest_path,
        id,
        name,
        version,
        report,
    }
}

fn validate_assets(
    root: &Path,
    manifest: &PluginManifest,
    opts: &DiscoveryOptions,
    diags: &mut Vec<PluginDiagnostic>,
) {
    let canonical_root = match fs::canonicalize(root) {
        Ok(p) => p,
        Err(e) => {
            diags.push(error_diag(
                "plugin.discovery.dir_unreadable",
                format!("cannot resolve plugin directory '{}': {e}", root.display()),
                "",
            ));
            return;
        }
    };

    if manifest.kind == dotterm_protocol::PluginKind::Wasm {
        validate_wasm_module(root, &canonical_root, manifest, diags);
    } else if opts.check_binary {
        if let Some(entry) = manifest.runtime.command.first() {
            let path = root.join(entry.replace('\\', "/"));
            match resolve_regular_file(&path, &canonical_root) {
                Ok(meta) => {
                    if meta.len() == 0 {
                        diags.push(warn_diag(
                            "plugin.discovery.binary_empty",
                            format!("plugin entry '{entry}' is empty"),
                            "/runtime/command/0",
                        ));
                    }
                }
                Err(reason) => diags.push(error_diag(
                    "plugin.discovery.binary_missing",
                    format!("plugin entry '{entry}' is not usable: {reason}"),
                    "/runtime/command/0",
                )),
            }
        }
    }

    for (field, idx_entry) in manifest
        .contributes
        .profiles
        .iter()
        .enumerate()
        .map(|(i, p)| ("profiles", (i, p)))
    {
        validate_yaml_asset(root, &canonical_root, field, idx_entry, diags);
    }
    for (field, idx_entry) in manifest
        .contributes
        .themes
        .iter()
        .enumerate()
        .map(|(i, p)| ("themes", (i, p)))
    {
        validate_yaml_asset(root, &canonical_root, field, idx_entry, diags);
    }
    for (i, icon) in manifest.contributes.icons.iter().enumerate() {
        let path = format!("/contributes/icons/{i}");
        let full = root.join(icon.replace('\\', "/"));
        match resolve_regular_file(&full, &canonical_root) {
            Ok(meta) if meta.len() > MAX_ICON_ASSET_BYTES => diags.push(error_diag(
                "plugin.discovery.icon_too_large",
                format!("icon asset '{icon}' exceeds {MAX_ICON_ASSET_BYTES} bytes"),
                &path,
            )),
            Ok(_) => match fs::read_to_string(&full) {
                Ok(text) if dotterm_profile::is_safe_svg(&text) => {}
                Ok(_) => diags.push(error_diag(
                    "plugin.discovery.icon_unsafe",
                    format!(
                        "icon asset '{icon}' is not a safe SVG (single <svg>, no scripts/events/external refs, ≤ 64 KiB)"
                    ),
                    &path,
                )),
                Err(e) => diags.push(error_diag(
                    "plugin.discovery.icon_invalid",
                    format!("icon asset '{icon}' is not readable UTF-8: {e}"),
                    &path,
                )),
            },
            Err(reason) => diags.push(error_diag(
                "plugin.discovery.asset_missing",
                format!("icon asset '{icon}' is not usable: {reason}"),
                &path,
            )),
        }
    }
}

/// Validate a WASM plugin's module: path containment, size cap, WASM magic and
/// optional SHA-256 digest. Never loads/executes the module here.
fn validate_wasm_module(
    root: &Path,
    canonical_root: &Path,
    manifest: &PluginManifest,
    diags: &mut Vec<PluginDiagnostic>,
) {
    let file = &manifest.runtime.wasm.file;
    let path = root.join(file.replace('\\', "/"));
    let meta = match resolve_regular_file(&path, canonical_root) {
        Ok(m) => m,
        Err(reason) => {
            diags.push(error_diag(
                "plugin.discovery.wasm_missing",
                format!("WASM module '{file}' is not usable: {reason}"),
                "/runtime/file",
            ));
            return;
        }
    };
    if meta.len() > MAX_WASM_BYTES || meta.len() < 8 {
        diags.push(error_diag(
            "plugin.discovery.wasm_size",
            format!("WASM module '{file}' is {} bytes (expected 8..={MAX_WASM_BYTES})", meta.len()),
            "/runtime/file",
        ));
        return;
    }
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) => {
            diags.push(error_diag(
                "plugin.discovery.wasm_unreadable",
                format!("cannot read WASM module '{file}': {e}"),
                "/runtime/file",
            ));
            return;
        }
    };
    if &bytes[..4] != b"\0asm" {
        diags.push(error_diag(
            "plugin.discovery.wasm_invalid",
            format!("WASM module '{file}' is missing the WASM magic header"),
            "/runtime/file",
        ));
        return;
    }
    if let Some(expected) = &manifest.runtime.wasm.sha256 {
        let actual = format!("{:x}", Sha256::digest(&bytes));
        if &actual != expected {
            diags.push(error_diag(
                "plugin.discovery.wasm_digest_mismatch",
                format!("WASM module '{file}' digest does not match runtime.sha256"),
                "/runtime/sha256",
            ));
        }
    }
}

fn validate_yaml_asset(
    root: &Path,
    canonical_root: &Path,
    field: &str,
    (i, rel): (usize, &String),
    diags: &mut Vec<PluginDiagnostic>,
) {
    let path = format!("/contributes/{field}/{i}");
    if !is_safe_relative_path(rel) {
        diags.push(error_diag(
            "plugin.manifest.unsafe_path",
            format!("asset path '{rel}' must stay inside the plugin directory"),
            &path,
        ));
        return;
    }
    let lower = rel.to_ascii_lowercase();
    if !(lower.ends_with(".yaml") || lower.ends_with(".yml")) {
        diags.push(error_diag(
            "plugin.discovery.asset_type",
            format!("{field} asset '{rel}' must be a YAML file (.yaml/.yml)"),
            &path,
        ));
        return;
    }
    let full = root.join(rel.replace('\\', "/"));
    match resolve_regular_file(&full, canonical_root) {
        Ok(meta) if meta.len() > MAX_PROFILE_ASSET_BYTES => diags.push(error_diag(
            "plugin.discovery.asset_too_large",
            format!("{field} asset '{rel}' exceeds {MAX_PROFILE_ASSET_BYTES} bytes"),
            &path,
        )),
        Ok(_) => match fs::read_to_string(&full) {
            Ok(text) => {
                if let Err(e) = serde_yaml::from_str::<serde_json::Value>(&text) {
                    diags.push(error_diag(
                        "plugin.discovery.asset_syntax",
                        format!("{field} asset '{rel}' is not valid YAML: {e}"),
                        &path,
                    ));
                }
            }
            Err(e) => diags.push(error_diag(
                "plugin.discovery.asset_missing",
                format!("{field} asset '{rel}' is not readable UTF-8: {e}"),
                &path,
            )),
        },
        Err(reason) => diags.push(error_diag(
            "plugin.discovery.asset_missing",
            format!("{field} asset '{rel}' is not usable: {reason}"),
            &path,
        )),
    }
}

fn resolve_regular_file(path: &Path, canonical_root: &Path) -> Result<fs::Metadata, String> {
    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a regular file".into());
    }
    let canonical = fs::canonicalize(path).map_err(|e| e.to_string())?;
    if !canonical.starts_with(canonical_root) {
        return Err("resolves outside the plugin directory".into());
    }
    fs::metadata(&canonical).map_err(|e| e.to_string())
}

fn error_diag(code: &str, message: impl Into<String>, path: &str) -> PluginDiagnostic {
    PluginDiagnostic {
        severity: "error".into(),
        code: code.into(),
        message: message.into(),
        path: path.into(),
    }
}

fn warn_diag(code: &str, message: impl Into<String>, path: &str) -> PluginDiagnostic {
    PluginDiagnostic {
        severity: "warning".into(),
        code: code.into(),
        message: message.into(),
        path: path.into(),
    }
}
