//! Profile import validation and atomic file writing (Core-owned operation).

use std::path::Path;

use rabby_protocol::{Diagnostic, ProfileImportResult};
use serde_json::{json, Value};

#[derive(Debug)]
pub struct ImportFailure {
    pub code: &'static str,
    pub message: String,
    pub details: Option<Value>,
}

impl ImportFailure {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: None,
        }
    }

    fn with_details(code: &'static str, message: impl Into<String>, details: Value) -> Self {
        Self {
            code,
            message: message.into(),
            details: Some(details),
        }
    }
}

fn trailing_yaml_comment(raw: &str) -> &str {
    let bytes = raw.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, &byte) in bytes.iter().enumerate() {
        if in_double {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if byte == b'\'' {
                in_single = false;
            }
            continue;
        }
        match byte {
            b'"' => in_double = true,
            b'\'' => in_single = true,
            b'#' if idx == 0 || bytes[idx - 1].is_ascii_whitespace() => {
                return raw[idx..].trim_end();
            }
            _ => {}
        }
    }
    ""
}

/// Rewrite the top-level `id` field line-by-line, preserving comments and
/// formatting; inserts one after `schema_version:` when absent.
pub fn rewrite_profile_id_text(text: &str, new_id: &str) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    let mut insert_after: Option<usize> = None;
    for (idx, line) in lines.iter_mut().enumerate() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if indent != 0 {
            continue;
        }
        let content = trimmed.trim_end_matches(['\r', '\n']);
        if content.starts_with("id:") {
            let ending = if line.ends_with("\r\n") {
                "\r\n"
            } else if line.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            let rest = &content["id:".len()..];
            let comment = trailing_yaml_comment(rest);
            let suffix = if comment.is_empty() {
                String::new()
            } else {
                format!(" {comment}")
            };
            *line = format!("id: {new_id}{suffix}{ending}");
            return lines.concat();
        }
        if content.starts_with("schema_version:") && insert_after.is_none() {
            insert_after = Some(idx);
        }
    }
    let insert_at = insert_after.map(|idx| idx + 1).unwrap_or(0);
    if insert_at > 0 && !lines[insert_at - 1].ends_with('\n') {
        lines[insert_at - 1].push_str(newline);
    }
    lines.insert(insert_at, format!("id: {new_id}{newline}"));
    lines.concat()
}

fn validate_import_id(id: &str) -> Result<(), ImportFailure> {
    if !rabby_profile::is_valid_profile_id(id) {
        return Err(ImportFailure::new(
            "invalid_argument",
            format!(
                "invalid Profile id '{id}': use 1–{} ASCII letters, digits, '-' or '_' (starting with a letter or digit)",
                rabby_profile::MAX_PROFILE_ID_LEN
            ),
        ));
    }
    Ok(())
}

struct PreparedImport {
    id: String,
    content: String,
    diagnostics: Vec<Diagnostic>,
}

fn prepare_import(
    source_path: &Path,
    text: &str,
    id_override: Option<&str>,
) -> Result<PreparedImport, ImportFailure> {
    let ext = source_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("yaml") | Some("yml") => {}
        Some("toml") => {
            return Err(ImportFailure::with_details(
                "unsupported_format",
                "TOML Profiles are no longer supported; convert the file to YAML (.yaml/.yml) before importing",
                json!({"extension": "toml", "supported": ["yaml", "yml"]}),
            ))
        }
        other => {
            return Err(ImportFailure::with_details(
                "unsupported_format",
                "unsupported Profile file extension: only YAML (.yaml/.yml) is supported",
                json!({"extension": other, "supported": ["yaml", "yml"]}),
            ))
        }
    }
    let format = rabby_profile::Format::Yaml;
    let file_display = source_path.display().to_string();
    let parsed = rabby_profile::parse::parse(text, format, &file_display).map_err(|diagnostics| {
        ImportFailure::with_details(
            "import_invalid",
            format!("Profile file '{}' has syntax errors", source_path.display()),
            json!({"diagnostics": diagnostics}),
        )
    })?;
    let mut value = parsed.value;
    let original_id = value
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let id = match id_override {
        Some(id) => id.trim().to_string(),
        None => original_id.clone(),
    };
    if id.is_empty() {
        return Err(ImportFailure::new(
            "invalid_argument",
            "Profile file has no id; pass --id <id>",
        ));
    }
    validate_import_id(&id)?;
    let id_changed = id != original_id;
    if id_changed {
        let Some(object) = value.as_object_mut() else {
            return Err(ImportFailure::new(
                "import_invalid",
                "Profile document must be a mapping/table",
            ));
        };
        object.insert("id".into(), Value::String(id.clone()));
    }
    let (_, diagnostics) = rabby_profile::validate_value(
        &value,
        &rabby_profile::SpanMap::empty(),
        &file_display,
        &rabby_profile::SemanticContext::default(),
    );
    let errors: Vec<&Diagnostic> = diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    if !errors.is_empty() {
        let first = &errors[0];
        return Err(ImportFailure::with_details(
            "import_invalid",
            format!(
                "Profile '{}' failed validation: {} ({})",
                id, first.message, first.code
            ),
            json!({"diagnostics": diagnostics}),
        ));
    }
    let content = if id_changed {
        rewrite_profile_id_text(text, &id)
    } else {
        text.to_string()
    };
    Ok(PreparedImport {
        id,
        content,
        diagnostics,
    })
}

