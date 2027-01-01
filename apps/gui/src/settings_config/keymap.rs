//! Hotkey action table, key capture helpers and keymap YAML patches.

use crate::keymap::{parse_key_combo, ModifierState};

use super::yaml_patch::{
    block_range, find_key_line, indent_of, is_blank_or_comment, join_lines,
    split_inline_comment, split_lines, yaml_scalar,
};

// ---------------------------------------------------------------------------
// Hotkey action table and key capture helpers
// ---------------------------------------------------------------------------

pub struct HotkeyActionSpec {
    pub action: &'static str,
    pub label_key: &'static str,
    pub tab_index: Option<usize>,
    pub default_keys: &'static [&'static str],
}

/// Actions supported by `keymap.rs` (`Shortcut`), in the order shown by the
/// settings UI. Keep in sync with `rabby_profile::KEYMAP_ACTIONS`.
pub const HOTKEY_ACTIONS: &[HotkeyActionSpec] = &[
    HotkeyActionSpec {
        action: "profile.open",
        label_key: "settings.hotkeys.action.profile_open",
        tab_index: None,
        default_keys: &["Ctrl+Shift+P"],
    },
    HotkeyActionSpec {
        action: "session.new_local",
        label_key: "settings.hotkeys.action.session_new_local",
        tab_index: None,
        default_keys: &["Ctrl+Shift+T"],
    },
    HotkeyActionSpec {
        action: "surface.close",
        label_key: "settings.hotkeys.action.surface_close",
        tab_index: None,
        default_keys: &["Ctrl+W"],
    },
    HotkeyActionSpec {
        action: "surface.switch_1",
        label_key: "settings.hotkeys.action.switch_tab",
        tab_index: Some(1),
        default_keys: &["Alt+1", "Ctrl+1"],
    },
    HotkeyActionSpec {
        action: "surface.switch_2",
        label_key: "settings.hotkeys.action.switch_tab",
        tab_index: Some(2),
        default_keys: &["Alt+2", "Ctrl+2"],
    },
    HotkeyActionSpec {
        action: "surface.switch_3",
        label_key: "settings.hotkeys.action.switch_tab",
        tab_index: Some(3),
        default_keys: &["Alt+3", "Ctrl+3"],
    },
    HotkeyActionSpec {
        action: "surface.switch_4",
        label_key: "settings.hotkeys.action.switch_tab",
        tab_index: Some(4),
        default_keys: &["Alt+4", "Ctrl+4"],
    },
    HotkeyActionSpec {
        action: "surface.switch_5",
        label_key: "settings.hotkeys.action.switch_tab",
        tab_index: Some(5),
        default_keys: &["Alt+5", "Ctrl+5"],
    },
    HotkeyActionSpec {
        action: "surface.switch_6",
        label_key: "settings.hotkeys.action.switch_tab",
        tab_index: Some(6),
        default_keys: &["Alt+6", "Ctrl+6"],
    },
    HotkeyActionSpec {
        action: "surface.switch_7",
        label_key: "settings.hotkeys.action.switch_tab",
        tab_index: Some(7),
        default_keys: &["Alt+7", "Ctrl+7"],
    },
    HotkeyActionSpec {
        action: "surface.switch_8",
        label_key: "settings.hotkeys.action.switch_tab",
        tab_index: Some(8),
        default_keys: &["Alt+8", "Ctrl+8"],
    },
    HotkeyActionSpec {
        action: "surface.switch_9",
        label_key: "settings.hotkeys.action.switch_tab",
        tab_index: Some(9),
        default_keys: &["Alt+9", "Ctrl+9"],
    },
    HotkeyActionSpec {
        action: "command.focus",
        label_key: "settings.hotkeys.action.command_focus",
        tab_index: None,
        default_keys: &["Ctrl+L"],
    },
    HotkeyActionSpec {
        action: "command.send_all",
        label_key: "settings.hotkeys.action.command_send_all",
        tab_index: None,
        default_keys: &["Ctrl+Shift+Enter"],
    },
    HotkeyActionSpec {
        action: "view.toggle_fullscreen",
        label_key: "settings.hotkeys.action.toggle_fullscreen",
        tab_index: None,
        default_keys: &["F11"],
    },
    HotkeyActionSpec {
        action: "view.toggle_focus_mode",
        label_key: "settings.hotkeys.action.toggle_focus_mode",
        tab_index: None,
        default_keys: &[],
    },
    HotkeyActionSpec {
        action: "terminal.search",
        label_key: "settings.hotkeys.action.terminal_search",
        tab_index: None,
        default_keys: &["Ctrl+F"],
    },
    HotkeyActionSpec {
        action: "terminal.copy",
        label_key: "settings.hotkeys.action.terminal_copy",
        tab_index: None,
        default_keys: &["Ctrl+Shift+C", "Ctrl+Insert"],
    },
    HotkeyActionSpec {
        action: "terminal.paste",
        label_key: "settings.hotkeys.action.terminal_paste",
        tab_index: None,
        default_keys: &["Ctrl+Shift+V", "Shift+Insert"],
    },
    HotkeyActionSpec {
        action: "terminal.ctrl_c",
        label_key: "settings.hotkeys.action.terminal_ctrl_c",
        tab_index: None,
        default_keys: &["Ctrl+C"],
    },
    HotkeyActionSpec {
        action: "session.retry",
        label_key: "settings.hotkeys.action.session_retry",
        tab_index: None,
        default_keys: &["Ctrl+R"],
    },
    HotkeyActionSpec {
        action: "ui.cancel",
        label_key: "settings.hotkeys.action.cancel",
        tab_index: None,
        default_keys: &["Esc"],
    },
    HotkeyActionSpec {
        action: "picker.next",
        label_key: "settings.hotkeys.action.picker_next",
        tab_index: None,
        default_keys: &["Down"],
    },
    HotkeyActionSpec {
        action: "picker.previous",
        label_key: "settings.hotkeys.action.picker_previous",
        tab_index: None,
        default_keys: &["Up"],
    },
    HotkeyActionSpec {
        action: "picker.confirm",
        label_key: "settings.hotkeys.action.picker_confirm",
        tab_index: None,
        default_keys: &["Enter"],
    },
    HotkeyActionSpec {
        action: "command.history_prev",
        label_key: "settings.hotkeys.action.history_prev",
        tab_index: None,
        default_keys: &["Up"],
    },
    HotkeyActionSpec {
        action: "command.history_next",
        label_key: "settings.hotkeys.action.history_next",
        tab_index: None,
        default_keys: &["Down"],
    },
    HotkeyActionSpec {
        action: "quick_command.save",
        label_key: "settings.hotkeys.action.quick_command_save",
        tab_index: None,
        default_keys: &["Ctrl+Shift+S"],
    },
];

