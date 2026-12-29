//! Headless gpui-kit integration tests for the Local, WSL, Serial and Telnet
//! connection-type edit dialogs: every control is exercised through real
//! pointer/keyboard events, then the saved YAML is verified through Core and
//! the reopened modal is checked for echo.
//!
//! Shared fixtures and helpers live in `support`; tests are grouped by
//! connection family: `serial_telnet`, `local` and `wsl_defaults`.

mod serial_telnet;
mod local;
mod wsl_defaults;
mod support;
