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
//!
//! Network/process-facing code (spawning agents, live model APIs) is exercised
//! against real tools and servers rather than in CI; its pure logic — adapters,
//! the session state machine — is unit-tested here.

pub mod adapter;
pub mod approval;
pub mod error;
pub mod panel;
pub mod session;

pub use adapter::{detect_with, program_on_path, AgentAdapter, AgentKind};
pub use approval::{
    AgentAction, ApprovalDecision, ApprovalQueue, ApprovalRequest, Resolution, Risk, Submit,
};
pub use error::{AgentError, AgentResult};
pub use panel::{AgentPanel, AgentUsage, PanelEntry};
pub use session::{AgentProcess, AgentSession, AgentStatus, SessionId, SessionLocation};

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
