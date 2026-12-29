#![allow(unused_imports)]

//! Tabby-style settings surface: left category navigation + centered scheme A
//! content pages (`PageShell` + `section_card`). Every control maps to a real
//! configuration field persisted in Core's `global` Profile; unsupported Tabby
//! options are intentionally cropped instead of rendered as inert switches.
//!
//! Submodules by settings page: `page` (entry + nav), `general`, `appearance`,
//! `terminal`, `hotkeys`, `mcp`, `mcp_overlay`, `plugins`, `config`, `overlay`,
//! and `preview` (shared font/theme preview helpers).

use std::collections::HashMap;
use rabby_theme::{MetricsKey, ThemeMode, TokenKey};
use gpui::{
    anchored, deferred, div, point, px, AnyElement, Anchor, ClickEvent, Context, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use gpui_kit::TestSupportExt as _;

use super::config_panels::{
    feature_master_switch, panel_binding_list, panel_binding_setting_row, panel_group_dot,
    PanelBindingChild, PanelBindingGroup,
};
use super::icons::{ui_icon_inline, ui_icon_nav, ui_icon_nav_item};
use super::settings::{
    close_behavior_label, cursor_shape_label, density_label, pixel_label, sync_phase_key,
    ui_font_label, ui_scale_label, AppearanceTab, ColorSchemeTab, GeneralTab, McpClientAccess,
    McpTab, SaveStatus, SettingsDropdownKind, SettingsField, SettingsPage,
};
use super::widgets::*;
use super::util::{mono_font, rp, status_dot, tip, to_gpui, Palette};
use super::GuiApp;
use crate::i18n::{t, t_args};
use crate::keymap::parse_key_combo;
use crate::settings_config::{
    format_float, format_sync_timestamp, hotkey_action_label, masked_mcp_token,
    mcp_binding_group_allowed, mcp_binding_profile_allowed, mcp_stdio_config_json, split_mcp_bind,
    CursorShapePref, McpIssue, RightClickMode, SyncMethod, ThemeModePref, HOTKEY_ACTIONS,
    SYNC_FIELD_FOLDER, SYNC_FIELD_WEBDAV_PASSWORD, SYNC_FIELD_WEBDAV_REMOTE_PATH,
    SYNC_FIELD_WEBDAV_URL, SYNC_FIELD_WEBDAV_USERNAME,
};
use crate::terminal_layout::cursor_rect;
use crate::workspace_config::GuiSettings;

mod appearance;
mod config;
mod general;
mod hotkeys;
mod mcp;
mod mcp_overlay;
mod overlay;
mod page;
mod plugins;
mod preview;
mod sync;
mod terminal;
mod theme_import;

pub(super) use appearance::*;
pub(super) use config::*;
pub(super) use general::*;
pub(super) use hotkeys::*;
pub(super) use mcp::*;
pub(super) use mcp_overlay::*;
pub(super) use overlay::*;
pub(super) use page::*;
pub(super) use plugins::*;
pub(super) use preview::*;
pub(super) use sync::*;
pub(super) use terminal::*;
pub(super) use theme_import::*;
