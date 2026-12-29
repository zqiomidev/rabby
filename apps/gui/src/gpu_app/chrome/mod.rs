//! Chrome/render support split out of `gpu_app.rs` (terminal appearance,
//! metrics measurement, command-bar row sync, resize and pending focus flush).
//! Window chrome renderers live in the sibling `topbar`, `bottom`,
//! `status_bar`, `term_menu`, `plugin_actions` and `main_panel` modules.

mod render;
