//! Auto-start the local Core daemon when the GUI starts or reconnects and Core
//! is not running (`docs/02` §2.2).
//!
//! Core is spawned detached without a console window and with null stdio; it
//! keeps running after the GUI exits. Core's own single-instance lock makes
//! concurrent launches harmless. Only the GUI (and plain CLI commands) use
//! this; MCP Server never launches Core.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Environment override pointing at the `core` executable.
pub const CORE_ENV: &str = rabby_brand::ENV_CORE;
/// Minimum delay between two launch attempts from one client.
pub const LAUNCH_COOLDOWN: Duration = Duration::from_secs(5);

/// Name of the Core binary on this platform.
pub const fn core_file_name() -> &'static str {
    if cfg!(windows) {
        rabby_brand::DAEMON_BIN_EXE
    } else {
        rabby_brand::DAEMON_BIN
    }
}

/// Candidate Core binary locations in priority order.
///
/// 1. `RABBY_CORE`
/// 2. `<dir of current exe>/core(.exe)`
/// 3. `<parent of current exe dir>/core(.exe)`
/// 4. `<workspace>/target/{debug,release}/core(.exe)` derived from the crate
///    manifest directory (development builds).
pub fn candidate_core_paths(
    env_override: Option<&str>,
    exe_dir: Option<&Path>,
    manifest_dir: Option<&Path>,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut push = |path: PathBuf| {
        if !path.as_os_str().is_empty() && !out.contains(&path) {
            out.push(path);
        }
    };
    if let Some(value) = env_override.map(str::trim).filter(|v| !v.is_empty()) {
        push(PathBuf::from(value));
    }
    let name = core_file_name();
    if let Some(dir) = exe_dir {
        push(dir.join(name));
        if let Some(parent) = dir.parent() {
            push(parent.join(name));
        }
    }
    if let Some(manifest) = manifest_dir {
        // apps/gui -> workspace root
        if let Some(workspace) = manifest.parent().and_then(|p| p.parent()) {
            push(workspace.join("target").join("debug").join(name));
            push(workspace.join("target").join("release").join(name));
        }
    }
    out
}

/// Resolve the Core binary for this process, preferring an existing file.
pub fn resolve_core_binary() -> Option<PathBuf> {
    let env_override = std::env::var(CORE_ENV).ok();
    let exe = std::env::current_exe().ok();
    let exe_dir = exe.as_deref().and_then(Path::parent);
    let manifest_dir = option_env!("CARGO_MANIFEST_DIR").map(Path::new);
    let candidates = candidate_core_paths(env_override.as_deref(), exe_dir, manifest_dir);
    candidates.into_iter().find(|p| p.is_file())
}

/// Spawn Core detached in the background. Returns the child PID.
///
/// The child is not waited on and inherits no console window; the returned
/// handle is dropped so Core keeps running when the GUI exits.
pub fn spawn_core_detached(bin: &Path, socket: &str) -> std::io::Result<u32> {
    let mut cmd = Command::new(bin);
    cmd.arg("--socket")
        .arg(socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console window for the console subsystem binary.
        // CREATE_NEW_PROCESS_GROUP: detach from the GUI's console control.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // New session so the daemon survives the parent's terminal/session.
        unsafe {
            cmd.pre_exec(|| {
                libc_setsid();
                Ok(())
            });
        }
    }
    let child = cmd.spawn()?;
    let pid = child.id();
    // Dropping a `Child` does not kill the process on any supported platform.
    drop(child);
    Ok(pid)
}

#[cfg(unix)]
fn libc_setsid() {
    extern "C" {
        fn setsid() -> i32;
    }
    unsafe {
        let _ = setsid();
    }
}

/// Throttles launch attempts so a missing/broken Core binary is not re-spawned
/// on every reconnect tick.
#[derive(Debug, Clone, Default)]
pub struct LaunchThrottle {
    last_attempt: Option<Instant>,
}

