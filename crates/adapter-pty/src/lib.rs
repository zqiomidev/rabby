//! Local PTY adapter via `portable-pty` (Windows ConPTY / Unix forkpty).
//!
//! Implements [`rabby_session::TerminalIo`] so the Terminal Actor owns all ANSI parsing.
//! A dedicated background thread reads the master handle; `close()` is idempotent
//! and kills the child process tree via `ChildKiller`.

use std::{
    collections::BTreeMap,
    env as std_env,
    io::{self, Read, Write},
    path::PathBuf,
};

use async_trait::async_trait;
use portable_pty::{native_pty_system, Child, ChildKiller, CommandBuilder, PtySize};
use rabby_profile::{ConnectionConfig, Profile, ShellConfig, ShellPreset};
use rabby_session::{TerminalIo, TransportStatus};
use tokio::sync::mpsc;

#[cfg(windows)]
mod job;
#[cfg(windows)]
use job::JobObject;

#[derive(Debug, thiserror::Error)]
pub enum AdapterError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("PTY error: {0}")]
    Pty(#[from] anyhow::Error),
    #[error("working directory '{0}' does not exist")]
    InvalidCwd(PathBuf),
    #[error("cannot determine shell executable: {0}")]
    ShellNotFound(String),
    #[error("Profile has no local connection")]
    NotLocal,
}

/// Environment keys forwarded by default (whitelist, docs/05 §4.2).
const ENV_WHITELIST: &[&str] = &[
    "PATH",
    "HOME",
    "USERPROFILE",
    "USER",
    "USERNAME",
    "TEMP",
    "TMP",
    "TMPDIR",
    "SYSTEMROOT",
    "COMSPEC",
    "LANG",
    "LC_ALL",
    "TERM",
    "SHELL",
    "APPDATA",
    "LOCALAPPDATA",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "XDG_RUNTIME_DIR",
];

/// Resolved arguments for spawning a local PTY shell.
#[derive(Debug, Clone)]
pub struct PtySpawnSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: BTreeMap<String, String>,
    pub cols: u16,
    pub rows: u16,
}

impl PtySpawnSpec {
    /// Derive spawn parameters from a resolved `kind: terminal` local Profile.
    pub fn from_profile(profile: &Profile, cols: u16, rows: u16) -> Result<Self, AdapterError> {
        Self::from_profile_with_cwd(profile, cols, rows, None)
    }

    /// Like [`Self::from_profile`], but optionally overrides the working
    /// directory for this spawn (Shell integration folder launches).
    pub fn from_profile_with_cwd(
        profile: &Profile,
        cols: u16,
        rows: u16,
        cwd_override: Option<&str>,
    ) -> Result<Self, AdapterError> {
        let (shell, cwd, extra_env) = match &profile.connection {
            Some(ConnectionConfig::Local { shell, cwd, env, .. }) => {
                (shell.clone(), cwd.clone(), env.clone())
            }
            Some(_) => return Err(AdapterError::NotLocal),
            None => (None, None, BTreeMap::new()),
        };
        let terminal = profile.terminal.clone().unwrap_or_default();
        let cwd_str = cwd_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or(cwd)
            .or(terminal.cwd);
        let mut env = build_env();
        for (k, v) in terminal.env {
            env.insert(k, v);
        }
        for (k, v) in extra_env {
            env.insert(k, v);
        }
        let (program, args) = resolve_shell(shell.as_ref())?;
        Ok(Self {
            program,
            args,
            cwd: resolve_cwd(cwd_str.as_deref())?,
            env,
            cols: cols.max(1),
            rows: rows.max(1),
        })
    }
}

/// Resolve a Shell preset / explicit program into executable + default args.
pub fn resolve_shell(config: Option<&ShellConfig>) -> Result<(String, Vec<String>), AdapterError> {
    match config {
        Some(ShellConfig {
            program: Some(program),
            args,
            ..
        }) if !program.trim().is_empty() => Ok((program.clone(), args.clone())),
        Some(ShellConfig {
            preset: Some(preset),
            args,
            ..
        }) => {
            let (program, mut defaults) = resolve_preset(*preset)?;
            defaults.extend(args.iter().cloned());
            Ok((program, defaults))
        }
        Some(ShellConfig { args, .. }) => {
            let (program, mut defaults) = resolve_preset(ShellPreset::Auto)?;
            defaults.extend(args.iter().cloned());
            Ok((program, defaults))
        }
        None => resolve_preset(ShellPreset::Auto),
    }
}

