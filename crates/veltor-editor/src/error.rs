//! The crate's error type (hand-rolled, no `thiserror`).

use std::fmt;
use std::path::PathBuf;

/// An error from loading, saving or watching a file.
#[derive(Debug)]
pub enum EditorError {
    /// An I/O error, tagged with the path it happened on.
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// A path had no parent directory, so an atomic write could not place its
    /// temporary file beside the target.
    NoParent(PathBuf),
    /// Setting up the filesystem watcher failed.
    Watch(String),
}

impl EditorError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        EditorError::Io {
            path: path.into(),
            source,
        }
    }
}

impl fmt::Display for EditorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditorError::Io { path, source } => {
                write!(f, "io error on {}: {}", path.display(), source)
            }
            EditorError::NoParent(p) => write!(f, "no parent directory for {}", p.display()),
            EditorError::Watch(msg) => write!(f, "watch error: {msg}"),
        }
    }
}

impl std::error::Error for EditorError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            EditorError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}