impl LaunchThrottle {
    pub fn should_launch(&self, now: Instant) -> bool {
        match self.last_attempt {
            None => true,
            Some(last) => now.saturating_duration_since(last) >= LAUNCH_COOLDOWN,
        }
    }

    pub fn mark(&mut self, now: Instant) {
        self.last_attempt = Some(now);
    }
}

/// Result of one auto-launch attempt (for status text/tests).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchAttempt {
    /// Core was spawned (PID).
    Spawned(u32),
    /// Throttled: an attempt happened recently.
    Throttled,
    /// No Core binary could be found.
    BinaryMissing,
    /// Spawning failed with an OS error message.
    Failed(String),
}

/// Try to start Core if it is not already running. Never blocks waiting for
/// the socket: the IPC worker keeps retrying `connect` and reports Online once
/// the daemon is ready.
pub fn ensure_core_running(socket: &str, throttle: &mut LaunchThrottle) -> LaunchAttempt {
    let now = Instant::now();
    if !throttle.should_launch(now) {
        return LaunchAttempt::Throttled;
    }
    throttle.mark(now);
    let Some(bin) = resolve_core_binary() else {
        return LaunchAttempt::BinaryMissing;
    };
    match spawn_core_detached(&bin, socket) {
        Ok(pid) => LaunchAttempt::Spawned(pid),
        Err(e) => LaunchAttempt::Failed(e.to_string()),
    }
}

/// Human-readable hint appended to the offline status after an attempt.
pub fn attempt_hint(attempt: &LaunchAttempt) -> Option<String> {
    match attempt {
        LaunchAttempt::Spawned(_) => Some(crate::i18n::t("notices.daemon_starting")),
        LaunchAttempt::Throttled => None,
        LaunchAttempt::BinaryMissing => Some(crate::i18n::t("notices.daemon_binary_missing")),
        LaunchAttempt::Failed(_) => Some(crate::i18n::t("notices.daemon_start_failed")),
    }
}

/// Synchronously ensure Core is reachable before the GUI window opens.
///
/// Uses the shared `rabby_core_client::probe_core` handshake probe with a
/// bounded per-probe read timeout. If Core is already running we connect
/// directly; otherwise we spawn it detached and wait for the socket to become
/// ready within a 10s overall deadline. Every probe is capped by the remaining
/// deadline so a wedged/accepting-but-silent Core can never overrun it or
/// trigger a spurious readiness-timeout dialog. Any failure is returned to the
/// caller, which shows a native error dialog and exits the GUI.
pub fn ensure_core_ready(socket: &str) -> Result<(), String> {
    ensure_core_ready_with_deadline(socket, Duration::from_secs(10))
}

fn probe_within(socket: &str, deadline: Instant) -> bool {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return false;
    }
    rabby_core_client::probe_core_with_timeout(
        socket,
        remaining.min(rabby_core_client::PROBE_READ_TIMEOUT),
    )
}

fn ensure_core_ready_with_deadline(socket: &str, total: Duration) -> Result<(), String> {
    let deadline = Instant::now() + total;
    if probe_within(socket, deadline) {
        return Ok(());
    }
    let mut throttle = LaunchThrottle::default();
    match ensure_core_running(socket, &mut throttle) {
        LaunchAttempt::BinaryMissing => {
            return Err(crate::i18n::t_args(
                "notices.daemon_binary_missing_detail",
                &[("path", core_file_name().to_string())],
            ));
        }
        LaunchAttempt::Failed(err) => {
            return Err(crate::i18n::t_args(
                "notices.daemon_start_failed_detail",
                &[("error", err)],
            ));
        }
        LaunchAttempt::Spawned(_) | LaunchAttempt::Throttled => {}
    }
    loop {
        if probe_within(socket, deadline) {
            return Ok(());
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            let detail = match rabby_ipc::BlockingConnection::connect_with_timeout(
                socket,
                Some(Duration::from_millis(100)),
            ) {
                Ok(_) => "handshake timed out".to_string(),
                Err(e) => e.to_string(),
            };
            return Err(crate::i18n::t_args(
                "notices.daemon_ready_timeout",
                &[("error", detail)],
            ));
        }
        std::thread::sleep(remaining.min(Duration::from_millis(150)));
    }
}

