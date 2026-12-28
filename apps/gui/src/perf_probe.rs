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
}

impl PerfProbe {
    /// Disabled probe (used in tests / normal runs).
    pub fn disabled() -> Self {
        Self {
            file: Mutex::new(None),
            path: None,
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
        Self {
            file: Mutex::new(file),
            path: Some(path),
        }
    }

    pub fn enabled(&self) -> bool {
        self.path.is_some() && self.file.lock().map(|f| f.is_some()).unwrap_or(false)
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
                    "text": frame_text,
                }),
            );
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
}
