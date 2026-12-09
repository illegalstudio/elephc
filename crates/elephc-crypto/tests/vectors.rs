//! Purpose:
//! Integration tests validating elephc-crypto digests against published test
//! vectors and PHP golden values.
//!
//! Called from:
//! - `cargo test -p elephc-crypto` through Rust's test harness.
//!
//! Key details:
//! - Calls the C ABI functions directly (the crate links as an rlib in tests).
//! - Vectors are NIST/RFC published values; non-crypto checksums are cross-checked
//!   against `php -r 'echo hash(...);'`.

use elephc_crypto::*;

/// Convenience: run the one-shot C ABI and return the lowercase hex digest, or
/// `None` when the algorithm is unknown (ABI returns -1).
fn hash_hex(algo: &str, data: &[u8]) -> Option<String> {
    let mut out = [0u8; 64];
    let n = unsafe {
        elephc_crypto_hash(
            algo.as_ptr(),
            algo.len(),
            data.as_ptr(),
            data.len(),
            out.as_mut_ptr(),
        )
    };
    if n < 0 {
        return None;
    }
    Some(out[..n as usize].iter().map(|b| format!("{:02x}", b)).collect())
}

/// Verifies one-shot crypto digests against published NIST/RFC known-answer vectors.
#[test]
fn crypto_one_shot_known_vectors() {
    assert_eq!(hash_hex("md5", b"").unwrap(), "d41d8cd98f00b204e9800998ecf8427e");
    assert_eq!(hash_hex("md5", b"abc").unwrap(), "900150983cd24fb0d6963f7d28e17f72");
    assert_eq!(hash_hex("sha1", b"abc").unwrap(), "a9993e364706816aba3e25717850c26c9cd0d89d");
    assert_eq!(
        hash_hex("sha256", b"abc").unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        hash_hex("sha512", b"abc").unwrap(),
        "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
    );
    assert_eq!(
        hash_hex("sha3-256", b"abc").unwrap(),
        "3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532"
    );
    assert_eq!(hash_hex("ripemd160", b"abc").unwrap(), "8eb208f7e05d987a9b044a8e98c6b087f15a0bfc");
    assert_eq!(hash_hex("xxh128", b"").unwrap(), "99aa06d3014798d86001c324468d497f");
    assert_eq!(hash_hex("xxh128", b"abc").unwrap(), "06b05ab6733a618578af5f94892f3950");
}

/// Verifies known-answer digests (PHP 8.4 golden values for "abc") for every
/// crypto algorithm not already covered by `crypto_one_shot_known_vectors`.
/// This catches name->type mismappings the length-only coverage test cannot —
/// notably md2/md4/md5 and ripemd128, which are all 16 bytes.
#[test]
fn crypto_one_shot_remaining_algorithms_match_php() {
    assert_eq!(hash_hex("md2", b"abc").unwrap(), "da853b0d3f88d99b30283a69e6ded6bb");
    assert_eq!(hash_hex("md4", b"abc").unwrap(), "a448017aaf21d8525fc10ae87aa6729d");
    assert_eq!(
        hash_hex("sha224", b"abc").unwrap(),
        "23097d223405d8228642a477bda255b32aadbce4bda0b3f7e36c9da7"
    );
    assert_eq!(
        hash_hex("sha384", b"abc").unwrap(),
        "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"
    );
    assert_eq!(
        hash_hex("sha512/224", b"abc").unwrap(),
        "4634270f707b6a54daae7530460842e20e37ed265ceee9a43e8924aa"
    );
    assert_eq!(
        hash_hex("sha512/256", b"abc").unwrap(),
        "53048e2681941ef99b2e29b76b4c7dabe4c2d0c634fc6d46e0e2f13107e7af23"
    );
    assert_eq!(
        hash_hex("sha3-224", b"abc").unwrap(),
        "e642824c3f8cf24ad09234ee7d3c766fc9a3a5168d0c94ad73b46fdf"
    );
    assert_eq!(
        hash_hex("sha3-384", b"abc").unwrap(),
        "ec01498288516fc926459f58e2c6ad8df9b473cb0fc08c2596da7cf0e49be4b298d88cea927ac7f539f1edf228376d25"
    );
    assert_eq!(
        hash_hex("sha3-512", b"abc").unwrap(),
        "b751850b1a57168a5693cd924b6b096e08f621827444f70d884f5d0240d2712e10e116e9192af3c91a7ec57647e3934057340b4cf408d5a56592f8274eec53f0"
    );
    assert_eq!(hash_hex("ripemd128", b"abc").unwrap(), "c14a12199c66e4ba84636b0f69144c77");
    assert_eq!(
        hash_hex("ripemd256", b"abc").unwrap(),
        "afbd6e228b9d8cbbcef5ca2d03e6dba10ac0bc7dcbe4680e1e42d2e975459b65"
    );
    assert_eq!(
        hash_hex("ripemd320", b"abc").unwrap(),
        "de4c01b3054f8930a79d09ae738e92301e5a17085beffdc1b8d116713e74f82fa942d64cdbc4682d"
    );
    assert_eq!(
        hash_hex("whirlpool", b"abc").unwrap(),
        "4e2448a4c6f486bb16b6562c73b4020bf3043e3a731bce721ae1b303d97e6d4c7181eebdb6c57e277d0e34957114cbd6c797fc9d95d8b582d225292076d4eef5"
    );
}

