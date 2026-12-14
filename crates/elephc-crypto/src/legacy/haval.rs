//! Purpose:
//! Incremental HAVAL (128..256 bits, 3..5 passes) hash context, vendored from the
//! `allthehashes` 0.1.3 crate (MIT OR Apache-2.0) because that crate only exposes
//! one-shot digests and the bridge must hash without buffering the whole input.
//!
//! Called from:
//! - `crate::algos` (`LibraryState`).
//!
//! Key details:
//! - Only the context API is exposed; the transform/fold code is unchanged.
//! - The context is `Clone` so `hash_copy` continues independently.
//!
//! Original module notes follow.
//!
//! HAVAL hash algorithm implementation.
//!
//! WARNING: Not for cryptographic use. This crate deliberately includes insecure
//! hash functions, and none of these implementations has had a security review.
//! It is for password cracking and interoperability with old systems — do not use
//! it to protect anything.
//!
//! HAVAL is a cryptographic hash function designed by Yuliang Zheng, Josef Pieprzyk,
//! and Jennifer Seberry in 1992. It supports:
//! - Variable output sizes: 128, 160, 192, 224, 256 bits
//! - Variable number of passes: 3, 4, or 5
//!
//! This implementation matches PHP's hash() function output exactly.
//!
//! Note: HAVAL is considered weak by modern standards and should not be used
//! for security-critical applications.

/// Initial state values
const D0: [u32; 8] = [
    0x243F6A88, 0x85A308D3, 0x13198A2E, 0x03707344, 0xA4093822, 0x299F31D0, 0x082EFA98, 0xEC4E6C89,
];

/// Round constants for pass 2
const K2: [u32; 32] = [
    0x452821E6, 0x38D01377, 0xBE5466CF, 0x34E90C6C, 0xC0AC29B7, 0xC97C50DD, 0x3F84D5B5, 0xB5470917,
    0x9216D5D9, 0x8979FB1B, 0xD1310BA6, 0x98DFB5AC, 0x2FFD72DB, 0xD01ADFB7, 0xB8E1AFED, 0x6A267E96,
    0xBA7C9045, 0xF12C7F99, 0x24A19947, 0xB3916CF7, 0x0801F2E2, 0x858EFC16, 0x636920D8, 0x71574E69,
    0xA458FEA3, 0xF4933D7E, 0x0D95748F, 0x728EB658, 0x718BCD58, 0x82154AEE, 0x7B54A41D, 0xC25A59B5,
];

/// Round constants for pass 3
const K3: [u32; 32] = [
    0x9C30D539, 0x2AF26013, 0xC5D1B023, 0x286085F0, 0xCA417918, 0xB8DB38EF, 0x8E79DCB0, 0x603A180E,
    0x6C9E0E8B, 0xB01E8A3E, 0xD71577C1, 0xBD314B27, 0x78AF2FDA, 0x55605C60, 0xE65525F3, 0xAA55AB94,
    0x57489862, 0x63E81440, 0x55CA396A, 0x2AAB10B6, 0xB4CC5C34, 0x1141E8CE, 0xA15486AF, 0x7C72E993,
    0xB3EE1411, 0x636FBC2A, 0x2BA9C55D, 0x741831F6, 0xCE5C3E16, 0x9B87931E, 0xAFD6BA33, 0x6C24CF5C,
];

/// Round constants for pass 4
const K4: [u32; 32] = [
    0x7A325381, 0x28958677, 0x3B8F4898, 0x6B4BB9AF, 0xC4BFE81B, 0x66282193, 0x61D809CC, 0xFB21A991,
    0x487CAC60, 0x5DEC8032, 0xEF845D5D, 0xE98575B1, 0xDC262302, 0xEB651B88, 0x23893E81, 0xD396ACC5,
    0x0F6D6FF3, 0x83F44239, 0x2E0B4482, 0xA4842004, 0x69C8F04A, 0x9E1F9B5E, 0x21C66842, 0xF6E96C9A,
    0x670C9C61, 0xABD388F0, 0x6A51A0D2, 0xD8542F68, 0x960FA728, 0xAB5133A3, 0x6EEF0B6C, 0x137A3BE4,
];

