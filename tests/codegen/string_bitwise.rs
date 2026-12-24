//! Purpose:
//! Integration or regression tests for PHP's bitwise operators on strings: `&`, `|` and `^` on two
//! strings and `~` on one apply byte by byte.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - `^` and `&` cover the shorter operand's length, `|` the longer one's (the shorter padded with
//!   NUL bytes), and `~` flips every byte; the checker used to refuse two strings.
//! - Results print through `bin2hex()` so every byte shows; expected output is reference PHP 8.5's.
//! - Operands come from locals, parameters, compound assignment and a loop, so neither constant
//!   folding nor one storage shape decides the result.

use crate::support::*;

/// The four operators on two strings of unequal lengths.
#[test]
fn test_string_bitwise_operators_apply_byte_by_byte() {
    let out = compile_and_run(
        r#"<?php
$a = "ab\x01cd";
$b = "\xff\x0f\x10";
echo bin2hex($a ^ $b), ' ', bin2hex($a & $b), ' ', bin2hex($a | $b), ' ', bin2hex(~$b), "\n";
"#,
    );
    assert_eq!(out, "9e6d11 610200 ff6f116364 00f0ef\n");
}

/// Compound assignment, empty strings and typed parameters.
#[test]
fn test_string_bitwise_compound_empty_and_parameters() {
    let out = compile_and_run(
        r#"<?php
function x(string $a, string $b): string { return $a ^ $b; }
$c = "key1";
$c ^= "k\x00y\x01";
echo bin2hex($c), "\n";
echo bin2hex("" ^ "abc"), '|', bin2hex("" | "ab"), '|', bin2hex(~""), '|', bin2hex(x("\x00\xff", "\xff\xff")), "\n";
"#,
    );
    assert_eq!(out, "00650030\n|6162||ff00\n");
}

/// A loop folding one string into another, as a key derivation XORs its blocks.
#[test]
fn test_string_bitwise_xor_in_a_loop() {
    let out = compile_and_run(
        r#"<?php
$w = "\x12\x34\x56\x78";
$u = "\x0f\x0f\x0f\x0f";
for ($i = 0; $i < 3; $i++) {
    $w ^= $u;
}
echo bin2hex($w), "\n";
"#,
    );
    assert_eq!(out, "1d3b5977\n");
}

/// The helpers' results and the operands they borrow are released: a clean leak summary.
#[test]
fn test_string_bitwise_results_leave_no_leak() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$key = str_repeat("k", 40);
$block = str_repeat("\x0f", 40);
$sum = 0;
for ($i = 0; $i < 50; $i++) {
    $key ^= $block;
    $mask = ~$key;
    $both = ($key & $block) | $mask;
    $sum += strlen($both);
}
echo $sum, ' ', bin2hex(substr($key, 0, 2)), "\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "2000 6b6b\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Untyped operands decide at run time: two strings combine bytes, anything else is an integer.
#[test]
fn test_bitwise_on_untyped_operands_decides_at_run_time() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function both($a, $b) { return [$a & $b, $a | $b, $a ^ $b]; }
function literal($a) { return $a & "a "; }
$values = ["ab$argc", 6, "12", 2.0, null, true];
$k = $argc - 1;
var_dump(both("ab$argc", "a ")[0], bin2hex(both("ab", "  c")[1]), bin2hex(both("ab", "b")[2]));
var_dump(both(6, 3) === [2, 7, 5], both($values[$k + 2], 10)[0], both($values[$k + 5], $values[$k + 1])[0]);
var_dump($values[$k] & $values[$k + 2], $values[$k + 1] & $values[$k + 3], literal($values[$k]));
$x = $values[$k];
$x ^= "   ";
var_dump($x, $argc > 0 ? $values[$k] & "a" : 0, [$values[$k] | "", 5]);
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "string(2) \"a \"\nstring(6) \"616263\"\nstring(2) \"03\"\n",
            "bool(true)\nint(8)\nint(0)\n",
            "string(2) \"!\"\"\nint(2)\nstring(2) \"a \"\n",
            "string(3) \"AB\u{11}\"\nstring(1) \"a\"\narray(2) {\n  [0]=>\n  string(3) \"ab1\"\n  [1]=>\n  int(5)\n}\n",
        ),
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `~` on an untyped operand complements an integer, a float or bytes and refuses the rest.
#[test]
fn test_bitwise_not_on_untyped_operand() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function flip(mixed $a) { return ~$a; }
foreach ([5, "ab", 5.0, "", PHP_INT_MAX, null, true, [1], new stdClass] as $value) {
    try {
        $flipped = flip($value);
        echo is_string($flipped) ? bin2hex($flipped) : var_export($flipped, true), "\n";
    } catch (TypeError $error) {
        echo $error->getMessage(), "\n";
    }
}
echo implode(",", array_map(fn($x) => ~$x, [1, 2])), "\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "-6\n9e9d\n-6\n\n-9223372036854775807-1\n",
            "Cannot perform bitwise not on null\nCannot perform bitwise not on true\n",
            "Cannot perform bitwise not on array\nCannot perform bitwise not on stdClass\n",
            "-2,-3\n",
        ),
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Union-typed operands and typed strings in literals and merges keep their bytes.
#[test]
fn test_bitwise_on_unions_literals_and_merges() {
    let out = compile_and_run(
        r#"<?php
function u(int|string $a, int|string $b) { return $a & $b; }
function l(string $a, string $b) { return [$a ^ $b, ~$a === ~$b, "k" => $a & $b]; }
function m(string $a, bool $c) { return $c ? $a & "a" : 7; }
var_dump(u("ab", "a "), u(6, "3"), u("6", "3"));
$list = l("ab", "a ");
var_dump(bin2hex($list[0]), $list[1], $list["k"], m("abc", true), m("abc", false));
"#,
    );
    assert_eq!(
        out,
        "string(2) \"a \"\nint(2)\nstring(1) \"2\"\nstring(4) \"0042\"\nbool(false)\nstring(2) \"a \"\nstring(1) \"a\"\nint(7)\n"
    );
}

/// The byte-wise helpers and the boxed helpers of internal operator classes can request each
/// other: a program that uses `BcMath\Number` beside string operands still builds.
#[test]
fn test_string_bitwise_beside_internal_operator_objects() {
    let out = compile_and_run(
        r#"<?php
function typed(string $a, string $b) { return $a & $b; }
function untyped($a, $b) { return $a | $b; }
$number = new BcMath\Number("5");
echo typed("ab", "b"), untyped("a", " b"), untyped($argc, 2), " ", (string) ($number + 1), "\n";
"#,
    );
    assert_eq!(out, "`ab3 6\n");
}

/// Counters the checker proves to be integers and a parameter that may hold a string give PHP's
/// results in one body. `optimizer::buffer_access` checks that the counters stay inline.
#[test]
fn test_bitwise_on_counters_beside_an_untyped_parameter() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function fold(mixed $seed, int $rows): mixed {
    $total = 0;
    for ($i = 0; $i < $rows; $i++) {
        for ($j = 0; $j < $rows; $j++) { $total = ($total | ($i ^ $j)) & 0xffff; }
    }
    return $seed ^ $seed | ($seed & $seed);
}
echo fold("ab", 9), ",", fold(6, 9), "\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "ab,6\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
