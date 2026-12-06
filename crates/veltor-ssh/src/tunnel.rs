//! Port-forwarding model and status table (plan §4.3).
//!
//! VELTOR makes forwarding explicit: every tunnel is created, listed and closed
//! by the user, and the panel shows each one's state. This module is the pure
//! model — the specs, the table and the state machine — that the status panel
//! renders and that the live forwarder (opening `direct-tcpip` channels and
//! requesting remote forwards) drives.

use serde::{Deserialize, Serialize};

/// The direction/kind of a port forward.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TunnelKind {
    /// `-L`: a local port forwards to a target reachable from the server.
    Local,
    /// `-R`: a server port forwards back to a target reachable from here.
    Remote,
    /// `-D`: a local SOCKS proxy; destinations are chosen per-connection.
    Dynamic,
}

impl TunnelKind {
    pub fn flag(self) -> &'static str {
        match self {
            TunnelKind::Local => "-L",
            TunnelKind::Remote => "-R",
            TunnelKind::Dynamic => "-D",
        }
    }
}

/// What to forward. `target` is `host:port` for local/remote forwards and
/// `None` for a dynamic (SOCKS) tunnel, whose destinations vary per connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelSpec {
    pub kind: TunnelKind,
    /// The address the tunnel listens on, e.g. `127.0.0.1:8080`.
    pub listen: String,
    pub target: Option<String>,
}

impl TunnelSpec {
    pub fn local(listen: impl Into<String>, target: impl Into<String>) -> TunnelSpec {
        TunnelSpec {
            kind: TunnelKind::Local,
            listen: listen.into(),
            target: Some(target.into()),
        }
    }

    pub fn remote(listen: impl Into<String>, target: impl Into<String>) -> TunnelSpec {
        TunnelSpec {
            kind: TunnelKind::Remote,
            listen: listen.into(),
            target: Some(target.into()),
        }
    }

    pub fn dynamic(listen: impl Into<String>) -> TunnelSpec {
        TunnelSpec {
            kind: TunnelKind::Dynamic,
            listen: listen.into(),
            target: None,
        }
    }

    /// A one-line description for the status panel.
    pub fn describe(&self) -> String {
        match &self.target {
            Some(t) => format!("{} {} → {}", self.kind.flag(), self.listen, t),
            None => format!("{} {} (SOCKS)", self.kind.flag(), self.listen),
        }
    }
}

/// A tunnel's lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TunnelState {
    Starting,
    Up,
    /// Lost but tracked (e.g. awaiting reconnection).
    Down,
    Closed,
}

/// A tunnel in the table: an id, its spec, and its current state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tunnel {
    pub id: u32,
    pub spec: TunnelSpec,
    pub state: TunnelState,
}

/// The table of active tunnels shown in the status panel.
#[derive(Debug, Default)]
pub struct TunnelTable {
    next_id: u32,
    tunnels: Vec<Tunnel>,
}

impl TunnelTable {
    pub fn new() -> TunnelTable {
        TunnelTable::default()
    }

    /// Register a new tunnel (state `Starting`); returns its id.
    pub fn create(&mut self, spec: TunnelSpec) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.tunnels.push(Tunnel {
            id,
            spec,
            state: TunnelState::Starting,
        });
        id
    }

    /// All tunnels not yet removed (including closed ones until pruned).
    pub fn list(&self) -> &[Tunnel] {
        &self.tunnels
    }

    pub fn get(&self, id: u32) -> Option<&Tunnel> {
        self.tunnels.iter().find(|t| t.id == id)
    }

    /// Update a tunnel's state. Returns whether the id was found.
    pub fn set_state(&mut self, id: u32, state: TunnelState) -> bool {
        if let Some(t) = self.tunnels.iter_mut().find(|t| t.id == id) {
            t.state = state;
            true
        } else {
            false
        }
    }

    /// Mark a tunnel `Closed` and remove it from the table. Returns whether it
    /// was present (so the caller can tear down the live forward).
    pub fn close(&mut self, id: u32) -> bool {
        let before = self.tunnels.len();
        self.tunnels.retain(|t| t.id != id);
        self.tunnels.len() != before
    }

    pub fn is_empty(&self) -> bool {
        self.tunnels.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_assigns_increasing_ids_and_starting_state() {
        let mut table = TunnelTable::new();
        let a = table.create(TunnelSpec::local("127.0.0.1:8080", "10.0.0.5:80"));
        let b = table.create(TunnelSpec::dynamic("127.0.0.1:1080"));
        assert_eq!((a, b), (0, 1));
        assert_eq!(table.get(a).unwrap().state, TunnelState::Starting);
        assert_eq!(table.list().len(), 2);
    }

    #[test]
    fn state_transitions() {
        let mut table = TunnelTable::new();
        let id = table.create(TunnelSpec::remote("0.0.0.0:9000", "localhost:3000"));
        assert!(table.set_state(id, TunnelState::Up));
        assert_eq!(table.get(id).unwrap().state, TunnelState::Up);
        assert!(table.set_state(id, TunnelState::Down));
        assert!(!table.set_state(999, TunnelState::Up)); // unknown id
    }

    #[test]
    fn close_removes_the_tunnel() {
        let mut table = TunnelTable::new();
        let id = table.create(TunnelSpec::local("127.0.0.1:5432", "db:5432"));
        assert!(table.close(id));
        assert!(table.get(id).is_none());
        assert!(table.is_empty());
        assert!(!table.close(id)); // already gone
    }

    #[test]
    fn dynamic_has_no_target_and_describes_as_socks() {
        let spec = TunnelSpec::dynamic("127.0.0.1:1080");
        assert!(spec.target.is_none());
        assert_eq!(spec.describe(), "-D 127.0.0.1:1080 (SOCKS)");
        assert_eq!(
            TunnelSpec::local("127.0.0.1:8080", "10.0.0.5:80").describe(),
            "-L 127.0.0.1:8080 → 10.0.0.5:80"
        );
    }
}
