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
    panic::{catch_unwind, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Condvar, Mutex, RwLock,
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
pub const WATCH_DEBOUNCE_MS: u64 = 150;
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
    /// A background detector run is in flight (at most one at a time).
    refreshing: bool,
    /// Incremented whenever a refresh completes; lets a spawned background
    /// run skip itself when another refresh already completed while it waited
    /// for the detector lock.
    generation: u64,
}

struct AutoCacheInner {
    detector: AutoProfileDetector,
    ttl: Duration,
    state: Mutex<AutoCacheState>,
    idle: Condvar,
    refresh_lock: Mutex<()>,
}

/// Stale-while-revalidate cache for dynamic auto-detection.
///
/// Lookups never run the detector under the state lock and never wait for a
/// slow detector (e.g. `wsl.exe --list`, worst case 5s): the previous snapshot
/// is returned immediately and a single background thread refreshes it.
/// Explicit `refresh_blocking` is reserved for deterministic tests and manual
/// refresh paths.
struct AutoCache {
    inner: Arc<AutoCacheInner>,
}

impl AutoCache {
    fn new(detector: AutoProfileDetector) -> Self {
        Self {
            inner: Arc::new(AutoCacheInner {
                detector,
                ttl: AUTO_CACHE_TTL,
                state: Mutex::new(AutoCacheState {
                    fetched_at: None,
                    entries: BTreeMap::new(),
                    refreshing: false,
                    generation: 0,
                }),
                idle: Condvar::new(),
                refresh_lock: Mutex::new(()),
            }),
        }
    }

    /// Return the cached snapshot and schedule a background refresh when it
    /// is stale or has never been fetched. Never blocks on the detector.
    fn entries(&self) -> BTreeMap<String, ProfileEntry> {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        let fresh = state
            .fetched_at
            .map(|at| at.elapsed() < self.inner.ttl)
            .unwrap_or(false);
        let mut spawn = false;
        if !fresh && !state.refreshing {
            state.refreshing = true;
            spawn = true;
        }
        let entries = state.entries.clone();
        let generation = state.generation;
        drop(state);
        if spawn {
            let inner = Arc::clone(&self.inner);
            thread::spawn(move || inner.run_background_refresh(generation));
        }
        entries
    }

    /// Run the detector synchronously (outside any state lock) and publish a
    /// fresh snapshot. Used for the initial fast-only snapshot and tests/manual
    /// refresh; never run this for slow WSL detection on a startup path.
    fn refresh_blocking(&self) -> BTreeMap<String, ProfileEntry> {
        let _guard = self
            .inner
            .refresh_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let profiles = (self.inner.detector)();
        let entries = build_auto_entries(profiles);
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.entries = entries;
        state.fetched_at = Some(Instant::now());
        state.refreshing = false;
        state.generation = state.generation.wrapping_add(1);
        let out = state.entries.clone();
        drop(state);
        self.inner.idle.notify_all();
        out
    }

    /// Keep the previous snapshot as a stale value until the next refresh
    /// completes (stale-while-revalidate); a subsequent lookup schedules the
    /// background refresh.
    fn invalidate(&self) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.fetched_at = None;
    }

    #[cfg(test)]
    fn wait_for_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if !state.refreshing && state.fetched_at.is_some() {
                return true;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (guard, wait) = self
                .inner
                .idle
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if wait.timed_out() {
                return !state.refreshing && state.fetched_at.is_some();
            }
        }
    }
}

impl AutoCacheInner {
    fn run_background_refresh(self: Arc<Self>, generation_at_spawn: u64) {
        let _guard = self
            .refresh_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let fresh = state
                .fetched_at
                .map(|at| at.elapsed() < self.ttl)
                .unwrap_or(false);
            if state.generation != generation_at_spawn && fresh {
                // Another refresh (e.g. explicit blocking refresh) completed
                // while this thread waited; don't run the detector twice.
                drop(state);
                self.idle.notify_all();
                return;
            }
        }
        // Never hold the state lock while running detectors (WSL can take
        // seconds or hang until its subprocess timeout).
        let result = catch_unwind(AssertUnwindSafe(|| (self.detector)()));
        let now = Instant::now();
        match result {
            Ok(profiles) => {
                let entries = build_auto_entries(profiles);
                let count = entries.len();
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                state.entries = entries;
                state.fetched_at = Some(now);
                state.refreshing = false;
                state.generation = state.generation.wrapping_add(1);
                drop(state);
                tracing::debug!(count, "auto-detected Profiles refreshed");
                self.idle.notify_all();
            }
            Err(_) => {
                tracing::warn!("auto-detection panicked; keeping previous cache");
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                state.fetched_at = Some(now);
                state.refreshing = false;
                state.generation = state.generation.wrapping_add(1);
                drop(state);
                self.idle.notify_all();
            }
        }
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
    /// Fast detectors (shell / ssh config / serial); safe to prime at startup.
    auto: Option<AutoCache>,
    /// Deferred WSL detector: never awaited on startup or lookup paths; runs
    /// in a background thread and only publishes profiles once it finishes.
    wsl_auto: Option<AutoCache>,
}

