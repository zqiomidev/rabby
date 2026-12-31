//! Built-in regex presets offered by the trigger rule editor (16 presets).
//!
//! Applying a preset only replaces the rule's pattern and match type in the
//! GUI; names and send content are preserved.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TriggerPreset {
    pub id: &'static str,
    pub pattern: &'static str,
}

pub const TRIGGER_PRESETS: &[TriggerPreset] = &[
    TriggerPreset {
        id: "ipv4",
        pattern: r"\b(?:(?:25[0-5]|2[0-4]\d|1?\d?\d)\.){3}(?:25[0-5]|2[0-4]\d|1?\d?\d)\b",
    },
    TriggerPreset {
        id: "ip_port",
        pattern: r"\b(?P<ip>(?:(?:25[0-5]|2[0-4]\d|1?\d?\d)\.){3}(?:25[0-5]|2[0-4]\d|1?\d?\d)):(?P<port>\d{1,5})\b",
    },
    TriggerPreset {
        id: "version",
        pattern: r"\bv?\d+\.\d+(?:\.\d+)*(?:[-+][0-9A-Za-z.-]+)?\b",
    },
    TriggerPreset {
        id: "filename",
        pattern: r"(?P<file>[A-Za-z0-9_.-]+\.[A-Za-z0-9]{1,8})",
    },
    TriggerPreset {
        id: "filepath",
        pattern: r#"(?P<path>(?:[A-Za-z]:\\|/|\./|\.\./)[^\s"'<>|]+)"#,
    },
    TriggerPreset {
        id: "password_prompt",
        pattern: r"password\s*[:：]",
    },
    TriggerPreset {
        id: "login_prompt",
        pattern: r"login\s*[:：]",
    },
    TriggerPreset {
        id: "shell_prompt",
        pattern: r"(?:[A-Za-z0-9._-]+@[A-Za-z0-9._-]+[:~][^\n]*)?[$#]\s*$",
    },
    TriggerPreset {
        id: "error_line",
        pattern: r"^\s*(?:\[?error\]?|err(?:or)?|fatal|panic)\b[^\n]*$",
    },
    TriggerPreset {
        id: "warn_line",
        pattern: r"^\s*(?:\[?warn(?:ing)?\]?|warn)\b[^\n]*$",
    },
    TriggerPreset {
        id: "mac_address",
        pattern: r"\b(?:[0-9A-Fa-f]{2}[:-]){5}[0-9A-Fa-f]{2}\b",
    },
    TriggerPreset {
        id: "hex_address",
        pattern: r"\b0x[0-9A-Fa-f]+\b",
    },
    TriggerPreset {
        id: "percentage",
        pattern: r"(?P<pct>\d{1,3}(?:\.\d+)?)\s*%",
    },
    TriggerPreset {
        id: "boot_complete",
        pattern: r"boot(?:ing)?\s+(?:complete|done|finished)|startup\s+complete|system\s+ready",
    },
    TriggerPreset {
        id: "multiline_login_password",
        pattern: r"login\s*[:：]?\s*\n\s*password\s*[:：]",
    },
    TriggerPreset {
        id: "multiline_error_trace",
        pattern: r"error[^\n]*\n(?:\s+at\s+[^\n]*(?:\n|$))+",
    },
];

pub fn preset(id: &str) -> Option<&'static TriggerPreset> {
    TRIGGER_PRESETS.iter().find(|preset| preset.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pattern::CompiledPattern;

    #[test]
    fn exposes_exactly_sixteen_unique_compilable_presets() {
        assert_eq!(TRIGGER_PRESETS.len(), 16);
        let mut ids = std::collections::HashSet::new();
        for preset in TRIGGER_PRESETS {
            assert!(ids.insert(preset.id), "duplicate preset id {}", preset.id);
            CompiledPattern::compile(preset.pattern, true, true, false)
                .unwrap_or_else(|e| panic!("preset {} invalid: {e}", preset.id));
        }
    }

    #[test]
    fn documented_capture_groups_exist() {
        let info = |id: &str| {
            CompiledPattern::compile(preset(id).unwrap().pattern, true, false, false)
                .unwrap()
                .info()
                .clone()
        };
        assert_eq!(info("ip_port").named_groups, vec!["ip", "port"]);
        assert_eq!(info("filename").named_groups, vec!["file"]);
        assert_eq!(info("filepath").named_groups, vec!["path"]);
        assert_eq!(info("percentage").named_groups, vec!["pct"]);
    }

    #[test]
    fn multiline_presets_match_across_newline() {
        let login = preset("multiline_login_password").unwrap();
        let re = regex::Regex::new(&format!("(?mi){}", login.pattern)).unwrap();
        assert!(re.is_match("Login:\nPassword:"));
        assert!(!re.is_match("Login: Password:"));
        let trace = preset("multiline_error_trace").unwrap();
        let re = regex::Regex::new(&format!("(?mi){}", trace.pattern)).unwrap();
        assert!(re.is_match("ERROR failed\n    at main.rs:10\n"));
    }
}
