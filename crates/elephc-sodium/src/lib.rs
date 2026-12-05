//! Purpose:
//! Stable panic-free C ABI for the PHP `ext/sodium` bridge.
//!
//! Called from:
//! - Compiled PHP programs through the `extern "elephc_sodium"` block in
//!   `src/sodium_prelude`, with the managed `libsodium` package supplying the
//!   `crypto_*`/`sodium_*` symbols at final link time.
//! - `cargo test -p elephc-sodium` when `ELEPHC_SODIUM_LIBSODIUM_LIB_DIR` points at a built libsodium.
//!
//! Key details:
//! - PHP strings cross the C boundary as hexadecimal text, because Elephc's `char*`
//!   extern ABI truncates embedded NUL bytes and cryptographic data is binary. The
//!   compiled prelude encodes with `bin2hex` and decodes the packet with `hex2bin`.
//! - The return packet is one of `O<hex>` (success bytes), `M<decimal>` (integer/bool
//!   result), or a single failure letter (`F`, `B`, `H`, `P`, `C`, `I`, `Z`, `E`).
//! - Panics never cross the FFI boundary: they become an `E` packet.

use std::cell::RefCell;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use std::sync::Once;

use crate::ops::Outcome;
use crate::shake::ShakeKind;

mod aes;
mod ffi;
mod ipcrypt;
mod kem;
mod ops;
mod shake;