/// Round constants for pass 5
const K5: [u32; 32] = [
    0xBA3BF050, 0x7EFB2A98, 0xA1F1651D, 0x39AF0176, 0x66CA593E, 0x82430E88, 0x8CEE8619, 0x456F9FB4,
    0x7D84A5C3, 0x3B8B5EBE, 0xE06F75D8, 0x85C12073, 0x401A449F, 0x56C16AA6, 0x4ED3AA62, 0x363F7706,
    0x1BFEDF72, 0x429B023D, 0x37D0D724, 0xD00A1248, 0xDB0FEAD3, 0x49F1C09B, 0x075372C9, 0x80991B7B,
    0x25D479D8, 0xF6E8DEF7, 0xE3FE501A, 0xB6794C3B, 0x976CE0BD, 0x04C006BA, 0xC1A94FB6, 0x409F60C4,
];

/// Message word index permutation for pass 2
const I2: [usize; 32] = [
    5, 14, 26, 18, 11, 28, 7, 16, 0, 23, 20, 22, 1, 10, 4, 8, 30, 3, 21, 9, 17, 24, 29, 6, 19, 12,
    15, 13, 2, 25, 31, 27,
];

/// Message word index permutation for pass 3
const I3: [usize; 32] = [
    19, 9, 4, 20, 28, 17, 8, 22, 29, 14, 25, 12, 24, 30, 16, 26, 31, 15, 7, 3, 1, 0, 18, 27, 13, 6,
    21, 10, 23, 11, 5, 2,
];

/// Message word index permutation for pass 4
const I4: [usize; 32] = [
    24, 4, 0, 14, 2, 7, 28, 23, 26, 6, 30, 20, 18, 25, 19, 3, 22, 11, 31, 21, 8, 27, 12, 9, 1, 29,
    5, 15, 17, 10, 16, 13,
];

/// Message word index permutation for pass 5
const I5: [usize; 32] = [
    27, 3, 21, 26, 17, 11, 20, 29, 19, 0, 12, 7, 13, 8, 31, 10, 5, 9, 14, 30, 18, 6, 28, 24, 2, 23,
    16, 22, 4, 1, 25, 15,
];

/// E-state index tables (M0-M7)
const M0: [usize; 32] = [
    0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1,
];
const M1: [usize; 32] = [
    1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2,
];
const M2: [usize; 32] = [
    2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3,
];
const M3: [usize; 32] = [
    3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4,
];
const M4: [usize; 32] = [
    4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5,
];
const M5: [usize; 32] = [
    5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6,
];
const M6: [usize; 32] = [
    6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7,
];
const M7: [usize; 32] = [
    7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0, 7, 6, 5, 4, 3, 2, 1, 0,
];

/// Rotate right
#[inline]
fn rotr(x: u32, n: u32) -> u32 {
    (x >> n) | (x << (32 - n))
}

/// F1 boolean function
#[inline]
fn f1(x6: u32, x5: u32, x4: u32, x3: u32, x2: u32, x1: u32, x0: u32) -> u32 {
    (x1 & x4) ^ (x2 & x5) ^ (x3 & x6) ^ (x0 & x1) ^ x0
}

/// F2 boolean function
#[inline]
fn f2(x6: u32, x5: u32, x4: u32, x3: u32, x2: u32, x1: u32, x0: u32) -> u32 {
    (x1 & x2 & x3)
        ^ (x2 & x4 & x5)
        ^ (x1 & x2)
        ^ (x1 & x4)
        ^ (x2 & x6)
        ^ (x3 & x5)
        ^ (x4 & x5)
        ^ (x0 & x2)
        ^ x0
}

