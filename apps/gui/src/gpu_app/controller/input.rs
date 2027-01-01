//! GUI input handling: focus helpers, input events, global keys and IME bridge.

use super::super::*;

use gpui::{
    px, App, Bounds, Context, Entity, EntityInputHandler,
    Focusable as _, KeyDownEvent,
    Pixels, UTF16Selection, Window,
};
use gpui_kit::base::input::{
    InputEvent as BaseInputEvent, InputState, TextareaState,
};
use rabby_protocol::Target;
use rabby_terminal_input::{Key, KeyEvent, Modifiers};

use crate::ime_composition::ImeCommit;
use crate::ipc_client::{ConnectionStatus, IpcClient};
use crate::keymap::{
    resolve_shortcut_with_bindings, ModifierState, Shortcut,
    ShortcutContext,
};


impl GuiApp {
    pub fn encode_key(&self, event: KeyEvent) -> Vec<u8> {
        let mut config = self.input_config;
        if let Some(session) = self
            .active_session_id()
            .and_then(|id| self.sessions.get(&id))
        {
            let modes = session.grid.modes();
            config.application_cursor_keys = modes.application_cursor_keys;
            config.bracketed_paste = modes.bracketed_paste;
        }
        rabby_terminal_input::encode_key_with(event, &config)
    }

    /// Smoke-test helper: encode Ctrl+C without a GUI event loop.
    pub fn ctrl_c_bytes(&self) -> Vec<u8> {
        self.encode_key(KeyEvent::new(Key::Char('c'), Modifiers::CTRL))
    }

    pub fn ipc(&self) -> &IpcClient {
        &self.ipc
    }

    // ------------------------------------------------------------------
    // Focus helpers
    // ------------------------------------------------------------------

