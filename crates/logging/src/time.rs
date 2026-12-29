//! Clocks, timestamps and file-name-safe time stamps (docs/08 §2).
//!
//! Content timestamps use RFC 3339 with millisecond precision in the configured
//! timezone (`local` or `utc`); file-name timestamps use a filesystem-safe
//! `YYYY-MM-DDTHH-MM-SS` form decoupled from the content format. Both use an
//! injectable [`Clock`] so rotation tests never sleep.

use std::sync::{
    atomic::{AtomicI64, Ordering},
    Arc,
};
use std::time::Duration;

use chrono::{DateTime, FixedOffset, Local, SecondsFormat, TimeZone as _, Utc};

use crate::config::{RotationSchedule, Timezone};

/// Injectable clock returning the current UTC instant.
pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}

/// Real system clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

/// Deterministic test clock controllable via [`ManualClock::set`] /
/// [`ManualClock::advance`].
#[derive(Debug)]
pub struct ManualClock {
    millis: AtomicI64,
}

impl ManualClock {
    pub fn new(at: DateTime<Utc>) -> Self {
        Self {
            millis: AtomicI64::new(at.timestamp_millis()),
        }
    }

    /// Create a deterministic clock from Unix epoch seconds (test helper).
    pub fn from_unix_seconds(secs: i64) -> Self {
        let at = DateTime::from_timestamp(secs, 0)
            .unwrap_or_else(|| DateTime::from_timestamp(0, 0).expect("epoch"));
        Self::new(at)
    }

    pub fn set(&self, at: DateTime<Utc>) {
        self.millis.store(at.timestamp_millis(), Ordering::SeqCst);
    }

    pub fn advance(&self, by: Duration) {
        self.millis
            .fetch_add(by.as_millis() as i64, Ordering::SeqCst);
    }

    pub fn now_utc(&self) -> DateTime<Utc> {
        DateTime::from_timestamp_millis(self.millis.load(Ordering::SeqCst))
            .unwrap_or_else(|| DateTime::from_timestamp(0, 0).expect("epoch"))
    }
}

impl Clock for ManualClock {
    fn now(&self) -> DateTime<Utc> {
        self.now_utc()
    }
}

impl<T: Clock + ?Sized> Clock for Arc<T> {
    fn now(&self) -> DateTime<Utc> {
        (**self).now()
    }
}

/// Formats timestamps in the configured timezone. Supports a fixed-offset
/// override purely for deterministic tests (otherwise `Local` uses the host
/// timezone).
#[derive(Debug, Clone, Copy)]
pub struct TimestampFormatter {
    timezone: Timezone,
    offset_override_minutes: Option<i32>,
}

impl TimestampFormatter {
    pub fn new(timezone: Timezone) -> Self {
        Self {
            timezone,
            offset_override_minutes: None,
        }
    }

    /// Test helper: pin the "local" offset (minutes east of UTC) so tests do
    /// not depend on the host timezone or DST transitions.
    pub fn with_fixed_offset(timezone: Timezone, offset_minutes: i32) -> Self {
        Self {
            timezone,
            offset_override_minutes: Some(offset_minutes),
        }
    }

    pub fn timezone(&self) -> Timezone {
        self.timezone
    }

    fn local(&self, dt: DateTime<Utc>) -> DateTime<FixedOffset> {
        if let Some(minutes) = self.offset_override_minutes {
            let offset = FixedOffset::east_opt(minutes * 60)
                .unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC offset"));
            return dt.with_timezone(&offset);
        }
        match self.timezone {
            Timezone::Utc => dt.with_timezone(&Utc).fixed_offset(),
            Timezone::Local => dt.with_timezone(&Local).fixed_offset(),
        }
    }

    /// RFC 3339 timestamp with milliseconds, e.g. `2026-12-23T21:30:00.123+08:00`
    /// (`...Z` for UTC).
    pub fn rfc3339(&self, dt: DateTime<Utc>) -> String {
        let local = self.local(dt);
        let use_z = self.timezone == Timezone::Utc && self.offset_override_minutes.is_none();
        local.to_rfc3339_opts(SecondsFormat::Millis, use_z)
    }

