//! Pure parsing, validation and comment-preserving patching for the Tabby-style
//! settings UI (`docs/03-profile-spec.md` §5).
//!
//! Everything here is GPUI-free so it can be unit-tested with
//! `--no-default-features`. The GUI only reads parsed values and patches
//! individual fields/lines; comments and unrelated sections of `global.yaml`
//! are never regenerated from scratch.

mod appearance;
mod fonts;
mod highlights;
mod keymap;
mod logging;
mod mcp;
mod sync;
mod terminal;
mod theme_import;
mod wasm;
mod yaml_patch;

pub use appearance::*;
pub use fonts::*;
pub use highlights::*;
pub use keymap::*;
pub use logging::*;
pub use mcp::*;
pub use sync::*;
pub use terminal::*;
pub use theme_import::*;
pub use wasm::*;
pub use yaml_patch::*;

#[cfg(test)]
mod tests;
