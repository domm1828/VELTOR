//! Parsing and resolution of `~/.ssh/config` (plan §4.3).
//!
//! A small, dependency-free parser for the subset of OpenSSH client config that
//! VELTOR needs to build a connection profile: `Host` blocks with `HostName`,
//! `Port`, `User`, `IdentityFile` (repeatable) and `ProxyJump`. Keywords are
//! case-insensitive; `=` or whitespace separate a keyword from its value.
//!
//! Resolution follows OpenSSH's "first value wins" rule: for a given alias, the
//! blocks whose patterns match are scanned in file order and the first value
//! seen for each field is kept.

use serde::{Deserialize, Serialize};

/// One `Host` block from an ssh config file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostBlock {
    /// The patterns on the `Host` line (e.g. `web`, `*.example.com`, `*`).
    pub patterns: Vec<String>,
    pub host_name: Option<String>,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub identity_files: Vec<String>,
    pub proxy_jump: Option<String>,
}

/// A connection profile resolved for a specific host alias. Note there is **no
/// password field**: VELTOR authenticates by key or agent and never stores a
/// password in plaintext (plan §9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostProfile {
    /// The alias the user typed (used as `host_name` if none was configured).
    pub alias: String,
    pub host_name: String,
    pub port: u16,
    pub user: Option<String>,
    pub identity_files: Vec<String>,
    pub proxy_jump: Option<String>,
}

/// Parse ssh config text into its `Host` blocks, in file order.
pub fn parse_ssh_config(text: &str) -> Vec<HostBlock> {
    let mut blocks: Vec<HostBlock> = Vec::new();
    for raw in text.lines() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let Some((keyword, value)) = split_keyword(line) else {
            continue;
        };
        let keyword = keyword.to_ascii_lowercase();
        if keyword == "host" {
            blocks.push(HostBlock {
                patterns: value.split_whitespace().map(str::to_owned).collect(),
                ..HostBlock::default()
            });
            continue;
        }
        let Some(block) = blocks.last_mut() else {
            continue; // a keyword before any Host block: ignore (Match not supported)
        };
        match keyword.as_str() {
            "hostname" => block.host_name = Some(value.to_owned()),
            "port" => block.port = value.parse().ok(),
            "user" => block.user = Some(value.to_owned()),
            "identityfile" => block.identity_files.push(value.to_owned()),
            "proxyjump" => block.proxy_jump = Some(value.to_owned()),
            _ => {} // unsupported keyword: ignore
        }
    }
    blocks
}

/// Resolve a connection profile for `alias` from parsed blocks, applying the
/// "first value wins" rule across every matching block. Defaults: `host_name`
/// falls back to the alias, `port` to 22.
pub fn resolve(alias: &str, blocks: &[HostBlock]) -> HostProfile {
    let mut host_name: Option<String> = None;
    let mut port: Option<u16> = None;
    let mut user: Option<String> = None;
    let mut identity_files: Vec<String> = Vec::new();
    let mut proxy_jump: Option<String> = None;

    for block in blocks {
        if !block.patterns.iter().any(|p| pattern_matches(p, alias)) {
            continue;
        }
        host_name = host_name.or_else(|| block.host_name.clone());
        port = port.or(block.port);
        user = user.or_else(|| block.user.clone());
        proxy_jump = proxy_jump.or_else(|| block.proxy_jump.clone());
        // IdentityFile accumulates across matching blocks (as OpenSSH does).
        identity_files.extend(block.identity_files.iter().cloned());
    }

    HostProfile {
        alias: alias.to_owned(),
        host_name: host_name.unwrap_or_else(|| alias.to_owned()),
        port: port.unwrap_or(22),
        user,
        identity_files,
        proxy_jump,
    }
}

fn strip_comment(line: &str) -> &str {
    match line.find('#') {
        Some(i) => &line[..i],
        None => line,
    }
}

fn split_keyword(line: &str) -> Option<(&str, &str)> {
    // keyword and value are separated by whitespace and/or a single '='.
    let (kw, rest) = line.split_once(|c: char| c.is_whitespace() || c == '=')?;
    let value = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '=');
    if kw.is_empty() || value.is_empty() {
        return None;
    }
    Some((kw, value))
}

/// Match an ssh config `Host` pattern against an alias. Supports `*` (any run)
/// and `?` (one char); a leading `!` negates (and excludes the alias).
fn pattern_matches(pattern: &str, alias: &str) -> bool {
    if let Some(neg) = pattern.strip_prefix('!') {
        return !glob_matches(neg, alias);
    }
    glob_matches(pattern, alias)
}

fn glob_matches(pattern: &str, text: &str) -> bool {
    // Classic wildcard match over bytes: '*' any sequence, '?' one char.
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
# a comment
Host web
    HostName web1.example.com
    User deploy
    IdentityFile ~/.ssh/id_web
    Port 2222

Host db
    HostName 10.0.0.5
    ProxyJump web

Host *.example.com
    User ubuntu

Host *
    IdentityFile ~/.ssh/id_default
";

    #[test]
    fn parses_blocks() {
        let blocks = parse_ssh_config(SAMPLE);
        assert_eq!(blocks.len(), 4);
        assert_eq!(blocks[0].patterns, vec!["web"]);
        assert_eq!(blocks[0].host_name.as_deref(), Some("web1.example.com"));
        assert_eq!(blocks[0].port, Some(2222));
        assert_eq!(blocks[0].identity_files, vec!["~/.ssh/id_web"]);
    }

    #[test]
    fn resolves_specific_host_with_defaults_from_wildcard() {
        let blocks = parse_ssh_config(SAMPLE);
        let p = resolve("web", &blocks);
        assert_eq!(p.host_name, "web1.example.com");
        assert_eq!(p.port, 2222);
        assert_eq!(p.user.as_deref(), Some("deploy"));
        // IdentityFile from the specific block AND the `Host *` default.
        assert_eq!(p.identity_files, vec!["~/.ssh/id_web", "~/.ssh/id_default"]);
    }

    #[test]
    fn resolves_proxy_jump_and_defaults() {
        let blocks = parse_ssh_config(SAMPLE);
        let p = resolve("db", &blocks);
        assert_eq!(p.host_name, "10.0.0.5");
        assert_eq!(p.port, 22); // default
        assert_eq!(p.proxy_jump.as_deref(), Some("web"));
        assert_eq!(p.identity_files, vec!["~/.ssh/id_default"]);
    }

    #[test]
    fn unknown_alias_falls_back_to_itself() {
        let blocks = parse_ssh_config(SAMPLE);
        let p = resolve("random-host", &blocks);
        assert_eq!(p.host_name, "random-host");
        assert_eq!(p.port, 22);
        // Only the `Host *` default matches.
        assert_eq!(p.identity_files, vec!["~/.ssh/id_default"]);
    }

    #[test]
    fn wildcard_domain_matches() {
        let blocks = parse_ssh_config(SAMPLE);
        let p = resolve("api.example.com", &blocks);
        assert_eq!(p.user.as_deref(), Some("ubuntu"));
    }

    #[test]
    fn equals_separator_is_accepted() {
        let blocks = parse_ssh_config("Host x\n  Port=2022\n");
        assert_eq!(blocks[0].port, Some(2022));
    }

    #[test]
    fn glob_basics() {
        assert!(glob_matches("*", "anything"));
        assert!(glob_matches("*.example.com", "a.example.com"));
        assert!(!glob_matches("*.example.com", "example.com"));
        assert!(glob_matches("h?st", "host"));
        assert!(!glob_matches("h?st", "haast"));
    }
}
