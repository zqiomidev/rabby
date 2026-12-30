//! Rotating log file writer (docs/08 §3).
//!
//! Layout: active file `<dir>/<prefix>.log`; archives
//! `<dir>/<prefix>.<timestamp>[.<seq>].log` (`.log.gz` when `compress` is on).
//! Rotation triggers on time (`hourly`/`daily`/`weekly`) and/or size, whichever
//! comes first. Size rotation never splits a UTF-8 code point and prefers line
//! (`\n`) boundaries; when a single line exceeds the limit it is split on the
//! largest safe character boundary. Retention cleanup only ever deletes files
//! matching this writer's own `<prefix>.<timestamp>[.<seq>].log[.gz]` pattern.
//!
//! The writer is synchronous; asynchronous/non-blocking behaviour is provided
//! by [`crate::async_writer::AsyncLogWriter`] running it on a background thread.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use chrono::{DateTime, Utc};
use flate2::{write::GzEncoder, Compression};

use crate::{
    config::{ResolvedRotation, RotationSchedule},
    stats::WriterStats,
    time::{Clock, TimestampFormatter},
};

const DAY_SECONDS: i64 = 24 * 60 * 60;

/// Synchronous active-file + archive rotating writer.
pub struct RollingWriter {
    dir: PathBuf,
    prefix: String,
    formatter: TimestampFormatter,
    rotation: ResolvedRotation,
    max_size_bytes: u64,
    clock: Arc<dyn Clock>,
    stats: Arc<WriterStats>,
    archive_on_shutdown: bool,
    file: Option<File>,
    current_size: u64,
    /// Opening time of the active file (for `max_duration_hours`).
    opened_at: DateTime<Utc>,
    /// Newline count in the active file (for `max_lines`).
    line_count: u64,
    period_key: String,
}

