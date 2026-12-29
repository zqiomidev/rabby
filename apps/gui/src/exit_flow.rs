//! Pure GUI-exit decisions (main-window close and Core daemon lifecycle).
//!
//! Kept free of GPUI so the decision matrix is unit-testable without a window:
//! - `app.close_behavior: tray` with a working tray hides the window and keeps
//!   both the GUI and Core daemon running;
//! - any real GUI exit (`close_behavior: exit`, tray unavailable, or the tray
//!   menu "Quit") optionally requests graceful Core shutdown first
//!   (`app.exit_daemon_on_gui_close`, default `true`).

use crate::settings_config::CloseBehavior;

/// Maximum time the GUI waits for Core's shutdown acknowledgement before it
/// quits anyway (bounded fallback; never hangs the GUI exit).
pub const DAEMON_EXIT_TIMEOUT_MS: u64 = 2000;

/// Whether a real GUI exit should request graceful Core daemon shutdown.
/// Core must be online to send the RPC; when offline the GUI just exits.
pub fn should_shutdown_core_on_gui_exit(
    exit_daemon_on_gui_close: bool,
    core_online: bool,
) -> bool {
    exit_daemon_on_gui_close && core_online
}

/// Action for a main-window close request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainWindowCloseAction {
    /// Hide to the native system tray; GUI and Core keep running.
    HideToTray,
    /// Exit the GUI process (optionally shutting down Core first).
    ExitGui,
}

/// Decide what a main-window close request should do.
pub fn main_window_close_action(
    behavior: CloseBehavior,
    tray_available: bool,
) -> MainWindowCloseAction {
    if behavior == CloseBehavior::Tray && tray_available {
        MainWindowCloseAction::HideToTray
    } else {
        MainWindowCloseAction::ExitGui
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_core_decision_requires_enabled_and_online_core() {
        assert!(should_shutdown_core_on_gui_exit(true, true));
        assert!(!should_shutdown_core_on_gui_exit(true, false));
        assert!(!should_shutdown_core_on_gui_exit(false, true));
        assert!(!should_shutdown_core_on_gui_exit(false, false));
    }

    #[test]
    fn main_window_close_action_matrix() {
        assert_eq!(
            main_window_close_action(CloseBehavior::Tray, true),
            MainWindowCloseAction::HideToTray
        );
        assert_eq!(
            main_window_close_action(CloseBehavior::Tray, false),
            MainWindowCloseAction::ExitGui
        );
        assert_eq!(
            main_window_close_action(CloseBehavior::Exit, true),
            MainWindowCloseAction::ExitGui
        );
        assert_eq!(
            main_window_close_action(CloseBehavior::Exit, false),
            MainWindowCloseAction::ExitGui
        );
    }
}
