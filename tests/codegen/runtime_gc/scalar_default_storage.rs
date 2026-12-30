//! Purpose:
//! Regression tests for untyped properties and `static` locals whose default is a scalar or
//! null and which later hold a value of another type: PHP declares no type there, so nothing is cast.
//! Also covers functions whose inferred return reads such a property.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every fixture also asserts a clean heap summary: the widened storage is a boxed cell whose
//!   previous occupant must be released on each overwrite and at program exit.
//! - Expected output was captured from PHP 8.3.

use crate::support::*;

/// Runs `source` with heap debugging and asserts its stdout and a leak-free exit.
fn assert_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A `mixed` value and an overflowing integer product keep their type in an `int`-default property.
#[test]
fn test_int_default_property_keeps_mixed_values() {
    assert_clean_output(
        r#"<?php
class P { public $m = 1; }
function pm(mixed $v) { $p = new P; $p->m = $v; return $p->m; }
function mul(int $n, int $b) { $p = new P; $x = $b * $n; $p->m = $x; return $p->m; }
var_dump(pm(1.5), pm("s" . $argc), pm(null), pm([7]), mul(3, PHP_INT_MAX), mul(2, 3));
"#,
        "float(1.5)\nstring(2) \"s1\"\nNULL\narray(1) {\n  [0]=>\n  int(7)\n}\nfloat(2.7670116110564327E+19)\nint(6)\n",
    );
}

/// The other scalar defaults, a nullable-scalar slot and static properties follow the same rule.
#[test]
fn test_scalar_default_properties_keep_mixed_values() {
    assert_clean_output(
        r#"<?php
class P {
    public $f = 1.5; public $b = true; public $s = "a"; public $n;
    public static $si = 1; public static $ss = "x";
}
function all(mixed $v) {
    $p = new P;
    $p->f = $v; $p->b = $v; $p->s = $v; $p->n = 3; $p->n = $v; P::$si = $v; P::$ss = $v;
    var_dump($p->f, $p->b, $p->s, $p->n, P::$si, P::$ss);
}
all($argc);
all("t" . $argc);
all(2.5);
"#,
        &["int(1)\n", "string(2) \"t1\"\n", "float(2.5)\n"].map(|line| line.repeat(6)).concat(),
    );
}

/// A write in a subclass widens the inherited slot for the whole hierarchy, and an increment past
/// `PHP_INT_MAX` is kept as a float.
#[test]
fn test_int_default_property_widens_across_hierarchy_and_overflow() {
    assert_clean_output(
        r#"<?php
class P { public $i = 1; public $c = 0; function bump() { $this->c++; return $this->c; } }
class Q extends P { function set(mixed $v) { $this->i = $v; } }
class R extends P { public $i = 7; }
$q = new Q; $q->set("z" . $argc);
$p = new P; var_dump($p->bump()); $p->c = PHP_INT_MAX;
$r = new R; var_dump($q->i, $r->i, $p->i, $p->bump());
"#,
        "int(1)\nstring(2) \"z1\"\nint(7)\nint(1)\nfloat(9.223372036854776E+18)\n",
    );
}

/// A `static` read at the top of the body returns what an earlier call stored further down.
#[test]
fn test_static_local_keeps_type_stored_by_earlier_call() {
    assert_clean_output(
        r#"<?php
function st(float $v) { static $s = 5; $r = $s; $s = $v; return $r; }
var_dump(st(1.5)); var_dump(st(2.5));
function any($v) { static $s = 5; $r = $s; $s = $v; return $r; }
any(1.5); var_dump(any("a" . $argc)); var_dump(any(null)); var_dump(any([1])); var_dump(any(true));
function str(int $i) { static $s = 5; $r = $s; $s = "v" . $i; return $r; }
str(3); var_dump(str(4)); var_dump(str(5));
function nul() { static $s = 5; $r = $s; $s = null; return $r; }
nul(); var_dump(nul());
function big() { static $n = PHP_INT_MAX; $r = $n; $n++; return $r; }
var_dump(big(), big());
function flt(int $i) { static $s = 1.5; $r = $s; $s = $i; return $r; }
flt(3); var_dump(flt(4));
"#,
        "int(5)\nfloat(1.5)\nfloat(1.5)\nstring(2) \"a1\"\nNULL\narray(1) {\n  [0]=>\n  int(1)\n}\n\
         string(2) \"v3\"\nstring(2) \"v4\"\nNULL\nint(9223372036854775807)\nfloat(9.223372036854776E+18)\nint(3)\n",
    );
}

