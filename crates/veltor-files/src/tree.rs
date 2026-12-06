//! Incremental directory tree that honors `.gitignore` and default excludes
//! (plan §4.4).
//!
//! The tree is read **one level at a time** ([`list_dir`]): a UI expands a node
//! and only then is that directory listed, so opening a huge repository never
//! walks the whole thing up front. Listing goes through the `ignore` crate, so
//! `.gitignore` (and global/`.git/info/exclude`) rules are applied exactly as
//! Git would apply them, and heavy build/vendor directories are skipped by
//! default.

use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
use serde::{Deserialize, Serialize};

use crate::safety::Workspace;
use crate::FilesError;

/// Directories excluded by default regardless of `.gitignore` — the usual heavy
/// build/vendor/VCS directories that should never clutter the tree.
pub const DEFAULT_EXCLUDES: &[&str] = &["node_modules", "target", ".git", "dist"];

/// How the tree is filtered. Serializable so it can be persisted per workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TreeConfig {
    /// Show dotfiles and dot-directories.
    pub show_hidden: bool,
    /// Apply `.gitignore`, `.git/info/exclude` and the global gitignore.
    pub respect_gitignore: bool,
    /// Extra directory/file names to always skip, on top of [`DEFAULT_EXCLUDES`].
    pub extra_excludes: Vec<String>,
}

impl Default for TreeConfig {
    fn default() -> Self {
        TreeConfig {
            show_hidden: false,
            respect_gitignore: true,
            extra_excludes: Vec::new(),
        }
    }
}

impl TreeConfig {
    /// Whether a file/directory name is skipped: a default exclude or an extra.
    pub(crate) fn is_excluded_name(&self, name: &str) -> bool {
        DEFAULT_EXCLUDES.contains(&name) || self.extra_excludes.iter().any(|e| e == name)
    }
}

/// One entry in a directory listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Absolute path, resolved and confined to the workspace.
    pub path: PathBuf,
    /// The file name (last component).
    pub name: String,
    /// Whether the entry is a directory.
    pub is_dir: bool,
    /// Whether the entry is a symbolic link (not followed by the tree).
    pub is_symlink: bool,
}

/// List the immediate children of `dir` (one level), applying the ignore rules
/// in `cfg`. `dir` is resolved and confined to the workspace first.
///
/// Entries are sorted directories-first, then case-insensitively by name.
pub fn list_dir(
    ws: &Workspace,
    dir: impl AsRef<Path>,
    cfg: &TreeConfig,
) -> Result<Vec<Entry>, FilesError> {
    let base = ws.resolve(dir)?;

    let excludes = cfg.clone();
    let mut builder = WalkBuilder::new(&base);
    builder
        .max_depth(Some(1))
        .hidden(!cfg.show_hidden)
        .git_ignore(cfg.respect_gitignore)
        .git_global(cfg.respect_gitignore)
        .git_exclude(cfg.respect_gitignore)
        .parents(cfg.respect_gitignore)
        .require_git(false)
        .follow_links(false)
        .filter_entry(move |e| {
            // Keep the root of the walk; filter its children by name.
            e.depth() == 0 || !excludes.is_excluded_name(&e.file_name().to_string_lossy())
        });

    let mut entries = Vec::new();
    for result in builder.build() {
        let dent = result?;
        if dent.depth() == 0 {
            continue; // the directory itself
        }
        let path = dent.path().to_path_buf();
        let name = dent.file_name().to_string_lossy().into_owned();
        let file_type = dent.file_type();
        let is_symlink = path
            .symlink_metadata()
            .map(|m| m.is_symlink())
            .unwrap_or(false);
        let is_dir = file_type.map(|t| t.is_dir()).unwrap_or(false);
        entries.push(Entry {
            path,
            name,
            is_dir,
            is_symlink,
        });
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn touch(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, b"").unwrap();
    }

    #[test]
    fn default_excludes_heavy_dirs_and_respects_gitignore() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        touch(&root.join("src/main.rs"));
        touch(&root.join("README.md"));
        touch(&root.join("secret.log"));
        fs::create_dir_all(root.join("node_modules/left-pad")).unwrap();
        fs::create_dir_all(root.join("target/debug")).unwrap();
        fs::write(root.join(".gitignore"), b"*.log\n").unwrap();

        let ws = Workspace::new(root).unwrap();
        let names: Vec<_> = list_dir(&ws, ".", &TreeConfig::default())
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();

        assert!(names.contains(&"src".to_string()));
        assert!(names.contains(&"README.md".to_string()));
        // Heavy build/vendor dirs excluded by default.
        assert!(!names.contains(&"node_modules".to_string()));
        assert!(!names.contains(&"target".to_string()));
        // .gitignore respected.
        assert!(!names.contains(&"secret.log".to_string()));
        // Dotfiles hidden by default.
        assert!(!names.contains(&".gitignore".to_string()));
    }

    #[test]
    fn directories_sort_before_files() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        touch(&root.join("aaa.txt"));
        fs::create_dir(root.join("zzz_dir")).unwrap();

        let ws = Workspace::new(root).unwrap();
        let entries = list_dir(&ws, ".", &TreeConfig::default()).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries[0].is_dir);
        assert_eq!(entries[0].name, "zzz_dir");
        assert_eq!(entries[1].name, "aaa.txt");
    }

    #[test]
    fn show_hidden_reveals_dotfiles_but_not_git_dir() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        touch(&root.join(".env"));
        fs::create_dir_all(root.join(".git/objects")).unwrap();

        let ws = Workspace::new(root).unwrap();
        let cfg = TreeConfig {
            show_hidden: true,
            ..Default::default()
        };
        let names: Vec<_> = list_dir(&ws, ".", &cfg)
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert!(names.contains(&".env".to_string()));
        // .git stays excluded even with hidden files shown.
        assert!(!names.contains(&".git".to_string()));
    }

    #[test]
    fn listing_outside_the_workspace_is_rejected() {
        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let err = list_dir(&ws, "../..", &TreeConfig::default()).unwrap_err();
        assert!(matches!(err, FilesError::OutsideWorkspace(_)));
    }
}
