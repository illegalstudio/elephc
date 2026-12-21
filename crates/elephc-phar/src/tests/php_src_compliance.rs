//! Purpose:
//! Rust ports of the php-src PHAR signature and `phar.require_hash` PHPTs.
//!
//! Called from:
//! - `cargo test -p elephc-phar` through Rust's test harness.
//!
//! Key details:
//! - Each test names the php-src fixture it mirrors and asserts the same
//!   observable outcomes: unsigned executable phars rejected by default,
//!   unsigned data archives accepted, SHA-256 as the default signature, and the
//!   hash algorithms reporting PHP's `hash_type` names.
//! - Paths are isolated per process and test. `RequireHashGuard` restores the
//!   thread's policy so parallel tests never leak a relaxed `phar.require_hash`.

use super::signatures::{remove_signed_fixture, write_test_public_key, TEST_RSA_KEY_PEM};
use super::*;
use std::path::PathBuf;

/// Serializes test archive names across parallel tests in this module.
static TEST_ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Returns an isolated temp path for one fixture.
fn temp_path(stem: &str, extension: &str) -> PathBuf {
    let id = TEST_ID.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    std::env::temp_dir().join(format!(
        "elephc_phar_php_src_{}_{}_{}.{}",
        std::process::id(),
        stem,
        id,
        extension
    ))
}

/// Builds one uncompressed archive entry.
fn entry(name: &[u8], payload: &[u8]) -> ArchiveEntry {
    ArchiveEntry {
        name: name.to_vec(),
        payload: payload.to_vec(),
        compression: PharCompression::None,
        metadata: Vec::new(),
        directory: false,
    }
}

/// Builds an unsigned executable tar phar with a `.phar/stub.php` entry.
fn executable_tar() -> Vec<u8> {
    build_tar_archive(
        &[
            entry(b"tar_004.php", b"<?php var_dump(__FILE__);"),
            entry(b"internal/file/here", b"hi there!\n"),
        ],
        &[],
        b"__HALT_COMPILER();",
    )
    .expect("tar fixture")
}

/// Builds an unsigned executable zip phar with a `.phar/stub.php` entry.
fn executable_zip() -> Vec<u8> {
    build_zip_archive(
        &[
            entry(b"zip_001.php", b"<?php var_dump(__FILE__);"),
            entry(b"internal/file/here", b"hi there!\n"),
        ],
        &[],
        b"__HALT_COMPILER();",
    )
    .expect("zip fixture")
}

/// Builds an unsigned tar data archive without a `.phar/stub.php` entry.
fn data_tar() -> Vec<u8> {
    build_tar_archive(&[entry(b"doc.txt", b"plain data tar\n")], &[], b"")
        .expect("tar data fixture")
}

/// Mirrors `ext/phar/tests/tar/require_hash.phpt`: an unsigned executable tar
/// phar is rejected while `phar.require_hash=1`, then MD5 signing makes it
/// readable.
#[test]
pub(super) fn php_src_tar_require_hash_rejects_unsigned_executable_phar() {
    let path = temp_path("tar_require_hash", "tar");
    std::fs::write(&path, executable_tar()).unwrap();
    let path_bytes = path.to_string_lossy();
    assert!(
        parse_archive_path(&path).is_none(),
        "tar phar without a signature must be rejected by default"
    );
    let message = archive_validation_error(path_bytes.as_bytes(), false)
        .expect("tar rejection message");
    assert_eq!(
        message,
        format!("tar-based phar \"{}\" does not have a signature", path.display())
    );

    {
        let _policy = RequireHashGuard::relaxed();
        assert!(
            parse_archive_path(&path).is_some(),
            "phar.require_hash=0 must accept the unsigned tar phar"
        );
        assert_eq!(sign_archive_hash(path_bytes.as_bytes(), 1), Some(()));
    }

    let (flag, digest) = read_signature_info(path_bytes.as_bytes()).expect("MD5 signature");
    assert_eq!(flag, 1);
    assert_eq!(digest.len(), 16);
    assert_eq!(
        signature_type_name(path_bytes.as_bytes()).as_deref(),
        Some(&b"MD5"[..])
    );
    assert!(
        parse_archive_path(&path).is_some(),
        "signed tar phar must be accepted under the default policy"
    );
    remove_signed_fixture(&path);
}

