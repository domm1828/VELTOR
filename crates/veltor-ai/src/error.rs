//! Errors for the AI engine (plan §4.8).

use std::fmt;

/// Something that went wrong starting or driving a CLI agent.
#[derive(Debug)]
pub enum AgentError {
    /// The agent's program was not found on `PATH` (it is not installed, or the
    /// configured path is wrong). Carries the program name that was looked up.
    NotInstalled(String),
    /// The process could not be spawned for a reason other than a missing
    /// program (e.g. permissions).
    Spawn(std::io::Error),
    /// An I/O error while talking to a running agent.
    Io(std::io::Error),
}

impl fmt::Display for AgentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AgentError::NotInstalled(program) => {
                write!(
                    f,
                    "agent program '{program}' is not installed (not found on PATH)"
                )
            }
            AgentError::Spawn(e) => write!(f, "could not start agent: {e}"),
            AgentError::Io(e) => write!(f, "agent I/O error: {e}"),
        }
    }
}

impl std::error::Error for AgentError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            AgentError::Spawn(e) | AgentError::Io(e) => Some(e),
            AgentError::NotInstalled(_) => None,
        }
    }
}

impl From<std::io::Error> for AgentError {
    fn from(e: std::io::Error) -> Self {
        AgentError::Io(e)
    }
}

/// Convenience result alias for the AI engine.
pub type AgentResult<T> = Result<T, AgentError>;
