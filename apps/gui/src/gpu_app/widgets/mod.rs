//! Shared Tabby-style settings widgets and layout primitives
//! (`docs/12-ui-design.md` §2–§3, `docs/07-theme-design.md` §2.7).
//!
//! Every settings page, connection page, modal, picker and overlay composes
//! these controls so spacing, widths, typography, icons and states stay
//! identical across pages. Colors come exclusively from [`Palette`] (theme
//! tokens) and every visible size comes from `metrics:` tokens.
//!
//! Modules are grouped by role:
//! - [`layout`]: `PageShell`, `section_card`, `section_header_row`, `list_card`,
//!   `FormRow`, `TabStrip`, modal field wrappers;
//! - [`controls`]: inputs, toggles, checkboxes, segmented controls, buttons,
//!   icon buttons, badges, key hints, chips and row action buttons;
//! - [`dropdown`]: anchored select, dropdown panel, popup `menu_panel`/`menu_row`;
//! - [`path_field`]: shared read-only path + open-folder icon button control;
//! - [`pill`]: labeled pill action buttons (top-bar profile selector / settings);
//! - [`dialog`]: backdrops, elevated surfaces, toast surface and `Dialog`;
//! - [`cards`]: link/info cards;
//! - [`status`]: flat status-bar segments.

mod cards;
mod compact;
mod controls;
mod dialog;
mod dropdown;
mod layout;
mod path_field;
mod pill;
mod status;

pub(super) use cards::*;
pub(super) use compact::*;
pub(super) use controls::*;
pub(super) use dialog::*;
pub(super) use dropdown::*;
pub(super) use layout::*;
pub(super) use path_field::*;
pub(super) use pill::*;
pub(super) use status::*;
