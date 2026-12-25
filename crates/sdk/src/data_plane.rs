//! Optional shared-memory data-plane session (docs/02 §5.6).
//!
//! The data plane is opt-in and default-off: Core advertises
//! `session.dataplane.shm` only when started with `--data-plane shm`. JSON IPC
//! always remains the control plane and fallback; when Core emits
//! `terminalResync` or drops the segment, deltas resume as JSON
//! `terminalDelta` events on the same connection.

use std::fmt;

use dotterm_core_client::{AsyncEventConnection, AsyncEventItem};
use dotterm_ipc::data_plane::{ReadError, ShmReader};

use crate::error::{ErrorCode, SdkError};
use crate::events::Event;
use crate::types::{DataPlaneInfo, TerminalDelta};

/// Attached shared-memory data-plane session for one session id.
///
/// Requests on this connection (including `dataPlane.detach`) and event reads
/// are sequential (`&mut self`); do not race event reads with other requests.
/// Dropping the value closes the connection and Core releases the segment.
pub struct DataPlaneSession {
    conn: AsyncEventConnection,
    info: DataPlaneInfo,
    reader: Option<ShmReader>,
}

impl fmt::Debug for DataPlaneSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DataPlaneSession")
            .field("session_id", &self.info.session_id)
            .field("slot_count", &self.info.slot_count)
            .field("slot_size", &self.info.slot_size)
            .field("version", &self.info.version)
            .field("attached", &self.reader.is_some())
            .finish()
    }
}

impl DataPlaneSession {
    pub(crate) fn new(conn: AsyncEventConnection, info: DataPlaneInfo, reader: ShmReader) -> Self {
        Self {
            conn,
            info,
            reader: Some(reader),
        }
    }

    /// Segment metadata returned by `dataPlane.attach`.
    pub fn info(&self) -> &DataPlaneInfo {
        &self.info
    }

    /// Whether the shared-memory segment is still attached (false after
    /// [`Self::detach`]).
    pub fn is_attached(&self) -> bool {
        self.reader.is_some()
    }

    /// Read the next event on the data-plane connection (unknown events become
    /// [`Event::Unknown`]).
    pub async fn next_event(&mut self) -> Result<Event, SdkError> {
        match self.conn.next_event().await.map_err(SdkError::from)? {
            AsyncEventItem::Event(event) => Ok(event.into()),
            AsyncEventItem::Unknown { name, raw } => Ok(Event::Unknown { name, raw }),
        }
    }

    /// Read the payload of a `terminalDeltaShm { seq }` notification from the
    /// shared-memory segment and decode it into a [`TerminalDelta`].
    ///
    /// Returns `data_plane_error` when the slot is not ready or was overwritten
    /// (gap → resynchronize with `session.snapshot`).
    pub fn read_delta(&mut self, seq: u64) -> Result<TerminalDelta, SdkError> {
        let Some(reader) = self.reader.as_mut() else {
            return Err(
                SdkError::new(ErrorCode::DataPlaneError, "data plane is detached")
                    .with_details(serde_json::json!({"reason": "detached", "seq": seq})),
            );
        };
        let bytes = match reader.read(seq) {
            Ok(bytes) => bytes,
            Err(ReadError::NotReady) => {
                return Err(SdkError::new(
                    ErrorCode::DataPlaneError,
                    format!("shared-memory delta seq {seq} is not ready"),
                )
                .with_details(serde_json::json!({"reason": "not_ready", "seq": seq})))
            }
            Err(ReadError::Gap) => {
                return Err(SdkError::new(
                    ErrorCode::DataPlaneError,
                    format!("shared-memory delta seq {seq} was overwritten; snapshot resync required"),
                )
                .with_details(serde_json::json!({"reason": "gap", "seq": seq})))
            }
        };
        let delta: dotterm_protocol::TerminalDelta =
            serde_json::from_slice(&bytes).map_err(|e| {
                SdkError::new(
                    ErrorCode::DataPlaneError,
                    format!("invalid shared-memory delta payload: {e}"),
                )
                .with_details(serde_json::json!({"reason": "decode", "seq": seq}))
            })?;
        Ok(delta.into())
    }

    /// Convenience: wait for the next delta, transparently reading
    /// `terminalDeltaShm` payloads from shared memory or accepting JSON
    /// `terminalDelta` fallback events.
    ///
    /// Returns `data_plane_error` with details `{reason: "resync", session_id,
    /// latest_seq}` on `terminalResync` (take a fresh snapshot to recover).
    pub async fn next_delta(&mut self) -> Result<TerminalDelta, SdkError> {
        loop {
            match self.next_event().await? {
                Event::TerminalDeltaShm { session_id, seq } => {
                    if session_id != self.info.session_id {
                        continue;
                    }
                    return self.read_delta(seq);
                }
                Event::TerminalDelta(delta) => {
                    if delta.session_id != self.info.session_id {
                        continue;
                    }
                    return Ok(delta);
                }
                Event::TerminalResync {
                    session_id,
                    latest_seq,
                } => {
                    if session_id != self.info.session_id {
                        continue;
                    }
                    return Err(SdkError::new(
                        ErrorCode::DataPlaneError,
                        format!(
                            "Core requested a snapshot resync for session '{session_id}' (latest_seq {latest_seq})"
                        ),
                    )
                    .with_details(serde_json::json!({
                        "reason": "resync",
                        "session_id": session_id.as_str(),
                        "latest_seq": latest_seq,
                    })))
                }
                Event::CoreShutdown => {
                    return Err(SdkError::new(
                        ErrorCode::IpcError,
                        "Core connection closed (coreShutdown)",
                    ));
                }
                _ => continue,
            }
        }
    }

    /// `dataPlane.detach`: stop shared-memory delivery; JSON deltas resume on
    /// the same connection.
    pub async fn detach(&mut self) -> Result<(), SdkError> {
        if self.reader.is_none() {
            return Ok(());
        }
        let session_id = self.info.session_id.as_str().to_string();
        self.conn
            .data_plane_detach(&session_id)
            .await
            .map_err(SdkError::from)?;
        self.reader = None;
        Ok(())
    }
}
