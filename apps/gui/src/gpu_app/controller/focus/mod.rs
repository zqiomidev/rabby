//! App-level focus orchestration: layer stack, focus restoration, top-layer
//! Esc routing and Tab / Shift+Tab focus traversal.
//!
//! Widgets own their local focus rings/paint order; this controller owns the
//! application-level contract:
//! - Opening settings, a modal/dialog, a picker, a settings dropdown or the
//!   command dock records the previous focus origin so closing the layer
//!   restores it (only when the target is still mounted/visible).
//! - Esc closes the top-most visible layer using one deterministic priority
//!   order; with no layer it falls through to the terminal (or command bar).
//! - Tab / Shift+Tab move through GPUI's focus order while a settings surface
//!   or overlay owns the keyboard, except for multi-line textareas and the
//!   command bar, which keep their existing Tab behavior. The terminal only
//!   receives the raw Tab key when it is focused and no overlay is above it.

mod origin;

use super::super::config_panels::LogTab;
use super::super::connections::{UiModalTab, UiPageTab};
use super::super::settings::{
    AppearanceTab, ColorSchemeTab, McpTab, SettingsField, SettingsPage,
};
use super::super::GuiApp;
use gpui::{App, Context, FocusHandle, Focusable as _, KeyDownEvent, Window};
use std::hash::Hash;

/// Every app-level surface that can own focus or intercept Esc, ordered from
/// the bottom-most layer to the top-most layer in [`GuiApp::active_focus_layers`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::gpu_app) enum FocusLayer {
    CommandDock,
    TerminalSearch,
    BottomMenu,
    TermMenu,
    Settings,
    SettingsDropdown,
    SettingsHotkeyCapture,
    PanelDropdown,
    ProfilePicker,
    OverflowMenu,
    ConfigPanelDialog,
    QuickCommandDialog,
    TabRenameDialog,
    BaudDialog,
    PasswordDialog,
    ConnectionsGroupModal,
    ConnectionsModal,
    ConnectionsDeleteConfirm,
    ConnectionsPicker,
    ConnectionsNewMenu,
    ConnectionsDropdown,
    McpConnectionsDialog,
    PendingPanelDelete,
    ThemeImportDialog,
    ResetDefaultsDialog,
    /// Multiline clipboard paste confirmation dialog.
    PasteConfirm,
}

/// Where keyboard focus was before a layer opened. Known app controls are
/// validated against current state/visibility; unknown widget handles (e.g.
/// gpui-kit buttons after migration) are validated against a UI scope token.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::gpu_app) enum FocusOrigin {
    Terminal,
    Root,
    CommandInput,
    PickerInput,
    TermSearchInput,
    PasswordInput,
    QuickNameInput,
    QuickCommandInput,
    TabRenameInput,
    SettingsInput(SettingsField),
    SettingsConfigInput,
    PanelInput(String),
    ConnectionsInput(String),
    Other { handle: FocusHandle, scope: u64 },
}

#[derive(Clone)]
pub(in crate::gpu_app) struct FocusFrame {
    pub layer: FocusLayer,
    pub origin: FocusOrigin,
}

/// Result of reconciling the recorded focus stack against the desired layer
/// stack for the current frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::gpu_app) struct ReconcileOutcome {
    /// Focus to restore because one or more layers closed (origin of the
    /// lowest closed layer).
    pub restored: Option<FocusOrigin>,
    /// Top-most newly opened layer (used to land focus on its first control).
    pub entered: Option<FocusLayer>,
}

/// Lightweight focus stack owned by `GuiApp` (no window dependency, unit-testable).
#[derive(Default)]
pub(in crate::gpu_app) struct FocusOrchestrator {
    stack: Vec<FocusFrame>,
    /// Focus observed while the current top layer was active; used as the
    /// origin when a new layer opens on top of it.
    last_focus: Option<FocusOrigin>,
    /// Layer that opened during the current frame's pre-render reconcile and
    /// still needs its initial focus landing in post-render sync.
    entered_this_frame: Option<FocusLayer>,
}

