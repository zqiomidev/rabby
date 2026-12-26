//! Pure helpers for the bottom command bar (`docs/03-ui-design.md` §8).

use dotterm_protocol::Target;
use dotterm_terminal_input::{encode_key, encode_paste, Key, KeyEvent};
use dotterm_ui_kit::{QuickChip, TargetSelector};

/// How the command bar draft should be delivered to Core.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendDecision {
    /// Raw bytes via `session.input`.
    RawInput,
    /// Unmodified quick command template via `command.run`.
    QuickCommand { command_id: String },
}

/// Decide whether the current draft matches an applied quick-command chip
/// template (send via `command.run`) or should be sent as raw input.
///
/// Templates with `${arg}` placeholders or `parameters` are not sent through
/// `command.run` with empty args; if the user left the placeholder untouched we
/// fall back to raw input so the shell sees the literal text instead of Core
/// rejecting missing parameters.
pub fn decide_send(draft: &str, applied_chip: Option<&QuickChip>) -> Option<SendDecision> {
    if draft.trim().is_empty() {
        return None;
    }
    if let Some(chip) = applied_chip {
        if draft == chip.template && !chip.needs_args && !chip.template.contains("${") {
            return Some(SendDecision::QuickCommand { command_id: chip.id.clone() });
        }
    }
    Some(SendDecision::RawInput)
}

/// Encode a command-bar draft (possibly multi-line) followed by Enter into the
/// raw terminal bytes sent through `session.input`.
pub fn encode_command_input(draft: &str) -> Vec<u8> {
    let mut bytes = encode_paste(draft, false);
    bytes.extend_from_slice(&encode_key(KeyEvent::plain(Key::Enter)));
    bytes
}

/// Resolve the send target: `Ctrl+Shift+Enter` forces all splits, otherwise the
/// target selector applies (defaults to the active session).
pub fn resolve_target(all_splits: bool, selector: Option<&TargetSelector>) -> Target {
    if all_splits {
        return Target::AllSplits;
    }
    selector.cloned().map(Target::from).unwrap_or(Target::Active)
}

/// Human label for the target selector button.
pub fn target_label(selector: Option<&TargetSelector>) -> String {
    match selector {
        Some(TargetSelector::AllSplits) => crate::i18n::t("notices.target_all_splits"),
        _ => crate::i18n::t("notices.target_active"),
    }
}

/// Bounded command history with Up/Down navigation (`docs/03` §8.2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandHistory {
    entries: Vec<String>,
    /// `None` = editing a fresh draft; `Some(i)` = viewing `entries[i]`.
    cursor: Option<usize>,
    backup: String,
    pub capacity: usize,
}

impl CommandHistory {
    pub fn with_capacity(capacity: usize) -> Self {
        Self { capacity: capacity.max(1), ..Default::default() }
    }

    pub fn entries(&self) -> &[String] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Record a sent command. Empty or duplicate-of-last entries are skipped.
    pub fn record(&mut self, command: &str) {
        let trimmed = command.trim_end();
        if trimmed.trim().is_empty() {
            return;
        }
        if self.entries.last().map(String::as_str) == Some(trimmed) {
            self.cursor = None;
            self.backup.clear();
            return;
        }
        let capacity = self.capacity.max(1);
        self.entries.push(trimmed.to_string());
        if self.entries.len() > capacity {
            let overflow = self.entries.len() - capacity;
            self.entries.drain(0..overflow);
        }
        self.cursor = None;
        self.backup.clear();
    }

    /// Move backwards in history. `current_draft` is preserved so `next` can
    /// restore the unfinished draft.
    pub fn previous(&mut self, current_draft: &str) -> Option<String> {
        if self.entries.is_empty() {
            return None;
        }
        let next = match self.cursor {
            None => {
                self.backup = current_draft.to_string();
                self.entries.len() - 1
            }
            Some(0) => 0,
            Some(i) => i - 1,
        };
        self.cursor = Some(next);
        self.entries.get(next).cloned()
    }

    /// Move forwards in history; past the newest entry restores the draft.
    pub fn next(&mut self) -> Option<String> {
        let current = self.cursor?;
        if current + 1 < self.entries.len() {
            self.cursor = Some(current + 1);
            self.entries.get(current + 1).cloned()
        } else {
            self.cursor = None;
            Some(std::mem::take(&mut self.backup))
        }
    }

    pub fn reset_navigation(&mut self) {
        self.cursor = None;
        self.backup.clear();
    }
}

