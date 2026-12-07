//! The unified approval queue (plan §4.8, §4.13).
//!
//! Every agent's permission requests land in one queue. Each entry names the
//! agent, the command or file it wants to touch, and an estimated risk. The
//! user can approve, reject, or approve just this once; approving (not
//! once-only) remembers the grant so the same action from the same agent is not
//! asked again. The queue is pure and fully unit-tested; it is what the panel's
//! approval view drives.

use crate::session::SessionId;

/// What an agent is asking permission to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentAction {
    /// Run a shell command.
    RunCommand(String),
    /// Write (create or modify) a file at this path.
    WriteFile(String),
    /// Anything else, described in free text.
    Other(String),
}

impl AgentAction {
    /// A short description for the queue row.
    pub fn describe(&self) -> String {
        match self {
            AgentAction::RunCommand(c) => format!("run: {c}"),
            AgentAction::WriteFile(p) => format!("write: {p}"),
            AgentAction::Other(d) => d.clone(),
        }
    }

    /// A stable key identifying the kind of action, used to remember grants so
    /// an identical request from the same agent is auto-approved.
    fn grant_key(&self) -> String {
        match self {
            AgentAction::RunCommand(c) => format!("run:{c}"),
            AgentAction::WriteFile(p) => format!("write:{p}"),
            AgentAction::Other(d) => format!("other:{d}"),
        }
    }
}

/// How risky an action looks, for the operator to weigh at a glance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Risk {
    Low,
    Medium,
    High,
}

/// The operator's decision on a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalDecision {
    /// Allow, and remember the grant for identical future requests.
    Approve,
    /// Allow only this one request; ask again next time.
    ApproveOnce,
    /// Deny.
    Reject,
}

/// A monotonically-assigned request id.
pub type RequestId = u64;

/// One pending permission request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRequest {
    pub id: RequestId,
    pub agent_id: SessionId,
    pub action: AgentAction,
    pub risk: Risk,
}

/// The outcome of resolving a request, returned so the caller can act on it
/// (let the agent proceed, or tell it no).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// The agent may proceed.
    Allowed,
    /// The agent must not proceed.
    Denied,
}

/// The single queue of permission requests across all agents.
#[derive(Debug, Default)]
pub struct ApprovalQueue {
    next_id: RequestId,
    pending: Vec<ApprovalRequest>,
    /// Remembered `Approve` grants, as `(agent_id, action grant key)`.
    grants: Vec<(SessionId, String)>,
}

impl ApprovalQueue {
    pub fn new() -> ApprovalQueue {
        ApprovalQueue::default()
    }

