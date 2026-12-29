//! Observable writer counters shared between the background writer loop and
//! callers (docs/08 §1: dropped/error counts must be observable).

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Mutex,
};

#[derive(Debug, Default)]
pub struct WriterStats {
    records: AtomicU64,
    bytes: AtomicU64,
    dropped: AtomicU64,
    errors: AtomicU64,
    rotations: AtomicU64,
    last_error: Mutex<Option<String>>,
}

/// Point-in-time snapshot of [`WriterStats`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WriterStatsSnapshot {
    pub records_written: u64,
    pub bytes_written: u64,
    pub dropped_records: u64,
    pub errors: u64,
    pub rotations: u64,
    pub last_error: Option<String>,
}

impl WriterStats {
    pub fn record_written(&self, bytes: u64) {
        self.records.fetch_add(1, Ordering::Relaxed);
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
    }

    pub fn record_dropped(&self) {
        self.dropped.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_error(&self, message: impl Into<String>) {
        self.errors.fetch_add(1, Ordering::Relaxed);
        let message = message.into();
        if let Ok(mut slot) = self.last_error.lock() {
            *slot = Some(message);
        }
    }

    pub fn record_rotation(&self) {
        self.rotations.fetch_add(1, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> WriterStatsSnapshot {
        WriterStatsSnapshot {
            records_written: self.records.load(Ordering::Relaxed),
            bytes_written: self.bytes.load(Ordering::Relaxed),
            dropped_records: self.dropped.load(Ordering::Relaxed),
            errors: self.errors.load(Ordering::Relaxed),
            rotations: self.rotations.load(Ordering::Relaxed),
            last_error: self.last_error.lock().ok().and_then(|g| g.clone()),
        }
    }
}
