//! Errors for the SSH layer.

use std::fmt;
use std::path::PathBuf;

/// An error from the SSH layer (profiles, keys, host keys, connection).
#[derive(Debug)]
pub enum SshError {
    /// A private key file has unsafe permissions (readable by others).
    InsecureKeyPermissions { path: PathBuf, mode: u32 },
    /// A private key could not be loaded or decoded.
    KeyLoad { path: PathBuf, reason: String },
    /// The server's host key is unknown and was not accepted.
    UnknownHostKey { host: String, fingerprint: String },
    /// The server's host key changed from the one on record: blocked.
    HostKeyChanged { host: String },
    /// Authentication failed (all offered methods rejected).
    AuthenticationFailed,
    /// An I/O error.
    Io(std::io::Error),
    /// An error from the underlying `russh` client.
    Transport(String),
}

impl fmt::Display for SshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SshError::InsecureKeyPermissions { path, mode } => write!(
                f,
                "private key {} has insecure permissions {:o} (readable by group/other); \
                 chmod 600 it before use",
                path.display(),
                mode
            ),
            SshError::KeyLoad { path, reason } => {
                write!(f, "cannot load private key {}: {reason}", path.display())
            }
            SshError::UnknownHostKey { host, fingerprint } => {
                write!(f, "unknown host key for {host} ({fingerprint})")
            }
            SshError::HostKeyChanged { host } => write!(
                f,
                "HOST KEY CHANGED for {host} — possible man-in-the-middle; connection blocked"
            ),
            SshError::AuthenticationFailed => write!(f, "SSH authentication failed"),
            SshError::Io(e) => write!(f, "I/O error: {e}"),
            SshError::Transport(e) => write!(f, "SSH transport error: {e}"),
        }
    }
}

impl std::error::Error for SshError {}

impl From<std::io::Error> for SshError {
    fn from(e: std::io::Error) -> Self {
        SshError::Io(e)
    }
}

impl From<russh::Error> for SshError {
    fn from(e: russh::Error) -> Self {
        SshError::Transport(e.to_string())
    }
}
