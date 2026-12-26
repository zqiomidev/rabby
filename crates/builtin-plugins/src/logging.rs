//! Builtin session-logging plugin (Core + CLI targets).
//!
//! The Core target registers a [`SessionLogProvider`] extension point; the
//! Terminal Actor hands raw output/input bytes to the opened sink (no IPC, no
//! shared-memory data plane). Formatting, rotation, retention and safety
//! bounds live in `dotterm-logging`, reused as a library instead of being
//! hardcoded in Core.
//!
//! The CLI target provides the read-only `logs` command (lists log file
//! metadata only, never file contents).
//!
//! The GUI contribution (status-bar recording segment) is pure data in the
//! embedded manifest; recording toggles are executed by Core through
//! `session.logging` / `plugin.action`.

use std::fs;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use async_trait::async_trait;
use dotterm_logging::{resolve_dir_path, SessionLogSink};
use dotterm_plugin::{
    CliPlugin, CliPluginOutput, CoreExtensions, CorePlugin, CorePluginContext,
    PluginActionOutcome, PluginActionRequest, PluginManifest, SessionLogOpenRequest,
    SessionLogProvider, TargetError,
};
use dotterm_protocol::PluginTarget;

use crate::{
    LOGGING_ACTION_RECORDING_STATUS, LOGGING_ACTION_TOGGLE_RECORDING, LOGGING_PLUGIN_ID,
};

pub const DEFAULT_LIST_LIMIT: usize = 100;
pub const MAX_LIST_LIMIT: usize = 500;

/// Core-side builtin logging plugin.
#[derive(Clone)]
pub struct LoggingPlugin {
    manifest: &'static PluginManifest,
}

impl LoggingPlugin {
    pub fn new() -> Self {
        Self {
            manifest: crate::manifest_for(LOGGING_PLUGIN_ID)
                .expect("embedded logging builtin manifest"),
        }
    }
}

impl Default for LoggingPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionLogProvider for LoggingPlugin {
    fn plugin_id(&self) -> &str {
        &self.manifest.id
    }

    fn open_session_log(
        &self,
        request: &SessionLogOpenRequest,
    ) -> Result<Box<dyn dotterm_logging::SessionLogTarget>, TargetError> {
        let sink = SessionLogSink::new(&request.session_id, &request.profile_id, request.config.clone())
            .map_err(|e| TargetError::new("session_log_error", format!("session logging error: {e}")))?;
        Ok(Box::new(sink))
    }
}

#[async_trait]
impl CorePlugin for LoggingPlugin {
    fn manifest(&self) -> &PluginManifest {
        self.manifest
    }

    fn register(&self, extensions: &mut CoreExtensions) -> Result<(), TargetError> {
        extensions.register_log_sink(Arc::new(self.clone()));
        Ok(())
    }

    async fn handle_action(
        &self,
        action_id: &str,
        request: &PluginActionRequest,
        ctx: &dyn CorePluginContext,
    ) -> Result<PluginActionOutcome, TargetError> {
        let session_id = request
            .session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                TargetError::invalid_argument(format!(
                    "action '{action_id}' requires a session_id"
                ))
            })?;
        match action_id {
            LOGGING_ACTION_RECORDING_STATUS => {
                let recording = ctx.session_recording(session_id).await?;
                Ok(PluginActionOutcome::ok(Some(serde_json::json!({
                    "recording": recording,
                }))))
            }
            LOGGING_ACTION_TOGGLE_RECORDING => {
                let recording = ctx.toggle_session_recording(session_id).await?;
                Ok(PluginActionOutcome::ok(Some(serde_json::json!({
                    "recording": recording,
                }))))
            }
            other => Err(TargetError::action_unknown(&self.manifest.id, other)),
        }
    }
}

/// CLI-side builtin logging plugin providing `dotterm logs`.
pub struct LoggingCliPlugin {
    manifest: &'static PluginManifest,
}

impl LoggingCliPlugin {
    pub fn new() -> Self {
        Self {
            manifest: crate::manifest_for(LOGGING_PLUGIN_ID)
                .expect("embedded logging builtin manifest"),
        }
    }
}

impl Default for LoggingCliPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl CliPlugin for LoggingCliPlugin {
    fn manifest(&self) -> &PluginManifest {
        self.manifest
    }

    fn supports_command(&self, command: &str) -> bool {
        command == "logs"
            && self
                .manifest
                .targets
                .contains(&PluginTarget::Cli)
    }

