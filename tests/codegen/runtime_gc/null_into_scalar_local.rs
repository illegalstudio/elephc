//! Purpose:
//! Verifies that a `null` stored into a local that held a scalar stays `null` wherever it is read,
//! and that a boxed value read from a raw reference cell or dropped by `return` is released.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Every program asserts a clean heap summary along with PHP's output.
//! - Functions take a runtime argument so that constant folding cannot remove the stores.

use crate::support::*;

/// Asserts the output of a program and that it releases every heap block.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "wrong output for: {source}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "leaked for: {source}\n{}",
        out.stderr
    );
}

/// `return $x` after `$x = null` yields `null` for every scalar type the local held first.
#[test]
fn test_null_after_scalar_is_returned_as_null() {
    assert_clean(
        r#"<?php
function i() { $x = 0; $x = null; return $x; }
function f() { $x = 1.5; $x = null; return $x; }
function s(int $n) { $x = "a" . $n; $x = null; return $x; }
function b() { $x = true; $x = null; return $x; }
var_dump(i(), f(), s($argc), b());
"#,
        "NULL\nNULL\nNULL\nNULL\n",
    );
}

/// Copies, arguments, array elements, properties and captures of the local see the `null` too.
#[test]
fn test_null_after_scalar_reaches_every_destination() {
    assert_clean(
        r#"<?php
class Box { public $v; }
function show($v) { var_dump($v); }
function copy_it() { $x = 1; $x = null; $y = $x; var_dump($y); }
function pass() { $x = 1; $x = null; show($x); }
function element() { $x = 1; $x = null; $a = [$x, 2]; var_dump($a[0]); }
function property() { $x = 1; $x = null; $b = new Box(); $b->v = $x; var_dump($b->v); }
function capture() { $x = 1; $x = null; $f = function () use ($x) { return $x; }; var_dump($f()); }
copy_it(); pass(); element(); property(); capture();
"#,
        "NULL\nNULL\nNULL\nNULL\nNULL\n",
    );
}

/// A `null` stored on one path only keeps the scalar on the other path.
#[test]
fn test_conditional_null_after_scalar_keeps_both_values() {
    assert_clean(
        r#"<?php
function branch(int $n) { $x = 7; if ($n > 1) { $x = null; } return $x; }
function ternary(int $n) { $x = "a" . $n; $x = $n > 1 ? null : "b" . $n; return $x; }
function pick(int $n) { $x = 7; switch ($n) { case 2: $x = null; break; default: $x = 8; } return $x; }
var_dump(branch(1), branch(2), ternary(1), ternary(2), pick(1), pick(2));
"#,
        "int(7)\nNULL\nstring(2) \"b1\"\nNULL\nint(8)\nNULL\n",
    );
}

/// A nullable value stored by one iteration is read back as `null` by the next one.
#[test]
fn test_nullable_store_in_loop_reaches_next_iteration() {
    assert_clean(
        r#"<?php
function maybe(int $i): ?int { return $i > 0 ? $i : null; }
function ints(int $n) { $x = 0; for ($i = 0; $i < $n; $i++) { var_dump($x); $x = maybe($i); } return $x; }
function strings(int $n) { $x = "a"; for ($i = 0; $i < $n; $i++) { var_dump($x); $x = $i > 0 ? "b" . $i : null; } return $x; }
function floats(int $n) { $x = 1.5; $i = 0; while ($i < $n) { var_dump($x); $x = $i > 0 ? 2.5 : null; $i++; } return $x; }
function toggle(int $n) { $x = 0; for ($i = 0; $i < $n; $i++) { $x = $x === null ? 1 : null; } return $x; }
var_dump(ints(0), ints(3), strings(0), strings(3), floats(0), floats(3), toggle(2), toggle(3));
"#,
        concat!(
            "int(0)\nNULL\nint(1)\n",
            "string(1) \"a\"\nNULL\nstring(2) \"b1\"\n",
            "float(1.5)\nNULL\nfloat(2.5)\n",
            "int(0)\nint(2)\nstring(1) \"a\"\nstring(2) \"b2\"\nfloat(1.5)\nfloat(2.5)\nint(1)\nNULL\n",
        ),
    );
}

