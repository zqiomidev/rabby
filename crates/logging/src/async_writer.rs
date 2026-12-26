//! Non-blocking, bounded-queue log writer (docs/09 §1: a full queue or slow
//! disk must never block the terminal Actor / UI).
//!
//! Callers use [`AsyncLogWriter::enqueue`], which only does a `try_send` into a
//! bounded channel and counts drops; a dedicated background thread owns the
//! [`RollingWriter`] and performs disk I/O, compression, rotations and cleanup.

use std::{
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::{
    rotation::RollingWriter,
    stats::{WriterStats, WriterStatsSnapshot},
};

/// Sink contract executed on the background writer thread.
pub trait LogSink: Send {
    fn write(&mut self, data: &[u8]) -> io::Result<()>;
    fn flush(&mut self) -> io::Result<()>;
    fn finish(&mut self) -> io::Result<()>;
}

impl LogSink for RollingWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        self.write_bytes(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        RollingWriter::flush(self)
    }

    fn finish(&mut self) -> io::Result<()> {
        RollingWriter::finish(self)
    }
}

enum WriterMessage {
    Data(Vec<u8>),
    Flush(mpsc::Sender<()>),
    Shutdown(mpsc::Sender<()>),
}

/// Default timeout used when flushing/finalizing during Drop.
pub const DROP_FLUSH_TIMEOUT: Duration = Duration::from_millis(500);

/// Handle to the bounded queue + background writer thread.
pub struct AsyncLogWriter {
    tx: SyncSender<WriterMessage>,
    stats: Arc<WriterStats>,
    closed: AtomicBool,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl AsyncLogWriter {
    /// Spawn the background writer thread. `queue_capacity` is clamped to at
    /// least 1; when full, new records are dropped and counted, never blocked.
    pub fn spawn(sink: impl LogSink + 'static, queue_capacity: usize) -> io::Result<Self> {
        Self::spawn_boxed(Box::new(sink), queue_capacity)
    }

    pub fn spawn_boxed(sink: Box<dyn LogSink>, queue_capacity: usize) -> io::Result<Self> {
        Self::spawn_boxed_with_stats(sink, queue_capacity, Arc::new(WriterStats::default()))
    }

    /// Same as [`Self::spawn_boxed`], sharing an existing stats handle with the
    /// sink (e.g. a [`RollingWriter`] that records rotations/errors).
    pub fn spawn_boxed_with_stats(
        sink: Box<dyn LogSink>,
        queue_capacity: usize,
        stats: Arc<WriterStats>,
    ) -> io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel(queue_capacity.max(1));
        let thread_stats = Arc::clone(&stats);
        let handle = thread::Builder::new()
            .name("dotterm-log-writer".into())
            .spawn(move || writer_loop(sink, rx, thread_stats))?;
        Ok(Self {
            tx,
            stats,
            closed: AtomicBool::new(false),
            join: Mutex::new(Some(handle)),
        })
    }

    /// Enqueue a complete record. Never blocks: if the bounded queue is full
    /// or the writer has stopped, the record is dropped and counted.
    pub fn enqueue(&self, data: Vec<u8>) {
        if data.is_empty() {
            return;
        }
        match self.tx.try_send(WriterMessage::Data(data)) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                self.stats.record_dropped();
            }
        }
    }

    pub fn stats(&self) -> &Arc<WriterStats> {
        &self.stats
    }

    pub fn stats_snapshot(&self) -> WriterStatsSnapshot {
        self.stats.snapshot()
    }

    /// Wait until all previously enqueued records are written, bounded by
    /// `timeout` (never blocks longer than that). Returns `true` on success.
    pub fn flush(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let (ack_tx, ack_rx) = mpsc::channel();
        if !self.send_until(WriterMessage::Flush(ack_tx), deadline) {
            return false;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        ack_rx.recv_timeout(remaining).is_ok()
    }

    /// Flush, finalize (archive if configured) and stop the background thread,
    /// bounded by `timeout`. Idempotent.
    pub fn shutdown(&self, timeout: Duration) -> bool {
        if self.closed.swap(true, Ordering::SeqCst) {
            return true;
        }
        let deadline = Instant::now() + timeout;
        let (ack_tx, ack_rx) = mpsc::channel();
        let sent = self.send_until(WriterMessage::Shutdown(ack_tx), deadline);
        let mut clean = false;
        if sent {
            let remaining = deadline.saturating_duration_since(Instant::now());
            clean = ack_rx.recv_timeout(remaining).is_ok();
        }
        if let Ok(mut guard) = self.join.lock() {
            if let Some(handle) = guard.take() {
                if clean {
                    let _ = handle.join();
                } else {
                    // Disk is stuck: detach the thread instead of hanging the caller.
                    drop(handle);
                }
            }
        }
        clean
    }

    fn send_until(&self, mut msg: WriterMessage, deadline: Instant) -> bool {
        loop {
            match self.tx.try_send(msg) {
                Ok(()) => return true,
                Err(TrySendError::Full(returned)) => {
                    msg = returned;
                    if Instant::now() >= deadline {
                        return false;
                    }
                    thread::sleep(Duration::from_millis(1));
                }
                Err(TrySendError::Disconnected(_)) => return false,
            }
        }
    }
}

impl Drop for AsyncLogWriter {
    fn drop(&mut self) {
        let _ = self.shutdown(DROP_FLUSH_TIMEOUT);
    }
}

