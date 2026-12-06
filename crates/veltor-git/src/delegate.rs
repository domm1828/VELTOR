//! Delegate advanced Git operations to a mature external tool (plan §4.6, §13).
//!
//! Merge, rebase, cherry-pick, conflict resolution and the advanced graph are
//! out of scope for VELTOR's native layer in the MVP; instead VELTOR opens a
//! TUI such as `lazygit` or `gitui` on the active repository (the
//! interoperability principle). This module only *finds* the tool and builds
//! the command to run it — actually launching it (suspending and restoring the
//! host terminal) is the composition root's job, so this crate stays free of
//! any terminal/UI concerns.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The external Git tools VELTOR looks for, in order, when none is configured.
pub const DEFAULT_GIT_TOOLS: &[&str] = &["lazygit", "gitui"];

/// A resolved external Git tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitTool {
    /// The name (or configured spec) the tool was found under.
    pub name: String,
    /// The resolved program path to execute.
    pub program: PathBuf,
}

impl GitTool {
    /// Build the command to launch the tool on `repo_root`. The tool inherits
    /// the terminal; `lazygit`/`gitui` detect the repository from the working
    /// directory.
    pub fn command(&self, repo_root: &Path) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.current_dir(repo_root);
        cmd
    }
}

/// The outcome of looking for an external Git tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolSearch {
    /// A tool was found and can be launched.
    Found(GitTool),
    /// No tool was found. `tried` lists the names/specs that were checked, so
    /// the caller can report them without crashing.
    NotFound { tried: Vec<String> },
}

/// Find an external Git tool. When `preferred` is set and non-empty, only that
/// one is tried (it may be a bare name on `PATH` or an explicit path);
/// otherwise the [`DEFAULT_GIT_TOOLS`] are tried in order.
pub fn find_git_tool(preferred: Option<&str>) -> ToolSearch {
    let candidates: Vec<String> = match preferred {
        Some(p) if !p.trim().is_empty() => vec![p.trim().to_owned()],
        _ => DEFAULT_GIT_TOOLS.iter().map(|s| (*s).to_owned()).collect(),
    };

    for name in &candidates {
        if let Some(program) = resolve_in_path(name) {
            return ToolSearch::Found(GitTool {
                name: name.clone(),
                program,
            });
        }
    }
    ToolSearch::NotFound { tried: candidates }
}

/// Resolve `name` to an executable path: an explicit path is checked directly,
/// otherwise each directory on `PATH` is searched (honoring `PATHEXT` on
/// Windows). Returns `None` when nothing is found.
pub fn resolve_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let pathext = std::env::var_os("PATHEXT").unwrap_or_default();
    resolve_with(name, &path, &pathext)
}

fn resolve_with(name: &str, path: &OsStr, pathext: &OsStr) -> Option<PathBuf> {
    let candidate = Path::new(name);
    if candidate.is_absolute() || name.contains('/') || name.contains('\\') {
        return first_existing(candidate, pathext);
    }
    for dir in std::env::split_paths(path) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        if let Some(found) = first_existing(&dir.join(name), pathext) {
            return Some(found);
        }
    }
    None
}

/// The base path if it is a file, or (on Windows) the base plus a `PATHEXT`
/// extension if one of those exists.
fn first_existing(base: &Path, pathext: &OsStr) -> Option<PathBuf> {
    if base.is_file() {
        return Some(base.to_path_buf());
    }
    if cfg!(windows) {
        let exts = pathext.to_string_lossy();
        for ext in exts.split(';').filter(|e| !e.is_empty()) {
            let mut raw = base.as_os_str().to_owned();
            raw.push(ext); // PATHEXT entries include the leading dot
            let candidate = PathBuf::from(raw);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn an_explicit_existing_path_resolves() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("mytool");
        std::fs::write(&file, b"#!/bin/sh\n").unwrap();

        let resolved = resolve_with(&file.to_string_lossy(), OsStr::new(""), OsStr::new(""));
        assert_eq!(resolved.as_deref(), Some(file.as_path()));
    }

    #[test]
    fn a_missing_name_in_empty_path_is_none() {
        assert!(resolve_with("definitely-not-here", OsStr::new(""), OsStr::new("")).is_none());
    }

    #[test]
    fn find_reports_what_it_tried_when_absent() {
        let search = find_git_tool(Some("totally-bogus-git-tool-xyz"));
        match search {
            ToolSearch::NotFound { tried } => assert_eq!(tried, vec!["totally-bogus-git-tool-xyz"]),
            ToolSearch::Found(_) => panic!("should not have found a bogus tool"),
        }
    }

    #[test]
    fn find_uses_defaults_when_no_preference() {
        // With no preference, the candidate list is the built-in defaults.
        match find_git_tool(None) {
            ToolSearch::NotFound { tried } => assert_eq!(tried, DEFAULT_GIT_TOOLS),
            // If the machine happens to have lazygit/gitui installed, that is
            // also a valid outcome.
            ToolSearch::Found(tool) => {
                assert!(DEFAULT_GIT_TOOLS.contains(&tool.name.as_str()));
            }
        }
    }

    #[test]
    fn an_explicit_preferred_path_is_found_and_builds_a_command() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("faketool");
        std::fs::write(&file, b"").unwrap();

        match find_git_tool(Some(&file.to_string_lossy())) {
            ToolSearch::Found(tool) => {
                let cmd = tool.command(dir.path());
                assert_eq!(cmd.get_program(), file.as_os_str());
                assert_eq!(cmd.get_current_dir(), Some(dir.path()));
            }
            ToolSearch::NotFound { .. } => panic!("explicit path should be found"),
        }
    }

    #[test]
    fn pathext_resolution_is_constructed_correctly() {
        // Not asserting a real lookup (no exe to create portably); just that an
        // OsString with a PATHEXT list does not panic and yields None for an
        // absent base.
        let pathext = OsString::from(".COM;.EXE;.BAT;.CMD");
        assert!(first_existing(Path::new("nope-nope"), &pathext).is_none());
    }
}
