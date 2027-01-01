//! Purpose:
//! Incremental Snefru-256 hash context, vendored from the `allthehashes` 0.1.3
//! crate (MIT OR Apache-2.0) because that crate only exposes one-shot digests
//! and the bridge must hash without buffering the whole input.
//!
//! Called from:
//! - `crate::algos` (`LibraryState`).
//!
//! Key details:
//! - Only the context API is exposed; the block function is unchanged.
//! - The context is `Clone` so `hash_copy` continues independently.
//!
//! Original module notes follow.
//!
//! Snefru hash algorithm implementation.
//!
//! WARNING: Not for cryptographic use. This crate deliberately includes insecure
//! hash functions, and none of these implementations has had a security review.
//! It is for password cracking and interoperability with old systems — do not use
//! it to protect anything.
//!
//! Snefru is a cryptographic hash function designed by Ralph Merkle in 1990.
//! This implementation produces a 256-bit (32-byte) digest using 8 rounds,
//! matching PHP's hash('snefru') and hash('snefru256') output exactly.

use super::snefru_tables::SBOX;

/// Block size in bytes (256 bits = 32 bytes)
const BLOCK_SIZE: usize = 32;

/// Digest size in bytes (256 bits = 32 bytes)
const DIGEST_SIZE: usize = 32;

/// Number of rounds
const ROUNDS: usize = 8;

/// Rotation shifts for each sub-round
const SHIFTS: [u32; 4] = [16, 8, 16, 24];

/// Snefru hash context
#[derive(Clone)]
pub struct SnefruContext {
    /// Hash state (16 x 32-bit words)
    state: [u32; 16],
    /// Bit count (low, high)
    count: [u32; 2],
    /// Buffer for partial blocks
    buffer: [u8; BLOCK_SIZE],
    /// Number of bytes in buffer
    buffer_len: usize,
}

/// Add `byte_len` bytes' worth of bits to the 64-bit message-length counter.
///
/// `count[0]` is the high word and `count[1]` the low word: `finalize` writes them
/// into `state[14]` and `state[15]`, which is the 64-bit message-length field Snefru's
/// final block encodes. Merkle-Damgård strengthening only works if that field is the
/// true bit length, so both halves have to be maintained.
///
/// This reproduces the reference implementation's arithmetic **including its
/// off-by-one**, deliberately. Read on before "fixing" it.
///
/// The original code did neither of the two defensible things: it dropped the carry
/// entirely, so the length field wrapped every 512 MiB and a 512 MiB message hashed
/// exactly as an empty one. That was wrong under every reading, and is what this
/// replaces.
///
/// The reference — Merkle's `Increment64BitCounter`, preserved verbatim in
/// brandondahler/retter's `Snefru/snefru.c:1385-1404` and reproduced in PHP's
/// `ext/hash/hash_snefru.c:140-145` — computes the headroom before a wrap as
/// `0xFFFFFFFF - count[1]` when it is really `0x100000000 - count[1]`. So every carry
/// lands one too high: 2^29 bytes is 2^32 bits, which should encode as `[1, 0]`, and
/// both the reference and PHP produce `[1, 1]`.
///
/// That is not a bug this crate gets to correct. `hash('snefru')` is the thing being
/// interoperated with, and the digests it emits above 512 MiB are what real data was
/// hashed with; a "corrected" length field would agree with nobody. Verified against
/// PHP 8.4.23: transcribing this arithmetic reproduces its 512 MiB digest byte for
/// byte, and correcting the off-by-one does not.
///
/// `count[0]` is the high word and `count[1]` the low word: `finalize` writes them
/// into `state[14]` and `state[15]`, which is the 64-bit length field the final block
/// encodes.
fn add_bit_length(count: &mut [u32; 2], byte_len: usize) {
    /// `maxInt` in the reference, `MAX32` in PHP.
    const MAX32: u64 = 0xFFFF_FFFF;

    // The comparison is made in full width -- PHP's `len` is a size_t, so `len * 8`
    // does not truncate here even though the assignments below do.
    let increment = byte_len as u64 * 8;

    if MAX32 - (count[1] as u64) < increment {
        count[0] = count[0].wrapping_add(1);
        // Reference: counter[1] = maxInt - counter[1]; counter[1] = increment - counter[1];
        // The first line is the off-by-one -- it is 0xFFFFFFFF, not 0x100000000.
        count[1] = (MAX32 as u32).wrapping_sub(count[1]);
        count[1] = (byte_len as u32).wrapping_mul(8).wrapping_sub(count[1]);
    } else {
        count[1] = count[1].wrapping_add((byte_len as u32).wrapping_mul(8));
    }
}

