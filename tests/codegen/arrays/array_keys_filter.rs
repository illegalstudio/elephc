//! Purpose:
//! Regression tests for the `$filter_value` and `$strict` arguments of `array_keys()`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expectation is verbatim `php -n` 8.5.10 output for the same fixture.

use crate::support::*;

/// Verifies loose and strict filters over integer, string, float, boolean, mixed and associative
/// sources, including `null` as the filter value.
#[test]
fn filter_selects_the_keys_php_selects() {
    let out = compile_and_run(
        r###"<?php
function show($v) { echo json_encode($v), "\n"; }
$n = $argc;
$ints = [$n, 2, 1, 3, 1];
show(array_keys($ints, 1)); show(array_keys($ints, "1")); show(array_keys($ints, "1", true)); show(array_keys($ints, 9));
$strs = ["a", "01", "1", "b", "1.0", "a"];
show(array_keys($strs, "a")); show(array_keys($strs, "1")); show(array_keys($strs, "1", true)); show(array_keys($strs, 1));
$h = ["x" => $n, "y" => "1", "z" => 2, 7 => true, "w" => 1.0, "v" => null];
show(array_keys($h, 1)); show(array_keys($h, 1, true)); show(array_keys($h, null)); show(array_keys($h, null, true)); show(array_keys($h, true));
$sh = ["one" => "q", "two" => "r", "three" => "q"]; show(array_keys($sh, "q")); show(array_keys($sh, "zz"));
$fl = [1.5, NAN, 1.5, 0.0, -0.0]; show(array_keys($fl, 1.5)); show(array_keys($fl, NAN)); show(array_keys($fl, 0)); show(array_keys($fl, 0.0, true));
show(array_keys([true, false, true], true)); show(array_keys([true, false, true], 0));
"###,
    );
    assert_eq!(out, r###"[0,2,4]
[0,2,4]
[]
[]
[0,5]
[1,2,4]
[2]
[1,2,4]
["x","y",7,"w"]
["x"]
["v"]
["v"]
["x","y","z",7,"w"]
["one","three"]
[]
[0,2]
[]
[3,4]
[3,4]
[0,2]
[1]
"###);
}

/// Verifies nested arrays, equal and identical objects, and a reference element.
#[test]
fn filter_compares_arrays_and_objects() {
    let out = compile_and_run(
        r###"<?php
function show($v) { echo json_encode($v), "\n"; }
class P { public $n; function __construct($n) { $this->n = $n; } }
show(array_keys([[1], [2], [1], []], [1])); show(array_keys([["a" => 1], ["a" => "1"]], ["a" => 1], true));
$o = new P(1); show(array_keys([$o, new P(1), new P(2)], $o)); show(array_keys([$o, new P(1), new P(2)], $o, true));
$r = [1, 2, 1]; $ref = &$r[2]; $ref = 2; show(array_keys($r, 2));
"###,
    );
    assert_eq!(out, r###"[0,2]
[0]
[0,1]
[0]
[1,2]
"###);
}

/// Verifies named, unpacked, first-class-callable, by-name and case-insensitive calls, and that the
/// arguments run in source order.
#[test]
fn filter_binds_by_name_unpacking_and_callable() {
    let out = compile_and_run(
        r###"<?php
function show($v) { echo json_encode($v), "\n"; }
$n = $argc;
show(array_keys(strict: $n > 0, filter_value: "1", array: [1, "1", 1.0]));
show(array_keys(...[[4, 5, 4], 4])); show(array_keys(...["array" => [4, 5, 4], "filter_value" => 5]));
show(array_keys(...[[4, 5, 4]]));
$f = array_keys(...); show($f([1, 2, 1], 1)); show($f([1, 2, 1])); $g = "array_keys"; show($g([1, 2, 1], "1", true));
show(array_map("array_keys", [[1, 2], ["a" => 1]])); show(call_user_func_array("array_keys", [["a" => 1, "b" => 2], 2]));
show(call_user_func("array_keys", [null, 1, null])); show(call_user_func("array_keys", [null, 1, null], null)); show($f([NAN, null])); show($f([NAN, null], NAN)); show($f(strict: true, filter_value: 1, array: ["1", 1]));
show(\ARRAY_KEYS([0, "a"], "a"));
foreach (array_keys(["p" => 1, "q" => 1], 1) as $k) { echo "$k,"; } echo "\n";
function order() { echo "o"; return 1; } show(array_keys([order(), order()], order(), order() == 1));
"###,
    );
    assert_eq!(out, r###"[1]
[0,2]
[1]
[0,1,2]
[0,2]
[0,1,2]
[]
[[0,1],["a"]]
["b"]
[0,1,2]
[0,2]
[0,1]
[]
[1]
[1]
p,q,
oooo[0,1]
"###);
}

/// Verifies a declared `array` parameter, decoded JSON, and PHP's `TypeError` for other values.
#[test]
fn filter_reads_arrays_known_at_run_time() {
    let out = compile_and_run(
        r###"<?php
function show($v) { echo json_encode($v), "\n"; }
function mk(array $a, mixed $f, bool $s) { return array_keys($a, $f, $s); }
class P { public $n; function __construct($n) { $this->n = $n; } }
show(mk([3, "k" => 3, "j" => "3"], 3, false)); show(mk([3, "k" => 3, "j" => "3"], 3, true)); show(mk([], 3, true)); show(mk([5, 6, 5], 5, true));
$m = json_decode('{"a":1,"b":[1,2,1],"c":"1"}', true); show(array_keys($m, 1)); show(array_keys($m["b"], 1));
foreach ([5, "s", 1.5, null, true, new P(1)] as $bad) { try { show(array_keys($bad, 1)); } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
"###,
    );
    assert_eq!(out, r###"[0,"k","j"]
[0,"k"]
[]
[0,2]
["a","c"]
[0,2]
array_keys(): Argument #1 ($array) must be of type array, int given
array_keys(): Argument #1 ($array) must be of type array, string given
array_keys(): Argument #1 ($array) must be of type array, float given
array_keys(): Argument #1 ($array) must be of type array, null given
array_keys(): Argument #1 ($array) must be of type array, true given
array_keys(): Argument #1 ($array) must be of type array, P given
"###);
}

/// Verifies matched string keys, mixed cells and a temporary source leave the heap balanced.
#[test]
fn filter_stays_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r###"<?php
function go(int $n): void {
    for ($i = 0; $i < 20; $i++) {
        $h = ["k" . $i => "v" . $n, "l" . $i => "v" . $i, 3 => $i, "m" => [$i]];
        $c = count(array_keys($h, "v" . $n)) + count(array_keys($h, [$i], true)) + count(array_keys(["a" . $i, "b" . $n], "b" . $n));
        foreach (array_keys(["p" . $i => 1, "q" => 1], 1) as $k) { $c += strlen($k); }
        echo $c, " ";
    }
}
go($argc);
"###,
    );
    assert!(out.success, "{}", out.stderr);
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r###"6 7 6 6 6 6 6 6 6 6 7 7 7 7 7 7 7 7 7 7 "###);
}

/// Verifies `eval()` selects the same keys for every form above.
#[test]
fn eval_filter_matches_php() {
    let out = compile_and_run(
        r###"<?php eval(<<<'E'
function show($v) { echo json_encode($v), "\n"; }
function mk(array $a, mixed $f, bool $s) { return array_keys($a, $f, $s); }
class P { public $n; function __construct($n) { $this->n = $n; } }
$n = $argc;
$ints = [$n, 2, 1, 3, 1];
show(array_keys($ints, 1)); show(array_keys($ints, "1")); show(array_keys($ints, "1", true)); show(array_keys($ints, 9));
$strs = ["a", "01", "1", "b", "1.0", "a"];
show(array_keys($strs, "a")); show(array_keys($strs, "1")); show(array_keys($strs, "1", true)); show(array_keys($strs, 1));
$h = ["x" => $n, "y" => "1", "z" => 2, 7 => true, "w" => 1.0, "v" => null];
show(array_keys($h, 1)); show(array_keys($h, 1, true)); show(array_keys($h, null)); show(array_keys($h, null, true)); show(array_keys($h, true));
$sh = ["one" => "q", "two" => "r", "three" => "q"]; show(array_keys($sh, "q")); show(array_keys($sh, "zz"));
$fl = [1.5, NAN, 1.5, 0.0, -0.0]; show(array_keys($fl, 1.5)); show(array_keys($fl, NAN)); show(array_keys($fl, 0)); show(array_keys($fl, 0.0, true));
show(array_keys([true, false, true], true)); show(array_keys([true, false, true], 0));
show(array_keys([[1], [2], [1], []], [1])); show(array_keys([["a" => 1], ["a" => "1"]], ["a" => 1], true));
$o = new P(1); show(array_keys([$o, new P(1), new P(2)], $o, true));
show(mk([3, "k" => 3, "j" => "3"], 3, false)); show(mk([3, "k" => 3, "j" => "3"], 3, true)); show(mk([], 3, true)); show(mk([5, 6, 5], 5, true));
show(array_keys(strict: $n > 0, filter_value: "1", array: [1, "1", 1.0]));
show(array_keys(...[[4, 5, 4], 4])); show(array_keys(...["array" => [4, 5, 4], "filter_value" => 5]));
show(array_keys(...[[4, 5, 4]]));
$f = array_keys(...); show($f([1, 2, 1], 1)); show($f([1, 2, 1])); $g = "array_keys"; show($g([1, 2, 1], "1", true));
show(array_map("array_keys", [[1, 2], ["a" => 1]])); show(call_user_func_array("array_keys", [["a" => 1, "b" => 2], 2]));
show(call_user_func("array_keys", [null, 1, null])); show(call_user_func("array_keys", [null, 1, null], null)); show($f([NAN, null])); show($f([NAN, null], NAN)); show($f(strict: true, filter_value: 1, array: ["1", 1]));
show(\ARRAY_KEYS([0, "a"], "a"));
foreach (array_keys(["p" => 1, "q" => 1], 1) as $k) { echo "$k,"; } echo "\n";
$m = json_decode('{"a":1,"b":[1,2,1],"c":"1"}', true); show(array_keys($m, 1)); show(array_keys($m["b"], 1));
function order() { echo "o"; return 1; } show(array_keys([order(), order()], order(), order() == 1));
show(array_values(array_keys($h, 1))); show(count(array_keys($ints, 1)));
E
);
"###,
    );
    assert_eq!(out, r###"[0,2,4]
[0,2,4]
[]
[]
[0,5]
[1,2,4]
[2]
[1,2,4]
["x","y",7,"w"]
["x"]
["v"]
["v"]
["x","y","z",7,"w"]
["one","three"]
[]
[0,2]
[]
[3,4]
[3,4]
[0,2]
[1]
[0,2]
[0]
[0]
[0,"k","j"]
[0,"k"]
[]
[0,2]
[1]
[0,2]
[1]
[0,1,2]
[0,2]
[0,1,2]
[]
[[0,1],["a"]]
["b"]
[0,1,2]
[0,2]
[0,1]
[]
[1]
[1]
p,q,
["a","c"]
[0,2]
oooo[0,1]
["x","y",7,"w"]
3
"###);
}

/// Verifies reflection reports `$filter_value` optional and without a default.
#[test]
fn filter_is_optional_without_a_default_in_reflection() {
    let out = compile_and_run(
        r###"<?php
foreach ((new ReflectionFunction("array_keys"))->getParameters() as $p) { echo $p->getName(), " ", var_export($p->isOptional(), true), " ", var_export($p->isDefaultValueAvailable(), true), "\n"; }
echo (new ReflectionFunction("array_keys"))->getNumberOfRequiredParameters(), "\n";
"###,
    );
    assert_eq!(out, r###"array false false
filter_value true false
strict true true
1
"###);
}

/// Verifies `==` in `eval()` compares arrays by keys and values: it compared their addresses, and a
/// list equalled any associative array.
#[test]
fn eval_loose_equality_compares_arrays_by_content() {
    let out = compile_and_run(
        r###"<?php
eval('$a = [1, [2, "3"]]; $b = ["x" => 1, "y" => 2];
var_dump($a == [1, [2, 3]], $a == [1, [2, 4]], $a != [1], $b == ["y" => 2, "x" => "1"], $b == [1, 2], [1, 2] == [1 => 2, 0 => 1], [] == [], [] == null);
var_dump(in_array([1], [[2], [1]]), array_search(["x" => 1], [["x" => 2], ["x" => 1]]));');
"###,
    );
    assert_eq!(out, r###"bool(true)
bool(false)
bool(true)
bool(true)
bool(false)
bool(true)
bool(true)
bool(true)
bool(true)
int(1)
"###);
}

/// Verifies an array unpacked at run time may stop before `$filter_value`, from a typed list, a
/// `mixed` value and a string-keyed array, and that the omitted filter is not taken for `null`.
#[test]
fn filter_is_optional_in_a_run_time_unpack() {
    let out = compile_and_run_with_heap_debug(
        r###"<?php
function show(mixed $v): void { echo json_encode($v), "\n"; }
function rows(int $n): array { return $n > 0 ? [[4, 5, 4]] : []; }
function any(mixed $x): mixed { return $x; }
function keys(array ...$a): array { return array_keys(...$a); }
function attempt(callable $f): void { try { show($f()); } catch (\Throwable $e) { echo get_class($e), "\n"; } }
$one = [[4, 5, 4]]; show(array_keys(...$one));
$two = [[4, 5, 4], 4]; show(array_keys(...$two));
$three = [[4, "4", 5], 4, true]; show(array_keys(...$three));
$nul = [[null, 1, null], null]; show(array_keys(...$nul));
show(array_keys(...rows($argc)));
show(array_keys(...any([["a" => 1, "b" => 2]])));
show(array_keys(...any([["a" => 1, "b" => 2], 2])));
$none = []; $arr = [7, 8, 7]; show(array_keys($arr, ...$none));
$rest = [7]; show(array_keys($arr, ...$rest));
$rest2 = ["7", true]; show(array_keys($arr, ...$rest2));
show(array_keys($arr, 7, ...$none));
show(keys([1, 2], ));
$named = ["array" => [3, 4, 3]]; show(array_keys(...$named));
$named2 = ["array" => [3, 4, 3], "filter_value" => 3]; show(array_keys(...$named2));
$f = "array_keys"; show($f(...$one)); show($f(...$two));
$g = array_keys(...); show($g(...$one)); show($g(...$two)); show($g($arr, ...$none));
attempt(fn() => array_keys(...rows($argc - 1)));
attempt(fn() => array_keys(...any(["array" => [1, 2], "strict" => true])));
foreach (array_keys(...$one) as $k) { echo $k + 1, ","; }
echo "\n";
$g2 = any([[5, 6, 5], 5]); show(array_keys(...$g2)); show(array_keys([5, 6, 5], ...any([5, true]))); show(array_keys([5, 6], ...any([])));
show(array_keys(...any(["strict" => true, "array" => [1, "1"], "filter_value" => 1])));
show(array_keys(...any(["array" => [null, 1], "filter_value" => null])));
attempt(fn() => array_keys(...any([[1], 1, true, 4])));
attempt(fn() => array_keys(...any([])));
attempt(fn() => array_keys(...any([5])));
try { array_keys(...any(["array" => [1, 2], "strict" => true])); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
show(array_keys(...$two, strict: true));
$ks = ["array" => [1, "1", 1], "strict" => true]; try { show(array_keys(...$ks)); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
$kf = ["strict" => true, "filter_value" => 1, "array" => [1, "1", 1]]; show(array_keys(...$kf));
$kn = ["filter_value" => null, "array" => [null, 1]]; show(array_keys(...$kn));
$ko = ["filter_value" => 1]; try { show(array_keys(...$ko)); } catch (ArgumentCountError $e) { echo "missing array\n"; }
$ku = ["array" => [1], "other" => 1]; try { show(array_keys(...$ku)); } catch (Error $e) { echo get_class($e), "\n"; }
$tail = ["strict" => true]; try { show(array_keys([1, "1"], ...$tail)); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
$tail2 = ["strict" => true, "filter_value" => "1"]; show(array_keys([1, "1"], ...$tail2));
$ik = [3 => [7, 8, 7], 9 => 7]; show(array_keys(...$ik));
$lit = ["array" => [1, 2]]; if ($argc > 5) { $lit["strict"] = true; } show(array_keys(...$lit));
try { show(array_keys(...["array" => [1, 2], ...$tail])); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
show(array_keys(...["array" => [1, 2], ...["filter_value" => 2]])); show(array_keys(...["array" => [1, 2]])); show(array_keys(...["array" => ["x" => 1, "y" => "1"], "filter_value" => 1, "strict" => true]));
show(array_keys(...["array" => [1, 2]] + ["filter_value" => 1])); show(array_keys(...[...$one])); show(array_keys(...[[1, 2, 1]], ...[1]));
try { show(array_keys(...$one, ...$tail)); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; } show(array_keys(...$one, ...["filter_value" => 4])); show(array_keys(...$one, ...[5]));
"###,
    );
    assert!(out.success, "{}", out.stderr);
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r###"[0,1,2]
[0,2]
[0]
[0,2]
[0,1,2]
["a","b"]
["b"]
[0,1,2]
[0,2]
[]
[0,2]
[0,1]
[0,1,2]
[0,2]
[0,1,2]
[0,2]
[0,1,2]
[0,2]
[0,1,2]
ArgumentCountError
ArgumentCountError
1,2,3,
[0,2]
[0,2]
[0,1]
[0]
[0]
ArgumentCountError
ArgumentCountError
TypeError
array_keys(): Argument #2 ($filter_value) must be passed explicitly, because the default value is not known
[0,2]
array_keys(): Argument #2 ($filter_value) must be passed explicitly, because the default value is not known
[0,2]
[0]
missing array
Error
array_keys(): Argument #2 ($filter_value) must be passed explicitly, because the default value is not known
[1]
[0,2]
[0,1]
array_keys(): Argument #2 ($filter_value) must be passed explicitly, because the default value is not known
[1]
[0,1]
["x"]
[0]
[0,1,2]
[0,2]
array_keys(): Argument #2 ($filter_value) must be passed explicitly, because the default value is not known
[0,2]
[1]
"###);
}

/// Verifies the keys already collected are freed when comparing a recursive object throws, also
/// after the result array has grown.
#[test]
fn keys_collected_before_a_throwing_comparison_are_released() {
    let out = compile_and_run_with_heap_debug(
        r###"<?php
class N { public $self; public $v = 1; }
function mk(): N { $n = new N; $n->self = $n; return $n; }
$a = mk(); $b = mk();
for ($i = 0; $i < 3; $i++) {
    try { echo count(array_keys([$a, "x" => $a, "k" . $i => $b], $a)), "\n"; } catch (Error $e) { echo $e->getMessage(), "\n"; }
}
$list = []; for ($i = 0; $i < 40; $i++) { $list["key" . $i] = $a; } $list["last"] = $b;
try { echo count(array_keys($list, $a)), "\n"; } catch (Error $e) { echo $e->getMessage(), "\n"; }
echo json_encode(array_keys(["p" => 1, "q" => 2, "r" => 1], 1)), "\n";
$a->self = null; $b->self = null;
"###,
    );
    assert!(out.success, "{}", out.stderr);
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r###"Nesting level too deep - recursive dependency?
Nesting level too deep - recursive dependency?
Nesting level too deep - recursive dependency?
Nesting level too deep - recursive dependency?
["p","r"]
"###);
}
