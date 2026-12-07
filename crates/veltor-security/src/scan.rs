//! Secret scanning for outbound context (plan §4.9, §9).
//!
//! Before any context is sent to a model, it is scanned for secrets. This
//! module reports **where** each suspected secret is (1-based line and column)
//! and what kind it looks like, so the caller can block the send and point the
//! user at the exact file and line. It is deliberately conservative in the same
//! spirit as [`crate::redact`]: it flags well-known secret shapes and does not
//! claim to catch everything.

use std::sync::OnceLock;

use regex::Regex;

/// What a finding looks like, for the message shown to the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKind {
    PrivateKey,
    ProviderToken,
    AssignedSecret,
    AwsAccessKey,
}

impl SecretKind {
    pub fn describe(self) -> &'static str {
        match self {
            SecretKind::PrivateKey => "private key",
            SecretKind::ProviderToken => "provider token",
            SecretKind::AssignedSecret => "assigned secret (password/token/api key)",
            SecretKind::AwsAccessKey => "AWS access key id",
        }
    }
}

/// One suspected secret: where it is and what it looks like.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretFinding {
    /// 1-based line number.
    pub line: usize,
    /// 1-based column (byte offset within the line, +1).
    pub column: usize,
    pub kind: SecretKind,
}

/// Scan `text` for suspected secrets, returning every finding with its
/// position. An empty result means nothing suspicious was found.
pub fn scan_secrets(text: &str) -> Vec<SecretFinding> {
    let mut findings = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let line_no = idx + 1;
        // A PEM private key header is enough to flag the line; the block may
        // span many lines, but the header is the anchor the user needs.
        if let Some(col) = line.find("-----BEGIN") {
            if line.contains("PRIVATE KEY-----") {
                findings.push(SecretFinding {
                    line: line_no,
                    column: col + 1,
                    kind: SecretKind::PrivateKey,
                });
                continue;
            }
        }
        for (re, kind) in detection_rules() {
            if let Some(m) = re.find(line) {
                findings.push(SecretFinding {
                    line: line_no,
                    column: m.start() + 1,
                    kind: *kind,
                });
                // One finding per line is enough to block and locate it.
                break;
            }
        }
    }
    findings
}

type Rule = (Regex, SecretKind);

fn detection_rules() -> &'static [Rule] {
    static RULES: OnceLock<Vec<Rule>> = OnceLock::new();
    RULES.get_or_init(|| {
        vec![
            // Provider tokens with distinctive prefixes.
            (
                Regex::new(r"\bgh[pousr]_[A-Za-z0-9]{20,}").unwrap(),
                SecretKind::ProviderToken,
            ),
            (
                Regex::new(r"\bgithub_pat_[A-Za-z0-9_]{20,}").unwrap(),
                SecretKind::ProviderToken,
            ),
            (
                Regex::new(r"\bxox[baprs]-[A-Za-z0-9-]{10,}").unwrap(),
                SecretKind::ProviderToken,
            ),
            (
                Regex::new(r"\bsk-[A-Za-z0-9]{20,}").unwrap(),
                SecretKind::ProviderToken,
            ),
            // AWS access key id.
            (
                Regex::new(r"\bAKIA[0-9A-Z]{16}\b").unwrap(),
                SecretKind::AwsAccessKey,
            ),
            // key = value / key: value with a secret-looking key and a
            // non-trivial value (avoid flagging empty or placeholder fields).
            (
                Regex::new(
                    r#"(?i)\b(?:password|passwd|pwd|secret|token|api[_-]?key|apikey|access[_-]?key|auth_token)\s*[:=]\s*(?:"[^"]{6,}"|'[^']{6,}'|[^\s"']{6,})"#,
                )
                .unwrap(),
                SecretKind::AssignedSecret,
            ),
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_private_key_with_line_and_column() {
        let text = "ok line\n   -----BEGIN OPENSSH PRIVATE KEY-----\nbody\n-----END OPENSSH PRIVATE KEY-----\n";
        let found = scan_secrets(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, SecretKind::PrivateKey);
        assert_eq!(found[0].line, 2);
        assert_eq!(found[0].column, 4); // after three spaces
    }

    #[test]
    fn flags_assigned_secret() {
        let text = "host = db\napi_key = \"abcdef123456\"\n";
        let found = scan_secrets(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, SecretKind::AssignedSecret);
        assert_eq!(found[0].line, 2);
    }

    #[test]
    fn flags_provider_and_aws_tokens() {
        let text =
            "use ghp_0123456789abcdefghijABCDEFGHIJ0123456789\nkey AKIAIOSFODNN7EXAMPLE here\n";
        let found = scan_secrets(text);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].kind, SecretKind::ProviderToken);
        assert_eq!(found[1].kind, SecretKind::AwsAccessKey);
    }

    #[test]
    fn clean_text_has_no_findings() {
        let text = "fn main() {\n    println!(\"hello\");\n}\n";
        assert!(scan_secrets(text).is_empty());
    }

    #[test]
    fn placeholder_values_are_not_flagged() {
        // Empty / short placeholder values do not trip the assigned-secret rule.
        let text = "password =\napi_key = \"\"\ntoken: xxx\n";
        assert!(
            scan_secrets(text).is_empty(),
            "placeholders should not be flagged: {:?}",
            scan_secrets(text)
        );
    }

    #[test]
    fn reports_every_offending_line() {
        let text = "api_key = realsecretvalue\nok\npassword = anotherlongsecret\n";
        let found = scan_secrets(text);
        let lines: Vec<usize> = found.iter().map(|f| f.line).collect();
        assert_eq!(lines, vec![1, 3]);
    }
}
