//! Releasing build-wide structures when the process is about to exit anyway.
//!
//! The CLI compiles one program and exits. Dropping the codegen state at the end of that build
//! walks millions of heap nodes (types, signatures, the module copy the shared state keeps, the
//! data section) only to hand pages back to an allocator the exit returns to the system at once:
//! about 7 s of the Symfony demo's single-core build. The CLI entry declares that the process ends
//! with the compile ([`process_exits_after_compile`]); [`release`] then forgets the value instead
//! of dropping it. A library caller (tests, the REPL, `elephc test`) compiles many programs in one
//! process and keeps the ordinary drop.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

static EXITS_AFTER_COMPILE: AtomicBool = AtomicBool::new(false);
static FORGOTTEN: AtomicUsize = AtomicUsize::new(0);

/// Declares that this process exits once the current compile ends (the `elephc` CLI's compile
/// command), so build-wide structures need not be torn down.
pub fn process_exits_after_compile() {
    EXITS_AFTER_COMPILE.store(true, Ordering::Relaxed);
}

/// Drops `value`, or forgets it when the process exits after this compile.
pub(crate) fn release<T>(value: T) {
    if EXITS_AFTER_COMPILE.load(Ordering::Relaxed) {
        FORGOTTEN.fetch_add(1, Ordering::Relaxed);
        std::mem::forget(value);
    } else {
        drop(value);
    }
}

/// How many values [`release`] forgot in this process (the regression tests' counter).
pub fn forgotten_count() -> usize {
    FORGOTTEN.load(Ordering::Relaxed)
}

/// Whether `ELEPHC_TEARDOWN_TRACE` asks for the marks.
fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("ELEPHC_TEARDOWN_TRACE").is_some())
}

/// Prints one `[elephc-teardown] <label> at=<microseconds>` line when the trace is on, measured
/// from the first mark (the CLI entry takes it before the compile). Inert otherwise.
pub fn mark(label: &str) {
    if !enabled() {
        return;
    }
    static START: OnceLock<Instant> = OnceLock::new();
    let start = START.get_or_init(Instant::now);
    eprintln!("[elephc-teardown] {label} at={}", start.elapsed().as_micros());
}

/// [`release`], then marks `label`: the mark is emitted by the release site itself, so moving the
/// release later in the build moves the mark with it (the trace test pins that the shared state
/// and the data section are released before the late passes).
pub(crate) fn release_marked<T>(label: &str, value: T) {
    release(value);
    mark(label);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// A library caller keeps the ordinary drop: the value's destructor runs and nothing is
    /// counted as forgotten.
    #[test]
    fn a_library_caller_drops_what_it_releases() {
        if EXITS_AFTER_COMPILE.load(Ordering::Relaxed) {
            return;
        }
        let shared = Arc::new(());
        let before = forgotten_count();
        release(Arc::clone(&shared));
        assert_eq!(Arc::strong_count(&shared), 1);
        assert_eq!(forgotten_count(), before);
    }
}
