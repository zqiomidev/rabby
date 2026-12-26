//! Core plugin manager: discovery, global.yaml grants, external process and
//! in-Core WASM plugin lifecycle, declarative contributions and audit summaries
//! (docs/10 §6, §6.4, §6.5, §8).

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dotterm_plugin::{
    discover_plugins, DiscoveryOptions, DiscoveredPlugin, PermissionSet, PluginHostOptions,
    PluginProcess, RuntimeKind,
};
use dotterm_protocol::{
    is_valid_plugin_id, PluginActionResult, PluginAuditEntry, PluginContributions, PluginKind,
    PluginRuntimeState, PluginStatus, PLUGIN_API_MAJOR,
};
use dotterm_profile::{parse_plugins_strict, GlobalPluginsConfig};
use dotterm_profile_store::ProfileStore;
use sha2::Digest as _;

use crate::wasm_plugins::{WasmActionError, WasmActionOutcome, WasmRuntime};

/// Maximum audit entries kept per Core instance (metadata only).
pub const MAX_AUDIT_ENTRIES: usize = 256;
const MAX_AUDIT_DETAIL_BYTES: usize = 200;
const WASM_ACTION_REQUEST_ID_PREFIX: &str = "wasm";

struct Registry {
    discovered: Vec<DiscoveredPlugin>,
    processes: HashMap<String, PluginProcess>,
    process_digests: HashMap<String, String>,
    /// Loaded WASM module digest per plugin id (detects hot reload).
    wasm_digests: HashMap<String, String>,
    /// Last WASM load/trap diagnostic per plugin id (plugin enters Failed state).
    wasm_errors: HashMap<String, String>,
    audit: VecDeque<PluginAuditEntry>,
}

/// Resolved plugin access for permission checks (recomputed per request so
/// revoking grants in `global.yaml` takes effect immediately).
#[derive(Debug, Clone)]
pub struct PluginAccess {
    pub plugin_id: String,
    pub manifest: dotterm_plugin::PluginManifest,
    pub digest: String,
    pub enabled: bool,
    pub permissions: PermissionSet,
}

impl PluginAccess {
    pub fn may_operate(&self, operation: &str) -> bool {
        self.enabled && self.permissions.may_call(operation)
    }

    pub fn may_subscribe(&self, event: &str) -> bool {
        self.enabled && self.permissions.may_subscribe(event)
    }
}

pub struct PluginManager {
    dirs: Vec<PathBuf>,
    discovery_options: DiscoveryOptions,
    host_options: PluginHostOptions,
    socket: Option<String>,
    wasm: WasmRuntime,
    registry: Mutex<Registry>,
}

impl PluginManager {
    /// Create a manager and perform initial read-only discovery. Enabled
    /// external processes and WASM modules are loaded by [`PluginManager::reload`].
    pub fn new(
        dirs: Vec<PathBuf>,
        host_options: PluginHostOptions,
        socket: Option<String>,
    ) -> Arc<Self> {
        let discovery_options = DiscoveryOptions::default();
        let discovered = discover_plugins(&dirs, &discovery_options);
        Arc::new(Self {
            dirs,
            discovery_options,
            host_options,
            socket,
            wasm: WasmRuntime::new(),
            registry: Mutex::new(Registry {
                discovered,
                processes: HashMap::new(),
                process_digests: HashMap::new(),
                wasm_digests: HashMap::new(),
                wasm_errors: HashMap::new(),
                audit: VecDeque::new(),
            }),
        })
    }