pub fn hotkey_action_label(spec: &HotkeyActionSpec) -> String {
    match spec.tab_index {
        Some(index) => crate::i18n::t_args(spec.label_key, &[("index", index.to_string())]),
        None => crate::i18n::t(spec.label_key),
    }
}

/// Keys configured for `action` in `keymap.bindings`.
pub fn bindings_for_action<'a>(bindings: &'a [(String, String)], action: &str) -> Vec<&'a str> {
    bindings
        .iter()
        .filter(|(a, _)| a == action)
        .map(|(_, keys)| keys.as_str())
        .collect()
}

/// True when `combo` is already bound (to any action) in `bindings`.
pub fn combo_in_use(bindings: &[(String, String)], combo: &str) -> bool {
    let Some(target) = parse_key_combo(combo) else {
        return false;
    };
    bindings.iter().any(|(_, keys)| {
        parse_key_combo(keys)
            .map(|existing| existing == target)
            .unwrap_or(false)
    })
}

/// True when `action` + `keys` appears in `disabled_bindings` (combos are
/// compared normalized so `alt+1` matches `Alt+1`).
pub fn binding_disabled(
    disabled_bindings: &[(String, String)],
    action: &str,
    keys: &str,
) -> bool {
    let Some(target) = parse_key_combo(keys) else {
        return false;
    };
    disabled_bindings.iter().any(|(a, k)| {
        a == action
            && parse_key_combo(k)
                .map(|existing| existing == target)
                .unwrap_or(false)
    })
}

/// True when `combo` would shadow another binding: either a custom
/// `keymap.bindings` entry or a built-in default shown on the Hotkeys page
/// (disabled defaults are hidden, so their combos can be captured/restored).
/// The GUI refuses capture with a visible conflict message so the page's
/// configured/default chips always match what the resolver actually does.
pub fn combo_conflicts(
    bindings: &[(String, String)],
    disabled_bindings: &[(String, String)],
    combo: &str,
) -> bool {
    if combo_in_use(bindings, combo) {
        return true;
    }
    let Some(target) = parse_key_combo(combo) else {
        return false;
    };
    HOTKEY_ACTIONS.iter().any(|spec| {
        spec.default_keys.iter().any(|keys| {
            parse_key_combo(keys)
                .map(|default| default == target)
                .unwrap_or(false)
                && !binding_disabled(disabled_bindings, spec.action, keys)
        })
    })
}

