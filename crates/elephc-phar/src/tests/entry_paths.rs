//! Purpose:
//! Regression tests for how a `phar://` URL names an entry, as php 8.5.10 names it: the path
//! is folded by `phar_fix_filepath()`, `url_stat` looks the folded name up as it is, and an
//! open, a write or an unlink checks it with `phar_path_check()` first.
//!
//! Called from:
//! - `cargo test -p elephc-phar` through Rust's test harness.
//!
//! Key details:
//! - Every expectation was checked against php 8.5.10 on the same archive bytes: reads and
//!   stats through `file_get_contents()` and `stat()`, writes and unlinks on a native phar with
//!   `phar.readonly=0` (elephc writes as php does under that setting, #2975).
//! - The archives are written under the system temp directory with a per-process name.

use super::tar_loader::{record, seal, tar, ustar_header};
use super::*;

/// A tar holding `a.ini`, `sub/d.ini`, an `empty/` directory record and entries whose names
/// php's open refuses or truncates (`*`, `?`, `\`, a control byte, invalid UTF-8) while
/// `url_stat` still finds them, plus `...`, `x/y?z/w.ini` and a valid two-byte UTF-8 name.
/// Every file holds its own name.
fn names_tar() -> Vec<u8> {
    let names: [&[u8]; 10] = [
        b"a.ini", b"sub/d.ini", b"a*b.ini", b"q?x.ini", b"b\\c.ini", b"\x01c.ini", b"\xc3\xa9.ini", b"\xff.ini", b"...",
        b"x/y?z/w.ini",
    ];
    let mut records: Vec<Vec<u8>> =
        names.iter().map(|name| record(seal(ustar_header(name, b'0', name.len())), name)).collect();
    records.push(record(seal(ustar_header(b"empty/", b'5', 0)), b""));
    tar(&records)
}

