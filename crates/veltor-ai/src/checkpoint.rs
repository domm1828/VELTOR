//! Checkpoints, reversion and the workspace write boundary (plan §4.8, §9).
//!
//! Before an agent changes files, VELTOR takes a restore point so the whole
//! change can be undone in one action: a tagged stash (or an auxiliary-branch
//! commit) in a Git repo, or a copy of the affected files outside Git. This
//! module is the pure model — which strategy to use, what the checkpoint and
//! its one-step revert are, and whether a write stays inside the workspace. The
//! actual stash/commit/copy is performed by the composition root, which may use
//! `veltor-git`; this crate must not (ADR 0004).

use std::path::{Component, Path, PathBuf};

use crate::error::{AgentError, AgentResult};

/// How a checkpoint is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckpointKind {
    /// A tagged `git stash` entry (default inside a Git repo).
    GitStash,
    /// A commit on an auxiliary branch.
    GitBranchCommit,
    /// A copy of the affected files outside Git (non-repo workspaces).
    FileCopy,
}

/// Choose the checkpoint strategy for a workspace: a tagged stash inside a Git
/// repo, a file copy otherwise.
pub fn choose_checkpoint(in_git_repo: bool) -> CheckpointKind {
    if in_git_repo {
        CheckpointKind::GitStash
    } else {
        CheckpointKind::FileCopy
    }
}

/// A restore point taken before an agent change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    pub kind: CheckpointKind,
    /// A stable label, e.g. the stash message or the copy directory name.
    pub label: String,
    /// The files the change is expected to touch (for a file-copy checkpoint,
    /// exactly what is copied).
    pub affected: Vec<PathBuf>,
}

impl Checkpoint {
    /// A checkpoint labelled for an agent action, e.g.
    /// `veltor/checkpoint/<id>`.
    pub fn for_change(kind: CheckpointKind, id: &str, affected: Vec<PathBuf>) -> Checkpoint {
        Checkpoint {
            kind,
            label: format!("veltor/checkpoint/{id}"),
            affected,
        }
    }

    /// The single-action revert for this checkpoint: what the composition root
    /// must do to undo the whole change.
    pub fn revert_plan(&self) -> RevertPlan {
        match self.kind {
            CheckpointKind::GitStash => RevertPlan::GitStashApply {
                label: self.label.clone(),
            },
            CheckpointKind::GitBranchCommit => RevertPlan::GitReset {
                label: self.label.clone(),
            },
            CheckpointKind::FileCopy => RevertPlan::RestoreCopies {
                files: self.affected.clone(),
            },
        }
    }
}

/// The one-step action that undoes a checkpointed change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RevertPlan {
    /// Re-apply the tagged stash to restore the pre-change tree.
    GitStashApply { label: String },
    /// Reset the working tree back to the checkpoint commit.
    GitReset { label: String },
    /// Restore the copied files over the changed ones.
    RestoreCopies { files: Vec<PathBuf> },
}

/// Whether `candidate`, resolved lexically against `root`, stays inside `root`.
/// This is a path-containment check (no `..` escape), used as the agent write
/// boundary; it does not follow symlinks (the file engine's guard does that for
/// reads).
pub fn is_within_workspace(root: &Path, candidate: &Path) -> bool {
    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        root.join(candidate)
    };
    let normalized = lexical_normalize(&joined);
    let root_norm = lexical_normalize(root);
    normalized.starts_with(&root_norm)
}

/// Lexically normalise a path: resolve `.` and `..` without touching the
/// filesystem. A leading `..` that escapes the start is kept, so the result of
/// an escaping path will not start with `root`.
fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Guard an agent write: ok if `candidate` stays within `workspace_root`,
/// otherwise a [`AgentError::Config`] explaining the refusal. The agent may not
/// write outside the workspace without explicit permission.
pub fn guard_write(workspace_root: &Path, candidate: &Path) -> AgentResult<()> {
    if is_within_workspace(workspace_root, candidate) {
        Ok(())
    } else {
        Err(AgentError::Config(format!(
            "agent write outside the workspace is refused: {}",
            candidate.display()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_repo_uses_stash_else_file_copy() {
        assert_eq!(choose_checkpoint(true), CheckpointKind::GitStash);
        assert_eq!(choose_checkpoint(false), CheckpointKind::FileCopy);
    }

    #[test]
    fn checkpoint_revert_is_one_action_per_kind() {
        let cp = Checkpoint::for_change(CheckpointKind::GitStash, "abc", vec![]);
        assert_eq!(cp.label, "veltor/checkpoint/abc");
        assert!(matches!(cp.revert_plan(), RevertPlan::GitStashApply { .. }));

        let cp = Checkpoint::for_change(
            CheckpointKind::FileCopy,
            "xyz",
            vec![PathBuf::from("src/a.rs")],
        );
        match cp.revert_plan() {
            RevertPlan::RestoreCopies { files } => {
                assert_eq!(files, vec![PathBuf::from("src/a.rs")])
            }
            other => panic!("expected RestoreCopies, got {other:?}"),
        }
    }

    #[test]
    fn writes_inside_workspace_are_allowed() {
        let root = Path::new("/home/u/project");
        assert!(is_within_workspace(root, Path::new("src/main.rs")));
        assert!(is_within_workspace(root, Path::new("./a/b/c.txt")));
        assert!(is_within_workspace(root, Path::new("/home/u/project/x")));
        assert!(guard_write(root, Path::new("src/x.rs")).is_ok());
    }

    #[test]
    fn writes_outside_workspace_are_refused() {
        let root = Path::new("/home/u/project");
        assert!(!is_within_workspace(root, Path::new("../other/secret")));
        assert!(!is_within_workspace(root, Path::new("/etc/passwd")));
        assert!(!is_within_workspace(root, Path::new("src/../../escape")));
        let err = guard_write(root, Path::new("../../etc/passwd")).unwrap_err();
        assert!(matches!(err, AgentError::Config(_)));
    }
}
