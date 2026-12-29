//! Purpose:
//! Regression tests for directory records, which the zip and native archive model stores with
//! their trailing `/` and php keys without it: `delete()` and `offsetUnset()` remove them,
//! writes and write-mode opens onto a zip, native or tar one are refused while a file record
//! php keeps over a later directory of its name stays writable, a ZIP bzip2 record lists, a
//! directory's metadata is kept under its key, and `PharFileInfo` refuses directories.
//!
//! Called from:
//! - `cargo test -p elephc-phar` through Rust's test harness.
//!
//! Key details:
//! - The deletes and writes were checked against php 8.5.10 on archives php wrote with
//!   `addEmptyDir()`. php rewrites a ZIP after deleting its directory into one it cannot reopen,
//!   so only the deleted directory is asserted there. No local php has bz2, so the bzip2 case
//!   follows php's zip loader, which keeps a method 12 record when bz2 is available.

use super::manifest_listing::listed;
use super::native_loader::NativeLayout;
use super::tar_loader::{record, seal, tar, ustar_header};
use super::*;

/// Sends one entry-op request (`op`, the archive path, the name) and returns its answer.
fn op(op: u8, archive: &str, name: &[u8]) -> Vec<u8> {
    let mut request = vec![op];
    request.extend_from_slice(archive.as_bytes());
    request.push(0);
    request.extend_from_slice(name);
    entry_op(&request)
}

/// The two archives with a directory: a native API 1.1.1 phar holding `a.ini` and `dir/`, and
/// a stored zip holding `a.ini` and `empty/`, each with the key php gives its directory.
fn archives_with_a_directory() -> [(&'static str, Vec<u8>, &'static str); 2] {
    [
        ("dirs.phar", NativeLayout::with(&[(b"dir/", b"", 0)]).bytes(), "dir"),
        ("dirs.zip", build_zip(&[("a.ini", b"k=from-zip\n", false), ("empty/", b"", false)]), "empty"),
    ]
}

/// Returns a temp path for `file`, distinct per process and per test (`test`), as the tests
/// run in parallel.
fn temp_file(test: &str, file: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("elephc_phar_dirs_{}_{test}_{file}", std::process::id()))
}

/// php 8.5.10's `delete("dir")` and `offsetUnset("dir")` remove a directory record, keyed
/// without its `/`. elephc found the key, then removed nothing, as the stored name keeps the
/// `/`, and answered success with the directory still there.
#[test]
pub(super) fn directory_records_are_deleted_by_their_key() {
    let _policy = RequireHashGuard::relaxed();
    for (file, bytes, dir) in archives_with_a_directory() {
        for request in [b'd', b'u'] {
            let path = temp_file("delete", file);
            std::fs::write(&path, &bytes).unwrap();
            let archive = path.to_string_lossy().into_owned();
            assert_eq!(op(request, &archive, dir.as_bytes()), b".", "{file} {}", request as char);
            assert_eq!(listed(&path), Some(vec!["a.ini".to_owned()]), "{file} {}", request as char);
            let dir_url = format!("phar://{archive}/{dir}");
            assert_eq!(url_stat_kind(dir_url.as_bytes()), URL_STAT_MISSING, "{file} {}", request as char);
            std::fs::remove_file(&path).unwrap();
        }
    }
}

/// Opens a write stream on the literal target `archive`/`entry` and on the runtime `url`, as
/// `fopen("phar://...", "w")` does, and returns both descriptors (`usize::MAX` when refused).
/// A descriptor that opened is finalized, which releases its slot.
fn write_opens(archive: &str, entry: &str, url: &str) -> [usize; 2] {
    // SAFETY: each pointer comes from a live byte slice of the paired length.
    let opened = unsafe {
        [
            elephc_phar_stream_open_entry(archive.as_ptr(), archive.len(), entry.as_ptr(), entry.len()),
            elephc_phar_stream_open_url(url.as_ptr(), url.len()),
        ]
    };
    for fd in opened.into_iter().filter(|&fd| fd != usize::MAX) {
        elephc_phar_stream_finalize(fd);
    }
    opened
}

/// php 8.5.10 refuses a `phar://` write onto a directory record, named with or without its
/// `/`, and leaves the archive as it was; `fopen()` in a write mode fails there too. elephc
/// folded the name to the key, found no stored zip or native entry of that name, and added a
/// file beside the directory; a tar directory, which the parsed entry list leaves out, became
/// a file; and a write-mode open succeeded, failing only at `fclose()`.
#[test]
pub(super) fn writes_onto_a_directory_are_refused() {
    let _policy = RequireHashGuard::relaxed();
    let with_tar = archives_with_a_directory().into_iter().chain([(
        "dirs.tar",
        tar(&[
            record(seal(ustar_header(b"a.ini", b'0', 4)), b"k=1\n"),
            record(seal(ustar_header(b"empty/", b'5', 0)), b""),
        ]),
        "empty",
    )]);
    for (file, bytes, dir) in with_tar {
        let path = temp_file("write", file);
        std::fs::write(&path, &bytes).unwrap();
        let archive = path.to_string_lossy().into_owned();
        for name in [dir.to_owned(), format!("{dir}/")] {
            let url = format!("phar://{archive}/{name}");
            assert_eq!(put_url_bytes(url.as_bytes(), b"X"), None, "{file} {name}");
            assert_eq!(write_opens(&archive, dir, &url), [usize::MAX; 2], "{file} {name}: the open must fail");
            assert_eq!(std::fs::read(&path).unwrap(), bytes, "{file} {name}: the archive must stay as it was");
        }
        std::fs::remove_file(&path).unwrap();
    }
}

