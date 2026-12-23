//! Spreads out the refreshes of looks that are already shown, so they do not arrive as one
//! burst of CPU: the looks of every repository come of age together on the live loop's
//! timer. Such a refresh ([`Lane`]) runs one at a time across repositories, and its walk
//! rests as it goes ([`pacer`]). Nobody waits for one: the older look is on screen. A look
//! somebody waits for (a first look, `worktrees.inspect`, anything a removal reads) takes
//! neither.

use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// How much CPU time a paced walk uses before it rests. Time spent waiting for the disk
/// does not count, so a walk of a cold tree is not stretched for nothing.
const WALK_SLICE: Duration = Duration::from_millis(10);
/// How long it rests: it uses about a third of a core [design choice, see the PR's
/// measurements].
const WALK_REST: Duration = Duration::from_millis(20);
/// How often a refresh waiting for the lane asks whether it should stop waiting.
const LANE_CHECK: Duration = Duration::from_millis(50);
/// The longest a refresh waits for the lane. A walk stuck on a slow volume must not stop
/// every other repository's refreshes for good; a large tree can take minutes.
pub(super) const LANE_WAIT: Duration = Duration::from_secs(120);

/// The one place in which background refreshes take turns.
#[derive(Default)]
pub(super) struct Lane {
    taken: Mutex<bool>,
    freed: Condvar,
}

/// The lane, held until dropped.
pub(super) struct Turn(Arc<Lane>);

/// What came of waiting for the lane.
pub(super) enum Entry {
    Turn(Turn),
    /// Somebody needs this worker for something else.
    Wanted,
    /// Still taken at the limit.
    Stuck,
}

impl Lane {
    pub(super) fn enter(self: &Arc<Self>, wanted: impl Fn() -> bool, limit: Duration) -> Entry {
        let deadline = Instant::now() + limit;
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if wanted() {
                return Entry::Wanted;
            }
            if !*taken {
                *taken = true;
                return Entry::Turn(Turn(Arc::clone(self)));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Entry::Stuck;
            }
            taken = self
                .freed
                .wait_timeout(taken, left.min(LANE_CHECK))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        *self.0.taken.lock().unwrap_or_else(PoisonError::into_inner) = false;
        self.0.freed.notify_one();
    }
}

/// The `pause` of a paced walk: after each [`WALK_SLICE`] of CPU it sleeps for
/// [`WALK_REST`], unless `hurry` says somebody is waiting. Call it from the walking thread.
pub(super) fn pacer(
    hurry: impl Fn() -> bool + Send + Sync + 'static,
) -> impl Fn() + Send + Sync + 'static {
    let since = Mutex::new(thread_cpu());
    move || {
        let mut since = since.lock().unwrap_or_else(PoisonError::into_inner);
        if thread_cpu().saturating_sub(*since) >= WALK_SLICE && !hurry() {
            thread::sleep(WALK_REST);
            *since = thread_cpu();
        }
    }
}

/// CPU time this thread has used. Zero if the clock cannot be read: no resting then.
fn thread_cpu() -> Duration {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid timespec for the call to fill.
    let read = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut now) };
    if read != 0 {
        return Duration::ZERO;
    }
    Duration::new(
        u64::try_from(now.tv_sec).unwrap_or(0),
        u32::try_from(now.tv_nsec).unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lane_holds_one_refresh_at_a_time() {
        let lane = Arc::new(Lane::default());
        let Entry::Turn(first) = lane.enter(|| false, Duration::ZERO) else {
            panic!("a free lane was not entered");
        };
        assert!(matches!(lane.enter(|| false, Duration::ZERO), Entry::Stuck));
        assert!(matches!(lane.enter(|| true, LANE_WAIT), Entry::Wanted));
        drop(first);
        assert!(matches!(
            lane.enter(|| false, Duration::ZERO),
            Entry::Turn(_)
        ));
    }

    #[test]
    fn a_paced_walk_rests_after_a_slice_of_cpu_and_not_while_hurried() {
        let work = || {
            let start = thread_cpu();
            while thread_cpu() - start < WALK_SLICE {
                std::hint::spin_loop();
            }
        };
        let rests = |pause: &dyn Fn()| {
            let at = Instant::now();
            pause();
            at.elapsed() >= WALK_REST
        };
        let pause = pacer(|| false);
        thread::sleep(WALK_SLICE);
        assert!(!rests(&pause), "waiting is not work");
        work();
        assert!(rests(&pause));
        let hurried = pacer(|| true);
        work();
        assert!(!rests(&hurried));
    }
}