thread_local! {
    /// Last string returned to PHP. It is replaced on the next call and the
    /// prelude copies it immediately.
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Stores `bytes` in the thread-local output buffer with a trailing NUL and
/// returns the buffer pointer. The pointer stays valid until the next publish.
fn publish(bytes: &[u8]) -> *const u8 {
    OUTPUT.with(|slot| {
        let mut buffer = slot.borrow_mut();
        buffer.clear();
        buffer.extend_from_slice(bytes);
        buffer.push(0);
        buffer.as_ptr()
    })
}

/// Converts a raw C pointer/length pair into bytes.
///
/// # Safety
/// `data` must reference `len` readable bytes when `len` is nonzero.
unsafe fn bytes<'a>(data: *const u8, len: usize) -> Option<&'a [u8]> {
    if len == 0 {
        Some(&[])
    } else if data.is_null() {
        None
    } else {
        Some(std::slice::from_raw_parts(data, len))
    }
}

/// Runs `f`, converting a panic into `fallback`.
fn guarded<T: Copy>(fallback: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

thread_local! {
    /// Packet returned by the most recent call on this thread.
    static PACKET: RefCell<CString> = RefCell::new(CString::default());
}

/// Initializes libsodium exactly once per process.
fn initialize() {
    static INIT: Once = Once::new();
    INIT.call_once(|| unsafe {
        let _ = ffi::sodium_init();
    });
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

/// Encodes one successful byte result as a packet.
fn bytes_packet(bytes: &[u8]) -> String {
    let mut packet = String::with_capacity(bytes.len() * 2 + 1);
    packet.push('O');
    for byte in bytes {
        packet.push_str(&format!("{byte:02x}"));
    }
    packet
}

/// Encodes one integer or boolean result as a packet.
fn integer_packet(value: i64) -> String {
    format!("M{value}")
}

/// Converts one bridge outcome into its wire packet.
fn outcome_packet(outcome: Outcome) -> String {
    match outcome {
        Outcome::Bytes(bytes) => bytes_packet(&bytes),
        Outcome::Integer(value) => integer_packet(value),
        Outcome::False => "F".to_string(),
        Outcome::InvalidBase64 => "B".to_string(),
        Outcome::InvalidHex => "H".to_string(),
        Outcome::InvalidPadding => "P".to_string(),
        Outcome::ConversionFailed => "C".to_string(),
        Outcome::IdentityElement => "I".to_string(),
        Outcome::ZeroScalar => "Z".to_string(),
        Outcome::Internal => "E".to_string(),
    }
}

/// Runs one bridge operation with panic containment.
fn contained(operation: impl FnOnce() -> Outcome) -> *const c_char {
    initialize();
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
    let text = CStr::from_ptr(pointer).to_bytes();
    decode_hex(text)
}

/// Decodes uppercase or lowercase hexadecimal, treating an odd trailing byte as invalid.
fn decode_hex(text: &[u8]) -> Vec<u8> {
    if text.len() % 2 != 0 {
        return Vec::new();
    }
    let mut output = Vec::with_capacity(text.len() / 2);
    let mut index = 0;
    while index + 1 < text.len() {
        let Some(high) = hex_digit(text[index]) else {
            return Vec::new();
        };
        let Some(low) = hex_digit(text[index + 1]) else {
            return Vec::new();
        };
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

/// Runs one named sodium operation over four hexadecimal arguments and three integers.
///
/// # Safety
/// Every pointer must be null or point at a NUL-terminated C string valid for the call.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_call(
    name: *const c_char,
    a0: *const c_char,
    a1: *const c_char,
    a2: *const c_char,
    a3: *const c_char,
    i0: i64,
    i1: i64,
    i2: i64,
) -> *const c_char {
    let name = if name.is_null() {
        String::new()
    } else {
        CStr::from_ptr(name).to_string_lossy().into_owned()
    };
    let mut arguments = [arg_bytes(a0), arg_bytes(a1), arg_bytes(a2), arg_bytes(a3)];
    let result = contained(|| {
        let slices = [
            arguments[0].as_slice(),
            arguments[1].as_slice(),
            arguments[2].as_slice(),
            arguments[3].as_slice(),
        ];
        ops::dispatch(&name, slices, [i0, i1, i2])
    });
    for argument in &mut arguments {
        zeroize_bytes(argument);
    }
    result
}

/// Overwrites a temporary byte buffer with volatile zeroes.
fn zeroize_bytes(bytes: &mut [u8]) {
    for byte in bytes {
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
}

/// Hashes a password with the selected Argon2 algorithm (1 = argon2i, 2 = argon2id).
///
/// # Safety
/// `password` must be null or point at a NUL-terminated hexadecimal string.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_pwhash_str_alg(
    password: *const c_char,
    ops_limit: i64,
    mem_limit: i64,
    algorithm: i64,
) -> *const c_char {
    let mut password = arg_bytes(password);
    let result = contained(|| ops::pwhash_str_alg(&password, ops_limit, mem_limit, algorithm));
    zeroize_bytes(&mut password);
    result
}

/// Derives a key with Argon2 through a dedicated six-register entry point.
///
/// The generic bridge has room for only three integers, while `sodium_crypto_pwhash`
/// needs four; this entry keeps the algorithm as a register instead of encoding it in a
/// string slot.
///
/// # Safety
/// Both pointers must be null or point at a NUL-terminated hexadecimal string.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_pwhash(
    password: *const c_char,
    salt: *const c_char,
    length: i64,
    ops_limit: i64,
    mem_limit: i64,
    algorithm: i64,
) -> *const c_char {
    let mut password = arg_bytes(password);
    let mut salt = arg_bytes(salt);
    let result = contained(|| ops::pwhash(&password, &salt, length, ops_limit, mem_limit, algorithm));
    zeroize_bytes(&mut password);
    zeroize_bytes(&mut salt);
    result
}

/// Returns the linked libsodium version string.
#[no_mangle]
pub extern "C" fn elephc_sodium_version() -> *const c_char {
    initialize();
    stash(ops::version())
}

/// Returns the linked libsodium library major version.
#[no_mangle]
pub extern "C" fn elephc_sodium_version_major() -> i64 {
    initialize();
    ops::version_major()
}

/// Returns the linked libsodium library minor version.
#[no_mangle]
pub extern "C" fn elephc_sodium_version_minor() -> i64 {
    initialize();
    ops::version_minor()
}

/// C ABI: SHAKE128 over `message`, returning `length` output bytes.
///
/// # Safety
/// `message` must reference `message_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_shake128(
    length: usize,
    message: *const u8,
    message_len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let Some(message) = bytes(message, message_len) else {
            return ptr::null();
        };
        match shake::shake128(length, message) {
            Some(output) => publish(&output),
            None => ptr::null(),
        }
    })
}

/// C ABI: SHAKE256 over `message`, returning `length` output bytes.
///
/// # Safety
/// `message` must reference `message_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_shake256(
    length: usize,
    message: *const u8,
    message_len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let Some(message) = bytes(message, message_len) else {
            return ptr::null();
        };
        match shake::shake256(length, message) {
            Some(output) => publish(&output),
            None => ptr::null(),
        }
    })
}

