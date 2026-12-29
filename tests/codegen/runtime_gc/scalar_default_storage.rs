//! Purpose:
//! Regression tests for untyped properties and `static` locals whose default is a scalar and
//! which later hold a value of another type: PHP declares no type there, so nothing is cast.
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
