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

/// Run-time operands PHP cannot convert throw its `TypeError` with both type names, for every way
/// the other operand can be typed; numeric prefixes, null, booleans and floats still convert.
#[test]
fn test_bitwise_refuses_unsupported_run_time_operands() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function attempt(callable $f): void {
    try { echo json_encode($f()), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
function both(mixed $a, mixed $b) { return $a & $b; }
function shift(mixed $a, int $by) { return $a << $by; }
function mask(mixed $a) { return $a & 3; }
function flagged(mixed $a) { return 4 | $a; }
function nullable(mixed $a, ?int $b) { return $a ^ $b; }
function compound(mixed $a) { $a |= 1; $a >>= 1; return $a; }
function guarded(mixed $a) { try { $r = $a & 1; return "kept"; } catch (TypeError $e) { return "caught"; } }
class Plain { public $flags; }
function property(mixed $v) { $p = new Plain; $p->flags = $v; $p->flags |= 2; return $p->flags; }
$file = fopen("php://memory", "r");
foreach (["abc", "", "+", ".", " -5x", ".5", "\v6", [1], new Plain, $file, null, true, 6.0] as $value) {
    attempt(fn() => mask($value));
    attempt(fn() => shift($value, 1));
    attempt(fn() => flagged($value));
}
attempt(fn() => both("abc", 1));
attempt(fn() => both(true, "abc"));
attempt(fn() => both([1], 1.5));
attempt(fn() => both(null, new class {}));
attempt(fn() => nullable("x", null));
attempt(fn() => nullable("6", 3));
attempt(fn() => compound("q"));
attempt(fn() => compound("6"));
attempt(fn() => property("on"));
echo guarded("q"), guarded("1"), "\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "Unsupported operand types: string & int\n",
            "Unsupported operand types: string << int\n",
            "Unsupported operand types: string | int\n",
            "Unsupported operand types: string & int\n",
            "Unsupported operand types: string << int\n",
            "Unsupported operand types: string | int\n",
            "Unsupported operand types: string & int\n",
            "Unsupported operand types: string << int\n",
            "Unsupported operand types: string | int\n",
            "Unsupported operand types: string & int\n",
            "Unsupported operand types: string << int\n",
            "Unsupported operand types: string | int\n",
            "3\n",
            "-10\n",
            "-1\n",
            "0\n",
            "0\n",
            "4\n",
            "2\n",
            "12\n",
            "6\n",
            "Unsupported operand types: array & int\n",
            "Unsupported operand types: array << int\n",
            "Unsupported operand types: array | int\n",
            "Unsupported operand types: Plain & int\n",
            "Unsupported operand types: Plain << int\n",
            "Unsupported operand types: Plain | int\n",
            "Unsupported operand types: resource & int\n",
            "Unsupported operand types: resource << int\n",
            "Unsupported operand types: resource | int\n",
            "0\n",
            "0\n",
            "4\n",
            "1\n",
            "2\n",
            "5\n",
            "2\n",
            "12\n",
            "6\n",
            "Unsupported operand types: string & int\n",
            "Unsupported operand types: bool & string\n",
            "Unsupported operand types: array & float\n",
            "Unsupported operand types: null & class@anonymous\n",
            "Unsupported operand types: string ^ null\n",
            "5\n",
            "Unsupported operand types: string | int\n",
            "3\n",
            "Unsupported operand types: string | int\n",
            "caughtkept\n",
        ),
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `eval` refuses the same operands with the same messages.
#[test]
fn test_eval_bitwise_refuses_unsupported_operands() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
eval('foreach (["abc", [1], new stdClass, " 6x", true] as $v) {
    try { echo $v & 3, ";"; } catch (TypeError $e) { echo $e->getMessage(), ";"; }
    try { echo 1 << $v, ";"; } catch (TypeError $e) { echo $e->getMessage(), ";"; }
    try { echo 8 | $v, "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}');
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "Unsupported operand types: string & int;Unsupported operand types: int << string;Unsupported operand types: string | int\n",
            "Unsupported operand types: array & int;Unsupported operand types: int << array;Unsupported operand types: array | int\n",
            "Unsupported operand types: stdClass & int;Unsupported operand types: int << stdClass;Unsupported operand types: stdClass | int\n",
            "2;64;14\n",
            "1;2;9\n",
        ),
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
