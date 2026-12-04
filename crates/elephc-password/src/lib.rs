//! Purpose:
//! Stable panic-free C ABI for the core PHP `password_*` bcrypt provider.
//!
//! Called from:
//! - Compiled PHP programs through the `extern "elephc_password"` block in
//!   `src/password_prelude`.
//! - `cargo test -p elephc-password` for the pure-Rust bcrypt round trip.
//!
//! Key details:
//! - Password and hash strings cross as hexadecimal text, matching the sodium bridge's
//!   binary-safe protocol.
//! - The return packet is `O<hex>` for bytes, `M<decimal>` for integers, or `E` for an
//!   internal failure.
//! - Panics never cross the FFI boundary.

use std::cell::RefCell;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::panic::{catch_unwind, AssertUnwindSafe};

mod ops;

thread_local! {
    /// Packet returned by the most recent call on this thread.
    static PACKET: RefCell<CString> = RefCell::new(CString::default());
}

/// Copies a packet into this thread's cell and returns its pointer.
fn stash(packet: String) -> *const c_char {
    let value = CString::new(packet.replace('\0', "?")).unwrap_or_default();
    PACKET.with(|cell| {
        let mut cell = cell.borrow_mut();
        *cell = value;
        cell.as_ptr()
    })
}

/// Converts one bridge outcome into its wire packet.
fn outcome_packet(outcome: ops::Outcome) -> String {
    match outcome {
        ops::Outcome::Bytes(bytes) => {
            let mut packet = String::with_capacity(bytes.len() * 2 + 1);
            packet.push('O');
            for byte in bytes {
                packet.push_str(&format!("{byte:02x}"));
            }
            packet
        }
        ops::Outcome::Integer(value) => format!("M{value}"),
        ops::Outcome::Internal => "E".to_string(),
    }
}

/// Runs one operation with panic containment.
fn contained(operation: impl FnOnce() -> ops::Outcome) -> *const c_char {
    match catch_unwind(AssertUnwindSafe(operation)) {
        Ok(outcome) => stash(outcome_packet(outcome)),
        Err(_) => stash("E".to_string()),
    }
}

/// Reads one hexadecimal argument as raw bytes.
///
/// # Safety
/// `pointer` must be null or point at a NUL-terminated byte sequence valid for the call.
unsafe fn arg_bytes(pointer: *const c_char) -> Vec<u8> {
    if pointer.is_null() {
        return Vec::new();
    }
    decode_hex(CStr::from_ptr(pointer).to_bytes())
}

/// Decodes uppercase or lowercase hexadecimal, rejecting an odd trailing byte.
fn decode_hex(text: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(text.len() / 2);
    let mut index = 0;
    while index + 1 < text.len() {
        let Some(high) = hex_digit(text[index]) else { return Vec::new() };
        let Some(low) = hex_digit(text[index + 1]) else { return Vec::new() };
        output.push((high << 4) | low);
        index += 2;
    }
    output
}

/// Returns the numeric value of one hexadecimal digit.
fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Hashes a password with PHP's bcrypt provider (`$2y$`, cost 4..=31).
///
/// # Safety
/// `password` must be null or point at a NUL-terminated hexadecimal string.
#[no_mangle]
pub unsafe extern "C" fn elephc_password_hash_bcrypt(
    password: *const c_char,
    cost: i64,
) -> *const c_char {
    let mut password = arg_bytes(password);
    let result = contained(|| ops::hash_bcrypt(&password, cost));
    zeroize(&mut password);
    result
}

/// Verifies a password against a bcrypt hash.
///
/// # Safety
/// Both pointers must be null or point at a NUL-terminated hexadecimal string.
#[no_mangle]
pub unsafe extern "C" fn elephc_password_verify_bcrypt(
    password: *const c_char,
    hash: *const c_char,
) -> *const c_char {
    let mut password = arg_bytes(password);
    let hash = arg_bytes(hash);
    let result = contained(|| ops::verify_bcrypt(&password, &hash));
    zeroize(&mut password);
    result
}

/// Reports whether a bcrypt hash uses a different cost than `cost`.
///
/// # Safety
/// `hash` must be null or point at a NUL-terminated hexadecimal string.
#[no_mangle]
pub unsafe extern "C" fn elephc_password_bcrypt_needs_rehash(
    hash: *const c_char,
    cost: i64,
) -> *const c_char {
    let hash = arg_bytes(hash);
    contained(|| ops::needs_rehash_bcrypt(&hash, cost))
}

/// Hashes a password with Argon2i (1) or Argon2id (2).
///
/// # Safety
/// `password` must be null or point at a NUL-terminated hexadecimal string.
#[no_mangle]
pub unsafe extern "C" fn elephc_password_hash_argon2(
    password: *const c_char,
    algorithm: i64,
    memory_cost: i64,
    time_cost: i64,
    threads: i64,
) -> *const c_char {
    let mut password = arg_bytes(password);
    let result = contained(|| {
        ops::hash_argon2(&password, algorithm, memory_cost, time_cost, threads)
    });
    zeroize(&mut password);
    result
}

/// Verifies a password against an Argon2 PHC hash.
///
/// # Safety
/// Both pointers must be null or point at a NUL-terminated hexadecimal string.
#[no_mangle]
pub unsafe extern "C" fn elephc_password_verify_argon2(
    password: *const c_char,
    hash: *const c_char,
) -> *const c_char {
    let mut password = arg_bytes(password);
    let hash = arg_bytes(hash);
    let result = contained(|| ops::verify_argon2(&password, &hash));
    zeroize(&mut password);
    result
}

/// Overwrites a temporary password buffer.
fn zeroize(bytes: &mut [u8]) {
    for byte in bytes {
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
}
