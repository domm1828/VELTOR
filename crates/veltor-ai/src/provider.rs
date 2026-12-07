//! API model providers and the common chat request (plan §4.8.B).
//!
//! VELTOR talks to several model APIs through one interface. Each provider
//! shapes the HTTP request differently — endpoint, headers and JSON body — so
//! [`build_chat_request`] turns a provider-agnostic [`ChatRequest`] into a
//! concrete [`HttpRequestSpec`]. This is pure and unit-tested; the live
//! transport that sends it lives in [`crate::client`].

use serde::{Deserialize, Serialize};

/// Which model API a provider speaks. `OpenAiCompatible` and `Local` reuse the
/// OpenAI wire format against a custom `base_url` (open APIs, local servers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderKind {
    OpenAi,
    Anthropic,
    Gemini,
    OpenAiCompatible,
    Local,
}

impl ProviderKind {
    /// A stable id for config, keyring entries and logs.
    pub fn id(self) -> &'static str {
        match self {
            ProviderKind::OpenAi => "openai",
            ProviderKind::Anthropic => "anthropic",
            ProviderKind::Gemini => "gemini",
            ProviderKind::OpenAiCompatible => "openai-compatible",
            ProviderKind::Local => "local",
        }
    }

    /// The default base URL for providers that have a fixed one.
    pub fn default_base_url(self) -> Option<&'static str> {
        match self {
            ProviderKind::OpenAi => Some("https://api.openai.com"),
            ProviderKind::Anthropic => Some("https://api.anthropic.com"),
            ProviderKind::Gemini => Some("https://generativelanguage.googleapis.com"),
            // These are user-supplied.
            ProviderKind::OpenAiCompatible | ProviderKind::Local => None,
        }
    }

    /// Whether this provider uses the OpenAI chat-completions wire format.
    fn is_openai_shaped(self) -> bool {
        matches!(
            self,
            ProviderKind::OpenAi | ProviderKind::OpenAiCompatible | ProviderKind::Local
        )
    }
}

/// A configured provider: which API, where, and which model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub kind: ProviderKind,
    pub base_url: String,
    pub model: String,
}

impl ProviderConfig {
    /// A config using the provider's default base URL. Returns `None` for
    /// providers that have no fixed URL (OpenAI-compatible, local).
    pub fn with_defaults(kind: ProviderKind, model: impl Into<String>) -> Option<ProviderConfig> {
        kind.default_base_url().map(|url| ProviderConfig {
            kind,
            base_url: url.to_owned(),
            model: model.into(),
        })
    }
}

/// A message role in a chat request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
}

impl Role {
    fn as_str(self) -> &'static str {
        match self {
            Role::System => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }
}

/// One chat message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
}

impl ChatMessage {
    pub fn new(role: Role, content: impl Into<String>) -> ChatMessage {
        ChatMessage {
            role,
            content: content.into(),
        }
    }
    pub fn system(content: impl Into<String>) -> ChatMessage {
        ChatMessage::new(Role::System, content)
    }
    pub fn user(content: impl Into<String>) -> ChatMessage {
        ChatMessage::new(Role::User, content)
    }
}

/// A provider-agnostic chat request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatRequest {
    pub messages: Vec<ChatMessage>,
    /// Upper bound on generated tokens (required by Anthropic; optional
    /// elsewhere). Defaults to 1024 when `None` for providers that require it.
    pub max_tokens: Option<u32>,
    pub stream: bool,
}

impl ChatRequest {
    pub fn new(messages: Vec<ChatMessage>) -> ChatRequest {
        ChatRequest {
            messages,
            max_tokens: None,
            stream: true,
        }
    }
}

/// A concrete HTTP request to send to a provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequestSpec {
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// The JSON request body, already serialized.
    pub body: String,
}

/// Build the concrete HTTP request for `config` and `request`, authenticated
/// with `api_key`. Pure: no network, so it is unit-tested per provider.
pub fn build_chat_request(
    config: &ProviderConfig,
    request: &ChatRequest,
    api_key: &str,
) -> HttpRequestSpec {
    let base = config.base_url.trim_end_matches('/');
    if config.kind.is_openai_shaped() {
        openai_request(base, &config.model, request, api_key)
    } else if config.kind == ProviderKind::Anthropic {
        anthropic_request(base, &config.model, request, api_key)
    } else {
        gemini_request(base, &config.model, request, api_key)
    }
}

fn openai_request(
    base: &str,
    model: &str,
    request: &ChatRequest,
    api_key: &str,
) -> HttpRequestSpec {
    let messages: Vec<_> = request
        .messages
        .iter()
        .map(|m| serde_json::json!({ "role": m.role.as_str(), "content": m.content }))
        .collect();
    let mut body = serde_json::json!({
        "model": model,
        "messages": messages,
        "stream": request.stream,
    });
    if let Some(mt) = request.max_tokens {
        body["max_tokens"] = serde_json::json!(mt);
    }
    HttpRequestSpec {
        url: format!("{base}/v1/chat/completions"),
        headers: vec![
            ("Authorization".to_owned(), format!("Bearer {api_key}")),
            ("Content-Type".to_owned(), "application/json".to_owned()),
        ],
        body: body.to_string(),
    }
}

