//! Purpose:
//! Regression tests for the native PHAR loader's parity with php 8.5.10's `phar_open_from_fp()`
//! and `phar_parse_pharfile()`, through `phar://` reads, `url_stat`, constructor validation,
//! `offsetExists` and a rewrite.
//!
//! Called from:
//! - `cargo test -p elephc-phar` through Rust's test harness.
//!
//! Key details:
//! - Every expectation was checked against php 8.5.10 with `phar.require_hash=0`, reading
//!   the same archive bytes through `file_get_contents()`, `stat()` and `new Phar()`, except
//!   the manifest without entries, which php refuses once it rereads the archive and elephc
//!   reads as empty (see `crate::native_manifest`).
//! - Archives are written under the system temp directory with a per-process name and removed
//!   after each case.

use super::*;

/// A native PHAR laid out field by field, so a case can bend one of php's loader rules: the
/// stub up to and past `__HALT_COMPILER();`, the API version bytes, the stored alias, the
/// records (name, stored bytes, declared uncompressed size), how many bytes the declared
/// manifest length falls short of the manifest, how many bytes are cut from the end of the
/// file, and whether an SHA-1 signature follows.
#[derive(Clone)]
pub(super) struct NativeLayout {
    pub(super) stub: &'static [u8],
    pub(super) api: [u8; 2],
    pub(super) alias: &'static [u8],
    pub(super) records: Vec<(&'static [u8], &'static [u8], u32)>,
    pub(super) manifest_shortfall: u32,
    pub(super) truncate: usize,
    pub(super) signed: bool,
}

impl Default for NativeLayout {
    /// Returns the layout php 8.5.10 writes for an archive holding `a.ini`.
    fn default() -> Self {
        Self {
            stub: b"<?php __HALT_COMPILER(); ?>\r\n",
            api: [0x11, 0x10],
            alias: b"",
            records: vec![(b"a.ini", b"k=from-phar\n", 12)],
            manifest_shortfall: 0,
            truncate: 0,
            signed: false,
        }
    }
}

impl NativeLayout {
    /// Returns this layout with `records` after `a.ini`.
    pub(super) fn with(records: &[(&'static [u8], &'static [u8], u32)]) -> Self {
        let mut layout = Self::default();
        layout.records.extend_from_slice(records);
        layout
    }

    /// Writes the archive: stub, manifest length, manifest, stored bytes, then the signature
    /// trailer over what precedes it.
    pub(super) fn bytes(&self) -> Vec<u8> {
        let mut manifest = (self.records.len() as u32).to_le_bytes().to_vec();
        manifest.extend_from_slice(&self.api);
        let flags = if self.signed { PHAR_HDR_SIGNATURE } else { 0 };
        manifest.extend_from_slice(&flags.to_le_bytes());
        manifest.extend_from_slice(&(self.alias.len() as u32).to_le_bytes());
        manifest.extend_from_slice(self.alias);
        manifest.extend_from_slice(&0u32.to_le_bytes());
        let mut data = Vec::new();
        for (name, stored, uncompressed) in &self.records {
            manifest.extend_from_slice(&(name.len() as u32).to_le_bytes());
            manifest.extend_from_slice(name);
            for word in [*uncompressed, 0, stored.len() as u32, crc32(stored), PHAR_FILE_MODE_0644, 0] {
                manifest.extend_from_slice(&word.to_le_bytes());
            }
            data.extend_from_slice(stored);
        }
        let mut out = self.stub.to_vec();
        out.extend_from_slice(&(manifest.len() as u32 - self.manifest_shortfall).to_le_bytes());
        out.extend_from_slice(&manifest);
        out.extend_from_slice(&data);
        out.truncate(out.len() - self.truncate);
        if self.signed {
            append_sha1_signature(&mut out);
        }
        out
    }
}

/// One loader case: the archive's file name and bytes, the entry a `phar://` URL names in it,
/// what php reads there (`None` when the read fails), what its `url_stat` finds, and whether
/// `new Phar()` opens the archive.
struct NativeCase {
    file: &'static str,
    archive: Vec<u8>,
    entry: &'static str,
    read: Option<Vec<u8>>,
    stat: usize,
    opens: bool,
}

