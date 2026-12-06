//! SIGINT and SIGTERM for a shim that runs work itself (backlog item E22).
//!
//! A passthrough is an `exec`, so the shim is gone and signals reach real Git
//! as usual. A handler that creates a worktree in-process is different: if the
//! shim is killed with no handler, its Git children keep running and the
//! journal never gets a Done. [`install`] therefore sets a flag, the same
//! `Arc<AtomicBool>` the clone backend takes as its cancel token, and the
//! backend stops its Git children, keeps what exists and returns for recovery.
//!
//! A signal the parent set to ignored is left ignored.
//! Handlers are installed once per process, only on the path where a handler
//! may run. The handler itself only stores to atomics.

use std::io;
use std::sync::atomic::{AtomicI32, AtomicPtr, Ordering};
use std::sync::Arc;

pub use std::sync::atomic::AtomicBool;

/// The cancel switch. Same type as the clone backend's `CancelToken`.
pub type CancelToken = Arc<AtomicBool>;

/// The signals that cancel a shim operation.
pub const CANCEL_SIGNALS: [libc::c_int; 2] = [libc::SIGINT, libc::SIGTERM];

/// The token the handler sets. Leaked from an `Arc` on first install and never
/// freed, so the handler can use it for the life of the process.
static TOKEN: AtomicPtr<AtomicBool> = AtomicPtr::new(std::ptr::null_mut());

/// The first cancelling signal received, or 0.
static RECEIVED: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_signal(sig: libc::c_int) {
    // Only atomic operations: nothing here may allocate or lock.
    let _ = RECEIVED.compare_exchange(0, sig, Ordering::SeqCst, Ordering::SeqCst);
    let token = TOKEN.load(Ordering::SeqCst);
    if !token.is_null() {
        // SAFETY: a non-null pointer came from `Arc::into_raw` in `install`
        // and that reference is never released.
        unsafe { (*token).store(true, Ordering::SeqCst) };
    }
}

/// Installs handlers for [`CANCEL_SIGNALS`] and returns the token they set.
/// Calling it again returns the same token.
pub fn install() -> io::Result<CancelToken> {
    let existing = TOKEN.load(Ordering::SeqCst);
    if !existing.is_null() {
        // SAFETY: as in `on_signal`; take a counted reference of our own.
        unsafe {
            Arc::increment_strong_count(existing);
            return Ok(Arc::from_raw(existing));
        }
    }
    let token: CancelToken = Arc::new(AtomicBool::new(false));
    // One reference stays with the handler for good.
    let raw = Arc::into_raw(Arc::clone(&token)).cast_mut();
    if TOKEN
        .compare_exchange(
            std::ptr::null_mut(),
            raw,
            Ordering::SeqCst,
            Ordering::SeqCst,
        )
        .is_err()
    {
        // Another thread installed first: drop our extra reference, use theirs.
        // SAFETY: `raw` came from `Arc::into_raw` just above.
        drop(unsafe { Arc::from_raw(raw) });
        return install();
    }
    for sig in CANCEL_SIGNALS {
        // A signal the parent ignores stays ignored (a background job, a
        // launcher): `exec` keeps an ignore but resets a caught handler, so
        // replacing it would change how the passthrough Git reacts.
        if is_ignored(sig)? {
            continue;
        }
        set_handler(
            sig,
            on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t,
        )?;
    }
    Ok(token)
}

/// True when `sig` is currently set to be ignored.
fn is_ignored(sig: libc::c_int) -> io::Result<bool> {
    // SAFETY: with a null new action `sigaction` only reads the current one.
    unsafe {
        let mut old: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(sig, std::ptr::null(), &mut old) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(old.sa_sigaction == libc::SIG_IGN)
    }
}

fn set_handler(sig: libc::c_int, handler: libc::sighandler_t) -> io::Result<()> {
    // SAFETY: `sigaction` is given a zeroed struct with the handler, an empty
    // mask and no flags (no SA_RESTART, so blocking calls wake up).
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = handler;
        libc::sigemptyset(&mut action.sa_mask);
        if libc::sigaction(sig, &action, std::ptr::null_mut()) == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

/// The cancelling signal received since [`install`], if any.
pub fn received() -> Option<libc::c_int> {
    match RECEIVED.load(Ordering::SeqCst) {
        0 => None,
        sig => Some(sig),
    }
}

/// If a cancelling signal arrived, ends the process the way that signal would
/// have ended it without a handler (default disposition, same signal), so the
/// caller's wait status shows the signal. Returns only when none arrived.
pub fn die_if_signalled() {
    let Some(sig) = received() else { return };
    // Failure to restore leaves the exit-status fallback below.
    let _ = set_handler(sig, libc::SIG_DFL);
    // SAFETY: plain libc calls on our own process.
    unsafe {
        libc::raise(sig);
    }
    // A blocked signal returns here: use the shell convention.
    std::process::exit(128 + sig);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test: the state is process-wide.
    #[test]
    fn install_is_idempotent_and_a_signal_sets_the_token_and_is_recorded() {
        assert_eq!(received(), None);
        if is_ignored(libc::SIGTERM).unwrap() {
            // The runner ignores SIGTERM, which the shim must leave alone.
            return;
        }
        let a = install().unwrap();
        let b = install().unwrap();
        assert!(Arc::ptr_eq(&a, &b), "one token per process");
        assert!(!a.load(Ordering::SeqCst));

        // SAFETY: raises a signal in this process; the handler is ours.
        unsafe { libc::raise(libc::SIGTERM) };
        assert!(a.load(Ordering::SeqCst), "SIGTERM must set the token");
        assert_eq!(received(), Some(libc::SIGTERM));

        // The first signal stays recorded; later ones do not replace it.
        unsafe { libc::raise(libc::SIGINT) };
        assert_eq!(received(), Some(libc::SIGTERM));
    }
}
