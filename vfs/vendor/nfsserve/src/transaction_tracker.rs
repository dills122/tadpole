//! Treepool V.1 fork of upstream's `TransactionTracker`.
//!
//! Upstream remembered every transaction of the last 60 s, swept all of them on every
//! request under one global lock, never expired in-progress entries, and silently dropped
//! both in-progress and completed duplicates (a lost reply was never answered).
//!
//! This version only remembers requests that are being processed *right now*, keyed by
//! (xid, client address). The client address includes the ephemeral port, so the key is
//! effectively per connection: a new connection may reuse any xid. A duplicate of a request
//! that is still in progress is dropped (the original reply is on its way). A duplicate of a
//! completed request is processed again: this server is read-only and idempotent. A write
//! path needs a real duplicate-reply cache first (see PATCHES.md).
//!
//! Bounds: at most `MAX_IN_FLIGHT` entries; an entry older than the retention period no
//! longer counts (a handler that was cancelled or panicked cannot block an xid forever); no
//! per-request sweep, only a sweep when the table is full.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Upper bound on remembered in-flight requests.
pub const MAX_IN_FLIGHT: usize = 4096;

pub struct TransactionTracker {
    retention_period: Duration,
    in_flight: Mutex<HashMap<(u32, String), Instant>>,
}

impl TransactionTracker {
    pub fn new(retention_period: Duration) -> Self {
        Self {
            retention_period,
            in_flight: Mutex::new(HashMap::new()),
        }
    }

    /// Returns `true` if the same (xid, client) is still being processed.
    /// Otherwise records it as in progress and returns `false`.
    pub fn is_retransmission(&self, xid: u32, client_addr: &str) -> bool {
        let key = (xid, client_addr.to_string());
        let now = Instant::now();
        let mut m = self.in_flight.lock().expect("unable to unlock transactions mutex");
        if let Some(t) = m.get(&key) {
            if now.duration_since(*t) < self.retention_period {
                return true;
            }
            // Stale: the handler never finished. Treat as new.
        }
        if m.len() >= MAX_IN_FLIGHT {
            let retention = self.retention_period;
            m.retain(|_, t| now.duration_since(*t) < retention);
            if m.len() >= MAX_IN_FLIGHT {
                // Still full of live entries: process without remembering rather than grow.
                return false;
            }
        }
        m.insert(key, now);
        false
    }

    /// Forgets a finished request.
    pub fn mark_processed(&self, xid: u32, client_addr: &str) {
        self.in_flight
            .lock()
            .expect("unable to unlock transactions mutex")
            .remove(&(xid, client_addr.to_string()));
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.in_flight.lock().unwrap().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_in_progress_is_detected_as_a_duplicate() {
        let t = TransactionTracker::new(Duration::from_secs(60));
        assert!(!t.is_retransmission(7, "a"));
        assert!(t.is_retransmission(7, "a"));
    }

    #[test]
    fn a_completed_request_may_be_sent_again_xid_reuse() {
        let t = TransactionTracker::new(Duration::from_secs(60));
        assert!(!t.is_retransmission(7, "a"));
        t.mark_processed(7, "a");
        assert!(!t.is_retransmission(7, "a"), "completed duplicates are re-executed, not dropped");
        t.mark_processed(7, "a");
        assert_eq!(t.len(), 0);
    }

    #[test]
    fn another_connection_is_independent_reconnect() {
        let t = TransactionTracker::new(Duration::from_secs(60));
        assert!(!t.is_retransmission(7, "127.0.0.1:50001"));
        assert!(!t.is_retransmission(7, "127.0.0.1:50002"));
    }

    #[test]
    fn a_dropped_response_cannot_block_an_xid_forever() {
        // The handler never finished (cancelled or panicked): mark_processed is never called.
        let t = TransactionTracker::new(Duration::from_millis(30));
        assert!(!t.is_retransmission(9, "a"));
        assert!(t.is_retransmission(9, "a"));
        std::thread::sleep(Duration::from_millis(60));
        assert!(!t.is_retransmission(9, "a"), "in-progress entries expire");
    }

    #[test]
    fn memory_is_bounded_when_nothing_completes() {
        let t = TransactionTracker::new(Duration::from_secs(60));
        for xid in 0..(MAX_IN_FLIGHT as u32 * 2) {
            t.is_retransmission(xid, "a");
        }
        assert!(t.len() <= MAX_IN_FLIGHT);
    }

    #[test]
    fn finished_requests_leave_nothing_behind_and_cost_no_sweep() {
        let t = TransactionTracker::new(Duration::from_secs(60));
        let start = Instant::now();
        for xid in 0..50_000u32 {
            assert!(!t.is_retransmission(xid, "a"));
            t.mark_processed(xid, "a");
        }
        assert_eq!(t.len(), 0);
        assert!(start.elapsed() < Duration::from_secs(5), "50k requests took {:?}", start.elapsed());
    }
}