/// The OOP validity probe honors the caller's data/executable distinction and the
/// require-hash policy: `PharData` accepts unsigned archives, `Phar` does not.
#[test]
pub(super) fn archive_validity_honors_is_data_and_require_hash() {
    let path = temp_path("archive_validity", "phar");
    std::fs::write(&path, build_native_phar(&[("a.txt", b"alpha")])).unwrap();
    let path_bytes = path.to_string_lossy();
    assert!(
        !archive_is_valid(path_bytes.as_bytes(), false),
        "an unsigned executable archive must fail the Phar probe"
    );
    assert!(
        archive_is_valid(path_bytes.as_bytes(), true),
        "PharData must accept the same unsigned archive"
    );
    assert!(
        archive_validation_error(path_bytes.as_bytes(), true).is_none(),
        "PharData must not produce a rejection message for an unsigned archive"
    );
    let message = archive_validation_error(path_bytes.as_bytes(), false)
        .expect("Phar rejection message");
    assert_eq!(
        message,
        format!("phar \"{}\" does not have a signature", path.display())
    );
    {
        let _policy = RequireHashGuard::relaxed();
        assert!(
            archive_is_valid(path_bytes.as_bytes(), false),
            "the relaxed policy must accept the unsigned archive"
        );
        assert_eq!(sign_archive_hash(path_bytes.as_bytes(), 3), Some(()));
    }
    assert!(
        archive_is_valid(path_bytes.as_bytes(), false),
        "a signed archive must pass the Phar probe"
    );
    assert!(archive_is_valid(path_bytes.as_bytes(), true));
    remove_signed_fixture(&path);
}

/// A rejected-but-unreadable archive reports a rejection instead of an empty object.
#[test]
pub(super) fn archive_validation_error_reports_unreadable_archives() {
    let path = temp_path("broken_archive", "phar.tar.gz");
    // Valid gzip magic with no complete stream: reading/decompression fails.
    std::fs::write(&path, [0x1f, 0x8b, 0x08, 0x00]).unwrap();
    let path_bytes = path.to_string_lossy();
    assert!(
        !archive_is_valid(path_bytes.as_bytes(), false),
        "a truncated gzip archive must fail the validity probe"
    );
    let message = archive_validation_error(path_bytes.as_bytes(), false)
        .expect("unreadable archives must produce a rejection message");
    assert_eq!(
        message,
        format!("phar \"{}\" is not a valid phar archive", path.display())
    );
    remove_signed_fixture(&path);
}

/// The constructor's validity probe loads an archive as php 8.5.10's `phar_open_from_fp()`
/// does, so `PharData` refuses what php's loader refuses: a tar whose first checksum fails is
/// still a tar when its base name holds `.tar` (also under a whole-archive gzip layer) and
/// fails there; the same bytes under another name are a native PHAR whose manifest is
/// truncated after the stub's `__HALT_COMPILER();`; a later checksum failure, and an empty ZIP
/// (php's loader takes only `PK\x03\x04` for one), fail too. Each gets the generic text: php
/// names its loader's error (#2942), never the missing signature a `PharData` does not need.
#[test]
pub(super) fn archives_php_refuses_at_load_fail_the_constructor() {
    use super::tar_loader::{record, seal, ustar_header};
    use std::io::Write as _;
    let stub = b"<?php __HALT_COMPILER(); ?>\n";
    let sealed_stub = record(seal(ustar_header(b".phar/stub.php", b'0', stub.len())), stub);
    let broken_stub = record(ustar_header(b".phar/stub.php", b'0', stub.len()), stub);
    let sealed_ini = record(seal(ustar_header(b"a.ini", b'0', 4)), b"a=1\n");
    let broken_ini = record(ustar_header(b"a.ini", b'0', 4), b"a=1\n");
    let tar = |records: &[&Vec<u8>]| {
        let mut out: Vec<u8> = records.iter().flat_map(|record| record.iter().copied()).collect();
        out.extend_from_slice(&[0u8; 1024]);
        out
    };
    let first_bad = tar(&[&broken_stub, &sealed_ini]);
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(&first_bad).unwrap();
    let first_bad_gz = gzip.finish().unwrap();
    let mut empty_zip = b"PK\x05\x06".to_vec();
    empty_zip.resize(22, 0);
    let refused: [(&str, &str, Vec<u8>); 5] = [
        ("first_bad", "tar", first_bad.clone()),
        ("first_bad_gz", "tar.gz", first_bad_gz),
        ("first_bad_bin", "bin", first_bad),
        ("second_bad", "tar", tar(&[&sealed_stub, &broken_ini])),
        ("empty_zip", "zip", empty_zip),
    ];
    for (stem, extension, bytes) in refused {
        let path = temp_path(stem, extension);
        std::fs::write(&path, &bytes).unwrap();
        let path_bytes = path.to_string_lossy();
        assert!(!archive_is_valid(path_bytes.as_bytes(), true), "{stem}.{extension} must be refused");
        assert_eq!(
            archive_validation_error(path_bytes.as_bytes(), true).as_deref(),
            Some(format!("phar \"{}\" is not a valid phar archive", path.display()).as_str()),
            "{stem}.{extension}"
        );
        remove_signed_fixture(&path);
    }
    let path = temp_path("sealed", "tar");
    std::fs::write(&path, tar(&[&sealed_stub, &sealed_ini])).unwrap();
    let path_bytes = path.to_string_lossy();
    assert!(archive_is_valid(path_bytes.as_bytes(), true));
    assert!(archive_validation_error(path_bytes.as_bytes(), true).is_none());
    remove_signed_fixture(&path);
}

