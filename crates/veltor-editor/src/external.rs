//! Open the file in the user's external editor (plan §4.5 — "apertura de
//! `$EDITOR`/editor configurado como opción de primera clase").
//!
//! This module only *resolves* the editor and *builds* the command; launching
//! it (suspending and restoring the TUI) is the composition root's job, so this
//! crate stays free of terminal concerns.

use std::path::Path;
use std::process::Command;

/// Resolve the editor from an explicit `configured` value, else `$VISUAL`, else
/// `$EDITOR`, else a sensible per-platform default.
pub fn resolve_editor(configured: Option<&str>) -> String {
    resolve_editor_from(
        configured,
        std::env::var("VISUAL").ok().as_deref(),
        std::env::var("EDITOR").ok().as_deref(),
    )
}

/// The resolution rule, taking the environment as arguments so it is testable.
pub fn resolve_editor_from(
    configured: Option<&str>,
    visual: Option<&str>,
    editor: Option<&str>,
) -> String {
    for value in [configured, visual, editor].into_iter().flatten() {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    default_editor().to_owned()
}

/// The fallback editor when nothing is configured in the environment.
pub fn default_editor() -> &'static str {
    if cfg!(windows) {
        "notepad"
    } else {
        "vi"
    }
}

/// Build the command to open `file` in `editor`. The editor spec may contain
/// arguments (e.g. `code --wait`); the file is appended as the last argument.
pub fn editor_command(editor: &str, file: &Path) -> Command {
    let mut parts = editor.split_whitespace();
    let program = parts.next().unwrap_or(default_editor());
    let mut cmd = Command::new(program);
    for arg in parts {
        cmd.arg(arg);
    }
    cmd.arg(file);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_configured_then_visual_then_editor() {
        assert_eq!(
            resolve_editor_from(Some("nvim"), Some("vim"), Some("nano")),
            "nvim"
        );
        assert_eq!(resolve_editor_from(None, Some("vim"), Some("nano")), "vim");
        assert_eq!(resolve_editor_from(None, None, Some("nano")), "nano");
    }

    #[test]
    fn falls_back_to_a_default_when_nothing_is_set() {
        let resolved = resolve_editor_from(None, None, None);
        assert_eq!(resolved, default_editor());
        // Blank values are ignored, not treated as a choice.
        assert_eq!(
            resolve_editor_from(Some("  "), None, None),
            default_editor()
        );
    }

    #[test]
    fn command_appends_the_file_and_keeps_editor_args() {
        let file = Path::new("/tmp/x.rs");
        let cmd = editor_command("code --wait", file);
        assert!(cmd.get_program().to_string_lossy().contains("code"));
        let args: Vec<_> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            vec!["--wait".to_owned(), file.to_string_lossy().into_owned()]
        );
    }
}
