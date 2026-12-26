//! WSL spawn parameter derivation and validation (docs/06 §5.2).
//!
//! `WslSpawnSpec` is derived from `ConnectionConfig::Wsl { distro, username,
//! shell, cwd, env }`. Arguments are always passed to `wsl.exe` as an argv
//! array (never concatenated into a shell command line), and every field is
//! validated to reject option smuggling / control characters before spawning.

use std::{collections::BTreeMap, env as std_env};

use dotterm_profile::{ConnectionConfig, Profile, ShellConfig, ShellPreset};

use crate::AdapterError;

/// Environment keys forwarded to `wsl.exe` by default. WSL itself only passes
/// `WSLENV`-listed variables into the Linux environment, so exporting the full
/// Windows environment is neither necessary nor done.
const ENV_WHITELIST: &[&str] = &[
    "PATH",
    "SYSTEMROOT",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "USERNAME",
    "USER",
    "APPDATA",
    "LOCALAPPDATA",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "TEMP",
    "TMP",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "OS",
    "WSLENV",
];

/// Resolved arguments for spawning a WSL session through `wsl.exe` + ConPTY.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WslSpawnSpec {
    /// Windows executable to start in the ConPTY (`wsl.exe`).
    pub program: String,
    /// Target distribution (`--distribution`); `None` uses the default distro.
    pub distro: Option<String>,
    /// Linux user (`--user`); `None` uses the distribution's default user.
    pub username: Option<String>,
    /// Working directory inside WSL (`--cd`); `None` uses the default directory.
    pub cwd: Option<String>,
    /// Shell executable inside WSL (`--exec <shell>`); `None` uses the user's
    /// default login shell (no `--exec` is passed).
    pub shell: Option<String>,
    /// Extra arguments for the explicit shell.
    pub shell_args: Vec<String>,
    /// Environment variables to expose inside WSL (forwarded via `WSLENV`).
    pub env: BTreeMap<String, String>,
    pub cols: u16,
    pub rows: u16,
}

impl WslSpawnSpec {
    /// Derive spawn parameters from a resolved `kind: terminal` WSL Profile.
    pub fn from_profile(profile: &Profile, cols: u16, rows: u16) -> Result<Self, AdapterError> {
        let Some(ConnectionConfig::Wsl {
            distro,
            username,
            shell,
            cwd,
            env,
        }) = &profile.connection
        else {
            return Err(AdapterError::NotWsl);
        };

        let distro = validate_distro(distro.as_deref())?;
        let username = validate_username(username.as_deref())?;

        let terminal = profile.terminal.as_ref();
        let cwd_raw = cwd
            .clone()
            .or_else(|| terminal.and_then(|t| t.cwd.clone()));
        let cwd = validate_cwd(cwd_raw.as_deref())?;

        let mut all_env = BTreeMap::new();
        if let Some(t) = terminal {
            for (k, v) in &t.env {
                validate_env_pair(k, v)?;
                all_env.insert(k.clone(), v.clone());
            }
        }
        for (k, v) in env {
            validate_env_pair(k, v)?;
            all_env.insert(k.clone(), v.clone());
        }

        let resolved_shell = resolve_shell(shell.as_ref())?;
        let (shell, shell_args) = match resolved_shell {
            Some((program, args)) => (Some(program), args),
            None => (None, Vec::new()),
        };

        Ok(Self {
            program: "wsl.exe".to_string(),
            distro,
            username,
            cwd,
            shell,
            shell_args,
            env: all_env,
            cols: cols.max(1),
            rows: rows.max(1),
        })
    }

    /// `wsl.exe` argument vector (program excluded), built from the existing
    /// `wsl.exe` switches (`--distribution` / `--user` / `--cd` / `--exec`).
    pub fn args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if let Some(distro) = &self.distro {
            args.push("--distribution".to_string());
            args.push(distro.clone());
        }
        if let Some(user) = &self.username {
            args.push("--user".to_string());
            args.push(user.clone());
        }
        if let Some(cwd) = &self.cwd {
            args.push("--cd".to_string());
            args.push(cwd.clone());
        }
        if let Some(shell) = &self.shell {
            args.push("--exec".to_string());
            args.push(shell.clone());
            args.extend(self.shell_args.iter().cloned());
        }
        args
    }

    /// Environment block for the `wsl.exe` child process: a whitelist of
    /// Windows variables, the Profile's `env` values and a composed `WSLENV`
    /// listing the Profile keys so WSL forwards them into Linux.
    pub fn child_env(&self) -> BTreeMap<String, String> {
        let mut env = BTreeMap::new();
        for key in ENV_WHITELIST {
            if let Ok(value) = std_env::var(key) {
                env.insert((*key).to_string(), value);
            }
        }
        for (k, v) in &self.env {
            env.insert(k.clone(), v.clone());
        }
        if !self.env.is_empty() {
            let existing = env.get("WSLENV").cloned().unwrap_or_default();
            let mut entries: Vec<String> = existing
                .split(':')
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            for key in self.env.keys() {
                let already = entries
                    .iter()
                    .any(|entry| entry.split('/').next() == Some(key.as_str()));
                if !already {
                    entries.push(key.clone());
                }
            }
            env.insert("WSLENV".to_string(), entries.join(":"));
        }
        env
    }
}

