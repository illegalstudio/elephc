//! Purpose:
//! Regression tests for missed reads on packed float arrays: the miss is PHP null in every
//! context (issue #3287), rendered by the in-band float null marker, not as `float(0)`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_data` through the arrays module.

use crate::support::*;

/// The issue's repro: `var_dump($a[3])` on `[1.5]` warns and prints NULL, not float(0).
#[test]
fn test_packed_float_missing_read_dumps_null() {
    let out = compile_and_run_capture("<?php $a = [1.5]; var_dump($a[3]);");
    assert_eq!(out.stdout, "NULL\n");
    assert_eq!(out.stderr.matches("Undefined array key 3").count(), 1, "{}", out.stderr);
}

/// A missed float element reads as null across identity, rendering, casts and arithmetic.
#[test]
fn test_packed_float_missing_read_behaves_as_null() {
    let out = compile_and_run_capture(
        r#"<?php
$f = [1.5];
$m = $f[9];
var_dump($m);
var_dump(is_null($m));
var_dump($m === null);
var_dump($m == null);
echo (string)$m, "|\n";
echo $m, "|\n";
echo sprintf("%.1f", $m), "|\n";
var_dump($m < 1);
var_dump((int)$m);
var_dump((float)$m);
var_dump($f[9] ?? "dflt");
var_dump(isset($f[9]));
var_dump(empty($f[9]));
"#,
    );
    assert_eq!(
        out.stdout,
        "NULL\nbool(true)\nbool(true)\nbool(true)\n|\n|\n0.0|\nbool(true)\nint(0)\nfloat(0)\nstring(4) \"dflt\"\nbool(false)\nbool(true)\n"
    );
    assert_eq!(out.stderr.matches("Undefined array key 9").count(), 1, "{}", out.stderr);
}

/// A hit still reads as the stored float; a stored NAN is not mistaken for a miss.
#[test]
fn test_packed_float_hit_and_nan_are_not_null() {
    let out = compile_and_run_capture(
        r#"<?php
$f = [1.5, NAN];
var_dump($f[0]);
var_dump($f[1] === null);
var_dump($f[1]);
echo $f[1], "\n";
var_dump($f[0] + 1);
"#,
    );
    assert_eq!(
        out.stdout,
        "float(1.5)\nbool(false)\nfloat(NAN)\nNAN\nfloat(2.5)\n"
    );
    // echo of a genuine NAN keeps PHP 8.5's coercion warning; only the null marker is silent.
    assert_eq!(out.stderr.matches("unexpected NAN value was coerced to string").count(), 1, "{}", out.stderr);
}

/// Missed float reads stay heap-clean under --heap-debug.
#[test]
fn test_packed_float_missing_read_heap_is_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$a = [1.5, 2.5];
for ($i = 0; $i < 8; $i++) {
    $m = $a[9];
    $n = $m + 1;
    var_dump($m);
}
unset($a, $m, $n);
"#,
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
