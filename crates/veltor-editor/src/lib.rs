//! Text editing (MVP), atomic save, external-change detection and external
//! editor launch (plan §4.5, §10).
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! Phase 3 (issue #11): a lightweight editor for quick, safe changes, with
//! opening the external editor as a first-class option. Everything here is
//! pure logic over the real filesystem — no terminal, no async — so it is
//! unit-tested directly:
//!
//! - [`buffer`] — [`EditBuffer`]: a multi-line text buffer with undo/redo and
//!   simple search (the plan's `tui-textarea` is pinned to an incompatible
//!   `ratatui`/`crossterm`, so the model lives here and is rendered by the CLI).
//! - [`atomic`] — [`atomic_write`]: crash-safe save via a same-directory temp
//!   file plus rename.
//! - [`document`] — [`Document`]: load/save a file and detect external changes
//!   by content fingerprint.
//! - [`watch`] — [`FileWatcher`]: `notify`-based push notification of external
//!   changes.
//! - [`external`] — resolve and build the command for `$EDITOR`/a configured
//!   editor.

pub mod atomic;
pub mod buffer;
pub mod document;
pub mod error;
pub mod external;
pub mod watch;

pub use atomic::atomic_write;
pub use buffer::{Cursor, EditBuffer};
pub use document::Document;
pub use error::EditorError;
pub use external::{default_editor, editor_command, resolve_editor, resolve_editor_from};
pub use watch::FileWatcher;

/// Crate name, exposed for diagnostics and smoke tests.
pub const CRATE_NAME: &str = "veltor-editor";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "veltor-editor");
    }
}