/// Methods, closures, branches, `list()` and `foreach` writes, and top-level statics widen too.
#[test]
fn test_static_local_widens_in_every_body_and_write_form() {
    assert_clean_output(
        r#"<?php
class M {
    function m($v) { static $s = 1; $r = $s; $s = $v; return $r; }
    static function sm(float $v) { static $s = 1; $r = $s; $s = $v; return $r; }
}
$m = new M; $m->m(2.5); var_dump($m->m("q"), $m->m(1)); M::sm(1.25); var_dump(M::sm(1.0));
$c = function (float $v) { static $s = 1; $r = $s; $s = $v; return $r; };
$c(1.75); var_dump($c(2.0));
function br(bool $c) { static $s = 0; if ($c) { $s = 2.5; } else { var_dump($s); } }
br(false); br(true); br(false);
function lst() { static $s = 1; $r = $s; [$s, $z] = [2.5, "x"]; return $r; }
lst(); var_dump(lst());
function fe() { static $s = 1; $r = $s; foreach ([1.5, 2.5] as $s) {} return $r; }
fe(); var_dump(fe());
static $top = 5; var_dump($top); $top = 1.5; var_dump($top);
"#,
        "float(2.5)\nstring(1) \"q\"\nfloat(1.25)\nfloat(1.75)\nint(0)\nfloat(2.5)\nfloat(2.5)\nfloat(2.5)\nint(5)\nfloat(1.5)\n",
    );
}

/// A property and a static that only ever hold their default's type are read as before.
#[test]
fn test_scalar_default_storage_without_other_types_is_unchanged() {
    assert_clean_output(
        r#"<?php
class P { public $m = 1; }
function f(int $v) { static $s = 5; $r = $s; $s = $v; $p = new P; $p->m = $v; return $r + $p->m; }
f(2); var_dump(f(3));
function g(string $v) { static $s = "a"; $r = $s; $s = $v; return $r; }
g("b" . $argc); var_dump(g("c"));
"#,
        "int(5)\nstring(2) \"b1\"\n",
    );
}

/// A function checked before a method widens the property returns the stored value, also through a
/// subclass writer, a redeclared default, an untyped receiver and recursion.
#[test]
fn test_function_return_follows_property_widened_by_a_method() {
    assert_clean_output(
        r#"<?php
class P { public $i = 1; function set(string $v) { $this->i = $v; } }
class Q extends P { function put(mixed $v) { $this->i = $v; } }
class R extends P { public $i = 7; }
function rd(P $p) { return $p->i; }
function untyped($p) { $x = $p->i; return $x; }
function rec(P $p, int $n) { if ($n > 0) { return rec($p, $n - 1); } return $p->i; }
$p = new P; $q = new Q; $r = new R;
var_dump(rd($p), rd($q), rd($r));
$p->set("z" . $argc); $q->put([$argc]); $r->set("r" . $argc);
var_dump(rd($p), rd($q), rd($r), untyped($p), rec($r, 3));
"#,
        "int(1)\nint(1)\nint(7)\nstring(2) \"z1\"\narray(1) {\n  [0]=>\n  int(1)\n}\nstring(2) \"r1\"\nstring(2) \"z1\"\nstring(2) \"r1\"\n",
    );
}

/// A store in a later function widens what earlier functions return from a property, a static
/// property and the methods that read them.
#[test]
fn test_function_return_follows_storage_widened_by_a_function() {
    assert_clean_output(
        r#"<?php
class P {
    public $i = 1; public static $k = 1;
    function get() { return $this->i; }
    static function sget() { return self::$k; }
}
function rd(P $p) { return $p->i; }
function rs() { return P::$k; }
function viaGet(P $p) { return $p->get(); }
function viaStatic() { return P::sget(); }
$p = new P;
var_dump(rd($p), rs(), viaGet($p), viaStatic());
function wr(P $p, mixed $v) { $p->i = $v; P::$k = $v; }
wr($p, 2.5);
var_dump(rd($p), rs(), viaGet($p), viaStatic());
wr($p, "s" . $argc);
var_dump(rd($p), rs(), viaGet($p), viaStatic());
"#,
        "int(1)\nint(1)\nint(1)\nint(1)\nfloat(2.5)\nfloat(2.5)\nfloat(2.5)\nfloat(2.5)\nstring(2) \"s1\"\nstring(2) \"s1\"\nstring(2) \"s1\"\nstring(2) \"s1\"\n",
    );
}

