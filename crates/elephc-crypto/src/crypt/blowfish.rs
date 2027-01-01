//! Purpose:
//! bcrypt for `crypt()`'s `$2a$`, `$2b$`, `$2x$` and `$2y$` settings: the EksBlowfish key
//! setup, the 64-fold encryption of "OrpheanBeholderScryDoubt", and bcrypt's own base64.
//!
//! Called from:
//! - `crate::crypt::crypt()` for a setting that starts with `$2`, a letter and `$`.
//!
//! Key details:
//! - The setting must be `$2<a|b|x|y>$` with a two-digit cost from 04 to 31, then 22 salt
//!   characters of bcrypt's alphabet; anything else fails (`None`), as in PHP.
//! - `$2x$` reproduces the historical sign-extension bug for key bytes with the high bit set,
//!   and `$2a$` deviates from the correct algorithm for the passwords that bug made collide,
//!   both as Solar Designer's crypt_blowfish does.
//! - The key is the password's bytes up to its first NUL, followed by that NUL, repeated to 72
//!   bytes.

use super::blowfish_tables::{INIT_P, INIT_S};

/// bcrypt's base64 alphabet, which orders digits after the letters unlike crypt's.
const ITOA64: &[u8; 64] = b"./ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

/// "OrpheanBeholderScryDoubt" as six big-endian words.
const MAGIC: [u32; 6] = [0x4f727068, 0x65616e42, 0x65686f6c, 0x64657253, 0x63727944, 0x6f756274];

/// The least cost a setting may name: PHP refuses `$2y$00$` to `$2y$03$`.
const MIN_LOG_ROUNDS: u32 = 4;

/// The Blowfish state bcrypt expands.
struct State {
    p: [u32; 18],
    s: [[u32; 256]; 4],
}

impl State {
    /// Blowfish's round function: the four S-box words the bytes of `x` select.
    fn f(&self, x: u32) -> u32 {
        let [a, b, c, d] = x.to_be_bytes();
        (self.s[0][a as usize].wrapping_add(self.s[1][b as usize]) ^ self.s[2][c as usize])
            .wrapping_add(self.s[3][d as usize])
    }

    /// Encrypts one 64-bit block, given as its two halves.
    fn encrypt(&self, mut l: u32, mut r: u32) -> (u32, u32) {
        l ^= self.p[0];
        for round in (0..16).step_by(2) {
            r ^= self.f(l) ^ self.p[round + 1];
            l ^= self.f(r) ^ self.p[round + 2];
        }
        (r ^ self.p[17], l)
    }

    /// Re-keys every P and S word by chaining encryptions from a zero block, XORing the salt's
    /// words into the block before each encryption when `salt` is given.
    fn expand(&mut self, salt: Option<&[u32; 4]>) {
        let (mut l, mut r) = (0u32, 0u32);
        let mut turn = 0;
        let mut next = |l: &mut u32, r: &mut u32, state: &State| {
            if let Some(salt) = salt {
                *l ^= salt[turn];
                *r ^= salt[turn + 1];
                turn ^= 2;
            }
            (*l, *r) = state.encrypt(*l, *r);
        };
        for i in (0..18).step_by(2) {
            next(&mut l, &mut r, self);
            self.p[i] = l;
            self.p[i + 1] = r;
        }
        for b in 0..4 {
            for i in (0..256).step_by(2) {
                next(&mut l, &mut r, self);
                self.s[b][i] = l;
                self.s[b][i + 1] = r;
            }
        }
    }
}

/// The bug and safety flags of one `$2?$` subtype, or `None` for a letter bcrypt does not
/// define: bit 0 asks for the sign-extension bug, bit 1 for the `$2a$` countermeasure.
pub(super) fn subtype_flags(letter: u8) -> Option<u8> {
    match letter {
        b'a' => Some(2),
        b'b' | b'y' => Some(0),
        b'x' => Some(1),
        _ => None,
    }
}

/// Decodes one character of bcrypt's base64, or `None` for any other byte.
fn decode_char(byte: u8) -> Option<u32> {
    ITOA64.iter().position(|&c| c == byte).map(|value| value as u32)
}

/// Decodes the 22 salt characters into 16 bytes, refusing any byte outside the alphabet.
fn decode_salt(text: &[u8]) -> Option<[u8; 16]> {
    let mut out = [0u8; 16];
    let mut chars = text.iter().map(|&byte| decode_char(byte));
    let mut next = || chars.next().flatten();
    let mut written = 0;
    while written < 16 {
        let (c1, c2) = (next()?, next()?);
        out[written] = ((c1 << 2) | ((c2 & 0x30) >> 4)) as u8;
        written += 1;
        if written == 16 {
            break;
        }
        let c3 = next()?;
        out[written] = (((c2 & 0x0f) << 4) | ((c3 & 0x3c) >> 2)) as u8;
        written += 1;
        let c4 = next()?;
        out[written] = (((c3 & 0x03) << 6) | c4) as u8;
        written += 1;
    }
    Some(out)
}

