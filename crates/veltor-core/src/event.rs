//! Events: how the core tells the UI and modules what happened.

use crate::state::AppState;

/// Something the core broadcasts after handling a [`crate::Command`] or during
/// its lifecycle. The UI subscribes to these and re-renders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The state changed; carries a fresh snapshot to render.
    StateChanged(AppState),
    /// A command could not be applied to the current state.
    CommandRejected {
        /// Debug rendering of the offending command.
        command: String,
        /// Why it was rejected.
        reason: String,
    },
    /// The core loop is shutting down; no further events will follow.
    ShuttingDown,
}
