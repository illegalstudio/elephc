//! Purpose:
//! The DES-based `crypt()` hashes: the traditional two-character-salt form and the BSDi
//! extended form (`_` followed by four characters of iteration count and four of salt).
//!
//! Called from:
//! - `crate::crypt::crypt()` for a setting that starts with `_` or with two salt characters.
//!
//! Key details:
//! - Each hash encrypts a zero block with the password as the DES key, repeatedly, while the
//!   salt swaps pairs of bits of the expansion permutation's output (bit `i` with bit `i + 24`
//!   for every set salt bit `i`).
//! - The traditional form keeps the low seven bits of the first eight password bytes and
//!   encrypts 25 times. The extended form folds every further eight bytes into the key and
//!   reads its count and salt from the setting, refusing a character outside crypt's alphabet
//!   and a zero count.
//! - The tables are FIPS 46-3's, with bits numbered from 1 at the most significant end.

use std::sync::OnceLock;

/// crypt's base64 alphabet.
const ITOA64: &[u8; 64] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// The initial permutation.
const IP: [u8; 64] = [
    58, 50, 42, 34, 26, 18, 10, 2, 60, 52, 44, 36, 28, 20, 12, 4,
    62, 54, 46, 38, 30, 22, 14, 6, 64, 56, 48, 40, 32, 24, 16, 8,
    57, 49, 41, 33, 25, 17, 9, 1, 59, 51, 43, 35, 27, 19, 11, 3,
    61, 53, 45, 37, 29, 21, 13, 5, 63, 55, 47, 39, 31, 23, 15, 7,
];

/// Permuted choice 1: the 56 key bits that are not parity bits.
const PC1: [u8; 56] = [
    57, 49, 41, 33, 25, 17, 9, 1, 58, 50, 42, 34, 26, 18,
    10, 2, 59, 51, 43, 35, 27, 19, 11, 3, 60, 52, 44, 36,
    63, 55, 47, 39, 31, 23, 15, 7, 62, 54, 46, 38, 30, 22,
    14, 6, 61, 53, 45, 37, 29, 21, 13, 5, 28, 20, 12, 4,
];

/// Permuted choice 2: the 48 bits of one round key.
const PC2: [u8; 48] = [
    14, 17, 11, 24, 1, 5, 3, 28, 15, 6, 21, 10,
    23, 19, 12, 4, 26, 8, 16, 7, 27, 20, 13, 2,
    41, 52, 31, 37, 47, 55, 30, 40, 51, 45, 33, 48,
    44, 49, 39, 56, 34, 53, 46, 42, 50, 36, 29, 32,
];

/// How far each round rotates the two key halves.
const SHIFTS: [u32; 16] = [1, 1, 2, 2, 2, 2, 2, 2, 1, 2, 2, 2, 2, 2, 2, 1];

/// The permutation applied to the S-boxes' output.
const P: [u8; 32] = [
    16, 7, 20, 21, 29, 12, 28, 17, 1, 15, 23, 26, 5, 18, 31, 10,
    2, 8, 24, 14, 32, 27, 3, 9, 19, 13, 30, 6, 22, 11, 4, 25,
];

