//! Pure mapping from GPUI keystroke fields to `terminal-input` key events.
//!
//! Kept independent of GPUI types so it can be unit-tested without the `gpu`
//! feature enabled.

use rabby_terminal_input::{Key, KeyEvent, Modifiers};

/// Modifier state extracted from a GPUI keystroke.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModifierState {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub platform: bool,
}

/// Map a GPUI keystroke (`key` is the printed key name, `key_char` the typed
/// character when the platform reports one) to a `terminal-input` event.
pub fn map_keystroke(key: &str, key_char: Option<&str>, mods: ModifierState) -> Option<KeyEvent> {
    let normalized = key.to_ascii_lowercase();
    let modifiers = Modifiers {
        ctrl: mods.ctrl,
        alt: mods.alt,
        shift: mods.shift,
        super_key: mods.platform,
    };

    let named = match normalized.as_str() {
        "enter" | "return" => Some(Key::Enter),
        "tab" => Some(Key::Tab),
        "backspace" => Some(Key::Backspace),
        "escape" | "esc" => Some(Key::Escape),
        "up" | "arrowup" => Some(Key::Up),
        "down" | "arrowdown" => Some(Key::Down),
        "left" | "arrowleft" => Some(Key::Left),
        "right" | "arrowright" => Some(Key::Right),
        "home" => Some(Key::Home),
        "end" => Some(Key::End),
        "insert" => Some(Key::Insert),
        "delete" => Some(Key::Delete),
        "pageup" => Some(Key::PageUp),
        "pagedown" => Some(Key::PageDown),
        "space" => Some(Key::Char(' ')),
        other => parse_function_key(other).map(Key::Function),
    };
    if let Some(key) = named {
        return Some(KeyEvent { key, modifiers });
    }

    // Ctrl/Alt modifier combinations are encoded from the base key, not the
    // shifted glyph (Ctrl+C -> 0x03, not the 'C' character path).
    let prefer_typed = !mods.ctrl && !mods.platform;
    if prefer_typed {
        if let Some(ch) = key_char.and_then(single_char) {
            return Some(KeyEvent { key: Key::Char(ch), modifiers });
        }
    }
    if let Some(ch) = single_char(key_char.unwrap_or("")).or_else(|| single_char(&normalized)) {
        // Shifted letters on layouts where `key` is lowercase still encode fine
        // because `key` carries the unshifted character; preferred `key_char`
        // above already reflects shift when available.
        return Some(KeyEvent { key: Key::Char(ch), modifiers });
    }
    None
}

fn parse_function_key(key: &str) -> Option<u8> {
    let rest = key.strip_prefix('f')?;
    let n: u8 = rest.parse().ok()?;
    (1..=20).contains(&n).then_some(n)
}

fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let ch = chars.next()?;
    chars.next().is_none().then_some(ch)
}

/// High-level GUI actions bound by the built-in keymap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut {
    ProfilePicker,
    NewLocalTerminal,
    CloseSurface,
    SwitchSurface(usize),
    FocusCommand,
    SendAllSplits,
    ToggleFullscreen,
    ToggleFocusMode,
    ToggleTerminalSearch,
    CopySelection,
    PasteSelection,
    /// Intelligent Ctrl+C: copy and clear the selection when one exists,
    /// otherwise send `0x03` to the foreground process.
    IntelligentCtrlC,
    Retry,
    Cancel,
    PickNext,
    PickPrevious,
    Confirm,
    CommandHistoryPrevious,
    CommandHistoryNext,
    SaveQuickCommand,
}

/// Lightweight UI context that decides which shortcut applies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShortcutContext {
    pub picker_open: bool,
    pub terminal_search_open: bool,
    pub command_focused: bool,
    pub terminal_focused: bool,
}

