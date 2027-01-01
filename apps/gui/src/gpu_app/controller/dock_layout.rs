//! Bottom command-bar feature gating and layout height helpers.

use super::super::*;

use rabby_ui_kit::layout;

impl GuiApp {
    /// Feature master switch for quick commands / the bottom command dock
    /// (`quick-commands` Profile `enabled`, default `false`).
    pub(crate) fn quick_commands_enabled(&self) -> bool {
        self.quick_commands_store.feature_enabled()
    }

    /// Whether the bottom command dock is visible for the active Profile: the
    /// expanded state is remembered per terminal Profile in the quick-commands
    /// Profile (`ui.expanded_profiles`). Also hidden in focus mode and whenever
    /// the quick-commands feature master switch is off (the per-profile state
    /// is preserved, not cleared).
    pub(crate) fn bottom_bar_visible(&self) -> bool {
        self.quick_commands_enabled()
            && !self.fullscreen
            && !self.focus_mode
            && self
                .active_session_id()
                .and_then(|id| self.sessions.get(&id))
                .map(|session| session.bottom_bar_visible)
                .unwrap_or(false)
    }

    /// Whether the one-shot "send command" input area is expanded for the
    /// active Profile (the dock may be expanded with only its button row).
    pub(crate) fn bottom_input_expanded(&self) -> bool {
        self.quick_commands_enabled()
            && !self.fullscreen
            && !self.focus_mode
            && self
                .quick_profile_id()
                .map(|profile_id| self.quick_commands_store.send_input_visible_for(&profile_id))
                .unwrap_or(false)
    }

    /// Remembered one-shot input height for the active Profile (px, 96–480);
    /// profiles without a per-profile entry use `workspace.bottom_bar_height`
    /// as the configurable default.
    pub(crate) fn bottom_input_height(&self) -> u32 {
        let default_height = self.settings.layout.bottom_bar_height;
        self.quick_profile_id()
            .map(|profile_id| {
                self.quick_commands_store
                    .input_height_for_or(&profile_id, default_height)
            })
            .unwrap_or_else(|| default_height.clamp(96, 480))
    }

    /// Total vertical space occupied by the docked bottom command bar. Zero
    /// when the command bar is hidden; the button row height is fixed and the
    /// input region adds the per-profile height when expanded.
    pub(crate) fn bottom_bar_outer_height(&self) -> f32 {
        if !self.bottom_bar_visible() {
            return 0.0;
        }
        let factor = self.ui_scale_factor();
        let row = layout::QUICK_COMMANDS_ROW_HEIGHT as f32;
        let base = if self.bottom_input_expanded() {
            row + layout::BOTTOM_BAR_RESIZER_HEIGHT as f32 + self.bottom_input_height() as f32
        } else {
            row
        };
        base * factor
    }
}
