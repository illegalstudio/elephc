//! Purpose:
//! PHP's two HMAC-based key-derivation functions, `hash_pbkdf2()` and `hash_hkdf()`,
//! over any cryptographic algorithm of the bridge.
//!
//! Called from:
//! - `crate::prelude_abi` (the compiled hash prelude) and Magician's eval bindings.
//!
//! Key details:
//! - Both follow php-src's `ext/hash/hash.c` byte for byte, including the way
//!   `hash_pbkdf2()` counts `$length` in hexits when the output is not raw.
//! - Argument validation that PHP reports as a `ValueError` (non-positive iterations,
//!   negative lengths, an empty HKDF key) belongs to the callers; these functions only
//!   return `None` for what they cannot compute.

use crate::hmac::HmacKey;

/// The largest HKDF output php-src allows, in digest blocks (RFC 5869 section 2.3).
pub const HKDF_MAX_BLOCKS: usize = 255;

/// Lowercase hexadecimal encoding of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> Vec<u8> {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = Vec::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[usize::from(byte >> 4)]);
        out.push(DIGITS[usize::from(byte & 0x0f)]);
    }
    out
}

/// PHP `hash_pbkdf2($algo, $password, $salt, $iterations, $length, $binary)`.
///
/// `length == 0` selects the whole digest: its raw size when `binary`, twice that in
/// hexits otherwise. A non-zero `length` counts raw bytes when `binary` and hexits
/// otherwise, exactly as PHP documents it. Returns `None` for an unknown or
/// non-cryptographic algorithm and for `iterations == 0`.
pub fn pbkdf2(
    algo: &str,
    password: &[u8],
    salt: &[u8],
    iterations: u64,
    length: usize,
    binary: bool,
) -> Option<Vec<u8>> {
    if iterations == 0 {
        return None;
    }
    let key = HmacKey::new(algo, password)?;
    let digest_size = key.output_size();
    let length = match (length, binary) {
        (0, true) => digest_size,
        (0, false) => digest_size * 2,
        (length, _) => length,
    };
    let raw_length = if binary { length } else { length.div_ceil(2) };
    let blocks = raw_length.div_ceil(digest_size);
    // The output is built at its final size, one block at a time. The reservation is
    // charged against `memory_limit` (the compiled program dies with PHP's memory fatal
    // past it) and fallible: an unsatisfiable length is refused (`None`), never an abort.
    // The charge is released when this function returns; the caller copies the key.
    let mut out = elephc_memory_contract::charged_with_capacity(length)?;
    let mut folded = vec![0u8; digest_size];
    for block in 1..=blocks {
        let counter = (block as u32).to_be_bytes();
        let mut digest = key.sign(&[salt, &counter]);
        folded.copy_from_slice(&digest);
        for _ in 1..iterations {
            digest = key.sign(&[&digest]);
            for (acc, byte) in folded.iter_mut().zip(&digest) {
                *acc ^= byte;
            }
        }
        let room = length - out.len();
        if binary {
            out.extend_from_slice(&folded[..folded.len().min(room)]);
        } else {
            let encoded = hex(&folded);
            out.extend_from_slice(&encoded[..encoded.len().min(room)]);
        }
    }
    Some(out.into_parts().0)
}

