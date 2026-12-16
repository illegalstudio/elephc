//! Purpose:
//! A machine-wide pool of CPU tokens shared by every test process of every session.
//!
//! Called from:
//! - `tests/codegen/support/` (compile, assemble, link and run phases) and `tests/web_tests.rs`
//!   (the CLI compile) through [`acquire`].
//!
//! Key details:
//! - libtest runs one thread per CPU in each test binary and several sessions share one
//!   machine, so the number of simultaneously CPU-bound phases is unbounded. This pool caps it:
//!   `N` lock files under one fixed per-user directory in the temp dir, each taken with an
//!   advisory `flock`. `N` defaults to the CPU count; `ELEPHC_TEST_MACHINE_SLOTS=<n>` overrides
//!   it and `0` disables the limiter. It is disabled by default under CI (one job per machine).
//! - Advisory locks belong to the open file description, so they are released when the guard is
//!   dropped (including during a panic unwind) and by the kernel when the process dies: a
//!   crashed or killed test never leaks a token.
//! - Acquisition is re-entrant per thread: a test that compiles twice, or a phase that calls
//!   another phase, holds one token, never two, so a pool of one cannot deadlock on itself.
//! - Waiters poll with a jittered backoff from a per-waiter starting slot, so every waiter has
//!   the same chance at each free slot: a short session competing with a long one gets a share
//!   proportional to its waiting threads instead of queueing behind it. There is no FIFO order.
//! - Waiting is bounded (`ELEPHC_TEST_MACHINE_SLOT_WAIT_SECS`, default 900): a thread that
//!   waits longer proceeds without a token, so a pathological test that holds a token while
//!   waiting for another thread's token degrades to unlimited concurrency instead of hanging.
//! - Hold a token only around CPU-bound work: never across network waits, sleeps or fixture
//!   readiness polling.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// A fixed set of lock files; holding the `flock` on one of them is holding a token.
pub(crate) struct SlotPool {
    dir: PathBuf,
    slots: usize,
}

/// The locked file behind a token; closing it releases the `flock`. `None` is a token that
/// holds nothing (limiter disabled, unusable directory, or the bounded wait ran out).
struct Token {
    _file: Option<File>,
}

/// A held token, released when the last guard sharing it drops.
pub(crate) struct SlotGuard {
    token: Rc<Token>,
}

thread_local! {
    /// The token this thread holds per pool directory; nested acquisitions share it, so the
    /// lock outlives the outermost guard if the guards drop out of order.
    static HELD: RefCell<HashMap<PathBuf, Weak<Token>>> = RefCell::new(HashMap::new());
}

/// Distinguishes waiters of one process so they start probing from different slots.
static WAITER_SEQ: AtomicU64 = AtomicU64::new(0);

impl SlotPool {
    /// Creates a pool of `slots` lock files under `dir`; the files appear on first use.
    pub(crate) fn new(dir: PathBuf, slots: usize) -> Self {
        Self { dir, slots }
    }

