//! Purpose:
//! Runtime regressions for scalar unions and nullable scalars (`int|float`, `?int`) bound by a
//! call through a runtime callable descriptor: `$f($x)`, `call_user_func*()` and the callbacks
//! builtins such as `array_map()` and `usort()` invoke.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - The descriptor invoker kept such an argument's own type and accepted values PHP refuses.
//! - Every fixture runs under heap debug: a refusal or conversion happens while the call and the
//!   builtin own other values, among them `array_map()`'s partial result.
//! - Expected output was produced by the PHP interpreter.

use crate::support::*;

/// Compiles `source` under heap debug and checks its output and a leak-free exit.
fn assert_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Every way to call through a callable keeps an exact member and otherwise converts to the first
/// of int, float, string and bool that PHP picks, or refuses.
#[test]
fn test_callable_calls_bind_scalar_unions_in_every_call_form() {
    assert_clean_output(
        r#"<?php
error_reporting(E_ALL & ~E_DEPRECATED);
class T { function __toString(): string { return "tt"; } }
class N {}
function i_f(int|float $x) { return var_export($x, true); }
function i_s(int|string $x) { return var_export($x, true); }
function i_b(int|bool $x) { return var_export($x, true); }
function f_s(float|string $x) { return var_export($x, true); }
function f_b(float|bool $x) { return var_export($x, true); }
function s_b(string|bool $x) { return var_export($x, true); }
function i_fa(int|false $x) { return var_export($x, true); }
function s_fa(string|false $x) { return var_export($x, true); }
function all(int|float|string|bool $x) { return var_export($x, true); }
function n_i(?int $x) { return var_export($x, true); }
function n_f(?float $x) { return var_export($x, true); }
function n_s(?string $x) { return var_export($x, true); }
function n_b(?bool $x) { return var_export($x, true); }
function bound(callable $call): string {
    try { return $call(); } catch (TypeError $e) { return "refused"; }
}
function t(callable $f, mixed $v): string {
    $first = bound(fn() => $f($v));
    foreach ([
        bound(fn() => $f(x: $v)),
        bound(fn() => call_user_func($f, $v)),
        bound(fn() => call_user_func_array($f, [$v])),
        bound(fn() => call_user_func_array($f, ['x' => $v])),
        bound(fn(): string => array_map($f, [$v])[0]),
    ] as $other) {
        if ($other !== $first) { return "$first BUT $other"; }
    }
    return $first;
}
foreach ([7, "5", "5.5", " 12 ", "1e3", "12abc", "", "9223372036854775808", 1.5, 3.0, 1e30, true, false, null, [1], new T, new N] as $v) {
    echo is_object($v) ? get_class($v) : json_encode($v), ":";
    foreach (['i_f', 'i_s', 'i_b', 'f_s', 'f_b', 's_b', 'i_fa', 's_fa', 'all', 'n_i', 'n_f', 'n_s', 'n_b'] as $f) {
        echo " ", t($f, $v);
    }
    echo "\n";
}
"#,
        r#"7: 7 7 7 7.0 7.0 '7' 7 '7' 7 7 7.0 '7' true
"5": 5 '5' 5 '5' 5.0 '5' 5 '5' '5' 5 5.0 '5' true
"5.5": 5.5 '5.5' 5 '5.5' 5.5 '5.5' 5 '5.5' '5.5' 5 5.5 '5.5' true
" 12 ": 12 ' 12 ' 12 ' 12 ' 12.0 ' 12 ' 12 ' 12 ' ' 12 ' 12 12.0 ' 12 ' true
"1e3": 1000.0 '1e3' 1000 '1e3' 1000.0 '1e3' 1000 '1e3' '1e3' 1000 1000.0 '1e3' true
"12abc": refused '12abc' true '12abc' true '12abc' refused '12abc' '12abc' refused refused '12abc' true
"": refused '' false '' false '' refused '' '' refused refused '' false
"9223372036854775808": 9.223372036854776E+18 '9223372036854775808' true '9223372036854775808' 9.223372036854776E+18 '9223372036854775808' refused '9223372036854775808' '9223372036854775808' refused 9.223372036854776E+18 '9223372036854775808' true
1.5: 1.5 1 1 1.5 1.5 '1.5' 1 '1.5' 1.5 1 1.5 '1.5' true
3: 3.0 3 3 3.0 3.0 '3' 3 '3' 3.0 3 3.0 '3' true
1.0e+30: 1.0E+30 '1.0E+30' true 1.0E+30 1.0E+30 '1.0E+30' refused '1.0E+30' 1.0E+30 refused 1.0E+30 '1.0E+30' true
true: 1 1 true 1.0 true true 1 '1' true 1 1.0 '1' true
false: 0 0 false 0.0 false false false false false 0 0.0 '' false
null: refused refused refused refused refused refused refused refused refused NULL NULL NULL NULL
[1]: refused refused refused refused refused refused refused refused refused refused refused refused refused
T: refused 'tt' refused 'tt' refused 'tt' refused 'tt' 'tt' refused refused 'tt' refused
N: refused refused refused refused refused refused refused refused refused refused refused refused refused
"#,
    );
}