/// Resolve the Profile `shell` section into an explicit Linux command, or
/// `None` to keep the distribution/user default shell.
fn resolve_shell(config: Option<&ShellConfig>) -> Result<Option<(String, Vec<String>)>, AdapterError> {
    let Some(cfg) = config else {
        return Ok(None);
    };
    let program = match cfg
        .program
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        Some(program) => {
            validate_shell_program(program)?;
            program.to_string()
        }
        None => match cfg.preset {
            None | Some(ShellPreset::Auto) => {
                if !cfg.args.is_empty() {
                    return Err(AdapterError::Config(
                        "shell.args requires shell.program or a shell preset".into(),
                    ));
                }
                return Ok(None);
            }
            Some(ShellPreset::Bash) => "bash".to_string(),
            Some(ShellPreset::Zsh) => "zsh".to_string(),
            Some(ShellPreset::Fish) => "fish".to_string(),
            Some(other) => {
                return Err(AdapterError::Config(format!(
                    "shell preset {other:?} is not supported for WSL; use bash, zsh, fish or shell.program"
                )))
            }
        },
    };
    let mut args = Vec::with_capacity(cfg.args.len());
    for arg in &cfg.args {
        validate_shell_arg(arg)?;
        args.push(arg.clone());
    }
    Ok(Some((program, args)))
}

fn validate_distro(raw: Option<&str>) -> Result<Option<String>, AdapterError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    if raw.chars().any(|c| c.is_control()) {
        return Err(AdapterError::Config(format!(
            "connection.distro must not contain control characters: {raw:?}"
        )));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > 64 {
        return Err(AdapterError::Config(
            "connection.distro is too long (max 64 characters)".into(),
        ));
    }
    if trimmed.starts_with('-') {
        return Err(AdapterError::Config(format!(
            "connection.distro must not start with '-': {raw:?}"
        )));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(AdapterError::Config(format!(
            "connection.distro contains unsupported characters: {raw:?}"
        )));
    }
    Ok(Some(trimmed.to_string()))
}

fn validate_username(raw: Option<&str>) -> Result<Option<String>, AdapterError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    if raw.chars().any(|c| c.is_control()) {
        return Err(AdapterError::Config(format!(
            "connection.username must not contain control characters: {raw:?}"
        )));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > 64 {
        return Err(AdapterError::Config(
            "connection.username is too long (max 64 characters)".into(),
        ));
    }
    if trimmed.starts_with('-') {
        return Err(AdapterError::Config(format!(
            "connection.username must not start with '-': {raw:?}"
        )));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(AdapterError::Config(format!(
            "connection.username contains unsupported characters: {raw:?}"
        )));
    }
    Ok(Some(trimmed.to_string()))
}

