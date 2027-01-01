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
//! - `mixed` operands choose the string or the integer form from their run-time values.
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

/// Untyped, nullable and union operands: two strings work byte by byte, other pairs as integers.
#[test]
fn test_string_bitwise_mixed_operands_pick_the_form_at_run_time() {
    let out = compile_and_run(
        r#"<?php
function both($a, $b): mixed { return $a ^ $b; }
function nullable(?string $a, string|int $b): mixed { return $a & $b; }
function flip(mixed $a): mixed { return ~$a; }
var_dump(bin2hex(both("ab", "  ")), both(5, 3), both("5", 3), both(true, "6"));
var_dump(bin2hex(nullable("abc", "ab")), nullable("7", 3));
var_dump(bin2hex(flip("ab")), flip(5));
foreach ([null, true, [1], new stdClass] as $bad) {
    try { flip($bad); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
"#,
    );
    assert_eq!(out, r##"string(4) "4142"
int(6)
int(6)
int(7)
string(4) "6162"
int(3)
string(4) "9e9d"
int(-6)
Cannot perform bitwise not on null
Cannot perform bitwise not on true
Cannot perform bitwise not on array
Cannot perform bitwise not on stdClass
"##);
}

/// Literals, properties, constants, branches and closures store the string, not an integer.
#[test]
fn test_string_bitwise_results_keep_their_type_in_storage() {
    let out = compile_and_run(
        r#"<?php
class Mask {
    const BASE = "ab" ^ "  ";
    public $any;
    public string $text = "";
    public array $list = [];
    function __construct(string $a, string $b) {
        $this->any = $a ^ $b;
        $this->text = $a | $b;
        $this->list["and"] = $a & $b;
        $this->list[] = ~$a;
        $this->text &= "__";
        $this->any |= "    ";
    }
}
define("KEY", "ab");
const PADDED = "a" | "\x00b";
$a = str_repeat("a", $argc);
$b = str_repeat("B", $argc);
$mask = new Mask($a, $b);
var_dump($mask->any, $mask->text, bin2hex($mask->list["and"] . $mask->list[0]), Mask::BASE, PADDED, bin2hex(KEY ^ $a));
$map = ["k" => $a | $b, "n" => ["m" => $a ^ $b]];
$list = [$a & $b, 5 & $argc];
var_dump($map["k"], $map["n"]["m"], $list);
$chosen = $argc > 0 ? $a ^ $b : 7;
$matched = match (true) { $argc > 5 => 1, default => $a | "  " };
$join = fn($x, $y) => $x | $y;
var_dump($chosen, $matched, $join($a, $b), bin2hex($a ^ $a));
[$first, [$second]] = [$a ^ $b, [$a | $b]];
var_dump($first, $second, strlen($a ^ $b) . ":" . ($a | $b));
"#,
    );
    assert_eq!(out, r##"string(4) "#   "
string(1) "C"
string(4) "409e"
string(2) "AB"
string(2) "ab"
string(2) "00"
string(1) "c"
string(1) "#"
array(2) {
  [0]=>
  string(1) "@"
  [1]=>
  int(1)
}
string(1) "#"
string(2) "a "
string(1) "c"
string(2) "00"
string(1) "#"
string(1) "c"
string(3) "1:c"
"##);
}

/// Lengths around the eight-byte step of the native routine, and a long string.
#[test]
fn test_string_bitwise_long_strings_cover_every_length() {
    let out = compile_and_run(
        r#"<?php
foreach ([1, 7, 8, 9, 15, 16, 17, 1000] as $n) {
    $a = str_repeat("aZ3", $n);
    $b = str_repeat("\x0f\xf0", $n);
    $short = substr($b, 0, $n);
    echo $n, ' ', md5($a ^ $b), ' ', md5($a & $short), ' ', md5($a | $short), ' ', md5($short | $a), ' ', md5(~$a), "\n";
}
"#,
    );
    assert_eq!(out, r##"1 64d72c86356e3382316c9650e8f4646f 55a54008ad1ba589aa210d2629c1df41 04c9427bcd7d93c0a28a585bc288c485 04c9427bcd7d93c0a28a585bc288c485 e3d5885eeb1e7f6ee072dac7dd2455c6
7 bb188c24ced1ac1f748848bd99d8d296 316c4d95f55c00cd2c8944477b471516 646d98d54e25db971c4609ae086e9722 646d98d54e25db971c4609ae086e9722 5023e00e0b317d6c7387fd3f6f9ee4b7
8 9995adbd3176a302cff5eaaec16a67ea 5470be6b09d568968ab128a193940507 2c9c06ec20e1628416e40bfc51d8cbc8 2c9c06ec20e1628416e40bfc51d8cbc8 fcd15b85482b6526a0c1de4e406b9276
9 a20e021655f6f29ddf09a7790273299b 4920674c085cc009e976eb533af892e3 8d54a24aa1290253f75752ae27b30655 8d54a24aa1290253f75752ae27b30655 157b8f8a18c21aaebaccf3bfb34be882
15 e13e4e262e15174c9619c7d7b1b7b140 b76a1ce296b256c68e984a28a2858845 b2da3b769ef95dabda715e3511855254 b2da3b769ef95dabda715e3511855254 db13184d75b5639eda8f609f4f5f66fb
16 e2ec114dbc33f15b89aa40c0101a6800 b651f2aa089c848900381c94f1d892af 1468e7c21f7fe9f565957c760a69f736 1468e7c21f7fe9f565957c760a69f736 a227f447ab2aa715d3935a8b2d873fe3
17 ff9e01b6ec5785abed019045b6e46448 c7c1afcd104e860eed68d47745c8da38 5024c9b5c790c2b5e927dd75d41a1217 5024c9b5c790c2b5e927dd75d41a1217 7f422c8037c7ac4b2ad39f1ffb00b8d9
1000 96987afd5a7c76828c47af97099b1ad4 6f04a1e79f90e87a40a345893efbc8fa 181137e34408dce4b605f053229c559a 181137e34408dce4b605f053229c559a 2519461b0c9889487487998e31fed477
"##);
}

/// `eval()` applies the same rule to its boxed values.
#[test]
fn test_string_bitwise_in_eval_works_on_strings() {
    let out = compile_and_run(
        r#"<?php
$a = "ab";
$b = "  x";
eval('$r = [$a ^ $b, $a | $b, $a & $b, bin2hex(~$a), 5 ^ 3, "6" & 3]; $a ^= "  ";');
var_dump($r, $a);
"#,
    );
    assert_eq!(out, r##"array(6) {
  [0]=>
  string(2) "AB"
  [1]=>
  string(3) "abx"
  [2]=>
  string(2) "  "
  [3]=>
  string(4) "9e9d"
  [4]=>
  int(6)
  [5]=>
  int(2)
}
string(2) "AB"
"##);
}

/// Boxed operands, stored results and a conversion that throws release everything.
#[test]
fn test_string_bitwise_mixed_results_leave_no_leak() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function both(mixed $a, mixed $b): mixed { return $a ^ $b; }
function refuse(mixed $a): mixed { return ~$a; }
$total = 0;
for ($i = 0; $i < 40; $i++) {
    $a = str_repeat("a", 30 + $i);
    $b = str_repeat("b", 32);
    $row = ["x" => both($a, $b), "y" => $a | $b, "z" => both($i, 3)];
    $total += strlen($row["x"]) + strlen($row["y"]) + $row["z"];
    try { refuse([$a]); } catch (TypeError $e) { $total++; }
}
echo $total, "\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, r#"4080
"#, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An array literal rebuilt in a loop keeps the element storage its first read was compiled for,
/// whether the operator is the element itself, an operand or a branch of it.
#[test]
fn test_string_bitwise_elements_of_an_array_rebuilt_in_a_loop() {
    let out = compile_and_run(
        r##"<?php
function xors(mixed $a, mixed $b) { $row = [0]; for ($i = 0; $i < 2; $i++) { echo $row[0], ","; $row = [$a ^ $b]; } echo "\n"; }
xors(5, 3); xors("ab", "  ");
function keyed(mixed $a, mixed $b) { $row = ["k" => 0]; for ($i = 0; $i < 2; $i++) { echo $row["k"], ","; $row = ["k" => $a & $b]; } echo "\n"; }
keyed(6, 3); keyed("ab", "ab");
function flipped(mixed $a) { $row = ["k" => 0]; for ($i = 0; $i < 2; $i++) { echo $row["k"], ","; $row = ["k" => ~$a]; } echo "\n"; }
flipped(5); flipped(~"no");
function chosen(mixed $a, mixed $b, bool $c) { $row = ["k" => 0]; for ($i = 0; $i < 2; $i++) { echo $row["k"], ","; $row = ["k" => $c ? $a | $b : 7]; } echo "\n"; }
chosen(6, 1, true); chosen("a", "b", true); chosen(6, 1, false);
function nested(mixed $a, mixed $b) { $row = ["k" => 0]; for ($i = 0; $i < 2; $i++) { echo $row["k"], ","; $row = ["k" => ($a ^ $b) ^ $b]; } echo "\n"; }
nested(6, 1); nested("ab", "xy");
function floats(int|float $a, mixed $b) { $row = ["k" => 0]; for ($i = 0; $i < 2; $i++) { echo $row["k"], ","; $row = ["k" => $a ^ $b]; } echo "\n"; }
floats(6, 1);
function matched(mixed $a, mixed $b, int $c) { $row = ["k" => 0]; for ($i = 0; $i < 2; $i++) { echo $row["k"], ","; $row = ["k" => match ($c) { 1 => $a ^ $b, 2 => $c > 5 ? ~$a : $a & $b, default => 7 }]; } echo "\n"; }
matched("ab", "  ", 1); matched("ab", "ab", 2); matched(6, 1, 3);
"##,
    );
    assert_eq!(out, r##"0,6,
0,AB,
0,2,
0,ab,
0,-6,
0,no,
0,7,
0,c,
0,7,
0,6,
0,ab,
0,7,
0,AB,
0,ab,
0,7,
"##);
}

/// Typing a chain must not type its operands twice per level: this one would never finish.
#[test]
fn test_string_bitwise_long_chain_compiles_in_linear_time() {
    let chain = vec!["$n"; 60].join(" | ");
    let sums = vec!["$n"; 60].join(" + ");
    let out = compile_and_run(&format!(
        r##"<?php function f(int $n) {{ return [{chain}, ($n > 5 ? {chain} : 7), ({sums}) ^ $n]; }}
echo implode(",", f($argc));"##
    ));
    assert_eq!(out, "1,7,61");
}

/// A hash rebuilt in a loop reads back the result of `&`, `|`, `^` and `~` whatever kind of expression
/// gives the operand: storage typed `int` printed the address of the string instead.
#[test]
fn test_loop_rebuilt_hash_keeps_bitwise_results_of_any_operand() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class P { public static $s = "ab"; public $d = "cd"; public ?P $next = null; }
function f(mixed $m, mixed $t, P $p, string $name): void {
    $a = ["k" => 0]; $b = ["k" => 0]; $c = ["k" => 0]; $d = ["k" => 0]; $e = ["k" => 0]; $g = ["k" => 0];
    for ($i = 0; $i < 3; $i++) {
        echo json_encode([$a["k"], $b["k"], $c["k"], $d["k"], $e["k"], $g["k"]]), "\n";
        $a = ["k" => @$m | $t];
        $b = ["k" => ($q = $m) & $t];
        $c = ["k" => P::$s | $t];
        $d = ["k" => $p?->d ^ $t];
        $e = ["k" => $p->$name | $t];
        $g = ["k" => ~@$m & @$t];
    }
}
$p = new P;
f("ab", "  ", $p, "d");
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "[0,0,0,0,0,0]\n",
            "[\"ab\",\"  \",\"ab\",\"CD\",\"cd\",\"\\u0000\\u0000\"]\n",
            "[\"ab\",\"  \",\"ab\",\"CD\",\"cd\",\"\\u0000\\u0000\"]\n",
        )
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// An untyped property whose default is an int array keeps int elements when a method assigns it a
/// literal of bitwise results.
#[test]
fn test_untyped_int_array_properties_take_bitwise_results() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class H { public $h = [0, 1]; public $m = ["a" => 0]; public static $s = [0];
  function set($a, $b): void { $this->h = [$a ^ $b, $a & $b]; $this->m = ["a" => $a | $b]; self::$s = [$a & $b]; }
  function ints(): array { $this->h = [7]; return $this->h; } }
$h = new H; echo json_encode([$h->h, $h->m, H::$s]), "\n";
$h->set(12, 10); echo json_encode([$h->h, $h->m, H::$s]), "\n";
echo json_encode($h->ints()), "\n";
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "[[0,1],{\"a\":0},[0]]\n",
            "[[6,8],{\"a\":14},[8]]\n",
            "[7]\n",
        )
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// A branch that gives a bitwise result in one arm and a negated int in the other is boxed.
#[test]
fn test_loop_hash_branches_mix_bitwise_and_negated_values() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function f(mixed $m, mixed $t): void { $k = ["k" => 0]; $n = [[0]]; for ($i = 0; $i < 3; $i++) { echo json_encode([$k["k"], $n[0][0]]), "\n"; $k = ["k" => $i > 0 ? ($m & $t) : -$i]; $n = [[$i > 0 ? -$i : ($m | $t)]]; } }
f(12, 10); f("ab", "  ");
function h(int $a, int $b): int { $k = ["k" => 1]; for ($i = 0; $i < 5; $i++) { $k = ["k" => ($k["k"] ^ $a) & $b]; } return $k["k"]; }
echo h(1234, 0xffff), "\n";
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "[0,0]\n",
            "[0,14]\n",
            "[8,-1]\n",
            "[0,0]\n",
            "[0,\"ab\"]\n",
            "[\"  \",-1]\n",
            "1235\n",
        )
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// A static int array is read with that type by the next call, so integer results are stored as ints.
#[test]
fn test_static_int_arrays_keep_integer_bitwise_results() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function a(mixed $x, mixed $y) { static $q = [0]; $o = $q[0]; $q = [$x & $y]; return $o; } echo a(12,10), a(6,3), a(1,1), "\n";
function b($x, $y) { static $q = ["k" => 0]; for ($i = 0; $i < 2; $i++) { echo $q["k"], ","; $q = ["k" => $x | $y]; } } b(12, 3); b(1, 2); echo "\n";
function c(mixed $x, bool $f) { static $q = [0]; $o = $q[0]; $q = [$f ? $x ^ $x : 5]; return $o; } echo c(3, false), c(3, true), c(3, true), "\n";
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "082\n",
            "0,15,15,3,\n",
            "050\n",
        )
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Only the stored elements of a static int array are kept as ints, not a literal inside a call.
#[test]
fn test_static_int_array_elements_leave_nested_literals_alone() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function a(string $s, string $t, int $n) { static $q = [0]; $o = $q[0]; $q = [count([-$n, 1.5]), strlen(implode(",", [$s ^ $t, -$n])), -$n]; return $o . json_encode($q); } echo a("ab", "  ", 4), a("a", " ", 5), "\n";
function d(int $n, bool $c) { static $q = ["k" => 0]; $o = $q["k"]; $q = $c ? ["k" => -$n] : ["k" => $n++]; return $o; } echo d(3, true), d(4, false), d(5, true), "\n";
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "0[2,5,-4]2[2,4,-5]\n",
            "0-34\n",
        )
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// A static int array keeps its raw ints when a nested, chained or condition assignment stores a
/// `mixed` bitwise result, and an untyped property widens to hold one at any depth.
#[test]
fn test_bitwise_elements_in_nested_static_and_property_arrays() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function a(mixed $x, mixed $y) { static $q = [[0]]; $o = $q[0][0]; $q = [[$x & $y]]; return $o; }
echo a(7, 3), a(6, 2), a(1, 1), "\n";
function b(mixed $x, mixed $y) { static $q = [0]; $o = $q[0]; $w = $q = [$x ^ $y]; return $o . $w[0]; }
echo b(7, 3), b(6, 2), "\n";
function c(mixed $x, mixed $y) { static $q = ["x" => [0]]; $o = $q["x"][0]; if (($q = ["x" => [$x | $y]]) && $x) return $o; return -1; }
echo c(4, 3), c(6, 2), "\n";
class A { public $rows = [[0]]; public static $s = [[0]]; function f(mixed $x, mixed $y) { $this->rows = [[$x & $y]]; self::$s = [[$x | $y, ~$x]]; return json_encode([$this->rows, self::$s]); } }
$a = new A; echo $a->f(7, 3), $a->rows[0][0] + 1, "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "032\n",
            "0444\n",
            "07\n",
            "[[[3]],[[7,-8]]]4\n",
        )
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Element writes of a bitwise result in a loop: a static int array stores the int, and a static
/// property that holds an untyped array releases the box it copied from.
#[test]
fn test_loop_element_writes_of_bitwise_results() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class P { public static $s = [0]; }
function f(mixed $m, mixed $n, int $i, bool $c): void {
    static $q = [0];
    for ($j = 0; $j < 2; $j++) { $q = [$i ^ $j]; $q[0] = $m | $n; echo json_encode($q); $q[0] = $c ? $m & $n : 5; }
    echo json_encode($q), "\n";
}
f(12, 10, 1, true); f(7, 2, 3, false);
function p(mixed $m, mixed $n, array $a): void {
    for ($j = 0; $j < 2; $j++) { P::$s = $a; P::$s[0] = $m | $n; P::$s[1] = $m; }
    echo json_encode(P::$s), "\n";
}
p(12, 10, [1, 2]); p("a", "b", ["x", 1]);
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "[14][14][8]\n",
            "[7][7][5]\n",
            "[14,12]\n",
            "[\"c\",\"a\"]\n",
        )
    );
}