/// Under `strict_types=1` a dynamic call takes only a member, plus an int for a float; a callback
/// a builtin invokes stays coercive.
#[test]
fn test_callable_calls_refuse_scalar_union_conversions_under_strict_types() {
    assert_clean_output(
        r#"<?php
declare(strict_types=1);
class T { function __toString(): string { return "tt"; } }
class M {
    function m(?float $x) { var_dump($x); }
    static function s(string|bool $x) { var_dump($x); }
    function __invoke(int|float $x) { var_dump($x); }
}
function f_s(float|string $x) { var_dump($x); }
function i_fa(int|false $x) { var_dump($x); }
function n_i(?int $x) { var_dump($x); }
function t(callable $f, mixed $v) {
    try { $f($v); } catch (TypeError $e) { echo explode(", called", $e->getMessage())[0], "\n"; }
}
foreach ([7, "5", 1.5, true, false, null, [1], new T] as $v) {
    echo "--\n";
    t('f_s', $v); t('i_fa', $v); t('n_i', $v);
    t([new M, 'm'], $v); t('M::s', $v); t(new M, $v); t(f_s(...), $v);
}
// A callback a builtin invokes binds coercively even in a strict file.
array_map($argc > 0 ? 'n_i' : 'f_s', [$argc > 0 ? "5" : 1]);
"#,
        r#"--
float(7)
int(7)
int(7)
float(7)
M::s(): Argument #1 ($x) must be of type string|bool, int given
int(7)
float(7)
--
string(1) "5"
i_fa(): Argument #1 ($x) must be of type int|false, string given
n_i(): Argument #1 ($x) must be of type ?int, string given
M::m(): Argument #1 ($x) must be of type ?float, string given
string(1) "5"
M::__invoke(): Argument #1 ($x) must be of type int|float, string given
string(1) "5"
--
float(1.5)
i_fa(): Argument #1 ($x) must be of type int|false, float given
n_i(): Argument #1 ($x) must be of type ?int, float given
float(1.5)
M::s(): Argument #1 ($x) must be of type string|bool, float given
float(1.5)
float(1.5)
--
f_s(): Argument #1 ($x) must be of type string|float, true given
i_fa(): Argument #1 ($x) must be of type int|false, true given
n_i(): Argument #1 ($x) must be of type ?int, true given
M::m(): Argument #1 ($x) must be of type ?float, true given
bool(true)
M::__invoke(): Argument #1 ($x) must be of type int|float, true given
f_s(): Argument #1 ($x) must be of type string|float, true given
--
f_s(): Argument #1 ($x) must be of type string|float, false given
bool(false)
n_i(): Argument #1 ($x) must be of type ?int, false given
M::m(): Argument #1 ($x) must be of type ?float, false given
bool(false)
M::__invoke(): Argument #1 ($x) must be of type int|float, false given
f_s(): Argument #1 ($x) must be of type string|float, false given
--
f_s(): Argument #1 ($x) must be of type string|float, null given
i_fa(): Argument #1 ($x) must be of type int|false, null given
NULL
NULL
M::s(): Argument #1 ($x) must be of type string|bool, null given
M::__invoke(): Argument #1 ($x) must be of type int|float, null given
f_s(): Argument #1 ($x) must be of type string|float, null given
--
f_s(): Argument #1 ($x) must be of type string|float, array given
i_fa(): Argument #1 ($x) must be of type int|false, array given
n_i(): Argument #1 ($x) must be of type ?int, array given
M::m(): Argument #1 ($x) must be of type ?float, array given
M::s(): Argument #1 ($x) must be of type string|bool, array given
M::__invoke(): Argument #1 ($x) must be of type int|float, array given
f_s(): Argument #1 ($x) must be of type string|float, array given
--
f_s(): Argument #1 ($x) must be of type string|float, T given
i_fa(): Argument #1 ($x) must be of type int|false, T given
n_i(): Argument #1 ($x) must be of type ?int, T given
M::m(): Argument #1 ($x) must be of type ?float, T given
M::s(): Argument #1 ($x) must be of type string|bool, T given
M::__invoke(): Argument #1 ($x) must be of type int|float, T given
f_s(): Argument #1 ($x) must be of type string|float, T given
int(5)
"#,
    );
}

