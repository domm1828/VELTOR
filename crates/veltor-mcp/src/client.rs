//! The live MCP stdio client (plan §4.10).
//!
//! Network/process-facing: this spawns a declared server and exchanges
//! newline-delimited JSON-RPC with it, so it is exercised against real servers
//! rather than in CI. Its logic — framing, the trust rule, permissions — is the
//! pure, unit-tested code it composes ([`crate::protocol`], [`crate::server`],
//! [`crate::permissions`]).

use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::error::{McpError, McpResult};
use crate::permissions::{CallLog, ToolPermissions};
use crate::protocol::{
    initialize_request, parse_tools_list, response_error, tools_call_request, tools_list_request,
    ToolDef,
};
use crate::server::ServerConfig;

/// A connection to one running MCP server over stdio.
pub struct McpClient {
    name: String,
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpClient {
    /// Start `config`'s server, enforcing the trust rule: a repository-sourced
    /// server will not start unless `confirmed`.
    pub fn start(config: &ServerConfig, confirmed: bool) -> McpResult<McpClient> {
        config.can_start(confirmed)?;

        let mut child = Command::new(&config.command)
            .args(&config.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    McpError::NotInstalled(config.command.clone())
                } else {
                    McpError::Io(e)
                }
            })?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| McpError::Protocol("server has no stdin".to_owned()))?;
        let stdout = child
            .stdout
            .take()
            .map(BufReader::new)
            .ok_or_else(|| McpError::Protocol("server has no stdout".to_owned()))?;

        Ok(McpClient {
            name: config.name.clone(),
            child,
            stdin,
            stdout,
            next_id: 1,
        })
    }

    fn take_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Send a request and wait for the response with the matching id, skipping
    /// any notifications or unrelated messages the server emits meanwhile.
    async fn request(&mut self, value: serde_json::Value) -> McpResult<serde_json::Value> {
        let id = value["id"].clone();
        let line = crate::protocol::encode_message(&value);
        self.stdin.write_all(line.as_bytes()).await?;
        self.stdin.flush().await?;

        loop {
            let mut buf = String::new();
            let read = self.stdout.read_line(&mut buf).await?;
            if read == 0 {
                return Err(McpError::Protocol(
                    "server closed the connection".to_owned(),
                ));
            }
            let trimmed = buf.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(msg) = serde_json::from_str::<serde_json::Value>(trimmed) else {
                continue;
            };
            if msg.get("id") == Some(&id) {
                if let Some(err) = response_error(&msg) {
                    return Err(McpError::Protocol(err));
                }
                return Ok(msg);
            }
            // Otherwise it's a notification/unrelated message; keep reading.
        }
    }

    /// Perform the MCP `initialize` handshake.
    pub async fn initialize(&mut self) -> McpResult<serde_json::Value> {
        let id = self.take_id();
        self.request(initialize_request(id)).await
    }

    /// List the server's tools.
    pub async fn list_tools(&mut self) -> McpResult<Vec<ToolDef>> {
        let id = self.take_id();
        let resp = self.request(tools_list_request(id)).await?;
        Ok(parse_tools_list(&resp))
    }

    /// Call a tool, enforcing its permission and recording the call. A tool
    /// whose permission forbids the call (given `confirmed`) is refused without
    /// contacting the server.
    pub async fn call_tool(
        &mut self,
        perms: &ToolPermissions,
        log: &mut CallLog,
        tool: &str,
        arguments: serde_json::Value,
        confirmed: bool,
    ) -> McpResult<serde_json::Value> {
        let allowed = perms.may_call(tool, confirmed);
        log.record(&self.name, tool, allowed);
        if !allowed {
            return Err(McpError::Denied(tool.to_owned()));
        }
        let id = self.take_id();
        self.request(tools_call_request(id, tool, arguments)).await
    }

    /// Stop the server process.
    pub async fn stop(&mut self) -> McpResult<()> {
        self.child.kill().await?;
        Ok(())
    }
}
