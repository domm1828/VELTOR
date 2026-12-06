//! Session location indicator and connection history (plan §4.3, §9).
//!
//! A permanent signal of where the active session runs — local or a specific
//! remote host — so the user never operates on production by mistake. The top
//! bar renders [`SessionLocation::indicator`]. A [`ConnectionHistory`] records
//! recent connections and their outcome for the connection list.

use serde::{Deserialize, Serialize};

/// Where the active session runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SessionLocation {
    /// The local machine.
    #[default]
    Local,
    /// A remote host reached over SSH.
    Remote { user: String, host: String },
}

impl SessionLocation {
    /// The permanent top-bar label, e.g. `● LOCAL` or `● deploy@web1 (REMOTE)`.
    pub fn indicator(&self) -> String {
        match self {
            SessionLocation::Local => "● LOCAL".to_owned(),
            SessionLocation::Remote { user, host } => {
                format!("● {user}@{host} (REMOTE)")
            }
        }
    }

    pub fn is_remote(&self) -> bool {
        matches!(self, SessionLocation::Remote { .. })
    }
}

/// How a connection attempt ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectionOutcome {
    Connected,
    Failed,
    Disconnected,
}

/// One entry in the connection history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionRecord {
    pub user: String,
    pub host: String,
    pub port: u16,
    /// Seconds since the Unix epoch when this record was made.
    pub at_unix: i64,
    pub outcome: ConnectionOutcome,
}

/// A bounded, most-recent-first history of connection attempts.
#[derive(Debug, Clone)]
pub struct ConnectionHistory {
    records: Vec<ConnectionRecord>,
    cap: usize,
}

impl ConnectionHistory {
    pub fn new(cap: usize) -> ConnectionHistory {
        ConnectionHistory {
            records: Vec::new(),
            cap: cap.max(1),
        }
    }

    /// Record a connection attempt at the front, trimming to the cap.
    pub fn record(&mut self, record: ConnectionRecord) {
        self.records.insert(0, record);
        self.records.truncate(self.cap);
    }

    /// The history, most recent first.
    pub fn recent(&self) -> &[ConnectionRecord] {
        &self.records
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }
}

impl Default for ConnectionHistory {
    fn default() -> ConnectionHistory {
        ConnectionHistory::new(50)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_and_remote_indicators() {
        assert_eq!(SessionLocation::default().indicator(), "● LOCAL");
        assert!(!SessionLocation::Local.is_remote());
        let remote = SessionLocation::Remote {
            user: "deploy".into(),
            host: "web1".into(),
        };
        assert_eq!(remote.indicator(), "● deploy@web1 (REMOTE)");
        assert!(remote.is_remote());
    }

    fn rec(host: &str, outcome: ConnectionOutcome, at: i64) -> ConnectionRecord {
        ConnectionRecord {
            user: "me".into(),
            host: host.into(),
            port: 22,
            at_unix: at,
            outcome,
        }
    }

    #[test]
    fn history_is_most_recent_first() {
        let mut h = ConnectionHistory::new(10);
        h.record(rec("a", ConnectionOutcome::Connected, 1));
        h.record(rec("b", ConnectionOutcome::Failed, 2));
        let recent = h.recent();
        assert_eq!(recent[0].host, "b");
        assert_eq!(recent[1].host, "a");
        assert_eq!(h.len(), 2);
    }

    #[test]
    fn history_is_bounded() {
        let mut h = ConnectionHistory::new(2);
        h.record(rec("a", ConnectionOutcome::Connected, 1));
        h.record(rec("b", ConnectionOutcome::Connected, 2));
        h.record(rec("c", ConnectionOutcome::Connected, 3));
        assert_eq!(h.len(), 2);
        let hosts: Vec<&str> = h.recent().iter().map(|r| r.host.as_str()).collect();
        assert_eq!(hosts, vec!["c", "b"]); // oldest ("a") dropped
    }
}
