//! Purpose:
//! Regression tests for what php 8.5.10 checks when a `phar://` read opens a ZIP or native
//! PHAR entry, and for how its zip loader keys entries.
//!
//! Called from:
//! - `cargo test -p elephc-phar` through Rust's test harness.
//!
//! Key details:
//! - Every expectation was checked against php 8.5.10 with `phar.require_hash=0`, reading
//!   the same archive bytes through `file_get_contents()` and `stat()` on the `phar://` URL.
//! - php's `phar_postprocess_file()` runs on the first read of an entry: a zip entry's local
//!   header must match its central record and its bytes their CRC-32; a native entry's bytes
//!   must match their CRC-32 unless the archive is signed. `url_stat` checks neither.

use super::*;

/// The fields a one-entry stored ZIP fixture writes: the local header's CRC-32 and sizes, the
/// central record's CRC-32, and the data descriptor that follows the payload, if any (which
/// sets the local header's bit 3).
struct ZipFields {
    local: [u32; 3],
    central_crc: u32,
    descriptor: Option<Vec<u8>>,
}

/// Builds a ZIP archive holding `content` stored as `a.ini`, with `fields` as its CRC and
/// size words.
fn one_entry_zip(content: &[u8], fields: &ZipFields) -> Vec<u8> {
    let len = content.len() as u32;
    let flags: u16 = if fields.descriptor.is_some() { 8 } else { 0 };
    let mut out = Vec::new();
    out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&[0u8; 6]);
    for word in fields.local {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(&5u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(b"a.ini");
    out.extend_from_slice(content);
    if let Some(descriptor) = &fields.descriptor {
        out.extend_from_slice(descriptor);
    }
    let central_offset = out.len() as u32;
    let mut central = Vec::new();
    central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    central.extend_from_slice(&20u16.to_le_bytes());
    central.extend_from_slice(&20u16.to_le_bytes());
    central.extend_from_slice(&flags.to_le_bytes());
    central.extend_from_slice(&[0u8; 6]);
    central.extend_from_slice(&fields.central_crc.to_le_bytes());
    central.extend_from_slice(&len.to_le_bytes());
    central.extend_from_slice(&len.to_le_bytes());
    central.extend_from_slice(&5u16.to_le_bytes());
    central.extend_from_slice(&[0u8; 12]);
    central.extend_from_slice(&0u32.to_le_bytes());
    central.extend_from_slice(b"a.ini");
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0u8; 4]);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// A data descriptor for `content`: the `PK\x07\x08` signature when `signed`, then its CRC-32
/// (plus `crc_delta`) and its length twice, padded to the sixteen bytes php reads.
fn descriptor(content: &[u8], signed: bool, crc_delta: u32) -> Vec<u8> {
    let mut out = if signed { 0x0807_4b50u32.to_le_bytes().to_vec() } else { Vec::new() };
    out.extend_from_slice(&crc32(content).wrapping_add(crc_delta).to_le_bytes());
    out.extend_from_slice(&(content.len() as u32).to_le_bytes());
    out.extend_from_slice(&(content.len() as u32).to_le_bytes());
    out.resize(16, 0);
    out
}

/// A native PHAR holding `a.ini` with `content`, its CRC-32 plus `crc_delta`, and, when
/// `signed`, an SHA-1 signature.
fn native_phar(content: &[u8], crc_delta: u32, signed: bool) -> Vec<u8> {
    let mut archive = build_native_phar(&[("a.ini", content)]);
    let crc_at = archive.windows(5).position(|window| window == b"a.ini").unwrap() + 5 + 12;
    archive[crc_at..crc_at + 4].copy_from_slice(&crc32(content).wrapping_add(crc_delta).to_le_bytes());
    if signed {
        let manifest_start = find_subslice(&archive, b"__HALT_COMPILER(); ?>\r\n").unwrap() + 23;
        archive[manifest_start + 10..manifest_start + 14].copy_from_slice(&PHAR_HDR_SIGNATURE.to_le_bytes());
        append_sha1_signature(&mut archive);
    }
    archive
}