/// Encodes bytes in bcrypt's base64, without padding.
fn encode(bytes: &[u8], out: &mut Vec<u8>) {
    for chunk in bytes.chunks(3) {
        let c1 = u32::from(chunk[0]);
        out.push(ITOA64[(c1 >> 2) as usize]);
        let mut carry = (c1 & 0x03) << 4;
        let Some(&c2) = chunk.get(1) else {
            out.push(ITOA64[carry as usize]);
            break;
        };
        carry |= u32::from(c2) >> 4;
        out.push(ITOA64[carry as usize]);
        carry = (u32::from(c2) & 0x0f) << 2;
        let Some(&c3) = chunk.get(2) else {
            out.push(ITOA64[carry as usize]);
            break;
        };
        carry |= u32::from(c3) >> 6;
        out.push(ITOA64[carry as usize]);
        out.push(ITOA64[(u32::from(c3) & 0x3f) as usize]);
    }
}

/// Expands the password into eighteen key words, as crypt_blowfish's `BF_set_key()` does.
///
/// Returns the words the main loop XORs into P, and the words the first key setup uses, which
/// differ only when the `$2a$` countermeasure flips bit 16 of the first word.
pub(super) fn expand_key(key: &[u8], flags: u8) -> ([u32; 18], [u32; 18]) {
    let bug = flags & 1 != 0;
    let safety: u32 = if flags & 2 != 0 { 0x10000 } else { 0 };
    let (mut sign, mut diff) = (0u32, 0u32);
    let mut expanded = [0u32; 18];
    // The key cycles through the password and its terminating NUL.
    let mut cycle = key.iter().copied().chain(std::iter::once(0)).cycle();
    for word in expanded.iter_mut() {
        let (mut correct, mut buggy) = (0u32, 0u32);
        for j in 0..4 {
            let byte = cycle.next().unwrap_or(0);
            correct = (correct << 8) | u32::from(byte);
            buggy = (buggy << 8) | (byte as i8 as i32 as u32);
            if j != 0 {
                sign |= buggy & 0x80;
            }
        }
        diff |= correct ^ buggy;
        *word = if bug { buggy } else { correct };
    }
    let mut initial = expanded;
    diff |= diff >> 16;
    diff &= 0xffff;
    diff += 0xffff;
    sign <<= 9;
    sign &= !diff & safety;
    initial[0] ^= sign;
    (expanded, initial)
}

/// Hashes `key` with a `$2?$NN$` bcrypt setting, or answers `None` for a malformed setting.
pub(super) fn crypt(key: &[u8], setting: &[u8]) -> Option<Vec<u8>> {
    let at = |index: usize| setting.get(index).copied().unwrap_or(0);
    let flags = subtype_flags(at(2))?;
    let (tens, units) = (at(4), at(5));
    if at(0) != b'$'
        || at(1) != b'2'
        || at(3) != b'$'
        || !(b'0'..=b'3').contains(&tens)
        || !units.is_ascii_digit()
        || (tens == b'3' && units > b'1')
        || at(6) != b'$'
    {
        return None;
    }
    let log_rounds = u32::from(tens - b'0') * 10 + u32::from(units - b'0');
    if log_rounds < MIN_LOG_ROUNDS {
        return None;
    }
    let salt_text = setting.get(7..29)?;
    let salt_bytes = decode_salt(salt_text)?;
    let mut salt = [0u32; 4];
    for (word, chunk) in salt.iter_mut().zip(salt_bytes.chunks(4)) {
        *word = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
    }

    let (expanded, initial) = expand_key(key, flags);
    let mut state = State { p: [0; 18], s: INIT_S };
    for (p, (init, key_word)) in state.p.iter_mut().zip(INIT_P.iter().zip(initial)) {
        *p = init ^ key_word;
    }
    state.expand(Some(&salt));

    let salt_words = [salt[0], salt[1], salt[2], salt[3]];
    for _ in 0..(1u64 << log_rounds) {
        for (p, key_word) in state.p.iter_mut().zip(expanded) {
            *p ^= key_word;
        }
        state.expand(None);
        for (index, p) in state.p.iter_mut().enumerate() {
            *p ^= salt_words[index % 4];
        }
        state.expand(None);
    }

    let mut digest = [0u8; 24];
    for pair in 0..3 {
        let (mut l, mut r) = (MAGIC[pair * 2], MAGIC[pair * 2 + 1]);
        for _ in 0..64 {
            (l, r) = state.encrypt(l, r);
        }
        digest[pair * 8..pair * 8 + 4].copy_from_slice(&l.to_be_bytes());
        digest[pair * 8 + 4..pair * 8 + 8].copy_from_slice(&r.to_be_bytes());
    }

    let mut out = Vec::with_capacity(60);
    out.extend_from_slice(&setting[..28]);
    // The 22nd salt character carries only two significant bits; bcrypt writes it canonically.
    let last = decode_char(setting[28])?;
    out.push(ITOA64[(last & 0x30) as usize]);
    // bcrypt encodes 23 of the 24 digest bytes.
    encode(&digest[..23], &mut out);
    Some(out)
}
