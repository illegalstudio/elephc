//! Purpose:
//! End-to-end tests for calls that unpack a runtime array into a declared scalar variadic
//! (`int`, `float`, `bool` or `string ...$r`).
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected output is PHP's; the source path in error text is masked.
//! - Every program runs with `--heap-debug`: a converted, refused or half-collected tail must
//!   leave no live block.

use super::*;

/// Runs `source` with heap checks and asserts PHP's output and a clean leak summary.
fn assert_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "stderr: {}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Runs `source` and asserts PHP's output. For programs with enum cases, which live until exit
/// and so are always reported as live blocks.
fn assert_php_output(source: &str, expected: &str) {
    assert_eq!(compile_and_run(source), expected);
}

/// A runtime array unpacked into `int ...$r`, alone, after a regular argument, and filling a
/// regular parameter first, is converted or refused element by element as in PHP.
#[test]
fn test_spread_scalar_variadic_int_variadic() {
    assert_clean_output(
        r#"<?php
function h(int ...$r) { $o = count($r) . ":"; foreach ($r as $k => $v) { $o .= $k . "=" . gettype($v) . "(" . json_encode($v) . ")"; } return $o; }
function g(int $x, int ...$r) { return $x . "/" . h(...$r); }
function alone(array $a) { return h(...$a); }
function after(array $a) { return g(2, ...$a); }
function fills(array $a) { return g(...$a); }
foreach ([[1, '2', true, 3.0], [], [5 => 1, 9 => ' 7 '], [1, null], [2, 3, [4]], [1, 'x']] as $a) {
    try { echo alone($a), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo after($a), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo fills($a), "\n"; } catch (TypeError $e) { echo get_class($e), ":", str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
}
"#,
        r#"4:0=integer(1)1=integer(2)2=integer(1)3=integer(3)
2/4:0=integer(1)1=integer(2)2=integer(1)3=integer(3)
1/3:0=integer(2)1=integer(1)2=integer(3)
0:
2/0:
ArgumentCountError:Too few arguments to function g(), 0 passed in F on line 6 and exactly 1 expected
2:0=integer(1)1=integer(7)
2/2:0=integer(1)1=integer(7)
1/1:0=integer(7)
h(): Argument #2 must be of type int, null given, called in F on line 4
g(): Argument #3 must be of type int, null given, called in F on line 5
TypeError:g(): Argument #2 must be of type int, null given, called in F on line 6
h(): Argument #3 must be of type int, array given, called in F on line 4
g(): Argument #4 must be of type int, array given, called in F on line 5
TypeError:g(): Argument #3 must be of type int, array given, called in F on line 6
h(): Argument #2 must be of type int, string given, called in F on line 4
g(): Argument #3 must be of type int, string given, called in F on line 5
TypeError:g(): Argument #2 must be of type int, string given, called in F on line 6
"#,
    );
}

/// A runtime array unpacked into `float ...$r`, alone, after a regular argument, and filling a
/// regular parameter first, is converted or refused element by element as in PHP.
#[test]
fn test_spread_scalar_variadic_float_variadic() {
    assert_clean_output(
        r#"<?php
function h(float ...$r) { $o = count($r) . ":"; foreach ($r as $k => $v) { $o .= $k . "=" . gettype($v) . "(" . json_encode($v) . ")"; } return $o; }
function g(int $x, float ...$r) { return $x . "/" . h(...$r); }
function alone(array $a) { return h(...$a); }
function after(array $a) { return g(2, ...$a); }
function fills(array $a) { return g(...$a); }
foreach ([[1, '2.5', true, 3.5], [], [5 => 1, 9 => '1e2'], [1, null], [2, 3, [4]], [1, 'x']] as $a) {
    try { echo alone($a), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo after($a), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo fills($a), "\n"; } catch (TypeError $e) { echo get_class($e), ":", str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
}
"#,
        r#"4:0=double(1)1=double(2.5)2=double(1)3=double(3.5)
2/4:0=double(1)1=double(2.5)2=double(1)3=double(3.5)
1/3:0=double(2.5)1=double(1)2=double(3.5)
0:
2/0:
ArgumentCountError:Too few arguments to function g(), 0 passed in F on line 6 and exactly 1 expected
2:0=double(1)1=double(100)
2/2:0=double(1)1=double(100)
1/1:0=double(100)
h(): Argument #2 must be of type float, null given, called in F on line 4
g(): Argument #3 must be of type float, null given, called in F on line 5
TypeError:g(): Argument #2 must be of type float, null given, called in F on line 6
h(): Argument #3 must be of type float, array given, called in F on line 4
g(): Argument #4 must be of type float, array given, called in F on line 5
TypeError:g(): Argument #3 must be of type float, array given, called in F on line 6
h(): Argument #2 must be of type float, string given, called in F on line 4
g(): Argument #3 must be of type float, string given, called in F on line 5
TypeError:g(): Argument #2 must be of type float, string given, called in F on line 6
"#,
    );
}

/// A runtime array unpacked into `bool ...$r`, alone, after a regular argument, and filling a
/// regular parameter first, is converted or refused element by element as in PHP.
#[test]
fn test_spread_scalar_variadic_bool_variadic() {
    assert_clean_output(
        r#"<?php
function h(bool ...$r) { $o = count($r) . ":"; foreach ($r as $k => $v) { $o .= $k . "=" . gettype($v) . "(" . json_encode($v) . ")"; } return $o; }
function g(int $x, bool ...$r) { return $x . "/" . h(...$r); }
function alone(array $a) { return h(...$a); }
function after(array $a) { return g(2, ...$a); }
function fills(array $a) { return g(...$a); }
foreach ([[1, '', 'a', 0.0], [], [5 => true, 9 => '0'], [1, null], [2, 3, [4]], [1, new stdClass]] as $a) {
    try { echo alone($a), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo after($a), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo fills($a), "\n"; } catch (TypeError $e) { echo get_class($e), ":", str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
}
"#,
        r#"4:0=boolean(true)1=boolean(false)2=boolean(true)3=boolean(false)
2/4:0=boolean(true)1=boolean(false)2=boolean(true)3=boolean(false)
1/3:0=boolean(false)1=boolean(true)2=boolean(false)
0:
2/0:
ArgumentCountError:Too few arguments to function g(), 0 passed in F on line 6 and exactly 1 expected
2:0=boolean(true)1=boolean(false)
2/2:0=boolean(true)1=boolean(false)
1/1:0=boolean(false)
h(): Argument #2 must be of type bool, null given, called in F on line 4
g(): Argument #3 must be of type bool, null given, called in F on line 5
TypeError:g(): Argument #2 must be of type bool, null given, called in F on line 6
h(): Argument #3 must be of type bool, array given, called in F on line 4
g(): Argument #4 must be of type bool, array given, called in F on line 5
TypeError:g(): Argument #3 must be of type bool, array given, called in F on line 6
h(): Argument #2 must be of type bool, stdClass given, called in F on line 4
g(): Argument #3 must be of type bool, stdClass given, called in F on line 5
TypeError:g(): Argument #2 must be of type bool, stdClass given, called in F on line 6
"#,
    );
}

/// A runtime array unpacked into `string ...$r`, alone, after a regular argument, and filling a
/// regular parameter first, is converted or refused element by element as in PHP.
#[test]
fn test_spread_scalar_variadic_string_variadic() {
    assert_clean_output(
        r#"<?php
function h(string ...$r) { $o = count($r) . ":"; foreach ($r as $k => $v) { $o .= $k . "=" . gettype($v) . "(" . json_encode($v) . ")"; } return $o; }
function g(int $x, string ...$r) { return $x . "/" . h(...$r); }
function alone(array $a) { return h(...$a); }
function after(array $a) { return g(2, ...$a); }
function fills(array $a) { return g(...$a); }
foreach ([['p', 'q'], [1, 2.5, true], [], [5 => 'a', 9 => false], ['1', null], [2, 3, [4]]] as $a) {
    try { echo alone($a), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo after($a), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo fills($a), "\n"; } catch (TypeError $e) { echo get_class($e), ":", str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
}
"#,
        r#"2:0=string("p")1=string("q")
2/2:0=string("p")1=string("q")
TypeError:g(): Argument #1 ($x) must be of type int, string given, called in F on line 6
3:0=string("1")1=string("2.5")2=string("1")
2/3:0=string("1")1=string("2.5")2=string("1")
1/2:0=string("2.5")1=string("1")
0:
2/0:
ArgumentCountError:Too few arguments to function g(), 0 passed in F on line 6 and exactly 1 expected
2:0=string("a")1=string("")
2/2:0=string("a")1=string("")
TypeError:g(): Argument #1 ($x) must be of type int, string given, called in F on line 6
h(): Argument #2 must be of type string, null given, called in F on line 4
g(): Argument #3 must be of type string, null given, called in F on line 5
TypeError:g(): Argument #2 must be of type string, null given, called in F on line 6
h(): Argument #3 must be of type string, array given, called in F on line 4
g(): Argument #4 must be of type string, array given, called in F on line 5
TypeError:g(): Argument #3 must be of type string, array given, called in F on line 6
"#,
    );
}

/// The reported program: `...$a` of an `array` parameter reaches packed `string` storage.
#[test]
fn test_spread_scalar_variadic_reported_program() {
    assert_clean_output(
        r#"<?php
function h(int $x, string ...$r) { return $x . json_encode($r); }
function k(array $a) { return h(2, ...$a); }
echo k(['p', 'q']), k([1]), "\n";
"#,
        r#"2["p","q"]2["1"]
"#,
    );
}

/// A string key no parameter declares is collected under its name; a declared one binds it.
#[test]
fn test_spread_scalar_variadic_collects_names() {
    assert_clean_output(
        r#"<?php
function box(mixed $v): mixed { return $v; }
function hs(string ...$r) { foreach ($r as $k => $v) { echo $k, "=", $v, ";"; } return count($r); }
function hi(int $x, int ...$r) { $s = 0; foreach ($r as $k => $v) { $s += $v; echo $k, ":"; var_dump($v); } return $x + $s; }
function hf(float ...$r) { foreach ($r as $k => $v) { echo $k, ":"; var_dump($v); } }
function hb(int $x = 7, bool ...$r) { echo $x; foreach ($r as $k => $v) { echo $k, ":"; var_dump($v); } }
function ks(array $a) { return hs(...$a); }
function ki(array $a) { return hi(...$a); }
function kf(array $a) { hf(...$a); }
function kb(array $a) { hb(...$a); }
echo ks(['a' => 'x', 'b' => 2]), ks([1, 'k' => 'v']), ks([]), "\n";
echo ki([1, '2', 'z' => 3]), ki(['x' => 5, 'q' => '7']), "\n";
kf(['a' => 1, 'b' => '2.5']); kb(['on' => 1, 'off' => '']); kb([3, 'x']);
try { ks([1, 'a' => []]); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
$b = ['m' => 'n', 'o' => 'p']; echo hs(...$b), "\n";
$c = [5 => 'n', 9 => 'p']; echo hs(...$c), "\n";
echo hs("lit", "two"), "\n";
"#,
        r#"a=x;b=2;20=1;k=v;20
0:int(2)
z:int(3)
6q:int(7)
12
a:float(1)
b:float(2.5)
7on:bool(true)
off:bool(false)
30:bool(true)
hs(): Argument #2 must be of type string, array given, called in F on line 7
m=n;o=p;2
0=n;1=p;2
0=lit;1=two;2
"#,
    );
}

/// Methods, overrides, interface calls, constructors and `parent::` calls agree on the collector.
#[test]
fn test_spread_scalar_variadic_method_calls() {
    assert_clean_output(
        r#"<?php
interface I { function m(int $p, string ...$r): string; }
class A implements I {
  public array $got;
  function __construct(int ...$n) { $this->got = $n; }
  function m(int $p, string ...$r): string { $o = "A$p"; foreach ($r as $k => $v) $o .= "$k=$v,"; return $o; }
  static function s(bool ...$r) { return json_encode($r) . static::class; }
}
class B extends A {
  function __construct(int ...$n) { parent::__construct(...$n); }
  function m(int $p, string ...$r): string { return "B" . implode("|", $r) . parent::m($p, ...$r); }
  static function s(bool ...$r) { return "B" . count($r) . parent::s(...$r); }
}
function go(I $i, array $a) { return $i->m(1, ...$a) . $i->m(...$a) . $i->m(4, "plain", "x"); }
function goA(A $i, array $a) { return $i->m(1, ...$a) . $i->m(9, "q"); }
function mk(string $c, array $a) { return $c === 'A' ? new A(...$a) : new B(...$a); }
foreach ([new A, new B] as $o) {
 echo go($o, ['5', 6]), " ", goA($o, ['k' => 'v', 'l' => 2]), "\n";
}
echo json_encode(mk('A', ['1', 2, 'z' => 3])->got), json_encode(mk('B', ['1', 2])->got), json_encode((new B(4, 5))->got), "\n";
function st(array $a) { return A::s(...$a) . B::s(...$a) . B::s(true, false); }
echo st([1, '', 'n' => 'x']), "\n";
"#,
        r#"A10=5,1=6,A50=6,A40=plain,1=x, A1k=v,l=2,A90=q,
B5|6A10=5,1=6,B6A50=6,Bplain|xA40=plain,1=x, Bv|2A1k=v,l=2,BqA90=q,
{"0":1,"1":2,"z":3}[1,2][4,5]
{"0":true,"1":false,"n":true}AB3{"0":true,"1":false,"n":true}BB2[true,false]B
"#,
    );
}

/// A function that receives the unpack while its own body is being checked still collects names.
#[test]
fn test_spread_scalar_variadic_recursive_calls() {
    assert_clean_output(
        r#"<?php
function p(int $d, string ...$r): string { return $d > 0 ? q($d - 1, $r) : json_encode($r); }
function q(int $d, array $a): string { return p($d, ...$a); }
echo p(2, "x", "y"), q(1, ['a' => 1, 'b' => 2]), "\n";
"#,
        r#"["x","y"]{"a":"1","b":"2"}
"#,
    );
}

/// A literal named call to the same function does not stop the conversion.
#[test]
fn test_spread_scalar_variadic_mixed_with_named_call() {
    assert_clean_output(
        r#"<?php
function h(string ...$r) { $o = ""; foreach ($r as $k => $v) { $o .= "$k=" . json_encode($v) . ","; } return $o; }
function k(array $a) { return h(...$a); }
echo k([1, 2]), h(a: 'x', b: 'y'), h('p', 'q'), "\n";
"#,
        r#"0="1",1="2",a="x",b="y",0="p",1="q",
"#,
    );
}

/// Bodies that sort, sum, index, append to and forward the converted collector.
#[test]
fn test_spread_scalar_variadic_bodies() {
    assert_clean_output(
        r#"<?php
function a1(string ...$r) { sort($r); return implode(",", $r); }
function a2(int ...$r): int { return max($r) + array_sum($r); }
function a3(string ...$r): string { $t = ''; for ($i = 0; $i < count($r); $i++) { $t .= strtoupper($r[$i]); } return $t; }
function a4(float ...$r): float { $t = 0.0; foreach ($r as $x) { $t += $x; } return $t; }
function a5(string ...$r): array { $r[] = "end"; return array_map(fn($s) => strlen($s), $r); }
function a6(int ...$r) { return $r[0] <=> $r[1]; }
function take(string $s) { return "<$s>"; }
function a7(string ...$r) { return take($r[1]) . take(...$r); }
function a8(string $x, string ...$r) { return a1($x, ...$r); }
function run(array $a) { return a1(...$a) . a2(...$a) . a3(...$a) . a4(...$a) . json_encode(a5(...$a)) . a6(...$a) . a7(...$a) . a8(...$a); }
echo run(['3', 11]), "\n";
"#,
        r#"3,112531114[1,2,3]-1<11><3>3,11
"#,
    );
}

/// `__toString()` converts an element; when it throws, what was collected is released.
#[test]
fn test_spread_scalar_variadic_stringable_elements() {
    assert_clean_output(
        r#"<?php
class S { function __construct(public string $v) {} function __toString(): string { if ($this->v === 'boom') throw new RuntimeException('boom'); return "<" . $this->v . ">"; } function __destruct() { echo "~", $this->v; } }
function h(int $x, string ...$r) { return $x . json_encode($r); }
function k(array $a) { return h(2, ...$a); }
function m(array $a) { return h(...$a); }
echo k([new S('a'), 'q', new S('b')]), "\n";
try { echo k([new S('a'), 'q', new S('boom'), 'z']), "\n"; } catch (RuntimeException $e) { echo "caught ", $e->getMessage(), "\n"; }
unset($e);
echo m([7, new S('a'), 'q', new S('b')]), "\n";
try { echo m(["7", str_repeat("x", 5), new S('boom'), 'z']), "\n"; } catch (RuntimeException $e) { echo "caught ", $e->getMessage(), "\n"; }
unset($e);
"#,
        r#"~a~b2["<a>","q","<b>"]
~a~boomcaught boom
~a~b7["<a>","q","<b>"]
~boomcaught boom
"#,
    );
}

/// Several spreads, defaults the array leaves out, and too few values for the regular parameters.
#[test]
fn test_spread_scalar_variadic_several_spreads_and_defaults() {
    assert_clean_output(
        r#"<?php
function h(string ...$r) { return json_encode($r); }
function d(int $x, int $y = 7, string ...$r) { return "$x,$y" . json_encode($r); }
function e(int $x, int $y, string ...$r) { return "$x,$y" . json_encode($r); }
function two(array $a, array $b) { return h(...$a, ...$b) . h("lit", ...$a, ...$b) . d(...$a, ...$b); }
function def(array $a) { return d(...$a); }
function exact(array $a) { return e(...$a); }
echo two([1, 2], [3]), def([1]), def(['2', 3, 4.5]), def(['y' => 9, 'x' => 8]), "\n";
foreach (['def', 'exact'] as $f) {
    try { echo $f === 'def' ? def([]) : exact([1]); } catch (ArgumentCountError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
}
"#,
        r#"["1","2","3"]["lit","1","2","3"]1,2["3"]1,7[]2,3["4.5"]8,9[]
Too few arguments to function d(), 0 passed in F on line 6 and at least 1 expected
Too few arguments to function e(), 1 passed in F on line 7 and exactly 2 expected
"#,
    );
}

/// Closures and arrow functions convert what they collect too.
#[test]
fn test_spread_scalar_variadic_closures() {
    assert_clean_output(
        r#"<?php
function k(array $a) {
    $f = function (int $x, string ...$r) { return $x . json_encode($r); };
    $g = fn(int ...$n) => json_encode($n);
    return $f(1, ...$a) . $g(...$a);
}
echo k(['1', 2]), k(['n' => 3]), "\n";
"#,
        r#"1["1","2"][1,2]1{"n":"3"}{"n":3}
"#,
    );
}

/// A `mixed` source is iterated when it is an array or a Traversable, and refused otherwise.
#[test]
fn test_spread_scalar_variadic_mixed_source() {
    assert_clean_output(
        r#"<?php
function h(int $x, string ...$r) { return $x . json_encode($r); }
function k(mixed $a) { return h(1, ...$a); }
foreach ([[1], new ArrayIterator(['a' => 1, 'b' => 2]), 5, null] as $v) {
    try { echo k($v), "\n"; } catch (TypeError $e) { echo substr($e->getMessage(), 0, 44), "\n"; }
}
"#,
        r#"1["1"]
1{"a":"1","b":"2"}
Only arrays and Traversables can be unpacked
Only arrays and Traversables can be unpacked
"#,
    );
}

/// Under `strict_types=1` only the exact scalar passes, plus an `int` for `float`.
#[test]
fn test_spread_scalar_variadic_strict_types() {
    assert_clean_output(
        r#"<?php
declare(strict_types=1);
function s(string ...$r) { return json_encode($r); }
function i(int ...$r) { return json_encode($r); }
function f(float ...$r) { $t = 0.5; foreach ($r as $v) { $t += $v; } return $t; }
function b(bool ...$r) { return json_encode($r); }
function run(string $t, array $a) { return match ($t) { "s" => s(...$a), "i" => i(...$a), "f" => f(...$a), default => b(...$a) }; }
foreach ([["s", ["a"]], ["s", ["a", 1]], ["i", [1, 2]], ["i", [1, 2.0]], ["f", [1, 2.5]], ["f", ["1"]], ["b", [true]], ["b", [true, false, 0]]] as [$t, $a]) {
    try { echo run($t, $a), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
}
"#,
        r#"["a"]
s(): Argument #2 must be of type string, int given, called in F on line 7
[1,2]
i(): Argument #2 must be of type int, float given, called in F on line 7
4
f(): Argument #1 must be of type float, string given, called in F on line 7
[true]
b(): Argument #3 must be of type bool, int given, called in F on line 7
"#,
    );
}

/// Direct arguments of a function that also receives an unpack are converted as before.
#[test]
fn test_spread_scalar_variadic_direct_arguments() {
    assert_clean_output(
        r#"<?php
function f(float ...$r) { foreach ($r as $k => $v) { echo $k, "="; var_dump($v); } }
function i(int ...$r) { foreach ($r as $k => $v) { echo $k, "="; var_dump($v); } }
function b(bool ...$r) { foreach ($r as $k => $v) { echo $k, "="; var_dump($v); } }
function unpack_all(array $a) { f(...$a); i(...$a); b(...$a); }
function direct(mixed $m, int $n) { f($n, $m, 2); i($n, $m); b(true, $m); }
unpack_all([1, 'k' => 2]);
direct("7", 5);
$c = fn(float ...$r) => gettype($r[0]);
echo $c(1), "\n";
"#,
        r#"0=float(1)
k=float(2)
0=int(1)
k=int(2)
0=bool(true)
k=bool(true)
0=float(5)
1=float(7)
2=float(2)
0=int(5)
1=int(7)
0=bool(true)
1=bool(true)
double
"#,
    );
}

/// Interfaces with enum and class implementations, abstract methods and trait methods.
#[test]
fn test_spread_scalar_variadic_shared_contracts() {
    assert_php_output(
        r#"<?php
interface I { function m(int $p, string ...$r): string; }
interface J extends I {}
interface Only { function o(int ...$r): string; }
enum E implements I, Only { case A;
  function m(int $p, string ...$r): string { $o = "E$p"; foreach ($r as $k => $v) $o .= "$k=" . json_encode($v) . ","; return $o; }
  function o(int ...$r): string { $o = "o"; foreach ($r as $k => $v) $o .= "$k=" . json_encode($v) . ","; return $o; } }
class C implements J { function m(int $p, string ...$r): string { $o = "C$p"; foreach ($r as $k => $v) $o .= "$k=" . json_encode($v) . ","; return $o; } }
abstract class Ab { abstract function q(float ...$f): string; function run(array $a) { return $this->q(...$a) . $this->q(1, 2); } }
class Q extends Ab { function q(float ...$f): string { $o = "q"; foreach ($f as $k => $v) $o .= "$k=" . gettype($v) . ","; return $o; } }
trait T { function t(array $a) { return $this->z(...$a); } private function z(string ...$r) { return json_encode($r); } }
class TT { use T; }
function go(I $i, array $a) { return $i->m(1, ...$a) . $i->m(2, "p", "q"); }
function goj(J $i, array $a) { return $i->m(1, ...$a); }
function on(Only $i, array $a) { return $i->o(...$a) . $i->o(5, 6); }
echo go(E::A, ['x', 2]), go(new C, ['x', 'n' => 2]), go(E::A, ['n' => 2]), goj(new C, [1, 'k' => 2]), "\n";
echo on(E::A, ['1', 'n' => 2]), (new Q)->run([1, 'z' => '2']), (new TT)->t([1, 'z' => 2]), "\n";
"#,
        r#"E10="x",1="2",E20="p",1="q",C10="x",n="2",C20="p",1="q",E1n="2",E20="p",1="q",C10="1",k="2",
o0=1,n=2,o0=5,1=6,q0=double,z=double,q0=double,1=double,{"0":"1","z":"2"}
"#,
    );
}

/// A name two unpacked arrays both hold, declared or not, is refused.
#[test]
fn test_spread_scalar_variadic_repeated_names() {
    assert_clean_output(
        r#"<?php
function h(string ...$r) { return json_encode($r); }
function g(int $x, string ...$r) { return $x . json_encode($r); }
function k(array $a, array $b) { return h(...$a, ...$b); }
function l(array $a, array $b) { return g(...$a, ...$b); }
foreach ([[['z' => 1], ['z' => 2]], [['z' => 1], ['y' => 2]], [[1, 'z' => 1], ['y' => 3, 'z' => 2]], [['x' => 4], ['x' => 5]], [[1], [2, 'x' => 3]]] as [$a, $b]) {
    try { echo k($a, $b), "\n"; } catch (Error $e) { echo get_class($e), $e->getMessage(), "\n"; }
    try { echo l($a, $b), "\n"; } catch (Error $e) { echo get_class($e), str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
}
"#,
        r#"ErrorNamed parameter $z overwrites previous argument
ErrorNamed parameter $z overwrites previous argument
{"z":"1","y":"2"}
ArgumentCountErrorToo few arguments to function g(), 0 passed in F on line 5 and exactly 1 expected
ErrorNamed parameter $z overwrites previous argument
ErrorNamed parameter $z overwrites previous argument
ErrorNamed parameter $x overwrites previous argument
ErrorNamed parameter $x overwrites previous argument
{"0":"1","1":"2","x":"3"}
ErrorNamed parameter $x overwrites previous argument
"#,
    );
}

/// An override that accepts more receives the elements as they are, and an equal one is named
/// by its own class in the `TypeError`, for every way the call selects it.
#[test]
fn test_spread_scalar_variadic_wider_overrides() {
    assert_clean_output(
        r#"<?php
function d(array $r) { $o = ""; foreach ($r as $k => $v) { $o .= $k . "=" . gettype($v) . ","; } return $o; }
interface I { function m(string ...$r); }
class A implements I {
    function m(string ...$r) { return "A" . d($r); }
    static function s(int ...$r) { return "A" . d($r); }
    static function late(array $a) { return static::s(...$a); }
    function own(array $a) { return $this->m(...$a); }
}
class B extends A {
    function m(mixed ...$r) { return "B" . d($r); }
    static function s(mixed ...$r) { return "B" . d($r); }
}
class C extends B {}
class D extends A {
    function m(string ...$r) { return "D" . d($r); }
    static function s(int ...$r) { return "D" . d($r); }
}
function byClass(A $o, array $a) { return $o->m(...$a); }
function byInterface(I $o, array $a) { return $o->m(...$a); }
function prefixed(A $o, array $a) { return $o->m("s", ...$a); }
function twice(A $o, array $a) { return $o->m(...$a, ...$a); }
function ints(A $o) { $l = [1, 2]; return $o->m(...$l); }
function run(string $how, A $o, array $a) {
    return match ($how) {
        'class' => byClass($o, $a), 'interface' => byInterface($o, $a), 'prefixed' => prefixed($o, $a),
        'this' => $o->own($a), 'twice' => twice($o, $a), 'ints' => ints($o),
        default => $o instanceof C ? C::late($a) : ($o instanceof B ? B::late($a) : ($o instanceof D ? D::late($a) : A::late($a))),
    };
}
foreach ([new A, new B, new C, new D] as $o) {
    foreach ([[1, '2'], ['j' => 1, 'k' => 2], [null], [2, [1]]] as $a) {
        foreach (['class', 'interface', 'prefixed', 'this', 'twice', 'ints', 'late'] as $how) {
            try {
                echo $how, " ", run($how, $o, $a), "\n";
            } catch (Error $e) {
                echo get_class($e), ": ", str_replace(__FILE__, "F", $e->getMessage()), "\n";
            }
        }
    }
}
"#,
        r#"class A0=string,1=string,
interface A0=string,1=string,
prefixed A0=string,1=string,2=string,
this A0=string,1=string,
twice A0=string,1=string,2=string,3=string,
ints A0=string,1=string,
late A0=integer,1=integer,
class Aj=string,k=string,
interface Aj=string,k=string,
prefixed A0=string,j=string,k=string,
this Aj=string,k=string,
twice Error: Named parameter $j overwrites previous argument
ints A0=string,1=string,
late Aj=integer,k=integer,
class TypeError: A::m(): Argument #1 must be of type string, null given, called in F on line 19
interface TypeError: A::m(): Argument #1 must be of type string, null given, called in F on line 20
prefixed TypeError: A::m(): Argument #2 must be of type string, null given, called in F on line 21
this TypeError: A::m(): Argument #1 must be of type string, null given, called in F on line 8
twice TypeError: A::m(): Argument #1 must be of type string, null given, called in F on line 22
ints A0=string,1=string,
late TypeError: A::s(): Argument #1 must be of type int, null given, called in F on line 7
class TypeError: A::m(): Argument #2 must be of type string, array given, called in F on line 19
interface TypeError: A::m(): Argument #2 must be of type string, array given, called in F on line 20
prefixed TypeError: A::m(): Argument #3 must be of type string, array given, called in F on line 21
this TypeError: A::m(): Argument #2 must be of type string, array given, called in F on line 8
twice TypeError: A::m(): Argument #2 must be of type string, array given, called in F on line 22
ints A0=string,1=string,
late TypeError: A::s(): Argument #2 must be of type int, array given, called in F on line 7
class B0=integer,1=string,
interface B0=integer,1=string,
prefixed B0=string,1=integer,2=string,
this B0=integer,1=string,
twice B0=integer,1=string,2=integer,3=string,
ints B0=integer,1=integer,
late B0=integer,1=string,
class Bj=integer,k=integer,
interface Bj=integer,k=integer,
prefixed B0=string,j=integer,k=integer,
this Bj=integer,k=integer,
twice Error: Named parameter $j overwrites previous argument
ints B0=integer,1=integer,
late Bj=integer,k=integer,
class B0=NULL,
interface B0=NULL,
prefixed B0=string,1=NULL,
this B0=NULL,
twice B0=NULL,1=NULL,
ints B0=integer,1=integer,
late B0=NULL,
class B0=integer,1=array,
interface B0=integer,1=array,
prefixed B0=string,1=integer,2=array,
this B0=integer,1=array,
twice B0=integer,1=array,2=integer,3=array,
ints B0=integer,1=integer,
late B0=integer,1=array,
class B0=integer,1=string,
interface B0=integer,1=string,
prefixed B0=string,1=integer,2=string,
this B0=integer,1=string,
twice B0=integer,1=string,2=integer,3=string,
ints B0=integer,1=integer,
late B0=integer,1=string,
class Bj=integer,k=integer,
interface Bj=integer,k=integer,
prefixed B0=string,j=integer,k=integer,
this Bj=integer,k=integer,
twice Error: Named parameter $j overwrites previous argument
ints B0=integer,1=integer,
late Bj=integer,k=integer,
class B0=NULL,
interface B0=NULL,
prefixed B0=string,1=NULL,
this B0=NULL,
twice B0=NULL,1=NULL,
ints B0=integer,1=integer,
late B0=NULL,
class B0=integer,1=array,
interface B0=integer,1=array,
prefixed B0=string,1=integer,2=array,
this B0=integer,1=array,
twice B0=integer,1=array,2=integer,3=array,
ints B0=integer,1=integer,
late B0=integer,1=array,
class D0=string,1=string,
interface D0=string,1=string,
prefixed D0=string,1=string,2=string,
this D0=string,1=string,
twice D0=string,1=string,2=string,3=string,
ints D0=string,1=string,
late D0=integer,1=integer,
class Dj=string,k=string,
interface Dj=string,k=string,
prefixed D0=string,j=string,k=string,
this Dj=string,k=string,
twice Error: Named parameter $j overwrites previous argument
ints D0=string,1=string,
late Dj=integer,k=integer,
class TypeError: D::m(): Argument #1 must be of type string, null given, called in F on line 19
interface TypeError: D::m(): Argument #1 must be of type string, null given, called in F on line 20
prefixed TypeError: D::m(): Argument #2 must be of type string, null given, called in F on line 21
this TypeError: D::m(): Argument #1 must be of type string, null given, called in F on line 8
twice TypeError: D::m(): Argument #1 must be of type string, null given, called in F on line 22
ints D0=string,1=string,
late TypeError: D::s(): Argument #1 must be of type int, null given, called in F on line 7
class TypeError: D::m(): Argument #2 must be of type string, array given, called in F on line 19
interface TypeError: D::m(): Argument #2 must be of type string, array given, called in F on line 20
prefixed TypeError: D::m(): Argument #3 must be of type string, array given, called in F on line 21
this TypeError: D::m(): Argument #2 must be of type string, array given, called in F on line 8
twice TypeError: D::m(): Argument #2 must be of type string, array given, called in F on line 22
ints D0=string,1=string,
late TypeError: D::s(): Argument #2 must be of type int, array given, called in F on line 7
"#,
    );
}

/// A `Traversable` runs to its end before the next argument is evaluated and before any value it
/// yielded is checked or converted, for a scalar variadic and for fixed parameters.
#[test]
fn test_unpacked_traversable_runs_before_later_arguments_and_checks() {
    assert_clean_output(
        r#"<?php
class T {
    function __construct(public string $n) {}
    function __toString() { echo "cast{$this->n} "; return $this->n; }
    function __destruct() { echo "~{$this->n} "; }
}
function gen() { echo "g1 "; yield new T("a"); echo "g2 "; yield 2; echo "g3 "; }
function badgen() { echo "g1 "; yield []; echo "g2 "; yield 2; }
function later() { echo "later "; return ["L"]; }
function throws(): array { echo "throws "; throw new Exception("late"); }
function f(string ...$r) { return json_encode($r); }
function n(?string ...$r) { return json_encode($r); }
function i(int $k, int ...$r) { return $k . json_encode($r); }
function fixed(string $a, string $b, string $c) { return $a . $b . $c; }
function t(callable $c) {
    try { echo $c(), "\n"; } catch (Throwable $e) { echo explode(", called", $e->getMessage())[0], "\n"; }
}
function one(mixed $g) { return f(...$g); }
function oneNull(mixed $g) { return n(...$g); }
function oneInt(mixed $g) { return i(1, ...$g); }
function two(mixed $g) { return f(...$g, ...later()); }
function twoThrows(mixed $g) { return f("p", ...$g, ...throws()); }
function twoFixed(mixed $g) { return fixed(...$g, ...later()); }
t(fn() => one(gen()));
t(fn() => oneNull(gen()));
t(fn() => one(badgen()));
t(fn() => oneNull(badgen()));
t(fn() => oneInt(badgen()));
t(fn() => two(gen()));
t(fn() => two(badgen()));
t(fn() => twoThrows(gen()));
t(fn() => twoFixed(gen()));
"#,
        r#"g1 g2 g3 casta ~a ["a","2"]
g1 g2 g3 casta ~a ["a","2"]
g1 g2 f(): Argument #1 must be of type string, array given
g1 g2 n(): Argument #1 must be of type ?string, array given
g1 g2 i(): Argument #2 must be of type int, array given
g1 g2 g3 later casta ~a ["a","2","L"]
g1 g2 later f(): Argument #1 must be of type string, array given
g1 g2 g3 throws ~a late
g1 g2 g3 later casta ~a a2L
"#,
    );
}

/// An override that declares another element type (`?string`, `mixed`) binds the unpacked elements
/// to its own declaration and reports refusals under its own name.
#[test]
fn test_override_with_nullable_variadic_binds_its_own_type() {
    assert_clean_output(
        r#"<?php
interface I { function m(string ...$r); }
class A implements I { function m(string ...$r) { return "A" . json_encode($r); } }
class B extends A { function m(?string ...$r) { return "B" . json_encode($r); } }
class B2 extends B { }
class D extends B2 { function m(mixed ...$r) { return "D" . json_encode($r); } }
class D2 extends D { }
class S { static function m(int ...$r) { return "S" . json_encode($r); }
    static function run(array $a) { return static::m(...$a); } }
class N extends S { static function m(?int ...$r) { return "N" . json_encode($r); } }
function t(callable $c) {
    try { echo $c(), "\n"; } catch (TypeError $e) { echo explode(", called", $e->getMessage())[0], "\n"; }
}
function go(A $o, array $a) { return $o->m("p", ...$a); }
function goI(I $o, array $a) { return $o->m(...$a); }
foreach ([new A, new B, new B2, new D, new D2] as $o) {
    t(fn() => go($o, [1, "k" => 2.5]));
    t(fn() => go($o, [null, []]));
    t(fn() => goI($o, ["k" => true, "l" => []]));
}
t(fn() => N::run(["1", 2]));
t(fn() => N::run([null, []]));
t(fn() => S::run([null]));
"#,
        r#"A{"0":"p","1":"1","k":"2.5"}
A::m(): Argument #2 must be of type string, null given
A::m(): Argument #1 must be of type string, array given
B{"0":"p","1":"1","k":"2.5"}
B::m(): Argument #3 must be of type ?string, array given
B::m(): Argument #1 must be of type ?string, array given
B{"0":"p","1":"1","k":"2.5"}
B::m(): Argument #3 must be of type ?string, array given
B::m(): Argument #1 must be of type ?string, array given
D{"0":"p","1":1,"k":2.5}
D["p",null,[]]
D{"k":true,"l":[]}
D{"0":"p","1":1,"k":2.5}
D["p",null,[]]
D{"k":true,"l":[]}
N[1,2]
N::m(): Argument #2 must be of type ?int, array given
S::m(): Argument #1 must be of type int, null given
"#,
    );
}

/// PHP numbers every refused name as the argument after the last positional one.
#[test]
fn test_refused_name_reports_the_position_after_positional_arguments() {
    assert_clean_output(
        r#"<?php
function f(string ...$r) { return json_encode($r); }
function g(int $n, ?int ...$r) { return $n . json_encode($r); }
function t(callable $c) { try { echo $c(), "\n"; } catch (Throwable $e) { echo explode(", called", $e->getMessage())[0], "\n"; } }
function go(array $a) { return f(...$a); }
function gg(array $a) { return g(...$a); }
function g3(array $a) { return g(3, ...$a); }
function two(array $a, array $b) { return f(...$a, ...$b); }
t(fn() => go(["a" => "ok", "b" => []]));
t(fn() => go(["x", "a" => "ok", "b" => []]));
t(fn() => go(["x", "y", "b" => []]));
t(fn() => go(["x", [], "b" => 1]));
t(fn() => gg([1, 2, "a" => 3, "b" => "x"]));
t(fn() => gg(["n" => 1, "a" => 3, "b" => "x"]));
t(fn() => g3([2, "a" => 3, "b" => "x"]));
t(fn() => g3(["a" => 3, "b" => "x"]));
t(fn() => two(["x"], ["a" => "ok", "b" => []]));
t(fn() => two(["x"], [2, "c" => [], "b" => []]));
t(fn() => two(["k" => "x"], ["b" => []]));
"#,
        r#"f(): Argument #1 must be of type string, array given
f(): Argument #2 must be of type string, array given
f(): Argument #3 must be of type string, array given
f(): Argument #2 must be of type string, array given
g(): Argument #3 must be of type ?int, string given
g(): Argument #2 must be of type ?int, string given
g(): Argument #3 must be of type ?int, string given
g(): Argument #2 must be of type ?int, string given
f(): Argument #2 must be of type string, array given
f(): Argument #3 must be of type string, array given
f(): Argument #1 must be of type string, array given
"#,
    );
}

/// Every key of an unpacked source is checked before any value is converted: a positional value
/// after a name, and a `Traversable` key that is neither an integer nor a string.
#[test]
fn test_unpacked_keys_are_checked_before_any_value() {
    assert_clean_output(
        r#"<?php
class T { function __construct(public string $n) {} function __toString() { echo "cast{$this->n} "; return $this->n; } function __destruct() { echo "~{$this->n} "; } }
function f(string ...$r) { return json_encode($r); }
function i(int ...$r) { return json_encode($r); }
function g(string $a, ?string ...$r) { return $a . json_encode($r); }
function fixed(int $a, int $b) { return $a . $b; }
function arr() { return ["k" => [], 0 => "ok"]; }
function str() { return ["k" => new T("k"), 0 => "ok"]; }
function floatKey() { yield 1.5 => "7"; }
function nullKey() { yield "a" => "7"; yield null => "8"; }
function boolKeys() { yield 1 => 1; yield true => 2; }
function t(callable $c) { try { echo $c(), "\n"; } catch (Throwable $e) { echo get_class($e), ": ", explode(", called", $e->getMessage())[0], "\n"; } }
function one(mixed $m) { return i(...$m); }
function pre(array $a) { return f("p", ...$a); }
function reg(array $a) { return g(...$a); }
function fx(mixed $m) { return fixed(...$m); }
t(fn() => f(...arr()));
t(fn() => f(...str()));
t(fn() => pre(arr()));
t(fn() => pre(str()));
t(fn() => reg(["a" => "x", "k" => [], 0 => "y"]));
t(fn() => reg(["k" => [], "a" => "x"]));
t(fn() => one(floatKey()));
t(fn() => one(nullKey()));
t(fn() => one(boolKeys()));
t(fn() => fx(boolKeys()));
t(fn() => one([3 => "1", 1 => "2"]));
"#,
        r#"Error: Cannot use positional argument after named argument during unpacking
~k Error: Cannot use positional argument after named argument during unpacking
Error: Cannot use positional argument after named argument during unpacking
~k Error: Cannot use positional argument after named argument during unpacking
Error: Cannot use positional argument after named argument during unpacking
TypeError: g(): Argument #2 must be of type ?string, array given
Error: Keys must be of type int|string during argument unpacking
Error: Keys must be of type int|string during argument unpacking
Error: Keys must be of type int|string during argument unpacking
Error: Keys must be of type int|string during argument unpacking
[1,2]
"#,
    );
}

/// A later argument that throws releases the values unpacked so far from the first to the last.
#[test]
fn test_unpacked_values_are_released_in_order_when_a_later_argument_throws() {
    assert_clean_output(
        r#"<?php
class D { function __construct(public string $n) {} function __destruct() { echo "~{$this->n} "; } function __toString() { return $this->n; } }
function D0(): mixed { return new D("0"); }
function boom(): array { throw new Exception("boom"); }
function f(string ...$r) { return json_encode($r); }
function g(string $a, string $b, string ...$r) { return $a . $b . json_encode($r); }
function h(string $a, string $b, string $c) { return $a; }
function src() { yield new D("1"); yield new D("2"); yield new D("3"); }
function a1(mixed $m) { return f(...$m, ...boom()); }
function a2(mixed $m) { return g(...$m, ...boom()); }
function a3(mixed $m) { return h(...$m, ...boom()); }
function a4(mixed $m) { return g(D0(), ...$m, ...boom()); }
foreach (["a1", "a2", "a3", "a4"] as $w) { try { echo match ($w) { "a1" => a1(src()), "a2" => a2(src()), "a3" => a3(src()), "a4" => a4(src()) }; } catch (Exception $e) { echo $e->getMessage(), "\n"; } unset($e); }
"#,
        r#"~1 ~2 ~3 boom
~1 ~2 ~3 boom
~1 ~2 ~3 boom
~0 ~1 ~2 ~3 boom
"#,
    );
}

/// A refused scalar union or `array` parameter throws before a later argument is converted.
#[test]
fn test_unpacked_union_parameter_is_checked_before_later_conversions() {
    assert_clean_output(
        r#"<?php
class T { function __construct(public string $n) {} function __toString() { echo "cast{$this->n} "; return $this->n; } }
function v(int|string $x, string ...$r) { return json_encode([$x, $r]); }
function x(int|string $x, string $r) { return json_encode([$x, $r]); }
function n(string $s, int|string|null $x, string ...$r) { return json_encode([$s, $x, $r]); }
function a(array $x, string ...$r) { return json_encode([$x, $r]); }
function t(callable $c) { try { echo $c(), "\n"; } catch (TypeError $e) { echo explode(", called", $e->getMessage())[0], "\n"; } }
function gv(mixed $m) { return v(...$m); }
function gx(mixed $m) { return x(...$m); }
function gn(mixed $m) { return n(...$m); }
function ga(mixed $m) { return a(...$m); }
foreach ([[], null, 7, "s"] as $first) {
    t(fn() => gv([$first, new T("r")]));
    t(fn() => gx([$first, new T("r")]));
    t(fn() => gn([new T("s"), $first, new T("r")]));
    t(fn() => ga([$first, new T("r")]));
}
t(fn() => gv([[], []]));
"#,
        r#"v(): Argument #1 ($x) must be of type string|int, array given
x(): Argument #1 ($x) must be of type string|int, array given
casts n(): Argument #2 ($x) must be of type string|int|null, array given
castr [[],["r"]]
v(): Argument #1 ($x) must be of type string|int, null given
x(): Argument #1 ($x) must be of type string|int, null given
casts castr ["s",null,["r"]]
a(): Argument #1 ($x) must be of type array, null given
castr [7,["r"]]
castr [7,"r"]
casts castr ["s",7,["r"]]
a(): Argument #1 ($x) must be of type array, int given
castr ["s",["r"]]
castr ["s","r"]
casts castr ["s","s",["r"]]
a(): Argument #1 ($x) must be of type array, string given
v(): Argument #1 ($x) must be of type string|int, array given
"#,
    );
}

/// Methods, constructors and `new static()` bind an unpacked array to a scalar variadic as
/// functions do, one argument at a time.
#[test]
fn test_unpacked_array_reaches_method_and_constructor_scalar_variadics() {
    assert_clean_output(
        r#"<?php
class T { public function __construct(public string $n){} public function __destruct(){ echo "~{$this->n} "; } }
class P { public array $r; public int $a;
 public function __construct(int $a = 7, string ...$r){ $this->a=$a; $this->r=$r; }
 public static function mk(array $x): static { return new static(...$x); }
 public function m(int $a, float ...$r): string { return $a . json_encode($r); }
 public static function s(string ...$r): string { return json_encode($r); } }
class C extends P { public function show(): string { return static::class . $this->a . json_encode($this->r); } }
function f(int $a, string ...$r): string { return $a . json_encode($r); }
function g(array $x, array $y): void {
  $o = new P(...$x); echo $o->a, json_encode($o->r), "\n";
  $c = C::mk($x); echo json_encode($c->r), "\n";
  echo $o->m(...$x), P::s(...$x), f(...$x, ...$y), "\n";
}
function t(callable $c): void { try { echo $c(), "\n"; } catch (Throwable $e) { echo get_class($e), ': ', explode(' in ', $e->getMessage())[0], "\n"; } }
g([1, 2, "3"], [4.5, true]);
function h(array $x, array $y): string { return f(...$x, ...$y); }
t(fn() => h(["a" => 1], [2, 3]));
t(fn() => h([], []));
t(fn() => h([1, []], [2]));
t(fn() => h(["x"], [[]]));
t(fn() => h([1], ["a" => 2]));
t(fn() => h([1, "k"], ["z" => 5]));
function late(): array { echo "late "; return [[]]; }
function k(array $x): string { return f(...$x, ...late()); }
t(fn() => k([1, 2]));
t(fn() => k(["a" => 1, 5]));
t(fn() => k([new T("p"), new T("q")]));
function i(mixed $m): string { return f(...$m); }
t(fn() => i(5));
echo "end\n";
"#,
        r#"1["2","3"]
["2","3"]
1[2,3]["1","2","3"]1["2","3","4.5","1"]
1["2","3"]
ArgumentCountError: Too few arguments to function f(), 0 passed
TypeError: f(): Argument #2 must be of type string, array given, called
TypeError: f(): Argument #1 ($a) must be of type int, string given, called
Error: Named parameter $a overwrites previous argument
1{"0":"k","z":"5"}
late TypeError: f(): Argument #3 must be of type string, array given, called
Error: Cannot use positional argument after named argument during unpacking
late ~p ~q TypeError: f(): Argument #1 ($a) must be of type int, T given, called
TypeError: Only arrays and Traversables can be unpacked, int given
end
"#,
    );
}

/// A union with `callable` (`?callable`, `callable|int`) that refuses its argument does so before
/// a later argument is checked or converted, as a plain `callable` parameter does. The callee
/// checked it on entry only, after the caller had refused or converted the later one.
#[test]
fn test_callable_union_parameter_is_checked_before_later_arguments() {
    assert_clean_output(
        r#"<?php
class T { public function __construct(private string $k) {} public function __toString(): string { echo "~", $this->k, " "; return $this->k; } public function m(): int { return 1; } }
class K { public int $n; public function __construct(?callable $c, string ...$r) { $this->n = count($r); }
  public static function s(callable|int|null $c, string ...$r): string { return "s" . count($r); } }
function f(?callable $c, string ...$r): string { return ($c === null ? "null" : "cb") . count($r); }
function u(callable|int $c, string ...$r): string { return "u" . count($r); }
function two(?callable $c, string $s): string { return "two" . $s; }
function named(string $s, ?callable $c = null): string { return "named" . $s; }
function t(callable $run): void { try { echo $run(), "\n"; } catch (TypeError $e) { echo explode(", called", $e->getMessage())[0], "\n"; } }
function go(mixed $c, mixed $v): void {
  t(fn() => f($c, $v));
  t(fn() => u($c, $v));
  t(fn() => two($c, $v));
  t(fn() => named(c: $c, s: $v));
  t(fn() => (new K($c, $v))->n);
  t(fn() => K::s($c, $v));
  t(fn() => f($c, ...[$v, $v]));
}
go("missing" . "_function", []);
go("missing" . "_function", new T("a"));
go([new T("x"), "m"], new T("b"));
go(null, new T("c"));
"#,
        r#"f(): Argument #1 ($c) must be of type ?callable, string given
u(): Argument #1 ($c) must be of type callable|int, string given
two(): Argument #1 ($c) must be of type ?callable, string given
named(): Argument #1 ($s) must be of type string, array given
K::__construct(): Argument #1 ($c) must be of type ?callable, string given
K::s(): Argument #1 ($c) must be of type callable|int|null, string given
f(): Argument #1 ($c) must be of type ?callable, string given
f(): Argument #1 ($c) must be of type ?callable, string given
u(): Argument #1 ($c) must be of type callable|int, string given
two(): Argument #1 ($c) must be of type ?callable, string given
~a named(): Argument #2 ($c) must be of type ?callable, string given
K::__construct(): Argument #1 ($c) must be of type ?callable, string given
K::s(): Argument #1 ($c) must be of type callable|int|null, string given
f(): Argument #1 ($c) must be of type ?callable, string given
~b cb1
~b u1
~b twob
~b namedb
~b 1
~b s1
~b ~b cb2
~c null1
u(): Argument #1 ($c) must be of type callable|int, null given
~c twoc
~c namedc
~c 1
~c s1
~c ~c null2
"#,
    );
}
