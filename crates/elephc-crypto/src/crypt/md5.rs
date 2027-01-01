//! Purpose:
//! The MD5-based `crypt()` hash of a `$1$` setting, as Poul-Henning Kamp's md5crypt defines it.
//!
//! Called from:
//! - `crate::crypt::crypt()` for a setting that starts with `$1$`.
//!
//! Key details:
//! - The salt is up to eight bytes after `$1$`, ending at the first `$`; any byte is accepted.
//! - The result is `$1$`, the salt, `$` and 22 characters of crypt's base64.
//! - md5crypt's bit loop feeds the first byte of a digest buffer it has just cleared, so that
//!   byte is always zero.

use md5::{Digest, Md5};

/// crypt's base64 alphabet.
const ITOA64: &[u8; 64] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// md5crypt's magic prefix.
const MAGIC: &[u8] = b"$1$";

/// The digest bytes each output group packs, most significant first.
const GROUPS: [[usize; 3]; 5] = [[0, 6, 12], [1, 7, 13], [2, 8, 14], [3, 9, 15], [4, 10, 5]];

/// Appends the `count` low six-bit groups of `value`, least significant first.
fn to64(out: &mut Vec<u8>, mut value: u32, count: usize) {
    for _ in 0..count {
        out.push(ITOA64[(value & 0x3f) as usize]);
        value >>= 6;
    }
}

/// Hashes `password` with a `$1$` setting.
pub(super) fn crypt(password: &[u8], setting: &[u8]) -> Vec<u8> {
    let rest = setting.strip_prefix(MAGIC).unwrap_or(setting);
    let salt_len = rest.iter().take(8).take_while(|&&byte| byte != b'$').count();
    let salt = &rest[..salt_len];

    let mut alternate = Md5::new();
    alternate.update(password);
    alternate.update(salt);
    alternate.update(password);
    let mut digest: [u8; 16] = alternate.finalize().into();

    let mut context = Md5::new();
    context.update(password);
    context.update(MAGIC);
    context.update(salt);
    let mut remaining = password.len();
    while remaining > 0 {
        let take = remaining.min(16);
        context.update(&digest[..take]);
        remaining -= take;
    }
    digest = [0; 16];
    let mut bits = password.len();
    while bits != 0 {
        if bits & 1 != 0 {
            context.update(&digest[..1]);
        } else {
            context.update(&password[..1]);
        }
        bits >>= 1;
    }
    digest = context.finalize().into();

    for round in 0..1000 {
        let mut context = Md5::new();
        if round & 1 != 0 {
            context.update(password);
        } else {
            context.update(digest);
        }
        if round % 3 != 0 {
            context.update(salt);
        }
        if round % 7 != 0 {
            context.update(password);
        }
        if round & 1 != 0 {
            context.update(digest);
        } else {
            context.update(password);
        }
        digest = context.finalize().into();
    }

    let mut out = Vec::with_capacity(MAGIC.len() + salt.len() + 1 + 22);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(salt);
    out.push(b'$');
    for [a, b, c] in GROUPS {
        let value = (u32::from(digest[a]) << 16) | (u32::from(digest[b]) << 8) | u32::from(digest[c]);
        to64(&mut out, value, 4);
    }
    to64(&mut out, u32::from(digest[11]), 2);
    out
}
