//! Tabby-style "Configs & connections" management page (real Core-backed UI).
//!
//! Profiles, groups, defaults, blacklist and selector preferences are persisted
//! through Core (`profile.list/read/save/create/delete`) and `global.yaml`
//! (`profiles` section); secrets are stored only through `secret://` refs and
//! the OS keychain. Unsupported Tabby-only controls are intentionally absent.
//!
//! The module is split by responsibility: `model` (state/enums/modal structs and
//! YAML conversion), `page` (configs list and advanced tab), `overlays`
//! (layers/dropdowns/keyboard), `editor*` (edit modal layout, tabs, inputs and
//! patching), `group`, `picker`, `confirms` (delete/result feedback) and
//! `test_support` (headless probes).

#![allow(dead_code)]

mod cache;
mod confirms;
mod editor;
mod editor_inputs;
mod editor_kinds;
mod editor_save;
mod editor_tabs;
mod group;
mod model;
mod overlays;
mod page;
mod picker;
#[cfg(all(test, feature = "gpu-test"))]
mod test_support;

pub(super) use cache::GlobalYamlCache;
pub(super) use editor::*;
pub(super) use model::*;
pub(super) use overlays::*;
