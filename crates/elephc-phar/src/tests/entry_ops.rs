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

/// The record lookup behind the fileinfo prelude's `zip://archive#name` answers as php's zip
/// wrapper (libzip) finds a name: `empty/` names the directory record, while `empty` (no `/`),
/// the virtual directory `sub/`, `a.ini/` and a missing name find nothing; a file record is
/// found by its exact name; an archive that does not load finds nothing.
#[test]
pub(super) fn record_lookup_finds_exact_records_as_php_zip_wrapper_does() {
    let _policy = RequireHashGuard::relaxed();
    let dir = std::env::temp_dir().join(format!("elephc_phar_record_lookup_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("records.tar");
    let file = |name: &[u8], payload: &[u8]| record(seal(ustar_header(name, b'0', payload.len())), payload);
    let records = [
        file(b"a.ini", b"a=1\n"),
        file(b"sub/d.ini", b"d=1\n"),
        record(seal(ustar_header(b"empty/", b'5', 0)), b""),
    ];
    std::fs::write(&path, tar(&records)).unwrap();
    let archive = path.to_str().unwrap();
    for (name, found) in [
        (b"empty/".as_slice(), true),
        (b"empty", false),
        (b"a.ini", true),
        (b"a.ini/", false),
        (b"sub/", false),
        (b"sub/d.ini", true),
        (b"nope/", false),
        (b"/", false),
    ] {
        let expected: &[u8] = if found { b"." } else { b"" };
        assert_eq!(
            entry_op(&request(b'r', archive, name, None)),
            expected,
            "record {}",
            String::from_utf8_lossy(name)
        );
    }
    let missing = dir.join("missing.tar");
    assert!(entry_op(&request(b'r', missing.to_str().unwrap(), b"empty/", None)).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
