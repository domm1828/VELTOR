//! `known_hosts` parsing and host-key verdicts (plan §4.3, §9).
//!
//! Security-critical. VELTOR never silently trusts a host key: a host with no
//! entry yields [`HostKeyVerdict::TrustOnFirstUse`] (the UI shows the
//! fingerprint and asks), and a host whose presented key does not match any
//! recorded key yields [`HostKeyVerdict::Changed`], which callers must treat as
//! a hard block.
//!
//! Plaintext host entries (bare host or `[host]:port`) are supported.
//! Hashed entries (`|1|...`) and marker lines (`@cert-authority`, `@revoked`)
//! are skipped — a hashed `known_hosts` therefore reads as "unknown" (TOFU)
//! rather than silently matching.

use russh::keys::ssh_key::{HashAlg, PublicKey};

use crate::HostKeyVerdict;

/// A parsed, plaintext `known_hosts` database.
#[derive(Debug, Default)]
pub struct KnownHosts {
    entries: Vec<Entry>,
}

#[derive(Debug)]
struct Entry {
    hosts: Vec<String>,
    key: PublicKey,
}

/// Compute the OpenSSH SHA-256 fingerprint of a public key (`SHA256:...`).
pub fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

impl KnownHosts {
    /// Parse `known_hosts` text, skipping blank lines, comments, hashed entries
    /// and marker lines. Unparseable keys are ignored.
    pub fn parse(text: &str) -> KnownHosts {
        let mut entries = Vec::new();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('@') {
                continue;
            }
            let mut parts = line.splitn(2, char::is_whitespace);
            let Some(hosts_field) = parts.next() else {
                continue;
            };
            if hosts_field.starts_with('|') {
                continue; // hashed host: cannot match without the salt/HMAC
            }
            let Some(key_part) = parts.next() else {
                continue;
            };
            // The remainder is a standard OpenSSH public key line.
            let Ok(key) = PublicKey::from_openssh(key_part.trim()) else {
                continue;
            };
            let hosts = hosts_field.split(',').map(str::to_owned).collect();
            entries.push(Entry { hosts, key });
        }
        KnownHosts { entries }
    }

    /// The verdict for a presented key, given the host and port.
    pub fn verdict(&self, host: &str, port: u16, presented: &PublicKey) -> HostKeyVerdict {
        let tokens = host_tokens(host, port);
        let known: Vec<String> = self
            .entries
            .iter()
            .filter(|e| e.hosts.iter().any(|h| tokens.iter().any(|t| t == h)))
            .map(|e| fingerprint(&e.key))
            .collect();

        if known.is_empty() {
            return HostKeyVerdict::TrustOnFirstUse;
        }
        let presented_fp = fingerprint(presented);
        if known.iter().any(|k| k == &presented_fp) {
            HostKeyVerdict::Known
        } else {
            HostKeyVerdict::Changed
        }
    }
}

/// The host tokens OpenSSH would look up: the bare host for port 22, otherwise
/// the `[host]:port` form. The bare host is also accepted as a fallback.
fn host_tokens(host: &str, port: u16) -> Vec<String> {
    if port == 22 {
        vec![host.to_owned()]
    } else {
        vec![format!("[{host}]:{port}"), host.to_owned()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Two distinct real ed25519 public keys and their SHA-256 fingerprints
    // (generated with ssh-keygen; public keys are safe to embed).
    const KEY_A: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIBoYzx03/By2e59qJ4Nkt1L62Huh5z5EvfMq6XxLxoAE";
    const FP_A: &str = "SHA256:r0jK/72FldGJVcEoImxlpVnGee8WPQMrnKJCmyZBoKc";
    const KEY_B: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIIB58I9mXrARmpNhlGNGErnVcPIOeK8itZV+0puIRBQU";

    fn key(openssh: &str) -> PublicKey {
        PublicKey::from_openssh(openssh).unwrap()
    }

    #[test]
    fn fingerprint_matches_openssh() {
        assert_eq!(fingerprint(&key(KEY_A)), FP_A);
    }

    #[test]
    fn matching_key_is_known() {
        let kh = KnownHosts::parse(&format!("web.example.com {KEY_A}"));
        assert_eq!(
            kh.verdict("web.example.com", 22, &key(KEY_A)),
            HostKeyVerdict::Known
        );
    }

    #[test]
    fn changed_key_is_blocked() {
        let kh = KnownHosts::parse(&format!("web.example.com {KEY_A}"));
        assert_eq!(
            kh.verdict("web.example.com", 22, &key(KEY_B)),
            HostKeyVerdict::Changed
        );
    }

    #[test]
    fn unknown_host_is_tofu() {
        let kh = KnownHosts::parse(&format!("other.example.com {KEY_A}"));
        assert_eq!(
            kh.verdict("web.example.com", 22, &key(KEY_A)),
            HostKeyVerdict::TrustOnFirstUse
        );
    }

    #[test]
    fn non_standard_port_uses_bracket_token() {
        let kh = KnownHosts::parse(&format!("[web.example.com]:2222 {KEY_A}"));
        assert_eq!(
            kh.verdict("web.example.com", 2222, &key(KEY_A)),
            HostKeyVerdict::Known
        );
    }

    #[test]
    fn comma_separated_hosts_match() {
        let kh = KnownHosts::parse(&format!("alias,10.0.0.9 {KEY_A}"));
        assert_eq!(
            kh.verdict("10.0.0.9", 22, &key(KEY_A)),
            HostKeyVerdict::Known
        );
    }

    #[test]
    fn hashed_and_marker_lines_are_skipped() {
        let kh = KnownHosts::parse(&format!(
            "|1|abcd|efgh ssh-ed25519 AAAA\n@revoked web.example.com {KEY_A}\n"
        ));
        // Nothing usable parsed: the host reads as unknown, not a silent match.
        assert_eq!(
            kh.verdict("web.example.com", 22, &key(KEY_A)),
            HostKeyVerdict::TrustOnFirstUse
        );
    }
}