/// The wider return reaches callers, methods, an untyped parameter and a second property that
/// stores it.
#[test]
fn test_widened_property_return_reaches_transitive_readers() {
    assert_clean_output(
        r#"<?php
class P { public $i = 1; public $j = 1; public $l = 1; function getL() { return $this->l; } }
class U { function relay(P $p) { return outer($p); } }
function rd(P $p) { return $p->i; }
function outer(P $p) { return rd($p); }
function same($v) { return $v; }
function passed(P $p) { return same($p->i); }
function copy1(P $p) { $p->j = outer($p); }
function rj(P $p) { return $p->j; }
$p = new P; $u = new U;
copy1($p); $p->l = rj($p);
var_dump(outer($p), $u->relay($p), passed($p), rj($p), $p->getL());
function wr(P $p, mixed $v) { $p->i = $v; }
wr($p, "t" . $argc);
copy1($p); $p->l = rj($p);
var_dump(outer($p), $u->relay($p), passed($p), rj($p), $p->getL());
"#,
        "int(1)\nint(1)\nint(1)\nint(1)\nint(1)\nstring(2) \"t1\"\nstring(2) \"t1\"\nstring(2) \"t1\"\nstring(2) \"t1\"\nstring(2) \"t1\"\n",
    );
}

/// First-class callables, callbacks and closures read the wider return, a declared `int` return
/// still checks, and values overwritten in a loop are released.
#[test]
fn test_widened_property_return_reaches_callable_paths() {
    assert_clean_output(
        r#"<?php
class P { public $i = 1; public $n; function set(mixed $v) { $this->i = $v; } }
function rd(P $p) { return $p->i; }
function typed(P $p): int { return $p->i; }
function rn(P $p) { return $p->n; }
function lazy(P $p) { return function () use ($p) { return $p->i; }; }
$p = new P; $first = rd(...);
var_dump(typed($p), rn($p));
$p->set("c" . $argc);
$p->n = "n" . $argc;
var_dump($first($p), array_map('rd', [$p, $p]), call_user_func('rd', $p), lazy($p)(), rn($p));
for ($n = 0; $n < 3; $n++) { $p->set("k" . $n); echo rd($p), "\n"; }
$p->set(9); var_dump(typed($p), rd($p) + 1);
"#,
        "int(1)\nNULL\nstring(2) \"c1\"\narray(2) {\n  [0]=>\n  string(2) \"c1\"\n  [1]=>\n  string(2) \"c1\"\n}\nstring(2) \"c1\"\nstring(2) \"c1\"\nstring(2) \"n1\"\nk0\nk1\nk2\nint(9)\nint(10)\n",
    );
}

/// A `static` local that starts as null returns what the previous call stored, for every value type
/// and for a declaration without an initializer.
#[test]
fn test_null_static_local_reads_value_stored_by_earlier_call() {
    assert_clean_output(
        r#"<?php
function prev1(mixed $v) { static $s = null; $r = $s; $s = $v; return $r; }
function previ(int $v) { static $s = null; $r = $s; $s = $v; return $r; }
function prevs(string $v) { static $s; $r = $s; $s = $v; return $r; }
function preva($v) { static $s = null; var_dump($s); $s = [$v]; }
function prevf(float $v) { static $s = null; echo gettype($s), "\n"; $s = $v; }
var_dump(prev1(1), prev1("a" . $argc), prev1([2]), prev1(null), prev1(1.5));
var_dump(previ(4), previ(5), previ(6));
var_dump(prevs("x" . $argc), prevs("y" . $argc), prevs("z"));
preva(1); preva("k" . $argc); preva(2); prevf(1.5); prevf(2.5);
"#,
        "NULL\nint(1)\nstring(2) \"a1\"\narray(1) {\n  [0]=>\n  int(2)\n}\nNULL\nNULL\nint(4)\nint(5)\nNULL\nstring(2) \"x1\"\nstring(2) \"y1\"\nNULL\narray(1) {\n  [0]=>\n  int(1)\n}\narray(1) {\n  [0]=>\n  string(2) \"k1\"\n}\nNULL\ndouble\n",
    );
}