/// A non-UTF-8 path is rejected by the validity probe and must also produce a
/// rejection message, otherwise the OOP constructor reads `None` as "valid".
#[test]
pub(super) fn archive_validation_error_rejects_non_utf8_paths() {
    let path = [b'p', b'h', b'a', b'r', 0xff, 0xfe];
    assert!(!archive_is_valid(&path, false));
    assert!(
        archive_validation_error(&path, false).is_some(),
        "a non-UTF-8 path must report a rejection instead of None"
    );
}

/// Mirrors php-src's native rule: an unsigned executable native phar is
/// rejected while `phar.require_hash=1`, then MD5 signing makes it readable.
#[test]
pub(super) fn php_src_native_require_hash_rejects_unsigned_phar() {
    let path = temp_path("native_require_hash", "phar");
    std::fs::write(&path, build_native_phar(&[("a.txt", b"alpha")])).unwrap();
    let path_bytes = path.to_string_lossy();
    assert!(
        parse_archive_path(&path).is_none(),
        "native phar without a signature must be rejected by default"
    );
    let message = archive_validation_error(path_bytes.as_bytes(), false)
        .expect("native rejection message");
    assert_eq!(
        message,
        format!("phar \"{}\" does not have a signature", path.display())
    );

    {
        let _policy = RequireHashGuard::relaxed();
        assert!(
            parse_archive_path(&path).is_some(),
            "phar.require_hash=0 must accept the unsigned native phar"
        );
        assert_eq!(sign_archive_hash(path_bytes.as_bytes(), 1), Some(()));
    }

    assert!(
        parse_archive_path(&path).is_some(),
        "signed native phar must be accepted under the default policy"
    );
    remove_signed_fixture(&path);
}

/// Mirrors `ext/phar/tests/zip/require_hash.phpt`: an unsigned executable zip
/// phar is rejected while `phar.require_hash=1`, then MD5 signing makes it
/// readable.
#[test]
pub(super) fn php_src_zip_require_hash_rejects_unsigned_executable_phar() {
    let path = temp_path("zip_require_hash", "zip");
    std::fs::write(&path, executable_zip()).unwrap();
    let path_bytes = path.to_string_lossy();
    assert!(
        parse_archive_path(&path).is_none(),
        "zip phar without a signature must be rejected by default"
    );
    let message = archive_validation_error(path_bytes.as_bytes(), false)
        .expect("zip rejection message");
    assert_eq!(
        message,
        format!(
            "phar error: signature is missing in zip-based phar \"{}\"",
            path.display()
        )
    );

    {
        let _policy = RequireHashGuard::relaxed();
        assert!(
            parse_archive_path(&path).is_some(),
            "phar.require_hash=0 must accept the unsigned zip phar"
        );
        assert_eq!(sign_archive_hash(path_bytes.as_bytes(), 1), Some(()));
    }

    let (flag, _) = read_signature_info(path_bytes.as_bytes()).expect("MD5 signature");
    assert_eq!(flag, 1);
    assert_eq!(
        signature_type_name(path_bytes.as_bytes()).as_deref(),
        Some(&b"MD5"[..])
    );
    assert!(parse_archive_path(&path).is_some());
    remove_signed_fixture(&path);
}

