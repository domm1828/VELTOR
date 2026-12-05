//! Global state, module lifecycle, task coordination and error handling.
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! This crate is a Phase 0 scaffold: interfaces and modules land per the
//! roadmap. See `docs/roadmap.md`.

/// Crate name, exposed for diagnostics and smoke tests.
pub const CRATE_NAME: &str = "veltor-core";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "veltor-core");
    }
}
