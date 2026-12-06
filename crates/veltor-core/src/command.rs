//! Commands: the only way the UI (or any module) asks the core to change state.

/// An intent sent to the core. The core validates it against the current state
/// and either applies it (emitting [`crate::Event::StateChanged`]) or rejects
/// it (emitting [`crate::Event::CommandRejected`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Create a new workspace with the given name.
    AddWorkspace(String),
    /// Make the workspace at this index active.
    SwitchWorkspace(usize),
    /// Open a session in the active workspace.
    OpenSession {
        /// Session title.
        title: String,
        /// Working directory to start in.
        cwd: String,
    },
    /// Close the session with this id in the active workspace.
    CloseSession(u64),
    /// Ask the core loop to shut down gracefully.
    Quit,
}
