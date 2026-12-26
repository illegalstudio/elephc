//! Purpose:
//! End-to-end codegen tests for method variadics that receive string keys, through named
//! arguments, spreads and runtime callables.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - A collector filled with string keys holds a hash behind its `array<mixed>` storage; its body
//!   must read either layout (`crate::types::checker::callables::keyed_method_tail`).
//! - Every fixture is plain PHP, so `ELEPHC_PHP_CHECK=1` compares it against the interpreter.

use super::*;

/// A typed or untyped collector filled with string keys is iterated and indexed by those keys,
/// and stays a list for positional calls.
#[test]
fn test_keyed_collector_foreach_in_method() {
    let out = compile_and_run(
        r#"<?php
class C {
    function typed(int ...$q) { foreach ($q as $k => $v) echo $k, "=", $v, ";"; echo $q['x'] ?? 'none', "\n"; }
    function untyped(...$q) { foreach ($q as $k => $v) echo $k, "=", $v, ";"; echo $q['x'] ?? 'none', "\n"; }
}
$c = new C;
$c->typed(...['x' => 1, 'y' => 2]); $c->typed(3); $c->typed(z: 4);
$c->untyped(...['x' => 1, 'y' => 'b']); $c->untyped(3); $c->untyped(z: 4);
"#,
    );
    assert_eq!(
        out,
        r#"x=1;y=2;1
0=3;none
z=4;none
x=1;y=b;1
0=3;none
z=4;none
"#
    );
}

/// A dynamic spread keeps its keys through a parent-typed receiver, an interface, and an
/// implementation that widens the element type.
#[test]
fn test_keyed_collector_through_parent_and_interface() {
    let out = compile_and_run(
        r#"<?php
class M { function m(string ...$r) { foreach ($r as $k => $v) echo "p$k=$v;"; } }
class N extends M { function m(string ...$q) { foreach ($q as $k => $v) echo $k, "=", $v, ";"; } }
interface I { function m(int ...$r); }
class C implements I { function m(int ...$q) { foreach ($q as $k => $v) echo $k, "=", $v, ";"; return json_encode($q); } }
class W implements I { function m(mixed ...$q) { return "w" . json_encode($q); } }
function viaParent(M $x, array $a) { $x->m(...$a); $x->m("a", "b"); echo "\n"; }
function viaInterface(I $x, array $a) { echo $x->m(1, 2), $x->m(...$a), "\n"; }
viaParent(new N, ['x' => "1", 'y' => "2"]); viaParent(new M, ['x' => "u"]);
viaInterface(new C, ['x' => 1, 'y' => 2]); viaInterface(new W, ['x' => 1]); viaInterface(new C, []);
"#,
    );
    assert_eq!(
        out,
        r#"x=1;y=2;0=a;1=b;
px=u;p0=a;p1=b;
0=1;1=2;[1,2]x=1;y=2;{"x":1,"y":2}
w[1,2]w{"x":1}
0=1;1=2;[1,2][]
"#
    );
}

/// Forwarding a keyed collector to a parent, private, static or constructor collector keeps the
/// keys, even though only the first call visibly passes them.
#[test]
fn test_keyed_collector_forwarding_and_constructors() {
    let out = compile_and_run(
        r#"<?php
class A { public $got; function __construct(string ...$o) { $this->got = $o; }
 function m(int ...$r) { foreach ($r as $k => $v) echo "$k=>$v "; return array_sum($r) + count($r); } }
class B extends A { function __construct(string ...$q) { parent::__construct(...$q); }
 function m(int ...$q) { return parent::m(...$q) + $this->n(...$q) + self::s(...$q); }
 private function n(int ...$z) { return $z['a'] ?? $z[0] ?? 100; }
 static function s(int ...$z) { $t = 0; foreach ($z as $k => $v) { $t += $v; } return $t * 1000; } }
$b = new B(...['p' => 'x', 'q' => 'y']); var_dump($b->got); echo $b->got['q'], "\n";
echo $b->m(...['a' => 5, 'b' => 6]), "\n", $b->m(1, 2), "\n", $b->m(), "\n";
$c = new B("u", "v"); echo implode(",", $c->got), json_encode($c->got), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"array(2) {
  ["p"]=>
  string(1) "x"
  ["q"]=>
  string(1) "y"
}
y
a=>5 b=>6 11018
0=>1 1=>2 3006
100
u,v["u","v"]
"#
    );
}

