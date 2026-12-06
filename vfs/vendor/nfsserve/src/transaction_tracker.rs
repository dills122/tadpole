use std::collections::{hash_map, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

/// Treepool V.1 patch: expired transactions are swept at most this often.
const SWEEP_INTERVAL_MS: u64 = 1000;

/// `TransactionTracker` tracks the state of transactions to detect retransmissions.
pub struct TransactionTracker {
    retention_period: Duration,
    transactions: Mutex<HashMap<(u32, String), TransactionState>>,
    housekeeping_runs: AtomicU64,
    epoch: Instant,
    last_sweep_ms: AtomicU64,
}

impl TransactionTracker {
    pub fn new(retention_period: Duration) -> Self {
        Self {
            retention_period,
            transactions: Mutex::new(HashMap::new()),
            housekeeping_runs: AtomicU64::new(0),
            epoch: Instant::now(),
            last_sweep_ms: AtomicU64::new(0),
        }
    }

    /// Checks if the transaction is a retransmission.
    /// If it's a new transaction, it is marked as `InProgress`.
    ///
    /// Returns `true` if the transaction is a retransmission, `false` otherwise.
    pub fn is_retransmission(&self, xid: u32, client_addr: &str) -> bool {
        let key = (xid, client_addr.to_string());
        let mut transactions = self.transactions.lock().expect("unable to unlock transactions mutex");
        // Upstream swept on every request: O(transactions in the retention period) per
        // request under this one lock. Sweeping once per second bounds the extra
        // retention to SWEEP_INTERVAL_MS.
        let now_ms = self.epoch.elapsed().as_millis() as u64;
        if now_ms.saturating_sub(self.last_sweep_ms.load(Ordering::Relaxed)) >= SWEEP_INTERVAL_MS {
            self.last_sweep_ms.store(now_ms, Ordering::Relaxed);
            self.housekeeping_runs.fetch_add(1, Ordering::Relaxed);
            housekeeping(&mut transactions, self.retention_period);
        }
        if let hash_map::Entry::Vacant(e) = transactions.entry(key) {
            e.insert(TransactionState::InProgress);
            false
        } else {
            true
        }
    }

    /// Marks the transaction as processed.
    pub fn mark_processed(&self, xid: u32, client_addr: &str) {
        let key = (xid, client_addr.to_string());
        let completion_time = SystemTime::now();
        let mut transactions = self.transactions.lock().expect("unable to unlock transactions mutex");
        if let Some(tx) = transactions.get_mut(&key) {
            *tx = TransactionState::Completed(completion_time);
        }
    }
}

fn housekeeping(transactions: &mut HashMap<(u32, String), TransactionState>, max_age: Duration) {
    let mut cutoff = SystemTime::now() - max_age;
    transactions.retain(|_, v| match v {
        TransactionState::InProgress => true,
        TransactionState::Completed(completion_time) => completion_time >= &mut cutoff,
    });
}

pub enum TransactionState {
    InProgress,
    Completed(SystemTime),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Treepool V.1 patch: the expiry sweep walks every transaction of the last
    /// retention period. Doing that on every request makes each request cost
    /// O(requests per retention period) under one global lock.
    #[test]
    fn expiry_sweep_is_not_run_on_every_request() {
        let t = TransactionTracker::new(Duration::from_secs(60));
        for xid in 0..20_000u32 {
            assert!(!t.is_retransmission(xid, "127.0.0.1:1"));
            t.mark_processed(xid, "127.0.0.1:1");
        }
        let runs = t.housekeeping_runs.load(Ordering::Relaxed);
        assert!(runs < 5, "expiry sweep ran {runs} times for 20000 requests");
    }

    #[test]
    fn retransmissions_are_still_detected() {
        let t = TransactionTracker::new(Duration::from_secs(60));
        assert!(!t.is_retransmission(7, "a"));
        assert!(t.is_retransmission(7, "a"));
        t.mark_processed(7, "a");
        assert!(t.is_retransmission(7, "a"));
        assert!(!t.is_retransmission(7, "b"));
    }

    #[test]
    fn old_completed_transactions_are_eventually_dropped() {
        let t = TransactionTracker::new(Duration::from_millis(50));
        assert!(!t.is_retransmission(1, "a"));
        t.mark_processed(1, "a");
        std::thread::sleep(Duration::from_millis(1300));
        // after the retention period and one sweep interval the key is new again
        assert!(!t.is_retransmission(1, "a"));
    }
}
