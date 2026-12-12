//! Purpose:
//! Internal hashing state abstraction and the algorithm-name table for
//! elephc-crypto. Unifies RustCrypto DynDigest hashers with non-crypto checksums.
//!
//! Called from:
//! - `crate` (lib.rs) C ABI functions via `make()`.
//!
//! Key details:
//! - `HashState` is object-safe so a heterogeneous hasher lives behind one
//!   `Box<dyn HashState>`. `block_size` feeds the generic HMAC construction.
//! - Every state is incremental: it retains at most one algorithm block (or a few
//!   machine words), never the whole input, and `finalize_box` does not clone.
//! - Algorithm names are matched ASCII case-insensitively, as php-src lowercases the
//!   name before its table lookup; `ALGOS` keeps PHP's `hash_algos()` order.
//! - MurmurHash3 and xxHash accept PHP's `seed` option, and xxh3/xxh128 a `secret`;
//!   `make_with` is the only constructor that honors them.

use crate::incremental::{self, inc};
use crate::legacy::{haval::HavalContext, snefru::SnefruContext};
use crate::murmur::{Murmur3a, Murmur3c, Murmur3f};
use crate::xxh3_secret::SecretXxh3;
use digest::DynDigest;

/// Object-safe streaming hash state covering both RustCrypto `DynDigest`
/// algorithms and the non-`DynDigest` checksums (crc32, adler32, fnv, joaat).
pub trait HashState {
    /// Feeds more input into the running digest.
    fn update(&mut self, data: &[u8]);
    /// Consumes the state and returns the raw digest bytes.
    fn finalize_box(self: Box<Self>) -> Vec<u8>;
    /// Raw digest size in bytes (e.g. 32 for sha256).
    fn output_size(&self) -> usize;
    /// Algorithm block size in bytes, used by the HMAC key schedule.
    /// 0 is the sentinel for "not a valid HMAC algorithm" (checksums): PHP rejects
    /// `hash_hmac()` over them with a ValueError.
    fn block_size(&self) -> usize;
    /// Clones the running state (backs hash_copy / `clone $ctx`).
    fn box_clone(&self) -> Box<dyn HashState>;
}

/// Wraps any RustCrypto `DynDigest` hasher as a `HashState`, carrying the
/// algorithm block size (DynDigest does not expose it).
struct DigestState {
    inner: Box<dyn DynDigest>,
    block: usize,
}

impl HashState for DigestState {
    /// Feeds input into the boxed DynDigest.
    fn update(&mut self, data: &[u8]) {
        self.inner.update(data);
    }
    /// Finalizes the boxed DynDigest into its raw digest bytes.
    fn finalize_box(self: Box<Self>) -> Vec<u8> {
        self.inner.finalize().to_vec()
    }
    /// Returns the DynDigest's raw output size.
    fn output_size(&self) -> usize {
        self.inner.output_size()
    }
    /// Returns the stored algorithm block size.
    fn block_size(&self) -> usize {
        self.block
    }
    /// Clones the underlying DynDigest state.
    fn box_clone(&self) -> Box<dyn HashState> {
        Box::new(DigestState { inner: self.inner.box_clone(), block: self.block })
    }
}

/// Builds a boxed `DigestState` for a default-constructed RustCrypto hasher.
fn digest_state<D>(block: usize) -> Box<dyn HashState>
where
    D: digest::Digest + digest::FixedOutputReset + Clone + 'static,
{
    Box::new(DigestState { inner: Box::new(D::new()), block })
}

/// CRC-32/BZIP2 = PHP's non-`b` "crc32", serialized little-endian like php-src.
static CRC32_BZIP2: crc::Crc<u32> = crc::Crc::<u32>::new(&crc::CRC_32_BZIP2);

/// CRC-32C (CRC-32/ISCSI, Castagnoli) = PHP "crc32c"; big-endian hex.
static CRC32C: crc::Crc<u32> = crc::Crc::<u32>::new(&crc::CRC_32_ISCSI);

