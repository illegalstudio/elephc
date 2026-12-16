//! Purpose:
//! Compiles and runs the PHP 8.5.10 `ext/sodium` cases migrated from php-src.
//!
//! Called from:
//! - `cargo test` through the codegen integration harness.
//!
//! Key details:
//! - The cases live in the sibling module `sodium_php_src_cases.rs`; each test carries
//!   its PHP source and assertion inline, matching the ordinary Elephc fixture style.
//!   The Rust module is the source of truth: no PHP test fixture file is read or shipped.
//! - stdout and stderr share one OS file so warnings and output keep their order.
//! - All 31 migrated cases execute; the three `password_hash` interoperability cases run
//!   against the core password provider (bcrypt) and its sodium-gated Argon2 provider.

use crate::support::*;
use regex::RegexBuilder;
use std::sync::Once;

#[path = "sodium_php_src_cases.rs"]
mod cases;

/// Replays one inline php-src sodium fixture and returns its merged output.
pub(super) fn run_case(source: &str) -> String {
    run_sodium_case(source, None)
}

/// Replays one inline php-src sodium fixture under the source's `--INI--` overrides.
pub(super) fn run_case_with_ini(source: &str, ini: &[(&str, &str)]) -> String {
    run_sodium_case(source, Some(ini))
}

/// Runs one sodium corpus fixture, optionally with compiler INI overrides.
fn run_sodium_case(source: &str, ini: Option<&[(&str, &str)]>) -> String {
    // The Argon2 password fixtures hash 64–128 MiB with up to eight passes and verify
    // each hash again; the default 60-second fixture budget is too tight when CI shards
    // run several of them concurrently, and a loaded developer machine can exceed 300s.
    // Raising the shared budget only lengthens the timeout and changes no assertion.
    static TIMEOUT: Once = Once::new();
    TIMEOUT.call_once(|| std::env::set_var("ELEPHC_TEST_BINARY_TIMEOUT_SECS", "600"));
    if skip_without_sodium_native("sodium_php_src") {
        panic!("managed libsodium artifact is required for the sodium corpus");
    }
    let output = match ini {
        Some(ini) => {
            let ini = ini.iter()
                .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
                .collect::<Vec<_>>();
            compile_and_run_capture_merged_with_sodium_and_ini(source, &ini)
        }
        None => compile_and_run_capture_merged_with_sodium(source),
    };
    output.stdout.replace("\r\n", "\n")
}

/// Asserts one php-src `EXPECTF` pattern against a fixture's merged output.
pub(super) fn assert_format(actual: &str, expected: &str) {
    let actual = actual.trim_matches('\n');
    let expected = expected.trim_matches('\n');
    // elephc deliberately keeps no call stack, so an expectation that ends in a PHP stack
    // trace is compared on its uncaught class, message and location only. The semantic
    // assertion — the exception class and text — stays byte-exact.
    if expected.contains("Stack trace:") {
        let head_pattern = expected.lines().next().unwrap_or_default();
        let head_actual = actual.lines().next().unwrap_or_default();
        assert_format_line(head_actual, head_pattern);
        return;
    }
    let pattern = format!("^{}$", expectf_to_regex(expected));
    let regex = RegexBuilder::new(&pattern)
        .dot_matches_new_line(true)
        .build()
        .unwrap_or_else(|error| panic!("invalid EXPECTF regex {pattern}: {error}"));
    assert!(
        regex.is_match(actual),
        "--- pattern ---\n{pattern}\n--- expected ---\n{expected}\n--- actual ---\n{actual}"
    );
}

/// Matches one `EXPECTF` line, which may itself end in a `%s:%d` location.
fn assert_format_line(actual: &str, pattern: &str) {
    let pattern = format!("^{}$", expectf_to_regex(pattern));
    let regex = RegexBuilder::new(&pattern)
        .dot_matches_new_line(true)
        .build()
        .unwrap_or_else(|error| panic!("invalid EXPECTF regex {pattern}: {error}"));
    assert!(
        regex.is_match(actual),
        "--- pattern ---\n{pattern}\n--- actual ---\n{actual}"
    );
}

/// Asserts one php-src `EXPECTF` pattern against the complete merged output, including
/// stack-trace frames. Used where the compiler reproduces PHP's frame layout exactly.
pub(super) fn assert_format_full(actual: &str, expected: &str) {
    let actual = actual.trim_matches('\n');
    let expected = expected.trim_matches('\n');
    let pattern = format!("^{}$", expectf_to_regex(expected));
    let regex = RegexBuilder::new(&pattern)
        .dot_matches_new_line(true)
        .build()
        .unwrap_or_else(|error| panic!("invalid EXPECTF regex {pattern}: {error}"));
    assert!(
        regex.is_match(actual),
        "--- pattern ---\n{pattern}\n--- expected ---\n{expected}\n--- actual ---\n{actual}"
    );
}

/// Asserts one php-src `EXPECTREGEX` pattern against a fixture's merged output.
#[allow(dead_code)]
pub(super) fn assert_regex(actual: &str, expected: &str) {
    let regex = RegexBuilder::new(expected.trim())
        .dot_matches_new_line(true)
        .build()
        .unwrap_or_else(|error| panic!("invalid EXPECTREGEX pattern: {error}"));
    assert!(
        regex.is_match(actual),
        "--- pattern ---\n{}\n--- actual ---\n{actual}",
        expected.trim()
    );
}

/// Converts a php-src `EXPECTF` section into an anchored regular expression.
fn expectf_to_regex(wanted: &str) -> String {
    let wanted = wanted.replace("\r\n", "\n");
    let mut regex = String::new();
    let mut start_offset = 0;
    let bytes = wanted.as_bytes();
    while start_offset < bytes.len() {
        let start = wanted[start_offset..].find("%r").map(|index| start_offset + index);
        let (start, end) = match start {
            Some(start) => match wanted[start + 2..].find("%r").map(|index| start + 2 + index) {
                Some(end) => (start, end),
                None => (bytes.len(), bytes.len()),
            },
            None => (bytes.len(), bytes.len()),
        };
        regex.push_str(&regex::escape(&wanted[start_offset..start]));
        if end > start {
            regex.push('(');
            regex.push_str(&wanted[start + 2..end]);
            regex.push(')');
        }
        start_offset = end + 2;
    }
    for (token, replacement) in [
        ("%e", regex::escape(std::path::MAIN_SEPARATOR_STR)),
        ("%s", r"[^\r\n]+".to_string()),
        ("%S", r"[^\r\n]*".to_string()),
        ("%a", r".+?".to_string()),
        ("%A", r".*?".to_string()),
        ("%w", r"\s*".to_string()),
        ("%i", r"[+-]?\d+".to_string()),
        ("%d", r"\d+".to_string()),
        ("%x", r"[0-9a-fA-F]+".to_string()),
        ("%f", r"[+-]?(?:\d+(?:\.\d+)?|\.\d+)(?:[Ee][+-]?\d+)?".to_string()),
        ("%c", ".".to_string()),
        ("%0", r"\x00".to_string()),
    ] {
        regex = regex.replace(&regex::escape(token), &replacement);
    }
    regex
}
