//! Open Profile folders/files with the platform default handler or an
//! external editor configured in `global.yaml` (`app.editor`).
//!
//! Resolution order for file editing:
//!   1. `app.editor` (`global.yaml`)
//!   2. `DOTTERM_EDITOR` environment variable
//!   3. `EDITOR` environment variable
//!   4. platform default handler (`cmd /C start` / `open` / `xdg-open`)
//!
//! Command templates may contain `{path}`; when omitted the quoted file path
//! is appended as the last argument. Nothing here depends on GPUI so it is
//! unit-tested without the `gpu` feature.

use std::path::Path;
use std::process::{Command, Stdio};

/// Environment override for the external editor command.
pub const EDITOR_ENV: &str = "DOTTERM_EDITOR";

/// A program + argument vector ready to be spawned (never routed through a
/// shell on Unix; Windows batch/cmd scripts are wrapped with `cmd /C`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchSpec {
    pub program: String,
    pub args: Vec<String>,
}

/// Split a command line into tokens, honoring single and double quotes.
/// Backslashes are kept literally so Windows paths work without escaping.
pub fn split_command_line(input: &str) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut has_token = false;
    for ch in input.chars() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else {
                    current.push(ch);
                }
            }
            None => match ch {
                '"' | '\'' => {
                    quote = Some(ch);
                    has_token = true;
                }
                c if c.is_whitespace() => {
                    if has_token {
                        tokens.push(std::mem::take(&mut current));
                        has_token = false;
                    }
                }
                c => {
                    current.push(c);
                    has_token = true;
                }
            },
        }
    }
    if has_token || !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// Expand a configured editor template for `path`. Returns `None` when the
/// template is empty or has no program token.
pub fn editor_launch(template: &str, path: &Path) -> Option<LaunchSpec> {
    let tokens = split_command_line(template.trim());
    let (program, rest) = tokens.split_first()?;
    if program.trim().is_empty() {
        return None;
    }
    let path_text = path.to_string_lossy().into_owned();
    let mut replaced = false;
    let args: Vec<String> = rest
        .iter()
        .map(|arg| {
            if arg.contains("{path}") {
                replaced = true;
                arg.replace("{path}", &path_text)
            } else {
                arg.clone()
            }
        })
        .collect();
    let mut args = args;
    if !replaced {
        args.push(path_text);
    }
    Some(LaunchSpec { program: program.clone(), args })
}

/// Pick the editor template from `app.editor`, `DOTTERM_EDITOR` or `EDITOR`.
pub fn resolve_editor_template(
    configured: Option<&str>,
    dotterm_editor: Option<&str>,
    editor_env: Option<&str>,
) -> Option<String> {
    [configured, dotterm_editor, editor_env]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|value| !value.is_empty())
        .map(str::to_string)
}

/// Whether an external editor command is configured (pure helper).
pub fn editor_configured(
    configured: Option<&str>,
    dotterm_editor: Option<&str>,
    editor_env: Option<&str>,
) -> bool {
    resolve_editor_template(configured, dotterm_editor, editor_env).is_some()
}

/// Whether an external editor is configured via `app.editor` /
/// `DOTTERM_EDITOR` / `EDITOR` (controls the secondary external entry).
pub fn external_editor_configured(configured: Option<&str>) -> bool {
    let dotterm_editor = std::env::var(EDITOR_ENV).ok();
    let editor_env = std::env::var("EDITOR").ok();
    editor_configured(configured, dotterm_editor.as_deref(), editor_env.as_deref())
}

