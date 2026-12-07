//! Request limits, retries and exponential backoff (plan §4.8.B).
//!
//! Transient failures (rate limits, 5xx, timeouts) are retried with an
//! exponential, capped delay; client errors (4xx other than 429) are not. Pure
//! and unit-tested; the live client applies it around the HTTP call.

use std::time::Duration;

/// A retry policy: how many retries, and the backoff curve between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    pub max_retries: u32,
    pub base_delay_ms: u64,
    pub cap_ms: u64,
}

impl Default for RetryPolicy {
    /// Up to 4 retries, 500ms doubling to a 20s cap.
    fn default() -> RetryPolicy {
        RetryPolicy {
            max_retries: 4,
            base_delay_ms: 500,
            cap_ms: 20_000,
        }
    }
}

impl RetryPolicy {
    /// The delay before `attempt` (1-based: the delay *after* the first failure
    /// is `delay_for(1)`). `None` once `attempt` exceeds `max_retries`.
    pub fn delay_for(&self, attempt: u32) -> Option<Duration> {
        if attempt == 0 || attempt > self.max_retries {
            return None;
        }
        // base * 2^(attempt-1), saturating, capped.
        let factor = 1u64.checked_shl(attempt - 1).unwrap_or(u64::MAX);
        let ms = self.base_delay_ms.saturating_mul(factor).min(self.cap_ms);
        Some(Duration::from_millis(ms))
    }

    /// Whether an HTTP status is worth retrying: 429 and 5xx are transient;
    /// everything else (including other 4xx) is not.
    pub fn is_retriable_status(status: u16) -> bool {
        status == 429 || (500..=599).contains(&status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_and_caps() {
        let p = RetryPolicy {
            max_retries: 10,
            base_delay_ms: 500,
            cap_ms: 20_000,
        };
        assert_eq!(p.delay_for(1), Some(Duration::from_millis(500)));
        assert_eq!(p.delay_for(2), Some(Duration::from_millis(1000)));
        assert_eq!(p.delay_for(3), Some(Duration::from_millis(2000)));
        // Capped.
        assert_eq!(p.delay_for(9), Some(Duration::from_millis(20_000)));
    }

    #[test]
    fn stops_after_max_retries() {
        let p = RetryPolicy {
            max_retries: 2,
            base_delay_ms: 100,
            cap_ms: 1000,
        };
        assert!(p.delay_for(2).is_some());
        assert_eq!(p.delay_for(3), None);
        assert_eq!(p.delay_for(0), None);
    }

    #[test]
    fn only_429_and_5xx_are_retriable() {
        assert!(RetryPolicy::is_retriable_status(429));
        assert!(RetryPolicy::is_retriable_status(500));
        assert!(RetryPolicy::is_retriable_status(503));
        assert!(!RetryPolicy::is_retriable_status(400));
        assert!(!RetryPolicy::is_retriable_status(401));
        assert!(!RetryPolicy::is_retriable_status(200));
    }
}