/// Mirrors `ext/phar/tests/tar/tar_nohash.phpt`: a plain tar data archive
/// without a stub is a `PharData` container, not an executable phar, so it
/// stays readable even with `phar.require_hash=1`.
#[test]
pub(super) fn php_src_tar_nohash_accepts_unsigned_data_archive() {
    let path = temp_path("tar_nohash", "tar");
    std::fs::write(&path, data_tar()).unwrap();
    assert!(
        parse_archive_path(&path).is_some(),
        "an unsigned tar data archive must remain readable"
    );
    let url = format!("phar://{}/doc.txt", path.display());
    assert_eq!(
        extract_url_bytes(url.as_bytes()).as_deref(),
        Some(&b"plain data tar\n"[..])
    );
    remove_signed_fixture(&path);
}

/// Mirrors the first `getSignature()` assertion in
/// `ext/phar/tests/phar_setsignaturealgo2.phpt` (and its tar/zip variants):
/// newly created executable phars default to SHA-256.
#[test]
pub(super) fn php_src_new_phars_default_to_sha256() {
    for extension in ["phar", "tar", "zip"] {
        let path = temp_path("default_sha256", extension);
        let path_bytes = path.to_string_lossy();
        assert_eq!(
            set_stub_bytes(path_bytes.as_bytes(), b"<?php __HALT_COMPILER(); ?>"),
            Some(())
        );
        assert_eq!(
            put_entry_bytes(path_bytes.as_bytes(), b"file1.txt", b"hi"),
            Some(2)
        );
        let (flag, digest) = read_signature_info(path_bytes.as_bytes()).expect("default signature");
        assert_eq!(flag, 3, "{extension}: default signature must be SHA-256");
        assert_eq!(digest.len(), 32);
        assert_eq!(
            signature_type_name(path_bytes.as_bytes()).as_deref(),
            Some(&b"SHA-256"[..])
        );
        assert!(parse_archive_path(&path).is_some());
        remove_signed_fixture(&path);
    }
}

/// `PharData` containers stay unsigned unless a signature was requested explicitly.
#[test]
pub(super) fn php_src_data_containers_stay_unsigned_by_default() {
    for extension in ["tar", "zip"] {
        let path = temp_path("data_unsigned", extension);
        let path_bytes = path.to_string_lossy();
        assert_eq!(
            put_entry_bytes(path_bytes.as_bytes(), b"file1.txt", b"hi"),
            Some(2)
        );
        assert_eq!(
            read_signature_info(path_bytes.as_bytes()),
            None,
            "{extension}: data archives must not be signed by default"
        );
        assert_eq!(
            signature_type_name(path_bytes.as_bytes()),
            None,
            "{extension}: data archives must not report a signature type"
        );
        assert!(parse_archive_path(&path).is_some());
        remove_signed_fixture(&path);
    }
}

/// Mirrors the hash-algorithm portion of `ext/phar/tests/phar_setsignaturealgo2.phpt`
/// and `test_signaturealgos.phpt`: every supported hash flag is written,
/// verified, and reported with PHP's `hash_type` spelling.
#[test]
pub(super) fn php_src_hash_signature_algorithms_round_trip() {
    for extension in ["phar", "tar", "zip"] {
        for (flag, name) in [
            (1, &b"MD5"[..]),
            (2, b"SHA-1"),
            (3, b"SHA-256"),
            (4, b"SHA-512"),
        ] {
            let path = temp_path("hash_algo", extension);
            let path_bytes = path.to_string_lossy();
            assert_eq!(
                put_entry_bytes(path_bytes.as_bytes(), b"file1.txt", b"hi"),
                Some(2)
            );
            assert_eq!(sign_archive_hash(path_bytes.as_bytes(), flag), Some(()));
            let (actual, digest) =
                read_signature_info(path_bytes.as_bytes()).expect("hash signature");
            assert_eq!(actual, flag, "{extension}: flag {flag} must round-trip");
            assert_eq!(
                digest.len(),
                signature_digest_len(flag).expect("hash digest length")
            );
            assert_eq!(
                signature_type_name(path_bytes.as_bytes()).as_deref(),
                Some(name),
                "{extension}: flag {flag} type name"
            );
            assert!(
                parse_archive_path(&path).is_some(),
                "{extension}: flag {flag} must verify"
            );
            remove_signed_fixture(&path);
        }
    }
}