/// Every algorithm name PHP's `hash_algos()` reports, in php-src's registration order.
pub const ALGOS: &[&str] = &[
    "md2", "md4", "md5", "sha1", "sha224", "sha256", "sha384", "sha512/224", "sha512/256",
    "sha512", "sha3-224", "sha3-256", "sha3-384", "sha3-512", "ripemd128", "ripemd160",
    "ripemd256", "ripemd320", "whirlpool", "tiger128,3", "tiger160,3", "tiger192,3",
    "tiger128,4", "tiger160,4", "tiger192,4", "snefru", "snefru256", "gost", "gost-crypto",
    "adler32", "crc32", "crc32b", "crc32c", "fnv132", "fnv1a32", "fnv164", "fnv1a64", "joaat",
    "murmur3a", "murmur3c", "murmur3f", "xxh32", "xxh64", "xxh3", "xxh128", "haval128,3",
    "haval160,3", "haval192,3", "haval224,3", "haval256,3", "haval128,4", "haval160,4",
    "haval192,4", "haval224,4", "haval256,4", "haval128,5", "haval160,5", "haval192,5",
    "haval224,5", "haval256,5",
];

/// The smallest secret xxh3/xxh128 accept (`XXH3_SECRET_SIZE_MIN`).
pub const XXH3_SECRET_MIN: usize = 136;

/// PHP's per-call `options` for the algorithms that read them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HashOptions {
    /// The `seed` option, as the raw 64-bit pattern of PHP's integer.
    pub seed: Option<u64>,
    /// The `secret` option; only xxh3 and xxh128 read it.
    pub secret: Option<Vec<u8>>,
}

/// Returns the canonical lowercase spelling of `name`, or `None` when PHP has no such
/// algorithm. The match is ASCII case-insensitive, like php-src's lookup.
pub fn canonical(name: &str) -> Option<&'static str> {
    ALGOS.iter().copied().find(|candidate| candidate.eq_ignore_ascii_case(name))
}

/// Whether `name` is usable for HMAC, PBKDF2 and HKDF: PHP's `hash_hmac_algos()` set.
pub fn is_cryptographic(name: &str) -> bool {
    make(name).is_some_and(|state| state.block_size() != 0)
}

/// Raw digest size of `name` in bytes, or `None` for an unknown algorithm.
pub fn digest_size(name: &str) -> Option<usize> {
    make(name).map(|state| state.output_size())
}

/// Resolves an algorithm name plus PHP's `options` to a fresh `HashState`.
///
/// A `seed` reaches MurmurHash3 and xxHash; a `secret` reaches xxh3/xxh128 and must be at
/// least `XXH3_SECRET_MIN` bytes. Every other algorithm ignores both, as php-src does.
/// Returns `None` for an unknown algorithm, a too-short secret, or a seed and a secret
/// given together to xxh3/xxh128: the PHP-visible errors for those belong to the caller.
pub fn make_with(name: &str, options: &HashOptions) -> Option<Box<dyn HashState>> {
    let name = canonical(name)?;
    let seed = options.seed.unwrap_or(0);
    if matches!(name, "xxh3" | "xxh128") {
        if let Some(secret) = &options.secret {
            if options.seed.is_some() || secret.len() < XXH3_SECRET_MIN {
                return None;
            }
            let wide = name == "xxh128";
            return Some(inc(SecretXxh3::new(secret, wide), if wide { 16 } else { 8 }, 0));
        }
    }
    Some(match name {
        "murmur3a" => inc(Murmur3a::new(seed), 4, 0),
        "murmur3c" => inc(Murmur3c::new(seed), 16, 0),
        "murmur3f" => inc(Murmur3f::new(seed), 16, 0),
        "xxh32" => inc(incremental::Xxh32State(xxhash_rust::xxh32::Xxh32::new(seed as u32)), 4, 0),
        "xxh64" => inc(incremental::Xxh64State(xxhash_rust::xxh64::Xxh64::new(seed)), 8, 0),
        "xxh3" => inc(incremental::Xxh3Seeded::new(seed, false), 8, 0),
        "xxh128" => inc(incremental::Xxh3Seeded::new(seed, true), 16, 0),
        other => return make(other),
    })
}

/// Builds a HAVAL state with `passes` passes and `bits` output bits (HMAC block 128).
fn haval(passes: u8, bits: u16) -> Box<dyn HashState> {
    inc(incremental::Haval(HavalContext::new(passes, bits)), usize::from(bits) / 8, 128)
}

/// Builds a Tiger state with `passes` (3 or 4) passes truncated to `out_len` bytes.
fn tiger(passes: u32, out_len: usize) -> Box<dyn HashState> {
    inc(incremental::Tiger::new(passes, out_len), out_len, 64)
}

