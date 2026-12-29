//! SCP v1 client over `russh` (docs/15-sftp.md).
//!
//! Runs the remote `scp` binary over an independent SSH connection established
//! with the same authentication / known_hosts / proxy chain as the terminal
//! adapter. Used by Core for CLI/MCP file copy; no GUI surface.

mod client;
mod protocol;
mod session;

pub use session::ScpSession;
