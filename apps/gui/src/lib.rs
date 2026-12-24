//! GUI client library: real IPC client, auto-launch, pure view/editor logic
//! and optional GPUI app.

pub mod core_launch;
pub mod editor_logic;
pub mod frame_pipeline;
pub mod ime_composition;
pub mod ipc_client;
pub mod keymap;
pub mod perf_probe;
pub mod profile_parse;
pub mod quickbar_logic;
pub mod terminal_layout;
pub mod terminal_style;
pub mod workspace_config;

#[cfg(feature = "gpu")]
pub mod editor_support;
#[cfg(feature = "gpu")]
pub mod gpu_app;
#[cfg(feature = "gpu")]
pub mod terminal_element;
