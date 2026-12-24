//! Routing target parsing shared by `session_input` and `command_run`.

use dotterm_protocol::Target;

use crate::error::ClientError;

/// Parse a routing target string.
///
/// Supported forms: `session` (uses `default_session`), `active`,
/// `all-splits` and `session:<id>`. Anything else is rejected with
/// `invalid_argument`.
pub fn parse_target(raw: &str, default_session: &str) -> Result<Target, ClientError> {
    match raw {
        "active" => Ok(Target::Active),
        "all-splits" => Ok(Target::AllSplits),
        "session" => {
            if default_session.is_empty() {
                Err(ClientError::invalid_argument(
                    "target 'session' requires a non-empty session_id",
                ))
            } else {
                Ok(Target::Session(default_session.to_string()))
            }
        }
        value if value.starts_with("session:") => {
            let id = &value["session:".len()..];
            if id.is_empty() {
                Err(ClientError::invalid_argument(
                    "target 'session:<id>' requires a non-empty session id",
                ))
            } else {
                Ok(Target::Session(id.to_string()))
            }
        }
        other => Err(ClientError::invalid_argument(format!(
            "invalid target '{other}': expected 'session', 'active', 'all-splits' or 'session:<id>'"
        ))),
    }
}

/// Stable string form of a [`Target`] used in operation results.
pub fn target_to_string(target: &Target) -> String {
    match target {
        Target::Active => "active".to_string(),
        Target::AllSplits => "all-splits".to_string(),
        Target::Session(id) => format!("session:{id}"),
    }
}

/// Resolve `command_run` routing (CLI and MCP share these semantics):
/// - explicit `target` wins (`session` uses the session id hint);
/// - otherwise a non-empty `session_id` hint routes to that session;
/// - an explicitly empty `session_id` hint is rejected;
/// - otherwise Core's `active` default applies.
pub fn resolve_command_target(
    target: Option<&str>,
    session_id: Option<&str>,
) -> Result<Target, ClientError> {
    match target {
        Some(raw) => parse_target(raw, session_id.unwrap_or("")),
        None => match session_id {
            Some(id) if !id.is_empty() => Ok(Target::Session(id.to_string())),
            Some(_) => Err(ClientError::invalid_argument(
                "session_id must not be empty",
            )),
            None => Ok(Target::Active),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_parsing_accepts_documented_forms() {
        assert_eq!(parse_target("active", "s-1").unwrap(), Target::Active);
        assert_eq!(parse_target("all-splits", "s-1").unwrap(), Target::AllSplits);
        assert_eq!(
            parse_target("session", "s-1").unwrap(),
            Target::Session("s-1".into())
        );
        assert_eq!(
            parse_target("session:s-9", "s-1").unwrap(),
            Target::Session("s-9".into())
        );
    }

    #[test]
    fn target_parsing_rejects_bad_values() {
        for (raw, default) in [
            ("session", ""),
            ("session:", "s-1"),
            ("bogus", "s-1"),
            ("s-3", "s-1"),
            ("", "s-1"),
        ] {
            let err = parse_target(raw, default).unwrap_err();
            assert_eq!(err.code, "invalid_argument", "raw={raw:?}");
        }
    }

    #[test]
    fn target_to_string_is_stable() {
        assert_eq!(target_to_string(&Target::Active), "active");
        assert_eq!(target_to_string(&Target::AllSplits), "all-splits");
        assert_eq!(target_to_string(&Target::Session("s1".into())), "session:s1");
    }

    #[test]
    fn command_target_resolution() {
        assert_eq!(resolve_command_target(None, None).unwrap(), Target::Active);
        assert_eq!(
            resolve_command_target(None, Some("s-7")).unwrap(),
            Target::Session("s-7".into())
        );
        assert_eq!(
            resolve_command_target(Some("session"), Some("s-1")).unwrap(),
            Target::Session("s-1".into())
        );
        assert_eq!(
            resolve_command_target(Some("session:s-2"), Some("s-1")).unwrap(),
            Target::Session("s-2".into())
        );
        assert_eq!(
            resolve_command_target(Some("all-splits"), Some("s-1")).unwrap(),
            Target::AllSplits
        );
        assert_eq!(
            resolve_command_target(Some("active"), None).unwrap(),
            Target::Active
        );
    }

    #[test]
    fn command_target_rejects_missing_or_invalid_session() {
        let err = resolve_command_target(Some("session"), None).unwrap_err();
        assert_eq!(err.code, "invalid_argument");
        let err = resolve_command_target(None, Some("")).unwrap_err();
        assert_eq!(err.code, "invalid_argument");
        let err = resolve_command_target(Some("nope"), None).unwrap_err();
        assert_eq!(err.code, "invalid_argument");
    }
}