impl Shortcut {
    /// Canonical action name accepted in Profile `keymap.bindings[].action`
    /// (mirrors `rabby_profile::KEYMAP_ACTIONS`, docs/03 §5).
    pub fn action_name(self) -> &'static str {
        match self {
            Shortcut::ProfilePicker => "profile.open",
            Shortcut::NewLocalTerminal => "session.new_local",
            Shortcut::CloseSurface => "surface.close",
            Shortcut::SwitchSurface(idx) => match idx {
                0 => "surface.switch_1",
                1 => "surface.switch_2",
                2 => "surface.switch_3",
                3 => "surface.switch_4",
                4 => "surface.switch_5",
                5 => "surface.switch_6",
                6 => "surface.switch_7",
                7 => "surface.switch_8",
                _ => "surface.switch_9",
            },
            Shortcut::FocusCommand => "command.focus",
            Shortcut::SendAllSplits => "command.send_all",
            Shortcut::ToggleFullscreen => "view.toggle_fullscreen",
            Shortcut::ToggleFocusMode => "view.toggle_focus_mode",
            Shortcut::ToggleTerminalSearch => "terminal.search",
            Shortcut::CopySelection => "terminal.copy",
            Shortcut::PasteSelection => "terminal.paste",
            Shortcut::IntelligentCtrlC => "terminal.ctrl_c",
            Shortcut::Retry => "session.retry",
            Shortcut::Cancel => "ui.cancel",
            Shortcut::PickNext => "picker.next",
            Shortcut::PickPrevious => "picker.previous",
            Shortcut::Confirm => "picker.confirm",
            Shortcut::CommandHistoryPrevious => "command.history_prev",
            Shortcut::CommandHistoryNext => "command.history_next",
            Shortcut::SaveQuickCommand => "quick_command.save",
        }
    }

    /// Parse a Profile keymap action name into a shortcut.
    pub fn from_action(action: &str) -> Option<Shortcut> {
        Some(match action.trim() {
            "profile.open" => Shortcut::ProfilePicker,
            "session.new_local" => Shortcut::NewLocalTerminal,
            "surface.close" => Shortcut::CloseSurface,
            "surface.switch_1" => Shortcut::SwitchSurface(0),
            "surface.switch_2" => Shortcut::SwitchSurface(1),
            "surface.switch_3" => Shortcut::SwitchSurface(2),
            "surface.switch_4" => Shortcut::SwitchSurface(3),
            "surface.switch_5" => Shortcut::SwitchSurface(4),
            "surface.switch_6" => Shortcut::SwitchSurface(5),
            "surface.switch_7" => Shortcut::SwitchSurface(6),
            "surface.switch_8" => Shortcut::SwitchSurface(7),
            "surface.switch_9" => Shortcut::SwitchSurface(8),
            "command.focus" => Shortcut::FocusCommand,
            "command.send_all" => Shortcut::SendAllSplits,
            "view.toggle_fullscreen" => Shortcut::ToggleFullscreen,
            "view.toggle_focus_mode" => Shortcut::ToggleFocusMode,
            "terminal.search" => Shortcut::ToggleTerminalSearch,
            "terminal.copy" => Shortcut::CopySelection,
            "terminal.paste" => Shortcut::PasteSelection,
            "terminal.ctrl_c" => Shortcut::IntelligentCtrlC,
            "session.retry" => Shortcut::Retry,
            "ui.cancel" => Shortcut::Cancel,
            "picker.next" => Shortcut::PickNext,
            "picker.previous" => Shortcut::PickPrevious,
            "picker.confirm" => Shortcut::Confirm,
            "command.history_prev" => Shortcut::CommandHistoryPrevious,
            "command.history_next" => Shortcut::CommandHistoryNext,
            "quick_command.save" => Shortcut::SaveQuickCommand,
            _ => return None,
        })
    }
}

/// Parsed `Modifiers+Key` combo from Profile `keymap.bindings[].keys`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyCombo {
    pub mods: ModifierState,
    pub key: String,
}