    /// Filesystem-safe timestamp, e.g. `2026-12-23T21-30-00`.
    pub fn file_stamp(&self, dt: DateTime<Utc>) -> String {
        self.local(dt).format("%Y-%m-%dT%H-%M-%S").to_string()
    }

    /// `YYYY-MM-DD` in the configured timezone.
    pub fn date(&self, dt: DateTime<Utc>) -> String {
        self.local(dt).format("%Y-%m-%d").to_string()
    }

    /// Filesystem-safe time `HH-MM-SS` in the configured timezone.
    pub fn safe_time(&self, dt: DateTime<Utc>) -> String {
        self.local(dt).format("%H-%M-%S").to_string()
    }

    /// `HH:MM:SS` in the configured timezone.
    pub fn time(&self, dt: DateTime<Utc>) -> String {
        self.local(dt).format("%H:%M:%S").to_string()
    }

    /// `HH:MM:SS.mmm` in the configured timezone.
    pub fn time_ms(&self, dt: DateTime<Utc>) -> String {
        self.local(dt).format("%H:%M:%S%.3f").to_string()
    }

    /// UTC offset rendered as `Z` (UTC without test override) or `+HH:MM`.
    pub fn offset(&self, dt: DateTime<Utc>) -> String {
        let use_z = self.timezone == Timezone::Utc && self.offset_override_minutes.is_none();
        if use_z {
            "Z".to_string()
        } else {
            self.local(dt).format("%:z").to_string()
        }
    }

    /// Rotation period identifier for the given schedule (`hourly`, `daily`,
    /// `weekly`); an empty string for [`RotationSchedule::None`].
    pub fn period_key(&self, dt: DateTime<Utc>, schedule: RotationSchedule) -> String {
        let local = self.local(dt);
        match schedule {
            RotationSchedule::Hourly => local.format("%Y-%m-%dT%H").to_string(),
            RotationSchedule::Daily => local.format("%Y-%m-%d").to_string(),
            RotationSchedule::Weekly => local.format("%G-W%V").to_string(),
            RotationSchedule::None => String::new(),
        }
    }

    /// Parse a file-name timestamp produced by [`Self::file_stamp`] back into
    /// UTC, interpreting it in this formatter's timezone. Used for
    /// `max_age_days` retention cleanup.
    pub fn parse_file_stamp(&self, stamp: &str) -> Option<DateTime<Utc>> {
        let naive = chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%dT%H-%M-%S").ok()?;
        if let Some(minutes) = self.offset_override_minutes {
            let offset = FixedOffset::east_opt(minutes * 60)?;
            return offset
                .from_local_datetime(&naive)
                .single()
                .map(|dt| dt.with_timezone(&Utc));
        }
        match self.timezone {
            Timezone::Utc => Some(naive.and_utc()),
            Timezone::Local => Local
                .from_local_datetime(&naive)
                .earliest()
                .map(|dt| dt.with_timezone(&Utc)),
        }
    }
}

impl Default for TimestampFormatter {
    fn default() -> Self {
        Self::new(Timezone::Local)
    }
}

/// Convenience wrapper around [`TimestampFormatter::rfc3339`].
pub fn format_timestamp(dt: DateTime<Utc>, timezone: Timezone) -> String {
    TimestampFormatter::new(timezone).rfc3339(dt)
}

