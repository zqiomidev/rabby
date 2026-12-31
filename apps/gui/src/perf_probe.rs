//! Opt-in GUI latency probe (docs/02 §5.6 / scripts/perf).
//!
//! Disabled unless `RABBY_GUI_PROBE_REPORT` points to a file. When enabled,
//! the GUI appends JSON-lines records with wall-clock epoch microseconds for:
//! input received, IPC request queued, delta received, delta applied to the
//! grid, and a terminal frame painted (with visible frame text for first/all
//! character detection). The probe is a measurement aid only; it never changes
//! rendering or input behavior and writes nothing unless explicitly enabled.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Environment variable selecting the JSONL report path.
pub const PROBE_ENV_VAR: &str = rabby_brand::ENV_GUI_PROBE_REPORT;

pub fn epoch_micros() -> u128 {
    #[cfg(windows)]
    {
        // Match the external probe script's GetSystemTimePreciseAsFileTime clock.
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
        let mut ft = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        unsafe {
            GetSystemTimePreciseAsFileTime(&mut ft);
        }
        let ticks = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
        const EPOCH_DIFF_100NS: u64 = 116444736000000000;
        if ticks > EPOCH_DIFF_100NS {
            return ((ticks - EPOCH_DIFF_100NS) / 10) as u128;
        }
    }
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_micros())
        .unwrap_or(0)
}

#[derive(Debug)]
pub struct PerfProbe {
    file: Mutex<Option<File>>,
    path: Option<PathBuf>,
    enabled: AtomicBool,
}

impl PerfProbe {
    /// Disabled probe (used in tests / normal runs).
    pub fn disabled() -> Self {
        Self {
            file: Mutex::new(None),
            path: None,
            enabled: AtomicBool::new(false),
        }
    }

    /// Read `RABBY_GUI_PROBE_REPORT`; opens the report file in append mode.
    pub fn from_env() -> Self {
        let Some(path) = std::env::var_os(PROBE_ENV_VAR)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
        else {
            return Self::disabled();
        };
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
        let enabled = file.is_some();
        Self {
            file: Mutex::new(file),
            path: Some(path),
            enabled: AtomicBool::new(enabled),
        }
    }

    /// Cheap check used on every frame/notify path: a relaxed atomic load
    /// when the probe was disabled at startup (no syscalls, no locking).
    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn path(&self) -> Option<&std::path::Path> {
        self.path.as_deref()
    }

    /// Append one JSON object with `event` and `t_us` plus caller fields.
    pub fn record(&self, event: &str, fields: serde_json::Value) {
        let mut guard = match self.file.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        let Some(file) = guard.as_mut() else {
            return;
        };
        let mut record = match fields {
            serde_json::Value::Object(map) => serde_json::Value::Object(map),
            other => serde_json::json!({ "detail": other }),
        };
        if let Some(map) = record.as_object_mut() {
            map.insert("event".into(), serde_json::Value::String(event.to_string()));
            map.insert("t_us".into(), serde_json::json!(epoch_micros()));
        }
        if let Ok(line) = serde_json::to_string(&record) {
            let _ = file.write_all(line.as_bytes());
            let _ = file.write_all(b"\n");
            let _ = file.flush();
        }
    }

    pub fn input(&self, text: &str, session_id: &str) {
        if self.enabled() {
            self.record(
                "input",
                serde_json::json!({
                    "text": text,
                    "session_id": session_id,
                }),
            );
        }
    }

    pub fn input_sent(&self, text: &str, session_id: &str, request_id: u64) {
        if self.enabled() {
            self.record(
                "input_sent",
                serde_json::json!({
                    "text": text,
                    "session_id": session_id,
                    "request_id": request_id,
                }),
            );
        }
    }

    pub fn delta_recv(&self, session_id: &str, seq: u64) {
        if self.enabled() {
            self.record(
                "delta_recv",
                serde_json::json!({ "session_id": session_id, "seq": seq }),
            );
        }
    }

    pub fn delta_applied(&self, session_id: &str, seq: u64, batch: usize, elapsed_ms: f64) {
        if self.enabled() {
            self.record(
                "delta_applied",
                serde_json::json!({
                    "session_id": session_id,
                    "seq": seq,
                    "batch": batch,
                    "elapsed_ms": elapsed_ms,
                }),
            );
        }
    }

    /// Record a completed terminal frame paint (prepaint + paint duration and
    /// visible frame text). `session_id` is the active session being rendered.
    pub fn paint(
        &self,
        session_id: &str,
        seq: u64,
        cursor_row: u16,
        cursor_column: u16,
        paint_ms: f64,
        prepaint_ms: f64,
        paint_only_ms: f64,
        quads_ms: f64,
        lines_ms: f64,
        rest_ms: f64,
        cursor_visible: bool,
        frame_text: &str,
    ) {
        if self.enabled() {
            self.record(
                "paint",
                serde_json::json!({
                    "session_id": session_id,
                    "seq": seq,
                    "cursor_row": cursor_row,
                    "cursor_column": cursor_column,
                    "paint_ms": paint_ms,
                    "prepaint_ms": prepaint_ms,
                    "paint_only_ms": paint_only_ms,
                    "quads_ms": quads_ms,
                    "lines_ms": lines_ms,
                    "rest_ms": rest_ms,
                    "cursor_visible": cursor_visible,
                    "text": frame_text,
                }),
            );
        }
    }

