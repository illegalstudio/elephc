//! Purpose:
//! Queries filesystem limits through the host C library.
//!
//! Called from:
//! - Native POSIX lowering and Magician's POSIX adapter.
//!
//! Key details:
//! - A limit may be indeterminate. libc returns -1 in both that case and on errors,
//!   and writes errno only for an error.

use std::ffi::CString;

use crate::{errno_location, posix::record_posix_error};

pub const PATHCONF_FAILED: i64 = -5;
pub const FPATHCONF_FD_OUT_OF_RANGE: i64 = -2;
pub const PATHCONF_EMPTY_PATH: i64 = -3;
pub const PATHCONF_NUL_IN_PATH: i64 = -4;

pub const PATHCONF_EMPTY_PATH_MESSAGE: &str =
    "posix_pathconf(): Argument #1 ($path) must not be empty";
pub const PATHCONF_EMPTY_PATH_MESSAGE_83: &str =
    "posix_pathconf(): Argument #1 ($path) cannot be empty";
pub const PATHCONF_NUL_IN_PATH_MESSAGE: &str =
    "posix_pathconf(): Argument #1 ($path) must not contain any null bytes";
pub const FPATHCONF_FD_RANGE_WARNING: &str =
    "Warning: posix_fpathconf(): Argument #1 ($file_descriptor) must be between 0 and 2147483647\n";
pub const FPATHCONF_CLOSED_STREAM_MESSAGE: &str =
    "posix_fpathconf(): supplied resource is not a valid stream resource";

/// Queries a limit using the pathname bytes supplied by PHP.
pub fn posix_pathconf(path: &[u8], name: i64) -> i64 {
    if path.is_empty() {
        return PATHCONF_EMPTY_PATH;
    }
    let Ok(path) = CString::new(path) else {
        return PATHCONF_NUL_IN_PATH;
    };
    query_limit(|| unsafe { libc::pathconf(path.as_ptr(), name as libc::c_int) })
}

/// Queries a limit using a PHP string borrowed from compiled code.
///
/// # Safety
/// For nonempty input, `path` must point to `len` readable bytes for this call.
#[no_mangle]
pub unsafe extern "C" fn elephc_posix_pathconf(path: *const u8, len: usize, name: i64) -> i64 {
    if len == 0 {
        return PATHCONF_EMPTY_PATH;
    }
    posix_pathconf(unsafe { std::slice::from_raw_parts(path, len) }, name)
}

/// Queries a descriptor; PHP 8.5 validates its range before passing it to libc.
#[no_mangle]
pub extern "C" fn elephc_posix_fpathconf(fd: i64, name: i64, check_range: i64) -> i64 {
    if check_range != 0 && !(0..=i64::from(libc::c_int::MAX)).contains(&fd) {
        record_posix_error(libc::EBADF);
        return FPATHCONF_FD_OUT_OF_RANGE;
    }
    query_limit(|| unsafe { libc::fpathconf(fd as libc::c_int, name as libc::c_int) })
}

fn query_limit(query: impl FnOnce() -> libc::c_long) -> i64 {
    let errno = unsafe { errno_location() };
    let previous_error = unsafe { *errno };
    unsafe { *errno = 0 };
    let result = query();
    let error = unsafe { *errno };
    if result == -1 && error != 0 {
        record_posix_error(error);
        return PATHCONF_FAILED;
    }
    if error == 0 {
        unsafe { *errno = previous_error };
    }
    result
}
