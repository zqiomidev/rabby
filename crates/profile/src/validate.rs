//! L2 JSON Schema + L3 semantic validation.

use std::collections::HashSet;
#[cfg(feature = "validation")]
use std::sync::OnceLock;

use rabby_protocol::Diagnostic;
use serde_json::Value;

use crate::{
    diagnostic::{diagnostic, Format, SpanMap, SourceRange},
    inherit::ResolvedProfile,
    model::{
        from_value, parse_mcp_bind_addr, ConnectionConfig, Profile, ProfileKind,
        KEYMAP_ACTIONS, SUPPORTED_SCHEMA_VERSION,
    },
    parse::parse,
};

#[cfg(feature = "validation")]
use crate::model::json_schema;

/// Built-in semantic icon names (docs/03 §4, docs/07 §2.6) that override the
/// GUI auto-detected shell/profile badge. `file:`/path values are intentionally
/// not accepted; unknown names produce a warning and fall back to shell default.
pub const SEMANTIC_ICON_NAMES: &[&str] = &[
    "git-bash",
    "bash",
    "cmd",
    "powershell",
    "pwsh",
    "wsl",
    "ubuntu",
    "debian",
    "ssh",
    "serial",
    "telnet",
    "terminal",
    "local",
    "server",
];

/// Validate `#RRGGBB` or `#RRGGBBAA` (theme color format, docs/07 §5).
pub fn is_valid_hex_color(raw: &str) -> bool {
    let Some(hex) = raw.strip_prefix('#') else {
        return false;
    };
    matches!(hex.len(), 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit())
}

/// Safe custom icon pack file stem for `icon: custom:<name>`.
pub fn is_valid_custom_icon_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[cfg(feature = "validation")]
static VALIDATOR: OnceLock<jsonschema::JSONSchema> = OnceLock::new();

/// Compiled JSON Schema 2020-12 validator (compiled exactly once, reused).
#[cfg(feature = "validation")]
pub fn schema_validator() -> &'static jsonschema::JSONSchema {
    VALIDATOR.get_or_init(|| {
        let schema = json_schema();
        jsonschema::JSONSchema::options()
            .with_draft(jsonschema::Draft::Draft202012)
            .compile(&schema)
            .expect("generated Profile schema must be valid")
    })
}

/// Additional context available to the Profile Registry when validating a document.
#[derive(Debug, Default)]
pub struct SemanticContext<'a> {
    /// All known Profile ids; used to detect duplicate ids and missing `extends` targets.
    pub known_ids: Option<&'a HashSet<String>>,
    /// Known `kind: theme` Profile ids.
    pub known_themes: Option<&'a HashSet<String>>,
    /// File that owns each id (for duplicate-id diagnostics).
    pub id_owner: Option<&'a std::collections::BTreeMap<String, String>>,
}

#[derive(Debug, Clone)]
pub struct ValidationReport {
    pub value: Option<Value>,
    pub profile: Option<Profile>,
    pub spans: SpanMap,
    pub diagnostics: Vec<Diagnostic>,
}

impl ValidationReport {
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.severity == "error")
    }
}

/// Parse and validate raw Profile text through L1, L2 and L3.
pub fn validate_text(
    text: &str,
    format: Format,
    file: &str,
    ctx: &SemanticContext<'_>,
) -> ValidationReport {
    let parsed = match parse(text, format, file) {
        Ok(p) => p,
        Err(diagnostics) => {
            return ValidationReport {
                value: None,
                profile: None,
                spans: SpanMap::empty(),
                diagnostics,
            }
        }
    };
    let (profile, diagnostics) = validate_value(&parsed.value, &parsed.spans, file, ctx);
    ValidationReport {
        value: Some(parsed.value),
        profile,
        spans: parsed.spans,
        diagnostics,
    }
}

/// Validate a resolved (merged + variable-expanded) Profile and attribute every
/// diagnostic to the source file that defines the offending field.
///
/// `spans_by_file` maps origin file paths (as recorded in
/// [`ResolvedProfile::sources`]) to their per-file [`SpanMap`]. Diagnostics
/// whose pointer comes from an inherited field are reported against that
/// inherited file with its own line/column range (docs/04 §6.4); unknown
/// files fall back to line 1 column 1 while keeping the correct `file` and
/// `pointer` so callers can still locate the defining field.
pub fn validate_resolved(
    resolved: &ResolvedProfile,
    spans_by_file: &std::collections::BTreeMap<String, SpanMap>,
    ctx: &SemanticContext<'_>,
) -> Vec<Diagnostic> {
    let root_file = resolved
        .origin_of("")
        .or_else(|| resolved.chain.last().map(|_| ""))
        .unwrap_or("");
    let empty_spans = SpanMap::empty();
    let (_, mut diagnostics) = validate_value(&resolved.value, &empty_spans, root_file, ctx);
    // Metadata-only fields never come from inheritance diagnostics; drop them
    // when they would mislead about an unrelated origin.
    for diag in &mut diagnostics {
        let origin = resolved
            .origin_of(&diag.pointer)
            .unwrap_or(root_file)
            .to_string();
        diag.file = origin.clone();
        if let Some(spans) = spans_by_file.get(&origin) {
            let range = spans.range_for(&diag.pointer);
            diag.start_line = range.start_line;
            diag.start_column = range.start_column;
            diag.end_line = range.end_line;
            diag.end_column = range.end_column;
        } else {
            diag.start_line = 1;
            diag.start_column = 1;
            diag.end_line = 1;
            diag.end_column = 1;
        }
    }
    diagnostics
}

/// Run L2 + L3 on an already parsed JSON value.
pub fn validate_value(
    value: &Value,
    spans: &SpanMap,
    file: &str,
    ctx: &SemanticContext<'_>,
) -> (Option<Profile>, Vec<Diagnostic>) {
    let mut diagnostics = Vec::new();

    // L2: JSON Schema 2020-12
    #[cfg(feature = "validation")]
    if let Err(errors) = schema_validator().validate(value) {
        for err in errors {
            let raw_pointer = err.instance_path.to_string();
            let raw_msg = err.to_string();
            let (pointer, code, msg) = refine_schema_error(value, &raw_pointer, &raw_msg)
                .unwrap_or_else(|| {
                    let code = if raw_pointer.ends_with("/port") {
                        "profile.schema.port_range"
                    } else if raw_pointer.ends_with("/opacity") {
                        "profile.schema.opacity_range"
                    } else {
                        "profile.schema.invalid_value"
                    };
                    (raw_pointer, code, raw_msg)
                });
            diagnostics.push(diagnostic(
                "error",
                code,
                msg,
                "l2-schema",
                file,
                spans.range_for(&pointer),
                &pointer,
            ));
        }
    }

    // Typed model (needed for L3 checks).
    let profile = match from_value(value.clone()) {
        Ok(p) => Some(p),
        Err(e) => {
            diagnostics.push(diagnostic(
                "error",
                "profile.semantic.deserialize",
                e.to_string(),
                "l3-semantic",
                file,
                SourceRange::at(1, 1),
                "",
            ));
            None
        }
    };

    if let Some(p) = &profile {
        semantic_checks(p, value, spans, file, ctx, &mut diagnostics);
    }
    // Logging checks also run on the raw value so invalid enum values get a
    // precise pointer even when typed deserialization fails.
    crate::logging_checks::validate_logging(profile.as_ref(), value, spans, file, &mut diagnostics);
    (profile, diagnostics)
}