impl FocusOrchestrator {
    #[allow(dead_code)]
    pub(in crate::gpu_app) fn stack(&self) -> &[FocusFrame] {
        &self.stack
    }

    #[allow(dead_code)]
    pub(in crate::gpu_app) fn last_focus(&self) -> Option<&FocusOrigin> {
        self.last_focus.as_ref()
    }

    pub(in crate::gpu_app) fn set_last_focus(&mut self, origin: FocusOrigin) {
        self.last_focus = Some(origin);
    }

    pub(in crate::gpu_app) fn take_entered(&mut self) -> Option<FocusLayer> {
        self.entered_this_frame.take()
    }

    /// Drop a layer frame without scheduling focus restoration. Used when a
    /// transient dropdown is closed by Tab traversal and focus is about to
    /// move to the next control instead of returning to the trigger.
    pub(in crate::gpu_app) fn forget_layer(&mut self, layer: FocusLayer) {
        self.stack.retain(|frame| frame.layer != layer);
        if self.entered_this_frame == Some(layer) {
            self.entered_this_frame = None;
        }
    }

    fn pop_top(&mut self, layer: FocusLayer) -> Option<FocusOrigin> {
        if self.stack.last().is_some_and(|frame| frame.layer == layer) {
            let frame = self.stack.pop()?;
            if self.entered_this_frame == Some(layer) {
                self.entered_this_frame = None;
            }
            Some(frame.origin)
        } else {
            None
        }
    }

    /// Reconcile the stack with `desired` (bottom -> top). Preserves existing
    /// frame origins for layers that stay open; new layers inherit the focus
    /// that was active below them (or the underlying origin when replacing
    /// another layer in the same transition). Returns the origin to restore
    /// when layers close and the newly entered top layer, if any.
    pub(in crate::gpu_app) fn reconcile(
        &mut self,
        desired: &[FocusLayer],
        fallback: Option<FocusOrigin>,
    ) -> ReconcileOutcome {
        let mut old_slots: Vec<Option<FocusFrame>> =
            std::mem::take(&mut self.stack).into_iter().map(Some).collect();

        let mut lowest_removed: Option<FocusOrigin> = None;
        for frame in old_slots.iter().flatten() {
            if !desired.contains(&frame.layer) {
                lowest_removed = Some(frame.origin.clone());
                break;
            }
        }

        let base_origin = lowest_removed
            .clone()
            .or_else(|| self.last_focus.clone())
            .or(fallback)
            .unwrap_or(FocusOrigin::Root);

        let mut new_stack = Vec::with_capacity(desired.len());
        let mut entered = None;
        for layer in desired {
            if let Some(idx) = old_slots
                .iter()
                .position(|slot| slot.as_ref().is_some_and(|frame| frame.layer == *layer))
            {
                let frame = old_slots[idx].take().expect("frame present");
                new_stack.push(frame);
            } else {
                new_stack.push(FocusFrame {
                    layer: *layer,
                    origin: base_origin.clone(),
                });
                entered = Some(*layer);
            }
        }
        self.stack = new_stack;
        self.entered_this_frame = entered;

        ReconcileOutcome {
            restored: lowest_removed,
            entered,
        }
    }
}

/// Top-most layer that should intercept Tab/Shift+Tab. The command dock is not
/// an overlay: with the terminal focused it must keep receiving raw Tab even
/// while the dock is visible (and the dock input preserves its own Tab path).
pub(in crate::gpu_app) fn tab_blocking_layer(layers: &[FocusLayer]) -> Option<FocusLayer> {
    layers
        .iter()
        .rev()
        .copied()
        .find(|layer| *layer != FocusLayer::CommandDock)
}

fn settings_surface_top(top: Option<FocusLayer>) -> bool {
    matches!(
        top,
        Some(FocusLayer::Settings)
            | Some(FocusLayer::SettingsDropdown)
            | Some(FocusLayer::SettingsHotkeyCapture)
            | Some(FocusLayer::PanelDropdown)
    )
}

