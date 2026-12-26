//! Core plugin manager: discovery, global.yaml grants, process lifecycle,
//! declarative contributions and audit summaries (docs/10 §6, §6.4, §8).

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dotterm_builtin_plugins::{
    builtin_core_plugins, builtin_plugin_enabled, builtin_plugins, is_builtin_id,
};
use dotterm_plugin::{
    discover_plugins, BuiltinPluginSpec, CoreExtensions, CorePlugin, DiscoveryOptions,
    DiscoveredPlugin, PermissionSet, PluginHostOptions, PluginProcess, SessionLogProvider,
};
use dotterm_protocol::{
    PluginActionResult, PluginAuditEntry, PluginContributions, PluginKind, PluginRuntimeState,
    PluginStatus, PLUGIN_API_MAJOR,
};
use dotterm_profile::{parse_plugins_strict, GlobalPluginsConfig};
use dotterm_profile_store::ProfileStore;

/// Maximum audit entries kept per Core instance (metadata only).
pub const MAX_AUDIT_ENTRIES: usize = 256;
const MAX_AUDIT_DETAIL_BYTES: usize = 200;

struct BuiltinEntry {
    spec: BuiltinPluginSpec,
    core: Option<Arc<dyn CorePlugin>>,
}

struct Registry {
    discovered: Vec<DiscoveredPlugin>,
    processes: HashMap<String, PluginProcess>,
    process_digests: HashMap<String, String>,
    audit: VecDeque<PluginAuditEntry>,
    /// Builtin plugins statically compiled into the Core binary (embedded
    /// manifests, including GUI/CLI-target metadata for `plugin.list`).
    builtin: Vec<BuiltinEntry>,
    builtin_ids: BTreeSet<String>,
    /// Core extension points registered by builtin Core plugins.
    extensions: CoreExtensions,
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
    registry: Mutex<Registry>,
}

impl PluginManager {
    /// Create a manager and perform initial read-only discovery. Enabled
    /// external plugins are started by [`PluginManager::reload`]; builtin
    /// Core-target plugins register their extension points immediately.
    pub fn new(
        dirs: Vec<PathBuf>,
        host_options: PluginHostOptions,
        socket: Option<String>,
    ) -> Arc<Self> {
        let discovery_options = DiscoveryOptions::default();
        let builtin_ids: BTreeSet<String> = builtin_plugins().iter().map(|s| s.id().to_string()).collect();
        let discovered = filter_external_conflicts(
            discover_plugins(&dirs, &discovery_options),
            &builtin_ids,
        );
        let core_map: HashMap<String, Arc<dyn CorePlugin>> = builtin_core_plugins()
            .into_iter()
            .map(|p| (p.manifest().id.clone(), p))
            .collect();
        let mut extensions = CoreExtensions::new();
        let mut builtin = Vec::with_capacity(builtin_plugins().len());
        for spec in builtin_plugins() {
            let core = core_map.get(spec.id()).cloned();
            if let Some(plugin) = &core {
                if let Err(e) = plugin.register(&mut extensions) {
                    tracing::warn!(
                        plugin = %spec.id(),
                        code = %e.code,
                        error = %e.message,
                        "builtin core plugin failed to register extension points"
                    );
                }
            }
            builtin.push(BuiltinEntry {
                spec: spec.clone(),
                core,
            });
        }
        builtin.sort_by(|a, b| a.spec.id().cmp(b.spec.id()));
        Arc::new(Self {
            dirs,
            discovery_options,
            host_options,
            socket,
            registry: Mutex::new(Registry {
                discovered,
                processes: HashMap::new(),
                process_digests: HashMap::new(),
                audit: VecDeque::new(),
                builtin,
                builtin_ids,
                extensions,
            }),
        })
    }