/// True when capturing `combo` for `action` re-enables a built-in default that
/// was previously disabled (`keymap.disabled_bindings`). The handler removes
/// the disabled entry instead of adding a duplicate custom binding.
pub fn capture_restores_disabled_default(
    disabled_bindings: &[(String, String)],
    action: &str,
    combo: &str,
) -> bool {
    let Some(target) = parse_key_combo(combo) else {
        return false;
    };
    HOTKEY_ACTIONS.iter().any(|spec| {
        spec.action == action
            && spec.default_keys.iter().any(|default| {
                parse_key_combo(default) == Some(target.clone())
                    && binding_disabled(disabled_bindings, spec.action, default)
            })
    })
}

/// Remove all disabled entries matching `action` + `combo` (normalized).
pub fn remove_disabled_binding(
    disabled_bindings: &mut Vec<(String, String)>,
    action: &str,
    combo: &str,
) -> bool {
    let Some(target) = parse_key_combo(combo) else {
        return false;
    };
    let before = disabled_bindings.len();
    disabled_bindings
        .retain(|(a, keys)| !(a == action && parse_key_combo(keys) == Some(target.clone())));
    disabled_bindings.len() != before
}

/// Remove one binding entry (first exact match of action + keys).
pub fn remove_binding(bindings: &mut Vec<(String, String)>, action: &str, keys: &str) -> bool {
    if let Some(idx) = bindings
        .iter()
        .position(|(a, k)| a == action && k == keys)
    {
        bindings.remove(idx);
        true
    } else {
        false
    }
}

/// Format a captured keystroke as a `keymap.bindings[].keys` string.
/// Bare modifier keys and unnamed keys return `None`.
pub fn format_hotkey_combo(
    key: &str,
    key_char: Option<&str>,
    mods: ModifierState,
) -> Option<String> {
    let lower = key.trim().to_ascii_lowercase();
    if lower.is_empty()
        || matches!(
            lower.as_str(),
            "control"
                | "ctrl"
                | "shift"
                | "alt"
                | "option"
                | "opt"
                | "platform"
                | "super"
                | "meta"
                | "cmd"
                | "command"
                | "win"
                | "fn"
        )
    {
        return None;
    }
    let token = match lower.as_str() {
        "enter" | "return" => "Enter".to_string(),
        "tab" => "Tab".to_string(),
        "backspace" => "Backspace".to_string(),
        "delete" | "del" => "Delete".to_string(),
        "insert" | "ins" => "Insert".to_string(),
        "escape" | "esc" => "Escape".to_string(),
        "up" | "arrowup" => "Up".to_string(),
        "down" | "arrowdown" => "Down".to_string(),
        "left" | "arrowleft" => "Left".to_string(),
        "right" | "arrowright" => "Right".to_string(),
        "home" => "Home".to_string(),
        "end" => "End".to_string(),
        "pageup" => "PageUp".to_string(),
        "pagedown" => "PageDown".to_string(),
        "space" | "spacebar" => "Space".to_string(),
        other if other.starts_with('f') => {
            let rest = &other[1..];
            let n: u8 = rest.parse().ok()?;
            if (1..=20).contains(&n) {
                format!("F{n}")
            } else {
                return None;
            }
        }
        _ => {
            let single = |text: &str| {
                let mut chars = text.chars();
                let ch = chars.next()?;
                chars.next().is_none().then_some(ch)
            };
            let ch = single(key).or_else(|| key_char.and_then(single))?;
            if ch == ' ' {
                "Space".to_string()
            } else if ch.is_ascii_alphabetic() {
                ch.to_ascii_uppercase().to_string()
            } else {
                ch.to_string()
            }
        }
    };
    let mut parts: Vec<&str> = Vec::new();
    if mods.ctrl {
        parts.push("Ctrl");
    }
    if mods.alt {
        parts.push("Alt");
    }
    if mods.shift {
        parts.push("Shift");
    }
    if mods.platform {
        parts.push("Super");
    }
    parts.push(&token);
    let combo = parts.join("+");
    parse_key_combo(&combo).map(|_| combo)
}

/// Replace `keymap.bindings` with `bindings` while preserving comments and
/// other keys (`keymap.preset`, other sections).
pub fn patch_keymap_bindings(yaml: &str, bindings: &[(String, String)]) -> String {
    patch_keymap_binding_field(yaml, "bindings", bindings)
}

