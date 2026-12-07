//! Model Context Protocol client and per-tool permissioning.
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! MCP (plan §4.10) is a module **independent of the AI provider**: it connects
//! to declared MCP servers, lists their tools, and calls them under per-tool
//! permissions, recording every call. Because an MCP server runs the user's
//! code, each server must be declared explicitly and VELTOR never starts one
//! that came from a repository without confirmation.
//!
//! - [`protocol`]: JSON-RPC framing and request/response shaping (pure).
//! - [`server`]: server declarations and the trust rule (pure).
//! - [`permissions`]: per-tool permissions and the call log (pure).
//! - [`client`]: the live stdio client (exercised against real servers).

pub mod client;
pub mod error;
pub mod permissions;
pub mod protocol;
pub mod server;

pub use client::McpClient;
pub use error::{McpError, McpResult};
pub use permissions::{CallLog, CallRecord, ToolPermission, ToolPermissions};
pub use protocol::{
    drain_messages, encode_message, parse_tools_list, response_error, ToolDef, PROTOCOL_VERSION,
};
pub use server::{ServerConfig, ServerSource, StartRefused};

/// Crate name, exposed for diagnostics and smoke tests.
pub const CRATE_NAME: &str = "veltor-mcp";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "veltor-mcp");
    }
}