/// Builtins, writes, destructuring and nullable or array elements work on a collector that may
/// hold either layout, without changing the caller's array.
#[test]
fn test_keyed_collector_builtins_and_writes() {
    let out = compile_and_run(
        r#"<?php
class C {
 function f(string ...$q): string { ksort($q); return implode(",", array_keys($q)) . implode("|", $q) . strtoupper($q['a'] ?? '-') . (isset($q['b']) ? "B" : "") . count($q) . (array_key_exists('a', $q) ? "K" : ""); }
 function g(int ...$q): array { $q['z'] = 9; $q[] = 4; unset($q['a']); return $q; }
 function h(float ...$q) { return array_map(fn($x) => $x * 2, $q); }
 function i(...$q) { [$a, $b] = $q; return $a . $b . max($q) . in_array(3, $q); }
 function j(?int ...$q) { var_dump($q); }
 function k(array ...$q) { foreach ($q as $k => $row) { echo $k, ":", implode("+", $row), " "; } }
}
$c = new C; $k = ['b' => 'x', 'a' => 'y'];
echo $c->f(...$k), "\n", $c->f("p", "q"), "\n", json_encode($c->g(...['a' => 1, 'c' => 2])), json_encode($c->g(7)), "\n";
var_dump($c->h(...['x' => 1, 'y' => 2.5])); var_dump($c->h(1, 2)); echo $c->i(1, 3), "\n"; echo json_encode([$c->h(z: 3)]), "\n";
$c->j(...['n' => null, 'm' => 3]); $c->k(...['r' => [1, 2], 's' => [3]]); $c->k([4, 5]);
echo json_encode($k);
"#,
    );
    assert_eq!(
        out,
        r#"a,by|xYB2K
0,1p|q-2
{"c":2,"z":9,"0":4}{"0":7,"z":9,"1":4}
array(2) {
  ["x"]=>
  float(2)
  ["y"]=>
  float(5)
}
array(2) {
  [0]=>
  float(2)
  [1]=>
  float(4)
}
1331
[{"z":6}]
array(2) {
  ["n"]=>
  NULL
  ["m"]=>
  int(3)
}
r:1+2 s:3 0:4+5 {"b":"x","a":"y"}"#
    );
}

/// Values from an untyped spread are still converted to the declared element type, and a value
/// PHP cannot bind raises its `TypeError`.
#[test]
fn test_keyed_collector_binds_declared_scalars() {
    let out = compile_and_run(
        r#"<?php
class C { function f(int ...$q) { foreach ($q as $k => $v) { var_dump($k, $v); } } static function g(int $a, string ...$q) { var_dump($a, $q); } }
function go(C $c, array $a) { try { $c->f(...$a); } catch (TypeError $e) { echo explode(', called', $e->getMessage())[0], "\n"; } }
go(new C, ['x' => "5", 'y' => 7.0]); go(new C, ['x' => "zz"]); go(new C, [1, "2", "q"]); C::g(...['a' => 3, 'b' => "4", 'c' => "d"]);
"#,
    );
    assert_eq!(
        out,
        r#"string(1) "x"
int(5)
string(1) "y"
int(7)
C::f(): Argument #1 must be of type int, string given
C::f(): Argument #3 must be of type int, string given
int(3)
array(2) {
  ["b"]=>
  string(1) "4"
  ["c"]=>
  string(1) "d"
}
"#
    );
}