/// Platform default handler for opening a file with its associated app.
pub fn default_open_spec(path: &Path) -> LaunchSpec {
    let path_text = path.to_string_lossy().into_owned();
    if cfg!(target_os = "windows") {
        LaunchSpec {
            program: "cmd".to_string(),
            args: vec!["/C".into(), "start".into(), String::new(), path_text],
        }
    } else if cfg!(target_os = "macos") {
        LaunchSpec { program: "open".to_string(), args: vec![path_text] }
    } else {
        LaunchSpec { program: "xdg-open".to_string(), args: vec![path_text] }
    }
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
        // Hide the transient console window of `cmd /C` helpers; GUI editors
        // (and the file manager) still open their own windows normally.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _child = cmd.spawn().map_err(|err| err.to_string())?;
    Ok(())
}

/// Open a file with the configured editor or the platform default handler.
pub fn open_in_editor(path: &Path, configured: Option<&str>) -> Result<(), String> {
    let dotterm_editor = std::env::var(EDITOR_ENV).ok();
    let editor_env = std::env::var("EDITOR").ok();
    let template = resolve_editor_template(
        configured,
        dotterm_editor.as_deref(),
        editor_env.as_deref(),
    );
    let spec = match template.as_deref().and_then(|t| editor_launch(t, path)) {
        Some(spec) => spec,
        None => default_open_spec(path),
    };
    spawn_detached(&spec)
}

/// Open a directory in the platform file manager.
pub fn open_folder(path: &Path) -> Result<(), String> {
    spawn_detached(&default_folder_spec(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_command_line_handles_quotes_and_spaces() {
        assert_eq!(
            split_command_line("code -g {path}"),
            vec!["code".to_string(), "-g".to_string(), "{path}".to_string()]
        );
        assert_eq!(
            split_command_line("\"C:\\Program Files\\Code\\code.exe\" --wait {path}"),
            vec![
                "C:\\Program Files\\Code\\code.exe".to_string(),
                "--wait".to_string(),
                "{path}".to_string()
            ]
        );
        assert_eq!(split_command_line("'my editor' 'a b'"), vec!["my editor", "a b"]);
        assert!(split_command_line("   ").is_empty());
    }

    #[test]
    fn editor_launch_replaces_placeholder_or_appends_path() {
        let path = Path::new("C:/Users/me/.config/dotterm/profiles/global.yaml");
        let explicit = editor_launch("code -g {path}", path).unwrap();
        assert_eq!(explicit.program, "code");
        assert_eq!(
            explicit.args,
            vec!["-g".to_string(), path.to_string_lossy().into_owned()]
        );

        let appended = editor_launch("notepad", path).unwrap();
        assert_eq!(appended.program, "notepad");
        assert_eq!(appended.args, vec![path.to_string_lossy().into_owned()]);

        assert!(editor_launch("   ", path).is_none());
    }

    #[test]
    fn editor_template_priority_and_fallbacks() {
        assert_eq!(
            resolve_editor_template(Some("code -w"), Some("vim"), Some("nano")).as_deref(),
            Some("code -w")
        );
        assert_eq!(
            resolve_editor_template(Some("  "), Some("vim"), Some("nano")).as_deref(),
            Some("vim")
        );
        assert_eq!(
            resolve_editor_template(None, None, Some("nano")).as_deref(),
            Some("nano")
        );
        assert_eq!(resolve_editor_template(None, Some(""), Some(" ")), None);
        assert!(editor_configured(Some("code -w"), None, None));
        assert!(editor_configured(None, None, Some("nano")));
        assert!(!editor_configured(Some("  "), Some(""), None));
    }

    #[test]
    fn platform_default_commands_use_native_openers() {
        let path = Path::new("/tmp/a b/global.yaml");
        let file = default_open_spec(path);
        let folder = default_folder_spec(path);
        if cfg!(target_os = "windows") {
            assert_eq!(file.program, "cmd");
            assert_eq!(file.args[..3], ["/C", "start", ""]);
            assert_eq!(folder.program, "explorer.exe");
        } else if cfg!(target_os = "macos") {
            assert_eq!(file.program, "open");
            assert_eq!(folder.program, "open");
        } else {
            assert_eq!(file.program, "xdg-open");
            assert_eq!(folder.program, "xdg-open");
        }
    }
}
