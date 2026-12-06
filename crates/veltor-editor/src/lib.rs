//! Text editing: Ropey buffers, atomic save, Tree-sitter highlighting and an
//! LSP client (plan §4.5, §10).
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! The editor layer is pure logic over the real filesystem and child processes
//! — no terminal, no async runtime — so each piece is unit-tested directly:
//!
//! - [`rope`] — [`RopeBuffer`]: a `ropey`-backed multi-line buffer with
//!   undo/redo and search; several can be open at once (one per tab).
//! - [`highlight`] — [`SyntaxHighlighter`]: Tree-sitter syntax highlighting for
//!   the priority languages (Rust, JSON).
//! - [`lsp`] — a minimal LSP client: `Content-Length` framing, request builders
//!   and result parsers for diagnostics and go-to-definition, plus a client
//!   that drives a real server over stdio.
//! - [`atomic`] — [`atomic_write`]: crash-safe save via a same-directory temp
//!   file plus rename.
//! - [`document`] — [`Document`]: load/save a file and detect external changes.
//! - [`watch`] — [`FileWatcher`]: `notify`-based external-change notification.
//! - [`external`] — resolve and build the command for `$EDITOR`.
//!
//! Issue #11 shipped the MVP (a `Vec<String>` buffer); issue #12 replaces the
//! text structure with a rope and adds highlighting and LSP.

pub mod atomic;
pub mod document;
pub mod error;
pub mod external;
pub mod highlight;
pub mod lsp;
pub mod rope;
pub mod watch;

pub use atomic::atomic_write;
pub use document::Document;
pub use error::EditorError;
pub use external::{default_editor, editor_command, resolve_editor, resolve_editor_from};
pub use highlight::{HighlightKind, HighlightSpan, Language, SyntaxHighlighter};
pub use rope::{Cursor, RopeBuffer};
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