/// Pinpoint schema failures produced by `oneOf`/`anyOf` union branches and
/// `additionalProperties` so diagnostics land on the exact offending key.
#[cfg(feature = "validation")]
fn refine_schema_error(
    root: &Value,
    pointer: &str,
    msg: &str,
) -> Option<(String, &'static str, String)> {
    if msg.contains("was unexpected") {
        let start = msg.find('\'')?;
        let rest = &msg[start + 1..];
        let end = rest.find('\'')?;
        let key = &rest[..end];
        let child = if pointer.is_empty() {
            format!("/{key}")
        } else {
            format!("{pointer}/{key}")
        };
        return Some((
            child,
            "profile.schema.unknown_field",
            format!("unknown field '{key}' is not allowed"),
        ));
    }
    if msg.contains("anyOf") || msg.contains("oneOf") {
        let obj = pointer_lookup(root, pointer)?;
        if let Some(port) = obj.get("port") {
            if port
                .as_u64()
                .map(|p| p == 0 || p > u16::MAX as u64)
                .unwrap_or(false)
            {
                return Some((
                    format!("{pointer}/port"),
                    "profile.schema.port_range",
                    "port must be between 1 and 65535".into(),
                ));
            }
        }
        if let Some(baud) = obj.get("baud_rate") {
            if baud.as_u64() == Some(0) {
                return Some((
                    format!("{pointer}/baud_rate"),
                    "profile.schema.baud_rate_range",
                    "baud_rate must be greater than 0".into(),
                ));
            }
        }
    }
    None
}

#[cfg(feature = "validation")]
fn pointer_lookup<'a>(root: &'a Value, pointer: &str) -> Option<&'a Value> {
    let mut cur = root;
    for seg in pointer.split('/').skip(1) {
        let unescaped = seg.replace("~1", "/").replace("~0", "~");
        cur = if let Ok(idx) = unescaped.parse::<usize>() {
            cur.get(idx)?
        } else {
            cur.get(unescaped.as_str())?
        };
    }
    Some(cur)
}

