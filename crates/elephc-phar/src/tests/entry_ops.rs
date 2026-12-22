//! Purpose:
//! Regression tests for the bridge behind the `Phar`/`PharData` ArrayAccess methods and
//! `delete()`, which take an entry name as php 8.5.10's methods take it: as written, never
//! folded as a `phar://` URL is.
//!
//! Called from:
//! - `cargo test -p elephc-phar` through Rust's test harness.
//!
//! Key details:
//! - Every answer was checked against php 8.5.10 (`phar.readonly=0`, `phar.require_hash=0`) on
//!   the same archive bytes, through a `Phar` object's `offsetGet()`, `offsetSet()`,
//!   `addFromString()`, `offsetUnset()` and `delete()`, run in the same order.
//! - The record lookup behind the fileinfo prelude's `zip://archive#dir/` was checked against
//!   php 8.5.10's zip wrapper (`finfo_file()` and `fopen()` of `zip://`) on the same bytes.
//! - The archive is written under the system temp directory with a per-process name.

use super::tar_loader::{record, seal, tar, ustar_header};
use super::*;

/// What one request should answer: php's success, or the exception class and message.
enum Expect {
    Ok(Vec<u8>),
    Bad(String),
    Runtime(String),
}

/// The request bytes for `op` on `name` (and `contents` for a write) in `archive`.
fn request(op: u8, archive: &str, name: &[u8], contents: Option<&[u8]>) -> Vec<u8> {
    let mut out = vec![op];
    out.extend_from_slice(archive.as_bytes());
    out.push(0);
    out.extend_from_slice(name);
    if let Some(contents) = contents {
        out.push(0);
        out.extend_from_slice(contents);
    }
    out
}

/// The answer bytes `expect` stands for.
fn answer(expect: &Expect) -> Vec<u8> {
    match expect {
        Expect::Ok(payload) => [b".".as_slice(), payload].concat(),
        Expect::Bad(message) => [b"!B".as_slice(), message.as_bytes()].concat(),
        Expect::Runtime(message) => [b"!R".as_slice(), message.as_bytes()].concat(),
    }
}