impl ProfileStore {
    /// Create a store with built-in, user, project and optional extra directories.
    ///
    /// The fast auto detectors are primed synchronously (filesystem/registry
    /// only). WSL detection is never awaited here: it is deferred to a
    /// background refresh so a slow or hung `wsl.exe` cannot delay Core startup
    /// or profile list responses (docs/05 §5.2, docs/03 §6.7).
    pub fn new(extra_dirs: Vec<PathBuf>) -> Self {
        let mut dirs = Vec::new();
        dirs.push((rabby_paths::profiles_dir(), ProfileScope::User));
        dirs.push((PathBuf::from(PROJECT_PROFILES_DIR), ProfileScope::Project));
        for dir in extra_dirs {
            dirs.push((dir, ProfileScope::Extra));
        }
        let auto = AutoCache::new(Arc::new(rabby_profile_detect::detect_all_without_wsl));
        auto.refresh_blocking();
        let wsl_auto = AutoCache::new(Arc::new(rabby_profile_detect::detect_wsl_profiles));
        let store = Self {
            dirs,
            entries: RwLock::new(BTreeMap::new()),
            reported_oversized: Mutex::new(Vec::new()),
            auto: Some(auto),
            wsl_auto: Some(wsl_auto),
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
            wsl_auto: None,
        };
        store.reload().expect("initial profile discovery must not fail");
        store
    }

    /// Enable dynamic auto-detection with a custom detector (real detectors
    /// are installed by [`Self::new`]; tests inject fake ones). Detection runs
    /// in the background on first lookup; call [`Self::refresh_auto_blocking`]
    /// when a test needs deterministic results immediately.
    pub fn with_auto_detector(mut self, detector: AutoProfileDetector) -> Self {
        self.auto = Some(AutoCache::new(detector));
        self
    }

    /// Install a custom deferred WSL detector (tests inject a slow/hung fake
    /// to prove startup and lookups never await it).
    pub fn with_wsl_detector(mut self, detector: AutoProfileDetector) -> Self {
        self.wsl_auto = Some(AutoCache::new(detector));
        self
    }

    /// Run the fast auto detectors synchronously and replace the cache.
    pub fn refresh_auto_blocking(&self) {
        if let Some(auto) = &self.auto {
            auto.refresh_blocking();
        }
    }

    /// Run the deferred WSL detector synchronously (tests/manual refresh only;
    /// never call on startup paths).
    pub fn refresh_wsl_blocking(&self) {
        if let Some(wsl) = &self.wsl_auto {
            wsl.refresh_blocking();
        }
    }

    /// Drop cached auto-detection results. Fast results are refreshed
    /// synchronously (cheap); WSL is marked stale so the next lookup schedules
    /// a background probe instead of blocking the caller.
    pub fn invalidate_auto_cache(&self) {
        if let Some(auto) = &self.auto {
            auto.invalidate();
            auto.refresh_blocking();
        }
        if let Some(wsl) = &self.wsl_auto {
            wsl.invalidate();
        }
    }

    #[cfg(test)]
    fn wait_for_auto_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let fast_ok = self
            .auto
            .as_ref()
            .map(|auto| auto.wait_for_idle(deadline.saturating_duration_since(Instant::now())))
            .unwrap_or(true);
        if !fast_ok {
            return false;
        }
        self.wsl_auto
            .as_ref()
            .map(|wsl| wsl.wait_for_idle(deadline.saturating_duration_since(Instant::now())))
            .unwrap_or(true)
    }

    fn auto_entries(&self) -> BTreeMap<String, ProfileEntry> {
        let mut entries = self.auto.as_ref().map(AutoCache::entries).unwrap_or_default();
        if let Some(wsl) = &self.wsl_auto {
            for (id, entry) in wsl.entries() {
                // Local/shell/ssh/serial detections win on the unlikely id clash.
                entries.entry(id).or_insert(entry);
            }
        }
        entries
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
mod tests;
