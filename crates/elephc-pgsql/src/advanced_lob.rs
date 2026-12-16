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
    fn PQgetlength(result: ffi::ResultSet, row: c_int, column: c_int) -> c_int;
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
///
/// php-src allocates the whole requested length up front, so it is charged against
/// `memory_limit` before anything is read: an enormous `$length` is php's memory fatal in a
/// compiled program, and a null result where a host can return. The hex transport copy is
/// charged once the real size is known; both charges are released on return.
#[no_mangle]
pub extern "C" fn elephc_pg_lob_read(key: i64, length: i64) -> *const c_char {
    let Ok(length) = usize::try_from(length) else {
        return ptr::null();
    };
    let Some(mut charge) = reserve_read(length) else {
        return ptr::null();
    };
    with_lob(key, ptr::null(), |conn, fd| {
        let mut output = Vec::new();
        loop {
            let wanted = next_chunk(length - output.len(), LOB_CHUNK);
            let Some(chunk) = (unsafe { read_chunk(conn, fd, wanted) }) else {
                return ptr::null();
            };
            output.extend_from_slice(&chunk);
            if output.len() == length || chunk.len() < wanted {
                if !charge.grow(output.len().saturating_mul(2)) {
                    return ptr::null();
                }
                return retain(hex(&output));
            }
        }
    })
}

/// Charges the `length` a `pg_lo_read` request may fill; `None` when the host refused.
fn reserve_read(length: usize) -> Option<elephc_memory_contract::Charge> {
    elephc_memory_contract::Charge::new(length)
}

/// Reads up to `wanted` bytes through the server-side `loread()` function.
///
/// Unlike client-side `lo_read` (whose `PQfn` copies the server-declared length into a
/// caller buffer), the result here is allocated by libpq, and its length is checked
/// against `wanted` before any byte is copied. `None` on any malformed result.
unsafe fn read_chunk(conn: Connection, fd: c_int, wanted: usize) -> Option<Vec<u8>> {
    let (descriptor, size) = (CString::new(fd.to_string()).ok()?, CString::new(wanted.to_string()).ok()?);
    let values = [descriptor.as_ptr(), size.as_ptr()];
    let result = ffi::PQexecParams(
        conn,
        c"SELECT pg_catalog.loread($1::int4, $2::int4)".as_ptr(),
        2,
        ptr::null(),
        values.as_ptr(),
        ptr::null(),
        ptr::null(),
        1,
    );
    if result.is_null() {
        return None;
    }
    let shape = ResultShape {
        status: ffi::PQresultStatus(result),
        rows: ffi::PQntuples(result),
        columns: ffi::PQnfields(result),
        null: ffi::PQgetisnull(result, 0, 0) != 0,
        length: PQgetlength(result, 0, 0),
    };
    let chunk = accept_result(&shape, wanted).map(|got| {
        if got == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(ffi::PQgetvalue(result, 0, 0).cast::<u8>(), got).to_vec()
        }
    });
    ffi::PQclear(result);
    chunk
}

/// The facts about a `loread()` result needed to validate it.
struct ResultShape {
    status: c_int,
    rows: c_int,
    columns: c_int,
    null: bool,
    length: c_int,
}

/// `PGRES_TUPLES_OK`.
const TUPLES_OK: c_int = 2;

/// Returns the byte count of a well-formed single-row, single-bytea-column result
/// no longer than `wanted`; anything else (status, shape, NULL, overlong) is `None`.
fn accept_result(shape: &ResultShape, wanted: usize) -> Option<usize> {
    if shape.status != TUPLES_OK || shape.rows != 1 || shape.columns != 1 || shape.null {
        return None;
    }
    accept_count(shape.length, wanted)
}

/// Size of one `loread()` request, php's default `pg_lo_read` length.
const LOB_CHUNK: usize = 8192;

/// Returns how many bytes to ask `loread()` for: what is left, never more than one chunk.
fn next_chunk(remaining: usize, capacity: usize) -> usize {
    remaining.min(capacity)
}

/// Validates the count `lo_read` returned for a request of `wanted` bytes.
///
/// Negative is a libpq error; more than requested is a protocol violation by the
/// server that must not be used to slice the buffer.
fn accept_count(n: c_int, wanted: usize) -> Option<usize> {
    usize::try_from(n).ok().filter(|got| *got <= wanted)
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
    use super::{accept_count, accept_result, next_chunk, parse_oid, reserve_read, ResultShape};
    use std::ffi::CString;

    /// `pg_lo_read` charges its length against `memory_limit` with no fixed cap in front of
    /// the host, refuses past it, and gives the bytes back when the charge is dropped.
    #[test]
    fn pgsql_lob_read_length_is_charged_against_memory_limit() {
        elephc_memory_contract::fake::reset();
        elephc_memory_contract::fake::set_limit(1 << 30);
        let held = reserve_read(512 * 1024 * 1024).expect("within the host limit");
        assert_eq!(elephc_memory_contract::fake::live(), 512 * 1024 * 1024);
        assert!(reserve_read(768 * 1024 * 1024).is_none(), "past the host limit");
        drop(held);
        assert_eq!(elephc_memory_contract::fake::live(), 0);
        assert!(reserve_read(1 << 30).is_some(), "above the old 256 MiB cap");
        elephc_memory_contract::fake::reset();
    }

    /// Builds a result shape for the validation tests.
    fn shape(status: i32, rows: i32, columns: i32, null: bool, length: i32) -> ResultShape {
        ResultShape { status, rows, columns, null, length }
    }

    /// Only a TUPLES_OK, one-row, one-column, non-NULL result within the request passes.
    #[test]
    fn pgsql_lob_read_result_shape_is_validated() {
        assert_eq!(accept_result(&shape(2, 1, 1, false, 100), 100), Some(100));
        assert_eq!(accept_result(&shape(2, 1, 1, false, 0), 100), Some(0));
        assert_eq!(accept_result(&shape(2, 1, 1, false, 101), 100), None);
        assert_eq!(accept_result(&shape(2, 1, 1, false, -1), 100), None);
        assert_eq!(accept_result(&shape(2, 1, 1, true, 0), 100), None);
        assert_eq!(accept_result(&shape(2, 0, 1, false, 0), 100), None);
        assert_eq!(accept_result(&shape(2, 2, 1, false, 1), 100), None);
        assert_eq!(accept_result(&shape(2, 1, 2, false, 1), 100), None);
        assert_eq!(accept_result(&shape(7, 1, 1, false, 1), 100), None);
        assert_eq!(accept_result(&shape(1, 1, 1, false, 1), 100), None);
    }

    /// A count above the request, or negative, is rejected; counts up to it pass.
    #[test]
    fn pgsql_lob_read_count_is_clamped_to_the_request() {
        assert_eq!(accept_count(0, 8192), Some(0));
        assert_eq!(accept_count(8192, 8192), Some(8192));
        assert_eq!(accept_count(8193, 8192), None);
        assert_eq!(accept_count(i32::MAX, 10), None);
        assert_eq!(accept_count(-1, 8192), None);
        assert_eq!(accept_count(i32::MIN, 0), None);
    }

    /// A chunk never exceeds the buffer or what the caller still wants.
    #[test]
    fn pgsql_lob_read_chunk_never_exceeds_the_buffer() {
        assert_eq!(next_chunk(1_000_000, 8192), 8192);
        assert_eq!(next_chunk(100, 8192), 100);
        assert_eq!(next_chunk(0, 8192), 0);
    }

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
