//! The unified agent panel (plan §4.8, §2).
//!
//! One place to supervise every agent — local and remote — with its state,
//! working directory and resource use when the provider reports it. The panel
//! is a pure registry: it assigns session ids, tracks status transitions, and
//! lists agents for rendering. Driving real agents lives in [`crate::session`];
//! this is the observable model the TUI reads.

use crate::adapter::AgentAdapter;
use crate::session::{AgentSession, AgentStatus, SessionId, SessionLocation};

/// Resource use for one agent, shown only for the fields the provider reports;
/// a `None` is displayed as unavailable rather than zero (plan §4.7 spirit).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AgentUsage {
    pub tokens: Option<u64>,
    pub cost_usd: Option<f64>,
}

/// One row in the panel: a session plus whatever usage is known for it.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelEntry {
    pub session: AgentSession,
    pub usage: AgentUsage,
}

/// The panel of all agents the user is supervising.
#[derive(Debug, Default)]
pub struct AgentPanel {
    next_id: SessionId,
    entries: Vec<PanelEntry>,
}

impl AgentPanel {
    pub fn new() -> AgentPanel {
        AgentPanel::default()
    }

    /// Register a new agent session (status `Starting`); returns its id.
    pub fn register(
        &mut self,
        adapter: AgentAdapter,
        cwd: impl Into<std::path::PathBuf>,
        location: SessionLocation,
    ) -> SessionId {
        let id = self.next_id;
        self.next_id += 1;
        self.entries.push(PanelEntry {
            session: AgentSession::new(id, adapter, cwd, location),
            usage: AgentUsage::default(),
        });
        id
    }

    /// All agents, in registration order.
    pub fn entries(&self) -> &[PanelEntry] {
        &self.entries
    }

    pub fn get(&self, id: SessionId) -> Option<&PanelEntry> {
        self.entries.iter().find(|e| e.session.id == id)
    }

    fn entry_mut(&mut self, id: SessionId) -> Option<&mut PanelEntry> {
        self.entries.iter_mut().find(|e| e.session.id == id)
    }

    /// Update an agent's status; returns whether it changed (a terminal state
    /// never transitions again — see [`AgentSession::set_status`]).
    pub fn set_status(&mut self, id: SessionId, status: AgentStatus) -> bool {
        match self.entry_mut(id) {
            Some(e) => e.session.set_status(status),
            None => false,
        }
    }

    /// Record reported resource use for an agent. Returns whether the id exists.
    pub fn set_usage(&mut self, id: SessionId, usage: AgentUsage) -> bool {
        match self.entry_mut(id) {
            Some(e) => {
                e.usage = usage;
                true
            }
            None => false,
        }
    }

    /// Mark an agent cancelled: it moves to `Error("cancelled")` so it reads as
    /// terminal. The caller tears down the live process (immediate
    /// cancellation). Returns whether the id was found and still cancellable.
    pub fn cancel(&mut self, id: SessionId) -> bool {
        match self.entry_mut(id) {
            Some(e) => e.session.mark_error("cancelled"),
            None => false,
        }
    }

    /// Agents that are not in a terminal state (still running or waiting).
    pub fn active(&self) -> impl Iterator<Item = &PanelEntry> {
        self.entries
            .iter()
            .filter(|e| !e.session.status.is_terminal())
    }

    /// Remove finished/errored agents from the panel (housekeeping).
    pub fn prune_terminal(&mut self) {
        self.entries.retain(|e| !e.session.status.is_terminal());
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel_with_two() -> (AgentPanel, SessionId, SessionId) {
        let mut p = AgentPanel::new();
        let a = p.register(AgentAdapter::claude_code(), ".", SessionLocation::Local);
        let b = p.register(
            AgentAdapter::gemini(),
            "/srv/app",
            SessionLocation::Remote("dev@prod-1".to_owned()),
        );
        (p, a, b)
    }

    #[test]
    fn lists_local_and_remote_with_state() {
        let (p, _a, _b) = panel_with_two();
        assert_eq!(p.entries().len(), 2);
        let locations: Vec<_> = p
            .entries()
            .iter()
            .map(|e| e.session.location.label())
            .collect();
        assert_eq!(locations, vec!["local", "dev@prod-1"]);
        // Both start in Starting.
        assert!(p
            .entries()
            .iter()
            .all(|e| e.session.status == AgentStatus::Starting));
    }

    #[test]
    fn tracks_status_and_usage() {
        let (mut p, a, _b) = panel_with_two();
        assert!(p.set_status(a, AgentStatus::Running));
        assert_eq!(p.get(a).unwrap().session.status, AgentStatus::Running);
        assert!(p.set_usage(
            a,
            AgentUsage {
                tokens: Some(1200),
                cost_usd: Some(0.03)
            }
        ));
        assert_eq!(p.get(a).unwrap().usage.tokens, Some(1200));
    }

    #[test]
    fn cancel_moves_to_terminal_and_drops_from_active() {
        let (mut p, a, b) = panel_with_two();
        assert!(p.cancel(a));
        assert!(p.get(a).unwrap().session.status.is_terminal());
        let active: Vec<_> = p.active().map(|e| e.session.id).collect();
        assert_eq!(active, vec![b]);
        // Cancelling an already-terminal agent is a no-op.
        assert!(!p.cancel(a));
    }

    #[test]
    fn prune_removes_finished_agents() {
        let (mut p, a, _b) = panel_with_two();
        p.set_status(a, AgentStatus::Finished(0));
        p.prune_terminal();
        assert_eq!(p.entries().len(), 1);
    }

    #[test]
    fn unknown_id_is_reported_false() {
        let (mut p, _a, _b) = panel_with_two();
        assert!(!p.set_status(999, AgentStatus::Running));
        assert!(!p.set_usage(999, AgentUsage::default()));
        assert!(p.get(999).is_none());
    }
}
