//! Purpose:
//! `HANDLE_BLOCK_INTERRUPTIONS()`: the critical sections in which an extension must not be
//! killed, because it holds a lock other processes wait for (APCu's cache lock).
//!
//! Called from:
//! - Extensions, through the macros of `zend_macros.h`.
//! - The signal handlers that end a `--web` process on an execution timeout, through the hook the
//!   process entry gives them: the server's (`--max-execution-time`, `SIGALRM`) and the runtime's
//!   (`max_execution_time`, `SIGPROF` or `SIGVTALRM`).
//!
//! Key details:
//! - php-src's zend_signal defers signals while the depth is above zero and delivers them when it
//!   returns to zero. Only the execution timeouts are deferred here.
//! - `elephc_php_ext_defer_timeout` runs inside a signal handler: atomics and `setitimer` only.

use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};

extern "C" {
    /// libc `raise`: sends a signal to the calling thread.
    fn raise(signal: i32) -> i32;
    /// libc `setitimer`: arms one of the process's three interval timers.
    fn setitimer(which: i32, value: *const [i64; 4], old: *mut [i64; 4]) -> i32;
}

/// The execution timeouts' signals with the `setitimer` timer that sends each: `SIGALRM`,
/// `SIGVTALRM` and `SIGPROF`, numbered alike on every supported target.
const TIMEOUTS: [(i32, i32); 3] = [(14, 0), (26, 1), (27, 2)];

/// Seconds an extension gets to leave its critical section, on the expired timer's own clock,
/// before the process ends anyway: one waiting for a lock that is never released is in a critical
/// section too.
const GRACE_SECS: i64 = 5;

/// How many critical sections are open, one inside another.
static DEPTH: AtomicI32 = AtomicI32::new(0);
/// The timeouts that arrived in the open critical section, one bit per entry of `TIMEOUTS`. One
/// that arrives again has used its grace period.
static PENDING: AtomicU32 = AtomicU32::new(0);

/// `HANDLE_BLOCK_INTERRUPTIONS()`: enters a critical section.
#[no_mangle]
pub extern "C" fn elephc_zend_block_interruptions() {
    DEPTH.fetch_add(1, Ordering::SeqCst);
}

/// `HANDLE_UNBLOCK_INTERRUPTIONS()`: leaves a critical section. Leaving the outermost one delivers
/// the timeout deferred meanwhile. An unmatched call changes nothing.
#[no_mangle]
pub extern "C" fn elephc_zend_unblock_interruptions() {
    if DEPTH.load(Ordering::SeqCst) == 0 {
        return;
    }
    if DEPTH.fetch_sub(1, Ordering::SeqCst) != 1 {
        return;
    }
    let pending = PENDING.swap(0, Ordering::SeqCst);
    for (index, (signal, _)) in TIMEOUTS.into_iter().enumerate() {
        if pending & (1 << index) != 0 {
            // SAFETY: raises the signal whose handler asked for the deferral, in this process.
            unsafe { raise(signal) };
        }
    }
}

/// Asked by a timeout's handler before it ends the process: 1 when an extension is in a critical
/// section, and `signal` will come back as it leaves it or after `GRACE_SECS`; 0 when the process
/// may end now. The negated signal instead forgets its deferral, because the program replaced the
/// limit that expired (`set_time_limit()` in an extension's callback); the other timeouts stay.
/// c: hidden
#[no_mangle]
pub extern "C" fn elephc_php_ext_defer_timeout(signal: i32) -> i64 {
    if let Some(index) = TIMEOUTS.iter().position(|(known, _)| -*known == signal) {
        PENDING.fetch_and(!(1 << index), Ordering::SeqCst);
        return 0;
    }
    let Some(index) = TIMEOUTS.iter().position(|(known, _)| *known == signal) else {
        return 0;
    };
    if DEPTH.load(Ordering::SeqCst) == 0 || PENDING.fetch_or(1 << index, Ordering::SeqCst) & (1 << index) != 0 {
        return 0;
    }
    // A `struct itimerval`: no interval, then the seconds and microseconds to the one expiry. The
    // microseconds are zero, so a target whose field is 32 bits wide reads the same value.
    let grace = [0, 0, GRACE_SECS, 0];
    // SAFETY: `grace` outlives the call, and the previous value is not asked for.
    unsafe { setitimer(TIMEOUTS[index].1, &grace, std::ptr::null_mut()) };
    1
}

/// Forgets the sections a fatal error jumped out of, as php-src does when a request starts.
pub(crate) fn reset() {
    DEPTH.store(0, Ordering::SeqCst);
    PENDING.store(0, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A timeout is deferred only inside a critical section and only once per limit, nested
    /// sections count, an unmatched unblock changes nothing, and a new request forgets a section a
    /// fatal error left open.
    #[test]
    fn a_timeout_waits_only_inside_a_critical_section() {
        const SIGPROF: i32 = 27;
        assert_eq!(elephc_php_ext_defer_timeout(SIGPROF), 0);
        elephc_zend_unblock_interruptions();
        assert_eq!(DEPTH.load(Ordering::SeqCst), 0);
        elephc_zend_block_interruptions();
        elephc_zend_block_interruptions();
        elephc_zend_unblock_interruptions();
        assert_eq!(elephc_php_ext_defer_timeout(SIGPROF), 1);
        assert_eq!(elephc_php_ext_defer_timeout(SIGPROF), 0, "the grace period is granted once");
        PENDING.fetch_or(1, Ordering::SeqCst);
        assert_eq!(elephc_php_ext_defer_timeout(-SIGPROF), 0);
        assert_eq!(PENDING.load(Ordering::SeqCst), 1, "only the replaced limit is forgotten");
        assert_eq!(elephc_php_ext_defer_timeout(SIGPROF), 1, "a new limit has its own grace period");
        assert_eq!(elephc_php_ext_defer_timeout(2), 0, "no other signal is deferred");
        reset();
        assert_eq!(elephc_php_ext_defer_timeout(SIGPROF), 0);
        // SAFETY: disarms the timer the deferral armed in the test process.
        unsafe { setitimer(2, &[0; 4], std::ptr::null_mut()) };
    }
}
