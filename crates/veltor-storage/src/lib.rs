//! Persistence (SQLite), config schema and migrations (plan §5, §9, §13).
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! Two concerns live here, both free of internal dependencies (ADR 0004):
//!
//! - [`config`]: a versioned TOML config with forward migrations. Secrets are
//!   never written to the file — only [`SecretRef`]erences to keyring entries.
//! - [`db`]: a bundled-SQLite store for profiles, preferences and history that
//!   survives across runs.

pub mod config;
pub mod db;
pub mod error;

pub use config::{Config, SecretRef, CURRENT_SCHEMA_VERSION};
pub use db::{Db, Profile};
pub use error::{Result, StorageError};

/// Crate name, exposed for diagnostics and smoke tests.
pub const CRATE_NAME: &str = "veltor-storage";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "veltor-storage");
    }
}
