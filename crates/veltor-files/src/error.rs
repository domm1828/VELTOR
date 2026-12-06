//! The crate's error type.
//!
//! Hand-rolled (no `thiserror`) to keep the dependency surface small. The
//! variants callers match on — [`FilesError::OutsideWorkspace`] and
//! [`FilesError::NeedsConfirmation`] — are the security- and safety-relevant
//! ones, so they are kept distinct from plain I/O failures.

use std::fmt;
use std::path::PathBuf;

/// An error from a file-tree, search or file-operation call.
#[derive(Debug)]
pub enum FilesError {
    /// The path resolved to a location outside the open workspace. Carries the
    /// offending caller-supplied path (not the resolved one, to avoid leaking
    /// where it pointed).
    OutsideWorkspace(PathBuf),
    /// A destructive operation was requested without confirmation.
    NeedsConfirmation(PathBuf),
    /// A path that was expected to be a directory is not one.
    NotADirectory(PathBuf),
    /// An underlying I/O error, tagged with the path it happened on.
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// Walking the tree failed (an `ignore`-crate error).
    Walk(String),
}

impl FilesError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        FilesError::Io {
            path: path.into(),
            source,
        }
    }
}

impl fmt::Display for FilesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FilesError::OutsideWorkspace(p) => {
                write!(f, "path escapes the workspace: {}", p.display())
            }
            FilesError::NeedsConfirmation(p) => {
                write!(
                    f,
                    "destructive operation needs confirmation: {}",
                    p.display()
                )
            }
            FilesError::NotADirectory(p) => {
                write!(f, "not a directory: {}", p.display())
            }
            FilesError::Io { path, source } => {
                write!(f, "io error on {}: {}", path.display(), source)
            }
            FilesError::Walk(msg) => write!(f, "tree walk failed: {msg}"),
        }
    }
}

impl std::error::Error for FilesError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FilesError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<ignore::Error> for FilesError {
    fn from(e: ignore::Error) -> Self {
        FilesError::Walk(e.to_string())
    }
}
