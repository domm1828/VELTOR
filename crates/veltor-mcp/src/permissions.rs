//! Per-tool permissions and a call log (plan §4.10, §9).
//!
//! Each MCP tool has its own permission, defaulting to **ask** so nothing runs
//! silently. Sensitive operations are confirmed, and every tool call is
//! recorded. Pure and unit-tested.

use std::collections::HashMap;

/// The permission for one tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToolPermission {
    /// Run without asking.
    Allow,
    /// Ask the user each time (the safe default).
    #[default]
    Ask,
    /// Never run.
    Deny,
}

/// Per-tool permissions for one server. Unknown tools default to [`ToolPermission::Ask`].
#[derive(Debug, Clone, Default)]
pub struct ToolPermissions {
    by_tool: HashMap<String, ToolPermission>,
}

impl ToolPermissions {
    pub fn new() -> ToolPermissions {
        ToolPermissions::default()
    }

    pub fn set(&mut self, tool: impl Into<String>, perm: ToolPermission) {
        self.by_tool.insert(tool.into(), perm);
    }

    /// The permission for `tool`, defaulting to `Ask`.
    pub fn permission(&self, tool: &str) -> ToolPermission {
        self.by_tool.get(tool).copied().unwrap_or_default()
    }

    /// Whether a call to `tool` may proceed given a confirmation answer. `Allow`
    /// always proceeds, `Deny` never, `Ask` proceeds only when `confirmed`.
    pub fn may_call(&self, tool: &str, confirmed: bool) -> bool {
        match self.permission(tool) {
            ToolPermission::Allow => true,
            ToolPermission::Deny => false,
            ToolPermission::Ask => confirmed,
        }
    }
}

/// One recorded tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallRecord {
    pub server: String,
    pub tool: String,
    /// Whether the call was allowed to proceed.
    pub allowed: bool,
}

/// An append-only log of tool calls for audit.
#[derive(Debug, Default)]
pub struct CallLog {
    records: Vec<CallRecord>,
}

impl CallLog {
    pub fn new() -> CallLog {
        CallLog::default()
    }

    pub fn record(&mut self, server: impl Into<String>, tool: impl Into<String>, allowed: bool) {
        self.records.push(CallRecord {
            server: server.into(),
            tool: tool.into(),
            allowed,
        });
    }

    pub fn records(&self) -> &[CallRecord] {
        &self.records
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_permission_is_ask() {
        let perms = ToolPermissions::new();
        assert_eq!(perms.permission("anything"), ToolPermission::Ask);
        // Ask proceeds only with confirmation.
        assert!(!perms.may_call("anything", false));
        assert!(perms.may_call("anything", true));
    }

    #[test]
    fn allow_and_deny_are_honoured() {
        let mut perms = ToolPermissions::new();
        perms.set("read", ToolPermission::Allow);
        perms.set("rm", ToolPermission::Deny);
        assert!(perms.may_call("read", false));
        assert!(!perms.may_call("rm", true)); // deny beats confirmation
    }

    #[test]
    fn call_log_records_each_call() {
        let mut log = CallLog::new();
        log.record("fs", "read_file", true);
        log.record("fs", "delete_file", false);
        assert_eq!(log.len(), 2);
        assert_eq!(log.records()[0].tool, "read_file");
        assert!(!log.records()[1].allowed);
    }
}
