//! Open Profile folders with the platform file manager.
//!
//! Nothing here depends on GPUI so it is unit-tested without the `gpu` feature.

use std::path::Path;
use std::process::{Command, Stdio};

/// A program + argument vector ready to be spawned (never routed through a
/// shell on Unix; Windows batch/cmd scripts are wrapped with `cmd /C`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchSpec {
    pub program: String,
    pub args: Vec<String>,
}

/// Platform file-manager command for opening a directory.
pub fn default_folder_spec(path: &Path) -> LaunchSpec {
    let path_text = path.to_string_lossy().into_owned();
    if cfg!(target_os = "windows") {
        LaunchSpec { program: "explorer.exe".to_string(), args: vec![path_text] }
    } else if cfg!(target_os = "macos") {
        LaunchSpec { program: "open".to_string(), args: vec![path_text] }
    } else {
        LaunchSpec { program: "xdg-open".to_string(), args: vec![path_text] }
    }
}

fn spawn_detached(spec: &LaunchSpec) -> Result<(), String> {
    let mut program = spec.program.clone();
    let mut args = spec.args.clone();
    #[cfg(target_os = "windows")]
    {
        let lower = program.to_ascii_lowercase();
        if lower.ends_with(".cmd") || lower.ends_with(".bat") {
            let mut wrapped = vec!["/C".to_string(), program];
            wrapped.extend(args);
            program = "cmd".to_string();
            args = wrapped;
        }
    }
    let mut cmd = Command::new(&program);
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        // Hide the transient console window of `cmd /C` helpers; the file
        // manager still opens its own window normally.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _child = cmd.spawn().map_err(|err| err.to_string())?;
    Ok(())
}

/// Open a directory in the platform file manager.
pub fn open_folder(path: &Path) -> Result<(), String> {
    spawn_detached(&default_folder_spec(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_default_folder_command_uses_native_file_manager() {
        let path = Path::new("/tmp/a b/global.yaml");
        let folder = default_folder_spec(path);
        if cfg!(target_os = "windows") {
            assert_eq!(folder.program, "explorer.exe");
        } else if cfg!(target_os = "macos") {
            assert_eq!(folder.program, "open");
        } else {
            assert_eq!(folder.program, "xdg-open");
        }
    }
}