/// L3 validation for automatic triggers attached to a quick command.
fn validate_quick_command_triggers(
    qc: &crate::model::QuickCommand,
    ptr: &str,
    push: &impl Fn(&'static str, String, &str, &mut Vec<Diagnostic>),
    out: &mut Vec<Diagnostic>,
) {
    use crate::model::{
        TriggerMatchMode, TriggerScope, MAX_TRIGGER_COOLDOWN_MS, MAX_TRIGGER_PATTERN_CHARS,
        MAX_TRIGGER_WINDOW_MS, MAX_TRIGGERS_PER_COMMAND,
    };
    let triggers_ptr = format!("{ptr}/triggers");
    if qc.triggers.len() > MAX_TRIGGERS_PER_COMMAND {
        push(
            "profile.semantic.too_many_triggers",
            format!(
                "too many triggers on quick command '{}' (max {})",
                qc.id, MAX_TRIGGERS_PER_COMMAND
            ),
            &triggers_ptr,
            out,
        );
    }
    let mut ids = HashSet::new();
    for (ti, trigger) in qc.triggers.iter().enumerate() {
        let tptr = format!("{triggers_ptr}/{ti}");
        let id = trigger.id.trim();
        if id.is_empty() || id.chars().count() > crate::model::MAX_QUICK_COMMAND_ID_CHARS {
            push(
                "profile.semantic.trigger_id",
                format!(
                    "trigger id must be 1..={} characters",
                    crate::model::MAX_QUICK_COMMAND_ID_CHARS
                ),
                &format!("{tptr}/id"),
                out,
            );
        } else if !ids.insert(id.to_string()) {
            push(
                "profile.semantic.duplicate_trigger",
                format!("duplicate trigger id '{id}'"),
                &format!("{tptr}/id"),
                out,
            );
        }
        if trigger.pattern.is_empty()
            || trigger.pattern.chars().count() > MAX_TRIGGER_PATTERN_CHARS
        {
            push(
                "profile.semantic.trigger_pattern",
                format!(
                    "trigger pattern must be 1..={MAX_TRIGGER_PATTERN_CHARS} characters"
                ),
                &format!("{tptr}/pattern"),
                out,
            );
        }
        if trigger.match_mode == TriggerMatchMode::Regex {
            let expr = if trigger.case_sensitive {
                trigger.pattern.clone()
            } else {
                format!("(?i){}", trigger.pattern)
            };
            if let Err(e) = regex::Regex::new(&expr) {
                push(
                    "profile.semantic.trigger_invalid_regex",
                    format!("invalid trigger regex '{}': {e}", trigger.pattern),
                    &format!("{tptr}/pattern"),
                    out,
                );
            }
        }
        if trigger.cooldown_ms > MAX_TRIGGER_COOLDOWN_MS {
            push(
                "profile.semantic.trigger_cooldown",
                format!("trigger cooldown_ms exceeds max {MAX_TRIGGER_COOLDOWN_MS}"),
                &format!("{tptr}/cooldown_ms"),
                out,
            );
        }
        if trigger.window_ms > MAX_TRIGGER_WINDOW_MS {
            push(
                "profile.semantic.trigger_window",
                format!("trigger window_ms exceeds max {MAX_TRIGGER_WINDOW_MS}"),
                &format!("{tptr}/window_ms"),
                out,
            );
        }
        if trigger.scope == TriggerScope::OncePerWindow && trigger.window_ms == 0 {
            push(
                "profile.semantic.trigger_window_required",
                "once-per-window trigger requires a positive window_ms".into(),
                &format!("{tptr}/window_ms"),
                out,
            );
        }
    }
}

fn semantic_checks(
    p: &Profile,
    value: &Value,
    spans: &SpanMap,
    file: &str,
    ctx: &SemanticContext<'_>,
    out: &mut Vec<Diagnostic>,
) {
    let push = |code: &'static str, msg: String, pointer: &str, out: &mut Vec<Diagnostic>| {
        out.push(diagnostic(
            "error",
            code,
            msg,
            "l3-semantic",
            file,
            spans.range_for(pointer),
            pointer,
        ));
    };

    if p.schema_version != SUPPORTED_SCHEMA_VERSION {
        push(
            "profile.semantic.schema_version",
            format!("unsupported schema_version {}, expected {SUPPORTED_SCHEMA_VERSION}", p.schema_version),
            "/schema_version",
            out,
        );
    }
    if p.id.trim().is_empty() {
        push("profile.semantic.empty_id", "id must not be empty".into(), "/id", out);
    }
    if let Some(owner) = ctx.id_owner.and_then(|m| m.get(&p.id)) {
        if owner != file {
            push(
                "profile.semantic.duplicate_id",
                format!("duplicate Profile id '{}' (already defined in {owner})", p.id),
                "/id",
                out,
            );
        }
    }
    if p.extends.iter().any(|parent| parent == &p.id) {
        push(
            "profile.semantic.extends_cycle",
            format!("Profile '{}' extends itself", p.id),
            "/extends",
            out,
        );
    }
    if let Some(known) = ctx.known_ids {
        for (i, parent) in p.extends.iter().enumerate() {
            if !known.contains(parent) {
                push(
                    "profile.semantic.extends_missing",
                    format!("extends target '{parent}' not found"),
                    &format!("/extends/{i}"),
                    out,
                );
            }
        }
    }
    if p.extends.len() > 16 {
        push(
            "profile.semantic.extends_too_deep",
            "extends chain exceeds maximum depth 16".into(),
            "/extends",
            out,
        );
    }
    // Semantic icon name + icon_color (docs/03 §4, docs/07 §2.6). Unknown icon
    // names are a warning (GUI falls back to shell auto-detection).
    if let Some(icon) = p.icon.as_deref() {
        let normalized = icon.trim();
        if let Some(name) = normalized.strip_prefix("custom:") {
            if !is_valid_custom_icon_name(name) {
                push(
                    "profile.semantic.icon_custom_invalid",
                    format!(
                        "custom icon '{icon}' must be custom:<name> where name is 1–64 of [A-Za-z0-9_-]; SVG is loaded from <profile_dir>/icons/<name>.svg"
                    ),
                    "/icon",
                    out,
                );
            }
        } else if !SEMANTIC_ICON_NAMES
            .iter()
            .any(|name| name.eq_ignore_ascii_case(normalized))
        {
            out.push(diagnostic(
                "warning",
                "profile.semantic.icon_unknown",
                format!(
                    "unknown icon '{icon}'; built-in semantic icons: {} (or custom:<name> for <profile_dir>/icons/<name>.svg)",
                    SEMANTIC_ICON_NAMES.join(", ")
                ),
                "l3-semantic",
                file,
                spans.range_for("/icon"),
                "/icon",
            ));
        }
    }
    if let Some(color) = p.icon_color.as_deref() {
        if !is_valid_hex_color(color) {
            push(
                "profile.semantic.icon_color_format",
                format!("icon_color '{color}' must be #RRGGBB or #RRGGBBAA"),
                "/icon_color",
                out,
            );
        }
    }
    if let Some(color) = p.color.as_deref() {
        if !is_valid_hex_color(color) {
            push(
                "profile.semantic.color_format",
                format!("color '{color}' must be #RRGGBB or #RRGGBBAA"),
                "/color",
                out,
            );
        }
    }
    if p.profiles.is_some() && p.kind != ProfileKind::Global {
        push(
            "profile.semantic.profiles_kind",
            "the 'profiles' section is only valid in a kind: global Profile".into(),
            "/profiles",
            out,
        );
    }
    if let (Some(cfg), ProfileKind::Global) = (&p.profiles, p.kind) {
        for (id, group) in &cfg.groups {
            if let Some(color) = group.color.as_deref() {
                if !is_valid_hex_color(color) {
                    let ptr = format!("/profiles/groups/{id}/color");
                    push(
                        "profile.semantic.group_color_format",
                        format!("group color '{color}' must be #RRGGBB or #RRGGBBAA"),
                        &ptr,
                        out,
                    );
                }
            }
            let mut seen = HashSet::new();
            let mut current = group.parent.clone();
            while let Some(parent) = current.filter(|p| !p.trim().is_empty()) {
                if parent == *id {
                    let ptr = format!("/profiles/groups/{id}/parent");
                    push(
                        "profile.semantic.group_cycle",
                        format!("profile group '{id}' has a cyclic parent chain"),
                        &ptr,
                        out,
                    );
                    break;
                }
                if !seen.insert(parent.clone()) {
                    break;
                }
                current = cfg.groups.get(&parent).and_then(|g| g.parent.clone());
            }
        }
    }

    // Registry-level secret:// syntax check over all string values.
    walk_strings(value, "", &mut |ptr, s| {
        if s.starts_with("secret://") && !is_valid_secret_ref(s) {
            push(
                "profile.semantic.secret_format",
                format!("invalid secret reference '{s}', expected secret://<namespace>/<id>/<field>"),
                ptr,
                out,
            );
        }
    });

    // Connection-specific semantic checks.
    if let Some(conn) = &p.connection {
        validate_connection(conn, spans, file, out);
    }

    // MCP Server settings on `kind: global` (docs/06 §6.2, §7). Parsed from
    // the raw value because `mcp_server` is carried outside the Profile struct.
    if let Some(mcp_server) = crate::model::mcp_server_from_value(value) {
        validate_mcp_server(
            &mcp_server,
            spans,
            file,
            &|severity, code, msg, ptr, out| {
                out.push(diagnostic(
                    severity,
                    code,
                    msg,
                    "l3-semantic",
                    file,
                    spans.range_for(ptr),
                    ptr,
                ));
            },
            out,
        );
    }

    // Plugin enablement/grants on `kind: global` (docs/03 §5, docs/10 §6.2).
    if let Some(plugins) = crate::model::plugins_config_from_value(value) {
        validate_plugins(
            p.kind,
            &plugins,
            spans,
            file,
            &|severity, code, msg, ptr, out| {
                out.push(diagnostic(
                    severity,
                    code,
                    msg,
                    "l3-semantic",
                    file,
                    spans.range_for(ptr),
                    ptr,
                ));
            },
            out,
        );
    }

    // Manual folder / WebDAV configuration sync (docs/03 §5, docs/14-config-sync).
    if let Some(sync) = &p.sync {
        validate_sync(p.kind, sync, out, &push);
    }

    if let Some(font) = p.app.as_ref().and_then(|app| app.font.as_ref()) {
        for (field, value) in [
            ("font_weight", font.font_weight),
            ("font_weight_bold", font.font_weight_bold),
        ] {
            if let Some(weight) = value {
                if !(100..=900).contains(&weight) {
                    push(
                        "profile.semantic.font_weight_range",
                        format!(
                            "{field} {weight} is outside 100..=900 (app.font.{field})"
                        ),
                        &format!("/app/font/{field}"),
                        out,
                    );
                }
            }
        }
    }

    if let Some(appearance) = &p.appearance {
        if let Some(opacity) = appearance.opacity {
            if !(0.5..=1.0).contains(&opacity) {
                push(
                    "profile.semantic.opacity_range",
                    format!("opacity {opacity} is outside 0.5..=1.0"),
                    "/appearance/opacity",
                    out,
                );
            }
        }
        if let Some(padding) = appearance.padding {
            if padding > 64 {
                push(
                    "profile.semantic.padding_range",
                    format!("padding {padding} is outside 0..=64 logical pixels"),
                    "/appearance/padding",
                    out,
                );
            }
        }
        if let (Some(themes), Some(theme)) = (ctx.known_themes, appearance.theme.as_deref()) {
            if !themes.contains(theme) {
                push(
                    "profile.semantic.theme_missing",
                    format!("theme '{theme}' not found"),
                    "/appearance/theme",
                    out,
                );
            }
        }
    }

    // Quick commands: unique ids, template parameters declared.
    let mut qc_ids = HashSet::new();
    for (i, qc) in p.quick_commands.iter().enumerate() {
        let ptr = format!("/quick_commands/{i}");
        if !qc_ids.insert(qc.id.as_str()) {
            push(
                "profile.semantic.duplicate_quick_command",
                format!("duplicate quick command id '{}'", qc.id),
                &format!("{ptr}/id"),
                out,
            );
        }
        let declared: HashSet<&str> = qc.parameters.iter().map(|x| x.name.as_str()).collect();
        for name in crate::variables::template_parameters(&qc.command) {
            if !declared.contains(name.as_str()) {
                push(
                    "profile.semantic.undeclared_parameter",
                    format!("command template references undeclared parameter '${{{name}}}'"),
                    &format!("{ptr}/command"),
                    out,
                );
            }
        }
        for param in &qc.parameters {
            if let Some(choices) = Some(&param.choices) {
                if !choices.is_empty() {
                    if let Some(default) = &param.default {
                        if !choices.contains(default) {
                            push(
                                "profile.semantic.parameter_default",
                                format!("default '{default}' for '{}' is not in choices", param.name),
                                &format!("{ptr}/parameters"),
                                out,
                            );
                        }
                    }
                }
            }
        }
        validate_quick_command_triggers(qc, &ptr, &push, out);
    }

    // `kind: quick-commands` Profile (docs/03 §5.1): the feature master switch,
    // default group, command groups, bindings and sleeping commands live in a
    // Core-managed Profile document.
    let has_quick_commands_sections =
        p.enabled.is_some() || p.default_group.is_some() || !p.groups.is_empty();
    if p.kind != ProfileKind::QuickCommands && has_quick_commands_sections {
        push(
            "profile.semantic.quick_commands_kind",
            "the 'enabled', 'default_group' and 'groups' sections are only valid in a kind: quick-commands Profile".into(),
            if p.enabled.is_some() {
                "/enabled"
            } else if p.default_group.is_some() {
                "/default_group"
            } else {
                "/groups"
            },
            out,
        );
    }
    if p.kind == ProfileKind::QuickCommands {
        if p.groups.is_empty() {
            push(
                "profile.semantic.quick_commands_groups_required",
                "a kind: quick-commands Profile requires at least one entry in 'groups'".into(),
                "/groups",
                out,
            );
        }
        if p.groups.len() > crate::model::MAX_QUICK_COMMAND_GROUPS {
            push(
                "profile.semantic.quick_commands_too_many_groups",
                format!(
                    "too many quick-command groups (max {})",
                    crate::model::MAX_QUICK_COMMAND_GROUPS
                ),
                "/groups",
                out,
            );
        }
        let mut group_ids = HashSet::new();
        for (gi, group) in p.groups.iter().enumerate() {
            let gptr = format!("/groups/{gi}");
            let id = group.id.trim();
            if id.is_empty() || id.chars().count() > crate::model::MAX_QUICK_COMMAND_ID_CHARS {
                push(
                    "profile.semantic.quick_command_group_id",
                    format!(
                        "command group id must be 1..={} characters",
                        crate::model::MAX_QUICK_COMMAND_ID_CHARS
                    ),
                    &format!("{gptr}/id"),
                    out,
                );
            } else if !group_ids.insert(id.to_string()) {
                push(
                    "profile.semantic.duplicate_quick_command_group",
                    format!("duplicate command group id '{id}'"),
                    &format!("{gptr}/id"),
                    out,
                );
            }
            if group.name.chars().count() > crate::model::MAX_QUICK_COMMAND_GROUP_NAME_CHARS {
                push(
                    "profile.semantic.quick_command_group_name",
                    format!(
                        "command group name too long (max {})",
                        crate::model::MAX_QUICK_COMMAND_GROUP_NAME_CHARS
                    ),
                    &format!("{gptr}/name"),
                    out,
                );
            }
            if group.commands.len() > crate::model::MAX_QUICK_COMMANDS_PER_GROUP {
                push(
                    "profile.semantic.quick_commands_too_many_commands",
                    format!(
                        "too many commands in group '{id}' (max {})",
                        crate::model::MAX_QUICK_COMMANDS_PER_GROUP
                    ),
                    &format!("{gptr}/commands"),
                    out,
                );
            }
            let mut cmd_ids = HashSet::new();
            for (ci, cmd) in group.commands.iter().enumerate() {
                let cptr = format!("{gptr}/commands/{ci}");
                let cmd_id = cmd.id.trim();
                if cmd_id.is_empty()
                    || cmd_id.chars().count() > crate::model::MAX_QUICK_COMMAND_ID_CHARS
                {
                    push(
                        "profile.semantic.quick_command_id",
                        format!(
                            "quick command id must be 1..={} characters",
                            crate::model::MAX_QUICK_COMMAND_ID_CHARS
                        ),
                        &format!("{cptr}/id"),
                        out,
                    );
                } else if !cmd_ids.insert(cmd_id.to_string()) {
                    push(
                        "profile.semantic.duplicate_quick_command",
                        format!("duplicate quick command id '{cmd_id}'"),
                        &format!("{cptr}/id"),
                        out,
                    );
                }
                if cmd.command.trim().is_empty()
                    || cmd.command.chars().count() > crate::model::MAX_QUICK_COMMAND_CHARS
                {
                    push(
                        "profile.semantic.quick_command_text",
                        format!(
                            "quick command '{cmd_id}' requires a non-empty command (max {} characters)",
                            crate::model::MAX_QUICK_COMMAND_CHARS
                        ),
                        &format!("{cptr}/command"),
                        out,
                    );
                }
                if let Some(name) = cmd.name.as_deref() {
                    if name.chars().count() > crate::model::MAX_QUICK_COMMAND_GROUP_NAME_CHARS {
                        push(
                            "profile.semantic.quick_command_name",
                            "quick command name is too long".into(),
                            &format!("{cptr}/name"),
                            out,
                        );
                    }
                }
                if let Some(desc) = cmd.description.as_deref() {
                    if desc.chars().count() > crate::model::MAX_QUICK_COMMAND_DESCRIPTION_CHARS {
                        push(
                            "profile.semantic.quick_command_description",
                            "quick command description is too long".into(),
                            &format!("{cptr}/description"),
                            out,
                        );
                    }
                }
                validate_quick_command_triggers(cmd, &cptr, &push, out);
            }
        }
        match p.default_group.as_deref().map(str::trim) {
            Some(default_group)
                if !default_group.is_empty()
                    && group_ids.contains(default_group) => {}
            Some(default_group) if !default_group.is_empty() => push(
                "profile.semantic.quick_command_default_group",
                format!("default_group '{default_group}' does not match any command group id"),
                "/default_group",
                out,
            ),
            _ => {
                if !p.groups.is_empty() {
                    push(
                        "profile.semantic.quick_command_default_group",
                        "a kind: quick-commands Profile requires 'default_group' to reference a group id".into(),
                        "/default_group",
                        out,
                    );
                }
            }
        }
    }

    // Keymap (docs/03 §5): known preset/actions, valid key combos, unique keys.
    if let Some(keymap) = &p.keymap {
        if let Some(preset) = &keymap.preset {
            if preset != "default" {
                push(
                    "profile.semantic.keymap_unknown_preset",
                    format!("unknown keymap preset '{preset}' (supported: default)"),
                    "/keymap/preset",
                    out,
                );
            }
        }
        let mut seen_keys: HashSet<String> = HashSet::new();
        for (i, binding) in keymap.bindings.iter().enumerate() {
            let ptr = format!("/keymap/bindings/{i}");
            if !KEYMAP_ACTIONS.contains(&binding.action.as_str()) {
                push(
                    "profile.semantic.keymap_unknown_action",
                    format!("unknown keymap action '{}'", binding.action),
                    &format!("{ptr}/action"),
                    out,
                );
            }
            match normalize_key_combo(&binding.keys) {
                None => push(
                    "profile.semantic.keymap_invalid_keys",
                    format!(
                        "invalid key combo '{}', expected modifiers + key (e.g. Ctrl+Shift+P)",
                        binding.keys
                    ),
                    &format!("{ptr}/keys"),
                    out,
                ),
                Some(normalized) => {
                    if !seen_keys.insert(normalized.clone()) {
                        push(
                            "profile.semantic.keymap_duplicate_keys",
                            format!("key combo '{normalized}' is bound more than once"),
                            &format!("{ptr}/keys"),
                            out,
                        );
                    }
                }
            }
        }
        // Disabled default bindings reuse the same action/keys validation.
        let mut seen_disabled: HashSet<String> = HashSet::new();
        for (i, binding) in keymap.disabled_bindings.iter().enumerate() {
            let ptr = format!("/keymap/disabled_bindings/{i}");
            if !KEYMAP_ACTIONS.contains(&binding.action.as_str()) {
                push(
                    "profile.semantic.keymap_unknown_action",
                    format!("unknown keymap action '{}'", binding.action),
                    &format!("{ptr}/action"),
                    out,
                );
            }
            match normalize_key_combo(&binding.keys) {
                None => push(
                    "profile.semantic.keymap_invalid_keys",
                    format!(
                        "invalid key combo '{}', expected modifiers + key (e.g. Ctrl+Shift+P)",
                        binding.keys
                    ),
                    &format!("{ptr}/keys"),
                    out,
                ),
                Some(normalized) => {
                    if !seen_disabled.insert(normalized.clone()) {
                        push(
                            "profile.semantic.keymap_duplicate_keys",
                            format!("key combo '{normalized}' is disabled more than once"),
                            &format!("{ptr}/keys"),
                            out,
                        );
                    }
                }
            }
        }
    }

}

