//! Git status, diff, staging, history and external-tool delegation.
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! Phase 0 spike (issue #3): read working-tree status and stage files with
//! `git2` (vendored libgit2, no external `git` binary required).
//!
//! Phase 2 (issue #9): the everyday Git flow, native via `git2` — repository
//! detection, working-tree status, per-file staging/unstaging and diff, commit
//! history, local branches and checkout, and a basic stash. Every potentially
//! destructive action (checkout, stash pop/drop, branch delete, file discard)
//! is funnelled through a confirmation gate that carries the **exact `git`
//! command** it stands for (see [`GitError::NeedsConfirmation`]), so the UI can
//! print that precise command in its dialog. Advanced operations are delegated
//! to an external tool (issue #10).

pub mod delegate;
mod error;

use std::path::Path;

use git2::{
    build::CheckoutBuilder, BranchType, Diff, DiffFormat, DiffOptions, ErrorCode, ObjectType,
    Repository, Signature, Sort, StashFlags, Status, StatusOptions,
};

pub use delegate::{find_git_tool, GitTool, ToolSearch, DEFAULT_GIT_TOOLS};
pub use error::GitError;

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

/// A unified diff for a single file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    /// The path the diff is for (repository-relative).
    pub path: String,
    /// Whether this is the staged (index-vs-HEAD) or unstaged (workdir-vs-index) diff.
    pub staged: bool,
    /// The patch text in unified-diff format (may be empty if there is no change).
    pub patch: String,
}

/// One commit in the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitInfo {
    /// Full 40-character object id.
    pub id: String,
    /// Abbreviated id (first 7 characters).
    pub short_id: String,
    /// First line of the commit message.
    pub summary: String,
    /// Author name.
    pub author: String,
    /// Commit time, Unix epoch seconds.
    pub time: i64,
}

/// A local branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchInfo {
    pub name: String,
    /// Whether this branch is the current `HEAD`.
    pub is_head: bool,
}

/// One stash entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StashInfo {
    /// Index into the stash stack (`stash@{index}`).
    pub index: usize,
    pub message: String,
    pub id: String,
}

/// An open Git repository: the entry point for all operations.
pub struct Repo {
    inner: Repository,
}

impl Repo {
    /// Open the repository that contains `path` (searching parent directories).
    pub fn discover(path: &Path) -> Result<Repo, GitError> {
        Ok(Repo {
            inner: Repository::discover(path)?,
        })
    }

    /// Open the repository rooted exactly at `path`.
    pub fn open(path: &Path) -> Result<Repo, GitError> {
        Ok(Repo {
            inner: Repository::open(path)?,
        })
    }

    /// The working directory of the repository, if it is not bare.
    pub fn workdir(&self) -> Option<&Path> {
        self.inner.workdir()
    }

