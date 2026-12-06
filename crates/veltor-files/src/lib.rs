//! Local file tree, search and safe file operations (plan §4.4, §9, §11).
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! Everything here is pure logic over the real filesystem, with no UI and no
//! async runtime, so each piece is unit-tested directly:
//!
//! - [`safety`] — [`Workspace`] confinement: the single choke point that turns
//!   a caller-supplied path into an absolute one proven to be inside the open
//!   root, rejecting `..` and symlink escapes.
//! - [`tree`] — [`list_dir`], an incremental (one level at a time) directory
//!   listing that honors `.gitignore` and excludes heavy build/vendor dirs.
//! - [`search`] — fuzzy name search and content search, each with a streaming,
//!   cancellable background-thread wrapper so large repos never block the UI.
//! - [`ops`] — [`FileOps`]: create/rename/move/copy/delete that stay inside the
//!   workspace and refuse destructive work without explicit confirmation, plus
//!   a bounded [`preview_text`].

pub mod error;
pub mod ops;
pub mod safety;
pub mod search;
pub mod tree;

pub use error::FilesError;
pub use ops::{preview_text, EntryKind, FileOps, Op, OpPreview, TextPreview};
pub use safety::Workspace;
pub use search::{
    content_search, name_search, spawn_content_search, spawn_name_search, ContentHit,
    ContentOptions, NameHit, SearchHandle,
};
pub use tree::{list_dir, Entry, TreeConfig, DEFAULT_EXCLUDES};

/// Crate name, exposed for diagnostics and smoke tests.
pub const CRATE_NAME: &str = "veltor-files";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "veltor-files");
    }
}