    /// Record that the root `Render::render` pass finished building the
    /// element tree for a view. Frames are only produced when GPUI schedules a
    /// redraw (notify, input, window event, timer), so consecutive `frame`
    /// timestamps measure the actual repaint cadence.
    pub fn frame(
        &self,
        view: &str,
        detail: &str,
        session_id: Option<&str>,
        render_ms: f64,
        pending_deltas: usize,
    ) {
        if self.enabled() {
            self.record(
                "frame",
                serde_json::json!({
                    "view": view,
                    "detail": detail,
                    "session_id": session_id,
                    "render_ms": render_ms,
                    "pending_deltas": pending_deltas,
                }),
            );
        }
    }

    /// Record a repaint request that was actually forwarded to `cx.notify()`
    /// (suppressed no-op polls never emit this event). `reason` is a stable
    /// category used by scripts/perf/run-gui-refresh-rate.ps1.
    pub fn notify(&self, reason: &str) {
        if self.enabled() {
            self.record("notify", serde_json::json!({ "reason": reason }));
        }
    }

    pub fn active(&self, session_id: Option<&str>) {
        if self.enabled() {
            self.record(
                "active",
                serde_json::json!({ "session_id": session_id }),
            );
        }
    }
}


/// Zero-size paint marker appended as the last child of the GUI root (only
/// constructed when the probe is enabled). Its `paint` runs after the main
/// view content has been painted, so `frame_paint` records the completion
/// timestamp and duration of every rendered frame (render -> paint), including
/// views without a terminal (settings, empty state, dialogs).
///
/// `frame_paint` is a GPUI paint-submission timestamp: it does **not** include
/// GPU present / DWM composition / vsync, so it must not be reported as
/// on-screen latency.
#[cfg(feature = "gpu")]
pub(crate) struct FramePaintMarker {
    probe: std::sync::Arc<PerfProbe>,
    view: &'static str,
    render_started: std::time::Instant,
    prepaint_ms: f64,
}

#[cfg(feature = "gpu")]
impl FramePaintMarker {
    pub fn new(
        probe: std::sync::Arc<PerfProbe>,
        view: &'static str,
        render_started: std::time::Instant,
    ) -> Self {
        Self {
            probe,
            view,
            render_started,
            prepaint_ms: 0.0,
        }
    }
}

#[cfg(feature = "gpu")]
impl gpui::IntoElement for FramePaintMarker {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

#[cfg(feature = "gpu")]
impl gpui::Element for FramePaintMarker {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> (gpui::LayoutId, ()) {
        let mut style = gpui::Style::default();
        style.size.width = gpui::relative(0.).into();
        style.size.height = gpui::relative(0.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut gpui::Window,
        _cx: &mut gpui::App,
    ) -> Self::PrepaintState {
        if self.probe.enabled() {
            self.probe.record(
                "frame_prepaint",
                serde_json::json!({
                    "view": self.view,
                    "since_render_ms": self.render_started.elapsed().as_secs_f64() * 1000.0,
                }),
            );
        }
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut gpui::Window,
        _cx: &mut gpui::App,
    ) {
        if self.probe.enabled() {
            self.prepaint_ms = self.render_started.elapsed().as_secs_f64() * 1000.0;
            self.probe.record(
                "frame_paint",
                serde_json::json!({
                    "view": self.view,
                    "since_render_ms": self.prepaint_ms,
                }),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_probe_writes_nothing_and_env_enables_jsonl() {
        let probe = PerfProbe::disabled();
        assert!(!probe.enabled());
        probe.input("x", "s");

        let dir = std::env::temp_dir().join(format!(
            "rabby-probe-test-{}-{}",
            std::process::id(),
            epoch_micros()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("probe.jsonl");
        let probe = PerfProbe {
            file: Mutex::new(Some(OpenOptions::new().create(true).append(true).open(&path).unwrap())),
            path: Some(path.clone()),
            enabled: AtomicBool::new(true),
        };
        assert!(probe.enabled());
        probe.input("l", "s-1");
        probe.delta_recv("s-1", 7);
        let content = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 2);
        let first: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
        let second: serde_json::Value = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(first["event"], "input");
        assert_eq!(first["text"], "l");
        assert!(first["t_us"].as_u64().unwrap() > 0);
        assert_eq!(second["event"], "delta_recv");
        assert_eq!(second["seq"], 7);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn frame_notify_and_paint_extensions_record_expected_jsonl() {
        let dir = std::env::temp_dir().join(format!(
            "rabby-probe-refresh-test-{}-{}",
            std::process::id(),
            epoch_micros()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("probe.jsonl");
        let probe = PerfProbe {
            file: Mutex::new(Some(OpenOptions::new().create(true).append(true).open(&path).unwrap())),
            path: Some(path.clone()),
            enabled: AtomicBool::new(true),
        };
        probe.frame("terminal", "Terminal", Some("s-1"), 1.25, 3);
        probe.notify("delta_flush");
        probe.paint("s-1", 9, 2, 4, 2.5, 1.5, 1.0, 0.2, 0.5, 0.3, false, "hi");
        // Disabled probe must not write even when methods are called directly.
        PerfProbe::disabled().notify("delta_flush");
        let content = std::fs::read_to_string(&path).unwrap();
        let rows: Vec<serde_json::Value> = content
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["event"], "frame");
        assert_eq!(rows[0]["view"], "terminal");
        assert_eq!(rows[0]["detail"], "Terminal");
        assert_eq!(rows[0]["pending_deltas"], 3);
        assert!((rows[0]["render_ms"].as_f64().unwrap() - 1.25).abs() < 1e-9);
        assert_eq!(rows[1]["event"], "notify");
        assert_eq!(rows[1]["reason"], "delta_flush");
        assert_eq!(rows[2]["event"], "paint");
        assert_eq!(rows[2]["cursor_visible"], false);
        assert!((rows[2]["paint_ms"].as_f64().unwrap() - 2.5).abs() < 1e-9);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
