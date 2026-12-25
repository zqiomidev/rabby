//! Async event streaming over a blocking IPC connection.

use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

use dotterm_ipc::BlockingConnection;
use dotterm_protocol::{Event, Message};

use crate::error::ClientError;

/// How a bounded event stream stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamOutcome {
    ReachedMax,
    TimedOut,
}

/// Move a blocking connection into a reader thread and forward every framed
/// message to a channel, so the foreground can enforce timeouts and print
/// events. Used by `profile watch`, `session stream` and `attach`.
pub fn spawn_message_reader(
    mut conn: BlockingConnection,
) -> mpsc::Receiver<Result<Message, String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || loop {
        match conn.read_message_lenient() {
            Ok(dotterm_ipc::LenientFrame::Known(msg)) => {
                if tx.send(Ok(msg)).is_err() {
                    break;
                }
            }
            // Unknown future event names are skipped so one new event type
            // never breaks existing event-stream commands.
            Ok(dotterm_ipc::LenientFrame::UnknownEvent { .. }) => continue,
            Err(e) => {
                let _ = tx.send(Err(e.to_string()));
                break;
            }
        }
    });
    rx
}

/// Receive the next matching [`Event`] from a reader channel, enforcing the
/// optional overall timeout. Returns `Ok(None)` on timeout / channel close.
pub fn recv_event(
    rx: &mpsc::Receiver<Result<Message, String>>,
    deadline: Option<Instant>,
) -> Result<Option<Event>, ClientError> {
    loop {
        let msg = match deadline {
            Some(deadline_at) => {
                let remaining = deadline_at.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Ok(None);
                }
                match rx.recv_timeout(remaining) {
                    Ok(msg) => msg,
                    Err(_) => return Ok(None),
                }
            }
            None => match rx.recv() {
                Ok(msg) => msg,
                Err(_) => return Ok(None),
            },
        };
        match msg {
            Ok(Message::Event(event)) => return Ok(Some(event)),
            Ok(Message::Response { .. }) | Ok(Message::Request { .. }) => continue,
            Err(e) => return Err(ClientError::new("ipc_stream_error", e)),
        }
    }
}

/// Read events until `max_events` matching ones were handled (0 = unlimited)
/// or `timeout_ms` elapsed (0 = wait forever).
pub fn stream_events(
    conn: BlockingConnection,
    max_events: usize,
    timeout_ms: u64,
    filter: impl Fn(&Event) -> bool,
    mut on_event: impl FnMut(&Event) -> Result<(), ClientError>,
) -> Result<StreamOutcome, ClientError> {
    let rx = spawn_message_reader(conn);
    let deadline = if timeout_ms == 0 {
        None
    } else {
        Some(Instant::now() + Duration::from_millis(timeout_ms))
    };
    let mut printed = 0usize;
    loop {
        if max_events > 0 && printed >= max_events {
            return Ok(StreamOutcome::ReachedMax);
        }
        match recv_event(&rx, deadline)? {
            Some(event) => {
                if filter(&event) {
                    on_event(&event)?;
                    printed += 1;
                }
            }
            None => return Ok(StreamOutcome::TimedOut),
        }
    }
}