/// Verifies that an unrecognized algorithm name causes the ABI to return -1 (PHP ValueError path).
#[test]
fn unknown_algorithm_returns_negative() {
    assert!(hash_hex("tiger", b"abc").is_none());
    assert!(hash_hex("not-a-hash", b"abc").is_none());
}

/// Verifies non-crypto checksum digests byte-for-byte against PHP 8.4 golden values (input "abc").
#[test]
fn non_crypto_checksum_vectors_match_php() {
    // Golden values produced by `php -r 'echo hash($algo, "abc");'` (PHP 8.4).
    assert_eq!(hash_hex("crc32", b"abc").unwrap(), "73bb8c64");
    assert_eq!(hash_hex("crc32b", b"abc").unwrap(), "352441c2");
    assert_eq!(hash_hex("crc32c", b"abc").unwrap(), "364b3fb7");
    assert_eq!(hash_hex("adler32", b"abc").unwrap(), "024d0127");
    assert_eq!(hash_hex("fnv132", b"abc").unwrap(), "439c2f4b");
    assert_eq!(hash_hex("fnv1a32", b"abc").unwrap(), "1a47e90b");
    assert_eq!(hash_hex("fnv164", b"abc").unwrap(), "d8dcca186bafadcb");
    assert_eq!(hash_hex("fnv1a64", b"abc").unwrap(), "e71fa2190541574b");
    assert_eq!(hash_hex("joaat", b"abc").unwrap(), "ed131f5b");
    // Standard CRC-32C check value: hash("crc32c", "123456789") == "e3069283" in PHP 8.4.
    assert_eq!(hash_hex("crc32c", b"123456789").unwrap(), "e3069283");
}

/// Verifies non-crypto checksum digests for the empty string against PHP 8.4 golden values.
#[test]
fn non_crypto_checksum_empty_string_vectors_match_php() {
    // PHP 8.4 `hash($algo, "")` golden values.
    assert_eq!(hash_hex("crc32", b"").unwrap(), "00000000");
    assert_eq!(hash_hex("crc32b", b"").unwrap(), "00000000");
    assert_eq!(hash_hex("crc32c", b"").unwrap(), "00000000");
    assert_eq!(hash_hex("adler32", b"").unwrap(), "00000001");
    assert_eq!(hash_hex("fnv132", b"").unwrap(), "811c9dc5");
    assert_eq!(hash_hex("fnv1a32", b"").unwrap(), "811c9dc5");
    assert_eq!(hash_hex("fnv164", b"").unwrap(), "cbf29ce484222325");
    assert_eq!(hash_hex("fnv1a64", b"").unwrap(), "cbf29ce484222325");
    assert_eq!(hash_hex("joaat", b"").unwrap(), "00000000");
}