/// Map a [`ShellPreset`] to program + default arguments.
pub fn resolve_preset(preset: ShellPreset) -> Result<(String, Vec<String>), AdapterError> {
    let (program, args): (String, Vec<String>) = match preset {
        ShellPreset::Auto => {
            #[cfg(windows)]
            {
                ("powershell.exe".into(), vec!["-NoLogo".into()])
            }
            #[cfg(not(windows))]
            {
                if std::path::Path::new("/bin/bash").exists() {
                    ("/bin/bash".into(), vec![])
                } else {
                    ("sh".into(), vec![])
                }
            }
        }
        ShellPreset::Powershell => {
            #[cfg(windows)]
            {
                ("powershell.exe".into(), vec!["-NoLogo".into()])
            }
            #[cfg(not(windows))]
            {
                ("powershell".into(), vec!["-NoLogo".into()])
            }
        }
        ShellPreset::Pwsh => (pwsh_program(), vec!["-NoLogo".into()]),
        ShellPreset::Bash => {
            #[cfg(windows)]
            {
                (git_bash_path()?, vec!["--login".into(), "-i".into()])
            }
            #[cfg(not(windows))]
            {
                ("bash".into(), vec![])
            }
        }
        ShellPreset::GitBash => {
            #[cfg(windows)]
            {
                (git_bash_path()?, vec!["--login".into(), "-i".into()])
            }
            #[cfg(not(windows))]
            {
                ("bash".into(), vec![])
            }
        }
        ShellPreset::Zsh => ("zsh".into(), vec![]),
        ShellPreset::Fish => ("fish".into(), vec![]),
        ShellPreset::Cmd => ("cmd.exe".into(), vec![]),
    };
    Ok((program, args))
}

/// PowerShell 7 executable: prefer the canonical installation path on
/// Windows (so a non-PATH install still launches `pwsh.exe`), otherwise the
/// command name resolved through PATH. PowerShell 5.1 (`powershell.exe`) and
/// PowerShell 7 (`pwsh.exe`) stay distinct programs.
fn pwsh_program() -> String {
    #[cfg(windows)]
    {
        for root in [
            std_env::var("ProgramFiles").ok(),
            std_env::var("ProgramFiles(x86)").ok(),
            Some(r"C:\Program Files".to_string()),
        ]
        .into_iter()
        .flatten()
        {
            let candidate = PathBuf::from(root)
                .join("PowerShell")
                .join("7")
                .join("pwsh.exe");
            if candidate.is_file() {
                return candidate.to_string_lossy().into_owned();
            }
        }
        "pwsh.exe".into()
    }
    #[cfg(not(windows))]
    {
        "pwsh".into()
    }
}

#[cfg(windows)]
fn git_bash_path() -> Result<String, AdapterError> {
    let candidates = [
        std_env::var("ProgramFiles")
            .ok()
            .map(|p| PathBuf::from(p).join("Git").join("bin").join("bash.exe")),
        std_env::var("ProgramFiles(x86)")
            .ok()
            .map(|p| PathBuf::from(p).join("Git").join("bin").join("bash.exe")),
        Some(PathBuf::from(r"C:\Program Files\Git\bin\bash.exe")),
    ];
    for path in candidates.into_iter().flatten() {
        if path.is_file() {
            return Ok(path.to_string_lossy().into_owned());
        }
    }
    Err(AdapterError::ShellNotFound(
        "Git Bash (bash.exe) not found in Program Files".into(),
    ))
}

/// Build a whitelisted environment from the current process.
pub fn build_env() -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for key in ENV_WHITELIST {
        if let Ok(value) = std_env::var(key) {
            env.insert((*key).to_string(), value);
        }
    }
    env
}

