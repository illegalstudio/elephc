//! Purpose:
//! Tracks whether Rust frames are on the native stack and parks an eval destructor's `exit()`
//! that cannot be raised natively yet because such frames are still live.
//!
//! Called from:
//! - `ElephcRuntimeOps` construction and drop, `__elephc_eval_context_free` and native releases.
//! - `crate::ffi::dynamic_destructors` when an eval destructor reports `EvalStatus::Exit`.
//! - Generated `--web` code through `__elephc_eval_take_pending_exit` and
//!   `__elephc_eval_request_begin`.
//!
//! Key details:
//! - The request-ending unwind is a native long jump: it must never cross a Rust frame. While
//!   an activation is live, an eval destructor's `exit()` is parked here instead, every later
//!   eval destructor is skipped (php marks every object destructed), and each native release
//!   reports `EvalStatus::Exit` so the interpreter unwinds its own frames like its own `exit`.
//! - The parked exit is taken by the native caller that finally receives it: the eval status
//!   dispatch, the `--web` epilogue after an eval context is freed, or the handler prologue.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

/// Number of live Rust activations that can call into the native runtime. Signed, so a request
/// start that zeroes it under an activation a native jump abandoned never wraps it around.
static RUST_ACTIVATIONS: AtomicI64 = AtomicI64::new(0);

/// An eval destructor's `exit()` waiting for the native caller to raise it.
static PENDING_EXIT: AtomicBool = AtomicBool::new(false);

/// Marks one Rust activation live for as long as the value exists.
pub(crate) struct RustActivation(());

impl RustActivation {
    /// Records a Rust activation that may call native code which runs destructors.
    pub(crate) fn enter() -> Self {
        RUST_ACTIVATIONS.fetch_add(1, Ordering::Relaxed);
        Self(())
    }
}

impl Drop for RustActivation {
    /// Ends the activation recorded by `enter`.
    fn drop(&mut self) {
        RUST_ACTIVATIONS.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Reports whether any Rust activation is live below the current native frame.
pub(crate) fn rust_frames_active() -> bool {
    RUST_ACTIVATIONS.load(Ordering::Relaxed) > 0
}

/// Parks an `exit()` that Rust frames below prevent from being raised natively now.
pub(crate) fn park_exit() {
    PENDING_EXIT.store(true, Ordering::Relaxed);
}

/// Reports whether an `exit()` is parked.
pub(crate) fn exit_parked() -> bool {
    PENDING_EXIT.load(Ordering::Relaxed)
}

/// Takes the parked `exit()`, returning whether there was one.
pub(crate) fn take_parked_exit() -> bool {
    PENDING_EXIT.swap(false, Ordering::Relaxed)
}

/// Starts a request with no activation and no parked exit: an earlier request's native exit
/// unwind may have abandoned an activation (a compiled `exit` reached from eval code), and an
/// exit no native caller took must not end this request.
fn begin_request() {
    RUST_ACTIVATIONS.store(0, Ordering::Relaxed);
    PENDING_EXIT.store(false, Ordering::Relaxed);
}

/// Lets generated code take a parked eval `exit()`: one when an exit was parked, else zero.
#[cfg(not(test))]
#[no_mangle]
pub extern "C" fn __elephc_eval_take_pending_exit() -> u64 {
    u64::from(take_parked_exit())
}

/// Called by a `--web` handler's prologue, before any eval runs: see `begin_request`.
#[cfg(not(test))]
#[no_mangle]
pub extern "C" fn __elephc_eval_request_begin() {
    begin_request();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Activations nest and unwind, a parked exit is taken exactly once, and a request start
    /// forgets an abandoned activation and a parked exit (one test: the state is process-wide).
    #[test]
    fn activations_parked_exits_and_request_starts() {
        begin_request();
        {
            let _outer = RustActivation::enter();
            let _inner = RustActivation::enter();
            assert!(rust_frames_active());
            assert_eq!(RUST_ACTIVATIONS.load(Ordering::Relaxed), 2);
        }
        assert!(!rust_frames_active());
        park_exit();
        assert!(exit_parked());
        assert!(take_parked_exit());
        assert!(!take_parked_exit());
        let abandoned = RustActivation::enter();
        park_exit();
        begin_request();
        assert!(!rust_frames_active());
        assert!(!exit_parked());
        drop(abandoned);
        assert!(!rust_frames_active());
        begin_request();
    }
}