/// Convenience wrapper around [`TimestampFormatter::file_stamp`].
pub fn format_file_stamp(dt: DateTime<Utc>, timezone: Timezone) -> String {
    TimestampFormatter::new(timezone).file_stamp(dt)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32, ms: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, h, mi, s).unwrap()
            + chrono::Duration::milliseconds(ms as i64)
    }

    #[test]
    fn rfc3339_respects_utc_and_fixed_local_offset() {
        let t = utc(2026, 12, 23, 13, 30, 0, 123);
        let utc_fmt = TimestampFormatter::new(Timezone::Utc);
        assert_eq!(utc_fmt.rfc3339(t), "2026-12-23T13:30:00.123Z");
        // +08:00 fixed offset used for deterministic local tests.
        let local_fmt = TimestampFormatter::with_fixed_offset(Timezone::Local, 8 * 60);
        assert_eq!(local_fmt.rfc3339(t), "2026-12-23T21:30:00.123+08:00");
        // Negative offset crossing the date boundary.
        let west_fmt = TimestampFormatter::with_fixed_offset(Timezone::Local, -5 * 60);
        assert_eq!(west_fmt.rfc3339(t), "2026-12-23T08:30:00.123-05:00");
    }

    #[test]
    fn file_stamp_is_filesystem_safe_and_decoupled_from_content_format() {
        let t = utc(2026, 12, 23, 13, 30, 0, 999);
        let local = TimestampFormatter::with_fixed_offset(Timezone::Local, 8 * 60);
        assert_eq!(local.file_stamp(t), "2026-12-23T21-30-00");
        assert!(local.file_stamp(t).chars().all(|c| !matches!(c, ':' | '.' | '+' | ' ')));
        let utc_fmt = TimestampFormatter::new(Timezone::Utc);
        assert_eq!(utc_fmt.file_stamp(t), "2026-12-23T13-30-00");
        // Round-trips back to the same second.
        assert_eq!(
            local.parse_file_stamp("2026-12-23T21-30-00"),
            Some(utc(2026, 12, 23, 13, 30, 0, 0))
        );
    }

    #[test]
    fn period_keys_follow_schedule_boundaries() {
        // 22:30 UTC == 06:30 next day at +08:00.
        let t = utc(2026, 12, 23, 22, 30, 0, 0);
        let f = TimestampFormatter::with_fixed_offset(Timezone::Local, 8 * 60);
        assert_eq!(f.period_key(t, RotationSchedule::Hourly), "2026-12-24T06");
        assert_eq!(f.period_key(t, RotationSchedule::Daily), "2026-12-24");
        let next_hour = t + chrono::Duration::hours(1);
        assert_eq!(
            f.period_key(t, RotationSchedule::Hourly),
            f.period_key(t + chrono::Duration::seconds(1), RotationSchedule::Hourly)
        );
        assert_ne!(
            f.period_key(t, RotationSchedule::Hourly),
            f.period_key(next_hour, RotationSchedule::Hourly)
        );
        // Weekly key stays stable within the same ISO week and changes on Monday.
        let monday = utc(2026, 12, 21, 0, 0, 0, 0);
        let sun = utc(2026, 12, 27, 23, 0, 0, 0);
        let next_mon = utc(2026, 12, 28, 0, 0, 0, 0);
        let utc_fmt = TimestampFormatter::new(Timezone::Utc);
        assert_eq!(
            utc_fmt.period_key(monday, RotationSchedule::Weekly),
            utc_fmt.period_key(sun, RotationSchedule::Weekly)
        );
        assert_ne!(
            utc_fmt.period_key(sun, RotationSchedule::Weekly),
            utc_fmt.period_key(next_mon, RotationSchedule::Weekly)
        );
        assert_eq!(utc_fmt.period_key(t, RotationSchedule::None), "");
    }

    #[test]
    fn manual_clock_can_be_advanced_deterministically() {
        let start = utc(2026, 1, 1, 0, 0, 0, 0);
        let clock = ManualClock::new(start);
        assert_eq!(clock.now(), start);
        clock.advance(Duration::from_secs(3600));
        assert_eq!(clock.now(), utc(2026, 1, 1, 1, 0, 0, 0));
        clock.set(utc(2026, 2, 1, 0, 0, 0, 0));
        assert_eq!(clock.now(), utc(2026, 2, 1, 0, 0, 0, 0));
    }
}
