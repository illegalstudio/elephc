//! Purpose:
//! Hand-written harness for the PHP 8.5.10 `ext/reflection` cases migrated from php-src.
//!
//! Called from:
//! - `cargo test --test codegen_tests reflection_php_src`, through the test functions in
//!   `reflection_php_src_cases.rs`.
//!
//! Key details:
//! - Each case carries its PHP source inline; no `.phpt` file is stored or parsed by the test
//!   process. The small include fixtures are embedded here and written beside `test.php`.
//! - The cases file was generated once from the local php-8.5.10 oracle checkout; its
//!   `reflection php-src parity pending` ignores are maintained by hand as clusters land.
//! - Output is captured as bytes because some cases round-trip arbitrary strings. `EXPECT`
//!   compares bytes directly; `EXPECTF` uses the byte-oriented matcher so invalid UTF-8 is
//!   not collapsed to U+FFFD.
//! - PHP prints a blank line before displayed diagnostics; elephc's runtime does not.
//!   `normalize_php_diagnostic_spacing_bytes` restores that display-layer separator without
//!   changing any diagnostic text.
//! - `--INI--` overrides are installed through `elephc::codegen::set_ini_overrides`.

use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::support::*;

#[path = "reflection_php_src_cases.rs"]
mod cases;

/// Unique temp-directory counter.
static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

/// Clears the compile-time INI overrides when a case finishes.
struct IniRestore;

impl Drop for IniRestore {
    /// Restores the no-override default even when a case panics.
    fn drop(&mut self) {
        elephc::codegen::set_ini_overrides(Vec::new());
    }
}

/// Creates a fresh private work directory unique to this test process.
fn make_work_dir() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock")
        .as_nanos();
    let index = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let work = std::env::temp_dir().join(format!(
        "elephc_reflection_case_{}_{}_{index}_{stamp}",
        std::process::id(),
        index
    ));
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder.create(&work).expect("create reflection fixture directory");
    work
}

/// Writes the include fixtures the migrated corpus references beside `test.php`.
fn write_assets(work: &Path) {
    const ASSETS: &[(&str, &[u8])] = &[
        (
            "bug74454.inc",
            b"<?php\nclass A {\n    if (wrongsyntax)\n}\n",
        ),
        ("bug64936.inc", b"<?php\n\nclass B {\n\n}\n"),
        (
            "gh11937_2.inc",
            b"<?php\n\n#[Attr(FOOS)]\nfunction test() {}\n",
        ),
        (
            "included4.inc",
            b"<?php\necho __FILE__ . \"\\n\";\necho __LINE__ . \"\\n\";\n\nfunction g() {\n    echo __FILE__ . \"\\n\";\n    echo __LINE__ . \"\\n\";\n}\n",
        ),
        (
            "included5.inc",
            b"<?php\ndefine('INCLUDED_CONSTANT_DEFINED', 'Foo');\n\nconst INCLUDED_CONSTANT_AST = 'Bar';\n",
        ),
        (
            "gh11937_1.inc",
            b"<?php\n\n#[Attribute]\nclass Attr {\n    public function __construct(public $value) {}\n}\n\nclass Foo {\n    public function __construct(public $value) {}\n}\n\n#[Attr(new Foo(TestEnum::CASES))]\nfunction test() {}\n",
        ),
    ];
    for (name, bytes) in ASSETS {
        fs::write(work.join(name), bytes).expect("write reflection fixture asset");
    }
}

/// Compiles and runs one fixture, returning its merged stdout/stderr bytes.
pub(super) fn run_case(
    source: &str,
    ini: &[(&str, &str)],
    expect_fatal: bool,
) -> Vec<u8> {
    let work = make_work_dir();
    write_assets(&work);
    let test_path = work.join("test.php");
    fs::write(&test_path, source).expect("write test.php");

    let overrides: Vec<(String, String)> = ini
        .iter()
        .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
        .collect();
    elephc::codegen::set_ini_overrides(overrides);
    let _restore = IniRestore;

    let (user_asm, runtime_asm, requirements) =
        compile_source_to_asm_with_options(source, &work, 8_388_608, false, false);
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let object = work.join("fixture.o");
    assemble_from_stdin(&user_asm, &object);
    let binary = work.join("test");
    link_binary(
        &object,
        &runtime_obj,
        &binary,
        &requirements,
        &default_link_paths(),
        &[],
    );

    let log_path = work.join("output.log");
    let log = fs::File::create(&log_path).expect("create output log");
    let mut command = Command::new(&binary);
    command.current_dir(&work);
    // A migrated php-src case may deliberately end in an uncaught fatal. The generator marks
    // those and the status assertion flips; every other fixture must exit successfully so a
    // crash cannot masquerade as empty expected output.
    let status = command
        .stdout(Stdio::from(log.try_clone().expect("clone output log")))
        .stderr(Stdio::from(log))
        .status()
        .expect("run reflection fixture");
    if expect_fatal {
        assert!(!status.success(), "fixture expected a fatal error but exited {status}");
    } else {
        assert!(status.success(), "compiled reflection fixture exited with {status}");
    }
    let output = fs::read(&log_path).unwrap_or_default();
    let mut normalized = Vec::with_capacity(output.len());
    let mut index = 0;
    while index < output.len() {
        if output[index] == b'\r' && output.get(index + 1) == Some(&b'\n') {
            index += 2;
            continue;
        }
        normalized.push(output[index]);
        index += 1;
    }
    let _ = fs::remove_dir_all(&work);
    normalized
}