impl RollingWriter {
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        dir: PathBuf,
        prefix: impl Into<String>,
        formatter: TimestampFormatter,
        rotation: ResolvedRotation,
        clock: Arc<dyn Clock>,
        stats: Arc<WriterStats>,
        archive_on_shutdown: bool,
    ) -> io::Result<Self> {
        Self::open_with_max_bytes(
            dir,
            prefix,
            formatter,
            rotation,
            None,
            clock,
            stats,
            archive_on_shutdown,
        )
    }

    /// Same as [`Self::open`] but allows overriding the size threshold in
    /// bytes (used by unit tests to exercise size rotation with tiny files).
    #[allow(clippy::too_many_arguments)]
    pub fn open_with_max_bytes(
        dir: PathBuf,
        prefix: impl Into<String>,
        formatter: TimestampFormatter,
        rotation: ResolvedRotation,
        max_size_bytes: Option<u64>,
        clock: Arc<dyn Clock>,
        stats: Arc<WriterStats>,
        archive_on_shutdown: bool,
    ) -> io::Result<Self> {
        fs::create_dir_all(&dir).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("failed to create log directory {}: {e}", dir.display()),
            )
        })?;
        let prefix = prefix.into();
        let active = dir.join(format!("{prefix}.log"));
        let (existing_len, existing_mtime) = match fs::metadata(&active) {
            Ok(meta) if meta.is_file() => (meta.len(), meta.modified().ok()),
            _ => (0, None),
        };
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&active)
            .map_err(|e| io::Error::new(e.kind(), format!("failed to open log file {}: {e}", active.display())))?;
        let now = clock.now();
        let base_dt = if existing_len > 0 {
            existing_mtime
                .map(DateTime::<Utc>::from)
                .unwrap_or(now)
        } else {
            now
        };
        let period_key = formatter.period_key(base_dt, rotation.schedule);
        let resolved_max = max_size_bytes.unwrap_or_else(|| rotation.max_size_bytes());
        let max_size_bytes = if resolved_max == 0 {
            u64::MAX
        } else {
            resolved_max
        };
        let line_count = if existing_len > 0 && rotation.max_lines > 0 {
            count_newlines_in_file(&active).unwrap_or(0)
        } else {
            0
        };
        Ok(Self {
            dir,
            prefix,
            formatter,
            rotation,
            max_size_bytes,
            clock,
            stats,
            archive_on_shutdown,
            file: Some(file),
            current_size: existing_len,
            opened_at: base_dt,
            line_count,
            period_key,
        })
    }

    pub fn active_path(&self) -> PathBuf {
        self.dir.join(format!("{}.log", self.prefix))
    }

    pub fn current_size(&self) -> u64 {
        self.current_size
    }

    /// Append raw bytes, rotating by time, duration, line count and size as
    /// needed (whichever comes first).
    pub fn write_bytes(&mut self, data: &[u8]) -> io::Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        let now = self.clock.now();
        self.rotate_by_time_if_needed(now)?;

        let mut remaining = data;
        while !remaining.is_empty() {
            if self.rotation.max_lines > 0 && self.line_count >= self.rotation.max_lines {
                self.rotate(now)?;
            }
            let seg_len = if self.rotation.max_lines > 0 {
                let budget = (self.rotation.max_lines - self.line_count)
                    .min(usize::MAX as u64) as usize;
                segment_end_after_newlines(remaining, budget)
            } else {
                remaining.len()
            };
            let seg_len = seg_len.max(1).min(remaining.len());
            self.write_segment(&remaining[..seg_len], now)?;
            remaining = &remaining[seg_len..];
        }
        Ok(())
    }

    fn write_segment(&mut self, data: &[u8], now: DateTime<Utc>) -> io::Result<()> {
        let mut remaining = data;
        while !remaining.is_empty() {
            if self.max_size_bytes != u64::MAX && self.current_size >= self.max_size_bytes {
                self.rotate(now)?;
                continue;
            }
            let avail_u64 = if self.max_size_bytes == u64::MAX {
                u64::MAX
            } else {
                self.max_size_bytes - self.current_size
            };
            let avail = usize::try_from(avail_u64).unwrap_or(usize::MAX);
            if remaining.len() <= avail {
                self.write_raw(remaining)?;
                break;
            }
            // The record does not fit in the remaining space of this file.
            let window = &remaining[..avail];
            if let Some(pos) = window.iter().rposition(|&b| b == b'\n') {
                // Write complete lines up to the last newline that fits.
                let cut = pos + 1;
                self.write_raw(&remaining[..cut])?;
                remaining = &remaining[cut..];
                continue;
            }
            if self.current_size > 0 {
                // Avoid splitting a line across files when a fresh file can hold it.
                self.rotate(now)?;
                continue;
            }
            // Fresh file and a single line/chunk larger than the size limit:
            // split at the largest UTF-8 character boundary that fits.
            let mut cut = floor_char_boundary(remaining, avail.min(remaining.len()));
            if cut == 0 {
                cut = first_char_len(remaining);
            }
            let cut = cut.min(remaining.len());
            self.write_raw(&remaining[..cut])?;
            remaining = &remaining[cut..];
        }
        Ok(())
    }

    /// Flush buffered data to the OS (writes are unbuffered, so this is a
    /// no-op beyond surfacing an already-closed writer).
    pub fn flush(&mut self) -> io::Result<()> {
        match self.file.as_mut() {
            Some(file) => file.flush(),
            None => Ok(()),
        }
    }

    /// Close the active file. When `archive_on_shutdown` is set (session logs),
    /// the active file is finalized into an archive (compressed if configured).
    pub fn finish(&mut self) -> io::Result<()> {
        let Some(file) = self.file.take() else {
            return Ok(());
        };
        let _ = file.sync_data();
        drop(file);
        if self.archive_on_shutdown && self.current_size > 0 {
            let active = self.active_path();
            let now = self.clock.now();
            if active.is_file() {
                match self.archive_active(&active, now) {
                    Ok(()) => {
                        self.stats.record_rotation();
                        self.cleanup(now);
                    }
                    Err(e) => self
                        .stats
                        .record_error(format!("failed to archive log on close: {e}")),
                }
            }
        }
        self.current_size = 0;
        self.line_count = 0;
        Ok(())
    }

    fn open_active(&mut self, now: DateTime<Utc>) -> io::Result<()> {
        let active = self.active_path();
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&active)
            .map_err(|e| io::Error::new(e.kind(), format!("failed to open log file {}: {e}", active.display())))?;
        self.file = Some(file);
        self.current_size = 0;
        self.line_count = 0;
        self.opened_at = now;
        Ok(())
    }

    fn write_raw(&mut self, bytes: &[u8]) -> io::Result<()> {
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::Other, "log writer is closed"))?;
        file.write_all(bytes)?;
        self.current_size += bytes.len() as u64;
        self.line_count += bytes.iter().filter(|&&b| b == b'\n').count() as u64;
        Ok(())
    }

    fn rotate_by_time_if_needed(&mut self, now: DateTime<Utc>) -> io::Result<()> {
        if self.rotation.max_duration_hours > 0 {
            let max_secs = self.rotation.max_duration_hours as i64 * 60 * 60;
            if now.signed_duration_since(self.opened_at).num_seconds() >= max_secs {
                if self.current_size > 0 {
                    self.rotate(now)?;
                } else {
                    self.opened_at = now;
                }
                return Ok(());
            }
        }
        if self.rotation.schedule == RotationSchedule::None {
            return Ok(());
        }
        let key = self.formatter.period_key(now, self.rotation.schedule);
        if key != self.period_key {
            if self.current_size > 0 {
                self.rotate(now)?;
            } else {
                self.period_key = key;
            }
        }
        Ok(())
    }

    /// Close the active file, archive it, apply retention and open a fresh
    /// active file. Records errors in stats and never deletes unrelated files.
    fn rotate(&mut self, now: DateTime<Utc>) -> io::Result<()> {
        if let Some(file) = self.file.take() {
            let _ = file.sync_data();
            drop(file);
        }
        let active = self.active_path();
        if self.current_size > 0 && active.is_file() {
            match self.archive_active(&active, now) {
                Ok(()) => {
                    self.stats.record_rotation();
                    self.cleanup(now);
                }
                Err(e) => {
                    self.stats
                        .record_error(format!("failed to archive log file: {e}"));
                }
            }
        } else {
            let _ = fs::remove_file(&active);
        }
        self.period_key = self.formatter.period_key(now, self.rotation.schedule);
        self.open_active(now)
    }

    /// Rename (or compress + remove) the active file to its archive name.
    fn archive_active(&self, active: &Path, now: DateTime<Utc>) -> io::Result<()> {
        let base = self.archive_base_name(now);
        let plain = self.dir.join(format!("{base}.log"));
        let gz = self.dir.join(format!("{base}.log.gz"));

        if self.rotation.compress {
            match compress_file(active, &gz) {
                Ok(()) => {
                    if let Err(e) = fs::remove_file(active) {
                        self.stats.record_error(format!(
                            "failed to remove active log after compression: {e}"
                        ));
                    }
                    return Ok(());
                }
                Err(e) => {
                    // Graceful degradation: keep the data as an uncompressed archive.
                    self.stats.record_error(format!(
                        "log compression failed, falling back to uncompressed archive: {e}"
                    ));
                    let _ = fs::remove_file(&gz);
                }
            }
        }

        match fs::rename(active, &plain) {
            Ok(()) => Ok(()),
            Err(rename_err) => match fs::copy(active, &plain).and_then(|_| fs::remove_file(active)) {
                Ok(()) => Ok(()),
                Err(copy_err) => {
                    let _ = fs::remove_file(&plain);
                    // Truncate the active file so a size-triggered rotation cannot spin.
                    let _ = File::create(active);
                    Err(io::Error::new(
                        copy_err.kind(),
                        format!(
                            "rename active log failed ({rename_err}); copy fallback failed ({copy_err})"
                        ),
                    ))
                }
            },
        }
    }

    fn archive_base_name(&self, now: DateTime<Utc>) -> String {
        let stamp = self.formatter.file_stamp(now);
        let mut seq = 0u32;
        loop {
            let base = if seq == 0 {
                format!("{}.{}", self.prefix, stamp)
            } else {
                format!("{}.{}.{}", self.prefix, stamp, seq)
            };
            let plain = self.dir.join(format!("{base}.log"));
            let gz = self.dir.join(format!("{base}.log.gz"));
            if !plain.exists() && !gz.exists() {
                return base;
            }
            seq = seq.saturating_add(1);
            if seq > 100_000 {
                return base;
            }
        }
    }

    /// Apply `max_age_days` and `max_files` retention to archives belonging to
    /// this writer's prefix only.
    fn cleanup(&self, now: DateTime<Utc>) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        let mut archives: Vec<(String, u32, PathBuf, Option<DateTime<Utc>>)> = Vec::new();
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else { continue };
            if !file_type.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some((stamp, seq)) = parse_archive_name(&self.prefix, &name) else {
                continue;
            };
            let time = self.formatter.parse_file_stamp(&stamp);
            archives.push((stamp, seq, entry.path(), time));
        }
        // Oldest first (file stamp is fixed-width so lexical order is chronological).
        archives.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));

        let mut kept: Vec<(String, u32, PathBuf, Option<DateTime<Utc>>)> = Vec::new();
        if self.rotation.max_age_days > 0 {
            let cutoff = now - chrono::Duration::seconds(self.rotation.max_age_days as i64 * DAY_SECONDS);
            for item in archives {
                match item.3 {
                    Some(t) if t < cutoff => self.remove_archive(&item.2),
                    _ => kept.push(item),
                }
            }
        } else {
            kept = archives;
        }

        if self.rotation.max_files > 0 {
            let max = self.rotation.max_files as usize;
            if kept.len() > max {
                let remove_count = kept.len() - max;
                for item in kept.drain(..remove_count) {
                    self.remove_archive(&item.2);
                }
            }
        }
    }

    fn remove_archive(&self, path: &Path) {
        if let Err(e) = fs::remove_file(path) {
            self.stats.record_error(format!(
                "failed to remove expired log archive {}: {e}",
                path.display()
            ));
        }
    }
}