/// F3 boolean function
#[inline]
fn f3(x6: u32, x5: u32, x4: u32, x3: u32, x2: u32, x1: u32, x0: u32) -> u32 {
    (x1 & x2 & x3) ^ (x1 & x4) ^ (x2 & x5) ^ (x3 & x6) ^ (x0 & x3) ^ x0
}

/// F4 boolean function
#[inline]
fn f4(x6: u32, x5: u32, x4: u32, x3: u32, x2: u32, x1: u32, x0: u32) -> u32 {
    (x1 & x2 & x3)
        ^ (x2 & x4 & x5)
        ^ (x3 & x4 & x6)
        ^ (x1 & x4)
        ^ (x2 & x6)
        ^ (x3 & x4)
        ^ (x3 & x5)
        ^ (x3 & x6)
        ^ (x4 & x5)
        ^ (x4 & x6)
        ^ (x0 & x4)
        ^ x0
}

/// F5 boolean function
#[inline]
fn f5(x6: u32, x5: u32, x4: u32, x3: u32, x2: u32, x1: u32, x0: u32) -> u32 {
    (x1 & x4) ^ (x2 & x5) ^ (x3 & x6) ^ (x0 & x1 & x2 & x3) ^ (x0 & x5) ^ x0
}

/// Transform for 3-pass HAVAL
fn transform3(state: &mut [u32; 8], block: &[u8; 128]) {
    let mut e = *state;
    let mut x = [0u32; 32];

    // Decode block to 32-bit words (little-endian)
    for i in 0..32 {
        x[i] = u32::from_le_bytes(block[i * 4..(i + 1) * 4].try_into().unwrap());
    }

    // Pass 1 (F1)
    for i in 0..32 {
        let f = f1(
            e[M1[i]], e[M0[i]], e[M3[i]], e[M5[i]], e[M6[i]], e[M2[i]], e[M4[i]],
        );
        e[7 - (i % 8)] = rotr(f, 7)
            .wrapping_add(rotr(e[M7[i]], 11))
            .wrapping_add(x[i]);
    }

    // Pass 2 (F2)
    for i in 0..32 {
        let f = f2(
            e[M4[i]], e[M2[i]], e[M1[i]], e[M0[i]], e[M5[i]], e[M3[i]], e[M6[i]],
        );
        e[7 - (i % 8)] = rotr(f, 7)
            .wrapping_add(rotr(e[M7[i]], 11))
            .wrapping_add(x[I2[i]])
            .wrapping_add(K2[i]);
    }

    // Pass 3 (F3)
    for i in 0..32 {
        let f = f3(
            e[M6[i]], e[M1[i]], e[M2[i]], e[M3[i]], e[M4[i]], e[M5[i]], e[M0[i]],
        );
        e[7 - (i % 8)] = rotr(f, 7)
            .wrapping_add(rotr(e[M7[i]], 11))
            .wrapping_add(x[I3[i]])
            .wrapping_add(K3[i]);
    }

    // Add to state
    for i in 0..8 {
        state[i] = state[i].wrapping_add(e[i]);
    }
}

