//! Keeps the service's own looks out of a worktree while it is being removed (issue #541).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::server::lock;
#[cfg(test)]
use crate::server::Server;

/// The service's own looks running inside each worktree now, and the removals that hold
/// them off (issue #541).
///
/// A look runs `git status` and walks the worktree, so while it runs the service itself has
/// a process (and open directories) inside. A removal's idle check made at that moment saw
/// them and answered `busy`. So a removal first stops new looks of its worktrees from
/// starting, then waits for the running ones to end, and only then reads Git and checks the
/// worktree; the looks start again when it is done. The idle check itself is unchanged:
/// every other process is judged exactly as before. It also keeps the service's own Git
/// from running inside a worktree while `git worktree remove` deletes it.
///
/// Waiting is bounded by [`OWN_LOOK_WAIT`] per call (a cleanup over several repositories
/// shares one deadline), well inside the app's 10 s request timeout
/// (`DaemonClient`) and the CLI's 30 s, so a removal never starts after its caller has
/// given up. If the looks have not ended by then, a destructive call does not go ahead: it
/// answers `skipped`/`busy` (the service itself is still reading the worktree), deletes
/// nothing and leaves the kept review in place, so trying again works. A dry run only reads,
/// so it goes ahead and may show `busy`.
#[derive(Default)]
pub(super) struct OwnLooks {
    state: Mutex<OwnUse>,
    changed: Condvar,
    /// Live previews somebody is waiting for now (`worktrees.inspect`).
    previews: AtomicUsize,
}

/// A foreground preview; see [`OwnLooks::preview`].
pub(super) struct OwnPreview<'a>(&'a AtomicUsize);

impl Drop for OwnPreview<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct OwnUse {
    /// Looks running now, by worktree path.
    looks: HashMap<PathBuf, usize>,
    /// Removals under way, by worktree path.
    removals: HashMap<PathBuf, usize>,
    /// Removals waiting for a look to end (tests).
    waiting: usize,
    /// Looks waiting for a removal to end (tests).
    looks_waiting: usize,
}

/// How long a removal waits for the service's own looks of its worktrees to end. Short on
/// purpose: the app gives a request 10 s in all, and the removal still has to run.
pub(super) const OWN_LOOK_WAIT: Duration = Duration::from_secs(3);

impl OwnLooks {
    /// A look at `path` starts. Waits while a removal of `path` is under way.
    pub(super) fn look(self: &Arc<Self>, path: &Path) -> OwnLook {
        let mut st = lock(&self.state);
        if st.removals.get(path).is_some_and(|n| *n > 0) {
            st.looks_waiting += 1;
            while st.removals.get(path).is_some_and(|n| *n > 0) {
                st = self
                    .changed
                    .wait(st)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            st.looks_waiting -= 1;
        }
        *st.looks.entry(path.to_path_buf()).or_default() += 1;
        OwnLook {
            own: Arc::clone(self),
            path: path.to_path_buf(),
        }
    }

    /// A removal of `paths` starts: no new look of them starts until the guard is dropped,
    /// and this waits up to `limit` for the running ones to end.
    pub(super) fn hold(self: &Arc<Self>, paths: &[PathBuf], limit: Duration) -> OwnHold {
        let deadline = Instant::now() + limit;
        let mut st = lock(&self.state);
        for p in paths {
            *st.removals.entry(p.clone()).or_default() += 1;
        }
        let running = |st: &OwnUse| {
            paths
                .iter()
                .any(|p| st.looks.get(p).is_some_and(|n| *n > 0))
        };
        if running(&st) {
            st.waiting += 1;
            while running(&st) {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                st = self
                    .changed
                    .wait_timeout(st, left)
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .0;
            }
            st.waiting -= 1;
        }
        OwnHold {
            drained: !running(&st),
            own: Arc::clone(self),
            paths: paths.to_vec(),
        }
    }

    /// A foreground preview starts. It does not hold looks off, but its idle check sees a
    /// running look as a process inside the worktree, so looks must not linger meanwhile.
    pub(super) fn preview(&self) -> OwnPreview<'_> {
        self.previews.fetch_add(1, Ordering::Relaxed);
        OwnPreview(&self.previews)
    }

    /// Whether a removal of `path` or any preview is under way, so a look of it should
    /// finish quickly.
    pub(super) fn wanted(&self, path: &Path) -> bool {
        self.previews.load(Ordering::Relaxed) > 0
            || lock(&self.state).removals.get(path).is_some_and(|n| *n > 0)
    }

