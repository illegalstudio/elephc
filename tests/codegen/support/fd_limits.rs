//! Purpose:
//! Raises the test process's open-file limit for fixtures that hold hundreds of descriptors.
//!
//! Called from:
//! - Codegen I/O fixtures that open more files than a default `ulimit -n` (256 on macOS) allows.
//!
//! Key details:
//! - Spawned fixtures inherit the raised soft `RLIMIT_NOFILE`. A hard limit below the requested
//!   count cannot be raised, so the caller skips its test (with a note) instead of failing.

/// Raises this process's soft `RLIMIT_NOFILE` towards `max(1024, needed)` so spawned fixtures
/// inherit room for `needed` descriptors. Returns false (after logging why) when the hard limit
/// is too low.
pub(crate) fn ensure_fd_headroom(test: &str, needed: u64) -> bool {
    // SAFETY: getrlimit/setrlimit only read and write the local `rlimit` value.
    let soft = unsafe {
        let mut limit: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) != 0 {
            eprintln!("skipping {test}: getrlimit(RLIMIT_NOFILE) failed");
            return false;
        }
        let wanted = needed.max(1024) as libc::rlim_t;
        if limit.rlim_cur < wanted {
            limit.rlim_cur = wanted.min(limit.rlim_max);
            libc::setrlimit(libc::RLIMIT_NOFILE, &limit);
            libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit);
        }
        limit.rlim_cur as u64
    };
    if soft < needed {
        eprintln!("skipping {test}: RLIMIT_NOFILE soft limit {soft} < {needed}");
        return false;
    }
    true
}