pub fn import_profile(
    file_name: &str,
    text: &str,
    id_override: Option<&str>,
    force: bool,
) -> Result<ProfileImportResult, ImportFailure> {
    let user_dir = rabby_paths::user_profiles_dir().ok_or_else(|| {
        ImportFailure::new(
            "import_failed",
            "cannot determine the user Profile directory (HOME/USERPROFILE not set)",
        )
    })?;
    import_profile_into(file_name, text, id_override, force, &user_dir)
}

fn import_profile_into(
    file_name: &str,
    text: &str,
    id_override: Option<&str>,
    force: bool,
    user_dir: &Path,
) -> Result<ProfileImportResult, ImportFailure> {
    let source_path = Path::new(file_name);
    let prepared = prepare_import(source_path, text, id_override)?;
    let target_path = user_dir.join(format!("{}.yaml", prepared.id));
    if target_path.exists() && !force {
        return Err(ImportFailure::new(
            "profile_exists",
            format!(
                "Profile '{}' already exists at '{}' (use --force to overwrite)",
                prepared.id,
                target_path.display()
            ),
        ));
    }
    if !target_path.exists() && rabby_profile::builtin_profile_ids().contains(&prepared.id) {
        return Err(ImportFailure::new(
            "profile_exists",
            format!(
                "Profile id '{}' is a built-in Profile id; pass --id to import under another id",
                prepared.id
            ),
        ));
    }
    rabby_profile_store::atomic_write(&target_path, &prepared.content).map_err(|e| {
        ImportFailure::new(
            "import_failed",
            format!("failed to write '{}': {e}", target_path.display()),
        )
    })?;
    Ok(ProfileImportResult {
        id: prepared.id,
        path: target_path.display().to_string(),
        format: "yaml".to_string(),
        diagnostics: prepared.diagnostics,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_profile_id_text_preserves_comments_and_formatting() {
        let commented = "# header\nschema_version: 1 # schema\nid: demo # id comment\nkind: terminal\nname: Demo\n# footer\n";
        let out = rewrite_profile_id_text(commented, "renamed");
        assert!(out.contains("# header"));
        assert!(out.contains("schema_version: 1 # schema"));
        assert!(out.contains("id: renamed # id comment"));
        assert!(out.contains("kind: terminal"));
        assert!(out.contains("# footer"));

        let no_id = "schema_version: 1\nkind: terminal\nname: Demo\n";
        let out = rewrite_profile_id_text(no_id, "given");
        assert!(out.starts_with("schema_version: 1\nid: given\nkind: terminal"), "{out}");
    }

    #[test]
    fn import_validates_and_rejects_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let user_dir = dir.path().join("profiles");
        let src = dir.path().join("demo.yaml");
        let text = "schema_version: 1\nid: demo-import\nkind: terminal\nname: Demo\n";
        let result =
            import_profile_into(src.to_str().unwrap(), text, None, false, &user_dir).unwrap();
        assert_eq!(result.id, "demo-import");
        assert_eq!(result.format, "yaml");
        assert!(result.diagnostics.iter().all(|d| d.severity != "error"));
        assert_eq!(
            std::fs::read_to_string(user_dir.join("demo-import.yaml")).unwrap(),
            text
        );
        let err =
            import_profile_into(src.to_str().unwrap(), text, None, false, &user_dir).unwrap_err();
        assert_eq!(err.code, "profile_exists");

        let toml = dir.path().join("demo.toml");
        let err =
            import_profile_into(toml.to_str().unwrap(), text, None, false, &user_dir).unwrap_err();
        assert_eq!(err.code, "unsupported_format");

        let bad = dir.path().join("bad.yaml");
        let err = import_profile_into(
            bad.to_str().unwrap(),
            "schema_version: 1\nid: bad\nkind: terminal\nunknown_field: 1\n",
            None,
            false,
            &user_dir,
        )
        .unwrap_err();
        assert_eq!(err.code, "import_invalid");

        let src2 = dir.path().join("renamed.yaml");
        let err = import_profile_into(
            src2.to_str().unwrap(),
            "schema_version: 1\nid: global\nkind: global\n",
            None,
            false,
            &user_dir,
        )
        .unwrap_err();
        assert_eq!(err.code, "profile_exists");

        // Id override follows the unified id rule (no dots).
        let err = import_profile_into(
            src2.to_str().unwrap(),
            "schema_version: 1\nid: dotted.id\nkind: terminal\nname: Dotted\n",
            None,
            false,
            &user_dir,
        )
        .unwrap_err();
        assert_eq!(err.code, "invalid_argument");
        let err = import_profile_into(
            src2.to_str().unwrap(),
            "schema_version: 1\nid: dotted.id\nkind: terminal\nname: Dotted\n",
            Some("-bad"),
            false,
            &user_dir,
        )
        .unwrap_err();
        assert_eq!(err.code, "invalid_argument");
        let result = import_profile_into(
            src2.to_str().unwrap(),
            "schema_version: 1\nid: dotted.id\nkind: terminal\nname: Dotted\n",
            Some("dotted_id-2"),
            false,
            &user_dir,
        )
        .unwrap();
        assert_eq!(result.id, "dotted_id-2");
        assert!(user_dir.join("dotted_id-2.yaml").is_file());
    }
}