/// php 8.5.10's zip loader keeps the first record of a key, so a file `a.ini` followed by a
/// directory `a.ini/` loads as the file, and a stream write or `offsetSet()` of `a.ini`
/// replaces it; with the directory first, the write is refused. elephc refused the write
/// whenever any directory record had that key.
#[test]
pub(super) fn a_zip_file_record_stays_writable_over_a_later_directory_of_its_name() {
    let _policy = RequireHashGuard::relaxed();
    let file_first = build_zip(&[("a.ini", b"old", false), ("a.ini/", b"", false)]);
    let dir_first = build_zip(&[("a.ini/", b"", false), ("a.ini", b"old", false)]);
    for (file, bytes, writable) in [("file_first.zip", file_first, true), ("dir_first.zip", dir_first, false)] {
        let path = temp_file("first", file);
        std::fs::write(&path, &bytes).unwrap();
        let archive = path.to_string_lossy().into_owned();
        let url = format!("phar://{archive}/a.ini");
        assert_eq!(put_url_bytes(url.as_bytes(), b"X"), writable.then_some(1), "{file}");
        if writable {
            assert_eq!(extract_url_bytes(url.as_bytes()).as_deref(), Some(&b"X"[..]), "{file}");
            let mut request = b"s".to_vec();
            request.extend_from_slice(archive.as_bytes());
            request.extend_from_slice(b"\0a.ini\0Y");
            assert_eq!(entry_op(&request), b".a.ini", "{file}: offsetSet answers the stored name");
            assert_eq!(extract_url_bytes(url.as_bytes()).as_deref(), Some(&b"Y"[..]), "{file}: offsetSet");
        } else {
            assert_eq!(std::fs::read(&path).unwrap(), bytes, "{file}: the archive must stay as it was");
        }
        std::fs::remove_file(&path).unwrap();
    }
}

/// php's zip loader keeps a bzip2 (method 12) record, which elephc does not decode (#2969), so
/// the archive lists both entries and only that record's read fails. elephc's listing refused
/// the archive, as no compression it writes names method 12, and the archive opened empty.
#[test]
pub(super) fn a_zip_bzip2_record_is_listed() {
    let _policy = RequireHashGuard::relaxed();
    let mut zip = build_zip(&[("a.ini", b"k=from-zip\n", false), ("b.ini", b"Z", false)]);
    let local = find_subslice(&zip[4..], b"PK\x03\x04").unwrap() + 4;
    zip[local + 8..local + 10].copy_from_slice(&ZIP_METHOD_BZIP2.to_le_bytes());
    let central = find_subslice(&zip, b"PK\x01\x02").unwrap();
    let central = find_subslice(&zip[central + 4..], b"PK\x01\x02").unwrap() + central + 4;
    zip[central + 10..central + 12].copy_from_slice(&ZIP_METHOD_BZIP2.to_le_bytes());
    let path = temp_file("bzip2", "bzip2.zip");
    std::fs::write(&path, &zip).unwrap();
    let archive = path.to_string_lossy().into_owned();
    assert!(archive_is_valid(archive.as_bytes(), true));
    assert_eq!(listed(&path), Some(vec!["a.ini".to_owned(), "b.ini".to_owned()]));
    assert_eq!(extract_url_bytes(format!("phar://{archive}/a.ini").as_bytes()).as_deref(), Some(&b"k=from-zip\n"[..]));
    assert_eq!(extract_url_bytes(format!("phar://{archive}/b.ini").as_bytes()), None);
    std::fs::remove_file(&path).unwrap();
}

/// A runtime write-mode `fopen()` of a name php 8.5.10 refuses (`s*t.txt`) fails, as its
/// literal form does; elephc opened a stream whose write failed only at `fclose()`.
#[test]
pub(super) fn a_runtime_write_open_of_a_name_php_refuses_fails() {
    let _policy = RequireHashGuard::relaxed();
    let path = temp_file("refused_name", "names.phar");
    std::fs::write(&path, NativeLayout::default().bytes()).unwrap();
    let archive = path.to_string_lossy().into_owned();
    let refused = format!("phar://{archive}/s*t.txt");
    // SAFETY: the pointer comes from a live byte slice of the paired length.
    assert_eq!(unsafe { elephc_phar_stream_open_url(refused.as_ptr(), refused.len()) }, usize::MAX);
    let accepted = format!("phar://{archive}/b.ini");
    assert_ne!(write_opens(&archive, "b.ini", &accepted), [usize::MAX; 2]);
    std::fs::remove_file(&path).unwrap();
}

