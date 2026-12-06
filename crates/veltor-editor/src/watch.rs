//! Push notification of external changes with `notify` (plan §4.5).
//!
//! [`FileWatcher`] watches the *parent directory* of the open file (not the
//! file itself) so that atomic saves — which replace the file via a rename —
//! are still noticed, and filters events down to the target file. The UI polls
//! [`FileWatcher::changed`] each tick; when it reports a change, the UI
//! re-checks [`crate::Document::externally_changed`] and warns the user. The
//! content fingerprint in `Document` is the source of truth; the watcher just
//! says *when* to look.

use std::path::Path;
use std::sync::mpsc::{self, Receiver};

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};

use crate::error::EditorError;

/// A filesystem watcher for a single file.
pub struct FileWatcher {
    // Kept alive for the lifetime of the watch; dropping it stops watching.
    _watcher: RecommendedWatcher,
    rx: Receiver<()>,
}

impl FileWatcher {
    /// Start watching `path` for external changes.
    pub fn new(path: &Path) -> Result<FileWatcher, EditorError> {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| Path::new(".").to_path_buf());

        let canonical = std::fs::canonicalize(path).ok();
        let file_name = path.file_name().map(|n| n.to_os_string());

        let (tx, rx) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            if let Ok(event) = res {
                let hit = event.paths.iter().any(|p| {
                    if let Some(target) = &canonical {
                        if std::fs::canonicalize(p).ok().as_deref() == Some(target.as_path()) {
                            return true;
                        }
                    }
                    match (&file_name, p.file_name()) {
                        (Some(want), Some(got)) => want == got,
                        _ => false,
                    }
                });
                if hit {
                    let _ = tx.send(());
                }
            }
        })
        .map_err(|e| EditorError::Watch(e.to_string()))?;

        watcher
            .watch(&dir, RecursiveMode::NonRecursive)
            .map_err(|e| EditorError::Watch(e.to_string()))?;

        Ok(FileWatcher {
            _watcher: watcher,
            rx,
        })
    }

    /// Whether any change to the watched file has been seen since the last call.
    /// Non-blocking; drains all pending events.
    pub fn changed(&self) -> bool {
        let mut any = false;
        while self.rx.try_recv().is_ok() {
            any = true;
        }
        any
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::Duration;
    use tempfile::tempdir;

    #[test]
    fn notices_an_external_write() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("watched.txt");
        fs::write(&path, "start").unwrap();

        let watcher = FileWatcher::new(&path).unwrap();

        // Rewrite the file until the watcher reports a change (filesystem event
        // delivery is asynchronous and, on macOS, slightly latent).
        let mut saw_change = false;
        for i in 0..60 {
            fs::write(&path, format!("change {i}")).unwrap();
            std::thread::sleep(Duration::from_millis(100));
            if watcher.changed() {
                saw_change = true;
                break;
            }
        }
        assert!(saw_change, "watcher never reported the external write");
    }
}
