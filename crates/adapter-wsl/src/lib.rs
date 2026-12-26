//! WSL terminal adapter via `wsl.exe` + `portable-pty` (ConPTY) on Windows
//! (docs/05 §5).
//!
//! Implements [`dotterm_session::TerminalIo`] so the Terminal Actor owns all ANSI
//! parsing. Arguments are passed to `wsl.exe` as an argv array built from its
//! existing switches (`--distribution` / `--user` / `--cd` / `--exec`);
//! environment variables are forwarded with `WSLENV`, and path translation is
//! left to `wsl.exe`/`--cd` (no custom path rules). The `wsl.exe` child (and
//! any Windows descendants) is placed in a Job Object configured with
//! `KILL_ON_JOB_CLOSE`, so `close()` or a Core crash leaves no orphaned
//! `wsl.exe` behind.
//!
//! On non-Windows platforms the adapter compiles but reports a clear
//! `Unavailable` error; Profile validation still permits saving WSL Profiles.

mod config;

#[cfg(windows)]
mod job;
#[cfg(windows)]
use job::JobObject;

use std::io;

use async_trait::async_trait;
#[cfg(windows)]
use portable_pty::PtySize;
use dotterm_session::{TerminalIo, TransportStatus};

pub use config::WslSpawnSpec;

#[derive(Debug, thiserror::Error)]
pub enum AdapterError {
    #[error("Profile has no WSL connection")]
    NotWsl,
    #[error("invalid WSL configuration: {0}")]
    Config(String),
    #[error("WSL is unavailable: {0}")]
    Unavailable(String),
    #[error("failed to open WSL session: {0}")]
    OpenFailed(String),
    #[error("WSL I/O error: {0}")]
    Io(#[from] io::Error),
}

impl AdapterError {
    /// Stable RPC error code surfaced by `apps/core` (`session.open`).
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotWsl | Self::Config(_) => "wsl_config_error",
            Self::Unavailable(_) => "wsl_unavailable",
            Self::OpenFailed(_) => "wsl_open_failed",
            Self::Io(_) => "wsl_io_error",
        }
    }
}

/// List installed WSL distributions using `wsl.exe --list --quiet`
/// (docs/05 §5.2). On non-Windows this reports `Unavailable`.
pub fn list_distros() -> Result<Vec<String>, AdapterError> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let output = Command::new("wsl.exe")
            .args(["--list", "--quiet"])
            .env("WSL_UTF8", "1")
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| {
                AdapterError::Unavailable(format!(
                    "cannot run wsl.exe --list --quiet (is WSL installed?): {e}"
                ))
            })?;
        let combined = [output.stdout.as_slice(), output.stderr.as_slice()].concat();
        let text = decode_wsl_output(&combined);
        let distros: Vec<String> = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && is_valid_distro_token(line))
            .map(str::to_string)
            .collect();
        if !output.status.success() {
            return Err(AdapterError::Unavailable(format!(
                "wsl.exe --list --quiet failed ({}): {}",
                output.status,
                first_non_empty(&text).unwrap_or_else(|| "no output".into())
            )));
        }
        if distros.is_empty() && !text.trim().is_empty() {
            // wsl.exe exits 0 but prints a notice when WSL is not enabled or
            // has no distributions installed.
            return Err(AdapterError::Unavailable(format!(
                "no WSL distributions available: {}",
                first_non_empty(&text).unwrap_or_else(|| "unknown reason".into())
            )));
        }
        Ok(distros)
    }
    #[cfg(not(windows))]
    {
        Err(AdapterError::Unavailable(
            "WSL is only available on Windows".into(),
        ))
    }
}

/// Verify that `distro` exists by enumerating distributions with `wsl.exe`
/// (docs/05 §5.2). Blocks; call from `spawn_blocking` in async code.
pub fn ensure_distro_exists(distro: &str) -> Result<(), AdapterError> {
    let distros = list_distros()?;
    if distros.iter().any(|d| d.eq_ignore_ascii_case(distro)) {
        return Ok(());
    }
    let available = if distros.is_empty() {
        "(none)".to_string()
    } else {
        distros.join(", ")
    };
    Err(AdapterError::OpenFailed(format!(
        "WSL distribution '{distro}' not found; available: {available}"
    )))
}

