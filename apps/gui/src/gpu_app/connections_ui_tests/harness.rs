//! Shared harness for headless connections UI tests: isolated temp profile dir,
//! real `dotterm-core` process, real `GuiApp` rendered in a gpui-kit window.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    point, px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, SharedString,
    TestAppContext, WindowBounds, WindowOptions,
};
use tempfile::TempDir;

use super::super::settings::SettingsPage;
use super::super::GuiApp;
use crate::ipc_client::ConnectionStatus;

/// Serialize headless GUI tests: Core/GUI resources and the shared temp env are
/// process global while gpui's test window is single-threaded per test.
pub(super) fn suite_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn find_bin(name: &str) -> PathBuf {
    if let Some(dir) = std::env::var_os("DOTTERM_E2E_BIN_DIR") {
        let candidate = PathBuf::from(dir).join(name);
        if candidate.exists() {
            return candidate;
        }
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let candidates = [
        PathBuf::from("D:/Workplace/Codes/.cargo-target/debug").join(name),
        manifest_dir.join("../../target/debug").join(name),
        manifest_dir.join("../../target/debug/deps").join(name),
    ];
    for candidate in &candidates {
        if candidate.exists() {
            return candidate.clone();
        }
    }
    panic!(
        "missing {name}; build with `cargo build -p dotterm-core -p dotterm-cli -p dotterm-gui` \
         or set DOTTERM_E2E_BIN_DIR (searched: {candidates:?})"
    );
}

pub(super) struct HeadlessConnectionsEnv {
    _guard: MutexGuard<'static, ()>,
    tmp: TempDir,
    profiles: PathBuf,
    socket: String,
    core: Child,
    core_stderr: Arc<Mutex<String>>,
    prev_data_dir: Option<std::ffi::OsString>,
    pub(super) app: Entity<GuiApp>,
    pub(super) window: AnyWindowHandle,
    events_rx: tokio::sync::mpsc::UnboundedReceiver<crate::ipc_client::ClientEvent>,
}

impl Drop for HeadlessConnectionsEnv {
    fn drop(&mut self) {
        let _ = self.core.kill();
        let _ = self.core.wait();
        match &self.prev_data_dir {
            Some(value) => std::env::set_var("DOTTERM_DATA_DIR", value),
            None => std::env::remove_var("DOTTERM_DATA_DIR"),
        }
    }
}

impl HeadlessConnectionsEnv {
    pub(super) fn new(cx: &mut TestAppContext) -> Self {
        crate::i18n::init();
        let guard = suite_lock();
        let tmp = tempfile::tempdir().expect("tempdir");
        let profiles = tmp.path().join("profiles");
        std::fs::create_dir_all(&profiles).expect("profiles dir");
        // Isolate the per-user data root too: Core still reads/writes
        // profiles under <data-root>/profiles and GUI reads quick-command
        // state from there. Tests are serialized by `suite_lock`.
        let data_dir = tmp.path().join("data");
        std::fs::create_dir_all(data_dir.join("profiles")).expect("data profiles dir");
        std::fs::write(data_dir.join(".legacy-migration-v1"), b"1\n")
            .expect("legacy migration marker");
        let prev_data_dir = std::env::var_os("DOTTERM_DATA_DIR");
        std::env::set_var("DOTTERM_DATA_DIR", &data_dir);
        let socket = format!(
            "dotterm-gui-headless-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        write_fixtures(&profiles);

        let core_bin = find_bin("dotterm-core.exe");
        let mut child = Command::new(&core_bin)
            .args([
                "--socket",
                &socket,
                "--profile-dir",
                profiles.to_str().expect("utf8 profiles path"),
                "--log-level",
                "info",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("spawn core {core_bin:?}: {e}"));
        let stderr = child.stderr.take().expect("core stderr");
        let core_stderr = Arc::new(Mutex::new(String::new()));
        {
            let sink = Arc::clone(&core_stderr);
            std::thread::spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines().map_while(|l| l.ok()) {
                    if let Ok(mut buf) = sink.lock() {
                        buf.push_str(&line);
                        buf.push('\n');
                    }
                }
            });
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let text = core_stderr.lock().map(|s| s.clone()).unwrap_or_default();
            if text.to_ascii_lowercase().contains("listening") {
                break;
            }
            if let Ok(Some(status)) = child.try_wait() {
                panic!("core exited early ({status}); stderr: {text}");
            }
            if Instant::now() > deadline {
                panic!("core did not start listening; stderr: {text}");
            }
            std::thread::sleep(Duration::from_millis(25));
        }

        cx.update(gpui_kit::init);
        let ipc = crate::ipc_client::IpcClient::new(Some(&socket));
        let bounds = Bounds {
            origin: point(px(0.), px(0.)),
            size: size(px(1500.), px(1000.)),
        };
        let (window, app) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        GuiApp::new_in_with_ipc(window, cx, None, None, ipc, false)
                    })
                },
            )
            .expect("open headless test window")
        });
        let window: AnyWindowHandle = window.into();
        let events_rx = cx.update(|cx| {
            let mut rx = None;
            app.update(cx, |app, _| {
                rx = app.ipc.take_event_receiver();
            });
            rx.expect("GUI IPC event receiver")
        });
        let mut env = Self {
            _guard: guard,
            tmp,
            profiles,
            socket,
            core: child,
            core_stderr,
            prev_data_dir,
            app,
            window,
            events_rx,
        };
        env.wait_ready(cx);
        env
    }

    pub(super) fn profiles_dir(&self) -> &std::path::Path {
        &self.profiles
    }

    pub(super) fn socket(&self) -> &str {
        &self.socket
    }

    pub(super) fn core_stderr_text(&self) -> String {
        self.core_stderr
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    /// Render one frame of the real GuiApp view.
    pub(super) fn frame(&mut self, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
        })
        .expect("render test window");
    }

    /// Drain IPC responses/events from the GUI worker thread on the test
    /// thread. This avoids cross-thread wakers into GPUI's deterministic test
    /// scheduler (the production event pump uses `cx.spawn` instead).
    pub(super) fn pump_ipc(&mut self, cx: &mut TestAppContext) {
        let mut events = Vec::new();
        while let Ok(ev) = self.events_rx.try_recv() {
            events.push(ev);
        }
        if events.is_empty() {
            return;
        }
        cx.update(|cx| {
            self.app.update(cx, |app, cx| {
                for ev in events {
                    app.on_client_event(ev, cx);
                }
            });
        });
    }

    pub(super) fn wait_until<F>(
        &mut self,
        cx: &mut TestAppContext,
        timeout_ms: u64,
        what: &str,
        mut cond: F,
    ) where
        F: FnMut(&mut TestAppContext) -> bool,
    {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            self.pump_ipc(cx);
            cx.run_until_parked();
            self.frame(cx);
            self.pump_ipc(cx);
            cx.run_until_parked();
            if cond(cx) {
                return;
            }
            if Instant::now() > deadline {
                panic!(
                    "timed out waiting for {what}; stderr tail:\n{}",
                    tail(&self.core_stderr_text(), 2000)
                );
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    pub(super) fn wait_ready(&mut self, cx: &mut TestAppContext) {
        let app = self.app.clone();
        self.wait_until(cx, 20000, "Core online + profiles loaded", move |cx| {
            cx.read(|app_cx| {
                let app = app.read(app_cx);
                matches!(app.connection, ConnectionStatus::Online { .. })
                    && app.profiles_loaded
                    && app.sessions.len() >= 1
                    && app.pending.is_empty()
            })
        });
    }

    pub(super) fn app_read<R>(
        &self,
        cx: &TestAppContext,
        f: impl FnOnce(&GuiApp, &gpui_kit::App) -> R,
    ) -> R {
        self.app.read_with(cx, f)
    }

    fn eid(id: &str) -> SharedString {
        SharedString::from(id.to_string())
    }

    pub(super) fn find(&mut self, cx: &mut TestAppContext, id: &str) -> gpui_kit::test::ElementSnapshot {
        self.frame(cx);
        cx.update_window(self.window, |_, window, _| window.find(Self::eid(id)))
            .expect("find element")
    }

    pub(super) fn try_find(
        &mut self,
        cx: &mut TestAppContext,
        id: &str,
    ) -> Option<gpui_kit::test::ElementSnapshot> {
        self.frame(cx);
        cx.update_window(self.window, |_, window, _| window.try_find(Self::eid(id)))
            .expect("try_find element")
    }

    pub(super) fn exists(&mut self, cx: &mut TestAppContext, id: &str) -> bool {
        self.try_find(cx, id).is_some()
    }

    pub(super) fn click(&mut self, cx: &mut TestAppContext, id: &str) {
        self.frame(cx);
        let eid = Self::eid(id);
        cx.update_window(self.window, |_, window, cx| {
            window.click(eid, cx);
            window.render_frame(cx);
        })
        .unwrap_or_else(|e| panic!("click {id}: {e}"));
        cx.run_until_parked();
        self.pump_ipc(cx);
    }

    /// Click an input (outer observed frame) and type text at the focused input.
    pub(super) fn click_and_type(&mut self, cx: &mut TestAppContext, id: &str, text: &str) {
        self.frame(cx);
        let eid = Self::eid(id);
        cx.update_window(self.window, |_, window, cx| {
            window.click(eid, cx);
            window.render_frame(cx);
            window.press("secondary-a", cx);
            window.press("backspace", cx);
            window.input(text, cx);
            window.render_frame(cx);
        })
        .unwrap_or_else(|e| panic!("type into {id}: {e}"));
        cx.run_until_parked();
        self.pump_ipc(cx);
    }

    pub(super) fn press(&mut self, cx: &mut TestAppContext, key: &str) {
        self.frame(cx);
        cx.update_window(self.window, |_, window, cx| {
            window.press(key, cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        self.pump_ipc(cx);
    }

    /// Move the pointer over an observed element (reveals hover/group-hover
    /// action buttons) and render the updated frame.
    pub(super) fn hover(&mut self, cx: &mut TestAppContext, id: &str) {
        self.frame(cx);
        let eid = Self::eid(id);
        cx.update_window(self.window, |_, window, cx| {
            window.hover(eid, cx);
            window.render_frame(cx);
        })
        .unwrap_or_else(|e| panic!("hover {id}: {e}"));
        cx.run_until_parked();
    }

    /// Hover a row/container, then click a hover-revealed child control.
    pub(super) fn hover_and_click(&mut self, cx: &mut TestAppContext, hover_id: &str, click_id: &str) {
        self.hover(cx, hover_id);
        self.click(cx, click_id);
    }

    /// Dispatch a real pointer click at a window-local point (used for
    /// backdrop outside-click checks).
    pub(super) fn click_point(&mut self, cx: &mut TestAppContext, x: f32, y: f32) {
        self.frame(cx);
        let position = gpui_kit::point(gpui_kit::px(x), gpui_kit::px(y));
        cx.update_window(self.window, |_, window, cx| {
            use gpui_kit::test::TestEventExt as _;
            window.pointer_move(position, None, cx);
            window.pointer_down(position, gpui_kit::MouseButton::Left, cx);
            window.pointer_up(position, gpui_kit::MouseButton::Left, cx);
            window.render_frame(cx);
        })
        .expect("click point");
        cx.run_until_parked();
        self.pump_ipc(cx);
    }

    /// Dispatch a scroll wheel event over an element (used to reveal lower
    /// rows inside the shared scrollable dialog body).
    pub(super) fn scroll_element(&mut self, cx: &mut TestAppContext, id: &str, dx: f32, dy: f32) {
        self.frame(cx);
        let eid = Self::eid(id);
        cx.update_window(self.window, |_, window, cx| {
            use gpui_kit::test::TestWindowExt as _;
            window.scroll(
                eid,
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(dx), gpui_kit::px(dy))),
                cx,
            );
            window.render_frame(cx);
        })
        .unwrap_or_else(|e| panic!("scroll {id}: {e}"));
        cx.run_until_parked();
        self.pump_ipc(cx);
    }

    /// Open an anchored dropdown by trigger id and click a row by index.
    pub(super) fn select_dropdown(&mut self, cx: &mut TestAppContext, trigger_id: &str, row_idx: usize) {
        self.click(cx, trigger_id);
        let row_id = format!("ui-dropdown-row-{row_idx}");
        self.wait_element(cx, &row_id, true, 2500, &format!("dropdown row {row_idx} for {trigger_id}"));
        self.click(cx, &row_id);
        self.wait_element(cx, &row_id, false, 2500, &format!("dropdown closed for {trigger_id}"));
    }

    /// Open the New-config menu -> picker -> select template by index
    /// (0 SSH, 1 Telnet, 2 Serial, 3 Raw socket) and wait for the modal.
    pub(super) fn open_new_template(&mut self, cx: &mut TestAppContext, template_idx: usize) {
        self.click(cx, "connections-new");
        self.wait_element(cx, "connections-new-profile", true, 2500, "new menu open");
        self.click(cx, "connections-new-profile");
        let row_id = format!("connections-picker-row-{template_idx}");
        self.wait_element(cx, &row_id, true, 2500, "picker template row");
        self.click(cx, &row_id);
        self.wait_element(cx, "connection-modal-save", true, 3000, "connection modal open");
    }

    /// Save the connection modal and wait until its footer disappears and
    /// Core reflects the write (or the caller asserts the modal stays open on
    /// validation errors).
    pub(super) fn click_modal_save(&mut self, cx: &mut TestAppContext) {
        self.click(cx, "connection-modal-save");
        cx.run_until_parked();
        self.pump_ipc(cx);
    }

    pub(super) fn wait_modal_closed(&mut self, cx: &mut TestAppContext) {
        self.wait_element(cx, "connection-modal-save", false, 8000, "connection modal closed");
    }

    pub(super) fn wait_modal_error(&mut self, cx: &mut TestAppContext) -> Option<String> {
        let app = self.app.clone();
        let deadline = Instant::now() + Duration::from_millis(4000);
        loop {
            self.pump_ipc(cx);
            cx.run_until_parked();
            self.frame(cx);
            self.pump_ipc(cx);
            cx.run_until_parked();
            if let Some(err) = app.read_with(cx, |app, _| app.test_connections_modal_error()) {
                return Some(err);
            }
            if Instant::now() > deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    pub(super) fn open_settings_connections(&mut self, cx: &mut TestAppContext) {
        self.wait_ready(cx);
        if !self.app_read(cx, |app, _| app.settings_ui.open) {
            self.click(cx, "open-global");
            self.wait_app(cx, 8000, "settings open", |app, _| app.settings_ui.open);
        }
        if !self.app_read(cx, |app, _| app.settings_ui.page == SettingsPage::Connections) {
            self.click(cx, "settings-nav-connections");
            self.wait_app(cx, 5000, "connections page", |app, _| {
                app.settings_ui.page == SettingsPage::Connections
            });
        }
        // Wait for global.yaml (groups/blacklist/advanced settings) to load.
        self.wait_app(cx, 8000, "global doc loaded", |app, _| {
            app.global_doc.is_some()
        });
        self.frame(cx);
    }

    pub(super) fn wait_app<F>(
        &mut self,
        cx: &mut TestAppContext,
        timeout_ms: u64,
        what: &str,
        mut pred: F,
    ) where
        F: FnMut(&GuiApp, &gpui_kit::App) -> bool,
    {
        let app = self.app.clone();
        self.wait_until(cx, timeout_ms, what, move |cx| {
            cx.read(|app_cx| pred(app.read(app_cx), app_cx))
        });
    }

    pub(super) fn wait_element(
        &mut self,
        cx: &mut TestAppContext,
        id: &str,
        want_present: bool,
        timeout_ms: u64,
        what: &str,
    ) {
        let window = self.window;
        let eid = Self::eid(id);
        self.wait_until(cx, timeout_ms, what, move |cx| {
            let present = cx
                .update_window(window, |_, window, _| window.try_find(eid.clone()).is_some())
                .unwrap_or(false);
            present == want_present
        });
    }

    pub(super) fn cli_json(&self, args: &[&str]) -> serde_json::Value {
        let cli = find_bin("dotterm.exe");
        let mut cmd = Command::new(&cli);
        cmd.args(["--socket", &self.socket]);
        cmd.args(args);
        let out = cmd.output().unwrap_or_else(|e| panic!("run cli: {e}"));
        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        assert!(
            out.status.success(),
            "cli {:?} failed ({}): stdout={} stderr={}",
            args,
            out.status,
            stdout,
            stderr
        );
        let trimmed = stdout.trim();
        if trimmed.is_empty() {
            return serde_json::Value::Null;
        }
        serde_json::from_str(trimmed)
            .unwrap_or_else(|e| panic!("parse cli json ({e}): {trimmed}"))
    }

    pub(super) fn profile_content(&self, id: &str) -> Option<String> {
        let value = self.cli_json(&["profile", "show", id]);
        value
            .get("data")
            .and_then(|d| d.get("content"))
            .and_then(|c| c.as_str())
            .map(str::to_string)
    }

    pub(super) fn profile_ids(&self) -> Vec<String> {
        let value = self.cli_json(&["profile", "list"]);
        value
            .get("data")
            .and_then(|d| d.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|p| p.get("id").and_then(|v| v.as_str()).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn global_content(&self) -> String {
        self.profile_content("global").unwrap_or_default()
    }

    pub(super) fn wait_profile<F>(&mut self, cx: &mut TestAppContext, what: &str, pred: F) -> String
    where
        F: Fn(&str) -> bool,
    {
        let deadline = Instant::now() + Duration::from_millis(8000);
        loop {
            cx.run_until_parked();
            for id in self.profile_ids() {
                if !id.starts_with("auto-") {
                    if let Some(content) = self.profile_content(&id) {
                        if pred(&content) {
                            return id;
                        }
                    }
                }
            }
            if Instant::now() > deadline {
                panic!("timed out waiting for profile matching {what}");
            }
            std::thread::sleep(Duration::from_millis(60));
        }
    }

    pub(super) fn shot_state(&mut self, label: &str) {
        eprintln!("[headless-connections] state: {label}");
    }
}

fn tail(text: &str, max: usize) -> String {
    if text.len() <= max {
        text.to_string()
    } else {
        text[text.len() - max..].to_string()
    }
}

fn write_fixtures(profiles: &std::path::Path) {
    let global = r#"schema_version: 1
id: global
kind: global
name: Global
# headless-e2e-comment
app:
  locale: zh-CN
workspace:
  default_profile: gui-local
logging:
  sessions:
    enabled: false
"#;
    std::fs::write(profiles.join("global.yaml"), global).expect("write global.yaml");
    let local = r#"schema_version: 1
id: gui-local
kind: terminal
name: A GUI Local
connection:
  type: local
  shell:
    program: cmd.exe
    args: ["/Q"]
"#;
    std::fs::write(profiles.join("gui-local.yaml"), local).expect("write local profile");
    let ssh = r#"schema_version: 1
id: gui-ssh
kind: terminal
name: B GUI SSH
connection:
  type: ssh
  host: example.invalid
  port: 22
  username: demo
  auth:
    method: agent
"#;
    std::fs::write(profiles.join("gui-ssh.yaml"), ssh).expect("write ssh profile");
}
