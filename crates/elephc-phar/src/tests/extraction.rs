//! Purpose:
//! Tests extraction and entry listing across supported PHAR container families.
//!
//! Called from:
//! - `cargo test -p elephc-phar` through Rust's test harness.
//!
//! Key details:
//! - Native PHAR, tar, stored ZIP, and deflated ZIP fixtures share canonical expectations.

use super::*;

/// Verifies native PHAR manifest extraction.
#[test]
pub(super) fn extracts_native_phar_entry() {
    let archive = build_native_phar(&[("a.txt", b"alpha"), ("dir/b.txt", b"bravo")]);
    assert_eq!(
        extract_entry_bytes(&archive, b"dir/b.txt").as_deref(),
        Some(&b"bravo"[..])
    );
}

/// Verifies tar container extraction.
#[test]
pub(super) fn extracts_tar_entry() {
    let archive = build_tar(&[("a.txt", b"alpha"), ("dir/b.txt", b"bravo")]);
    assert_eq!(
        extract_entry_bytes(&archive, b"dir/b.txt").as_deref(),
        Some(&b"bravo"[..])
    );
}

/// Verifies ZIP store and deflate extraction.
#[test]
pub(super) fn extracts_zip_entries() {
    let archive = build_zip(&[
        ("plain.txt", b"stored", false),
        ("deflated.txt", b"deflated payload", true),
    ]);
    assert_eq!(
        extract_entry_bytes(&archive, b"plain.txt").as_deref(),
        Some(&b"stored"[..])
    );
    assert_eq!(
        extract_entry_bytes(&archive, b"deflated.txt").as_deref(),
        Some(&b"deflated payload"[..])
    );
}

/// Verifies the `phar://` scheme matches without regard to ASCII case, as php's
/// `phar_parse_url()` does, and that an entry URL spelled that way extracts.
#[test]
pub(super) fn phar_scheme_matches_without_regard_to_case() {
    assert_eq!(strip_phar_scheme(b"phar://a.tar/x"), Some(&b"a.tar/x"[..]));
    assert_eq!(strip_phar_scheme(b"PHAR://a.tar/x"), Some(&b"a.tar/x"[..]));
    assert_eq!(strip_phar_scheme(b"Phar://"), Some(&b""[..]));
    assert_eq!(strip_phar_scheme(b"phar:/a.tar"), None);
    assert_eq!(strip_phar_scheme(b"phar"), None);
    assert_eq!(strip_phar_scheme(b"file://a.tar"), None);
    let path = std::env::temp_dir().join(format!("elephc_phar_scheme_case_{}.tar", std::process::id()));
    std::fs::write(&path, build_tar(&[("a.ini", b"a=1\n")])).unwrap();
    let url = format!("PHAR://{}/a.ini", path.display());
    let extracted = extract_url_bytes(url.as_bytes());
    let _ = std::fs::remove_file(&path);
    assert_eq!(extracted.as_deref(), Some(&b"a=1\n"[..]));
}

/// Verifies `url_stat_kind` answers as php's phar `url_stat` does: an entry is a file, an
/// explicit directory record (a tar type `5` record, a zip `dir/` entry) or a path some entry
/// lies under is a directory, and a name that only shares a prefix, a missing archive or
/// another scheme finds nothing.
#[test]
pub(super) fn url_stat_finds_entries_and_directories_as_php_does() {
    let _policy = RequireHashGuard::relaxed();
    let base = std::env::temp_dir().join(format!("elephc_phar_url_stat_{}", std::process::id()));
    let tar_path = base.with_extension("tar");
    let zip_path = base.with_extension("zip");
    std::fs::write(
        &tar_path,
        build_tar_typed(&[("a.ini", b"a=1\n", b'0'), ("sub/d.ini", b"d=1\n", b'0'), ("empty/", b"", b'5')]),
    )
    .unwrap();
    std::fs::write(&zip_path, build_zip(&[("sub/d.ini", b"d=1\n", false), ("empty/", b"", false)])).unwrap();
    let stat = |archive: &std::path::Path, entry: &str| {
        url_stat_kind(format!("phar://{}/{entry}", archive.display()).as_bytes())
    };
    let tar = [
        ("a.ini", URL_STAT_FILE),
        ("sub/d.ini", URL_STAT_FILE),
        ("sub", URL_STAT_DIRECTORY),
        ("empty", URL_STAT_DIRECTORY),
        ("su", URL_STAT_MISSING),
        ("missing.ini", URL_STAT_MISSING),
    ];
    let zip = [
        ("sub/d.ini", URL_STAT_FILE),
        ("sub", URL_STAT_DIRECTORY),
        ("empty", URL_STAT_DIRECTORY),
        ("a.ini", URL_STAT_MISSING),
    ];
    let tar_found: Vec<_> = tar.iter().map(|&(entry, _)| (entry, stat(&tar_path, entry))).collect();
    let zip_found: Vec<_> = zip.iter().map(|&(entry, _)| (entry, stat(&zip_path, entry))).collect();
    let missing_archive = stat(&base.with_extension("gone.tar"), "a.ini");
    let other_scheme = url_stat_kind(format!("file://{}/a.ini", tar_path.display()).as_bytes());
    std::fs::remove_file(&tar_path).ok();
    std::fs::remove_file(&zip_path).ok();
    assert_eq!(tar_found, tar.to_vec());
    assert_eq!(zip_found, zip.to_vec());
    assert_eq!((missing_archive, other_scheme), (URL_STAT_MISSING, URL_STAT_MISSING));
}

