//! JSON-RPC 2.0 framing for the MCP stdio transport (plan §4.10).
//!
//! MCP over stdio is newline-delimited JSON-RPC: one message per line, no
//! embedded newlines. This module builds the requests VELTOR sends
//! (`initialize`, `tools/list`, `tools/call`), frames and splits messages, and
//! parses the results — all pure and unit-tested. The live client in
//! [`crate::client`] moves the bytes.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The MCP protocol version VELTOR advertises in `initialize`.
pub const PROTOCOL_VERSION: &str = "2024-11-05";

/// Build an `initialize` request with the given id.
pub fn initialize_request(id: u64) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "initialize",
        "params": {
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "veltor", "version": env!("CARGO_PKG_VERSION") }
        }
    })
}

/// Build a `tools/list` request.
pub fn tools_list_request(id: u64) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/list",
        "params": {}
    })
}

/// Build a `tools/call` request for `name` with `arguments`.
pub fn tools_call_request(id: u64, name: &str, arguments: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": { "name": name, "arguments": arguments }
    })
}

/// Encode a JSON-RPC message for the stdio transport: compact JSON plus a
/// trailing newline (the message delimiter).
pub fn encode_message(value: &Value) -> String {
    format!("{value}\n")
}

/// Drain every complete newline-terminated message from `buffer`, parsing each
/// into JSON and leaving any partial trailing message in `buffer`. Lines that
/// are blank or not valid JSON are skipped (robust against server noise).
pub fn drain_messages(buffer: &mut String) -> Vec<Value> {
    let mut messages = Vec::new();
    while let Some(nl) = buffer.find('\n') {
        let line: String = buffer.drain(..=nl).collect();
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            messages.push(value);
        }
    }
    messages
}

/// A tool a server exposes, from a `tools/list` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDef {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// The JSON Schema for the tool's input, kept as raw JSON.
    #[serde(rename = "inputSchema", default)]
    pub input_schema: Value,
}

/// Parse the `result.tools` array of a `tools/list` response.
pub fn parse_tools_list(response: &Value) -> Vec<ToolDef> {
    response["result"]["tools"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|t| serde_json::from_value(t.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// Whether a JSON-RPC response carries an error, and its message.
pub fn response_error(response: &Value) -> Option<String> {
    let err = response.get("error")?;
    let message = err["message"].as_str().unwrap_or("unknown error");
    let code = err["code"].as_i64().unwrap_or(0);
    Some(format!("{message} (code {code})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_has_version_and_client_info() {
        let req = initialize_request(1);
        assert_eq!(req["method"], "initialize");
        assert_eq!(req["params"]["protocolVersion"], PROTOCOL_VERSION);
        assert_eq!(req["params"]["clientInfo"]["name"], "veltor");
    }

    #[test]
    fn tools_call_carries_name_and_arguments() {
        let req = tools_call_request(7, "search", json!({ "q": "rust" }));
        assert_eq!(req["id"], 7);
        assert_eq!(req["params"]["name"], "search");
        assert_eq!(req["params"]["arguments"]["q"], "rust");
    }

    #[test]
    fn encode_appends_single_newline() {
        let s = encode_message(&json!({ "a": 1 }));
        assert!(s.ends_with('\n'));
        assert_eq!(s.matches('\n').count(), 1);
    }

    #[test]
    fn drain_splits_complete_messages_and_keeps_remainder() {
        let mut buf = String::from("{\"id\":1}\n{\"id\":2}\n{\"id\":3");
        let msgs = drain_messages(&mut buf);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0]["id"], 1);
        assert_eq!(msgs[1]["id"], 2);
        // The partial third message stays buffered.
        assert_eq!(buf, "{\"id\":3");
    }

    #[test]
    fn drain_skips_blank_and_invalid_lines() {
        let mut buf = String::from("\nnot json\n{\"ok\":true}\n");
        let msgs = drain_messages(&mut buf);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0]["ok"], true);
    }

    #[test]
    fn parses_tools_list() {
        let resp = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "result": {
                "tools": [
                    { "name": "read_file", "description": "Read a file",
                      "inputSchema": { "type": "object" } },
                    { "name": "write_file" }
                ]
            }
        });
        let tools = parse_tools_list(&resp);
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].name, "read_file");
        assert_eq!(tools[0].description, "Read a file");
        assert_eq!(tools[1].name, "write_file");
        assert_eq!(tools[1].description, ""); // defaulted
    }

    #[test]
    fn detects_response_error() {
        let resp = json!({
            "jsonrpc": "2.0", "id": 1,
            "error": { "code": -32601, "message": "Method not found" }
        });
        assert_eq!(
            response_error(&resp),
            Some("Method not found (code -32601)".to_owned())
        );
        assert_eq!(response_error(&json!({ "result": {} })), None);
    }
}