fn validate_sync(
    kind: ProfileKind,
    sync: &crate::model::SyncConfig,
    out: &mut Vec<Diagnostic>,
    push: &dyn Fn(&'static str, String, &str, &mut Vec<Diagnostic>),
) {
    if kind != ProfileKind::Global {
        push(
            "profile.semantic.sync_kind",
            "the 'sync' section is only valid in a kind: global Profile".into(),
            "/sync",
            out,
        );
        return;
    }
    if let Some(folder) = sync.folder.as_deref() {
        let trimmed = folder.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            push(
                "profile.semantic.sync_folder_invalid",
                "sync.folder must be a non-empty directory path".into(),
                "/sync/folder",
                out,
            );
        }
    }
    if let Some(webdav) = &sync.webdav {
        let url = webdav.url.trim();
        if let Err(message) = validate_sync_webdav_url(url) {
            push(
                "profile.semantic.sync_webdav_url",
                format!("sync.webdav.url: {message}"),
                "/sync/webdav/url",
                out,
            );
        }
        if let Some(remote_path) = webdav.remote_path.as_deref() {
            if let Err(message) = validate_sync_remote_path(remote_path) {
                push(
                    "profile.semantic.sync_webdav_remote_path",
                    format!("sync.webdav.remote_path: {message}"),
                    "/sync/webdav/remote_path",
                    out,
                );
            }
        }
        match webdav.password_secret.as_deref().map(str::trim) {
            Some(raw) if !raw.is_empty() && !is_valid_secret_ref(raw) => {
                // Never echo the value: a plaintext password must not be stored
                // in global.yaml or appear in diagnostics.
                push(
                    "profile.semantic.sync_webdav_password_secret",
                    "sync.webdav.password_secret must be a valid secret://<namespace>/<id>/<field> reference (stored in the OS keychain; plaintext passwords are rejected)".into(),
                    "/sync/webdav/password_secret",
                    out,
                );
            }
            _ => {}
        }
    }
    if sync.enabled {
        match sync.mode {
            crate::model::SyncMode::Folder => {
                if sync
                    .folder
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .is_none()
                {
                    push(
                        "profile.semantic.sync_folder_required",
                        "sync.enabled with mode 'folder' requires sync.folder".into(),
                        "/sync/folder",
                        out,
                    );
                }
            }
            crate::model::SyncMode::Webdav => match &sync.webdav {
                None => push(
                    "profile.semantic.sync_webdav_required",
                    "sync.enabled with mode 'webdav' requires sync.webdav".into(),
                    "/sync/webdav",
                    out,
                ),
                Some(webdav) => {
                    if webdav.url.trim().is_empty() {
                        push(
                            "profile.semantic.sync_webdav_url",
                            "sync.webdav.url must be a non-empty http(s) URL".into(),
                            "/sync/webdav/url",
                            out,
                        );
                    }
                }
            },
        }
    }
}

