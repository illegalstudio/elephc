//! Purpose:
//! Wraps libpq's text, bytea, literal and identifier quoting for ext/pgsql.
//!
//! Called from:
//! - The public pg_escape_* functions and metadata-driven DML conversion.
//!
//! Key details:
//! - PHP binary strings cross the C-string ABI in hexadecimal. Every allocation
//!   returned by libpq is released with PQfreemem before returning to PHP.

use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr;

use crate::{ffi, HANDLES};

#[path = "relational_convert.rs"]
mod convert;

extern "C" {
    fn PQescapeString(to: *mut c_char, from: *const c_char, length: usize) -> usize;
    fn PQescapeStringConn(
        conn: ffi::Connection,
        to: *mut c_char,
        from: *const c_char,
        length: usize,
        error: *mut c_int,
    ) -> usize;
    fn PQescapeBytea(from: *const u8, length: usize, out_length: *mut usize) -> *mut u8;
    fn PQescapeByteaConn(conn: ffi::Connection, from: *const u8, length: usize, out_length: *mut usize)
        -> *mut u8;
    fn PQunescapeBytea(from: *const u8, out_length: *mut usize) -> *mut u8;
    fn PQescapeLiteral(conn: ffi::Connection, from: *const c_char, length: usize) -> *mut c_char;
    fn PQescapeIdentifier(conn: ffi::Connection, from: *const c_char, length: usize) -> *mut c_char;
    fn PQfreemem(ptr: *mut c_void);
}

thread_local! { static OUTPUT: RefCell<CString> = RefCell::default(); }

/// Keeps the most recent return value alive until the compiled caller copies it.
fn returned(bytes: Option<Vec<u8>>) -> *const c_char {
    match bytes.and_then(|v| CString::new(v).ok()) {
        Some(text) => OUTPUT.with_borrow_mut(|slot| {
            *slot = text;
            slot.as_ptr()
        }),
        None => ptr::null(),
    }
}

/// Decodes a binary-safe string argument from the prelude.
fn decode_hex(input: &[u8]) -> Option<Vec<u8>> {
    if input.len() % 2 != 0 {
        return None;
    }
    input
        .chunks_exact(2)
        .map(|pair| {
            let high = char::from(pair[0]).to_digit(16)?;
            let low = char::from(pair[1]).to_digit(16)?;
            Some((high * 16 + low) as u8)
        })
        .collect()
}

/// Converts an arbitrary byte string into a NUL-free lowercase hex return value.
fn hex(bytes: &[u8]) -> Vec<u8> {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut result = Vec::with_capacity(bytes.len() * 2);
    for byte in bytes {
        result.push(DIGITS[usize::from(byte >> 4)]);
        result.push(DIGITS[usize::from(byte & 15)]);
    }
    result
}

/// Removes the outer quotes and checks paired quote characters in an already escaped identifier.
fn quoted_identifier(value: &[u8]) -> bool {
    if value.len() <= 2 || value.first() != Some(&b'"') || value.last() != Some(&b'"') {
        return false;
    }
    let mut chars = value[1..value.len() - 1].iter();
    while let Some(byte) = chars.next() {
        if *byte == b'"' && chars.next() != Some(&b'"') {
            return false;
        }
    }
    true
}

/// Quotes bytes in the selected connection's encoding. Modes 4 and 5 are internal:
/// unescape bytea and preserve an already quoted identifier, respectively.
unsafe fn escape(conn: ffi::Connection, mode: i64, bytes: &[u8]) -> Option<Vec<u8>> {
    let mut source = bytes.to_vec();
    source.push(0);
    let ptr = source.as_ptr();
    if mode == 0 {
        let mut out = vec![0u8; bytes.len().checked_mul(2)?.checked_add(1)?];
        let mut error = 0;
        let length = if conn.is_null() {
            PQescapeString(out.as_mut_ptr().cast(), ptr.cast(), bytes.len())
        } else {
            PQescapeStringConn(conn, out.as_mut_ptr().cast(), ptr.cast(), bytes.len(), &mut error)
        };
        if error != 0 {
            return None;
        }
        out.truncate(length);
        return Some(out);
    }
    if mode == 5 && quoted_identifier(bytes) {
        return Some(bytes.to_vec());
    }
    let mut length = 0;
    let buffer = match mode {
        1 if conn.is_null() => PQescapeBytea(ptr, bytes.len(), &mut length),
        1 => PQescapeByteaConn(conn, ptr, bytes.len(), &mut length),
        2 if !conn.is_null() => PQescapeLiteral(conn, ptr.cast(), bytes.len()).cast(),
        3 | 5 if !conn.is_null() => PQescapeIdentifier(conn, ptr.cast(), bytes.len()).cast(),
        4 => PQunescapeBytea(ptr, &mut length),
        _ => return None,
    };
    if buffer.is_null() {
        return None;
    }
    let result = match mode {
        1 => std::slice::from_raw_parts(buffer, length.saturating_sub(1)).to_vec(),
        4 => hex(std::slice::from_raw_parts(buffer, length)),
        _ => CStr::from_ptr(buffer.cast()).to_bytes().to_vec(),
    };
    PQfreemem(buffer.cast());
    Some(result)
}

/// Dispatches the public quoting operations over nullable connection handles.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_escape(key: i64, mode: i64, input: *const c_char) -> *const c_char {
    if input.is_null() {
        return ptr::null();
    }
    let Some(bytes) = decode_hex(CStr::from_ptr(input).to_bytes()) else {
        return ptr::null();
    };
    HANDLES.with_borrow(|store| {
        let conn = match store.connections.get(&key) {
            Some(conn) => conn.0,
            None if key == 0 => ptr::null_mut(),
            _ => return ptr::null(),
        };
        returned(escape(conn, mode, &bytes))
    })
}

/// Converts one scalar with its catalog type and returns the result tagged with
/// its PHP storage type, or with the diagnostic category to raise in the prelude.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_convert_value(
    key: i64,
    ty: *const c_char,
    kind: *const c_char,
    input: *const c_char,
    flags: i64,
) -> *const c_char {
    if ty.is_null() || kind.is_null() || input.is_null() {
        return ptr::null();
    }
    let Some(bytes) = decode_hex(CStr::from_ptr(input).to_bytes()) else {
        return ptr::null();
    };
    HANDLES.with_borrow(|store| {
        let Some(conn) = store.connections.get(&key) else {
            return ptr::null();
        };
        returned(Some(convert::value(
            conn.0,
            CStr::from_ptr(ty).to_bytes(),
            CStr::from_ptr(kind).to_bytes(),
            &bytes,
            flags,
        )))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The C-string envelope preserves every possible PHP string byte.
    #[test]
    fn pgsql_relational_binary_envelope() {
        let input: Vec<u8> = (0..=255).collect();
        assert_eq!(decode_hex(&hex(&input)), Some(input));
        assert_eq!(decode_hex(b"f"), None);
        assert_eq!(decode_hex(b"zz"), None);
    }

    /// DML preserves correctly doubled quotes when an identifier is already escaped.
    #[test]
    fn pgsql_relational_quoted_identifiers() {
        assert!(quoted_identifier(br#""part""name""#));
        assert!(!quoted_identifier(br#""part"name""#));
        assert!(!quoted_identifier(br#""""#));
        assert!(!quoted_identifier(b"part"));
    }
}
