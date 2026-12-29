//! Purpose:
//! Integration or regression tests for builtin arguments whose type is only known at run time:
//! `abs()`, `range()`, `min()`/`max()`, `number_format()`, `str_replace()`, `file_put_contents()`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected output is reference PHP 8.5's. Diagnostics go to an error handler, so their text and
//!   order are compared too.
//! - `mixed` parameters keep constant folding and static types from deciding the conversion.

use crate::support::*;

/// A runtime-typed `abs()` argument follows PHP's `int|float` parameter rules.
#[test]
fn test_builtin_arguments_abs_reads_numeric_strings_and_refuses_other_values() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $message): bool { echo "[", $message, "]\n"; return true; });
class S { function __toString(): string { return "7"; } }
function a(mixed $v): void { try { var_dump(abs($v)); } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
foreach ([-5, -2.5, "-3", "-3.5", " 4", "4 ", "3x", "", "x", true, false, null, [1], new S, new stdClass, PHP_INT_MIN, "-9223372036854775808", "1e3", fn() => 1, -0.0] as $v) a($v);
function s(string $v): mixed { return abs($v); } var_dump(s("-12"), s("-1.25"));
function u(int|string $v): mixed { return abs($v); } var_dump(u("-8"), u(-9));
function n(?int $v): mixed { return abs($v); } var_dump(n(-4));
$x = $argc - 5; var_dump(abs($x), abs($x - 2), abs($x * 1.5));
try { abs("nope" . $argc); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, r#"int(5)
float(2.5)
int(3)
float(3.5)
int(4)
int(4)
abs(): Argument #1 ($num) must be of type int|float, string given
abs(): Argument #1 ($num) must be of type int|float, string given
abs(): Argument #1 ($num) must be of type int|float, string given
int(1)
int(0)
[abs(): Passing null to parameter #1 ($num) of type int|float is deprecated]
int(0)
abs(): Argument #1 ($num) must be of type int|float, array given
abs(): Argument #1 ($num) must be of type int|float, S given
abs(): Argument #1 ($num) must be of type int|float, stdClass given
float(9.223372036854776E+18)
float(9.223372036854776E+18)
float(1000)
abs(): Argument #1 ($num) must be of type int|float, Closure given
float(0)
int(12)
float(1.25)
int(8)
int(9)
int(4)
int(4)
int(6)
float(6)
abs(): Argument #1 ($num) must be of type int|float, string given
"#);
}

/// Under `strict_types`, numeric strings, bools, null and `Stringable` objects are refused.
#[test]
fn test_builtin_arguments_strict_types_refuses_scalar_conversions() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
set_error_handler(function (int $no, string $message): bool { echo "[", $message, "]\n"; return true; });
function a(mixed $v): void { try { var_dump(abs($v)); } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
foreach ([-5, -2.5, "-3", true, null] as $v) a($v);
function r(mixed $a, mixed $b, mixed $c = 1): void { try { echo json_encode(range($a, $b, $c)), "\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
r(1, 3); r("1", "3"); r("a", "c"); r(1.5, 3); r(null, 3); r(true, 3); r(1, 9, "2"); r(1, 9, 2.0); r([], 1);
class S { function __toString(): string { return "7"; } }
try { echo str_replace(new S, "b", "x7"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, r#"int(5)
float(2.5)
abs(): Argument #1 ($num) must be of type int|float, string given
abs(): Argument #1 ($num) must be of type int|float, true given
abs(): Argument #1 ($num) must be of type int|float, null given
[1,2,3]
["1","2","3"]
["a","b","c"]
[1.5,2.5]
TypeError: range(): Argument #1 ($start) must be of type string|int|float, null given
TypeError: range(): Argument #1 ($start) must be of type string|int|float, true given
TypeError: range(): Argument #3 ($step) must be of type int|float, string given
[1,3,5,7,9]
TypeError: range(): Argument #1 ($start) must be of type string|int|float, array given
str_replace(): Argument #1 ($search) must be of type array|string, S given
"#);
}

/// Runtime-typed bounds give integers, floats or characters, with PHP's warnings and errors.
#[test]
fn test_builtin_arguments_range_picks_numbers_or_characters_at_run_time() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $message): bool { echo "[", $message, "]\n"; return true; });
class S { function __toString(): string { return "7"; } }
function r(mixed $a, mixed $b, mixed $c = 1): void { try { var_dump(range($a, $b, $c)); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
r(1, 3); r("1", "3"); r("a", "e", 2); r("e", "a"); r(1.5, 3); r(0, 1, 0.25); r("0.5", 2); r(3, 1, -1); r(1, 3, -1); r(1, 3, 0); r(1, 3, 5);
r(null, 2); r(true, 3); r("", 2); r("a", 3); r(3, "a"); r("ab", "c"); r("a", "c", 1.5); r(new S, 9); r([], 1); r(1, new stdClass); r(1, 3, "2"); r(1, 3, "x"); r(1, 3, null);
r(1, 4, 1.0); r(NAN, 1); r(1, INF); r(1, 2, NAN); r(0, 1e10, 0.5); r("5", "5"); r(2.0, 5.0); r("A", "a", 10); r("1", "a");
$n = $argc + 2; var_dump(range(0, $n - 1), range(1, 2, 0.5), range("a", "c"), range(1.0, 3.0), range($n, 1));
$f = 0.5; foreach (range(0, $f * 4, $f) as $v) echo $v, ","; echo "\n";
echo implode(",", array_map(fn($x) => $x * 2, range(1, $n))), array_sum(range(1, $n)), "\n";
var_dump(range(start: "1", end: 3, step: "1"));
"#,
    );
    assert_eq!(out, r#"array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array(3) {
  [0]=>
  string(1) "1"
  [1]=>
  string(1) "2"
  [2]=>
  string(1) "3"
}
array(3) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "c"
  [2]=>
  string(1) "e"
}
array(5) {
  [0]=>
  string(1) "e"
  [1]=>
  string(1) "d"
  [2]=>
  string(1) "c"
  [3]=>
  string(1) "b"
  [4]=>
  string(1) "a"
}
array(2) {
  [0]=>
  float(1.5)
  [1]=>
  float(2.5)
}
array(5) {
  [0]=>
  float(0)
  [1]=>
  float(0.25)
  [2]=>
  float(0.5)
  [3]=>
  float(0.75)
  [4]=>
  float(1)
}
array(2) {
  [0]=>
  float(0.5)
  [1]=>
  float(1.5)
}
array(3) {
  [0]=>
  int(3)
  [1]=>
  int(2)
  [2]=>
  int(1)
}
ValueError: range(): Argument #3 ($step) must be greater than 0 for increasing ranges
ValueError: range(): Argument #3 ($step) cannot be 0
ValueError: range(): Argument #3 ($step) must be less than the range spanned by argument #1 ($start) and argument #2 ($end)
[range(): Passing null to parameter #1 ($start) of type string|int|float is deprecated]
array(3) {
  [0]=>
  int(0)
  [1]=>
  int(1)
  [2]=>
  int(2)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
[range(): Argument #1 ($start) must not be empty, casted to 0]
array(3) {
  [0]=>
  int(0)
  [1]=>
  int(1)
  [2]=>
  int(2)
}
[range(): Argument #2 ($end) must be a single byte string if argument #1 ($start) is a single byte string, argument #1 ($start) converted to 0]
array(4) {
  [0]=>
  int(0)
  [1]=>
  int(1)
  [2]=>
  int(2)
  [3]=>
  int(3)
}
[range(): Argument #1 ($start) must be a single byte string if argument #2 ($end) is a single byte string, argument #2 ($end) converted to 0]
array(4) {
  [0]=>
  int(3)
  [1]=>
  int(2)
  [2]=>
  int(1)
  [3]=>
  int(0)
}
[range(): Argument #1 ($start) must be a single byte, subsequent bytes are ignored]
array(3) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "b"
  [2]=>
  string(1) "c"
}
[range(): Argument #3 ($step) must be of type int when generating an array of characters, inputs converted to 0]
array(1) {
  [0]=>
  float(0)
}
array(3) {
  [0]=>
  int(7)
  [1]=>
  int(8)
  [2]=>
  int(9)
}
TypeError: range(): Argument #1 ($start) must be of type string|int|float, array given
TypeError: range(): Argument #2 ($end) must be of type string|int|float, stdClass given
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(3)
}
TypeError: range(): Argument #3 ($step) must be of type int|float, string given
[range(): Passing null to parameter #3 ($step) of type int|float is deprecated]
ValueError: range(): Argument #3 ($step) cannot be 0
array(4) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
  [3]=>
  int(4)
}
ValueError: range(): Argument #1 ($start) must be a finite number, NAN provided
ValueError: range(): Argument #2 ($end) must be a finite number, INF provided
ValueError: range(): Argument #3 ($step) must be a finite number, NAN provided
ValueError: The supplied range exceeds the maximum array size by 18926258177.0 elements: start=0.0, end=10000000000.0, step=0.5. Max size: 1073741824
array(1) {
  [0]=>
  string(1) "5"
}
array(4) {
  [0]=>
  float(2)
  [1]=>
  float(3)
  [2]=>
  float(4)
  [3]=>
  float(5)
}
array(4) {
  [0]=>
  string(1) "A"
  [1]=>
  string(1) "K"
  [2]=>
  string(1) "U"
  [3]=>
  string(1) "_"
}
array(49) {
  [0]=>
  string(1) "1"
  [1]=>
  string(1) "2"
  [2]=>
  string(1) "3"
  [3]=>
  string(1) "4"
  [4]=>
  string(1) "5"
  [5]=>
  string(1) "6"
  [6]=>
  string(1) "7"
  [7]=>
  string(1) "8"
  [8]=>
  string(1) "9"
  [9]=>
  string(1) ":"
  [10]=>
  string(1) ";"
  [11]=>
  string(1) "<"
  [12]=>
  string(1) "="
  [13]=>
  string(1) ">"
  [14]=>
  string(1) "?"
  [15]=>
  string(1) "@"
  [16]=>
  string(1) "A"
  [17]=>
  string(1) "B"
  [18]=>
  string(1) "C"
  [19]=>
  string(1) "D"
  [20]=>
  string(1) "E"
  [21]=>
  string(1) "F"
  [22]=>
  string(1) "G"
  [23]=>
  string(1) "H"
  [24]=>
  string(1) "I"
  [25]=>
  string(1) "J"
  [26]=>
  string(1) "K"
  [27]=>
  string(1) "L"
  [28]=>
  string(1) "M"
  [29]=>
  string(1) "N"
  [30]=>
  string(1) "O"
  [31]=>
  string(1) "P"
  [32]=>
  string(1) "Q"
  [33]=>
  string(1) "R"
  [34]=>
  string(1) "S"
  [35]=>
  string(1) "T"
  [36]=>
  string(1) "U"
  [37]=>
  string(1) "V"
  [38]=>
  string(1) "W"
  [39]=>
  string(1) "X"
  [40]=>
  string(1) "Y"
  [41]=>
  string(1) "Z"
  [42]=>
  string(1) "["
  [43]=>
  string(1) "\"
  [44]=>
  string(1) "]"
  [45]=>
  string(1) "^"
  [46]=>
  string(1) "_"
  [47]=>
  string(1) "`"
  [48]=>
  string(1) "a"
}
array(3) {
  [0]=>
  int(0)
  [1]=>
  int(1)
  [2]=>
  int(2)
}
array(3) {
  [0]=>
  float(1)
  [1]=>
  float(1.5)
  [2]=>
  float(2)
}
array(3) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "b"
  [2]=>
  string(1) "c"
}
array(3) {
  [0]=>
  float(1)
  [1]=>
  float(2)
  [2]=>
  float(3)
}
array(3) {
  [0]=>
  int(3)
  [1]=>
  int(2)
  [2]=>
  int(1)
}
0,0.5,1,1.5,2,
2,4,66
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
"#);
}

/// A lone `mixed` argument and unpacked lists of any length.
#[test]
fn test_builtin_arguments_min_max_check_a_lone_or_unpacked_argument_at_run_time() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $message): bool { echo "[", $message, "]\n"; return true; });
function mx(mixed $v): void { try { var_dump(max($v), min($v)); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
foreach ([[1, 5, 3], ["a" => 2.5, "b" => 9], ["x", "y"], [1, "10", 9.5], [], 3, 2.5, "s", null, true, false, new stdClass, [[1, 2]]] as $v) mx($v);
function na(?array $v): void { try { var_dump(max($v)); } catch (Throwable $e) { echo $e->getMessage(), "\n"; } } na([3, 4]); na(null);
function sp(array $v): void { try { var_dump(max(...$v), min(...$v), max(2, ...$v), min(2, 7.5, ...$v)); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
sp([1, 5, 3]); sp([4]); sp([]); sp([[1, 2]]); sp(["b", "a", 3]); sp([1, 2, NAN, 3]); sp([NAN, 1]); sp(["x" => 1, "y" => 2]); sp([null, false, 0, "0"]);
$l = []; for ($i = 0; $i < 6; $i++) $l[] = ($i * 7) % 5; var_dump(max(...$l), min(...$l), max(...[1, 2, 3]), max(...$l, ...[9]));
$s = str_repeat("q", $argc); $w = [$s, $s . "z"]; $m = max(...$w); $w = []; var_dump($m);
$t = json_decode('[3,8,1]'); var_dump(max($t), min($t)); $j = json_decode('{"v":[2,6]}', true); var_dump(max($j["v"]), max(...$j["v"]));
"#,
    );
    assert_eq!(out, r#"int(5)
int(1)
int(9)
float(2.5)
string(1) "y"
string(1) "x"
string(2) "10"
int(1)
ValueError: max(): Argument #1 ($value) must contain at least one element
TypeError: max(): Argument #1 ($value) must be of type array, int given
TypeError: max(): Argument #1 ($value) must be of type array, float given
TypeError: max(): Argument #1 ($value) must be of type array, string given
TypeError: max(): Argument #1 ($value) must be of type array, null given
TypeError: max(): Argument #1 ($value) must be of type array, true given
TypeError: max(): Argument #1 ($value) must be of type array, false given
TypeError: max(): Argument #1 ($value) must be of type array, stdClass given
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
int(4)
max(): Argument #1 ($value) must be of type array, null given
int(5)
int(1)
int(5)
int(1)
TypeError: max(): Argument #1 ($value) must be of type array, int given
ArgumentCountError: max() expects at least 1 argument, 0 given
int(2)
int(1)
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
int(2)
string(1) "b"
int(3)
string(1) "b"
int(2)
int(3)
int(1)
int(3)
int(1)
float(NAN)
float(NAN)
int(2)
int(1)
ArgumentCountError: max() expects at least 1 argument, 0 given
string(1) "0"
NULL
int(2)
NULL
int(4)
int(0)
int(3)
int(9)
string(2) "qz"
int(8)
int(1)
int(6)
int(6)
"#);
}

/// `null` selects the default separator and an empty one writes nothing.
#[test]
fn test_builtin_arguments_number_format_null_and_empty_separators() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $message): bool { echo "[", $message, "]\n"; return true; });
function f(?string $d, ?string $t): void { var_dump(number_format(1234567.891, 2, $d, $t)); }
f(null, null); f(",", "."); f("", ""); f(null, " "); f(",", null); f("", null);
var_dump(number_format(1234.5, 1, null, null), number_format(1234.5, 1, ",", null), number_format(1234.5, 1, "", ""), number_format(0.7), number_format(-1234.567, 2));
function m(mixed $n, mixed $d, mixed $t): void { try { var_dump(number_format($n, 2, $d, $t)); } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
m(1234.5, null, null); m("1234.5", "x", null); m(5000, 7, 8);
$fmt = 'number_format'; var_dump($fmt(1234.5, 1), call_user_func('number_format', 9999.5, 1, ',', '.')); var_dump(number_format(num: 1234.5, thousands_separator: null, decimals: 1));
"#,
    );
    assert_eq!(out, r#"string(12) "1,234,567.89"
string(12) "1.234.567,89"
string(9) "123456789"
string(12) "1 234 567.89"
string(12) "1,234,567,89"
string(11) "1,234,56789"
string(7) "1,234.5"
string(7) "1,234,5"
string(5) "12345"
string(1) "1"
string(9) "-1,234.57"
string(8) "1,234.50"
string(8) "1,234x50"
string(8) "58000700"
string(7) "1,234.5"
string(7) "9.999,5"
string(7) "1,234.5"
"#);
}

/// `Stringable` arguments convert in parameter order; other objects are refused.
#[test]
fn test_builtin_arguments_str_replace_converts_stringable_objects_in_order() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $message): bool { echo "[", $message, "]\n"; return true; });
class S { function __construct(public string $v) {} function __toString(): string { echo "<", $this->v, ">"; return $this->v; } }
class E1 { function __toString(): string { throw new Exception("no"); } }
var_dump(str_replace(new S("a"), new S("b"), new S("banana")), str_ireplace(new S("A"), "o", "banana"));
function m(mixed $a, mixed $b, mixed $c): void { try { var_dump(str_replace($a, $b, $c)); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
m("a", "b", "aa"); m(1, 2, 1231); m(new S("x"), "y", "xx"); m(1.5, "z", "1.5!"); m(true, "t", "1"); m("a", "b", new E1);
function n(?S $s): string { return str_replace($s, "-", "a-b"); } echo n(new S("b")), "\n";
try { str_replace(new stdClass, "a", "b"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
echo str_replace("l", "L", "hello"), str_replace(["h", "o"], "_", "hello"), "\n";
$k = 'str_replace'; echo $k("a", "b", "aaa"), implode(",", array_map(fn($x) => str_replace("a", "e", $x), ["ab", "ca"])), "\n";
"#,
    );
    assert_eq!(out, r#"<a><b><banana><A>string(6) "bbnbnb"
string(6) "bonono"
string(2) "bb"
string(4) "2232"
<x>string(2) "yy"
string(2) "z!"
string(1) "t"
Exception: no
<b>a--
str_replace(): Argument #1 ($search) must be of type array|string, stdClass given
heLLo_ell_
bbbeb,ce
"#);
}

/// An array behind `mixed` is joined; other values are written as strings.
#[test]
fn test_builtin_arguments_file_put_contents_joins_a_runtime_array() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $message): bool { echo "[", $message, "]\n"; return true; });
class S { function __toString(): string { return "obj"; } }
$p = sys_get_temp_dir() . "/elephc_fp_" . getmypid();
function w(string $p, mixed $d, int $f = 0): void { var_dump(file_put_contents($p, $d, $f), file_get_contents($p)); }
w($p, "abc"); w($p, ["a", "b", 3]); w($p, ["k" => 1.5, "l" => true, "m" => null]); w($p, 42); w($p, 1.25); w($p, null); w($p, true); w($p, new S); w($p, [new S, "x"]); w($p, [], 0); w($p, ["q"], FILE_APPEND); w($p, "z", FILE_APPEND);
var_dump(file_put_contents($p, ["one\n", "two\n"]), file_get_contents($p), file_put_contents($p, new S), file_put_contents($p, 7)); $l = explode(",", "x,y,z"); var_dump(file_put_contents($p, $l), file_get_contents($p));
$r = file($p); file_put_contents($p, $r, FILE_APPEND | LOCK_EX); echo file_get_contents($p), "\n"; unlink($p);
"#,
    );
    assert_eq!(out, r#"int(3)
string(3) "abc"
int(3)
string(3) "ab3"
int(4)
string(4) "1.51"
int(2)
string(2) "42"
int(4)
string(4) "1.25"
int(0)
string(0) ""
int(1)
string(1) "1"
int(3)
string(3) "obj"
int(4)
string(4) "objx"
int(0)
string(0) ""
int(1)
string(1) "q"
int(1)
string(2) "qz"
int(8)
string(8) "one
two
"
int(3)
int(1)
int(3)
string(3) "xyz"
xyzxyz
"#);
}

/// A `range()` with run-time bounds keeps its element storage when an array literal unpacks it.
#[test]
fn test_builtin_arguments_range_unpacks_into_an_array_literal() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $message): bool { echo "[", $message, "]\n"; return true; });
$n = $argc + 2; $a = [...range(1, $n), 9]; echo implode(",", $a), "\n"; function g(int $n): array { return [0, ...range(1, $n)]; } echo count(g(4)), "\n";
function c(string $a): array { return [...range($a, "d"), 9]; } echo implode(",", c("b")), "\n";
"#,
    );
    assert_eq!(out, r#"1,2,3,9
5
b,c,d,9
"#);
}

/// A callable passed around at run time follows the same rules as a direct call.
#[test]
fn test_builtin_arguments_callables_convert_like_direct_calls() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $message): bool { echo "[", $message, "]\n"; return true; });
function ap(callable $f, array $a) { return call_user_func_array($f, $a); }
echo implode(",", ap('range', ['a', 'e'])), "\n", implode(",", ap(range(...), [0, 1, 0.5])), "\n", implode(",", ap('range', [3, 1])), "\n"; echo ap('abs', ["-3.5"]), ap('str_replace', ["a", "b", "xa"]), ap('number_format', [1234.6, 1, null, "_"]), "\n";
echo implode(",", array_map('abs', ["-3", 2.5])), strlen(ap(file_put_contents(...), ["/dev/null", ["a", "b"]])), ap('STR_REPLACE', ["a", 7, "xa"]), "\n";
class S { function __toString(): string { return "_"; } }
foreach ([['range', [[], 1]], ['abs', ["x"]], ['str_replace', ["a", new stdClass, "a"]], ['number_format', [1.5, 1, []]], ['number_format', [1234.6, 1, new S, 7]]] as [$f, $a]) { try { echo ap($f, $a), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
"#,
    );
    assert_eq!(out, r#"a,b,c,d,e
0,0.5,1
3,2,1
3.5xb1_234.6
3,2.51x7
range(): Argument #1 ($start) must be of type string|int|float, array given
abs(): Argument #1 ($num) must be of type int|float, string given
str_replace(): Argument #2 ($replace) must be of type array|string, stdClass given
number_format(): Argument #3 ($decimal_separator) must be of type ?string, array given
17234_6
"#);
}

/// Under `strict_types`, separators and `str_replace()` arguments must be strings.
#[test]
fn test_builtin_arguments_strict_types_refuses_non_strings() {
    let out = compile_and_run(
        r#"<?php declare(strict_types=1);
set_error_handler(function (int $no, string $message): bool { echo "[", $message, "]\n"; return true; });
class S { function __toString(): string { return "_"; } }
function f(mixed $s) { try { return number_format(1234.6, 1, $s); } catch (TypeError $e) { return $e->getMessage(); } } echo f(7), "\n", f("x"), "\n", f(null), "\n", f(new S), "\n";
function r(mixed $a, mixed $b, mixed $c) { try { return str_replace($a, $b, $c); } catch (TypeError $e) { return $e->getMessage(); } } echo r(1, "b", "a1"), "\n", r("1", 2, "a1"), "\n", r("1", "2", 15), "\n", r(null, "2", "x"), "\n", r("a", new S, "bab"), "\n", r("a", "c", new S), "\n";
"#,
    );
    assert_eq!(out, r#"number_format(): Argument #3 ($decimal_separator) must be of type ?string, int given
1,234x6
1,234.6
number_format(): Argument #3 ($decimal_separator) must be of type ?string, S given
str_replace(): Argument #1 ($search) must be of type array|string, int given
str_replace(): Argument #2 ($replace) must be of type array|string, int given
str_replace(): Argument #3 ($subject) must be of type array|string, int given
str_replace(): Argument #1 ($search) must be of type array|string, null given
str_replace(): Argument #2 ($replace) must be of type array|string, S given
str_replace(): Argument #3 ($subject) must be of type array|string, S given
"#);
}

/// Separators PHP refuses, a NUL separator, and `NAN` beside an integer no float represents.
#[test]
fn test_builtin_arguments_number_format_separators_and_unordered_values() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $message): bool { echo "[", $message, "]\n"; return true; });
class S { function __toString(): string { return "_"; } }
function f(mixed $s) { try { return number_format(1234.6, 1, $s); } catch (TypeError $e) { return $e->getMessage(); } } echo f([]), "\n", f(7), "\n", f(new stdClass), "\n", f(new S), "\n", f(null), "\n", f(true), "\n";
function t(mixed $s) { try { return number_format(1234.6, 1, ".", $s); } catch (TypeError $e) { return $e->getMessage(); } } echo t([]), "\n", t(7), "\n";
$l = [PHP_INT_MAX, NAN]; var_dump(max(...$l), min(...$l)); $l = [NAN, PHP_INT_MAX]; var_dump(max(...$l), min(...$l)); echo bin2hex(number_format(1.5, 1, "\0")), bin2hex(number_format(1500.5, 1, "", "\0")), "\n";
"#,
    );
    assert_eq!(out, r#"number_format(): Argument #3 ($decimal_separator) must be of type ?string, array given
1,23476
number_format(): Argument #3 ($decimal_separator) must be of type ?string, stdClass given
1,234_6
1,234.6
1,23416
number_format(): Argument #4 ($thousands_separator) must be of type ?string, array given
17234.6
float(NAN)
int(9223372036854775807)
int(9223372036854775807)
float(NAN)
310035310035303035
"#);
}

