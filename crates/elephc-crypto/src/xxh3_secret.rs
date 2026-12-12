//! Purpose:
//! Streaming xxh3 / xxh128 keyed by a caller-provided secret of any length >= 136
//! bytes. `xxhash-rust`'s streaming hasher only supports its fixed 192-byte secret,
//! so inputs over 240 bytes are driven through the XXH3 long-input stripe loop here.
//!
//! Called from:
//! - `crate::algos::make_with` through `crate::incremental::inc`.
//!
//! Key details:
//! - Inputs up to 240 bytes are buffered and finished by the library's one-shot
//!   `xxh3_*_with_secret`; longer inputs keep at most 64 pending bytes, the last
//!   consumed stripe, and the 8-lane accumulator, so memory is constant.
//! - A stripe is consumed only while at least one byte follows it, mirroring the
//!   reference loop's `(len - 1) / 64` stripes; the final stripe is rebuilt from the
//!   last 64 input bytes at finalization.
//! - Tests compare against `xxh3_*_with_secret` for many lengths, secret sizes and
//!   chunkings.

use crate::incremental::Incremental;

const STRIPE: usize = 64;
const PRIME32_1: u64 = 0x9E37_79B1;
const PRIME64_1: u64 = 0x9E37_79B1_85EB_CA87;
const PRIME64_2: u64 = 0xC2B2_AE3D_27D4_EB4F;
const PRIME64_3: u64 = 0x1656_67B1_9E37_79F9;
const PRIME64_4: u64 = 0x85EB_CA77_C2B2_AE63;
const PRIME64_5: u64 = 0x27D4_EB2F_1656_67C5;
/// Longest input handled by the one-shot short/mid paths.
const MID_MAX: usize = 240;

/// Initial accumulator lanes (XXH3_INIT_ACC).
const INIT_ACC: [u64; 8] = [
    0xC2B2_AE3D,
    PRIME64_1,
    PRIME64_2,
    PRIME64_3,
    PRIME64_4,
    0x85EB_CA77,
    PRIME64_5,
    PRIME32_1,
];

/// Reads a little-endian u64 from the first eight bytes of `bytes`.
fn read64(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[..8].try_into().expect("8 bytes"))
}

/// Folds a 64x64 -> 128-bit product into 64 bits (XXH3_mul128_fold64).
fn mul_fold(a: u64, b: u64) -> u64 {
    let product = (a as u128) * (b as u128);
    (product as u64) ^ ((product >> 64) as u64)
}

/// XXH3's final 64-bit avalanche.
fn avalanche(mut h: u64) -> u64 {
    h ^= h >> 37;
    h = h.wrapping_mul(0x1656_6791_9E37_79F9);
    h ^ (h >> 32)
}

/// Adds one 64-byte stripe into the accumulator using the secret bytes at `secret`.
fn accumulate(acc: &mut [u64; 8], stripe: &[u8], secret: &[u8]) {
    for lane in 0..8 {
        let data = read64(&stripe[8 * lane..]);
        let key = data ^ read64(&secret[8 * lane..]);
        acc[lane ^ 1] = acc[lane ^ 1].wrapping_add(data);
        acc[lane] = acc[lane].wrapping_add((key & 0xFFFF_FFFF).wrapping_mul(key >> 32));
    }
}

/// Scrambles the accumulator at a block boundary using the secret's final 64 bytes.
fn scramble(acc: &mut [u64; 8], secret: &[u8]) {
    for lane in 0..8 {
        let mut value = acc[lane];
        value ^= value >> 47;
        value ^= read64(&secret[8 * lane..]);
        acc[lane] = value.wrapping_mul(PRIME32_1);
    }
}

/// Merges the eight lanes into one 64-bit value (XXH3_mergeAccs).
fn merge(acc: &[u64; 8], secret: &[u8], start: u64) -> u64 {
    let mut result = start;
    for pair in 0..4 {
        let lo = acc[2 * pair] ^ read64(&secret[16 * pair..]);
        let hi = acc[2 * pair + 1] ^ read64(&secret[16 * pair + 8..]);
        result = result.wrapping_add(mul_fold(lo, hi));
    }
    avalanche(result)
}