/// Mirrors the `OPENSSL_SHA256`/`OPENSSL_SHA512` entries of `test_signaturealgos.phpt`:
/// native, tar, and zip signatures verify against the sidecar under the default
/// `phar.require_hash=1` policy and report PHP's matching hash type.
#[test]
pub(super) fn php_src_openssl_sha256_and_sha512_signatures_round_trip() {
    for extension in ["phar", "tar", "zip"] {
        for (flag, name) in [
            (PHAR_OPENSSL_SHA256_SIGNATURE_TYPE, &b"OpenSSL_SHA256"[..]),
            (PHAR_OPENSSL_SHA512_SIGNATURE_TYPE, &b"OpenSSL_SHA512"[..]),
        ] {
            let path = temp_path("openssl_sha2", extension);
            let path_bytes = path.to_string_lossy();
            assert_eq!(
                put_entry_bytes(path_bytes.as_bytes(), b"file1.txt", b"hi"),
                Some(2)
            );
            assert_eq!(
                sign_archive_openssl_with_algorithm(
                    path_bytes.as_bytes(),
                    TEST_RSA_KEY_PEM.as_bytes(),
                    flag
                ),
                Some(())
            );
            write_test_public_key(&path);
            let (read_flag, _) =
                read_signature_info(path_bytes.as_bytes()).expect("OpenSSL SHA-2 signature");
            assert_eq!(read_flag, flag);
            assert_eq!(
                signature_type_name(path_bytes.as_bytes()).as_deref(),
                Some(name),
                "{extension}: OpenSSL SHA-2 type name"
            );
            assert!(
                parse_archive_path(&path).is_some(),
                "{extension}: OpenSSL SHA-2 signature must verify under require_hash=1"
            );
            remove_signed_fixture(&path);
        }
    }
}

/// Mirrors the OpenSSL entries of `test_signaturealgos.phpt` and
/// `ext/phar/tests/tar/tar_openssl_hash.phpt` for the supported RSA-SHA1 form:
/// native, tar, and zip signatures verify against the sidecar under the default
/// `phar.require_hash=1` policy and report PHP's `OpenSSL` hash type.
#[test]
pub(super) fn php_src_openssl_sha1_signatures_round_trip() {
    for extension in ["phar", "tar", "zip"] {
        let path = temp_path("openssl_sha1", extension);
        let path_bytes = path.to_string_lossy();
        assert_eq!(
            put_entry_bytes(path_bytes.as_bytes(), b"file1.txt", b"hi"),
            Some(2)
        );
        assert_eq!(
            sign_archive_openssl(path_bytes.as_bytes(), TEST_RSA_KEY_PEM.as_bytes()),
            Some(())
        );
        write_test_public_key(&path);
        let (flag, _) = read_signature_info(path_bytes.as_bytes()).expect("OpenSSL signature");
        assert_eq!(flag, PHAR_OPENSSL_SIGNATURE_TYPE);
        assert_eq!(
            signature_type_name(path_bytes.as_bytes()).as_deref(),
            Some(&b"OpenSSL"[..]),
            "{extension}: OpenSSL type name"
        );
        assert!(
            parse_archive_path(&path).is_some(),
            "{extension}: OpenSSL signature must verify under require_hash=1"
        );
        remove_signed_fixture(&path);
    }
}

