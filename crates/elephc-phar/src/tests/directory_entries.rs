//! Purpose:
//! Regression tests for ZIP and native PHAR directory records, which the archive model stores
//! with their trailing `/` and php keys without it: `delete()` and `offsetUnset()` remove them,
//! writes onto them are refused, and a ZIP bzip2 record still lists.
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

/// php 8.5.10 refuses a `phar://` write onto a directory record, named with or without its
/// `/`, and leaves the archive as it was. elephc folded the name to the key, found no stored
/// entry of that name, and added a file beside the directory.
#[test]
pub(super) fn writes_onto_a_directory_are_refused() {
    let _policy = RequireHashGuard::relaxed();
    for (file, bytes, dir) in archives_with_a_directory() {
        let path = temp_file("write", file);
        std::fs::write(&path, &bytes).unwrap();
        let archive = path.to_string_lossy().into_owned();
        for name in [dir.to_owned(), format!("{dir}/")] {
            let url = format!("phar://{archive}/{name}");
            assert_eq!(put_url_bytes(url.as_bytes(), b"X"), None, "{file} {name}");
            assert_eq!(std::fs::read(&path).unwrap(), bytes, "{file} {name}: the archive must stay as it was");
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