    fn run(&self, command: &str, args: &[String]) -> Result<CliPluginOutput, TargetError> {
        if command != "logs" {
            return Err(TargetError::new(
                "invalid_argument",
                format!("builtin logging plugin does not provide command '{command}'"),
            ));
        }
        let parsed = parse_logs_args(args)?;
        list_session_logs(parsed.dir.as_deref(), parsed.limit)
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct LogsArgs {
    dir: Option<String>,
    limit: usize,
}

fn parse_logs_args(args: &[String]) -> Result<LogsArgs, TargetError> {
    let mut out = LogsArgs {
        dir: None,
        limit: DEFAULT_LIST_LIMIT,
    };
    let mut idx = 0;
    while idx < args.len() {
        let arg = &args[idx];
        let (key, inline_value) = match arg.split_once('=') {
            Some((k, v)) => (k, Some(v.to_string())),
            None => (arg.as_str(), None),
        };
        match key {
            "--dir" | "-d" => {
                let value = match inline_value {
                    Some(v) => v,
                    None => {
                        idx += 1;
                        args.get(idx).cloned().ok_or_else(|| {
                            TargetError::invalid_argument("--dir requires a path value")
                        })?
                    }
                };
                if value.trim().is_empty() {
                    return Err(TargetError::invalid_argument("--dir must not be empty"));
                }
                out.dir = Some(value);
            }
            "--limit" | "-n" => {
                let value = match inline_value {
                    Some(v) => v,
                    None => {
                        idx += 1;
                        args.get(idx).cloned().ok_or_else(|| {
                            TargetError::invalid_argument("--limit requires a number")
                        })?
                    }
                };
                let parsed: usize = value.trim().parse().map_err(|_| {
                    TargetError::invalid_argument(format!(
                        "--limit must be a positive integer (got '{value}')"
                    ))
                })?;
                if parsed == 0 {
                    return Err(TargetError::invalid_argument("--limit must be at least 1"));
                }
                out.limit = parsed.min(MAX_LIST_LIMIT);
            }
            other => {
                return Err(TargetError::invalid_argument(format!(
                    "unknown logs argument '{other}' (supported: --dir <PATH>, --limit <N>)"
                )));
            }
        }
        idx += 1;
    }
    Ok(out)
}

fn list_session_logs(dir: Option<&str>, limit: usize) -> Result<CliPluginOutput, TargetError> {
    let resolved = match dir {
        Some(raw) => resolve_dir_path(raw),
        None => dotterm_logging::default_log_root().join("sessions"),
    };
    let limit = limit.min(MAX_LIST_LIMIT).max(1);
    let mut files: Vec<(u64, String, u64)> = Vec::new();
    let mut exists = false;
    match fs::read_dir(&resolved) {
        Ok(rd) => {
            exists = true;
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                if !(name.ends_with(".log") || name.ends_with(".log.gz")) {
                    continue;
                }
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                if !meta.is_file() {
                    continue;
                }
                let modified_ms = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                files.push((modified_ms, name, meta.len()));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(TargetError::new(
                "io_error",
                format!("cannot read session log directory: {e}"),
            ));
        }
    }
    files.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let total = files.len();
    let truncated = total > limit;
    files.truncate(limit);
    let items: Vec<serde_json::Value> = files
        .into_iter()
        .map(|(modified_ms, name, bytes)| {
            serde_json::json!({
                "name": name,
                "bytes": bytes,
                "modified_ms": if modified_ms == 0 { None } else { Some(modified_ms) },
            })
        })
        .collect();
    Ok(CliPluginOutput::new(
        "logs",
        serde_json::json!({
            "plugin_id": LOGGING_PLUGIN_ID,
            "dir": resolved.to_string_lossy(),
            "exists": exists,
            "files": items,
            "truncated": truncated,
        }),
    ))
}

/// Small helper used by tests to build a canonical session log config.
#[doc(hidden)]
pub fn session_log_test_config(dir: &std::path::Path) -> dotterm_logging::ResolvedSessionLog {
    dotterm_logging::ResolvedSessionLog {
        enabled: true,
        input: false,
        output: true,
        format: dotterm_logging::SessionLogFormat::Raw,
        timestamps: true,
        dir: Some(dir.to_string_lossy().into_owned()),
        timezone: dotterm_logging::Timezone::Utc,
        rotation: dotterm_logging::ResolvedRotation {
            schedule: dotterm_logging::RotationSchedule::None,
            max_size_mb: 20,
            max_files: 10,
            max_age_days: 0,
            compress: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotterm_plugin::{CoreExtensions, SessionLogOpenRequest};
    use dotterm_protocol::ClientSource;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, SystemTime};

    fn action(session_id: Option<&str>) -> PluginActionRequest {
        PluginActionRequest {
            session_id: session_id.map(str::to_string),
            ..Default::default()
        }
    }

    struct Ctx {
        recording: AtomicBool,
    }

    #[async_trait]
    impl CorePluginContext for Ctx {
        async fn session_recording(&self, session_id: &str) -> Result<bool, TargetError> {
            if session_id != "s-1" {
                return Err(TargetError::new("not_found", "session not found"));
            }
            Ok(self.recording.load(Ordering::SeqCst))
        }

        async fn toggle_session_recording(&self, session_id: &str) -> Result<bool, TargetError> {
            let current = self.session_recording(session_id).await?;
            let next = !current;
            self.recording
                .store(next, Ordering::SeqCst);
            Ok(next)
        }
    }

    #[tokio::test]
    async fn core_plugin_registers_provider_and_handles_actions() {
        let plugin = LoggingPlugin::new();
        let mut ext = CoreExtensions::new();
        plugin.register(&mut ext).unwrap();
        assert!(ext.log_sink(LOGGING_PLUGIN_ID).is_some());

        let ctx = Ctx {
            recording: AtomicBool::new(false),
        };
        let stat = plugin
            .handle_action(LOGGING_ACTION_RECORDING_STATUS, &action(Some("s-1")), &ctx)
            .await
            .unwrap();
        assert_eq!(stat.data, Some(serde_json::json!({"recording": false})));
        let toggled = plugin
            .handle_action(LOGGING_ACTION_TOGGLE_RECORDING, &action(Some("s-1")), &ctx)
            .await
            .unwrap();
        assert_eq!(toggled.data, Some(serde_json::json!({"recording": true})));
        let err = plugin
            .handle_action(LOGGING_ACTION_TOGGLE_RECORDING, &action(None), &ctx)
            .await
            .unwrap_err();
        assert_eq!(err.code, "invalid_argument");
        let err = plugin
            .handle_action("bogus", &action(Some("s-1")), &ctx)
            .await
            .unwrap_err();
        assert_eq!(err.code, "plugin_action_unknown");
    }

    #[test]
    fn provider_opens_sink_and_writes_log() {
        let tmp = tempfile::tempdir().unwrap();
        let provider: Arc<dyn SessionLogProvider> = Arc::new(LoggingPlugin::new());
        let req = SessionLogOpenRequest {
            session_id: "s-9".into(),
            profile_id: "prof".into(),
            config: session_log_test_config(tmp.path()),
        };
        let mut sink = provider.open_session_log(&req).unwrap();
        sink.log_output(b"hello-log\n");
        assert!(sink.shutdown(Duration::from_secs(2)));
        let files: Vec<_> = fs::read_dir(tmp.path()).unwrap().flatten().collect();
        assert_eq!(files.len(), 1);
        let content = fs::read_to_string(files[0].path()).unwrap();
        assert_eq!(content, "hello-log\n");
    }

    #[test]
    fn cli_logs_lists_metadata_without_contents() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("prof-s-1.log"), "SECRET_LINE\n").unwrap();
        fs::write(tmp.path().join("prof-s-2.log.gz"), b"gz").unwrap();
        fs::write(tmp.path().join("other.txt"), "ignored").unwrap();
        fs::write(tmp.path().join(".hidden.log"), "ignored").unwrap();

        let plugin = LoggingCliPlugin::new();
        assert!(plugin.supports_command("logs"));
        assert!(!plugin.supports_command("other"));
        let out = plugin
            .run(
                "logs",
                &["--dir".into(), tmp.path().to_string_lossy().into_owned(), "--limit".into(), "1".into()],
            )
            .unwrap();
        assert_eq!(out.result, "logs");
        assert_eq!(out.data["plugin_id"], LOGGING_PLUGIN_ID);
        assert_eq!(out.data["exists"], true);
        assert_eq!(out.data["truncated"], true);
        let files = out.data["files"].as_array().unwrap();
        assert_eq!(files.len(), 1);
        assert!(files[0]["name"].as_str().unwrap().ends_with(".log") || files[0]["name"].as_str().unwrap().ends_with(".log.gz"));
        assert!(files[0]["bytes"].as_u64().unwrap() > 0);
        // Output never contains file contents.
        assert!(!out.data.to_string().contains("SECRET_LINE"));

        let err = plugin.run("logs", &["--limit=0".into()]).unwrap_err();
        assert_eq!(err.code, "invalid_argument");
        let err = plugin.run("logs", &["--bogus".into()]).unwrap_err();
        assert_eq!(err.code, "invalid_argument");
    }

    #[test]
    fn cli_logs_missing_dir_is_empty_not_error() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("missing");
        let plugin = LoggingCliPlugin::new();
        let out = plugin
            .run("logs", &["--dir".into(), missing.to_string_lossy().into_owned()])
            .unwrap();
        assert_eq!(out.data["exists"], false);
        assert!(out.data["files"].as_array().unwrap().is_empty());
    }

    #[test]
    fn accepts_source_enum_from_protocol_for_compat() {
        // Ensures the crate links protocol types used by the action contract.
        let _ = ClientSource::Gui;
        let _ = SystemTime::now().duration_since(UNIX_EPOCH).is_ok();
    }
}