    /// Opens (creating on demand) the lock file of one slot.
    fn open_slot(&self, index: usize) -> Option<File> {
        fs::create_dir_all(&self.dir).ok()?;
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join(format!("slot_{index}")))
            .ok()
    }

    /// Takes one free slot without waiting, or returns `None` when every slot is held.
    ///
    /// A pool whose directory cannot be created yields a guard that holds nothing, so a
    /// read-only temp dir degrades to "no limit" instead of failing the test.
    pub(crate) fn try_acquire(&self) -> Option<SlotGuard> {
        if self.slots == 0 {
            return Some(SlotGuard::empty());
        }
        let start = self.start_slot();
        let mut opened_any = false;
        for offset in 0..self.slots {
            let index = (start + offset) % self.slots;
            let Some(file) = self.open_slot(index) else { continue };
            opened_any = true;
            if lock_exclusive_nonblocking(&file) {
                return Some(SlotGuard { token: Rc::new(Token { _file: Some(file) }) });
            }
        }
        if opened_any { None } else { Some(SlotGuard::empty()) }
    }

    /// Picks this waiter's first slot so concurrent waiters do not all probe slot zero.
    fn start_slot(&self) -> usize {
        let seq = WAITER_SEQ.fetch_add(1, Ordering::Relaxed);
        let mixed = (std::process::id() as u64)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .wrapping_add(seq.wrapping_mul(0xBF58_476D_1CE4_E5B9));
        ((mixed >> 17) as usize) % self.slots.max(1)
    }

    /// Blocks until a slot is free or `max_wait` elapses, then returns the guard.
    ///
    /// Re-entrant: when the calling thread already holds a token of this pool the call returns
    /// at once with a guard that holds nothing extra. After `max_wait` the call returns an
    /// empty guard (see the module docs on why bounded waiting beats a possible deadlock).
    pub(crate) fn acquire(&self, max_wait: Duration) -> SlotGuard {
        let key = self.dir.clone();
        let shared = HELD.with(|held| held.borrow().get(&key).and_then(Weak::upgrade));
        if let Some(token) = shared {
            return SlotGuard { token };
        }
        let deadline = Instant::now() + max_wait;
        let mut pause_ms = 2u64;
        let guard = loop {
            if let Some(guard) = self.try_acquire() {
                break guard;
            }
            if Instant::now() >= deadline {
                break SlotGuard::empty();
            }
            let jitter = WAITER_SEQ.fetch_add(1, Ordering::Relaxed) % (pause_ms / 2 + 1);
            std::thread::sleep(Duration::from_millis(pause_ms + jitter));
            pause_ms = (pause_ms * 2).min(25);
        };
        HELD.with(|held| {
            held.borrow_mut().insert(key, Rc::downgrade(&guard.token));
        });
        guard
    }
}

impl SlotGuard {
    /// A guard that holds no lock: the limiter is disabled or could not be used.
    fn empty() -> Self {
        Self { token: Rc::new(Token { _file: None }) }
    }

    /// Reports whether this guard (or a nested one it shares with) owns a real `flock`.
    #[cfg(test)]
    fn holds_lock(&self) -> bool {
        self.token._file.is_some()
    }
}

/// Takes an exclusive advisory lock without blocking; `true` when this call now owns it.
fn lock_exclusive_nonblocking(file: &File) -> bool {
    use std::os::unix::io::AsRawFd;
    // SAFETY: `flock` only reads the descriptor, which `file` keeps open for the call.
    unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

/// Returns the per-user directory that holds the machine-wide lock files.
fn pool_dir() -> PathBuf {
    if let Some(explicit) = std::env::var_os("ELEPHC_TEST_MACHINE_SLOT_DIR") {
        return PathBuf::from(explicit);
    }
    // SAFETY: `geteuid` has no preconditions.
    let uid = unsafe { libc::geteuid() };
    let dir = std::env::temp_dir().join(format!("elephc_test_machine_slots_{uid}"));
    if owned_private_dir(&dir, uid) {
        dir
    } else {
        // The predictable name is taken by somebody else's directory: lock files there would be
        // theirs to hold forever. Fall back to a private per-process pool, which limits nothing
        // across processes but never blocks on a stranger.
        std::env::temp_dir().join(format!("elephc_test_machine_slots_{uid}_{}", std::process::id()))
    }
}

/// Creates `path` with mode 0700 when absent and reports whether it is a real directory owned by `uid`.
fn owned_private_dir(path: &Path, uid: u32) -> bool {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let mut builder = fs::DirBuilder::new();
    builder.mode(0o700);
    let _ = builder.create(path);
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && meta.uid() == uid => {
            if meta.mode() & 0o077 != 0 {
                let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
            }
            true
        }
        _ => false,
    }
}

/// Returns the configured token count: the env override, or the CPU count. `0` disables.
///
/// Under CI (the `CI` variable is set) the default is disabled: a CI job owns its machine, so
/// there is no other session to share it with and nextest already bounds concurrency.
fn configured_slots() -> usize {
    match std::env::var("ELEPHC_TEST_MACHINE_SLOTS").ok().and_then(|raw| raw.trim().parse().ok()) {
        Some(slots) => slots,
        None if std::env::var_os("CI").is_some() => 0,
        None => std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4),
    }
}