impl Drop for RollingWriter {
    fn drop(&mut self) {
        // Best effort: close the file handle; archiving is driven by finish().
        if let Some(file) = self.file.take() {
            let _ = file.sync_data();
        }
    }
}

fn count_newlines_in_file(path: &Path) -> io::Result<u64> {
    let mut file = File::open(path)?;
    let mut buf = [0u8; 64 * 1024];
    let mut lines = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        lines += buf[..n].iter().filter(|&&b| b == b'\n').count() as u64;
    }
    Ok(lines)
}

/// Byte length of the prefix of `data` ending right after the `budget`-th
/// newline (or `data.len()` when fewer newlines exist). `budget` must be > 0.
fn segment_end_after_newlines(data: &[u8], budget: usize) -> usize {
    if budget == 0 {
        return 0;
    }
    let mut seen = 0usize;
    for (idx, &b) in data.iter().enumerate() {
        if b == b'\n' {
            seen += 1;
            if seen >= budget {
                return idx + 1;
            }
        }
    }
    data.len()
}

fn compress_file(src: &Path, dst_gz: &Path) -> io::Result<()> {
    let mut input = File::open(src)?;
    let out = File::create(dst_gz)?;
    let mut encoder = GzEncoder::new(out, Compression::default());
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        encoder.write_all(&buf[..n])?;
    }
    let out = encoder.finish()?;
    out.sync_all()?;
    Ok(())
}

