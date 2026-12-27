//! Headless gpui-kit tests for the SSH connection editor modal
//! (Settings -> Configs & connections -> new / edit SSH, defaults modal).
//!
//! Every test drives the real `GuiApp` widgets (clicks, typing, anchored
//! dropdowns, tabs, Esc) against an isolated real Core process and asserts the
//! persisted YAML plus the UI echo.
//!
//! Shared fixtures and helpers live in `support`; tests are grouped by
//! editor area: `general`, `ports` and `advanced`.

mod general;
mod ports;
mod advanced;
mod support;
