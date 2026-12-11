//! Purpose:
//! Constant-memory incremental states for the checksum and legacy hash families
//! (crc32*, adler32, fnv*, joaat, xxh*, haval, tiger, snefru), plus the generic
//! `Inc` wrapper that exposes any of them as a `HashState`.
//!
//! Called from:
//! - `crate::algos::make` / `make_with`, which build one `Inc` per algorithm.
//!
//! Key details:
//! - Every state keeps O(1) bytes (at most one algorithm block), never the input,
//!   and is `Clone` so `hash_copy` continues independently.
//! - `done` consumes the state: finalization never clones accumulated input.
//! - Digest byte order matches php-src (crc32 little-endian, the rest big-endian).

use crate::algos::HashState;
use crate::legacy::{haval::HavalContext, snefru::SnefruContext, tiger::TigerContext};

/// A hash that can be fed in arbitrary chunks and finished into raw digest bytes.
pub trait Incremental: Clone + 'static {
    /// Feeds the next chunk of input; an empty chunk is a no-op.
    fn feed(&mut self, data: &[u8]);
    /// Consumes the state and returns the raw digest bytes.
    fn done(self) -> Vec<u8>;
}

/// Adapts an `Incremental` hash to the object-safe `HashState` trait.
pub struct Inc<H: Incremental> {
    inner: H,
    out_len: usize,
    block: usize,
}

/// Boxes an `Incremental` hash as a `HashState` with the given output width and
/// HMAC block size (0 marks "not valid for HMAC").
pub fn inc<H: Incremental>(inner: H, out_len: usize, block: usize) -> Box<dyn HashState> {
    Box::new(Inc { inner, out_len, block })
}

impl<H: Incremental> HashState for Inc<H> {
    /// Feeds the chunk into the incremental hash.
    fn update(&mut self, data: &[u8]) {
        self.inner.feed(data);
    }
    /// Finishes the incremental hash without copying any buffered input.
    fn finalize_box(self: Box<Self>) -> Vec<u8> {
        (*self).inner.done()
    }
    /// Returns the digest width in bytes.
    fn output_size(&self) -> usize {
        self.out_len
    }
    /// Returns the HMAC block size, or 0 for non-cryptographic checksums.
    fn block_size(&self) -> usize {
        self.block
    }
    /// Clones the running state into an independent context.
    fn box_clone(&self) -> Box<dyn HashState> {
        Box::new(Inc { inner: self.inner.clone(), out_len: self.out_len, block: self.block })
    }
}

/// CRC-32 over a `crc` catalog algorithm; `little_endian` selects php's byte order
/// (php serializes the non-`b` "crc32" least-significant byte first).
#[derive(Clone)]
pub struct CrcCrate {
    digest: crc::Digest<'static, u32>,
    little_endian: bool,
}

impl CrcCrate {
    /// Starts a digest over `table` with the requested output byte order.
    pub fn new(table: &'static crc::Crc<u32>, little_endian: bool) -> Self {
        Self { digest: table.digest(), little_endian }
    }
}

impl Incremental for CrcCrate {
    /// Feeds the chunk into the CRC register.
    fn feed(&mut self, data: &[u8]) {
        self.digest.update(data);
    }
    /// Returns the CRC in php's byte order.
    fn done(self) -> Vec<u8> {
        let value = self.digest.finalize();
        if self.little_endian {
            value.to_le_bytes().to_vec()
        } else {
            value.to_be_bytes().to_vec()
        }
    }
}

/// CRC-32/ISO-HDLC (php "crc32b") via `crc32fast`.
#[derive(Clone)]
pub struct Crc32b(pub crc32fast::Hasher);

impl Incremental for Crc32b {
    /// Feeds the chunk into the CRC register.
    fn feed(&mut self, data: &[u8]) {
        self.0.update(data);
    }
    /// Returns the big-endian CRC.
    fn done(self) -> Vec<u8> {
        self.0.finalize().to_be_bytes().to_vec()
    }
}

/// Adler-32 checksum.
#[derive(Clone)]
pub struct Adler(pub adler2::Adler32);

impl Incremental for Adler {
    /// Feeds the chunk into the running sums.
    fn feed(&mut self, data: &[u8]) {
        self.0.write_slice(data);
    }
    /// Returns the big-endian checksum.
    fn done(self) -> Vec<u8> {
        self.0.checksum().to_be_bytes().to_vec()
    }
}

/// FNV-1 / FNV-1a, 32-bit.
#[derive(Clone)]
pub struct Fnv32 {
    hash: u32,
    alt: bool,
}

impl Fnv32 {
    /// Starts FNV-1 (`alt` false) or FNV-1a (`alt` true).
    pub fn new(alt: bool) -> Self {
        Self { hash: 0x811c_9dc5, alt }
    }
}

impl Incremental for Fnv32 {
    /// Folds each byte into the hash.
    fn feed(&mut self, data: &[u8]) {
        for &b in data {
            if self.alt {
                self.hash ^= b as u32;
                self.hash = self.hash.wrapping_mul(0x0100_0193);
            } else {
                self.hash = self.hash.wrapping_mul(0x0100_0193);
                self.hash ^= b as u32;
            }
        }
    }
    /// Returns the big-endian hash.
    fn done(self) -> Vec<u8> {
        self.hash.to_be_bytes().to_vec()
    }
}