/// Resolve `~`, relative and absolute working directories; error if missing.
/// An omitted cwd defaults to the user home directory (`HOME`, then
/// `USERPROFILE`), never the Core/GUI process startup directory.
pub fn resolve_cwd(cwd: Option<&str>) -> Result<PathBuf, AdapterError> {
    let path = match cwd {
        None => home_dir()
            .or_else(|| std_env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from(".")),
        Some("~") => home_dir().unwrap_or_else(|| PathBuf::from(".")),
        Some(s) if s.starts_with("~/") || s.starts_with("~\\") => {
            let rest = &s[2..];
            home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(rest)
        }
        Some(s) => PathBuf::from(s),
    };
    if !path.is_dir() {
        return Err(AdapterError::InvalidCwd(path));
    }
    Ok(path)
}

fn home_dir() -> Option<PathBuf> {
    std_env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .or_else(|| std_env::var_os("USERPROFILE").filter(|value| !value.is_empty()))
        .map(PathBuf::from)
}

/// Local PTY adapter implementing the `TerminalIo` contract.
pub struct LocalPtyAdapter {
    master: Box<dyn portable_pty::MasterPty + Send>,
    writer: Option<Box<dyn Write + Send>>,
    reader_rx: mpsc::UnboundedReceiver<io::Result<Vec<u8>>>,
    child: Box<dyn Child + Send + Sync>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    closed: bool,
    status: TransportStatus,
    /// Set once the child process has been observed exiting; used to bound the
    /// trailing-output grace window (ConPTY does not always signal pipe EOF on
    /// process exit).
    exit_grace_until: Option<tokio::time::Instant>,
    /// Windows Job Object (`KILL_ON_JOB_CLOSE`) owning the child process tree.
    #[cfg(windows)]
    job: Option<JobObject>,
}

impl LocalPtyAdapter {
    /// Spawn a shell in a new local PTY.
    pub fn spawn(spec: &PtySpawnSpec) -> Result<Self, AdapterError> {
        let size = PtySize {
            rows: spec.rows,
            cols: spec.cols,
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = native_pty_system().openpty(size)?;
        let writer = pair.master.take_writer()?;
        let mut reader = pair.master.try_clone_reader()?;
        let (tx, rx) = mpsc::unbounded_channel();
        // Dedicated background thread reading the master handle.
        std::thread::Builder::new()
            .name("pty-reader".into())
            .spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            if tx.send(Ok(buf[..n].to_vec())).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            let _ = tx.send(Err(e));
                            break;
                        }
                    }
                }
            })?;

        let mut cmd = CommandBuilder::new(&spec.program);
        cmd.args(&spec.args);
        cmd.cwd(&spec.cwd);
        cmd.env_clear();
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        let mut child = pair.slave.spawn_command(cmd)?;
        #[cfg(windows)]
        let mut killer = child.clone_killer();
        #[cfg(not(windows))]
        let killer = child.clone_killer();
        // Put the child (and every descendant it later spawns) into a Job
        // Object configured with KILL_ON_JOB_CLOSE so an abnormal Core exit
        // cannot leave orphaned shell/ConPTY/WSL processes behind.
        #[cfg(windows)]
        let job = {
            let pid = child.process_id().ok_or_else(|| {
                AdapterError::Pty(anyhow::anyhow!(
                    "PTY child has no process id; cannot attach Job Object"
                ))
            })?;
            let job = JobObject::new_kill_on_close().map_err(|e| {
                AdapterError::Pty(anyhow::anyhow!("CreateJobObject failed: {e}"))
            })?;
            if let Err(e) = job.assign_pid(pid) {
                let _ = killer.kill();
                return Err(AdapterError::Pty(anyhow::anyhow!(
                    "AssignProcessToJobObject({pid}) failed: {e}"
                )));
            }
            Some(job)
        };
        drop(pair.slave);

        let status = match child.try_wait() {
            Ok(Some(_)) => TransportStatus::Closed,
            _ => TransportStatus::Connected,
        };
        Ok(Self {
            master: pair.master,
            writer: Some(writer),
            reader_rx: rx,
            child,
            killer,
            closed: false,
            status,
            exit_grace_until: None,
            #[cfg(windows)]
            job,
        })
    }

    /// Check whether the child process has exited (non-blocking).
    pub fn try_wait(&mut self) -> io::Result<Option<portable_pty::ExitStatus>> {
        self.child.try_wait()
    }

    /// Process id of the spawned shell.
    pub fn process_id(&self) -> Option<u32> {
        self.child.process_id()
    }
}