    /// Submit a request. If the agent already has a remembered grant for this
    /// exact action, it resolves immediately to `Allowed` and is not queued;
    /// `Ok(id)` otherwise means it is now pending for the operator.
    pub fn submit(&mut self, agent_id: SessionId, action: AgentAction, risk: Risk) -> Submit {
        if self.is_granted(agent_id, &action) {
            return Submit::AutoAllowed;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.pending.push(ApprovalRequest {
            id,
            agent_id,
            action,
            risk,
        });
        Submit::Queued(id)
    }

    fn is_granted(&self, agent_id: SessionId, action: &AgentAction) -> bool {
        let key = action.grant_key();
        self.grants.iter().any(|(a, k)| *a == agent_id && *k == key)
    }

    /// All pending requests, in submission order.
    pub fn pending(&self) -> &[ApprovalRequest] {
        &self.pending
    }

    /// Pending requests for one agent.
    pub fn pending_for(&self, agent_id: SessionId) -> impl Iterator<Item = &ApprovalRequest> {
        self.pending.iter().filter(move |r| r.agent_id == agent_id)
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Resolve a pending request. Returns the resolution, or `None` if the id is
    /// not pending. `Approve` also remembers the grant for future identical
    /// requests from the same agent.
    pub fn decide(&mut self, id: RequestId, decision: ApprovalDecision) -> Option<Resolution> {
        let pos = self.pending.iter().position(|r| r.id == id)?;
        let request = self.pending.remove(pos);
        match decision {
            ApprovalDecision::Approve => {
                let key = request.action.grant_key();
                if !self.is_granted(request.agent_id, &request.action) {
                    self.grants.push((request.agent_id, key));
                }
                Some(Resolution::Allowed)
            }
            ApprovalDecision::ApproveOnce => Some(Resolution::Allowed),
            ApprovalDecision::Reject => Some(Resolution::Denied),
        }
    }

    /// Drop all pending requests for an agent (e.g. when it is cancelled), so
    /// the queue never shows orphaned requests. Returns how many were removed.
    pub fn drop_agent(&mut self, agent_id: SessionId) -> usize {
        let before = self.pending.len();
        self.pending.retain(|r| r.agent_id != agent_id);
        before - self.pending.len()
    }
}

/// The result of [`ApprovalQueue::submit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Submit {
    /// Queued for the operator; carries the request id.
    Queued(RequestId),
    /// A remembered grant allowed it immediately; nothing was queued.
    AutoAllowed,
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: SessionId = 1;
    const B: SessionId = 2;

    #[test]
    fn requests_from_all_agents_share_one_queue() {
        let mut q = ApprovalQueue::new();
        q.submit(A, AgentAction::RunCommand("ls".into()), Risk::Low);
        q.submit(B, AgentAction::WriteFile("src/x.rs".into()), Risk::Medium);
        assert_eq!(q.pending_count(), 2);
        assert_eq!(q.pending_for(A).count(), 1);
        assert_eq!(q.pending_for(B).count(), 1);
    }

    #[test]
    fn approve_once_allows_but_does_not_remember() {
        let mut q = ApprovalQueue::new();
        let id = match q.submit(
            A,
            AgentAction::RunCommand("rm -rf build".into()),
            Risk::High,
        ) {
            Submit::Queued(id) => id,
            Submit::AutoAllowed => unreachable!(),
        };
        assert_eq!(
            q.decide(id, ApprovalDecision::ApproveOnce),
            Some(Resolution::Allowed)
        );
        // The same action is asked again next time.
        assert!(matches!(
            q.submit(
                A,
                AgentAction::RunCommand("rm -rf build".into()),
                Risk::High
            ),
            Submit::Queued(_)
        ));
    }

    #[test]
    fn approve_remembers_grant_for_same_agent_and_action() {
        let mut q = ApprovalQueue::new();
        let id = match q.submit(A, AgentAction::RunCommand("cargo build".into()), Risk::Low) {
            Submit::Queued(id) => id,
            Submit::AutoAllowed => unreachable!(),
        };
        assert_eq!(
            q.decide(id, ApprovalDecision::Approve),
            Some(Resolution::Allowed)
        );
        // Same agent + same action is now auto-allowed, not re-queued.
        assert_eq!(
            q.submit(A, AgentAction::RunCommand("cargo build".into()), Risk::Low),
            Submit::AutoAllowed
        );
        // A different agent is still asked.
        assert!(matches!(
            q.submit(B, AgentAction::RunCommand("cargo build".into()), Risk::Low),
            Submit::Queued(_)
        ));
    }

    #[test]
    fn reject_denies_and_removes_from_queue() {
        let mut q = ApprovalQueue::new();
        let id = match q.submit(A, AgentAction::WriteFile("/etc/hosts".into()), Risk::High) {
            Submit::Queued(id) => id,
            Submit::AutoAllowed => unreachable!(),
        };
        assert_eq!(
            q.decide(id, ApprovalDecision::Reject),
            Some(Resolution::Denied)
        );
        assert_eq!(q.pending_count(), 0);
        // Deciding an unknown id yields None.
        assert_eq!(q.decide(id, ApprovalDecision::Approve), None);
    }

    #[test]
    fn cancelling_an_agent_clears_its_pending_requests() {
        let mut q = ApprovalQueue::new();
        q.submit(A, AgentAction::RunCommand("a".into()), Risk::Low);
        q.submit(A, AgentAction::RunCommand("b".into()), Risk::Low);
        q.submit(B, AgentAction::RunCommand("c".into()), Risk::Low);
        assert_eq!(q.drop_agent(A), 2);
        assert_eq!(q.pending_count(), 1);
        assert_eq!(q.pending()[0].agent_id, B);
    }

    #[test]
    fn risk_orders_low_to_high() {
        assert!(Risk::Low < Risk::Medium && Risk::Medium < Risk::High);
    }
}