/// Returns the longest wait for a token before proceeding without one.
fn configured_wait() -> Duration {
    let secs = std::env::var("ELEPHC_TEST_MACHINE_SLOT_WAIT_SECS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .unwrap_or(900);
    Duration::from_secs(secs)
}

/// Takes one machine-wide token for the CPU-bound phase the caller is about to run.
///
/// Drop the returned guard when the phase ends. Disabled (`ELEPHC_TEST_MACHINE_SLOTS=0`) it
/// returns immediately. See the module docs for the contract.
pub(crate) fn acquire() -> SlotGuard {
    static POOL: OnceLock<SlotPool> = OnceLock::new();
    let pool = POOL.get_or_init(|| SlotPool::new(pool_dir(), configured_slots()));
    if pool.slots == 0 {
        return SlotGuard::empty();
    }
    pool.acquire(configured_wait())
}

/// Returns the directory a pool lives in; used by the limiter's own tests.
#[cfg(test)]
fn scratch_pool_dir(tag: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "elephc_slot_test_{tag}_{}_{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At most `N` holders exist at once, and dropping a guard frees its slot.
    #[test]
    fn pool_admits_at_most_n_holders_and_releases_on_drop() {
        let dir = scratch_pool_dir("cap");
        let pool = SlotPool::new(dir.clone(), 3);
        let a = pool.try_acquire().expect("first slot");
        let b = pool.try_acquire().expect("second slot");
        let c = pool.try_acquire().expect("third slot");
        assert!(pool.try_acquire().is_none(), "a fourth holder must be refused");
        drop(b);
        let d = pool.try_acquire().expect("the released slot is reusable");
        assert!(pool.try_acquire().is_none());
        drop((a, c, d));
        assert!(pool.try_acquire().is_some());
        let _ = fs::remove_dir_all(dir);
    }

    /// A panic while holding a token releases it during the unwind.
    #[test]
    fn token_is_released_when_the_holder_panics() {
        let dir = scratch_pool_dir("panic");
        let pool = SlotPool::new(dir.clone(), 1);
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = pool.try_acquire().expect("the only slot");
            panic!("simulated test failure");
        }));
        assert!(outcome.is_err());
        assert!(pool.try_acquire().is_some(), "the slot must be free after the unwind");
        let _ = fs::remove_dir_all(dir);
    }

    /// A thread that already holds the only token can acquire again without blocking, and
    /// the token is only free once the outermost guard drops.
    #[test]
    fn nested_acquisition_on_one_thread_does_not_deadlock() {
        let dir = scratch_pool_dir("nested");
        let pool = SlotPool::new(dir.clone(), 1);
        let outer = pool.acquire(Duration::from_secs(60));
        let inner = pool.acquire(Duration::from_secs(60));
        drop(outer);
        assert!(pool.try_acquire().is_none(), "the inner guard still covers the token");
        drop(inner);
        assert!(pool.try_acquire().is_some());
        let _ = fs::remove_dir_all(dir);
    }

    /// A second thread waits for the token and gets it as soon as the holder drops, with no
    /// reliance on how long that takes: the holder releases only after the waiter has started.
    #[test]
    fn a_waiting_thread_proceeds_when_the_holder_releases() {
        let dir = scratch_pool_dir("wait");
        let pool = std::sync::Arc::new(SlotPool::new(dir.clone(), 1));
        let held = pool.acquire(Duration::from_secs(60));
        let started = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let waiter = {
            let pool = pool.clone();
            let started = started.clone();
            std::thread::spawn(move || {
                started.store(true, Ordering::SeqCst);
                let guard = pool.acquire(Duration::from_secs(600));
                guard.holds_lock()
            })
        };
        while !started.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        drop(held);
        assert!(waiter.join().unwrap(), "the waiter must end up holding a real token");
        let _ = fs::remove_dir_all(dir);
    }

    /// A zero-slot pool never blocks and never creates lock files.
    #[test]
    fn zero_slots_disable_the_pool() {
        let dir = scratch_pool_dir("zero");
        let pool = SlotPool::new(dir.clone(), 0);
        let _a = pool.acquire(Duration::from_secs(1));
        let _b = pool.try_acquire().expect("disabled pool never refuses");
        assert!(!Path::new(&dir).exists());
    }
}
