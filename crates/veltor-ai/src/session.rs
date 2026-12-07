//! Agent session lifecycle and the live process that backs it (plan §4.8.A).
//!
//! An [`AgentSession`] is the pure, observable state of one running agent: its
//! identity, working directory and [`AgentStatus`]. The status is a small state
//! machine the panel renders and the approval queue drives — fully unit-tested.
//!
//! [`AgentProcess`] is the live side: it spawns the agent with `tokio`, writes
//! to its stdin and reads its output. It talks to a real process, so it is
//! exercised against installed agents rather than in CI — only its "program not
//! installed" mapping is unit-tested, since that needs no agent.

use std::path::PathBuf;
use std::process::Stdio;

use tokio::io::{AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::adapter::AgentAdapter;
use crate::error::{AgentError, AgentResult};

/// Where an agent is in its lifecycle. `Finished` carries the exit code;
/// `Error` carries a human-readable reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentStatus {
    /// Spawned, not yet confirmed running.
    Starting,
    /// Running and producing output.
    Running,
    /// Paused, waiting for the user to approve a pending action.
    WaitingApproval,
    /// Exited with this status code.
    Finished(i32),
    /// Failed; the string explains why.
    Error(String),
}

impl AgentStatus {
    /// Whether the agent has stopped (finished or errored) and will do no more.
    pub fn is_terminal(&self) -> bool {
        matches!(self, AgentStatus::Finished(_) | AgentStatus::Error(_))
    }

    /// A short label for the panel.
    pub fn label(&self) -> &'static str {
        match self {
            AgentStatus::Starting => "starting",
            AgentStatus::Running => "running",
            AgentStatus::WaitingApproval => "waiting",
            AgentStatus::Finished(_) => "finished",
            AgentStatus::Error(_) => "error",
        }
    }
}

/// A monotonically-assigned session id, unique within one panel.
pub type SessionId = u64;

/// The pure, observable state of one agent session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSession {
    pub id: SessionId,
    pub adapter: AgentAdapter,
    /// Working directory the agent runs in.
    pub cwd: PathBuf,
    /// Whether this session runs on this machine or on a remote host
    /// (`user@host`), for the unified panel.
    pub location: SessionLocation,
    pub status: AgentStatus,
}

/// Where a session runs, so the panel can show local and remote agents together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionLocation {
    Local,
    Remote(String),
}

impl SessionLocation {
    pub fn label(&self) -> String {
        match self {
            SessionLocation::Local => "local".to_owned(),
            SessionLocation::Remote(host) => host.clone(),
        }
    }
}

impl AgentSession {
    /// A new session in `Starting`.
    pub fn new(
        id: SessionId,
        adapter: AgentAdapter,
        cwd: impl Into<PathBuf>,
        location: SessionLocation,
    ) -> AgentSession {
        AgentSession {
            id,
            adapter,
            cwd: cwd.into(),
            location,
            status: AgentStatus::Starting,
        }
    }

    /// Set the status, rejecting any transition out of a terminal state (a
    /// finished or errored agent never runs again). Returns whether it changed.
    pub fn set_status(&mut self, next: AgentStatus) -> bool {
        if self.status.is_terminal() {
            return false;
        }
        self.status = next;
        true
    }

    pub fn mark_running(&mut self) -> bool {
        self.set_status(AgentStatus::Running)
    }

    pub fn mark_waiting(&mut self) -> bool {
        self.set_status(AgentStatus::WaitingApproval)
    }

    pub fn mark_finished(&mut self, code: i32) -> bool {
        self.set_status(AgentStatus::Finished(code))
    }

    pub fn mark_error(&mut self, reason: impl Into<String>) -> bool {
        self.set_status(AgentStatus::Error(reason.into()))
    }
}

/// A live agent process: the spawned child plus piped stdin/stdout.
///
/// Network/process-facing: exercised against real agents, not in CI.
pub struct AgentProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: Option<BufReader<ChildStdout>>,
}

