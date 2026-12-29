//! Core auto-start helper (CLI / GUI only — MCP Server must never call this).
//!
//! [`ensure_core_running`] first probes for an already running Core and reuses
//! it; otherwise it locates the `core` executable, launches it detached in the
//! background and waits for the IPC socket to become ready. Concurrent CLI
//! invocations race safely: the Core single-instance lock makes the extra
//! process exit while the first one brings the socket up, and every caller
//! simply waits for the socket.

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use rabby_ipc::BlockingConnection;
use rabby_protocol::{ClientSource, Request, Response};

use crate::error::ClientError;

/// Environment variable overriding the `core` executable path.
pub const CORE_ENV_VAR: &str = rabby_brand::ENV_CORE;
/// Default wait for the Core socket after launching (ms).
pub const DEFAULT_START_TIMEOUT_MS: u64 = 10_000;
/// Default poll interval while waiting for the Core socket (ms).
pub const DEFAULT_START_POLL_MS: u64 = 100;

/// Options controlling [`ensure_core_running_with`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnsureOptions {
    pub timeout_ms: u64,
    pub poll_interval_ms: u64,
}

impl Default for EnsureOptions {
    fn default() -> Self {
        Self {
            timeout_ms: DEFAULT_START_TIMEOUT_MS,
            poll_interval_ms: DEFAULT_START_POLL_MS,
        }
    }
}

/// Outcome of [`ensure_core_running`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreStartOutcome {
    /// Core was already listening; nothing was launched.
    AlreadyRunning,
    /// A detached Core was launched and its socket became ready.
    Started,
}

/// Ensure a Core daemon is reachable on `socket`, launching it if needed.
///
/// **Only ordinary CLI / GUI commands may call this.** MCP Server and
/// `cli mcp` must connect without launching (use `connect*` directly and map
/// failures to `core_unavailable`).
pub fn ensure_core_running(socket: &str) -> Result<CoreStartOutcome, ClientError> {
    ensure_core_running_with(socket, &EnsureOptions::default())
}

pub fn ensure_core_running_with(
    socket: &str,
    opts: &EnsureOptions,
) -> Result<CoreStartOutcome, ClientError> {
    let mut probe = probe_core;
    let mut locate = locate_core_binary;
    let mut spawn = spawn_core_detached;
    ensure_core_impl(socket, opts, &mut probe, &mut locate, &mut spawn)
}

/// Testable orchestration seam: `probe` checks socket readiness, `locate`
/// resolves the executable, `spawn` launches it detached.
fn ensure_core_impl(
    socket: &str,
    opts: &EnsureOptions,
    probe: &mut dyn FnMut(&str) -> bool,
    locate: &mut dyn FnMut() -> Result<PathBuf, ClientError>,
    spawn: &mut dyn FnMut(&Path, &str) -> Result<(), ClientError>,
) -> Result<CoreStartOutcome, ClientError> {
    if probe(socket) {
        return Ok(CoreStartOutcome::AlreadyRunning);
    }
    let binary = locate()?;
    spawn(&binary, socket)?;
    let deadline = Instant::now() + Duration::from_millis(opts.timeout_ms);
    let poll = Duration::from_millis(opts.poll_interval_ms.max(1));
    loop {
        if probe(socket) {
            return Ok(CoreStartOutcome::Started);
        }
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        std::thread::sleep(poll.min(deadline.saturating_duration_since(now)));
    }
    Err(ClientError::new(
        "core_start_timeout",
        format!(
            "Core did not become ready on socket '{socket}' within {} ms after launching '{}' \
             (another Core instance may hold the single-instance lock or failed to start)",
            opts.timeout_ms,
            binary.display()
        ),
    ))
}

/// Probe whether a Core daemon is listening and answers the handshake.
pub fn probe_core(socket: &str) -> bool {
    let Ok(mut conn) = BlockingConnection::connect(socket) else {
        return false;
    };
    matches!(
        conn.call(Request::SystemHello {
            client_name: "core-probe".into(),
            client_source: ClientSource::Cli,
            protocol_version: rabby_protocol::PROTOCOL_VERSION,
        }),
        Ok(Response::Hello { .. })
    )
}

