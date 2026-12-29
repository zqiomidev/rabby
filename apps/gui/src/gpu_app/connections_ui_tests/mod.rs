//! Headless GUI integration tests for Settings -> Configs & connections.
//!
//! These tests render the real `GuiApp` (production widgets + IPC client) in a
//! gpui-kit test window and talk to a real isolated Core process, so control
//! interactions, validation, and persistence are exercised without a GPU
//! window or OS focus.

mod features;
mod harness;
mod pages;
mod smoke;
mod ssh;
mod theme_import;
mod types;