#[cfg_attr(not(windows), allow(dead_code))]
fn is_valid_distro_token(line: &str) -> bool {
    !line.is_empty()
        && line.len() <= 64
        && !line.starts_with('-')
        && line
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

#[cfg_attr(not(windows), allow(dead_code))]
fn first_non_empty(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| line.chars().take(200).collect())
}

/// Decode `wsl.exe --list` output: UTF-8 (with `WSL_UTF8=1` or BOM) or the
/// legacy UTF-16LE encoding.
#[cfg_attr(not(windows), allow(dead_code))]
fn decode_wsl_output(bytes: &[u8]) -> String {
    if !bytes.contains(&0) {
        if let Ok(text) = std::str::from_utf8(bytes) {
            return text.trim_start_matches('\u{feff}').to_string();
        }
    }
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&units)
        .trim_start_matches('\u{feff}')
        .to_string()
}

/// Strip ANSI/VT escape sequences from captured ConPTY startup output.
#[cfg_attr(not(windows), allow(dead_code))]
fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.peek().copied() {
            Some('[') => {
                chars.next();
                // CSI: parameter/intermediate bytes then a final byte 0x40..=0x7e.
                for ch in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&ch) {
                        break;
                    }
                }
            }
            Some(']') => {
                chars.next();
                // OSC: terminated by BEL or ST (ESC \).
                while let Some(ch) = chars.next() {
                    if ch == '\u{07}' {
                        break;
                    }
                    if ch == '\u{1b}' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            Some(other) => {
                chars.next();
                if other == '(' || other == ')' {
                    chars.next();
                }
            }
            None => break,
        }
    }
    out
}

