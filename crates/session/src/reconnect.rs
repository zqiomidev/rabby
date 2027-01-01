//! Transport reconnect policy and factory (docs/02 §4.1, docs/03 §10,
//! docs/05 §10.1).
//!
//! Only adapters with an independent transport layer (SSH, Serial, Telnet) use
//! this path. Local PTY / WSL process exit goes straight to `Closed`.

use std::{future::Future, io, pin::Pin, sync::Arc, time::Duration};

use rabby_profile::ReconnectConfig;

use crate::{io::TerminalIo, state::SessionState};

/// Future produced by a [`ReconnectFactory`] to establish a fresh transport.
pub type IoConnectFuture =
    Pin<Box<dyn Future<Output = io::Result<Box<dyn TerminalIo>>> + Send + 'static>>;

/// Re-entrant/async connect factory invoked from the Terminal Actor while it
/// drives reconnect backoff (never `block_on` inside the runtime).
pub type ReconnectFactory = Arc<dyn Fn() -> IoConnectFuture + Send + Sync + 'static>;

/// Callback used by the actor to report lifecycle transitions to the
/// supervisor, which updates `SessionInfo::state` and emits `session.stateChanged`.
pub type StateCallback = Arc<dyn Fn(SessionState) + Send + Sync + 'static>;

/// Exponential backoff policy derived from `runtime.reconnect`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReconnectPolicy {
    pub enabled: bool,
    pub max_retries: u32,
    pub initial_backoff_ms: u64,
    pub max_backoff_ms: u64,
}

impl ReconnectPolicy {
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            max_retries: 0,
            initial_backoff_ms: 0,
            max_backoff_ms: 0,
        }
    }

    /// Build a policy from a Profile's `runtime.reconnect` section.
    ///
    /// Missing or `enabled: false` disables reconnect. When enabled, zero
    /// backoff values fall back to conservative defaults (initial >= 10ms,
    /// max >= initial) so a misconfigured Profile cannot spin NUL-delay retries.
    pub fn from_config(config: Option<&ReconnectConfig>) -> Self {
        let Some(cfg) = config else {
            return Self::disabled();
        };
        if !cfg.enabled {
            return Self::disabled();
        }
        let initial = if cfg.initial_backoff_ms == 0 {
            10
        } else {
            cfg.initial_backoff_ms
        };
        let max = if cfg.max_backoff_ms == 0 {
            initial
        } else {
            cfg.max_backoff_ms.max(initial)
        };
        Self {
            enabled: true,
            max_retries: cfg.max_retries,
            initial_backoff_ms: initial,
            max_backoff_ms: max,
        }
    }

    /// Delay before retry attempt `retry_index` (0-based): `initial * 2^n`
    /// capped at `max_backoff_ms` (when non-zero).
    pub fn backoff(&self, retry_index: u32) -> Duration {
        let shift = retry_index.min(31);
        let factor = 1u64 << shift;
        let raw = self.initial_backoff_ms.saturating_mul(factor);
        let cap = if self.max_backoff_ms == 0 {
            raw
        } else {
            self.max_backoff_ms
        };
        Duration::from_millis(raw.min(cap))
    }
}

/// Policy plus connect factory passed to the actor for a reconnecting session.
#[derive(Clone)]
pub struct ReconnectSetup {
    pub policy: ReconnectPolicy,
    pub factory: ReconnectFactory,
    /// Tabby `clearServiceMessagesOnConnect` effective value: when true, a
    /// successful reconnect clears the Core terminal viewport and scrollback
    /// after the new transport is open (SSH default true; Serial/Telnet false).
    pub clear_on_connect: bool,
}

impl std::fmt::Debug for ReconnectSetup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReconnectSetup")
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(enabled: bool, max_retries: u32, initial: u64, max: u64) -> ReconnectConfig {
        ReconnectConfig {
            enabled,
            max_retries,
            initial_backoff_ms: initial,
            max_backoff_ms: max,
        }
    }

    #[test]
    fn disabled_when_absent_or_flag_off() {
        assert_eq!(ReconnectPolicy::from_config(None), ReconnectPolicy::disabled());
        assert_eq!(
            ReconnectPolicy::from_config(Some(&cfg(false, 5, 1000, 30000))),
            ReconnectPolicy::disabled()
        );
    }

    #[test]
    fn from_config_clamps_zero_backoff() {
        let policy = ReconnectPolicy::from_config(Some(&cfg(true, 3, 0, 0)));
        assert!(policy.enabled);
        assert_eq!(policy.max_retries, 3);
        assert_eq!(policy.initial_backoff_ms, 10);
        assert_eq!(policy.max_backoff_ms, 10);
        let policy = ReconnectPolicy::from_config(Some(&cfg(true, 3, 500, 100)));
        assert_eq!(policy.max_backoff_ms, 500);
    }

    #[test]
    fn exponential_backoff_is_capped() {
        let policy = ReconnectPolicy {
            enabled: true,
            max_retries: 10,
            initial_backoff_ms: 100,
            max_backoff_ms: 500,
        };
        assert_eq!(policy.backoff(0), Duration::from_millis(100));
        assert_eq!(policy.backoff(1), Duration::from_millis(200));
        assert_eq!(policy.backoff(2), Duration::from_millis(400));
        assert_eq!(policy.backoff(3), Duration::from_millis(500));
        assert_eq!(policy.backoff(31), Duration::from_millis(500));
        let tiny = ReconnectPolicy {
            enabled: true,
            max_retries: 2,
            initial_backoff_ms: 0,
            max_backoff_ms: 0,
        };
        assert_eq!(tiny.backoff(0), Duration::ZERO);
    }
}