fn validate_cwd(raw: Option<&str>) -> Result<Option<String>, AdapterError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    if raw.chars().any(|c| c.is_control()) {
        return Err(AdapterError::Config(
            "connection.cwd must not contain control characters".into(),
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > 1024 {
        return Err(AdapterError::Config(
            "connection.cwd is too long (max 1024 characters)".into(),
        ));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(AdapterError::Config(
            "connection.cwd must not contain control characters".into(),
        ));
    }
    let known_form = trimmed.starts_with('/')
        || trimmed == "~"
        || trimmed.starts_with("~/")
        || trimmed.starts_with("~\\")
        || trimmed.starts_with("\\\\")
        || is_windows_drive_path(trimmed);
    if !known_form {
        return Err(AdapterError::Config(format!(
            "connection.cwd must be an absolute WSL path ('/...'), a '~' path, or a Windows path ('C:\\...'); wsl.exe resolves the path itself: {raw:?}"
        )));
    }
    Ok(Some(trimmed.to_string()))
}

fn is_windows_drive_path(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b[2] == b'\\' || b[2] == b'/')
}

fn validate_shell_program(program: &str) -> Result<(), AdapterError> {
    if program.len() > 256 {
        return Err(AdapterError::Config(
            "connection.shell.program is too long (max 256 characters)".into(),
        ));
    }
    if program.starts_with('-') {
        return Err(AdapterError::Config(format!(
            "connection.shell.program must not start with '-': {program:?}"
        )));
    }
    if !program
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+' | '/' | ':'))
    {
        return Err(AdapterError::Config(format!(
            "connection.shell.program contains unsupported characters: {program:?}"
        )));
    }
    Ok(())
}

fn validate_shell_arg(arg: &str) -> Result<(), AdapterError> {
    if arg.len() > 1024 {
        return Err(AdapterError::Config(
            "connection.shell.args entry is too long (max 1024 characters)".into(),
        ));
    }
    if arg.chars().any(|c| c.is_control()) {
        return Err(AdapterError::Config(
            "connection.shell.args must not contain control characters".into(),
        ));
    }
    Ok(())
}

fn validate_env_pair(key: &str, value: &str) -> Result<(), AdapterError> {
    if key.len() > 128 {
        return Err(AdapterError::Config(
            "connection.env variable name is too long (max 128 characters)".into(),
        ));
    }
    let mut chars = key.chars();
    let valid_start = matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_');
    if !valid_start || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(AdapterError::Config(format!(
            "connection.env variable name {key:?} must match [A-Za-z_][A-Za-z0-9_]*"
        )));
    }
    if key == "WSLENV" {
        return Err(AdapterError::Config(
            "connection.env must not set WSLENV directly; use env entries instead".into(),
        ));
    }
    if value.len() > 4096 {
        return Err(AdapterError::Config(format!(
            "connection.env value for {key:?} is too long (max 4096 characters)"
        )));
    }
    if value.chars().any(|c| c == '\0' || c == '\n' || c == '\r') {
        return Err(AdapterError::Config(format!(
            "connection.env value for {key:?} must not contain NUL or newlines"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile_from_yaml(yaml: &str) -> Profile {
        let parsed = dotterm_profile::parse::parse(yaml, dotterm_profile::Format::Yaml, "wsl-test.yaml").unwrap();
        dotterm_profile::from_value(parsed.value).unwrap()
    }

    fn base_yaml(connection: &str) -> String {
        format!(
            "schema_version: 1\nid: wsl-test\nkind: terminal\nconnection:\n  type: wsl\n{connection}"
        )
    }

    #[test]
    fn spawn_spec_args_from_profile_fields() {
        let yaml = base_yaml(
            "  distro: Ubuntu-24.04\n  username: dev\n  shell:\n    preset: zsh\n    args: [\"-l\"]\n  cwd: ~/projects/app\n  env:\n    EDITOR: nvim\n",
        );
        let spec = WslSpawnSpec::from_profile(&profile_from_yaml(&yaml), 100, 30).unwrap();
        assert_eq!(spec.program, "wsl.exe");
        assert_eq!(spec.cols, 100);
        assert_eq!(spec.rows, 30);
        assert_eq!(
            spec.args(),
            vec![
                "--distribution",
                "Ubuntu-24.04",
                "--user",
                "dev",
                "--cd",
                "~/projects/app",
                "--exec",
                "zsh",
                "-l"
            ]
        );
        assert_eq!(spec.env.get("EDITOR").map(String::as_str), Some("nvim"));
    }

    #[test]
    fn spawn_spec_minimal_profile_uses_defaults() {
        let yaml = base_yaml("  distro: Ubuntu\n");
        let spec = WslSpawnSpec::from_profile(&profile_from_yaml(&yaml), 80, 24).unwrap();
        assert_eq!(spec.args(), vec!["--distribution", "Ubuntu"]);
        assert!(spec.shell.is_none());
        assert!(spec.username.is_none());
        assert!(spec.cwd.is_none());
    }

    #[test]
    fn spawn_spec_explicit_program_and_args() {
        let yaml = base_yaml("  shell:\n    program: /bin/bash\n    args: [\"-l\", \"-i\"]\n");
        let spec = WslSpawnSpec::from_profile(&profile_from_yaml(&yaml), 80, 24).unwrap();
        assert_eq!(
            spec.args(),
            vec!["--exec", "/bin/bash", "-l", "-i"]
        );
    }

    #[test]
    fn env_is_forwarded_via_wslenv() {
        let yaml = base_yaml("  env:\n    PT_EDITOR: nvim\n    PT_FLAG: \"a b\"\n");
        let spec = WslSpawnSpec::from_profile(&profile_from_yaml(&yaml), 80, 24).unwrap();
        let env = spec.child_env();
        assert_eq!(env.get("PT_EDITOR").map(String::as_str), Some("nvim"));
        let wslenv = env.get("WSLENV").expect("WSLENV composed");
        let entries: Vec<&str> = wslenv.split(':').collect();
        assert!(entries.contains(&"PT_EDITOR"));
        assert!(entries.contains(&"PT_FLAG"));
    }

    #[test]
    fn rejects_injection_and_option_smuggling_in_distro_and_user() {
        for bad in [
            "-d",
            "Ubuntu --user root",
            "Ubuntu;rm -rf /",
            "Ubuntu\nroot",
            "Ubuntu$(id)",
            "Ubuntu/../x",
        ] {
            let yaml = base_yaml(&format!("  distro: \"{}\"\n", bad.replace('\n', "\\n")));
            let profile = profile_from_yaml(&yaml);
            let err = WslSpawnSpec::from_profile(&profile, 80, 24).unwrap_err();
            assert!(
                matches!(err, AdapterError::Config(_)),
                "distro {bad:?} should be rejected, got {err:?}"
            );
        }
        for bad in ["-u", "root;id", "root user"] {
            let yaml = base_yaml(&format!("  username: \"{bad}\"\n"));
            let profile = profile_from_yaml(&yaml);
            let err = WslSpawnSpec::from_profile(&profile, 80, 24).unwrap_err();
            assert!(
                matches!(err, AdapterError::Config(_)),
                "username {bad:?} should be rejected, got {err:?}"
            );
        }
    }

    #[test]
    fn rejects_bad_cwd_shell_and_env_config() {
        for cwd in ["relative/path", "/tmp\\n", "-cd"] {
            let yaml = base_yaml(&format!("  cwd: \"{}\"\n", cwd.replace('\n', "\\n")));
            let profile = profile_from_yaml(&yaml);
            let err = WslSpawnSpec::from_profile(&profile, 80, 24).unwrap_err();
            assert!(matches!(err, AdapterError::Config(_)), "cwd {cwd:?}: {err:?}");
        }
        // Windows paths and absolute WSL paths are accepted (wsl.exe resolves them).
        for cwd in ["/home/dev", "~", "~/x", "C:\\Users\\dev", "c:/work"] {
            let yaml = base_yaml(&format!("  cwd: \"{}\"\n", cwd.replace('\\', "\\\\")));
            let profile = profile_from_yaml(&yaml);
            assert!(
                WslSpawnSpec::from_profile(&profile, 80, 24).is_ok(),
                "cwd {cwd:?} should be accepted"
            );
        }
        // Non-WSL presets are rejected, with a clear config error.
        let yaml = base_yaml("  shell:\n    preset: powershell\n");
        let err = WslSpawnSpec::from_profile(&profile_from_yaml(&yaml), 80, 24).unwrap_err();
        assert!(matches!(err, AdapterError::Config(_)), "{err:?}");

        let yaml = base_yaml("  shell:\n    program: \"bash -lc evil\"\n");
        let err = WslSpawnSpec::from_profile(&profile_from_yaml(&yaml), 80, 24).unwrap_err();
        assert!(matches!(err, AdapterError::Config(_)), "{err:?}");

        let yaml = base_yaml("  env:\n    \"BAD-NAME\": x\n");
        let err = WslSpawnSpec::from_profile(&profile_from_yaml(&yaml), 80, 24).unwrap_err();
        assert!(matches!(err, AdapterError::Config(_)), "{err:?}");

        let yaml = base_yaml("  env:\n    WSLENV: \"PATH\"\n");
        let err = WslSpawnSpec::from_profile(&profile_from_yaml(&yaml), 80, 24).unwrap_err();
        assert!(matches!(err, AdapterError::Config(_)), "{err:?}");

        let yaml = base_yaml("  shell:\n    args: [\"-l\"]\n");
        let err = WslSpawnSpec::from_profile(&profile_from_yaml(&yaml), 80, 24).unwrap_err();
        assert!(matches!(err, AdapterError::Config(_)), "{err:?}");
    }

    #[test]
    fn non_wsl_profile_returns_not_wsl() {
        let yaml = "schema_version: 1\nid: local-x\nkind: terminal\nconnection:\n  type: local\n";
        let profile = profile_from_yaml(yaml);
        let err = WslSpawnSpec::from_profile(&profile, 80, 24).unwrap_err();
        assert!(matches!(err, AdapterError::NotWsl));
    }

    #[test]
    fn error_codes_are_stable() {
        assert_eq!(AdapterError::NotWsl.code(), "wsl_config_error");
        assert_eq!(AdapterError::Config("x".into()).code(), "wsl_config_error");
        assert_eq!(AdapterError::Unavailable("x".into()).code(), "wsl_unavailable");
        assert_eq!(AdapterError::OpenFailed("x".into()).code(), "wsl_open_failed");
        assert_eq!(
            AdapterError::Io(std::io::Error::other("x")).code(),
            "wsl_io_error"
        );
    }
}
