//! Server-sent-events decoding for streaming responses (plan §4.8.B).
//!
//! All three providers stream as SSE: `data: {json}` lines, events separated by
//! blank lines, OpenAI ending with `data: [DONE]`. This module turns a chunk of
//! bytes into content deltas and, when present, a final token count — per
//! provider, as pure functions exercised with recorded samples (no network).

use serde::Deserialize;

use crate::provider::ProviderKind;
use crate::usage::TokenUsage;

/// One decoded piece of a streaming response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    /// A chunk of generated text to append.
    Delta(String),
    /// Token usage, if the provider reported it (usually on the final event).
    Usage(TokenUsage),
    /// The stream is finished.
    Done,
}

/// Extract the `data:` payloads from an SSE text chunk, in order, skipping
/// comments and blank lines. Does not interpret them.
pub fn sse_payloads(chunk: &str) -> Vec<&str> {
    chunk
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(|rest| rest.trim())
        .filter(|p| !p.is_empty())
        .collect()
}

/// Decode a chunk of SSE bytes into events for `kind`.
pub fn decode(kind: ProviderKind, chunk: &str) -> Vec<StreamEvent> {
    let mut events = Vec::new();
    for payload in sse_payloads(chunk) {
        if payload == "[DONE]" {
            events.push(StreamEvent::Done);
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(payload) else {
            continue; // ignore anything that is not JSON
        };
        if let Some(delta) = extract_delta(kind, &value) {
            if !delta.is_empty() {
                events.push(StreamEvent::Delta(delta));
            }
        }
        if let Some(usage) = extract_usage(kind, &value) {
            events.push(StreamEvent::Usage(usage));
        }
    }
    events
}

/// Pull the incremental text from one decoded JSON event for `kind`.
fn extract_delta(kind: ProviderKind, v: &serde_json::Value) -> Option<String> {
    match kind {
        ProviderKind::OpenAi | ProviderKind::OpenAiCompatible | ProviderKind::Local => v["choices"]
            [0]["delta"]["content"]
            .as_str()
            .map(str::to_owned),
        ProviderKind::Anthropic => {
            // content_block_delta events carry {delta:{type:text_delta,text}}.
            v["delta"]["text"].as_str().map(str::to_owned)
        }
        ProviderKind::Gemini => v["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .map(str::to_owned),
    }
}

/// Pull token usage from one decoded JSON event for `kind`, if present.
fn extract_usage(kind: ProviderKind, v: &serde_json::Value) -> Option<TokenUsage> {
    match kind {
        ProviderKind::OpenAi | ProviderKind::OpenAiCompatible | ProviderKind::Local => {
            let u = &v["usage"];
            let prompt = u["prompt_tokens"].as_u64()?;
            let completion = u["completion_tokens"].as_u64().unwrap_or(0);
            Some(TokenUsage::new(prompt, completion))
        }
        ProviderKind::Anthropic => {
            // message_start carries input_tokens; message_delta carries
            // output_tokens under `usage`.
            let u = &v["usage"];
            let input = u["input_tokens"].as_u64();
            let output = u["output_tokens"].as_u64();
            match (input, output) {
                (None, None) => None,
                _ => Some(TokenUsage::new(input.unwrap_or(0), output.unwrap_or(0))),
            }
        }
        ProviderKind::Gemini => {
            let u = &v["usageMetadata"];
            let prompt = u["promptTokenCount"].as_u64()?;
            let completion = u["candidatesTokenCount"].as_u64().unwrap_or(0);
            Some(TokenUsage::new(prompt, completion))
        }
    }
}

/// A non-streaming error body shape some providers return, surfaced so the live
/// client can report a useful message instead of raw JSON.
#[derive(Debug, Deserialize)]
pub struct ApiErrorBody {
    pub error: Option<ApiErrorDetail>,
}

#[derive(Debug, Deserialize)]
pub struct ApiErrorDetail {
    pub message: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_data_payloads_and_done() {
        let chunk = "data: {\"a\":1}\n\ndata: [DONE]\n\n: comment\n";
        assert_eq!(sse_payloads(chunk), vec!["{\"a\":1}", "[DONE]"]);
    }

    #[test]
    fn openai_delta_and_usage() {
        let chunk = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"lo\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{}}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":2}}\n\n",
            "data: [DONE]\n\n"
        );
        let events = decode(ProviderKind::OpenAi, chunk);
        let text: String = events
            .iter()
            .filter_map(|e| match e {
                StreamEvent::Delta(d) => Some(d.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "Hello");
        assert!(events.contains(&StreamEvent::Usage(TokenUsage::new(10, 2))));
        assert!(events.contains(&StreamEvent::Done));
    }

    #[test]
    fn anthropic_text_delta_and_output_tokens() {
        let chunk = concat!(
            "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi\"}}\n\n",
            "data: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":5}}\n\n"
        );
        let events = decode(ProviderKind::Anthropic, chunk);
        assert!(events.contains(&StreamEvent::Delta("Hi".to_owned())));
        assert!(events.contains(&StreamEvent::Usage(TokenUsage::new(0, 5))));
    }

    #[test]
    fn gemini_text_and_usage_metadata() {
        let chunk = concat!(
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Yo\"}]}}]}\n\n",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"!\"}]}}],\"usageMetadata\":{\"promptTokenCount\":7,\"candidatesTokenCount\":3}}\n\n"
        );
        let events = decode(ProviderKind::Gemini, chunk);
        let text: String = events
            .iter()
            .filter_map(|e| match e {
                StreamEvent::Delta(d) => Some(d.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "Yo!");
        assert!(events.contains(&StreamEvent::Usage(TokenUsage::new(7, 3))));
    }

    #[test]
    fn malformed_json_is_ignored_not_fatal() {
        let chunk = "data: not json\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n";
        let events = decode(ProviderKind::OpenAi, chunk);
        assert_eq!(events, vec![StreamEvent::Delta("ok".to_owned())]);
    }
}