/// A loop value that is always `null` without being the literal reaches the next iteration too.
#[test]
fn test_non_literal_null_in_loop_reaches_next_iteration() {
    assert_clean(
        r#"<?php
function nil() { return null; }
function called(int $n) { $x = 7; for ($i = 0; $i < $n; $i++) { var_dump($x); $x = nil(); } return $x; }
function copied(int $n) { $x = "a"; $y = null; $i = 0; while ($i < $n) { var_dump($x); $x = $y; $i++; } return $x; }
var_dump(called(0), called(2), copied(0), copied(2));
"#,
        concat!(
            "int(7)\nNULL\nstring(1) \"a\"\nNULL\n",
            "int(7)\nNULL\nstring(1) \"a\"\nNULL\n",
        ),
    );
}

/// A local that held a `null` still serves typed uses once it holds a scalar again.
#[test]
fn test_scalar_after_null_still_reaches_typed_uses() {
    assert_clean(
        r#"<?php
function twice(int $v): int { return $v * 2; }
function guarded(int $n) { $x = 3; if ($n > 1) { $x = null; } if ($x) { return twice($x); } return -1; }
function step(int $n) { $x = 3; if ($n > 1) { $x = null; } $x++; return $x; }
function add(int &$a): void { $a += 2; }
function reused() { $x = 0; $x = null; $x = 2; add($x); return $x; }
var_dump(guarded(1), guarded(2), step(1), step(2), reused());
"#,
        "int(6)\nint(-1)\nint(4)\nint(1)\nint(4)\n",
    );
}

/// A local that only some paths set to `null` is boxed, so it cannot serve a typed by-reference
/// parameter: the callee would read the `null` as a raw integer.
#[test]
fn test_conditional_null_and_typed_reference_argument_are_refused() {
    let error = compile_cli_file_with_flags_expect_failure(
        r#"<?php
function add(int &$a): void { $a += 2; }
function go(int $n) { $x = 1; if ($n > 1) { $x = null; } add($x); return $x; }
var_dump(go($argc));
"#,
        &[],
    );
    assert!(error.contains("cannot bind typed by-reference storage from a mixed"), "{error}");
}

/// `++` and `--` through a closure that captured a typed by-reference parameter release the box
/// they read from the raw cell.
#[test]
fn test_captured_reference_parameter_step_is_clean() {
    assert_clean(
        r#"<?php
function up(int &$a): void { $f = function () use (&$a) { $a++; ++$a; }; $f(); $f(); }
function down(int &$a): void { $f = function () use (&$a) { $a--; return --$a; }; $f(); }
function half(float &$a): void { $f = function () use (&$a) { $a++; }; $f(); }
function go(int $n) { $i = $n; up($i); echo $i, "\n"; down($i); echo $i, "\n"; $d = 0.5; half($d); echo $d, "\n"; }
go(1);
"#,
        "5\n3\n1.5\n",
    );
}

/// The step releases that box once when a class with overloaded operators is available, because
/// the operator dispatch then handles the same operand.
#[test]
fn test_captured_reference_parameter_step_with_operator_class_is_clean() {
    assert_clean(
        r#"<?php
function num(string $s) { return new BcMath\Number($s); }
function up(int &$a): void { $f = function () use (&$a) { $b = $a++; echo $b, "\n"; return $a++; }; var_dump($f(), $f()); }
function down(int &$a): void { $f = function () use (&$a) { $a--; --$a; }; $f(); }
function boxed(mixed $m) { $old = $m++; ++$m; return $old . "|" . $m; }
function go(int $n) { $x = $n; up($x); down($x); echo $x, "\n"; }
go(1);
echo boxed(num("5")), "\n", boxed(3), "\n";
"#,
        "1\n3\nint(2)\nint(4)\n3\n5|7\n3|5\n",
    );
}

