//! Pure logic for the Tabby-style quick-connect flow:
//!
//! - parsing `ssh user@host[:port]` / `user@host` / `[ipv6]:port`,
//!   `telnet user@host[:port]` and `COM3@115200` / `COM3:115200` /
//!   `serial COM3@115200` / `COM3` (addresses without a baud rate prompt the
//!   baud-rate selector later);
//! - generating minimal, comment-friendly user Profile YAML for quick connects
//!   (SSH uses `auth.method: password` + `password_secret:
//!   secret://ssh/<id>/password`) and patching auto-detected serial YAML with
//!   the chosen baud rate while preserving comments;
//! - safe, readable, unique profile id generation;
//! - reading SSH/serial/connection metadata from a Profile document and
//!   deciding when `session.open` failures need the SSH password prompt.
//!
//! No GPUI types live here so every rule is unit-testable.

mod ids;
mod metadata;
mod model;
mod parse;
#[cfg(test)]
mod tests;
mod yaml;

pub use ids::*;
pub use metadata::*;
pub use model::*;
pub use parse::*;
pub use yaml::*;
