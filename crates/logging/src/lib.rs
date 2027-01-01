//! Logging infrastructure for rabby (docs/08 §1-§4, §6).
//!
//! - [`config`]: serde/JsonSchema configuration model shared with
//!   `crates/profile` (`global.logging`, `runtime.logging`) plus path resolution.
//! - [`time`]: injectable [`Clock`], RFC 3339 timestamps and file-name-safe
//!   timestamps in `local` / `utc` timezone.
//! - [`rotation`]: synchronous [`RollingWriter`] (time + size rotation, archive
//!   naming, compression, prefix-scoped retention cleanup).
//! - [`async_writer`]: bounded-queue non-blocking [`AsyncLogWriter`] with
//!   observable stats and bounded flush/shutdown.
//! - [`session`]: [`SessionLogSink`] for raw/text/jsonl session logs.
//! - [`tracing_fmt`]: tracing subscriber integration for the app/debug log.
//! - [`highlights`]: typed regex highlight rule model, validation and compiled
//!   line matching (docs/08 §5). Rendering overlays live in
//!   `rabby-terminal-render`.

pub mod ansi;
pub mod async_writer;
pub mod config;
pub mod highlights;
pub mod rotation;
pub mod session;
pub mod stats;
pub mod time;
pub mod tracing_fmt;