#[async_trait]
impl TerminalIo for LocalPtyAdapter {
    async fn read_bytes(&mut self) -> io::Result<Option<Vec<u8>>> {
        if self.closed {
            return Ok(None);
        }
        loop {
            // ConPTY may keep the output pipe open after the child exits, so
            // poll the child status as well as the reader channel.
            if self.exit_grace_until.is_none() && matches!(self.child.try_wait(), Ok(Some(_))) {
                self.status = TransportStatus::Closed;
                self.exit_grace_until =
                    Some(tokio::time::Instant::now() + std::time::Duration::from_millis(80));
            }
            if let Some(deadline) = self.exit_grace_until {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                match tokio::time::timeout(remaining, self.reader_rx.recv()).await {
                    Ok(Some(Ok(bytes))) if !bytes.is_empty() => return Ok(Some(bytes)),
                    Ok(Some(Ok(_))) => continue,
                    Ok(Some(Err(e))) => {
                        self.status = TransportStatus::Closed;
                        return Err(e);
                    }
                    Ok(None) | Err(_) => {
                        self.status = TransportStatus::Closed;
                        return Ok(None);
                    }
                }
            }
            tokio::select! {
                msg = self.reader_rx.recv() => match msg {
                    Some(Ok(bytes)) if !bytes.is_empty() => return Ok(Some(bytes)),
                    Some(Ok(_)) => continue,
                    Some(Err(e)) => {
                        self.status = TransportStatus::Closed;
                        return Err(e);
                    }
                    None => {
                        self.status = TransportStatus::Closed;
                        return Ok(None);
                    }
                },
                _ = tokio::time::sleep(std::time::Duration::from_millis(50)) => continue,
            }
        }
    }

    async fn write_bytes(&mut self, data: &[u8]) -> io::Result<()> {
        if self.closed {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "PTY is closed"));
        }
        let writer = self
            .writer
            .as_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "PTY writer unavailable"))?;
        writer.write_all(data)?;
        writer.flush()
    }

    async fn resize(
        &mut self,
        cols: u16,
        rows: u16,
        pixel_width: u16,
        pixel_height: u16,
    ) -> io::Result<()> {
        self.master
            .resize(PtySize {
                rows: rows.max(1),
                cols: cols.max(1),
                pixel_width,
                pixel_height,
            })
            .map_err(io::Error::other)
    }

    async fn close(&mut self) -> io::Result<()> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        self.status = TransportStatus::Closed;
        // Dropping the writer delivers EOF to the slave end.
        drop(self.writer.take());
        match self.killer.kill() {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::InvalidInput
                || e.kind() == io::ErrorKind::NotFound =>
            {
                // Child already exited.
            }
            Err(e) => tracing::debug!(error = %e, "PTY child kill returned an error"),
        }
        // Tear down the whole job (child + descendants) and close the handle.
        #[cfg(windows)]
        if let Some(job) = self.job.take() {
            if let Err(e) = job.terminate(1) {
                tracing::debug!(error = %e, "TerminateJobObject returned an error");
            }
        }
        Ok(())
    }

    fn status(&self) -> TransportStatus {
        self.status
    }
}