/// xxh3 (64-bit) or xxh128 keyed by a secret, fed incrementally.
#[derive(Clone)]
pub struct SecretXxh3 {
    secret: Vec<u8>,
    wide: bool,
    total: u64,
    acc: [u64; 8],
    stripe_in_block: usize,
    /// Short phase: whole input (<= 240 bytes). Long phase: pending tail (1..=64 bytes).
    buf: Vec<u8>,
    /// The most recently consumed stripe, source of the final stripe's leading bytes.
    prev: [u8; STRIPE],
    long: bool,
}

impl SecretXxh3 {
    /// Starts a keyed state; `secret` must be at least 136 bytes (checked by the caller).
    pub fn new(secret: &[u8], wide: bool) -> Self {
        Self {
            secret: secret.to_vec(),
            wide,
            total: 0,
            acc: INIT_ACC,
            stripe_in_block: 0,
            buf: Vec::new(),
            prev: [0; STRIPE],
            long: false,
        }
    }

    /// Accumulates one full stripe, scrambling when its block completes.
    fn consume(&mut self, stripe: &[u8]) {
        let offset = self.stripe_in_block * 8;
        accumulate(&mut self.acc, stripe, &self.secret[offset..]);
        self.prev.copy_from_slice(stripe);
        self.stripe_in_block += 1;
        if self.stripe_in_block == (self.secret.len() - STRIPE) / 8 {
            let tail = self.secret.len() - STRIPE;
            scramble(&mut self.acc, &self.secret[tail..]);
            self.stripe_in_block = 0;
        }
    }

    /// Streams `data` through the stripe loop, holding back 1..=64 bytes in `buf`.
    fn stream(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            if self.buf.is_empty() {
                while data.len() > STRIPE {
                    let (stripe, rest) = data.split_at(STRIPE);
                    self.consume(stripe);
                    data = rest;
                }
                self.buf.extend_from_slice(data);
                return;
            }
            let take = data.len().min(STRIPE + 1 - self.buf.len());
            self.buf.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.buf.len() > STRIPE {
                let stripe: [u8; STRIPE] = self.buf[..STRIPE].try_into().expect("one stripe");
                self.consume(&stripe);
                self.buf.drain(..STRIPE);
            }
        }
    }
}

impl Incremental for SecretXxh3 {
    /// Buffers short inputs and streams anything beyond 240 bytes in constant memory.
    fn feed(&mut self, data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        if !self.long {
            if self.buf.len() + data.len() <= MID_MAX {
                self.buf.extend_from_slice(data);
                return;
            }
            self.long = true;
            let pending = std::mem::take(&mut self.buf);
            self.stream(&pending);
        }
        self.stream(data);
    }
    /// Finishes with the one-shot path for short inputs, else the long-input finalization.
    fn done(self) -> Vec<u8> {
        if !self.long {
            return if self.wide {
                xxhash_rust::xxh3::xxh3_128_with_secret(&self.buf, &self.secret).to_be_bytes().to_vec()
            } else {
                xxhash_rust::xxh3::xxh3_64_with_secret(&self.buf, &self.secret).to_be_bytes().to_vec()
            };
        }
        let mut acc = self.acc;
        let pending = self.buf.len();
        let mut last = [0u8; STRIPE];
        last[..STRIPE - pending].copy_from_slice(&self.prev[pending..]);
        last[STRIPE - pending..].copy_from_slice(&self.buf);
        let secret_len = self.secret.len();
        accumulate(&mut acc, &last, &self.secret[secret_len - STRIPE - 7..]);
        let low = merge(&acc, &self.secret[11..], self.total.wrapping_mul(PRIME64_1));
        if self.wide {
            let high = merge(
                &acc,
                &self.secret[secret_len - STRIPE - 11..],
                !self.total.wrapping_mul(PRIME64_2),
            );
            (((high as u128) << 64) | low as u128).to_be_bytes().to_vec()
        } else {
            low.to_be_bytes().to_vec()
        }
    }
}
