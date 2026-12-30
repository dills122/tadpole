//! What the server's tests can see and change of the looks and the registry holds. Test code only
//! (`#[cfg(test)]` at the `mod` line). `Server::looks_held_off` and `Server::look_worker` are
//! beside the private items they use.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use crate::server::look_pace::Lane;
use crate::server::{lock, Server};

impl Server {
    /// How many of the service's own looks are running now. For tests.
    #[cfg(test)]
    pub(in crate::server) fn own_looks_running(&self) -> usize {
        self.removal.own.running()
    }

    /// How many removals are waiting for the service's own looks to end. For tests.
    #[cfg(test)]
    pub(in crate::server) fn removals_waiting(&self) -> usize {
        self.removal.own.waiting()
    }

    /// Looks queued and not yet taken by a worker (tests).
    #[cfg(test)]
    pub(in crate::server) fn looks_pending(&self) -> usize {
        lock(&self.removal.looks)
            .repos
            .values()
            .map(|q| q.pending.len())
            .sum()
    }

    /// Looks a request is waiting for now (tests).
    #[cfg(test)]
    pub(in crate::server) fn looks_awaited(&self) -> usize {
        lock(&self.removal.looks)
            .repos
            .values()
            .map(|q| q.wanted.len())
            .sum()
    }

    /// Times a caller has locked the registry (tests).
    #[cfg(test)]
    pub(in crate::server) fn registry_holds(&self) -> usize {
        self.removal.holds.load(Ordering::SeqCst)
    }

    /// Worktree rows read from the registry to queue looks (tests).
    #[cfg(test)]
    pub(in crate::server) fn rows_read_to_queue(&self) -> usize {
        self.removal.rows_read.load(Ordering::SeqCst)
    }

    /// Requests that reached the wait for a look (tests).
    #[cfg(test)]
    pub(in crate::server) fn waits_begun(&self) -> usize {
        self.removal.waits_begun.load(Ordering::SeqCst)
    }

    /// Rows waited for although an older look was there to show (tests).
    #[cfg(test)]
    pub(in crate::server) fn stale_waits(&self) -> usize {
        self.removal.stale_waits.load(Ordering::SeqCst)
    }

    /// Makes every kept look `by` older, as if that time had passed (tests).
    #[cfg(test)]
    pub(in crate::server) fn age_looks(&self, by: Duration) {
        for g in lock(&self.removal.glances).values_mut() {
            g.at =
                g.at.checked_sub(by)
                    .expect("the clock reaches that far back");
        }
    }

    /// The lane background refreshes take turns in. For tests.
    #[cfg(test)]
    pub(in crate::server) fn look_lane(&self) -> Arc<Lane> {
        Arc::clone(&self.removal.lane)
    }

    /// How many background looks have finished, whatever their outcome. For tests.
    #[cfg(test)]
    pub(in crate::server) fn looks_finished(&self) -> u64 {
        *lock(&self.removal.settled.0)
    }

    /// Workers taking queued looks now. None means that every look is over and has announced
    /// what it changed; [`Server::looks_finished`] counts a look before it announces. For tests.
    #[cfg(test)]
    pub(in crate::server) fn look_workers_running(&self) -> usize {
        lock(&self.removal.looks)
            .repos
            .values()
            .filter(|q| q.running)
            .count()
    }

    /// Looks ever queued, by any caller (tests).
    #[cfg(test)]
    pub(in crate::server) fn looks_queued(&self) -> usize {
        lock(&self.removal.looks)
            .repos
            .values()
            .map(|q| q.queued_total)
            .sum()
    }

    /// Tests: block until at least `at_least` background looks have finished (see
    /// [`Server::looks_finished`]). It waits on the worker's own signal, not a clock; the
    /// guard only turns a lost signal into a failure that says so.
    #[cfg(test)]
    pub(in crate::server) fn wait_for_looks_finished(&self, at_least: u64) {
        let (counter, wake) = &*self.removal.settled;
        let mut seen = lock(counter);
        while *seen < at_least {
            let (next, out) = wake
                .wait_timeout(seen, super::waits::HANG_GUARD)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            seen = next;
            assert!(
                !out.timed_out() || *seen >= at_least,
                "only {} looks finished, waiting for {at_least}",
                *seen
            );
        }
    }

    /// Times a waiting space scan has found looks in its way (tests).
    #[cfg(test)]
    pub(in crate::server) fn scan_held(&self) -> usize {
        self.removal.scan_held.load(Ordering::SeqCst)
    }
}