fn writer_loop(mut sink: Box<dyn LogSink>, rx: Receiver<WriterMessage>, stats: Arc<WriterStats>) {
    const IDLE_FLUSH: Duration = Duration::from_millis(200);
    loop {
        match rx.recv_timeout(IDLE_FLUSH) {
            Ok(WriterMessage::Data(data)) => {
                let len = data.len() as u64;
                match sink.write(&data) {
                    Ok(()) => stats.record_written(len),
                    Err(e) => {
                        stats.record_error(format!("log write failed: {e}"));
                        stats.record_dropped();
                    }
                }
            }
            Ok(WriterMessage::Flush(ack)) => {
                if let Err(e) = sink.flush() {
                    stats.record_error(format!("log flush failed: {e}"));
                }
                let _ = ack.send(());
            }
            Ok(WriterMessage::Shutdown(ack)) => {
                if let Err(e) = sink.flush() {
                    stats.record_error(format!("log flush failed: {e}"));
                }
                if let Err(e) = sink.finish() {
                    stats.record_error(format!("log finalize failed: {e}"));
                }
                let _ = ack.send(());
                break;
            }
            Err(RecvTimeoutError::Timeout) => {
                if let Err(e) = sink.flush() {
                    stats.record_error(format!("log flush failed: {e}"));
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                if let Err(e) = sink.flush() {
                    stats.record_error(format!("log flush failed: {e}"));
                }
                if let Err(e) = sink.finish() {
                    stats.record_error(format!("log finalize failed: {e}"));
                }
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    struct SlowSink {
        delay: Duration,
        bytes: Arc<AtomicUsize>,
        finished: Arc<AtomicBool>,
    }

    impl LogSink for SlowSink {
        fn write(&mut self, data: &[u8]) -> io::Result<()> {
            thread::sleep(self.delay);
            self.bytes.fetch_add(data.len(), Ordering::SeqCst);
            Ok(())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }

        fn finish(&mut self) -> io::Result<()> {
            self.finished.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    fn slow_writer(delay: Duration, capacity: usize) -> (AsyncLogWriter, Arc<AtomicUsize>, Arc<AtomicBool>) {
        let bytes = Arc::new(AtomicUsize::new(0));
        let finished = Arc::new(AtomicBool::new(false));
        let sink = SlowSink {
            delay,
            bytes: Arc::clone(&bytes),
            finished: Arc::clone(&finished),
        };
        let writer = AsyncLogWriter::spawn(sink, capacity).unwrap();
        (writer, bytes, finished)
    }

    #[test]
    fn full_queue_drops_without_blocking_caller() {
        // Background write takes 200ms per record; queue holds 1 record.
        let (writer, bytes, finished) = slow_writer(Duration::from_millis(200), 1);
        let start = Instant::now();
        for i in 0..50 {
            writer.enqueue(format!("record-{i}").into_bytes());
        }
        let enqueue_elapsed = start.elapsed();
        assert!(
            enqueue_elapsed < Duration::from_millis(100),
            "enqueue blocked caller: {enqueue_elapsed:?}"
        );
        let snap = writer.stats_snapshot();
        assert!(snap.dropped_records > 0, "expected drops: {snap:?}");
        // Flush with a short timeout returns false rather than hanging.
        let flush_start = Instant::now();
        let flushed = writer.flush(Duration::from_millis(30));
        assert!(!flushed);
        assert!(flush_start.elapsed() < Duration::from_millis(300));
        // Shutdown also bounded; background thread detaches if stuck.
        let t = Instant::now();
        let clean = writer.shutdown(Duration::from_millis(30));
        assert!(!clean, "slow sink cannot finish within 30ms");
        assert!(t.elapsed() < Duration::from_millis(300));
        // The one dequeued record may still be written, and finish eventually runs.
        thread::sleep(Duration::from_millis(450));
        assert!(bytes.load(Ordering::SeqCst) >= 1);
        let _ = finished.load(Ordering::SeqCst);
    }

    #[test]
    fn flush_and_shutdown_write_all_queued_records_and_call_finish() {
        struct FastSink {
            out: Arc<Mutex<Vec<u8>>>,
            finished: Arc<AtomicBool>,
        }
        impl LogSink for FastSink {
            fn write(&mut self, data: &[u8]) -> io::Result<()> {
                self.out.lock().unwrap().extend_from_slice(data);
                Ok(())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
            fn finish(&mut self) -> io::Result<()> {
                self.finished.store(true, Ordering::SeqCst);
                Ok(())
            }
        }
        let out = Arc::new(Mutex::new(Vec::new()));
        let finished = Arc::new(AtomicBool::new(false));
        let sink = FastSink {
            out: Arc::clone(&out),
            finished: Arc::clone(&finished),
        };
        let writer = AsyncLogWriter::spawn(sink, 256).unwrap();
        let mut expected_len = 0usize;
        for i in 0..100 {
            let line = format!("line-{i}\n");
            expected_len += line.len();
            writer.enqueue(line.into_bytes());
        }
        assert!(writer.flush(Duration::from_secs(2)));
        assert_eq!(out.lock().unwrap().len(), expected_len);
        let snap = writer.stats_snapshot();
        assert_eq!(snap.records_written, 100);
        assert_eq!(snap.dropped_records, 0);
        assert_eq!(snap.errors, 0);
        assert!(writer.shutdown(Duration::from_secs(2)));
        assert!(finished.load(Ordering::SeqCst));
        // Enqueueing after shutdown is dropped and counted, never blocks.
        writer.enqueue(b"late".to_vec());
        assert_eq!(writer.stats_snapshot().dropped_records, 1);
    }
}
