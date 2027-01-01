#![allow(unused_imports)]

//! Settings UI state, Core-backed persistence and interactions.
//!
//! All configuration lives in Core's `global` Profile: edits patch the raw
//! YAML text (comments preserved) and are saved via `profile.save`; when the
//! built-in read-only `global` is active (`builtin_read_only`) the desired
//! document is materialised as the user `global.yaml` via `profile.create`
//! first. Saving is serialized through one optimistic content queue so rapid
//! edits never race each other or the workspace layout save.
//!
//! Submodules by responsibility: `model` (enums), `choices` (option/label
//! helpers), `state` (UI state struct & field descriptors), `inputs`
//! (input entities & event sync), `persistence` (Core-backed load/save/patch),
//! `control` (dropdown & general setters), `mcp` (MCP service configuration),
//! `actions` (hotkeys, theme list, URL/folder actions) and `tests`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::process::Stdio;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Bounds, Context, Entity, Pixels, Window};
use gpui_kit::base::input::{
    InputEvent as BaseInputEvent, InputState, TextareaState,
};

use super::{ConnectionStatus, GuiApp, Pending};
use super::QuickCommandsSaveAction;
use crate::i18n::{apply_locale, t, t_args};
use crate::keymap::KeymapBindings;
use crate::settings_config::{
    binding_disabled, bindings_for_action, capture_restores_disabled_default, combo_conflicts,
    config_text_is_valid, format_float, format_hotkey_combo, format_wasm_memory_mib,
    mcp_field_candidate, mcp_service_toggle_candidate, mcp_stdio_config_json,
    mcp_tab_for_issue_field, parse_extra_settings, parse_extra_settings_from_value, parse_mcp_settings,
    parse_wasm_memory_mib, patch_app_close_behavior, patch_app_density,
    patch_app_exit_daemon_on_gui_close, patch_app_locale, patch_app_show_fps,
    patch_app_show_tab_icons, patch_app_theme,
    patch_app_theme_light, patch_app_theme_mode, patch_app_ui_scale,
    patch_font_ligatures, patch_font_line_height, patch_font_mono, patch_font_mono_size,
    patch_font_ui, patch_font_ui_size, patch_font_weight, patch_font_weight_bold,
    patch_keymap_bindings, patch_keymap_disabled_bindings, patch_mcp_access_list,
    patch_mcp_allow_non_loopback, patch_mcp_allow_temporary_sessions, patch_mcp_bind,
    patch_mcp_limit, patch_mcp_service_toggle, patch_mcp_session_groups,
    patch_mcp_session_profiles, patch_mcp_token_secret, patch_mcp_tool_groups,
    patch_plugin_enabled, patch_sync_auto_sync, patch_sync_enabled, patch_sync_folder,
    patch_sync_mode, patch_sync_webdav_remote_path, patch_sync_webdav_url,
    patch_sync_webdav_username, parse_sync_settings, sync_field_issue, validate_sync_form,
    webdav_url_persisted, SyncForm, SyncIssue, SyncMethod, SYNC_FIELD_FOLDER,
    SYNC_FIELD_WEBDAV_PASSWORD, SYNC_FIELD_WEBDAV_REMOTE_PATH, SYNC_FIELD_WEBDAV_URL,
    SYNC_FIELD_WEBDAV_USERNAME, patch_terminal_copy_on_select,
    patch_terminal_cursor_blink, patch_terminal_cursor_shape,
    patch_terminal_bracketed_paste, patch_terminal_paste_on_middle_click,
    patch_terminal_right_click, patch_terminal_scroll_on_input,
    patch_terminal_scroll_on_output, patch_terminal_scrollback_lines,
    patch_terminal_trim_whitespace_on_paste, patch_terminal_warn_on_multiline_paste,
    patch_wasm_default_max_fuel,
    parse_scrollback_lines, MAX_SCROLLBACK_LINES, MIN_SCROLLBACK_LINES,
    join_mcp_bind, masked_mcp_token, mcp_install_config_json, split_mcp_bind,
    patch_wasm_default_max_memory_bytes, patch_wasm_default_timeout_ms,
    patch_workspace_restore_layout, remove_binding, remove_disabled_binding,
    strip_yaml_comments, CloseBehavior, CursorShapePref, ExtraSettings, McpForm, McpIssue,
    RightClickMode, ThemeModePref, UiDensity, MAX_WASM_MAX_FUEL, MAX_WASM_TIMEOUT_MS,
    MIN_WASM_MAX_FUEL, MIN_WASM_TIMEOUT_MS,
};
use crate::workspace_config::{
    parse_global_settings, parse_global_settings_from_value, GuiSettings,
};

mod actions;
mod choices;
mod control;
mod inputs;
mod mcp;
mod model;
mod persistence;
mod state;
mod sync;
mod theme_import;
#[cfg(test)]
mod tests;

pub(super) use actions::*;
pub(super) use choices::*;
pub(super) use control::*;
pub(super) use inputs::*;
pub(super) use mcp::*;
pub(super) use model::*;
pub(super) use persistence::*;
pub(super) use state::*;
pub(super) use sync::*;
pub(super) use theme_import::*;