    /// Re-scan plugin directories, recompute effective grants from `global.yaml`
    /// and start/stop plugin processes accordingly. Never fails Core startup;
    /// per-plugin problems are diagnostics/state only. Builtin enablement is
    /// derived from `global.yaml` on every request; Core stops live logging
    /// sinks in [`crate::rpc::CoreState::reload_plugins`] when logging is
    /// disabled.
    pub async fn reload(&self, store: &ProfileStore) {
        let mut discovered = discover_plugins(&self.dirs, &self.discovery_options);
        let config = plugins_config(store);
        let mut to_stop: Vec<PluginProcess> = Vec::new();
        let mut desired_start: Vec<(String, dotterm_plugin::PluginManifest, PathBuf, String)> = Vec::new();
        let mut desired_ids: Vec<String> = Vec::new();
        {
            let mut reg = self.registry.lock().expect("plugin registry lock");
            discovered = filter_external_conflicts(discovered, &reg.builtin_ids);
            reg.discovered = discovered;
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
                desired_ids.push(plugin.id.clone());
                desired_start.push((
                    plugin.id.clone(),
                    manifest,
                    plugin.dir.clone(),
                    plugin.report.digest.clone(),
                ));
            }
            // Stop processes that are no longer enabled/valid or whose manifest changed.
            let stale: Vec<String> = reg
                .processes
                .keys()
                .filter(|id| {
                    !desired_ids.contains(id)
                        || desired_start
                            .iter()
                            .find(|(pid, ..)| pid == *id)
                            .map(|(_, _, _, digest)| {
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
            for (id, manifest, dir, digest) in desired_start {
                if reg.processes.contains_key(&id) {
                    continue;
                }
                let manifest = Arc::new(manifest);
                let proc = PluginProcess::start(
                    manifest,
                    dir,
                    digest.clone(),
                    self.socket.clone(),
                    self.host_options.clone(),
                );
                reg.processes.insert(id.clone(), proc);
                reg.process_digests.insert(id, digest);
            }
        }
        for proc in to_stop {
            proc.stop().await;
        }
    }

    /// Ensure the process for an enabled & valid plugin is started (lazy start
    /// for direct `handle` calls in tests); returns the process handle.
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
    /// manifest + `global.yaml` grants.
    pub fn access(&self, store: &ProfileStore, plugin_id: &str) -> Result<PluginAccess, (String, String)> {
        let config = plugins_config(store);
        let reg = self.registry.lock().expect("plugin registry lock");
        if reg.builtin_ids.contains(plugin_id) {
            return Err((
                "plugin_not_found".into(),
                format!(
                    "plugin '{plugin_id}' is a builtin plugin without an external process identity"
                ),
            ));
        }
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

    /// List all builtin + discovered external plugins (valid and invalid) with
    /// grants, state and declarative contributions.
    pub fn statuses(&self, store: &ProfileStore) -> Vec<PluginStatus> {
        let config = plugins_config(store);
        let reg = self.registry.lock().expect("plugin registry lock");
        let mut out: Vec<PluginStatus> = Vec::with_capacity(reg.builtin.len() + reg.discovered.len());
        // Builtin plugins: statically compiled, enabled by default unless
        // explicitly disabled in global.yaml, permissions fixed to manifest.
        for entry in &reg.builtin {
            let manifest = &entry.spec.manifest;
            let enabled = builtin_plugin_enabled(Some(&config), &manifest.id);
            let effective = PermissionSet::resolve(
                &manifest.permissions.operations,
                &manifest.permissions.events,
                &manifest.permissions.operations,
                &manifest.permissions.events,
            );
            let state = if enabled {
                PluginRuntimeState::Running
            } else {
                PluginRuntimeState::Disabled
            };
            let contributions = if enabled {
                manifest.wire_contributions()
            } else {
                PluginContributions::default()
            };
            let audit: Vec<PluginAuditEntry> = reg
                .audit
                .iter()
                .filter(|a| a.plugin_id == manifest.id)
                .rev()
                .take(20)
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            out.push(PluginStatus {
                id: manifest.id.clone(),
                name: manifest.name.clone(),
                version: manifest.version.clone(),
                description: manifest.description.clone(),
                manifest_digest: entry.spec.digest.clone(),
                kind: PluginKind::Builtin,
                targets: manifest.targets.clone(),
                enabled,
                valid: true,
                state,
                declared_operations: manifest.permissions.operations.clone(),
                declared_events: manifest.permissions.events.clone(),
                granted_operations: manifest.permissions.operations.clone(),
                granted_events: manifest.permissions.events.clone(),
                effective_operations: effective.operations,
                effective_events: effective.events,
                diagnostics: Vec::new(),
                contributions,
                last_error: None,
                restart_count: 0,
                audit,
            });
        }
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

            let process = reg.processes.get(&plugin.id);
            let proc_status = process.map(|p| p.status());
            let state = if !valid {
                PluginRuntimeState::Invalid
            } else if !enabled {
                PluginRuntimeState::Disabled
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
            out.push(PluginStatus {
                id: plugin.id.clone(),
                name: plugin.name.clone(),
                version: plugin.version.clone(),
                description: manifest.and_then(|m| m.description.clone()),
                manifest_digest: plugin.report.digest.clone(),
                kind: manifest.map(|m| m.kind).unwrap_or(PluginKind::External),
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
                last_error: proc_status.as_ref().and_then(|s| s.last_error.clone()),
                restart_count: proc_status.map(|s| s.restart_count).unwrap_or(0),
                audit,
            });
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Whether `plugin_id` is a builtin plugin compiled into the product.
    pub fn is_builtin(&self, plugin_id: &str) -> bool {
        self.registry
            .lock()
            .map(|reg| reg.builtin_ids.contains(plugin_id))
            .unwrap_or_else(|_| is_builtin_id(plugin_id))
    }

    /// Effective enablement of a builtin plugin from `global.yaml` (default on;
    /// only `plugins.entries.<id>.enabled: false` disables).
    pub fn builtin_plugin_enabled(&self, store: &ProfileStore, plugin_id: &str) -> bool {
        if !self.is_builtin(plugin_id) {
            return false;
        }
        let config = plugins_config(store);
        builtin_plugin_enabled(Some(&config), plugin_id)
    }

    /// Builtin Core-target plugin handler (if any).
    pub fn builtin_core_plugin(&self, plugin_id: &str) -> Option<Arc<dyn CorePlugin>> {
        self.registry
            .lock()
            .ok()
            .and_then(|reg| {
                reg.builtin
                    .iter()
                    .find(|entry| entry.spec.id() == plugin_id)
                    .and_then(|entry| entry.core.clone())
            })
    }

    /// Registered session-log provider from the builtin logging plugin.
    pub fn log_sink_provider(&self, plugin_id: &str) -> Option<Arc<dyn SessionLogProvider>> {
        self.registry
            .lock()
            .ok()
            .and_then(|reg| reg.extensions.log_sink(plugin_id))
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

    /// Invoke a declared declarative action on a plugin process with bounded
    /// timeout isolation (docs/10 §6.4). Audit records plugin id, action id and
    /// outcome (never arguments).
    pub async fn invoke_action(
        &self,
        store: &ProfileStore,
        plugin_id: &str,
        action_id: &str,
        session_id: Option<String>,
        args: BTreeMap<String, String>,
        caller: &str,
    ) -> Result<PluginActionResult, (String, String)> {
        if self.is_builtin(plugin_id) {
            self.record_audit(
                plugin_id,
                "plugin.action",
                "denied",
                Some("plugin_target_unavailable".into()),
            );
            return Err((
                "plugin_target_unavailable".into(),
                format!(
                    "plugin '{plugin_id}' is builtin; its actions are handled by the target registry"
                ),
            ));
        }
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

    /// Stop every managed plugin process (Core shutdown / disable).
    pub async fn stop_all(&self) {
        let procs: Vec<PluginProcess> = {
            let mut reg = self.registry.lock().expect("plugin registry lock");
            reg.process_digests.clear();
            reg.processes.drain().map(|(_, p)| p).collect()
        };
        for proc in procs {
            proc.stop().await;
        }
    }

}

/// Drop external plugin directories that try to shadow a builtin plugin id.
/// Builtin ids are reserved for statically compiled plugins.
fn filter_external_conflicts(
    discovered: Vec<DiscoveredPlugin>,
    builtin_ids: &BTreeSet<String>,
) -> Vec<DiscoveredPlugin> {
    discovered
        .into_iter()
        .filter(|plugin| {
            if builtin_ids.contains(&plugin.id) {
                tracing::warn!(
                    plugin = %plugin.id,
                    dir = %plugin.dir.display(),
                    "external plugin conflicts with builtin plugin id; ignored"
                );
                false
            } else {
                true
            }
        })
        .collect()
}

/// Read `plugins` from the resolved `global` Profile (empty when absent or
/// malformed; malformed sections are already reported by Profile validation).
pub fn plugins_config(store: &ProfileStore) -> GlobalPluginsConfig {
    store
        .entry("global")
        .and_then(|e| e.value)
        .and_then(|v| parse_plugins_strict(&v).ok().flatten())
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
