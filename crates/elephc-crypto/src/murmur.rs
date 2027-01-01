//! Purpose:
//! Streaming MurmurHash3 (x86_32, x86_128, x64_128) states that retain at most one
//! block of input, matching php-src's `murmur3a`, `murmur3c` and `murmur3f`.
//!
//! Called from:
//! - `crate::algos::make_with` through `crate::incremental::inc`.
//!
//! Key details:
//! - PHP truncates the seed to 32 bits for `murmur3a`/`murmur3c`; `murmur3f` seeds both
//!   64-bit lanes with the whole integer.
//! - Output word order: `murmur3c` emits h1..h4 and `murmur3f` h1, h2, each big-endian.
//! - Tests compare against the one-shot `murmur3` crate implementations.

use crate::incremental::Incremental;

/// Fixed-size buffer holding the not-yet-complete trailing block of the input.
#[derive(Clone)]
struct Tail<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> Tail<N> {
    /// Creates an empty tail buffer.
    fn new() -> Self {
        Self { buf: [0; N], len: 0 }
    }

    /// Feeds `data`, invoking `block` for each completed `N`-byte block and keeping
    /// the remainder (always fewer than `N` bytes) for later.
    fn push(&mut self, mut data: &[u8], mut block: impl FnMut(&[u8])) {
        if self.len > 0 {
            let take = (N - self.len).min(data.len());
            self.buf[self.len..self.len + take].copy_from_slice(&data[..take]);
            self.len += take;
            data = &data[take..];
            if self.len < N {
                return;
            }
            block(&self.buf);
            self.len = 0;
        }
        while data.len() >= N {
            block(&data[..N]);
            data = &data[N..];
        }
        self.buf[..data.len()].copy_from_slice(data);
        self.len = data.len();
    }