impl Drop for LocalPtyAdapter {
    fn drop(&mut self) {
        drop(self.writer.take());
        let _ = self.killer.kill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_preset_resolution() {
        assert!(resolve_shell(None).is_ok());
        let (program, args) = resolve_shell(Some(&ShellConfig {
            preset: Some(ShellPreset::Pwsh),
            ..Default::default()
        }))
        .unwrap();
        #[cfg(windows)]
        assert!(program.to_ascii_lowercase().ends_with("pwsh.exe"), "{program}");
        #[cfg(not(windows))]
        assert_eq!(program, "pwsh");
        assert_eq!(args, vec!["-NoLogo".to_string()]);
        let (program, args) = resolve_shell(Some(&ShellConfig {
            preset: Some(ShellPreset::Pwsh),
            program: None,
            args: vec!["-NoProfile".into()],
        }))
        .unwrap();
        #[cfg(windows)]
        assert!(program.to_ascii_lowercase().ends_with("pwsh.exe"), "{program}");
        #[cfg(not(windows))]
        assert_eq!(program, "pwsh");
        assert!(args.contains(&"-NoLogo".to_string()));
        assert!(args.contains(&"-NoProfile".to_string()));

        let (program, args) = resolve_shell(Some(&ShellConfig {
            preset: None,
            program: Some("/usr/bin/fish".into()),
            args: vec!["--interactive".into()],
        }))
        .unwrap();
        assert_eq!(program, "/usr/bin/fish");
        assert_eq!(args, vec!["--interactive".to_string()]);

        assert_eq!(resolve_preset(ShellPreset::Cmd).unwrap().0, "cmd.exe");
        assert_eq!(resolve_preset(ShellPreset::Zsh).unwrap().0, "zsh");
        assert_eq!(resolve_preset(ShellPreset::Fish).unwrap().0, "fish");
    }

    #[test]
    fn cwd_resolution_defaults_to_home_and_preserves_explicit_paths() {
        let home = home_dir().expect("HOME/USERPROFILE must be set for cwd tests");
        assert_eq!(resolve_cwd(None).unwrap(), home);
        assert_eq!(resolve_cwd(Some("~")).unwrap(), home);
        assert_eq!(resolve_cwd(Some("~/")).unwrap(), home);
        assert!(matches!(
            resolve_cwd(Some("~/definitely-missing-rabby-cwd-test")),
            Err(AdapterError::InvalidCwd(_))
        ));
        assert!(matches!(
            resolve_cwd(Some("/definitely/does/not/exist/pt-test")),
            Err(AdapterError::InvalidCwd(_))
        ));
    }

    #[test]
    fn env_whitelist_contains_system_keys() {
        let env = build_env();
        #[cfg(windows)]
        {
            assert!(env.contains_key("SYSTEMROOT"));
            assert!(env.contains_key("PATH"));
        }
        #[cfg(unix)]
        {
            assert!(env.contains_key("PATH"));
        }
    }

    #[test]
    fn spawn_spec_from_local_yaml_profile() {
        let yaml = r#"
schema_version: 1
id: local-test
kind: terminal
connection:
  type: local
  shell:
    preset: auto
    args: ["-NoProfile"]
  cwd: "~"
  env:
    PT_TEST_VAR: "yes"
terminal:
  scrollback_lines: 5000
"#;
        let parsed = rabby_profile::parse::parse(yaml, rabby_profile::Format::Yaml, "local-test.yaml").unwrap();
        let p = rabby_profile::from_value(parsed.value).unwrap();
        let spec = PtySpawnSpec::from_profile(&p, 100, 30).unwrap();
        assert_eq!(spec.cols, 100);
        assert_eq!(spec.rows, 30);
        assert_eq!(spec.cwd, home_dir().unwrap());
        assert_eq!(spec.env.get("PT_TEST_VAR").map(String::as_str), Some("yes"));
        assert!(spec.args.contains(&"-NoProfile".to_string()));

        // Profile without an explicit cwd also defaults to the user home.
        let no_cwd = yaml.replace("  cwd: \"~\"\n", "");
        let parsed = rabby_profile::parse::parse(&no_cwd, rabby_profile::Format::Yaml, "local-no-cwd.yaml").unwrap();
        let no_cwd_profile = rabby_profile::from_value(parsed.value).unwrap();
        let spec = PtySpawnSpec::from_profile(&no_cwd_profile, 80, 24).unwrap();
        assert_eq!(spec.cwd, home_dir().unwrap());

        // Folder-launch override wins over the profile's configured cwd.
        let override_dir = std::env::temp_dir().join(format!(
            "rabby-pty-cwd-override-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&override_dir).unwrap();
        let override_str = override_dir.to_string_lossy().to_string();
        let spec = PtySpawnSpec::from_profile_with_cwd(&p, 80, 24, Some(&override_str)).unwrap();
        assert_eq!(spec.cwd, override_dir);
        let _ = std::fs::remove_dir_all(&override_dir);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn conpty_spawn_write_read_resize_close() {
        let spec = PtySpawnSpec {
            program: "cmd.exe".into(),
            args: vec![],
            cwd: resolve_cwd(None).unwrap(),
            env: build_env(),
            cols: 80,
            rows: 24,
        };
        let mut adapter = LocalPtyAdapter::spawn(&spec).unwrap();
        assert_eq!(adapter.status(), TransportStatus::Connected);
        assert!(adapter.process_id().is_some());
        adapter.write_bytes(b"echo conpty-ok\r\n").await.unwrap();
        adapter.resize(100, 30, 0, 0).await.unwrap();
        let mut output = Vec::new();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline
            && !String::from_utf8_lossy(&output).contains("conpty-ok")
        {
            let Ok(Ok(Some(chunk))) = tokio::time::timeout_at(deadline, adapter.read_bytes()).await
            else {
                break;
            };
            if chunk.windows(4).any(|w| w == b"\x1b[6n") {
                adapter.write_bytes(b"\x1b[1;1R").await.unwrap();
                adapter.write_bytes(b"echo conpty-ok\r\n").await.unwrap();
            }
            output.extend_from_slice(&chunk);
        }
        assert!(
            String::from_utf8_lossy(&output).contains("conpty-ok"),
            "unexpected PTY output: {}",
            String::from_utf8_lossy(&output)
        );
        adapter.close().await.unwrap();
        adapter.close().await.unwrap(); // idempotent
        assert_eq!(adapter.status(), TransportStatus::Closed);
    }

    #[cfg(windows)]
    fn win_process_exists(pid: u32) -> bool {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        const STILL_ACTIVE: u32 = 259;
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let mut code: u32 = 0;
            let ok = GetExitCodeProcess(handle, &mut code);
            CloseHandle(handle);
            ok != 0 && code == STILL_ACTIVE
        }
    }

    #[cfg(windows)]
    async fn wait_win_process_gone(pid: u32, timeout: std::time::Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        while tokio::time::Instant::now() < deadline {
            if !win_process_exists(pid) {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        !win_process_exists(pid)
    }

    #[cfg(windows)]
    fn cmd_spec() -> PtySpawnSpec {
        PtySpawnSpec {
            program: "cmd.exe".into(),
            args: vec![],
            cwd: resolve_cwd(None).unwrap(),
            env: build_env(),
            cols: 80,
            rows: 24,
        }
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn job_object_kills_pty_child_when_adapter_is_dropped_without_close() {
        let adapter = LocalPtyAdapter::spawn(&cmd_spec()).unwrap();
        let pid = adapter.process_id().expect("cmd.exe pid");
        assert!(win_process_exists(pid));
        // Dropping the adapter closes the Job Object handle; KILL_ON_JOB_CLOSE
        // makes the OS terminate the PTY child even without close().
        drop(adapter);
        assert!(
            wait_win_process_gone(pid, std::time::Duration::from_secs(5)).await,
            "PTY child {pid} survived adapter drop"
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn close_kills_pty_child_via_job_object() {
        let mut adapter = LocalPtyAdapter::spawn(&cmd_spec()).unwrap();
        let pid = adapter.process_id().expect("cmd.exe pid");
        adapter.close().await.unwrap();
        assert!(adapter.is_closed_for_test());
        assert!(
            wait_win_process_gone(pid, std::time::Duration::from_secs(5)).await,
            "PTY child {pid} survived close()"
        );
    }

    #[cfg(windows)]
    impl LocalPtyAdapter {
        fn is_closed_for_test(&self) -> bool {
            self.closed
        }
    }
}