/// Resolves a PHP hash() algorithm name to a freshly initialized `HashState`,
/// or `None` if the algorithm is unsupported (caller maps to PHP ValueError).
///
/// The name is matched ASCII case-insensitively: `SHA256` and `sha256` are the same
/// algorithm in PHP.
pub fn make(name: &str) -> Option<Box<dyn HashState>> {
    use ripemd::{Ripemd128, Ripemd160, Ripemd256, Ripemd320};
    use sha2::{Sha224, Sha256, Sha384, Sha512, Sha512_224, Sha512_256};
    use sha3::{Sha3_224, Sha3_256, Sha3_384, Sha3_512};
    let lowered;
    let name = if name.bytes().any(|byte| byte.is_ascii_uppercase()) {
        lowered = name.to_ascii_lowercase();
        lowered.as_str()
    } else {
        name
    };
    Some(match name {
        "md2" => digest_state::<md2::Md2>(16),
        "md4" => digest_state::<md4::Md4>(64),
        "md5" => digest_state::<md5::Md5>(64),
        "sha1" => digest_state::<sha1::Sha1>(64),
        "sha224" => digest_state::<Sha224>(64),
        "sha256" => digest_state::<Sha256>(64),
        "sha384" => digest_state::<Sha384>(128),
        "sha512" => digest_state::<Sha512>(128),
        "sha512/224" => digest_state::<Sha512_224>(128),
        "sha512/256" => digest_state::<Sha512_256>(128),
        "sha3-224" => digest_state::<Sha3_224>(144),
        "sha3-256" => digest_state::<Sha3_256>(136),
        "sha3-384" => digest_state::<Sha3_384>(104),
        "sha3-512" => digest_state::<Sha3_512>(72),
        "ripemd128" => digest_state::<Ripemd128>(64),
        "ripemd160" => digest_state::<Ripemd160>(64),
        "ripemd256" => digest_state::<Ripemd256>(64),
        "ripemd320" => digest_state::<Ripemd320>(64),
        "whirlpool" => digest_state::<whirlpool::Whirlpool>(64),
        "gost" => digest_state::<gost94::Gost94Test>(32),
        "gost-crypto" => digest_state::<gost94::Gost94CryptoPro>(32),
        "tiger128,3" => tiger(3, 16),
        "tiger160,3" => tiger(3, 20),
        "tiger192,3" => tiger(3, 24),
        "tiger128,4" => tiger(4, 16),
        "tiger160,4" => tiger(4, 20),
        "tiger192,4" => tiger(4, 24),
        "snefru" | "snefru256" => inc(incremental::Snefru(SnefruContext::new()), 32, 32),
        "haval128,3" => haval(3, 128),
        "haval160,3" => haval(3, 160),
        "haval192,3" => haval(3, 192),
        "haval224,3" => haval(3, 224),
        "haval256,3" => haval(3, 256),
        "haval128,4" => haval(4, 128),
        "haval160,4" => haval(4, 160),
        "haval192,4" => haval(4, 192),
        "haval224,4" => haval(4, 224),
        "haval256,4" => haval(4, 256),
        "haval128,5" => haval(5, 128),
        "haval160,5" => haval(5, 160),
        "haval192,5" => haval(5, 192),
        "haval224,5" => haval(5, 224),
        "haval256,5" => haval(5, 256),
        "murmur3a" => inc(Murmur3a::new(0), 4, 0),
        "murmur3c" => inc(Murmur3c::new(0), 16, 0),
        "murmur3f" => inc(Murmur3f::new(0), 16, 0),
        "xxh32" => inc(incremental::Xxh32State(xxhash_rust::xxh32::Xxh32::new(0)), 4, 0),
        "xxh64" => inc(incremental::Xxh64State(xxhash_rust::xxh64::Xxh64::new(0)), 8, 0),
        "xxh3" => inc(incremental::Xxh3Seeded::new(0, false), 8, 0),
        "xxh128" => inc(incremental::Xxh3Seeded::new(0, true), 16, 0),
        "crc32" => inc(incremental::CrcCrate::new(&CRC32_BZIP2, true), 4, 0),
        "crc32b" => inc(incremental::Crc32b(crc32fast::Hasher::new()), 4, 0),
        "crc32c" => inc(incremental::CrcCrate::new(&CRC32C, false), 4, 0),
        "adler32" => inc(incremental::Adler(adler2::Adler32::new()), 4, 0),
        "fnv132" => inc(incremental::Fnv32::new(false), 4, 0),
        "fnv1a32" => inc(incremental::Fnv32::new(true), 4, 0),
        "fnv164" => inc(incremental::Fnv64::new(false), 8, 0),
        "fnv1a64" => inc(incremental::Fnv64::new(true), 8, 0),
        "joaat" => inc(incremental::Joaat::default(), 4, 0),
        _ => return None,
    })
}
