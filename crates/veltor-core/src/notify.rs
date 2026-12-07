//! Notifications that don't need the user watching the screen (plan §4.13, §10).
//!
//! VELTOR raises a notification when a long-running command finishes (past a
//! configurable duration threshold) or when an agent finishes or is waiting for
//! approval. Each notification is routed to the enabled channels — the in-app
//! status bar, and optionally an OS notification. This module is the pure model
//! and router; delivering to a real OS toast is left to the host (a follow-up),
//! while the status-bar channel is an in-app event.

use std::time::Duration;

/// How much the notification should interrupt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    Low,
    Normal,
    /// Needs attention now (e.g. an agent waiting for approval).
    Critical,
}

/// What happened, so the UI can group and route accordingly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationKind {
    /// A command ran longer than the threshold and has now finished.
    CommandFinished { command: String, duration_secs: u64 },
    /// An agent finished its run.
    AgentFinished { agent: String },
    /// An agent is waiting for the user to approve something.
    AgentWaiting { agent: String },
    /// Any other informational notice.
    Info,
}

/// A notification to surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub kind: NotificationKind,
    pub title: String,
    pub body: String,
    pub urgency: Urgency,
}

impl Notification {
    /// Build the notification for a finished long command.
    pub fn command_finished(command: &str, duration: Duration) -> Notification {
        let secs = duration.as_secs();
        Notification {
            kind: NotificationKind::CommandFinished {
                command: command.to_owned(),
                duration_secs: secs,
            },
            title: "Command finished".to_owned(),
            body: format!("`{command}` finished after {secs}s"),
            urgency: Urgency::Normal,
        }
    }

    pub fn agent_finished(agent: &str) -> Notification {
        Notification {
            kind: NotificationKind::AgentFinished {
                agent: agent.to_owned(),
            },
            title: "Agent finished".to_owned(),
            body: format!("Agent {agent} finished"),
            urgency: Urgency::Normal,
        }
    }

    pub fn agent_waiting(agent: &str) -> Notification {
        Notification {
            kind: NotificationKind::AgentWaiting {
                agent: agent.to_owned(),
            },
            title: "Agent waiting for approval".to_owned(),
            body: format!("Agent {agent} is waiting for approval"),
            urgency: Urgency::Critical,
        }
    }
}

/// A delivery channel for notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    /// The in-app status bar (always available).
    StatusBar,
    /// An OS notification (optional; delivered by the host).
    System,
}

/// Raises, routes and records notifications.
#[derive(Debug, Clone)]
pub struct NotificationCenter {
    channels: Vec<Channel>,
    threshold: Duration,
    history: Vec<Notification>,
}

impl Default for NotificationCenter {
    /// Status bar enabled, a 30-second long-command threshold, no OS channel.
    fn default() -> NotificationCenter {
        NotificationCenter {
            channels: vec![Channel::StatusBar],
            threshold: Duration::from_secs(30),
            history: Vec::new(),
        }
    }
}

impl NotificationCenter {
    pub fn new() -> NotificationCenter {
        NotificationCenter::default()
    }

    /// Set the long-command duration threshold.
    pub fn with_threshold(mut self, threshold: Duration) -> NotificationCenter {
        self.threshold = threshold;
        self
    }

    pub fn threshold(&self) -> Duration {
        self.threshold
    }

    /// Enable a delivery channel (no-op if already enabled).
    pub fn enable_channel(&mut self, channel: Channel) {
        if !self.channels.contains(&channel) {
            self.channels.push(channel);
        }
    }

    pub fn is_channel_enabled(&self, channel: Channel) -> bool {
        self.channels.contains(&channel)
    }

    /// The channels an urgency is delivered to. Critical always reaches every
    /// enabled channel; lower urgencies too — routing is by what's enabled, but
    /// this is where per-urgency rules would live.
    pub fn channels_for(&self, _urgency: Urgency) -> &[Channel] {
        &self.channels
    }

    /// Record and route a notification; returns the channels it was sent to.
    pub fn deliver(&mut self, notification: Notification) -> Vec<Channel> {
        let channels = self.channels.clone();
        self.history.push(notification);
        channels
    }

    /// Notify about a finished command **only if** it ran at least as long as
    /// the threshold. Returns the notification when one was raised.
    pub fn on_command_finished(
        &mut self,
        command: &str,
        duration: Duration,
    ) -> Option<Notification> {
        if duration >= self.threshold {
            let n = Notification::command_finished(command, duration);
            self.deliver(n.clone());
            Some(n)
        } else {
            None
        }
    }

    /// Notify that an agent finished.
    pub fn on_agent_finished(&mut self, agent: &str) -> Notification {
        let n = Notification::agent_finished(agent);
        self.deliver(n.clone());
        n
    }

    /// Notify that an agent is waiting for approval.
    pub fn on_agent_waiting(&mut self, agent: &str) -> Notification {
        let n = Notification::agent_waiting(agent);
        self.deliver(n.clone());
        n
    }

    /// All notifications raised so far, oldest first.
    pub fn history(&self) -> &[Notification] {
        &self.history
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_command_below_threshold_does_not_notify() {
        let mut center = NotificationCenter::new().with_threshold(Duration::from_secs(10));
        assert!(center
            .on_command_finished("ls", Duration::from_secs(3))
            .is_none());
        assert!(center.history().is_empty());
    }

    #[test]
    fn long_command_at_or_above_threshold_notifies() {
        let mut center = NotificationCenter::new().with_threshold(Duration::from_secs(10));
        let n = center
            .on_command_finished("cargo build", Duration::from_secs(42))
            .expect("should notify");
        assert_eq!(
            n.kind,
            NotificationKind::CommandFinished {
                command: "cargo build".to_owned(),
                duration_secs: 42
            }
        );
        assert!(n.body.contains("42s"));
        assert_eq!(center.history().len(), 1);
    }

    #[test]
    fn agent_waiting_is_critical_and_finished_is_normal() {
        let mut center = NotificationCenter::new();
        let waiting = center.on_agent_waiting("codex");
        assert_eq!(waiting.urgency, Urgency::Critical);
        let finished = center.on_agent_finished("codex");
        assert_eq!(finished.urgency, Urgency::Normal);
        assert_eq!(center.history().len(), 2);
    }

    #[test]
    fn channels_default_to_status_bar_and_system_is_opt_in() {
        let mut center = NotificationCenter::new();
        assert!(center.is_channel_enabled(Channel::StatusBar));
        assert!(!center.is_channel_enabled(Channel::System));
        center.enable_channel(Channel::System);
        assert!(center.is_channel_enabled(Channel::System));
        // Enabling twice does not duplicate.
        center.enable_channel(Channel::System);
        assert_eq!(center.channels_for(Urgency::Normal).len(), 2);
    }

    #[test]
    fn deliver_routes_to_enabled_channels() {
        let mut center = NotificationCenter::new();
        center.enable_channel(Channel::System);
        let sent = center.deliver(Notification::agent_finished("x"));
        assert!(sent.contains(&Channel::StatusBar));
        assert!(sent.contains(&Channel::System));
    }
}