#[cfg_attr(not(windows), allow(dead_code))]
fn decode_startup_output(bytes: &[u8]) -> String {
    let raw = if bytes.iter().filter(|b| **b == 0).count() > bytes.len() / 4 {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    let cleaned = strip_ansi(&raw);
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(300).collect()
}

/// WSL adapter implementing the [`TerminalIo`] contract.
pub struct WslAdapter {
    #[cfg(windows)]
    master: Box<dyn portable_pty::MasterPty + Send>,
    #[cfg(windows)]
    writer: Option<Box<dyn io::Write + Send>>,
    #[cfg(windows)]
    reader_rx: tokio::sync::mpsc::UnboundedReceiver<io::Result<Vec<u8>>>,
    #[cfg(windows)]
    child: Box<dyn portable_pty::Child + Send + Sync>,
    #[cfg(windows)]
    killer: Box<dyn portable_pty::ChildKiller + Send + Sync>,
    /// Set once the child process has been observed exiting; bounds the
    /// trailing-output grace window (ConPTY does not always signal pipe EOF on
    /// process exit).
    #[cfg(windows)]
    exit_grace_until: Option<tokio::time::Instant>,
    /// Windows Job Object (`KILL_ON_JOB_CLOSE`) owning the `wsl.exe` tree.
    #[cfg(windows)]
    job: Option<JobObject>,
    closed: bool,
    status: TransportStatus,
}

impl WslAdapter {
    /// Spawn `wsl.exe` inside a new ConPTY.
    ///
    /// On non-Windows this returns [`AdapterError::Unavailable`].
    pub fn spawn(spec: &WslSpawnSpec) -> Result<Self, AdapterError> {
        #[cfg(not(windows))]
        {
            let _ = spec;
            Err(AdapterError::Unavailable(
                "WSL sessions are only available on Windows".into(),
            ))
        }
        #[cfg(windows)]
        {
            use portable_pty::{native_pty_system, CommandBuilder};
            use std::io::Read;

            let size = PtySize {
                rows: spec.rows,
                cols: spec.cols,
                pixel_width: 0,
                pixel_height: 0,
            };
            let pair = native_pty_system()
                .openpty(size)
                .map_err(|e| AdapterError::OpenFailed(format!("openpty failed: {e}")))?;
            let writer = pair
                .master
                .take_writer()
                .map_err(|e| AdapterError::OpenFailed(format!("PTY writer failed: {e}")))?;
            let mut reader = pair
                .master
                .try_clone_reader()
                .map_err(|e| AdapterError::OpenFailed(format!("PTY reader failed: {e}")))?;
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            std::thread::Builder::new()
                .name("wsl-reader".into())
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
                })
                .map_err(|e| AdapterError::OpenFailed(format!("reader thread failed: {e}")))?;

            let mut cmd = CommandBuilder::new(&spec.program);
            cmd.args(spec.args());
            cmd.env_clear();
            for (k, v) in spec.child_env() {
                cmd.env(k, v);
            }
            let mut child = match pair.slave.spawn_command(cmd) {
                Ok(child) => child,
                Err(e) => {
                    let not_found = e.chain().any(|cause| {
                        cause
                            .downcast_ref::<io::Error>()
                            .map(|io_err| io_err.kind() == io::ErrorKind::NotFound)
                            .unwrap_or(false)
                    });
                    if not_found {
                        return Err(AdapterError::Unavailable(
                            "wsl.exe not found; ensure Windows Subsystem for Linux is installed"
                                .into(),
                        ));
                    }
                    return Err(AdapterError::OpenFailed(format!("failed to start wsl.exe: {e}")));
                }
            };
            let mut killer = child.clone_killer();
            let pid = match child.process_id() {
                Some(pid) => pid,
                None => {
                    let _ = killer.kill();
                    return Err(AdapterError::OpenFailed(
                        "wsl.exe child has no process id; cannot attach Job Object".into(),
                    ));
                }
            };
            let job = match JobObject::new_kill_on_close() {
                Ok(job) => job,
                Err(e) => {
                    let _ = killer.kill();
                    return Err(AdapterError::OpenFailed(format!(
                        "CreateJobObject for wsl.exe failed: {e}"
                    )));
                }
            };
            if let Err(e) = job.assign_pid(pid) {
                let _ = killer.kill();
                return Err(AdapterError::OpenFailed(format!(
                    "AssignProcessToJobObject({pid}) failed: {e}"
                )));
            }
            drop(pair.slave);

            // Short startup probe: `wsl.exe` reports unknown distributions,
            // bad `--cd` paths and missing `--exec` programs by exiting
            // non-zero almost immediately. Surface those as `wsl_open_failed`
            // with the captured message instead of opening a dead session.
            let mut early_exit = None;
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(350);
            loop {
                match child.try_wait() {
                    Ok(Some(exit)) => {
                        early_exit = Some(exit);
                        break;
                    }
                    Ok(None) => {}
                    Err(_) => break,
                }
                if std::time::Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            if let Some(exit) = early_exit {
                if !exit.success() {
                    let mut captured = Vec::new();
                    while let Ok(chunk) = rx.try_recv() {
                        if let Ok(bytes) = chunk {
                            captured.extend_from_slice(&bytes);
                        }
                    }
                    let detail = decode_startup_output(&captured);
                    let _ = killer.kill();
                    let _ = job.terminate(1);
                    drop(writer);
                    let message = if detail.is_empty() {
                        format!(
                            "wsl.exe exited during startup with code {} (distro={:?})",
                            exit.exit_code(),
                            spec.distro
                        )
                    } else {
                        format!(
                            "wsl.exe exited during startup with code {}: {detail}",
                            exit.exit_code()
                        )
                    };
                    return Err(AdapterError::OpenFailed(message));
                }
            }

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
                exit_grace_until: None,
                job: Some(job),
                closed: false,
                status,
            })
        }
    }

    /// Process id of the spawned `wsl.exe`.
    #[cfg(windows)]
    pub fn process_id(&self) -> Option<u32> {
        self.child.process_id()
    }
}