/// Verifies that every supported algorithm produces a raw digest of the documented byte length.
#[test]
fn all_algorithms_produce_correct_digest_length() {
    // (algorithm name, raw digest size in bytes)
    let cases: &[(&str, usize)] = &[
        ("md2", 16), ("md4", 16), ("md5", 16), ("sha1", 20),
        ("sha224", 28), ("sha256", 32), ("sha384", 48), ("sha512", 64),
        ("sha512/224", 28), ("sha512/256", 32),
        ("sha3-224", 28), ("sha3-256", 32), ("sha3-384", 48), ("sha3-512", 64),
        ("ripemd128", 16), ("ripemd160", 20), ("ripemd256", 32), ("ripemd320", 40),
        ("whirlpool", 64),
        ("crc32", 4), ("crc32b", 4), ("crc32c", 4), ("adler32", 4),
        ("fnv132", 4), ("fnv1a32", 4), ("fnv164", 8), ("fnv1a64", 8), ("joaat", 4),
        ("xxh128", 16),
    ];
    for (algo, len) in cases {
        let hex = hash_hex(algo, b"the quick brown fox")
            .unwrap_or_else(|| panic!("algorithm {algo} returned unknown (-1)"));
        assert_eq!(hex.len(), len * 2, "wrong digest length for {algo}");
    }
}

/// Runs the one-shot HMAC C ABI; returns the lowercase hex digest or None (-1).
/// Arg order mirrors the ABI: (algo, key, data). PHP's hash_hmac is ($algo,$data,$key).
fn hmac_hex(algo: &str, key: &[u8], data: &[u8]) -> Option<String> {
    let mut out = [0u8; 64];
    let n = unsafe {
        elephc_crypto_hmac(
            algo.as_ptr(), algo.len(),
            key.as_ptr(), key.len(),
            data.as_ptr(), data.len(),
            out.as_mut_ptr(),
        )
    };
    if n < 0 { return None; }
    Some(out[..n as usize].iter().map(|b| format!("{:02x}", b)).collect())
}

