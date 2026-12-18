//! Purpose:
//! Regression tests for the `TestDir` guard that removes per-test work directories.
//!
//! Called from:
//! - `cargo test --test integration test_dir_tests::` through Rust's test harness.
//!
//! Key details:
//! - Covers removal on success, retention on panic, the `ELEPHC_TEST_KEEP_DIRS` value parsing
//!   and `keep()`. The env var itself is not set here (tests run in parallel and every other
//!   helper reads it); removal and keeping are exercised through an explicit keep decision so
//!   the results do not depend on the process environment.

use crate::test_dir::{keep_value_requests_keep, TestDir};
use std::ffi::OsStr;

/// A directory with a file in it disappears when the guard of a passing test drops and no keep
/// was requested, whatever `ELEPHC_TEST_KEEP_DIRS` holds in the process environment.
#[test]
fn directory_is_removed_when_the_test_passes() {
    let dir = TestDir::new_with_keep(&std::env::temp_dir(), "test_dir_guard_pass", false);
    let path = dir.path().to_path_buf();
    std::fs::write(path.join("binary"), b"x").unwrap();
    assert!(path.is_dir());
    drop(dir);
    assert!(!path.exists());
}

/// A guard built with an explicit keep request leaves the directory after a passing test; the
/// test removes it afterwards.
#[test]
fn directory_is_kept_when_keep_is_requested() {
    let dir = TestDir::new_with_keep(&std::env::temp_dir(), "test_dir_guard_keep_req", true);
    let path = dir.path().to_path_buf();
    std::fs::write(path.join("binary"), b"x").unwrap();
    drop(dir);
    assert!(path.join("binary").is_file(), "a requested keep must leave the directory");
    let _ = std::fs::remove_dir_all(&path);
}

/// A guard unwinding because of a panic leaves the directory in place for inspection.
#[test]
fn directory_is_kept_when_the_test_panics() {
    let dir = TestDir::new("test_dir_guard_panic");
    let path = dir.path().to_path_buf();
    std::fs::write(path.join("binary"), b"x").unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _guard = dir;
        panic!("simulated test failure");
    }));
    assert!(result.is_err());
    assert!(path.join("binary").is_file(), "failed test must keep its directory");
    let _ = std::fs::remove_dir_all(&path);
}

/// `keep()` hands the directory back to the caller instead of removing it.
#[test]
fn keep_releases_ownership() {
    let path = TestDir::new("test_dir_guard_keep").keep();
    assert!(path.is_dir());
    let _ = std::fs::remove_dir_all(&path);
}

/// `ELEPHC_TEST_KEEP_DIRS` keeps directories for any value but unset, empty or `0`.
#[test]
fn keep_switch_values_are_interpreted() {
    assert!(!keep_value_requests_keep(None));
    assert!(!keep_value_requests_keep(Some(OsStr::new(""))));
    assert!(!keep_value_requests_keep(Some(OsStr::new("0"))));
    assert!(keep_value_requests_keep(Some(OsStr::new("1"))));
    assert!(keep_value_requests_keep(Some(OsStr::new("yes"))));
}
