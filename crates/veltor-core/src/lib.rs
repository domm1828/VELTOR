//! Global state, module lifecycle, task coordination and error handling.
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! This is the hub of the application (plan §4.1, §7). It owns the global
//! [`AppState`], runs the command → state → event loop ([`Core`]), restores the
//! last session on start ([`SessionStore`]), sets up redacting file logging
//! ([`logging`]) and provides the [`doctor`] diagnostics framework.
//!
//! Per ADR 0004 this crate depends only on `veltor-events`, `veltor-security`,
//! `veltor-storage` and `veltor-i18n`. The UI never mutates state directly: it
//! sends [`Command`]s and observes [`Event`]s through a [`CoreHandle`].

pub mod command;
pub mod doctor;
pub mod error;
pub mod event;
pub mod logging;
pub mod notify;
pub mod runtime;
pub mod session_store;
pub mod state;
pub mod tasks;

pub use command::Command;
pub use error::{CoreError, Result};
pub use event::Event;
pub use notify::{Channel, Notification, NotificationCenter, NotificationKind, Urgency};
pub use runtime::{Core, CoreClosed, CoreHandle};
pub use session_store::{JsonFileSessionStore, SessionStore};
pub use state::{AppState, Session, Workspace};
pub use tasks::{Task, TaskKind, TaskStatus, TaskTable};

/// Crate name, exposed for diagnostics and smoke tests.
pub const CRATE_NAME: &str = "veltor-core";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "veltor-core");
    }
}
