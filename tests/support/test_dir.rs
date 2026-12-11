//! Purpose:
//! One RAII guard for the per-test work directories that test helpers create in the temp dir.
//!
//! Called from:
//! - `tests/codegen/support/` (compile and run helpers), the per-suite `make_test_dir` helpers of
//!   `tests/*.rs`, and `tests/test_dir_tests.rs` (the guard's own regression tests).
//!
//! Key details:
//! - A passing test removes its directory when the guard drops; a test that panics keeps it and
//!   prints its path, because `std::thread::panicking()` is true while the guard unwinds.
//! - `ELEPHC_TEST_KEEP_DIRS=1` (any non-empty value other than `0`) keeps every directory.
//! - The guard must outlive every child process that uses the directory: declare it before the
//!   child handle (locals drop in reverse order) or kill and wait for the child first.
//! - Removal ignores errors (a still-running child or a read-only tree must not fail a test).
//! - Shared caches (`elephc_test_runtime_cache`, `elephc_test_machine_slots_*`) never use it.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DIR_ID: AtomicU64 = AtomicU64::new(0);

/// Owns a unique directory under the temp dir and removes it on drop unless the test failed
/// or `ELEPHC_TEST_KEEP_DIRS` asks to keep it.
#[derive(Debug)]
pub(crate) struct TestDir {
    path: PathBuf,
    /// Keep decision fixed at construction; `None` reads `ELEPHC_TEST_KEEP_DIRS` at drop time.
    keep_decision: Option<bool>,
}

/// Reports whether `ELEPHC_TEST_KEEP_DIRS` asks to keep every work directory.
fn keep_requested() -> bool {
    keep_value_requests_keep(std::env::var_os("ELEPHC_TEST_KEEP_DIRS").as_deref())
}

/// Interprets an `ELEPHC_TEST_KEEP_DIRS` value: unset, empty and `0` mean remove.
pub(crate) fn keep_value_requests_keep(value: Option<&std::ffi::OsStr>) -> bool {
    value.map(|value| !value.is_empty() && value != "0").unwrap_or(false)
}

impl TestDir {
    /// Creates `<temp>/<prefix>_<pid>_<thread>_<n>` and returns its guard.
    pub(crate) fn new(prefix: &str) -> TestDir {
        TestDir::new_in(&std::env::temp_dir(), prefix)
    }

    /// Creates a unique directory named after `prefix` under `base` and returns its guard.
    pub(crate) fn new_in(base: &Path, prefix: &str) -> TestDir {
        let id = NEXT_DIR_ID.fetch_add(1, Ordering::SeqCst);
        let tid = std::thread::current().id();
        let pid = std::process::id();
        let path = base.join(format!("{}_{}_{:?}_{}", prefix, pid, tid, id));
        std::fs::create_dir_all(&path).expect("failed to create the test work directory");
        TestDir { path, keep_decision: None }
    }

    /// Creates a unique directory like [`TestDir::new_in`] whose keep decision is passed in
    /// instead of read from the environment, so removal is testable under any
    /// `ELEPHC_TEST_KEEP_DIRS` setting.
    pub(crate) fn new_with_keep(base: &Path, prefix: &str, keep: bool) -> TestDir {
        let mut dir = TestDir::new_in(base, prefix);
        dir.keep_decision = Some(keep);
        dir
    }

    /// Creates the directory at the exact `path` (with parents) and returns its guard; for
    /// helpers that already build their own unique name.
    pub(crate) fn create(path: PathBuf) -> TestDir {
        std::fs::create_dir_all(&path).expect("failed to create the test work directory");
        TestDir { path, keep_decision: None }
    }

    /// Returns the directory path.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Gives up ownership: the directory stays on disk and its path is returned.
    pub(crate) fn keep(self) -> PathBuf {
        let path = self.path.clone();
        std::mem::forget(self);
        path
    }
}

impl Deref for TestDir {
    type Target = PathBuf;

    /// Lets the guard stand in for its path (`dir.join(..)`, `&dir` as `&Path`).
    fn deref(&self) -> &PathBuf {
        &self.path
    }
}

impl AsRef<Path> for TestDir {
    /// Lets the guard be passed wherever a path is generic over `AsRef<Path>`.
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<std::ffi::OsStr> for TestDir {
    /// Lets the guard be passed as a command argument or environment value.
    fn as_ref(&self) -> &std::ffi::OsStr {
        self.path.as_os_str()
    }
}

impl Drop for TestDir {
    /// Removes the directory after a passing test; keeps it, printing the path, after a panic.
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("test work directory kept for inspection: {}", self.path.display());
        } else if !self.keep_decision.unwrap_or_else(keep_requested) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// A path inside a [`TestDir`] that keeps that directory alive for as long as the path is held.
///
/// Compile helpers return the built executable; returning the bare path would drop the guard (and
/// remove the executable) before the caller runs it.
pub(crate) struct OwnedPath {
    path: PathBuf,
    _dir: TestDir,
}

impl OwnedPath {
    /// Pairs `path` (located under `dir`) with the guard that owns its directory.
    pub(crate) fn new(dir: TestDir, path: PathBuf) -> OwnedPath {
        OwnedPath { path, _dir: dir }
    }
}

impl Deref for OwnedPath {
    type Target = Path;

    /// Borrows the owned path so `&owned` coerces to `&Path`.
    fn deref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for OwnedPath {
    /// Borrows the owned path for APIs generic over `AsRef<Path>`.
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<std::ffi::OsStr> for OwnedPath {
    /// Borrows the owned path as an OS string so it can be passed to `Command::new` and `.arg`.
    fn as_ref(&self) -> &std::ffi::OsStr {
        self.path.as_os_str()
    }
}
