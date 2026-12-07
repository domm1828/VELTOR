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
    /// A transport/HTTP error talking to a model provider.
    Http(String),
    /// The provider returned an error response.
    Api { status: u16, message: String },
    /// A provider is misconfigured (missing key, no base URL, etc.).
    Config(String),
    /// The OS keyring could not store or read a credential.
    Keyring(String),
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
            AgentError::Http(e) => write!(f, "provider transport error: {e}"),
            AgentError::Api { status, message } => {
                write!(f, "provider returned {status}: {message}")
            }
            AgentError::Config(e) => write!(f, "provider misconfigured: {e}"),
            AgentError::Keyring(e) => write!(f, "keyring error: {e}"),
        }
    }
}

impl std::error::Error for AgentError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            AgentError::Spawn(e) | AgentError::Io(e) => Some(e),
            AgentError::NotInstalled(_)
            | AgentError::Http(_)
            | AgentError::Api { .. }
            | AgentError::Config(_)
            | AgentError::Keyring(_) => None,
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
