//! Purpose:
//! Lets `--max-execution-time` wait for a hosted PHP extension to leave its critical section, so
//! the process is not killed holding a lock in memory the other workers share.
//!
//! Called from:
//! - The `SIGALRM` handlers of `crate::worker` and `crate::handler_broker`.
//! - The compiled `--web` process entry, which installs the hook when the program hosts extensions.
//!
//! Key details:
//! - The hook lives in the elephc-zend engine, which this bridge cannot link by name: most `--web`
//!   programs do not carry it.
//! - `defer` runs inside a signal handler, and so does the hook.

use std::sync::atomic::{AtomicPtr, Ordering};

/// Takes the signal and answers nonzero when the timeout must wait. The signal then comes back when
/// the extension leaves its critical section, or once its grace period ends.
type DeferHook = extern "C" fn(i32) -> i64;

/// The installed `DeferHook`, or null.
static HOOK: AtomicPtr<()> = AtomicPtr::new(std::ptr::null_mut());

/// Installs the engine's hook, in the master, for every process forked from it.
#[no_mangle]
pub extern "C" fn elephc_web_set_timeout_hook(hook: DeferHook) {
    HOOK.store(hook as *mut (), Ordering::SeqCst);
}

/// Called by a timeout handler before it ends the process. True when it must return instead.
pub(crate) fn defer(signal: libc::c_int) -> bool {
    let hook = HOOK.load(Ordering::SeqCst);
    if hook.is_null() {
        return false;
    }
    // SAFETY: only `elephc_web_set_timeout_hook` stores here, and it takes a `DeferHook`.
    let hook: DeferHook = unsafe { std::mem::transmute(hook) };
    hook(signal) != 0
}