/// A function typed as returning nothing but `null` releases the boxed `null` of its `return`.
#[test]
fn test_boxed_null_dropped_by_return_is_clean() {
    assert_clean(
        r#"<?php
function plain() { $f = function () { return null; }; return $f(); }
function protect() { $f = function () { return null; }; try { return $f(); } finally { echo "f\n"; } }
var_dump(plain(), protect());
"#,
        "f\nNULL\nNULL\n",
    );
}

/// A `null` stored in a loop is still `null` when a later iteration returns it from inside the
/// loop, and a copy that a guard proved non-null keeps its scalar.
#[test]
fn test_nullable_store_in_loop_is_returned_from_the_loop() {
    assert_clean(
        r#"<?php
function maybe(int $i) { return $i > 0 ? $i : null; }
function called(int $n) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = maybe($i); } return 9; }
function copied(int $n) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $y = maybe($i); $x = $y; } return 9; }
function guarded(int $n) { $x = 5; for ($i = 0; $i < $n; $i++) { $y = maybe($i); if ($y === null) { continue; } if ($i == 2) { return $x; } $x = $y; } return 9; }
var_dump(called($argc + 2), copied($argc + 2), guarded($argc + 2));
"#,
        "NULL\nNULL\nint(1)\n",
    );
}

/// A guard only excludes `null` where it holds: a test elsewhere in the loop, or one that a
/// `do … while` runs after its body, does not make a later copy non-null.
#[test]
fn test_guard_elsewhere_in_loop_does_not_hide_a_null_store() {
    assert_clean(
        r#"<?php
function before(int $n, ?int $y) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } if ($y === null) { echo "null\n"; } $x = $y; } return 9; }
function other(int $n, ?int $y) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } if ($y !== null) { echo "set\n"; } else { $x = $y; } } return 9; }
function nested(int $n, ?int $y) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } foreach ([1] as $j) { if ($y === null) { continue; } echo $j; } $x = $y; } return 9; }
function after(int $n, ?int $y) { $x = 5; $i = 0; do { if ($i == 1) { return $x; } $x = $y; $i++; } while ($y !== null || $i < $n); return 9; }
function filled(int $n, ?int $y) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } if ($y === null) { $y = 3; } $x = $y; } return 9; }
$n = $argc + 1;
var_dump(before($n, null), other($n, null), nested($n, null), after($n, null), filled($n, null));
"#,
        "null\nNULL\nNULL\nNULL\nNULL\nint(3)\n",
    );
}

/// A `null` keeps its value through another scalar local, a literal store or a source the loop
/// rewrites, also when the copy runs before the store that a later iteration reads.
#[test]
fn test_null_store_reaches_a_scalar_through_other_loop_stores() {
    assert_clean(
        r#"<?php
function clear(?int &$r) { $r = null; }
function chain(int $n, ?int $v) { $x = 5; $y = 6; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $y = $v; $x = $y; } return 9; }
function literal(int $n) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $x = null; } return 9; }
function later(int $n, ?int $v) { $x = 5; $y = 6; for ($i = 0; $i < $n; $i++) { if ($i == 2) { return $x; } $x = $y; $y = $v; } return 9; }
function by_ref(int $n, ?int $v) { $x = 5; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } if ($v === null) { $v = 1; } clear($v); $x = $v; } return 9; }
function guarded(int $n, ?int $v) { $x = 5; $y = 6; for ($i = 0; $i < $n; $i++) { if ($i == 1) { return $x; } $y = $v; if ($y !== null) { $x = $y; } } return 9; }
$n = $argc + 1;
var_dump(chain($n, null), literal($n), later($n + 1, null), by_ref($n, null), guarded($n, null));
"#,
        "NULL\nNULL\nNULL\nNULL\nint(5)\n",
    );
}