/// Validate a WebDAV remote sub-directory: relative, forward slashes only,
/// no `.`/`..` segments, control characters or NUL. Empty is allowed (the
/// remote path is optional).
pub fn validate_sync_remote_path(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return Err("must be a relative path".into());
    }
    if trimmed.contains('\\') || trimmed.contains('\0') || trimmed.chars().any(|c| c.is_control())
    {
        return Err("must use forward slashes without control characters".into());
    }
    if trimmed.split('/').any(|seg| seg == ".." || seg == ".") {
        return Err("must not contain '.' or '..' segments".into());
    }
    Ok(())
}

/// Validate a WebDAV base URL: `http://` or `https://`, non-empty host,
/// no inline userinfo (`user:password@host` is rejected so credentials never
/// leak into global.yaml/logs), no query or fragment.
pub fn validate_sync_webdav_url(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("must not be empty".into());
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return Err("expected an http:// or https:// URL".into());
    };
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err("only http:// and https:// URLs are supported".into());
    }
    if rest.is_empty()
        || rest.chars().any(|c| c.is_whitespace() || c.is_control())
        || rest.contains('?')
        || rest.contains('#')
    {
        return Err("URL contains whitespace, query or fragment".into());
    }
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err("URL must include a host and must not embed credentials".into());
    }
    if authority.starts_with(':') {
        return Err("URL must include a host".into());
    }
    Ok(())
}

fn validate_plugins(
    kind: ProfileKind,
    plugins: &crate::model::GlobalPluginsConfig,
    _spans: &SpanMap,
    _file: &str,
    push: &dyn Fn(&'static str, &'static str, String, &str, &mut Vec<Diagnostic>),
    out: &mut Vec<Diagnostic>,
) {
    if kind != ProfileKind::Global {
        push(
            "error",
            "profile.semantic.plugins_kind",
            "the 'plugins' section is only valid in a kind: global Profile".into(),
            "/plugins",
            out,
        );
        return;
    }
    for (field, value, min, max, label) in [
        (
            "timeout_ms",
            plugins.wasm.timeout_ms,
            crate::model::MIN_WASM_TIMEOUT_MS,
            crate::model::MAX_WASM_TIMEOUT_MS,
            "WASM default timeout",
        ),
        (
            "max_memory_bytes",
            plugins.wasm.max_memory_bytes,
            crate::model::MIN_WASM_MAX_MEMORY_BYTES,
            crate::model::MAX_WASM_MAX_MEMORY_BYTES,
            "WASM default memory limit",
        ),
        (
            "max_fuel",
            plugins.wasm.max_fuel,
            crate::model::MIN_WASM_MAX_FUEL,
            crate::model::MAX_WASM_MAX_FUEL,
            "WASM default CPU fuel limit",
        ),
    ] {
        if let Some(v) = value {
            if !(min..=max).contains(&v) {
                push(
                    "error",
                    "profile.semantic.plugin_wasm_limit",
                    format!("{label} {v} is outside {min}..={max} (plugins.wasm.{field})"),
                    &format!("/plugins/wasm/{field}"),
                    out,
                );
            }
        }
    }
    for (id, entry) in &plugins.entries {
        let base = format!("/plugins/entries/{id}");
        if !rabby_protocol::is_valid_plugin_id(id) {
            push(
                "error",
                "profile.semantic.plugin_id_invalid",
                format!(
                    "invalid plugin id '{id}': expected 1–128 lowercase [a-z0-9._-] starting with an alphanumeric"
                ),
                &format!("{base}"),
                out,
            );
        }
        for (field, list) in [("operations", &entry.operations), ("events", &entry.events)] {
            for (i, raw) in list.iter().enumerate() {
                let name = raw.trim();
                let ptr = format!("{base}/{field}/{i}");
                if rabby_protocol::is_plugin_forbidden_permission(name)
                    || crate::operations::is_secret_like(name)
                {
                    push(
                        "error",
                        "profile.semantic.plugin_forbidden_permission",
                        format!(
                            "'{name}' touches secret material and can never be granted to a plugin"
                        ),
                        &ptr,
                        out,
                    );
                } else if name.is_empty() {
                    push(
                        "warning",
                        "profile.semantic.plugin_unknown_permission",
                        format!("empty {field} entry in plugins.entries.{id}"),
                        &ptr,
                        out,
                    );
                } else if field == "operations"
                    && !rabby_protocol::is_known_plugin_operation(name)
                {
                    push(
                        "warning",
                        "profile.semantic.plugin_unknown_permission",
                        format!(
                            "unknown plugin operation '{name}' (supported: {})",
                            rabby_protocol::PLUGIN_OPERATIONS.join(", ")
                        ),
                        &ptr,
                        out,
                    );
                } else if field == "events" && !rabby_protocol::is_known_plugin_event(name) {
                    push(
                        "warning",
                        "profile.semantic.plugin_unknown_permission",
                        format!(
                            "unknown plugin event '{name}' (supported: {})",
                            rabby_protocol::PLUGIN_EVENTS.join(", ")
                        ),
                        &ptr,
                        out,
                    );
                }
            }
        }
    }
}