    /// Returns the buffered partial block.
    fn bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

/// MurmurHash3 x86 32-bit's per-word key scramble.
fn m32_scramble(k: u32) -> u32 {
    k.wrapping_mul(0xcc9e_2d51).rotate_left(15).wrapping_mul(0x1b87_3593)
}

/// MurmurHash3 x86 32-bit (php `murmur3a`).
#[derive(Clone)]
pub struct Murmur3a {
    h: u32,
    total: u64,
    tail: Tail<4>,
}

impl Murmur3a {
    /// Starts the hash; php truncates the seed to 32 bits.
    pub fn new(seed: u64) -> Self {
        Self { h: seed as u32, total: 0, tail: Tail::new() }
    }
}

impl Incremental for Murmur3a {
    /// Mixes each completed 4-byte word and keeps the partial word.
    fn feed(&mut self, data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        let h = &mut self.h;
        self.tail.push(data, |b| {
            let k = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            *h ^= m32_scramble(k);
            *h = h.rotate_left(13).wrapping_mul(5).wrapping_add(0xe654_6b64);
        });
    }
    /// Mixes the tail, applies the length and the final avalanche; big-endian result.
    fn done(self) -> Vec<u8> {
        let mut h = self.h;
        let tail = self.tail.bytes();
        if !tail.is_empty() {
            let mut k = 0u32;
            for (i, &b) in tail.iter().enumerate() {
                k |= (b as u32) << (8 * i);
            }
            h ^= m32_scramble(k);
        }
        h ^= self.total as u32;
        h ^= h >> 16;
        h = h.wrapping_mul(0x85eb_ca6b);
        h ^= h >> 13;
        h = h.wrapping_mul(0xc2b2_ae35);
        h ^= h >> 16;
        h.to_be_bytes().to_vec()
    }
}

/// MurmurHash3's 32-bit finalization mix.
fn fmix32(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

/// MurmurHash3 x86 128-bit (php `murmur3c`).
#[derive(Clone)]
pub struct Murmur3c {
    h: [u32; 4],
    total: u64,
    tail: Tail<16>,
}

impl Murmur3c {
    /// Starts the hash; php truncates the seed to 32 bits.
    pub fn new(seed: u64) -> Self {
        Self { h: [seed as u32; 4], total: 0, tail: Tail::new() }
    }
}

impl Incremental for Murmur3c {
    /// Mixes each completed 16-byte block and keeps the partial block.
    fn feed(&mut self, data: &[u8]) {
        const C: [u32; 4] = [0x239b_961b, 0xab0e_9789, 0x38b3_4ae5, 0xa1e3_8b93];
        const ADD: [u32; 4] = [0x561c_cd1b, 0x0bca_a747, 0x96cd_1c35, 0x32ac_3b17];
        const ROT_K: [u32; 4] = [15, 16, 17, 18];
        const ROT_H: [u32; 4] = [19, 17, 15, 13];
        self.total = self.total.wrapping_add(data.len() as u64);
        let h = &mut self.h;
        self.tail.push(data, |b| {
            for lane in 0..4 {
                let k = u32::from_le_bytes([b[4 * lane], b[4 * lane + 1], b[4 * lane + 2], b[4 * lane + 3]]);
                h[lane] ^= k
                    .wrapping_mul(C[lane])
                    .rotate_left(ROT_K[lane])
                    .wrapping_mul(C[(lane + 1) % 4]);
                h[lane] = h[lane]
                    .rotate_left(ROT_H[lane])
                    .wrapping_add(h[(lane + 1) % 4])
                    .wrapping_mul(5)
                    .wrapping_add(ADD[lane]);
            }
        });
    }
    /// Mixes the tail words, applies length and avalanche; h1..h4 as big-endian words.
    fn done(self) -> Vec<u8> {
        const C: [u32; 4] = [0x239b_961b, 0xab0e_9789, 0x38b3_4ae5, 0xa1e3_8b93];
        const ROT_K: [u32; 4] = [15, 16, 17, 18];
        let mut h = self.h;
        let tail = self.tail.bytes();
        for lane in 0..4 {
            let start = 4 * lane;
            if tail.len() > start {
                let mut k = 0u32;
                for (i, &b) in tail[start..tail.len().min(start + 4)].iter().enumerate() {
                    k |= (b as u32) << (8 * i);
                }
                h[lane] ^= k
                    .wrapping_mul(C[lane])
                    .rotate_left(ROT_K[lane])
                    .wrapping_mul(C[(lane + 1) % 4]);
            }
        }
        let len = self.total as u32;
        for word in &mut h {
            *word ^= len;
        }
        h[0] = h[0].wrapping_add(h[1]).wrapping_add(h[2]).wrapping_add(h[3]);
        h[1] = h[1].wrapping_add(h[0]);
        h[2] = h[2].wrapping_add(h[0]);
        h[3] = h[3].wrapping_add(h[0]);
        for word in &mut h {
            *word = fmix32(*word);
        }
        h[0] = h[0].wrapping_add(h[1]).wrapping_add(h[2]).wrapping_add(h[3]);
        h[1] = h[1].wrapping_add(h[0]);
        h[2] = h[2].wrapping_add(h[0]);
        h[3] = h[3].wrapping_add(h[0]);
        h.iter().flat_map(|word| word.to_be_bytes()).collect()
    }
}

/// MurmurHash3's 64-bit finalization mix.
fn fmix64(mut k: u64) -> u64 {
    k ^= k >> 33;
    k = k.wrapping_mul(0xff51_afd7_ed55_8ccd);
    k ^= k >> 33;
    k = k.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    k ^ (k >> 33)
}

const X64_C1: u64 = 0x87c3_7b91_1142_53d5;
const X64_C2: u64 = 0x4cf5_ad43_2745_937f;

/// MurmurHash3 x64 128-bit (php `murmur3f`) with the full 64-bit seed in both lanes.
#[derive(Clone)]
pub struct Murmur3f {
    h1: u64,
    h2: u64,
    total: u64,
    tail: Tail<16>,
}

impl Murmur3f {
    /// Starts the hash with `seed` in both state words.
    pub fn new(seed: u64) -> Self {
        Self { h1: seed, h2: seed, total: 0, tail: Tail::new() }
    }
}

impl Incremental for Murmur3f {
    /// Mixes each completed 16-byte block and keeps the partial block.
    fn feed(&mut self, data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        let (h1, h2) = (&mut self.h1, &mut self.h2);
        self.tail.push(data, |b| {
            let mut k1 = u64::from_le_bytes(b[..8].try_into().expect("8-byte half block"));
            let mut k2 = u64::from_le_bytes(b[8..16].try_into().expect("8-byte half block"));
            k1 = k1.wrapping_mul(X64_C1).rotate_left(31).wrapping_mul(X64_C2);
            *h1 ^= k1;
            *h1 = h1.rotate_left(27).wrapping_add(*h2).wrapping_mul(5).wrapping_add(0x52dc_e729);
            k2 = k2.wrapping_mul(X64_C2).rotate_left(33).wrapping_mul(X64_C1);
            *h2 ^= k2;
            *h2 = h2.rotate_left(31).wrapping_add(*h1).wrapping_mul(5).wrapping_add(0x3849_5ab5);
        });
    }
    /// Mixes the tail, applies length and avalanche; h1 then h2 as big-endian words.
    fn done(self) -> Vec<u8> {
        let (mut h1, mut h2) = (self.h1, self.h2);
        let tail = self.tail.bytes();
        let mut k1 = 0u64;
        let mut k2 = 0u64;
        for (index, &byte) in tail.iter().enumerate() {
            if index < 8 {
                k1 |= u64::from(byte) << (8 * index);
            } else {
                k2 |= u64::from(byte) << (8 * (index - 8));
            }
        }
        if tail.len() > 8 {
            h2 ^= k2.wrapping_mul(X64_C2).rotate_left(33).wrapping_mul(X64_C1);
        }
        if !tail.is_empty() {
            h1 ^= k1.wrapping_mul(X64_C1).rotate_left(31).wrapping_mul(X64_C2);
        }
        h1 ^= self.total;
        h2 ^= self.total;
        h1 = h1.wrapping_add(h2);
        h2 = h2.wrapping_add(h1);
        h1 = fmix64(h1);
        h2 = fmix64(h2);
        h1 = h1.wrapping_add(h2);
        h2 = h2.wrapping_add(h1);
        let mut out = Vec::with_capacity(16);
        out.extend(h1.to_be_bytes());
        out.extend(h2.to_be_bytes());
        out
    }
}
