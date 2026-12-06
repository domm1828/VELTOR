//! Remote file model with conflict detection (plan §4.5).
//!
//! Editing a remote file must be as safe as editing a local one: VELTOR records
//! the file's version when it is opened and, before writing back, checks that
//! the version on the server has not changed underneath. If it has, the save is
//! refused as a [`Conflict`] so the UI can ask the user instead of silently
//! overwriting someone else's change.
//!
//! The "version" is a cheap [`RemoteFingerprint`] of size plus modification
//! time, which SFTP returns directly in a file's attributes — no second round
//! trip to hash the whole file. The logic here is pure and unit-tested; the
//! SFTP calls that read the fingerprint live in [`crate::sftp`].

use serde::{Deserialize, Serialize};

/// A cheap version marker for a remote file: its size and modification time
/// (seconds since the Unix epoch). Equality means "looks unchanged".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteFingerprint {
    pub size: u64,
    pub mtime: i64,
}

impl RemoteFingerprint {
    pub fn new(size: u64, mtime: i64) -> RemoteFingerprint {
        RemoteFingerprint { size, mtime }
    }
}

/// Raised when a remote file changed between open and save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Conflict;

/// A remote file open for editing: its path and the version seen at open.
#[derive(Debug, Clone)]
pub struct RemoteDocument {
    path: String,
    opened_at: RemoteFingerprint,
}

impl RemoteDocument {
    /// Open-time state: the path and the fingerprint read when the file loaded.
    pub fn new(path: impl Into<String>, opened_at: RemoteFingerprint) -> RemoteDocument {
        RemoteDocument {
            path: path.into(),
            opened_at,
        }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// Whether the current server-side fingerprint differs from open time.
    pub fn is_conflicted(&self, current: &RemoteFingerprint) -> bool {
        &self.opened_at != current
    }

    /// Check before writing back. `Ok(())` means safe to save; `Err(Conflict)`
    /// means the server copy changed and the user must decide.
    pub fn check_before_save(&self, current: &RemoteFingerprint) -> Result<(), Conflict> {
        if self.is_conflicted(current) {
            Err(Conflict)
        } else {
            Ok(())
        }
    }

    /// After a successful save (or an explicit overwrite), adopt the new
    /// fingerprint so later saves compare against it.
    pub fn mark_saved(&mut self, new: RemoteFingerprint) {
        self.opened_at = new;
    }
}

/// One entry in a remote directory listing (the remote tree view).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteEntry {
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub mtime: i64,
}

/// Join a remote base directory and a child name with forward slashes (remote
/// paths are POSIX even when VELTOR runs on Windows).
pub fn remote_join(base: &str, name: &str) -> String {
    if base.is_empty() || base == "/" {
        format!("/{}", name.trim_start_matches('/'))
    } else {
        format!(
            "{}/{}",
            base.trim_end_matches('/'),
            name.trim_start_matches('/')
        )
    }
}

/// Sort remote entries directories-first, then case-insensitively by name
/// (the order the tree view presents).
pub fn sort_entries(entries: &mut [RemoteEntry]) {
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_fingerprint_is_not_a_conflict() {
        let doc = RemoteDocument::new("/etc/hosts", RemoteFingerprint::new(120, 1000));
        assert!(doc
            .check_before_save(&RemoteFingerprint::new(120, 1000))
            .is_ok());
        assert!(!doc.is_conflicted(&RemoteFingerprint::new(120, 1000)));
    }

    #[test]
    fn changed_mtime_is_a_conflict() {
        let doc = RemoteDocument::new("/etc/hosts", RemoteFingerprint::new(120, 1000));
        assert_eq!(
            doc.check_before_save(&RemoteFingerprint::new(120, 2000)),
            Err(Conflict)
        );
    }

    #[test]
    fn changed_size_is_a_conflict() {
        let doc = RemoteDocument::new("/etc/hosts", RemoteFingerprint::new(120, 1000));
        assert!(doc.is_conflicted(&RemoteFingerprint::new(130, 1000)));
    }

    #[test]
    fn mark_saved_adopts_new_version() {
        let mut doc = RemoteDocument::new("/etc/hosts", RemoteFingerprint::new(120, 1000));
        let newer = RemoteFingerprint::new(140, 3000);
        doc.mark_saved(newer);
        assert!(doc.check_before_save(&newer).is_ok());
    }

    #[test]
    fn join_builds_posix_paths() {
        assert_eq!(remote_join("/var/log", "syslog"), "/var/log/syslog");
        assert_eq!(remote_join("/", "etc"), "/etc");
        assert_eq!(remote_join("/a/", "/b"), "/a/b");
    }

    #[test]
    fn sort_is_dirs_first_then_name() {
        let mut v = vec![
            RemoteEntry {
                name: "zed".into(),
                is_dir: false,
                is_symlink: false,
                size: 0,
                mtime: 0,
            },
            RemoteEntry {
                name: "Apps".into(),
                is_dir: true,
                is_symlink: false,
                size: 0,
                mtime: 0,
            },
            RemoteEntry {
                name: "bin".into(),
                is_dir: true,
                is_symlink: false,
                size: 0,
                mtime: 0,
            },
        ];
        sort_entries(&mut v);
        let names: Vec<&str> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["Apps", "bin", "zed"]);
    }
}