/// A nullable array that holds null is refused at run time.
#[test]
fn test_builtin_arguments_min_max_refuse_a_null_array() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $message): bool { echo "[", $message, "]\n"; return true; });
$v = $argc > 5 ? [1, 2] : null; try { var_dump(max($v)); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
function f(?array $v) { try { return min($v); } catch (TypeError $e) { return $e->getMessage(); } } echo f(null), f([4, 3]), "\n";
$h = $argc > 5 ? ["a" => 1.5] : null; try { var_dump(max($h)); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, r#"max(): Argument #1 ($value) must be of type array, null given
min(): Argument #1 ($value) must be of type array, null given3
max(): Argument #1 ($value) must be of type array, null given
"#);
}

/// The callable forms release what they convert.
#[test]
fn test_builtin_arguments_callables_leave_no_leak() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$w = file_put_contents(...); $s = str_repeat("ab", 100 * $argc); for ($i = 0; $i < 5; $i++) echo $w("/dev/null", $s), "\n"; $f = number_format(...); for ($i = 0; $i < 5; $i++) echo $f(1234.5 + $i / 5, 2, null, $s[0]), "\n"; echo call_user_func('file_put_contents', "/dev/null", [1, 2]), "\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "200\n200\n200\n200\n200\n1a234.50\n1a234.70\n1a234.90\n1a235.10\n1a235.30\n2\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Conversions, results and refused calls release every value.
#[test]
fn test_builtin_arguments_conversions_leave_no_leak() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class S { function __construct(public string $v) {} function __toString(): string { return $this->v; } }
function r(mixed $a, mixed $b, mixed $c): mixed { return range($a, $b, $c); }
function big(array $v): mixed { return max(...$v); }
$t = 0; $p = sys_get_temp_dir() . "/elephc_lk_" . getmypid();
for ($i = 1; $i < 40; $i++) {
  $s = str_repeat("a", $i);
  $t += count(r(1, $i, 1)) + count(r(0.5, $i, 0.5)) + count(r("a", "f", 2)) + strlen(big([$s, $s . "b", "c"]));
  $t += strlen(str_replace(new S("a"), new S("bc"), $s)) + abs("-" . $i) + strlen(max([$s, "b"]));
  $t += file_put_contents($p, [$s, new S("x"), $i]) + strlen(number_format($i * 1000, 2, $i % 2 ? null : ",", $i % 3 ? null : substr($s, 1, 1)));
  $o = new stdClass; $o->v = $s;
  foreach ([fn() => r([$s], 1, 1), fn() => big([$o]), fn() => str_replace($s, new stdClass, $s), fn() => abs([$s]), fn() => r($s, 1, []), fn() => big([])] as $bad) {
    try { $bad(); } catch (Error $e) { $t += strlen($e->getMessage()); }
  }
}
unlink($p); echo $t, "\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "21510\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An `int` multiplied by a float is boxed but typed float: `abs()` reads the number and frees the box.
#[test]
fn test_builtin_arguments_abs_reads_and_releases_a_boxed_product() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f(int $n): float { $x = $n - 5; $t = 0.0; for ($i = 0; $i < 20; $i++) { $t += abs($x * 1.5) + abs(($x - $i) * -0.5); } return $t; }
$x = $argc - 5; var_dump(abs($x * 1.5), abs($x * -2.5) + 1, f($argc));
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "float(6)\nfloat(11)\nfloat(255)\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
