//! Purpose:
//! Transfers COPY protocol records through libpq.
//!
//! Called from:
//! - The PHP COPY helpers and the legacy pg_put_line/pg_end_copy pair.
//!
//! Key details:
//! - Hex transport preserves embedded NUL bytes across the Elephc extern ABI.
//! - The blocking read path retains one row at a time.

use super::*;

extern "C" {
    fn PQputCopyData(conn: Connection, data: *const c_char, len: c_int) -> c_int;
    pub(super) fn PQputCopyEnd(conn: Connection, reason: *const c_char) -> c_int;
    pub(super) fn PQgetCopyData(
        conn: Connection,
        row: *mut *mut c_char,
        asynchronous: c_int,
    ) -> c_int;
    fn PQendcopy(conn: Connection) -> c_int;
    fn PQputline(conn: Connection, data: *const c_char) -> c_int;
}

/// Sends a binary-safe row using either the modern or legacy API.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_copy_write(key: i64, text: *const c_char, legacy: i64) -> i64 {
    if text.is_null() {
        return -1;
    }
    on_connection(key, -1, |conn| {
        if legacy != 0 {
            return i64::from(PQputline(conn, text) != -1);
        }
        let Some(bytes) = unhex(text) else {
            return -1;
        };
        let Ok(len) = bytes.len().try_into() else {
            return -1;
        };
        PQputCopyData(conn, bytes.as_ptr().cast(), len).into()
    })
}

/// Ends COPY, optionally draining its command status for pg_copy_from.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_copy_end(key: i64, error: *const c_char, mode: i64) -> i64 {
    on_connection(key, -1, |conn| {
        if mode == 1 {
            return i64::from(PQendcopy(conn) == 0);
        }
        let reason = error;
        let rc = PQputCopyEnd(conn, reason);
        if mode == 2 && rc == 1 {
            return i64::from(drain(conn));
        }
        rc.into()
    })
}

/// Starts a server COPY operation and checks its direction.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_copy_start(
    key: i64,
    query: *const c_char,
    incoming: i64,
) -> i64 {
    if query.is_null() {
        return 0;
    }
    on_connection(key, 0, |conn| {
        if super::super::info::discard_pending(conn) < 0 {
            return 0;
        }
        hooks().note_operation();
        let r = ffi::PQexecParams(
            conn,
            query,
            0,
            ptr::null(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            0,
        );
        if r.is_null() {
            return 0;
        }
        let status = ffi::PQresultStatus(r);
        ffi::PQclear(r);
        i64::from(status == if incoming == 0 { 3 } else { 4 })
    })
}

/// Returns a hex row, an empty end marker, or NULL on COPY failure.
#[no_mangle]
pub extern "C" fn elephc_pg_copy_read(key: i64) -> *const c_char {
    on_connection(key, ptr::null(), |conn| unsafe {
        let mut row = ptr::null_mut();
        let len = PQgetCopyData(conn, &mut row, 0);
        if len == -1 {
            return if drain(conn) {
                c"".as_ptr()
            } else {
                ptr::null()
            };
        }
        if len <= 0 {
            return ptr::null();
        }
        let encoded = hex(std::slice::from_raw_parts(row.cast(), len as usize));
        PQfreemem(row.cast());
        retain(encoded)
    })
}

/// Decodes the escape spelling accepted by COPY's historical E-string null marker.
/// Callers quote the decoded bytes with PQescapeLiteral before including them in SQL.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_copy_marker(input: *const c_char) -> *const c_char {
    if input.is_null() {
        return ptr::null();
    }
    let src = CStr::from_ptr(input).to_bytes();
    let mut out = Vec::with_capacity(src.len());
    let mut pos = 0;
    while pos < src.len() {
        let b = src[pos];
        pos += 1;
        if b != b'\\' {
            out.push(b);
            continue;
        }
        let Some(&escaped) = src.get(pos) else {
            return ptr::null();
        };
        pos += 1;
        let (base, max) = match escaped {
            b'0'..=b'7' => {
                pos -= 1;
                (8, 3)
            }
            b'x' => (16, 2),
            b'u' => (16, 4),
            b'U' => (16, 8),
            _ => {
                out.push(match escaped {
                    b'b' => 8,
                    b'f' => 12,
                    b'n' => 10,
                    b'r' => 13,
                    b't' => 9,
                    _ => escaped,
                });
                continue;
            }
        };
        let mut n = 0u32;
        let mut count = 0;
        while count < max {
            let Some(digit) = src.get(pos).and_then(|c| char::from(*c).to_digit(base)) else {
                break;
            };
            n = (n << if base == 8 { 3 } else { 4 }) | digit;
            pos += 1;
            count += 1;
        }
        if matches!(escaped, b'u' | b'U') {
            if count != max {
                return ptr::null();
            }
            let Some(ch) = char::from_u32(n) else {
                return ptr::null();
            };
            out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
        } else {
            out.push(if count == 0 { escaped } else { n as u8 });
        }
    }
    CString::new(out).map_or(ptr::null(), retain)
}
