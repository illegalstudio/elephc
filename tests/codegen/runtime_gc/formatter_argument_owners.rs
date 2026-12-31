//! Purpose:
//! Covers the release of owned temporaries passed to `sprintf()`, `vsprintf()` and
//! `number_format()`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Reading an element of a `mixed` array returns an owned box that only the call can retire.
//! - String, format and `"%s"` shortcut operands are covered by `var_export_owners`.

use crate::support::*;

/// Runs one fixture under heap debugging and requires its exact output and a clean heap.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Regression: an object element read straight into `sprintf()` leaked its box and the object.
#[test]
fn test_sprintf_mixed_array_object_element_is_released() {
    assert_clean(
        r#"<?php
class N { function __toString(): string { return 'p'; } }
function g(): mixed { return [new N, new N]; }
$r = g(); echo sprintf('%s', $r[1]); unset($r);
"#,
        "p",
    );
}

/// Scalar elements, several operands, boxed formats, callables and loops retire every box once.
#[test]
fn test_formatter_mixed_element_operands_are_released() {
    assert_clean(
        r#"<?php
class N { function __toString(): string { return 'p'; } }
function g(): mixed { return [new N, 7, 1.5, str_repeat('s', 40), '<%s>']; }
$r = g();
for ($i = 0; $i < 3; $i++) {
    echo sprintf('%s%s|%d|%.1f|%s', $r[0], $r[0], $r[1], $r[2], $r[3]), "\n";
}
echo sprintf('%d', $r[1]), sprintf($r[4], 'f'), vsprintf($r[4], ['v']), "\n";
$f = sprintf(...);
echo $f('%s', $r[0]);
unset($r, $f);
"#,
        &format!("{}7<f><v>\np", format!("pp|7|1.5|{}\n", "s".repeat(40)).repeat(3)),
    );
}

/// A throwing `__toString()` unwinds through `sprintf()` without stranding the element box.
#[test]
fn test_sprintf_throwing_operand_is_released() {
    assert_clean(
        r#"<?php
class B { function __toString(): string { throw new Exception('x'); } }
function b(): mixed { return [new B]; }
$r = b();
try { echo sprintf('%s', $r[0]); } catch (Exception $e) { echo 'caught'; unset($e); }
unset($r);
"#,
        "caught",
    );
}

/// Regression: `number_format()` leaked the box of a number or precision read from a `mixed` array.
#[test]
fn test_number_format_mixed_element_operands_are_released() {
    assert_clean(
        r#"<?php
function g(): mixed { return [1234567.891, 7, 2]; }
$r = g();
for ($i = 0; $i < 3; $i++) {
    echo number_format($r[0], 1), '|', number_format($r[0], $r[2]), '|', number_format($r[1]), "\n";
}
unset($r);
"#,
        &"1,234,567.9|1,234,567.89|7\n".repeat(3),
    );
}

/// Owned separators, `(string)` casts included, are retired once and never by the saved result.
#[test]
fn test_number_format_owned_separators_are_released() {
    let source = r#"<?php
function sep(string $s, int $n): string { return str_repeat($s, $n); }
$list = ['_', ';', ''];
for ($i = 0; $i < 3; $i++) {
    $saved = number_format(1234.5, 1, (string)sep(',', $argc), (string)sep('.', $argc));
    $a = str_repeat('A', 7); $b = str_repeat('B', 7);
    echo $saved, $a, $b, '|', number_format(1234.5, 1, $list[$argc], $list[$argc + 1]), "\n";
}
"#;
    let expected = "1.234,5AAAAAAABBBBBBB|1234;5\n".repeat(3);
    assert_clean(source, &expected);
    without_ir_opt(|| assert_clean(source, &expected));
}
