//! Purpose:
//! End-to-end regressions for the storage of array literal elements, and of branch values, whose
//! type follows an operand: `-$x`, `+$x`, `$x * 1`, `++$x` and `$x--`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every operand is a parameter, so constant folding cannot type the element.
//! - Expected output comes from PHP 8.5.

use crate::support::*;

/// `-$x`, `+$x`, `$x * 1`, `++$x` and `$x--` keep the float, string or overflowed value they give as
/// literal elements. The typers read the syntactic `int`, so `[-$n]` with 2.5 held `-2`.
#[test]
fn test_literal_elements_keep_the_type_of_unary_and_identity_arithmetic() {
    let out = compile_and_run(
        r#"<?php
function show(mixed ...$values): void {
    foreach ($values as $value) { echo var_export($value, true), " "; }
    echo "\n";
}
function values(mixed $n, float $f, string $s, int $i, bool $c): void {
    $list = [-$n, +$n, $f * 1, $s + 0, $f - 0, -3];
    show($list[0], $list[1], $list[2], $list[3], $list[4], $list[5]);
    $keyed = ["neg" => -$n, "int" => -$i, "pos" => +$s];
    show($keyed["neg"], $keyed["int"], $keyed["pos"]);
    show([++$i][0], [$f++][0], ["k" => $n--]["k"], [--$f][0], [$s++][0]);
}
values(2.5, 1.25, "7", PHP_INT_MIN, true);
values("3", -0.5, "8.5", PHP_INT_MAX, false);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "-2.5 2.5 1.25 7 1.25 -3 \n",
            "-2.5 9.223372036854776E+18 7 \n",
            "-9223372036854775807 1.25 2.5 1.25 '7' \n",
            "-3 3 -0.5 8.5 -0.5 -3 \n",
            "-3 -9223372036854775807 8.5 \n",
            "9.223372036854776E+18 -0.5 '3' -0.5 '8.5' \n",
        )
    );
}

/// The same expressions as the arm of a ternary or a `match`, whose merge read the same `int`.
#[test]
fn test_branches_keep_the_type_of_unary_and_identity_arithmetic() {
    let out = compile_and_run(
        r#"<?php
function pick(mixed $n, float $f, bool $c): void {
    echo var_export($c ? -$n : 1, true), " ", var_export($c ? $f * 1 : 0, true), " ";
    echo var_export(match (true) { $c => +$n, default => 0 }, true), " ";
    echo var_export($c ? ++$n : 1, true), "\n";
}
pick(2.5, 1.25, true);
pick("3", 1.25, true);
pick(2.5, 1.25, false);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "-2.5 1.25 2.5 3.5\n",
            "-3 1.25 3 4\n",
            "1 0 0 1\n",
        )
    );
}

/// A loop that rebuilds a literal from `-$n` or `+$n` widens the storage its first iteration reads,
/// alone and as a ternary arm, and releases every boxed element.
#[test]
fn test_loop_rebuilt_literals_keep_the_type_of_unary_arithmetic() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function rebuild(mixed $n, bool $c): void {
    $keyed = ["k" => 0];
    $list = [0];
    $branch = ["k" => 0];
    for ($i = 0; $i < 3; $i++) {
        echo var_export($keyed["k"], true), " ", var_export($list[0], true), " ";
        echo var_export($branch["k"], true), "\n";
        $keyed = ["k" => -$n];
        $list = [+$n];
        $branch = ["k" => $c ? -$n : 1];
        $n++;
    }
}
rebuild(2.5, true);
rebuild("4", false);
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "0 0 0\n",
            "-2.5 2.5 -2.5\n",
            "-3.5 3.5 -3.5\n",
            "0 0 0\n",
            "-4 4 1\n",
            "-5 5 1\n",
        )
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}
