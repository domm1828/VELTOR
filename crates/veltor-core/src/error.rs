//! Core error type.

use thiserror::Error;

/// Errors raised by the core.
#[derive(Debug, Error)]
pub enum CoreError {
    /// A filesystem operation failed.
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    /// (De)serializing persisted state failed.
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    /// No per-user data directory could be determined on this platform.
    #[error("no per-user data directory is available on this platform")]
    NoStateDir,

    /// Installing the tracing subscriber failed.
    #[error("could not initialise logging: {0}")]
    Logging(String),
}

/// Convenience alias for results carrying a [`CoreError`].
pub type Result<T> = std::result::Result<T, CoreError>;