/// FNV-1 / FNV-1a, 64-bit.
#[derive(Clone)]
pub struct Fnv64 {
    hash: u64,
    alt: bool,
}

impl Fnv64 {
    /// Starts FNV-1 (`alt` false) or FNV-1a (`alt` true).
    pub fn new(alt: bool) -> Self {
        Self { hash: 0xcbf2_9ce4_8422_2325, alt }
    }
}

impl Incremental for Fnv64 {
    /// Folds each byte into the hash.
    fn feed(&mut self, data: &[u8]) {
        for &b in data {
            if self.alt {
                self.hash ^= b as u64;
                self.hash = self.hash.wrapping_mul(0x0000_0100_0000_01b3);
            } else {
                self.hash = self.hash.wrapping_mul(0x0000_0100_0000_01b3);
                self.hash ^= b as u64;
            }
        }
    }
    /// Returns the big-endian hash.
    fn done(self) -> Vec<u8> {
        self.hash.to_be_bytes().to_vec()
    }
}

/// Jenkins one-at-a-time hash (php "joaat").
#[derive(Clone, Default)]
pub struct Joaat(u32);

impl Incremental for Joaat {
    /// Mixes each byte into the running state.
    fn feed(&mut self, data: &[u8]) {
        for &b in data {
            self.0 = self.0.wrapping_add(b as u32);
            self.0 = self.0.wrapping_add(self.0 << 10);
            self.0 ^= self.0 >> 6;
        }
    }
    /// Applies the final avalanche and returns the big-endian hash.
    fn done(self) -> Vec<u8> {
        let mut h = self.0;
        h = h.wrapping_add(h << 3);
        h ^= h >> 11;
        h = h.wrapping_add(h << 15);
        h.to_be_bytes().to_vec()
    }
}

/// xxHash32 streaming state.
#[derive(Clone)]
pub struct Xxh32State(pub xxhash_rust::xxh32::Xxh32);

impl Incremental for Xxh32State {
    /// Feeds the chunk into the streaming hasher.
    fn feed(&mut self, data: &[u8]) {
        self.0.update(data);
    }
    /// Returns the big-endian digest.
    fn done(self) -> Vec<u8> {
        self.0.digest().to_be_bytes().to_vec()
    }
}

/// xxHash64 streaming state.
#[derive(Clone)]
pub struct Xxh64State(pub xxhash_rust::xxh64::Xxh64);

impl Incremental for Xxh64State {
    /// Feeds the chunk into the streaming hasher.
    fn feed(&mut self, data: &[u8]) {
        self.0.update(data);
    }
    /// Returns the big-endian digest.
    fn done(self) -> Vec<u8> {
        self.0.digest().to_be_bytes().to_vec()
    }
}

/// Seeded xxh3 / xxh128 streaming state (boxed: the hasher carries a large buffer).
#[derive(Clone)]
pub struct Xxh3Seeded {
    state: Box<xxhash_rust::xxh3::Xxh3>,
    wide: bool,
}

impl Xxh3Seeded {
    /// Starts xxh3 (64-bit) or xxh128 (`wide`) with a 64-bit seed.
    pub fn new(seed: u64, wide: bool) -> Self {
        Self { state: Box::new(xxhash_rust::xxh3::Xxh3::with_seed(seed)), wide }
    }
}

impl Incremental for Xxh3Seeded {
    /// Feeds the chunk into the streaming hasher.
    fn feed(&mut self, data: &[u8]) {
        self.state.update(data);
    }
    /// Returns the big-endian 64- or 128-bit digest.
    fn done(self) -> Vec<u8> {
        if self.wide {
            self.state.digest128().to_be_bytes().to_vec()
        } else {
            self.state.digest().to_be_bytes().to_vec()
        }
    }
}

/// HAVAL context adapter.
#[derive(Clone)]
pub struct Haval(pub HavalContext);

impl Incremental for Haval {
    /// Feeds the chunk into the block buffer.
    fn feed(&mut self, data: &[u8]) {
        self.0.update(data);
    }
    /// Returns the digest at the width the context was created with.
    fn done(self) -> Vec<u8> {
        self.0.finalize()
    }
}

/// Tiger context adapter; shorter variants truncate the 192-bit digest.
#[derive(Clone)]
pub struct Tiger {
    ctx: TigerContext,
    out_len: usize,
}

impl Tiger {
    /// Starts Tiger with 3 or 4 `passes`, truncating the output to `out_len` bytes.
    pub fn new(passes: u32, out_len: usize) -> Self {
        Self { ctx: TigerContext::new(passes - 3), out_len }
    }
}

impl Incremental for Tiger {
    /// Feeds the chunk into the block buffer.
    fn feed(&mut self, data: &[u8]) {
        self.ctx.update(data);
    }
    /// Returns the first `out_len` bytes of the Tiger-192 digest.
    fn done(self) -> Vec<u8> {
        self.ctx.finalize()[..self.out_len].to_vec()
    }
}

/// Snefru-256 context adapter.
#[derive(Clone)]
pub struct Snefru(pub SnefruContext);

impl Incremental for Snefru {
    /// Feeds the chunk into the block buffer.
    fn feed(&mut self, data: &[u8]) {
        self.0.update(data);
    }
    /// Returns the 32-byte digest.
    fn done(self) -> Vec<u8> {
        self.0.finalize().to_vec()
    }
}