/// The eight S-boxes, each as four rows of sixteen.
const SBOX: [[u8; 64]; 8] = [
    [
        14, 4, 13, 1, 2, 15, 11, 8, 3, 10, 6, 12, 5, 9, 0, 7,
        0, 15, 7, 4, 14, 2, 13, 1, 10, 6, 12, 11, 9, 5, 3, 8,
        4, 1, 14, 8, 13, 6, 2, 11, 15, 12, 9, 7, 3, 10, 5, 0,
        15, 12, 8, 2, 4, 9, 1, 7, 5, 11, 3, 14, 10, 0, 6, 13,
    ],
    [
        15, 1, 8, 14, 6, 11, 3, 4, 9, 7, 2, 13, 12, 0, 5, 10,
        3, 13, 4, 7, 15, 2, 8, 14, 12, 0, 1, 10, 6, 9, 11, 5,
        0, 14, 7, 11, 10, 4, 13, 1, 5, 8, 12, 6, 9, 3, 2, 15,
        13, 8, 10, 1, 3, 15, 4, 2, 11, 6, 7, 12, 0, 5, 14, 9,
    ],
    [
        10, 0, 9, 14, 6, 3, 15, 5, 1, 13, 12, 7, 11, 4, 2, 8,
        13, 7, 0, 9, 3, 4, 6, 10, 2, 8, 5, 14, 12, 11, 15, 1,
        13, 6, 4, 9, 8, 15, 3, 0, 11, 1, 2, 12, 5, 10, 14, 7,
        1, 10, 13, 0, 6, 9, 8, 7, 4, 15, 14, 3, 11, 5, 2, 12,
    ],
    [
        7, 13, 14, 3, 0, 6, 9, 10, 1, 2, 8, 5, 11, 12, 4, 15,
        13, 8, 11, 5, 6, 15, 0, 3, 4, 7, 2, 12, 1, 10, 14, 9,
        10, 6, 9, 0, 12, 11, 7, 13, 15, 1, 3, 14, 5, 2, 8, 4,
        3, 15, 0, 6, 10, 1, 13, 8, 9, 4, 5, 11, 12, 7, 2, 14,
    ],
    [
        2, 12, 4, 1, 7, 10, 11, 6, 8, 5, 3, 15, 13, 0, 14, 9,
        14, 11, 2, 12, 4, 7, 13, 1, 5, 0, 15, 10, 3, 9, 8, 6,
        4, 2, 1, 11, 10, 13, 7, 8, 15, 9, 12, 5, 6, 3, 0, 14,
        11, 8, 12, 7, 1, 14, 2, 13, 6, 15, 0, 9, 10, 4, 5, 3,
    ],
    [
        12, 1, 10, 15, 9, 2, 6, 8, 0, 13, 3, 4, 14, 7, 5, 11,
        10, 15, 4, 2, 7, 12, 9, 5, 6, 1, 13, 14, 0, 11, 3, 8,
        9, 14, 15, 5, 2, 8, 12, 3, 7, 0, 4, 10, 1, 13, 11, 6,
        4, 3, 2, 12, 9, 5, 15, 10, 11, 14, 1, 7, 6, 0, 8, 13,
    ],
    [
        4, 11, 2, 14, 15, 0, 8, 13, 3, 12, 9, 7, 5, 10, 6, 1,
        13, 0, 11, 7, 4, 9, 1, 10, 14, 3, 5, 12, 2, 15, 8, 6,
        1, 4, 11, 13, 12, 3, 7, 14, 10, 15, 6, 8, 0, 5, 9, 2,
        6, 11, 13, 8, 1, 4, 10, 7, 9, 5, 0, 15, 14, 2, 3, 12,
    ],
    [
        13, 2, 8, 4, 6, 15, 11, 1, 10, 9, 3, 14, 5, 0, 12, 7,
        1, 15, 13, 8, 10, 3, 7, 4, 12, 5, 6, 11, 0, 14, 9, 2,
        7, 11, 4, 1, 9, 12, 14, 2, 0, 6, 10, 13, 15, 3, 5, 8,
        2, 1, 14, 7, 4, 10, 8, 13, 15, 12, 9, 0, 3, 5, 6, 11,
    ],
];

/// Moves bits through a permutation table: output bit `n` (counted from 1 at the most
/// significant end of `table.len()` bits) is input bit `table[n - 1]` of `width` bits.
fn permute(input: u64, width: u32, table: &[u8]) -> u64 {
    table.iter().fold(0, |out, &position| (out << 1) | ((input >> (width - u32::from(position))) & 1))
}

/// Each S-box merged with the P permutation: entry `[box][six bits]` is the box's four output
/// bits already placed where P moves them.
fn sp_table() -> &'static [[u32; 64]; 8] {
    static TABLE: OnceLock<[[u32; 64]; 8]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [[0u32; 64]; 8];
        for (index, entries) in table.iter_mut().enumerate() {
            for (bits, entry) in entries.iter_mut().enumerate() {
                let row = ((bits >> 4) & 2) | (bits & 1);
                let column = (bits >> 1) & 0x0f;
                let nibble = u64::from(SBOX[index][row * 16 + column]) << (28 - 4 * index);
                *entry = permute(nibble, 32, &P) as u32;
            }
        }
        table
    })
}

/// The inverse of the initial permutation.
fn final_permutation() -> &'static [u8; 64] {
    static TABLE: OnceLock<[u8; 64]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [0u8; 64];
        for (index, &position) in IP.iter().enumerate() {
            table[usize::from(position) - 1] = index as u8 + 1;
        }
        table
    })
}

/// The sixteen 48-bit round keys of one DES key.
struct Schedule([u64; 16]);

impl Schedule {
    /// Derives the round keys of an eight-byte key whose bytes carry their key bits in the
    /// high seven positions.
    fn new(key: [u8; 8]) -> Self {
        let halves = permute(u64::from_be_bytes(key), 64, &PC1);
        let (mut c, mut d) = ((halves >> 28) as u32, (halves & 0x0fff_ffff) as u32);
        let mut keys = [0u64; 16];
        for (round, shift) in SHIFTS.iter().enumerate() {
            c = ((c << shift) | (c >> (28 - shift))) & 0x0fff_ffff;
            d = ((d << shift) | (d >> (28 - shift))) & 0x0fff_ffff;
            keys[round] = permute((u64::from(c) << 28) | u64::from(d), 56, &PC2);
        }
        Schedule(keys)
    }

