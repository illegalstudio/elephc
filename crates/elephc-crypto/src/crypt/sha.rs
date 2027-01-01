//! Purpose:
//! The SHA-256 (`$5$`) and SHA-512 (`$6$`) `crypt()` hashes, as Ulrich Drepper's public-domain
//! specification defines them.
//!
//! Called from:
//! - `crate::crypt::crypt()` for a setting that starts with `$5$` or `$6$`.
//!
//! Key details:
//! - An optional `rounds=N$` follows the prefix. `N` is read like C's `strtoul()`: leading
//!   white space and a sign are accepted, a value that overflows saturates and a negative one
//!   wraps. It counts only when the digits end at a `$`; a count outside 1000..=999999999 then
//!   fails, as in PHP, instead of being clamped as glibc does.
//! - The salt is up to sixteen bytes, ending at the first `$`.
//! - php-src writes the result into a 123-byte buffer and fails when it fills it, which only a
//!   SHA-512 hash with a nine-digit count and a sixteen-byte salt reaches.
//! - The P sequence is as long as the password, so it and the S sequence are charged against
//!   `memory_limit` through `elephc-memory-contract`, as php-src's `do_alloca()` charges them
//!   to the request heap.

use digest::Digest;
use elephc_memory_contract::Charged;

/// crypt's base64 alphabet.
const ITOA64: &[u8; 64] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// The prefix that names an explicit round count.
const ROUNDS_PREFIX: &[u8] = b"rounds=";

/// The round count without `rounds=`.
const ROUNDS_DEFAULT: u64 = 5000;

/// The least and greatest round counts PHP accepts.
const ROUNDS_RANGE: std::ops::RangeInclusive<u64> = 1000..=999_999_999;

/// The longest salt the hash reads.
const SALT_LEN_MAX: usize = 16;

/// The size of php-src's result buffer (`PHP_MAX_SALT_LEN`); a result must leave a byte free.
const BUFFER_LEN: usize = 123;

/// The digest bytes each output group packs, most significant first, and the characters it
/// produces.
type Groups = &'static [([usize; 3], usize)];

/// SHA-256 crypt's output order.
const SHA256_GROUPS: Groups = &[
    ([0, 10, 20], 4), ([21, 1, 11], 4), ([12, 22, 2], 4), ([3, 13, 23], 4), ([24, 4, 14], 4),
    ([15, 25, 5], 4), ([6, 16, 26], 4), ([27, 7, 17], 4), ([18, 28, 8], 4), ([9, 19, 29], 4),
    ([32, 31, 30], 3),
];

/// SHA-512 crypt's output order; index 64 stands for a zero byte.
const SHA512_GROUPS: Groups = &[
    ([0, 21, 42], 4), ([22, 43, 1], 4), ([44, 2, 23], 4), ([3, 24, 45], 4), ([25, 46, 4], 4),
    ([47, 5, 26], 4), ([6, 27, 48], 4), ([28, 49, 7], 4), ([50, 8, 29], 4), ([9, 30, 51], 4),
    ([31, 52, 10], 4), ([53, 11, 32], 4), ([12, 33, 54], 4), ([34, 55, 13], 4), ([56, 14, 35], 4),
    ([15, 36, 57], 4), ([37, 58, 16], 4), ([59, 17, 38], 4), ([18, 39, 60], 4), ([40, 61, 19], 4),
    ([62, 20, 41], 4), ([64, 64, 63], 2),
];

/// Which SHA-2 function a setting names.
#[derive(Clone, Copy)]
pub(super) enum Variant {
    Sha256,
    Sha512,
}