/// Generator methods capture the keyed collector before the first resume.
#[test]
fn test_keyed_collector_in_generators() {
    let out = compile_and_run(
        r#"<?php
class C { function f(int ...$q) { foreach ($q as $k => $v) { yield $k => $v; } } function g(string $p, ...$q) { yield from $q; yield $p => count($q); } }
function go(C $c, array $a) { foreach ($c->f(...$a) as $k => $v) echo "$k=$v;"; foreach ($c->g("P", ...$a) as $k => $v) echo "$k=$v;"; echo "\n"; }
go(new C, ['x' => 1, 'y' => 2]); go(new C, [3, 4]); go(new C, []);
"#,
    );
    assert_eq!(
        out,
        r#"x=1;y=2;x=1;y=2;P=2;
0=3;1=4;0=3;1=4;P=2;
P=0;
"#
    );
}

/// Trait methods, late static construction, `__invoke`, closures capturing the collector and
/// callable arrays all receive string keys.
#[test]
fn test_keyed_collector_in_traits_statics_and_callables() {
    let out = compile_and_run(
        r#"<?php
trait T { function m(string ...$q) { foreach ($q as $k => $v) echo "$k=$v;"; return $this; } abstract function z(int ...$a); }
abstract class P { use T; } class A extends P { function z(int ...$q) { return json_encode($q) . array_key_last($q); } }
class B { use T; function z(int ...$q) { $f = function () use ($q) { return $q; }; $g = fn() => $q; return json_encode($f()) . json_encode($g()); } }
class S { static function make(string ...$q) { return new static(...$q); } function __construct(public string $a = "d", public string $b = "e") {} function __invoke(...$q) { return json_encode($q); } }
foreach ([new A, new B] as $o) { $o->m(...['a' => 'b'])->m("c")->m(d: "e"); echo $o->z(...['q' => 1]), $o->z(1, 2), "\n"; }
$s = S::make(...['b' => 'B']); echo $s->a, $s->b, $s(...['i' => 1]), $s(2), "\n";
$h = [new A, 'z']; echo $h(...['u' => 5]), call_user_func_array([new B, 'z'], ['w' => 6]), call_user_func([new B, 'z'], 1);
$cls = 'S'; echo (new $cls(...['b' => 'Q']))->b; $fc = S::make(...); echo $fc(...['a' => 'FC'])->a;
"#,
    );
    assert_eq!(
        out,
        r#"a=b;0=c;d=e;{"q":1}q[1,2]1
a=b;0=c;d=e;{"q":1}{"q":1}[1,2][1,2]
dB{"i":1}[2]
{"u":5}u{"w":6}{"w":6}[1][1]QFC"#
    );
}

/// First-class callables and methods named at run time bind string keys instead of raising
/// `Unknown named parameter`.
#[test]
fn test_keyed_collector_through_runtime_method_names() {
    let out = compile_and_run(
        r#"<?php
class M { function m(int ...$r) { return json_encode($r); } }
class N extends M { function m(int ...$q) { return "n" . json_encode($q); } }
function named(M $x, array $a) { $n = 'm'; return $x->$n(1, 2) . $x->$n(...$a) . call_user_func_array([$x, 'm'], $a) . $x?->m(...$a); }
$g = (new N)->m(...);
echo $g(1, 2), $g(...['k' => 3]), named(new N, ['k' => 4]);
"#,
    );
    assert_eq!(
        out,
        r#"n[1,2]n{"k":3}n[1,2]n{"k":4}n{"k":4}n{"k":4}"#
    );
}

