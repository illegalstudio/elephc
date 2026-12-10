//! Purpose:
//! Owns transaction-scoped large-object descriptors.
//!
//! Called from:
//! - Procedural large-object operations in the pgsql prelude.
//!
//! Key details:
//! - Every access checks the parent connection because libpq invalidates descriptors at transaction boundaries.

use super::*;
use std::collections::HashMap;

const READ: c_int = 0x40000;
const WRITE: c_int = 0x20000;

extern "C" {
    fn strtoul(input: *const c_char, end: *mut *mut c_char, base: c_int) -> std::ffi::c_ulong;
    fn lo_create(conn: Connection, oid: u32) -> u32;
    fn lo_unlink(conn: Connection, oid: u32) -> c_int;
    fn lo_open(conn: Connection, oid: u32, mode: c_int) -> c_int;
    fn lo_close(conn: Connection, fd: c_int) -> c_int;
    fn lo_read(conn: Connection, fd: c_int, data: *mut c_char, len: usize) -> c_int;
    fn lo_write(conn: Connection, fd: c_int, data: *const c_char, len: usize) -> c_int;
    fn lo_lseek64(conn: Connection, fd: c_int, offset: i64, whence: c_int) -> i64;
    fn lo_tell64(conn: Connection, fd: c_int) -> i64;
    fn lo_truncate64(conn: Connection, fd: c_int, size: i64) -> c_int;
}

thread_local! {
    static DESCRIPTORS: RefCell<HashMap<i64, (i64, c_int)>> = RefCell::default();
}

/// Executes against a descriptor whose parent connection is still open.
fn with_lob<T>(id: i64, missing: T, action: impl FnOnce(Connection, c_int) -> T) -> T {
    match DESCRIPTORS.with_borrow(|s| s.get(&id).copied()) {
        Some((owner, fd)) => on_connection(owner, missing, |conn| action(conn, fd)),
        None => missing,
    }
}

/// Uses PHP's end-of-string test for strtoul without reading the returned pointer.
fn parse_oid(input: &CStr) -> Option<u32> {
    let mut end = ptr::null_mut();
    let value = unsafe { strtoul(input.as_ptr(), &mut end, 10) };
    // OID parsing accepts only a complete conversion, including PHP's empty string.
    let terminator = input.to_bytes().as_ptr_range().end.cast::<c_char>();
    (end.cast_const() == terminator).then_some(value as u32)
}

/// Reads the NUL-terminated PHP argument and validates its complete contents.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_lob_parse_oid(input: *const c_char) -> i64 {
    if input.is_null() {
        return -1;
    }
    parse_oid(CStr::from_ptr(input)).map_or(-1, i64::from)
}

/// Creates or unlinks a large object by OID.
#[no_mangle]
pub extern "C" fn elephc_pg_lob_oid(key: i64, oid: i64, unlink: i64) -> i64 {
    on_connection(key, 0, |conn| unsafe {
        if unlink == 0 {
            i64::from(lo_create(conn, oid as u32))
        } else {
            i64::from(lo_unlink(conn, oid as u32) != -1)
        }
    })
}

/// Opens a transaction-scoped descriptor, including ext/pgsql's write-mode fallback.
#[no_mangle]
pub extern "C" fn elephc_pg_lob_open(key: i64, oid: i64, mode: i64, create: i64) -> i64 {
    let fd = on_connection(key, -1, |conn| unsafe {
        let mode = match mode {
            1 => READ,
            2 => WRITE,
            3 => READ | WRITE,
            _ => return -1,
        };
        let mut fd = lo_open(conn, oid as u32, mode);
        if fd == -1 && create != 0 {
            let fresh = lo_create(conn, 0);
            if fresh != 0 {
                fd = lo_open(conn, fresh, mode);
                if fd == -1 {
                    lo_unlink(conn, fresh);
                }
            }
        }
        fd
    });
    if fd == -1 {
        return 0;
    }
    let id = HANDLES.with_borrow_mut(|s| s.key());
    DESCRIPTORS.with_borrow_mut(|s| s.insert(id, (key, fd)));
    id
}

/// Releases the PHP wrapper registry entry. PostgreSQL owns descriptor lifetime.
#[no_mangle]
pub extern "C" fn elephc_pg_lob_release(key: i64) -> i64 {
    DESCRIPTORS
        .try_with(|d| d.borrow_mut().remove(&key).is_some().into())
        .unwrap_or(0)
}

/// Closes, seeks, tells, or truncates an open large object.
#[no_mangle]
pub extern "C" fn elephc_pg_lob_position(key: i64, op: i64, offset: i64, whence: i64) -> i64 {
    with_lob(key, -1, |conn, fd| unsafe {
        match op {
            0 => lo_close(conn, fd).into(),
            1 => lo_lseek64(conn, fd, offset, whence as i32),
            2 => lo_tell64(conn, fd),
            3 => lo_truncate64(conn, fd, offset).into(),
            _ => -1,
        }
    })
}

/// Reads incrementally, limiting allocation when a caller asks for more than exists.
#[no_mangle]
pub extern "C" fn elephc_pg_lob_read(key: i64, length: i64) -> *const c_char {
    if length < 0 {
        return ptr::null();
    }
    with_lob(key, ptr::null(), |conn, fd| {
        let mut output = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let wanted = buf.len().min(length as usize - output.len());
            let n = unsafe { lo_read(conn, fd, buf.as_mut_ptr().cast(), wanted) };
            if n < 0 {
                return ptr::null();
            }
            output.extend_from_slice(&buf[..n as usize]);
            if output.len() == length as usize || (n as usize) < wanted {
                return retain(hex(&output));
            }
        }
    })
}

/// Writes explicitly sized binary data from the extern transport.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_lob_write(key: i64, data: *const c_char) -> i64 {
    let Some(bytes) = unhex(data) else {
        return -1;
    };
    with_lob(key, -1, |conn, fd| {
        lo_write(conn, fd, bytes.as_ptr().cast(), bytes.len()).into()
    })
}

#[cfg(test)]
mod tests {
    use super::parse_oid;
    use std::ffi::CString;

    /// Covers PHP's empty, signed, overflow and incomplete decimal OID cases.
    #[test]
    fn pgsql_lob_decimal_oid_uses_php_unsigned_long_rules() {
        for (text, expected) in [
            ("", Some(0)), ("0", Some(0)), ("\x0b +42", Some(42)),
            ("-1", Some(u32::MAX)), ("4294967296", Some(0)),
            ("-18446744073709551615", Some(1)),
            ("18446744073709551616", Some(u32::MAX)),
            ("-18446744073709551616", Some(u32::MAX)),
            ("+", None), (" ", None), ("+ 4", None), ("--4", None),
            ("4 ", None), ("184467440737095516160x", None),
        ] {
            assert_eq!(parse_oid(&CString::new(text).unwrap()), expected, "{text:?}");
        }
    }
}