/// The ArrayAccess methods and `delete()` answer as php's do on an executable tar phar holding
/// a stub, `a.ini`, `sub/d.ini`, `.pharx` and an `empty/` directory record: `offsetGet()` checks
/// the name as written (`./a.ini` is missing, `sub/../a.ini` is refused, `/a.ini` passes and
/// its `PharFileInfo` path `//a.ini` is refused) and answers the URL without trailing slashes;
/// writes store the name the path check leaves (`./w.ini` as is, `q?x` as `q`, `/b.ini` as
/// `b.ini`, `q.ini/` as `q.ini`) and refuse the stub, the alias, magic names, the empty name,
/// a starred name and a directory's name; `offsetUnset()` and `delete()` take only an exact
/// manifest key, and deleting the stub drops it.
#[test]
pub(super) fn entry_ops_take_names_as_php_does() {
    let _policy = RequireHashGuard::relaxed();
    let dir = std::env::temp_dir().join(format!("elephc_phar_entry_ops_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("ops.phar.tar");
    let file = |name: &[u8], payload: &[u8]| record(seal(ustar_header(name, b'0', payload.len())), payload);
    let records = [
        file(b".phar/stub.php", b"<?php __HALT_COMPILER(); ?>"),
        file(b"a.ini", b"a=1\n"),
        file(b"sub/d.ini", b"d=1\n"),
        file(b".pharx", b"X"),
        record(seal(ustar_header(b"empty/", b'5', 0)), b""),
    ];
    std::fs::write(&path, tar(&records)).unwrap();
    let archive = path.to_str().unwrap();
    let f = archive;
    let url = |name: &str| format!("phar://{f}/{name}").into_bytes();
    let cases: Vec<(u8, &[u8], Option<&[u8]>, Expect)> = vec![
        (b'g', b"a.ini/", None, Expect::Ok(url("a.ini"))),
        (b'g', b"./a.ini", None, Expect::Bad("Entry ./a.ini does not exist".into())),
        (b'g', b"/a.ini", None, Expect::Runtime(format!(
            "Cannot access phar file entry '//a.ini' in archive '{f}', phar error: invalid path \"//a.ini\" contains double slash"
        ))),
        (b'g', b"sub/../a.ini", None, Expect::Bad(
            "Entry sub/../a.ini does not exist, phar error: invalid path \"sub/../a.ini\" contains upper directory reference".into(),
        )),
        (b'g', b".pharx", None, Expect::Ok(url(".pharx"))),
        (b'g', b"sub", None, Expect::Ok(url("sub"))),
        (b'g', b"missing", None, Expect::Bad("Entry missing does not exist".into())),
        (b'g', b"", None, Expect::Bad("Entry  does not exist".into())),
        (b'g', b"a.ini?x", None, Expect::Ok(url("a.ini?x"))),
        (b'g', b".phar/stub.php", None, Expect::Bad(format!(
            "Cannot get stub \".phar/stub.php\" directly in phar \"{f}\", use getStub"
        ))),
        (b'g', b".phar", None, Expect::Bad(
            "Cannot directly get any files or directories in magic \".phar\" directory".into(),
        )),
        (b'g', b"empty", None, Expect::Ok(url("empty"))),
        (b's', b".phar/stub.php", Some(b"V"), Expect::Bad(format!(
            "Cannot set stub \".phar/stub.php\" directly in phar \"{f}\", use setStub"
        ))),
        (b's', b".phar/alias.txt", Some(b"V"), Expect::Bad(format!(
            "Cannot set alias \".phar/alias.txt\" directly in phar \"{f}\", use setAlias"
        ))),
        (b's', b".phar/x", Some(b"V"), Expect::Bad(
            "Cannot set any files or directories in magic \".phar\" directory".into(),
        )),
        (b's', b"", Some(b"V"), Expect::Bad(format!(
            "Entry  does not exist and cannot be created: phar error: file \"\" in phar \"{f}\" must not be empty"
        ))),
        (b's', b"s*t", Some(b"V"), Expect::Bad(
            "Entry s*t does not exist and cannot be created: phar error: invalid path \"s*t\" contains star".into(),
        )),
        // Before the first write: a rewrite keeps regular entries only, so it drops the
        // `empty/` record that php keeps (#2982).
        (b's', b"empty", Some(b"V"), Expect::Bad(format!(
            "Entry empty does not exist and cannot be created: phar error: unable to add new entry \"empty\" to phar \"{f}\""
        ))),
        (b's', b"./w.ini", Some(b"V"), Expect::Ok(b"./w.ini".to_vec())),
        (b's', b"q?x", Some(b"V"), Expect::Ok(b"q".to_vec())),
        (b's', b"/b.ini", Some(b"V"), Expect::Ok(b"b.ini".to_vec())),
        (b's', b"q.ini/", Some(b"V"), Expect::Ok(b"q.ini".to_vec())),
        (b's', b"sub", Some(b"V"), Expect::Ok(b"sub".to_vec())),
        (b'a', b".phar/x", Some(b"x"), Expect::Bad("Cannot create any files in magic \".phar\" directory".into())),
        (b'a', b"./z.ini", Some(b"Z"), Expect::Ok(b"./z.ini".to_vec())),
        (b'u', b"a.ini/", None, Expect::Ok(b"".to_vec())),
        (b'u', b"./a.ini", None, Expect::Ok(b"".to_vec())),
        (b'd', b"nope", None, Expect::Bad("Entry nope does not exist and cannot be deleted".into())),
        (b'd', b"a.ini/", None, Expect::Bad("Entry a.ini/ does not exist and cannot be deleted".into())),
        (b'd', b"sub/d.ini", None, Expect::Ok(b"".to_vec())),
        (b'u', b"a.ini", None, Expect::Ok(b"".to_vec())),
        (b'd', b".phar/stub.php", None, Expect::Ok(b"".to_vec())),
    ];
    let mut failed = Vec::new();
    for (op, name, contents, expect) in &cases {
        let got = entry_op(&request(*op, archive, name, *contents));
        if got != answer(expect) {
            failed.push(format!(
                "{} {:?}: {:?}",
                *op as char,
                String::from_utf8_lossy(name),
                String::from_utf8_lossy(&got)
            ));
        }
    }
    let mut names: Vec<String> = load_manifest_names(archive.as_bytes())
        .unwrap()
        .into_iter()
        .map(|(name, _)| String::from_utf8_lossy(&name).into_owned())
        .collect();
    names.sort();
    let stub = parse_archive_path(&path).map(|parsed| parsed.stub.len());
    std::fs::remove_file(&path).ok();
    std::fs::remove_dir(&dir).ok();
    assert!(failed.is_empty(), "answers that differ from php's (op, name, answer): {failed:#?}");
    assert_eq!(names, ["./w.ini", "./z.ini", ".pharx", "b.ini", "q", "q.ini", "sub"]);
    assert_eq!(stub, Some(0));
}

/// A copy of `zip` (built at offset 0) behind `prefix`, with the central records' local offsets
/// and the end record's directory offset moved by the prefix, as a self-extracting archive has.
fn zip_behind(prefix: &[u8], zip: &[u8]) -> Vec<u8> {
    let shift = prefix.len() as u32;
    let mut out = [prefix, zip].concat();
    let eocd = out.len() - 22;
    let le32 = |data: &[u8], at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
    let le16 = |data: &[u8], at: usize| usize::from(u16::from_le_bytes([data[at], data[at + 1]]));
    let count = le16(&out, eocd + 10);
    let mut p = le32(&out, eocd + 16) as usize + prefix.len();
    for _ in 0..count {
        let local = le32(&out, p + 42) + shift;
        out[p + 42..p + 46].copy_from_slice(&local.to_le_bytes());
        p += 46 + le16(&out, p + 28) + le16(&out, p + 30) + le16(&out, p + 32);
    }
    let directory = le32(&out, eocd + 16) + shift;
    out[eocd + 16..eocd + 20].copy_from_slice(&directory.to_le_bytes());
    out
}

/// The record lookup behind the fileinfo prelude's `zip://archive#name` answers as php 8.5.10's
/// zip wrapper (libzip) does, each case checked with `finfo_file()` and `fopen()` on the same
/// bytes: in a zip, `empty/` names the directory record and `a.ini` the file, while `empty`, the
/// virtual directory `sub/`, `a.ini/` and a missing name find nothing. libzip is not the phar
/// loader: an unsigned zip holding `.phar/stub.php` (under the default `phar.require_hash`), a
/// zip with an LZMA entry and a zip behind a prefix with its offsets moved all find `empty/`,
/// while a zip behind a prefix with its offsets unmoved, a gzip-wrapped zip, a tar and a native
/// phar holding that record, and a missing file find nothing. A central directory libzip finds
/// inconsistent (`ZipArchive::open()` answers 21 or 35) finds nothing either: a record whose
/// extra field or comment runs past the directory or the file, a directory size that ends
/// before the record or past the end record, or one that leaves bytes after the last record;
/// a well-formed extra field and a gap between the directory and the end record do not matter.
#[test]
pub(super) fn record_lookup_finds_exact_records_as_php_zip_wrapper_does() {
    let dir = std::env::temp_dir().join(format!("elephc_phar_record_lookup_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let entries: [(&str, &[u8], bool); 3] =
        [("empty/", b"", false), ("a.ini", b"a=1\n", false), ("sub/d.ini", b"d=1\n", false)];
    let dirs = build_zip(&entries);
    let mut stub_entries = entries.to_vec();
    stub_entries.push((".phar/stub.php", b"<?php __HALT_COMPILER(); ?>", false));
    let mut lzma = build_zip(&[entries[0], ("l.txt", b"x", false)]);
    // Method 14 (LZMA) for `l.txt`, in its local header and its central record.
    for at in [0x0403_4b50u32, 0x0201_4b50] {
        let signature = at.to_le_bytes();
        let positions: Vec<usize> = lzma.windows(4).enumerate().filter(|(_, w)| *w == signature).map(|(i, _)| i).collect();
        for p in positions {
            let (method_at, name_at) = if at == 0x0403_4b50 { (p + 8, p + 30) } else { (p + 10, p + 46) };
            if lzma[name_at..].starts_with(b"l.txt") {
                lzma[method_at..method_at + 2].copy_from_slice(&14u16.to_le_bytes());
            }
        }
    }
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut gzip, &dirs).unwrap();
    let file = |name: &[u8], payload: &[u8]| record(seal(ustar_header(name, b'0', payload.len())), payload);
    // One `empty/` record, its central record and end record then bent as libzip refuses them.
    let single = build_zip(&entries[..1]);
    let central = single.windows(4).position(|w| w == 0x0201_4b50u32.to_le_bytes()).unwrap();
    let eocd = single.len() - 22;
    let directory_size = (eocd - central) as u32;
    let bent = |at: usize, value: u32, width: usize| {
        let mut out = single.clone();
        out[at..at + width].copy_from_slice(&value.to_le_bytes()[..width]);
        out
    };
    let gap = |size: u32| {
        let mut out = [&single[..eocd], &[b'G'; 8][..], &single[eocd..]].concat();
        out[eocd + 8 + 12..eocd + 8 + 16].copy_from_slice(&size.to_le_bytes());
        out
    };
    let archives: Vec<(&str, Vec<u8>)> = vec![
        ("dirs.zip", dirs.clone()),
        ("stub.zip", build_zip(&stub_entries)),
        ("lzma.zip", lzma),
        ("sfx.zip", zip_behind(&[b'S'; 100], &dirs)),
        ("junk.zip", [&[b'J'; 100][..], &dirs].concat()),
        ("dirs.zip.gz", gzip.finish().unwrap()),
        ("dirs.tar", tar(&[file(b"a.ini", b"a=1\n"), record(seal(ustar_header(b"empty/", b'5', 0)), b"")])),
        ("dirs.phar", build_native_phar(&[("empty/", b""), ("a.ini", b"a=1\n")])),
        ("extra.zip", build_zip_with_extras(&[("empty/", b"", false, &[0xca, 0xfe, 0, 0])])),
        ("extra_unwritten.zip", bent(central + 30, 4, 2)),
        ("extra_past_eof.zip", bent(central + 30, 1000, 2)),
        ("comment_past_eof.zip", bent(central + 32, 1000, 2)),
        ("short_directory.zip", bent(eocd + 12, 10, 4)),
        ("long_directory.zip", bent(eocd + 12, directory_size + 8, 4)),
        ("gap.zip", gap(directory_size)),
        ("gap_covered.zip", gap(directory_size + 8)),
    ];
    for (name, bytes) in &archives {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    let path = |name: &str| dir.join(name).to_str().unwrap().to_string();
    let cases: [(&str, &[u8], bool); 23] = [
        ("dirs.zip", b"empty/", true),
        ("dirs.zip", b"empty", false),
        ("dirs.zip", b"a.ini", true),
        ("dirs.zip", b"a.ini/", false),
        ("dirs.zip", b"sub/", false),
        ("dirs.zip", b"nope/", false),
        ("stub.zip", b"empty/", true),
        ("lzma.zip", b"empty/", true),
        ("sfx.zip", b"empty/", true),
        ("junk.zip", b"empty/", false),
        ("dirs.zip.gz", b"empty/", false),
        ("dirs.tar", b"empty/", false),
        ("dirs.phar", b"empty/", false),
        ("dirs.phar", b"a.ini", false),
        ("missing.zip", b"empty/", false),
        ("extra.zip", b"empty/", true),
        ("extra_unwritten.zip", b"empty/", false),
        ("extra_past_eof.zip", b"empty/", false),
        ("comment_past_eof.zip", b"empty/", false),
        ("short_directory.zip", b"empty/", false),
        ("long_directory.zip", b"empty/", false),
        ("gap.zip", b"empty/", true),
        ("gap_covered.zip", b"empty/", false),
    ];
    for (archive, name, found) in cases {
        let expected: &[u8] = if found { b"." } else { b"" };
        assert_eq!(
            entry_op(&request(b'r', &path(archive), name, None)),
            expected,
            "{archive}#{}",
            String::from_utf8_lossy(name)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
