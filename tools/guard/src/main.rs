//! Repository guard checks for Rabby.
//!
//! Usage:
//!   cargo run -p rabby-guard -- --check [--root <repo-root>]
//!   cargo run -p rabby-guard -- --write [--root <repo-root>]
//!
//! `--check` (default) is read-only and exits non-zero when any rule fails.
//! `--write` refreshes the oversized-file baseline in
//! `tools/guard/line-baseline.txt` (the only generated artifact of this tool).
//!
//! Checks:
//!   - repo-wide Rust source file size ratchet (`<= 1200` lines for new files;
//!     existing oversized files frozen in the baseline, may only shrink);
//!   - GUI source guards (no italics / raw colors / raw non-zero `px()` in
//!     production UI code, legacy module files stay removed, source tests do
//!     not use `include_str!`);
//!   - GUI theme token consumption (no new unused metrics tokens);
//!   - catalog parity across `crates/profile` operations, the MCP router,
//!     CLI subcommands, `core-client` methods and `docs/06` / `docs/15` tables.

mod catalog;
mod gui;
mod lines;
mod theme;

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Check,
    Write,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(errors) => {
            for error in errors {
                eprintln!("error: {error}");
            }
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Vec<String>> {
    let (mode, root) = parse_args().map_err(|msg| {
        eprintln!("{msg}\nusage: rabby-guard (--check | --write) [--root <dir>]");
        vec![]
    })?;

    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    let line_summary = lines::check(&root, mode, &mut errors, &mut warnings);
    gui::check(&root, &mut errors, &mut warnings);
    theme::check_unused_tokens(&root, &mut errors);
    catalog::check(&root, &mut errors, &mut warnings);

    for warning in &warnings {
        eprintln!("warning: {warning}");
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    if mode == Mode::Write {
        println!("guard: updated oversized-file baseline ({line_summary})");
    } else {
        println!(
            "guard: source sizes ({line_summary}), GUI styling, theme usage and catalog checks passed"
        );
    }
    Ok(())
}

fn parse_args() -> Result<(Mode, PathBuf), String> {
    let mut mode = None;
    let mut root = env::current_dir().map_err(|e| format!("cannot get current dir: {e}"))?;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--write" => {
                if mode.replace(Mode::Write).is_some() {
                    return Err("only one of --write/--check may be given".into());
                }
            }
            "--check" => {
                if mode.replace(Mode::Check).is_some() {
                    return Err("only one of --write/--check may be given".into());
                }
            }
            "--root" => {
                let value = args.next().ok_or("--root requires a path")?;
                root = PathBuf::from(value);
            }
            "-h" | "--help" => return Err("Rabby repository guard checks".into()),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok((mode.unwrap_or(Mode::Check), root))
}

pub(crate) fn read_utf8(path: &std::path::Path) -> Result<String, String> {
    std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))
}

pub(crate) fn rel_path(root: &std::path::Path, path: &std::path::Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

pub(crate) fn collect_files(
    dir: &std::path::Path,
    extension: &str,
    out: &mut Vec<PathBuf>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() {
            if matches!(name.to_str(), Some(".git" | "target" | "node_modules" | "dist")) {
                continue;
            }
            collect_files(&path, extension, out);
        } else if path.extension().is_some_and(|ext| ext == extension) {
            out.push(path);
        }
    }
}
