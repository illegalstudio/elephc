//! Purpose:
//! PHP's `crypt()`: picks the hash a salt names, as php-src's own implementation does, and
//! exposes it to compiled programs through `elephc_crypto_crypt`.
//!
//! Called from:
//! - Compiled PHP programs: `__rt_crypt` calls `elephc_crypto_crypt` through the
//!   `_elephc_crypto_crypt_fn` slot the call site publishes.
//! - The eval interpreter's `crypt()` binding, through [`crypt`].
//!
//! Key details:
//! - PHP passes both strings as C strings, so each ends at its first NUL byte, and the salt
//!   is cut to `CRYPT_SALT_LENGTH` (123) bytes first.
//! - `$1$` is MD5, `$5$` SHA-256, `$6$` SHA-512, `$2?$` bcrypt, and `_` or two characters of
//!   crypt's alphabet DES; anything else, and a salt that starts with `*0` or `*1`, fails.
//! - A failure answers `*0`, or `*1` when the salt starts with `*0`, so a failure string never
//!   equals the salt that produced it.
//! - libc's `crypt()` is never used: its algorithms differ per platform.

mod blowfish;
mod blowfish_tables;
mod des;
mod md5;
mod sha;
#[cfg(test)]
mod tests;

/// The longest salt PHP reads (`CRYPT_SALT_LENGTH`).
pub const SALT_LENGTH: usize = 123;

/// The longest result `crypt()` returns: a failure string or a hash of at most 122 bytes.
pub const MAX_OUTPUT_LEN: usize = SALT_LENGTH - 1;

/// The bytes before the first NUL.
fn c_string(bytes: &[u8]) -> &[u8] {
    bytes.iter().position(|&byte| byte == 0).map_or(bytes, |end| &bytes[..end])
}

/// Whether a byte may be one of the two characters of a traditional DES salt.
fn is_des_salt_char(byte: u8) -> bool {
    matches!(byte, b'.'..=b'9' | b'A'..=b'Z' | b'a'..=b'z')
}

/// The hash `salt` names, or `None` when it names none or the hash refuses it.
fn hash(password: &[u8], salt: &[u8]) -> Option<Vec<u8>> {
    let at = |index: usize| salt.get(index).copied().unwrap_or(0);
    if at(0) == b'*' && matches!(at(1), b'0' | b'1') {
        return None;
    }
    if salt.starts_with(b"$1$") {
        return Some(md5::crypt(password, salt));
    }
    if salt.starts_with(b"$6$") {
        return sha::crypt(sha::Variant::Sha512, password, salt);
    }
    if salt.starts_with(b"$5$") {
        return sha::crypt(sha::Variant::Sha256, password, salt);
    }
    if at(0) == b'$' && at(1) == b'2' && at(2) != 0 && at(3) == b'$' {
        return blowfish::crypt(password, salt);
    }
    if at(0) == b'_' {
        return des::crypt_extended(password, salt);
    }
    if is_des_salt_char(at(0)) && is_des_salt_char(at(1)) {
        return Some(des::crypt_traditional(password, salt));
    }
    None
}

/// PHP's `crypt($string, $salt)`: the hash, or `*0` (`*1` for a salt starting with `*0`).
pub fn crypt(password: &[u8], salt: &[u8]) -> Vec<u8> {
    let password = c_string(password);
    let salt = c_string(&salt[..salt.len().min(SALT_LENGTH)]);
    hash(password, salt).unwrap_or_else(|| {
        if salt.starts_with(b"*0") {
            b"*1".to_vec()
        } else {
            b"*0".to_vec()
        }
    })
}

/// Builds a byte slice from a C pointer and length, treating a zero length as empty whatever
/// the pointer.
///
/// # Safety
/// A non-zero `len` requires `ptr` to address `len` readable bytes.
unsafe fn bytes<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 || ptr.is_null() {
        &[]
    } else {
        // SAFETY: the caller guarantees `len` readable bytes at `ptr`.
        unsafe { std::slice::from_raw_parts(ptr, len) }
    }
}

/// C ABI of [`crypt`]: hashes the password with the salt into the caller's buffer and returns
/// the number of bytes written, never more than `out_cap`.
///
/// The compiled runtime passes a buffer of at least [`MAX_OUTPUT_LEN`] bytes, so the whole
/// result always fits.
///
/// # Safety
/// `password` and `salt` must address `password_len` and `salt_len` readable bytes, and `out`
/// must address `out_cap` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_crypto_crypt(
    password: *const u8,
    password_len: usize,
    salt: *const u8,
    salt_len: usize,
    out: *mut u8,
    out_cap: usize,
) -> usize {
    // SAFETY: the caller guarantees both input ranges.
    let result = crypt(unsafe { bytes(password, password_len) }, unsafe { bytes(salt, salt_len) });
    let len = result.len().min(out_cap);
    if len > 0 {
        // SAFETY: the caller guarantees `out_cap` writable bytes at `out`, and `len <= out_cap`.
        unsafe { std::ptr::copy_nonoverlapping(result.as_ptr(), out, len) };
    }
    len
}