/// Keyed collectors, their keys and the copies made by writes and forwarding are all released.
#[test]
fn test_keyed_collector_heap_is_balanced() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class M { function m(string ...$r) { $t = 0; foreach ($r as $k => $v) $t += strlen($k . $v); return $t; } }
class N extends M { function m(string ...$q) { $q['add'] = "z" . count($q); return parent::m(...$q) + 1; } }
function f(M $x, array $a) { return $x->m(...$a) + $x->m("a", "b"); }
$n = 0; for ($i = 0; $i < 2000; $i++) { $n += f($i % 2 ? new M : new N, ["k$i" => "v$i", 'c' => str_repeat("x", $i % 7)]); } echo $n;
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "45775");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `array_unique()` and `array_pad()` read either layout of a collector that some call may fill
/// with string keys, and an unproven list spread still renumbers as PHP does.
#[test]
fn test_keyed_collector_with_list_only_builtins() {
    let out = compile_and_run(
        r#"<?php
class M { function m(int ...$r) { return json_encode($r); } }
class N extends M {
    function m(int ...$q) { return json_encode(array_unique($q)) . json_encode(array_pad($q, 4, 0)); }
    function keys(int ...$q) { $s = ""; foreach ($q as $k => $v) $s .= "$k=$v;"; return $s; }
}
function go(M $m, N $n, array $list, array $map) {
    echo $m->m(...$list), $n->m(...$list), $n->m(1, 1), $n->keys(...$map), "\n";
}
go(new M, new N, [3, 3, 4], ['a' => 1]);
"#,
    );
    assert_eq!(
        out,
        "[3,3,4]{\"0\":3,\"2\":4}[3,3,4,0][1][1,1,0,0]a=1;\n"
    );
}

/// `array_unique()`, `array_pad()` and `array_fill_keys()` on an exact `array` parameter follow
/// PHP for lists, string keys, sparse keys and converted keys, and release what they allocate.
#[test]
fn test_list_only_builtins_on_an_exact_array_local() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function j($v) { echo json_encode($v), "\n"; }
function u(array $q) { return array_unique($q); }
function p(array $q, int $n, $v) { return array_pad($q, $n, $v); }
function k(array $q, $v) { return array_fill_keys($q, $v); }
j(u([1, "1", 1.0, true, 2, null, "", false, "a", "A"])); j(u([])); j(u(['x' => "b", 'y' => "b", 3 => "c"]));
j(p([1, 2], 4, "z")); j(p([1, 2], -4, null)); j(p([1, 2, 3], 2, 0)); j(p([], 2, [1])); j(p(['a' => 1, 7 => 2], 4, 0)); j(p(['a' => 1, 7 => 2], -3, 0)); j(p([5 => 'x', 9 => 'y'], 2, 0)); j(p([5 => 'x'], -1, 0));
j(k(['a', 5, "7", 1.5, true, null], 0)); j(k(['x' => 'p', 'y' => 'q'], [1, 2])); j(k([], 1));
function se(array $q) { $o = $q; $r = array_pad($q, 3, count($q = [9, 9, 9])); j($q); j($o); return $r; }
j(se([1]));
class O { public $n = 1; function m(string ...$q) { $x = array_unique($q); $x['new'] = "n"; j($q); foreach ($x as $kk => $vv) echo $kk, "=", $vv, ";"; return count($x); } }
echo (new O)->m(...['a' => 'v', 'b' => 'v']), (new O)->m('v', 'w', 'v'), "\n";
$o = new O; $r = p([$o], 3, $o); j($r); unset($r); echo $o->n, "\n";
function loop() { $t = 0; for ($i = 0; $i < 300; $i++) { $a = ["k$i" => "v" . ($i % 3), 'z' => "v0", 2 => "s$i"]; $t += count(u($a)) + count(p($a, 6, "pad$i")) + count(k($a, "val$i")); } return $t; }
echo loop(), "\n";
try { u([new O]); } catch (Error $e) { echo get_class($e), $e->getMessage(), "\n"; }
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"{"0":1,"4":2,"5":null,"8":"a","9":"A"}
[]
{"x":"b","3":"c"}
[1,2,"z","z"]
[null,null,1,2]
[1,2,3]
[[1],[1]]
{"a":1,"0":2,"1":0,"2":0}
{"0":0,"a":1,"1":2}
{"5":"x","9":"y"}
{"5":"x"}
{"a":0,"5":0,"7":0,"1.5":0,"1":0,"":0}
{"p":[1,2],"q":[1,2]}
[]
[9,9,9]
[1]
[1,3,3]
{"a":"v","b":"v"}
a=v;new=n;2["v","w","v"]
0=v;1=w;new=n;3
[{"n":1},{"n":1},{"n":1}]
1
3400
"#
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The same builtins keep element types and object identity, and a conversion error or an
/// oversized `array_pad()` length is thrown inside the caller's `try`.
#[test]
fn test_list_only_builtins_on_an_exact_array_types_and_errors() {
    let out = compile_and_run(
        r#"<?php
class O { public $n = 1; }
class S { function __construct(private string $s) {} function __toString(): string { echo "<{$this->s}>"; return $this->s; } }
function p(array $q, int $n, $v) { return array_pad($q, $n, $v); }
function u(array $q) { return array_unique($q); }
function k(array $q) { return array_fill_keys($q, 1); }
$o = new O; $r = p([$o], 3, $o); $r[2]->n = 5; echo $o->n, gettype($r[1]), "\n";
$r = p([1], 3, "s"); echo gettype($r[1]), $r[1], gettype($r[0]), "\n";
$r = p([1], -3, [7]); echo gettype($r[1]), $r[1][0], gettype($r[2]), "\n";
$r = u(["s", 1, 2.5]); foreach ($r as $e) echo gettype($e), " "; echo "\n";
try { u([new O]); echo "no"; } catch (Error $e) { echo $e->getMessage(), "\n"; }
function d(array $q) { try { $x = array_unique($q); } catch (Error $e) { return "caught\n"; } return "no\n"; } echo d([new O]);
try { k([new O]); echo "no"; } catch (Error $e) { echo $e->getMessage(), "\n"; }
echo count(u([new S("a"), new S("a"), "b"])), count(k([new S("a"), new S("b")])), "\n";
foreach ([PHP_INT_MAX, PHP_INT_MIN] as $n) { try { p([1], $n, 0); echo "no"; } catch (ValueError $e) { echo $e->getMessage(), "\n"; } }
try { u([new O, 1]); echo "no"; } catch (Error $e) { echo "two\n"; }
"#,
    );
    assert_eq!(
        out,
        r#"5object
stringsinteger
array7integer
string integer double 
nono
Object of class O could not be converted to string
<a><a>2<a><b>2
array_pad(): Argument #2 ($length) must not exceed the maximum allowed array size
array_pad(): Argument #2 ($length) must not exceed the maximum allowed array size
two
"#
    );
}