/// Parses an unsigned decimal number as C's `strtoul(text, &end, 10)` does on a 64-bit
/// target, returning the value and where parsing stopped (0 when no digit was read).
fn strtoul(text: &[u8]) -> (u64, usize) {
    let mut index = text.iter().take_while(|byte| matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')).count();
    let negative = match text.get(index) {
        Some(b'-') => {
            index += 1;
            true
        }
        Some(b'+') => {
            index += 1;
            false
        }
        _ => false,
    };
    let digits = text[index.min(text.len())..].iter().take_while(|byte| byte.is_ascii_digit()).count();
    if digits == 0 {
        return (0, 0);
    }
    let mut value: Option<u64> = Some(0);
    for &digit in &text[index..index + digits] {
        value = value.and_then(|v| v.checked_mul(10)).and_then(|v| v.checked_add(u64::from(digit - b'0')));
    }
    let value = match value {
        None => u64::MAX,
        Some(value) if negative => value.wrapping_neg(),
        Some(value) => value,
    };
    (value, index + digits)
}

/// Appends `count` six-bit groups of the 24-bit `value`, least significant first.
fn to64(out: &mut Vec<u8>, mut value: u32, count: usize) {
    for _ in 0..count {
        out.push(ITOA64[(value & 0x3f) as usize]);
        value >>= 6;
    }
}

/// Repeats `digest` over `len` bytes, as the P and S sequences do, in storage charged against
/// `memory_limit`; `None` when the host refuses the charge.
fn repeat(digest: &[u8], len: usize) -> Option<Charged<Vec<u8>>> {
    let mut bytes = elephc_memory_contract::charged_with_capacity(len)?;
    bytes.extend(digest.iter().copied().cycle().take(len));
    Some(bytes)
}

/// Runs the SHA-crypt algorithm with digest `D` and returns the final digest, or `None` when
/// `memory_limit` refuses the password-sized P sequence.
fn digest_rounds<D: Digest>(key: &[u8], salt: &[u8], rounds: u64) -> Option<Vec<u8>> {
    let size = <D as Digest>::output_size();
    let alternate = D::new().chain_update(key).chain_update(salt).chain_update(key).finalize();

    let mut context = D::new().chain_update(key).chain_update(salt);
    let mut remaining = key.len();
    while remaining > size {
        context.update(&alternate);
        remaining -= size;
    }
    context.update(&alternate[..remaining]);
    let mut bits = key.len();
    while bits > 0 {
        if bits & 1 != 0 {
            context.update(&alternate);
        } else {
            context.update(key);
        }
        bits >>= 1;
    }
    let mut result = context.finalize().to_vec();

    let mut key_context = D::new();
    for _ in 0..key.len() {
        key_context.update(key);
    }
    let p_bytes = repeat(&key_context.finalize(), key.len())?;

    let mut salt_context = D::new();
    for _ in 0..16 + usize::from(result[0]) {
        salt_context.update(salt);
    }
    let s_bytes = repeat(&salt_context.finalize(), salt.len())?;

    for round in 0..rounds {
        let mut context = D::new();
        if round & 1 != 0 {
            context.update(&p_bytes[..]);
        } else {
            context.update(&result);
        }
        if round % 3 != 0 {
            context.update(&s_bytes[..]);
        }
        if round % 7 != 0 {
            context.update(&p_bytes[..]);
        }
        if round & 1 != 0 {
            context.update(&result);
        } else {
            context.update(&p_bytes[..]);
        }
        result = context.finalize().to_vec();
    }
    Some(result)
}

/// Hashes `key` with a `$5$` or `$6$` setting, or answers `None` when the round count is out
/// of range or the result would not fit php-src's buffer.
pub(super) fn crypt(variant: Variant, key: &[u8], setting: &[u8]) -> Option<Vec<u8>> {
    let prefix: &[u8] = match variant {
        Variant::Sha256 => b"$5$",
        Variant::Sha512 => b"$6$",
    };
    let mut salt = setting.strip_prefix(prefix).unwrap_or(setting);
    let mut rounds = ROUNDS_DEFAULT;
    let mut custom = false;
    if let Some(number) = salt.strip_prefix(ROUNDS_PREFIX) {
        let (value, end) = strtoul(number);
        if number.get(end) == Some(&b'$') {
            if !ROUNDS_RANGE.contains(&value) {
                return None;
            }
            salt = &number[end + 1..];
            rounds = value;
            custom = true;
        }
    }
    let salt_len = salt.iter().take(SALT_LEN_MAX).take_while(|&&byte| byte != b'$').count();
    let salt = &salt[..salt_len];

    let rounds_text = if custom { format!("rounds={rounds}$") } else { String::new() };
    let (groups, encoded_len) = match variant {
        Variant::Sha256 => (SHA256_GROUPS, 43),
        Variant::Sha512 => (SHA512_GROUPS, 86),
    };
    if prefix.len() + rounds_text.len() + salt.len() + 1 + encoded_len >= BUFFER_LEN {
        return None;
    }

    let mut digest = match variant {
        Variant::Sha256 => digest_rounds::<sha2::Sha256>(key, salt, rounds)?,
        Variant::Sha512 => digest_rounds::<sha2::Sha512>(key, salt, rounds)?,
    };
    // SHA-256's last group reads index 32 and SHA-512's index 64 as a zero byte.
    digest.push(0);

    let mut out = Vec::with_capacity(BUFFER_LEN);
    out.extend_from_slice(prefix);
    out.extend_from_slice(rounds_text.as_bytes());
    out.extend_from_slice(salt);
    out.push(b'$');
    for &([a, b, c], count) in groups {
        let value = (u32::from(digest[a]) << 16) | (u32::from(digest[b]) << 8) | u32::from(digest[c]);
        to64(&mut out, value, count);
    }
    Some(out)
}