fn validate_mcp_server(
    mcp: &crate::model::McpServerSettings,
    _spans: &SpanMap,
    _file: &str,
    push: &dyn Fn(&'static str, &'static str, String, &str, &mut Vec<Diagnostic>),
    out: &mut Vec<Diagnostic>,
) {
    let token = mcp.token_secret();
    let token_ptr = "/mcp_server/http/auth/token_secret";
    let token_valid = token.map(is_valid_mcp_token).unwrap_or(false);

    // 1. token_secret must be a valid secret:// reference or a generated
    //    high-entropy base64 token when present.
    if let Some(raw) = token {
        if !is_valid_mcp_token(raw) {
            push(
                "error",
                "profile.semantic.mcp_token_secret",
                "mcp_server.http.auth.token_secret must be a valid secret://<namespace>/<id>/<field> reference or a generated high-entropy base64 token (>= 32 bytes)"
                    .into(),
                token_ptr,
                out,
            );
        }
    }

    // 2. Streamable HTTP requires a configured token.
    if mcp.http_enabled() && token.is_none() {
        push(
            "error",
            "profile.semantic.mcp_http_token_required",
            "transport 'streamable-http' requires mcp_server.http.auth.token_secret (secret://... or a generated base64 token)".into(),
            token_ptr,
            out,
        );
    }

    // 2.1 Embedded Core HTTP auto-start requires enabled + streamable-http + a
    // valid token reference (docs/03 §12, docs/06 §4). Profile validation cannot
    // inspect the keychain; runtime token resolution failures are reported via
    // Core status (`mcp_http_token_unavailable`) without crashing Core.
    if mcp.auto_start() {
        let auto_ptr = "/mcp_server/http/auto_start";
        if !mcp.enabled {
            push(
                "error",
                "profile.semantic.mcp_autostart_requires_enabled",
                "mcp_server.http.auto_start requires mcp_server.enabled: true".into(),
                auto_ptr,
                out,
            );
        }
        if !mcp.http_enabled() {
            push(
                "error",
                "profile.semantic.mcp_autostart_requires_http_transport",
                "mcp_server.http.auto_start requires 'streamable-http' in mcp_server.transports".into(),
                auto_ptr,
                out,
            );
        }
        if !token_valid {
            push(
                "error",
                "profile.semantic.mcp_autostart_requires_token",
                "mcp_server.http.auto_start requires a valid mcp_server.http.auth.token_secret (secret://... or generated base64 token)"
                    .into(),
                auto_ptr,
                out,
            );
        }
    }

    // 3. bind address: must be IP:PORT; non-loopback requires explicit
    //    allow_non_loopback + a valid token and always surfaces a risk warning.
    if let Some(bind) = mcp.http.as_ref().and_then(|h| h.bind.as_deref()) {
        let bind_ptr = "/mcp_server/http/bind";
        match parse_mcp_bind_addr(bind) {
            Err(message) => push(
                "error",
                "profile.semantic.mcp_bind_invalid",
                message,
                bind_ptr,
                out,
            ),
            Ok(addr) if !addr.ip().is_loopback() => {
                if token_valid && mcp.allow_non_loopback() {
                    push(
                        "warning",
                        "profile.semantic.mcp_bind_non_loopback",
                        format!(
                            "mcp_server.http.bind '{bind}' is not a loopback address; requests are protected only by the bearer token and should sit behind TLS / a reverse proxy"
                        ),
                        bind_ptr,
                        out,
                    );
                } else {
                    let reason = if !token_valid {
                        "mcp_server.http.auth.token_secret is not configured as a valid secret:// reference or generated base64 token"
                    } else {
                        "mcp_server.http.allow_non_loopback is not enabled"
                    };
                    push(
                        "error",
                        "profile.semantic.mcp_bind_non_loopback",
                        format!(
                            "mcp_server.http.bind '{bind}' is not a loopback address and {reason}"
                        ),
                        bind_ptr,
                        out,
                    );
                }
            }
            Ok(_) => {}
        }
    }

    // 3.1 access control: IP/CIDR, trusted proxies, Host and Origin lists.
    if let Some(access) = mcp.http.as_ref().and_then(|h| h.access.as_ref()) {
        let base = "/mcp_server/http/access";
        for (field, list) in [
            ("allow", &access.allow),
            ("deny", &access.deny),
            ("trusted_proxies", &access.trusted_proxies),
        ] {
            for (i, raw) in list.iter().enumerate() {
                if let Err(message) = crate::model::parse_ip_cidr(raw) {
                    push(
                        "error",
                        "profile.semantic.mcp_access_rule_invalid",
                        format!("mcp_server.http.access.{field}[{i}]: {message}"),
                        &format!("{base}/{field}/{i}"),
                        out,
                    );
                }
            }
        }
        for (i, raw) in access.allowed_hosts.iter().enumerate() {
            if let Err(message) = crate::model::parse_mcp_host_pattern(raw) {
                push(
                    "error",
                    "profile.semantic.mcp_access_rule_invalid",
                    format!("mcp_server.http.access.allowed_hosts[{i}]: {message}"),
                    &format!("{base}/allowed_hosts/{i}"),
                    out,
                );
            }
        }
        for (i, raw) in access.allowed_origins.iter().enumerate() {
            if let Err(message) = crate::model::normalize_mcp_origin(raw) {
                push(
                    "error",
                    "profile.semantic.mcp_access_rule_invalid",
                    format!("mcp_server.http.access.allowed_origins[{i}]: {message}"),
                    &format!("{base}/allowed_origins/{i}"),
                    out,
                );
            }
        }
    }

    // 3.2 limits: out-of-range values are hard errors (runtime refuses to listen
    //    with an invalid security configuration; it never crashes Core).
    if let Some(limits) = mcp.http.as_ref().and_then(|h| h.limits.as_ref()) {
        let base = "/mcp_server/http/limits";
        if let Some(value) = limits.max_body_bytes {
            if !(crate::model::MIN_MCP_HTTP_MAX_BODY_BYTES
                ..=crate::model::MAX_MCP_HTTP_MAX_BODY_BYTES)
                .contains(&value)
            {
                push(
                    "error",
                    "profile.semantic.mcp_limit_invalid",
                    format!(
                        "mcp_server.http.limits.max_body_bytes must be between {} and {} bytes",
                        crate::model::MIN_MCP_HTTP_MAX_BODY_BYTES,
                        crate::model::MAX_MCP_HTTP_MAX_BODY_BYTES
                    ),
                    &format!("{base}/max_body_bytes"),
                    out,
                );
            }
        }
        if let Some(value) = limits.max_concurrent_requests {
            if !(crate::model::MIN_MCP_HTTP_MAX_CONCURRENT_REQUESTS
                ..=crate::model::MAX_MCP_HTTP_MAX_CONCURRENT_REQUESTS)
                .contains(&value)
            {
                push(
                    "error",
                    "profile.semantic.mcp_limit_invalid",
                    format!(
                        "mcp_server.http.limits.max_concurrent_requests must be between {} and {}",
                        crate::model::MIN_MCP_HTTP_MAX_CONCURRENT_REQUESTS,
                        crate::model::MAX_MCP_HTTP_MAX_CONCURRENT_REQUESTS
                    ),
                    &format!("{base}/max_concurrent_requests"),
                    out,
                );
            }
        }
        if let Some(value) = limits.request_timeout_ms {
            if !(crate::model::MIN_MCP_HTTP_REQUEST_TIMEOUT_MS
                ..=crate::model::MAX_MCP_HTTP_REQUEST_TIMEOUT_MS)
                .contains(&value)
            {
                push(
                    "error",
                    "profile.semantic.mcp_limit_invalid",
                    format!(
                        "mcp_server.http.limits.request_timeout_ms must be between {} and {}",
                        crate::model::MIN_MCP_HTTP_REQUEST_TIMEOUT_MS,
                        crate::model::MAX_MCP_HTTP_REQUEST_TIMEOUT_MS
                    ),
                    &format!("{base}/request_timeout_ms"),
                    out,
                );
            }
        }
        if let Some(value) = limits.rate_limit_per_minute {
            if value > crate::model::MAX_MCP_HTTP_RATE_LIMIT_PER_MINUTE {
                push(
                    "error",
                    "profile.semantic.mcp_limit_invalid",
                    format!(
                        "mcp_server.http.limits.rate_limit_per_minute must be between 0 and {}",
                        crate::model::MAX_MCP_HTTP_RATE_LIMIT_PER_MINUTE
                    ),
                    &format!("{base}/rate_limit_per_minute"),
                    out,
                );
            }
        }
    }

    // 4. permissions: warn about unknown / secret-like tool names; deny wins.
    if let Some(permissions) = &mcp.permissions {
        let base = "/mcp_server/permissions/tools";
        for (field, list) in [
            ("allow", &permissions.tools.allow),
            ("deny", &permissions.tools.deny),
        ] {
            for (i, raw) in list.iter().enumerate() {
                let name = raw.trim();
                let ptr = format!("{base}/{field}/{i}");
                if name.is_empty() {
                    push(
                        "warning",
                        "profile.semantic.mcp_unknown_tool",
                        "empty tool name in mcp_server.permissions".into(),
                        &ptr,
                        out,
                    );
                } else if crate::operations::is_secret_like(name) {
                    push(
                        "warning",
                        "profile.semantic.mcp_forbidden_tool",
                        format!(
                            "'{name}' touches secret material and is always forbidden regardless of permissions"
                        ),
                        &ptr,
                        out,
                    );
                } else if crate::operations::find_operation(name).is_none() {
                    push(
                        "warning",
                        "profile.semantic.mcp_unknown_tool",
                        format!(
                            "unknown MCP tool or operation '{name}' (see docs/06 §5.1 and crates/profile/src/operations.rs for the full catalog)"
                        ),
                        &ptr,
                        out,
                    );
                }
            }
        }
        for (i, allowed) in permissions.tools.allow.iter().enumerate() {
            let Some(op) = crate::operations::find_operation(allowed) else {
                continue;
            };
            if let Some((j, _)) = permissions
                .tools
                .deny
                .iter()
                .enumerate()
                .find(|(_, denied)| {
                    crate::operations::find_operation(denied).map(|d| d.canonical)
                        == Some(op.canonical)
                })
            {
                push(
                    "warning",
                    "profile.semantic.mcp_permission_conflict",
                    format!(
                        "tool '{allowed}' is listed in both allow and deny; deny takes precedence"
                    ),
                    &format!("{base}/deny/{j}"),
                    out,
                );
            }
            let _ = i;
        }
    }
}