/// One `${name}` placeholder found in a command template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placeholder {
    /// Byte offset of `${` in the template.
    pub start: usize,
    /// Byte offset just after `}`.
    pub end: usize,
    pub name: String,
}

/// Parse `${name}` placeholders in order of appearance.
pub fn template_placeholders(template: &str) -> Vec<Placeholder> {
    let mut out = Vec::new();
    let mut search = 0usize;
    while let Some(rel) = template[search..].find("${") {
        let start = search + rel;
        let Some(close_rel) = template[start + 2..].find('}') else {
            break;
        };
        let end = start + 2 + close_rel + 1;
        let name = template[start + 2..start + 2 + close_rel].trim();
        if !name.is_empty()
            && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-')
        {
            out.push(Placeholder { start, end, name: name.to_string() });
        }
        search = end.max(start + 2);
    }
    out
}

/// The placeholder containing the cursor (`cursor` is a byte offset), if any.
pub fn active_placeholder(template: &str, cursor: usize) -> Option<Placeholder> {
    let cursor = cursor.min(template.len());
    template_placeholders(template)
        .into_iter()
        .find(|p| cursor >= p.start && cursor <= p.end)
}

/// Replace a placeholder with an argument value.
pub fn fill_placeholder(template: &str, placeholder: &Placeholder, value: &str) -> String {
    if placeholder.start > placeholder.end || placeholder.end > template.len() {
        return template.to_string();
    }
    let mut out = String::with_capacity(template.len() + value.len());
    out.push_str(&template[..placeholder.start]);
    out.push_str(value);
    out.push_str(&template[placeholder.end..]);
    out
}

/// Short human hint listing the remaining `${arg}` placeholders in a draft.
pub fn pending_args_hint(draft: &str) -> Option<String> {
    let names: Vec<String> = template_placeholders(draft).into_iter().map(|p| p.name).collect();
    if names.is_empty() {
        None
    } else {
        Some(crate::i18n::t_args(
            "notices.pending_args",
            &[(
                "names",
                names
                    .iter()
                    .map(|n| format!("${{{n}}}"))
                    .collect::<Vec<_>>()
                    .join(" "),
            )],
        ))
    }
}

/// Build a quick command entry YAML block (2-space mapping entries with `-`).
pub fn quick_command_yaml_entries(id: &str, label: &str, command: &str) -> String {
    let mut out = String::new();
    out.push_str(&format!("  - id: {}\n", yaml_scalar(id)));
    out.push_str(&format!("    name: {}\n", yaml_scalar(label)));
    if command.contains('\n') {
        out.push_str("    command: |\n");
        for line in command.lines() {
            out.push_str(&format!("      {}\n", line));
        }
    } else {
        out.push_str(&format!("    command: {}\n", yaml_scalar(command)));
    }
    out
}