    /// The cipher function: expands `r` to 48 bits, swaps the salted bit pairs, mixes in the
    /// round key and substitutes through the merged S-box and P tables.
    fn feistel(&self, r: u32, round: usize, salt_bits: u64) -> u32 {
        // R32 R1 .. R32 R1: the expansion reads six-bit windows four bits apart from this.
        let wrapped = (u64::from(r & 1) << 33) | (u64::from(r) << 1) | u64::from(r >> 31);
        let mut expanded = 0u64;
        for window in 0..8 {
            expanded = (expanded << 6) | ((wrapped >> (28 - 4 * window)) & 0x3f);
        }
        let swap = ((expanded >> 24) ^ expanded) & salt_bits;
        expanded ^= (swap << 24) | swap;
        expanded ^= self.0[round];
        let table = sp_table();
        (0..8).fold(0, |f, index| f | table[index][((expanded >> (42 - 6 * index)) & 0x3f) as usize])
    }

    /// Encrypts `block` `count` times over, with the given 24-bit salt swap mask.
    fn encrypt(&self, block: u64, count: u32, salt_bits: u64) -> u64 {
        let permuted = permute(block, 64, &IP);
        let (mut l, mut r) = ((permuted >> 32) as u32, permuted as u32);
        for _ in 0..count {
            for round in 0..16 {
                (l, r) = (r, l ^ self.feistel(r, round, salt_bits));
            }
            (l, r) = (r, l);
        }
        permute((u64::from(l) << 32) | u64::from(r), 64, final_permutation())
    }
}

/// The value of one character of crypt's alphabet, by the arithmetic FreeSec applies to any
/// byte; callers compare it back against the alphabet to refuse other bytes.
fn ascii_to_bin(byte: u8) -> u32 {
    let signed = i32::from(byte as i8);
    let value = if signed >= i32::from(b'a') {
        signed - (i32::from(b'a') - 38)
    } else if signed >= i32::from(b'A') {
        signed - (i32::from(b'A') - 12)
    } else {
        signed - i32::from(b'.')
    };
    (value & 0x3f) as u32
}

/// Reads one character of an extended setting, refusing any byte outside the alphabet.
fn checked_char(byte: u8) -> Option<u32> {
    let value = ascii_to_bin(byte);
    (ITOA64[value as usize] == byte).then_some(value)
}

/// Turns a salt into the swap mask: salt bit `i` selects expansion bit `i + 1` (and so, by the
/// swap, bit `i + 25`).
fn salt_bits(salt: u32) -> u64 {
    (0..24).filter(|bit| salt & (1 << bit) != 0).fold(0, |mask, bit| mask | (0x80_0000 >> bit))
}

/// Copies up to eight password bytes into a DES key, each shifted up one bit, padding with
/// zeros; returns the key and the bytes it consumed.
fn key_block(password: &[u8]) -> ([u8; 8], usize) {
    let mut key = [0u8; 8];
    let taken = password.len().min(8);
    for (slot, &byte) in key.iter_mut().zip(password) {
        *slot = byte << 1;
    }
    (key, taken)
}

/// Appends the eleven characters of a 64-bit DES result, the last of which carries two zero
/// bits.
fn encode(block: u64, out: &mut Vec<u8>) {
    let (high, low) = ((block >> 32) as u32, block as u32);
    let groups = [high >> 8, (high << 16) | (low >> 16), low << 2];
    for (index, group) in groups.into_iter().enumerate() {
        let shifts: &[u32] = if index < 2 { &[18, 12, 6, 0] } else { &[12, 6, 0] };
        for shift in shifts {
            out.push(ITOA64[((group >> shift) & 0x3f) as usize]);
        }
    }
}

/// The traditional DES hash: the two salt characters, which the caller has checked are in
/// crypt's alphabet, then eleven characters.
pub(super) fn crypt_traditional(password: &[u8], setting: &[u8]) -> Vec<u8> {
    let (key, _) = key_block(password);
    let salt = (ascii_to_bin(setting[1]) << 6) | ascii_to_bin(setting[0]);
    let block = Schedule::new(key).encrypt(0, 25, salt_bits(salt));
    let mut out = setting[..2].to_vec();
    encode(block, &mut out);
    out
}

/// The extended DES hash of a `_CCCCSSSS` setting, or `None` when a count or salt character
/// is outside the alphabet or the count is zero.
pub(super) fn crypt_extended(password: &[u8], setting: &[u8]) -> Option<Vec<u8>> {
    let field = |range: std::ops::Range<usize>| -> Option<u32> {
        range.enumerate().try_fold(0u32, |value, (place, index)| {
            Some(value | (checked_char(*setting.get(index)?)? << (6 * place)))
        })
    };
    let count = field(1..5)?;
    if count == 0 {
        return None;
    }
    let salt = field(5..9)?;

    let (mut key, mut taken) = key_block(password);
    let mut schedule = Schedule::new(key);
    while taken < password.len() {
        // Encrypt the key with itself, then XOR in the next eight password bytes.
        key = schedule.encrypt(u64::from_be_bytes(key), 1, 0).to_be_bytes();
        for (slot, &byte) in key.iter_mut().zip(&password[taken..]) {
            *slot ^= byte << 1;
        }
        taken = (taken + 8).min(password.len());
        schedule = Schedule::new(key);
    }

    let block = schedule.encrypt(0, count, salt_bits(salt));
    let mut out = setting[..9].to_vec();
    encode(block, &mut out);
    Some(out)
}
