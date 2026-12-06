//! Reconnection backoff (plan §4.3).
//!
//! A dropped connection is retried on an exponential schedule — the delay
//! doubles each attempt up to a cap — so a flapping link does not hammer the
//! server. The schedule is deterministic (no jitter) to keep it testable and
//! predictable; callers that want jitter can add it at the edge.

use std::time::Duration;

/// An exponential backoff schedule.
#[derive(Debug, Clone, Copy)]
pub struct Backoff {
    base_ms: u64,
    cap_ms: u64,
    max_attempts: u32,
}

impl Backoff {
    /// `base` is the first delay, doubling each attempt up to `cap`, for at most
    /// `max_attempts` retries.
    pub fn new(base: Duration, cap: Duration, max_attempts: u32) -> Backoff {
        Backoff {
            base_ms: base.as_millis() as u64,
            cap_ms: cap.as_millis() as u64,
            max_attempts,
        }
    }

    /// The delay before retry number `attempt` (0-based), or `None` once
    /// `attempt >= max_attempts` (give up).
    pub fn delay_for(&self, attempt: u32) -> Option<Duration> {
        if attempt >= self.max_attempts {
            return None;
        }
        // base * 2^attempt, saturating, capped.
        let factor = 1u64.checked_shl(attempt).unwrap_or(u64::MAX);
        let delay = self.base_ms.saturating_mul(factor).min(self.cap_ms);
        Some(Duration::from_millis(delay))
    }

    pub fn max_attempts(&self) -> u32 {
        self.max_attempts
    }
}

impl Default for Backoff {
    /// 500 ms doubling to a 30 s cap, up to 10 attempts.
    fn default() -> Backoff {
        Backoff::new(Duration::from_millis(500), Duration::from_secs(30), 10)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delays_double_until_capped() {
        let b = Backoff::new(Duration::from_millis(100), Duration::from_millis(1000), 10);
        assert_eq!(b.delay_for(0), Some(Duration::from_millis(100)));
        assert_eq!(b.delay_for(1), Some(Duration::from_millis(200)));
        assert_eq!(b.delay_for(2), Some(Duration::from_millis(400)));
        assert_eq!(b.delay_for(3), Some(Duration::from_millis(800)));
        // Capped at 1000 ms thereafter.
        assert_eq!(b.delay_for(4), Some(Duration::from_millis(1000)));
        assert_eq!(b.delay_for(9), Some(Duration::from_millis(1000)));
    }

    #[test]
    fn gives_up_after_max_attempts() {
        let b = Backoff::new(Duration::from_millis(100), Duration::from_secs(1), 3);
        assert!(b.delay_for(2).is_some());
        assert_eq!(b.delay_for(3), None);
        assert_eq!(b.delay_for(100), None);
    }

    #[test]
    fn huge_attempt_does_not_overflow() {
        let b = Backoff::new(Duration::from_millis(500), Duration::from_secs(30), 1000);
        // 2^64 would overflow; it must saturate and cap instead of panicking.
        assert_eq!(b.delay_for(200), Some(Duration::from_secs(30)));
    }

    #[test]
    fn default_is_sane() {
        let b = Backoff::default();
        assert_eq!(b.delay_for(0), Some(Duration::from_millis(500)));
        assert_eq!(b.max_attempts(), 10);
    }
}
