//! Source assertion tests migrated from `main.rs`.
//!
//! The tests read the GUI sources at runtime relative to this crate's manifest
//! directory so assertions stay stable while modules are split into
//! directories. Sources are leaked to `'static str` to mirror compile-time
//! source include ergonomics in the assertions.

mod chrome;
mod connections;
mod locale_and_guards;
mod picker;
mod sftp;
mod settings;
mod settings_controls;
mod widgets;

use std::path::{Path, PathBuf};

pub(super) fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read_file(path: &Path) -> String {
    std::fs::read_to_string(path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()))
        .replace("\r\n", "\n")
}

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

/// Reads a file relative to the `apps/gui` crate root (e.g. `locales/zh-CN.yaml`).
pub(super) fn file(rel: &str) -> &'static str {
    leak(read_file(&manifest_dir().join(rel)))
}

/// Recursively collects `.rs` files under `dir`.
pub(super) fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("failed to read dir {}: {err}", dir.display()))
    {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// All GUI `.rs` files under `apps/gui/src`, sorted by path.
pub(super) fn source_files() -> Vec<PathBuf> {
    let mut files = Vec::new();
    collect_rs_files(&manifest_dir().join("src"), &mut files);
    files.sort();
    files
}

/// Reads a GUI source path relative to `apps/gui/src`.
///
/// A file path reads that file; a directory path (e.g. `gpu_app/settings` or
/// the module root `gpu_app`) recursively reads every `.rs` file underneath it
/// in sorted path order, joined with newlines. A directory module also owns its
/// sibling root file (`gpu_app` owns `gpu_app.rs` above `gpu_app/`). This keeps
/// assertions working when a module is split further into submodules.
pub(super) fn source(rel: &str) -> &'static str {
    let path = manifest_dir().join("src").join(rel);
    if path.is_dir() {
        let mut files = Vec::new();
        let root_file = path.with_extension("rs");
        if root_file.is_file() {
            files.push(root_file);
        }
        collect_rs_files(&path, &mut files);
        files.sort();
        let text = files
            .iter()
            .map(|file| read_file(file))
            .collect::<Vec<_>>()
            .join("\n");
        leak(text)
    } else {
        leak(read_file(&path))
    }
}