/// C ABI: starts a SHAKE128 state; `domain = -1` selects the standard domain.
#[no_mangle]
pub extern "C" fn elephc_sodium_shake128_init(domain: i64) -> i64 {
    guarded(-1, || shake::init(ShakeKind::Shake128, domain))
}

/// C ABI: starts a SHAKE256 state; `domain = -1` selects the standard domain.
#[no_mangle]
pub extern "C" fn elephc_sodium_shake256_init(domain: i64) -> i64 {
    guarded(-1, || shake::init(ShakeKind::Shake256, domain))
}

/// C ABI: absorbs bytes into a SHAKE128 state; returns 0 or -1.
///
/// # Safety
/// `message` must reference `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_shake128_update(
    handle: i64,
    message: *const u8,
    len: usize,
) -> i64 {
    guarded(-1, || {
        let Some(message) = bytes(message, len) else {
            return -1;
        };
        shake::update(handle, message)
    })
}

/// C ABI: absorbs bytes into a SHAKE256 state; returns 0 or -1.
///
/// # Safety
/// `message` must reference `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_shake256_update(
    handle: i64,
    message: *const u8,
    len: usize,
) -> i64 {
    guarded(-1, || {
        let Some(message) = bytes(message, len) else {
            return -1;
        };
        shake::update(handle, message)
    })
}

/// C ABI: squeezes bytes from a SHAKE128 state, or null on failure.
#[no_mangle]
pub extern "C" fn elephc_sodium_shake128_squeeze(handle: i64, length: usize) -> *const u8 {
    guarded(ptr::null(), || {
        shake::squeeze(handle, length)
            .map(|output| publish(&output))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: squeezes bytes from a SHAKE256 state, or null on failure.
#[no_mangle]
pub extern "C" fn elephc_sodium_shake256_squeeze(handle: i64, length: usize) -> *const u8 {
    guarded(ptr::null(), || {
        shake::squeeze(handle, length)
            .map(|output| publish(&output))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: drops a SHAKE128 state.
#[no_mangle]
pub extern "C" fn elephc_sodium_shake128_drop(handle: i64) {
    let _ = catch_unwind(AssertUnwindSafe(|| shake::drop_state(handle)));
}

/// C ABI: drops a SHAKE256 state.
#[no_mangle]
pub extern "C" fn elephc_sodium_shake256_drop(handle: i64) {
    let _ = catch_unwind(AssertUnwindSafe(|| shake::drop_state(handle)));
}

/// C ABI: TurboSHAKE128 over `message`, returning `length` output bytes.
///
/// # Safety
/// `message` must reference `message_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_turboshake128(
    length: usize,
    message: *const u8,
    message_len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let Some(message) = bytes(message, message_len) else {
            return ptr::null();
        };
        match shake::turboshake128(length, message) {
            Some(output) => publish(&output),
            None => ptr::null(),
        }
    })
}

/// C ABI: TurboSHAKE256 over `message`, returning `length` output bytes.
///
/// # Safety
/// `message` must reference `message_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_turboshake256(
    length: usize,
    message: *const u8,
    message_len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let Some(message) = bytes(message, message_len) else {
            return ptr::null();
        };
        match shake::turboshake256(length, message) {
            Some(output) => publish(&output),
            None => ptr::null(),
        }
    })
}

/// C ABI: starts a TurboSHAKE128 state; `domain = -1` selects the standard domain.
#[no_mangle]
pub extern "C" fn elephc_sodium_turboshake128_init(domain: i64) -> i64 {
    guarded(-1, || shake::init(ShakeKind::TurboShake128, domain))
}

/// C ABI: starts a TurboSHAKE256 state; `domain = -1` selects the standard domain.
#[no_mangle]
pub extern "C" fn elephc_sodium_turboshake256_init(domain: i64) -> i64 {
    guarded(-1, || shake::init(ShakeKind::TurboShake256, domain))
}

