//! Profile file discovery, hot reload, atomic save, content hash and revision.
//!
//! Discovery order (docs/04 §3): built-in < user `<data-root>/profiles/`
//! < project `.rabby/profiles` < explicit extra directories. Later scopes
//! override earlier ones on id collision. The data root is resolved by the
//! shared [`rabby_paths`] crate (docs/09 §4).

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex, RwLock,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use notify::{RecursiveMode, Watcher};
use rabby_profile::{
    builtin_profile_ids as profile_builtin_profile_ids, format_from_path, validate_value,
    Diagnostic, Format, InheritError, Profile, ProfileKind, ProfileNode, ResolvedProfile, SpanMap,
    BUILTIN_PROFILES,
};
use rabby_protocol::{ProfileDocument, ProfileSummary};
use sha2::{Digest, Sha256};

pub const MAX_PROFILE_FILE_BYTES: u64 = 1024 * 1024;
pub const WATCH_DEBOUNCE_MS: u64 = 200;
pub const PROJECT_PROFILES_DIR: &str = rabby_brand::PROJECT_PROFILES_DIR;

pub use rabby_profile::{
    is_safe_svg, is_valid_custom_icon_name, MAX_CUSTOM_ICON_BYTES,
};
pub use rabby_profile_detect::{AutoOrigin, AutoProfile};

/// Load `<profile_dir>/icons/<name>.svg` for `icon: custom:<name>`.
///
/// Only regular files directly inside the Profile's own `icons/` directory
/// (after canonicalisation) are accepted; symlinks escaping that directory,
/// oversized files, non-UTF-8 content and unsafe SVG markup return `None` so
/// the GUI falls back to the default shell icon.
fn load_custom_icon(profile_path: &Path, icon: &str) -> Option<String> {
    let name = icon.trim().strip_prefix("custom:")?;
    if !is_valid_custom_icon_name(name) {
        return None;
    }
    let icons_dir = profile_path.parent()?.join("icons");
    let icons_dir = fs::canonicalize(&icons_dir).ok()?;
    let candidate = icons_dir.join(format!("{name}.svg"));
    let meta = fs::symlink_metadata(&candidate).ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_CUSTOM_ICON_BYTES {
        return None;
    }
    let canonical = fs::canonicalize(&candidate).ok()?;
    if !canonical.starts_with(&icons_dir) {
        return None;
    }
    let text = fs::read_to_string(&canonical).ok()?;
    is_safe_svg(&text).then_some(text)
}



#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProfileScope {
    Builtin = 0,
    User = 1,
    Project = 2,
    Extra = 3,
    /// Dynamically detected read-only Profile (not stored in `entries`).
    Auto = 4,
}

#[derive(Debug, Clone)]
pub struct ProfileEntry {
    pub id: String,
    pub path: PathBuf,
    pub format: Format,
    pub scope: ProfileScope,
    pub content: String,
    pub content_hash: String,
    pub mtime: SystemTime,
    pub revision: u64,
    pub diagnostics: Vec<Diagnostic>,
    pub value: Option<serde_json::Value>,
}

#[derive(Debug, Clone)]
pub struct WatchChange {
    pub id: String,
    pub revision: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("notify error: {0}")]
    Notify(#[from] notify::Error),
    #[error("Profile '{id}' not found")]
    NotFound { id: String },
    #[error("Profile '{id}' already exists")]
    AlreadyExists { id: String },
    #[error("Profile '{id}' is built-in or auto-detected and read-only")]
    BuiltinReadOnly { id: String },
    #[error("revision conflict for '{id}': expected {expected_revision}, current {current_revision}")]
    RevisionConflict {
        id: String,
        expected_revision: u64,
        current_revision: u64,
    },
    #[error("Profile file '{path}' exceeds 1 MiB limit ({size} bytes)")]
    TooLarge { path: PathBuf, size: u64 },
    #[error("cannot resolve Profile: {0}")]
    Resolve(#[from] InheritError),
    #[error("invalid Profile content: {0}")]
    Invalid(String),
}

/// Source of dynamically detected, read-only auto Profiles. Core installs the
/// real detector (`rabby_profile_detect::detect_all`); tests inject a fake
/// via [`ProfileStore::with_auto_detector`].
pub type AutoProfileDetector =
    Arc<dyn Fn() -> Vec<rabby_profile_detect::AutoProfile> + Send + Sync>;

/// How long auto-detection results are cached before re-running detectors.
/// Keeps `profile.list`/`profile.read` cheap and bounds blocking from slow WSL
/// or registry probes.
pub const AUTO_CACHE_TTL: Duration = Duration::from_secs(5);

struct AutoCacheState {
    fetched_at: Option<Instant>,
    entries: BTreeMap<String, ProfileEntry>,
}

struct AutoCache {
    detector: AutoProfileDetector,
    ttl: Duration,
    state: Mutex<AutoCacheState>,
}

impl AutoCache {
    fn new(detector: AutoProfileDetector) -> Self {
        Self {
            detector,
            ttl: AUTO_CACHE_TTL,
            state: Mutex::new(AutoCacheState {
                fetched_at: None,
                entries: BTreeMap::new(),
            }),
        }
    }

    fn entries(&self) -> BTreeMap<String, ProfileEntry> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let fresh = state
            .fetched_at
            .map(|at| at.elapsed() < self.ttl)
            .unwrap_or(false);
        if !fresh {
            let profiles = (self.detector)();
            let entries = build_auto_entries(profiles);
            tracing::debug!(count = entries.len(), "auto-detected Profiles refreshed");
            state.entries = entries;
            state.fetched_at = Some(Instant::now());
        }
        state.entries.clone()
    }

    fn invalidate(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.fetched_at = None;
    }
}

/// Parse and validate detected Profiles into read-only entries. Invalid or
/// duplicate ids are skipped (counts only are logged).
fn build_auto_entries(
    profiles: Vec<rabby_profile_detect::AutoProfile>,
) -> BTreeMap<String, ProfileEntry> {
    let mut out = BTreeMap::new();
    let mut skipped = 0usize;
    for profile in profiles {
        let id = profile.id.trim().to_string();
        if id.is_empty() || out.contains_key(&id) {
            skipped += 1;
            continue;
        }
        let file = format!("auto://{id}");
        let format = Format::Yaml;
        let Ok(parsed) = rabby_profile::parse::parse(&profile.content, format, &file) else {
            skipped += 1;
            continue;
        };
        let (_, diagnostics) = validate_value(
            &parsed.value,
            &parsed.spans,
            &file,
            &rabby_profile::SemanticContext::default(),
        );
        if diagnostics.iter().any(|d| d.severity == "error") {
            skipped += 1;
            continue;
        }
        out.insert(
            id.clone(),
            ProfileEntry {
                id,
                path: PathBuf::from(file),
                format,
                scope: ProfileScope::Auto,
                content_hash: content_hash(&profile.content),
                content: profile.content,
                mtime: SystemTime::UNIX_EPOCH,
                revision: 1,
                diagnostics,
                value: Some(parsed.value),
            },
        );
    }
    if skipped > 0 {
        tracing::warn!(skipped, "ignored invalid or duplicate auto-detected Profiles");
    }
    out
}