/// Lazily created singletons, caches, strings and counters survive between calls and satisfy
/// declared return types.
#[test]
fn test_null_static_local_guards_lazy_values() {
    assert_clean_output(
        r#"<?php
class Foo { public $n = 0; function hit() { return ++$this->n; } }
function inst(): Foo { static $f = null; if ($f === null) { $f = new Foo; echo "new\n"; } return $f; }
function inst2() { static $f = null; $f ??= new Foo; return $f->hit(); }
function inst3() { static $f; if (!$f) { $f = new Foo; } return $f->hit(); }
function inst4(): int { static $f = null; if (is_null($f)) { $f = new Foo; } $f->hit(); return $f->n; }
function cfg(string $k) { static $c = null; if ($c === null) { $c = ["a" => 1, "b" => "t"]; } return $c[$k] ?? "none"; }
function arr(int $v): int { static $l = null; if ($l === null) { $l = []; } $l[] = $v; return count($l); }
function str1(): string { static $s = null; if ($s === null) { $s = "s" . rand(1, 1); } return $s; }
function cnt(): int { static $n = null; if ($n === null) { $n = 10; } $n++; return $n; }
echo inst()->hit(), inst()->hit(), inst2(), inst2(), inst3(), inst3(), inst4(), inst4(), "\n";
echo cfg("a"), cfg("b"), cfg("c"), arr(1), arr(2), str1(), str1(), cnt(), cnt(), "\n";
"#,
        "new\n12121212\n1tnone12s1s11112\n",
    );
}

/// Methods, static methods, closures, generators, loops at top level and in-place operators read
/// the stored value.
#[test]
fn test_null_static_local_in_methods_closures_and_loops() {
    assert_clean_output(
        r#"<?php
class C {
  function last(mixed $v) { static $s = null; $r = $s; $s = $v; return $r; }
  static function link(?Node $n) { static $prev = null; $r = $prev; $prev = $n; return $r; }
}
class Node { public $name; function __construct($n) { $this->name = $n; } }
$c = new C; var_dump($c->last(2.5), $c->last("q" . $argc), $c->last(7));
$a = C::link(new Node("a" . $argc)); $b = C::link(new Node("b")); $d = C::link(null); $e = C::link(null);
var_dump($a, $b->name, $d->name, $e);
$f = function (mixed $v) { static $s = null; $r = $s; $s = $v; return $r; }; var_dump($f("u" . $argc), $f(3), $f(null), $f(1));
function gen() { static $s = null; yield $s; $s = "g" . 1; yield $s; }
foreach (gen() as $x) var_dump($x); foreach (gen() as $x) var_dump($x);
function inc() { static $n = null; $n++; return $n; } var_dump(inc(), inc(), inc());
function app(string $x) { static $s = null; $s .= $x; return $s; } var_dump(app("a"), app("b"));
function ref(array $xs) { static $t = null; if ($t !== null) { echo "had ", $t, "\n"; } foreach ($xs as $t) {} }
ref([1, 2]); ref([3]);
for ($i = 0; $i < 3; $i++) { static $top = null; var_dump($top); $top = "t" . $i; }
function flag() { static $done = null; if ($done) { return "again"; } $done = true; return "first"; } echo flag(), flag(), "\n";
"#,
        "NULL\nfloat(2.5)\nstring(2) \"q1\"\nNULL\nstring(2) \"a1\"\nstring(1) \"b\"\nNULL\nNULL\nstring(2) \"u1\"\nint(3)\nNULL\nNULL\nstring(2) \"g1\"\nstring(2) \"g1\"\nstring(2) \"g1\"\nint(1)\nint(2)\nint(3)\nstring(1) \"a\"\nstring(2) \"ab\"\nhad 2\nNULL\nstring(2) \"t0\"\nstring(2) \"t1\"\nfirstagain\n",
    );
}

/// Memo arrays filled from null, nullable returns, object chains, callables and `??` defaults.
#[test]
fn test_null_static_local_memo_and_nullable_returns() {
    assert_clean_output(
        r#"<?php
class Foo { public ?Foo $next = null; public int $v = 3; }
function dbl(int $n): int { static $memo = null; if ($memo !== null && isset($memo[$n])) { return $memo[$n]; } $memo[$n] = $n * 2; return $memo[$n]; }
function maxv(int $v): ?int { static $m = null; if ($m === null || $v > $m) { $m = $v; } return $m; }
function chain(): int { static $last = null; $f = new Foo; $f->next = $last; $last = $f; return depth($f); }
function depth(?Foo $f): int { return $f === null ? 0 : $f->v + depth($f->next); }
function typed(?string $s): ?string { static $p = null; $r = $p; $p = $s; return $r; }
function call1(callable $c) { static $cb = null; $r = $cb === null ? "none" : $cb(2); $cb = $c; return $r; }
function never() { static $x = null; return $x; }
function sum(int $n) { static $t = null; $o = $t ?? 0; $t = $o + $n; return $t; }
echo dbl(2), dbl(2), dbl(5), maxv(3), maxv(9), maxv(4), chain(), chain(), chain(), "\n";
var_dump(typed("a" . $argc), typed(null), typed("b"), call1(fn($x) => $x * 3), call1(fn($x) => $x), never(), never(), sum(2), sum(3), sum(PHP_INT_MAX));
"#,
        "4410399369\nNULL\nstring(2) \"a1\"\nNULL\nstring(4) \"none\"\nint(6)\nNULL\nNULL\nint(2)\nint(5)\nfloat(9.223372036854776E+18)\n",
    );
}

