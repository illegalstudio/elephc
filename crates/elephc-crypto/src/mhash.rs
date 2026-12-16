//! Purpose:
//! PHP's deprecated `mhash` compatibility layer: the numeric algorithm ids, their
//! names, and the salted S2K key generator of `mhash_keygen_s2k()`.
//!
//! Called from:
//! - `crate::prelude_abi` (the compiled hash prelude) and Magician's eval bindings.
//!
//! Key details:
//! - `TABLE` is php-src's `mhash_to_hash` table: the index is the `MHASH_*` constant
//!   value and a `None` row is an id PHP never assigned (4, 6 and 26).
//! - `mhash_count()` answers the highest id, not the number of rows.

use crate::algos::make;

/// One assigned mhash id: its `MHASH_`-less constant name and the `hash()` algorithm.
type Row = Option<(&'static str, &'static str)>;

/// php-src's `mhash_to_hash` table, indexed by the `MHASH_*` constant value.
const TABLE: [Row; 42] = [
    Some(("CRC32", "crc32")),
    Some(("MD5", "md5")),
    Some(("SHA1", "sha1")),
    Some(("HAVAL256", "haval256,3")),
    None,
    Some(("RIPEMD160", "ripemd160")),
    None,
    Some(("TIGER", "tiger192,3")),
    Some(("GOST", "gost")),
    Some(("CRC32B", "crc32b")),
    Some(("HAVAL224", "haval224,3")),
    Some(("HAVAL192", "haval192,3")),
    Some(("HAVAL160", "haval160,3")),
    Some(("HAVAL128", "haval128,3")),
    Some(("TIGER128", "tiger128,3")),
    Some(("TIGER160", "tiger160,3")),
    Some(("MD4", "md4")),
    Some(("SHA256", "sha256")),
    Some(("ADLER32", "adler32")),
    Some(("SHA224", "sha224")),
    Some(("SHA512", "sha512")),
    Some(("SHA384", "sha384")),
    Some(("WHIRLPOOL", "whirlpool")),
    Some(("RIPEMD128", "ripemd128")),
    Some(("RIPEMD256", "ripemd256")),
    Some(("RIPEMD320", "ripemd320")),
    None,
    Some(("SNEFRU256", "snefru256")),
    Some(("MD2", "md2")),
    Some(("FNV132", "fnv132")),
    Some(("FNV1A32", "fnv1a32")),
    Some(("FNV164", "fnv164")),
    Some(("FNV1A64", "fnv1a64")),
    Some(("JOAAT", "joaat")),
    Some(("CRC32C", "crc32c")),
    Some(("MURMUR3A", "murmur3a")),
    Some(("MURMUR3C", "murmur3c")),
    Some(("MURMUR3F", "murmur3f")),
    Some(("XXH32", "xxh32")),
    Some(("XXH64", "xxh64")),
    Some(("XXH3", "xxh3")),
    Some(("XXH128", "xxh128")),
];

/// The salt width of the salted S2K construction (`SALT_SIZE` in php-src).
const S2K_SALT_SIZE: usize = 8;

/// Every `MHASH_*` constant as `(name without the prefix, value)`, in id order.
pub fn constants() -> impl Iterator<Item = (&'static str, i64)> {
    TABLE
        .iter()
        .enumerate()
        .filter_map(|(id, row)| row.map(|(name, _)| (name, id as i64)))
}

/// The highest assigned mhash id, which is what PHP's `mhash_count()` returns.
pub fn count() -> i64 {
    TABLE.len() as i64 - 1
}

/// Looks up one row; an out-of-range or unassigned id has none.
fn row(id: i64) -> Row {
    usize::try_from(id).ok().and_then(|index| TABLE.get(index).copied()).flatten()
}

/// The mhash name of `id` (`"SHA256"`), or `None` for an id PHP does not know.
pub fn name(id: i64) -> Option<&'static str> {
    row(id).map(|(name, _)| name)
}

/// The `hash()` algorithm behind `id` (`"sha256"`), or `None` for an unknown id.
pub fn algorithm(id: i64) -> Option<&'static str> {
    row(id).map(|(_, algorithm)| algorithm)
}