#[async_trait]
impl TerminalIo for WslAdapter {
    async fn read_bytes(&mut self) -> io::Result<Option<Vec<u8>>> {
        #[cfg(windows)]
        {
            if self.closed {
                return Ok(None);
            }
            loop {
                // ConPTY may keep the output pipe open after the child exits,
                // so poll the child status as well as the reader channel.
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
        #[cfg(not(windows))]
        {
            Ok(None)
        }
    }

    async fn write_bytes(&mut self, data: &[u8]) -> io::Result<()> {
        #[cfg(windows)]
        {
            use std::io::Write;
            if self.closed {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "WSL session is closed"));
            }
            let writer = self.writer.as_mut().ok_or_else(|| {
                io::Error::new(io::ErrorKind::BrokenPipe, "WSL PTY writer unavailable")
            })?;
            writer.write_all(data)?;
            writer.flush()
        }
        #[cfg(not(windows))]
        {
            let _ = data;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "WSL sessions are only available on Windows",
            ))
        }
    }

    async fn resize(
        &mut self,
        cols: u16,
        rows: u16,
        pixel_width: u16,
        pixel_height: u16,
    ) -> io::Result<()> {
        #[cfg(windows)]
        {
            if self.closed {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "WSL session is closed"));
            }
            self.master
                .resize(PtySize {
                    rows: rows.max(1),
                    cols: cols.max(1),
                    pixel_width,
                    pixel_height,
                })
                .map_err(io::Error::other)
        }
        #[cfg(not(windows))]
        {
            let _ = (cols, rows, pixel_width, pixel_height);
            Ok(())
        }
    }

    async fn close(&mut self) -> io::Result<()> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        self.status = TransportStatus::Closed;
        #[cfg(windows)]
        {
            // Dropping the writer delivers EOF to the slave end.
            drop(self.writer.take());
            match self.killer.kill() {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::InvalidInput
                    || e.kind() == io::ErrorKind::NotFound =>
                {
                    // Child already exited.
                }
                Err(e) => tracing::debug!(error = %e, "wsl.exe kill returned an error"),
            }
            // Tear down the whole job (`wsl.exe` + Windows descendants) and
            // close the handle (KILL_ON_JOB_CLOSE as a second guarantee).
            if let Some(job) = self.job.take() {
                if let Err(e) = job.terminate(1) {
                    tracing::debug!(error = %e, "TerminateJobObject(wsl.exe) returned an error");
                }
            }
        }
        Ok(())
    }

    fn status(&self) -> TransportStatus {
        self.status
    }
}