    /// Re-scan plugin directories, recompute effective grants from `global.yaml`
    /// and start/stop external plugin processes / load/unload WASM modules.
    /// Never fails Core startup; per-plugin problems are diagnostics/state only.
    pub async fn reload(&self, store: &ProfileStore) {
        let discovered = discover_plugins(&self.dirs, &self.discovery_options);
        let config = plugins_config(store);
        let mut to_stop: Vec<PluginProcess> = Vec::new();
        let mut to_load_wasm: Vec<(String, PathBuf, String, dotterm_plugin::WasmRuntimeSpec)> =
            Vec::new();
        {
            let mut reg = self.registry.lock().expect("plugin registry lock");
            reg.discovered = discovered;
            let mut desired_external: BTreeMap<String, (dotterm_plugin::PluginManifest, PathBuf, String)> =
                BTreeMap::new();
            for plugin in &reg.discovered {
                let Some(manifest) = plugin.manifest().cloned() else {
                    continue;
                };
                if !plugin.is_valid() {
                    continue;
                }
                let Some(entry) = config.entries.get(&plugin.id) else {
                    continue;
                };
                if !entry.enabled {
                    continue;
                }
                match manifest.kind {
                    PluginKind::Wasm => {
                        to_load_wasm.push((
                            plugin.id.clone(),
                            plugin.dir.clone(),
                            plugin.report.digest.clone(),
                            manifest.runtime.wasm.clone(),
                        ));
                    }
                    PluginKind::External => {
                        desired_external.insert(
                            plugin.id.clone(),
                            (manifest, plugin.dir.clone(), plugin.report.digest.clone()),
                        );
                    }
                }
            }
            // Stop external processes that are no longer enabled/valid or changed.
            let stale: Vec<String> = reg
                .processes
                .keys()
                .filter(|id| {
                    !desired_external.contains_key(*id)
                        || desired_external
                            .get(*id)
                            .map(|(_, _, digest)| {
                                reg.process_digests
                                    .get(*id)
                                    .map(|old| old != digest)
                                    .unwrap_or(true)
                            })
                            .unwrap_or(true)
                })
                .cloned()
                .collect();
            for id in stale {
                if let Some(proc) = reg.processes.remove(&id) {
                    reg.process_digests.remove(&id);
                    to_stop.push(proc);
                }
            }
            for (id, (manifest, dir, digest)) in desired_external {
                if reg.processes.contains_key(&id) {
                    continue;
                }
                let proc = PluginProcess::start(
                    Arc::new(manifest),
                    dir,
                    digest.clone(),
                    self.socket.clone(),
                    self.host_options.clone(),
                );
                reg.processes.insert(id.clone(), proc);
                reg.process_digests.insert(id, digest);
            }
            // Unload WASM modules that are no longer enabled/valid or changed.
            let stale_wasm: Vec<String> = reg
                .wasm_digests
                .keys()
                .filter(|id| {
                    !to_load_wasm.iter().any(|(pid, _, digest, _)| {
                        pid == *id
                            && reg
                                .wasm_digests
                                .get(pid)
                                .map(|old| old == digest)
                                .unwrap_or(false)
                    })
                })
                .cloned()
                .collect();
            for id in stale_wasm {
                self.wasm.unload(&id);
                reg.wasm_digests.remove(&id);
                reg.wasm_errors.remove(&id);
            }
        }
        for proc in to_stop {
            proc.stop().await;
        }
        for (id, dir, digest, spec) in to_load_wasm {
            self.load_wasm_module(&id, &dir, &digest, &spec);
        }
    }

