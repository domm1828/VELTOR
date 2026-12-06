//! Internal event bus.
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! A small async publish/subscribe primitive used to decouple the core from
//! the modules and the UI (plan §4.1, §7). The concrete command and event
//! types live in `veltor-core`; this crate only provides the transport, so it
//! has no internal dependencies (ADR 0004).

use tokio::sync::broadcast;

/// Crate name, exposed for diagnostics and smoke tests.
pub const CRATE_NAME: &str = "veltor-events";

/// Default channel capacity: how many unconsumed messages a slow subscriber may
/// lag behind before it starts losing the oldest ones.
pub const DEFAULT_CAPACITY: usize = 256;

/// A cloneable multi-producer / multi-consumer broadcast bus.
///
/// Every [`subscribe`](Bus::subscribe)r receives every message published after
/// it subscribed. Cloning a `Bus` shares the same underlying channel.
#[derive(Clone)]
pub struct Bus<T: Clone> {
    tx: broadcast::Sender<T>,
}

impl<T: Clone> Bus<T> {
    /// Create a bus that buffers up to `capacity` messages per subscriber.
    pub fn new(capacity: usize) -> Self {
        let (tx, _rx) = broadcast::channel(capacity);
        Self { tx }
    }

    /// Publish a message to all current subscribers.
    ///
    /// Returns the number of subscribers the message reached (`0` when there
    /// are none, which is not an error — the bus simply has no listeners yet).
    pub fn publish(&self, message: T) -> usize {
        self.tx.send(message).unwrap_or(0)
    }

    /// Subscribe to messages published from now on.
    pub fn subscribe(&self) -> broadcast::Receiver<T> {
        self.tx.subscribe()
    }

    /// Number of live subscribers.
    pub fn receiver_count(&self) -> usize {
        self.tx.receiver_count()
    }
}

impl<T: Clone> Default for Bus<T> {
    fn default() -> Self {
        Self::new(DEFAULT_CAPACITY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "veltor-events");
    }

    #[test]
    fn publish_without_subscribers_is_not_an_error() {
        let bus: Bus<u32> = Bus::default();
        assert_eq!(bus.publish(1), 0);
    }

    #[tokio::test]
    async fn subscriber_receives_published_messages() {
        let bus: Bus<&'static str> = Bus::new(8);
        let mut rx = bus.subscribe();
        assert_eq!(bus.receiver_count(), 1);

        assert_eq!(bus.publish("hello"), 1);
        assert_eq!(rx.recv().await.unwrap(), "hello");
    }

    #[tokio::test]
    async fn two_subscribers_both_receive() {
        let bus: Bus<i32> = Bus::new(8);
        let mut a = bus.subscribe();
        let mut b = bus.subscribe();
        bus.publish(42);
        assert_eq!(a.recv().await.unwrap(), 42);
        assert_eq!(b.recv().await.unwrap(), 42);
    }
}
