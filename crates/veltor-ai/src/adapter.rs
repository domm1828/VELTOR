//! CLI-agent adapters (plan §4.8.A).
//!
//! VELTOR runs agents the user already installed as independent processes and
//! **keeps each tool's own behaviour** — it does not assume a shared protocol.
//! An adapter is just the recipe for launching one agent: which program to run
//! and the base arguments it needs. Built-in adapters cover Claude Code, the
//! OpenAI Codex CLI and the Gemini CLI; any other agent is described with a
//! [`AgentAdapter::custom`] profile.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Which agent an adapter drives. `Custom` is any other CLI agent described by a
/// user profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentKind {
    ClaudeCode,
    Codex,
    Gemini,
    Custom,
}

impl AgentKind {
    /// A short, stable identifier for logs and config.
    pub fn id(self) -> &'static str {
        match self {
            AgentKind::ClaudeCode => "claude-code",
            AgentKind::Codex => "codex",
            AgentKind::Gemini => "gemini",
            AgentKind::Custom => "custom",
        }
    }
}

/// How to launch one CLI agent: a display name, the program to run, and the
/// base arguments that always precede any per-session arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentAdapter {
    pub kind: AgentKind,
    pub name: String,
    /// The program to execute, e.g. `claude`. Resolved on `PATH` unless it is an
    /// absolute path.
    pub program: String,
    /// Arguments always passed before per-session arguments.
    pub base_args: Vec<String>,
}

impl AgentAdapter {
    /// The Claude Code CLI (`claude`).
    pub fn claude_code() -> AgentAdapter {
        AgentAdapter {
            kind: AgentKind::ClaudeCode,
            name: "Claude Code".to_owned(),
            program: "claude".to_owned(),
            base_args: Vec::new(),
        }
    }

    /// The OpenAI Codex CLI (`codex`).
    pub fn codex() -> AgentAdapter {
        AgentAdapter {
            kind: AgentKind::Codex,
            name: "Codex".to_owned(),
            program: "codex".to_owned(),
            base_args: Vec::new(),
        }
    }

    /// The Gemini CLI (`gemini`).
    pub fn gemini() -> AgentAdapter {
        AgentAdapter {
            kind: AgentKind::Gemini,
            name: "Gemini".to_owned(),
            program: "gemini".to_owned(),
            base_args: Vec::new(),
        }
    }

    /// A custom adapter for any other CLI agent.
    pub fn custom(
        name: impl Into<String>,
        program: impl Into<String>,
        base_args: Vec<String>,
    ) -> AgentAdapter {
        AgentAdapter {
            kind: AgentKind::Custom,
            name: name.into(),
            program: program.into(),
            base_args,
        }
    }

    /// The built-in adapters, one per supported agent.
    pub fn builtins() -> Vec<AgentAdapter> {
        vec![
            AgentAdapter::claude_code(),
            AgentAdapter::codex(),
            AgentAdapter::gemini(),
        ]
    }

    /// The full argument vector for a session: base arguments followed by the
    /// per-session `extra` arguments, keeping each agent's own CLI untouched.
    pub fn args_for(&self, extra: &[String]) -> Vec<String> {
        let mut args = self.base_args.clone();
        args.extend_from_slice(extra);
        args
    }

    /// Whether this adapter's program is available, using the given lookup
    /// function to decide if a bare program name resolves on `PATH`. An absolute
    /// or relative path with a separator is checked as a path instead.
    ///
    /// Kept lookup-injectable so detection is unit-testable without touching the
    /// real environment; [`AgentAdapter::is_installed`] wires in the real
    /// `PATH`.
    pub fn is_installed_with(&self, on_path: impl Fn(&str) -> bool) -> bool {
        if looks_like_path(&self.program) {
            PathBuf::from(&self.program).is_file()
        } else {
            on_path(&self.program)
        }
    }

    /// Whether this adapter's program resolves on the real `PATH`.
    pub fn is_installed(&self) -> bool {
        self.is_installed_with(|p| program_on_path(p).is_some())
    }
}

/// Whether `program` is a path (has a separator) rather than a bare name to
/// resolve on `PATH`.
fn looks_like_path(program: &str) -> bool {
    program.contains('/') || program.contains('\\')
}

/// Resolve a bare program name on `PATH`, honouring `PATHEXT` on Windows so
/// `claude` finds `claude.cmd`/`claude.exe`. Returns the first match.
pub fn program_on_path(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let exts = executable_extensions();
    for dir in std::env::split_paths(&path) {
        for ext in &exts {
            let candidate = if ext.is_empty() {
                dir.join(program)
            } else {
                dir.join(format!("{program}{ext}"))
            };
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Extensions to try when resolving a program name. On Windows this is `PATHEXT`
/// (plus an empty string, so an extension-less match still works); elsewhere it
/// is just the empty string.
fn executable_extensions() -> Vec<String> {
    if cfg!(windows) {
        let mut exts = vec![String::new()];
        if let Some(pathext) = std::env::var_os("PATHEXT") {
            if let Some(s) = pathext.to_str() {
                for e in s.split(';').filter(|e| !e.is_empty()) {
                    // PATHEXT entries include the leading dot, e.g. ".CMD".
                    exts.push(e.to_ascii_lowercase());
                }
            }
        } else {
            for e in [".exe", ".cmd", ".bat", ".com"] {
                exts.push(e.to_owned());
            }
        }
        exts
    } else {
        vec![String::new()]
    }
}

/// Detect which of the built-in adapters are installed, using `on_path`.
pub fn detect_with(on_path: impl Fn(&str) -> bool + Copy) -> Vec<(AgentAdapter, bool)> {
    AgentAdapter::builtins()
        .into_iter()
        .map(|a| {
            let installed = a.is_installed_with(on_path);
            (a, installed)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_cover_the_three_agents() {
        let kinds: Vec<_> = AgentAdapter::builtins().iter().map(|a| a.kind).collect();
        assert_eq!(
            kinds,
            vec![AgentKind::ClaudeCode, AgentKind::Codex, AgentKind::Gemini]
        );
    }

    #[test]
    fn args_put_base_before_extra() {
        let a = AgentAdapter::custom("X", "xcli", vec!["--json".to_owned()]);
        assert_eq!(
            a.args_for(&["run".to_owned(), "task".to_owned()]),
            vec!["--json", "run", "task"]
        );
    }

    #[test]
    fn detection_uses_injected_lookup() {
        // Only "codex" is "installed" in this fake environment.
        let on_path = |p: &str| p == "codex";
        let detected = detect_with(on_path);
        for (adapter, installed) in detected {
            match adapter.kind {
                AgentKind::Codex => assert!(installed, "codex should be detected"),
                _ => assert!(!installed, "{} should not be detected", adapter.name),
            }
        }
    }

    #[test]
    fn missing_agent_is_reported_not_panicked() {
        // A bare name that resolves nowhere is simply "not installed".
        let adapter = AgentAdapter::claude_code();
        assert!(!adapter.is_installed_with(|_| false));
    }

    #[test]
    fn program_with_separator_is_treated_as_a_path() {
        // A path that does not exist is not installed, and the PATH lookup is
        // never consulted for it.
        let adapter = AgentAdapter::custom("X", "/no/such/agent-binary", vec![]);
        assert!(!adapter.is_installed_with(|_| panic!("PATH lookup must not run")));
    }
}
