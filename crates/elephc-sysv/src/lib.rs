//! Purpose: provide host System V IPC for generated PHP programs.
//! Called from: the System V prelude over the C ABI.
//! Key details: iOS builds carry no references to host IPC functions.

#![cfg(any(target_os = "linux", target_os = "macos"))]
mod semaphore;
mod shared;

use std::cell::{Cell, RefCell};
use std::ffi::{c_char, CStr, CString, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

unsafe extern "C" {
    fn sysv_send(id: i32, message: *mut u8, len: usize, blocking: i32) -> i32;
    fn sysv_receive(id: i32, message: *mut u8, len: usize, ty: i64, flags: i32) -> i64;
}

thread_local! {
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static RECEIVED_TYPE: Cell<i64> = const { Cell::new(0) };
}

/// Returns the pointer to the most recent result for immediate binary-safe copying.
#[no_mangle]
pub extern "C" fn elephc_sysv_output() -> *const u8 {
    OUTPUT.with_borrow(|bytes| bytes.as_ptr())
}

/// Returns libc's message for a syscall errno for immediate copying into a PHP warning.
#[no_mangle]
pub extern "C" fn elephc_sysv_error_message(error: i64) -> *const c_char {
    unsafe { libc::strerror(error as i32) }
}

/// Computes a native IPC key from an existing path and the project byte.
#[no_mangle]
pub unsafe extern "C" fn elephc_sysv_ftok(
    path: *const c_char,
    project: i64,
    roots: *const c_char,
) -> i64 {
    let roots = CStr::from_ptr(roots).to_bytes();
    if roots.is_empty() {
        return libc::ftok(path, project as i32) as i64;
    }
    let Ok(path) = Path::new(OsStr::from_bytes(CStr::from_ptr(path).to_bytes())).canonicalize()
    else {
        return -1;
    };
    let allowed = roots
        .split(|&byte| byte == b':')
        .filter(|root| !root.is_empty())
        .filter_map(|root| Path::new(OsStr::from_bytes(root)).canonicalize().ok())
        .any(|root| path.starts_with(root));
    if !allowed {
        return -1;
    }
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return -1;
    };
    libc::ftok(path.as_ptr(), project as i32) as i64
}

/// Reserves a message envelope with an eight-byte native long prefix.
fn envelope(size: i64) -> Option<Vec<u8>> {
    let len = usize::try_from(size).ok()?.checked_add(8)?;
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(len).ok()?;
    Some(buffer)
}

/// Copies the type and binary payload into the kernel's message format.
#[no_mangle]
pub unsafe extern "C" fn elephc_sysv_send(
    id: i64,
    ty: i64,
    data: *const u8,
    len: i64,
    blocking: i64,
) -> i64 {
    let Some(mut buf) = envelope(len) else {
        return libc::ENOMEM.into();
    };
    buf.extend_from_slice(&ty.to_ne_bytes());
    buf.extend_from_slice(std::slice::from_raw_parts(data, len as usize));
    sysv_send(id as i32, buf.as_mut_ptr(), len as usize, blocking as i32).into()
}

/// Returns the payload length or negative errno, retaining type and payload on this thread.
#[no_mangle]
pub unsafe extern "C" fn elephc_sysv_receive(id: i64, ty: i64, max: i64, flags: i64) -> i64 {
    let Some(mut buf) = envelope(max) else {
        return -i64::from(libc::ENOMEM);
    };
    let len = sysv_receive(id as i32, buf.as_mut_ptr(), max as usize, ty, flags as i32);
    if len >= 0 {
        buf.set_len(8 + len as usize);
        RECEIVED_TYPE.set(i64::from_ne_bytes(buf[..8].try_into().unwrap()));
        buf.drain(..8);
        OUTPUT.with_borrow_mut(|out| *out = buf);
    }
    len
}

/// Returns the type from the most recent successful receive on this thread.
#[no_mangle]
pub extern "C" fn elephc_sysv_message_type() -> i64 {
    RECEIVED_TYPE.get()
}
