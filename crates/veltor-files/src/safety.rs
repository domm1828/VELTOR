//! Keep every file operation inside the workspace (plan §4.4, §9).
//!
//! A path that comes from the user, from a search result or from a `.gitignore`
//! entry must never be allowed to reach *outside* the open workspace. Two
//! classic escapes have to be closed:
//!
//! - **`..` traversal** — e.g. `src/../../etc/passwd`. Handled by normalizing
//!   the path lexically (resolving `.` and `..` without touching the disk, so
//!   it also works for paths that do not exist yet, such as a file about to be
//!   created) and then checking the result is still under the root.
//! - **symlink traversal** — a link *inside* the workspace that points out of
//!   it, e.g. `ws/link -> /etc` then `link/passwd`. Handled by canonicalizing
//!   the deepest part of the path that actually exists (which resolves any
//!   symlinks in it) before the prefix check.
//!
//! [`Workspace::resolve`] is the single choke point: every other module turns a
//! caller-supplied path into an absolute one through it, and a path that would
//! land outside the root is rejected with [`FilesError::OutsideWorkspace`].

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use crate::FilesError;

/// A confined root directory. Paths are only ever resolved relative to, and
/// validated against, this root. The root is canonicalized on construction, so
/// later symlink checks compare canonical paths against a canonical root.
#[derive(Debug, Clone)]
pub struct Workspace {
    root: PathBuf,
}

impl Workspace {
    /// Open `root` as a workspace. The directory must exist; it is canonicalized
    /// so that symlinks in the root itself do not later look like escapes.
    pub fn new(root: impl AsRef<Path>) -> Result<Self, FilesError> {
        let root = root.as_ref();
        let canonical = root.canonicalize().map_err(|e| FilesError::io(root, e))?;
        if !canonical.is_dir() {
            return Err(FilesError::NotADirectory(canonical));
        }
        Ok(Workspace { root: canonical })
    }

    /// The canonical root of the workspace.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Turn a caller-supplied path (absolute, or relative to the root) into an
    /// absolute path proven to be inside the workspace, or reject it.
    ///
    /// The returned path is normalized and has its existing, symlinked prefix
    /// canonicalized; a component that does not exist yet is preserved verbatim
    /// so the result can be used as the target of a create/rename.
    pub fn resolve(&self, candidate: impl AsRef<Path>) -> Result<PathBuf, FilesError> {
        let candidate = candidate.as_ref();
        let joined = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            self.root.join(candidate)
        };

        let normalized = lexical_normalize(&joined);
        let resolved = canonicalize_existing_prefix(&normalized);

        if resolved == self.root || resolved.starts_with(&self.root) {
            Ok(resolved)
        } else {
            Err(FilesError::OutsideWorkspace(candidate.to_path_buf()))
        }
    }

    /// Whether `candidate` resolves to a path inside the workspace.
    pub fn contains(&self, candidate: impl AsRef<Path>) -> bool {
        self.resolve(candidate).is_ok()
    }
}

/// Resolve `.` and `..` purely lexically, without consulting the filesystem.
///
/// `..` pops the previous component; popping past the root simply yields a path
/// outside it, which the caller's prefix check then rejects. Keeping this off
/// the disk means a path to a not-yet-created file is normalized correctly too.
fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                // Do not pop the prefix/root; only pop normal components.
                if out
                    .components()
                    .next_back()
                    .is_some_and(|c| matches!(c, Component::Normal(_)))
                {
                    out.pop();
                } else {
                    out.push(Component::ParentDir.as_os_str());
                }
            }
            Component::Normal(c) => out.push(c),
        }
    }
    out
}

/// Canonicalize the deepest ancestor of `normalized` that exists (resolving any
/// symlinks in it), then re-append the components that do not exist yet. A
/// component that does not exist cannot be a symlink, so nothing is missed.
fn canonicalize_existing_prefix(normalized: &Path) -> PathBuf {
    let mut tail: Vec<OsString> = Vec::new();
    let mut cur: PathBuf = normalized.to_path_buf();

    loop {
        if let Ok(canonical) = cur.canonicalize() {
            let mut result = canonical;
            while let Some(part) = tail.pop() {
                result.push(part);
            }
            return result;
        }
        match (cur.file_name(), cur.parent()) {
            (Some(name), Some(parent)) => {
                tail.push(name.to_os_string());
                cur = parent.to_path_buf();
            }
            // Reached a root/prefix that will not canonicalize: give up and use
            // the lexically normalized path as-is (still subject to the caller's
            // prefix check).
            _ => return normalized.to_path_buf(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn plain_relative_path_resolves_inside() {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let p = ws.resolve("src").unwrap();
        assert!(p.starts_with(ws.root()));
        assert!(p.ends_with("src"));
    }

    #[test]
    fn dotdot_cannot_escape_the_workspace() {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        let ws = Workspace::new(dir.path()).unwrap();

        // A traversal that climbs above the root is rejected...
        let err = ws.resolve("src/../../etc/passwd").unwrap_err();
        assert!(matches!(err, FilesError::OutsideWorkspace(_)));

        // ...but a traversal that stays inside is fine.
        let ok = ws.resolve("src/../src").unwrap();
        assert!(ok.starts_with(ws.root()));
    }

    #[test]
    fn absolute_path_outside_is_rejected() {
        let outside = tempdir().unwrap();
        let inside = tempdir().unwrap();
        let ws = Workspace::new(inside.path()).unwrap();
        let target = outside.path().join("secret.txt");
        let err = ws.resolve(&target).unwrap_err();
        assert!(matches!(err, FilesError::OutsideWorkspace(_)));
    }

    #[test]
    fn target_that_does_not_exist_yet_is_allowed_inside() {
        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        // A file we are about to create: resolves even though it is absent.
        let p = ws.resolve("new/nested/file.txt").unwrap();
        assert!(p.starts_with(ws.root()));
    }

    #[cfg(unix)]
    #[test]
    fn symlink_pointing_out_of_the_workspace_is_blocked() {
        use std::os::unix::fs::symlink;
        let outside = tempdir().unwrap();
        fs::write(outside.path().join("passwd"), b"secret").unwrap();

        let inside = tempdir().unwrap();
        let ws = Workspace::new(inside.path()).unwrap();
        // A symlink inside the workspace that points at the outside directory.
        symlink(outside.path(), inside.path().join("link")).unwrap();

        // Following the link to reach a file outside must be rejected, even
        // though lexically "link/passwd" looks like it is under the root.
        let err = ws.resolve("link/passwd").unwrap_err();
        assert!(matches!(err, FilesError::OutsideWorkspace(_)));
    }
}