/// Each `phar://` path reads and stats as php's wrapper reads and stats it: one or more
/// trailing slashes, `.` segments, `..` segments (and any segment of two or more dots) and
/// repeated slashes fold, never above the root; the root (no path, `/`, `sub/..`) is a
/// directory that does not read; a path with no `/` after its first segment is kept, so
/// `//a.ini` reads `a.ini` but does not stat and `///a.ini` neither; an open refuses `*`, `\`,
/// a control byte and invalid UTF-8 and ends the name at `?`, while `url_stat` finds those
/// names as they are.
#[test]
pub(super) fn phar_paths_name_entries_as_php_does() {
    let _policy = RequireHashGuard::relaxed();
    let dir = std::env::temp_dir().join(format!("elephc_phar_entry_paths_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("p.tar");
    std::fs::write(&path, names_tar()).unwrap();
    let cases: [(&[u8], Option<&[u8]>, usize); 36] = [
        (&b"/a.ini/"[..], Some(&b"a.ini"[..]), URL_STAT_FILE),
        (&b"/a.ini//"[..], Some(&b"a.ini"[..]), URL_STAT_FILE),
        (&b"/sub/"[..], None, URL_STAT_DIRECTORY),
        (&b"/empty/"[..], None, URL_STAT_DIRECTORY),
        (&b"/"[..], None, URL_STAT_DIRECTORY),
        (&b""[..], None, URL_STAT_DIRECTORY),
        (&b"/sub/.."[..], None, URL_STAT_DIRECTORY),
        (&b"/.."[..], None, URL_STAT_DIRECTORY),
        (&b"//a.ini"[..], Some(&b"a.ini"[..]), URL_STAT_MISSING),
        (&b"/./a.ini"[..], Some(&b"a.ini"[..]), URL_STAT_FILE),
        (&b"/sub/../a.ini"[..], Some(&b"a.ini"[..]), URL_STAT_FILE),
        (&b"/../a.ini"[..], Some(&b"a.ini"[..]), URL_STAT_FILE),
        (&b"/sub/./d.ini"[..], Some(&b"sub/d.ini"[..]), URL_STAT_FILE),
        (&b"/.../a.ini"[..], Some(&b"a.ini"[..]), URL_STAT_FILE),
        (&b"/sub/.../d.ini"[..], None, URL_STAT_MISSING),
        (&b"/a.ini/."[..], Some(&b"a.ini"[..]), URL_STAT_FILE),
        (&b"/a.ini/x/.."[..], Some(&b"a.ini"[..]), URL_STAT_FILE),
        (&b"/sub//d.ini"[..], Some(&b"sub/d.ini"[..]), URL_STAT_FILE),
        (&b"/a*b.ini"[..], None, URL_STAT_FILE),
        (&b"/q?x.ini"[..], None, URL_STAT_FILE),
        (&b"/a.ini?x=1"[..], Some(&b"a.ini"[..]), URL_STAT_MISSING),
        (&b"/b\\c.ini"[..], None, URL_STAT_FILE),
        (&b"/\x01c.ini"[..], None, URL_STAT_FILE),
        (&b"/\xc3\xa9.ini"[..], Some(&b"\xc3\xa9.ini"[..]), URL_STAT_FILE),
        (&b"/\xff.ini"[..], None, URL_STAT_FILE),
        (&b"/sub/d.ini/"[..], Some(&b"sub/d.ini"[..]), URL_STAT_FILE),
        (&b"/..."[..], Some(&b"..."[..]), URL_STAT_FILE),
        (&b"/x/y?z/w.ini"[..], None, URL_STAT_FILE),
        (&b"/sub/d.ini?"[..], Some(&b"sub/d.ini"[..]), URL_STAT_MISSING),
        (&b"/?a.ini"[..], None, URL_STAT_MISSING),
        (&b"/a.ini/?"[..], None, URL_STAT_MISSING),
        (&b"//sub/d.ini"[..], Some(&b"sub/d.ini"[..]), URL_STAT_FILE),
        (&b"///a.ini"[..], None, URL_STAT_MISSING),
        (&b"/sub/d.ini/.."[..], None, URL_STAT_DIRECTORY),
        (&b"/./"[..], None, URL_STAT_DIRECTORY),
        (&b"/a.ini/../sub/d.ini"[..], Some(&b"sub/d.ini"[..]), URL_STAT_FILE),
    ];
    let mut failed = Vec::new();
    for (suffix, expected_read, expected_stat) in cases {
        let url = [format!("phar://{}", path.display()).as_bytes(), suffix].concat();
        let read = extract_url_bytes(&url);
        let stat = url_stat_kind(&url);
        if read.as_deref() != expected_read || stat != expected_stat {
            failed.push((String::from_utf8_lossy(suffix).into_owned(), read, stat));
        }
    }
    std::fs::remove_file(&path).ok();
    std::fs::remove_dir(&dir).ok();
    assert!(failed.is_empty(), "paths not named as php names them (suffix, read, stat): {failed:?}");
}

/// Writes and unlinks through `phar://` fold and check the entry name as php does: `sub/../n.txt`
/// and `m.txt/` write `n.txt` and `m.txt`, `//x.txt` writes `x.txt`, `s*t.txt` is refused, and
/// unlinking `sub/./../n.txt` or `a.ini/` removes `n.txt` and `a.ini`.
#[test]
pub(super) fn phar_url_writes_fold_and_check_entry_names_as_php_does() {
    let _policy = RequireHashGuard::relaxed();
    let dir = std::env::temp_dir().join(format!("elephc_phar_entry_writes_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("c.phar");
    std::fs::write(&path, build_native_phar(&[("a.ini", b"a=1\n"), ("sub/d.ini", b"d=1\n")])).unwrap();
    let url = |entry: &str| format!("phar://{}/{entry}", path.display()).into_bytes();
    let read = |entry: &str| extract_url_bytes(&url(entry));
    assert_eq!(put_url_bytes(&url("sub/../n.txt"), b"N"), Some(1));
    assert_eq!(read("n.txt").as_deref(), Some(&b"N"[..]));
    assert_eq!(put_url_bytes(&url("m.txt/"), b"M"), Some(1));
    assert_eq!(read("m.txt").as_deref(), Some(&b"M"[..]));
    assert_eq!(put_url_bytes(&url("/x.txt"), b"X"), Some(1));
    assert_eq!(read("x.txt").as_deref(), Some(&b"X"[..]));
    assert_eq!(put_url_bytes(&url("s*t.txt"), b"S"), None);
    assert_eq!(delete_url_bytes(&url("sub/./../n.txt")), Some(()));
    assert_eq!(read("n.txt"), None);
    assert_eq!(delete_url_bytes(&url("a.ini/")), Some(()));
    assert_eq!(read("a.ini"), None);
    assert_eq!(read("sub/d.ini").as_deref(), Some(&b"d=1\n"[..]));
    std::fs::remove_file(&path).ok();
    std::fs::remove_dir(&dir).ok();
}
