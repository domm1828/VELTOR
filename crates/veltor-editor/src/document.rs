//! A file-backed document: load, atomic save, and external-change detection
//! (plan §4.5).
//!
//! A [`Document`] remembers a fingerprint of the file as VELTOR last wrote or
//! read it (its length and a content hash). [`Document::externally_changed`]
//! re-reads the file and compares, so a modification made by another program
//! (or `$EDITOR`) while the buffer is open is detected and can be surfaced to
//! the user. The fingerprint is content-based, not timestamp-based, so it does
//! not depend on filesystem clock resolution.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use crate::atomic::atomic_write;
use crate::error::EditorError;

/// A fingerprint of the file content VELTOR last saw on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fingerprint {
    len: u64,
    hash: u64,
}

impl Fingerprint {
    fn of(bytes: &[u8]) -> Fingerprint {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut hasher);
        Fingerprint {
            len: bytes.len() as u64,
            hash: hasher.finish(),
        }
    }
}

/// A file opened for editing.
#[derive(Debug, Clone)]
pub struct Document {
    path: PathBuf,
    /// Fingerprint of the on-disk content VELTOR last read or wrote. `None`
    /// means the file did not exist when it was opened.
    disk: Option<Fingerprint>,
}

impl Document {
    /// Open `path`, returning the document and its current text. A path that
    /// does not exist opens as an empty, unsaved document.
    pub fn open(path: impl Into<PathBuf>) -> Result<(Document, String), EditorError> {
        let path = path.into();
        match std::fs::read(&path) {
            Ok(bytes) => {
                let disk = Some(Fingerprint::of(&bytes));
                let text = String::from_utf8_lossy(&bytes).into_owned();
                Ok((Document { path, disk }, text))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Ok((Document { path, disk: None }, String::new()))
            }
            Err(e) => Err(EditorError::io(path, e)),
        }
    }

    /// The document's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Save `text` atomically and update the recorded on-disk fingerprint.
    pub fn save(&mut self, text: &str) -> Result<(), EditorError> {
        let bytes = text.as_bytes();
        atomic_write(&self.path, bytes)?;
        self.disk = Some(Fingerprint::of(bytes));
        Ok(())
    }

    /// Whether the file on disk differs from what VELTOR last read or wrote
    /// (an external modification, creation or deletion).
    pub fn externally_changed(&self) -> bool {
        match std::fs::read(&self.path) {
            Ok(bytes) => self.disk != Some(Fingerprint::of(&bytes)),
            // Not found now: changed iff it existed before.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.disk.is_some(),
            // Unreadable: treat as changed so the user is prompted.
            Err(_) => true,
        }
    }

    /// Re-read the file, returning its current text and refreshing the recorded
    /// fingerprint (used after the user chooses to reload an externally changed
    /// file).
    pub fn reload(&mut self) -> Result<String, EditorError> {
        let bytes = std::fs::read(&self.path).map_err(|e| EditorError::io(&self.path, e))?;
        self.disk = Some(Fingerprint::of(&bytes));
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn open_save_round_trips_and_is_not_dirty_on_disk() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, "hello").unwrap();

        let (mut doc, text) = Document::open(&path).unwrap();
        assert_eq!(text, "hello");
        assert!(!doc.externally_changed());

        doc.save("hello world").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "hello world");
        // After our own save the document is in sync with disk.
        assert!(!doc.externally_changed());
    }

    #[test]
    fn detects_an_external_modification() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, "one").unwrap();

        let (doc, _) = Document::open(&path).unwrap();
        assert!(!doc.externally_changed());

        // Another program rewrites the file.
        fs::write(&path, "two").unwrap();
        assert!(doc.externally_changed());
    }

    #[test]
    fn detects_external_deletion() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, "x").unwrap();
        let (doc, _) = Document::open(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert!(doc.externally_changed());
    }

    #[test]
    fn opening_a_missing_file_starts_empty() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("new.txt");
        let (mut doc, text) = Document::open(&path).unwrap();
        assert_eq!(text, "");
        doc.save("created").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "created");
    }

    #[test]
    fn reload_refreshes_the_fingerprint() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, "one").unwrap();
        let (mut doc, _) = Document::open(&path).unwrap();
        fs::write(&path, "two").unwrap();
        assert!(doc.externally_changed());
        let text = doc.reload().unwrap();
        assert_eq!(text, "two");
        assert!(!doc.externally_changed());
    }
}
