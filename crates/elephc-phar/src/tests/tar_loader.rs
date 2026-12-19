//! Purpose:
//! Regression tests for the tar PHAR loader's parity with php 8.5.10's `phar_parse_tarfile()`
//! and `phar_is_tar()`, through `phar://` reads and `url_stat`.
//!
//! Called from:
//! - `cargo test -p elephc-phar` through Rust's test harness.
//!
//! Key details:
//! - Every expectation was checked against php 8.5.10 with `phar.require_hash=0`, reading
//!   the same archive bytes through `file_get_contents()` and `stat()` on the `phar://` URL.
//! - Archives are written under the system temp directory with a per-process name and removed
//!   after each case.

use super::*;

/// One loader case: the archive's file name and bytes, the entry a `phar://` URL names in it,
/// and what php reads (`None` when the read fails) and `url_stat` finds there.
struct LoaderCase {
    file: &'static str,
    archive: Vec<u8>,
    entry: &'static str,
    read: Option<&'static [u8]>,
    stat: usize,
}

/// A ustar header for `name`, type `typeflag` and a `size`-byte payload, without its checksum.
fn ustar_header(name: &[u8], typeflag: u8, size: usize) -> [u8; 512] {
    let mut header = [0u8; 512];
    header[..name.len()].copy_from_slice(name);
    header[100..108].copy_from_slice(b"0000644\0");
    let size = format!("{size:011o}\0");
    header[124..136].copy_from_slice(size.as_bytes());
    header[156] = typeflag;
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    header
}

/// Writes `header`'s checksum the way tar writers do: the sum of all 512 bytes with the
/// checksum field counted as spaces.
fn seal(header: [u8; 512]) -> [u8; 512] {
    seal_over(header, 512)
}

/// Writes `header`'s checksum as the sum of its first `len` bytes with the checksum field
/// counted as spaces (257 for an old v7 header).
fn seal_over(mut header: [u8; 512], len: usize) -> [u8; 512] {
    header[148..156].copy_from_slice(b"        ");
    let sum: u32 = header[..len].iter().map(|&byte| u32::from(byte)).sum();
    header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    header
}

/// A tar record: `header`, then `payload` padded to whole 512-byte blocks.
fn record(header: [u8; 512], payload: &[u8]) -> Vec<u8> {
    let mut out = header.to_vec();
    out.extend_from_slice(payload);
    out.resize(out.len() + round_up_to_512(payload.len()).unwrap() - payload.len(), 0);
    out
}

/// A sealed ustar record of type `typeflag` holding `payload`.
fn entry(name: &str, typeflag: u8, payload: &[u8]) -> Vec<u8> {
    record(seal(ustar_header(name.as_bytes(), typeflag, payload.len())), payload)
}

/// A sealed ustar link record (`1` hard, `2` symbolic) named `name` pointing at `target`.
fn link(name: &str, typeflag: u8, target: &str) -> Vec<u8> {
    let mut header = ustar_header(name.as_bytes(), typeflag, 0);
    header[157..157 + target.len()].copy_from_slice(target.as_bytes());
    record(seal(header), b"")
}

/// Joins records and closes the archive with two zero blocks.
fn tar(records: &[Vec<u8>]) -> Vec<u8> {
    let mut out = records.concat();
    out.extend_from_slice(&[0u8; 1024]);
    out
}

/// An old (v7) tar record: no `ustar` magic or version, its checksum over the 257-byte
/// header php reads for such an archive, and `mode` as its octal mode field.
fn v7_entry(name: &str, typeflag: u8, mode: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut header = ustar_header(name.as_bytes(), typeflag, payload.len());
    header[100..108].copy_from_slice(mode);
    header[257..265].fill(0);
    record(seal(header), payload)
}

