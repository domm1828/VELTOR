//! The `veltor doctor` diagnostics framework (plan §4.1, §8).
//!
//! The core owns the result types, the aggregated [`Report`] and the checks
//! that only need the environment (SSH agent, CLI agents, terminal). Checks
//! that touch other crates (PTY, Git, keyring) are assembled by the composition
//! root `veltor-cli`, which may depend on those crates; the core may not
//! (ADR 0004).

use std::path::PathBuf;

/// The severity of a single check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckStatus {
    /// Everything is fine.
    Ok,
    /// Usable, but something is degraded or optional-and-absent.
    Warn,
    /// A required capability is missing or broken.
    Fail,
}

impl CheckStatus {
    fn severity(self) -> u8 {
        match self {
            CheckStatus::Ok => 0,
            CheckStatus::Warn => 1,
            CheckStatus::Fail => 2,
        }
    }

    /// A short uppercase label for display.
    pub fn label(self) -> &'static str {
        match self {
            CheckStatus::Ok => "OK",
            CheckStatus::Warn => "WARN",
            CheckStatus::Fail => "FAIL",
        }
    }
}

/// The outcome of one diagnostic check.
#[derive(Debug, Clone)]
pub struct CheckResult {
    /// Name of the thing checked (e.g. `keyring`).
    pub name: String,
    /// Its status.
    pub status: CheckStatus,
    /// A human-readable detail line.
    pub detail: String,
}

impl CheckResult {
    /// A passing result.
    pub fn ok(name: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::new(name, CheckStatus::Ok, detail)
    }
    /// A degraded / optional-missing result.
    pub fn warn(name: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::new(name, CheckStatus::Warn, detail)
    }
    /// A failing result.
    pub fn fail(name: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::new(name, CheckStatus::Fail, detail)
    }
    fn new(name: impl Into<String>, status: CheckStatus, detail: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status,
            detail: detail.into(),
        }
    }
}

/// A collection of check results with an aggregate verdict.
#[derive(Debug, Default)]
pub struct Report {
    /// The individual results, in the order they were added.
    pub results: Vec<CheckResult>,
}

impl Report {
    /// An empty report.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a result.
    pub fn push(&mut self, result: CheckResult) {
        self.results.push(result);
    }

    /// The worst status across all results (`Ok` if empty).
    pub fn worst(&self) -> CheckStatus {
        self.results
            .iter()
            .map(|r| r.status)
            .max_by_key(|s| s.severity())
            .unwrap_or(CheckStatus::Ok)
    }

    /// Whether any check failed.
    pub fn has_failures(&self) -> bool {
        self.worst() == CheckStatus::Fail
    }

    /// Process exit code: `0` when nothing failed, `1` otherwise. Warnings do
    /// not fail the command.
    pub fn exit_code(&self) -> i32 {
        if self.has_failures() {
            1
        } else {
            0
        }
    }
}

/// Check whether an SSH agent appears to be available.
pub fn check_ssh_agent() -> CheckResult {
    if let Some(sock) = std::env::var_os("SSH_AUTH_SOCK") {
        if !sock.is_empty() {
            return CheckResult::ok(
                "ssh-agent",
                format!("SSH_AUTH_SOCK={}", sock.to_string_lossy()),
            );
        }
    }
    if cfg!(windows) && PathBuf::from(r"\\.\pipe\openssh-ssh-agent").exists() {
        return CheckResult::ok("ssh-agent", "OpenSSH agent pipe present");
    }
    CheckResult::warn(
        "ssh-agent",
        "no SSH agent detected (key-based auth will prompt)",
    )
}

/// Known AI/CLI agent binaries VELTOR can delegate to (plan §4.9).
const KNOWN_CLI_AGENTS: &[&str] = &["claude", "gemini", "ollama", "aider", "cursor"];

/// Check which known CLI agents are on `PATH`.
pub fn check_cli_agents() -> CheckResult {
    let found = find_on_path(KNOWN_CLI_AGENTS);
    if found.is_empty() {
        CheckResult::warn("cli-agents", "no known CLI agents found on PATH")
    } else {
        CheckResult::ok("cli-agents", format!("found: {}", found.join(", ")))
    }
}

/// Check that the terminal looks capable enough for the TUI.
pub fn check_terminal() -> CheckResult {
    match std::env::var("TERM") {
        Ok(term) if term == "dumb" => CheckResult::fail("terminal", "TERM=dumb is not supported"),
        Ok(term) if !term.is_empty() => CheckResult::ok("terminal", format!("TERM={term}")),
        _ if cfg!(windows) => CheckResult::ok("terminal", "Windows console (ConPTY) assumed"),
        _ => CheckResult::warn("terminal", "TERM is not set"),
    }
}

/// Minimal `which`: for each name, the first matching executable on `PATH`.
fn find_on_path(names: &[&str]) -> Vec<String> {
    let path = match std::env::var_os("PATH") {
        Some(p) => p,
        None => return Vec::new(),
    };
    let exts: &[&str] = if cfg!(windows) {
        &["", "exe", "cmd", "bat"]
    } else {
        &[""]
    };

    let mut found = Vec::new();
    for name in names {
        for dir in std::env::split_paths(&path) {
            let hit = exts.iter().any(|ext| {
                let candidate = if ext.is_empty() {
                    dir.join(name)
                } else {
                    dir.join(format!("{name}.{ext}"))
                };
                candidate.is_file()
            });
            if hit {
                found.push((*name).to_owned());
                break;
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worst_and_exit_code() {
        let mut r = Report::new();
        assert_eq!(r.worst(), CheckStatus::Ok);
        assert_eq!(r.exit_code(), 0);

        r.push(CheckResult::ok("a", "fine"));
        r.push(CheckResult::warn("b", "meh"));
        assert_eq!(r.worst(), CheckStatus::Warn);
        assert_eq!(r.exit_code(), 0); // warnings do not fail

        r.push(CheckResult::fail("c", "broken"));
        assert_eq!(r.worst(), CheckStatus::Fail);
        assert!(r.has_failures());
        assert_eq!(r.exit_code(), 1);
    }

    #[test]
    fn env_checks_never_panic() {
        // They must always return a result regardless of the environment.
        let _ = check_ssh_agent();
        let _ = check_cli_agents();
        let _ = check_terminal();
    }

    #[test]
    fn status_labels() {
        assert_eq!(CheckStatus::Ok.label(), "OK");
        assert_eq!(CheckStatus::Warn.label(), "WARN");
        assert_eq!(CheckStatus::Fail.label(), "FAIL");
    }
}