/// C ABI: absorbs bytes into a TurboSHAKE128 state; returns 0 or -1.
///
/// # Safety
/// `message` must reference `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_turboshake128_update(
    handle: i64,
    message: *const u8,
    len: usize,
) -> i64 {
    guarded(-1, || {
        let Some(message) = bytes(message, len) else {
            return -1;
        };
        shake::update(handle, message)
    })
}

/// C ABI: absorbs bytes into a TurboSHAKE256 state; returns 0 or -1.
///
/// # Safety
/// `message` must reference `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_turboshake256_update(
    handle: i64,
    message: *const u8,
    len: usize,
) -> i64 {
    guarded(-1, || {
        let Some(message) = bytes(message, len) else {
            return -1;
        };
        shake::update(handle, message)
    })
}

/// C ABI: squeezes bytes from a TurboSHAKE128 state, or null on failure.
#[no_mangle]
pub extern "C" fn elephc_sodium_turboshake128_squeeze(handle: i64, length: usize) -> *const u8 {
    guarded(ptr::null(), || {
        shake::squeeze(handle, length)
            .map(|output| publish(&output))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: squeezes bytes from a TurboSHAKE256 state, or null on failure.
#[no_mangle]
pub extern "C" fn elephc_sodium_turboshake256_squeeze(handle: i64, length: usize) -> *const u8 {
    guarded(ptr::null(), || {
        shake::squeeze(handle, length)
            .map(|output| publish(&output))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: drops a TurboSHAKE128 state.
#[no_mangle]
pub extern "C" fn elephc_sodium_turboshake128_drop(handle: i64) {
    let _ = catch_unwind(AssertUnwindSafe(|| shake::drop_state(handle)));
}

/// C ABI: drops a TurboSHAKE256 state.
#[no_mangle]
pub extern "C" fn elephc_sodium_turboshake256_drop(handle: i64) {
    let _ = catch_unwind(AssertUnwindSafe(|| shake::drop_state(handle)));
}

/// C ABI: formats a 16-byte IPv6 address in canonical textual form.
///
/// # Safety
/// `binary` must reference `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_bin2ip(binary: *const u8, len: usize) -> *const u8 {
    guarded(ptr::null(), || {
        let Some(binary) = bytes(binary, len) else {
            return ptr::null();
        };
        let Ok(address) = <[u8; 16]>::try_from(binary) else {
            return ptr::null();
        };
        // libsodium renders the IPv4-mapped prefix as dotted IPv4, not `::ffff:a.b.c.d`.
        if address[..12] == [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff] {
            return publish(
                format!("{}.{}.{}.{}", address[12], address[13], address[14], address[15])
                    .as_bytes(),
            );
        }
        publish(std::net::Ipv6Addr::from(address).to_string().as_bytes())
    })
}

/// C ABI: parses an IPv4 or IPv6 address into its 16-byte IPv4-mapped IPv6 form.
///
/// # Safety
/// `text` must reference `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_ip2bin(text: *const u8, len: usize) -> *const u8 {
    guarded(ptr::null(), || {
        let Some(text) = bytes(text, len) else {
            return ptr::null();
        };
        let Ok(text) = std::str::from_utf8(text) else {
            return ptr::null();
        };
        // libsodium accepts an IPv6 zone suffix and drops it from the binary form.
        let (address, zone) = match text.split_once('%') {
            Some((address, zone)) => (address, Some(zone)),
            None => (text, None),
        };
        if let Some(zone) = zone {
            if address.contains(':') == false
                || zone.is_empty()
                || !zone
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
            {
                return ptr::null();
            }
        }
        let address = if let Ok(ipv4) = address.parse::<std::net::Ipv4Addr>() {
            ipv4.to_ipv6_mapped().octets()
        } else if let Ok(ipv6) = address.parse::<std::net::Ipv6Addr>() {
            ipv6.octets()
        } else {
            return ptr::null();
        };
        publish(&address)
    })
}

/// C ABI: IPcrypt plain AES-128 encryption.
///
/// # Safety
/// Both pointers must reference their declared readable lengths.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_ipcrypt_encrypt(
    input: *const u8,
    input_len: usize,
    key: *const u8,
    key_len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let (Some(input), Some(key)) = (bytes(input, input_len), bytes(key, key_len)) else {
            return ptr::null();
        };
        ipcrypt::encrypt(input, key)
            .map(|output| publish(&output))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: IPcrypt plain AES-128 decryption.
///
/// # Safety
/// Both pointers must reference their declared readable lengths.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_ipcrypt_decrypt(
    input: *const u8,
    input_len: usize,
    key: *const u8,
    key_len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let (Some(input), Some(key)) = (bytes(input, input_len), bytes(key, key_len)) else {
            return ptr::null();
        };
        ipcrypt::decrypt(input, key)
            .map(|output| publish(&output))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: IPcrypt-ND encryption, publishing `tweak || ciphertext`.
///
/// # Safety
/// All pointers must reference their declared readable lengths.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_ipcrypt_nd_encrypt(
    input: *const u8,
    input_len: usize,
    tweak: *const u8,
    tweak_len: usize,
    key: *const u8,
    key_len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let (Some(input), Some(tweak), Some(key)) = (
            bytes(input, input_len),
            bytes(tweak, tweak_len),
            bytes(key, key_len),
        ) else {
            return ptr::null();
        };
        ipcrypt::nd_encrypt(input, tweak, key)
            .map(|output| publish(&output))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: IPcrypt-ND decryption.
///
/// # Safety
/// Both pointers must reference their declared readable lengths.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_ipcrypt_nd_decrypt(
    input: *const u8,
    input_len: usize,
    key: *const u8,
    key_len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let (Some(input), Some(key)) = (bytes(input, input_len), bytes(key, key_len)) else {
            return ptr::null();
        };
        ipcrypt::nd_decrypt(input, key)
            .map(|output| publish(&output))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: IPcrypt-NDX encryption, publishing `tweak || ciphertext`.
///
/// # Safety
/// All pointers must reference their declared readable lengths.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_ipcrypt_ndx_encrypt(
    input: *const u8,
    input_len: usize,
    tweak: *const u8,
    tweak_len: usize,
    key: *const u8,
    key_len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let (Some(input), Some(tweak), Some(key)) = (
            bytes(input, input_len),
            bytes(tweak, tweak_len),
            bytes(key, key_len),
        ) else {
            return ptr::null();
        };
        ipcrypt::ndx_encrypt(input, tweak, key)
            .map(|output| publish(&output))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: IPcrypt-NDX decryption.
///
/// # Safety
/// Both pointers must reference their declared readable lengths.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_ipcrypt_ndx_decrypt(
    input: *const u8,
    input_len: usize,
    key: *const u8,
    key_len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let (Some(input), Some(key)) = (bytes(input, input_len), bytes(key, key_len)) else {
            return ptr::null();
        };
        ipcrypt::ndx_decrypt(input, key)
            .map(|output| publish(&output))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: IPcrypt-PFX format-preserving encryption.
///
/// # Safety
/// Both pointers must reference their declared readable lengths.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_ipcrypt_pfx_encrypt(
    input: *const u8,
    input_len: usize,
    key: *const u8,
    key_len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let (Some(input), Some(key)) = (bytes(input, input_len), bytes(key, key_len)) else {
            return ptr::null();
        };
        ipcrypt::pfx_encrypt(input, key)
            .map(|output| publish(&output))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: IPcrypt-PFX format-preserving decryption.
///
/// # Safety
/// Both pointers must reference their declared readable lengths.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_ipcrypt_pfx_decrypt(
    input: *const u8,
    input_len: usize,
    key: *const u8,
    key_len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let (Some(input), Some(key)) = (bytes(input, input_len), bytes(key, key_len)) else {
            return ptr::null();
        };
        ipcrypt::pfx_decrypt(input, key)
            .map(|output| publish(&output))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: generates an X-Wing keypair (`secret || public`).
#[no_mangle]
pub extern "C" fn elephc_sodium_kem_keypair() -> *const u8 {
    guarded(ptr::null(), || publish(&kem::xwing_keypair_random()))
}

/// C ABI: derives an X-Wing keypair from a 32-byte seed.
///
/// # Safety
/// `seed` must reference `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_kem_seed_keypair(
    seed: *const u8,
    len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let Some(seed) = bytes(seed, len) else {
            return ptr::null();
        };
        kem::xwing_seed_keypair(seed)
            .map(|keypair| publish(&keypair))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: extracts the X-Wing secret key from a keypair.
///
/// # Safety
/// `keypair` must reference `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_kem_secretkey(
    keypair: *const u8,
    len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let Some(keypair) = bytes(keypair, len) else {
            return ptr::null();
        };
        kem::xwing_secretkey(keypair)
            .map(|key| publish(&key))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: extracts the X-Wing public key from a keypair.
///
/// # Safety
/// `keypair` must reference `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_kem_publickey(
    keypair: *const u8,
    len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let Some(keypair) = bytes(keypair, len) else {
            return ptr::null();
        };
        kem::xwing_publickey(keypair)
            .map(|key| publish(&key))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: X-Wing encapsulation, publishing `ciphertext || shared_secret`.
///
/// # Safety
/// `public_key` must reference `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_kem_enc(
    public_key: *const u8,
    len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let Some(public_key) = bytes(public_key, len) else {
            return ptr::null();
        };
        kem::xwing_enc(public_key)
            .map(|pair| publish(&pair))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: X-Wing decapsulation.
///
/// # Safety
/// Both pointers must reference their declared readable lengths.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_kem_dec(
    ciphertext: *const u8,
    ciphertext_len: usize,
    secret_key: *const u8,
    secret_key_len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let (Some(ciphertext), Some(secret_key)) = (
            bytes(ciphertext, ciphertext_len),
            bytes(secret_key, secret_key_len),
        ) else {
            return ptr::null();
        };
        kem::xwing_dec(ciphertext, secret_key)
            .map(|shared| publish(&shared))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: generates an ML-KEM-768 keypair (`secret || public`).
#[no_mangle]
pub extern "C" fn elephc_sodium_kem_mlkem768_keypair() -> *const u8 {
    guarded(ptr::null(), || publish(&kem::mlkem_keypair_random()))
}

/// C ABI: derives an ML-KEM-768 keypair from a 64-byte seed.
///
/// # Safety
/// `seed` must reference `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_kem_mlkem768_seed_keypair(
    seed: *const u8,
    len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let Some(seed) = bytes(seed, len) else {
            return ptr::null();
        };
        kem::mlkem_seed_keypair(seed)
            .map(|keypair| publish(&keypair))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: extracts the ML-KEM-768 expanded secret key from a keypair.
///
/// # Safety
/// `keypair` must reference `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_kem_mlkem768_secretkey(
    keypair: *const u8,
    len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let Some(keypair) = bytes(keypair, len) else {
            return ptr::null();
        };
        kem::mlkem_secretkey(keypair)
            .map(|key| publish(&key))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: extracts the ML-KEM-768 public key from a keypair.
///
/// # Safety
/// `keypair` must reference `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_kem_mlkem768_publickey(
    keypair: *const u8,
    len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let Some(keypair) = bytes(keypair, len) else {
            return ptr::null();
        };
        kem::mlkem_publickey(keypair)
            .map(|key| publish(&key))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: ML-KEM-768 encapsulation, publishing `ciphertext || shared_secret`.
///
/// # Safety
/// `public_key` must reference `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_kem_mlkem768_enc(
    public_key: *const u8,
    len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let Some(public_key) = bytes(public_key, len) else {
            return ptr::null();
        };
        kem::mlkem_enc(public_key)
            .map(|pair| publish(&pair))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: ML-KEM-768 decapsulation.
///
/// # Safety
/// Both pointers must reference their declared readable lengths.
#[no_mangle]
pub unsafe extern "C" fn elephc_sodium_kem_mlkem768_dec(
    ciphertext: *const u8,
    ciphertext_len: usize,
    secret_key: *const u8,
    secret_key_len: usize,
) -> *const u8 {
    guarded(ptr::null(), || {
        let (Some(ciphertext), Some(secret_key)) = (
            bytes(ciphertext, ciphertext_len),
            bytes(secret_key, secret_key_len),
        ) else {
            return ptr::null();
        };
        kem::mlkem_dec(ciphertext, secret_key)
            .map(|shared| publish(&shared))
            .unwrap_or(ptr::null())
    })
}

/// C ABI: returns the byte length of the last published output, excluding NUL.
#[no_mangle]
pub extern "C" fn elephc_sodium_last_len() -> usize {
    OUTPUT.with(|slot| slot.borrow().len().saturating_sub(1))
}
