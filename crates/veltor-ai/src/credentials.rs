//! Provider API keys in the OS keyring (plan §4.8.B, §9).
//!
//! Keys are stored in the system keystore via `veltor-security`, **never in the
//! TOML config**. This module only decides the keyring coordinates and wraps
//! the store/read/delete calls; the coordinate logic is pure and unit-tested,
//! while the keyring round-trip needs a real backend and is covered by an
//! ignored test (as elsewhere in the workspace).

use veltor_security::{delete_secret, retrieve_secret, store_secret};

use crate::error::{AgentError, AgentResult};
use crate::provider::ProviderKind;

/// The keyring service name under which all VELTOR provider keys are stored.
const SERVICE: &str = "veltor-ai";

/// The keyring account (user) for a provider's API key: its stable id.
pub fn keyring_account(kind: ProviderKind) -> String {
    format!("{}-api-key", kind.id())
}

/// Store `api_key` for `kind` in the OS keyring.
pub fn store_api_key(kind: ProviderKind, api_key: &str) -> AgentResult<()> {
    store_secret(SERVICE, &keyring_account(kind), api_key)
        .map_err(|e| AgentError::Keyring(e.to_string()))
}

/// Read `kind`'s API key from the OS keyring.
pub fn api_key(kind: ProviderKind) -> AgentResult<String> {
    retrieve_secret(SERVICE, &keyring_account(kind)).map_err(|e| AgentError::Keyring(e.to_string()))
}

/// Delete `kind`'s API key from the OS keyring.
pub fn delete_api_key(kind: ProviderKind) -> AgentResult<()> {
    delete_secret(SERVICE, &keyring_account(kind)).map_err(|e| AgentError::Keyring(e.to_string()))
}

/// Whether a key for `kind` is present in the keyring. A missing entry is
/// `false`; any backend error is also treated as "not usable here" so callers
/// can prompt the user to set one.
pub fn has_api_key(kind: ProviderKind) -> bool {
    api_key(kind).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_are_distinct_and_stable_per_provider() {
        assert_eq!(keyring_account(ProviderKind::OpenAi), "openai-api-key");
        assert_eq!(
            keyring_account(ProviderKind::Anthropic),
            "anthropic-api-key"
        );
        assert_eq!(keyring_account(ProviderKind::Gemini), "gemini-api-key");
        // Distinct across kinds.
        let all = [
            keyring_account(ProviderKind::OpenAi),
            keyring_account(ProviderKind::Anthropic),
            keyring_account(ProviderKind::Gemini),
            keyring_account(ProviderKind::Local),
        ];
        let mut unique: Vec<String> = all.to_vec();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), all.len());
    }

    // Needs a working OS keystore; not present on headless CI. Run locally with
    // `cargo test -p veltor-ai -- --ignored`.
    #[test]
    #[ignore = "requires an OS keystore backend"]
    fn keyring_roundtrip() {
        let kind = ProviderKind::OpenAiCompatible;
        store_api_key(kind, "sk-roundtrip").expect("store");
        assert_eq!(api_key(kind).expect("read"), "sk-roundtrip");
        assert!(has_api_key(kind));
        delete_api_key(kind).expect("delete");
        assert!(!has_api_key(kind));
    }
}