/// Replace `keymap.disabled_bindings` (disabled built-in defaults) while
/// preserving comments and all other keys.
pub fn patch_keymap_disabled_bindings(
    yaml: &str,
    disabled_bindings: &[(String, String)],
) -> String {
    patch_keymap_binding_field(yaml, "disabled_bindings", disabled_bindings)
}

fn patch_keymap_binding_field(
    yaml: &str,
    field: &str,
    bindings: &[(String, String)],
) -> String {
    let (mut lines, trailing) = split_lines(yaml);
    let keymap_idx = find_key_line(&lines, 0, lines.len(), Some(0), "keymap");
    let render_items = |item_indent: usize| -> Vec<String> {
        let pad = " ".repeat(item_indent);
        let mut out = Vec::with_capacity(bindings.len() * 2);
        for (action, keys) in bindings {
            out.push(format!("{pad}- action: {}", yaml_scalar(action)));
            out.push(format!("{pad}  keys: {}", yaml_scalar(keys)));
        }
        out
    };
    let Some(keymap_idx) = keymap_idx else {
        if bindings.is_empty() {
            return yaml.to_string();
        }
        if !lines.is_empty() && !lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.push("keymap:".to_string());
        lines.push(format!("  {field}:"));
        lines.extend(render_items(4));
        return join_lines(lines, trailing);
    };

    let keymap_indent = indent_of(&lines[keymap_idx]);
    let keymap_end = block_range(&lines, keymap_idx).1;
    let child_indent = lines
        .iter()
        .take(keymap_end)
        .skip(keymap_idx + 1)
        .filter(|line| !is_blank_or_comment(line))
        .map(|line| indent_of(line))
        .filter(|ind| *ind > keymap_indent)
        .min()
        .unwrap_or(keymap_indent + 2);
    if let Some(bindings_idx) =
        find_key_line(&lines, keymap_idx + 1, keymap_end, Some(child_indent), field)
    {
        let bindings_indent = indent_of(&lines[bindings_idx]);
        let comment = split_inline_comment(&lines[bindings_idx]).1.trim_end().to_string();
        let (code, _) = split_inline_comment(&lines[bindings_idx]);
        let after_colon = code.split_once(':').map(|(_, v)| v.trim()).unwrap_or("").to_string();
        let mut remove_end = bindings_idx + 1;
        if after_colon.is_empty() {
            let mut last_item = None;
            for (idx, line) in lines.iter().enumerate().skip(bindings_idx + 1).take(keymap_end.saturating_sub(bindings_idx + 1)) {
                if is_blank_or_comment(line) {
                    continue;
                }
                let ind = indent_of(line);
                let trimmed = line.trim_start();
                if ind > bindings_indent || (ind == bindings_indent && (trimmed == "-" || trimmed.starts_with("- "))) {
                    last_item = Some(idx);
                } else {
                    break;
                }
            }
            if let Some(last) = last_item {
                remove_end = last + 1;
            }
        }
        let pad = " ".repeat(bindings_indent);
        let mut replacement = Vec::new();
        if bindings.is_empty() {
            let mut line = format!("{pad}{field}: []");
            if !comment.is_empty() {
                line.push(' ');
                line.push_str(&comment);
            }
            replacement.push(line);
        } else {
            let mut line = format!("{pad}{field}:");
            if !comment.is_empty() {
                line.push(' ');
                line.push_str(&comment);
            }
            replacement.push(line);
            replacement.extend(render_items(bindings_indent + 2));
        }
        lines.splice(bindings_idx..remove_end, replacement);
        return join_lines(lines, trailing);
    }

    // `keymap:` exists but `field:` is missing.
    let pad = " ".repeat(child_indent);
    let mut inserted = Vec::new();
    if bindings.is_empty() {
        inserted.push(format!("{pad}{field}: []"));
    } else {
        inserted.push(format!("{pad}{field}:"));
        inserted.extend(render_items(child_indent + 2));
    }
    let mut insert_at = keymap_idx + 1;
    for (idx, line) in lines.iter().enumerate().take(keymap_end).skip(keymap_idx + 1) {
        if is_blank_or_comment(line) {
            continue;
        }
        if indent_of(line) > keymap_indent {
            insert_at = idx + 1;
        }
    }
    lines.splice(insert_at..insert_at, inserted);
    join_lines(lines, trailing)
}