/// Returns the central-directory offset and the local-header offset of the ZIP entry `name`.
fn zip_record_offsets(archive: &[u8], name: &str) -> (usize, usize) {
    let mut p = 0;
    while let Some(found) = archive[p..].windows(4).position(|window| window == b"PK\x01\x02") {
        let central = p + found;
        let name_len = u16::from_le_bytes([archive[central + 28], archive[central + 29]]) as usize;
        if &archive[central + 46..central + 46 + name_len] == name.as_bytes() {
            let local = u32::from_le_bytes(archive[central + 42..central + 46].try_into().unwrap()) as usize;
            return (central, local);
        }
        p = central + 4;
    }
    panic!("no zip entry {name}");
}

/// Verifies a ZIP archive loads as php's zip loader loads it: an entry with a compression
/// method php does not accept refuses the whole archive, for extraction and `url_stat` alike,
/// while an entry whose deflate stream is corrupt is still found by `url_stat` and only its
/// own extraction fails.
#[test]
pub(super) fn zip_archives_load_as_php_loads_them() {
    let _policy = RequireHashGuard::relaxed();
    let base = std::env::temp_dir().join(format!("elephc_phar_zip_load_{}", std::process::id()));
    let refused_path = base.with_extension("refused.zip");
    let corrupt_path = base.with_extension("corrupt.zip");
    let mut refused = build_zip(&[("a.ini", b"x=1\n", false), ("b.bin", b"zzzz", false)]);
    let (central, local) = zip_record_offsets(&refused, "b.bin");
    refused[central + 10..central + 12].copy_from_slice(&99u16.to_le_bytes());
    refused[local + 8..local + 10].copy_from_slice(&99u16.to_le_bytes());
    let mut corrupt = build_zip(&[("a.ini", b"x=1\n", false), ("c.ini", &b"x=2\n".repeat(20), true)]);
    let (_, local) = zip_record_offsets(&corrupt, "c.ini");
    let payload = local + 30 + "c.ini".len();
    for byte in &mut corrupt[payload..payload + 6] {
        *byte ^= 0xff;
    }
    std::fs::write(&refused_path, &refused).unwrap();
    std::fs::write(&corrupt_path, &corrupt).unwrap();
    let url = |archive: &std::path::Path, entry: &str| format!("phar://{}/{entry}", archive.display());
    let refused_read = extract_url_bytes(url(&refused_path, "a.ini").as_bytes());
    let refused_stat = url_stat_kind(url(&refused_path, "a.ini").as_bytes());
    let corrupt_read = extract_url_bytes(url(&corrupt_path, "c.ini").as_bytes());
    let corrupt_stat = url_stat_kind(url(&corrupt_path, "c.ini").as_bytes());
    let sibling_read = extract_url_bytes(url(&corrupt_path, "a.ini").as_bytes());
    std::fs::remove_file(&refused_path).ok();
    std::fs::remove_file(&corrupt_path).ok();
    assert_eq!((refused_read, refused_stat), (None, URL_STAT_MISSING));
    assert_eq!((corrupt_read, corrupt_stat), (None, URL_STAT_FILE));
    assert_eq!(sibling_read.as_deref(), Some(&b"x=1\n"[..]));
}