/// PHP `mhash_keygen_s2k()`: derives `length` bytes from `password` and `salt` with the
/// salted S2K scheme of RFC 4880 section 3.7.1.2, under the algorithm `algo`.
///
/// The salt is zero-padded or cut to 8 bytes. Block `i` hashes `i` zero bytes, the
/// padded salt, then the password; blocks are concatenated and cut to `length`.
/// Returns `None` for an unknown algorithm.
pub fn keygen_s2k(algo: &str, password: &[u8], salt: &[u8], length: usize) -> Option<Vec<u8>> {
    let digest_size = make(algo)?.output_size();
    let mut padded_salt = [0u8; S2K_SALT_SIZE];
    let used = salt.len().min(S2K_SALT_SIZE);
    padded_salt[..used].copy_from_slice(&salt[..used]);
    let blocks = length.div_ceil(digest_size);
    // Charged against `memory_limit` and fallible: an unsatisfiable length is refused
    // (`None`), not an abort. The charge is released when this function returns.
    let mut key = elephc_memory_contract::charged_with_capacity(length)?;
    // One reusable zero buffer feeds the `block` leading zero bytes in bounded slices.
    let zeros = [0u8; 4096];
    for block in 0..blocks {
        let mut state = make(algo)?;
        let mut remaining = block;
        while remaining > 0 {
            let step = remaining.min(zeros.len());
            state.update(&zeros[..step]);
            remaining -= step;
        }
        state.update(&padded_salt);
        state.update(password);
        let digest = state.finalize_box();
        let room = length - key.len();
        key.extend_from_slice(&digest[..digest.len().min(room)]);
    }
    Some(key.into_parts().0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders bytes as a lowercase hex `String` for readable assertions.
    fn hex_string(bytes: &[u8]) -> String {
        String::from_utf8(crate::kdf::hex(bytes)).expect("hex is ASCII")
    }

    /// The id space has the three holes php-src leaves and ends at XXH128.
    #[test]
    fn ids_follow_the_php_table() {
        assert_eq!(count(), 41);
        assert_eq!(name(0), Some("CRC32"));
        assert_eq!(algorithm(3), Some("haval256,3"));
        assert_eq!(algorithm(7), Some("tiger192,3"));
        assert_eq!(name(17), Some("SHA256"));
        assert_eq!(name(41), Some("XXH128"));
        for hole in [-1, 4, 6, 26, 42] {
            assert_eq!(name(hole), None);
            assert_eq!(algorithm(hole), None);
        }
    }

    /// Every assigned id resolves to an algorithm the bridge can actually compute.
    #[test]
    fn every_row_names_a_known_algorithm() {
        for (name, id) in constants() {
            let algorithm = algorithm(id).expect("assigned id");
            assert!(make(algorithm).is_some(), "MHASH_{name} maps to unknown {algorithm}");
        }
        assert_eq!(constants().count(), 39);
    }

    /// A key long enough that the leading zero run exceeds the 4096-byte reusable buffer
    /// still matches php, and an unsatisfiable length is refused instead of aborting.
    #[test]
    fn keygen_s2k_long_keys_and_bounds() {
        let key = keygen_s2k("md5", b"password", b"salt", 70000).unwrap();
        assert_eq!(key.len(), 70000);
        let mut md5 = make("md5").unwrap();
        md5.update(&key);
        assert_eq!(hex_string(&md5.finalize_box()), "ff299facf5d31a2f60fba6ac851d2b85");
        assert!(keygen_s2k("md5", b"p", b"s", usize::MAX / 2).is_none());
        assert!(keygen_s2k("md5", b"p", b"s", usize::MAX).is_none());
    }

    /// S2K vectors from PHP 8: multi-block output, a salt longer than 8 bytes, an empty
    /// salt, and a checksum algorithm (which S2K, unlike HMAC, accepts).
    #[test]
    fn keygen_s2k_matches_php() {
        assert_eq!(
            hex_string(&keygen_s2k("sha1", b"password", b"salt", 40).unwrap()),
            "4e7fc1595f4b321502a3539766549c26fa413e35947b8b89fbcd7022a0606d1d53bda239e5ee554e"
        );
        assert_eq!(
            hex_string(&keygen_s2k("md5", b"password", b"saltsaltsaltsalt", 20).unwrap()),
            "ae7cf6d3a33a2117fa4f008d66f6d26f4958de2d"
        );
        assert_eq!(hex_string(&keygen_s2k("md5", b"password", b"", 5).unwrap()), "3bb333819d");
        assert_eq!(
            hex_string(&keygen_s2k("crc32", b"password", b"s", 9).unwrap()),
            "60f439d6c4de64c1b1"
        );
    }
}