    #[cfg(test)]
    pub(super) fn waiting(&self) -> usize {
        lock(&self.state).waiting
    }

    /// Looks running now, over every worktree (tests).
    #[cfg(test)]
    pub(super) fn running(&self) -> usize {
        lock(&self.state).looks.values().sum()
    }
}

/// A running look; ends when dropped.
pub(super) struct OwnLook {
    own: Arc<OwnLooks>,
    path: PathBuf,
}

impl Drop for OwnLook {
    fn drop(&mut self) {
        let mut st = lock(&self.own.state);
        if let Some(n) = st.looks.get_mut(&self.path) {
            *n -= 1;
            if *n == 0 {
                st.looks.remove(&self.path);
            }
        }
        drop(st);
        self.own.changed.notify_all();
    }
}

/// A removal under way; lets looks of its worktrees start again when dropped.
pub(super) struct OwnHold {
    /// Every look of these worktrees had ended when the hold was taken. When false, a
    /// destructive call must not go ahead (see [`OwnLooks`]).
    pub(super) drained: bool,
    own: Arc<OwnLooks>,
    paths: Vec<PathBuf>,
}

impl Drop for OwnHold {
    fn drop(&mut self) {
        let mut st = lock(&self.own.state);
        for p in &self.paths {
            if let Some(n) = st.removals.get_mut(p) {
                *n -= 1;
                if *n == 0 {
                    st.removals.remove(p);
                }
            }
        }
        drop(st);
        self.own.changed.notify_all();
    }
}

#[cfg(test)]
impl Server {
    /// Looks waiting for a removal to let go of their worktree. For tests.
    #[cfg(test)]
    pub(in crate::server) fn looks_held_off(&self) -> usize {
        lock(&self.removal.own.state).looks_waiting
    }
}

#[cfg(test)]
mod own_looks_tests {
    //! The hold between the service's own looks and a removal (issue #541). Threads are
    //! ordered by the waiting counters, never by the clock.
    use super::*;

    fn spin_until(f: impl Fn() -> bool) {
        while !f() {
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_removal_waits_for_a_running_look_of_its_worktree_and_not_of_another() {
        let own = Arc::new(OwnLooks::default());
        let (p, other) = (PathBuf::from("/w/a"), PathBuf::from("/w/b"));
        // A look of another worktree does not hold the removal up.
        let elsewhere = own.look(&other);
        drop(own.hold(std::slice::from_ref(&p), Duration::from_secs(3600)));
        assert_eq!(own.waiting(), 0);
        drop(elsewhere);

        let look = own.look(&p);
        let removal = {
            let (own, p) = (Arc::clone(&own), p.clone());
            std::thread::spawn(move || drop(own.hold(&[p], Duration::from_secs(3600))))
        };
        spin_until(|| own.waiting() == 1);
        assert!(!removal.is_finished());
        drop(look);
        removal.join().unwrap();
        assert_eq!(own.waiting(), 0);
    }

    #[test]
    fn no_look_of_a_worktree_starts_while_it_is_being_removed() {
        let own = Arc::new(OwnLooks::default());
        let p = PathBuf::from("/w/a");
        let hold = own.hold(std::slice::from_ref(&p), Duration::from_secs(3600));
        let look = {
            let (own, p) = (Arc::clone(&own), p.clone());
            std::thread::spawn(move || drop(own.look(&p)))
        };
        spin_until(|| lock(&own.state).looks_waiting == 1);
        assert!(
            lock(&own.state).looks.is_empty(),
            "the look has not started"
        );
        drop(hold);
        look.join().unwrap();
        let st = lock(&own.state);
        assert!(st.looks.is_empty() && st.removals.is_empty());
    }

    #[test]
    fn a_hold_whose_looks_did_not_end_in_time_says_so() {
        let own = Arc::new(OwnLooks::default());
        let (p, other) = (PathBuf::from("/w/a"), PathBuf::from("/w/b"));
        assert!(own.hold(std::slice::from_ref(&p), Duration::ZERO).drained);
        let look = own.look(&p);
        // The limit passes with the look still running: not drained, and no wait left over.
        assert!(!own.hold(std::slice::from_ref(&p), Duration::ZERO).drained);
        assert_eq!(own.waiting(), 0);
        // A look of another worktree does not count.
        assert!(
            own.hold(std::slice::from_ref(&other), Duration::ZERO)
                .drained
        );
        drop(look);
        assert!(own.hold(&[p], Duration::ZERO).drained);
    }
}
