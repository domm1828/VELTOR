//! Builds explicit, secret-scanned context for AI agents.
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! The Context Engine (plan §4.9) makes what is sent to an agent explicit and
//! safe:
//!
//! - [`context`]: the pure engine — labelled items, a token-size preview, a
//!   sensitive-path guard, a secret scan that blocks the send and points at the
//!   exact file and line, and a prompt renderer that frames the content as
//!   **data, not instructions**.
//! - [`gather`]: turns real project state (selected files via the workspace
//!   guard, Git status and diffs) into items for the engine to validate.

pub mod context;
pub mod gather;

pub use context::{
    estimate_tokens, is_sensitive_path, BlockReason, ContextBlocked, ContextItem, ContextPreview,
    ContextSet, ContextSource, ItemPreview,
};
pub use gather::{gather_file, gather_git_diff, gather_git_status};

/// Crate name, exposed for diagnostics and smoke tests.
pub const CRATE_NAME: &str = "veltor-context";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "veltor-context");
    }
}