/// Different classes, `settype()`, `list()`, a store of null and an append from null.
#[test]
fn test_null_static_local_changes_type_between_calls() {
    assert_clean_output(
        r#"<?php
class Foo { public $n = 1; } class Bar { public $n = 2; }
function sw(bool $b) { static $o = null; $r = $o === null ? 0 : $o->n; $o = $b ? new Foo : new Bar; return $r; }
function set3() { static $s = null; $r = $s; settype($s, "integer"); return $r; }
function unp() { static $a, $b; $r = [$a, $b]; [$a, $b] = [1, "two"]; return $r; }
function toggles() { static $s = null; $r = $s; $s = $s === null ? 1.5 : null; return $r; }
function onlyNull() { static $s = null; $r = $s; $s = null; return $r; }
function push(int $n) { static $m = null; $m[] = $n; return $m; }
var_dump(sw(true), sw(false), sw(true), set3(), set3(), unp(), unp(), toggles(), toggles(), toggles(), onlyNull(), onlyNull());
var_dump(push(1), push(2));
"#,
        "int(0)\nint(1)\nint(2)\nNULL\nint(0)\narray(2) {\n  [0]=>\n  NULL\n  [1]=>\n  NULL\n}\narray(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  string(3) \"two\"\n}\nNULL\nfloat(1.5)\nNULL\nNULL\nNULL\narray(1) {\n  [0]=>\n  int(1)\n}\narray(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\n",
    );
}

/// An array stored into a boxed static keeps the elements written after the store, without leaks.
#[test]
fn test_boxed_static_local_array_keeps_later_writes() {
    assert_clean_output(
        r#"<?php
function lazy(int $v) { static $l = null; if ($l === null) { $l = []; } $l[] = $v; return $l; }
function seeded(string $v) { static $l; if (!isset($l)) { $l = ["s" . $v]; } $l[] = $v . "!"; return implode(",", $l); }
function keyed(int $v) { static $m = null; if ($m === null) { $m = []; } $m["k" . $v] = [$v]; $m["k" . $v][] = $v + 1; unset($m["k1"]); return count($m); }
function reset1(int $v) { static $l = []; if ($v === 2) { $l = []; } $l[] = "e" . $v; $copy = $l; $copy[] = "x"; return count($l) . count($copy); }
function widened(int $v) { static $l = 5; if ($l === 5) { $l = [1.5]; } $l[] = $v; foreach ($l as $e) { echo $e, " "; } return count($l); }
function swap(mixed $v) { static $l = null; $old = $l; $l = [$v]; $l = $v; return $old; }
print_r(lazy(1)); print_r(lazy(2)); print_r(lazy(3));
echo seeded("a" . $argc), " ", seeded("b"), " ", keyed(1), keyed(2), keyed(3), " ", reset1(1), reset1(2), reset1(3), "\n";
echo widened(7), widened(8), "\n";
var_dump(swap("m" . $argc), swap([1, "z" . $argc]), swap(null), swap(3));
"#,
        "Array\n(\n    [0] => 1\n)\nArray\n(\n    [0] => 1\n    [1] => 2\n)\nArray\n(\n    [0] => 1\n    [1] => 2\n    [2] => 3\n)\nsa1,a1! sa1,a1!,b! 012 121223\n1.5 7 21.5 7 8 3\nNULL\nstring(2) \"m1\"\narray(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  string(2) \"z1\"\n}\nNULL\n",
    );
}

/// A null static that takes over a parameter name reads null, not the argument it replaced.
#[test]
fn test_null_static_local_replaces_parameter_binding() {
    assert_clean_output(
        r#"<?php
class Service { public $v = 1; }
function made(?Service $value) { $value ??= new Service(); static $value = null; return $value; }
function number(int $value) { static $value = null; return $value; }
function text(string $value) { static $value; return $value; }
var_dump(made(null), number(1), number(2), text("a" . $argc));
"#,
        "NULL\nNULL\nNULL\nNULL\n",
    );
}