/// A signed tar phar body: `records`, then a `.phar/signature.bin` record with an SHA-1
/// signature over them whose length word is `length_word`, then `trailer`.
fn sha1_signed(records: &[Vec<u8>], length_word: u32, trailer: &[u8]) -> Vec<u8> {
    let body = records.concat();
    let mut signature = 2u32.to_le_bytes().to_vec();
    signature.extend_from_slice(&length_word.to_le_bytes());
    signature.extend_from_slice(&compute_signature(2, None, &body).unwrap());
    let mut out = body;
    out.extend_from_slice(&entry(".phar/signature.bin", b'0', &signature));
    out.extend_from_slice(trailer);
    out
}

/// The tar loader cases, each checked against php 8.5.10.
fn loader_cases() -> Vec<LoaderCase> {
    let a = || entry("a.ini", b'0', b"a=1\n");
    let mut bad_checksum = seal(ustar_header(b"a.ini", b'0', 4));
    bad_checksum[150] ^= 1;
    let mut ustar_without_magic = ustar_header(b"a.ini", b'0', 4);
    ustar_without_magic[257..265].fill(0);
    ustar_without_magic[265..269].copy_from_slice(b"user");
    let mut prefixed = ustar_header(b"a.ini", b'0', 4);
    prefixed[345] = b'd';
    let mut v7_prefixed = ustar_header(b"a.ini", b'0', 4);
    v7_prefixed[257..265].fill(0);
    v7_prefixed[345] = b'd';
    let long_name = "l".repeat(120) + ".ini";
    let mut pax_header = ustar_header(b"././@PaxHeader", b'x', 12);
    pax_header[148..156].copy_from_slice(b"0000000\0");
    let pax_payload = b"12 path=pax\n";
    let mut native = build_native_phar(&[("a.ini", &[b'a'; 600])]);
    // The fixture leaves the entry's CRC-32 at zero, which php's read refuses.
    let crc_at = native.windows(5).position(|window| window == b"a.ini").unwrap() + 5 + 12;
    native[crc_at..crc_at + 4].copy_from_slice(&crc32(&[b'a'; 600]).to_le_bytes());
    let native_stub = [b"#!/usr/bin/env php\n".as_slice(), &native].concat();
    let case = |file, archive, entry, read, stat| LoaderCase { file, archive, entry, read, stat };
    vec![
        case("checksum.tar", tar(&[record(bad_checksum, b"a=1\n")]), "a.ini", None, URL_STAT_MISSING),
        case("slash.tar", tar(&[entry("a.ini/", b'0', b"a=1\n")]), "a.ini", Some(b"a=1\n"), URL_STAT_FILE),
        case("twice.tar", tar(&[a(), entry("a.ini", b'0', b"a=2\n")]), "a.ini", Some(b"a=2\n"), URL_STAT_FILE),
        case("file_then_dir.tar", tar(&[a(), entry("a.ini", b'5', b"")]), "a.ini", None, URL_STAT_DIRECTORY),
        case("dir_then_file.tar", tar(&[entry("a.ini", b'5', b""), a()]), "a.ini", Some(b"a=1\n"), URL_STAT_FILE),
        case("v7.tar", tar(&[v7_entry("a.ini", 0, b"0000644\0", b"a=1\n")]), "a.ini", Some(b"a=1\n"), URL_STAT_FILE),
        case("v7_dir_mode.tar", tar(&[v7_entry("a.ini", 0, b"0040755\0", b"")]), "a.ini", None, URL_STAT_DIRECTORY),
        case("v7_prefix.tar", tar(&[record(seal_over(v7_prefixed, 257), b"a=1\n")]), "a.ini", Some(b"a=1\n"), URL_STAT_FILE),
        case("ustar_no_magic.tar", tar(&[record(seal(ustar_without_magic), b"a=1\n")]), "a.ini", Some(b"a=1\n"), URL_STAT_FILE),
        case("prefix.tar", tar(&[record(seal(prefixed), b"a=1\n")]), "d/a.ini", Some(b"a=1\n"), URL_STAT_FILE),
        case(
            "longlink.tar",
            tar(&[entry("././@LongLink", b'L', long_name.as_bytes()), entry("short.ini", b'0', b"a=long\n")]),
            Box::leak(long_name.clone().into_boxed_str()),
            Some(b"a=long\n"),
            URL_STAT_FILE,
        ),
        case(
            "longlink_nul.tar",
            tar(&[entry("././@LongLink", b'L', format!("{long_name}\0").as_bytes()), entry("short.ini", b'0', b"a=long\n")]),
            Box::leak(long_name.into_boxed_str()),
            None,
            URL_STAT_MISSING,
        ),
        case("pax.tar", tar(&[record(pax_header, pax_payload), a()]), "a.ini", Some(b"a=1\n"), URL_STAT_FILE),
        case("symlink.tar", tar(&[a(), link("l.ini", b'2', "a.ini")]), "l.ini", Some(b"a=1\n"), URL_STAT_FILE),
        case("symlink_abs.tar", tar(&[entry("d/a.ini", b'0', b"a=1\n"), link("l.ini", b'2', "/d/a.ini")]), "l.ini", Some(b"a=1\n"), URL_STAT_FILE),
        case(
            "symlink_relative.tar",
            tar(&[entry("d/a.ini", b'0', b"a=1\n"), link("d/l.ini", b'2', "a.ini")]),
            "d/l.ini",
            None,
            URL_STAT_FILE,
        ),
        case("symlink_loop.tar", tar(&[link("l.ini", b'2', "l.ini")]), "l.ini", None, URL_STAT_FILE),
        case("symlink_dir.tar", tar(&[entry("d", b'5', b""), link("l.ini", b'2', "d")]), "l.ini", Some(b""), URL_STAT_FILE),
        case("hardlink.tar", tar(&[a(), link("h.ini", b'1', "a.ini")]), "h.ini", Some(b"a=1\n"), URL_STAT_FILE),
        case("hardlink_missing.tar", tar(&[a(), link("h.ini", b'1', "b.ini")]), "a.ini", None, URL_STAT_MISSING),
        case("fifo_payload.tar", tar(&[a(), entry("f.ini", b'6', b"a=2\n")]), "a.ini", None, URL_STAT_MISSING),
        case("fifo_empty.tar", tar(&[a(), entry("f.ini", b'6', b"")]), "f.ini", Some(b""), URL_STAT_FILE),
        case("control.tar", tar(&[a(), entry(".phar/x.ini", b'0', b"a=2\n")]), ".phar/x.ini", Some(b"a=2\n"), URL_STAT_FILE),
        case("control_dir.tar", tar(&[a(), entry(".phar/x.ini", b'0', b"a=2\n")]), ".phar", None, URL_STAT_DIRECTORY),
        case("unpadded.tar", [ustar_header(b"a.ini", b'0', 4).as_slice(), b"a=1\n"].concat(), "a.ini", None, URL_STAT_MISSING),
        case("unterminated.tar", a(), "a.ini", Some(b"a=1\n"), URL_STAT_FILE),
        case("alias.tar", tar(&[a(), entry(".phar/alias.txt", b'0', b"bad/alias")]), "a.ini", None, URL_STAT_MISSING),
        case(
            "metadata_twice.tar",
            tar(&[a(), entry(".phar/.metadata.bin", b'0', b"i:1;"), entry(".phar/.metadata.bin", b'0', b"i:2;")]),
            "a.ini",
            None,
            URL_STAT_MISSING,
        ),
        case(
            "signed_length_word.tar",
            sha1_signed(&[a()], 999, &[0u8; 1024]),
            "a.ini",
            Some(b"a=1\n"),
            URL_STAT_FILE,
        ),
        case(
            "signed_skipped_block.tar",
            sha1_signed(&[a()], 20, &[[1u8; 512].as_slice(), &[0u8; 512]].concat()),
            "a.ini",
            Some(b"a=1\n"),
            URL_STAT_FILE,
        ),
        case("signed_signature_entry.tar", sha1_signed(&[a()], 20, &[0u8; 1024]), ".phar/signature.bin", None, URL_STAT_MISSING),
        case("native.tar", native_stub.clone(), "a.ini", None, URL_STAT_MISSING),
        case("native.phar", native_stub, "a.ini", Some(&[b'a'; 600]), URL_STAT_FILE),
    ]
}

