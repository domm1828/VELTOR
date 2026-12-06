//! The crate's error type.
//!
//! The variant callers must handle is [`GitError::NeedsConfirmation`]: a
//! potentially destructive operation (checkout, stash pop/drop, branch delete,
//! file discard) carries **the exact `git` command** it stands for, so a UI can
//! show that precise command in its confirmation dialog (plan §9, §11 — "la
//! operación exacta escrita en el diálogo").

use std::fmt;

/// An error from a Git operation.
#[derive(Debug)]
pub enum GitError {
    /// A destructive operation was requested without confirmation. `command` is
    /// the exact `git` command it corresponds to, for the confirmation dialog.
    NeedsConfirmation { command: String },
    /// The operation needs at least one commit, but `HEAD` is unborn.
    UnbornHead,
    /// An error from libgit2.
    Git(git2::Error),
}

impl GitError {
    /// If this is a confirmation request, the exact `git` command to show.
    pub fn confirmation_command(&self) -> Option<&str> {
        match self {
            GitError::NeedsConfirmation { command } => Some(command),
            _ => None,
        }
    }
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GitError::NeedsConfirmation { command } => {
                write!(f, "needs confirmation: {command}")
            }
            GitError::UnbornHead => write!(f, "the repository has no commits yet"),
            GitError::Git(e) => write!(f, "git error: {e}"),
        }
    }
}

impl std::error::Error for GitError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            GitError::Git(e) => Some(e),
            _ => None,
        }
    }
}

impl From<git2::Error> for GitError {
    fn from(e: git2::Error) -> Self {
        GitError::Git(e)
    }
}
