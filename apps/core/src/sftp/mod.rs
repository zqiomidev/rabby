//! Core SFTP backend (docs/15-sftp.md): SSH-only file management with no
//! secrets leaving Core and bounded, cancellable transfers.

mod manager;
mod model;
mod transfer;

pub(crate) use manager::SftpManager;
pub(crate) use model::SftpRpcError;

#[cfg(test)]
mod tests;