/// Trims ASCII whitespace from both ends of a byte string.
pub(super) fn trim_ascii(bytes: &[u8]) -> Vec<u8> {
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|byte| !byte.is_ascii_whitespace())
        .map_or(start, |index| index + 1);
    bytes[start..end].to_vec()
}

/// Restores PHP's display-layer blank line before a diagnostic without decoding bytes.
pub(super) fn normalize_php_diagnostic_spacing_bytes(bytes: &[u8]) -> Vec<u8> {
    const LEVELS: &[&[u8]] = &[
        b"Deprecated: ",
        b"Warning: ",
        b"Notice: ",
        b"Fatal error: ",
        b"Parse error: ",
        b"Recoverable fatal error: ",
    ];
    let mut result = Vec::with_capacity(bytes.len());
    let mut line_start = true;
    let mut index = 0;
    while index < bytes.len() {
        if line_start
            && !result.is_empty()
            && !result.ends_with(b"\n\n")
            && LEVELS.iter().any(|level| bytes[index..].starts_with(level))
        {
            result.push(b'\n');
        }
        let end = bytes[index..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(bytes.len(), |offset| index + offset + 1);
        result.extend_from_slice(&bytes[index..end]);
        line_start = bytes[end - 1] == b'\n';
        index = end;
    }
    result
}

/// Rewrites an EXPECTF `%s` path that names the original phpt file to the harness fixture.
///
/// Migrated cases run from `test.php`, while php-src expected sections still spell the case's
/// own `.php` basename after a `%s` path prefix. The basename is not observable program state.
pub(super) fn normalize_fixture_paths(pattern: &[u8]) -> Vec<u8> {
    let pattern_regex = regex::bytes::Regex::new(r"%s[^%\r\n]*?\.php")
        .expect("fixture path regex");
    pattern_regex
        .replace_all(pattern, &b"%stest.php"[..])
        .into_owned()
}

/// Replaces allocation-dependent object handles with the opaque `#N` placeholder.
fn normalize_object_handles(bytes: &[u8]) -> Vec<u8> {
    let pattern = regex::bytes::Regex::new(r"object\(([^)\r\n]*)\)#\d+")
        .expect("object handle regex");
    pattern.replace_all(bytes, &b"object($1)#N"[..]).into_owned()
}

/// Asserts exact byte equality after diagnostic spacing and object-handle normalization.
///
/// Handles are allocation order, not observable program state. php-src EXPECT sections often
/// embed a concrete `object(Foo)#3`; the compiled program's allocator order differs.
pub(super) fn assert_bytes(actual: &[u8], expected: &[u8]) {
    let actual = normalize_object_handles(&trim_ascii(&normalize_php_diagnostic_spacing_bytes(actual)));
    let expected = normalize_object_handles(&trim_ascii(&normalize_php_diagnostic_spacing_bytes(
        &normalize_fixture_paths(expected),
    )));
    assert_eq!(
        actual,
        expected,
        "--- expected bytes ---\n{:?}\n--- actual bytes ---\n{:?}",
        expected,
        actual
    );
}

/// Compiles a php-src `--EXPECTF--` pattern into an anchored byte-oriented regex.
fn format_regex_bytes(pattern: &[u8]) -> Result<regex::bytes::Regex, String> {
    let mut regex = String::from("(?s)^");
    let mut index = 0;
    while index < pattern.len() {
        let byte = pattern[index];
        index += 1;
        if byte != b'%' {
            if byte.is_ascii_graphic() || byte == b' ' {
                regex.push_str(&regex::escape(&(byte as char).to_string()));
            } else {
                regex.push_str(&format!("\\x{byte:02X}"));
            }
            continue;
        }
        let Some(specifier) = pattern.get(index) else {
            return Err("trailing '%'".to_string());
        };
        index += 1;
        match specifier {
            b'%' => regex.push('%'),
            b'0' => regex.push_str("\\x00"),
            b's' => regex.push_str("[^\\n]+"),
            b'S' => regex.push_str("[^\\n]*"),
            b'a' => regex.push_str("[\\s\\S]+"),
            b'A' => regex.push_str("[\\s\\S]*"),
            b'w' => regex.push_str("\\s*"),
            b'd' | b'i' => regex.push_str("[+-]?[0-9]+"),
            b'f' => regex.push_str(
                "[+-]?(?:[0-9]+(?:\\.[0-9]*)?|\\.[0-9]+)(?:[eE][+-]?[0-9]+)?",
            ),
            b'x' => regex.push_str("[0-9a-fA-F]+"),
            b'c' => regex.push('.'),
            b'e' => regex.push_str("[/\\\\]"),
            other => return Err(format!("unsupported %{} placeholder", char::from(*other))),
        }
    }
    regex.push('$');
    regex::bytes::RegexBuilder::new(&regex)
        .unicode(false)
        .dot_matches_new_line(true)
        .build()
        .map_err(|error| error.to_string())
}

/// Asserts an `--EXPECTF--` byte pattern without decoding either side as UTF-8.
pub(super) fn assert_format_bytes(actual: &[u8], expected: &[u8]) {
    let pattern = trim_ascii(&normalize_php_diagnostic_spacing_bytes(
        &normalize_fixture_paths(expected),
    ));
    let actual = trim_ascii(&normalize_php_diagnostic_spacing_bytes(actual));
    let regex = format_regex_bytes(&pattern)
        .unwrap_or_else(|error| panic!("invalid byte EXPECTF pattern {pattern:?}: {error}"));
    assert!(
        regex.is_match(&actual),
        "--- pattern bytes ---\n{pattern:?}\n--- actual bytes ---\n{actual:?}"
    );
}
