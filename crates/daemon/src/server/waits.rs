//! How the server tests wait: on the signal they need, never on a clock (checklist 3.4).
//!
//! A slow or loaded machine delays a signal; it must not change what a test sees. So no
//! wait here has a deadline for the behaviour. [`HANG_GUARD`] only turns a signal that can
//! never come (a bug that loses it) into a failure with a message instead of a hung run.

use std::sync::mpsc::Receiver;
use std::time::Duration;

use serde_json::Value;

/// How long a test waits for a signal it is certain to get before it calls the run hung.
/// It is a guard against a hang, never a deadline for the behaviour (#557, #578).
pub(super) const HANG_GUARD: Duration = Duration::from_secs(120);

/// Block until `done` is true of some state another thread changes and gives no signal for.
pub(super) fn until(what: &str, done: impl Fn() -> bool) {
    let guard = std::time::Instant::now();
    while !done() {
        assert!(guard.elapsed() < HANG_GUARD, "never happened: {what}");
        std::thread::yield_now();
    }
}

/// Block until `done` is true of everything received so far, and return all of it in order.
/// For a test that needs several announcements, in whatever order they arrive.
pub(super) fn collect_until(
    rx: &Receiver<String>,
    what: &str,
    done: impl Fn(&[Value]) -> bool,
) -> Vec<Value> {
    let mut seen = Vec::new();
    while !done(&seen) {
        let line = rx
            .recv_timeout(HANG_GUARD)
            .unwrap_or_else(|_| panic!("never arrived: {what}; so far: {seen:?}"));
        seen.push(serde_json::from_str(&line).unwrap());
    }
    seen
}
