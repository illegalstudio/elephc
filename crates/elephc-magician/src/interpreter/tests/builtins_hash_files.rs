//! Purpose:
//! Interpreter tests for the eval file-hashing builtins (`hash_file`, `hash_hmac_file`,
//! `hash_update_file`, `md5_file`, `sha1_file`): exact-byte path opening and streaming.
//!
//! Called from:
//! - `cargo test -p elephc-magician --lib hash` through Rust's test harness.
//!
//! Key details:
//! - Fixtures are written from Rust so a file name with an invalid UTF-8 byte reaches
//!   the interpreter exactly; the PHP source names it with a `\xff` escape.
//! - Expected digests were taken from the PHP CLI over the same bytes.

use super::super::*;
use super::support::*;

/// Runs `source` and returns what it echoed.
fn run(source: &str) -> String {
    let program = parse_fragment(source.as_bytes()).expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");
    values.output.clone()
}

/// A fresh scratch directory under the system temp dir.
fn scratch(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("elephc_hash_files_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

/// A path with an invalid UTF-8 byte opens that exact file, never the file whose name is
/// the lossy `U+FFFD` rendering of it, in every file-hashing builtin.
#[cfg(unix)]
#[test]
fn file_hashes_open_the_exact_bytes_of_a_non_utf8_name() {
    use std::os::unix::ffi::OsStrExt;
    let dir = scratch("exact");
    let real = dir.join(std::ffi::OsStr::from_bytes(b"name\xff.txt"));
    let decoy = dir.join("name\u{FFFD}.txt");
    // APFS refuses names that are not valid UTF-8 (EILSEQ); the exact-byte behavior is
    // then covered by `path_bytes_are_preserved_exactly` and the Linux runs.
    if std::fs::write(&real, "real").is_err() {
        return;
    }
    std::fs::write(&decoy, "decoy").expect("write decoy file");
    let base = dir.to_str().expect("utf-8 temp dir");
    let source = format!(
        r#"$p = "{base}/name\xff.txt";
echo md5_file($p); echo ":";
echo sha1_file($p); echo ":";
echo hash_file("sha256", $p); echo ":";
echo hash_hmac_file("md5", $p, "key"); echo ":";
$c = hash_init("sha256");
echo hash_update_file($c, $p) ? "fed" : "bad"; echo ":";
echo hash_final($c);"#
    );
    assert_eq!(
        run(&source),
        concat!(
            "4bca24304861acde5770fdbe3cc2503b:",
            "c9c64e071d2853bc7906c017a231ad1cc46ab630:",
            "aa33996d60e89311b4d1a920dae03c6d7fa3ae1956c52662e273aad4683e577f:",
            "7f3c9ba1fc72d3733b5bfb489bde5bfb:",
            "fed:",
            "aa33996d60e89311b4d1a920dae03c6d7fa3ae1956c52662e273aad4683e577f"
        )
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A name that exists only in its non-UTF-8 spelling is missing for its lossy spelling:
/// the lossy path does not open the real file.
#[cfg(unix)]
#[test]
fn lossy_spelling_does_not_open_the_non_utf8_file() {
    use std::os::unix::ffi::OsStrExt;
    let dir = scratch("lossy");
    let real = dir.join(std::ffi::OsStr::from_bytes(b"only\xff.txt"));
    if std::fs::write(&real, "real").is_err() {
        return; // APFS refuses non-UTF-8 names; see the exact-name test above.
    }
    let base = dir.to_str().expect("utf-8 temp dir");
    let source = format!(
        r#"echo @md5_file("{base}/only\u{{FFFD}}.txt") === false ? "missing" : "opened"; echo ":";
echo md5_file("{base}/only\xff.txt");"#
    );
    assert_eq!(run(&source), "missing:4bca24304861acde5770fdbe3cc2503b");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A multi-megabyte file streams through every file-hashing builtin to php's digest.
#[test]
fn file_hashes_stream_a_multi_megabyte_file() {
    let dir = scratch("big");
    let path = dir.join("big.bin");
    let bytes: Vec<u8> = (0..5_000_000_u64).map(|i| ((i * 7 + 3) % 251) as u8).collect();
    std::fs::write(&path, &bytes).expect("write big file");
    let base = dir.to_str().expect("utf-8 temp dir");
    let source = format!(
        r#"$p = "{base}/big.bin";
echo hash_file("sha256", $p); echo ":";
echo md5_file($p); echo ":";
echo sha1_file($p); echo ":";
echo hash_hmac_file("md5", $p, "key"); echo ":";
echo hash_file("crc32b", $p); echo ":";
echo hash_file("xxh3", $p); echo ":";
$c = hash_init("md5");
hash_update_file($c, $p);
echo hash_final($c);"#
    );
    assert_eq!(
        run(&source),
        concat!(
            "4de7dd0908e09369d79cea029566bf4394cabeab1ae73e1dcfb875602a1cf326:",
            "e429fbb62091ff709e2a25bcb7b2d9b8:",
            "aa9eebb1e63548899347ace6fe955eb1c5d3e862:",
            "116920bb6c7bda7eb1476f59f9e50a35:",
            "73842a7d:",
            "1c423ddcef694b1c:",
            "e429fbb62091ff709e2a25bcb7b2d9b8"
        )
    );
    let _ = std::fs::remove_dir_all(&dir);
}