/// PHP `hash_hkdf($algo, $key, $length, $info, $salt)`, returning raw bytes.
///
/// `length == 0` selects one digest. Returns `None` for an unknown or non-cryptographic
/// algorithm and for a length above `HKDF_MAX_BLOCKS` digests.
pub fn hkdf(algo: &str, key: &[u8], length: usize, info: &[u8], salt: &[u8]) -> Option<Vec<u8>> {
    let extract = HmacKey::new(algo, salt)?;
    let digest_size = extract.output_size();
    let length = if length == 0 { digest_size } else { length };
    if length > digest_size * HKDF_MAX_BLOCKS {
        return None;
    }
    let prk = extract.sign(&[key]);
    let expand = HmacKey::new(algo, &prk)?;
    let mut out = Vec::with_capacity(length.div_ceil(digest_size) * digest_size);
    let mut previous: Vec<u8> = Vec::new();
    let mut counter = 1u8;
    while out.len() < length {
        previous = expand.sign(&[&previous, info, &[counter]]);
        out.extend_from_slice(&previous);
        counter = counter.wrapping_add(1);
    }
    out.truncate(length);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders bytes as a lowercase hex `String` for readable assertions.
    fn hex_string(bytes: &[u8]) -> String {
        String::from_utf8(hex(bytes)).expect("hex is ASCII")
    }

    /// `length == 0` yields the whole digest in hexits, matching PHP 8.
    #[test]
    fn pbkdf2_defaults_to_the_full_hex_digest() {
        let out = pbkdf2("sha1", b"p", b"s", 1, 0, false).expect("sha1 is cryptographic");
        assert_eq!(out, b"843c87e7eda3ee2f64a61c8d1f997842651ddad0");
    }

    /// A non-raw `length` counts hexits, an odd one cutting a byte in half; a raw
    /// `length` counts bytes. Vectors from PHP 8.
    #[test]
    fn pbkdf2_length_counts_hexits_unless_binary() {
        assert_eq!(pbkdf2("sha1", b"p", b"s", 2, 7, false).unwrap(), b"ea4b66d");
        assert_eq!(hex_string(&pbkdf2("sha1", b"p", b"s", 2, 7, true).unwrap()), "ea4b66d4030c71");
    }

    /// An output longer than one digest chains several counter blocks.
    #[test]
    fn pbkdf2_spans_several_blocks() {
        assert_eq!(
            pbkdf2("sha1", b"p", b"s", 2, 50, false).unwrap(),
            b"ea4b66d4030c711fa7c569b86856f404c929ee0a3a54b9691e"
        );
        assert_eq!(
            hex_string(&pbkdf2("sha1", b"p", b"s", 2, 50, true).unwrap()),
            "ea4b66d4030c711fa7c569b86856f404c929ee0a3a54b9691e65644bf909acc30aa73b150d756208a7bb2c6a2a910e759c4d"
        );
    }

    /// Empty salts and passwords, and a password longer than the block, are all valid.
    #[test]
    fn pbkdf2_accepts_empty_and_oversized_inputs() {
        assert_eq!(
            pbkdf2("sha1", b"p", b"", 2, 0, false).unwrap(),
            b"64e1ef14475bda1e80c09b80a11d17b2e47b2b42"
        );
        assert_eq!(
            pbkdf2("sha1", b"", b"", 2, 0, false).unwrap(),
            b"620c000a06fed9c10bca11516b3ac0228d671700"
        );
        let long = vec![b'p'; 200];
        assert_eq!(
            pbkdf2("sha256", &long, b"s", 3, 0, false).unwrap(),
            b"713497d53557fa244334579f7b13c07df1f0c4c2f1f46fad201c5804742e127f"
        );
    }

    /// Lengths that cut the last block (hex and raw) match php byte for byte.
    #[test]
    fn pbkdf2_truncated_outputs_match_php() {
        assert_eq!(
            pbkdf2("sha256", b"p", b"s", 3, 101, false).unwrap(),
            b"3c174b26bc748c193e403d2d198cf1a278daad183cc2342a2aaef3af44d55be27acbe613ec7dce3abde193c3ded7830d4cfa6"
        );
        let raw = pbkdf2("sha256", b"p", b"s", 3, 101, true).unwrap();
        assert_eq!(raw.len(), 101);
        let mut md5 = crate::algos::make("md5").unwrap();
        md5.update(&raw);
        assert_eq!(hex_string(&md5.finalize_box()), "8e60cdd58e0fedd650afe7a2a2c7e1b1");
        assert_eq!(
            hex_string(&pbkdf2("sha256", b"p", b"s", 3, 33, true).unwrap()),
            "3c174b26bc748c193e403d2d198cf1a278daad183cc2342a2aaef3af44d55be27a"
        );
    }

    /// An unsatisfiable length is refused through a fallible allocation instead of
    /// aborting the process, before any hashing happens.
    #[test]
    fn pbkdf2_refuses_unallocatable_lengths() {
        assert!(pbkdf2("sha1", b"p", b"s", 1, usize::MAX / 2, true).is_none());
        assert!(pbkdf2("sha1", b"p", b"s", 1, usize::MAX, false).is_none());
    }

    /// Checksums, unknown names and a zero iteration count are refused.
    #[test]
    fn pbkdf2_refuses_what_php_rejects() {
        assert!(pbkdf2("crc32", b"p", b"s", 1, 0, false).is_none());
        assert!(pbkdf2("nope", b"p", b"s", 1, 0, false).is_none());
        assert!(pbkdf2("sha1", b"p", b"s", 0, 0, false).is_none());
    }

    /// The algorithm name is case-insensitive, like every other entry point.
    #[test]
    fn pbkdf2_accepts_an_uppercase_algorithm() {
        assert_eq!(
            pbkdf2("SHA1", b"p", b"s", 1, 0, false).unwrap(),
            b"843c87e7eda3ee2f64a61c8d1f997842651ddad0"
        );
    }

    /// HKDF vectors from PHP 8: default length, a short output, a multi-block output.
    #[test]
    fn hkdf_matches_php() {
        assert_eq!(
            hex_string(&hkdf("sha256", b"k", 0, b"", b"").unwrap()),
            "e4993d66ff42f5306afa8c1ebaf61c7322a5cf619b8b096c22cbe6ac8eee7ef2"
        );
        assert_eq!(
            hex_string(&hkdf("sha256", b"k", 10, b"info", b"salt").unwrap()),
            "9282e7ea47d85aa0044a"
        );
        assert_eq!(
            hex_string(&hkdf("sha256", b"k", 80, b"info", b"salt").unwrap()),
            "9282e7ea47d85aa0044a5b857102794f11e1a08fd840f5802875ee19a98246416308a78182cf9eca7b375ec56c781ce9e3ed094865a3fca53d40c7cc382da776238b456b4225037f76ee493aea7a2893"
        );
        assert_eq!(
            hex_string(&hkdf("md5", b"k", 0, b"", b"").unwrap()),
            "05797e20e9040b6a53f415f4d060992b"
        );
    }

    /// The output is capped at 255 digests, and checksums are refused.
    #[test]
    fn hkdf_enforces_its_limits() {
        assert_eq!(hkdf("sha256", b"k", 255 * 32, b"", b"").unwrap().len(), 8160);
        assert!(hkdf("sha256", b"k", 255 * 32 + 1, b"", b"").is_none());
        assert!(hkdf("crc32", b"k", 0, b"", b"").is_none());
    }
}