fn core_exe_name() -> &'static str {
    if cfg!(windows) {
        rabby_brand::DAEMON_BIN_EXE
    } else {
        rabby_brand::DAEMON_BIN
    }
}

/// Locate the `core` executable:
/// 1. `RABBY_CORE` environment variable (must exist if set);
/// 2. sibling `core(.exe)` next to the current executable;
/// 3. parent directory of the executable directory (installed/portable layout
///    `<install-root>/bin/rabby.exe` with `<install-root>/rabby-daemon.exe`);
/// 4. development fallback `target/debug/rabby-daemon(.exe)` (then `target/release`)
///    searching ancestors of the current executable and working directory.
pub fn locate_core_binary() -> Result<PathBuf, ClientError> {
    let env_override = std::env::var_os(CORE_ENV_VAR)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from));
    let cwd = std::env::current_dir().ok();
    locate_core_binary_with(env_override, exe_dir, cwd)
}

fn locate_core_binary_with(
    env_override: Option<PathBuf>,
    exe_dir: Option<PathBuf>,
    cwd: Option<PathBuf>,
) -> Result<PathBuf, ClientError> {
    if let Some(path) = env_override {
        if path.is_file() {
            return Ok(path);
        }
        return Err(ClientError::new(
            "core_not_found",
            format!(
                "{CORE_ENV_VAR} points to '{}' but no core executable exists there",
                path.display()
            ),
        ));
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = &exe_dir {
        candidates.push(dir.join(core_exe_name()));
        // Installed/portable layout: `<install-root>/bin/rabby(.exe)` lives
        // under `bin/`, while `rabby-daemon(.exe)` sits in `<install-root>`.
        if let Some(parent) = dir.parent() {
            candidates.push(parent.join(core_exe_name()));
        }
    }
    for base in [exe_dir.as_deref(), cwd.as_deref()].into_iter().flatten() {
        let mut cursor = Some(base);
        while let Some(dir) = cursor {
            candidates.push(dir.join("target").join("debug").join(core_exe_name()));
            candidates.push(dir.join("target").join("release").join(core_exe_name()));
            cursor = dir.parent();
        }
    }
    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err(ClientError::new(
        "core_not_found",
        format!(
            "cannot locate the 'core' executable: place it next to this binary or set {CORE_ENV_VAR}"
        ),
    ))
}

/// Windows: clear the inherit flag on the current process's std handles before
/// spawning a detached Core. Otherwise long-lived daemons inherit the parent's
/// stdout/stderr pipes (e.g. when the CLI runs inside a shell command
/// substitution) and keep those pipes open until Core exits, hanging callers.
#[cfg(windows)]
fn clear_std_handle_inheritance() {
    use std::ffi::c_void;
    const STD_INPUT_HANDLE: u32 = -10i32 as u32;
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const STD_ERROR_HANDLE: u32 = -12i32 as u32;
    const HANDLE_FLAG_INHERIT: u32 = 0x1;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(n_std_handle: u32) -> *mut c_void;
        fn SetHandleInformation(h_object: *mut c_void, dw_mask: u32, dw_flags: u32) -> i32;
    }
    for id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        unsafe {
            let handle = GetStdHandle(id);
            let invalid = handle.is_null() || handle as isize == -1;
            if !invalid {
                SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

/// Launch Core as a detached background process (`--socket <socket>`), with
/// null stdio and no console window on Windows.
fn spawn_core_detached(binary: &Path, socket: &str) -> Result<(), ClientError> {
    let mut command = Command::new(binary);
    command.arg("--socket").arg(socket);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
        clear_std_handle_inheritance();
    }
    let child = command.spawn().map_err(|e| {
        ClientError::new(
            "core_start_failed",
            format!("failed to launch Core '{}': {e}", binary.display()),
        )
    })?;
    // Detach: dropping the Child handle does not wait for or kill the daemon.
    let pid = child.id();
    tracing_detached(pid, binary, socket);
    drop(child);
    Ok(())
}

fn tracing_detached(pid: u32, binary: &Path, socket: &str) {
    // Kept as a plain function (no tracing dependency) so the launch path is
    // easy to inspect in tests / logs.
    let _ = (pid, binary, socket);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_socket(tag: &str) -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("pt-cc-{tag}-{}-{nanos}", std::process::id())
    }

    #[test]
    fn locate_prefers_env_override() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("custom-core");
        std::fs::write(&fake, b"x").unwrap();
        let found = locate_core_binary_with(
            Some(fake.clone()),
            Some(dir.path().join("exe-dir")),
            Some(dir.path().to_path_buf()),
        )
        .unwrap();
        assert_eq!(found, fake);
    }

    #[test]
    fn locate_errors_when_env_override_missing() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope");
        let err = locate_core_binary_with(Some(missing), None, Some(dir.path().to_path_buf()))
            .unwrap_err();
        assert_eq!(err.code, "core_not_found");
    }

    #[test]
    fn locate_falls_back_to_sibling_then_dev_target() {
        let dir = tempfile::tempdir().unwrap();
        let exe_dir = dir.path().join("bin");
        std::fs::create_dir_all(&exe_dir).unwrap();
        // No sibling, no target -> error.
        let err = locate_core_binary_with(None, Some(exe_dir.clone()), Some(dir.path().to_path_buf()))
            .unwrap_err();
        assert_eq!(err.code, "core_not_found");

        // Sibling wins over target/debug.
        let sibling = exe_dir.join(core_exe_name());
        std::fs::write(&sibling, b"core").unwrap();
        let dev = dir.path().join("target").join("debug").join(core_exe_name());
        std::fs::create_dir_all(dev.parent().unwrap()).unwrap();
        std::fs::write(&dev, b"dev").unwrap();
        let found = locate_core_binary_with(None, Some(exe_dir.clone()), Some(dir.path().to_path_buf()))
            .unwrap();
        assert_eq!(found, sibling);

        // Without the sibling, the dev fallback under the cwd ancestor is found.
        std::fs::remove_file(&sibling).unwrap();
        let found = locate_core_binary_with(None, Some(exe_dir), Some(dir.path().to_path_buf()))
            .unwrap();
        assert_eq!(found, dev);
    }

    #[test]
    fn locate_finds_install_root_core_for_bin_layout() {
        let dir = tempfile::tempdir().unwrap();
        let install = dir.path().join("Rabby");
        let bin = install.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let parent_core = install.join(core_exe_name());
        std::fs::write(&parent_core, b"core").unwrap();
        // CLI in <install-root>/bin resolves <install-root>/rabby-daemon.
        let found = locate_core_binary_with(None, Some(bin.clone()), Some(bin.clone())).unwrap();
        assert_eq!(found, parent_core);

        // A sibling core in bin/ still takes precedence over the parent one.
        let sibling = bin.join(core_exe_name());
        std::fs::write(&sibling, b"core-bin").unwrap();
        let found = locate_core_binary_with(None, Some(bin), Some(dir.path().to_path_buf())).unwrap();
        assert_eq!(found, sibling);
    }

    #[test]
    fn ensure_returns_already_running_without_spawning() {
        let opts = EnsureOptions {
            timeout_ms: 200,
            poll_interval_ms: 10,
        };
        let mut spawned = false;
        let mut probe = |_s: &str| true;
        let mut locate = || -> Result<PathBuf, ClientError> {
            panic!("locate must not be called when Core is already running")
        };
        let mut spawn = |_p: &Path, _s: &str| -> Result<(), ClientError> {
            spawned = true;
            Ok(())
        };
        let outcome = ensure_core_impl("sock", &opts, &mut probe, &mut locate, &mut spawn).unwrap();
        assert_eq!(outcome, CoreStartOutcome::AlreadyRunning);
        assert!(!spawned);
    }

    #[test]
    fn ensure_spawns_and_waits_until_probe_succeeds() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let opts = EnsureOptions {
            timeout_ms: 500,
            poll_interval_ms: 5,
        };
        let ready = AtomicBool::new(false);
        let mut probe = |_s: &str| ready.load(Ordering::SeqCst);
        let mut locate = || -> Result<PathBuf, ClientError> { Ok(PathBuf::from("/fake/core")) };
        let mut spawn = |path: &Path, socket: &str| -> Result<(), ClientError> {
            assert_eq!(path, Path::new("/fake/core"));
            assert_eq!(socket, "sock");
            ready.store(true, Ordering::SeqCst);
            Ok(())
        };
        let outcome = ensure_core_impl("sock", &opts, &mut probe, &mut locate, &mut spawn).unwrap();
        assert_eq!(outcome, CoreStartOutcome::Started);
    }

    #[test]
    fn ensure_times_out_with_structured_error() {
        let opts = EnsureOptions {
            timeout_ms: 50,
            poll_interval_ms: 5,
        };
        let mut probe = |_s: &str| false;
        let mut locate = || -> Result<PathBuf, ClientError> { Ok(PathBuf::from("/fake/core")) };
        let mut spawn = |_p: &Path, _s: &str| -> Result<(), ClientError> { Ok(()) };
        let err = ensure_core_impl("sock", &opts, &mut probe, &mut locate, &mut spawn).unwrap_err();
        assert_eq!(err.code, "core_start_timeout");
        assert!(err.message.contains("sock"));
    }

    #[test]
    fn ensure_propagates_locate_and_spawn_errors() {
        let opts = EnsureOptions {
            timeout_ms: 50,
            poll_interval_ms: 5,
        };
        let mut probe = |_s: &str| false;
        let mut locate = || -> Result<PathBuf, ClientError> {
            Err(ClientError::new("core_not_found", "missing"))
        };
        let mut spawn = |_p: &Path, _s: &str| -> Result<(), ClientError> { Ok(()) };
        let err = ensure_core_impl("sock", &opts, &mut probe, &mut locate, &mut spawn).unwrap_err();
        assert_eq!(err.code, "core_not_found");

        let mut locate = || -> Result<PathBuf, ClientError> { Ok(PathBuf::from("/fake/core")) };
        let mut spawn = |_p: &Path, _s: &str| -> Result<(), ClientError> {
            Err(ClientError::new("core_start_failed", "boom"))
        };
        let err = ensure_core_impl("sock", &opts, &mut probe, &mut locate, &mut spawn).unwrap_err();
        assert_eq!(err.code, "core_start_failed");
    }

    #[test]
    fn probe_against_missing_socket_is_false() {
        let socket = unique_socket("missing");
        assert!(!probe_core(&socket));
        match ensure_core_impl(
            &socket,
            &EnsureOptions {
                timeout_ms: 20,
                poll_interval_ms: 5,
            },
            &mut |_s| false,
            &mut || Err(ClientError::new("core_not_found", "no core")),
            &mut |_p, _s| Ok(()),
        ) {
            Err(e) => assert_eq!(e.code, "core_not_found"),
            Ok(_) => panic!("expected error"),
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn probe_against_fake_core_socket_is_true() {
        use rabby_ipc::{read_frame_async, write_frame_async, IpcListener};
        use rabby_protocol::Message;

        let socket = unique_socket("fake");
        let listener = IpcListener::bind(&socket).await.unwrap();
        let task = tokio::spawn(async move {
            while let Ok(mut conn) = listener.accept().await {
                tokio::spawn(async move {
                    while let Ok(msg) = read_frame_async(&mut conn).await {
                        if let Message::Request { id, body: Request::SystemHello { .. } } = msg {
                            let _ = write_frame_async(
                                &mut conn,
                                &Message::Response {
                                    id,
                                    body: Response::Hello {
                                        protocol_version: rabby_protocol::PROTOCOL_VERSION,
                                        capabilities: vec!["profile.list".into()],
                                    },
                                },
                            )
                            .await;
                        }
                    }
                });
            }
        });
        // Probe with a blocking call off the runtime threads.
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut ok = false;
        while Instant::now() < deadline {
            let sock = socket.clone();
            let probed = tokio::task::spawn_blocking(move || probe_core(&sock))
                .await
                .unwrap_or(false);
            if probed {
                ok = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        task.abort();
        assert!(ok, "fake Core listener should answer the handshake probe");
    }
}