/// Verifies one-shot HMAC digests against PHP 8.4 golden values and RFC 4231 vectors.
#[test]
fn hmac_matches_php_golden() {
    // PHP hash_hmac($algo,$data,$key); helper takes (algo, key, data).
    assert_eq!(
        hmac_hex("sha256", b"Jefe", b"what do ya want for nothing?").unwrap(),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    assert_eq!(
        hmac_hex("sha1", b"key", b"abc").unwrap(),
        "4fd0b215276ef12f2b3e4c8ecac2811498b656fc"
    );
    assert_eq!(
        hmac_hex("md5", b"secret", b"The quick brown fox").unwrap(),
        "313f4de51b3a46edb724f38a8520c61e"
    );
    // 200-byte key exceeds sha256's 64-byte block, exercising the hash-down path.
    let long_key = vec![b'k'; 200];
    assert_eq!(
        hmac_hex("sha256", &long_key, b"abc").unwrap(),
        "ce632aa86d6a3fd3c79f06217c0a506599d055cd38eb385b16a2939f2488f686"
    );
    // sha512 has a 128-byte block (vs 64 for sha1/sha256), exercising that path.
    assert_eq!(
        hmac_hex("sha512", b"key", b"abc").unwrap(),
        "3926a207c8c42b0c41792cbd3e1a1aaaf5f7a25704f62dfc939c4987dd7ce060\
009c5bb1c2447355b3216f10b537e9afa7b64a4e5391b0d631172d07939e087a"
    );
}

/// Verifies that HMAC rejects non-crypto checksums (block_size==0) and unknown algorithms.
#[test]
fn hmac_rejects_checksums_and_unknown() {
    // crc32b and adler32 are rejected because they are non-crypto checksums
    // (block_size == 0), matching PHP's ValueError for hash_hmac over checksums.
    assert!(hmac_hex("crc32b", b"key", b"abc").is_none());
    assert!(hmac_hex("adler32", b"key", b"abc").is_none());
    // tiger is rejected because it is an unknown algorithm (make() returns None).
    assert!(hmac_hex("tiger", b"key", b"abc").is_none());
}

use std::os::raw::c_void;

/// Finalizes a context via the C ABI and returns the lowercase hex digest.
fn finalize_hex(ctx: *mut c_void) -> String {
    let mut out = [0u8; 64];
    let n = unsafe { elephc_crypto_final(ctx, out.as_mut_ptr()) };
    assert!(n >= 0);
    out[..n as usize].iter().map(|b| format!("{:02x}", b)).collect()
}

/// Verifies that feeding data incrementally via update() produces the same digest as one-shot hash().
#[test]
fn incremental_matches_one_shot() {
    let ctx = unsafe { elephc_crypto_init(b"sha256".as_ptr(), 6) };
    assert!(!ctx.is_null());
    unsafe {
        elephc_crypto_update(ctx, b"ab".as_ptr(), 2);
        elephc_crypto_update(ctx, b"c".as_ptr(), 1);
    }
    assert_eq!(finalize_hex(ctx), hash_hex("sha256", b"abc").unwrap());
}

/// Verifies that cloning a context mid-stream produces a fully independent copy that diverges correctly.
#[test]
fn clone_produces_independent_state() {
    let ctx = unsafe { elephc_crypto_init(b"sha256".as_ptr(), 6) };
    unsafe { elephc_crypto_update(ctx, b"a".as_ptr(), 1); }
    let ctx2 = unsafe { elephc_crypto_clone(ctx) };
    assert!(!ctx2.is_null());
    // Diverge after cloning: ctx -> "abc", ctx2 -> "aXY".
    unsafe {
        elephc_crypto_update(ctx, b"bc".as_ptr(), 2);
        elephc_crypto_update(ctx2, b"XY".as_ptr(), 2);
    }
    let h1 = finalize_hex(ctx);
    let h2 = finalize_hex(ctx2);
    assert_eq!(h1, hash_hex("sha256", b"abc").unwrap());
    assert_eq!(h2, hash_hex("sha256", b"aXY").unwrap());
    assert_ne!(h1, h2, "clone must be independent of the original");
}

/// Verifies that incremental HMAC streaming via init_hmac/update/final matches the one-shot HMAC ABI.
#[test]
fn incremental_hmac_matches_one_shot() {
    let key = b"Jefe";
    let ctx = unsafe { elephc_crypto_init_hmac(b"sha256".as_ptr(), 6, key.as_ptr(), key.len()) };
    assert!(!ctx.is_null());
    unsafe {
        elephc_crypto_update(ctx, b"what do ya ".as_ptr(), 11);
        elephc_crypto_update(ctx, b"want for nothing?".as_ptr(), 17);
    }
    assert_eq!(
        finalize_hex(ctx),
        hmac_hex("sha256", key, b"what do ya want for nothing?").unwrap()
    );
}

/// Verifies that init() returns null for an unrecognized algorithm name.
#[test]
fn init_unknown_algorithm_returns_null() {
    let ctx = unsafe { elephc_crypto_init(b"tiger".as_ptr(), 5) };
    assert!(ctx.is_null());
}

/// Verifies that init_hmac() returns null for non-crypto checksums (PHP rejects HMAC over checksums).
#[test]
fn init_hmac_rejects_checksum_returns_null() {
    // PHP rejects hash_init(..., HASH_HMAC) over non-crypto checksums.
    let key = b"key";
    let ctx = unsafe { elephc_crypto_init_hmac(b"crc32b".as_ptr(), 6, key.as_ptr(), key.len()) };
    assert!(ctx.is_null());
}

/// Verifies that free() on an unfinalized context does not leak or double-free (Miri/valgrind-clean).
#[test]
fn free_releases_unfinalized_context() {
    let ctx = unsafe { elephc_crypto_init(b"sha256".as_ptr(), 6) };
    unsafe { elephc_crypto_update(ctx, b"abc".as_ptr(), 3); }
    unsafe { elephc_crypto_free(ctx) }; // must not leak/double-free
}

/// Verifies that final() on a null context handle returns -1 without crashing.
#[test]
fn final_on_null_context_returns_negative() {
    let mut out = [0u8; 64];
    let n = unsafe { elephc_crypto_final(std::ptr::null_mut(), out.as_mut_ptr()) };
    assert_eq!(n, -1);
}

/// Verifies that cloning an HMAC streaming context produces an independent copy that diverges correctly.
#[test]
fn hmac_clone_produces_independent_state() {
    let key = b"Jefe";
    let ctx = unsafe { elephc_crypto_init_hmac(b"sha256".as_ptr(), 6, key.as_ptr(), key.len()) };
    unsafe { elephc_crypto_update(ctx, b"what do ya ".as_ptr(), 11); }
    let ctx2 = unsafe { elephc_crypto_clone(ctx) };
    assert!(!ctx2.is_null());
    unsafe {
        elephc_crypto_update(ctx, b"want for nothing?".as_ptr(), 17);
        elephc_crypto_update(ctx2, b"DIFFERENT".as_ptr(), 9);
    }
    let h1 = finalize_hex(ctx);
    let h2 = finalize_hex(ctx2);
    assert_eq!(h1, hmac_hex("sha256", key, b"what do ya want for nothing?").unwrap());
    assert_eq!(h2, hmac_hex("sha256", key, b"what do ya DIFFERENT").unwrap());
    assert_ne!(h1, h2);
}

/// Verifies a 1000-byte input (spanning many hash blocks) both as a one-shot
/// digest against PHP 8.4 golden values and fed incrementally in uneven chunks
/// across block boundaries — the chunked result must equal the one-shot.
#[test]
fn multi_block_input_one_shot_and_incremental() {
    let big = vec![b'a'; 1000];
    assert_eq!(
        hash_hex("sha256", &big).unwrap(),
        "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3"
    );
    assert_eq!(
        hash_hex("sha512", &big).unwrap(),
        "67ba5535a46e3f86dbfbed8cbbaf0125c76ed549ff8b0b9e03e0c88cf90fa634fa7b12b47d77b694de488ace8d9a65967dc96df599727d3292a8d9d447709c97"
    );
    // Feed the same input incrementally in uneven chunks (7+64+128+1+300+500 == 1000)
    // so updates land mid-block; the result must match the one-shot digest.
    let ctx = unsafe { elephc_crypto_init(b"sha256".as_ptr(), 6) };
    let mut off = 0usize;
    for chunk in [7usize, 64, 128, 1, 300, 500] {
        let end = off + chunk;
        unsafe { elephc_crypto_update(ctx, big[off..end].as_ptr(), chunk) };
        off = end;
    }
    assert_eq!(off, 1000);
    assert_eq!(finalize_hex(ctx), hash_hex("sha256", &big).unwrap());
}

/// Verifies a non-crypto checksum fed across multiple `update` calls (exercising
/// BufChecksum's accumulate-then-compute path) equals the one-shot digest.
#[test]
fn checksum_incremental_matches_one_shot() {
    let ctx = unsafe { elephc_crypto_init(b"crc32b".as_ptr(), 6) };
    assert!(!ctx.is_null());
    unsafe {
        elephc_crypto_update(ctx, b"ab".as_ptr(), 2);
        elephc_crypto_update(ctx, b"c".as_ptr(), 1);
    }
    assert_eq!(finalize_hex(ctx), hash_hex("crc32b", b"abc").unwrap());
}

/// Opens a context from a spec string and returns its lowercase hex digest of `data`,
/// or `None` when the spec does not describe a context.
fn spec_hex(spec: &[u8], data: &[u8]) -> Option<String> {
    let ctx = unsafe { elephc_crypto_init_spec(spec.as_ptr(), spec.len()) };
    if ctx.is_null() {
        return None;
    }
    unsafe { elephc_crypto_update(ctx, data.as_ptr(), data.len()) };
    let hex = finalize_hex(ctx);
    unsafe { elephc_crypto_free(ctx) };
    Some(hex)
}

/// Builds a seed spec: the algorithm, the separator, the seed tag and a decimal seed.
fn seed_spec(algo: &str, seed: i64) -> Vec<u8> {
    let mut spec = algo.as_bytes().to_vec();
    spec.push(SPEC_SEPARATOR);
    spec.push(SPEC_SEED);
    spec.extend_from_slice(seed.to_string().as_bytes());
    spec
}

/// Builds a spec whose option carries raw bytes (an HMAC key or an xxh3 secret).
fn bytes_spec(algo: &str, tag: u8, payload: &[u8]) -> Vec<u8> {
    let mut spec = algo.as_bytes().to_vec();
    spec.push(SPEC_SEPARATOR);
    spec.push(tag);
    spec.extend_from_slice(payload);
    spec
}

/// PHP lowercases the algorithm name before its lookup, so `SHA256`, `Sha256` and
/// `sha256` are one algorithm in every entry point.
#[test]
fn algorithm_names_are_case_insensitive() {
    assert_eq!(hash_hex("SHA256", b"abc"), hash_hex("sha256", b"abc"));
    assert_eq!(hash_hex("Md5", b"abc"), hash_hex("md5", b"abc"));
    assert_eq!(hash_hex("HAVAL128,3", b"abc"), hash_hex("haval128,3", b"abc"));
    assert_eq!(canonical("SHA512/256"), Some("sha512/256"));
    assert_eq!(canonical("nope"), None);
    assert!(is_cryptographic("SHA1"));
    assert!(!is_cryptographic("CRC32"));
    assert_eq!(digest_size("WHIRLPOOL"), Some(64));

    let mut out = [0u8; 64];
    let upper = unsafe {
        elephc_crypto_hmac("SHA256".as_ptr(), 6, "k".as_ptr(), 1, "abc".as_ptr(), 3, out.as_mut_ptr())
    };
    assert_eq!(upper, 32);
}

/// `ALGOS` is PHP's `hash_algos()` list: every name resolves, and the HMAC-capable
/// subset is the 44 names `hash_hmac_algos()` reports.
#[test]
fn algos_list_matches_php() {
    assert_eq!(ALGOS.len(), 60);
    for name in ALGOS {
        assert!(hash_hex(name, b"").is_some(), "{name} must be computable");
    }
    assert_eq!(ALGOS.iter().filter(|name| is_cryptographic(name)).count(), 44);
}

/// A spec without an option is a plain context; an unknown name or tag opens nothing.
#[test]
fn spec_without_option_is_a_plain_context() {
    assert_eq!(spec_hex(b"sha256", b"abc"), hash_hex("sha256", b"abc"));
    assert_eq!(spec_hex(b"nope", b"abc"), None);
    assert_eq!(spec_hex(&bytes_spec("sha256", b'?', b"x"), b"abc"), None);
    assert_eq!(spec_hex(b"sha256\0", b"abc"), None);
}

/// An HMAC spec streams exactly what the one-shot HMAC computes, keeps NUL bytes in
/// the key, and refuses a checksum. Vector from PHP 8.
#[test]
fn spec_hmac_context_matches_php() {
    assert_eq!(
        spec_hex(&bytes_spec("sha256", SPEC_HMAC_KEY, b"k"), b"abc").unwrap(),
        "342e519ce0ad6c03a36b98eeb3f1d130db4813b9df4d1160eda488d712dc78ee"
    );
    let with_nul = spec_hex(&bytes_spec("sha256", SPEC_HMAC_KEY, b"k\0x"), b"abc").unwrap();
    assert_ne!(with_nul, "342e519ce0ad6c03a36b98eeb3f1d130db4813b9df4d1160eda488d712dc78ee");
    assert_eq!(spec_hex(&bytes_spec("crc32", SPEC_HMAC_KEY, b"k"), b"abc"), None);
}

/// Seeded MurmurHash3 and xxHash vectors from PHP 8 (`hash($algo, $data, false,
/// ['seed' => $seed])`), including a negative seed and a 70-byte input that crosses
/// every algorithm's block boundary.
#[test]
fn seeded_checksums_match_php() {
    let cases: [(&str, [&str; 3]); 7] = [
        ("murmur3a", ["e2dbd2e1", "237b85cb", "28613bf4"]),
        (
            "murmur3c",
            [
                "9c4f9a01053404f6886f9b95886f9b95",
                "3b499a9e6cd8784b2401d7472401d747",
                "19e4e6181c3fd3f5d52ef8ace205571d",
            ],
        ),
        (
            "murmur3f",
            [
                "c4b8b3c960af6f082334b875b0efbc7a",
                "c0eb3c1697185396dbb7ade0823f4087",
                "6c398914ef89f20ebbe77bde18f045ba",
            ],
        ),
        ("xxh32", ["4d02c966", "2711808b", "9671805a"]),
        ("xxh64", ["c3629e6318d53932", "01bf361df0d21898", "c12ef0735c2b19e1"]),
        ("xxh3", ["bafa072f07db7937", "241e5d5372565724", "70c85ed78b228c65"]),
        (
            "xxh128",
            [
                "6ce89a0bdba81f088c2f5b7e4cd59e16",
                "f7209d113313b8877e4d66691b80364d",
                "132b46ef37c144edbf2a8afea9b25aab",
            ],
        ),
    ];
    let long = "abcdefghij".repeat(7);
    for (algo, [seed_42, seed_minus_1, long_minus_2]) in cases {
        assert_eq!(spec_hex(&seed_spec(algo, 42), b"hello").unwrap(), seed_42, "{algo} seed 42");
        assert_eq!(
            spec_hex(&seed_spec(algo, -1), b"hello").unwrap(),
            seed_minus_1,
            "{algo} seed -1"
        );
        assert_eq!(
            spec_hex(&seed_spec(algo, -2), long.as_bytes()).unwrap(),
            long_minus_2,
            "{algo} seed -2"
        );
        assert_eq!(spec_hex(&seed_spec(algo, 0), b"hello"), hash_hex(algo, b"hello"));
    }
}

/// PHP truncates the seed to 32 bits for xxh32 and the two x86 MurmurHash3 variants,
/// but seeds murmur3f with the whole 64-bit integer.
#[test]
fn seed_width_follows_php() {
    let wide = (1i64 << 32) + 42;
    for algo in ["xxh32", "murmur3a", "murmur3c"] {
        assert_eq!(
            spec_hex(&seed_spec(algo, wide), b"hello"),
            spec_hex(&seed_spec(algo, 42), b"hello"),
            "{algo} reads 32 bits of seed"
        );
    }
    assert_eq!(
        spec_hex(&seed_spec("murmur3f", wide), b"hello").unwrap(),
        "3cb57e260573aa64132e4d2efa783332"
    );
    assert_eq!(
        spec_hex(&seed_spec("murmur3f", wide), b"123456789012345678").unwrap(),
        "5ef0808b149601de6f35efe0fb3b8f19"
    );
    assert_eq!(
        spec_hex(&seed_spec("murmur3f", 5), b"").unwrap(),
        "3df460ff3e17b53a17874fba56e69767"
    );
}

/// The unseeded murmur3f keeps its PHP golden values across the tail lengths the local
/// implementation handles (empty, short tail, tail past eight bytes).
#[test]
fn murmur3f_unseeded_matches_php() {
    assert_eq!(hash_hex("murmur3f", b"abc").unwrap(), "b4963f3f3fad78673ba2744126ca2d52");
    assert_eq!(hash_hex("murmur3f", b"hello").unwrap(), "cbd8a7b341bd9b025b1e906a48ae1d19");
}

/// A seed is ignored by algorithms that have none, as php-src does.
#[test]
fn seed_is_ignored_by_unseeded_algorithms() {
    assert_eq!(spec_hex(&seed_spec("sha256", 42), b"hello"), hash_hex("sha256", b"hello"));
    assert_eq!(spec_hex(&seed_spec("crc32b", 42), b"hello"), hash_hex("crc32b", b"hello"));
    assert_eq!(spec_hex(&bytes_spec("xxh64", SPEC_SEED, b"x"), b"hello"), None);
}

/// xxh3 and xxh128 accept a secret of at least 136 bytes; vectors from PHP 8. Other
/// algorithms ignore the secret.
#[test]
fn xxh3_secret_matches_php() {
    let secret = "ab".repeat(100);
    let data = "x".repeat(1000);
    assert_eq!(
        spec_hex(&bytes_spec("xxh3", SPEC_SECRET, secret.as_bytes()), data.as_bytes()).unwrap(),
        "8b1cb2379259e9ac"
    );
    assert_eq!(
        spec_hex(&bytes_spec("xxh128", SPEC_SECRET, secret.as_bytes()), data.as_bytes()).unwrap(),
        "c7c265fb8877c39c8b1cb2379259e9ac"
    );
    assert_eq!(
        spec_hex(&bytes_spec("xxh3", SPEC_SECRET, secret.as_bytes()), b"hello").unwrap(),
        "bdffb8617673bc35"
    );
    assert_eq!(spec_hex(&bytes_spec("xxh3", SPEC_SECRET, &[b'a'; 135]), b"hello"), None);
    assert_eq!(
        spec_hex(&bytes_spec("xxh64", SPEC_SECRET, secret.as_bytes()), b"hello"),
        hash_hex("xxh64", b"hello")
    );
}

/// `make_with` refuses a seed and a secret together for xxh3, the case PHP reports as
/// an `Error`.
#[test]
fn xxh3_refuses_seed_and_secret_together() {
    let options = HashOptions { seed: Some(1), secret: Some(vec![b'a'; 136]) };
    assert!(make_with("xxh3", &options).is_none());
    assert!(make_with("xxh128", &options).is_none());
    assert!(make_with("xxh64", &options).is_some());
}

/// Verifies algorithm names are case-insensitive, as php's `hash('SHA256', ...)` is.
#[test]
fn algorithm_names_are_case_insensitive_sha3() {
    assert_eq!(hash_hex("SHA256", b"abc"), hash_hex("sha256", b"abc"));
    assert_eq!(hash_hex("Sha3-256", b"abc"), hash_hex("sha3-256", b"abc"));
}

/// Verifies PBKDF2 against RFC 6070's HMAC-SHA1 vectors and rejects checksums.
#[test]
fn pbkdf2_matches_rfc6070() {
    let hex = |bytes: Vec<u8>| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    assert_eq!(
        hex(pbkdf2("sha1", b"password", b"salt", 1, 20).unwrap()),
        "0c60c80f961f0e71f3a9b524af6012062fe037a6"
    );
    assert_eq!(
        hex(pbkdf2("SHA1", b"password", b"salt", 2, 20).unwrap()),
        "ea6c014dc72d6f8ccd1ed92ace1d41f0d8de8957"
    );
    assert_eq!(
        hex(pbkdf2(
            "sha1",
            b"passwordPASSWORDpassword",
            b"saltSALTsaltSALTsaltSALTsaltSALTsalt",
            4096,
            25
        )
        .unwrap()),
        "3d2eec4fe41c849b80c8d83662c0e44a8b291a964cf2f07038"
    );
    assert_eq!(pbkdf2("sha1", b"p", b"s", 1, 0).unwrap().len(), 20);
    assert!(pbkdf2("crc32b", b"p", b"s", 1, 0).is_none());
    assert!(pbkdf2("nope", b"p", b"s", 1, 0).is_none());
}
