//! Spreads out the looks nobody waits for, so they do not arrive as one burst of CPU: the
//! looks of every repository come of age together on the live loop's timer, and a large
//! repository's first looks outlast the screen that asked for them. Such a background look
//! takes turns ([`Lane`]), one at a time across repositories and in the order they asked,
//! and its walk rests as it goes ([`pacer`]). A look somebody waits for (a first look asked
//! for in the last half minute, a stale one inside its call's deadline,
//! `worktrees.inspect`, anything a removal reads) takes neither.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// How much CPU time a paced walk uses before it rests. Time spent waiting for the disk
/// does not count, so a walk of a cold tree is not stretched for nothing.
const WALK_SLICE: Duration = Duration::from_millis(10);
/// How long it rests: a walk then uses about a third of a core [design choice, not
/// measured for a walk on its own].
const WALK_REST: Duration = Duration::from_millis(20);
/// How often a refresh waiting for the lane asks whether it should stop waiting.
const LANE_CHECK: Duration = Duration::from_millis(50);
/// The longest a refresh waits for the lane. A walk stuck on a slow volume must not stop
/// every other repository's refreshes for good; a large tree can take minutes. Tests never
/// reach it: a refresh that waits when it should not is then a hang their guard reports.
pub(super) const LANE_WAIT: Duration = Duration::from_secs(if cfg!(test) { 3600 } else { 120 });

/// The one place in which background looks take turns.
#[derive(Default)]
pub(super) struct Lane {
    turns: Mutex<Turns>,
    freed: Condvar,
    /// Refreshes waiting for a turn now (tests).
    #[cfg(test)]
    waiting: std::sync::atomic::AtomicUsize,
}

/// Who holds the lane, and who waits for it, first come first.
#[derive(Default)]
struct Turns {
    taken: bool,
    line: VecDeque<u64>,
    next: u64,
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
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        let place = turns.next;
        turns.next += 1;
        turns.line.push_back(place);
        let entry = loop {
            if wanted() {
                break Entry::Wanted;
            }
            if !turns.taken && turns.line.front() == Some(&place) {
                turns.taken = true;
                break Entry::Turn(Turn(Arc::clone(self)));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break Entry::Stuck;
            }
            #[cfg(test)]
            self.waiting
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            turns = self
                .freed
                .wait_timeout(turns, left.min(LANE_CHECK))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
            #[cfg(test)]
            self.waiting
                .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        };
        turns.line.retain(|waiting| *waiting != place);
        drop(turns);
        // Whoever is first now may go.
        self.freed.notify_all();
        entry
    }

    /// How many refreshes are waiting for a turn. A waiter between two waits is not
    /// counted, so poll for the number (tests).
    #[cfg(test)]
    pub(super) fn waiting(&self) -> usize {
        self.waiting.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut turns = self.0.turns.lock().unwrap_or_else(PoisonError::into_inner);
        turns.taken = false;
        drop(turns);
        // All of them: only the first in line may go, and it need not be the one woken.
        self.0.freed.notify_all();
    }
}

/// The `pause` of a paced walk: after each [`WALK_SLICE`] of CPU it sleeps for
/// [`WALK_REST`], unless `hurry` says somebody is waiting. Call it from the walking thread.
pub(super) fn pacer(
    hurry: impl Fn() -> bool + Send + Sync + 'static,
) -> impl Fn() + Send + Sync + 'static {
    paced(thread_cpu, || thread::sleep(WALK_REST), hurry)
}

/// [`pacer`] with its CPU clock and its rest given, so that tests pass no time.
fn paced(
    cpu: impl Fn() -> Duration + Send + Sync + 'static,
    rest: impl Fn() + Send + Sync + 'static,
    hurry: impl Fn() -> bool + Send + Sync + 'static,
) -> impl Fn() + Send + Sync + 'static {
    let since = Mutex::new(cpu());
    move || {
        let mut since = since.lock().unwrap_or_else(PoisonError::into_inner);
        if cpu().saturating_sub(*since) >= WALK_SLICE && !hurry() {
            rest();
            *since = cpu();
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
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};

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

    /// The one that waits goes next: the one that just left, or a third, does not get in
    /// front of it, however quickly it comes back.
    #[test]
    fn a_refresh_that_waits_goes_before_one_that_asks_after_it() {
        let lane = Arc::new(Lane::default());
        // Many times over: a lane that lets a newcomer race the one waiting wins that race
        // only some of the time.
        for round in 0..500 {
            let Entry::Turn(first) = lane.enter(|| false, Duration::ZERO) else {
                panic!("a free lane was not entered");
            };
            thread::scope(|scope| {
                let waiter = scope.spawn(|| lane.enter(|| false, LANE_WAIT));
                while lane.waiting() == 0 {
                    thread::yield_now();
                }
                drop(first);
                assert!(
                    matches!(lane.enter(|| false, Duration::ZERO), Entry::Stuck),
                    "round {round}: went ahead of the one waiting"
                );
                assert!(matches!(waiter.join().unwrap(), Entry::Turn(_)));
            });
        }
    }

    #[test]
    fn a_paced_walk_rests_after_a_slice_of_cpu_and_not_while_hurried() {
        let used = Arc::new(AtomicU64::new(0));
        let rests = Arc::new(AtomicUsize::new(0));
        let hurry = Arc::new(AtomicBool::new(false));
        let (clock, count, hurried) = (used.clone(), rests.clone(), hurry.clone());
        let pause = paced(
            move || Duration::from_millis(clock.load(SeqCst)),
            move || {
                count.fetch_add(1, SeqCst);
            },
            move || hurried.load(SeqCst),
        );
        let slice = u64::try_from(WALK_SLICE.as_millis()).unwrap();
        let work = |millis: u64| {
            used.fetch_add(millis, SeqCst);
            pause();
            rests.load(SeqCst)
        };
        assert_eq!(work(0), 0, "waiting for the disk is not work");
        assert_eq!(work(slice - 1), 0);
        assert_eq!(work(1), 1);
        assert_eq!(work(slice - 1), 1, "a new slice starts after a rest");
        hurry.store(true, SeqCst);
        assert_eq!(work(slice), 1);
    }

    #[test]
    fn the_thread_cpu_clock_moves_with_work() {
        let start = thread_cpu();
        let moved = (0..u32::MAX).any(|i| {
            std::hint::black_box(i);
            thread_cpu() > start
        });
        assert!(moved);
    }
}