    pub(crate) fn command_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.command_input
            .as_ref()
            .map(|input| input.read(cx).focus_handle(cx).is_focused(window))
            .unwrap_or(false)
    }

    pub(crate) fn term_search_focused(&self, window: &Window, cx: &App) -> bool {
        self.term_search_entity
            .as_ref()
            .map(|input| input.read(cx).focus_handle(cx).is_focused(window))
            .unwrap_or(false)
    }

    pub(crate) fn terminal_focused(&self, window: &Window, _cx: &App) -> bool {
        self.terminal_focus
            .as_ref()
            .map(|handle| handle.is_focused(window))
            .unwrap_or(false)
    }

    pub(crate) fn focus_command_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.command_input {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    pub(crate) fn focus_quick_name(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.quick_name_input {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    pub(crate) fn focus_tab_rename_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.tab_rename_input {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    pub(crate) fn focus_picker_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.picker_input {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    pub(crate) fn focus_term_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.term_search_entity {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    pub(crate) fn focus_terminal(&self, window: &mut Window, cx: &mut Context<Self>) {
        // The terminal surface (or the unified connection stream screen for
        // pending/failed/reconnecting sessions) mounts `terminal_focus` for
        // every active session; only the empty state/settings fall back to root.
        let terminal_mounted = !self.settings_ui.is_open()
            && self
                .active_session_id()
                .and_then(|id| self.sessions.get(&id))
                .is_some();
        let handle = if terminal_mounted {
            self.terminal_focus.as_ref()
        } else {
            self.root_focus.as_ref()
        };
        if let Some(handle) = handle {
            window.focus(handle, cx);
        }
    }

    pub(crate) fn focus_root(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = &self.root_focus {
            window.focus(handle, cx);
        }
    }

    pub(crate) fn set_focus(&mut self, target: FocusTarget, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            FocusTarget::None => {}
            FocusTarget::Command => self.focus_command_input(window, cx),
            FocusTarget::TermSearch => self.focus_term_search(window, cx),
            FocusTarget::Terminal => self.focus_terminal(window, cx),
            FocusTarget::Root => self.focus_root(window, cx),
            FocusTarget::Password => {
                if let Some(input) = self.password_input.clone() {
                    input.update(cx, |state, cx| state.set_value("", window, cx));
                }
                if let Some(dialog) = &mut self.password_dialog {
                    dialog.password.clear();
                }
                self.focus_password_input(window, cx);
            }
        }
    }

    // ------------------------------------------------------------------
    // Input entity events
    // ------------------------------------------------------------------

    pub(crate) fn on_command_input_event(
        &mut self,
        input: &Entity<TextareaState>,
        event: &BaseInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            BaseInputEvent::Change => {
                let value = input.read(cx).value().to_string();
                self.quick_bar.draft = value.clone();
                if let Some(chip_id) = &self.applied_chip {
                    let template = self.quick_bar.chip(chip_id).map(|c| c.template.clone());
                    if template.as_deref() != Some(value.as_str()) {
                        self.applied_chip = None;
                    }
                }
                cx.notify();
            }
            BaseInputEvent::PressEnter { secondary, shift } => {
                if *shift && !*secondary {
                    // gpui-base inserted the newline for Shift+Enter.
                    return;
                }
                self.send_command(*secondary, window, cx);
            }
            _ => {}
        }
    }

    pub(crate) fn on_quick_name_event(
        &mut self,
        input: &Entity<InputState>,
        event: &BaseInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            BaseInputEvent::Change => {
                let value = input.read(cx).value().to_string();
                if let Some(dialog) = &mut self.quick_dialog {
                    dialog.name = value;
                    dialog.error = None;
                }
                cx.notify();
            }
            BaseInputEvent::PressEnter { shift, .. } => {
                if !*shift {
                    self.submit_quick_dialog(window, cx);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn on_tab_rename_event(
        &mut self,
        input: &Entity<InputState>,
        event: &BaseInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            BaseInputEvent::Change => {
                let value = input.read(cx).value().to_string();
                if let Some(dialog) = &mut self.tab_rename {
                    dialog.value = value;
                    dialog.error = None;
                }
                cx.notify();
            }
            BaseInputEvent::PressEnter { shift, .. } => {
                if !*shift {
                    self.submit_tab_rename_dialog(window, cx);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn on_quick_command_event(
        &mut self,
        input: &Entity<TextareaState>,
        event: &BaseInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            BaseInputEvent::Change => {
                let value = input.read(cx).value().to_string();
                if let Some(dialog) = &mut self.quick_dialog {
                    dialog.command = value;
                    dialog.error = None;
                }
                cx.notify();
            }
            BaseInputEvent::PressEnter { secondary, .. } => {
                if *secondary {
                    self.submit_quick_dialog(window, cx);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn on_picker_input_event(
        &mut self,
        input: &Entity<InputState>,
        event: &BaseInputEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Enter is handled once by the global key handler (`Shortcut::Confirm`);
        // handling it here too opened the selected Profile twice.
        if let BaseInputEvent::Change = event {
            let query = input.read(cx).value().to_string();
            self.picker.set_query(query);
            self.refresh_quick_picker_items();
            cx.notify();
        }
    }

    pub(crate) fn on_password_input_event(
        &mut self,
        input: &Entity<InputState>,
        event: &BaseInputEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Enter/Esc are handled once by the global key handler; typing, paste
        // and IME composition stay in the masked InputState.
        if let BaseInputEvent::Change = event {
            let value = input.read(cx).value().to_string();
            if let Some(dialog) = &mut self.password_dialog {
                dialog.password = value;
                dialog.error = None;
            }
            cx.notify();
        }
    }

    pub(crate) fn on_term_search_event(
        &mut self,
        input: &Entity<InputState>,
        event: &BaseInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            BaseInputEvent::Change => {
                let query = input.read(cx).value().to_string();
                self.refresh_term_search(&query);
                cx.notify();
            }
            BaseInputEvent::PressEnter { shift, .. } => {
                if *shift {
                    self.term_search_prev(cx);
                } else {
                    self.term_search_next(cx);
                }
                let _ = window;
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------
    // Global keyboard
    // ------------------------------------------------------------------

    pub(crate) fn on_global_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let mods = ModifierState {
            ctrl: ks.modifiers.control,
            alt: ks.modifiers.alt,
            shift: ks.modifiers.shift,
            platform: ks.modifiers.platform,
        };
        let key = ks.key.to_ascii_lowercase();
        let ctx = ShortcutContext {
            picker_open: self.profile_picker_open,
            terminal_search_open: self.term_search.open && !self.command_input_focused(window, cx),
            command_focused: self.command_input_focused(window, cx),
            terminal_focused: self.terminal_focused(window, cx),
        };

        // SSH password prompt owns Escape / Enter; typing, paste and IME stay
        // with the masked InputState (do not resolve global shortcuts here).
        if self.password_dialog.is_some() {
            if key == "escape" {
                self.cancel_password_dialog(window, cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if key == "enter" && !mods.ctrl && !mods.alt && !mods.shift {
                self.submit_password_dialog(window, cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            return;
        }
        // SFTP overflow/context menus own Escape before the inline input/dialog
        // branch (they are closed whenever a dialog opens).
        if key == "escape"
            && (self.sftp.more_menu_open || self.sftp.context_menu.is_some())
        {
            self.sftp_close_menus(cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // SFTP inline path / mkdir / rename / confirmation owns Escape.
        if self.sftp.input_mode != crate::gpu_app::sftp::SftpInputMode::None
            || self.sftp.dialog.is_some()
        {
            if key == "escape" {
                self.sftp_cancel_dialog(cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        // Serial baud selector owns the keyboard while open so keys never leak
        // into the terminal underneath.
        if self.baud_dialog.is_some() {
            match key.as_str() {
                "escape" => self.cancel_baud_dialog(window, cx),
                "up" => {
                    if let Some(dialog) = self.baud_dialog.as_mut() {
                        dialog.move_selection(-1);
                    }
                    cx.notify();
                }
                "down" => {
                    if let Some(dialog) = self.baud_dialog.as_mut() {
                        dialog.move_selection(1);
                    }
                    cx.notify();
                }
                "pageup" => {
                    if let Some(dialog) = self.baud_dialog.as_mut() {
                        dialog.move_selection(-10);
                    }
                    cx.notify();
                }
                "pagedown" => {
                    if let Some(dialog) = self.baud_dialog.as_mut() {
                        dialog.move_selection(10);
                    }
                    cx.notify();
                }
                "enter" if !mods.ctrl && !mods.alt && !mods.shift => {
                    self.confirm_baud_dialog(cx);
                }
                _ => {}
            }
            cx.stop_propagation();
            return;
        }

        // Quick-command add/edit dialog owns the keyboard while open.
        if self.quick_dialog.is_some() {
            if key == "escape" {
                self.close_quick_dialog(window, cx);
                cx.stop_propagation();
                return;
            }
            if key == "enter" && (mods.ctrl || mods.platform) && !mods.shift && !mods.alt {
                self.submit_quick_dialog(window, cx);
                cx.stop_propagation();
                return;
            }
            return;
        }

        // Tabby-style preview connections UI overlays (modals / picker / menus)
        // own the keyboard while open.
        if let Some(result) = self.connections_ui_overlay_key(
            &key,
            mods.ctrl || mods.platform,
            mods.shift,
            mods.alt,
            cx,
        ) {
            if result {
                cx.stop_propagation();
            }
            return;
        }

        // The top-bar help popover closes on Esc before any settings / menu
        // Esc handling below (including closing the settings surface itself).
        if key == "escape" && self.overflow_open {
            self.overflow_open = false;
            cx.stop_propagation();
            cx.notify();
            return;
        }

        // Settings UI owns the keyboard while open unless the profile picker is
        // layered above it; while the picker is open, picker shortcuts (Esc,
        // Enter, Up/Down, Ctrl+Shift+P) must win over settings hotkeys.
        if self.settings_ui.is_open() && !self.profile_picker_open {
            if self.settings_ui.reset_defaults_dialog {
                if key == "escape" {
                    self.cancel_reset_defaults(cx);
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if self.settings_ui.theme_import.is_some() {
                if key == "escape" {
                    self.cancel_theme_import(cx);
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if self.settings_ui.hotkey_capture.is_some() {
                self.handle_hotkey_capture(event, cx);
                cx.stop_propagation();
                return;
            }
            // Anchored select dropdown owns Up/Down/Enter/Esc while open.
            if self.settings_ui.dropdown.is_some() {
                match key.as_str() {
                    "escape" => {
                        self.settings_ui.dropdown = None;
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    "up" if !mods.ctrl && !mods.alt && !mods.shift => {
                        self.move_settings_dropdown_highlight(-1, cx);
                        cx.stop_propagation();
                        return;
                    }
                    "down" if !mods.ctrl && !mods.alt && !mods.shift => {
                        self.move_settings_dropdown_highlight(1, cx);
                        cx.stop_propagation();
                        return;
                    }
                    "enter" if !mods.ctrl && !mods.alt && !mods.shift => {
                        self.confirm_settings_dropdown_highlight(window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    _ => {}
                }
            }
            if key == "escape" {
                self.deactivate_settings(window, cx);
                cx.stop_propagation();
                return;
            }
            // Ctrl+W in the settings main view only returns to the preserved
            // terminal surface; it never closes the active terminal tab.
            if (mods.ctrl || mods.platform) && !mods.shift && !mods.alt && key == "w" {
                self.deactivate_settings(window, cx);
                cx.stop_propagation();
                return;
            }
            // Tab switching shortcuts (Alt/Ctrl+1..9 and bound
            // `surface.switch_*`) still work while settings is open and leave
            // the settings main view (the tab strip stays visible); F11
            // fullscreen also remains available without leaving settings.
            if let Some(shortcut @ (Shortcut::SwitchSurface(_) | Shortcut::ToggleFullscreen)) =
                resolve_shortcut_with_bindings(&key, mods, ctx, &self.keymap_bindings)
            {
                let handled = self.handle_shortcut(shortcut, window, cx);
                if handled {
                    cx.stop_propagation();
                    cx.notify();
                }
                return;
            }
            return;
        }

        // Tabby selector keyboard: PageUp/PageDown jump 10 rows; Backspace on an
        // empty query converts a convertible selected profile into its free
        // quick-connect input (e.g. `user@host`, `COM3`).
        if self.profile_picker_open
            && (key == "pageup" || key == "pagedown")
            && !mods.ctrl
            && !mods.alt
            && !mods.shift
        {
            let delta = if key == "pageup" { -10 } else { 10 };
            self.picker.move_selection(delta);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.profile_picker_open
            && key == "backspace"
            && self.picker.query.is_empty()
            && !mods.ctrl
            && !mods.alt
        {
            if let Some(free_input) = self
                .picker
                .selected_item()
                .and_then(|item| item.free_input.clone())
            {
                self.picker.set_query(free_input.clone());
                self.refresh_quick_picker_items();
                if let Some(input) = self.picker_input.clone() {
                    input.update(cx, |state, cx| state.set_value(free_input, window, cx));
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        if key == "escape" && self.bottom_menu_open && !self.profile_picker_open {
            self.bottom_menu_open = false;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if key == "escape" && self.term_menu.is_some() && !self.profile_picker_open {
            self.term_menu = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // Esc while the one-shot command input is focused collapses the input
        // area (restoring the previous focus); Ctrl+L re-expands it and focuses
        // the input.
        if key == "escape"
            && !self.profile_picker_open
            && self.command_input_focused(window, cx)
            && self.bottom_bar_visible()
        {
            self.hide_bottom_bar_from_input(window, cx);
            cx.stop_propagation();
            return;
        }
        // Shift+PageUp/PageDown scroll the local scrollback while the terminal is focused.
        if !self.profile_picker_open
            && ctx.terminal_focused
            && mods.shift
            && !mods.ctrl
            && !mods.alt
            && (key == "pageup" || key == "pagedown")
        {
            let delta = if key == "pageup" { 10 } else { -10 };
            self.scroll_active_terminal(delta, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // Enter in the terminal search box jumps to the next/previous hit.
        if !self.profile_picker_open
            && self.term_search.open
            && self.term_search_focused(window, cx)
            && !mods.ctrl
            && !mods.alt
        {
            if key == "enter" && !mods.shift {
                self.term_search_next(cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if key == "enter" && mods.shift {
                self.term_search_prev(cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }

        let Some(shortcut) = resolve_shortcut_with_bindings(&key, mods, ctx, &self.keymap_bindings) else {
            return;
        };
        let handled = self.handle_shortcut(shortcut, window, cx);
        if handled {
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Toggle OS window fullscreen; fullscreen hides every chrome bar
    /// (top tab bar, status bar and bottom command dock) so the terminal
    /// occupies the full window. F11 exits again.
    pub(crate) fn toggle_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.fullscreen = !self.fullscreen;
        if self.fullscreen {
            self.overflow_open = false;
            self.bottom_menu_open = false;
            self.term_menu = None;
            self.plugin_menu_open = false;
        }
        window.toggle_fullscreen();
        if self.fullscreen {
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn handle_shortcut(
        &mut self,
        shortcut: Shortcut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match shortcut {
            Shortcut::ProfilePicker => {
                if self.profile_picker_open {
                    self.close_profile_picker(window, cx);
                } else {
                    self.open_profile_picker(window, cx);
                }
            }
            Shortcut::NewLocalTerminal => {
                self.open_default_terminal(window, cx);
            }
            Shortcut::CloseSurface => {
                if self.profile_picker_open {
                    self.close_profile_picker(window, cx);
                } else {
                    self.close_active_surface(window, cx);
                }
            }
            Shortcut::SwitchSurface(index) => self.switch_surface(index, window, cx),
            Shortcut::FocusCommand => {
                if self.fullscreen {
                    self.toggle_fullscreen(window, cx);
                }
                if !self.quick_commands_enabled() {
                    // Bottom command dock is hidden while the feature master
                    // switch is off; consume the shortcut as a safe no-op.
                    return true;
                }
                if self.focus_mode {
                    self.focus_mode = false;
                }
                let Some(active_id) = self.active_session_id() else {
                    return false;
                };
                let already_visible = self
                    .sessions
                    .get(&active_id)
                    .map(|session| session.bottom_bar_visible)
                    .unwrap_or(false);
                if !already_visible {
                    self.set_session_bottom_bar_visible(&active_id, true, cx);
                }
                let profile_id = self.quick_profile_id().unwrap_or_default();
                if !self.quick_commands_store.send_input_visible_for(&profile_id) {
                    self.quick_commands_store
                        .set_send_input_visible(&profile_id, true);
                    self.persist_quick_commands_ui_change(cx);
                }
                self.bottom_menu_open = false;
                self.sync_command_rows(cx);
                self.focus_command_input(window, cx);
            }
            Shortcut::SendAllSplits => {
                if self.command_input_focused(window, cx) {
                    self.send_command(true, window, cx);
                } else {
                    return false;
                }
            }
            Shortcut::ToggleFullscreen => {
                self.toggle_fullscreen(window, cx);
            }
            Shortcut::ToggleFocusMode => {
                self.focus_mode = !self.focus_mode;
            }
            Shortcut::ToggleTerminalSearch => self.open_terminal_search(window, cx),
            Shortcut::CopySelection => {
                // Always consume the shortcut (even with no selection / empty
                // clipboard) so the modified key never leaks into the terminal.
                let _ = self.copy_terminal_selection(cx);
            }
            Shortcut::PasteSelection => self.paste_clipboard(cx),
            Shortcut::IntelligentCtrlC => {
                // Configurable action (`terminal.ctrl_c`); only acts while the
                // terminal itself is focused so inputs keep native Ctrl+C.
                if !self.terminal_focused(window, cx) {
                    return false;
                }
                match self.copy_active_selection(true, cx) {
                    Some(true) => {
                        self.notice_copied(t("notices.copy_done"), cx);
                        cx.notify();
                    }
                    Some(false) | None => {
                        // No usable selection: preserve the interrupt path.
                        let bytes = self.ctrl_c_bytes();
                        self.send_terminal_text_bytes(&bytes, cx);
                    }
                }
            }
            Shortcut::Retry => {}
            Shortcut::Cancel => {
                if self.profile_picker_open {
                    self.close_profile_picker(window, cx);
                } else if self.term_search.open {
                    self.close_terminal_search(window, cx);
                } else {
                    return false;
                }
            }
            Shortcut::PickNext => self.picker.move_selection(1),
            Shortcut::PickPrevious => self.picker.move_selection(-1),
            Shortcut::Confirm => {
                self.confirm_picker_selection(window, cx);
            }
            Shortcut::SaveQuickCommand => {
                if self.command_input_focused(window, cx) {
                    self.save_draft_as_quick_command(window, cx);
                } else {
                    return false;
                }
            }
            Shortcut::CommandHistoryPrevious => {
                self.command_history_prev(window, cx);
            }
            Shortcut::CommandHistoryNext => {
                self.command_history_next(window, cx);
            }
        }
        true
    }
}

impl GuiApp {
    pub(crate) fn send_terminal_text_bytes(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if bytes.is_empty() {
            return;
        }
        if self.terminal_text_input_while_reconnecting(cx) {
            return;
        }
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            return;
        }
        let mut needs_notify = false;
        if self.terminal_ui.scroll_on_input {
            if let Some(session) = self.sessions.get_mut(&session_id) {
                if session.grid.scroll_offset() > 0 {
                    session.grid.scroll_to_bottom();
                    needs_notify = true;
                }
            }
        }
        let probe_text = String::from_utf8_lossy(bytes).into_owned();
        self.probe.input(&probe_text, &session_id);
        let rid = self.ipc.session_input(&session_id, Target::Active, bytes);
        self.probe.input_sent(&probe_text, &session_id, rid);
        self.track(rid, Pending::SessionInput { session_id });
        // Typing does not change the local grid; the echo delta triggers the
        // repaint. Avoid an extra pre-echo frame (and extra shaping cost).
        if needs_notify {
            cx.notify();
        }
    }
}

impl EntityInputHandler for GuiApp {
    fn text_for_range(
        &mut self,
        range: std::ops::Range<usize>,
        adjusted_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let preedit = self.terminal_ime.text_for_range(range);
        *adjusted_range = Some(0..self.terminal_ime.preedit_utf16_len());
        Some(preedit)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let len = self.terminal_ime.preedit_utf16_len();
        Some(UTF16Selection { range: len..len, reversed: false })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        self.terminal_ime.marked_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.terminal_ime.is_composing() {
            self.terminal_ime.unmark();
            cx.notify();
        }
    }

    fn paste(
        &mut self,
        item: gpui::ClipboardItem,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Route GPUI's native paste through the same clipboard pipeline as
        // shortcuts / mouse / menu so normalization, trimming, multiline
        // confirmation and bracketed paste are identical.
        if let Some(text) = item.text() {
            self.request_clipboard_paste_text(text, cx);
        }
    }

    fn replace_text_in_range(
        &mut self,
        _range: Option<std::ops::Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.terminal_text_input_while_reconnecting(cx) {
            return;
        }
        match self.terminal_ime.commit(text) {
            ImeCommit::Bytes(bytes) => self.send_terminal_text_bytes(&bytes, cx),
            ImeCommit::Empty => {
                if self.terminal_ime.is_composing() {
                    self.terminal_ime.unmark();
                    cx.notify();
                }
            }
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<std::ops::Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<std::ops::Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.terminal_ime.accept_composition(new_text);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: std::ops::Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let cell_width = px(self.term_geometry.cell_width.max(8.0));
        let line_height = px(self.term_geometry.line_height.max(8.0));
        if let Some(session) = self.active_session_id().and_then(|id| self.sessions.get(&id)) {
            let (cursor_row, cursor_column) = session.grid.cursor_position();
            let x = element_bounds.left() + cell_width * (cursor_column as f32);
            let y = element_bounds.top() + line_height * (cursor_row as f32);
            return Some(Bounds::new(gpui::point(x, y), gpui::size(cell_width, line_height)));
        }
        Some(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }

    fn text_length_utf16(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        Some(self.terminal_ime.preedit_utf16_len())
    }

    fn accepts_text_input(&self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
        matches!(self.connection, ConnectionStatus::Online { .. })
            && self.active_session_id().is_some()
    }
}