impl GuiApp {
    pub(in crate::gpu_app) fn terminal_surface_mounted(&self) -> bool {
        self.active_session_id()
            .and_then(|id| self.sessions.get(&id))
            .is_some_and(|session| !session.pending_open)
    }

    /// Canonical active layer stack, bottom -> top. Also drives Esc priority:
    /// the last entry is the top-most visible layer.
    pub(in crate::gpu_app) fn active_focus_layers(&self) -> Vec<FocusLayer> {
        let mut layers = Vec::new();
        let settings_open = self.settings_ui.is_open();

        if !settings_open
            && self.bottom_bar_visible()
            && self.bottom_input_expanded()
            && self.command_input.is_some()
        {
            layers.push(FocusLayer::CommandDock);
        }
        if self.term_search.open {
            layers.push(FocusLayer::TerminalSearch);
        }
        if self.bottom_menu_open {
            layers.push(FocusLayer::BottomMenu);
        }
        if self.term_menu.is_some() {
            layers.push(FocusLayer::TermMenu);
        }
        if settings_open {
            layers.push(FocusLayer::Settings);
        }
        if settings_open && self.settings_ui.dropdown.is_some() {
            layers.push(FocusLayer::SettingsDropdown);
        }
        if settings_open && self.settings_ui.hotkey_capture.is_some() {
            layers.push(FocusLayer::SettingsHotkeyCapture);
        }
        if settings_open && self.settings_ui.config_panels.dropdown.is_some() {
            layers.push(FocusLayer::PanelDropdown);
        }
        if self.profile_picker_open {
            layers.push(FocusLayer::ProfilePicker);
        }
        if self.overflow_open {
            layers.push(FocusLayer::OverflowMenu);
        }
        let pending_delete = settings_open && self.settings_ui.config_panels.pending_delete.is_some();
        if settings_open && !pending_delete && self.has_config_panel_dialog() {
            layers.push(FocusLayer::ConfigPanelDialog);
        }
        if self.quick_dialog.is_some() {
            layers.push(FocusLayer::QuickCommandDialog);
        }
        if self.tab_rename.is_some() {
            layers.push(FocusLayer::TabRenameDialog);
        }
        if self.baud_dialog.is_some() {
            layers.push(FocusLayer::BaudDialog);
        }
        if self.password_dialog.is_some() {
            layers.push(FocusLayer::PasswordDialog);
        }
        if self.connections_ui.group_modal.is_some() {
            layers.push(FocusLayer::ConnectionsGroupModal);
        }
        if self.connections_ui.modal.is_some() {
            layers.push(FocusLayer::ConnectionsModal);
        }
        if self.connections_ui.delete_profile.is_some()
            || self.connections_ui.delete_group.is_some()
        {
            layers.push(FocusLayer::ConnectionsDeleteConfirm);
        }
        if self.connections_ui.picker_open {
            layers.push(FocusLayer::ConnectionsPicker);
        }
        if self.connections_ui.new_menu_open {
            layers.push(FocusLayer::ConnectionsNewMenu);
        }
        if self.connections_ui.dropdown.is_some() {
            layers.push(FocusLayer::ConnectionsDropdown);
        }
        if settings_open && self.settings_ui.mcp_connections_open {
            layers.push(FocusLayer::McpConnectionsDialog);
        }
        if pending_delete {
            layers.push(FocusLayer::PendingPanelDelete);
        }
        if settings_open && self.settings_ui.theme_import.is_some() {
            layers.push(FocusLayer::ThemeImportDialog);
        }
        if settings_open && self.settings_ui.reset_defaults_dialog {
            layers.push(FocusLayer::ResetDefaultsDialog);
        }
        if self.paste_confirm.is_some() {
            layers.push(FocusLayer::PasteConfirm);
        }
        layers
    }

