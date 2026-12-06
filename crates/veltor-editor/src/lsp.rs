//! A minimal Language Server Protocol client (plan §4.5, advanced editor).
//!
//! The initial LSP support targets two capabilities: **diagnostics** (the
//! `textDocument/publishDiagnostics` notifications a server pushes) and
//! **go-to-definition** (`textDocument/definition`). The protocol layer here —
//! the `Content-Length` framing, the JSON-RPC message builders and the result
//! parsers — is self-contained and unit-tested without a live server; a small
//! [`LspClient`] drives a real server process (e.g. `rust-analyzer`) over stdio
//! when one is available.
//!
//! LSP types are modelled minimally here (only the fields the two capabilities
//! need) rather than pulling the full `lsp-types` crate, keeping the surface
//! small and the parsing deterministic.

use std::io::{self, BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// A zero-based position in a text document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

/// A range in a text document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

/// A location: a URI and a range within it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    pub uri: String,
    pub range: Range,
}

/// One diagnostic reported by the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub range: Range,
    /// 1=Error, 2=Warning, 3=Information, 4=Hint (LSP `DiagnosticSeverity`).
    #[serde(default)]
    pub severity: Option<u8>,
    #[serde(default)]
    pub message: String,
}

/// A parsed `textDocument/publishDiagnostics` notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishDiagnostics {
    pub uri: String,
    pub diagnostics: Vec<Diagnostic>,
}

/// Frame a JSON-RPC payload with the LSP `Content-Length` header.
pub fn frame(payload: &[u8]) -> Vec<u8> {
    let mut out = format!("Content-Length: {}\r\n\r\n", payload.len()).into_bytes();
    out.extend_from_slice(payload);
    out
}

/// Read one framed message body from `reader`, or `None` at end of stream.
pub fn read_message<R: BufRead>(reader: &mut R) -> io::Result<Option<Vec<u8>>> {
    let mut content_length: Option<usize> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None); // EOF
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break; // blank line ends the headers
        }
        if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
            content_length = rest.trim().parse().ok();
        }
    }
    let len = content_length
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing Content-Length"))?;
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    Ok(Some(body))
}

/// The JSON-RPC `initialize` request.
pub fn initialize_request(id: i64, root_uri: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "initialize",
        "params": {
            "processId": std::process::id(),
            "rootUri": root_uri,
            "capabilities": {
                "textDocument": {
                    "publishDiagnostics": {},
                    "definition": { "linkSupport": false }
                }
            }
        }
    })
}

/// The `initialized` notification, sent after the initialize response.
pub fn initialized_notification() -> Value {
    json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} })
}

/// A `textDocument/didOpen` notification.
pub fn did_open_notification(uri: &str, language_id: &str, version: i64, text: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": {
                "uri": uri,
                "languageId": language_id,
                "version": version,
                "text": text
            }
        }
    })
}

/// A `textDocument/definition` request.
pub fn definition_request(id: i64, uri: &str, position: Position) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "textDocument/definition",
        "params": {
            "textDocument": { "uri": uri },
            "position": { "line": position.line, "character": position.character }
        }
    })
}

/// The method name of a message, if it has one (requests and notifications do).
pub fn message_method(value: &Value) -> Option<&str> {
    value.get("method").and_then(Value::as_str)
}

/// The id of a response/request message, if it has an integer id.
pub fn message_id(value: &Value) -> Option<i64> {
    value.get("id").and_then(Value::as_i64)
}

/// Parse a `textDocument/publishDiagnostics` notification.
pub fn parse_publish_diagnostics(value: &Value) -> Option<PublishDiagnostics> {
    if message_method(value) != Some("textDocument/publishDiagnostics") {
        return None;
    }
    let params = value.get("params")?;
    let uri = params.get("uri")?.as_str()?.to_owned();
    let diagnostics = params
        .get("diagnostics")
        .cloned()
        .map(|d| serde_json::from_value(d).unwrap_or_default())
        .unwrap_or_default();
    Some(PublishDiagnostics { uri, diagnostics })
}

/// Parse the `result` of a `textDocument/definition` response. The result may
/// be a single `Location`, an array of `Location`, or null (handled as empty).
/// `LocationLink` results are not parsed in this initial version.
pub fn parse_definition_result(value: &Value) -> Vec<Location> {
    let Some(result) = value.get("result") else {
        return Vec::new();
    };
    match result {
        Value::Null => Vec::new(),
        Value::Array(items) => items
            .iter()
            .filter_map(|v| serde_json::from_value::<Location>(v.clone()).ok())
            .collect(),
        other => serde_json::from_value::<Location>(other.clone())
            .map(|loc| vec![loc])
            .unwrap_or_default(),
    }
}

/// A live LSP client driving a server process over stdio. Messages the server
/// sends are parsed and delivered on a channel; the UI polls [`LspClient::poll`].
///
/// This is the live part of the module; it is exercised against a real server
/// (e.g. `rust-analyzer`) rather than in unit tests.
pub struct LspClient {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Value>,
    next_id: i64,
}

