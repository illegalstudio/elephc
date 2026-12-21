//! Purpose:
//! Byte-transparent SQL statement text for the drivers whose client crates only
//! accept `&str`, so a statement holding bytes that are not valid UTF-8 (an SJIS,
//! GBK or Latin-1 literal under a non-UTF-8 `client_encoding`) reaches the server
//! unchanged, as it does under php.
//!
//! Called from:
//! - `crate::pg`, `crate::pg_libpq` and `crate::my` at the single point where a
//!   statement is handed to the client crate.
//!
//! Key details:
//! - Statement text travels as `&[u8]` from the C ABI down to the client call; every
//!   scanner in between works on bytes.
//! - MySQL needs no bridge at all: the vendored `mysql` crate
//!   (`third_party/mysql-28.0.4`) has `query_iter_bytes` / `send_query_bytes` /
//!   `prep_bytes` taking `&[u8]`.
//! - `tokio-postgres` and `libpq` only have `&str` entry points, so [`wire_str`] is the
//!   single place that bridges the two for PostgreSQL; its SAFETY comment lists what each
//!   crate does with the string.

use std::borrow::Cow;

/// Returns `sql` as the `&str` a client crate wants, without re-encoding it.
///
/// Valid UTF-8 (the overwhelmingly common case) is returned through the checked
/// conversion. Bytes that are not valid UTF-8 are returned as an unchecked `&str`
/// over the same memory so the server receives exactly the caller's bytes.
///
/// The result must only be passed to the PostgreSQL client calls enumerated in the
/// SAFETY comment below; it must never be sliced by character, iterated by `char`, or
/// formatted into a `String`.
pub(crate) fn wire_str(sql: &[u8]) -> &str {
    match std::str::from_utf8(sql) {
        Ok(text) => text,
        // SAFETY: the invalid-UTF-8 `&str` is only handed to the calls below, each read in
        // the exact crate versions pinned by Cargo.lock. In every one the string is used
        // as a byte container and nothing else:
        //
        // tokio-postgres 0.7.18 (+ postgres-protocol 0.6.12):
        //   - `Client::prepare` -> `prepare::prepare` -> `prepare::encode` ->
        //     `frontend::parse`: `query.as_bytes()` into `write_cstr` (rejects a NUL byte,
        //     then `put_slice`). Nothing else touches the text.
        //   - `Client::simple_query` / `simple_query_raw` -> `simple_query::encode` ->
        //     `frontend::query`: `query.as_bytes()` into `write_cstr`, same as above.
        //   - Both also pass the text to a `log` `debug!("... {query}")` Display. The macro
        //     only formats when a logger is installed with debug enabled; this bridge
        //     installs none, and `Display for str` copies bytes with `write_str` (no
        //     `char` iteration) in any case.
        //   - The statement text is not hashed, cached or parsed by the crate.
        //
        // libpq 5.0.2 (feature `libpq-gss`, over libpq-sys 0.8.0):
        //   - `Connection::exec` / `prepare` / `send_query` -> `ffi::to_cstr`:
        //     `CString::from_vec_unchecked(s.as_bytes().to_vec())` (a byte copy) -> `PQexec`
        //     / `PQprepare` / `PQsendQuery`. A NUL byte ends the C string, as in php.
        //   - `log::trace!("... '{query}'")` and `trace_query`, behind `log_enabled!`
        //     (no logger here), format it with `{}` only.
        //   Calling `pq_sys::PQexec` directly would do the same copy; it would need a new
        //   direct `libpq-sys` dependency that cannot be built here, so the crate's own
        //   byte copy is relied on instead.
        //
        // MySQL does not reach this function: the vendored `mysql` crate takes `&[u8]`.
        //
        // The reference never outlives the borrowed input.
        Err(_) => unsafe { std::str::from_utf8_unchecked(sql) },
    }
}

/// Lossy view of statement bytes for bookkeeping that only needs ASCII keywords
/// (transaction-state tracking) or a human-readable echo.
pub(crate) fn lossy(sql: &[u8]) -> Cow<'_, str> {
    String::from_utf8_lossy(sql)
}

/// Finds the first occurrence of `needle` in `haystack`, byte for byte.
pub(crate) fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Valid UTF-8 round-trips through the checked path and invalid bytes keep their
    /// exact byte content.
    #[test]
    fn wire_str_preserves_bytes() {
        assert_eq!(wire_str("SELECT 'é'".as_bytes()), "SELECT 'é'");
        let sjis = [b'S', b' ', 0x83, 0x5c, b'\'', 0xff];
        assert_eq!(wire_str(&sjis).as_bytes(), &sjis);
    }

    /// The subslice search is byte-exact and tolerates invalid UTF-8.
    #[test]
    fn find_subslice_is_byte_exact() {
        assert_eq!(find_subslice(&[0x83, b'$', b'a', b'$'], b"$a$"), Some(1));
        assert_eq!(find_subslice(b"abc", b"d"), None);
        assert_eq!(find_subslice(b"abc", b""), Some(0));
    }
}
