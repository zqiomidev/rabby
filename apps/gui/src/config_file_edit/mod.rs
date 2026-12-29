//! Pure logic behind the GUI "配置和连接" management page and the new/edit
//! connection modal (IO-free and GPUI-free so it can be unit-tested without the
//! `gpu` feature).

mod form;
mod model;
mod yaml_patch;

pub use form::*;
pub use model::*;
pub use yaml_patch::*;

#[cfg(test)]
mod tests;
