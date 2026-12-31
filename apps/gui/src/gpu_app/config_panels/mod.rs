#![allow(unused_imports)]

//! Three GUI configuration panels built on real Core / Profile data:
//!
//! - **Logging** (`global.logging`): timestamp switch, format, directory,
//!   rotation size/schedule/retention, app/session toggles, highlight master
//!   switch (docs/08 §4).
//! - **Highlights** (`global.logging.highlights` + `highlight_groups`): multiple
//!   named groups bound to non-builtin sessions, each owning rules with `regex`
//!   / `literal` match modes, color/style, scope, priority and an enabled switch.
//! - **Quick commands** (`quick-commands` Profile): multiple named command
//!   groups bound to non-builtin sessions, a default group, and per-group
//!   commands.
//!
//! All controls write back to `global.yaml` (comment-preserving via
//! `settings_apply_patch`) or the `quick-commands` Profile through Core
//! `profile.save`/`profile.create` and hot-reload immediately. All strings are
//! localized through `t()`.
//!
//! Submodules: `model` (tabs, dropdown kinds, UI state & dialog structs),
//! `core` (shared input/sync/commit helpers), `dropdown` (panel dropdowns,
//! binding lists & row primitives), `logging`, `highlights`, `commands`,
//! and `dialogs` (rule/group/command dialogs & overlay).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use rabby_theme::MetricsKey;
use gpui::{
    anchored, deferred, div, point, px, Anchor, AnyElement, AppContext as _, Bounds, ClickEvent,
    Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton, ParentElement,
    PathPromptOptions, Pixels, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window,
};
use gpui_kit::base::input::{InputEvent as BaseInputEvent, InputState};
use gpui_kit::TestSupportExt as _;

use rabby_logging::{HighlightMatchMode, HighlightRule, HighlightStyle};

use super::icons::ui_icon_inline;
use super::widgets::*;
use super::{QuickCommandsSaveAction, TriggersSaveAction};
use super::util::{mono_font, rp, tip, tip_wrap, to_gpui, Palette};
use super::GuiApp;
use crate::config_file_edit::{profile_origin, ConnectionOrigin};
use crate::i18n::{t, t_args};
use crate::quick_commands::{QuickCommandGroup, QuickCommandsProfile, DEFAULT_GROUP_ID};
use crate::settings_config::{
    logging_binding_group_default, logging_binding_profile_default, logging_dir_target,
    parse_logging_form, patch_logging_form, render_highlight_groups_yaml,
    render_highlight_rules_yaml, render_string_list_yaml, render_string_map_yaml,
    unique_id_from_name, validate_logging_form, LoggingForm,
};

mod commands;
mod confirm;
mod core;
mod dialogs;
mod dropdown;
mod highlights;
mod logging;
mod model;
mod rows;
mod trigger_dialog;
mod triggers;
#[cfg(test)]
mod tests;

pub(super) use commands::*;
pub(super) use confirm::*;
pub(super) use core::*;
pub(super) use dialogs::*;
pub(super) use dropdown::*;
pub(super) use highlights::*;
pub(super) use logging::*;
pub(super) use model::*;
pub(super) use rows::*;
pub(super) use trigger_dialog::*;
pub(super) use triggers::*;
