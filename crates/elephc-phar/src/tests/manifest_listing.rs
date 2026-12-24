//! Purpose:
//! Regression tests for what php 8.5.10 answers from an archive's manifest without reading
//! entry contents: the listed names, the stub and the global metadata, when an entry's payload
//! does not read, and which record of a repeated native name it keeps.
//!
//! Called from:
//! - `cargo test -p elephc-phar` through Rust's test harness.
//!
//! Key details:
//! - Every expectation was checked against php 8.5.10 (`new Phar` / `new PharData`, `count()`,
//!   iteration, `getStub()` and `phar://` reads on the same archive bytes).
//! - Archives are written under the system temp directory with a per-process name and removed
//!   after each case.

use super::native_loader::NativeLayout;
use super::*;

/// Returns the names [`entry_names_bytes`] lists for the archive at `path`, or `None` when it
/// lists nothing because the archive does not load.
pub(super) fn listed(path: &std::path::Path) -> Option<Vec<String>> {
    let packed = entry_names_bytes(path.to_string_lossy().as_bytes())?;
    let mut names = Vec::new();
    let mut rest = packed.as_slice();
    while !rest.is_empty() {
        let len = u64::from_le_bytes(rest[..8].try_into().unwrap()) as usize;
        names.push(String::from_utf8_lossy(&rest[8..8 + len]).into_owned());
        rest = &rest[8 + len..];
    }
    Some(names)
}

/// A stored zip of `a.ini` and `b.ini` whose `b.ini` payload is written two bytes short, the
/// central directory moved up to follow it.
fn zip_with_short_payload() -> Vec<u8> {
    let mut zip = build_zip(&[("a.ini", b"k=from-zip\n", false), ("b.ini", b"j=2\n", false)]);
    let eocd = zip.len() - 22;
    let central = u32::from_le_bytes(zip[eocd + 16..eocd + 20].try_into().unwrap()) as usize;
    zip.drain(central - 2..central);
    let eocd = zip.len() - 22;
    zip[eocd + 16..eocd + 20].copy_from_slice(&((central - 2) as u32).to_le_bytes());
    zip
}

/// php 8.5.10 lists an entry whose payload does not read (a native one past the end of the
/// file or flagged gzip over bytes that are not, a zip one written short), keeps the stub and
/// the global metadata, and fails only that entry's read. elephc's listing, stub and metadata
/// decoded every payload, so such an archive opened with no entries and the default stub.
#[test]
pub(super) fn entries_whose_payload_does_not_read_are_still_listed() {
    let _policy = RequireHashGuard::relaxed();
    let past_end = NativeLayout { truncate: 35, signed: true, ..NativeLayout::with(&[(b"b.ini", &[b'j'; 40], 40)]) }.bytes();
    let not_gzip = build_native_phar_with_flags(&[
        ("a.ini", b"k=from-phar\n", 12, PHAR_FILE_MODE_0644),
        ("b.ini", b"notgzip", 7, PHAR_FILE_MODE_0644 | PHAR_FLAG_GZIP),
    ]);
    for (file, bytes, stub) in [
        ("past_end.phar", past_end, Some(&b"<?php __HALT_COMPILER(); ?>\r\n"[..])),
        ("not_gzip.phar", not_gzip, Some(&b"<?php __HALT_COMPILER(); ?>\r\n"[..])),
        ("short.zip", zip_with_short_payload(), None),
    ] {
        let path = std::env::temp_dir().join(format!("elephc_phar_listing_{}_{file}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        let archive = path.to_string_lossy().into_owned();
        assert_eq!(listed(&path), Some(vec!["a.ini".to_owned(), "b.ini".to_owned()]), "{file}");
        if let Some(stub) = stub {
            assert_eq!(get_stub_bytes(archive.as_bytes()).as_deref(), Some(stub), "{file}");
        }
        assert_eq!(get_metadata_bytes(archive.as_bytes()), Some(Vec::new()), "{file}");
        assert!(extract_url_bytes(format!("phar://{archive}/a.ini").as_bytes()).is_some(), "{file}");
        assert_eq!(extract_url_bytes(format!("phar://{archive}/b.ini").as_bytes()).is_some(), file == "past_end.phar", "{file}");
        std::fs::remove_file(&path).unwrap();
    }
}

/// php 8.5.10 keeps the first record of a name a native manifest repeats: `count()` is 1, the
/// name lists once and reads the first contents, and adding an entry rewrites only that record
/// (`count()` 2 afterwards). elephc listed and rewrote both records.
#[test]
pub(super) fn a_repeated_native_name_keeps_its_first_record() {
    let _policy = RequireHashGuard::relaxed();
    let path = std::env::temp_dir().join(format!("elephc_phar_listing_{}_twice.phar", std::process::id()));
    std::fs::write(&path, build_native_phar(&[("a.ini", b"first\n"), ("a.ini", b"second\n")])).unwrap();
    let archive = path.to_string_lossy().into_owned();
    let a = format!("phar://{archive}/a.ini");
    assert_eq!(listed(&path), Some(vec!["a.ini".to_owned()]));
    assert_eq!(extract_url_bytes(a.as_bytes()).as_deref(), Some(&b"first\n"[..]));
    assert_eq!(put_url_bytes(format!("phar://{archive}/c.ini").as_bytes(), b"c=1\n"), Some(4));
    assert_eq!(listed(&path), Some(vec!["a.ini".to_owned(), "c.ini".to_owned()]));
    assert_eq!(extract_url_bytes(a.as_bytes()).as_deref(), Some(&b"first\n"[..]));
    std::fs::remove_file(&path).unwrap();
}

/// php 8.5.10 keys a directory record without its trailing `/` in every public surface:
/// iteration, `count()`, `offsetExists()` and `phar://` lookups all use `dir`, never `dir/`.
/// elephc's `entry_names_bytes` listed the raw stored name (`dir/`), so the PHP iteration
/// list held a name no other API would find. The listing now uses the same key every other
/// lookup uses.
#[test]
pub(super) fn directory_entries_are_listed_without_their_trailing_slash() {
    let _policy = RequireHashGuard::relaxed();
    // A native API 1.1.1 phar holding `a.ini` and the directory record `dir/`.
    let native = NativeLayout::with(&[(b"dir/", b"", 0)]).bytes();
    // A stored zip holding `a.ini` and the directory record `empty/`.
    let zip = build_zip(&[("a.ini", b"k=from-zip\n", false), ("empty/", b"", false)]);
    for (file, bytes, dir) in [("dirs.phar", native, "dir"), ("dirs.zip", zip, "empty")] {
        let path = std::env::temp_dir().join(format!(
            "elephc_phar_listing_{}_{file}",
            std::process::id()
        ));
        std::fs::write(&path, &bytes).unwrap();
        // The directory lists under its key, without the trailing `/` php drops.
        assert_eq!(
            listed(&path),
            Some(vec!["a.ini".to_owned(), dir.to_owned()]),
            "{file}"
        );
        // The same key the listing reports is the one `has_entry` and `url_stat` find.
        let archive = path.to_string_lossy().into_owned();
        assert!(has_entry(archive.as_bytes(), dir.as_bytes()), "{file}");
        assert_eq!(
            url_stat_kind(format!("phar://{archive}/{dir}").as_bytes()),
            URL_STAT_DIRECTORY,
            "{file}"
        );
        std::fs::remove_file(&path).unwrap();
    }
}