/// Parse `Ctrl+Shift+P` / `F11` into a combo. Unknown modifiers, duplicate
/// modifiers, a bare modifier as the key or empty segments return `None`.
pub fn parse_key_combo(raw: &str) -> Option<KeyCombo> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let parts: Vec<&str> = raw.split('+').map(str::trim).collect();
    if parts.is_empty() || parts.iter().any(|p| p.is_empty()) {
        return None;
    }
    let (mod_parts, key_part) = parts.split_at(parts.len() - 1);
    let raw_key = key_part[0].to_ascii_lowercase();
    // Normalize common aliases so Profile `Esc` matches GPUI's `escape` key
    // name in custom bindings and disabled defaults.
    let key = match raw_key.as_str() {
        "esc" => "escape".to_string(),
        "return" => "enter".to_string(),
        _ => raw_key,
    };
    let modifier_names = [
        "ctrl", "control", "alt", "option", "opt", "shift", "super", "cmd", "command", "meta",
        "win", "platform",
    ];
    if key.is_empty()
        || key.len() > 16
        || key.chars().any(|c| c.is_whitespace() || c.is_control())
        || modifier_names.contains(&key.as_str())
    {
        return None;
    }
    let mut mods = ModifierState::default();
    for part in mod_parts {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => {
                if mods.ctrl {
                    return None;
                }
                mods.ctrl = true;
            }
            "alt" | "option" | "opt" => {
                if mods.alt {
                    return None;
                }
                mods.alt = true;
            }
            "shift" => {
                if mods.shift {
                    return None;
                }
                mods.shift = true;
            }
            "super" | "cmd" | "command" | "meta" | "win" | "platform" => {
                if mods.platform {
                    return None;
                }
                mods.platform = true;
            }
            _ => return None,
        }
    }
    Some(KeyCombo { mods, key })
}

/// Custom key bindings parsed from the global Profile (`keymap.bindings`) plus
/// the disabled built-in defaults (`keymap.disabled_bindings`). Unknown actions
/// and invalid key combos are ignored; later entries win.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeymapBindings {
    entries: Vec<(KeyCombo, Shortcut)>,
    disabled: Vec<(KeyCombo, Shortcut)>,
}