fn anthropic_request(
    base: &str,
    model: &str,
    request: &ChatRequest,
    api_key: &str,
) -> HttpRequestSpec {
    // Anthropic takes `system` as a top-level field, not a message.
    let system: String = request
        .messages
        .iter()
        .filter(|m| m.role == Role::System)
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let messages: Vec<_> = request
        .messages
        .iter()
        .filter(|m| m.role != Role::System)
        .map(|m| serde_json::json!({ "role": m.role.as_str(), "content": m.content }))
        .collect();
    let mut body = serde_json::json!({
        "model": model,
        "messages": messages,
        "max_tokens": request.max_tokens.unwrap_or(1024),
        "stream": request.stream,
    });
    if !system.is_empty() {
        body["system"] = serde_json::json!(system);
    }
    HttpRequestSpec {
        url: format!("{base}/v1/messages"),
        headers: vec![
            ("x-api-key".to_owned(), api_key.to_owned()),
            ("anthropic-version".to_owned(), "2023-06-01".to_owned()),
            ("Content-Type".to_owned(), "application/json".to_owned()),
        ],
        body: body.to_string(),
    }
}

fn gemini_request(
    base: &str,
    model: &str,
    request: &ChatRequest,
    api_key: &str,
) -> HttpRequestSpec {
    let contents: Vec<_> = request
        .messages
        .iter()
        .filter(|m| m.role != Role::System)
        .map(|m| {
            // Gemini uses "model" for the assistant role.
            let role = if m.role == Role::Assistant {
                "model"
            } else {
                "user"
            };
            serde_json::json!({ "role": role, "parts": [{ "text": m.content }] })
        })
        .collect();
    let mut body = serde_json::json!({ "contents": contents });
    let system: String = request
        .messages
        .iter()
        .filter(|m| m.role == Role::System)
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    if !system.is_empty() {
        body["systemInstruction"] = serde_json::json!({ "parts": [{ "text": system }] });
    }
    // The API key goes in the query string; SSE via `alt=sse`.
    let verb = if request.stream {
        "streamGenerateContent?alt=sse"
    } else {
        "generateContent?"
    };
    HttpRequestSpec {
        url: format!("{base}/v1beta/models/{model}:{verb}&key={api_key}"),
        headers: vec![("Content-Type".to_owned(), "application/json".to_owned())],
        body: body.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req() -> ChatRequest {
        ChatRequest::new(vec![
            ChatMessage::system("be brief"),
            ChatMessage::user("hello"),
        ])
    }

    #[test]
    fn openai_request_targets_chat_completions_with_bearer() {
        let cfg = ProviderConfig::with_defaults(ProviderKind::OpenAi, "gpt-4o-mini").unwrap();
        let spec = build_chat_request(&cfg, &req(), "sk-test");
        assert_eq!(spec.url, "https://api.openai.com/v1/chat/completions");
        assert!(spec
            .headers
            .iter()
            .any(|(k, v)| k == "Authorization" && v == "Bearer sk-test"));
        let body: serde_json::Value = serde_json::from_str(&spec.body).unwrap();
        assert_eq!(body["stream"], true);
        // System stays a message in the OpenAI shape.
        assert_eq!(body["messages"][0]["role"], "system");
    }

    #[test]
    fn anthropic_lifts_system_and_sets_version_header() {
        let cfg =
            ProviderConfig::with_defaults(ProviderKind::Anthropic, "claude-3-5-haiku").unwrap();
        let spec = build_chat_request(&cfg, &req(), "ak-test");
        assert_eq!(spec.url, "https://api.anthropic.com/v1/messages");
        assert!(spec
            .headers
            .iter()
            .any(|(k, v)| k == "x-api-key" && v == "ak-test"));
        assert!(spec
            .headers
            .iter()
            .any(|(k, v)| k == "anthropic-version" && v == "2023-06-01"));
        let body: serde_json::Value = serde_json::from_str(&spec.body).unwrap();
        assert_eq!(body["system"], "be brief");
        assert_eq!(body["max_tokens"], 1024); // default supplied
                                              // No system message remains in the messages array.
        assert_eq!(body["messages"].as_array().unwrap().len(), 1);
        assert_eq!(body["messages"][0]["role"], "user");
    }

    #[test]
    fn gemini_puts_key_in_query_and_maps_assistant_to_model() {
        let cfg = ProviderConfig::with_defaults(ProviderKind::Gemini, "gemini-1.5-flash").unwrap();
        let request = ChatRequest::new(vec![
            ChatMessage::user("hi"),
            ChatMessage::new(Role::Assistant, "hello"),
        ]);
        let spec = build_chat_request(&cfg, &request, "gk-test");
        assert!(spec.url.contains(":streamGenerateContent?alt=sse"));
        assert!(spec.url.ends_with("&key=gk-test"));
        let body: serde_json::Value = serde_json::from_str(&spec.body).unwrap();
        assert_eq!(body["contents"][1]["role"], "model");
    }

    #[test]
    fn local_provider_uses_custom_base_url_in_openai_shape() {
        let cfg = ProviderConfig {
            kind: ProviderKind::Local,
            base_url: "http://127.0.0.1:11434/".to_owned(),
            model: "llama3".to_owned(),
        };
        let spec = build_chat_request(&cfg, &req(), "");
        assert_eq!(spec.url, "http://127.0.0.1:11434/v1/chat/completions");
    }
}