/// Transform for 4-pass HAVAL
fn transform4(state: &mut [u32; 8], block: &[u8; 128]) {
    let mut e = *state;
    let mut x = [0u32; 32];

    for i in 0..32 {
        x[i] = u32::from_le_bytes(block[i * 4..(i + 1) * 4].try_into().unwrap());
    }

    // Pass 1 (F1) - different E ordering for 4-pass
    for i in 0..32 {
        let f = f1(
            e[M2[i]], e[M6[i]], e[M1[i]], e[M4[i]], e[M5[i]], e[M3[i]], e[M0[i]],
        );
        e[7 - (i % 8)] = rotr(f, 7)
            .wrapping_add(rotr(e[M7[i]], 11))
            .wrapping_add(x[i]);
    }

    // Pass 2 (F2)
    for i in 0..32 {
        let f = f2(
            e[M3[i]], e[M5[i]], e[M2[i]], e[M0[i]], e[M1[i]], e[M6[i]], e[M4[i]],
        );
        e[7 - (i % 8)] = rotr(f, 7)
            .wrapping_add(rotr(e[M7[i]], 11))
            .wrapping_add(x[I2[i]])
            .wrapping_add(K2[i]);
    }

    // Pass 3 (F3)
    for i in 0..32 {
        let f = f3(
            e[M1[i]], e[M4[i]], e[M3[i]], e[M6[i]], e[M0[i]], e[M2[i]], e[M5[i]],
        );
        e[7 - (i % 8)] = rotr(f, 7)
            .wrapping_add(rotr(e[M7[i]], 11))
            .wrapping_add(x[I3[i]])
            .wrapping_add(K3[i]);
    }

    // Pass 4 (F4)
    for i in 0..32 {
        let f = f4(
            e[M6[i]], e[M4[i]], e[M0[i]], e[M5[i]], e[M2[i]], e[M1[i]], e[M3[i]],
        );
        e[7 - (i % 8)] = rotr(f, 7)
            .wrapping_add(rotr(e[M7[i]], 11))
            .wrapping_add(x[I4[i]])
            .wrapping_add(K4[i]);
    }

    for i in 0..8 {
        state[i] = state[i].wrapping_add(e[i]);
    }
}

/// Transform for 5-pass HAVAL
fn transform5(state: &mut [u32; 8], block: &[u8; 128]) {
    let mut e = *state;
    let mut x = [0u32; 32];

    for i in 0..32 {
        x[i] = u32::from_le_bytes(block[i * 4..(i + 1) * 4].try_into().unwrap());
    }

    // Pass 1 (F1) - different E ordering for 5-pass
    for i in 0..32 {
        let f = f1(
            e[M3[i]], e[M4[i]], e[M1[i]], e[M0[i]], e[M5[i]], e[M2[i]], e[M6[i]],
        );
        e[7 - (i % 8)] = rotr(f, 7)
            .wrapping_add(rotr(e[M7[i]], 11))
            .wrapping_add(x[i]);
    }

    // Pass 2 (F2)
    for i in 0..32 {
        let f = f2(
            e[M6[i]], e[M2[i]], e[M1[i]], e[M0[i]], e[M3[i]], e[M4[i]], e[M5[i]],
        );
        e[7 - (i % 8)] = rotr(f, 7)
            .wrapping_add(rotr(e[M7[i]], 11))
            .wrapping_add(x[I2[i]])
            .wrapping_add(K2[i]);
    }

    // Pass 3 (F3)
    for i in 0..32 {
        let f = f3(
            e[M2[i]], e[M6[i]], e[M0[i]], e[M4[i]], e[M3[i]], e[M1[i]], e[M5[i]],
        );
        e[7 - (i % 8)] = rotr(f, 7)
            .wrapping_add(rotr(e[M7[i]], 11))
            .wrapping_add(x[I3[i]])
            .wrapping_add(K3[i]);
    }

    // Pass 4 (F4)
    for i in 0..32 {
        let f = f4(
            e[M1[i]], e[M5[i]], e[M3[i]], e[M2[i]], e[M0[i]], e[M4[i]], e[M6[i]],
        );
        e[7 - (i % 8)] = rotr(f, 7)
            .wrapping_add(rotr(e[M7[i]], 11))
            .wrapping_add(x[I4[i]])
            .wrapping_add(K4[i]);
    }

    // Pass 5 (F5)
    for i in 0..32 {
        let f = f5(
            e[M2[i]], e[M5[i]], e[M0[i]], e[M6[i]], e[M4[i]], e[M3[i]], e[M1[i]],
        );
        e[7 - (i % 8)] = rotr(f, 7)
            .wrapping_add(rotr(e[M7[i]], 11))
            .wrapping_add(x[I5[i]])
            .wrapping_add(K5[i]);
    }

    for i in 0..8 {
        state[i] = state[i].wrapping_add(e[i]);
    }
}

