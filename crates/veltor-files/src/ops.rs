//! Safe file operations: create, rename, move, copy, delete (plan §4.4, §9).
//!
//! Two guarantees, both enforced here rather than left to the UI:
//!
//! - **Confinement.** Every path in an operation is resolved through the
//!   [`Workspace`], so neither source nor destination can land outside it (via
//!   `..` or a symlink). A rename/move cannot be used to drag a file out.
//! - **Confirmation for destructive work.** [`Op::is_destructive`] flags any
//!   operation that deletes data or overwrites an existing file. [`execute`]
//!   refuses such an operation unless the caller passes `confirmed = true`, so
//!   a UI must have asked the user first. [`preview`] reports the same facts up
//!   front without touching the disk.

use std::path::{Path, PathBuf};

use crate::safety::Workspace;
use crate::FilesError;

/// What to create with [`Op::Create`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
}

/// A requested file operation, in terms of workspace-relative or absolute paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// Create a new empty file or directory.
    Create { path: PathBuf, kind: EntryKind },
    /// Rename or move `from` to `to` (same operation; "rename" is the in-place case).
    Rename { from: PathBuf, to: PathBuf },
    /// Copy `from` to `to`.
    Copy { from: PathBuf, to: PathBuf },
    /// Delete `path`. Directories require `recursive = true`.
    Delete { path: PathBuf, recursive: bool },
}

/// What an operation would do, computed without modifying the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpPreview {
    /// Whether the operation destroys existing data (a delete, or an overwrite).
    pub destructive: bool,
    /// Whether it overwrites an already-existing destination.
    pub overwrites: bool,
    /// The resolved, confined paths the operation will act on.
    pub resolved: Vec<PathBuf>,
}

/// Safe operations against one workspace.
#[derive(Debug, Clone)]
pub struct FileOps<'a> {
    ws: &'a Workspace,
}

impl<'a> FileOps<'a> {
    pub fn new(ws: &'a Workspace) -> Self {
        FileOps { ws }
    }

    /// Resolve and inspect `op` without performing it. Fails if any path escapes
    /// the workspace.
    pub fn preview(&self, op: &Op) -> Result<OpPreview, FilesError> {
        match op {
            Op::Create { path, .. } => {
                let resolved = self.ws.resolve(path)?;
                let overwrites = resolved.exists();
                Ok(OpPreview {
                    destructive: overwrites,
                    overwrites,
                    resolved: vec![resolved],
                })
            }
            Op::Rename { from, to } | Op::Copy { from, to } => {
                let from = self.ws.resolve(from)?;
                let to = self.ws.resolve(to)?;
                let overwrites = to.exists();
                Ok(OpPreview {
                    destructive: overwrites,
                    overwrites,
                    resolved: vec![from, to],
                })
            }
            Op::Delete { path, .. } => {
                let resolved = self.ws.resolve(path)?;
                Ok(OpPreview {
                    destructive: true,
                    overwrites: false,
                    resolved: vec![resolved],
                })
            }
        }
    }

    /// Perform `op`. A destructive operation (per [`Op::is_destructive`] /
    /// [`OpPreview::destructive`]) is refused with [`FilesError::NeedsConfirmation`]
    /// unless `confirmed` is `true`.
    pub fn execute(&self, op: &Op, confirmed: bool) -> Result<(), FilesError> {
        let preview = self.preview(op)?;
        if preview.destructive && !confirmed {
            let path = preview.resolved.last().cloned().unwrap_or_default();
            return Err(FilesError::NeedsConfirmation(path));
        }

        match op {
            Op::Create { kind, .. } => {
                let target = &preview.resolved[0];
                match kind {
                    EntryKind::Dir => {
                        std::fs::create_dir_all(target).map_err(|e| FilesError::io(target, e))?;
                    }
                    EntryKind::File => {
                        if let Some(parent) = target.parent() {
                            std::fs::create_dir_all(parent)
                                .map_err(|e| FilesError::io(parent, e))?;
                        }
                        std::fs::write(target, b"").map_err(|e| FilesError::io(target, e))?;
                    }
                }
            }
            Op::Rename { .. } => {
                let (from, to) = (&preview.resolved[0], &preview.resolved[1]);
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| FilesError::io(parent, e))?;
                }
                std::fs::rename(from, to).map_err(|e| FilesError::io(from, e))?;
            }
            Op::Copy { .. } => {
                let (from, to) = (&preview.resolved[0], &preview.resolved[1]);
                copy_path(from, to)?;
            }
            Op::Delete { recursive, .. } => {
                let target = &preview.resolved[0];
                let meta = target
                    .symlink_metadata()
                    .map_err(|e| FilesError::io(target, e))?;
                if meta.is_dir() {
                    if *recursive {
                        std::fs::remove_dir_all(target).map_err(|e| FilesError::io(target, e))?;
                    } else {
                        std::fs::remove_dir(target).map_err(|e| FilesError::io(target, e))?;
                    }
                } else {
                    std::fs::remove_file(target).map_err(|e| FilesError::io(target, e))?;
                }
            }
        }
        Ok(())
    }
}

impl Op {
    /// Whether this operation is inherently destructive (a delete). Overwrite of
    /// an existing destination is also destructive but depends on the disk, so
    /// it is reported by [`FileOps::preview`] rather than here.
    pub fn is_destructive(&self) -> bool {
        matches!(self, Op::Delete { .. })
    }
}

