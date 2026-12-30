//! Purpose:
//! Regression tests for untyped properties and `static` locals whose default is a scalar and
//! which later hold a value of another type: PHP declares no type there, so nothing is cast.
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