/// HAVAL context
#[derive(Clone)]
pub struct HavalContext {
    state: [u32; 8],
    count: [u32; 2], // bit count
    buffer: [u8; 128],
    passes: u8,
    output_bits: u16,
}

impl HavalContext {
    /// Starts a HAVAL context for `passes` (3..=5) and `output_bits` (128/160/192/224/256).
    pub fn new(passes: u8, output_bits: u16) -> Self {
        Self {
            state: D0,
            count: [0, 0],
            buffer: [0; 128],
            passes,
            output_bits,
        }
    }

    /// Absorbs `data`, transforming each completed 128-byte block; retains at most one block.
    pub fn update(&mut self, data: &[u8]) {
        let index = ((self.count[0] >> 3) & 0x7F) as usize;

        // Update bit count
        let bit_len = (data.len() as u32) << 3;
        self.count[0] = self.count[0].wrapping_add(bit_len);
        if self.count[0] < bit_len {
            self.count[1] = self.count[1].wrapping_add(1);
        }
        self.count[1] = self.count[1].wrapping_add((data.len() >> 29) as u32);

        let part_len = 128 - index;

        if data.len() >= part_len {
            self.buffer[index..index + part_len].copy_from_slice(&data[..part_len]);
            self.transform(&self.buffer.clone());
            let mut offset = part_len;

            while offset + 127 < data.len() {
                let block: [u8; 128] = data[offset..offset + 128].try_into().unwrap();
                self.transform(&block);
                offset += 128;
            }

            self.buffer[..data.len() - offset].copy_from_slice(&data[offset..]);
        } else {
            self.buffer[index..index + data.len()].copy_from_slice(data);
        }
    }

    /// Runs the pass-count-specific compression function over one 128-byte block.
    fn transform(&mut self, block: &[u8; 128]) {
        match self.passes {
            3 => transform3(&mut self.state, block),
            4 => transform4(&mut self.state, block),
            5 => transform5(&mut self.state, block),
            _ => unreachable!(),
        }
    }

    /// Pads, folds the state to the requested width, and returns the digest bytes.
    pub fn finalize(mut self) -> Vec<u8> {
        // Build the 10-byte trailer
        let mut bits = [0u8; 10];

        // Version (3 bits) | Passes (3 bits) | Output bits low 2 bits
        bits[0] = (1 & 0x07) // HAVAL version = 1
            | ((self.passes & 0x07) << 3)
            | (((self.output_bits & 0x03) as u8) << 6);
        bits[1] = (self.output_bits >> 2) as u8;

        // Bit count (little-endian)
        bits[2..6].copy_from_slice(&self.count[0].to_le_bytes());
        bits[6..10].copy_from_slice(&self.count[1].to_le_bytes());

        // Pad to 118 mod 128
        let index = ((self.count[0] >> 3) & 0x7f) as usize;
        let pad_len = if index < 118 {
            118 - index
        } else {
            246 - index
        };

        // Padding starts with 0x01
        let mut padding = vec![0u8; pad_len];
        padding[0] = 0x01;
        self.update(&padding);

        // Append trailer
        self.update(&bits);

        // Fold state for smaller outputs
        self.fold_state();

        // Encode output
        let out_bytes = (self.output_bits / 8) as usize;
        let mut result = vec![0u8; out_bytes];
        for i in 0..(out_bytes / 4) {
            result[i * 4..(i + 1) * 4].copy_from_slice(&self.state[i].to_le_bytes());
        }
        result
    }

