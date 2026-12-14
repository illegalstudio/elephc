//! Purpose:
//! The C ABI the compiled hash prelude calls through its `extern "elephc_crypto"` block:
//! algorithm metadata, PBKDF2, HKDF and the mhash compatibility layer.
//!
//! Called from:
//! - Compiled PHP programs, from the functions `crate::hash_prelude` declares in the
//!   compiler (`hash_pbkdf2`, `hash_hkdf`, `hash_hmac_algos`, `mhash*`, ...).
//!
//! Key details:
//! - STRINGS ARE BINARY. Every byte-string argument is a pointer plus an explicit
//!   length, never a NUL-terminated C string: keys, salts and passwords may hold any
//!   byte.
//! - OPERANDS ARE STAGED. An extern call carries few arguments, so the byte-string
//!   operands of a key derivation are copied into per-thread slots first
//!   (`elephc_crypto_operand`) and the operation then reads them by position.
//! - RESULTS LIVE IN A PER-THREAD BUFFER. An operation returns the length of its result
//!   and `elephc_crypto_out_ptr` its address, valid until the same thread's next call
//!   into this module. The buffer is `thread_local!`, never a process global: a thread
//!   can only invalidate a pointer it was itself handed (`tests/ffi_buffer_hygiene.rs`).
//! - A negative return is a refusal the prelude turns into PHP's own error. Every entry
//!   point that does real work runs under `guard`, so a panic becomes
//!   `PRELUDE_ERR_INVALID` instead of unwinding into generated code.

use crate::algos::{canonical, digest_size, is_cryptographic, ALGOS};
use crate::{kdf, mhash, name_str, slice};
use std::cell::RefCell;

/// The operation could not be computed for these arguments (unknown algorithm or id,
/// an out-of-range index).
pub const PRELUDE_ERR_INVALID: i64 = -1;

/// How many staged byte-string operands one operation may read.
const OPERAND_SLOTS: usize = 3;

thread_local! {
    /// The staged byte-string operands of the next operation, by position.
    static OPERANDS: RefCell<[Vec<u8>; OPERAND_SLOTS]> = const {
        RefCell::new([Vec::new(), Vec::new(), Vec::new()])
    };
    /// The result of the calling thread's last operation.
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Runs `operation`, turning a panic into `PRELUDE_ERR_INVALID`: unwinding across the
/// C boundary into generated code is undefined behavior.
fn guard(operation: impl FnOnce() -> i64) -> i64 {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(operation)).unwrap_or(PRELUDE_ERR_INVALID)
}

/// Publishes `bytes` as the calling thread's result and returns its length.
fn publish(bytes: Vec<u8>) -> i64 {
    let length = bytes.len() as i64;
    OUT.with(|out| *out.borrow_mut() = bytes);
    length
}

/// Publishes an optional result, mapping `None` to `PRELUDE_ERR_INVALID`.
fn publish_or_invalid(bytes: Option<Vec<u8>>) -> i64 {
    bytes.map_or(PRELUDE_ERR_INVALID, publish)
}

/// Returns a copy of staged operand `index`.
fn operand(index: usize) -> Vec<u8> {
    OPERANDS.with(|operands| operands.borrow()[index].clone())
}

/// Converts a PHP length to `usize`, refusing negatives. There is no fixed ceiling: the
/// derivation charges its output against `memory_limit`, so an enormous length ends in
/// PHP's memory fatal exactly like an oversized PHP allocation.
fn output_length(length: i64) -> Result<usize, i64> {
    usize::try_from(length).map_err(|_| PRELUDE_ERR_INVALID)
}

/// Stages the byte string `ptr[..len]` as operand `index` of the next operation.
/// An out-of-range index or a negative length is ignored.
///
/// # Safety
/// `ptr` must be valid for `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_crypto_operand(index: i64, ptr: *const u8, len: i64) {
    let (Ok(index), Ok(len)) = (usize::try_from(index), usize::try_from(len)) else {
        return;
    };
    if index >= OPERAND_SLOTS {
        return;
    }
    let bytes = slice(ptr, len).to_vec();
    OPERANDS.with(|operands| operands.borrow_mut()[index] = bytes);
}

/// Address of the calling thread's last result. Valid until that thread's next call
/// into this module; never null, even for an empty result.
#[no_mangle]
pub extern "C" fn elephc_crypto_out_ptr() -> *const u8 {
    OUT.with(|out| out.borrow().as_ptr())
}

