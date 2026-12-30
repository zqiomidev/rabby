//! SFTP v3 client over `russh` (docs/15-sftp.md).
//!
//! The SFTP subsystem runs on an independent SSH connection established with
//! the same authentication / known_hosts / proxy chain as the terminal adapter,
//! so secrets never leave Core and the terminal actor lifecycle is untouched.

mod client;
mod pipeline;
pub mod protocol;
mod session;

pub use client::{SftpClient, SftpFile};
pub use session::SftpSession;
