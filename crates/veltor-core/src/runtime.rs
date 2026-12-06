//! The core runtime: the command → state → event loop and its handle.

use thiserror::Error;
use tokio::sync::{broadcast, mpsc};
use veltor_events::Bus;

use crate::command::Command;
use crate::error::Result;
use crate::event::Event;
use crate::session_store::SessionStore;
use crate::state::AppState;

/// How many commands may be queued before senders must wait.
const COMMAND_QUEUE: usize = 128;

/// Returned by [`CoreHandle::send`] when the core loop is no longer running.
#[derive(Debug, Error)]
#[error("the core is no longer running")]
pub struct CoreClosed;

/// Owns the global state and runs the event loop. Create it with [`Core::new`]
/// (or [`Core::restored`]), then drive it with [`Core::run`] on a Tokio task.
pub struct Core {
    state: AppState,
    commands: mpsc::Receiver<Command>,
    events: Bus<Event>,
}

/// A cheap, cloneable handle the UI and modules use to talk to the core: send
/// [`Command`]s in, and [`subscribe`](CoreHandle::subscribe) to [`Event`]s out.
#[derive(Clone)]
pub struct CoreHandle {
    commands: mpsc::Sender<Command>,
    events: Bus<Event>,
}

impl CoreHandle {
    /// Send a command to the core. Fails only if the core has stopped.
    pub async fn send(&self, command: Command) -> std::result::Result<(), CoreClosed> {
        self.commands.send(command).await.map_err(|_| CoreClosed)
    }

    /// Subscribe to the event stream. Each subscriber sees every event emitted
    /// after it subscribes.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }
}

impl Core {
    /// Create a core with the given initial state and its handle.
    pub fn new(initial: AppState) -> (Core, CoreHandle) {
        let (tx, rx) = mpsc::channel(COMMAND_QUEUE);
        let events: Bus<Event> = Bus::default();
        let core = Core {
            state: initial,
            commands: rx,
            events: events.clone(),
        };
        let handle = CoreHandle {
            commands: tx,
            events,
        };
        (core, handle)
    }

    /// Create a core whose initial state is restored from `store` (or empty if
    /// nothing was persisted yet).
    pub fn restored(store: &dyn SessionStore) -> Result<(Core, CoreHandle)> {
        let state = store.load()?.unwrap_or_default();
        Ok(Core::new(state))
    }

    /// The current state (mainly for tests and startup wiring).
    pub fn state(&self) -> &AppState {
        &self.state
    }

    /// Run the loop until a [`Command::Quit`] arrives or every [`CoreHandle`]
    /// is dropped. Consumes the core.
    pub async fn run(mut self) {
        while let Some(command) = self.commands.recv().await {
            if matches!(command, Command::Quit) {
                self.events.publish(Event::ShuttingDown);
                break;
            }
            self.apply(command);
        }
    }

    fn apply(&mut self, command: Command) {
        let applied = match &command {
            Command::AddWorkspace(name) => {
                self.state.add_workspace(name.clone());
                true
            }
            Command::SwitchWorkspace(index) => self.state.switch_workspace(*index),
            Command::OpenSession { title, cwd } => self
                .state
                .open_session(title.clone(), cwd.clone())
                .is_some(),
            Command::CloseSession(id) => self.state.close_session(*id),
            Command::Quit => unreachable!("Quit is handled in run()"),
        };

        if applied {
            self.events.publish(Event::StateChanged(self.state.clone()));
        } else {
            self.events.publish(Event::CommandRejected {
                command: format!("{command:?}"),
                reason: "command could not be applied to the current state".to_owned(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn commands_mutate_state_and_emit_events() {
        let (core, handle) = Core::new(AppState::default());
        let mut events = handle.subscribe();
        let loop_task = tokio::spawn(core.run());

        handle
            .send(Command::AddWorkspace("main".into()))
            .await
            .unwrap();
        match events.recv().await.unwrap() {
            Event::StateChanged(s) => assert_eq!(s.workspaces.len(), 1),
            other => panic!("unexpected event: {other:?}"),
        }

        handle
            .send(Command::OpenSession {
                title: "sh".into(),
                cwd: ".".into(),
            })
            .await
            .unwrap();
        match events.recv().await.unwrap() {
            Event::StateChanged(s) => assert_eq!(s.active().unwrap().sessions.len(), 1),
            other => panic!("unexpected event: {other:?}"),
        }

        handle.send(Command::Quit).await.unwrap();
        assert_eq!(events.recv().await.unwrap(), Event::ShuttingDown);
        loop_task.await.unwrap();
    }

    #[tokio::test]
    async fn invalid_command_is_rejected_not_applied() {
        let (core, handle) = Core::new(AppState::default());
        let mut events = handle.subscribe();
        let loop_task = tokio::spawn(core.run());

        // No workspaces yet, so switching is rejected.
        handle.send(Command::SwitchWorkspace(3)).await.unwrap();
        match events.recv().await.unwrap() {
            Event::CommandRejected { reason, .. } => assert!(!reason.is_empty()),
            other => panic!("unexpected event: {other:?}"),
        }

        handle.send(Command::Quit).await.unwrap();
        let _ = events.recv().await;
        loop_task.await.unwrap();
    }

    #[tokio::test]
    async fn send_after_shutdown_fails() {
        let (core, handle) = Core::new(AppState::default());
        let loop_task = tokio::spawn(core.run());
        handle.send(Command::Quit).await.unwrap();
        loop_task.await.unwrap();
        // The loop has ended and dropped the receiver.
        assert!(handle
            .send(Command::AddWorkspace("x".into()))
            .await
            .is_err());
    }
}
