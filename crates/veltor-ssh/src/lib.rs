//! SSH and SFTP: profiles, host keys, tunnels and remote sessions.
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! Phase 0 spike (issue #3). Two findings are captured here:
//!
//! 1. **Viability:** `russh` builds and links on Windows, Linux and macOS using
//!    the `ring` crypto backend, which avoids the `aws-lc-sys` NASM requirement
//!    on Windows (recorded in the PR).
//! 2. **Security policy:** host-key verification is the security-critical part
//!    (plan §4.3, §9) and is implemented and tested here. A changed host key
//!    must block the connection. The live async client lands in Phase 4.

/// Crate name, exposed for diagnostics and smoke tests.
pub const CRATE_NAME: &str = "veltor-ssh";

/// The decision to take for a server's presented host key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKeyVerdict {
    /// No key is known for this host yet: ask the user to trust it (TOFU).
    TrustOnFirstUse,
    /// The presented key matches the known one: accept.
    Known,
    /// The presented key differs from the known one: **block** the connection.
    Changed,
}

/// Decide what to do with a presented host-key fingerprint given the one we
/// have on record (if any). VELTOR never silently accepts an unknown or changed
/// key (plan §9): a change yields [`HostKeyVerdict::Changed`], which callers
/// must treat as a hard block until the user explicitly confirms.
pub fn verify_host_key(
    known_fingerprint: Option<&str>,
    presented_fingerprint: &str,
) -> HostKeyVerdict {
    match known_fingerprint {
        None => HostKeyVerdict::TrustOnFirstUse,
        Some(known) if known == presented_fingerprint => HostKeyVerdict::Known,
        Some(_) => HostKeyVerdict::Changed,
    }
}

/// Format the OpenSSH-style SHA-256 fingerprint of a public key
/// (e.g. `SHA256:abc...`), as shown to the user for confirmation.
pub fn fingerprint_sha256(key: &russh::keys::ssh_key::PublicKey) -> String {
    key.fingerprint(russh::keys::ssh_key::HashAlg::Sha256)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "veltor-ssh");
    }

    #[test]
    fn unknown_host_is_trust_on_first_use() {
        assert_eq!(
            verify_host_key(None, "SHA256:aaa"),
            HostKeyVerdict::TrustOnFirstUse
        );
    }

    #[test]
    fn matching_host_key_is_known() {
        assert_eq!(
            verify_host_key(Some("SHA256:aaa"), "SHA256:aaa"),
            HostKeyVerdict::Known
        );
    }

    #[test]
    fn changed_host_key_is_blocked() {
        assert_eq!(
            verify_host_key(Some("SHA256:aaa"), "SHA256:bbb"),
            HostKeyVerdict::Changed
        );
    }
}