fn yaml_scalar(raw: &str) -> String {
    let needs_quote = raw.is_empty()
        || raw.trim() != raw
        || raw.contains([':', '#', '\n', '"', '\'', '[', ']', '{', '}', ',', '&', '*', '!', '|', '>', '%', '@', '`'])
        || raw.starts_with('-')
        || raw.starts_with('?')
        || raw.eq_ignore_ascii_case("true")
        || raw.eq_ignore_ascii_case("false")
        || raw.eq_ignore_ascii_case("null")
        || raw.parse::<f64>().is_ok();
    if needs_quote {
        format!("\"{}\"", raw.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        raw.to_string()
    }
}

/// Built-in quick commands shown as a fallback when the active Profile defines
/// none. Commands are shell-appropriate: Windows shells get `ipconfig`, POSIX
/// shells get `ip addr`; `hostname` works on both.
pub fn builtin_quick_commands(
    shell_program: Option<&str>,
    connection_type: Option<&str>,
) -> Vec<QuickChip> {
    let windows_shell = match connection_type.unwrap_or("local") {
        "local" => match shell_program {
            Some(program) => {
                let p = program.to_ascii_lowercase();
                p.contains("cmd") || p.contains("powershell") || p.contains("pwsh")
            }
            None => cfg!(windows),
        },
        _ => false,
    };
    let ip = if windows_shell { "ipconfig" } else { "ip addr" };
    vec![
        QuickChip {
            id: "builtin:ip".into(),
            label: ip.into(),
            template: ip.into(),
            needs_args: false,
            confirm: false,
            target: None,
        },
        QuickChip {
            id: "builtin:hostname".into(),
            label: "hostname".into(),
            template: "hostname".into(),
            needs_args: false,
            confirm: false,
            target: None,
        },
    ]
}

/// Replace `name` and `command` of an existing quick command in the Profile
/// YAML (line-based, preserving the rest of the document and other fields like
/// `confirm`/`parameters`). Returns `None` when the block is flow style or the
/// id is not present in this file.
pub fn update_quick_command_yaml(
    yaml: &str,
    id: &str,
    label: &str,
    command: &str,
) -> Option<String> {
    let mut lines: Vec<String> = yaml.lines().map(str::to_string).collect();
    let start = lines
        .iter()
        .position(|line| line.trim_end() == "quick_commands:" || line.starts_with("quick_commands: "))?;
    if lines[start].trim_end() != "quick_commands:" {
        return None;
    }
    let mut block_end = lines.len();
    for (idx, line) in lines.iter().enumerate().skip(start + 1) {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if !line.starts_with(' ') && !line.starts_with('\t') {
            block_end = idx;
            break;
        }
    }
    let item_indent = lines[start + 1..block_end]
        .iter()
        .find_map(|line| {
            let trimmed = line.trim_start();
            let lead = line.len() - trimmed.len();
            (trimmed == "-" || trimmed.starts_with("- ")).then_some(lead)
        })?;
    let mut item_starts: Vec<usize> = Vec::new();
    for (idx, line) in lines.iter().enumerate().take(block_end).skip(start + 1) {
        let trimmed = line.trim_start();
        let lead = line.len() - trimmed.len();
        if lead == item_indent && (trimmed == "-" || trimmed.starts_with("- ")) {
            item_starts.push(idx);
        }
    }
    let item_index = item_starts
        .iter()
        .position(|&item_start| quick_command_entry_id(&lines[item_start..entry_end(&item_starts, item_start, block_end)]) == Some(id.to_string()))?;
    let item_start = item_starts[item_index];
    let item_end = entry_end(&item_starts, item_start, block_end);
    let field_indent = " ".repeat(item_indent + 2);
    let field_indent_len = field_indent.len();

    let mut edits: Vec<(usize, usize, Vec<String>)> = Vec::new();
    let id_line = quick_command_field_line(&lines, item_start, item_end, "id").unwrap_or(item_start);
    if let Some(name_line) = quick_command_field_line(&lines, item_start, item_end, "name") {
        edits.push((name_line, name_line + 1, vec![format!("{field_indent}name: {}", yaml_scalar(label))]));
    } else {
        edits.push((id_line + 1, id_line + 1, vec![format!("{field_indent}name: {}", yaml_scalar(label))]));
    }
    if let Some(command_line) = quick_command_field_line(&lines, item_start, item_end, "command") {
        let value = lines[command_line]
            .split_once(':')
            .map(|(_, v)| v.trim())
            .unwrap_or("");
        let mut end = command_line + 1;
        if value.starts_with('|') || value.starts_with('>') {
            while end < item_end {
                let next = &lines[end];
                if next.trim().is_empty() {
                    end += 1;
                    continue;
                }
                let lead = next.len() - next.trim_start().len();
                if lead > field_indent_len {
                    end += 1;
                } else {
                    break;
                }
            }
        }
        edits.push((command_line, end, yaml_command_lines(&field_indent, command)));
    } else {
        let mut insert_at = item_end;
        while insert_at > item_start && lines[insert_at - 1].trim().is_empty() {
            insert_at -= 1;
        }
        edits.push((insert_at, insert_at, yaml_command_lines(&field_indent, command)));
    }
    edits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    for (from, to, replacement) in edits {
        lines.splice(from..to, replacement);
    }
    let mut out = lines.join("\n");
    out.push('\n');
    Some(out)
}

fn entry_end(item_starts: &[usize], item_start: usize, block_end: usize) -> usize {
    item_starts
        .iter()
        .copied()
        .find(|&s| s > item_start)
        .unwrap_or(block_end)
}

fn quick_command_entry_id(entry: &[String]) -> Option<String> {
    let first = entry.first()?;
    let trimmed = first.trim_start();
    let check = |content: &str| -> Option<String> {
        content
            .strip_prefix("id:")
            .map(|v| yaml_unquote(v.trim()))
    };
    let content = trimmed.strip_prefix("- ").unwrap_or(trimmed);
    if let Some(id) = check(content) {
        return Some(id);
    }
    if trimmed == "-" || trimmed == "- " {
        return entry.iter().skip(1).find_map(|line| check(line.trim_start()));
    }
    None
}

fn quick_command_field_line(
    lines: &[String],
    item_start: usize,
    item_end: usize,
    key: &str,
) -> Option<usize> {
    for (idx, line) in lines.iter().enumerate().take(item_end).skip(item_start) {
        let trimmed = line.trim_start();
        let content = if idx == item_start {
            trimmed.strip_prefix("- ").unwrap_or(trimmed)
        } else {
            trimmed
        };
        if content == format!("{key}:") || content.starts_with(&format!("{key}: ")) {
            return Some(idx);
        }
    }
    None
}

fn yaml_unquote(value: &str) -> String {
    let bytes = value.as_bytes();
    if bytes.len() >= 2
        && ((bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\''))
    {
        value[1..value.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\")
    } else {
        value.to_string()
    }
}

fn yaml_command_lines(field_indent: &str, command: &str) -> Vec<String> {
    if command.contains('\n') {
        let mut out = vec![format!("{field_indent}command: |")];
        for line in command.lines() {
            out.push(format!("{field_indent}  {line}"));
        }
        out
    } else {
        vec![format!("{field_indent}command: {}", yaml_scalar(command))]
    }
}

/// Sanitize a draft command into a stable quick-command id.
pub fn command_id_from_draft(draft: &str) -> String {
    let first_line = draft.lines().next().unwrap_or("");
    let words: Vec<&str> = first_line
        .split_whitespace()
        .filter(|w| !w.starts_with('-'))
        .take(2)
        .collect();
    let joined = if words.is_empty() { "cmd".to_string() } else { words.join("-") };
    let mut id: String = joined
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect();
    while id.contains("--") {
        id = id.replace("--", "-");
    }
    let id = id.trim_matches('-').to_string();
    if id.is_empty() { "cmd".into() } else { id.chars().take(32).collect() }
}

/// Insert a quick command into the Profile YAML (line-based, preserving the
/// rest of the document). Returns the new document text.
pub fn add_quick_command_yaml(yaml: &str, id: &str, label: &str, command: &str) -> String {
    let entry = quick_command_yaml_entries(id, label, command);
    let mut lines: Vec<String> = yaml.lines().map(str::to_string).collect();
    // Find an existing top-level `quick_commands:` block.
    let start = lines.iter().position(|line| line.trim_end() == "quick_commands:" || line.starts_with("quick_commands: "));
    match start {
        Some(start) if lines[start].trim_end() == "quick_commands:" => {
            let mut end = lines.len();
            for (idx, line) in lines.iter().enumerate().skip(start + 1) {
                if line.trim().is_empty() || line.starts_with(' ') || line.trim_start().starts_with('#') {
                    continue;
                }
                end = idx;
                break;
            }
            // Insert before trailing blank lines inside the block span.
            let mut insert_at = end;
            while insert_at > start + 1 && lines[insert_at - 1].trim().is_empty() {
                insert_at -= 1;
            }
            let entry_lines: Vec<String> = entry.lines().map(str::to_string).collect();
            lines.splice(insert_at..insert_at, entry_lines);
        }
        Some(_) => {
            // Inline flow-style quick_commands cannot be patched safely.
            return yaml.to_string();
        }
        None => {
            if !lines.is_empty() && !lines.last().is_some_and(|l| l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push("quick_commands:".into());
            lines.extend(entry.lines().map(str::to_string));
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// `${arg}` parameter names declared in the current Profile (for hints).
pub fn draft_args_hint(draft: &str, declared: &[String]) -> Option<String> {
    let names: Vec<String> = template_placeholders(draft).into_iter().map(|p| p.name).collect();
    if names.is_empty() {
        return None;
    }
    let rendered: Vec<String> = names
        .iter()
        .map(|name| {
            if declared.iter().any(|d| d == name) {
                format!("${{{name}}}")
            } else {
                format!("${{{name}}}?")
            }
        })
        .collect();
    Some(crate::i18n::t_args(
        "notices.params",
        &[("params", rendered.join("  "))],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotterm_ui_kit::QuickBarState;

    fn chip(needs_args: bool, template: &str) -> QuickChip {
        QuickChip {
            id: "logs".into(),
            label: "logs".into(),
            template: template.into(),
            needs_args,
            confirm: false,
            target: None,
        }
    }

    #[test]
    fn chip_templates_fill_draft_and_use_command_run_only_when_unchanged() {
        let mut bar = QuickBarState::default();
        bar.set_chips(vec![chip(false, "tail -f app.log")]);
        assert!(bar.apply_chip_template("logs"));
        let chip = bar.chip("logs").unwrap().clone();
        assert_eq!(
            decide_send(&bar.draft, Some(&chip)),
            Some(SendDecision::QuickCommand { command_id: "logs".into() })
        );

        let edited = format!("{} --follow", bar.draft);
        assert_eq!(decide_send(&edited, Some(&chip)), Some(SendDecision::RawInput));

        let with_args = chip_with_args();
        assert_eq!(decide_send(&with_args.template, Some(&with_args)), Some(SendDecision::RawInput));
        assert_eq!(decide_send("   ", Some(&chip)), None);
    }

    fn chip_with_args() -> QuickChip {
        chip(true, "systemctl restart ${service}")
    }

    #[test]
    fn send_bytes_append_carriage_return_and_keep_newlines() {
        assert_eq!(encode_command_input("ls -la"), b"ls -la\r");
        assert_eq!(encode_command_input("echo a\ncat"), b"echo a\ncat\r");
        assert!(encode_command_input("中文").starts_with("中文".as_bytes()));
    }

    #[test]
    fn target_resolution_prefers_all_splits_and_selector() {
        let _locale = crate::i18n::test_locale_guard();
        assert_eq!(resolve_target(false, None), Target::Active);
        assert_eq!(resolve_target(false, Some(&TargetSelector::AllSplits)), Target::AllSplits);
        assert_eq!(
            resolve_target(false, Some(&TargetSelector::Session("s-1".into()))),
            Target::Session("s-1".into())
        );
        assert_eq!(resolve_target(true, Some(&TargetSelector::Active)), Target::AllSplits);
        assert_eq!(target_label(None), crate::i18n::t("notices.target_active"));
        assert_eq!(
            target_label(Some(&TargetSelector::AllSplits)),
            crate::i18n::t("notices.target_all_splits")
        );
    }

    #[test]
    fn history_navigation_preserves_unfinished_draft() {
        let mut history = CommandHistory::with_capacity(3);
        assert_eq!(history.previous("draft"), None);
        history.record("ls");
        history.record("git status");
        history.record("   ");
        history.record("git status");
        history.record("echo hi");
        assert_eq!(history.entries(), &["ls", "git status", "echo hi"]);
        assert_eq!(history.previous("half"), Some("echo hi".into()));
        assert_eq!(history.previous(""), Some("git status".into()));
        assert_eq!(history.previous(""), Some("ls".into()));
        assert_eq!(history.previous(""), Some("ls".into()));
        assert_eq!(history.next(), Some("git status".into()));
        assert_eq!(history.next(), Some("echo hi".into()));
        assert_eq!(history.next(), Some("half".into()));
        assert_eq!(history.next(), None);

        // Capacity drops the oldest entries.
        history.record("a");
        history.record("b");
        history.record("c");
        history.record("d");
        assert_eq!(history.entries(), &["b", "c", "d"]);
    }

    #[test]
    fn placeholders_are_parsed_located_and_filled() {
        let _locale = crate::i18n::test_locale_guard();
        let template = "kubectl logs -f ${deployment} -n ${namespace}";
        let placeholders = template_placeholders(template);
        assert_eq!(placeholders.len(), 2);
        assert_eq!(placeholders[0].name, "deployment");
        assert_eq!(&template[placeholders[0].start..placeholders[0].end], "${deployment}");
        let cursor = placeholders[1].start + 2;
        let active = active_placeholder(template, cursor).unwrap();
        assert_eq!(active.name, "namespace");
        assert!(active_placeholder(template, 0).is_none());
        assert_eq!(
            fill_placeholder(template, &active, "prod"),
            "kubectl logs -f ${deployment} -n prod"
        );
        assert_eq!(
            pending_args_hint(template).unwrap(),
            crate::i18n::t_args(
                "notices.pending_args",
                &[("names", "${deployment} ${namespace}".to_string())]
            )
        );
        assert_eq!(pending_args_hint("ls -la"), None);
        assert!(template_placeholders("bad ${unclosed").is_empty());
        assert!(template_placeholders("bad ${not valid}").is_empty());

        let hint = draft_args_hint(template, &["deployment".into()]).unwrap();
        assert!(hint.contains("${deployment}") && hint.contains("${namespace}?"));
        assert_eq!(command_id_from_draft("Git Status --short\n"), "git-status");
        assert_eq!(command_id_from_draft("   "), "cmd");
        assert_eq!(command_id_from_draft("kubectl"), "kubectl");
    }

    #[test]
    fn builtin_quick_commands_match_shell_family() {
        let win = builtin_quick_commands(Some("cmd.exe"), Some("local"));
        assert_eq!(win[0].template, "ipconfig");
        assert_eq!(win[1].template, "hostname");
        assert!(win.iter().all(|c| c.id.starts_with("builtin:") && !c.needs_args));

        let posix = builtin_quick_commands(Some("/bin/bash"), Some("local"));
        assert_eq!(posix[0].template, "ip addr");
        let ssh = builtin_quick_commands(None, Some("ssh"));
        assert_eq!(ssh[0].template, "ip addr");
    }

    #[test]
    fn update_quick_command_edits_name_and_command_preserving_rest() {
        let base = "schema_version: 1\nid: dev\nquick_commands:\n  - id: logs\n    name: 查看日志\n    command: tail -f app.log\n    confirm: true\n  - id: ip\n    name: IP\n    command: |\n      ip addr\n      hostname\nterminal:\n  cwd: ~\n";
        let updated = update_quick_command_yaml(base, "logs", "看日志", "tail -n 50 app.log").unwrap();
        let parsed: serde_yaml::Value = serde_yaml::from_str(&updated).unwrap();
        assert_eq!(parsed["quick_commands"][0]["name"].as_str(), Some("看日志"));
        assert_eq!(parsed["quick_commands"][0]["command"].as_str(), Some("tail -n 50 app.log"));
        assert_eq!(parsed["quick_commands"][0]["confirm"].as_bool(), Some(true));
        assert_eq!(parsed["quick_commands"][1]["command"].as_str(), Some("ip addr\nhostname\n"));
        assert!(updated.contains("terminal:\n  cwd: ~"));

        let updated = update_quick_command_yaml(&updated, "logs", "日志", "echo a\necho b").unwrap();
        let parsed: serde_yaml::Value = serde_yaml::from_str(&updated).unwrap();
        assert_eq!(parsed["quick_commands"][0]["command"].as_str(), Some("echo a\necho b\n"));
        assert_eq!(parsed["quick_commands"][1]["name"].as_str(), Some("IP"));
        assert!(updated.contains("confirm: true"));

        // Flow style / unknown id cannot be edited in place.
        assert!(update_quick_command_yaml("quick_commands: [{id: a, command: b}]\n", "a", "x", "y").is_none());
        assert!(update_quick_command_yaml(base, "missing", "x", "y").is_none());
    }

    #[test]
    fn add_quick_command_to_gui_e2e_profile_shape_parses() {
        let base = "schema_version: 1\nid: gui-local\nkind: terminal\nname: A GUI Local\nconnection:\n  type: local\n  shell:\n    program: cmd.exe\n    args: [\"/Q\"]\n  cwd: 'C:/work'\nquick_commands:\n  - id: chip\n    command: echo CHIP_RESULT_%Q%\n    name: Chip\n";
        let out = add_quick_command_yaml(base, "ipcheck", "ipcheck", "echo QUICKADD_OK");
        let parsed: serde_yaml::Value = serde_yaml::from_str(&out).expect("valid yaml");
        assert_eq!(parsed["quick_commands"][1]["id"].as_str(), Some("ipcheck"));
        let meta = crate::profile_parse::parse_profile_meta(&out);
        assert_eq!(meta.quick_commands.len(), 2);
        assert_eq!(meta.quick_commands[1].label, "ipcheck");
    }

    #[test]
    fn add_quick_command_appends_to_existing_or_new_section() {
        let base = "schema_version: 1\nid: dev\nkind: terminal\n";
        let out = add_quick_command_yaml(base, "logs", "查看日志", "kubectl logs -f app");
        assert!(out.contains("quick_commands:\n  - id: logs\n    name: 查看日志\n    command: kubectl logs -f app\n"));
        let parsed: serde_yaml::Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(parsed["quick_commands"][0]["id"].as_str(), Some("logs"));

        let with_existing = "id: dev\nquick_commands:\n  - id: a\n    command: echo a\nterminal:\n  cwd: ~\n";
        let out = add_quick_command_yaml(with_existing, "b", "multi", "echo b\necho c");
        let parsed: serde_yaml::Value = serde_yaml::from_str(&out).unwrap();
        let cmds = parsed["quick_commands"].as_sequence().unwrap();
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[1]["id"].as_str(), Some("b"));
        assert_eq!(cmds[1]["command"].as_str(), Some("echo b\necho c\n"));
        assert!(out.contains("terminal:\n  cwd: ~"));
        assert!(parsed["terminal"]["cwd"].is_null());
    }
}
