//! Behavior controllers split out of `gpu_app.rs`: input, IPC dispatch,
//! picker/quick-dialogs, sessions, terminal interaction, theme and profiles.
//! Methods remain inherent `GuiApp` methods so callers keep the same API.

mod dock_layout;
mod focus;
mod history;
mod input;
mod ipc_events;
mod picker;
mod profiles;
mod quick_dialog;
mod quick_profile;
pub(super) mod reconnect;
mod search;
mod session_ui;
mod sessions;
mod terminal;
mod theme;
mod triggers_profile;

pub(super) use focus::FocusOrchestrator;