fn floor_char_boundary(bytes: &[u8], mut idx: usize) -> usize {
    if idx >= bytes.len() {
        return bytes.len();
    }
    while idx > 0 && (bytes[idx] & 0xC0) == 0x80 {
        idx -= 1;
    }
    idx
}

fn first_char_len(bytes: &[u8]) -> usize {
    match bytes.first() {
        Some(b) if b & 0x80 == 0 => 1,
        Some(b) if b & 0xE0 == 0xC0 => 2,
        Some(b) if b & 0xF0 == 0xE0 => 3,
        Some(b) if b & 0xF8 == 0xF0 => 4,
        Some(_) => 1,
        None => 0,
    }
}

/// Parse `<prefix>.<YYYY-MM-DDTHH-MM-SS>[.<seq>].log[.gz]` belonging to
/// `prefix`. Returns `(timestamp, seq)`. Anything else returns `None`.
fn parse_archive_name(prefix: &str, file_name: &str) -> Option<(String, u32)> {
    let rest = file_name.strip_prefix(prefix)?.strip_prefix('.')?;
    let rest = rest
        .strip_suffix(".log.gz")
        .or_else(|| rest.strip_suffix(".log"))?;
    let mut parts = rest.split('.');
    let stamp = parts.next()?;
    if !is_file_stamp(stamp) {
        return None;
    }
    let seq = match parts.next() {
        Some(s) if !s.is_empty() => s.parse::<u32>().ok()?,
        Some(_) => return None,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((stamp.to_string(), seq))
}

fn is_file_stamp(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 19 {
        return false;
    }
    const PATTERN: &[u8; 19] = b"dddd-dd-ddTdd-dd-dd";
    bytes.iter().zip(PATTERN.iter()).all(|(b, p)| match p {
        b'd' => b.is_ascii_digit(),
        other => b == other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::ManualClock;
    use crate::config::Timezone;
    use chrono::TimeZone as _;

    fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, h, mi, s).unwrap()
    }

    fn fmt() -> TimestampFormatter {
        TimestampFormatter::with_fixed_offset(Timezone::Local, 8 * 60)
    }

    fn rotation(schedule: RotationSchedule, max_size_mb: u64, max_files: u32, max_age_days: u32, compress: bool) -> ResolvedRotation {
        ResolvedRotation {
            schedule,
            max_size_mb,
            max_files,
            max_age_days,
            compress,
            max_duration_hours: 0,
            max_lines: 0,
        }
    }

    fn list_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn open_writer(
        dir: &Path,
        prefix: &str,
        rot: ResolvedRotation,
        max_bytes: Option<u64>,
        clock: Arc<ManualClock>,
        archive_on_shutdown: bool,
    ) -> (RollingWriter, Arc<WriterStats>) {
        let stats = Arc::new(WriterStats::default());
        let writer = RollingWriter::open_with_max_bytes(
            dir.to_path_buf(),
            prefix,
            fmt(),
            rot,
            max_bytes,
            clock,
            Arc::clone(&stats),
            archive_on_shutdown,
        )
        .unwrap();
        (writer, stats)
    }

    #[test]
    fn creates_missing_directories_and_active_file() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("nested").join("logs");
        let clock = Arc::new(ManualClock::new(utc(2026, 12, 23, 10, 0, 0)));
        let (mut w, _) = open_writer(&dir, "app", rotation(RotationSchedule::None, 20, 10, 14, false), None, clock, false);
        w.write_bytes(b"hello\n").unwrap();
        assert!(dir.is_dir());
        assert_eq!(fs::read_to_string(dir.join("app.log")).unwrap(), "hello\n");
    }

    #[test]
    fn time_rotation_daily_and_weekly_use_injected_clock() {
        let tmp = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new(utc(2026, 12, 23, 13, 30, 0))); // 21:30 +08
        let (mut w, stats) = open_writer(
            tmp.path(),
            "rabby",
            rotation(RotationSchedule::Daily, 20, 10, 0, false),
            None,
            Arc::clone(&clock),
            false,
        );
        w.write_bytes(b"day1\n").unwrap();
        clock.set(utc(2026, 12, 23, 15, 59, 59)); // 23:59:59 +08 same day
        w.write_bytes(b"day1b\n").unwrap();
        assert_eq!(fs::read_to_string(tmp.path().join("rabby.log")).unwrap(), "day1\nday1b\n");
        // Cross local midnight (+08): 2026-12-24T00:00:01+08:00
        clock.set(utc(2026, 12, 23, 16, 0, 1));
        w.write_bytes(b"day2\n").unwrap();
        let names = list_names(tmp.path());
        assert_eq!(names, vec!["rabby.2026-12-24T00-00-01.log", "rabby.log"]);
        assert_eq!(
            fs::read_to_string(tmp.path().join("rabby.2026-12-24T00-00-01.log")).unwrap(),
            "day1\nday1b\n"
        );
        assert_eq!(fs::read_to_string(tmp.path().join("rabby.log")).unwrap(), "day2\n");
        assert_eq!(stats.snapshot().rotations, 1);
    }

    #[test]
    fn time_rotation_hourly_and_weekly() {
        let tmp = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new(utc(2026, 12, 21, 10, 59, 0)));
        let (mut w, _) = open_writer(
            tmp.path(),
            "h",
            rotation(RotationSchedule::Hourly, 20, 100, 0, false),
            None,
            Arc::clone(&clock),
            false,
        );
        w.write_bytes(b"a\n").unwrap();
        clock.set(utc(2026, 12, 21, 11, 0, 0));
        w.write_bytes(b"b\n").unwrap();
        // Rotation happens at 11:00 UTC == 19:00 +08:00; archive is stamped at rotation time.
        assert!(tmp.path().join("h.2026-12-21T19-00-00.log").is_file());
        assert_eq!(fs::read_to_string(tmp.path().join("h.log")).unwrap(), "b\n");

        let tmp2 = tempfile::tempdir().unwrap();
        // 15:00 UTC == Sunday 23:00 at +08:00; next instant is Monday 00:01 local.
        let clock2 = Arc::new(ManualClock::new(utc(2026, 12, 27, 15, 0, 0)));
        let (mut w2, _) = open_writer(
            tmp2.path(),
            "wk",
            rotation(RotationSchedule::Weekly, 20, 100, 0, false),
            None,
            Arc::clone(&clock2),
            false,
        );
        w2.write_bytes(b"sun\n").unwrap();
        clock2.set(utc(2026, 12, 27, 16, 1, 0)); // Monday 00:01 +08
        w2.write_bytes(b"mon\n").unwrap();
        let names = list_names(tmp2.path());
        assert!(names.iter().any(|n| n.starts_with("wk.2026-12-28T00-01-00")), "{names:?}");
    }

    #[test]
    fn size_rotation_keeps_lines_and_utf8_intact() {
        let tmp = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new(utc(2026, 12, 23, 0, 0, 0)));
        let (mut w, stats) = open_writer(
            tmp.path(),
            "sess",
            rotation(RotationSchedule::None, 20, 100, 0, false),
            Some(64),
            Arc::clone(&clock),
            false,
        );
        // Each line is 19 bytes; 10 lines => must rotate before crossing 64 bytes,
        // always on a newline boundary.
        let mut all = String::new();
        for i in 0..10 {
            let line = format!("line-{i:02}-abcdefghij\n");
            assert_eq!(line.len(), 19);
            all.push_str(&line);
            w.write_bytes(line.as_bytes()).unwrap();
        }
        let names = list_names(tmp.path());
        assert!(names.len() >= 4, "expected multiple archives: {names:?}");
        assert!(stats.snapshot().rotations >= 3);
        // No archive/active file may exceed the limit; every file ends on a newline
        // and concatenation preserves the exact byte stream.
        let mut combined = String::new();
        let active = fs::read_to_string(tmp.path().join("sess.log")).unwrap();
        combined.push_str(&active);
        for name in &names {
            if name == "sess.log" {
                continue;
            }
            let content = fs::read_to_string(tmp.path().join(name)).unwrap();
            assert!(content.len() <= 64, "{name} exceeded limit: {}", content.len());
            assert!(content.ends_with('\n'), "{name} split a line: {content:?}");
            combined.push_str(&content);
        }
        // Sort by file name order is not chronological for archives with same stamp,
        // so verify total multiset of lines instead of exact order.
        let mut expected_lines: Vec<&str> = all.lines().collect();
        let mut got_lines: Vec<&str> = combined.lines().collect();
        expected_lines.sort();
        got_lines.sort();
        assert_eq!(expected_lines, got_lines);
    }

    #[test]
    fn size_rotation_never_splits_multibyte_chars_in_long_line() {
        let tmp = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new(utc(2026, 12, 23, 0, 0, 0)));
        let (mut w, _) = open_writer(
            tmp.path(),
            "utf8",
            rotation(RotationSchedule::None, 20, 100, 0, false),
            Some(32),
            Arc::clone(&clock),
            false,
        );
        // No newlines at all: one long run of 3-byte CJK chars + 4-byte emoji.
        let payload = "你好世界终端日志测试😀".repeat(4);
        w.write_bytes(payload.as_bytes()).unwrap();
        let names = list_names(tmp.path());
        assert!(names.len() > 1, "{names:?}");
        let mut combined = String::new();
        for name in &names {
            let content = fs::read_to_string(tmp.path().join(name)).unwrap();
            assert!(std::str::from_utf8(content.as_bytes()).is_ok());
            assert!(content.len() <= 32 || content.chars().count() <= 2, "{name}: {}", content.len());
            combined.push_str(&content);
        }
        let mut a: Vec<char> = payload.chars().collect();
        let mut b: Vec<char> = combined.chars().collect();
        a.sort();
        b.sort();
        // Names are sorted lexically; same-second archives have `.1` etc.; active first.
        // Compare character multisets to prove no byte was lost or corrupted.
        assert_eq!(a, b);
    }

    #[test]
    fn archive_naming_uses_seq_when_timestamp_collides() {
        let tmp = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new(utc(2026, 12, 23, 0, 0, 0)));
        let (mut w, _) = open_writer(
            tmp.path(),
            "multi",
            rotation(RotationSchedule::None, 20, 100, 0, false),
            Some(16),
            Arc::clone(&clock),
            false,
        );
        for _ in 0..6 {
            w.write_bytes(b"0123456789ABCDE\n").unwrap(); // exactly 16 bytes
        }
        let names = list_names(tmp.path());
        let archives: Vec<&String> = names.iter().filter(|n| *n != "multi.log").collect();
        assert_eq!(archives.len(), 5, "{names:?}");
        assert!(archives.contains(&&"multi.2026-12-23T08-00-00.log".to_string()), "{names:?}");
        assert!(archives.contains(&&"multi.2026-12-23T08-00-00.1.log".to_string()), "{names:?}");
        assert!(archives.contains(&&"multi.2026-12-23T08-00-00.2.log".to_string()), "{names:?}");
    }

    #[test]
    fn retention_max_files_and_age_and_prefix_isolation() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        // Unrelated files that must never be deleted.
        fs::write(dir.join("other.2026-01-01T00-00-00.log"), "keep").unwrap();
        fs::write(dir.join("app.log"), "active").unwrap();
        fs::write(dir.join("app.bak"), "keep").unwrap();
        fs::write(dir.join("app-extra.2020-01-01T00-00-00.log"), "keep").unwrap();
        fs::write(dir.join("app.not-a-timestamp.log"), "keep").unwrap();
        // Old archives for our prefix.
        for day in 1..=5u32 {
            let name = format!("app.2026-12-0{day}T0{day}-00-00.log");
            fs::write(dir.join(name), format!("day{day}")).unwrap();
        }
        let clock = Arc::new(ManualClock::new(utc(2026, 12, 10, 0, 0, 0)));
        // Schedule None so no time rotation; max_files=2 keeps newest two,
        // max_age_days=20 removes nothing (all within 20 days of Dec 10).
        {
            let (mut w, _) = open_writer(
                dir,
                "app",
                rotation(RotationSchedule::None, 20, 2, 20, false),
                Some(8),
                Arc::clone(&clock),
                false,
            );
            // Append active content then force size rotation.
            w.write_bytes(b"new-line-\n").unwrap();
            w.write_bytes(b"another-line\n").unwrap();
        }
        let names = list_names(dir);
        let app_archives: Vec<&String> = names
            .iter()
            .filter(|n| n.starts_with("app.2026-12"))
            .collect();
        // One new archive added (2026-12-10...), total was 5+1=6, max_files=2 -> 2 remain.
        assert_eq!(app_archives.len(), 2, "{names:?}");
        assert!(names.contains(&"other.2026-01-01T00-00-00.log".to_string()));
        assert!(names.contains(&"app.bak".to_string()));
        assert!(names.contains(&"app-extra.2020-01-01T00-00-00.log".to_string()));
        assert!(names.contains(&"app.not-a-timestamp.log".to_string()));

        // Age cleanup: archives from Dec 1 are older than 5 days at Dec 10.
        let tmp2 = tempfile::tempdir().unwrap();
        let dir2 = tmp2.path();
        fs::write(dir2.join("sess.2026-11-20T00-00-00.log"), "old").unwrap();
        fs::write(dir2.join("sess.2026-12-09T00-00-00.log"), "recent").unwrap();
        let clock2 = Arc::new(ManualClock::new(utc(2026, 12, 10, 0, 0, 0)));
        {
            let (_w, _) = open_writer(
                dir2,
                "sess",
                rotation(RotationSchedule::None, 20, 100, 5, false),
                Some(8),
                Arc::clone(&clock2),
                false,
            );
        }
        // Trigger cleanup via a rotation.
        let clock3 = Arc::new(ManualClock::new(utc(2026, 12, 10, 1, 0, 0)));
        {
            let (mut w, _) = open_writer(
                dir2,
                "sess",
                rotation(RotationSchedule::None, 20, 100, 5, false),
                Some(8),
                Arc::clone(&clock3),
                false,
            );
            w.write_bytes(b"hello123\n").unwrap();
            w.write_bytes(b"hello456\n").unwrap();
        }
        let names2 = list_names(dir2);
        assert!(!names2.contains(&"sess.2026-11-20T00-00-00.log".to_string()), "{names2:?}");
        assert!(names2.contains(&"sess.2026-12-09T00-00-00.log".to_string()), "{names2:?}");
    }

    #[test]
    fn compression_produces_valid_gzip_and_removes_plain_archive() {
        let tmp = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new(utc(2026, 12, 23, 0, 0, 0)));
        let (mut w, stats) = open_writer(
            tmp.path(),
            "gz",
            rotation(RotationSchedule::None, 20, 100, 0, true),
            Some(32),
            Arc::clone(&clock),
            false,
        );
        let line = "compressible-line-0123456789\n";
        for _ in 0..4 {
            w.write_bytes(line.as_bytes()).unwrap();
        }
        let names = list_names(tmp.path());
        let gz_files: Vec<&String> = names.iter().filter(|n| n.ends_with(".log.gz")).collect();
        assert!(!gz_files.is_empty(), "{names:?}");
        assert!(!names.iter().any(|n| n.ends_with(".log") && n != "gz.log"), "{names:?}");
        let mut total = 0usize;
        for name in &names {
            if let Some(stem) = name.strip_suffix(".log.gz") {
                let mut decoder = flate2::read::GzDecoder::new(File::open(tmp.path().join(name)).unwrap());
                let mut s = String::new();
                decoder.read_to_string(&mut s).unwrap();
                assert!(s.ends_with('\n'));
                total += s.lines().count();
                assert!(stem.starts_with("gz.2026-12-23T"));
            }
        }
        let active = fs::read_to_string(tmp.path().join("gz.log")).unwrap();
        total += active.lines().count();
        assert_eq!(total, 4);
        assert_eq!(stats.snapshot().errors, 0, "{:?}", stats.snapshot());
    }

    #[test]
    fn archive_on_shutdown_finalizes_active_file() {
        let tmp = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new(utc(2026, 12, 23, 13, 30, 0)));
        {
            let (mut w, stats) = open_writer(
                tmp.path(),
                "prof-s1",
                rotation(RotationSchedule::Daily, 20, 10, 0, false),
                None,
                Arc::clone(&clock),
                true,
            );
            w.write_bytes(b"output\r\n").unwrap();
            w.finish().unwrap();
            assert_eq!(stats.snapshot().rotations, 1);
        }
        let names = list_names(tmp.path());
        assert_eq!(names, vec!["prof-s1.2026-12-23T21-30-00.log"]);
        assert_eq!(
            fs::read_to_string(tmp.path().join(&names[0])).unwrap(),
            "output\r\n"
        );
    }

    #[test]
    fn open_fails_cleanly_when_dir_is_a_file() {
        let tmp = tempfile::tempdir().unwrap();
        let bogus = tmp.path().join("not-a-dir");
        fs::write(&bogus, "x").unwrap();
        let stats = Arc::new(WriterStats::default());
        let res = RollingWriter::open(
            bogus,
            "app",
            fmt(),
            rotation(RotationSchedule::Daily, 20, 10, 0, false),
            Arc::new(ManualClock::new(utc(2026, 12, 23, 0, 0, 0))),
            stats,
            false,
        );
        assert!(res.is_err());
    }

    #[test]
    fn parse_archive_name_accepts_only_own_pattern() {
        assert_eq!(
            parse_archive_name("rabby", "rabby.2026-12-23T21-30-00.log"),
            Some(("2026-12-23T21-30-00".into(), 0))
        );
        assert_eq!(
            parse_archive_name("rabby", "rabby.2026-12-23T21-30-00.2.log.gz"),
            Some(("2026-12-23T21-30-00".into(), 2))
        );
        assert_eq!(parse_archive_name("rabby", "rabby.log"), None);
        assert_eq!(parse_archive_name("rabby", "rabby.2026-12-23T21-30-00.log.tmp"), None);
        assert_eq!(parse_archive_name("rabby", "rabby-x.2026-12-23T21-30-00.log"), None);
        assert_eq!(parse_archive_name("rabby", "rabby.2026-12-23T21-30-00.x.log"), None);
        assert_eq!(parse_archive_name("rabby", "rabby.2026-12-23T21-30-00.extra.log"), None);
    }

    #[test]
    fn max_lines_rotates_at_line_boundaries_without_splitting_lines() {
        let tmp = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new(utc(2026, 12, 23, 10, 0, 0)));
        let mut rot = rotation(RotationSchedule::None, 20, 100, 0, false);
        rot.max_lines = 2;
        let (mut w, stats) = open_writer(
            tmp.path(),
            "lines",
            rot,
            None,
            Arc::clone(&clock),
            false,
        );
        w.write_bytes(b"a\nb\nc\nd\ne\n").unwrap();
        assert_eq!(stats.snapshot().rotations, 2, "{:?}", stats.snapshot());
        assert_eq!(fs::read_to_string(tmp.path().join("lines.log")).unwrap(), "e\n");
        let names: Vec<String> = list_names(tmp.path())
            .into_iter()
            .filter(|n| n != "lines.log")
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        let mut contents: Vec<String> = names
            .iter()
            .map(|n| fs::read_to_string(tmp.path().join(n)).unwrap())
            .collect();
        contents.sort();
        assert_eq!(contents, vec!["a\nb\n".to_string(), "c\nd\n".to_string()]);

        // A line budget spanning partial writes keeps lines intact too.
        let tmp2 = tempfile::tempdir().unwrap();
        let clock2 = Arc::new(ManualClock::new(utc(2026, 12, 23, 10, 0, 0)));
        let mut rot2 = rotation(RotationSchedule::None, 20, 100, 0, false);
        rot2.max_lines = 1;
        let (mut w2, _) = open_writer(tmp2.path(), "one", rot2, None, clock2, false);
        w2.write_bytes(b"first\nsecond\nthird").unwrap();
        assert_eq!(fs::read_to_string(tmp2.path().join("one.log")).unwrap(), "third");
        let archived: Vec<String> = list_names(tmp2.path())
            .into_iter()
            .filter(|n| n != "one.log")
            .map(|n| fs::read_to_string(tmp2.path().join(n)).unwrap())
            .collect();
        assert_eq!(archived.len(), 2);
        assert!(archived.iter().all(|c| c.ends_with('\n')), "{archived:?}");
    }

    #[test]
    fn max_duration_hours_rotates_active_file_on_a_wall_clock_boundary() {
        let tmp = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new(utc(2026, 12, 23, 10, 0, 0)));
        let mut rot = rotation(RotationSchedule::None, 20, 100, 0, false);
        rot.max_duration_hours = 2;
        let (mut w, stats) = open_writer(
            tmp.path(),
            "dur",
            rot,
            None,
            Arc::clone(&clock),
            false,
        );
        w.write_bytes(b"t0\n").unwrap();
        clock.advance(std::time::Duration::from_secs(3600));
        w.write_bytes(b"t1\n").unwrap();
        assert_eq!(stats.snapshot().rotations, 0);
        assert_eq!(
            fs::read_to_string(tmp.path().join("dur.log")).unwrap(),
            "t0\nt1\n"
        );
        clock.advance(std::time::Duration::from_secs(3600));
        w.write_bytes(b"t2\n").unwrap();
        assert_eq!(stats.snapshot().rotations, 1);
        let names = list_names(tmp.path());
        assert!(
            names.iter().any(|n| n == "dur.2026-12-23T20-00-00.log"),
            "{names:?}"
        );
        assert_eq!(fs::read_to_string(tmp.path().join("dur.log")).unwrap(), "t2\n");
    }
}