/// Callbacks of array builtins receive converted elements, and a refused element releases the
/// partial result whether the callback returns a boxed value or a string.
#[test]
fn test_builtin_callbacks_bind_scalar_unions() {
    assert_clean_output(
        r#"<?php
function keep(int|float $x) { return $x; }
function text(int|float $x): string { return "<" . $x . ">"; }
function cmp(int|float $a, ?float $b) { return $a <=> $b; }
function attempt(callable $f) {
    try { echo json_encode($f()), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
$v = $argc > 0 ? "5" : 1;
var_dump(array_map('keep', [$v]));
$good = $argc > 0 ? ["10", 9, "2.5"] : [];
$bad = $argc > 0 ? ["10", 9, "x"] : [];
$words = $argc > 0 ? ["x", "y"] : [];
function add(int|float|null $c, int|float $x) { return $c + $x; }
function big(float|int $x) { return $x > 3; }
$pick = $argc > 0 ? 'text' : 'keep';
foreach ([$good, $bad] as $list) {
    attempt(fn() => array_map('keep', $list));
    attempt(fn() => array_map('text', $list));
    attempt(fn() => array_map($pick, $list));
    attempt(fn() => array_filter($list, 'big'));
    attempt(fn() => array_reduce($list, 'add'));
}
foreach ([$good, $words] as $list) {
    attempt(function () use ($list) { usort($list, 'cmp'); return $list; });
    attempt(function () use ($list) { uasort($list, 'cmp'); return $list; });
}
$keys = $argc > 0 ? ["b" => 1, 3 => 2, "a" => 3] : [];
uksort($keys, function (string|false $a, string|false $b) { return strcmp($a, $b); });
echo json_encode($keys), "\n";
"#,
        r#"array(1) {
  [0]=>
  int(5)
}
[10,9,2.5]
["<10>","<9>","<2.5>"]
["<10>","<9>","<2.5>"]
["10",9]
21.5
keep(): Argument #1 ($x) must be of type int|float, string given
text(): Argument #1 ($x) must be of type int|float, string given
text(): Argument #1 ($x) must be of type int|float, string given
big(): Argument #1 ($x) must be of type int|float, string given
add(): Argument #2 ($x) must be of type int|float, string given
["2.5",9,"10"]
{"2":"2.5","1":9,"0":"10"}
cmp(): Argument #1 ($a) must be of type int|float, string given
cmp(): Argument #1 ($a) must be of type int|float, string given
{"3":2,"a":3,"b":1}
"#,
    );
}

/// Omitted, named and referenced arguments of a method callable bind next to one another, and an
/// integer default of a `?float` parameter arrives as a float.
#[test]
fn test_callable_calls_bind_nullable_scalars_and_defaults() {
    assert_clean_output(
        r#"<?php
class T { function __toString(): string { return "tt"; } }
class C {
    public function m(int|float|string $c = 5, ?float $x = 5, ?int $n = null, int|float|null $z = null) {
        var_dump($c, $x, $n, $z);
    }
}
function plain(string $s) { var_dump($s); }
$v = $argc > 0 ? "7" : 7;
$f = [new C, "m"];
$f();
$f(true, $v);
$f(n: $v, z: $v);
call_user_func_array($f, ["z" => true, "c" => "q"]);
call_user_func($f, $v, $v, $v, $v);
try { $f(z: $argc > 0 ? "abc" : 1); } catch (TypeError $e) { echo explode(", called", $e->getMessage())[0], "\n"; }
$r = $argc > 0 ? "1.5" : 1;
$args = [&$r, &$r];
call_user_func_array($f, $args);
var_dump($r);
$g = $argc > 0 ? 'plain' : 'strlen';
$g(new T);
"#,
        r#"int(5)
float(5)
NULL
NULL
int(1)
float(7)
NULL
NULL
int(5)
float(5)
int(7)
int(7)
string(1) "q"
float(5)
NULL
int(1)
string(1) "7"
float(7)
int(7)
int(7)
C::m(): Argument #4 ($z) must be of type int|float|null, string given
string(3) "1.5"
float(1.5)
NULL
NULL
string(3) "1.5"
string(2) "tt"
"#,
    );
}

/// An `int` member without a `float` one takes a fractional float with PHP's precision notice.
#[test]
fn test_callable_scalar_union_reports_lossy_int_conversion() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function i(int|bool $x) { var_dump($x); }
$f = $argc > 0 ? 'i' : 'strlen';
$f($argc > 0 ? 1.5 : 1);
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    let notice = "Implicit conversion from float 1.5 to int loses precision";
    assert_eq!(out.stdout, "int(1)\n", "{}", out.stderr);
    assert_eq!(out.stderr.matches(notice).count(), 1, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