    /// Working-tree status: current branch and staged/modified/untracked paths.
    pub fn status(&self) -> Result<RepoStatus, GitError> {
        let branch = self
            .inner
            .head()
            .ok()
            .and_then(|head| head.shorthand().map(str::to_owned).ok());

        let mut opts = StatusOptions::new();
        opts.include_untracked(true).include_ignored(false);
        let statuses = self.inner.statuses(Some(&mut opts))?;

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

    /// Stage `rel` (repository-relative) into the index.
    pub fn stage(&self, rel: &Path) -> Result<(), GitError> {
        let mut index = self.inner.index()?;
        index.add_path(rel)?;
        index.write()?;
        Ok(())
    }

    /// Unstage `rel`: reset its index entry to `HEAD` (or remove it from the
    /// index when `HEAD` is unborn). The working-tree copy is left untouched, so
    /// this is not destructive.
    pub fn unstage(&self, rel: &Path) -> Result<(), GitError> {
        match self.inner.head() {
            Ok(head) => {
                let commit = head.peel(ObjectType::Commit)?;
                self.inner.reset_default(Some(&commit), [rel])?;
            }
            Err(_) => {
                let mut index = self.inner.index()?;
                index.remove_path(rel)?;
                index.write()?;
            }
        }
        Ok(())
    }

    /// The unified diff for a single file, either staged (index vs `HEAD`) or
    /// unstaged (working tree vs index).
    pub fn diff_file(&self, rel: &Path, staged: bool) -> Result<FileDiff, GitError> {
        let mut opts = DiffOptions::new();
        opts.pathspec(rel);

        let diff = if staged {
            let head_tree = match self.inner.head() {
                Ok(head) => Some(head.peel_to_tree()?),
                Err(_) => None,
            };
            self.inner
                .diff_tree_to_index(head_tree.as_ref(), None, Some(&mut opts))?
        } else {
            self.inner.diff_index_to_workdir(None, Some(&mut opts))?
        };

        Ok(FileDiff {
            path: rel.to_string_lossy().into_owned(),
            staged,
            patch: patch_text(&diff)?,
        })
    }

    /// Unified diff of the working-tree version of `rel` against its committed
    /// (`HEAD`) version — every uncommitted change, staged or not. This is what
    /// an editor gutter wants: lines that differ from the last commit. Empty
    /// when the file matches `HEAD`; on an unborn `HEAD` every present line
    /// shows as an addition.
    pub fn diff_file_vs_head(&self, rel: &Path) -> Result<FileDiff, GitError> {
        let mut opts = DiffOptions::new();
        opts.pathspec(rel);
        let head_tree = match self.inner.head() {
            Ok(head) => Some(head.peel_to_tree()?),
            Err(_) => None,
        };
        let diff = self
            .inner
            .diff_tree_to_workdir(head_tree.as_ref(), Some(&mut opts))?;
        Ok(FileDiff {
            path: rel.to_string_lossy().into_owned(),
            staged: false,
            patch: patch_text(&diff)?,
        })
    }

    /// The most recent commits reachable from `HEAD`, newest first, up to `max`.
    /// An unborn `HEAD` yields an empty history rather than an error.
    pub fn log(&self, max: usize) -> Result<Vec<CommitInfo>, GitError> {
        let mut walk = self.inner.revwalk()?;
        if walk.push_head().is_err() {
            return Ok(Vec::new());
        }
        walk.set_sorting(Sort::TIME)?;

        let mut out = Vec::new();
        for oid in walk {
            if out.len() >= max {
                break;
            }
            let oid = oid?;
            let commit = self.inner.find_commit(oid)?;
            let id = oid.to_string();
            let short_id = id.chars().take(7).collect();
            let summary = commit.summary().ok().flatten().unwrap_or("").to_owned();
            let author = commit.author().name().unwrap_or("").to_owned();
            let time = commit.time().seconds();
            out.push(CommitInfo {
                id,
                short_id,
                summary,
                author,
                time,
            });
        }
        Ok(out)
    }

    /// The local branches, sorted by name, with the current `HEAD` flagged.
    pub fn local_branches(&self) -> Result<Vec<BranchInfo>, GitError> {
        let mut out = Vec::new();
        for branch in self.inner.branches(Some(BranchType::Local))? {
            let (branch, _) = branch?;
            let is_head = branch.is_head();
            if let Some(name) = branch.name()? {
                out.push(BranchInfo {
                    name: name.to_owned(),
                    is_head,
                });
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    /// Create a new local branch `name` pointing at the current `HEAD`.
    /// Non-destructive (creating a ref never loses data).
    pub fn create_branch(&self, name: &str) -> Result<(), GitError> {
        let head = self
            .inner
            .head()
            .map_err(|_| GitError::UnbornHead)?
            .peel_to_commit()?;
        self.inner.branch(name, &head, false)?;
        Ok(())
    }

    /// Check out the local branch `name`, updating `HEAD` and the working tree.
    ///
    /// Destructive (it rewrites the working tree): refused with
    /// [`GitError::NeedsConfirmation`] carrying `git checkout <name>` unless
    /// `confirmed`. The checkout itself is "safe" — libgit2 refuses it rather
    /// than overwrite conflicting uncommitted changes.
    pub fn checkout_branch(&self, name: &str, confirmed: bool) -> Result<(), GitError> {
        let command = format!("git checkout {name}");
        if !confirmed {
            return Err(GitError::NeedsConfirmation { command });
        }
        let (object, reference) = self.inner.revparse_ext(name)?;
        let mut checkout = CheckoutBuilder::new();
        checkout.safe();
        self.inner.checkout_tree(&object, Some(&mut checkout))?;
        if reference.is_some() {
            // A branch (or other named ref): point HEAD at it.
            self.inner.set_head(&format!("refs/heads/{name}"))?;
        } else {
            // A bare revision: detach HEAD onto the commit.
            self.inner.set_head_detached(object.id())?;
        }
        Ok(())
    }

    /// Delete the local branch `name`.
    ///
    /// Destructive: refused with [`GitError::NeedsConfirmation`] carrying
    /// `git branch -d <name>` (or `-D` when `force`) unless `confirmed`.
    pub fn delete_branch(&self, name: &str, force: bool, confirmed: bool) -> Result<(), GitError> {
        let flag = if force { "-D" } else { "-d" };
        let command = format!("git branch {flag} {name}");
        if !confirmed {
            return Err(GitError::NeedsConfirmation { command });
        }
        let mut branch = self.inner.find_branch(name, BranchType::Local)?;
        branch.delete()?;
        Ok(())
    }

    /// Discard uncommitted changes to `rel` by restoring it from `HEAD`.
    ///
    /// Destructive: refused with [`GitError::NeedsConfirmation`] carrying
    /// `git checkout -- <path>` unless `confirmed`.
    pub fn discard_file(&self, rel: &Path, confirmed: bool) -> Result<(), GitError> {
        let command = format!("git checkout -- {}", rel.to_string_lossy());
        if !confirmed {
            return Err(GitError::NeedsConfirmation { command });
        }
        let mut checkout = CheckoutBuilder::new();
        checkout.force().path(rel);
        self.inner.checkout_head(Some(&mut checkout))?;
        Ok(())
    }

    /// Save the working-tree and index changes to a new stash entry. Returns
    /// `false` when there was nothing to stash. Non-destructive.
    pub fn stash_save(&mut self, message: Option<&str>) -> Result<bool, GitError> {
        let signature = self.signature()?;
        match self.inner.stash_save(
            &signature,
            message.unwrap_or("VELTOR stash"),
            Some(StashFlags::INCLUDE_UNTRACKED),
        ) {
            Ok(_) => Ok(true),
            Err(e) if e.code() == ErrorCode::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// The current stash stack, newest first (`stash@{0}` first).
    pub fn stash_list(&mut self) -> Result<Vec<StashInfo>, GitError> {
        let mut out = Vec::new();
        self.inner.stash_foreach(|index, message, oid| {
            out.push(StashInfo {
                index,
                message: message.to_owned(),
                id: oid.to_string(),
            });
            true
        })?;
        Ok(out)
    }

    /// Apply stash entry `index` and remove it from the stack.
    ///
    /// Destructive (it changes the working tree): refused with
    /// [`GitError::NeedsConfirmation`] carrying `git stash pop stash@{index}`
    /// unless `confirmed`.
    pub fn stash_pop(&mut self, index: usize, confirmed: bool) -> Result<(), GitError> {
        let command = format!("git stash pop stash@{{{index}}}");
        if !confirmed {
            return Err(GitError::NeedsConfirmation { command });
        }
        self.inner.stash_pop(index, None)?;
        Ok(())
    }

    /// Drop stash entry `index` without applying it.
    ///
    /// Destructive: refused with [`GitError::NeedsConfirmation`] carrying
    /// `git stash drop stash@{index}` unless `confirmed`.
    pub fn stash_drop(&mut self, index: usize, confirmed: bool) -> Result<(), GitError> {
        let command = format!("git stash drop stash@{{{index}}}");
        if !confirmed {
            return Err(GitError::NeedsConfirmation { command });
        }
        self.inner.stash_drop(index)?;
        Ok(())
    }

    /// The configured commit signature, falling back to a generic one so stash
    /// and commit work even with no `user.name`/`user.email` configured (CI).
    fn signature(&self) -> Result<Signature<'static>, GitError> {
        match self.inner.signature() {
            Ok(sig) => Ok(sig),
            Err(_) => Ok(Signature::now("VELTOR", "veltor@localhost")?),
        }
    }
}

/// Render a [`Diff`] as unified-diff text, prefixing content lines with their
/// origin (`+`, `-` or space) as `git` does. Shared by the diff helpers.
fn patch_text(diff: &Diff) -> Result<String, GitError> {
    let mut patch = String::new();
    diff.print(DiffFormat::Patch, |_delta, _hunk, line| {
        let origin = line.origin();
        if matches!(origin, '+' | '-' | ' ') {
            patch.push(origin);
        }
        patch.push_str(&String::from_utf8_lossy(line.content()));
        true
    })?;
    Ok(patch)
}

/// Whether `path` is inside a Git repository.
pub fn is_repository(path: &Path) -> bool {
    Repository::discover(path).is_ok()
}

/// Working-tree status of the repository containing `path` (convenience wrapper).
pub fn status(path: &Path) -> Result<RepoStatus, GitError> {
    Repo::discover(path)?.status()
}

/// Stage `relative_path` in the repository at `repo_root` (convenience wrapper).
pub fn stage_path(repo_root: &Path, relative_path: &Path) -> Result<(), GitError> {
    Repo::discover(repo_root)?.stage(relative_path)
}

/// The vendored libgit2 version (e.g. `1.9.7`), for `veltor doctor`.
pub fn libgit2_version() -> String {
    let (major, minor, patch) = git2::Version::get().libgit2_version();
    format!("{major}.{minor}.{patch}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    /// A fixture repository with one commit of `a.txt`.
    struct Fixture {
        _dir: tempfile::TempDir,
        root: PathBuf,
    }

    impl Fixture {
        fn new() -> Fixture {
            let dir = tempfile::tempdir().expect("temp dir");
            let root = dir.path().to_path_buf();
            let repo = Repository::init(&root).expect("init");
            fs::write(root.join("a.txt"), "line one\n").expect("write");

            let sig = Signature::now("VELTOR Test", "test@veltor.dev").expect("sig");
            let mut index = repo.index().expect("index");
            index.add_path(Path::new("a.txt")).expect("add");
            index.write().expect("index write");
            let tree_id = index.write_tree().expect("write tree");
            let tree = repo.find_tree(tree_id).expect("find tree");
            repo.commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
                .expect("commit");

            Fixture { _dir: dir, root }
        }

        fn repo(&self) -> Repo {
            Repo::open(&self.root).expect("open")
        }

        fn write(&self, name: &str, body: &str) {
            fs::write(self.root.join(name), body).expect("write");
        }
    }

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
    fn is_repository_detects_a_repo() {
        let fx = Fixture::new();
        assert!(is_repository(&fx.root));
        let empty = tempfile::tempdir().unwrap();
        assert!(!is_repository(empty.path()));
    }

    #[test]
    fn status_stage_unstage_and_diff_per_file() {
        let fx = Fixture::new();
        let repo = fx.repo();

        // Modify the tracked file.
        fx.write("a.txt", "line one\nline two\n");
        let st = repo.status().unwrap();
        let branch = st.branch.clone().unwrap_or_default();
        assert!(branch == "main" || branch == "master", "branch: {branch}");
        assert!(st.modified.iter().any(|p| p == "a.txt"));
        assert!(st.staged.is_empty());

        // Unstaged diff shows the added line.
        let diff = repo.diff_file(Path::new("a.txt"), false).unwrap();
        assert!(diff.patch.contains("+line two"), "patch:\n{}", diff.patch);

        // Stage it: now it is staged, and the staged diff shows the change.
        repo.stage(Path::new("a.txt")).unwrap();
        let st = repo.status().unwrap();
        assert!(st.staged.iter().any(|p| p == "a.txt"));
        let staged_diff = repo.diff_file(Path::new("a.txt"), true).unwrap();
        assert!(staged_diff.patch.contains("+line two"));

        // Unstage it: back to modified-but-not-staged.
        repo.unstage(Path::new("a.txt")).unwrap();
        let st = repo.status().unwrap();
        assert!(st.staged.is_empty(), "staged: {:?}", st.staged);
        assert!(st.modified.iter().any(|p| p == "a.txt"));
    }

    #[test]
    fn diff_vs_head_covers_staged_and_unstaged_changes() {
        let fx = Fixture::new();
        let repo = fx.repo();

        // No change: the diff against HEAD is empty.
        let clean = repo.diff_file_vs_head(Path::new("a.txt")).unwrap();
        assert!(
            clean.patch.is_empty(),
            "expected empty, got:\n{}",
            clean.patch
        );

        // Modify and stage the file. The unstaged (workdir-vs-index) diff is now
        // empty, but the diff against HEAD must still show the change.
        fx.write("a.txt", "line one\nline two\n");
        repo.stage(Path::new("a.txt")).unwrap();
        let unstaged = repo.diff_file(Path::new("a.txt"), false).unwrap();
        assert!(
            !unstaged.patch.contains("+line two"),
            "staged change should not appear in the unstaged diff:\n{}",
            unstaged.patch
        );
        let vs_head = repo.diff_file_vs_head(Path::new("a.txt")).unwrap();
        assert!(
            vs_head.patch.contains("+line two"),
            "diff vs HEAD should show the staged change:\n{}",
            vs_head.patch
        );
    }

    #[test]
    fn history_lists_commits_and_branches_and_checks_out() {
        let fx = Fixture::new();
        let repo = fx.repo();

        let log = repo.log(10).unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].summary, "init");
        assert_eq!(log[0].short_id.len(), 7);

        // Create and check out a new branch.
        repo.create_branch("feature").unwrap();
        let branches = repo.local_branches().unwrap();
        assert!(branches.iter().any(|b| b.name == "feature"));

        repo.checkout_branch("feature", true).unwrap();
        let branches = repo.local_branches().unwrap();
        let head = branches.iter().find(|b| b.is_head).unwrap();
        assert_eq!(head.name, "feature");
    }

    #[test]
    fn stash_saves_and_restores_changes() {
        let fx = Fixture::new();
        let mut repo = fx.repo();

        fx.write("a.txt", "line one\nstashed change\n");
        assert!(repo.status().unwrap().modified.iter().any(|p| p == "a.txt"));

        // Save: working tree goes clean, one stash entry exists.
        assert!(repo.stash_save(Some("wip")).unwrap());
        assert!(repo.status().unwrap().modified.is_empty());
        let stashes = repo.stash_list().unwrap();
        assert_eq!(stashes.len(), 1);

        // Pop (confirmed): the change comes back.
        repo.stash_pop(0, true).unwrap();
        let body = fs::read_to_string(fx.root.join("a.txt")).unwrap();
        assert!(body.contains("stashed change"));
        assert!(repo.stash_list().unwrap().is_empty());
    }

    #[test]
    fn stash_save_on_a_clean_tree_reports_nothing_to_stash() {
        let fx = Fixture::new();
        let mut repo = fx.repo();
        // The fixture is committed and clean.
        assert!(!repo.stash_save(None).unwrap());
    }

    #[test]
    fn destructive_actions_require_confirmation_with_the_exact_command() {
        let fx = Fixture::new();
        let mut repo = fx.repo();
        repo.create_branch("feature").unwrap();

        // Checkout.
        let err = repo.checkout_branch("feature", false).unwrap_err();
        assert_eq!(err.confirmation_command(), Some("git checkout feature"));

        // Branch delete, both forms.
        let err = repo.delete_branch("feature", false, false).unwrap_err();
        assert_eq!(err.confirmation_command(), Some("git branch -d feature"));
        let err = repo.delete_branch("feature", true, false).unwrap_err();
        assert_eq!(err.confirmation_command(), Some("git branch -D feature"));

        // File discard.
        let err = repo.discard_file(Path::new("a.txt"), false).unwrap_err();
        assert_eq!(err.confirmation_command(), Some("git checkout -- a.txt"));

        // Stash pop / drop carry the stash@{N} spec.
        let err = repo.stash_pop(0, false).unwrap_err();
        assert_eq!(err.confirmation_command(), Some("git stash pop stash@{0}"));
        let err = repo.stash_drop(2, false).unwrap_err();
        assert_eq!(err.confirmation_command(), Some("git stash drop stash@{2}"));
    }
}