/// Classifies an algorithm name: 1 for a cryptographic algorithm (usable for HMAC,
/// PBKDF2 and HKDF), 0 for a checksum, `PRELUDE_ERR_INVALID` for an unknown name.
///
/// # Safety
/// `name_ptr` must be valid for `name_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_crypto_algo_kind(name_ptr: *const u8, name_len: i64) -> i64 {
    let Ok(name_len) = usize::try_from(name_len) else {
        return PRELUDE_ERR_INVALID;
    };
    let name = name_str(name_ptr, name_len);
    match canonical(&name) {
        Some(name) => i64::from(is_cryptographic(name)),
        None => PRELUDE_ERR_INVALID,
    }
}

/// Publishes the canonical name of the algorithm at `index` in PHP's `hash_algos()`
/// order and returns its length, or `PRELUDE_ERR_INVALID` past the end of the list.
#[no_mangle]
pub extern "C" fn elephc_crypto_algo_name(index: i64) -> i64 {
    let name = usize::try_from(index).ok().and_then(|index| ALGOS.get(index));
    publish_or_invalid(name.map(|name| name.as_bytes().to_vec()))
}

/// PHP `hash_pbkdf2()`. Operands: 0 = password, 1 = salt. Publishes the derived key
/// (raw bytes when `binary` is non-zero, lowercase hexits otherwise) and returns its
/// length. `PRELUDE_ERR_INVALID` reports an unknown or non-cryptographic algorithm, a
/// non-positive iteration count or a negative length.
///
/// # Safety
/// `name_ptr` must be valid for `name_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_crypto_pbkdf2(
    name_ptr: *const u8,
    name_len: i64,
    iterations: i64,
    length: i64,
    binary: i64,
) -> i64 {
    let (Ok(name_len), Ok(iterations)) = (usize::try_from(name_len), u64::try_from(iterations))
    else {
        return PRELUDE_ERR_INVALID;
    };
    let length = match output_length(length) {
        Ok(length) => length,
        Err(code) => return code,
    };
    let name = name_str(name_ptr, name_len);
    guard(|| {
        publish_or_invalid(kdf::pbkdf2(
            &name,
            &operand(0),
            &operand(1),
            iterations,
            length,
            binary != 0,
        ))
    })
}

/// PHP `hash_hkdf()`. Operands: 0 = key, 1 = info, 2 = salt. Publishes the raw derived
/// key and returns its length. `PRELUDE_ERR_INVALID` reports an unknown or
/// non-cryptographic algorithm, a negative length, or one above 255 digests.
///
/// # Safety
/// `name_ptr` must be valid for `name_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_crypto_hkdf(name_ptr: *const u8, name_len: i64, length: i64) -> i64 {
    let Ok(name_len) = usize::try_from(name_len) else {
        return PRELUDE_ERR_INVALID;
    };
    let length = match output_length(length) {
        Ok(length) => length,
        Err(code) => return code,
    };
    let name = name_str(name_ptr, name_len);
    guard(|| publish_or_invalid(kdf::hkdf(&name, &operand(0), length, &operand(1), &operand(2))))
}

/// Raw digest size of an algorithm in bytes, or `PRELUDE_ERR_INVALID` for an unknown
/// name.
///
/// # Safety
/// `name_ptr` must be valid for `name_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_crypto_algo_size(name_ptr: *const u8, name_len: i64) -> i64 {
    let Ok(name_len) = usize::try_from(name_len) else {
        return PRELUDE_ERR_INVALID;
    };
    digest_size(&name_str(name_ptr, name_len)).map_or(PRELUDE_ERR_INVALID, |size| size as i64)
}

/// The highest mhash algorithm id: PHP `mhash_count()`.
#[no_mangle]
pub extern "C" fn elephc_crypto_mhash_count() -> i64 {
    mhash::count()
}

/// Publishes the `hash()` algorithm name behind mhash id `id` and returns its length,
/// or `PRELUDE_ERR_INVALID` for an id PHP does not assign.
#[no_mangle]
pub extern "C" fn elephc_crypto_mhash_algo(id: i64) -> i64 {
    publish_or_invalid(mhash::algorithm(id).map(|name| name.as_bytes().to_vec()))
}

/// Publishes the mhash name of id `id` (`"SHA256"`) and returns its length, or
/// `PRELUDE_ERR_INVALID` for an id PHP does not assign.
#[no_mangle]
pub extern "C" fn elephc_crypto_mhash_name(id: i64) -> i64 {
    publish_or_invalid(mhash::name(id).map(|name| name.as_bytes().to_vec()))
}