/// Verifies the other refusals of php's zip loader (php 8.5.10), each checked against php: an
/// empty entry name, a file entry whose local header is past the end or names another length,
/// an extra field php's walk does not accept, an end record that does not end the archive,
/// names another disk or two entry counts. Each refuses the whole archive for extraction and
/// `url_stat` alike, while extra fields php accepts (an extended timestamp, a `nu` field with a
/// symlink name) load.
#[test]
pub(super) fn zip_archives_php_refuses_at_load_are_refused() {
    let _policy = RequireHashGuard::relaxed();
    let with_extra = |extra: &[u8]| build_zip_with_extras(&[("a.ini", b"x=1\n", false, b""), ("b.bin", b"bin", false, extra)]);
    let base = || build_zip(&[("a.ini", b"x=1\n", false), ("b.bin", b"bin", false)]);
    let eocd = |archive: &[u8]| archive.windows(4).rposition(|window| window == b"PK\x05\x06").unwrap();
    let mut nu_with_link = b"nu".to_vec();
    nu_with_link.extend_from_slice(&20u16.to_le_bytes());
    nu_with_link.extend_from_slice(&[0, 0, 0, 0, 0xa4, 0x01, 0, 0, 0, 0, 0, 0, 0, 0]);
    nu_with_link.extend_from_slice(b"link12");
    let mut nu_short = b"nu".to_vec();
    nu_short.extend_from_slice(&12u16.to_le_bytes());
    nu_short.extend_from_slice(&[0, 0, 0, 0, 0xa4, 0x01, 0, 0, 0, 0, 0, 0]);
    let mut cases: Vec<(&str, Vec<u8>, bool)> = vec![("good", base(), true)];
    let mut archive = base();
    let (_, local) = zip_record_offsets(&archive, "b.bin");
    archive[local + 26..local + 28].copy_from_slice(&4u16.to_le_bytes());
    cases.push(("local name length", archive, false));
    let mut archive = base();
    let (central, _) = zip_record_offsets(&archive, "b.bin");
    archive[central + 42..central + 46].copy_from_slice(&0x7fff_ff00u32.to_le_bytes());
    cases.push(("local header past the end", archive, false));
    cases.push(("empty name", build_zip(&[("a.ini", b"x=1\n", false), ("", b"bin", false)]), false));
    cases.push(("truncated extra header", with_extra(b"UT"), false));
    cases.push(("extra field over its length", with_extra(b"UT\x08\x00\x01\x00"), false));
    cases.push(("extended timestamp", with_extra(b"UT\x05\x00\x01\x00\x00\x0c\x5e"), true));
    cases.push(("nu field with a symlink name", with_extra(&nu_with_link), true));
    cases.push(("nu field under fourteen bytes", with_extra(&nu_short), false));
    let mut archive = base();
    archive.extend_from_slice(b"junk");
    cases.push(("bytes after the end record", archive, false));
    let mut archive = base();
    let end = eocd(&archive);
    archive[end + 4..end + 6].copy_from_slice(&1u16.to_le_bytes());
    cases.push(("another disk", archive, false));
    let mut archive = base();
    let end = eocd(&archive);
    archive[end + 8..end + 10].copy_from_slice(&1u16.to_le_bytes());
    cases.push(("two entry counts", archive, false));
    let path = std::env::temp_dir().join(format!("elephc_phar_zip_refusals_{}.zip", std::process::id()));
    let url = format!("phar://{}/a.ini", path.display());
    let mut outcomes = Vec::new();
    for (case, archive, loads) in &cases {
        std::fs::write(&path, archive).unwrap();
        let read = extract_url_bytes(url.as_bytes());
        let stat = url_stat_kind(url.as_bytes());
        let expected = if *loads { (Some(b"x=1\n".to_vec()), URL_STAT_FILE) } else { (None, URL_STAT_MISSING) };
        outcomes.push((*case, (read, stat) == expected));
    }
    std::fs::remove_file(&path).ok();
    let failed: Vec<&str> = outcomes.iter().filter(|(_, ok)| !ok).map(|(case, _)| *case).collect();
    assert!(failed.is_empty(), "zip cases not loaded as php loads them: {failed:?}");
}

