//! Purpose:
//! Looks up POSIX user records and owns the bytes returned by the host account database.
//!
//! Called from:
//! - Native POSIX builtin lowering and Magician's POSIX adapters.
//!
//! Key details:
//! - Reentrant libc calls keep field pointers valid in a private buffer.
//! - The native ABI exposes only the leading record fields. The bridge owns and frees the buffer.

use crate::posix::record_posix_error;
use std::ffi::{c_void, CStr};
use std::mem::MaybeUninit;
use std::ptr;

/// Pointer and length of one field backed by the record's private buffer.
#[repr(C)]
struct UserText {
    pointer: *const u8,
    length: usize,
}

/// An owned lookup result whose leading fields form the stable native record.
#[repr(C)]
pub struct PosixUserRecord {
    pub uid: i64,
    pub gid: i64,
    text: [UserText; 5],
    _buffer: Vec<u8>,
}

/// Locates a native string pointer and its byte length in a lookup record.
pub const fn posix_user_text_offsets(index: usize) -> (usize, usize) {
    let base = std::mem::offset_of!(PosixUserRecord, text)
        + index * std::mem::size_of::<UserText>();
    (
        base + std::mem::offset_of!(UserText, pointer),
        base + std::mem::offset_of!(UserText, length),
    )
}

impl PosixUserRecord {
    /// Borrows a field in order: name, passwd, gecos, dir, shell.
    pub fn text(&self, index: usize) -> &[u8] {
        let field = &self.text[index];
        // The lookup placed every nonempty field inside the buffer this record owns.
        unsafe { std::slice::from_raw_parts(field.pointer, field.length) }
    }
}

/// Looks up a user by PHP's integer UID, converted to the host's uid_t.
pub fn posix_user_by_uid(uid: i64) -> Option<PosixUserRecord> {
    lookup_user(|record, buf, len, result| unsafe {
        libc::getpwuid_r(uid as libc::uid_t, record, buf, len, result)
    })
}

/// Looks up a username as C bytes, stopping at the first NUL as PHP does.
pub fn posix_user_by_name(name: &[u8]) -> Option<PosixUserRecord> {
    let mut name = name.split(|byte| *byte == 0).next().unwrap_or_default().to_vec();
    name.push(0);
    lookup_user(|record, buf, len, result| unsafe {
        libc::getpwnam_r(name.as_ptr().cast(), record, buf, len, result)
    })
}

/// Retries a reentrant lookup on ERANGE and preserves its result buffer.
fn lookup_user(
    lookup: impl Fn(*mut libc::passwd, *mut libc::c_char, usize, *mut *mut libc::passwd) -> libc::c_int,
) -> Option<PosixUserRecord> {
    let mut buffer = vec![0u8; 1024];
    loop {
        let mut record = MaybeUninit::<libc::passwd>::uninit();
        let mut result = ptr::null_mut();
        let status = lookup(record.as_mut_ptr(), buffer.as_mut_ptr().cast(), buffer.len(), &mut result);
        if status == libc::ERANGE {
            let len = buffer.len();
            if buffer.try_reserve_exact(len).is_err() {
                record_posix_error(libc::ENOMEM);
                return None;
            }
            buffer.resize(len * 2, 0);
            continue;
        }
        if status != 0 || result.is_null() {
            record_posix_error(status);
            return None;
        }
        // Success initializes the record and returns pointers into buffer.
        let record = unsafe { record.assume_init() };
        let text = [record.pw_name, record.pw_passwd, record.pw_gecos, record.pw_dir, record.pw_shell]
            .map(|pointer| {
                let bytes = if pointer.is_null() {
                    &[][..]
                } else {
                    unsafe { CStr::from_ptr(pointer) }.to_bytes()
                };
                UserText { pointer: bytes.as_ptr(), length: bytes.len() }
            });
        return Some(PosixUserRecord {
            uid: i64::from(record.pw_uid),
            gid: i64::from(record.pw_gid),
            text,
            _buffer: buffer,
        });
    }
}

/// Transfers a successful lookup to the native caller, or returns null on failure.
fn into_native(record: Option<PosixUserRecord>) -> *mut c_void {
    record.map_or(ptr::null_mut(), |record| Box::into_raw(Box::new(record)).cast())
}

/// Returns an owned native record for a UID, or null on failure.
#[no_mangle]
pub extern "C" fn elephc_posix_getpwuid(uid: i64) -> *mut c_void {
    into_native(posix_user_by_uid(uid))
}

/// Returns an owned native record for a username, or null on failure.
///
/// # Safety
///
/// A nonzero length requires a valid readable byte range of that length.
#[no_mangle]
pub unsafe extern "C" fn elephc_posix_getpwnam(name: *const u8, length: usize) -> *mut c_void {
    let name = if length == 0 { &[] } else { unsafe { std::slice::from_raw_parts(name, length) } };
    into_native(posix_user_by_name(name))
}

/// Releases an owned record and its lookup buffer. A null record is accepted.
///
/// # Safety
///
/// A nonnull pointer must come from a native user lookup and be released once.
#[no_mangle]
pub unsafe extern "C" fn elephc_posix_user_free(record: *mut c_void) {
    if !record.is_null() {
        drop(unsafe { Box::from_raw(record.cast::<PosixUserRecord>()) });
    }
}