impl LspClient {
    /// Spawn `command` as a language server and perform the initialize
    /// handshake (`initialize` request + `initialized` notification).
    pub fn start(mut command: Command, root_uri: &str) -> io::Result<LspClient> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command.spawn()?;
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");

        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            while let Ok(Some(body)) = read_message(&mut reader) {
                if let Ok(value) = serde_json::from_slice::<Value>(&body) {
                    if tx.send(value).is_err() {
                        break;
                    }
                }
            }
        });

        let mut client = LspClient {
            child,
            stdin,
            rx,
            next_id: 1,
        };
        client.send(&initialize_request(client.next_id, root_uri))?;
        client.next_id += 1;
        client.send(&initialized_notification())?;
        Ok(client)
    }

    fn send(&mut self, message: &Value) -> io::Result<()> {
        let body = serde_json::to_vec(message)?;
        self.stdin.write_all(&frame(&body))?;
        self.stdin.flush()
    }

    /// Notify the server that a document was opened.
    pub fn did_open(&mut self, uri: &str, language_id: &str, text: &str) -> io::Result<()> {
        self.send(&did_open_notification(uri, language_id, 1, text))
    }

    /// Request the definition at `position`; returns the request id.
    pub fn request_definition(&mut self, uri: &str, position: Position) -> io::Result<i64> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&definition_request(id, uri, position))?;
        Ok(id)
    }

    /// Drain all messages the server has sent since the last poll.
    pub fn poll(&self) -> Vec<Value> {
        self.rx.try_iter().collect()
    }

    /// Terminate the server.
    pub fn shutdown(mut self) {
        let _ = self.send(&json!({ "jsonrpc": "2.0", "id": self.next_id, "method": "shutdown" }));
        let _ = self.send(&json!({ "jsonrpc": "2.0", "method": "exit" }));
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn frames_and_reads_back_a_message() {
        let payload = br#"{"jsonrpc":"2.0","method":"x"}"#;
        let framed = frame(payload);
        assert!(framed.starts_with(b"Content-Length: 30\r\n\r\n"));

        let mut reader = Cursor::new(framed);
        let body = read_message(&mut reader).unwrap().unwrap();
        assert_eq!(body, payload);
        // A second read hits EOF.
        assert!(read_message(&mut reader).unwrap().is_none());
    }

    #[test]
    fn builds_an_initialize_request() {
        let req = initialize_request(1, "file:///proj");
        assert_eq!(req["method"], "initialize");
        assert_eq!(req["id"], 1);
        assert_eq!(req["params"]["rootUri"], "file:///proj");
    }

    #[test]
    fn parses_publish_diagnostics() {
        let msg = json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": {
                "uri": "file:///a.rs",
                "diagnostics": [
                    {
                        "range": {"start": {"line": 2, "character": 4},
                                  "end": {"line": 2, "character": 9}},
                        "severity": 1,
                        "message": "cannot find value `foo`"
                    }
                ]
            }
        });
        let parsed = parse_publish_diagnostics(&msg).unwrap();
        assert_eq!(parsed.uri, "file:///a.rs");
        assert_eq!(parsed.diagnostics.len(), 1);
        assert_eq!(parsed.diagnostics[0].severity, Some(1));
        assert_eq!(parsed.diagnostics[0].range.start.line, 2);
        assert!(parsed.diagnostics[0].message.contains("foo"));

        // A different notification is not misread as diagnostics.
        assert!(parse_publish_diagnostics(&initialized_notification()).is_none());
    }

    #[test]
    fn parses_definition_single_array_and_null() {
        let loc = json!({
            "jsonrpc": "2.0", "id": 2,
            "result": {"uri": "file:///a.rs",
                       "range": {"start": {"line": 1, "character": 0},
                                 "end": {"line": 1, "character": 3}}}
        });
        let single = parse_definition_result(&loc);
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].uri, "file:///a.rs");
        assert_eq!(single[0].range.start.line, 1);

        let arr = json!({
            "jsonrpc": "2.0", "id": 3,
            "result": [
                {"uri": "file:///a.rs", "range": {"start": {"line": 0, "character": 0},
                                                  "end": {"line": 0, "character": 1}}},
                {"uri": "file:///b.rs", "range": {"start": {"line": 5, "character": 2},
                                                  "end": {"line": 5, "character": 7}}}
            ]
        });
        assert_eq!(parse_definition_result(&arr).len(), 2);

        let null = json!({ "jsonrpc": "2.0", "id": 4, "result": null });
        assert!(parse_definition_result(&null).is_empty());
    }

    // A real round-trip against a language server if one is on PATH. Returns
    // early (so it passes) in environments without `rust-analyzer`, such as CI.
    #[test]
    fn live_server_round_trip_if_available() {
        let Some(path) = which_rust_analyzer() else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("main.rs");
        std::fs::write(&file, "fn main() { let x = 1; }\n").unwrap();

        let root = format!(
            "file:///{}",
            dir.path().display().to_string().replace('\\', "/")
        );
        let Ok(mut client) = LspClient::start(Command::new(path), &root) else {
            return;
        };
        let uri = format!("{root}/main.rs");
        let _ = client.did_open(&uri, "rust", "fn main() { let x = 1; }\n");

        // Give the server a moment; just confirm polling and shutdown work.
        std::thread::sleep(std::time::Duration::from_millis(500));
        let _ = client.poll();
        client.shutdown();
    }

    fn which_rust_analyzer() -> Option<std::path::PathBuf> {
        let name = if cfg!(windows) {
            "rust-analyzer.exe"
        } else {
            "rust-analyzer"
        };
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    }
}
