//! Lightweight authenticated-client tracking for the Streamable HTTP MCP
//! listener. Tracks authenticated HTTP requests grouped by client IP and
//! User-Agent so the GUI can show which agents are currently connected,
//! how long they have been connected and how many requests they made.
//! Never stores request bodies, headers other than User-Agent, or tokens.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

const IDLE_RETENTION_SECONDS: u64 = 15 * 60;
const MAX_USER_AGENT_CHARS: usize = 160;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionInfo {
    pub id: String,
    pub remote_addr: String,
    pub user_agent: String,
    pub duration_seconds: u64,
    pub idle_seconds: u64,
    pub requests: u64,
}

#[derive(Debug)]
struct Entry {
    remote_addr: String,
    user_agent: String,
    connected_at: Instant,
    last_activity: Instant,
    requests: u64,
}

#[derive(Debug, Default)]
pub struct ConnectionTracker {
    entries: Mutex<HashMap<String, Entry>>,
}

impl ConnectionTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one authenticated HTTP request from `ip`/`remote_addr`.
    pub fn record(&self, ip: &str, remote_addr: &str, user_agent: &str) {
        let ip = ip.trim();
        if ip.is_empty() {
            return;
        }
        let user_agent: String = user_agent
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_USER_AGENT_CHARS)
            .collect();
        let key = format!("{ip}|{user_agent}");
        let now = Instant::now();
        if let Ok(mut entries) = self.entries.lock() {
            // Drop stale clients opportunistically.
            entries.retain(|_, e| {
                now.saturating_duration_since(e.last_activity).as_secs()
                    <= IDLE_RETENTION_SECONDS
            });
            let entry = entries.entry(key.clone()).or_insert_with(|| Entry {
                remote_addr: remote_addr.to_string(),
                user_agent: user_agent.clone(),
                connected_at: now,
                last_activity: now,
                requests: 0,
            });
            entry.remote_addr = remote_addr.to_string();
            entry.last_activity = now;
            entry.requests = entry.requests.saturating_add(1);
        }
    }

    /// Snapshot of active connections sorted by connection time (oldest first).
    pub fn snapshot(&self) -> Vec<ConnectionInfo> {
        let now = Instant::now();
        let Ok(mut entries) = self.entries.lock() else {
            return Vec::new();
        };
        entries.retain(|_, e| {
            now.saturating_duration_since(e.last_activity).as_secs()
                <= IDLE_RETENTION_SECONDS
        });
        let mut out: Vec<(Instant, ConnectionInfo)> = entries
            .iter()
            .map(|(id, e)| {
                (
                    e.connected_at,
                    ConnectionInfo {
                        id: id.clone(),
                        remote_addr: e.remote_addr.clone(),
                        user_agent: e.user_agent.clone(),
                        duration_seconds: now
                            .saturating_duration_since(e.connected_at)
                            .as_secs(),
                        idle_seconds: now
                            .saturating_duration_since(e.last_activity)
                            .as_secs(),
                        requests: e.requests,
                    },
                )
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
        out.into_iter().map(|(_, info)| info).collect()
    }

    /// Forget all connections (listener stopped/restarted).
    pub fn clear(&self) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_clients_durations_and_requests() {
        let tracker = ConnectionTracker::new();
        tracker.record("127.0.0.1", "127.0.0.1:50000", "agent/1.0");
        tracker.record("127.0.0.1", "127.0.0.1:50001", "agent/1.0");
        tracker.record("127.0.0.1", "127.0.0.1:50002", "other/2.0");
        let snap = tracker.snapshot();
        assert_eq!(snap.len(), 2);
        let agent = snap.iter().find(|c| c.user_agent == "agent/1.0").unwrap();
        assert_eq!(agent.requests, 2);
        assert_eq!(agent.remote_addr, "127.0.0.1:50001");
        assert!(agent.duration_seconds <= 5);
        tracker.clear();
        assert!(tracker.snapshot().is_empty());
    }

    #[test]
    fn strips_control_chars_and_ignores_empty_ip() {
        let tracker = ConnectionTracker::new();
        tracker.record("", "127.0.0.1:1", "x");
        tracker.record("10.0.0.1", "10.0.0.1:9", "bad\u{0007}ua");
        let snap = tracker.snapshot();
        assert_eq!(snap.len(), 1);
        assert_eq!(snap[0].user_agent, "badua");
    }
}