impl AgentProcess {
    /// Spawn `adapter` in `cwd` with `extra` per-session arguments, piping
    /// stdin/stdout so VELTOR can interact with it.
    ///
    /// A missing program maps to [`AgentError::NotInstalled`] so the UI can
    /// report it without crashing, rather than a raw I/O error.
    pub fn spawn(
        adapter: &AgentAdapter,
        cwd: impl Into<PathBuf>,
        extra: &[String],
    ) -> AgentResult<AgentProcess> {
        let mut command = Command::new(&adapter.program);
        command
            .args(adapter.args_for(extra))
            .current_dir(cwd.into())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = command.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                AgentError::NotInstalled(adapter.program.clone())
            } else {
                AgentError::Spawn(e)
            }
        })?;

        let stdin = child.stdin.take();
        let stdout = child.stdout.take().map(BufReader::new);
        Ok(AgentProcess {
            child,
            stdin,
            stdout,
        })
    }

    /// Write a line to the agent's stdin (interaction).
    pub async fn send_line(&mut self, line: &str) -> AgentResult<()> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| AgentError::Io(closed_stdin()))?;
        stdin.write_all(line.as_bytes()).await?;
        stdin.write_all(b"\n").await?;
        stdin.flush().await?;
        Ok(())
    }

    /// Take ownership of the buffered stdout reader to stream output lines.
    pub fn take_stdout(&mut self) -> Option<BufReader<ChildStdout>> {
        self.stdout.take()
    }

    /// Ask the process to terminate (immediate cancellation).
    pub async fn kill(&mut self) -> AgentResult<()> {
        self.child.kill().await?;
        Ok(())
    }

    /// Wait for the process to exit and return its status code (or `None` if it
    /// was terminated by a signal with no code).
    pub async fn wait(&mut self) -> AgentResult<Option<i32>> {
        let status = self.child.wait().await?;
        Ok(status.code())
    }
}

fn closed_stdin() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::BrokenPipe, "agent stdin is closed")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> AgentSession {
        AgentSession::new(1, AgentAdapter::claude_code(), ".", SessionLocation::Local)
    }

    #[test]
    fn starts_in_starting_state() {
        assert_eq!(session().status, AgentStatus::Starting);
    }

    #[test]
    fn normal_lifecycle_transitions() {
        let mut s = session();
        assert!(s.mark_running());
        assert_eq!(s.status, AgentStatus::Running);
        assert!(s.mark_waiting());
        assert_eq!(s.status, AgentStatus::WaitingApproval);
        assert!(s.mark_running());
        assert!(s.mark_finished(0));
        assert_eq!(s.status, AgentStatus::Finished(0));
    }

    #[test]
    fn terminal_state_is_final() {
        let mut s = session();
        assert!(s.mark_error("boom"));
        assert!(s.status.is_terminal());
        // No transition escapes a terminal state.
        assert!(!s.mark_running());
        assert_eq!(s.status, AgentStatus::Error("boom".to_owned()));
    }

    #[test]
    fn remote_location_shows_the_host() {
        let s = AgentSession::new(
            2,
            AgentAdapter::gemini(),
            "/srv",
            SessionLocation::Remote("dev@prod-1".to_owned()),
        );
        assert_eq!(s.location.label(), "dev@prod-1");
    }

    // Deterministic without any agent installed: spawning a program that cannot
    // exist must map to NotInstalled, not a raw I/O error, so the UI survives.
    #[tokio::test]
    async fn spawning_a_missing_program_is_not_installed() {
        let adapter = AgentAdapter::custom("Nope", "veltor-no-such-agent-xyz", vec![]);
        match AgentProcess::spawn(&adapter, ".", &[]) {
            Err(AgentError::NotInstalled(program)) => {
                assert_eq!(program, "veltor-no-such-agent-xyz")
            }
            Err(other) => panic!("expected NotInstalled, got {other:?}"),
            Ok(_) => panic!("a missing program must not spawn"),
        }
    }
}
