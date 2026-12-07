//! Errors for the MCP client (plan §4.10).

use std::fmt;

use crate::server::StartRefused;

/// Something that went wrong starting or talking to an MCP server.
#[derive(Debug)]
pub enum McpError {
    /// The server comes from a repository and was not confirmed.
    StartRefused(String),
    /// The server program was not found.
    NotInstalled(String),
    /// A tool call was refused by its permission.
    Denied(String),
    /// A protocol-level problem (bad message, server error response).
    Protocol(String),
    /// An I/O error talking to the server.
    Io(std::io::Error),
}

impl fmt::Display for McpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            McpError::StartRefused(s) => write!(f, "{s}"),
            McpError::NotInstalled(p) => write!(f, "MCP server program '{p}' is not installed"),
            McpError::Denied(t) => write!(f, "tool call denied by permission: {t}"),
            McpError::Protocol(s) => write!(f, "MCP protocol error: {s}"),
            McpError::Io(e) => write!(f, "MCP I/O error: {e}"),
        }
    }
}

impl std::error::Error for McpError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            McpError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for McpError {
    fn from(e: std::io::Error) -> Self {
        McpError::Io(e)
    }
}

impl From<StartRefused> for McpError {
    fn from(e: StartRefused) -> Self {
        McpError::StartRefused(e.to_string())
    }
}

/// Convenience result alias for the MCP client.
pub type McpResult<T> = Result<T, McpError>;