    /// Run at the start of `Render::render`, before pending focus is applied:
    /// capture layer transitions using the previous frame's focus and restore
    /// the origin of any layer that closed since the last frame.
    pub(in crate::gpu_app) fn sync_focus_pre(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let desired = self.active_focus_layers();
        let fallback = self.current_focus_origin(window, cx);
        let outcome = self.focus_flow.reconcile(&desired, fallback);
        if let Some(origin) = outcome.restored {
            self.restore_focus_origin(origin, window, cx);
        }
    }

    /// Run at the end of `Render::render` (after overlays created their input
    /// entities): land focus on a newly opened layer, release hidden focus,
    /// and remember the current focus as the default origin for the next layer.
    pub(in crate::gpu_app) fn sync_focus_post(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Stale transient settings overlays must not survive a page/surface
        // switch or keep focus pointers to hidden controls.
        self.prune_hidden_settings_overlays(cx);

        let layers = self.active_focus_layers();
        let top = layers.last().copied();
        let entered = self.focus_flow.take_entered();
        let previous_focus = self.focus_flow.last_focus().cloned();
        let current = self.current_focus_origin(window, cx);

        // The connection modal's inline password editor removes its input
        // entity on close/save; release the now-unmounted handle to a modal
        // field instead of leaving focus on a detached input.
        let removed_password_focus = matches!(
            previous_focus,
            Some(FocusOrigin::ConnectionsInput(ref key)) if key == "modal.password"
        ) && !self
            .connections_ui
            .modal
            .as_ref()
            .is_some_and(|modal| modal.password_editor_open);
        if top == Some(FocusLayer::ConnectionsModal)
            && removed_password_focus
            && matches!(current, Some(FocusOrigin::Other { .. }))
        {
            self.ensure_connections_modal_focus(window, cx);
        }

        if let Some(layer) = entered {
            match layer {
                FocusLayer::Settings
                | FocusLayer::PendingPanelDelete
                | FocusLayer::McpConnectionsDialog
                | FocusLayer::ConnectionsDeleteConfirm
                | FocusLayer::ThemeImportDialog
                | FocusLayer::ResetDefaultsDialog
                | FocusLayer::PasteConfirm
                | FocusLayer::BaudDialog => {
                    self.focus_root(window, cx);
                }
                FocusLayer::ProfilePicker => {
                    self.ensure_picker_focus(window, cx);
                }
                FocusLayer::TerminalSearch => {
                    self.ensure_term_search_focus(window, cx);
                }
                FocusLayer::ConnectionsModal => {
                    self.ensure_connections_modal_focus(window, cx);
                }
                FocusLayer::ConnectionsGroupModal => {
                    self.ensure_connections_group_focus(window, cx);
                }
                FocusLayer::ConnectionsPicker => {
                    self.ensure_connections_picker_focus(window, cx);
                }
                FocusLayer::PasswordDialog => {
                    self.ensure_password_dialog_focus(window, cx);
                }
                FocusLayer::QuickCommandDialog => {
                    self.focus_quick_name(window, cx);
                }
                FocusLayer::TabRenameDialog => {
                    self.focus_tab_rename_input(window, cx);
                }
                FocusLayer::ConfigPanelDialog => {
                    self.ensure_config_dialog_focus(window, cx);
                }
                FocusLayer::SettingsDropdown
                | FocusLayer::SettingsHotkeyCapture
                | FocusLayer::PanelDropdown
                | FocusLayer::OverflowMenu
                | FocusLayer::ConnectionsNewMenu
                | FocusLayer::ConnectionsDropdown
                | FocusLayer::BottomMenu
                | FocusLayer::TermMenu
                | FocusLayer::CommandDock => {}
            }
        } else {
            match top {
                Some(FocusLayer::ConnectionsModal) => {
                    if !self.connections_modal_focus_valid(current.as_ref()) {
                        self.ensure_connections_modal_focus(window, cx);
                    }
                }
                Some(FocusLayer::ConnectionsGroupModal) => {
                    if !self.connections_group_focus_valid(current.as_ref()) {
                        self.ensure_connections_group_focus(window, cx);
                    }
                }
                Some(FocusLayer::ConnectionsPicker) => {
                    if !self.connections_picker_focus_valid(current.as_ref()) {
                        self.ensure_connections_picker_focus(window, cx);
                    }
                }
                Some(FocusLayer::PasswordDialog) => {
                    if !self.password_dialog_focus_valid(current.as_ref()) {
                        self.ensure_password_dialog_focus(window, cx);
                    }
                }
                Some(FocusLayer::QuickCommandDialog) => {
                    if !matches!(
                        current,
                        Some(FocusOrigin::QuickNameInput)
                            | Some(FocusOrigin::QuickCommandInput)
                    ) && !self.live_other(&current)
                    {
                        self.focus_quick_name(window, cx);
                    }
                }
                Some(FocusLayer::TabRenameDialog) => {
                    if !matches!(current, Some(FocusOrigin::TabRenameInput))
                        && !self.live_other(&current)
                    {
                        self.focus_tab_rename_input(window, cx);
                    }
                }
                Some(FocusLayer::ConfigPanelDialog) => {
                    if !self.config_dialog_focus_valid(current.as_ref()) {
                        self.ensure_config_dialog_focus(window, cx);
                    }
                }
                Some(
                    FocusLayer::PendingPanelDelete
                    | FocusLayer::McpConnectionsDialog
                    | FocusLayer::ConnectionsDeleteConfirm
                    | FocusLayer::ThemeImportDialog
                    | FocusLayer::ResetDefaultsDialog
                    | FocusLayer::BaudDialog,
                ) => {
                    if !self.modal_root_focus_valid(current.as_ref()) {
                        self.focus_root(window, cx);
                    }
                }
                Some(FocusLayer::ProfilePicker) => {
                    if !matches!(current, Some(FocusOrigin::PickerInput))
                        && !self.live_other(&current)
                    {
                        self.ensure_picker_focus(window, cx);
                    }
                }
                Some(FocusLayer::TerminalSearch) => {
                    if !matches!(current, Some(FocusOrigin::TermSearchInput))
                        && !self.live_other(&current)
                    {
                        self.ensure_term_search_focus(window, cx);
                    }
                }
                Some(layer)
                    if settings_surface_top(Some(layer))
                        && !self.origin_is_valid_for_top(current.as_ref(), top)
                        && !self.live_other(&current) =>
                {
                    self.focus_root(window, cx);
                }
                Some(FocusLayer::OverflowMenu)
                | Some(FocusLayer::BottomMenu)
                | Some(FocusLayer::TermMenu)
                | Some(FocusLayer::ConnectionsNewMenu)
                | Some(FocusLayer::ConnectionsDropdown) => {
                    if !self.origin_is_valid_for_top(current.as_ref(), top)
                        && !self.live_other(&current)
                    {
                        if self.settings_ui.is_open() {
                            self.focus_root(window, cx);
                        } else if self.terminal_surface_mounted() {
                            self.focus_terminal(window, cx);
                        } else {
                            self.focus_root(window, cx);
                        }
                    }
                }
                Some(FocusLayer::CommandDock) => {
                    if !self.origin_is_valid_for_top(current.as_ref(), top)
                        && !self.live_other(&current)
                    {
                        if self.terminal_surface_mounted() {
                            self.focus_terminal(window, cx);
                        } else {
                            self.focus_root(window, cx);
                        }
                    }
                }
                _ => {
                    if !self.origin_is_valid_for_top(current.as_ref(), top)
                        && !self.live_other(&current)
                    {
                        if self.terminal_surface_mounted() {
                            self.focus_terminal(window, cx);
                        } else {
                            self.focus_root(window, cx);
                        }
                    }
                }
            }
        }

        if let Some(origin) = self.current_focus_origin(window, cx) {
            self.focus_flow.set_last_focus(origin);
        }
    }