/// php 8.5.10 keeps a zip or native directory's metadata under its key: `setMetadata()` on
/// `$archive["dir"]` persists and a fresh `getMetadata()` reads it, and the directory stays a
/// directory. elephc looked the record up by its stored name, which keeps the `/`, so nothing
/// was read or written.
#[test]
pub(super) fn directory_metadata_is_kept_under_its_key() {
    let _policy = RequireHashGuard::relaxed();
    for (file, bytes, dir) in archives_with_a_directory() {
        let path = temp_file("metadata", file);
        std::fs::write(&path, &bytes).unwrap();
        let archive = path.to_string_lossy().into_owned();
        let url = format!("phar://{archive}/{dir}");
        assert_eq!(get_file_metadata_url(url.as_bytes()), Some(Vec::new()), "{file}");
        assert_eq!(set_file_metadata_url(url.as_bytes(), b"i:1;"), Some(()), "{file}");
        assert_eq!(get_file_metadata_url(url.as_bytes()), Some(b"i:1;".to_vec()), "{file}");
        assert_eq!(url_stat_kind(url.as_bytes()), URL_STAT_DIRECTORY, "{file}: the directory must stay one");
        assert!(has_entry(archive.as_bytes(), dir.as_bytes()), "{file}");
        assert_eq!(set_file_metadata_url(url.as_bytes(), b""), Some(()), "{file}");
        assert_eq!(get_file_metadata_url(url.as_bytes()), Some(Vec::new()), "{file}");
        std::fs::remove_file(&path).unwrap();
    }
}

/// php 8.5.10's `PharFileInfo` refuses a directory: `getContent()` of a directory record or a
/// temporary directory throws `BadMethodCallException` naming it and the archive, and
/// `setMetadata()` / `delMetadata()` of a temporary directory throw, while a directory
/// record's metadata is written. elephc read a directory as a failed file read and wrote a
/// temporary directory's metadata into nothing.
#[test]
pub(super) fn file_info_refuses_directories_as_php_does() {
    let _policy = RequireHashGuard::relaxed();
    let native = NativeLayout::with(&[(b"dir/", b"", 0), (b"sub/d.ini", b"d=1\n", 4)]).bytes();
    let zip = build_zip(&[("a.ini", b"k=1\n", false), ("empty/", b"", false), ("sub/d.ini", b"d=1\n", false)]);
    for (file, bytes, dir) in [("info.phar", native, "dir"), ("info.zip", zip, "empty")] {
        let path = temp_file("info", file);
        std::fs::write(&path, &bytes).unwrap();
        let archive = path.to_string_lossy().into_owned();
        let url = |name: &str| format!("phar://{archive}/{name}");
        let content = |name: &str| op(b'c', &url(name), b"");
        let refused = |name: &str| {
            format!("!Bphar error: Cannot retrieve contents, \"{name}\" in phar \"{archive}\" is a directory").into_bytes()
        };
        assert_eq!(content(dir), refused(dir), "{file}");
        assert_eq!(content("sub"), refused("sub"), "{file}");
        assert_eq!(content("a.ini"), b".", "{file}");
        assert_eq!(content("missing"), b".", "{file}");
        for verb in ["set", "delete"] {
            let temporary = format!(
                "!BPhar entry is a temporary directory (not an actual entry in the archive), cannot {verb} metadata"
            );
            assert_eq!(op(b'm', &url("sub"), verb.as_bytes()), temporary.into_bytes(), "{file} {verb}");
            assert_eq!(op(b'm', &url(dir), verb.as_bytes()), b".", "{file} {verb}");
            assert_eq!(op(b'm', &url("a.ini"), verb.as_bytes()), b".", "{file} {verb}");
        }
        std::fs::remove_file(&path).unwrap();
    }
}

/// php 8.5.10's native loader keys a directory record named `/` (API 1.1.1) as the empty name,
/// so `delete("")` and `offsetUnset("")` remove it and a reopen holds only `a.ini`, while the
/// zip loader keeps such a name as `/`. elephc keyed the parsed native entry `/`, missed it,
/// and answered success with the directory written back.
#[test]
pub(super) fn a_native_directory_named_slash_is_deleted_by_the_empty_key() {
    let _policy = RequireHashGuard::relaxed();
    let bytes = NativeLayout::with(&[(b"/", b"", 0)]).bytes();
    for request in [b'd', b'u'] {
        let path = temp_file("slash", "slash.phar");
        std::fs::write(&path, &bytes).unwrap();
        let archive = path.to_string_lossy().into_owned();
        assert!(has_entry(archive.as_bytes(), b""), "{}", request as char);
        assert!(!has_entry(archive.as_bytes(), b"/"), "{}", request as char);
        assert_eq!(op(request, &archive, b""), b".", "{}", request as char);
        assert!(!has_entry(archive.as_bytes(), b""), "{}: the directory must be gone", request as char);
        assert_eq!(listed(&path), Some(vec!["a.ini".to_owned()]), "{}", request as char);
        std::fs::remove_file(&path).unwrap();
    }
}
