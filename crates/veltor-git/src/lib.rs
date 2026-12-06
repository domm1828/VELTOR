//! Git status, diff, staging, history and external-tool delegation.
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! Phase 0 spike (issue #3): read working-tree status and stage files with
//! `git2` (vendored libgit2, no external `git` binary required).

use std::path::Path;

use git2::{Repository, Status, StatusOptions};

/// Crate name, exposed for diagnostics and smoke tests.
pub const CRATE_NAME: &str = "veltor-git";

/// A summary of a repository's working-tree status.
#[derive(Debug, Default, Clone)]
pub struct RepoStatus {
    /// The short name of the current branch, if any (`None` on an unborn HEAD).
    pub branch: Option<String>,
    /// Paths with staged changes (present in the index).
    pub staged: Vec<String>,
    /// Paths modified in the working tree but not staged.
    pub modified: Vec<String>,
    /// Untracked paths.
    pub untracked: Vec<String>,
}

/// Compute the working-tree status of the repository containing `path`.
pub fn status(path: &Path) -> Result<RepoStatus, git2::Error> {
    let repo = Repository::discover(path)?;

    let branch = repo
        .head()
        .ok()
        .and_then(|head| head.shorthand().map(str::to_owned).ok());

    let mut opts = StatusOptions::new();
    opts.include_untracked(true).include_ignored(false);
    let statuses = repo.statuses(Some(&mut opts))?;

    let mut result = RepoStatus {
        branch,
        ..RepoStatus::default()
    };

    const STAGED: Status = Status::INDEX_NEW
        .union(Status::INDEX_MODIFIED)
        .union(Status::INDEX_DELETED)
        .union(Status::INDEX_RENAMED)
        .union(Status::INDEX_TYPECHANGE);
    const DIRTY: Status = Status::WT_MODIFIED
        .union(Status::WT_DELETED)
        .union(Status::WT_TYPECHANGE)
        .union(Status::WT_RENAMED);

    for entry in statuses.iter() {
        let st = entry.status();
        let path = entry.path().unwrap_or_default().to_owned();
        if st.intersects(STAGED) {
            result.staged.push(path.clone());
        }
        if st.intersects(DIRTY) {
            result.modified.push(path.clone());
        }
        if st.contains(Status::WT_NEW) {
            result.untracked.push(path);
        }
    }

    Ok(result)
}

/// Stage `relative_path` (relative to the repository root) into the index.
pub fn stage_path(repo_root: &Path, relative_path: &Path) -> Result<(), git2::Error> {
    let repo = Repository::discover(repo_root)?;
    let mut index = repo.index()?;
    index.add_path(relative_path)?;
    index.write()?;
    Ok(())
}

/// The vendored libgit2 version (e.g. `1.9.7`), for `veltor doctor`.
pub fn libgit2_version() -> String {
    let (major, minor, patch) = git2::Version::get().libgit2_version();
    format!("{major}.{minor}.{patch}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_a_libgit2_version() {
        let v = libgit2_version();
        assert!(v.split('.').count() == 3, "unexpected version: {v}");
    }

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "veltor-git");
    }

    #[test]
    fn status_and_stage_roundtrip() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        let repo = Repository::init(root).expect("init repo");

        std::fs::write(root.join("a.txt"), "hello\n").expect("write file");

        // New file shows up as untracked.
        let st = status(root).expect("status 1");
        assert!(st.untracked.iter().any(|p| p == "a.txt"));
        assert!(st.staged.is_empty());

        // Staging moves it to the index.
        stage_path(root, Path::new("a.txt")).expect("stage");
        let st = status(root).expect("status 2");
        assert!(st.staged.iter().any(|p| p == "a.txt"));

        // Commit with an explicit signature (no git config needed in CI).
        let sig = git2::Signature::now("VELTOR Test", "test@veltor.dev").expect("sig");
        let mut index = repo.index().expect("index");
        let tree_id = index.write_tree().expect("write tree");
        let tree = repo.find_tree(tree_id).expect("find tree");
        repo.commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
            .expect("commit");

        // Working tree is clean afterwards.
        let st = status(root).expect("status 3");
        assert!(st.staged.is_empty(), "staged: {:?}", st.staged);
        assert!(st.untracked.is_empty(), "untracked: {:?}", st.untracked);
    }
}
