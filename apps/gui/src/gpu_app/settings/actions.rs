//! Settings state, persistence & interactions — actions.

use super::*;

impl GuiApp {
    pub(in crate::gpu_app) fn begin_hotkey_capture(&mut self, action: &str, cx: &mut Context<Self>) {
        self.settings_ui.hotkey_capture = Some(action.to_string());
        self.settings_ui.hotkey_capture_error = None;
        cx.notify();
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn cancel_hotkey_capture(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.hotkey_capture = None;
        self.settings_ui.hotkey_capture_error = None;
        cx.notify();
    }

}
impl GuiApp {
    /// Handle keys while capturing a new hotkey combo. Returns `true` when the
    /// event was consumed.
    pub(in crate::gpu_app) fn handle_hotkey_capture(
        &mut self,
        event: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(action) = self.settings_ui.hotkey_capture.clone() else {
            return false;
        };
        let ks = &event.keystroke;
        let mods = crate::keymap::ModifierState {
            ctrl: ks.modifiers.control,
            alt: ks.modifiers.alt,
            shift: ks.modifiers.shift,
            platform: ks.modifiers.platform,
        };
        let key = ks.key.to_ascii_lowercase();
        if key == "escape" && !mods.ctrl && !mods.alt && !mods.shift && !mods.platform {
            self.cancel_hotkey_capture(cx);
            return true;
        }
        let Some(combo) = format_hotkey_combo(&ks.key, ks.key_char.as_deref(), mods) else {
            // Bare modifiers / unsupported keys: keep waiting.
            return true;
        };
        if combo_conflicts(
            &self.settings.keymap_bindings,
            &self.settings.keymap_disabled_bindings,
            &combo,
        ) {
            let msg = t_args(
                "settings.hotkeys.duplicate",
                &[("keys", combo.clone())],
            );
            self.settings_ui.hotkey_capture = None;
            self.settings_ui.hotkey_capture_error = Some(msg);
            cx.notify();
            return true;
        }
        let mut next_bindings = self.settings.keymap_bindings.clone();
        let mut next_disabled = self.settings.keymap_disabled_bindings.clone();
        // Re-capturing a disabled default for the same action restores the
        // default (removes it from disabled_bindings) instead of adding a
        // duplicate custom binding or reporting a conflict.
        if capture_restores_disabled_default(&next_disabled, &action, &combo) {
            remove_disabled_binding(&mut next_disabled, &action, &combo);
        } else {
            // A combo disabled for another action may still be taken by a
            // custom binding (custom bindings resolve before defaults; the
            // other action's default stays disabled).
            next_bindings.push((action, combo));
        }
        self.settings_ui.hotkey_capture = None;
        self.settings_ui.hotkey_capture_error = None;
        self.settings_apply_patch(cx, true, move |yaml| {
            let yaml = patch_keymap_bindings(yaml, &next_bindings);
            patch_keymap_disabled_bindings(&yaml, &next_disabled)
        });
        true
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn remove_hotkey_binding(
        &mut self,
        action: &str,
        keys: &str,
        cx: &mut Context<Self>,
    ) {
        let mut next = self.settings.keymap_bindings.clone();
        if !remove_binding(&mut next, action, keys) {
            return;
        }
        self.settings_apply_patch(cx, true, move |yaml| patch_keymap_bindings(yaml, &next));
    }

}
impl GuiApp {
    /// Disable one built-in default chip: appends `(action, keys)` to
    /// `keymap.disabled_bindings` (comment-preserving) so the default no
    /// longer resolves or shows on the Hotkeys page. Re-capturing the same
    /// default key for this action restores it.
    pub(in crate::gpu_app) fn disable_default_hotkey(
        &mut self,
        action: &str,
        keys: &str,
        cx: &mut Context<Self>,
    ) {
        let mut next = self.settings.keymap_disabled_bindings.clone();
        if binding_disabled(&next, action, keys) {
            return;
        }
        next.push((action.to_string(), keys.to_string()));
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_keymap_disabled_bindings(yaml, &next)
        });
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn configured_bindings_for(&self, action: &str) -> Vec<String> {
        bindings_for_action(&self.settings.keymap_bindings, action)
            .into_iter()
            .map(str::to_string)
            .collect()
    }

}
impl GuiApp {
    /// True when the built-in default `keys` for `action` was disabled.
    pub(in crate::gpu_app) fn default_binding_disabled_for(&self, action: &str, keys: &str) -> bool {
        binding_disabled(&self.settings.keymap_disabled_bindings, action, keys)
    }

    // ------------------------------------------------------------------
    // Theme helpers
    // ------------------------------------------------------------------

}
impl GuiApp {
    /// All known themes: `(id, display name, mode)`, sorted by id (built-ins
    /// included via `ThemeRegistry`).
    pub(in crate::gpu_app) fn theme_list(&self) -> Vec<(String, String, dotterm_theme::ThemeMode)> {
        self.theme_registry
            .ids()
            .into_iter()
            .filter_map(|id| {
                self.theme_registry.get(id).map(|def| {
                    (id.to_string(), def.name.clone(), def.mode)
                })
            })
            .collect()
    }

    // ------------------------------------------------------------------
    // External links / folders
    // ------------------------------------------------------------------

}
impl GuiApp {
    pub(in crate::gpu_app) fn open_external_url(&mut self, url: &str, cx: &mut Context<Self>) {
        if let Err(err) = launch_url(url) {
            self.notice_error(
                t_args("notices.open_url_failed", &[("message", err)]),
                cx,
            );
        }
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn open_plugins_folder(&mut self, cx: &mut Context<Self>) {
        let dir = dotterm_paths::plugins_dir();
        if let Err(err) = std::fs::create_dir_all(&dir) {
            self.notice_error(
                t_args("notices.open_folder_failed", &[("message", err.to_string())]),
                cx,
            );
            return;
        }
        if let Err(err) = crate::external_open::open_folder(&dir) {
            self.notice_error(
                t_args("notices.open_folder_failed", &[("message", err)]),
                cx,
            );
        }
    }

}
impl GuiApp {
    /// Quietly copy the active terminal selection (copy-on-select / clipboard
    /// right-click) without user-facing notices.
    pub(in crate::gpu_app) fn copy_selection_silent(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session_id) = self.active_session_id() else {
            return false;
        };
        let Some(session) = self.sessions.get(&session_id) else {
            return false;
        };
        let Some(selection) = session.selection.filter(|s| !s.is_empty()) else {
            return false;
        };
        let frame = session.grid.frame();
        let text = dotterm_terminal_render::selected_text(&frame, &selection);
        if text.is_empty() {
            return false;
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        true
    }
}
pub(super) fn launch_url(url: &str) -> Result<(), String> {
    let mut cmd = if cfg!(target_os = "windows") {
        let mut cmd = std::process::Command::new("cmd");
        cmd.args(["/C", "start", "", url]);
        cmd
    } else if cfg!(target_os = "macos") {
        let mut cmd = std::process::Command::new("open");
        cmd.arg(url);
        cmd
    } else {
        let mut cmd = std::process::Command::new("xdg-open");
        cmd.arg(url);
        cmd
    };
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| err.to_string())
}