fn validate_connection(
    conn: &ConnectionConfig,
    _spans: &SpanMap,
    _file: &str,
    out: &mut Vec<Diagnostic>,
) {
    let push = |code: &'static str, msg: String, ptr: &str, out: &mut Vec<Diagnostic>| {
        out.push(diagnostic(
            "error",
            code,
            msg,
            "l3-semantic",
            _file,
            _spans.range_for(ptr),
            ptr,
        ));
    };
    match conn {
        ConnectionConfig::Local { shell, .. } => {
            if let Some(s) = shell {
                if s.program.is_none() && s.preset.is_none() {
                    push(
                        "profile.semantic.shell_missing",
                        "local shell requires either 'preset' or 'program'".into(),
                        "/connection/shell",
                        out,
                    );
                }
            }
        }
        ConnectionConfig::Ssh {
            host,
            port,
            auth,
            known_hosts: _,
            jump_hosts,
            keepalive,
            forwards,
            proxy_command,
            socks_proxy_host,
            socks_proxy_port,
            http_proxy_host,
            http_proxy_port,
            ..
        } => {
            let proxy_command_set = proxy_command
                .as_deref()
                .is_some_and(|v| !v.trim().is_empty());
            if host.trim().is_empty() && !proxy_command_set {
                push(
                    "profile.semantic.host_missing",
                    "ssh connection requires a host or proxy_command".into(),
                    "/connection/host",
                    out,
                );
            }
            for (field, host, port) in [
                (
                    "socks_proxy",
                    socks_proxy_host.as_deref(),
                    *socks_proxy_port,
                ),
                (
                    "http_proxy",
                    http_proxy_host.as_deref(),
                    *http_proxy_port,
                ),
            ] {
                if host.is_some_and(|h| !h.trim().is_empty()) && port.is_none() {
                    push(
                        "profile.semantic.proxy_port_required",
                        format!("{field}_host requires {field}_port"),
                        &format!("/connection/{field}_port"),
                        out,
                    );
                }
                if let Some(p) = port {
                    if p == 0 {
                        push(
                            "profile.semantic.port_range",
                            format!("{field}_port must be between 1 and 65535"),
                            &format!("/connection/{field}_port"),
                            out,
                        );
                    }
                }
            }
            if let Some(port) = port {
                if *port == 0 {
                    push(
                        "profile.semantic.port_range",
                        "port must be between 1 and 65535".into(),
                        "/connection/port",
                        out,
                    );
                }
            }
            if let Some(auth) = auth {
                use crate::model::AuthMethod;
                match auth.method {
                    AuthMethod::Password if auth.password_secret.is_none() => push(
                        "profile.semantic.password_secret_required",
                        "password auth requires password_secret via secret://".into(),
                        "/connection/auth",
                        out,
                    ),
                    AuthMethod::PrivateKey
                        if auth.private_keys.iter().all(|p| p.trim().is_empty()) =>
                    {
                        push(
                            "profile.semantic.private_key_required",
                            "private_key auth requires a private_keys path".into(),
                            "/connection/auth",
                            out,
                        )
                    }
                    _ => {}
                }
                for (field, value) in [
                    ("password_secret", auth.password_secret.as_deref()),
                    ("passphrase_secret", auth.passphrase_secret.as_deref()),
                ] {
                    if let Some(uri) = value {
                        if !uri.starts_with("secret://") || !is_valid_secret_ref(uri) {
                            push(
                                "profile.semantic.secret_format",
                                format!("{field} must be a valid secret://<namespace>/<id>/<field> reference"),
                                &format!("/connection/auth/{field}"),
                                out,
                            );
                        }
                    }
                }
                if auth.passphrase_secret.is_some() && auth.method != AuthMethod::PrivateKey {
                    push(
                        "profile.semantic.passphrase_secret_unused",
                        "passphrase_secret only applies to private_key auth".into(),
                        "/connection/auth/passphrase_secret",
                        out,
                    );
                }
            }
            for (idx, jump) in jump_hosts.iter().enumerate() {
                let id = jump.id.trim();
                if id.is_empty() || id.chars().any(|c| c.is_whitespace() || c.is_control()) {
                    push(
                        "profile.semantic.jump_host_invalid",
                        "jump_hosts entries require a non-empty Profile id without whitespace".into(),
                        &format!("/connection/jump_hosts/{idx}/id"),
                        out,
                    );
                }
            }
            if let Some(keepalive) = keepalive {
                if keepalive.interval_seconds == 0 {
                    push(
                        "profile.semantic.keepalive_interval",
                        "keepalive.interval_seconds must be at least 1".into(),
                        "/connection/keepalive/interval_seconds",
                        out,
                    );
                }
                if keepalive.count == 0 {
                    push(
                        "profile.semantic.keepalive_count",
                        "keepalive.count must be at least 1".into(),
                        "/connection/keepalive/count",
                        out,
                    );
                }
            }
            if let Some(forwards) = forwards {
                for (idx, fwd) in forwards.local.iter().enumerate() {
                    if let Err(msg) = validate_host_port(&fwd.bind) {
                        push(
                            "profile.semantic.forward_bind_invalid",
                            format!("forwards.local[{idx}].bind {msg}"),
                            &format!("/connection/forwards/local/{idx}/bind"),
                            out,
                        );
                    }
                    if let Err(msg) = validate_host_port(&fwd.destination) {
                        push(
                            "profile.semantic.forward_destination_invalid",
                            format!("forwards.local[{idx}].destination {msg}"),
                            &format!("/connection/forwards/local/{idx}/destination"),
                            out,
                        );
                    }
                }
                for (idx, fwd) in forwards.remote.iter().enumerate() {
                    if let Err(msg) = validate_host_port(&fwd.bind) {
                        push(
                            "profile.semantic.forward_bind_invalid",
                            format!("forwards.remote[{idx}].bind {msg}"),
                            &format!("/connection/forwards/remote/{idx}/bind"),
                            out,
                        );
                    }
                    if let Err(msg) = validate_host_port(&fwd.destination) {
                        push(
                            "profile.semantic.forward_destination_invalid",
                            format!("forwards.remote[{idx}].destination {msg}"),
                            &format!("/connection/forwards/remote/{idx}/destination"),
                            out,
                        );
                    }
                }
                for (idx, fwd) in forwards.dynamic.iter().enumerate() {
                    if let Err(msg) = validate_host_port(&fwd.bind) {
                        push(
                            "profile.semantic.forward_bind_invalid",
                            format!("forwards.dynamic[{idx}].bind {msg}"),
                            &format!("/connection/forwards/dynamic/{idx}/bind"),
                            out,
                        );
                    }
                }
            }
        }
        ConnectionConfig::Wsl { .. } => {
            #[cfg(not(windows))]
            push(
                "profile.semantic.wsl_platform",
                "wsl connections are only available on Windows".into(),
                "/connection/type",
                out,
            );
        }
        ConnectionConfig::Serial { device, baud_rate, .. } => {
            if device.trim().is_empty() {
                push(
                    "profile.semantic.device_missing",
                    "serial connection requires a device".into(),
                    "/connection/device",
                    out,
                );
            }
            if *baud_rate == 0 {
                push(
                    "profile.semantic.baud_rate_range",
                    "baud_rate must be greater than 0".into(),
                    "/connection/baud_rate",
                    out,
                );
            }
        }
        ConnectionConfig::Telnet { host, port, .. } => {
            if host.trim().is_empty() {
                push(
                    "profile.semantic.host_missing",
                    "telnet connection requires a host".into(),
                    "/connection/host",
                    out,
                );
            }
            if let Some(port) = port {
                if *port == 0 {
                    push(
                        "profile.semantic.port_range",
                        "port must be between 1 and 65535".into(),
                        "/connection/port",
                        out,
                    );
                }
            }
        }
    }
}