/// php 8.5.10 loads tar archives by `phar_parse_tarfile()`'s rules and picks the tar loader by
/// `phar_is_tar()`'s: header checksums, old (v7) tars, names without their trailing `/`, the
/// last record of a name, GNU long names, pax headers, hard and symbolic links, reserved
/// `.phar/` files, truncation, aliases, metadata and the signature record. Each case reads and
/// stats one `phar://` URL and must match what php does there.
#[test]
pub(super) fn tar_archives_load_as_php_loads_them() {
    let _policy = RequireHashGuard::relaxed();
    let dir = std::env::temp_dir().join(format!("elephc_phar_tar_loader_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut failed = Vec::new();
    for case in loader_cases() {
        let path = dir.join(case.file);
        std::fs::write(&path, &case.archive).unwrap();
        let url = format!("phar://{}/{}", path.display(), case.entry);
        let read = extract_url_bytes(url.as_bytes());
        let stat = url_stat_kind(url.as_bytes());
        std::fs::remove_file(&path).ok();
        if read.as_deref() != case.read || stat != case.stat {
            failed.push((case.file, read.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()), stat));
        }
    }
    std::fs::remove_dir(&dir).ok();
    assert!(failed.is_empty(), "tar archives not loaded as php loads them (archive, read, stat): {failed:?}");
}

/// php's zip loader keys its manifest by the first record of a name and keeps the reserved
/// `.phar/` files but the signature: a `phar://` read reaches `.phar/x.ini`, a directory record
/// that comes first hides a later file of the same name, and `url_stat` agrees.
#[test]
pub(super) fn zip_archives_key_entries_as_php_does() {
    let _policy = RequireHashGuard::relaxed();
    let dir = std::env::temp_dir().join(format!("elephc_phar_zip_keys_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cases = [
        ("control.zip", build_zip(&[("a.ini", b"a=1\n", false), (".phar/x.ini", b"a=2\n", false)]), ".phar/x.ini", Some(&b"a=2\n"[..]), URL_STAT_FILE),
        ("stub.zip", build_zip(&[("a.ini", b"a=1\n", false), (".phar/stub.php", b"a=3\n", false)]), ".phar/stub.php", Some(&b"a=3\n"[..]), URL_STAT_FILE),
        ("dir_first.zip", build_zip(&[("a.ini/", b"", false), ("a.ini", b"a=1\n", false)]), "a.ini", None, URL_STAT_DIRECTORY),
        ("file_first.zip", build_zip(&[("a.ini", b"a=1\n", false), ("a.ini/", b"", false)]), "a.ini", Some(&b"a=1\n"[..]), URL_STAT_FILE),
    ];
    let mut failed = Vec::new();
    for (file, archive, entry, expected_read, expected_stat) in cases {
        let path = dir.join(file);
        std::fs::write(&path, &archive).unwrap();
        let url = format!("phar://{}/{}", path.display(), entry);
        let read = extract_url_bytes(url.as_bytes());
        let stat = url_stat_kind(url.as_bytes());
        std::fs::remove_file(&path).ok();
        if read.as_deref() != expected_read || stat != expected_stat {
            failed.push((file, read, stat));
        }
    }
    std::fs::remove_dir(&dir).ok();
    assert!(failed.is_empty(), "zip entries not keyed as php keys them (archive, read, stat): {failed:?}");
}