/// The native loader cases, each checked against php 8.5.10.
fn native_cases() -> Vec<NativeCase> {
    let a = Some(b"k=from-phar\n".to_vec());
    let layout = |change: fn(&mut NativeLayout)| {
        let mut layout = NativeLayout::default();
        change(&mut layout);
        layout.bytes()
    };
    let truncated = NativeLayout { truncate: 2, ..NativeLayout::with(&[(b"b.ini", b"j=2\n", 4)]) };
    let truncated_signed = NativeLayout { signed: true, ..truncated.clone() }.bytes();
    // php reads a signed archive's entry past its data from the signature trailer that follows.
    let past_data = [&b"j="[..], &truncated_signed[truncated_signed.len() - 28..][..2]].concat();
    // An uncompressed entry of a signed archive that runs past the end of the file reads up to
    // that end: its five written bytes and the trailer.
    let past_end = NativeLayout { truncate: 35, signed: true, ..NativeLayout::with(&[(b"b.ini", &[b'j'; 40], 40)]) }.bytes();
    let to_end = past_end[past_end.len() - 33..].to_vec();
    let refused = |file, archive| NativeCase { file, archive, entry: "a.ini", read: None, stat: URL_STAT_MISSING, opens: false };
    let loads = |file, archive| NativeCase { file, archive, entry: "a.ini", read: a.clone(), stat: URL_STAT_FILE, opens: true };
    vec![
        loads("default.phar", NativeLayout::default().bytes()),
        refused("api_0_0_0.phar", layout(|l| l.api = [0x00, 0x00])),
        refused("api_0_15_15.phar", layout(|l| l.api = [0x0f, 0xf0])),
        loads("api_1_0_0.phar", layout(|l| l.api = [0x10, 0x00])),
        refused("sizes_differ.phar", NativeLayout::with(&[(b"b.ini", b"Z", 99)]).bytes()),
        refused("manifest_short.phar", layout(|l| l.manifest_shortfall = 1)),
        loads("lowercase_halt.phar", layout(|l| l.stub = b"<?php __halt_compiler(); ?>\r\n")),
        loads("bare_halt.phar", layout(|l| l.stub = b"<?php __HALT_COMPILER();")),
        loads("newline_close.phar", layout(|l| l.stub = b"<?php __HALT_COMPILER();\n?>\n")),
        refused("cr_without_lf.phar", layout(|l| l.stub = b"<?php __HALT_COMPILER(); ?>\r")),
        refused("crlf_without_close.phar", layout(|l| l.stub = b"<?php __HALT_COMPILER();\r\n")),
        refused("alias_slash.phar", layout(|l| l.alias = b"a/b")),
        loads("alias_plain.phar", layout(|l| l.alias = b"plainalias")),
        NativeCase { file: "no_entries.phar", archive: layout(|l| l.records.clear()), entry: "a.ini", read: None, stat: URL_STAT_MISSING, opens: true },
        loads("truncated.phar", truncated.bytes()),
        NativeCase { file: "truncated_b.phar", archive: truncated.bytes(), entry: "b.ini", read: None, stat: URL_STAT_FILE, opens: true },
        NativeCase { file: "truncated_signed.phar", archive: truncated_signed, entry: "b.ini", read: Some(past_data), stat: URL_STAT_FILE, opens: true },
        NativeCase { file: "past_end_signed.phar", archive: past_end, entry: "b.ini", read: Some(to_end), stat: URL_STAT_FILE, opens: true },
    ]
}