fn summary_of(e: &ProfileEntry, auto: bool) -> ProfileSummary {
    let (kind, favorite) = e
        .value
        .as_ref()
        .and_then(|v| rabby_profile::kind_of(v))
        .map(|k| (k.as_str().to_string(), v_bool(e.value.as_ref(), "favorite")))
        .unwrap_or_else(|| ("unknown".into(), false));
    ProfileSummary {
        id: e.id.clone(),
        name: e
            .value
            .as_ref()
            .and_then(|v| v.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or(&e.id)
            .to_string(),
        kind,
        favorite,
        diagnostic_error_count: e.diagnostics.iter().filter(|d| d.severity == "error").count(),
        diagnostic_warning_count: e.diagnostics.iter().filter(|d| d.severity == "warning").count(),
        auto,
    }
}

/// Shared Profile Registry backed by disk files.
pub struct ProfileStore {
    dirs: Vec<(PathBuf, ProfileScope)>,
    entries: RwLock<BTreeMap<String, ProfileEntry>>,
    reported_oversized: Mutex<Vec<PathBuf>>,
    auto: Option<AutoCache>,
}

impl ProfileStore {
    /// Create a store with built-in, user, project and optional extra directories.
    pub fn new(extra_dirs: Vec<PathBuf>) -> Self {
        let mut dirs = Vec::new();
        dirs.push((rabby_paths::profiles_dir(), ProfileScope::User));
        dirs.push((PathBuf::from(PROJECT_PROFILES_DIR), ProfileScope::Project));
        for dir in extra_dirs {
            dirs.push((dir, ProfileScope::Extra));
        }
        let store = Self {
            dirs,
            entries: RwLock::new(BTreeMap::new()),
            reported_oversized: Mutex::new(Vec::new()),
            auto: Some(AutoCache::new(Arc::new(rabby_profile_detect::detect_all))),
        };
        store.reload().expect("initial profile discovery must not fail");
        store
    }

    /// Create a store restricted to specific directories (used by tests).
    /// Auto-detection is disabled by default; opt in with
    /// [`Self::with_auto_detector`].
    pub fn with_dirs(dirs: Vec<(PathBuf, ProfileScope)>) -> Self {
        let store = Self {
            dirs,
            entries: RwLock::new(BTreeMap::new()),
            reported_oversized: Mutex::new(Vec::new()),
            auto: None,
        };
        store.reload().expect("initial profile discovery must not fail");
        store
    }

    /// Enable dynamic auto-detection with a custom detector (real detectors
    /// are installed by [`Self::new`]; tests inject fake ones).
    pub fn with_auto_detector(mut self, detector: AutoProfileDetector) -> Self {
        self.auto = Some(AutoCache::new(detector));
        self
    }

    /// Drop cached auto-detection results (next lookup re-runs detectors).
    pub fn invalidate_auto_cache(&self) {
        if let Some(auto) = &self.auto {
            auto.invalidate();
        }
    }

    fn auto_entries(&self) -> BTreeMap<String, ProfileEntry> {
        self.auto.as_ref().map(AutoCache::entries).unwrap_or_default()
    }

    /// Directories currently monitored / searched.
    pub fn directories(&self) -> &[(PathBuf, ProfileScope)] {
        &self.dirs
    }

    /// Re-scan all directories and detect added / modified / deleted Profiles.
    ///
    /// Diagnostics are registry-aware: `extends` targets, theme references and
    /// duplicate ids are checked across files, and a merged (`extends`) Profile
    /// gets its diagnostics attributed back to the source file (and its line /
    /// column) that defines each field.
    pub fn reload(&self) -> Result<Vec<WatchChange>, StoreError> {
        struct RawFile {
            display_path: PathBuf,
            path: PathBuf,
            format: Format,
            scope: ProfileScope,
            content: String,
            mtime: SystemTime,
        }
        struct ParsedFile {
            raw: RawFile,
            id: String,
            value: serde_json::Value,
            spans: SpanMap,
        }

        let mut raw_files: Vec<RawFile> = Vec::new();

        // 1. Built-ins (lowest priority).
        for (filename, content) in BUILTIN_PROFILES {
            raw_files.push(RawFile {
                display_path: PathBuf::from(filename),
                path: PathBuf::from(format!("builtin://{filename}")),
                format: format_from_path(Path::new(filename)),
                scope: ProfileScope::Builtin,
                content: (*content).to_string(),
                mtime: SystemTime::UNIX_EPOCH,
            });
        }

        // 2. Disk directories in ascending priority order.
        let mut oversized = self.reported_oversized.lock().unwrap();
        oversized.clear();
        for (dir, scope) in &self.dirs {
            if !dir.exists() {
                continue;
            }
            let mut paths = Vec::new();
            collect_files(dir, &mut paths)?;
            paths.sort();
            for path in paths {
                if !is_allowed_file(&path) {
                    continue;
                }
                let meta = match fs::metadata(&path) {
                    Ok(m) => m,
                    Err(_) => continue,
                };
                if meta.len() > MAX_PROFILE_FILE_BYTES {
                    oversized.push(path.clone());
                    continue;
                }
                let content = match fs::read_to_string(&path) {
                    Ok(c) => c,
                    Err(e) => {
                        tracing::warn!(path = %path.display(), error = %e, "failed to read Profile");
                        continue;
                    }
                };
                let format = format_from_path(&path);
                raw_files.push(RawFile {
                    display_path: path.clone(),
                    path,
                    format,
                    scope: *scope,
                    content,
                    mtime: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                });
            }
        }
        drop(oversized);

        // Parse every document once; unparseable files are not listed.
        let mut parsed_files: Vec<ParsedFile> = Vec::new();
        for raw in raw_files {
            let file = raw.display_path.to_string_lossy().into_owned();
            if let Ok(parsed) = rabby_profile::parse::parse(&raw.content, raw.format, &file) {
                let id = parsed
                    .value
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if id.is_empty() {
                    continue;
                }
                parsed_files.push(ParsedFile {
                    raw,
                    id,
                    value: parsed.value,
                    spans: parsed.spans,
                });
            }
        }

        // Later files override earlier ones on id collision (scope priority).
        let mut winners: BTreeMap<String, ParsedFile> = BTreeMap::new();
        let mut same_scope_duplicate: BTreeMap<String, String> = BTreeMap::new();
        for parsed in parsed_files {
            if let Some(prev) = winners.get(&parsed.id) {
                if prev.raw.scope == parsed.raw.scope {
                    same_scope_duplicate.insert(
                        parsed.id.clone(),
                        prev.raw.display_path.to_string_lossy().into_owned(),
                    );
                }
            }
            winners.insert(parsed.id.clone(), parsed);
        }

        let known_ids: HashSet<String> = winners.keys().cloned().collect();
        let known_themes: HashSet<String> = winners
            .iter()
            .filter(|(_, p)| rabby_profile::kind_of(&p.value) == Some(ProfileKind::Theme))
            .map(|(id, _)| id.clone())
            .collect();
        let id_owner: BTreeMap<String, String> = winners
            .iter()
            .map(|(id, p)| (id.clone(), p.raw.display_path.to_string_lossy().into_owned()))
            .collect();
        let spans_by_file: BTreeMap<String, SpanMap> = winners
            .iter()
            .map(|(_, p)| (p.raw.display_path.to_string_lossy().into_owned(), p.spans.clone()))
            .collect();
        let known_groups: std::collections::BTreeSet<String> = winners
            .get("global")
            .and_then(|p| p.value.get("profiles"))
            .and_then(|v| v.get("groups"))
            .and_then(serde_json::Value::as_object)
            .map(|groups| groups.keys().cloned().collect())
            .unwrap_or_default();
        let nodes: HashMap<String, ProfileNode> = winners
            .iter()
            .map(|(id, p)| {
                (
                    id.clone(),
                    ProfileNode {
                        id: id.clone(),
                        file: p.raw.display_path.to_string_lossy().into_owned(),
                        value: p.value.clone(),
                    },
                )
            })
            .collect();
        let ctx = rabby_profile::SemanticContext {
            known_ids: Some(&known_ids),
            known_themes: Some(&known_themes),
            id_owner: Some(&id_owner),
            known_groups: Some(&known_groups),
        };

        let mut discovered: BTreeMap<String, ProfileEntry> = BTreeMap::new();
        for (id, parsed) in winners {
            let file = parsed.raw.display_path.to_string_lossy().into_owned();
            let (_, mut diagnostics) = validate_value(&parsed.value, &parsed.spans, &file, &ctx);
            if let Some(owner) = same_scope_duplicate.get(&id) {
                if owner != &file {
                    diagnostics.push(rabby_profile::diagnostic(
                        "error",
                        "profile.semantic.duplicate_id",
                        format!("duplicate Profile id '{id}' (already defined in {owner})"),
                        "l3-semantic",
                        &file,
                        parsed.spans.range_for("/id"),
                        "/id",
                    ));
                }
            }
            let has_extends = parsed
                .value
                .get("extends")
                .and_then(|v| v.as_array())
                .map(|a| !a.is_empty())
                .unwrap_or(false);
            if has_extends {
                match rabby_profile::resolve(&id, &nodes) {
                    Ok(resolved) => {
                        for diag in rabby_profile::validate_resolved(&resolved, &spans_by_file, &ctx) {
                            let duplicate = diagnostics.iter().any(|existing| {
                                existing.code == diag.code
                                    && existing.file == diag.file
                                    && existing.pointer == diag.pointer
                                    && existing.message == diag.message
                            });
                            if !duplicate {
                                diagnostics.push(diag);
                            }
                        }
                    }
                    Err(error) => {
                        let (code, message, pointer) = match &error {
                            InheritError::Cycle(_) => (
                                "profile.semantic.extends_cycle",
                                error.to_string(),
                                "/extends",
                            ),
                            InheritError::Missing(parent) => (
                                "profile.semantic.extends_missing",
                                format!("extends target '{parent}' not found"),
                                "/extends",
                            ),
                            InheritError::TooDeep(_) => (
                                "profile.semantic.extends_too_deep",
                                error.to_string(),
                                "/extends",
                            ),
                            InheritError::Model(_) => {
                                ("profile.semantic.deserialize", error.to_string(), "")
                            }
                        };
                        // Per-file L3 may already report missing targets; keep
                        // one diagnostic per code for the same document.
                        if !diagnostics.iter().any(|d| d.code == code) {
                            diagnostics.push(rabby_profile::diagnostic(
                                "error",
                                code,
                                message,
                                "l3-semantic",
                                &file,
                                parsed.spans.range_for(pointer),
                                pointer,
                            ));
                        }
                    }
                }
            }
            let entry = ProfileEntry {
                id: id.clone(),
                path: parsed.raw.path,
                format: parsed.raw.format,
                scope: parsed.raw.scope,
                content_hash: content_hash(&parsed.raw.content),
                content: parsed.raw.content,
                mtime: parsed.raw.mtime,
                revision: 1,
                diagnostics,
                value: Some(parsed.value),
            };
            discovered.insert(id, entry);
        }

        let mut current = self.entries.write().unwrap();
        let mut changes = Vec::new();
        for (id, new_entry) in &discovered {
            match current.get(id) {
                Some(old) if old.content_hash == new_entry.content_hash
                    && old.path == new_entry.path =>
                {
                    // Content unchanged: keep revision stable.
                    let mut kept = new_entry.clone();
                    kept.revision = old.revision;
                    current.insert(id.clone(), kept);
                }
                Some(old) => {
                    let revision = if old.path == new_entry.path && old.content_hash != new_entry.content_hash {
                        old.revision.saturating_add(1)
                    } else {
                        1
                    };
                    let mut updated = new_entry.clone();
                    updated.revision = revision;
                    current.insert(id.clone(), updated.clone());
                    changes.push(WatchChange { id: id.clone(), revision });
                }
                None => {
                    current.insert(id.clone(), new_entry.clone());
                    changes.push(WatchChange { id: id.clone(), revision: new_entry.revision });
                }
            }
        }
        let removed: Vec<String> = current
            .keys()
            .filter(|id| !discovered.contains_key(*id))
            .cloned()
            .collect();
        for id in removed {
            current.remove(&id);
        }
        Ok(changes)
    }

    /// Start a debounced `notify` watcher on all disk directories.
    /// Dropping the returned handle stops the watcher thread.
    pub fn watch(self: Arc<Self>, tx: mpsc::Sender<Vec<WatchChange>>) -> Result<WatcherHandle, StoreError> {
        let stop = Arc::new(AtomicBool::new(false));
        let (raw_tx, raw_rx) = mpsc::channel::<()>();
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            match res {
                Ok(event) => {
                    if event.kind.is_create()
                        || event.kind.is_modify()
                        || event.kind.is_remove()
                    {
                        let _ = raw_tx.send(());
                    }
                }
                Err(e) => tracing::warn!(error = %e, "profile watch error"),
            }
        })?;
        for (dir, _) in &self.dirs {
            if dir.exists() {
                watcher.watch(dir, RecursiveMode::Recursive)?;
            }
        }
        let stop_flag = stop.clone();
        let handle = thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                let Ok(()) = raw_rx.recv_timeout(Duration::from_secs(1)) else {
                    continue;
                };
                // Debounce: drain until quiet for WATCH_DEBOUNCE_MS.
                loop {
                    match raw_rx.recv_timeout(Duration::from_millis(WATCH_DEBOUNCE_MS)) {
                        Ok(()) => continue,
                        Err(mpsc::RecvTimeoutError::Timeout) => break,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                }
                match self.reload() {
                    Ok(changes) if !changes.is_empty() => {
                        let _ = tx.send(changes);
                    }
                    Ok(_) => {}
                    Err(e) => tracing::error!(error = %e, "profile reload failed"),
                }
            }
        });
        Ok(WatcherHandle {
            _watcher: watcher,
            stop,
            thread: Some(handle),
        })
    }

    /// List all discovered Profiles in id order (disk/built-in first; dynamic
    /// auto-detected Profiles not shadowed by an explicit Profile are merged).
    pub fn list_summaries(&self) -> Vec<ProfileSummary> {
        let auto = self.auto_entries();
        let entries = self.entries.read().unwrap();
        let mut out = Vec::with_capacity(entries.len() + auto.len());
        for e in entries.values() {
            out.push(summary_of(e, false));
        }
        for (id, e) in auto {
            if !entries.contains_key(&id) {
                out.push(summary_of(&e, true));
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Clone the full metadata entry for a Profile (falling back to dynamic
    /// auto-detected Profiles).
    pub fn entry(&self, id: &str) -> Option<ProfileEntry> {
        {
            let entries = self.entries.read().unwrap();
            if let Some(e) = entries.get(id) {
                return Some(e.clone());
            }
        }
        self.auto_entries().get(id).cloned()
    }

    /// Read the raw document of a Profile.
    pub fn read_document(&self, id: &str) -> Result<ProfileDocument, StoreError> {
        let entry = {
            let entries = self.entries.read().unwrap();
            entries.get(id).cloned()
        };
        let e = match entry {
            Some(e) => e,
            None => self
                .auto_entries()
                .remove(id)
                .ok_or_else(|| StoreError::NotFound { id: id.into() })?,
        };
        let icon_svg = e
            .value
            .as_ref()
            .and_then(|v| v.get("icon"))
            .and_then(|v| v.as_str())
            .and_then(|icon| load_custom_icon(&e.path, icon));
        Ok(ProfileDocument {
            id: e.id.clone(),
            path: e.path.to_string_lossy().into_owned(),
            format: e.format.as_str().into(),
            content: e.content.clone(),
            revision: e.revision,
            icon_svg,
        })
    }

    /// Diagnostics for a single Profile.
    pub fn diagnostics(&self, id: &str) -> Result<Vec<Diagnostic>, StoreError> {
        {
            let entries = self.entries.read().unwrap();
            if let Some(e) = entries.get(id) {
                return Ok(e.diagnostics.clone());
            }
        }
        self.auto_entries()
            .remove(id)
            .map(|e| e.diagnostics)
            .ok_or_else(|| StoreError::NotFound { id: id.into() })
    }

    /// All diagnostics across the registry.
    pub fn all_diagnostics(&self) -> Vec<Diagnostic> {
        let auto = self.auto_entries();
        let entries = self.entries.read().unwrap();
        let mut out: Vec<Diagnostic> = entries
            .values()
            .flat_map(|e| e.diagnostics.iter().cloned())
            .collect();
        for (id, e) in auto {
            if !entries.contains_key(&id) {
                out.extend(e.diagnostics.iter().cloned());
            }
        }
        out
    }

    /// Resolve `extends` inheritance and variable expansion for `id`.
    pub fn resolve(&self, id: &str) -> Result<ResolvedProfile, StoreError> {
        let mut nodes: HashMap<String, ProfileNode> = HashMap::new();
        let need_auto;
        {
            let entries = self.entries.read().unwrap();
            for e in entries.values() {
                if let Some(v) = e.value.as_ref() {
                    nodes.insert(
                        e.id.clone(),
                        ProfileNode {
                            id: e.id.clone(),
                            file: e.path.to_string_lossy().into_owned(),
                            value: v.clone(),
                        },
                    );
                }
            }
            need_auto = match entries.get(id) {
                Some(e) => e
                    .value
                    .as_ref()
                    .and_then(|v| v.get("extends"))
                    .and_then(|v| v.as_array())
                    .map(|a| !a.is_empty())
                    .unwrap_or(false),
                None => true,
            };
        }
        if need_auto {
            for (auto_id, e) in self.auto_entries() {
                if nodes.contains_key(&auto_id) {
                    continue;
                }
                if let Some(v) = e.value.as_ref() {
                    nodes.insert(
                        auto_id.clone(),
                        ProfileNode {
                            id: auto_id,
                            file: e.path.to_string_lossy().into_owned(),
                            value: v.clone(),
                        },
                    );
                }
            }
        }
        let mut resolved = rabby_profile::resolve(id, &nodes)?;
        // Apply global / group default settings from the global Profile for
        // terminal Profiles (concrete Profile fields always win).
        if id != "global" {
            let global_cfg = self.global_profiles_config();
            let conn_kind = resolved
                .value
                .get("connection")
                .and_then(|c| c.get("type"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string();
            if !conn_kind.is_empty()
                && rabby_profile::apply_profile_defaults(&mut resolved.value, &global_cfg, &conn_kind)
            {
                resolved.profile = rabby_profile::from_value(resolved.value.clone())
                    .map_err(|e| StoreError::Invalid(format!("invalid defaults for '{id}': {e}")))?;
            }
        }
        rabby_profile::expand_profile(&mut resolved.profile, &rabby_profile::std_env).map_err(|e| {
            StoreError::Invalid(format!("variable expansion failed for '{id}': {e}"))
        })?;
        Ok(resolved)
    }

    /// Parse `profiles` settings from the raw `global` Profile (defaults,
    /// groups, blacklist, selector preferences). Missing/invalid section
    /// yields defaults.
    pub fn global_profiles_config(&self) -> rabby_profile::GlobalProfilesConfig {
        let value = self
            .entries
            .read()
            .unwrap()
            .get("global")
            .and_then(|e| e.value.clone());
        value
            .as_ref()
            .and_then(|v| v.get("profiles"))
            .and_then(|s| {
                serde_json::from_value::<rabby_profile::GlobalProfilesConfig>(s.clone()).ok()
            })
            .unwrap_or_default()
    }

    /// Atomically save Profile content with optimistic locking on `expected_revision`.
    /// Built-in and auto-detected Profiles are read-only.
    pub fn save(&self, id: &str, expected_revision: u64, content: &str) -> Result<u64, StoreError> {
        let found = {
            let entries = self.entries.read().unwrap();
            entries.get(id).map(|e| {
                let themes = entries
                    .values()
                    .filter(|x| {
                        x.value.as_ref().and_then(|v| rabby_profile::kind_of(v))
                            == Some(rabby_profile::ProfileKind::Theme)
                    })
                    .map(|x| x.id.clone())
                    .collect::<std::collections::HashSet<_>>();
                (e.clone(), themes)
            })
        };
        let Some((e, known_themes)) = found else {
            if self.auto_entries().contains_key(id) {
                return Err(StoreError::BuiltinReadOnly { id: id.to_string() });
            }
            return Err(StoreError::NotFound { id: id.to_string() });
        };
        let (path, old_revision, scope, old_hash) =
            (e.path.clone(), e.revision, e.scope, e.content_hash.clone());
        if scope == ProfileScope::Builtin || scope == ProfileScope::Auto {
            return Err(StoreError::BuiltinReadOnly { id: id.to_string() });
        }
        if old_revision != expected_revision {
            return Err(StoreError::RevisionConflict {
                id: id.to_string(),
                expected_revision,
                current_revision: old_revision,
            });
        }
        let hash = content_hash(content);
        if hash == old_hash {
            return Ok(old_revision);
        }
        let format = format_from_path(&path);
        let known_groups: std::collections::BTreeSet<String> = self
            .global_profiles_config()
            .groups
            .keys()
            .cloned()
            .collect();
        let new_ctx = rabby_profile::SemanticContext {
            known_themes: Some(&known_themes),
            known_groups: Some(&known_groups),
            ..Default::default()
        };
        let parsed = rabby_profile::parse::parse(content, format, &path.to_string_lossy());
        if let Ok(parsed) = &parsed {
            // Profile ids are immutable: a save must keep the same top-level
            // `id` as the addressed Profile file.
            if let Some(content_id) = parsed.value.get("id").and_then(serde_json::Value::as_str) {
                if content_id != id {
                    return Err(StoreError::Invalid(format!(
                        "Profile id is immutable: document id '{content_id}' does not match Profile '{id}'"
                    )));
                }
            }
        }
        let (value, diagnostics) = match parsed {
            Ok(parsed) => {
                let (_, diags) = validate_value(&parsed.value, &parsed.spans, &path.to_string_lossy(), &new_ctx);
                (Some(parsed.value), diags)
            }
            Err(diags) => (None, diags),
        };
        atomic_write(&path, content)?;
        let meta = fs::metadata(&path)?;
        let new_revision = old_revision.saturating_add(1);
        let entry = ProfileEntry {
            id: id.to_string(),
            path: path.clone(),
            format,
            scope,
            content: content.to_string(),
            content_hash: hash,
            mtime: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            revision: new_revision,
            diagnostics,
            value,
        };
        self.entries.write().unwrap().insert(id.to_string(), entry);
        tracing::info!(id = %id, revision = new_revision, scope = ?scope, "Profile saved");
        Ok(new_revision)
    }

    /// Atomically create a brand-new user Profile file. Never overwrites an
    /// existing user Profile; a built-in or auto-detected id may be materialised
    /// as a user override (matching the existing user-overrides-builtin/auto
    /// resolution rules, e.g. writing a user `global.yaml`).
    pub fn create(&self, id: &str, content: &str) -> Result<u64, StoreError> {
        if !is_valid_new_profile_id(id) {
            return Err(StoreError::Invalid(format!(
                "invalid Profile id '{id}': expected ASCII letters/digits plus '-'/'_', starting with a letter or digit"
            )));
        }
        let existing_user = self
            .entries
            .read()
            .unwrap()
            .get(id)
            .is_some_and(|e| e.scope == ProfileScope::User);
        if existing_user {
            return Err(StoreError::AlreadyExists { id: id.to_string() });
        }
        let user_dir = self
            .directories()
            .iter()
            .find(|(_, scope)| *scope == ProfileScope::User)
            .map(|(path, _)| path.clone())
            .ok_or_else(|| StoreError::Invalid("no writable user Profile directory configured".into()))?;
        fs::create_dir_all(&user_dir)?;
        let path = user_dir.join(format!("{id}.yaml"));
        let format = format_from_path(&path);
        let themes = self
            .entries
            .read()
            .unwrap()
            .values()
            .filter(|e| {
                e.value.as_ref().and_then(|v| rabby_profile::kind_of(v))
                    == Some(rabby_profile::ProfileKind::Theme)
            })
            .map(|e| e.id.clone())
            .collect::<std::collections::HashSet<_>>();
        let known_groups: std::collections::BTreeSet<String> = self
            .global_profiles_config()
            .groups
            .keys()
            .cloned()
            .collect();
        let new_ctx = rabby_profile::SemanticContext {
            known_themes: Some(&themes),
            known_groups: Some(&known_groups),
            ..Default::default()
        };
        let parsed = rabby_profile::parse::parse(content, format, &path.to_string_lossy());
        if let Ok(parsed) = &parsed {
            if let Some(content_id) = parsed.value.get("id").and_then(serde_json::Value::as_str) {
                if content_id != id {
                    return Err(StoreError::Invalid(format!(
                        "Profile id is immutable: document id '{content_id}' does not match Profile '{id}'"
                    )));
                }
            }
        }
        let (value, diagnostics) = match parsed {
            Ok(parsed) => {
                let (_, diags) = validate_value(
                    &parsed.value,
                    &parsed.spans,
                    &path.to_string_lossy(),
                    &new_ctx,
                );
                (Some(parsed.value), diags)
            }
            Err(diags) => (None, diags),
        };
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        file.write_all(content.as_bytes())?;
        file.flush()?;
        let meta = fs::metadata(&path)?;
        let hash = content_hash(content);
        let entry = ProfileEntry {
            id: id.to_string(),
            path: path.clone(),
            format,
            scope: ProfileScope::User,
            content: content.to_string(),
            content_hash: hash,
            mtime: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            revision: 1,
            diagnostics,
            value,
        };
        self.entries.write().unwrap().insert(id.to_string(), entry);
        tracing::info!(id = %id, revision = 1, "Profile created");
        Ok(1)
    }

    /// Delete a user Profile file. Built-in and auto-detected Profiles are
    /// read-only and can never be deleted.
    pub fn delete(&self, id: &str) -> Result<(), StoreError> {
        let found = {
            let entries = self.entries.read().unwrap();
            entries.get(id).cloned()
        };
        let Some(entry) = found else {
            if self.auto_entries().contains_key(id) {
                return Err(StoreError::BuiltinReadOnly { id: id.to_string() });
            }
            return Err(StoreError::NotFound { id: id.to_string() });
        };
        if entry.scope != ProfileScope::User {
            return Err(StoreError::BuiltinReadOnly { id: id.to_string() });
        }
        match fs::remove_file(&entry.path) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(StoreError::Io(err)),
        }
        self.entries.write().unwrap().remove(id);
        tracing::info!(id = %id, "Profile deleted");
        Ok(())
    }

    /// Compute the SHA-256 hex content hash of a string.
    pub fn hash_content(content: &str) -> String {
        content_hash(content)
    }
}

fn is_valid_new_profile_id(id: &str) -> bool {
    rabby_profile::is_valid_profile_id(id)
}

/// Write to a sibling temp file, fsync, then atomically rename into place.
pub fn atomic_write(path: &Path, content: &str) -> Result<(), StoreError> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(content.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| io::Error::other(format!("atomic rename failed: {e}")))?;
    Ok(())
}

/// SHA-256 hex digest of file content.
pub fn content_hash(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    hex::encode(hasher.finalize())
}

/// Guard keeping the notify watcher alive.
pub struct WatcherHandle {
    _watcher: notify::RecommendedWatcher,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for WatcherHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// User Profile directory (`<data-root>/profiles`), used by imports and the
/// GUI "open profiles folder" action (docs/09 §4).
pub fn user_profiles_dir() -> Option<PathBuf> {
    Some(rabby_paths::profiles_dir())
}

/// Ids of built-in Profiles (imported user Profiles must not shadow them).
pub fn builtin_profile_ids() -> Vec<String> {
    profile_builtin_profile_ids()
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), StoreError> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n == ".git" || n.starts_with('.'))
                .unwrap_or(false)
            {
                continue;
            }
            collect_files(&path, out)?;
        } else if path.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

fn is_allowed_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if name.starts_with('.') || name.ends_with('~') || name.ends_with(".tmp") || name.ends_with(".bak") {
        return false;
    }
    if path.components().any(|c| c.as_os_str() == ".git") {
        return false;
    }
    // Only explicit `.yaml` / `.yml` files are Profile documents (YAML-only);
    // `format_from_path` defaults unknown extensions to YAML, so match the
    // extension directly here to avoid loading unrelated files (e.g. `.toml`).
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let ext = ext.to_ascii_lowercase();
    matches!(ext.as_str(), "yaml" | "yml")
}

fn v_bool(value: Option<&serde_json::Value>, key: &str) -> bool {
    value.and_then(|v| v.get(key)).and_then(|v| v.as_bool()).unwrap_or(false)
}

/// Convenience helper: parse a `Profile` typed model from an entry's value.
pub fn entry_profile(entry: &ProfileEntry) -> Option<Profile> {
    entry.value.as_ref().and_then(|v| rabby_profile::from_value(v.clone()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        static NEXT_TEST_DIR: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(0);
        let seq = NEXT_TEST_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "pt-store-test-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            seq
        ))
    }

    #[test]
    fn discovery_priority_ignore_rules_and_size_limit() {
        let base = temp_dir();
        let user = base.join("user");
        let project = base.join("project");
        fs::create_dir_all(user.join(".git")).unwrap();
        fs::create_dir_all(&project).unwrap();

        let base_profile = "schema_version: 1\nid: shared\nkind: terminal\nname: FromUser\n";
        fs::write(user.join("shared.yaml"), base_profile).unwrap();
        fs::write(project.join("shared.yaml"), "schema_version: 1\nid: shared\nkind: terminal\nname: FromProject\n").unwrap();
        fs::write(user.join(".git").join("ignored.yaml"), "schema_version: 1\nid: git-ignored\nkind: terminal\n").unwrap();
        fs::write(user.join("skip.tmp"), "schema_version: 1\nid: tmp-ignored\nkind: terminal\n").unwrap();
        fs::write(user.join("skip.bak"), "schema_version: 1\nid: bak-ignored\nkind: terminal\n").unwrap();
        fs::write(user.join(".hidden.yaml"), "schema_version: 1\nid: hidden-ignored\nkind: terminal\n").unwrap();
        fs::write(user.join("huge.yaml"), format!("schema_version: 1\nid: huge\nkind: terminal\ndescription: {}\n", "x".repeat(1_100_000))).unwrap();

        let store = ProfileStore::with_dirs(vec![
            (user.clone(), ProfileScope::User),
            (project.clone(), ProfileScope::Project),
        ]);
        let doc = store.read_document("shared").unwrap();
        assert!(doc.content.contains("FromProject"));
        assert_eq!(doc.revision, 1);
        assert!(store.read_document("git-ignored").is_err());
        assert!(store.read_document("tmp-ignored").is_err());
        assert!(store.read_document("bak-ignored").is_err());
        assert!(store.read_document("hidden-ignored").is_err());
        assert!(store.read_document("huge").is_err());
        assert!(store.list_summaries().iter().any(|s| s.id == "global"));
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn atomic_save_and_optimistic_lock_conflict() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("demo.yaml");
        let v1 = "schema_version: 1\nid: demo\nkind: terminal\nname: V1\n";
        fs::write(&path, v1).unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        assert_eq!(store.read_document("demo").unwrap().revision, 1);

        let v2 = "schema_version: 1\nid: demo\nkind: terminal\nname: V2\n";
        let rev2 = store.save("demo", 1, v2).unwrap();
        assert_eq!(rev2, 2);
        assert_eq!(fs::read_to_string(&path).unwrap(), v2);
        assert_eq!(ProfileStore::hash_content(v2), store.entry("demo").unwrap().content_hash);
        assert_eq!(ProfileStore::hash_content(v2).len(), 64);

        // External edit bumps disk content but store still has revision 2 until reload.
        let external = "schema_version: 1\nid: demo\nkind: terminal\nname: External\n";
        fs::write(&path, external).unwrap();
        let changes = store.reload().unwrap();
        assert!(changes.iter().any(|c| c.id == "demo" && c.revision == 3));

        let conflict = store.save("demo", 2, "schema_version: 1\nid: demo\nkind: terminal\nname: Mine\n");
        assert!(matches!(conflict, Err(StoreError::RevisionConflict { expected_revision: 2, current_revision: 3, .. })));
        assert_eq!(fs::read_to_string(&path).unwrap(), external, "conflict must not overwrite newer disk content");

        // Saving with correct revision succeeds.
        let v4 = "schema_version: 1\nid: demo\nkind: terminal\nname: V4\n";
        assert_eq!(store.save("demo", 3, v4).unwrap(), 4);
        assert_eq!(fs::read_to_string(&path).unwrap(), v4);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn atomic_write_failure_keeps_original_intact() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("orig.yaml");
        let original = "schema_version: 1\nid: orig\nkind: terminal\n";
        fs::write(&path, original).unwrap();
        // Parent is a regular file: directory creation fails before any replacement.
        let bad_target = path.join("target.yaml");
        assert!(atomic_write(&bad_target, "broken").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn resolve_inherits_builtin_and_user_profile() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("child.yaml"),
            "schema_version: 1\nid: child\nkind: terminal\nextends: [local-bash]\nname: Custom Local\n",
        )
        .unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        let resolved = store.resolve("child").unwrap();
        assert_eq!(resolved.chain, vec!["local-bash", "child"]);
        assert_eq!(resolved.profile.display_name(), "Custom Local");
        assert!(matches!(
            resolved.profile.connection,
            Some(rabby_profile::ConnectionConfig::Local { .. })
        ));
        let _ = fs::remove_dir_all(dir);
    }

    const YAML_BASE: &str = r#"schema_version: 1
id: base-yaml
kind: terminal
name: Base YAML
connection:
  type: ssh
  host: example.com
  port: 22
  username: deploy
  auth:
    method: private_key
    private_keys:
      - ~/.ssh/id_ed25519
terminal:
  cwd: ~/projects/base
  scrollback_lines: 2000
quick_commands:
  - id: logs
    command: tail -f app.log
"#;

    #[test]
    fn profile_id_is_immutable_and_group_references_are_validated() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("global.yaml"),
            "schema_version: 1\nid: global\nkind: global\nprofiles:\n  groups:\n    work:\n      name: Work\n",
        )
        .unwrap();
        fs::write(
            dir.join("dev.yaml"),
            "schema_version: 1\nid: dev\nkind: terminal\nname: Dev\ngroup: work\nconnection:\n  type: local\n  shell:\n    preset: auto\n",
        )
        .unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        assert!(store.diagnostics("dev").unwrap().is_empty());

        // Changing the top-level id on save is rejected and nothing is written.
        let before = fs::read_to_string(dir.join("dev.yaml")).unwrap();
        let err = store
            .save(
                "dev",
                1,
                "schema_version: 1\nid: renamed\nkind: terminal\nname: Dev\nconnection:\n  type: local\n  shell:\n    preset: auto\n",
            )
            .unwrap_err();
        assert!(matches!(err, StoreError::Invalid(ref msg) if msg.contains("immutable")), "{err}");
        assert_eq!(fs::read_to_string(dir.join("dev.yaml")).unwrap(), before);

        // Creating a Profile whose document id differs from the target id fails.
        let err = store
            .create(
                "other",
                "schema_version: 1\nid: mismatch\nkind: terminal\nname: Other\nconnection:\n  type: local\n  shell:\n    preset: auto\n",
            )
            .unwrap_err();
        assert!(matches!(err, StoreError::Invalid(ref msg) if msg.contains("immutable")), "{err}");
        assert!(!dir.join("other.yaml").exists());

        // Unknown / virtual group references produce diagnostics on reload.
        fs::write(
            dir.join("bad-group.yaml"),
            "schema_version: 1\nid: bad-group\nkind: terminal\nname: Bad\ngroup: missing\nconnection:\n  type: local\n  shell:\n    preset: auto\n",
        )
        .unwrap();
        fs::write(
            dir.join("virtual-group.yaml"),
            "schema_version: 1\nid: virtual-group\nkind: terminal\nname: Virtual\ngroup: __builtin__\nconnection:\n  type: local\n  shell:\n    preset: auto\n",
        )
        .unwrap();
        store.reload().unwrap();
        assert!(store
            .diagnostics("bad-group")
            .unwrap()
            .iter()
            .any(|d| d.code == "profile.semantic.group_unknown"));
        assert!(store
            .diagnostics("virtual-group")
            .unwrap()
            .iter()
            .any(|d| d.code == "profile.semantic.group_virtual"));

        // Dotted ids are rejected by the shared id rule.
        assert!(store
            .create(
                "bad.id",
                "schema_version: 1\nid: bad.id\nkind: terminal\nname: Bad\nconnection:\n  type: local\n  shell:\n    preset: auto\n",
            )
            .is_err());
    }

    #[test]
    fn yaml_profile_is_discovered_validated_and_saved() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let yaml_path = dir.join("dev-server.yaml");
        fs::write(&yaml_path, YAML_BASE).unwrap();
        // `.yml` is also discovered.
        fs::write(
            dir.join("short.yml"),
            "schema_version: 1\nid: short-yml\nkind: terminal\n",
        )
        .unwrap();
        // Non-profile files (including legacy .toml) must be ignored even if
        // their content looks like a Profile.
        fs::write(
            dir.join("notes.txt"),
            "schema_version: 1\nid: notes\nkind: terminal\n",
        )
        .unwrap();
        fs::write(
            dir.join("legacy.toml"),
            "schema_version = 1\nid = \"toml-ignored\"\nkind = \"terminal\"\n",
        )
        .unwrap();

        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        let entry = store.entry("base-yaml").expect("yaml profile discovered");
        assert_eq!(entry.format, Format::Yaml);
        assert_eq!(entry.scope, ProfileScope::User);
        assert!(entry.diagnostics.is_empty(), "{:?}", entry.diagnostics);
        assert!(store.entry("short-yml").is_some(), ".yml files are Profiles");
        assert!(store.entry("notes").is_none(), ".txt files are not Profiles");
        assert!(store.entry("toml-ignored").is_none(), ".toml files are not Profiles");

        let doc = store.read_document("base-yaml").unwrap();
        assert_eq!(doc.format, "yaml");
        assert_eq!(doc.revision, 1);
        assert!(doc.path.ends_with("dev-server.yaml"));
        assert!(store.diagnostics("base-yaml").unwrap().is_empty());

        // Summary reflects kind/name from the typed YAML document.
        let summary = store
            .list_summaries()
            .into_iter()
            .find(|s| s.id == "base-yaml")
            .expect("summary");
        assert_eq!(summary.kind, "terminal");
        assert_eq!(summary.name, "Base YAML");
        assert_eq!(summary.diagnostic_error_count, 0);

        // Resolved typed model keeps YAML values.
        let resolved = store.resolve("base-yaml").unwrap();
        match resolved.profile.connection.unwrap() {
            rabby_profile::ConnectionConfig::Ssh { host, auth, .. } => {
                assert_eq!(host, "example.com");
                assert_eq!(auth.unwrap().method, rabby_profile::AuthMethod::PrivateKey);
            }
            other => panic!("unexpected connection: {other:?}"),
        }
        let term = resolved.profile.terminal.unwrap();
        assert_eq!(term.scrollback_lines, Some(2000));
        assert_eq!(resolved.profile.quick_commands.len(), 1);

        // Atomic save bumps the revision and re-parses.
        let updated = YAML_BASE.replace("Base YAML", "Saved YAML").replace("2000", "4000");
        let rev = store.save("base-yaml", 1, &updated).unwrap();
        assert_eq!(rev, 2);
        assert_eq!(fs::read_to_string(&yaml_path).unwrap(), updated);
        assert_eq!(store.entry("base-yaml").unwrap().format, Format::Yaml);
        assert_eq!(
            store.entry("base-yaml").unwrap().value.as_ref().unwrap()["terminal"]["scrollback_lines"],
            4000
        );
        assert_eq!(store.resolve("base-yaml").unwrap().profile.display_name(), "Saved YAML");

        // Stale revision is rejected without touching disk.
        let conflict = store.save("base-yaml", 1, "schema_version: 1\nid: base-yaml\nkind: terminal\n");
        assert!(matches!(conflict, Err(StoreError::RevisionConflict { expected_revision: 1, current_revision: 2, .. })));
        assert_eq!(fs::read_to_string(&yaml_path).unwrap(), updated);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn yaml_profile_diagnostics_point_to_yaml_lines() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("broken.yaml"),
            "schema_version: 1\nid: broken\nkind: terminal\n\nconnection:\n  type: ssh\n  host: example.com\n  port: 70000\n",
        )
        .unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        assert!(store.entry("broken").is_some(), "invalid profile is still listed");
        let diags = store.diagnostics("broken").unwrap();
        let port = diags.iter().find(|d| d.pointer == "/connection/port").expect("port diag");
        assert_eq!(port.file, dir.join("broken.yaml").to_string_lossy());
        assert_eq!(port.start_line, 8);
        assert_eq!(port.start_column, 9);
        assert!(port.code == "profile.schema.port_range" || port.code == "profile.schema.invalid_value");

        // Syntax errors in YAML are reported as L1 diagnostics with a range.
        let dir2 = temp_dir();
        fs::create_dir_all(&dir2).unwrap();
        fs::write(dir2.join("syntax.yaml"), "id: bad\nconnection: [\nport: 1\n").unwrap();
        let store2 = ProfileStore::with_dirs(vec![(dir2.clone(), ProfileScope::User)]);
        // Unparseable file has no id -> not listed, but reload succeeds.
        assert!(store2.list_summaries().iter().all(|s| s.id != "bad"));
        let _ = fs::remove_dir_all(dir2);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn yaml_profile_extends_yaml_profile_across_files() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("base.yaml"), YAML_BASE).unwrap();
        fs::write(
            dir.join("child.yaml"),
            "schema_version: 1\nid: child\nkind: terminal\nextends: [base-yaml]\nname: Child YAML\nterminal:\n  scrollback_lines: 500\n",
        )
        .unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        let resolved = store.resolve("child").unwrap();
        assert_eq!(resolved.chain, vec!["base-yaml", "child"]);
        let p = resolved.profile;
        assert_eq!(p.display_name(), "Child YAML");
        let term = p.terminal.unwrap();
        assert_eq!(term.cwd.as_deref(), Some("~/projects/base"));
        assert_eq!(term.scrollback_lines, Some(500));
        assert_eq!(p.quick_commands.len(), 1);
        assert!(matches!(p.connection, Some(rabby_profile::ConnectionConfig::Ssh { .. })));
        // Field origins point back to the file that defined them.
        assert!(resolved.sources.get("/connection/host").unwrap().ends_with("base.yaml"));
        assert!(resolved
            .sources
            .get("/terminal/scrollback_lines")
            .unwrap()
            .ends_with("child.yaml"));

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn yaml_profile_hot_reload_via_watcher() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]));
        let (tx, rx) = mpsc::channel();
        let _watcher = store.clone().watch(tx).expect("watcher");

        // Create a new YAML Profile on disk after the watcher started.
        let path = dir.join("hot.yaml");
        fs::write(
            &path,
            "schema_version: 1\nid: hot\nkind: terminal\nname: Hot V1\n",
        )
        .unwrap();
        let changes = recv_until(&rx, Duration::from_secs(8), |c| c.iter().any(|x| x.id == "hot"))
            .expect("watcher reports new YAML profile");
        let first = changes.iter().find(|c| c.id == "hot").unwrap().clone();
        assert_eq!(first.revision, 1);

        // Modify it: revision increments and content is re-parsed.
        fs::write(
            &path,
            "schema_version: 1\nid: hot\nkind: terminal\nname: Hot V2\nterminal:\n  scrollback_lines: 1234\n",
        )
        .unwrap();
        let changes = recv_until(&rx, Duration::from_secs(8), |c| {
            c.iter().any(|x| x.id == "hot" && x.revision == 2)
        })
        .expect("watcher reports YAML modification");
        assert!(changes.iter().any(|c| c.id == "hot" && c.revision == 2));
        let entry = store.entry("hot").unwrap();
        assert_eq!(entry.format, Format::Yaml);
        assert_eq!(entry.revision, 2);
        assert_eq!(
            entries_name(&entry),
            "Hot V2".to_string(),
            "reloaded content must reflect the edited YAML"
        );
        assert_eq!(store.resolve("hot").unwrap().profile.terminal.unwrap().scrollback_lines, Some(1234));
        let _ = fs::remove_dir_all(dir);
    }

    fn entries_name(entry: &ProfileEntry) -> String {
        entry.value.as_ref().and_then(|v| v.get("name")).and_then(|v| v.as_str()).unwrap_or("").to_string()
    }

    #[test]
    fn registry_aware_diagnostics_cover_missing_extends_and_cycles() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("ok-child.yaml"),
            "schema_version: 1\nid: ok-child\nkind: terminal\nextends: [local-bash]\nname: OK\n",
        )
        .unwrap();
        fs::write(
            dir.join("missing-child.yaml"),
            "schema_version: 1\nid: missing-child\nkind: terminal\nextends: [no-such-base]\n",
        )
        .unwrap();
        fs::write(
            dir.join("a.yaml"),
            "schema_version: 1\nid: a\nkind: terminal\nextends: [b]\n",
        )
        .unwrap();
        fs::write(
            dir.join("b.yaml"),
            "schema_version: 1\nid: b\nkind: terminal\nextends: [a]\n",
        )
        .unwrap();
        // Same-scope duplicate id (two files in one directory).
        fs::write(dir.join("dup1.yaml"), "schema_version: 1\nid: dup\nkind: terminal\nname: First\n")
            .unwrap();
        fs::write(dir.join("dup2.yaml"), "schema_version: 1\nid: dup\nkind: terminal\nname: Second\n")
            .unwrap();

        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        // Valid built-in extends target resolves without diagnostics.
        assert!(store.diagnostics("ok-child").unwrap().is_empty());
        // Missing target is reported and points at the extends entry.
        let missing = store.diagnostics("missing-child").unwrap();
        assert!(
            missing.iter().any(|d| d.code == "profile.semantic.extends_missing"
                && d.pointer.starts_with("/extends")),
            "missing extends diagnostics: {missing:?}"
        );
        // Cycle is reported on both members.
        for id in ["a", "b"] {
            let diags = store.diagnostics(id).unwrap();
            assert!(
                diags.iter().any(|d| d.code == "profile.semantic.extends_cycle"),
                "{id} cycle diagnostics: {diags:?}"
            );
            // Resolution fails cleanly rather than panicking.
            assert!(store.resolve(id).is_err());
        }
        // Duplicate id within the same scope is flagged; higher-priority winner stays listed.
        let dup_diags = store.diagnostics("dup").unwrap();
        assert!(
            dup_diags.iter().any(|d| d.code == "profile.semantic.duplicate_id"),
            "duplicate diagnostics: {dup_diags:?}"
        );
        assert_eq!(store.resolve("dup").unwrap().profile.display_name(), "Second");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn inherited_semantic_error_is_attributed_to_defining_file_and_line() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        // Base YAML: ssh port 0 on line 8 (schema-valid u16, L3 semantic error).
        let base_path = dir.join("base-bad.yaml");
        fs::write(
            &base_path,
            "schema_version: 1\nid: base-bad\nkind: terminal\n\nconnection:\n  type: ssh\n  host: example.com\n  port: 0\n",
        )
        .unwrap();
        let child_path = dir.join("child.yaml");
        fs::write(
            &child_path,
            "schema_version: 1\nid: child\nkind: terminal\nextends: [base-bad]\nname: Child\n",
        )
        .unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        let base_diags = store.diagnostics("base-bad").unwrap();
        assert!(base_diags.iter().any(|d| d.code == "profile.semantic.port_range"));
        let child_diags = store.diagnostics("child").unwrap();
        let inherited = child_diags
            .iter()
            .find(|d| d.code == "profile.semantic.port_range")
            .expect("child validate must surface inherited error");
        assert_eq!(inherited.file, base_path.to_string_lossy());
        assert_eq!(inherited.pointer, "/connection/port");
        assert_eq!(inherited.start_line, 8);
        assert!(inherited.start_column > 1);
        // The child's own file is only the origin for its own fields.
        let resolved = store.resolve("child").unwrap();
        assert_eq!(
            resolved.origin_of("/connection/port"),
            Some(base_path.to_string_lossy().as_ref())
        );
        assert_eq!(
            resolved.origin_of("/name"),
            Some(child_path.to_string_lossy().as_ref())
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn multi_level_yaml_extends_tracks_winning_sources() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("base.yaml"),
            r#"schema_version: 1
id: base-ml
kind: terminal
name: Base
terminal:
  cwd: /base
  scrollback_lines: 2000
quick_commands:
  - id: logs
    command: tail base.log
"#,
        )
        .unwrap();
        fs::write(
            dir.join("mid.yaml"),
            r#"schema_version: 1
id: mid-ml
kind: terminal
extends: [base-ml]
name: Mid
terminal:
  cwd: /mid
quick_commands:
  - id: logs
    command: tail mid.log
  - id: deploy
    command: ./deploy-mid.sh
"#,
        )
        .unwrap();
        fs::write(
            dir.join("child.yaml"),
            r#"schema_version: 1
id: child-ml
kind: terminal
extends: [mid-ml]
name: Child
quick_commands:
  - id: logs
    command: tail child.log
"#,
        )
        .unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        let resolved = store.resolve("child-ml").unwrap();
        assert_eq!(resolved.chain, vec!["base-ml", "mid-ml", "child-ml"]);
        let p = &resolved.profile;
        assert_eq!(p.display_name(), "Child");
        let term = p.terminal.as_ref().unwrap();
        assert_eq!(term.cwd.as_deref(), Some("/mid"));
        assert_eq!(term.scrollback_lines, Some(2000));
        let ids: Vec<&str> = p.quick_commands.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(ids, vec!["logs", "deploy"]);
        assert_eq!(p.quick_commands[0].command, "tail child.log");
        assert_eq!(p.quick_commands[1].command, "./deploy-mid.sh");
        // Sources for winning values (multi-level YAML by-id merge).
        let base_file = dir.join("base.yaml").to_string_lossy().into_owned();
        let mid_file = dir.join("mid.yaml").to_string_lossy().into_owned();
        let child_file = dir.join("child.yaml").to_string_lossy().into_owned();
        assert_eq!(resolved.sources.get("/terminal/cwd").cloned(), Some(mid_file.clone()));
        assert_eq!(
            resolved.sources.get("/terminal/scrollback_lines").cloned(),
            Some(base_file.clone())
        );
        assert_eq!(resolved.sources.get("/name").cloned(), Some(child_file.clone()));
        assert_eq!(
            resolved.sources.get("/quick_commands/0/command").cloned(),
            Some(child_file)
        );
        assert_eq!(
            resolved.sources.get("/quick_commands/1/command").cloned(),
            Some(mid_file)
        );
        assert_eq!(
            resolved.sources.get("/quick_commands/1/id").cloned(),
            Some(store.resolve("mid-ml").unwrap().sources["/quick_commands/1/id"].clone())
        );
        assert!(store.diagnostics("child-ml").unwrap().is_empty());
        // Builtin helper exposes the built-in ids for import conflict checks.
        let builtins = builtin_profile_ids();
        assert!(builtins.contains(&"global".to_string()));
        assert!(builtins.contains(&"local-bash".to_string()));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn custom_icons_load_only_safe_svgs_from_profile_icons_dir() {
        let dir = temp_dir();
        let icons = dir.join("icons");
        fs::create_dir_all(&icons).unwrap();
        let safe = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2 2h12v12H2z" fill="none" stroke="black"/></svg>"#;
        fs::write(icons.join("logo.svg"), safe).unwrap();
        fs::write(icons.join("script.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#).unwrap();
        fs::write(icons.join("handler.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg" onload = "x()"><path d="M0 0"/></svg>"#).unwrap();
        fs::write(icons.join("external.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="file:///c:/secret.png"/></svg>"#).unwrap();
        fs::write(icons.join("huge.svg"), format!("<svg>{}</svg>", "x".repeat(70 * 1024))).unwrap();
        // A sibling outside `icons/` must never be reachable through the name.
        fs::write(dir.join("outside.svg"), safe).unwrap();

        for (id, icon) in [
            ("custom-ok", "custom:logo"),
            ("custom-missing", "custom:missing"),
            ("custom-traversal", "custom:../outside"),
            ("custom-script", "custom:script"),
            ("custom-handler", "custom:handler"),
            ("custom-external", "custom:external"),
            ("custom-huge", "custom:huge"),
            ("semantic", "ubuntu"),
        ] {
            fs::write(
                dir.join(format!("{id}.yaml")),
                format!("schema_version: 1\nid: {id}\nkind: terminal\nicon: {icon}\n"),
            )
            .unwrap();
        }
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);

        assert_eq!(store.read_document("custom-ok").unwrap().icon_svg.as_deref(), Some(safe));
        for rejected in [
            "custom-missing",
            "custom-traversal",
            "custom-script",
            "custom-handler",
            "custom-external",
            "custom-huge",
            "semantic",
        ] {
            assert!(
                store.read_document(rejected).unwrap().icon_svg.is_none(),
                "expected no icon_svg for {rejected}"
            );
        }

        // Direct safety checks.
        assert!(is_safe_svg(safe));
        assert!(!is_safe_svg("<script>alert(1)</script>"));
        assert!(!is_safe_svg(r#"<svg><a xlink:href="https://evil">x</a></svg>"#));
        assert!(!is_safe_svg(r#"<svg><style>body{}</style></svg>"#));
        assert!(!is_safe_svg(r#"<svg><path style="fill:red"/></svg>"#));
        assert!(!is_safe_svg(r#"<svg><!DOCTYPE svg><path/></svg>"#));
        assert!(!is_safe_svg(r#"<svg><path fill="url(#x)"/></svg>"#));
        assert!(!is_safe_svg("<svg><path/></svg><svg></svg>"));
        assert!(is_valid_custom_icon_name("logo-1_a"));
        assert!(!is_valid_custom_icon_name(""));
        assert!(!is_valid_custom_icon_name("../evil"));
        assert!(!is_valid_custom_icon_name("a/b"));
        assert!(!is_valid_custom_icon_name(&"x".repeat(65)));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn builtin_templates_are_comment_free_and_validate() {
        for (filename, content) in BUILTIN_PROFILES {
            assert!(
                !content.lines().any(|line| line.trim_start().starts_with('#')),
                "builtin {filename} must not contain YAML comment lines"
            );
            let parsed = rabby_profile::parse::parse(content, Format::Yaml, filename)
                .unwrap_or_else(|e| panic!("builtin {filename} failed to parse: {e:?}"));
            let (_, diagnostics) = validate_value(
                &parsed.value,
                &parsed.spans,
                filename,
                &rabby_profile::SemanticContext::default(),
            );
            let errors: Vec<_> = diagnostics
                .iter()
                .filter(|d| d.severity == "error")
                .collect();
            assert!(
                errors.is_empty(),
                "builtin {filename} has validation errors: {errors:?}"
            );
        }
    }

    #[test]
    fn builtin_quick_commands_profile_is_listed_and_overrideable() {
        let store = ProfileStore::with_dirs(Vec::new());
        let doc = store
            .read_document("quick-commands")
            .expect("builtin quick-commands profile");
        assert!(doc.content.contains("kind: quick-commands"), "{}", doc.content);
        assert!(doc.content.contains("id: quick-commands"), "{}", doc.content);
        let summary = store
            .list_summaries()
            .into_iter()
            .find(|summary| summary.id == "quick-commands")
            .expect("quick-commands summary");
        assert_eq!(summary.kind, "quick-commands");
        // The builtin is read-only until materialized as a user override.
        let err = store
            .save("quick-commands", doc.revision, &doc.content)
            .expect_err("builtin must be read-only");
        assert!(matches!(err, StoreError::BuiltinReadOnly { .. }), "{err:?}");

        let dir = temp_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        let override_content = doc
            .content
            .replace("enabled: true", "enabled: false")
            .replace("default_group: default", "default_group: default");
        assert_eq!(store.create("quick-commands", &override_content).unwrap(), 1);
        let created = store.read_document("quick-commands").unwrap();
        assert!(created.content.contains("enabled: false"));
        let updated = created.content.replace("enabled: false", "enabled: true");
        assert_eq!(store.save("quick-commands", created.revision, &updated).unwrap(), 2);
        assert!(store.read_document("quick-commands").unwrap().content.contains("enabled: true"));
        store.delete("quick-commands").unwrap();
        store.reload().unwrap();
        assert!(store
            .read_document("quick-commands")
            .unwrap()
            .path
            .starts_with("builtin://"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn save_preserves_comments_and_formatting_verbatim() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("commented.yaml");
        let original = "# ============================================================================\n# user header comment\n# ============================================================================\nschema_version: 1\nid: commented\nkind: terminal\nname: Before # inline comment\n# section comment\nconnection:\n  type: local # connection comment\n  shell:\n    preset: auto\n";
        fs::write(&path, original).unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        assert_eq!(store.read_document("commented").unwrap().revision, 1);
        let updated = original.replace("name: Before", "name: After");
        let rev = store.save("commented", 1, &updated).unwrap();
        assert_eq!(rev, 2);
        assert_eq!(fs::read_to_string(&path).unwrap(), updated);
        assert_eq!(store.read_document("commented").unwrap().content, updated);
        // Comments are still there in the stored document.
        let content = store.read_document("commented").unwrap().content;
        for comment in [
            "# user header comment",
            "# section comment",
            "# inline comment",
            "# connection comment",
        ] {
            assert!(content.contains(comment), "missing {comment} in saved content");
        }
        let _ = fs::remove_dir_all(dir);
    }

    fn fake_auto_ssh(id: &str, name: &str) -> rabby_profile_detect::AutoProfile {
        let content = format!(
            "schema_version: 1\nid: {id}\nkind: terminal\nname: \"{name}\"\nconnection:\n  type: ssh\n  host: example.com\n  username: dev\n  auth:\n    method: agent\n  known_hosts:\n    policy: accept-new\n"
        );
        rabby_profile_detect::AutoProfile {
            id: id.to_string(),
            name: name.to_string(),
            origin: rabby_profile_detect::AutoOrigin::SshConfig,
            content,
        }
    }

    fn store_with_auto(
        dir: &Path,
        profiles: Vec<rabby_profile_detect::AutoProfile>,
    ) -> ProfileStore {
        ProfileStore::with_dirs(vec![(dir.to_path_buf(), ProfileScope::User)]).with_auto_detector(
            Arc::new(move || profiles.clone()),
        )
    }

    #[test]
    fn auto_profiles_are_listed_read_resolved_and_read_only() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let store = store_with_auto(&dir, vec![fake_auto_ssh("auto-ssh-dev", "dev (dev@example.com)")]);

        let summaries = store.list_summaries();
        let auto = summaries.iter().find(|s| s.id == "auto-ssh-dev").expect("auto profile listed");
        assert!(auto.auto);
        assert_eq!(auto.name, "dev (dev@example.com)");
        assert_eq!(auto.kind, "terminal");
        assert!(summaries.iter().any(|s| s.id == "global" && !s.auto));
        assert!(summaries.iter().any(|s| s.id == "local-bash" && !s.auto));

        let entry = store.entry("auto-ssh-dev").unwrap();
        assert_eq!(entry.scope, ProfileScope::Auto);
        assert_eq!(entry.revision, 1);

        let doc = store.read_document("auto-ssh-dev").unwrap();
        assert_eq!(doc.path, "auto://auto-ssh-dev");
        assert_eq!(doc.format, "yaml");
        assert_eq!(doc.revision, 1);
        assert!(doc.content.contains("host: example.com"));
        assert!(store.diagnostics("auto-ssh-dev").unwrap().is_empty());

        let resolved = store.resolve("auto-ssh-dev").unwrap();
        assert_eq!(resolved.profile.id, "auto-ssh-dev");
        match resolved.profile.connection {
            Some(rabby_profile::ConnectionConfig::Ssh { host, username, .. }) => {
                assert_eq!(host, "example.com");
                assert_eq!(username.as_deref(), Some("dev"));
            }
            other => panic!("unexpected connection: {other:?}"),
        }

        // Editing an auto-detected Profile is rejected as read-only.
        let err = store.save("auto-ssh-dev", 1, &fake_auto_ssh("auto-ssh-dev", "x").content).unwrap_err();
        assert!(matches!(err, StoreError::BuiltinReadOnly { ref id } if id == "auto-ssh-dev"));
        assert!(err.to_string().contains("read-only"));
        assert!(!builtin_profile_ids().contains(&"auto-ssh-dev".to_string()));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn explicit_user_profile_with_same_id_overrides_auto_profile() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let user_yaml = "schema_version: 1\nid: auto-ssh-dev\nkind: terminal\nname: User Override\nconnection:\n  type: ssh\n  host: user.example.com\n  auth:\n    method: agent\n";
        fs::write(dir.join("auto-ssh-dev.yaml"), user_yaml).unwrap();
        let store = store_with_auto(&dir, vec![fake_auto_ssh("auto-ssh-dev", "Auto Name")]);

        let matching: Vec<_> = store.list_summaries().into_iter().filter(|s| s.id == "auto-ssh-dev").collect();
        assert_eq!(matching.len(), 1, "auto entry must be hidden by the user Profile");
        assert!(!matching[0].auto);
        assert_eq!(matching[0].name, "User Override");
        let doc = store.read_document("auto-ssh-dev").unwrap();
        assert!(doc.path.ends_with("auto-ssh-dev.yaml"));
        assert!(doc.content.contains("user.example.com"));
        assert_eq!(store.entry("auto-ssh-dev").unwrap().scope, ProfileScope::User);

        let v2 = "schema_version: 1\nid: auto-ssh-dev\nkind: terminal\nname: User Override v2\n";
        assert_eq!(store.save("auto-ssh-dev", 1, v2).unwrap(), 2);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn auto_detector_results_are_cached_until_invalidated() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]).with_auto_detector(
            Arc::new(move || {
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                vec![fake_auto_ssh("auto-ssh-cached", "Cached")]
            }),
        );
        assert!(store.list_summaries().iter().any(|s| s.id == "auto-ssh-cached"));
        assert!(store.read_document("auto-ssh-cached").is_ok());
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        store.invalidate_auto_cache();
        assert!(store.list_summaries().iter().any(|s| s.id == "auto-ssh-cached"));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn invalid_or_duplicate_auto_profiles_are_skipped_silently() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let bad = rabby_profile_detect::AutoProfile {
            id: "auto-bad".into(),
            name: "Bad".into(),
            origin: rabby_profile_detect::AutoOrigin::Shell,
            content: "not: [valid yaml".into(),
        };
        let invalid_schema = rabby_profile_detect::AutoProfile {
            id: "auto-invalid-schema".into(),
            name: "Invalid".into(),
            origin: rabby_profile_detect::AutoOrigin::Shell,
            content: "schema_version: 1\nid: auto-invalid-schema\nkind: terminal\nconnection:\n  type: ssh\n".into(),
        };
        let store = store_with_auto(
            &dir,
            vec![
                bad,
                invalid_schema,
                fake_auto_ssh("auto-ssh-dup", "First"),
                fake_auto_ssh("auto-ssh-dup", "Second"),
                fake_auto_ssh("auto-ssh-ok", "OK"),
            ],
        );
        let summaries = store.list_summaries();
        assert!(!summaries.iter().any(|s| s.id == "auto-bad"));
        assert!(!summaries.iter().any(|s| s.id == "auto-invalid-schema"));
        let dup: Vec<_> = summaries.iter().filter(|s| s.id == "auto-ssh-dup").collect();
        assert_eq!(dup.len(), 1);
        assert_eq!(dup[0].name, "First");
        assert!(summaries.iter().any(|s| s.id == "auto-ssh-ok"));
        assert!(store.read_document("auto-bad").is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn auto_profile_resolves_directly_and_unknown_save_is_not_found() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let store = store_with_auto(&dir, vec![fake_auto_ssh("auto-ssh-base", "Base")]);
        let resolved = store.resolve("auto-ssh-base").unwrap();
        assert_eq!(resolved.chain, vec!["auto-ssh-base"]);
        assert_eq!(resolved.profile.display_name(), "Base");
        match resolved.profile.connection {
            Some(rabby_profile::ConnectionConfig::Ssh { host, .. }) => assert_eq!(host, "example.com"),
            other => panic!("unexpected connection: {other:?}"),
        }
        assert!(matches!(store.save("no-such-id", 0, "x"), Err(StoreError::NotFound { .. })));
        let _ = fs::remove_dir_all(dir);
    }

    fn recv_until(
        rx: &mpsc::Receiver<Vec<WatchChange>>,
        timeout: Duration,
        mut pred: impl FnMut(&[WatchChange]) -> bool,
    ) -> Option<Vec<WatchChange>> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let remaining = deadline.checked_duration_since(std::time::Instant::now())?;
            match rx.recv_timeout(remaining) {
                Ok(changes) if pred(&changes) => return Some(changes),
                Ok(_) => continue,
                Err(_) => return None,
            }
        }
    }
}