    /// Restore and pop a layer that closed synchronously in an allowed close
    /// path (picker / quick dialog / terminal search), so focus returns to its
    /// recorded origin immediately instead of waiting for the next frame.
    pub(in crate::gpu_app) fn restore_closed_layer(
        &mut self,
        layer: FocusLayer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(origin) = self.focus_flow.pop_top(layer) else {
            return false;
        };
        let layers = self.active_focus_layers();
        let top = layers.last().copied();
        if self.origin_is_valid_for_top(Some(&origin), top) {
            if self.apply_focus_origin(&origin, window, cx) {
                if let Some(now) = self.current_focus_origin(window, cx) {
                    self.focus_flow.set_last_focus(now);
                }
                return true;
            }
        }
        self.fallback_focus(window, cx);
        if let Some(now) = self.current_focus_origin(window, cx) {
            self.focus_flow.set_last_focus(now);
        }
        true
    }

    fn prune_hidden_settings_overlays(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        if !self.settings_ui.is_open() {
            if self.settings_ui.dropdown.is_some() {
                self.settings_ui.dropdown = None;
                changed = true;
            }
            if self.settings_ui.hotkey_capture.is_some() {
                self.settings_ui.hotkey_capture = None;
                changed = true;
            }
            if self.settings_ui.hotkey_capture_error.is_some() {
                self.settings_ui.hotkey_capture_error = None;
                changed = true;
            }
            if self.settings_ui.config_panels.dropdown.is_some() {
                self.settings_ui.config_panels.dropdown = None;
                changed = true;
            }
            if self.settings_ui.mcp_connections_open {
                self.settings_ui.mcp_connections_open = false;
                changed = true;
            }
            if self.settings_ui.theme_import.is_some() {
                self.settings_ui.theme_import = None;
                changed = true;
            }
            if self.settings_ui.reset_defaults_dialog {
                self.settings_ui.reset_defaults_dialog = false;
                changed = true;
            }
        } else if !matches!(
            self.settings_ui.page,
            SettingsPage::Logging
                | SettingsPage::Highlights
                | SettingsPage::QuickCommands
                | SettingsPage::Triggers
        ) && self.settings_ui.config_panels.dropdown.is_some()
        {
            self.settings_ui.config_panels.dropdown = None;
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

}

impl GuiApp {
    // ------------------------------------------------------------------
    // Transient overlay / hidden focus cleanup helpers
    // ------------------------------------------------------------------

    /// Clear settings dropdown / hotkey capture / panel dropdown state and
    /// move focus to the settings page root (used by tab switches).
    pub(in crate::gpu_app) fn release_settings_transient_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui.dropdown = None;
        self.settings_ui.hotkey_capture = None;
        self.settings_ui.hotkey_capture_error = None;
        self.settings_ui.config_panels.dropdown = None;
        self.focus_root(window, cx);
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Key capture: Tab traversal and top-layer Esc
    // ------------------------------------------------------------------

    /// Root capture handler registered before `on_root_key_down`. It owns
    /// Tab/Shift+Tab traversal and the top-layer Esc close order; every other
    /// key falls through to the existing global shortcut/terminal handlers.
    pub(in crate::gpu_app) fn on_focus_key_capture(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let key = ks.key.to_ascii_lowercase();
        let mods = crate::keymap::ModifierState {
            ctrl: ks.modifiers.control,
            alt: ks.modifiers.alt,
            shift: ks.modifiers.shift,
            platform: ks.modifiers.platform,
        };
        if key == "tab" && !mods.ctrl && !mods.alt && !mods.platform {
            if self.handle_focus_tab(mods.shift, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if key == "escape" && !mods.ctrl && !mods.alt && !mods.shift && !mods.platform {
            if self.handle_focus_escape(window, cx) {
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        // F2 renames the active terminal tab (Tabby-style; double-clicking a
        // tab opens the same shared dialog).
        if key == "f2"
            && !mods.ctrl
            && !mods.alt
            && !mods.shift
            && !mods.platform
            && !self.terminal_reconnect_prompt_active(window, cx)
        {
            if self.active_focus_layers().is_empty() {
                if let Some(session_id) = self.active_session_id() {
                    if self
                        .sessions
                        .get(&session_id)
                        .is_some_and(|session| !session.pending_open)
                    {
                        self.open_tab_rename_dialog(session_id, window, cx);
                        cx.stop_propagation();
                    }
                }
            }
        }
    }

    /// Returns true when the Tab key was consumed by focus traversal (or
    /// deliberately swallowed by a selector overlay); false lets the raw key
    /// continue to the terminal / multi-line textarea / command bar.
    fn handle_focus_tab(
        &mut self,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let layers = self.active_focus_layers();
        let blocking = tab_blocking_layer(&layers);

        // Hotkey capture owns every key (including Tab) while recording.
        if blocking == Some(FocusLayer::SettingsHotkeyCapture)
            && self.settings_ui.hotkey_capture.is_some()
        {
            return false;
        }

        // Command bar keeps its existing multi-line Tab behavior when it is
        // the only active surface.
        if blocking.is_none() && self.command_input_focused(window, cx) {
            return false;
        }

        // Multi-line editors keep their existing Tab (indent/outdent) path.
        if self.focused_textarea_preserves_tab(window, cx, blocking) {
            return false;
        }

        // Terminal receives the raw Tab only when it is focused and nothing
        // above it owns the keyboard.
        if blocking.is_none() && self.terminal_focused(window, cx) {
            return false;
        }

        match blocking {
            Some(FocusLayer::BaudDialog) => return true,
            Some(FocusLayer::SettingsDropdown) => {
                self.settings_ui.dropdown = None;
                self.focus_flow.forget_layer(FocusLayer::SettingsDropdown);
            }
            Some(FocusLayer::PanelDropdown) => {
                self.settings_ui.config_panels.dropdown = None;
                self.focus_flow.forget_layer(FocusLayer::PanelDropdown);
            }
            Some(FocusLayer::ConnectionsDropdown) => {
                self.connections_ui.dropdown = None;
                self.focus_flow.forget_layer(FocusLayer::ConnectionsDropdown);
            }
            _ => {}
        }

        if shift {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
        cx.notify();
        true
    }

    fn focused_textarea_preserves_tab(
        &self,
        window: &Window,
        cx: &App,
        blocking: Option<FocusLayer>,
    ) -> bool {
        if self
            .settings_ui
            .config_input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
        {
            return self.settings_ui.is_open()
                && self.settings_ui.page == SettingsPage::ConfigFile
                && blocking == Some(FocusLayer::Settings);
        }
        if self
            .quick_command_input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
        {
            return self.quick_dialog.is_some() && blocking == Some(FocusLayer::QuickCommandDialog);
        }
        false
    }

    /// Close the top-most visible layer on Esc, using `active_focus_layers`
    /// order. Returns false when no layer owns Esc (terminal/command-bar
    /// fallback paths stay with the existing global key handler).
    fn handle_focus_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let layers = self.active_focus_layers();
        let Some(top) = layers.last().copied() else {
            return false;
        };
        match top {
            FocusLayer::PasteConfirm => {
                self.cancel_paste_confirm(cx);
                true
            }
            FocusLayer::PendingPanelDelete => {
                self.settings_ui.config_panels.pending_delete = None;
                true
            }
            FocusLayer::ThemeImportDialog => {
                self.cancel_theme_import(cx);
                true
            }
            FocusLayer::ResetDefaultsDialog => {
                self.cancel_reset_defaults(cx);
                true
            }
            FocusLayer::McpConnectionsDialog => {
                self.settings_ui.mcp_connections_open = false;
                true
            }
            FocusLayer::ConnectionsDropdown => {
                self.connections_ui.dropdown = None;
                true
            }
            FocusLayer::ConnectionsNewMenu => {
                self.connections_ui.new_menu_open = false;
                true
            }
            FocusLayer::ConnectionsPicker => {
                self.ui_close_picker(cx);
                true
            }
            FocusLayer::ConnectionsDeleteConfirm => {
                self.connections_ui.delete_profile = None;
                self.connections_ui.delete_group = None;
                cx.notify();
                true
            }
            FocusLayer::ConnectionsModal => {
                let edited_password = self
                    .connections_ui
                    .modal
                    .as_ref()
                    .is_some_and(|modal| modal.password_editor_open);
                if edited_password {
                    if let Some(modal) = self.connections_ui.modal.as_mut() {
                        modal.password_editor_open = false;
                    }
                    self.connections_ui.inputs.remove("modal.password");
                    self.connections_ui.sync_inputs = true;
                    self.focus_connections_input_prefix("modal.", window, cx);
                    cx.notify();
                } else {
                    self.ui_close_modal(cx);
                }
                true
            }
            FocusLayer::ConnectionsGroupModal => {
                self.ui_cancel_group_modal(cx);
                true
            }
            FocusLayer::PasswordDialog => {
                self.cancel_password_dialog(window, cx);
                true
            }
            FocusLayer::BaudDialog => {
                self.cancel_baud_dialog(window, cx);
                true
            }
            FocusLayer::QuickCommandDialog => {
                self.close_quick_dialog(window, cx);
                true
            }
            FocusLayer::TabRenameDialog => {
                self.close_tab_rename_dialog(window, cx);
                true
            }
            FocusLayer::ConfigPanelDialog => self.close_config_panel_dialog_escape(cx),
            FocusLayer::OverflowMenu => {
                self.overflow_open = false;
                true
            }
            FocusLayer::ProfilePicker => {
                self.close_profile_picker(window, cx);
                true
            }
            FocusLayer::PanelDropdown => {
                self.settings_ui.config_panels.dropdown = None;
                true
            }
            FocusLayer::SettingsDropdown => {
                self.settings_ui.dropdown = None;
                true
            }
            FocusLayer::SettingsHotkeyCapture => {
                self.cancel_hotkey_capture(cx);
                true
            }
            FocusLayer::TerminalSearch => {
                self.close_terminal_search(window, cx);
                true
            }
            FocusLayer::BottomMenu => {
                self.bottom_menu_open = false;
                true
            }
            FocusLayer::TermMenu => {
                self.term_menu = None;
                true
            }
            FocusLayer::CommandDock => {
                if self.command_input_focused(window, cx) && self.bottom_bar_visible() {
                    self.hide_bottom_bar_from_input(window, cx);
                    true
                } else {
                    false
                }
            }
            FocusLayer::Settings => {
                self.deactivate_settings(window, cx);
                true
            }
        }
    }

    fn close_config_panel_dialog_escape(&mut self, cx: &mut Context<Self>) -> bool {
        let panels = &mut self.settings_ui.config_panels;
        if panels.hl_rule_dialog.take().is_some() {
            for key in [
                "hl-d-name",
                "hl-d-pattern",
                "hl-d-priority",
                "hl-d-fg",
                "hl-d-bg",
            ] {
                panels.values.remove(key);
                panels.inputs.remove(key);
            }
            cx.notify();
            return true;
        }
        if panels.hl_group_dialog.take().is_some() {
            panels.values.remove("hl-g-name");
            panels.inputs.remove("hl-g-name");
            cx.notify();
            return true;
        }
        if panels.hl_default_name_dialog.take().is_some() {
            panels.values.remove("hl-def-g-name");
            panels.inputs.remove("hl-def-g-name");
            cx.notify();
            return true;
        }
        if panels.cmd_group_dialog.take().is_some() {
            panels.values.remove("cmd-g-name");
            panels.inputs.remove("cmd-g-name");
            cx.notify();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests;