/// php 8.5.10's `phar_open_from_fp()` takes only `1f 8b 08` for a gzip layer, so a signed
/// native phar whose stub starts `1f 8b 00` loads as itself (php: `count()` 1, `getStub()`
/// starting `1f 8b 00`, `a.ini` read through the object and `phar://`). The constructor's
/// probe, the whole-archive parse that lists and rewrites it, signing and recompression all
/// take it as native, where they used to try to inflate it.
#[test]
pub(super) fn a_stub_starting_with_the_gzip_magic_is_not_a_gzip_layer() {
    let mut archive = [&b"\x1f\x8b\x00"[..], &build_native_phar(&[("a.ini", b"a=1\n")])].concat();
    let manifest_start = find_subslice(&archive, b"__HALT_COMPILER(); ?>\r\n").unwrap() + 23;
    archive[manifest_start + 10..manifest_start + 14].copy_from_slice(&PHAR_HDR_SIGNATURE.to_le_bytes());
    append_sha1_signature(&mut archive);
    let path = temp_path("gzip_magic_stub", "phar");
    std::fs::write(&path, &archive).unwrap();
    let path_bytes = path.to_string_lossy();
    assert!(archive_is_valid(path_bytes.as_bytes(), false));
    let parsed = parse_archive_path(&path).expect("the whole-archive parse must load it");
    let names: Vec<&[u8]> = parsed.entries.iter().map(|entry| entry.name.as_slice()).collect();
    assert_eq!(names, [b"a.ini".as_slice()]);
    assert!(parsed.stub.starts_with(b"\x1f\x8b\x00<?php"));
    let url = format!("phar://{}/a.ini", path.display());
    assert_eq!(extract_url_bytes(url.as_bytes()).as_deref(), Some(b"a=1\n".as_slice()));
    assert!(matches!(signing_format(&archive, path_bytes.as_bytes()), Some(ArchiveFormat::NativePhar)));
    assert_eq!(uncompressed_archive_bytes(&archive).as_deref(), Some(archive.as_slice()));
    remove_signed_fixture(&path);
}

/// php 8.5.10's `phar_open_from_fp()` takes a zip only on `PK\x03\x04`, so a signed native
/// phar whose stub starts `PK\x05\x06` (an empty zip's end record) loads as itself, bare or
/// under a gzip layer (php: `count()` 1, `getStub()` starting `504b0506`, `a.ini` read). The
/// constructor's probe already followed the loader; the whole-archive parse that lists it and
/// gives its stub, and signing, took it for a zip and failed, so the object counted nothing.
#[test]
pub(super) fn a_stub_starting_with_an_empty_zip_end_record_is_not_a_zip() {
    let mut archive = [&b"PK\x05\x06"[..], &build_native_phar(&[("a.ini", b"a=1\n")])].concat();
    let manifest_start = find_subslice(&archive, b"__HALT_COMPILER(); ?>\r\n").unwrap() + 23;
    archive[manifest_start + 10..manifest_start + 14].copy_from_slice(&PHAR_HDR_SIGNATURE.to_le_bytes());
    append_sha1_signature(&mut archive);
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut gzip, &archive).unwrap();
    let gzipped = gzip.finish().unwrap();
    for (stem, bytes) in [("empty_zip_stub", &archive), ("empty_zip_stub_gz", &gzipped)] {
        let path = temp_path(stem, "phar");
        std::fs::write(&path, bytes).unwrap();
        let path_bytes = path.to_string_lossy();
        assert!(archive_is_valid(path_bytes.as_bytes(), false), "{stem}");
        let parsed = parse_archive_path(&path).expect("the whole-archive parse must load it");
        let names: Vec<&[u8]> = parsed.entries.iter().map(|entry| entry.name.as_slice()).collect();
        assert_eq!(names, [b"a.ini".as_slice()], "{stem}");
        assert!(parsed.stub.starts_with(b"PK\x05\x06<?php"), "{stem}");
        let url = format!("phar://{}/a.ini", path.display());
        assert_eq!(extract_url_bytes(url.as_bytes()).as_deref(), Some(b"a=1\n".as_slice()), "{stem}");
        remove_signed_fixture(&path);
    }
    assert!(matches!(signing_format(&archive, b"stub.phar"), Some(ArchiveFormat::NativePhar)));
}

/// php 8.5.10's `phar_parse_pharfile()` refuses a native manifest record with an empty name
/// ("zero-length filename encountered"), so a signed native phar holding `a.ini` and such a
/// record (php writes one for `phar://x.phar/?x`) does not load: php's `phar://` read and
/// constructor fail, and an `include_path` search passes over it. elephc's loader and
/// whole-archive parse kept the record and read `a.ini`.
#[test]
pub(super) fn a_native_record_with_an_empty_name_refuses_the_archive() {
    let signed = |entries: &[(&str, &[u8])]| {
        let mut archive = build_native_phar(entries);
        let manifest_start = find_subslice(&archive, b"__HALT_COMPILER(); ?>\r\n").unwrap() + 23;
        archive[manifest_start + 10..manifest_start + 14].copy_from_slice(&PHAR_HDR_SIGNATURE.to_le_bytes());
        append_sha1_signature(&mut archive);
        archive
    };
    for (stem, entries, loads) in [
        ("named_records", &[("a.ini", &b"k=1\n"[..]), ("b.ini", &b"Z"[..])][..], true),
        ("empty_name_record", &[("a.ini", &b"k=1\n"[..]), ("", &b"Z"[..])][..], false),
    ] {
        let path = temp_path(stem, "phar");
        std::fs::write(&path, signed(entries)).unwrap();
        let url = format!("phar://{}/a.ini", path.display());
        assert_eq!(archive_is_valid(path.to_string_lossy().as_bytes(), false), loads, "{stem}");
        assert_eq!(extract_url_bytes(url.as_bytes()).is_some(), loads, "{stem}");
        assert_eq!(parse_archive_path(&path).is_some(), loads, "{stem}");
        remove_signed_fixture(&path);
    }
}