    /// Compile and cache an enabled WASM plugin's module (never panics Core).
    fn load_wasm_module(
        &self,
        id: &str,
        dir: &PathBuf,
        digest: &str,
        spec: &dotterm_plugin::WasmRuntimeSpec,
    ) {
        let path = dir.join(spec.file.replace('\\', "/"));
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                self.set_wasm_error(id, format!("cannot read WASM module '{}': {e}", spec.file));
                return;
            }
        };
        if bytes.len() > dotterm_plugin::MAX_WASM_BYTES as usize {
            self.set_wasm_error(id, "WASM module exceeds size limit");
            return;
        }
        if let Some(expected) = &spec.sha256 {
            let actual = format!("{:x}", sha2::Sha256::digest(&bytes));
            if &actual != expected {
                self.set_wasm_error(id, "WASM module digest mismatch");
                return;
            }
        }
        match self.wasm.load_module(id, &bytes) {
            Ok(_) => {
                let mut reg = self.registry.lock().expect("plugin registry lock");
                reg.wasm_errors.remove(id);
                reg.wasm_digests.insert(id.to_string(), digest.to_string());
            }
            Err(e) => {
                self.wasm.unload(id);
                let mut reg = self.registry.lock().expect("plugin registry lock");
                reg.wasm_digests.remove(id);
                reg.wasm_errors.insert(id.to_string(), e.message);
            }
        }
    }

    fn set_wasm_error(&self, id: &str, message: impl Into<String>) {
        self.wasm.unload(id);
        let message = message.into();
        if let Ok(mut reg) = self.registry.lock() {
            reg.wasm_digests.remove(id);
            reg.wasm_errors.insert(id.to_string(), truncate(&message, 240));
        }
    }

    /// Ensure the process for an enabled & valid external plugin is started
    /// (lazy start for direct `handle` calls in tests); returns the process handle.
    async fn ensure_process(
        &self,
        store: &ProfileStore,
        plugin_id: &str,
    ) -> Result<PluginProcess, (String, String)> {
        let config = plugins_config(store);
        let (manifest, dir, digest, enabled, valid) = {
            let reg = self.registry.lock().expect("plugin registry lock");
            let Some(plugin) = reg.discovered.iter().find(|p| p.id == plugin_id) else {
                return Err((
                    "plugin_not_found".into(),
                    format!("plugin '{plugin_id}' is not installed or discovered"),
                ));
            };
            let manifest = plugin.manifest().cloned();
            let valid = plugin.is_valid();
            let enabled = config
                .entries
                .get(plugin_id)
                .map(|e| e.enabled)
                .unwrap_or(false);
            (
                manifest,
                plugin.dir.clone(),
                plugin.report.digest.clone(),
                enabled,
                valid,
            )
        };
        let Some(manifest) = manifest else {
            return Err((
                "plugin_invalid".into(),
                format!("plugin '{plugin_id}' has an invalid manifest"),
            ));
        };
        if !valid {
            return Err((
                "plugin_invalid".into(),
                format!("plugin '{plugin_id}' has validation errors"),
            ));
        }
        if !enabled {
            return Err((
                "plugin_disabled".into(),
                format!("plugin '{plugin_id}' is disabled (enable it in global.yaml plugins.entries)"),
            ));
        }
        if manifest.kind == PluginKind::Wasm {
            return Err((
                "plugin_invalid".into(),
                format!("plugin '{plugin_id}' is a WASM plugin, not an external process"),
            ));
        }
        let old_to_stop = {
            let mut reg = self.registry.lock().expect("plugin registry lock");
            let need_restart = reg
                .process_digests
                .get(plugin_id)
                .map(|d| d != &digest)
                .unwrap_or(false);
            if need_restart {
                reg.process_digests.remove(plugin_id);
                reg.processes.remove(plugin_id)
            } else {
                if let Some(proc) = reg.processes.get(plugin_id) {
                    return Ok(proc.clone());
                }
                None
            }
        };
        if let Some(old) = old_to_stop {
            old.stop().await;
        }
        {
            let mut reg = self.registry.lock().expect("plugin registry lock");
            if let Some(proc) = reg.processes.get(plugin_id) {
                return Ok(proc.clone());
            }
            let proc = PluginProcess::start(
                Arc::new(manifest),
                dir,
                digest.clone(),
                self.socket.clone(),
                self.host_options.clone(),
            );
            reg.processes.insert(plugin_id.to_string(), proc.clone());
            reg.process_digests.insert(plugin_id.to_string(), digest);
            Ok(proc)
        }
    }

    /// Resolve current permissions/access for a plugin from its discovered
    /// manifest + `global.yaml` grants. WASM plugins have no IPC identity.
    pub fn access(&self, store: &ProfileStore, plugin_id: &str) -> Result<PluginAccess, (String, String)> {
        let config = plugins_config(store);
        let reg = self.registry.lock().expect("plugin registry lock");
        let Some(plugin) = reg.discovered.iter().find(|p| p.id == plugin_id) else {
            return Err((
                "plugin_not_found".into(),
                format!("plugin '{plugin_id}' is not installed or discovered"),
            ));
        };
        let Some(manifest) = plugin.manifest().cloned() else {
            return Err((
                "plugin_invalid".into(),
                format!("plugin '{plugin_id}' has an invalid manifest"),
            ));
        };
        if !plugin.is_valid() {
            return Err((
                "plugin_invalid".into(),
                format!("plugin '{plugin_id}' has validation errors"),
            ));
        }
        let entry = config.entries.get(plugin_id).cloned().unwrap_or_default();
        let permissions = PermissionSet::resolve(
            &manifest.permissions.operations,
            &manifest.permissions.events,
            &entry.operations,
            &entry.events,
        );
        Ok(PluginAccess {
            plugin_id: plugin_id.to_string(),
            manifest,
            digest: plugin.report.digest.clone(),
            enabled: entry.enabled,
            permissions,
        })
    }

    /// List all discovered plugins (external + WASM, valid and invalid) with
    /// grants, state and declarative contributions.
    pub fn statuses(&self, store: &ProfileStore) -> Vec<PluginStatus> {
        let config = plugins_config(store);
        let reg = self.registry.lock().expect("plugin registry lock");
        let mut out: Vec<PluginStatus> = Vec::with_capacity(reg.discovered.len());
        for plugin in &reg.discovered {
            let manifest = plugin.manifest();
            let valid = plugin.is_valid();
            let entry = config.entries.get(&plugin.id).cloned().unwrap_or_default();
            let enabled = entry.enabled;
            let effective = match manifest {
                Some(m) => PermissionSet::resolve(
                    &m.permissions.operations,
                    &m.permissions.events,
                    &entry.operations,
                    &entry.events,
                ),
                None => PermissionSet::default(),
            };
            let declared_operations = manifest
                .map(|m| m.permissions.operations.clone())
                .unwrap_or_default();
            let declared_events = manifest
                .map(|m| m.permissions.events.clone())
                .unwrap_or_default();
            let granted_operations = sanitize_grant_list(&entry.operations, true);
            let granted_events = sanitize_grant_list(&entry.events, false);

            let kind = manifest.map(|m| m.kind).unwrap_or(PluginKind::External);
            let process = reg.processes.get(&plugin.id);
            let proc_status = process.map(|p| p.status());
            let state = if !valid {
                PluginRuntimeState::Invalid
            } else if !enabled {
                PluginRuntimeState::Disabled
            } else if kind == PluginKind::Wasm {
                if reg.wasm_errors.contains_key(&plugin.id) {
                    PluginRuntimeState::Failed
                } else if self.wasm.has_module(&plugin.id) {
                    PluginRuntimeState::Running
                } else {
                    PluginRuntimeState::Stopped
                }
            } else {
                proc_status
                    .as_ref()
                    .map(|s| s.state)
                    .unwrap_or(PluginRuntimeState::Stopped)
            };
            let contributions = if valid && enabled {
                manifest
                    .map(|m| m.wire_contributions())
                    .unwrap_or_default()
            } else {
                PluginContributions::default()
            };
            let audit: Vec<PluginAuditEntry> = reg
                .audit
                .iter()
                .filter(|a| a.plugin_id == plugin.id)
                .rev()
                .take(20)
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            let last_error = if kind == PluginKind::Wasm {
                reg.wasm_errors.get(&plugin.id).cloned()
            } else {
                proc_status.as_ref().and_then(|s| s.last_error.clone())
            };
            out.push(PluginStatus {
                id: plugin.id.clone(),
                name: plugin.name.clone(),
                version: plugin.version.clone(),
                description: manifest.and_then(|m| m.description.clone()),
                manifest_digest: plugin.report.digest.clone(),
                kind,
                targets: manifest.map(|m| m.targets.clone()).unwrap_or_default(),
                enabled,
                valid,
                state,
                declared_operations,
                declared_events,
                granted_operations,
                granted_events,
                effective_operations: effective.operations,
                effective_events: effective.events,
                diagnostics: plugin.report.diagnostics.clone(),
                contributions,
                last_error,
                restart_count: proc_status.map(|s| s.restart_count).unwrap_or(0),
                audit,
            });
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    pub fn status(&self, store: &ProfileStore, plugin_id: &str) -> Option<PluginStatus> {
        self.statuses(store).into_iter().find(|p| p.id == plugin_id)
    }

    /// Validate a `plugin.hello` handshake and record the audit entry.
    pub fn plugin_hello(
        &self,
        store: &ProfileStore,
        plugin_id: &str,
        manifest_digest: &str,
        api_version: &str,
        sdk_version: &str,
    ) -> Result<PluginAccess, (String, String)> {
        let access = match self.access(store, plugin_id) {
            Ok(a) => a,
            Err((code, msg)) => {
                self.record_audit(plugin_id, "plugin.hello", "denied", Some(code.clone()));
                return Err((code, msg));
            }
        };
        if access.manifest.kind == PluginKind::Wasm {
            self.record_audit(plugin_id, "plugin.hello", "denied", Some("permission_denied".into()));
            return Err((
                "permission_denied".into(),
                format!("WASM plugin '{plugin_id}' runs inside Core and has no plugin.hello identity"),
            ));
        }
        if manifest_digest.trim() != access.digest {
            self.record_audit(plugin_id, "plugin.hello", "denied", Some("plugin_digest_mismatch".into()));
            return Err((
                "plugin_digest_mismatch".into(),
                format!(
                    "plugin.hello manifest_digest does not match the discovered plugin.yaml for '{plugin_id}'"
                ),
            ));
        }
        let major = api_version.trim().split('.').next().unwrap_or("");
        if major != PLUGIN_API_MAJOR {
            self.record_audit(plugin_id, "plugin.hello", "denied", Some("plugin_api_incompatible".into()));
            return Err((
                "plugin_api_incompatible".into(),
                format!(
                    "plugin api_version '{api_version}' is incompatible with this Core (API major {PLUGIN_API_MAJOR})"
                ),
            ));
        }
        if !access.enabled {
            self.record_audit(plugin_id, "plugin.hello", "denied", Some("plugin_disabled".into()));
            return Err((
                "plugin_disabled".into(),
                format!("plugin '{plugin_id}' is disabled; enable it in global.yaml plugins.entries"),
            ));
        }
        let detail = if sdk_version.trim().is_empty() {
            None
        } else {
            Some(format!("sdk {}", truncate(sdk_version.trim(), 48)))
        };
        self.record_audit(plugin_id, "plugin.hello", "ok", detail);
        Ok(access)
    }

    /// Invoke a declared action on either a WASM module (in-Core, isolated
    /// store/fuel/memory) or an external plugin process. Audit records plugin
    /// id, action id and outcome (never arguments or payload).
    pub async fn invoke_action(
        &self,
        store: &ProfileStore,
        plugin_id: &str,
        action_id: &str,
        session_id: Option<String>,
        args: BTreeMap<String, String>,
        caller: &str,
    ) -> Result<PluginActionResult, (String, String)> {
        let access = match self.access(store, plugin_id) {
            Ok(a) => a,
            Err((code, msg)) => {
                self.record_audit(plugin_id, "plugin.action", "denied", Some(code.clone()));
                return Err((code, msg));
            }
        };
        if !access.enabled {
            self.record_audit(plugin_id, "plugin.action", "denied", Some("plugin_disabled".into()));
            return Err((
                "plugin_disabled".into(),
                format!("plugin '{plugin_id}' is disabled"),
            ));
        }
        if access.manifest.action(action_id).is_none() {
            self.record_audit(
                plugin_id,
                "plugin.action",
                "denied",
                Some(format!("unknown action '{action_id}'")),
            );
            return Err((
                "plugin_action_unknown".into(),
                format!("plugin '{plugin_id}' does not declare action '{action_id}'"),
            ));
        }
        if access.manifest.kind == PluginKind::Wasm {
            let wasm_defaults = plugins_config(store).wasm;
            return self
                .invoke_wasm_action(
                    plugin_id,
                    &access,
                    &wasm_defaults,
                    action_id,
                    session_id.as_deref(),
                    &args,
                    caller,
                )
                .await;
        }
        let process = match self.ensure_process(store, plugin_id).await {
            Ok(p) => p,
            Err((code, msg)) => {
                self.record_audit(plugin_id, "plugin.action", "error", Some(code.clone()));
                return Err((code, msg));
            }
        };
        // Wait briefly for a freshly started process to finish its handshake.
        let wait_budget = Duration::from_millis(self.host_options.handshake_timeout_ms.min(5_000));
        let deadline = tokio::time::Instant::now() + wait_budget;
        loop {
            let state = process.status().state;
            if state == PluginRuntimeState::Running {
                break;
            }
            if matches!(
                state,
                PluginRuntimeState::Failed | PluginRuntimeState::Stopped | PluginRuntimeState::Invalid
            ) || tokio::time::Instant::now() >= deadline
            {
                let msg = process
                    .status()
                    .last_error
                    .unwrap_or_else(|| format!("plugin process is {:?}", state));
                self.record_audit(plugin_id, "plugin.action", "error", Some("plugin_not_running".into()));
                return Err(("plugin_not_running".into(), msg));
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        let outcome = process.invoke_action(action_id, session_id, args).await;
        match outcome {
            Ok(o) => {
                let result = PluginActionResult {
                    plugin_id: plugin_id.to_string(),
                    action_id: action_id.to_string(),
                    request_id: o.request_id,
                    ok: o.ok,
                    message: o.message,
                    elapsed_ms: o.elapsed_ms,
                    data: o.data,
                };
                self.record_audit(
                    plugin_id,
                    "plugin.action",
                    if result.ok { "ok" } else { "plugin_error" },
                    Some(format!("{action_id} via {caller} in {} ms", result.elapsed_ms)),
                );
                Ok(result)
            }
            Err(e) => {
                let code = e.code().to_string();
                self.record_audit(
                    plugin_id,
                    "plugin.action",
                    &code,
                    Some(format!("{action_id} via {caller}")),
                );
                Err((code, e.to_string()))
            }
        }
    }

    async fn invoke_wasm_action(
        &self,
        plugin_id: &str,
        access: &PluginAccess,
        wasm_defaults: &dotterm_profile::GlobalWasmConfig,
        action_id: &str,
        session_id: Option<&str>,
        args: &BTreeMap<String, String>,
        caller: &str,
    ) -> Result<PluginActionResult, (String, String)> {
        if access.manifest.runtime.kind != RuntimeKind::Wasm {
            self.record_audit(plugin_id, "plugin.action", "denied", Some("plugin_invalid".into()));
            return Err(("plugin_invalid".into(), "WASM plugin manifest has invalid runtime".into()));
        }
        // Apply global WASM defaults to limits the manifest did not set
        // explicitly; global changes take effect on the next action call.
        let spec = access.manifest.runtime.wasm.resolved_with(wasm_defaults);
        let in_error = self
            .registry
            .lock()
            .map(|reg| reg.wasm_errors.contains_key(plugin_id))
            .unwrap_or(false);
        let outcome: Result<WasmActionOutcome, WasmActionError> = if in_error {
            Err(WasmActionError::new(
                "plugin_wasm_load_failed",
                format!("WASM plugin '{plugin_id}' is in an error state; reload to retry"),
            ))
        } else {
            // Lazily compile on demand (e.g. after direct tests); `reload`
            // normally handles this at startup and on config changes.
            if !self.wasm_module_ready(plugin_id) {
                let plugin = {
                    let reg = self.registry.lock().expect("plugin registry lock");
                    reg.discovered.iter().find(|p| p.id == plugin_id).cloned()
                };
                if let Some(plugin) = plugin {
                    self.load_wasm_module(
                        plugin_id,
                        &plugin.dir,
                        &plugin.report.digest,
                        &spec,
                    );
                }
            }
            match self.wasm.invoke(plugin_id, &spec, action_id, session_id, args, None).await {
                Ok(outcome) => Ok(outcome),
                Err(e) => {
                    self.set_wasm_error(plugin_id, e.message.clone());
                    Err(e)
                }
            }
        };
        let started = std::time::Instant::now();
        match outcome {
            Ok(o) => {
                let result = PluginActionResult {
                    plugin_id: plugin_id.to_string(),
                    action_id: action_id.to_string(),
                    request_id: format!(
                        "{WASM_ACTION_REQUEST_ID_PREFIX}_{}_{}",
                        plugin_id,
                        started.elapsed().as_millis()
                    ),
                    ok: o.ok,
                    message: o.message,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    data: o.data,
                };
                self.record_audit(
                    plugin_id,
                    "plugin.action",
                    if result.ok { "ok" } else { "plugin_error" },
                    Some(format!("{action_id} via {caller} in {} ms", result.elapsed_ms)),
                );
                Ok(result)
            }
            Err(e) => {
                self.record_audit(
                    plugin_id,
                    "plugin.action",
                    e.code,
                    Some(format!("{action_id} via {caller}")),
                );
                Err((e.code.to_string(), e.message))
            }
        }
    }

    fn wasm_module_ready(&self, plugin_id: &str) -> bool {
        self.wasm.has_module(plugin_id)
            && self
                .registry
                .lock()
                .map(|reg| !reg.wasm_errors.contains_key(plugin_id))
                .unwrap_or(false)
    }

    /// Record a plugin audit summary (metadata only; never payload/secrets).
    pub fn record_audit(&self, plugin_id: &str, operation: &str, outcome: &str, detail: Option<String>) {
        let entry = PluginAuditEntry {
            at_ms: now_ms(),
            plugin_id: plugin_id.to_string(),
            operation: operation.to_string(),
            outcome: outcome.to_string(),
            detail: detail.map(|d| truncate(&d, MAX_AUDIT_DETAIL_BYTES)),
        };
        if let Ok(mut reg) = self.registry.lock() {
            reg.audit.push_back(entry.clone());
            while reg.audit.len() > MAX_AUDIT_ENTRIES {
                reg.audit.pop_front();
            }
        }
        tracing::info!(
            audit = "plugin",
            plugin_id = %entry.plugin_id,
            operation = %entry.operation,
            outcome = %entry.outcome,
            detail = entry.detail.as_deref().unwrap_or(""),
            "plugin audit"
        );
    }

    /// Stop every managed external plugin process and unload WASM modules.
    pub async fn stop_all(&self) {
        let procs: Vec<PluginProcess> = {
            let mut reg = self.registry.lock().expect("plugin registry lock");
            reg.process_digests.clear();
            reg.wasm_digests.clear();
            reg.wasm_errors.clear();
            reg.processes.drain().map(|(_, p)| p).collect()
        };
        for id in self.wasm.loaded_ids() {
            self.wasm.unload(&id);
        }
        for proc in procs {
            proc.stop().await;
        }
    }
}

/// Read `plugins` from the resolved `global` Profile (empty when absent or
/// malformed; malformed sections are already reported by Profile validation).
/// Legacy entries for `com.dotterm.builtin.*` are ignored because no such
/// plugin is discovered anymore.
pub fn plugins_config(store: &ProfileStore) -> GlobalPluginsConfig {
    store
        .entry("global")
        .and_then(|e| e.value)
        .and_then(|v| parse_plugins_strict(&v).ok().flatten())
        .map(|mut cfg| {
            cfg.entries.retain(|id, _| {
                !dotterm_plugin::is_legacy_builtin_id(id) && is_valid_plugin_id(id)
            });
            cfg
        })
        .unwrap_or_default()
}

fn sanitize_grant_list(list: &[String], is_ops: bool) -> Vec<String> {
    let mut out = Vec::new();
    for raw in list {
        let name = raw.trim();
        if dotterm_protocol::is_plugin_forbidden_permission(name) {
            continue;
        }
        let known = if is_ops {
            dotterm_protocol::is_known_plugin_operation(name)
        } else {
            dotterm_protocol::is_known_plugin_event(name)
        };
        if known && !out.iter().any(|x| x == name) {
            out.push(name.to_string());
        }
    }
    out
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn truncate(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut out = String::new();
    for ch in text.chars() {
        if out.len() + ch.len_utf8() > max {
            break;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugins_config_reads_wasm_default_limits_from_global() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("global.yaml"),
            "schema_version: 1\nid: global\nkind: global\nplugins:\n  wasm:\n    timeout_ms: 2500\n    max_memory_bytes: 33554432\n    max_fuel: 250000000\n  entries:\n    com.example.wasm:\n      enabled: true\n",
        )
        .unwrap();
        let store = ProfileStore::with_dirs(vec![(
            dir.path().to_path_buf(),
            dotterm_profile_store::ProfileScope::Extra,
        )]);
        let cfg = plugins_config(&store);
        assert_eq!(cfg.wasm.timeout_ms, Some(2500));
        assert_eq!(cfg.wasm.max_memory_bytes, Some(33_554_432));
        assert_eq!(cfg.wasm.max_fuel, Some(250_000_000));
        assert!(cfg.entries.get("com.example.wasm").is_some_and(|e| e.enabled));
    }
}