/// PHP `mhash_keygen_s2k()`. Operands: 0 = password, 1 = salt. Publishes `length` raw
/// key bytes and returns that length. `PRELUDE_ERR_INVALID` reports an unknown id or a
/// negative length.
#[no_mangle]
pub extern "C" fn elephc_crypto_mhash_s2k(id: i64, length: i64) -> i64 {
    let length = match output_length(length) {
        Ok(length) => length,
        Err(code) => return code,
    };
    let Some(algorithm) = mhash::algorithm(id) else {
        return PRELUDE_ERR_INVALID;
    };
    guard(|| publish_or_invalid(mhash::keygen_s2k(algorithm, &operand(0), &operand(1), length)))
}

/// Explains why the local file at `path` does not open for reading: publishes the C
/// library's message for the failure (`No such file or directory`) and returns its
/// length, or `PRELUDE_ERR_INVALID` when the file opens or the failure has no OS code.
///
/// php-src ends its "Failed to open stream" warning with `strerror(errno)`; the prelude
/// asks for that text only after its own `fopen()` has already failed.
///
/// # Safety
/// `path_ptr` must be valid for `path_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_crypto_open_error(path_ptr: *const u8, path_len: i64) -> i64 {
    let Ok(path_len) = usize::try_from(path_len) else {
        return PRELUDE_ERR_INVALID;
    };
    let path = name_str(path_ptr, path_len).into_owned();
    guard(|| match std::fs::File::open(&path) {
        Ok(_) => PRELUDE_ERR_INVALID,
        Err(error) if error.raw_os_error().is_some() => {
            let message = error.to_string();
            let reason = message.split(" (os error ").next().unwrap_or(&message);
            publish(reason.as_bytes().to_vec())
        }
        Err(_) => PRELUDE_ERR_INVALID,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Copies the calling thread's published result of `length` bytes.
    fn result(length: i64) -> Vec<u8> {
        assert!(length >= 0, "operation failed with {length}");
        unsafe { std::slice::from_raw_parts(elephc_crypto_out_ptr(), length as usize).to_vec() }
    }

    /// Stages `bytes` as operand `index`.
    fn stage(index: i64, bytes: &[u8]) {
        unsafe { elephc_crypto_operand(index, bytes.as_ptr(), bytes.len() as i64) };
    }

    /// Algorithm names classify as cryptographic, checksum or unknown, in any case.
    #[test]
    fn algo_kind_classifies_names() {
        let kind = |name: &str| unsafe { elephc_crypto_algo_kind(name.as_ptr(), name.len() as i64) };
        assert_eq!(kind("sha256"), 1);
        assert_eq!(kind("SHA256"), 1);
        assert_eq!(kind("crc32"), 0);
        assert_eq!(kind("xxh3"), 0);
        assert_eq!(kind("nope"), PRELUDE_ERR_INVALID);
    }

    /// The indexed name walk yields PHP's `hash_algos()` list and then stops.
    #[test]
    fn algo_name_walks_the_php_list() {
        let mut names = Vec::new();
        let mut index = 0;
        loop {
            let length = elephc_crypto_algo_name(index);
            if length < 0 {
                break;
            }
            names.push(String::from_utf8(result(length)).unwrap());
            index += 1;
        }
        assert_eq!(names.len(), 60);
        assert_eq!(names.first().map(String::as_str), Some("md2"));
        assert_eq!(names.last().map(String::as_str), Some("haval256,5"));
    }

    /// PBKDF2 reads the staged password and salt; a binary operand keeps its NUL bytes.
    #[test]
    fn pbkdf2_reads_staged_operands() {
        stage(0, b"p");
        stage(1, b"s");
        let length = unsafe { elephc_crypto_pbkdf2("sha1".as_ptr(), 4, 1, 0, 0) };
        assert_eq!(result(length), b"843c87e7eda3ee2f64a61c8d1f997842651ddad0");

        stage(0, b"p\0q");
        let with_nul = unsafe { elephc_crypto_pbkdf2("sha1".as_ptr(), 4, 1, 0, 0) };
        assert_ne!(result(with_nul), b"843c87e7eda3ee2f64a61c8d1f997842651ddad0");
    }

    /// Refusals are negative codes, never a panic: bad algorithm, bad counts, huge output.
    #[test]
    fn refusals_are_status_codes() {
        stage(0, b"p");
        stage(1, b"s");
        unsafe {
            assert_eq!(elephc_crypto_pbkdf2("crc32".as_ptr(), 5, 1, 0, 0), PRELUDE_ERR_INVALID);
            assert_eq!(elephc_crypto_pbkdf2("sha1".as_ptr(), 4, 0, 0, 0), PRELUDE_ERR_INVALID);
            assert_eq!(elephc_crypto_pbkdf2("sha1".as_ptr(), 4, 1, -1, 0), PRELUDE_ERR_INVALID);
            // The charge is refused by the test host, standing in for the memory fatal.
            elephc_memory_contract::fake::set_limit(1 << 20);
            assert_eq!(
                elephc_crypto_pbkdf2("sha1".as_ptr(), 4, 1, i64::MAX, 1),
                PRELUDE_ERR_INVALID
            );
            assert_eq!(elephc_memory_contract::fake::refused(), 1);
            elephc_memory_contract::fake::reset();
            assert_eq!(elephc_crypto_hkdf("sha256".as_ptr(), 6, 8161), PRELUDE_ERR_INVALID);
        }
        assert_eq!(elephc_crypto_mhash_algo(4), PRELUDE_ERR_INVALID);
        assert_eq!(elephc_crypto_mhash_s2k(99, 4), PRELUDE_ERR_INVALID);
    }

    /// A key derivation charges its output against the host and gives it back on return;
    /// past the limit it refuses instead of allocating, with no fixed ceiling in between.
    #[test]
    fn derived_key_output_is_charged_against_memory_limit() {
        elephc_memory_contract::fake::reset();
        elephc_memory_contract::fake::set_limit(64);
        assert_eq!(kdf::pbkdf2("sha1", b"p", b"s", 1, 64, true).unwrap().len(), 64);
        assert_eq!(elephc_memory_contract::fake::live(), 0);
        assert!(kdf::pbkdf2("sha1", b"p", b"s", 1, 65, true).is_none());
        assert!(mhash::keygen_s2k("sha1", b"p", b"s", 64).is_some());
        assert!(mhash::keygen_s2k("sha1", b"p", b"s", 65).is_none());
        assert_eq!(elephc_memory_contract::fake::refused(), 2);
        assert_eq!(elephc_memory_contract::fake::live(), 0);
        // A length far above the old one-GiB cap now reaches the charge, not a ValueError.
        elephc_memory_contract::fake::set_limit(1 << 20);
        assert!(kdf::pbkdf2("sha1", b"p", b"s", 1, 1 << 31, true).is_none());
        assert_eq!(elephc_memory_contract::fake::refused(), 3);
        elephc_memory_contract::fake::reset();
    }

    /// HKDF reads key, info and salt from slots 0, 1 and 2.
    #[test]
    fn hkdf_reads_three_operands() {
        stage(0, b"k");
        stage(1, b"info");
        stage(2, b"salt");
        let length = unsafe { elephc_crypto_hkdf("sha256".as_ptr(), 6, 10) };
        assert_eq!(result(length), [0x92, 0x82, 0xe7, 0xea, 0x47, 0xd8, 0x5a, 0xa0, 0x04, 0x4a]);
    }

    /// A missing file reports the C library's reason; a file that opens reports none.
    #[test]
    fn open_error_names_the_os_reason() {
        let missing = "/nonexistent/elephc-crypto-open-error";
        let length = unsafe { elephc_crypto_open_error(missing.as_ptr(), missing.len() as i64) };
        assert_eq!(result(length), b"No such file or directory");
        let present = env!("CARGO_MANIFEST_DIR");
        assert_eq!(
            unsafe { elephc_crypto_open_error(present.as_ptr(), present.len() as i64) },
            PRELUDE_ERR_INVALID
        );
    }

    /// The mhash entry points agree with PHP's table.
    #[test]
    fn mhash_entry_points_follow_the_table() {
        assert_eq!(elephc_crypto_mhash_count(), 41);
        assert_eq!(result(elephc_crypto_mhash_algo(17)), b"sha256");
        assert_eq!(result(elephc_crypto_mhash_name(7)), b"TIGER");
        stage(0, b"password");
        stage(1, b"");
        assert_eq!(result(elephc_crypto_mhash_s2k(1, 5)), [0x3b, 0xb3, 0x33, 0x81, 0x9d]);
        unsafe {
            assert_eq!(elephc_crypto_algo_size("sha512".as_ptr(), 6), 64);
            assert_eq!(elephc_crypto_algo_size("nope".as_ptr(), 4), PRELUDE_ERR_INVALID);
        }
    }
}