impl KeymapBindings {
    pub fn from_profile(
        bindings: &[(String, String)],
        disabled_bindings: &[(String, String)],
    ) -> Self {
        let mut entries: Vec<(KeyCombo, Shortcut)> = Vec::new();
        for (action, keys) in bindings {
            let Some(shortcut) = Shortcut::from_action(action) else {
                continue;
            };
            let Some(combo) = parse_key_combo(keys) else {
                continue;
            };
            // Same combo bound again replaces the previous target; same action
            // bound to another combo is appended (first matching wins).
            entries.retain(|(existing, _)| existing != &combo);
            entries.push((combo, shortcut));
        }
        let mut disabled: Vec<(KeyCombo, Shortcut)> = Vec::new();
        for (action, keys) in disabled_bindings {
            let Some(shortcut) = Shortcut::from_action(action) else {
                continue;
            };
            let Some(combo) = parse_key_combo(keys) else {
                continue;
            };
            disabled.retain(|(existing, existing_shortcut)| {
                !(existing == &combo && *existing_shortcut == shortcut)
            });
            disabled.push((combo, shortcut));
        }
        Self { entries, disabled }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn disabled_len(&self) -> usize {
        self.disabled.len()
    }

    pub fn resolve(&self, key: &str, mods: ModifierState) -> Option<Shortcut> {
        let key = key.to_ascii_lowercase();
        self.entries
            .iter()
            .find(|(combo, _)| combo.key == key && combo_mods_match(combo.mods, mods))
            .map(|(_, shortcut)| *shortcut)
    }

    /// True when the built-in default combo for `shortcut` was explicitly
    /// disabled (`keymap.disabled_bindings`). Only that action's default is
    /// suppressed; other defaults and custom bindings stay active.
    pub fn is_disabled(&self, key: &str, mods: ModifierState, shortcut: Shortcut) -> bool {
        let key = key.to_ascii_lowercase();
        self.disabled.iter().any(|(combo, disabled_shortcut)| {
            *disabled_shortcut == shortcut && combo.key == key && combo_mods_match(combo.mods, mods)
        })
    }
}

fn combo_mods_match(combo: ModifierState, pressed: ModifierState) -> bool {
    if combo.alt != pressed.alt || combo.shift != pressed.shift {
        return false;
    }
    // `Ctrl` bindings also accept the platform modifier (Cmd/Super), matching
    // the built-in resolver; explicit `Super`/`Cmd` bindings require it.
    let ctrl_ok = if combo.platform {
        pressed.platform
    } else if combo.ctrl {
        pressed.ctrl || pressed.platform
    } else {
        !pressed.ctrl && !pressed.platform
    };
    ctrl_ok
}

/// Resolve a keystroke using Profile overrides first, then the built-in map.
/// Disabled defaults (`keymap.disabled_bindings`) suppress only the matching
/// default action/combo; custom `keymap.bindings` still take precedence. The
/// picker modal keeps ownership of navigation keys while open.
pub fn resolve_shortcut_with_bindings(
    key: &str,
    mods: ModifierState,
    ctx: ShortcutContext,
    bindings: &KeymapBindings,
) -> Option<Shortcut> {
    if ctx.picker_open {
        return resolve_shortcut(key, mods, ctx);
    }
    if let Some(shortcut) = bindings.resolve(key, mods) {
        return Some(shortcut);
    }
    let shortcut = resolve_shortcut(key, mods, ctx)?;
    if bindings.is_disabled(key, mods, shortcut) {
        return None;
    }
    Some(shortcut)
}

/// Resolve a GPUI keystroke to a GUI shortcut. `key` is the lowercased key
/// name (e.g. `"p"`, `"enter"`, `"f11"`).
pub fn resolve_shortcut(
    key: &str,
    mods: ModifierState,
    ctx: ShortcutContext,
) -> Option<Shortcut> {
    let key = key.to_ascii_lowercase();
    let ctrl = mods.ctrl || mods.platform;

    // Picker modal owns navigation keys while open.
    if ctx.picker_open {
        if key == "escape" {
            return Some(Shortcut::Cancel);
        }
        if ctrl && mods.shift && key == "p" {
            return Some(Shortcut::ProfilePicker);
        }
        if key == "up" {
            return Some(Shortcut::PickPrevious);
        }
        if key == "down" {
            return Some(Shortcut::PickNext);
        }
        if key == "enter" && !mods.shift && !ctrl {
            return Some(Shortcut::Confirm);
        }
        if key == "enter" && ctrl && mods.shift {
            return Some(Shortcut::Confirm);
        }
        return None;
    }

    if mods.alt {
        // Alt+1..9 switch tabs (top-row number keys); other Alt combos are
        // left to widgets/terminal.
        if !ctrl && !mods.shift && !mods.platform && key.len() == 1 {
            let b = key.as_bytes()[0];
            if b.is_ascii_digit() && b >= b'1' {
                return Some(Shortcut::SwitchSurface((b - b'1') as usize));
            }
        }
        return None;
    }
    if key == "f11" && !ctrl && !mods.shift {
        return Some(Shortcut::ToggleFullscreen);
    }
    // Windows/Linux terminal clipboard defaults: Ctrl+Insert copies and
    // Shift+Insert pastes (in addition to Ctrl+Shift+C/V).
    if key == "insert" && !mods.alt {
        if ctrl && !mods.shift {
            return Some(Shortcut::CopySelection);
        }
        if mods.shift && !ctrl {
            return Some(Shortcut::PasteSelection);
        }
    }
    if key == "escape" && ctx.terminal_search_open {
        return Some(Shortcut::Cancel);
    }
    if key == "up" && ctx.command_focused && !ctrl && !mods.shift {
        return Some(Shortcut::CommandHistoryPrevious);
    }
    if key == "down" && ctx.command_focused && !ctrl && !mods.shift {
        return Some(Shortcut::CommandHistoryNext);
    }
    if ctrl && mods.shift {
        return match key.as_str() {
            "p" => Some(Shortcut::ProfilePicker),
            "t" => Some(Shortcut::NewLocalTerminal),
            "enter" if ctx.command_focused => Some(Shortcut::SendAllSplits),
            "s" if ctx.command_focused => Some(Shortcut::SaveQuickCommand),
            "c" => Some(Shortcut::CopySelection),
            "v" => Some(Shortcut::PasteSelection),
            _ => None,
        };
    }
    if ctrl {
        return match key.as_str() {
            // Default Ctrl+C is an explicit shortcut only while the terminal
            // itself is focused; text inputs keep native Ctrl+C copy.
            "c" if ctx.terminal_focused => Some(Shortcut::IntelligentCtrlC),
            "w" => Some(Shortcut::CloseSurface),
            "l" => Some(Shortcut::FocusCommand),
            "f" => Some(Shortcut::ToggleTerminalSearch),
            "r" => Some(Shortcut::Retry),
            digit if digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit() => {
                let n = digit.as_bytes()[0] - b'0';
                if n >= 1 {
                    Some(Shortcut::SwitchSurface(n as usize - 1))
                } else {
                    None
                }
            }
            _ => None,
        };
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mods(ctrl: bool, alt: bool, shift: bool, platform: bool) -> ModifierState {
        ModifierState { ctrl, alt, shift, platform }
    }

    #[test]
    fn letters_control_and_shift() {
        let ctrl_c = map_keystroke("c", None, mods(true, false, false, false)).unwrap();
        assert_eq!(ctrl_c, KeyEvent::new(Key::Char('c'), Modifiers::CTRL));

        let shifted = map_keystroke("a", Some("A"), mods(false, false, true, false)).unwrap();
        assert_eq!(shifted, KeyEvent::new(Key::Char('A'), Modifiers::SHIFT));

        let alt_b = map_keystroke("b", Some("b"), mods(false, true, false, false)).unwrap();
        assert_eq!(alt_b, KeyEvent::new(Key::Char('b'), Modifiers::ALT));
    }

    #[test]
    fn navigation_and_function_keys() {
        assert_eq!(
            map_keystroke("enter", None, ModifierState::default()).unwrap(),
            KeyEvent::plain(Key::Enter)
        );
        assert_eq!(
            map_keystroke("Up", None, ModifierState::default()).unwrap(),
            KeyEvent::plain(Key::Up)
        );
        assert_eq!(
            map_keystroke("delete", None, ModifierState::default()).unwrap(),
            KeyEvent::plain(Key::Delete)
        );
        assert_eq!(
            map_keystroke("f5", None, ModifierState::default()).unwrap(),
            KeyEvent::plain(Key::Function(5))
        );
        assert_eq!(
            map_keystroke("space", None, ModifierState::default()).unwrap(),
            KeyEvent::plain(Key::Char(' '))
        );
        assert!(map_keystroke("unknown-key-name", None, ModifierState::default()).is_none());
    }

    #[test]
    fn unicode_and_ctrl_shift() {
        assert_eq!(
            map_keystroke("中", Some("中"), ModifierState::default()).unwrap(),
            KeyEvent::plain(Key::Char('中'))
        );
        let ctrl_shift_c = map_keystroke("c", Some("C"), mods(true, false, true, false)).unwrap();
        assert_eq!(ctrl_shift_c.modifiers, Modifiers::new(true, false, true, false));
    }

    #[test]
    fn shortcut_resolution_global_and_contextual() {
        let ctrl = mods(true, false, false, false);
        let ctrl_shift = mods(true, false, true, false);
        let plain = ModifierState::default();
        let ctx = ShortcutContext::default();
        assert_eq!(resolve_shortcut("p", ctrl_shift, ctx), Some(Shortcut::ProfilePicker));
        assert_eq!(resolve_shortcut("t", ctrl_shift, ctx), Some(Shortcut::NewLocalTerminal));
        assert_eq!(resolve_shortcut("w", ctrl, ctx), Some(Shortcut::CloseSurface));
        assert_eq!(resolve_shortcut("l", ctrl, ctx), Some(Shortcut::FocusCommand));
        assert_eq!(resolve_shortcut("1", ctrl, ctx), Some(Shortcut::SwitchSurface(0)));
        assert_eq!(resolve_shortcut("9", ctrl, ctx), Some(Shortcut::SwitchSurface(8)));
        assert_eq!(resolve_shortcut("0", ctrl, ctx), None);
        let alt = mods(false, true, false, false);
        assert_eq!(resolve_shortcut("1", alt, ctx), Some(Shortcut::SwitchSurface(0)));
        assert_eq!(resolve_shortcut("9", alt, ctx), Some(Shortcut::SwitchSurface(8)));
        assert_eq!(resolve_shortcut("0", alt, ctx), None);
        assert_eq!(resolve_shortcut("f11", plain, ctx), Some(Shortcut::ToggleFullscreen));
        assert_eq!(resolve_shortcut("f", ctrl, ctx), Some(Shortcut::ToggleTerminalSearch));
        assert_eq!(resolve_shortcut("c", ctrl_shift, ctx), Some(Shortcut::CopySelection));
        assert_eq!(resolve_shortcut("v", ctrl_shift, ctx), Some(Shortcut::PasteSelection));
        assert_eq!(resolve_shortcut("insert", ctrl, ctx), Some(Shortcut::CopySelection));
        assert_eq!(
            resolve_shortcut("insert", mods(false, false, true, false), ctx),
            Some(Shortcut::PasteSelection)
        );
        assert_eq!(resolve_shortcut("insert", plain, ctx), None);
        // Default Ctrl+C only resolves while the terminal has focus; text
        // inputs keep their native copy behavior.
        let terminal = ShortcutContext { terminal_focused: true, ..Default::default() };
        assert_eq!(resolve_shortcut("c", ctrl, ctx), None);
        assert_eq!(resolve_shortcut("c", ctrl, terminal), Some(Shortcut::IntelligentCtrlC));
        // Editor/sidebar shortcuts were removed with the built-in editor UI.
        assert_eq!(resolve_shortcut("s", ctrl, ctx), None);
        assert_eq!(resolve_shortcut("enter", ctrl, ctx), None);
        assert_eq!(resolve_shortcut("f", ctrl_shift, ctx), None);
        assert_eq!(resolve_shortcut("e", ctrl, ctx), None);
        assert_eq!(resolve_shortcut("b", ctrl, ctx), None);
        assert_eq!(resolve_shortcut("n", ctrl, ctx), None);
        // Command history arrows only when the command input is focused.
        assert_eq!(resolve_shortcut("up", plain, ctx), None);
        let command = ShortcutContext { command_focused: true, ..Default::default() };
        assert_eq!(resolve_shortcut("up", plain, command), Some(Shortcut::CommandHistoryPrevious));
        assert_eq!(resolve_shortcut("down", plain, command), Some(Shortcut::CommandHistoryNext));
        assert_eq!(resolve_shortcut("enter", ctrl_shift, command), Some(Shortcut::SendAllSplits));
        assert_eq!(resolve_shortcut("s", ctrl_shift, command), Some(Shortcut::SaveQuickCommand));
        assert_eq!(resolve_shortcut("s", ctrl_shift, ctx), None);
        // Picker owns keys while open.
        let picker = ShortcutContext { picker_open: true, ..Default::default() };
        assert_eq!(resolve_shortcut("escape", plain, picker), Some(Shortcut::Cancel));
        assert_eq!(resolve_shortcut("up", plain, picker), Some(Shortcut::PickPrevious));
        assert_eq!(resolve_shortcut("down", plain, picker), Some(Shortcut::PickNext));
        assert_eq!(resolve_shortcut("enter", plain, picker), Some(Shortcut::Confirm));
        assert_eq!(resolve_shortcut("s", ctrl, picker), None);
        // Alt combos are left to the widgets.
        assert_eq!(resolve_shortcut("p", mods(true, true, true, false), ctx), None);
    }

    #[test]
    fn profile_keymap_bindings_override_defaults_and_ignore_invalid() {
        let all = [
            Shortcut::ProfilePicker,
            Shortcut::NewLocalTerminal,
            Shortcut::CloseSurface,
            Shortcut::SwitchSurface(0),
            Shortcut::SwitchSurface(8),
            Shortcut::FocusCommand,
            Shortcut::SendAllSplits,
            Shortcut::ToggleFullscreen,
            Shortcut::ToggleFocusMode,
            Shortcut::ToggleTerminalSearch,
            Shortcut::CopySelection,
            Shortcut::PasteSelection,
            Shortcut::IntelligentCtrlC,
            Shortcut::Retry,
            Shortcut::Cancel,
            Shortcut::PickNext,
            Shortcut::PickPrevious,
            Shortcut::Confirm,
            Shortcut::CommandHistoryPrevious,
            Shortcut::CommandHistoryNext,
            Shortcut::SaveQuickCommand,
        ];
        for shortcut in all {
            let action = shortcut.action_name();
            assert_eq!(Shortcut::from_action(action), Some(shortcut), "roundtrip {action}");
        }
        assert_eq!(Shortcut::from_action("made.up"), None);
        // Removed actions are rejected by both the GUI and Profile schema.
        for removed in [
            "profile.new",
            "profile.edit",
            "profile.save",
            "profile.save_connect",
            "profile.validate",
            "editor.format",
            "view.toggle_sidebar",
        ] {
            assert_eq!(Shortcut::from_action(removed), None, "removed action {removed}");
            assert!(
                !rabby_profile::KEYMAP_ACTIONS.contains(&removed),
                "removed action {removed} still in schema"
            );
        }

        let bindings = vec![
            ("profile.open".to_string(), "Ctrl+Shift+O".to_string()),
            ("terminal.copy".to_string(), "Alt+C".to_string()),
            ("made.up".to_string(), "Ctrl+U".to_string()),
            ("profile.edit".to_string(), "Ctrl+".to_string()),
            ("profile.new".to_string(), "Ctrl+Shift+K".to_string()),
            // Later entry with the same combo replaces the earlier one.
            ("profile.new".to_string(), "Ctrl+Shift+O".to_string()),
        ];
        let parsed = KeymapBindings::from_profile(&bindings, &[]);
        assert_eq!(parsed.len(), 2, "removed actions and invalid keys dropped");
        let ctx = ShortcutContext::default();
        assert_eq!(
            resolve_shortcut_with_bindings("o", mods(true, false, true, false), ctx, &parsed),
            Some(Shortcut::ProfilePicker),
            "old combo stays bound to its valid action"
        );
        assert_eq!(
            resolve_shortcut_with_bindings("o", mods(false, false, true, true), ctx, &parsed),
            Some(Shortcut::ProfilePicker),
            "Cmd/Super modifier also satisfies Ctrl bindings"
        );
        assert_eq!(
            resolve_shortcut_with_bindings("c", mods(false, true, false, false), ctx, &parsed),
            Some(Shortcut::CopySelection)
        );
        assert_eq!(
            resolve_shortcut_with_bindings("k", mods(true, false, true, false), ctx, &parsed),
            None
        );
        // Unbound defaults still work.
        assert_eq!(
            resolve_shortcut_with_bindings("t", mods(true, false, true, false), ctx, &parsed),
            Some(Shortcut::NewLocalTerminal)
        );
        // Modal picker keeps its keys even if a custom binding targets them.
        let picker_bindings = KeymapBindings::from_profile(
            &[("terminal.copy".to_string(), "Up".to_string())],
            &[],
        );
        let picker = ShortcutContext { picker_open: true, ..Default::default() };
        assert_eq!(
            resolve_shortcut_with_bindings("up", ModifierState::default(), picker, &picker_bindings),
            Some(Shortcut::PickPrevious)
        );

        // Combo parser edge cases.
        assert_eq!(
            parse_key_combo("Shift+Ctrl+P"),
            Some(KeyCombo { mods: mods(true, false, true, false), key: "p".into() })
        );
        assert_eq!(
            parse_key_combo("F11"),
            Some(KeyCombo { mods: ModifierState::default(), key: "f11".into() })
        );
        assert_eq!(parse_key_combo("Ctrl+Ctrl+P"), None);
        assert_eq!(parse_key_combo("Hyper+P"), None);
        assert_eq!(parse_key_combo("Ctrl"), None);
        assert_eq!(parse_key_combo("Ctrl+"), None);
    }

    #[test]
    fn disabled_default_bindings_suppress_only_their_combo() {
        let ctrl = mods(true, false, false, false);
        let alt = mods(false, true, false, false);
        let plain = ModifierState::default();
        let ctx = ShortcutContext::default();
        let disabled = vec![
            ("surface.switch_1".to_string(), "Alt+1".to_string()),
            ("surface.close".to_string(), "Ctrl+W".to_string()),
            ("ui.cancel".to_string(), "Esc".to_string()),
            // Unknown actions / invalid combos are ignored like bindings.
            ("made.up".to_string(), "Alt+2".to_string()),
            ("surface.switch_2".to_string(), "Ctrl+".to_string()),
        ];
        let parsed = KeymapBindings::from_profile(&[], &disabled);
        assert_eq!(parsed.disabled_len(), 3);
        // Disabled combos no longer trigger their default action...
        assert_eq!(resolve_shortcut_with_bindings("1", alt, ctx, &parsed), None);
        assert_eq!(resolve_shortcut_with_bindings("w", ctrl, ctx, &parsed), None);
        let search_ctx = ShortcutContext { terminal_search_open: true, ..Default::default() };
        assert_eq!(
            resolve_shortcut_with_bindings("escape", plain, search_ctx, &parsed),
            None
        );
        // ...while sibling defaults (Ctrl+1 / Alt+2 / Esc-free map) keep working.
        assert_eq!(
            resolve_shortcut_with_bindings("1", ctrl, ctx, &parsed),
            Some(Shortcut::SwitchSurface(0))
        );
        assert_eq!(
            resolve_shortcut_with_bindings("2", alt, ctx, &parsed),
            Some(Shortcut::SwitchSurface(1))
        );
        assert_eq!(
            resolve_shortcut_with_bindings("t", mods(true, false, true, false), ctx, &parsed),
            Some(Shortcut::NewLocalTerminal)
        );
        // Custom bindings take priority over a disabled default combo.
        let custom = KeymapBindings::from_profile(
            &[("terminal.copy".to_string(), "Ctrl+W".to_string())],
            &disabled,
        );
        assert_eq!(
            resolve_shortcut_with_bindings("w", ctrl, ctx, &custom),
            Some(Shortcut::CopySelection)
        );
        // Picker modal still owns its navigation keys while open.
        let picker = ShortcutContext { picker_open: true, ..Default::default() };
        assert_eq!(
            resolve_shortcut_with_bindings("escape", plain, picker, &parsed),
            Some(Shortcut::Cancel)
        );
        // Disabled combos compare normalized (`alt+1` matches `Alt+1`).
        let lower = KeymapBindings::from_profile(
            &[],
            &[("surface.switch_1".to_string(), "alt+1".to_string())],
        );
        assert_eq!(resolve_shortcut_with_bindings("1", alt, ctx, &lower), None);
    }
}