/// Validate a `host:port` or `[ipv6]:port` forward endpoint string.
fn validate_host_port(raw: &str) -> Result<(), String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("must not be empty".into());
    }
    if raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("must not contain whitespace or control characters".into());
    }
    let (host, port_str) = if let Some(rest) = raw.strip_prefix('[') {
        let Some((host, tail)) = rest.split_once(']') else {
            return Err("has an unterminated '[' bracket".into());
        };
        let Some(port) = tail.strip_prefix(':') else {
            return Err("must be host:port (missing ':port')".into());
        };
        (host, port)
    } else {
        let Some((host, port)) = raw.rsplit_once(':') else {
            return Err("must be host:port".into());
        };
        if host.contains(':') {
            return Err("IPv6 addresses must be enclosed in brackets".into());
        }
        (host, port)
    };
    if host.is_empty() {
        return Err("host must not be empty".into());
    }
    let port: u32 = port_str
        .parse()
        .map_err(|_| format!("has an invalid port '{port_str}'"))?;
    if !(1..=65535).contains(&port) {
        return Err("port must be between 1 and 65535".into());
    }
    Ok(())
}

/// Validate an MCP HTTP bearer token configuration value.
///
/// Accepts either a `secret://<namespace>/<id>/<field>` OS-keychain reference
/// or a directly generated high-entropy base64 token
/// (48 random bytes → 64 base64url characters, >= 43 chars and <= 256 chars,
/// restricted to the base64/base64url alphabet). Short or arbitrary plaintext
/// strings such as `hunter2` are rejected so a weak token cannot be configured.
pub fn is_valid_mcp_token(s: &str) -> bool {
    if is_valid_secret_ref(s) {
        return true;
    }
    let bytes = s.as_bytes();
    if bytes.len() < 43 || bytes.len() > 256 {
        return false;
    }
    if !bytes.iter().all(|b| {
        b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_')
    }) {
        return false;
    }
    // Reject low-entropy strings (e.g. repeated single characters). A real
    // CSPRNG-generated token has many distinct characters.
    let mut seen = [false; 128];
    let mut distinct = 0usize;
    for b in bytes {
        let idx = *b as usize;
        if !seen[idx] {
            seen[idx] = true;
            distinct += 1;
        }
    }
    distinct >= 12
}

/// Validate `secret://<namespace>/<id>/<field>` syntax.
pub fn is_valid_secret_ref(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("secret://") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').collect();
    parts.len() == 3
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 128
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        })
}

fn walk_strings(value: &Value, pointer: &str, f: &mut impl FnMut(&str, &str)) {
    match value {
        Value::String(s) => f(pointer, s),
        Value::Object(map) => {
            for (k, v) in map {
                let child = format!("{pointer}/{k}");
                walk_strings(v, &child, f);
            }
        }
        Value::Array(items) => {
            for (i, v) in items.iter().enumerate() {
                let child = format!("{pointer}/{i}");
                walk_strings(v, &child, f);
            }
        }
        _ => {}
    }
}

/// Normalize a key combo such as `Ctrl+Shift+P` into a canonical comparison
/// form (`ctrl+shift+p`), returning `None` when it is empty, has unknown or
/// duplicate modifiers, or lacks a key token.
pub fn normalize_key_combo(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let parts: Vec<&str> = raw.split('+').map(str::trim).collect();
    if parts.is_empty() || parts.iter().any(|p| p.is_empty()) {
        return None;
    }
    let (mod_parts, key_part) = parts.split_at(parts.len() - 1);
    let key = key_part[0].to_ascii_lowercase();
    if key.is_empty()
        || key.len() > 16
        || key.chars().any(|c| c.is_whitespace() || c.is_control())
        || matches!(
            key.as_str(),
            "ctrl" | "control" | "alt" | "option" | "opt" | "shift" | "super" | "cmd"
                | "command" | "meta" | "win" | "platform"
        )
    {
        return None;
    }
    let mut mods = [false; 4]; // ctrl, alt, shift, super
    for part in mod_parts {
        let idx = match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => 0,
            "alt" | "option" | "opt" => 1,
            "shift" => 2,
            "super" | "cmd" | "command" | "meta" | "win" | "platform" => 3,
            _ => return None,
        };
        if mods[idx] {
            return None;
        }
        mods[idx] = true;
    }
    let mut out = String::new();
    for (flag, name) in mods.iter().zip(["ctrl", "alt", "shift", "super"]) {
        if *flag {
            out.push_str(name);
            out.push('+');
        }
    }
    out.push_str(&key);
    Some(out)
}

/// Check that `kind` is compatible with declared sections (warning-level helper).
pub fn kind_of(value: &Value) -> Option<ProfileKind> {
    let kind = value.get("kind")?.as_str()?;
    serde_json::from_value(Value::String(kind.to_string())).ok()
}
