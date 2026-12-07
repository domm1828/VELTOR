//! The live streaming client for model APIs (plan §4.8.B).
//!
//! Network-facing: this sends real HTTP requests and reads a streaming
//! response, so it is exercised against real providers rather than in CI. Its
//! inputs (request building, SSE decoding, cost, retry) are the pure,
//! unit-tested modules it composes — [`crate::provider`], [`crate::stream`],
//! [`crate::usage`], [`crate::retry`].

use futures_util::StreamExt;

use crate::error::{AgentError, AgentResult};
use crate::provider::{build_chat_request, ChatRequest, ProviderConfig};
use crate::retry::RetryPolicy;
use crate::stream::{decode, StreamEvent};
use crate::usage::{model_prices, SessionUsage};

/// A client over one `reqwest` HTTP client, shared across providers.
pub struct ApiClient {
    http: reqwest::Client,
    retry: RetryPolicy,
}

impl ApiClient {
    /// Build a client with default timeouts and retry policy.
    pub fn new() -> AgentResult<ApiClient> {
        let http = reqwest::Client::builder()
            .user_agent("veltor")
            .build()
            .map_err(|e| AgentError::Http(e.to_string()))?;
        Ok(ApiClient {
            http,
            retry: RetryPolicy::default(),
        })
    }

    /// Stream a chat completion, calling `on_delta` with each chunk of text as
    /// it arrives, and returning the accumulated token/cost usage for the call.
    ///
    /// Retries the initial request on transient failures (429/5xx, connection
    /// errors) with exponential backoff; a 4xx (other than 429) is returned at
    /// once. Mid-stream failures are not retried (the partial text already
    /// reached `on_delta`).
    pub async fn stream_chat<F>(
        &self,
        config: &ProviderConfig,
        request: &ChatRequest,
        api_key: &str,
        mut on_delta: F,
    ) -> AgentResult<SessionUsage>
    where
        F: FnMut(&str),
    {
        let spec = build_chat_request(config, request, api_key);
        let prices = model_prices(config.kind, &config.model);
        let mut usage = SessionUsage::new();

        let mut attempt = 0u32;
        let response = loop {
            match self.send(&spec).await {
                Ok(resp) => break resp,
                Err(e) => {
                    let retriable = matches!(
                        &e,
                        AgentError::Api { status, .. } if RetryPolicy::is_retriable_status(*status)
                    ) || matches!(&e, AgentError::Http(_));
                    attempt += 1;
                    match (retriable, self.retry.delay_for(attempt)) {
                        (true, Some(delay)) => tokio::time::sleep(delay).await,
                        _ => return Err(e),
                    }
                }
            }
        };

        // Read the SSE byte stream, decoding complete events as they arrive.
        let mut buffer = String::new();
        let mut bytes = response.bytes_stream();
        while let Some(next) = bytes.next().await {
            let chunk = next.map_err(|e| AgentError::Http(e.to_string()))?;
            buffer.push_str(&String::from_utf8_lossy(&chunk));
            // Process whole events (terminated by a blank line); keep any tail.
            while let Some(idx) = buffer.find("\n\n") {
                let event_text: String = buffer.drain(..idx + 2).collect();
                for event in decode(config.kind, &event_text) {
                    match event {
                        StreamEvent::Delta(text) => on_delta(&text),
                        StreamEvent::Usage(u) => usage.add(u, prices),
                        StreamEvent::Done => return Ok(usage),
                    }
                }
            }
        }
        // Flush any trailing event without a final blank line.
        if !buffer.trim().is_empty() {
            for event in decode(config.kind, &buffer) {
                match event {
                    StreamEvent::Delta(text) => on_delta(&text),
                    StreamEvent::Usage(u) => usage.add(u, prices),
                    StreamEvent::Done => break,
                }
            }
        }
        Ok(usage)
    }

    /// Send the request once, mapping a non-success status to an `Api` error.
    async fn send(
        &self,
        spec: &crate::provider::HttpRequestSpec,
    ) -> AgentResult<reqwest::Response> {
        let mut builder = self.http.post(&spec.url).body(spec.body.clone());
        for (k, v) in &spec.headers {
            builder = builder.header(k, v);
        }
        let response = builder
            .send()
            .await
            .map_err(|e| AgentError::Http(e.to_string()))?;
        let status = response.status();
        if status.is_success() {
            Ok(response)
        } else {
            let code = status.as_u16();
            let message = response.text().await.unwrap_or_else(|_| status.to_string());
            Err(AgentError::Api {
                status: code,
                message,
            })
        }
    }
}
