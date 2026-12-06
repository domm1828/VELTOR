//! Crash-safe file writing (plan §4.5 — "guardado seguro con escritura
//! atómica").
//!
//! The content is written to a temporary file **in the same directory** as the
//! target, flushed and `fsync`ed, then renamed over the target. A rename within
//! one directory is atomic on every platform VELTOR targets, so a reader always
//! sees either the old file or the complete new one — never a half-written
//! file, even if the process is killed mid-write. On failure the temporary file
//! is removed, leaving the original untouched.

use std::fs::File;
use std::io::Write;
use std::path::Path;

use crate::error::EditorError;

/// Atomically write `bytes` to `path`, preserving the directory's other files.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), EditorError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| EditorError::NoParent(path.to_path_buf()))?;

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "veltor".to_owned());

    // A unique temp name beside the target (same filesystem → atomic rename).
    let unique = format!(
        "{}.{}.{}.tmp",
        file_name,
        std::process::id(),
        next_counter()
    );
    let tmp = parent.join(format!(".{unique}"));

    // Write + flush + fsync the temp file, cleaning it up on any error.
    if let Err(err) = write_synced(&tmp, bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(EditorError::io(path, err));
    }
    Ok(())
}

fn write_synced(tmp: &Path, bytes: &[u8]) -> Result<(), EditorError> {
    let mut file = File::create(tmp).map_err(|e| EditorError::io(tmp, e))?;
    file.write_all(bytes).map_err(|e| EditorError::io(tmp, e))?;
    file.flush().map_err(|e| EditorError::io(tmp, e))?;
    file.sync_all().map_err(|e| EditorError::io(tmp, e))?;
    Ok(())
}

/// A process-local monotonic counter, so two saves in the same millisecond do
/// not collide on the temp file name.
fn next_counter() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    COUNTER.fetch_add(1, Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn writes_and_replaces_atomically_without_leftovers() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("file.txt");

        atomic_write(&path, b"first").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first");

        atomic_write(&path, b"second, longer content").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second, longer content");

        // No stray temp files are left behind.
        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");
    }

    #[test]
    fn failure_to_write_leaves_the_original_intact() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("keep.txt");
        atomic_write(&path, b"original").unwrap();

        // Target the write at a path whose parent does not exist: it must fail
        // and must not have touched anything.
        let bad = dir.path().join("missing-subdir").join("x.txt");
        assert!(atomic_write(&bad, b"nope").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"original");
    }
}