fn copy_path(from: &Path, to: &Path) -> Result<(), FilesError> {
    let meta = from
        .symlink_metadata()
        .map_err(|e| FilesError::io(from, e))?;
    if meta.is_dir() {
        std::fs::create_dir_all(to).map_err(|e| FilesError::io(to, e))?;
        for entry in std::fs::read_dir(from).map_err(|e| FilesError::io(from, e))? {
            let entry = entry.map_err(|e| FilesError::io(from, e))?;
            copy_path(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| FilesError::io(parent, e))?;
        }
        std::fs::copy(from, to).map_err(|e| FilesError::io(from, e))?;
        Ok(())
    }
}

/// A bounded preview of a file's text content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextPreview {
    pub text: String,
    /// `true` if the file is longer than the requested cap.
    pub truncated: bool,
    /// `true` if the file looks binary (text is best-effort lossy UTF-8).
    pub binary: bool,
}

/// Read up to `max_bytes` of `path` as text for a preview pane. The path is
/// confined to the workspace; binary files are flagged, not rendered in full.
pub fn preview_text(
    ws: &Workspace,
    path: impl AsRef<Path>,
    max_bytes: usize,
) -> Result<TextPreview, FilesError> {
    let resolved = ws.resolve(path)?;
    let meta = std::fs::metadata(&resolved).map_err(|e| FilesError::io(&resolved, e))?;
    let truncated = meta.len() as usize > max_bytes;

    let bytes = read_capped(&resolved, max_bytes)?;
    let binary = bytes[..bytes.len().min(8192)].contains(&0);
    Ok(TextPreview {
        text: String::from_utf8_lossy(&bytes).into_owned(),
        truncated,
        binary,
    })
}

fn read_capped(path: &Path, max_bytes: usize) -> Result<Vec<u8>, FilesError> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| FilesError::io(path, e))?;
    let mut buf = Vec::new();
    file.take(max_bytes as u64)
        .read_to_end(&mut buf)
        .map_err(|e| FilesError::io(path, e))?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn ws_in(dir: &tempfile::TempDir) -> Workspace {
        Workspace::new(dir.path()).unwrap()
    }

    #[test]
    fn create_file_and_dir_inside_workspace() {
        let dir = tempdir().unwrap();
        let ws = ws_in(&dir);
        let ops = FileOps::new(&ws);

        ops.execute(
            &Op::Create {
                path: "a/b".into(),
                kind: EntryKind::Dir,
            },
            false,
        )
        .unwrap();
        ops.execute(
            &Op::Create {
                path: "a/b/note.txt".into(),
                kind: EntryKind::File,
            },
            false,
        )
        .unwrap();

        assert!(dir.path().join("a/b").is_dir());
        assert!(dir.path().join("a/b/note.txt").is_file());
    }

    #[test]
    fn delete_requires_confirmation() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("doomed.txt"), b"x").unwrap();
        let ws = ws_in(&dir);
        let ops = FileOps::new(&ws);
        let op = Op::Delete {
            path: "doomed.txt".into(),
            recursive: false,
        };

        // Without confirmation: refused, file still there.
        let err = ops.execute(&op, false).unwrap_err();
        assert!(matches!(err, FilesError::NeedsConfirmation(_)));
        assert!(dir.path().join("doomed.txt").exists());

        // With confirmation: gone.
        ops.execute(&op, true).unwrap();
        assert!(!dir.path().join("doomed.txt").exists());
    }

    #[test]
    fn overwriting_rename_is_destructive() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("src.txt"), b"new").unwrap();
        fs::write(dir.path().join("dst.txt"), b"old").unwrap();
        let ws = ws_in(&dir);
        let ops = FileOps::new(&ws);
        let op = Op::Rename {
            from: "src.txt".into(),
            to: "dst.txt".into(),
        };

        assert!(ops.preview(&op).unwrap().overwrites);
        assert!(matches!(
            ops.execute(&op, false).unwrap_err(),
            FilesError::NeedsConfirmation(_)
        ));
        ops.execute(&op, true).unwrap();
        assert_eq!(fs::read(dir.path().join("dst.txt")).unwrap(), b"new");
    }

    #[test]
    fn rename_cannot_move_a_file_out_of_the_workspace() {
        let outside = tempdir().unwrap();
        let inside = tempdir().unwrap();
        fs::write(inside.path().join("keep.txt"), b"secret").unwrap();
        let ws = ws_in(&inside);
        let ops = FileOps::new(&ws);
        let op = Op::Rename {
            from: "keep.txt".into(),
            to: outside.path().join("stolen.txt"),
        };
        let err = ops.execute(&op, true).unwrap_err();
        assert!(matches!(err, FilesError::OutsideWorkspace(_)));
        assert!(inside.path().join("keep.txt").exists());
    }

    #[test]
    fn preview_text_flags_truncation_and_confines_path() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("big.txt"), "abcdefghij".repeat(10)).unwrap();
        let ws = ws_in(&dir);
        let prev = preview_text(&ws, "big.txt", 20).unwrap();
        assert_eq!(prev.text.len(), 20);
        assert!(prev.truncated);
        assert!(!prev.binary);

        assert!(matches!(
            preview_text(&ws, "../escape.txt", 20).unwrap_err(),
            FilesError::OutsideWorkspace(_)
        ));
    }
}
