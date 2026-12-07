//! Gatherers that turn project state into [`ContextItem`]s (plan §4.9).
//!
//! These read real files and query the repository, so they touch the
//! filesystem and Git. File reads go through the workspace path guard
//! (`veltor-files`) so a selection can never escape the open root; Git status
//! and diffs come from `veltor-git`. The pure engine in [`crate::context`]
//! validates whatever these produce.

use std::io;
use std::path::Path;

use veltor_files::Workspace;
use veltor_git::{GitError, Repo};

use crate::context::{ContextItem, ContextSource};

/// Read a selected file within `ws` as a context item. The path is resolved
/// through the workspace guard, so an escape (`..`, or a symlink out of the
/// root) is refused before anything is read.
pub fn gather_file(ws: &Workspace, rel: impl AsRef<Path>) -> io::Result<ContextItem> {
    let rel = rel.as_ref();
    let resolved = ws
        .resolve(rel)
        .map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, e.to_string()))?;
    let content = std::fs::read_to_string(&resolved)?;
    Ok(ContextItem::new(
        ContextSource::File(rel.to_path_buf()),
        content,
    ))
}

/// Gather the repository's working-tree status as a context item.
pub fn gather_git_status(repo_path: &Path) -> Result<ContextItem, GitError> {
    let repo = Repo::open(repo_path)?;
    let status = repo.status()?;
    let mut text = String::new();
    text.push_str(&format!(
        "branch: {}\n",
        status.branch.as_deref().unwrap_or("(detached)")
    ));
    let section = |name: &str, items: &[String]| -> String {
        if items.is_empty() {
            String::new()
        } else {
            format!("{name}: {}\n", items.join(", "))
        }
    };
    text.push_str(&section("staged", &status.staged));
    text.push_str(&section("modified", &status.modified));
    text.push_str(&section("untracked", &status.untracked));
    Ok(ContextItem::new(ContextSource::GitStatus, text))
}

/// Gather a file's unified diff as a context item.
pub fn gather_git_diff(
    repo_path: &Path,
    rel: impl AsRef<Path>,
    staged: bool,
) -> Result<ContextItem, GitError> {
    let rel = rel.as_ref();
    let repo = Repo::open(repo_path)?;
    let diff = repo.diff_file(rel, staged)?;
    Ok(ContextItem::new(
        ContextSource::GitDiff(rel.to_path_buf()),
        diff.patch,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gather_file_reads_within_workspace() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("hello.txt"), "hola mundo").unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let item = gather_file(&ws, "hello.txt").unwrap();
        assert_eq!(item.content, "hola mundo");
        assert_eq!(item.source, ContextSource::File("hello.txt".into()));
    }

    #[test]
    fn gather_file_refuses_escape() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let err = gather_file(&ws, "../outside.txt").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    }
}
