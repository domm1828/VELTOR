//! CLI-agent management and model-API providers, approvals and checkpoints.
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! The AI engine (plan §4.8) has two integration styles that share the panel
//! and approval queue:
//!
//! - **CLI agents** (`adapter`, `session`): run tools the user installed
//!   (Claude Code, Codex, Gemini, or a custom profile) as independent
//!   processes, keeping each tool's own behaviour. VELTOR does not assume a
//!   shared protocol between agents.
//! - **Supervision** (`panel`, `approval`): one panel over every agent (local
//!   and remote) with its state, directory and reported usage, and one unified
//!   queue for every agent's permission requests — approve, reject or approve
//!   once, with immediate cancellation.
//! - **API providers** (`provider`, `stream`, `usage`, `credentials`, `retry`,
//!   `client`): one interface over OpenAI, Anthropic, Gemini and
//!   OpenAI-compatible/local servers, with streaming, keys in the OS keyring
//!   (never in config), per-session token/cost accounting, and capped retries.
//! - **Change control** (`diff`, `checkpoint`): review a proposed diff by file
//!   or by hunk, take a checkpoint before applying so the whole change reverts
//!   in one action, and refuse writes outside the workspace.
//!
//! Network/process-facing code (spawning agents, live model APIs) is exercised
//! against real tools and servers rather than in CI; its pure logic — adapters,
//! the session state machine — is unit-tested here.

pub mod adapter;
pub mod approval;
pub mod checkpoint;
pub mod client;
pub mod credentials;
pub mod diff;
pub mod error;
pub mod panel;
pub mod provider;
pub mod retry;
pub mod session;
pub mod stream;
pub mod usage;

pub use adapter::{detect_with, program_on_path, AgentAdapter, AgentKind};
pub use approval::{
    AgentAction, ApprovalDecision, ApprovalQueue, ApprovalRequest, Resolution, Risk, Submit,
};
pub use checkpoint::{
    choose_checkpoint, guard_write, is_within_workspace, Checkpoint, CheckpointKind, RevertPlan,
};
pub use client::ApiClient;
pub use credentials::{api_key, delete_api_key, has_api_key, store_api_key};
pub use diff::{DiffReview, FileDiff, Hunk};
pub use error::{AgentError, AgentResult};
pub use panel::{AgentPanel, AgentUsage, PanelEntry};
pub use provider::{
    build_chat_request, ChatMessage, ChatRequest, HttpRequestSpec, ProviderConfig, ProviderKind,
    Role,
};
pub use retry::RetryPolicy;
pub use session::{AgentProcess, AgentSession, AgentStatus, SessionId, SessionLocation};
pub use stream::{decode, sse_payloads, StreamEvent};
pub use usage::{model_prices, ModelPrices, SessionUsage, TokenUsage};

/// Crate name, exposed for diagnostics and smoke tests.
pub const CRATE_NAME: &str = "veltor-ai";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "veltor-ai");
    }
}
