//! MCP server declarations and the trust rule (plan §4.10, §9).
//!
//! An MCP server is a process that runs the user's code, so **every server must
//! be declared explicitly** and VELTOR never starts one that came from a
//! repository without confirmation. This module models a server's declaration
//! and where it came from, and decides when starting it needs confirmation.

use serde::{Deserialize, Serialize};

/// Where a server declaration came from, which decides trust.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerSource {
    /// Declared in the user's own config.
    UserConfig,
    /// Declared in the workspace config the user set up.
    Workspace,
    /// Found in a repository (e.g. a checked-in `.mcp` file). Untrusted until
    /// the user confirms.
    Repository,
}

impl ServerSource {
    /// Whether starting a server from this source needs explicit confirmation.
    /// Repository-sourced servers always do; user/workspace declarations are
    /// trusted because the user set them up.
    pub fn requires_confirmation(self) -> bool {
        matches!(self, ServerSource::Repository)
    }
}

/// A declared MCP server: how to start it and where the declaration came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerConfig {
    pub name: String,
    /// The program to launch (a stdio MCP server).
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub source: ServerSource,
}

impl ServerConfig {
    pub fn new(
        name: impl Into<String>,
        command: impl Into<String>,
        args: Vec<String>,
        source: ServerSource,
    ) -> ServerConfig {
        ServerConfig {
            name: name.into(),
            command: command.into(),
            args,
            source,
        }
    }

    /// Whether this server may be started given whether the user has confirmed.
    /// A repository-sourced server without confirmation is refused.
    pub fn can_start(&self, confirmed: bool) -> Result<(), StartRefused> {
        if self.source.requires_confirmation() && !confirmed {
            Err(StartRefused {
                name: self.name.clone(),
            })
        } else {
            Ok(())
        }
    }
}

/// Returned when a server may not start without explicit confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartRefused {
    pub name: String,
}

impl std::fmt::Display for StartRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "MCP server '{}' comes from a repository and will not start without explicit confirmation",
            self.name
        )
    }
}

impl std::error::Error for StartRefused {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_servers_need_confirmation_others_do_not() {
        assert!(ServerSource::Repository.requires_confirmation());
        assert!(!ServerSource::UserConfig.requires_confirmation());
        assert!(!ServerSource::Workspace.requires_confirmation());
    }

    #[test]
    fn repo_server_refuses_to_start_without_confirmation() {
        let repo = ServerConfig::new(
            "x",
            "node",
            vec!["server.js".into()],
            ServerSource::Repository,
        );
        assert!(repo.can_start(false).is_err());
        assert!(repo.can_start(true).is_ok());
    }

    #[test]
    fn user_server_starts_without_confirmation() {
        let user = ServerConfig::new("fs", "mcp-fs", vec![], ServerSource::UserConfig);
        assert!(user.can_start(false).is_ok());
    }

    #[test]
    fn config_round_trips_through_json() {
        let cfg = ServerConfig::new("db", "mcp-db", vec!["--ro".into()], ServerSource::Workspace);
        let text = serde_json::to_string(&cfg).unwrap();
        let back: ServerConfig = serde_json::from_str(&text).unwrap();
        assert_eq!(cfg, back);
    }
}