impl Drop for WslAdapter {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            drop(self.writer.take());
            let _ = self.killer.kill();
            // `job` is dropped after this, closing the handle and triggering
            // KILL_ON_JOB_CLOSE for any remaining member process.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn decode_wsl_output_handles_utf16le_and_utf8() {
        let utf16: Vec<u8> = "Ubuntu-24.04\r\n"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert_eq!(decode_wsl_output(&utf16).trim(), "Ubuntu-24.04");
        assert_eq!(
            decode_wsl_output(b"Ubuntu-24.04\r\nDebian\r\n").trim(),
            "Ubuntu-24.04\r\nDebian"
        );
    }

    #[test]
    fn startup_output_is_sanitized() {
        let raw = b"\x1b[31mThere is no distribution with the supplied name.\x1b[0m\r\n";
        let decoded = decode_startup_output(raw);
        assert_eq!(
            decoded,
            "There is no distribution with the supplied name."
        );
    }

    #[test]
    fn distro_token_filter_rejects_notice_lines() {
        assert!(is_valid_distro_token("Ubuntu-24.04"));
        assert!(!is_valid_distro_token("-flag"));
        assert!(!is_valid_distro_token("Windows Subsystem for Linux has no installed distributions."));
    }

    #[cfg(not(windows))]
    #[test]
    fn non_windows_adapter_and_distro_listing_are_unavailable() {
        let err = list_distros().unwrap_err();
        assert!(matches!(err, AdapterError::Unavailable(_)));
        assert_eq!(err.code(), "wsl_unavailable");
        let spec = WslSpawnSpec {
            program: "wsl.exe".into(),
            distro: Some("Ubuntu".into()),
            username: None,
            cwd: None,
            shell: None,
            shell_args: vec![],
            env: Default::default(),
            cols: 80,
            rows: 24,
        };
        let err = WslAdapter::spawn(&spec).err().expect("non-windows spawn must fail");
        assert_eq!(err.code(), "wsl_unavailable");
    }

    #[cfg(windows)]
    fn test_spec() -> WslSpawnSpec {
        let yaml = "schema_version: 1\nid: wsl-adapter-test\nkind: terminal\nconnection:\n  type: wsl\n  distro: Ubuntu-24.04\n  username: root\n  shell:\n    program: bash\n    args: [\"-l\"]\n  env:\n    PT_WSL_ADAPTER_ENV: adapter-env-ok\n";
        let parsed = dotterm_profile::parse::parse(yaml, dotterm_profile::Format::Yaml, "wsl-adapter-test.yaml").unwrap();
        let profile = dotterm_profile::from_value(parsed.value).unwrap();
        WslSpawnSpec::from_profile(&profile, 80, 24).unwrap()
    }

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "requires a real WSL distribution (Ubuntu-24.04); run scripts/runtime/run-wsl-e2e.sh"]
    async fn wsl_spawn_write_read_resize_close_and_cleanup() {
        let mut spec = test_spec();
        let distro = std::env::var("PT_WSL_TEST_DISTRO").unwrap_or_else(|_| "Ubuntu-24.04".into());
        spec.distro = Some(distro);
        let mut adapter = WslAdapter::spawn(&spec).expect("spawn wsl.exe in ConPTY");
        assert_eq!(adapter.status(), TransportStatus::Connected);
        let pid = adapter.process_id().expect("wsl.exe pid");
        assert!(win_process_exists(pid));

        adapter
            .write_bytes(b"echo \"WSL_ADAPTER_OK $PT_WSL_ADAPTER_ENV\"; uname -s\r")
            .await
            .unwrap();
        let mut output = Vec::new();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
        while tokio::time::Instant::now() < deadline
            && !(String::from_utf8_lossy(&output).contains("WSL_ADAPTER_OK adapter-env-ok")
                && String::from_utf8_lossy(&output).contains("Linux"))
        {
            let Ok(Ok(Some(chunk))) = tokio::time::timeout_at(deadline, adapter.read_bytes()).await
            else {
                break;
            };
            if chunk.windows(4).any(|w| w == b"\x1b[6n") {
                // ConPTY cursor-position query; answer like a terminal would.
                adapter.write_bytes(b"\x1b[1;1R").await.unwrap();
                adapter
                    .write_bytes(b"echo \"WSL_ADAPTER_OK $PT_WSL_ADAPTER_ENV\"; uname -s\r")
                    .await
                    .unwrap();
            }
            output.extend_from_slice(&chunk);
        }
        let text = String::from_utf8_lossy(&output).into_owned();
        assert!(
            text.contains("WSL_ADAPTER_OK adapter-env-ok"),
            "env not forwarded / output missing: {text:?}"
        );
        assert!(text.contains("Linux"), "uname output missing: {text:?}");

        adapter.resize(132, 43, 0, 0).await.unwrap();
        adapter.write_bytes(b"stty size\r").await.unwrap();
        let mut resized = Vec::new();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        while tokio::time::Instant::now() < deadline
            && !String::from_utf8_lossy(&resized).contains("43 132")
        {
            let Ok(Ok(Some(chunk))) = tokio::time::timeout_at(deadline, adapter.read_bytes()).await
            else {
                break;
            };
            if chunk.windows(4).any(|w| w == b"\x1b[6n") {
                adapter.write_bytes(b"\x1b[1;1R").await.unwrap();
                adapter.write_bytes(b"stty size\r").await.unwrap();
            }
            resized.extend_from_slice(&chunk);
        }
        assert!(
            String::from_utf8_lossy(&resized).contains("43 132"),
            "resize not applied: {:?}",
            String::from_utf8_lossy(&resized)
        );

        adapter.close().await.unwrap();
        adapter.close().await.unwrap(); // idempotent
        assert_eq!(adapter.status(), TransportStatus::Closed);
        assert!(
            wait_win_process_gone(pid, std::time::Duration::from_secs(5)).await,
            "wsl.exe pid {pid} survived close()"
        );

        // Drop without close(): closing the Job Object also kills wsl.exe.
        let adapter2 = WslAdapter::spawn(&spec).expect("spawn second wsl.exe");
        let pid2 = adapter2.process_id().expect("wsl.exe pid");
        assert!(win_process_exists(pid2));
        drop(adapter2);
        assert!(
            wait_win_process_gone(pid2, std::time::Duration::from_secs(5)).await,
            "wsl.exe pid {pid2} survived adapter drop"
        );
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires a real WSL distribution (Ubuntu-24.04); run scripts/runtime/run-wsl-e2e.sh"]
    fn unknown_distro_is_reported_by_ensure_distro_exists() {
        let err = ensure_distro_exists("PtNoSuchDistro-xyz").unwrap_err();
        assert!(
            matches!(err, AdapterError::OpenFailed(_) | AdapterError::Unavailable(_)),
            "unexpected error: {err:?}"
        );
    }
}
