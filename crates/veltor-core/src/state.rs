//! The global application state the core owns.
//!
//! The UI renders snapshots of this and never mutates it directly (plan §7).
//! It is serializable so the last session can be restored on restart
//! ([`crate::session_store`]).

use serde::{Deserialize, Serialize};

/// A terminal session within a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    /// Stable identifier, unique within its workspace.
    pub id: u64,
    /// Human-readable title (e.g. the running program).
    pub title: String,
    /// Working directory the session started in.
    pub cwd: String,
}

/// A named set of sessions the user switches between.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    /// Workspace name, shown in the UI.
    pub name: String,
    /// Open sessions, in display order.
    pub sessions: Vec<Session>,
}

impl Workspace {
    /// Create an empty workspace.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            sessions: Vec::new(),
        }
    }
}

/// The whole application state. Mutated only by the core in response to
/// [`crate::Command`]s.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AppState {
    /// All workspaces, in display order.
    pub workspaces: Vec<Workspace>,
    /// Index into `workspaces` of the active workspace, if any.
    pub active_workspace: Option<usize>,
}

impl AppState {
    /// The active workspace, if one is selected.
    pub fn active(&self) -> Option<&Workspace> {
        match self.active_workspace {
            Some(i) => self.workspaces.get(i),
            None => None,
        }
    }

    fn active_mut(&mut self) -> Option<&mut Workspace> {
        match self.active_workspace {
            Some(i) => self.workspaces.get_mut(i),
            None => None,
        }
    }

    /// Add a workspace, returning its index. It becomes active if none was.
    pub fn add_workspace(&mut self, name: impl Into<String>) -> usize {
        self.workspaces.push(Workspace::new(name));
        let index = self.workspaces.len() - 1;
        if self.active_workspace.is_none() {
            self.active_workspace = Some(index);
        }
        index
    }

    /// Switch the active workspace. Returns `false` if `index` is out of range.
    pub fn switch_workspace(&mut self, index: usize) -> bool {
        if index < self.workspaces.len() {
            self.active_workspace = Some(index);
            true
        } else {
            false
        }
    }

    /// Open a session in the active workspace, returning its new id, or `None`
    /// if there is no active workspace.
    pub fn open_session(
        &mut self,
        title: impl Into<String>,
        cwd: impl Into<String>,
    ) -> Option<u64> {
        let workspace = self.active_mut()?;
        let id = workspace.sessions.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        workspace.sessions.push(Session {
            id,
            title: title.into(),
            cwd: cwd.into(),
        });
        Some(id)
    }

    /// Close a session by id in the active workspace. Returns `false` if no
    /// such session exists.
    pub fn close_session(&mut self, id: u64) -> bool {
        let Some(workspace) = self.active_mut() else {
            return false;
        };
        let before = workspace.sessions.len();
        workspace.sessions.retain(|s| s.id != id);
        workspace.sessions.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_workspace_becomes_active() {
        let mut s = AppState::default();
        assert!(s.active().is_none());
        let i = s.add_workspace("main");
        assert_eq!(i, 0);
        assert_eq!(s.active().unwrap().name, "main");
    }

    #[test]
    fn sessions_get_increasing_ids_and_can_close() {
        let mut s = AppState::default();
        s.add_workspace("main");
        let a = s.open_session("sh", "/").unwrap();
        let b = s.open_session("vim", "/").unwrap();
        assert_eq!((a, b), (1, 2));
        assert_eq!(s.active().unwrap().sessions.len(), 2);
        assert!(s.close_session(a));
        assert!(!s.close_session(a)); // already gone
        assert_eq!(s.active().unwrap().sessions.len(), 1);
    }

    #[test]
    fn open_session_without_workspace_fails() {
        let mut s = AppState::default();
        assert!(s.open_session("sh", "/").is_none());
    }

    #[test]
    fn switch_workspace_bounds_checked() {
        let mut s = AppState::default();
        s.add_workspace("a");
        s.add_workspace("b");
        assert!(s.switch_workspace(1));
        assert_eq!(s.active().unwrap().name, "b");
        assert!(!s.switch_workspace(9));
    }
}