pub use ansi::{strip_ansi, AnsiStripper};
pub use async_writer::{AsyncLogWriter, LogSink, DROP_FLUSH_TIMEOUT};
pub use config::{
    default_base_dir, default_log_root, expand_path, group_dir_name, home_dir,
    render_filename_template, render_timestamp_template, resolve_app_dir, resolve_dir_path,
    safe_file_prefix, sanitize_prefix, validate_filename_template, validate_highlight_default_name,
    validate_log_dir,
    validate_timestamp_template, AppLogConfig, AppLogFormat, FilenameTemplateContext,
    HighlightGroupConfig, LogLevel, LoggingConfig, ResolvedAppLog, ResolvedRotation,
    ResolvedSessionLog, RotationConfig, RotationSchedule, SessionLogConfig, SessionLogFormat,
    SessionLogScope, TerminalLoggingConfig, Timezone, DEFAULT_FILENAME_TEMPLATE,
    DEFAULT_HIGHLIGHT_GROUP, DEFAULT_QUEUE_CAPACITY, DEFAULT_TIMESTAMP_TEMPLATE,
    FILENAME_TEMPLATE_VARIABLES, LOG_DIR_ENV, MAX_FILENAME_TEMPLATE_LEN,
    MAX_HIGHLIGHT_DEFAULT_NAME_LEN, MAX_TIMESTAMP_TEMPLATE_LEN, TIMESTAMP_TEMPLATE_VARIABLES,
    UNGROUPED_LOG_DIR,
};
pub use highlights::{
    compile_highlight_pattern, compile_highlight_pattern_for,
    compile_highlight_pattern_for_options, compile_highlight_rule_pattern,
    default_highlight_rules, unsafe_regex_reason, validate_highlight_rules,
    CompiledHighlightRule, HighlightAction, HighlightColor, HighlightColorError, HighlightField,
    HighlightFinding, HighlightFindingKind, HighlightMatchMode, HighlightPatternError,
    HighlightRule, HighlightRuleCache, HighlightRuleSet, HighlightScope, HighlightScopeKind,
    HighlightSeverity, HighlightStyle, ResolvedHighlightColor, TextHighlightSpan,
    HIGHLIGHT_LITERAL_CONTEXT_CHARS, MAX_HIGHLIGHT_PATTERN_LEN, MAX_HIGHLIGHT_RULES,
    MAX_HIGHLIGHT_SEGMENT_CHARS,
};
pub use rotation::RollingWriter;
pub use session::{LogError, SessionLogSink, SessionLogTarget, SESSION_CLOSE_TIMEOUT};
pub use stats::{WriterStats, WriterStatsSnapshot};
pub use time::{
    format_file_stamp, format_timestamp, Clock, ManualClock, SystemClock, TimestampFormatter,
};
pub use tracing_fmt::{
    init_app_logging, init_process_logging, AppEventFormatter, AppLoggingOptions,
    AsyncLogMakeWriter, LoggingGuard, ProcessLogging, ProcessLoggingOptions, PROCESS_LOG_CLI,
    PROCESS_LOG_GUI, PROCESS_LOG_MCP,
};

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone as _;
    use std::path::PathBuf;

    #[test]
    fn defaults_match_docs_13() {
        let cfg = LoggingConfig::default();
        assert_eq!(cfg.level(), LogLevel::Info);
        assert!(cfg.level.is_none());
        assert!(!cfg.terminal_input);
        assert_eq!(cfg.timezone, Timezone::Local);
        assert!(cfg.app.enabled);
        assert!(cfg.app.dir.is_none());
        assert_eq!(cfg.app.format, AppLogFormat::Text);
        let app_rot = cfg.app.resolved_rotation();
        assert_eq!(app_rot.schedule, RotationSchedule::None);
        assert_eq!(app_rot.max_size_mb, 1);
        assert_eq!(app_rot.max_files, 5);
        assert_eq!(app_rot.max_age_days, 0);
        assert!(!app_rot.compress);
        assert!(!cfg.sessions.enabled);
        assert!(!cfg.sessions.feature_enabled);
        assert!(cfg.sessions.dir.is_none());
        assert_eq!(cfg.sessions.format, SessionLogFormat::Text);
        assert!(cfg.sessions.timestamps);
        let sess_rot = cfg.sessions.resolved_rotation();
        assert_eq!(sess_rot.schedule, RotationSchedule::Daily);
        assert_eq!(sess_rot.max_size_mb, 50);
        assert_eq!(sess_rot.max_files, 20);
        assert_eq!(sess_rot.max_age_days, 30);
        assert!(!sess_rot.compress);
        assert_eq!(cfg.highlights.len(), 8);
        assert!(cfg.highlights.iter().any(|rule| rule.id == "ipv4"));
        assert!(cfg.highlights.iter().any(|rule| rule.id == "version"));
        assert!(cfg.highlights.iter().any(|rule| rule.id == "hex"));
        assert!(!cfg.highlights_enabled);
        assert!(cfg.highlight_groups.is_empty());
        assert!(cfg.highlight_enabled_profiles.is_empty());
        assert!(cfg.highlight_bindings.is_empty());
        assert!(cfg.highlight_default_name.is_empty());
        assert!(validate_highlight_default_name("").is_ok());
        assert!(validate_highlight_default_name("常用规则").is_ok());
        assert!(validate_highlight_default_name("   ").is_err());
        assert!(validate_highlight_default_name("bad\nname").is_err());
        assert!(validate_highlight_default_name(&"x".repeat(MAX_HIGHLIGHT_DEFAULT_NAME_LEN)).is_ok());
        assert!(validate_highlight_default_name(&"x".repeat(MAX_HIGHLIGHT_DEFAULT_NAME_LEN + 1)).is_err());
    }

    #[test]
    fn highlight_groups_resolve_by_session_and_enabled() {
        let cfg: LoggingConfig = serde_json::from_str(
            r##"{
                "highlights_enabled": true,
                "highlights": [{"id":"default","pattern":"DEFAULT"}],
                "highlight_groups": {
                    "prod": {
                        "name": "Prod",
                        "sessions": ["prod-ssh", "prod-db"],
                        "rules": [{"id":"prod","pattern":"PROD"}]
                    },
                    "web": {
                        "name": "Web",
                        "sessions": ["web-app"],
                        "rules": [{"id":"web","pattern":"WEB"}]
                    },
                    "off": {
                        "enabled": false,
                        "sessions": ["quiet"],
                        "rules": [{"id":"never","pattern":"NEVER"}]
                    }
                }
            }"##,
        )
        .unwrap();
        // Unbound session (including built-in ones) -> default group.
        let r = cfg.resolve_highlight_rules("windows-pwsh");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].id, "default");
        // Session bound to "prod".
        let r = cfg.resolve_highlight_rules("prod-ssh");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].id, "prod");
        let r = cfg.resolve_highlight_rules("prod-db");
        assert_eq!(r[0].id, "prod");
        // Session bound to "web".
        let r = cfg.resolve_highlight_rules("web-app");
        assert_eq!(r[0].id, "web");
        // Binding to a disabled group turns highlighting off for that session.
        assert!(cfg.resolve_highlight_rules("quiet").is_empty());
        // Master switch off -> no highlights anywhere.
        let mut off = cfg.clone();
        off.highlights_enabled = false;
        assert!(off.resolve_highlight_rules("prod-ssh").is_empty());
    }

    #[test]
    fn highlight_match_mode_literal_vs_regex() {
        use crate::highlights::{compile_highlight_pattern_for, HighlightMatchMode};
        let lit = compile_highlight_pattern_for("a.b[0]", HighlightMatchMode::Literal).unwrap();
        assert!(lit.is_match("xx a.b[0] yy"));
        assert!(!lit.is_match("axb0"));
        let re = compile_highlight_pattern_for("a.b[0]", HighlightMatchMode::Regex).unwrap();
        assert!(re.is_match("axb0"));
        assert!(!re.is_match("a.b[0]"));
        let cfg: LoggingConfig = serde_json::from_str(
            r##"{"highlights":[{"id":"lit","pattern":"ERROR [x]","match_mode":"literal"}]}"##,
        )
        .unwrap();
        assert_eq!(cfg.highlights[0].match_mode, HighlightMatchMode::Literal);
    }

    #[test]
    fn minimal_section_fills_context_defaults() {
        // Only level set: everything else defaults.
        let cfg: LoggingConfig = serde_json::from_str(r#"{"level":"debug"}"#).unwrap();
        assert_eq!(cfg.level(), LogLevel::Debug);
        assert!(!cfg.terminal_input);
        assert!(cfg.app.enabled);
        assert_eq!(cfg.sessions.resolved_rotation().max_size_mb, 50);
        assert_eq!(cfg.app.resolved_rotation().max_size_mb, 1);
        assert_eq!(cfg.app.resolved_rotation().max_files, 5);

        // Partial rotation keeps context defaults for unset fields.
        let cfg: LoggingConfig = serde_json::from_str(
            r#"{"sessions":{"enabled":true,"rotation":{"schedule":"hourly","max_size_mb":5}}}"#,
        )
        .unwrap();
        let rot = cfg.sessions.resolved_rotation();
        assert_eq!(rot.schedule, RotationSchedule::Hourly);
        assert_eq!(rot.max_size_mb, 5);
        assert_eq!(rot.max_files, 20);
        assert_eq!(rot.max_age_days, 30);

        // Unknown fields are rejected.
        assert!(serde_json::from_str::<LoggingConfig>(r#"{"bogus":1}"#).is_err());
        assert!(serde_json::from_str::<RotationConfig>(r#"{"max_size_mb":1,"bogus":1}"#).is_err());
        assert!(serde_json::from_str::<LoggingConfig>(r#"{"timezone":"mars"}"#).is_err());
        assert!(serde_json::from_str::<LoggingConfig>(r#"{"app":{"format":"xml"}}"#).is_err());
        assert!(
            serde_json::from_str::<LoggingConfig>(r#"{"sessions":{"format":"yaml"}}"#).is_err()
        );
        assert!(
            serde_json::from_str::<LoggingConfig>(r#"{"sessions":{"rotation":{"schedule":"never"}}}"#)
                .is_err()
        );
    }

    #[test]
    fn highlights_parse_into_typed_rules() {
        let cfg: LoggingConfig = serde_json::from_str(
            r##"{"highlights":[{"id":"errors","pattern":"(?i)error","scope":"terminal_output","style":{"fg":"#FF6B6B"},"priority":100}]}"##,
        )
        .unwrap();
        assert_eq!(cfg.highlights.len(), 1);
        let rule = &cfg.highlights[0];
        assert_eq!(rule.id, "errors");
        assert_eq!(rule.pattern, "(?i)error");
        assert_eq!(rule.scope, HighlightScope::TerminalOutput);
        assert_eq!(rule.style.fg, Some(HighlightColor::Hex("#FF6B6B".into())));
        assert_eq!(rule.priority, 100);
        assert_eq!(rule.action, HighlightAction::Highlight);
        assert!(rule.enabled);
        assert_eq!(rule.name, None);
    }

    #[test]
    fn session_log_resolution_layers_terminal_override_over_global() {
        let cfg: LoggingConfig = serde_json::from_str(
            r#"{
                "terminal_input": true,
                "timezone": "utc",
                "sessions": {
                    "feature_enabled": true,
                    "enabled": false,
                    "format": "jsonl",
                    "timestamps": false,
                    "rotation": {"schedule": "daily", "max_size_mb": 50, "max_files": 20, "max_age_days": 30, "compress": false}
                }
            }"#,
        )
        .unwrap();
        // No override: global values, disabled.
        let base = cfg.resolve_session_log(None);
        assert!(!base.enabled);
        assert!(base.input);
        assert!(base.output);
        assert_eq!(base.format, SessionLogFormat::Jsonl);
        assert!(!base.timestamps);
        assert_eq!(base.rotation.max_size_mb, 50);
        assert_eq!(base.timezone, Timezone::Utc);

        // runtime.logging output:true enables session logging and overrides format/rotation.
        let ov: TerminalLoggingConfig = serde_json::from_str(
            r#"{"output":true,"input":false,"format":"text","rotation":{"schedule":"hourly","max_size_mb":5,"compress":true}}"#,
        )
        .unwrap();
        let res = cfg.resolve_session_log(Some(&ov));
        assert!(res.enabled);
        assert!(!res.input);
        assert!(res.output);
        assert_eq!(res.format, SessionLogFormat::Text);
        assert_eq!(res.rotation.schedule, RotationSchedule::Hourly);
        assert_eq!(res.rotation.max_size_mb, 5);
        assert_eq!(res.rotation.max_files, 20); // inherited from global
        assert_eq!(res.rotation.max_age_days, 30);
        assert!(res.rotation.compress);

        // Applied twice: same result (idempotent overlay).
        assert_eq!(cfg.resolve_session_log(Some(&ov)), res);

        // runtime.logging with only format does not enable logging by itself.
        let only_format: TerminalLoggingConfig = serde_json::from_str(r#"{"format":"text"}"#).unwrap();
        let res = cfg.resolve_session_log(Some(&only_format));
        assert!(!res.enabled);
        assert_eq!(res.format, SessionLogFormat::Text);

        // runtime.logging.enabled=false explicitly disables even if global enabled.
        let disabled_global: LoggingConfig = serde_json::from_str(
            r#"{"sessions":{"feature_enabled":true,"enabled":true,"format":"raw"}}"#,
        )
        .unwrap();
        assert!(disabled_global.resolve_session_log(None).enabled);
        let off: TerminalLoggingConfig = serde_json::from_str(r#"{"enabled":false,"output":true}"#).unwrap();
        assert!(!disabled_global.resolve_session_log(Some(&off)).enabled);
        // input:true also enables.
        let input_only: TerminalLoggingConfig = serde_json::from_str(r#"{"input":true}"#).unwrap();
        let res = cfg.resolve_session_log(Some(&input_only));
        assert!(res.enabled);
        assert!(res.input);
    }

    #[test]
    fn app_log_resolution_uses_configured_dir_and_fixed_rotation() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("custom-logs");
        let dir_json = serde_json::to_string(&dir.to_string_lossy()).unwrap();
        let cfg: LoggingConfig = serde_json::from_str(&format!(
            r#"{{
                "level": "warn",
                "timezone": "utc",
                "app": {{
                    "enabled": true,
                    "dir": {dir_json},
                    "format": "jsonl"
                }}
            }}"#
        ))
        .unwrap();
        let res = cfg.resolve_app_log();
        assert!(res.enabled);
        assert_eq!(res.level, LogLevel::Warn);
        assert_eq!(res.timezone, Timezone::Utc);
        assert_eq!(res.format, AppLogFormat::Jsonl);
        // App log rotation is fixed at 5 × 1 MiB.
        assert_eq!(res.rotation.schedule, RotationSchedule::None);
        assert_eq!(res.rotation.max_size_mb, 1);
        assert_eq!(res.rotation.max_files, 5);
        assert_eq!(res.rotation.max_age_days, 0);
        assert!(!res.rotation.compress);
        assert_eq!(res.dir, dir);
        // `logging.app.rotation` is rejected by `deny_unknown_fields`.
        assert!(serde_json::from_str::<LoggingConfig>(
            r#"{"app":{"rotation":{"max_size_mb":1}}}"#
        )
        .is_err());
    }

    #[test]
    fn session_log_group_and_profile_defaults_layer_in_order() {
        let cfg: LoggingConfig = serde_json::from_str(
            r#"{
                "sessions": {
                    "feature_enabled": true,
                    "enabled": false,
                    "group_defaults": {"prod": true, "dev": false},
                    "profile_defaults": {"prod-b": false, "dev-a": true}
                }
            }"#,
        )
        .unwrap();
        assert!(!cfg.resolve_session_log_for(None, "", None).enabled);
        assert!(cfg.resolve_session_log_for(None, "prod-a", Some("prod")).enabled);
        assert!(cfg.resolve_session_log_for(None, "dev-a", Some("dev")).enabled);
        assert!(!cfg.resolve_session_log_for(None, "prod-b", Some("prod")).enabled);
        // runtime.logging still wins over group/profile defaults.
        let off: TerminalLoggingConfig = serde_json::from_str(r#"{"enabled":false}"#).unwrap();
        assert!(!cfg
            .resolve_session_log_for(Some(&off), "prod-a", Some("prod"))
            .enabled);
    }

    #[test]
    fn session_log_feature_master_switch_blocks_auto_recording() {
        // Missing field defaults to disabled.
        let cfg: LoggingConfig = serde_json::from_str(
            r#"{"sessions":{"enabled":true}}"#,
        )
        .unwrap();
        assert!(!cfg.sessions.feature_enabled);
        assert!(!cfg.resolve_session_log(None).enabled);

        // Explicit master switch on restores auto recording.
        let enabled: LoggingConfig = serde_json::from_str(
            r#"{"sessions":{"feature_enabled":true,"enabled":true}}"#,
        )
        .unwrap();
        assert!(enabled.sessions.feature_enabled);
        assert!(enabled.resolve_session_log(None).enabled);

        // Master switch off overrides default-on, group/profile flags and
        // runtime.logging overrides.
        let cfg: LoggingConfig = serde_json::from_str(
            r#"{
                "sessions": {
                    "feature_enabled": false,
                    "enabled": true,
                    "group_defaults": {"prod": true},
                    "profile_defaults": {"prod-a": true}
                }
            }"#,
        )
        .unwrap();
        assert!(!cfg.sessions.feature_enabled);
        assert!(!cfg.resolve_session_log(None).enabled);
        assert!(!cfg.resolve_session_log_for(None, "prod-a", Some("prod")).enabled);
        let on: TerminalLoggingConfig =
            serde_json::from_str(r#"{"enabled":true,"output":true}"#).unwrap();
        assert!(!cfg.resolve_session_log_for(Some(&on), "prod-a", Some("prod")).enabled);
        // Sub-configuration format/rotation uses the default Text format.
        let resolved = cfg.resolve_session_log(None);
        assert_eq!(resolved.format, SessionLogFormat::Text);
        assert_eq!(resolved.rotation.max_size_mb, 50);
    }

    #[test]
    fn highlight_group_bindings_and_disabled_overrides() {
        let cfg: LoggingConfig = serde_json::from_str(
            r##"{
                "highlights_enabled": true,
                "highlights": [{"id":"default","pattern":"DEFAULT"}],
                "highlight_groups": {
                    "prod": {
                        "name": "Prod",
                        "groups": ["prod-group"],
                        "rules": [{"id":"prod","pattern":"PROD"}]
                    },
                    "web": {
                        "name": "Web",
                        "sessions": ["web-app"],
                        "rules": [{"id":"web","pattern":"WEB"}]
                    }
                },
                "highlight_disabled_groups": ["quiet-group"],
                "highlight_disabled_sessions": ["web-app"]
            }"##,
        )
        .unwrap();
        // Session-level disabled override wins even if bound by group.
        assert!(cfg.resolve_highlight_rules_for("web-app", Some("prod-group")).is_empty());
        // Group binding applies when no session-level binding exists.
        assert_eq!(cfg.resolve_highlight_rules_for("plain", Some("prod-group"))[0].id, "prod");
        // Explicitly disabled group turns highlighting off.
        assert!(cfg.resolve_highlight_rules_for("plain", Some("quiet-group")).is_empty());
        // Unmatched sessions fall back to default rules.
        assert_eq!(cfg.resolve_highlight_rules_for("plain", None)[0].id, "default");
    }

    #[test]
    fn highlight_default_group_can_point_to_a_named_group() {
        let cfg: LoggingConfig = serde_json::from_str(
            r##"{
                "highlights_enabled": true,
                "highlights": [{"id":"default","pattern":"DEFAULT"}],
                "highlight_groups": {
                    "prod": {
                        "name": "Prod",
                        "rules": [{"id":"prod","pattern":"PROD"}]
                    },
                    "quiet": {
                        "name": "Quiet",
                        "enabled": false,
                        "rules": [{"id":"never","pattern":"NEVER"}]
                    },
                    "ops": {
                        "name": "Ops",
                        "sessions": ["ops-box"],
                        "rules": [{"id":"ops","pattern":"OPS"}]
                    }
                },
                "highlight_default_group": "prod"
            }"##,
        )
        .unwrap();
        // Unbound sessions (including built-in ones) use the named default.
        assert_eq!(cfg.resolve_highlight_rules("windows-pwsh")[0].id, "prod");
        assert_eq!(cfg.resolve_highlight_rules_for("plain", None)[0].id, "prod");
        assert_eq!(
            cfg.resolve_highlight_rules_for("other-group", Some("unbound-group"))[0].id,
            "prod"
        );
        // Explicit session binding still wins over the default group.
        assert_eq!(cfg.resolve_highlight_rules("ops-box")[0].id, "ops");

        // A disabled named default group turns highlighting off.
        let mut quiet = cfg.clone();
        quiet.highlight_default_group = "quiet".into();
        assert!(quiet.resolve_highlight_rules("windows-pwsh").is_empty());

        // Unknown / empty / "default" values fall back to `logging.highlights`.
        let mut missing = cfg.clone();
        missing.highlight_default_group = "missing".into();
        assert_eq!(missing.resolve_highlight_rules("windows-pwsh")[0].id, "default");
        let mut default_sentinel = cfg.clone();
        default_sentinel.highlight_default_group = "default".into();
        assert_eq!(
            default_sentinel.resolve_highlight_rules("windows-pwsh")[0].id,
            "default"
        );
    }

    #[test]
    fn dir_validation_rejects_empty_control_and_invalid_chars() {
        assert!(validate_log_dir("logs/sessions").is_ok());
        assert!(validate_log_dir("~/.local/state/rabby/logs").is_ok());
        assert!(validate_log_dir("C:\\Users\\me\\logs").is_ok());
        assert!(validate_log_dir("").is_err());
        assert!(validate_log_dir("   ").is_err());
        assert!(validate_log_dir("bad\0path").is_err());
        assert!(validate_log_dir("bad\npath").is_err());
        assert!(validate_log_dir("bad:path*").is_err());
        assert!(validate_log_dir("bad|path").is_err());
        assert!(validate_log_dir("bad?path").is_err());
    }

    #[test]
    fn expand_path_supports_tilde_and_env_vars() {
        // Tilde expands to the home directory when HOME/USERPROFILE is set.
        if let Some(home) = home_dir() {
            assert_eq!(expand_path("~"), home);
            assert_eq!(expand_path("~/logs"), home.join("logs"));
        }
        let var = "PT_LOGGING_TEST_DIR_9F2C";
        std::env::set_var(var, "/expanded/root");
        assert_eq!(expand_path("$PT_LOGGING_TEST_DIR_9F2C/logs"), PathBuf::from("/expanded/root/logs"));
        assert_eq!(expand_path("${PT_LOGGING_TEST_DIR_9F2C}/logs"), PathBuf::from("/expanded/root/logs"));
        assert_eq!(expand_path("%PT_LOGGING_TEST_DIR_9F2C%/logs"), PathBuf::from("/expanded/root/logs"));
        // Undefined variables stay literal instead of silently expanding to empty.
        assert_eq!(expand_path("$PT_UNDEFINED_VAR_XYZ/logs"), PathBuf::from("$PT_UNDEFINED_VAR_XYZ/logs"));
        std::env::remove_var(var);
    }

    #[test]
    fn default_log_root_is_platform_specific_and_relative_dirs_anchor_to_base() {
        let root = default_log_root();
        let text = root.to_string_lossy().to_lowercase();
        assert!(text.contains("rabby"), "unexpected default log root: {text}");
        #[cfg(windows)]
        assert!(text.ends_with("rabby\\logs") || text.ends_with("rabby/logs"), "{text}");
        #[cfg(target_os = "linux")]
        assert!(text.ends_with("rabby/logs"), "{text}");

        // Relative `logs/sessions` resolves under the base data dir.
        let resolved = resolve_dir_path("logs/sessions");
        assert!(resolved.is_absolute(), "{resolved:?}");
        assert!(
            resolved.ends_with("logs/sessions") || resolved.ends_with("logs\\sessions"),
            "{resolved:?}"
        );
        let abs = tempfile::tempdir().unwrap();
        let abs_dir = abs.path().join("abs-logs");
        assert_eq!(resolve_dir_path(&abs_dir.to_string_lossy()), abs_dir);
    }

    #[test]
    fn session_dir_defaults_to_sessions_under_log_root() {
        let cfg = SessionLogConfig::default();
        assert_eq!(cfg.resolve_dir(), default_log_root().join("sessions"));
        let cfg: SessionLogConfig = serde_json::from_str(r#"{"dir":"~/custom"}"#).unwrap();
        if let Some(home) = home_dir() {
            assert_eq!(cfg.resolve_dir(), home.join("custom"));
        }
    }

    #[test]
    fn safe_prefixes_sanitize_unsafe_characters() {
        assert_eq!(safe_file_prefix("windows-pwsh", "s-1"), "windows-pwsh-s-1");
        assert_eq!(safe_file_prefix("my profile/x", "s:1"), "my_profile_x-s_1");
        assert_eq!(sanitize_prefix(""), "app");
    }

    #[test]
    fn client_process_log_files_are_independent_and_sanitized() {
        for (prefix, expected) in [
            (PROCESS_LOG_CLI, "rabby-cli.log"),
            (PROCESS_LOG_GUI, "rabby-gui.log"),
            (PROCESS_LOG_MCP, "rabby-mcp.log"),
        ] {
            assert_eq!(format!("{}.log", sanitize_prefix(prefix)), expected);
            assert_ne!(prefix, "core");
        }
    }

    #[test]
    fn session_log_defaults_include_templates_scope_and_rotation_limits() {
        let cfg = LoggingConfig::default();
        assert_eq!(cfg.sessions.filename_template, DEFAULT_FILENAME_TEMPLATE);
        assert_eq!(cfg.sessions.timestamp_template, DEFAULT_TIMESTAMP_TEMPLATE);
        assert_eq!(cfg.sessions.scope, SessionLogScope::Output);
        assert!(!cfg.sessions.skip_empty_lines);
        assert!(!cfg.sessions.group_dirs);
        assert!(cfg.sessions.strip_ansi);
        let rot = cfg.sessions.resolved_rotation();
        assert_eq!(rot.max_duration_hours, 0);
        assert_eq!(rot.max_lines, 0);
        // JSON deserialization fills the defaults for older/minimal documents.
        let parsed: LoggingConfig = serde_json::from_str(r#"{"sessions":{}}"#).unwrap();
        assert_eq!(parsed.sessions.filename_template, DEFAULT_FILENAME_TEMPLATE);
        assert_eq!(
            parsed.sessions.timestamp_template,
            DEFAULT_TIMESTAMP_TEMPLATE
        );
        assert_eq!(parsed.sessions.scope, SessionLogScope::Output);
    }

    #[test]
    fn filename_template_validation_and_rendering() {
        assert!(validate_filename_template("{profile}-{session}").is_ok());
        assert!(validate_filename_template("{date}_{time}_{timestamp}-{group}").is_ok());
        for bad in [
            "",
            "   ",
            "{unknown}",
            "{profile",
            "profile}",
            "{profile}-{session}/x",
            "..\\escape",
            "a:b",
            "a*b",
            ".hidden",
            "trailing.",
            "a..b",
            "{}",
        ] {
            assert!(
                validate_filename_template(bad).is_err(),
                "expected invalid filename template: {bad:?}"
            );
        }
        let ctx = FilenameTemplateContext {
            profile_id: "my profile/x",
            session_id: "s:1",
            group: Some("work team/1"),
            date: "2026-12-23",
            time: "21-30-00",
            timestamp: "2026-12-23T21-30-00",
        };
        assert_eq!(
            render_filename_template("{profile}-{session}.{date}_{time}", &ctx).unwrap(),
            "my_profile_x-s_1.2026-12-23_21-30-00"
        );
        assert_eq!(
            render_filename_template("{group}--{session}", &ctx).unwrap(),
            "work_team_1--s_1"
        );
        assert_eq!(
            render_filename_template("log-{timestamp}", &ctx).unwrap(),
            "log-2026-12-23T21-30-00"
        );
    }

    #[test]
    fn timestamp_template_validation_and_timezone_rendering() {
        assert!(validate_timestamp_template("{rfc3339}").is_ok());
        assert!(validate_timestamp_template("[{date} {time_ms}]").is_ok());
        for bad in ["", "  ", "{bogus}", "{date", "date}", "{date}\n{time}"] {
            assert!(
                validate_timestamp_template(bad).is_err(),
                "expected invalid timestamp template: {bad:?}"
            );
        }
        let dt = chrono::Utc
            .with_ymd_and_hms(2026, 12, 23, 13, 30, 0)
            .unwrap()
            + chrono::Duration::milliseconds(123);
        let local = TimestampFormatter::with_fixed_offset(Timezone::Local, 8 * 60);
        assert_eq!(
            render_timestamp_template(
                "{date} {time} {time_ms} {offset} {epoch} {epoch_ms}",
                &local,
                dt
            )
            .unwrap(),
            "2026-12-23 21:30:00 21:30:00.123 +08:00 1798032600 1798032600123"
        );
        assert_eq!(
            render_timestamp_template("{rfc3339}|{offset}", &local, dt).unwrap(),
            "2026-12-23T21:30:00.123+08:00|+08:00"
        );
        let utc = TimestampFormatter::new(Timezone::Utc);
        assert_eq!(
            render_timestamp_template("{rfc3339} {offset}", &utc, dt).unwrap(),
            "2026-12-23T13:30:00.123Z Z"
        );
        // Empty template falls back to RFC 3339.
        assert_eq!(
            render_timestamp_template("", &utc, dt).unwrap(),
            "2026-12-23T13:30:00.123Z"
        );
    }

    #[test]
    fn scope_and_group_directories_resolve_into_session_log_config() {
        let cfg: LoggingConfig = serde_json::from_str(
            r#"{"sessions":{"scope":"input","skip_empty_lines":true,"group_dirs":true,"filename_template":"{group}-{session}","timestamp_template":"{date} {time}"}}"#,
        )
        .unwrap();
        let resolved = cfg.resolve_session_log_for(None, "prod-a", Some("work team/1"));
        assert!(resolved.input);
        assert!(!resolved.output);
        assert!(resolved.skip_empty_lines);
        assert!(resolved.group_dirs);
        assert_eq!(resolved.filename_template, "{group}-{session}");
        assert_eq!(resolved.timestamp_template, "{date} {time}");
        assert_eq!(resolved.profile_group.as_deref(), Some("work team/1"));
        assert!(resolved.resolve_dir().ends_with("work_team_1"));

        let both: LoggingConfig =
            serde_json::from_str(r#"{"sessions":{"scope":"both"}}"#).unwrap();
        let resolved = both.resolve_session_log_for(None, "prod-b", Some("__builtin__"));
        assert!(resolved.input && resolved.output);
        assert!(resolved.resolve_dir().ends_with("sessions"));

        let ungrouped = both.resolve_session_log_for(None, "plain", None);
        assert!(!ungrouped.group_dirs);
        assert!(ungrouped.resolve_dir().ends_with("sessions"));

        let mut with_dirs = both.clone();
        with_dirs.sessions.group_dirs = true;
        let builtin = with_dirs.resolve_session_log_for(None, "prod-b", Some("__builtin__"));
        assert!(builtin.resolve_dir().ends_with("builtin"));
        let ungrouped = with_dirs.resolve_session_log_for(None, "plain", None);
        assert!(ungrouped.resolve_dir().ends_with("ungrouped"));
        let ssh = with_dirs.resolve_session_log_for(None, "auto-ssh", Some("__sshconfig__"));
        assert!(ssh.resolve_dir().ends_with("sshconfig"));

        // terminal_input remains a top-level safety override.
        let ti: LoggingConfig =
            serde_json::from_str(r#"{"terminal_input":true,"sessions":{"scope":"output"}}"#)
                .unwrap();
        let resolved = ti.resolve_session_log(None);
        assert!(resolved.input && resolved.output);
    }
}
