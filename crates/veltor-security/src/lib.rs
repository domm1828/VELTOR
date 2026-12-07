//! Keyring access, log redaction, secret scanning and path guards.
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! Phase 0 spike (issue #3): store and retrieve secrets in the OS keystore via
//! `keyring` (Keychain / Credential Manager / kernel keyutils on Linux).
//! Phase 1 (issue #4) adds log redaction and a keyring health probe for
//! `veltor doctor`. Secrets never go to plaintext config or logs (plan §9).

use std::sync::OnceLock;

use keyring::{Entry, Result};
use regex::Regex;

pub mod scan;

pub use scan::{scan_secrets, SecretFinding, SecretKind};

/// Crate name, exposed for diagnostics and smoke tests.
pub const CRATE_NAME: &str = "veltor-security";

/// Placeholder written in place of any secret found while redacting.
pub const REDACTED: &str = "***REDACTED***";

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

/// Whether the OS keystore backend is reachable, for `veltor doctor`.
#[derive(Debug, Clone)]
pub enum KeyringStatus {
    /// The backend responded (a missing entry still counts as reachable).
    Available,
    /// The backend could not be reached; the string explains why.
    Unavailable(String),
}

/// Probe the OS keystore without creating a credential: look up an entry that
/// should not exist. A `NoEntry` result means the backend works; any other
/// error means it is not usable on this machine.
pub fn probe_keyring() -> KeyringStatus {
    match Entry::new("veltor-doctor-probe", "nonexistent") {
        Ok(entry) => match entry.get_password() {
            Ok(_) => KeyringStatus::Available,
            Err(keyring::Error::NoEntry) => KeyringStatus::Available,
            Err(err) => KeyringStatus::Unavailable(err.to_string()),
        },
        Err(err) => KeyringStatus::Unavailable(err.to_string()),
    }
}

/// Mask secrets in a line of text before it reaches a log file or the screen.
///
/// Covers `key=value`/`key: value` pairs with secret-looking keys, bearer
/// tokens, common provider token shapes (GitHub, AWS, Slack) and PEM private
/// key blocks. It is deliberately conservative: it never removes non-secret
/// text, so a missed secret is possible — callers must still avoid logging
/// known secrets directly.
pub fn redact(input: &str) -> String {
    let mut out = input.to_owned();
    for (re, replacement) in redaction_rules() {
        out = re.replace_all(&out, *replacement).into_owned();
    }
    out
}

type Rule = (Regex, &'static str);

fn redaction_rules() -> &'static [Rule] {
    static RULES: OnceLock<Vec<Rule>> = OnceLock::new();
    RULES.get_or_init(|| {
        let keep = "$1";
        let keyval = format!("{keep}{REDACTED}");
        vec![
            // PEM private key blocks (multi-line) — do this first.
            (
                Regex::new(r"(?s)-----BEGIN[^-]*PRIVATE KEY-----.*?-----END[^-]*PRIVATE KEY-----")
                    .unwrap(),
                "***REDACTED PRIVATE KEY***",
            ),
            // Authorization: Bearer <token> — before the key/value rule, which
            // would otherwise consume only the word "Bearer" and leave the token.
            (
                Regex::new(r"(?i)(bearer\s+)[A-Za-z0-9._\-]+").unwrap(),
                leak(format!("{keep}{REDACTED}")),
            ),
            // key = value / key: value with a secret-looking key.
            (
                Regex::new(
                    r#"(?i)((?:password|passwd|pwd|secret|token|api[_-]?key|apikey|access[_-]?key|auth|authorization)\s*[:=]\s*)(?:"[^"]*"|'[^']*'|\S+)"#,
                )
                .unwrap(),
                leak(keyval),
            ),
            // GitHub tokens (ghp_, gho_, ghu_, ghs_, ghr_) and fine-grained PATs.
            (
                Regex::new(r"\bgh[pousr]_[A-Za-z0-9]{20,}").unwrap(),
                REDACTED,
            ),
            (
                Regex::new(r"\bgithub_pat_[A-Za-z0-9_]{20,}").unwrap(),
                REDACTED,
            ),
            // AWS access key id.
            (Regex::new(r"\bAKIA[0-9A-Z]{16}\b").unwrap(), REDACTED),
            // Slack tokens.
            (
                Regex::new(r"\bxox[baprs]-[A-Za-z0-9-]{10,}").unwrap(),
                REDACTED,
            ),
        ]
    })
}

/// Leak a `String` into a `&'static str`. Called only a handful of times, once,
/// while building the static rule table, so the leak is bounded and intended.
fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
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

    #[test]
    fn redacts_key_value_secrets() {
        let out = redact("user=alice password=hunter2 host=db");
        assert!(out.contains("user=alice"), "{out}");
        assert!(out.contains("host=db"), "{out}");
        assert!(!out.contains("hunter2"), "password leaked: {out}");
        assert!(out.contains(REDACTED), "{out}");
    }

    #[test]
    fn redacts_colon_and_quoted_values() {
        let out = redact(r#"token: "abc123def456" api_key='zzz'"#);
        assert!(!out.contains("abc123def456"), "{out}");
        assert!(!out.contains("zzz"), "{out}");
    }

    #[test]
    fn redacts_bearer_and_provider_tokens() {
        let out = redact("Authorization: Bearer abcDEF123.ghi_jkl");
        assert!(!out.contains("abcDEF123"), "{out}");

        let gh = redact("using ghp_0123456789abcdefghijABCDEFGHIJ0123456789 now");
        assert!(!gh.contains("ghp_0123456789"), "{gh}");
        assert!(gh.contains(REDACTED), "{gh}");
    }

    #[test]
    fn redacts_private_key_block() {
        let pem = "-----BEGIN OPENSSH PRIVATE KEY-----\nAAAAsecretbytes\n-----END OPENSSH PRIVATE KEY-----";
        let out = redact(pem);
        assert!(!out.contains("secretbytes"), "{out}");
        assert!(out.contains("PRIVATE KEY"), "{out}");
    }

    #[test]
    fn leaves_ordinary_text_untouched() {
        let text = "just a normal log line with no secrets at all";
        assert_eq!(redact(text), text);
    }

    // Requires a working OS keystore (Keychain / Credential Manager / keyutils),
    // which is not present on headless CI runners. Run locally with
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