    /// Folds the 256-bit state down to the 128/160/192/224-bit output widths.
    fn fold_state(&mut self) {
        match self.output_bits {
            128 => {
                self.state[3] = self.state[3].wrapping_add(
                    (self.state[7] & 0xFF000000)
                        | (self.state[6] & 0x00FF0000)
                        | (self.state[5] & 0x0000FF00)
                        | (self.state[4] & 0x000000FF),
                );
                self.state[2] = self.state[2].wrapping_add(
                    (((self.state[7] & 0x00FF0000)
                        | (self.state[6] & 0x0000FF00)
                        | (self.state[5] & 0x000000FF))
                        << 8)
                        | ((self.state[4] & 0xFF000000) >> 24),
                );
                self.state[1] = self.state[1].wrapping_add(
                    (((self.state[7] & 0x0000FF00) | (self.state[6] & 0x000000FF)) << 16)
                        | (((self.state[5] & 0xFF000000) | (self.state[4] & 0x00FF0000)) >> 16),
                );
                self.state[0] = self.state[0].wrapping_add(
                    ((self.state[7] & 0x000000FF) << 24)
                        | (((self.state[6] & 0xFF000000)
                            | (self.state[5] & 0x00FF0000)
                            | (self.state[4] & 0x0000FF00))
                            >> 8),
                );
            }
            160 => {
                self.state[4] = self.state[4].wrapping_add(
                    ((self.state[7] & 0xFE000000)
                        | (self.state[6] & 0x01F80000)
                        | (self.state[5] & 0x0007F000))
                        >> 12,
                );
                self.state[3] = self.state[3].wrapping_add(
                    ((self.state[7] & 0x01F80000)
                        | (self.state[6] & 0x0007F000)
                        | (self.state[5] & 0x00000FC0))
                        >> 6,
                );
                self.state[2] = self.state[2].wrapping_add(
                    (self.state[7] & 0x0007F000)
                        | (self.state[6] & 0x00000FC0)
                        | (self.state[5] & 0x0000003F),
                );
                self.state[1] = self.state[1].wrapping_add(rotr(
                    (self.state[7] & 0x00000FC0)
                        | (self.state[6] & 0x0000003F)
                        | (self.state[5] & 0xFE000000),
                    25,
                ));
                self.state[0] = self.state[0].wrapping_add(rotr(
                    (self.state[7] & 0x0000003F)
                        | (self.state[6] & 0xFE000000)
                        | (self.state[5] & 0x01F80000),
                    19,
                ));
            }
            192 => {
                self.state[5] = self.state[5].wrapping_add(
                    ((self.state[7] & 0xFC000000) | (self.state[6] & 0x03E00000)) >> 21,
                );
                self.state[4] = self.state[4].wrapping_add(
                    ((self.state[7] & 0x03E00000) | (self.state[6] & 0x001F0000)) >> 16,
                );
                self.state[3] = self.state[3].wrapping_add(
                    ((self.state[7] & 0x001F0000) | (self.state[6] & 0x0000FC00)) >> 10,
                );
                self.state[2] = self.state[2].wrapping_add(
                    ((self.state[7] & 0x0000FC00) | (self.state[6] & 0x000003E0)) >> 5,
                );
                self.state[1] = self.state[1]
                    .wrapping_add((self.state[7] & 0x000003E0) | (self.state[6] & 0x0000001F));
                self.state[0] = self.state[0].wrapping_add(rotr(
                    (self.state[7] & 0x0000001F) | (self.state[6] & 0xFC000000),
                    26,
                ));
            }
            224 => {
                self.state[6] = self.state[6].wrapping_add(self.state[7] & 0x0000000F);
                self.state[5] = self.state[5].wrapping_add((self.state[7] >> 4) & 0x0000001F);
                self.state[4] = self.state[4].wrapping_add((self.state[7] >> 9) & 0x0000000F);
                self.state[3] = self.state[3].wrapping_add((self.state[7] >> 13) & 0x0000001F);
                self.state[2] = self.state[2].wrapping_add((self.state[7] >> 18) & 0x0000000F);
                self.state[1] = self.state[1].wrapping_add((self.state[7] >> 22) & 0x0000001F);
                self.state[0] = self.state[0].wrapping_add((self.state[7] >> 27) & 0x0000001F);
            }
            256 => {
                // No folding needed for 256-bit output
            }
            _ => unreachable!(),
        }
    }
}
