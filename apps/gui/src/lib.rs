//! GUI client library: real IPC client, auto-launch, pure view/config logic
//! and optional GPUI app.

// Embedded i18n resources (`apps/gui/locales/*.yaml`, docs/11-i18n.md).
rust_i18n::i18n!("locales", fallback = "zh-CN");

pub mod config_file_edit;
pub mod core_launch;
pub mod exit_flow;
pub mod external_open;
pub mod file_dialog;
pub mod frame_pipeline;
pub mod highlight_defaults;
pub mod i18n;
pub mod ime_composition;
pub mod ipc_client;
pub mod keymap;
pub mod perf_probe;
pub mod process_log;
pub mod profile_parse;
pub mod profile_templates;
pub mod quick_commands;
pub mod quickbar_logic;
pub mod settings_config;
pub mod shell_integration;
pub mod terminal_layout;
pub mod terminal_style;
pub mod triggers;
pub mod update;
pub mod workspace_config;

#[cfg(feature = "gpu")]
pub mod gpu_app;
#[cfg(feature = "gpu")]
pub mod tray;
#[cfg(feature = "gpu")]
pub mod terminal_element;