/// Verifies php's loaders key a directory entry without its trailing `/`, each case checked
/// against php 8.5.10: a zip `.phar/signature.bin/` directory is the signature entry, whose
/// payload cannot be read, so the archive is refused under either `phar.require_hash`; a zip
/// or tar `.phar/stub.php/` directory makes the archive an executable phar, refused unsigned
/// when `phar.require_hash` is on and read when it is off.
#[test]
pub(super) fn control_entry_directories_load_as_php_loads_them() {
    let _policy = RequireHashGuard::relaxed();
    let archives = [
        ("signature.zip", build_zip(&[("a.ini", b"x=1\n", false), (".phar/signature.bin/", b"", false)]), false),
        ("stub.zip", build_zip(&[("a.ini", b"x=1\n", false), (".phar/stub.php/", b"", false)]), true),
        ("stub.tar", build_tar_typed(&[("a.ini", b"x=1\n", b'0'), (".phar/stub.php/", b"", b'5')]), true),
    ];
    let base = std::env::temp_dir().join(format!("elephc_phar_control_dirs_{}", std::process::id()));
    let mut outcomes = Vec::new();
    for require in [true, false] {
        set_require_hash(require);
        for (name, archive, loads_unhashed) in &archives {
            let path = base.with_extension(name);
            std::fs::write(&path, archive).unwrap();
            let url = format!("phar://{}/a.ini", path.display());
            let read = extract_url_bytes(url.as_bytes());
            let stat = url_stat_kind(url.as_bytes());
            std::fs::remove_file(&path).ok();
            let loads = !require && *loads_unhashed;
            let expected = if loads { (Some(b"x=1\n".to_vec()), URL_STAT_FILE) } else { (None, URL_STAT_MISSING) };
            outcomes.push((*name, require, (read, stat) == expected));
        }
    }
    let failed: Vec<(&str, bool)> = outcomes.iter().filter(|(.., ok)| !ok).map(|(name, require, _)| (*name, *require)).collect();
    assert!(failed.is_empty(), "control-entry directories not loaded as php loads them (archive, require_hash): {failed:?}");
}

/// Verifies entry-name listing across supported archive families.
#[test]
pub(super) fn lists_entry_names_for_supported_archive_families() {
    let _policy = RequireHashGuard::relaxed();
    let base = std::env::temp_dir().join(format!(
        "elephc_phar_list_{}_{}",
        std::process::id(),
        "unit"
    ));
    let phar_path = base.with_extension("phar");
    let tar_path = base.with_extension("tar");
    let zip_path = base.with_extension("zip");

    std::fs::write(
        &phar_path,
        build_native_phar(&[("one.txt", b"alpha"), ("dir/two.txt", b"bravo")]),
    )
    .unwrap();
    std::fs::write(
        &tar_path,
        build_tar(&[("tar.txt", b"tar"), ("dir/nested.txt", b"nested")]),
    )
    .unwrap();
    std::fs::write(
        &zip_path,
        build_zip(&[("zip.txt", b"zip", false), ("def.txt", b"def", true)]),
    )
    .unwrap();

    assert_eq!(
        entry_names_bytes(phar_path.to_string_lossy().as_bytes()).as_deref(),
        Some(serialized_names(&["one.txt", "dir/two.txt"]).as_slice())
    );
    assert_eq!(
        entry_names_bytes(tar_path.to_string_lossy().as_bytes()).as_deref(),
        Some(serialized_names(&["tar.txt", "dir/nested.txt"]).as_slice())
    );
    assert_eq!(
        entry_names_bytes(zip_path.to_string_lossy().as_bytes()).as_deref(),
        Some(serialized_names(&["zip.txt", "def.txt"]).as_slice())
    );

    std::fs::remove_file(&phar_path).ok();
    std::fs::remove_file(&tar_path).ok();
    std::fs::remove_file(&zip_path).ok();
}

/// Each thread's published result stays alive until that thread has copied it
/// out. Two threads publishing *differently sized* payloads at the same moment
/// must each read back their own: with one process-wide buffer, the second
/// thread's `publish_result` clears and refills it — reallocating away the bytes
/// the first thread was just handed a pointer into. (`elephc-pdo` shipped this
/// exact bug and it reached CI as non-UTF-8 garbage where a SQLSTATE belonged.)
///
/// A thread republishing on its OWN thread legitimately invalidates its own
/// pointer — that is the documented contract — so each thread publishes exactly
/// once and the only interference is the other thread's.
#[test]
pub(super) fn extract_buffers_are_isolated_between_threads() {
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    // Distinct fill bytes as well as distinct sizes, so a cross-thread read is
    // detectable whichever thread publishes last.
    let handles = [(1_usize, 0xAA_u8), (4096_usize, 0x55_u8)].map(|(size, fill)| {
        let barrier = std::sync::Arc::clone(&barrier);
        std::thread::spawn(move || {
            let expected = vec![fill; size];
            let mut out_len: usize = 0;

            barrier.wait();
            let pointer = publish_result(expected.clone(), &mut out_len);
            assert!(!pointer.is_null(), "publish must return a pointer");

            // Both threads have filled the buffer and taken their pointer before
            // either reads through it: that is the window in which one
            // process-wide buffer frees the bytes the other thread points at.
            barrier.wait();
            assert_eq!(
                out_len,
                expected.len(),
                "published length was overwritten by the other thread"
            );
            let actual = unsafe { std::slice::from_raw_parts(pointer, expected.len()) }.to_vec();
            assert_eq!(
                actual, expected,
                "extract buffer was overwritten by the other thread"
            );
        })
    });

    for handle in handles {
        handle.join().expect("publish worker must not panic");
    }
}