impl SnefruContext {
    /// Starts an empty Snefru-256 context.
    pub fn new() -> Self {
        Self {
            state: [0u32; 16],
            count: [0u32; 2],
            buffer: [0u8; BLOCK_SIZE],
            buffer_len: 0,
        }
    }

    /// Absorbs `data`, transforming each completed 32-byte block; retains at most one block.
    pub fn update(&mut self, data: &[u8]) {
        add_bit_length(&mut self.count, data.len());

        let mut offset = 0;

        // If we have buffered data, try to complete a block
        if self.buffer_len > 0 {
            let needed = BLOCK_SIZE - self.buffer_len;
            if data.len() >= needed {
                self.buffer[self.buffer_len..].copy_from_slice(&data[..needed]);
                self.transform(&self.buffer.clone());
                offset = needed;
                self.buffer_len = 0;
            } else {
                self.buffer[self.buffer_len..self.buffer_len + data.len()].copy_from_slice(data);
                self.buffer_len += data.len();
                return;
            }
        }

        // Process complete blocks
        while offset + BLOCK_SIZE <= data.len() {
            self.transform(&data[offset..offset + BLOCK_SIZE]);
            offset += BLOCK_SIZE;
        }

        // Buffer remaining data
        let remaining = data.len() - offset;
        if remaining > 0 {
            self.buffer[..remaining].copy_from_slice(&data[offset..]);
            self.buffer_len = remaining;
        }
    }

    /// Loads one 32-byte block into the state and runs the Snefru block function.
    fn transform(&mut self, block: &[u8]) {
        // Load block into state[8..16] in big-endian format
        for i in 0..8 {
            let j = i * 4;
            self.state[8 + i] =
                u32::from_be_bytes([block[j], block[j + 1], block[j + 2], block[j + 3]]);
        }

        // Apply Snefru function
        snefru_block(&mut self.state);

        // Clear the input portion
        for i in 8..16 {
            self.state[i] = 0;
        }
    }

    /// Flushes the partial block, appends the bit count, and returns the digest.
    pub fn finalize(mut self) -> [u8; DIGEST_SIZE] {
        // Process any remaining buffered data
        if self.buffer_len > 0 {
            // Zero-pad the buffer
            for i in self.buffer_len..BLOCK_SIZE {
                self.buffer[i] = 0;
            }
            self.transform(&self.buffer.clone());
        }

        // Append bit count and do final transformation
        self.state[14] = self.count[0];
        self.state[15] = self.count[1];
        snefru_block(&mut self.state);

        // Extract digest from state[0..8] in big-endian format
        let mut digest = [0u8; DIGEST_SIZE];
        for i in 0..8 {
            let bytes = self.state[i].to_be_bytes();
            digest[i * 4..i * 4 + 4].copy_from_slice(&bytes);
        }

        digest
    }
}

/// Core Snefru block function
///
/// Operates on 16 32-bit words (512-bit state).
/// Uses 8 iterations with 4 sub-rounds each.
fn snefru_block(state: &mut [u32; 16]) {
    let mut b = *state;

    for round in 0..ROUNDS {
        let t0 = &SBOX[2 * round];
        let t1 = &SBOX[2 * round + 1];

        for &shift in &SHIFTS {
            // Apply S-box lookups and XOR operations
            macro_rules! sbox_round {
                ($l:expr, $c:expr, $n:expr, $table:expr) => {{
                    let sbe = $table[(b[$c] & 0xff) as usize];
                    b[$l] ^= sbe;
                    b[$n] ^= sbe;
                }};
            }

            sbox_round!(15, 0, 1, t0);
            sbox_round!(0, 1, 2, t0);
            sbox_round!(1, 2, 3, t1);
            sbox_round!(2, 3, 4, t1);
            sbox_round!(3, 4, 5, t0);
            sbox_round!(4, 5, 6, t0);
            sbox_round!(5, 6, 7, t1);
            sbox_round!(6, 7, 8, t1);
            sbox_round!(7, 8, 9, t0);
            sbox_round!(8, 9, 10, t0);
            sbox_round!(9, 10, 11, t1);
            sbox_round!(10, 11, 12, t1);
            sbox_round!(11, 12, 13, t0);
            sbox_round!(12, 13, 14, t0);
            sbox_round!(13, 14, 15, t1);
            sbox_round!(14, 15, 0, t1);

            // Rotate all state words
            for word in &mut b {
                *word = word.rotate_right(shift);
            }
        }
    }

    // XOR transformed values back into state
    state[0] ^= b[15];
    state[1] ^= b[14];
    state[2] ^= b[13];
    state[3] ^= b[12];
    state[4] ^= b[11];
    state[5] ^= b[10];
    state[6] ^= b[9];
    state[7] ^= b[8];
}