/// Show a native blocking error dialog (no-op print on non-Windows).
pub fn fatal_error_dialog(title: &str, message: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            MessageBoxW, MB_ICONERROR, MB_OK,
        };
        let title_w: Vec<u16> = std::ffi::OsStr::new(title)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let msg_w: Vec<u16> = std::ffi::OsStr::new(message)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                msg_w.as_ptr(),
                title_w.as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }
    #[cfg(not(windows))]
    {
        eprintln!("{title}: {message}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_paths_are_ordered_and_deduplicated() {
        let exe_dir = Path::new("/opt/pt/bin");
        let manifest = Path::new("/src/terminal/apps/gui");
        let paths = candidate_core_paths(Some("/custom/core"), Some(exe_dir), Some(manifest));
        #[cfg(windows)]
        let name = "rabby-daemon.exe";
        #[cfg(not(windows))]
        let name = "rabby-daemon";
        assert_eq!(paths[0], PathBuf::from("/custom/core"));
        assert_eq!(paths[1], exe_dir.join(name));
        assert!(paths.contains(&PathBuf::from("/src/terminal/target/debug").join(name)));
        assert!(paths.contains(&PathBuf::from("/src/terminal/target/release").join(name)));

        // Empty env override is ignored; duplicates removed when exe_dir is target/debug.
        let paths = candidate_core_paths(Some("  "), Some(Path::new("/src/terminal/target/debug")), Some(manifest));
        assert_eq!(paths[0], PathBuf::from("/src/terminal/target/debug").join(name));
        let count = paths
            .iter()
            .filter(|p| **p == PathBuf::from("/src/terminal/target/debug").join(name))
            .count();
        assert_eq!(count, 1);
        assert!(candidate_core_paths(None, None, None).is_empty());
    }

    #[test]
    fn throttle_allows_first_attempt_then_waits_for_cooldown() {
        let mut throttle = LaunchThrottle::default();
        let start = Instant::now();
        assert!(throttle.should_launch(start));
        throttle.mark(start);
        assert!(!throttle.should_launch(start + Duration::from_secs(1)));
        assert!(!throttle.should_launch(start + LAUNCH_COOLDOWN - Duration::from_millis(1)));
        assert!(throttle.should_launch(start + LAUNCH_COOLDOWN));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn probe_within_deadline_is_bounded_for_silent_core() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let socket = format!("pt-gui-probe-deadline-{}-{nanos}", std::process::id());
        let listener = rabby_ipc::IpcListener::bind(&socket).await.unwrap();
        let server = tokio::spawn(async move {
            let _conn = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
        });
        let sock = socket.clone();
        let started = Instant::now();
        let ok = tokio::task::spawn_blocking(move || {
            probe_within(&sock, Instant::now() + Duration::from_millis(120))
        })
        .await
        .unwrap();
        assert!(!ok);
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "probe overran deadline: {:?}",
            started.elapsed()
        );
        server.abort();
    }

    #[test]
    fn throttled_attempt_does_not_touch_binary_resolution() {
        let mut throttle = LaunchThrottle::default();
        throttle.mark(Instant::now());
        assert_eq!(ensure_core_running("unused-socket", &mut throttle), LaunchAttempt::Throttled);
        assert_eq!(attempt_hint(&LaunchAttempt::Throttled), None);
        assert!(attempt_hint(&LaunchAttempt::Spawned(42)).is_some());
        assert!(attempt_hint(&LaunchAttempt::BinaryMissing).is_some());
        assert!(attempt_hint(&LaunchAttempt::Failed("x".into())).is_some());
    }
}
