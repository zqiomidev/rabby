//! `TerminalIo` adapter contract from docs/07 §1.
//!
//! Adapters implement this trait; the Terminal Actor owns the adapter and is
//! the only consumer of raw PTY/transport bytes (no ANSI parsing in adapters).

use std::io;

use async_trait::async_trait;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportStatus {
    Starting,
    Connected,
    Disconnected,
    Closed,
    Failed,
}

impl TransportStatus {
    pub fn is_open(self) -> bool {
        matches!(self, Self::Starting | Self::Connected)
    }
}

#[async_trait]
pub trait TerminalIo: Send {
    /// Next chunk of output bytes; `Ok(None)` means EOF / process exited.
    ///
    /// Must be cancel-safe: the actor may drop a pending read whenever a command
    /// arrives and later poll again, so no chunk may be lost by cancellation.
    async fn read_bytes(&mut self) -> io::Result<Option<Vec<u8>>>;

    /// Write raw input bytes into the transport.
    async fn write_bytes(&mut self, data: &[u8]) -> io::Result<()>;

    /// Resize the terminal (cells and optional pixel dimensions).
    async fn resize(
        &mut self,
        cols: u16,
        rows: u16,
        pixel_width: u16,
        pixel_height: u16,
    ) -> io::Result<()>;

    /// Close the transport; implementations must be idempotent.
    async fn close(&mut self) -> io::Result<()>;

    /// Current transport status.
    fn status(&self) -> TransportStatus;
}
