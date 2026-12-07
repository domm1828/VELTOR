//! SSH and SFTP: profiles, host keys, tunnels and remote sessions.
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! Phase 0 spike (issue #3) proved `russh` builds on Windows, Linux and macOS
//! with the `ring` backend (avoiding the `aws-lc-sys` NASM requirement on
//! Windows) and established the host-key policy below. Phase 4 (issue #13)
//! builds the SSH layer on top:
//!
//! - [`config`] — parse and resolve `~/.ssh/config` into a [`config::HostProfile`].
//! - [`known_hosts`] — parse `known_hosts` and reach a host-key verdict.
//! - [`keys`] — validate private-key permissions, then load a key.
//! - [`client`] — the live async client: connect, verify the host key,
//!   authenticate by key or agent, run commands. Network-facing, not CI-tested.
//!
//! The host-key policy is non-negotiable (plan §9): an unknown key is shown and
//! confirmed (TOFU), a changed key is blocked.

pub mod backoff;
pub mod client;
pub mod config;
pub mod error;
pub mod keys;
pub mod known_hosts;
pub mod logs;
pub mod remote;
pub mod session_info;
pub mod sftp;
pub mod tunnel;

pub use backoff::Backoff;
pub use client::{connect, AuthMethod, ExecOutput, HostKeyPolicy, SeenHostKey, Session};
pub use config::{parse_ssh_config, resolve, HostBlock, HostProfile};
pub use error::SshError;
pub use keys::{check_key_permissions, key_for_auth, load_private_key};
pub use known_hosts::KnownHosts;
pub use logs::{filter_lines, log_command, LogFilter, LogLevel, LogSource};
pub use remote::{remote_join, Conflict, RemoteDocument, RemoteEntry, RemoteFingerprint};
pub use session_info::{ConnectionHistory, ConnectionOutcome, ConnectionRecord, SessionLocation};
pub use sftp::Sftp;
pub use tunnel::{Tunnel, TunnelKind, TunnelSpec, TunnelState, TunnelTable};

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
