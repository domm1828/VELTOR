//! Keyring access, log redaction, secret scanning and path guards.
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! Phase 0 spike (issue #3): store and retrieve secrets in the OS keystore via
//! `keyring` (Keychain / Credential Manager / Secret Service). Secrets never go
//! to plaintext config or logs (plan §9).

use keyring::{Entry, Result};

/// Crate name, exposed for diagnostics and smoke tests.
pub const CRATE_NAME: &str = "veltor-security";

/// Store `secret` for (`service`, `user`) in the OS keystore.
pub fn store_secret(service: &str, user: &str, secret: &str) -> Result<()> {
    Entry::new(service, user)?.set_password(secret)
}

/// Retrieve the secret for (`service`, `user`) from the OS keystore.
pub fn retrieve_secret(service: &str, user: &str) -> Result<String> {
    Entry::new(service, user)?.get_password()
}

/// Delete the secret for (`service`, `user`) from the OS keystore.
pub fn delete_secret(service: &str, user: &str) -> Result<()> {
    Entry::new(service, user)?.delete_credential()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "veltor-security");
    }

    #[test]
    fn entry_can_be_constructed() {
        // Building an Entry does not touch the backend, so this runs anywhere.
        assert!(Entry::new("veltor-test-service", "veltor-test-user").is_ok());
    }

    // Requires a working OS keystore (Keychain / Credential Manager / Secret
    // Service), which is not present on headless CI runners. Run locally with
    // `cargo test -p veltor-security -- --ignored`.
    #[test]
    #[ignore = "requires an OS keystore backend"]
    fn keyring_roundtrip() {
        let service = "veltor-spike-test";
        let user = "roundtrip";
        store_secret(service, user, "s3cr3t").expect("store");
        assert_eq!(retrieve_secret(service, user).expect("retrieve"), "s3cr3t");
        delete_secret(service, user).expect("delete");
        assert!(retrieve_secret(service, user).is_err());
    }
}