/// An implementation that alone takes the hidden argument count still receives it, with the
/// string keys, when its contract shares the keyed collector storage.
#[test]
fn test_keyed_collector_with_an_actual_count_behind_an_interface() {
    let out = compile_and_run(
        r#"<?php
interface T { public function f(int $x, int ...$rest): string; }
enum E implements T {
    case A;
    public function f(int $x = 1, int ...$q): string { return func_num_args() . json_encode($q); }
}
function go(T $t, array $args): string { return $t->f(...$args) . $t->f(1) . $t->f(1, 2, 3); }
echo go(E::A, [1, 2, 'extra' => 3]), "\n", go(E::A, [5]);
"#,
    );
    assert_eq!(out, "2{\"0\":2,\"extra\":3}1[]3[2,3]\n1[]1[]3[2,3]");
}

/// Named and spread arguments of the composed array builtins bind in source order, and
/// `array_pad()` checks its length only after every argument is evaluated.
#[test]
fn test_exact_array_builtins_bind_arguments_like_php() {
    let out = compile_and_run(
        r#"<?php
function u(array $q) { return array_unique(array: $q); }
function k(array $q) { return array_fill_keys(value: 7, keys: $q); }
class N { public function __destruct() { echo "~N"; } }
function t($n) { echo $n; return $n; }
function us(array $q) { return array_unique(...[$q]); }
function ua(array $q) { return array_unique(...["array" => $q]); }
function p(array $q) { return array_pad($q, ...[3, "z"]); }
function pn(array $q) { return array_pad(value: t("v"), length: t(3), array: $q); }
function pf(array $q, float $f, string $s, bool $b) { return [array_pad($q, $f, 0), array_pad($q, $s, 0), array_pad($q, $b, 0)]; }
function po(array $q, mixed $n) { return array_pad($q, $n, new N); }
function ps(array $q) { return array_pad($q, $q = [5, 6], 1); }
function nul(array $q, mixed $n) { return @array_pad($q, $n, 1); }
echo json_encode([us([1, 1]), ua(["a" => 1, "b" => 1]), p([1]), pn(["k" => 1]), pf([1], 2.0, "3", true), nul([1], null)]), "\n";
echo count(po([1], 3)), "|";
try { po([1], "bad"); } catch (TypeError $e) { echo $e->getMessage(), "|"; }
try { ps([1]); } catch (TypeError $e) { echo $e->getMessage(), "|"; }
try { po([1], 1 << 40); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
echo json_encode([u(["a" => 1, "b" => 1]), k(["a", "b"])]);
"#,
    );
    assert_eq!(
        out,
        r#"v3[[1],{"a":1},[1,"z","z"],{"k":1,"0":"v","1":"v"},[[1,0],[1,0,0],[1]],[1]]
~N3|~Narray_pad(): Argument #2 ($length) must be of type int, string given|array_pad(): Argument #2 ($length) must be of type int, array given|~Narray_pad(): Argument #2 ($length) must not exceed the maximum allowed array size
[{"a":1},{"a":7,"b":7}]"#
    );
}

/// `strict_types` refuses the numeric string that coercive mode converts.
#[test]
fn test_exact_array_pad_length_is_strict_in_strict_mode() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
function p(array $q, mixed $n) { return array_pad($q, $n, 0); }
foreach ([3, "3"] as $n) { try { echo json_encode(p([1], $n)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
"#,
    );
    assert_eq!(
        out,
        r#"[1,0,0]
array_pad(): Argument #2 ($length) must be of type int, string given
"#
    );
}

/// An error caught in the function that calls a composed array builtin releases the arguments
/// and working arrays before the `catch` body runs, also in a loop and through a `finally`.
#[test]
fn test_exact_array_builtins_release_arguments_before_a_local_catch() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class M { public $n; function __construct($n = "") { $this->n = $n; } function __destruct() { echo "~M", $this->n; } }
class T { function __toString(): string { throw new Exception("x"); } }
function f(array $q, mixed $n) {
    for ($i = 0; $i < 3; $i++) {
        try { echo count(array_pad($q, $i == 1 ? $n : 4, new M($i))), "|"; } catch (TypeError $e) { echo "caught|"; unset($e); }
    }
    echo "after\n";
}
f([1, "k" => 2], "bad");
function g(array $q) { try { array_pad($q, new M(2), 0); } catch (TypeError $e) { echo $e->getMessage(), "|"; } unset($e); echo "after\n"; }
g([1]);
function t($x) { throw new Exception("t"); }
function h(array $q) { try { array_fill_keys($q, new M(3)); } catch (Exception $e) { echo "c1|"; } unset($e); echo "after\n"; }
h(["a", new T]);
function k(array $q) { try { try { array_pad($q, 3, t(new M(4))); } finally { echo "fin|"; } } catch (Exception $e) { echo "c2|"; } unset($e); echo "after\n"; }
k(["a"]);
function u(array $q) { try { $r = array_unique($q); } catch (Exception $e) { echo "c3|"; } unset($e); echo isset($r) ? "set" : "unset", "\n"; }
u(["a", "a", new T, 4]); u([1]);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"~M04|~M1caught|~M24|after
~M2array_pad(): Argument #2 ($length) must be of type int, M given|after
~M3c1|after
~M4fin|c2|after
c3|unset
set
"#
    );
}