/// php 8.5.10's `phar_open_from_fp()` takes off at most two whole-archive gzip or bzip2 layers,
/// so a native phar gzipped twice reads and takes a new entry, and one gzipped three times is
/// refused, read and write alike. elephc's reads already stopped at two layers; the
/// whole-archive parse behind its writes took off every layer, so a write could rewrite an
/// archive php refuses.
#[test]
pub(super) fn a_third_whole_archive_compression_layer_refuses_writes_too() {
    let _policy = RequireHashGuard::relaxed();
    let gzip = |bytes: &[u8]| {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut encoder, bytes).unwrap();
        encoder.finish().unwrap()
    };
    let two = gzip(&gzip(&build_native_phar(&[("a.ini", b"a=1\n")])));
    let three = gzip(&two);
    for (stem, bytes, loads) in [("two_layers", &two, true), ("three_layers", &three, false)] {
        let path = temp_path(stem, "phar");
        std::fs::write(&path, bytes).unwrap();
        let url = |entry: &str| format!("phar://{}/{entry}", path.display()).into_bytes();
        assert_eq!(extract_url_bytes(&url("a.ini")).is_some(), loads, "{stem}");
        assert_eq!(parse_archive_path(&path).is_some(), loads, "{stem}");
        assert_eq!(put_url_bytes(&url("b.ini"), b"b=1\n").is_some(), loads, "{stem}");
        if loads {
            assert_eq!(extract_url_bytes(&url("b.ini")).as_deref(), Some(&b"b=1\n"[..]), "{stem}");
        } else {
            assert_eq!(std::fs::read(&path).unwrap(), *bytes, "{stem} must stay as it was");
        }
        std::fs::remove_file(&path).unwrap();
    }
}

/// php 8.5.10's zip loader reads no local header for a directory record, so a zip whose
/// `empty/` record points past the end of the file loads (php: `count()` 2, iteration `a.ini`
/// and `empty`, `a.ini` read). The constructor's probe already followed the loader; the
/// whole-archive parse decoded the directory's local header and failed, so the object counted
/// nothing. The directory is listed under its raw name for now (#3002).
#[test]
pub(super) fn a_zip_directory_record_needs_no_local_header() {
    let mut zip = build_zip(&[("a.ini", b"a=1\n", false), ("empty/", b"", false)]);
    let central_offset = u32::from_le_bytes(zip[zip.len() - 6..zip.len() - 2].try_into().unwrap()) as usize;
    // The second central record follows a.ini's (46 bytes and its 5-byte name); its local
    // header offset is at 42.
    let offset_field = central_offset + 46 + 5 + 42;
    zip[offset_field..offset_field + 4].copy_from_slice(&100_000u32.to_le_bytes());
    let path = temp_path("directory_without_local_header", "zip");
    std::fs::write(&path, &zip).unwrap();
    assert!(archive_is_valid(path.to_string_lossy().as_bytes(), true));
    let parsed = parse_archive_path(&path).expect("the whole-archive parse must load it");
    assert_eq!(parsed.entries.len(), 2);
    assert_eq!(parsed.entries[0].name, b"a.ini");
    assert_eq!(parsed.entries[0].payload, b"a=1\n");
    assert!(parsed.entries[1].payload.is_empty());
    let url = format!("phar://{}/a.ini", path.display());
    assert_eq!(extract_url_bytes(url.as_bytes()).as_deref(), Some(b"a=1\n".as_slice()));
    std::fs::remove_file(&path).unwrap();
}