/// Reads and stats `phar://<dir>/<file>/<entry>` for each case and returns the cases whose
/// read or `url_stat` differ from the expected ones.
fn mismatches(
    tag: &str,
    cases: Vec<(&'static str, Vec<u8>, &'static str, Option<&'static [u8]>, usize)>,
) -> Vec<(&'static str, Option<Vec<u8>>, usize)> {
    let dir = std::env::temp_dir().join(format!("elephc_phar_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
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
    failed
}

/// php's first read of a zip entry checks its local header against the central record (the
/// CRC-32 and both sizes, from the data descriptor when bit 3 defers them, with or without its
/// signature) and the CRC-32 of its bytes; a native entry's CRC-32 is checked only in an
/// unsigned archive. A failed check fails the read while `url_stat` still finds the entry.
#[test]
pub(super) fn zip_and_native_reads_check_crc_as_php_does() {
    let _policy = RequireHashGuard::relaxed();
    let content = b"a=1\n";
    let crc = crc32(content);
    let len = content.len() as u32;
    let zip = |local: [u32; 3], central_crc: u32, descriptor: Option<Vec<u8>>| {
        one_entry_zip(content, &ZipFields { local, central_crc, descriptor })
    };
    let cases = vec![
        ("good.zip", zip([crc, len, len], crc, None), "a.ini", Some(&content[..]), URL_STAT_FILE),
        ("crc.zip", zip([crc ^ 1, len, len], crc ^ 1, None), "a.ini", None, URL_STAT_FILE),
        ("local_crc.zip", zip([crc ^ 1, len, len], crc, None), "a.ini", None, URL_STAT_FILE),
        ("local_size.zip", zip([crc, len, len + 1], crc, None), "a.ini", None, URL_STAT_FILE),
        ("descriptor.zip", zip([0, 0, 0], crc, Some(descriptor(content, true, 0))), "a.ini", Some(&content[..]), URL_STAT_FILE),
        ("descriptor_unsigned.zip", zip([0, 0, 0], crc, Some(descriptor(content, false, 0))), "a.ini", Some(&content[..]), URL_STAT_FILE),
        ("descriptor_crc.zip", zip([0, 0, 0], crc, Some(descriptor(content, true, 1))), "a.ini", None, URL_STAT_FILE),
        ("native_crc.phar", native_phar(content, 1, false), "a.ini", None, URL_STAT_FILE),
        ("native_signed_crc.phar", native_phar(content, 1, true), "a.ini", Some(&content[..]), URL_STAT_FILE),
    ];
    let failed = mismatches("crc_checks", cases);
    assert!(failed.is_empty(), "reads not checked as php checks them (archive, read, stat): {failed:?}");
}

/// php's zip loader keys its manifest by the first record of a name and keeps the reserved
/// `.phar/` files but the signature: a `phar://` read reaches `.phar/x.ini`, a directory record
/// that comes first hides a later file of the same name, and `url_stat` agrees.
#[test]
pub(super) fn zip_archives_key_entries_as_php_does() {
    let _policy = RequireHashGuard::relaxed();
    let cases = vec![
        ("control.zip", build_zip(&[("a.ini", b"a=1\n", false), (".phar/x.ini", b"a=2\n", false)]), ".phar/x.ini", Some(&b"a=2\n"[..]), URL_STAT_FILE),
        ("stub.zip", build_zip(&[("a.ini", b"a=1\n", false), (".phar/stub.php", b"a=3\n", false)]), ".phar/stub.php", Some(&b"a=3\n"[..]), URL_STAT_FILE),
        ("dir_first.zip", build_zip(&[("a.ini/", b"", false), ("a.ini", b"a=1\n", false)]), "a.ini", None, URL_STAT_DIRECTORY),
        ("file_first.zip", build_zip(&[("a.ini", b"a=1\n", false), ("a.ini/", b"", false)]), "a.ini", Some(&b"a=1\n"[..]), URL_STAT_FILE),
    ];
    let failed = mismatches("zip_keys", cases);
    assert!(failed.is_empty(), "zip entries not keyed as php keys them (archive, read, stat): {failed:?}");
}
