//! Storage error type.

use thiserror::Error;

/// Errors raised by config and database operations.
#[derive(Debug, Error)]
pub enum StorageError {
    /// A filesystem operation failed.
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    /// Parsing the TOML config failed.
    #[error("config parse error: {0}")]
    TomlDe(#[from] toml::de::Error),

    /// Serializing the TOML config failed.
    #[error("config serialize error: {0}")]
    TomlSer(#[from] toml::ser::Error),

    /// A database operation failed.
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    /// The config file's root was not a TOML table.
    #[error("config root is not a table")]
    NotATable,

    /// No per-user config/data directory is available on this platform.
    #[error("no per-user directory is available on this platform")]
    NoDir,
}

/// Convenience alias for results carrying a [`StorageError`].
pub type Result<T> = std::result::Result<T, StorageError>;