/// php 8.5.10 loads a native phar by `phar_parse_pharfile()`'s rules: the stub ends after
/// `__HALT_COMPILER();` in any case and an optional ` ?>` line end, the API version must be
/// at least 1.0.0, the manifest's declared length bounds every record, the alias must be
/// valid, an uncompressed entry's two sizes must match, and an entry's stored bytes are read
/// only when it opens (an uncompressed one past the end of a signed archive's file up to that
/// end). Each case reads and stats one `phar://` URL and constructs the archive.
#[test]
pub(super) fn native_archives_load_as_php_loads_them() {
    let _policy = RequireHashGuard::relaxed();
    let dir = std::env::temp_dir().join(format!("elephc_phar_native_loader_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut failed = Vec::new();
    for case in native_cases() {
        let path = dir.join(case.file);
        std::fs::write(&path, &case.archive).unwrap();
        let url = format!("phar://{}/{}", path.display(), case.entry);
        let read = extract_url_bytes(url.as_bytes());
        let stat = url_stat_kind(url.as_bytes());
        let opens = archive_is_valid(path.to_string_lossy().as_bytes(), false);
        std::fs::remove_file(&path).ok();
        if read != case.read || stat != case.stat || opens != case.opens {
            failed.push((case.file, read.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()), stat, opens));
        }
    }
    std::fs::remove_dir(&dir).ok();
    assert!(failed.is_empty(), "native archives not loaded as php loads them (archive, read, stat, opens): {failed:?}");
}

/// php 8.5.10 refuses a native manifest longer than 100 MiB before reading it, so an archive
/// that holds all of it is still refused, while one exactly 100 MiB long loads.
#[test]
pub(super) fn a_native_manifest_over_100_mib_is_refused() {
    for (manifest_len, loads) in [(100 * 1024 * 1024, true), (100 * 1024 * 1024 + 1, false)] {
        let mut archive = NativeLayout::default().bytes();
        let manifest_start = native_manifest_start(&archive).unwrap();
        let declared = le32(&archive, manifest_start).unwrap() as usize;
        // Pad the manifest after its one record; php ignores the bytes past the last record.
        let padded_end = manifest_start + 4 + manifest_len;
        let data = archive.split_off(manifest_start + 4 + declared);
        archive.resize(padded_end, 0);
        archive.extend_from_slice(&data);
        archive[manifest_start..manifest_start + 4].copy_from_slice(&(manifest_len as u32).to_le_bytes());
        assert_eq!(native_phar_records(&archive, None, false, false).is_some(), loads, "{manifest_len}");
    }
}

/// php 8.5.10 takes a native name ending in `/` for a directory only from API 1.1.1, which its
/// writer stores when the archive holds one: an API 1.1.0 archive keys `dir/` as a file
/// (`offsetExists("dir/")` true), a 1.1.1 one keys the directory `dir`, and both have the
/// directory `dir` for `url_stat`. Adding an entry keeps the version and what `dir/` is.
/// elephc used to rewrite a 1.1.1 archive as 1.1.0, turning its directory into a file, and
/// then took a 1.1.0 file named `dir/` for a directory, rewriting that archive as 1.1.1.
#[test]
pub(super) fn native_directories_follow_the_api_version() {
    let _policy = RequireHashGuard::relaxed();
    for (stem, api, file_key) in [("dir_api_1_1_0", [0x11, 0x00], true), ("dir_api_1_1_1", [0x11, 0x10], false)] {
        let path = std::env::temp_dir().join(format!("elephc_phar_{stem}_{}.phar", std::process::id()));
        std::fs::write(&path, NativeLayout { api, ..NativeLayout::with(&[(b"dir/", b"", 0)]) }.bytes()).unwrap();
        let archive = path.to_string_lossy().into_owned();
        let dir_url = format!("phar://{archive}/dir");
        assert_eq!(has_entry(archive.as_bytes(), b"dir/"), file_key, "{stem}");
        assert_eq!(url_stat_kind(dir_url.as_bytes()), URL_STAT_DIRECTORY, "{stem}");
        let add = format!("phar://{archive}/b.ini");
        assert_eq!(put_url_bytes(add.as_bytes(), b"b=1\n"), Some(4), "{stem}");
        let rewritten = std::fs::read(&path).unwrap();
        let manifest_start = native_manifest_start(&rewritten).unwrap();
        assert_eq!(rewritten[manifest_start + 8..manifest_start + 10], api, "{stem}: the API version must stay");
        assert_eq!(has_entry(archive.as_bytes(), b"dir/"), file_key, "{stem}: dir/ must stay what it was");
        std::fs::remove_file(&path).unwrap();
    }
}
