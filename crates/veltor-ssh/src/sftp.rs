//! Live SFTP over an SSH session (plan §4.4). Built on `russh-sftp`.
//!
//! Opens the `sftp` subsystem on a channel of an authenticated [`Session`] and
//! exposes the operations the remote explorer and remote editor need: list a
//! directory, read a file, write a file, read its version fingerprint, and
//! transfer files both ways. Network-facing; exercised against real servers,
//! not in CI.
//!
//! The conflict-detection logic that uses [`fingerprint`](Sftp::fingerprint)
//! lives in [`crate::remote`] and is unit-tested there.

use std::path::Path;

use russh_sftp::client::SftpSession;
use tokio::io::AsyncWriteExt;

use crate::client::Session;
use crate::error::SshError;
use crate::remote::{sort_entries, RemoteEntry, RemoteFingerprint};

/// An open SFTP session over an SSH connection.
pub struct Sftp {
    inner: SftpSession,
}

fn transport<E: std::fmt::Display>(e: E) -> SshError {
    SshError::Transport(e.to_string())
}

impl Sftp {
    /// Start SFTP on `session` by requesting the `sftp` subsystem.
    pub async fn open(session: &Session) -> Result<Sftp, SshError> {
        let channel = session.open_channel().await?;
        channel.request_subsystem(true, "sftp").await?;
        let inner = SftpSession::new(channel.into_stream())
            .await
            .map_err(transport)?;
        Ok(Sftp { inner })
    }

    /// List a remote directory, sorted directories-first then by name.
    pub async fn list_dir(&self, path: &str) -> Result<Vec<RemoteEntry>, SshError> {
        let dir = self.inner.read_dir(path).await.map_err(transport)?;
        let mut entries: Vec<RemoteEntry> = dir
            .map(|entry| {
                let file_type = entry.file_type();
                let meta = entry.metadata();
                RemoteEntry {
                    name: entry.file_name(),
                    is_dir: file_type.is_dir(),
                    is_symlink: file_type.is_symlink(),
                    size: meta.size.unwrap_or(0),
                    mtime: meta.mtime.map(i64::from).unwrap_or(0),
                }
            })
            .collect();
        sort_entries(&mut entries);
        Ok(entries)
    }

    /// Read a remote file as UTF-8 (lossy), for the remote editor.
    pub async fn read_to_string(&self, path: &str) -> Result<String, SshError> {
        let bytes = self.inner.read(path).await.map_err(transport)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Overwrite a remote file with `bytes`.
    pub async fn write(&self, path: &str, bytes: &[u8]) -> Result<(), SshError> {
        let mut file = self.inner.create(path).await.map_err(transport)?;
        file.write_all(bytes).await?;
        file.flush().await?;
        file.shutdown().await?;
        Ok(())
    }

    /// The remote file's version fingerprint (size + mtime), for
    /// conflict detection in [`crate::remote::RemoteDocument`].
    pub async fn fingerprint(&self, path: &str) -> Result<RemoteFingerprint, SshError> {
        let meta = self.inner.metadata(path).await.map_err(transport)?;
        Ok(RemoteFingerprint::new(
            meta.size.unwrap_or(0),
            meta.mtime.map(i64::from).unwrap_or(0),
        ))
    }

    /// Download a remote file to a local path.
    pub async fn download(&self, remote: &str, local: &Path) -> Result<(), SshError> {
        let bytes = self.inner.read(remote).await.map_err(transport)?;
        tokio::fs::write(local, bytes).await?;
        Ok(())
    }

    /// Upload a local file to a remote path.
    pub async fn upload(&self, local: &Path, remote: &str) -> Result<(), SshError> {
        let bytes = tokio::fs::read(local).await?;
        self.write(remote, &bytes).await
    }
}
