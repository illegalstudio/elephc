//! Purpose:
//! Verifies that a string-offset write on a `mixed` local releases the string it replaces and
//! that the replacement string and the write value are not released twice.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Every fixture runs under heap debug, so a stranded payload shows up as a leak summary and
//!   a double release as a corrupted heap or wrong output.
//! - Covers the in-bounds write, the write past the end (space padding), a multi-byte value (the
//!   first byte wins, with php's warning), an empty value (php throws `Error`), a loop that
//!   must not grow per iteration, and the top-level local that is `mixed` only by its merge.

use crate::support::*;

/// Asserts a successful run whose stdout satisfies `check` and whose heap summary is clean.
fn assert_clean_with(source: &str, check: impl Fn(&str) -> bool) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert!(check(&out.stdout), "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A `mixed` parameter and a top-level `mixed` local both release the replaced string.
#[test]
fn test_core_mixed_string_offset_write_releases_replaced_string() {
    assert_clean_with(
        r#"<?php
function f(mixed $a) { $a[0] = "Z"; return $a; }
echo f("abc"), "\n";
$b = $argc > 5 ? [1] : "abc"; $b[1] = "Y"; echo $b, "\n";
"#,
        |stdout| stdout == "Zbc\naYc\n",
    );
}

/// A write past the end pads with spaces, as php does, without leaking the old string.
#[test]
fn test_core_mixed_string_offset_write_past_end_pads_and_releases() {
    assert_clean_with(
        r#"<?php
function f(mixed $a) { $a[5] = "Z"; return $a; }
echo "[", f("abc"), "]\n";
"#,
        |stdout| stdout == "[abc  Z]\n",
    );
}

/// A multi-character value assigns its first byte only (with php's warning) and leaks nothing.
#[test]
fn test_core_mixed_string_offset_write_multibyte_value_uses_first_byte() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function g(mixed $a) { $a[1] = "XYZ"; return $a; }
echo g("abc"), "\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "aXc\n", "{}", out.stderr);
    assert!(
        out.stderr.contains("Warning: Only the first byte will be assigned to the string offset"),
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An empty value throws php's `Error`; the string and the write value are still released.
#[test]
fn test_core_mixed_string_offset_write_empty_value_throws_and_releases() {
    assert_clean_with(
        r#"<?php
function e(mixed $a) {
    try { $a[0] = ""; } catch (Error $e) { echo $e->getMessage(), "\n"; }
    return $a;
}
echo e("abc"), "\n";
echo e("abc"), "\n";
"#,
        |stdout| {
            stdout
                == "Cannot assign an empty string to a string offset\nabc\n\
                    Cannot assign an empty string to a string offset\nabc\n"
        },
    );
}

/// Repeated writes in a loop do not leave one stranded string per iteration.
#[test]
fn test_core_mixed_string_offset_write_in_loop_does_not_leak_per_iteration() {
    assert_clean_with(
        r#"<?php
function h(mixed $a) { for ($i = 0; $i < 300; $i++) { $a[$i % 3] = "k"; } return $a; }
echo h("abc"), "\n";
$s = $argc > 5 ? [1] : "abcdef";
for ($i = 0; $i < 300; $i++) { $s[$i % 6] = chr(97 + $i % 26); }
echo strlen($s), "\n";
"#,
        |stdout| stdout == "kkk\n6\n",
    );
}
