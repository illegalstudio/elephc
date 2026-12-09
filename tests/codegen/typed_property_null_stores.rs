//! Purpose:
//! End-to-end coverage for a null stored into a declared non-null property or static: php raises
//! `TypeError: Cannot assign null to property C::$p of type T`, and the store cast used to read the
//! null as 0.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected outputs are php 8.5's (`php -n`); the run is under heap debug.

use crate::support::*;

/// A value that may be null (an `int|null` local, a maybe-unbound local, a nullable array element) stored into a declared `int`, `float`, `string` or `array` instance property or static raises php's TypeError with php's message, and a nullable slot or a non-null value stores as before.
#[test]
fn test_null_into_a_declared_non_null_property_or_static_throws() {
    let source = r####"<?php
class P {
    public static int $s = 0;
    public int $p = 0;
    public static ?int $ns = 5;
    public ?int $np = 5;
    public static string $str = "x";
    public float $f = 1.5;
    public array $arr = [1];
}
function go(string $label, callable $f): void {
    try { $f(); echo $label, " ok\n"; } catch (TypeError $e) { echo $label, " ", $e->getMessage(), "\n"; }
}
$c = $argc > 5;
go("static int", function () use ($c) { $n = $c ? 1 : null; P::$s = $n; });
go("prop int", function () use ($c) { $n = $c ? 1 : null; $o = new P; $o->p = $n; });
go("maybe unbound", function () use ($c) { if ($c) { $v = 1; } $o = new P; $o->p = @$v; });
go("static unbound", function () use ($c) { if ($c) { $v = 1; } P::$s = @$v; });
go("nullable ok", function () use ($c) { $n = $c ? 1 : null; P::$ns = $n; $o = new P; $o->np = $n; });
go("string", function () use ($c) { $n = $c ? "a" : null; P::$str = $n; });
go("float", function () use ($c) { $n = $c ? 1.5 : null; $o = new P; $o->f = $n; });
go("array", function () use ($c) { $n = $c ? [1] : null; $o = new P; $o->arr = $n; });
go("int value ok", function () use ($c) { $n = !$c ? 4 : null; P::$s = $n; $o = new P; $o->p = $n; echo P::$s, $o->p, "\n"; });"####;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "static int Cannot assign null to property P::$s of type int\nprop int Cannot assign null to property P::$p of type int\nmaybe unbound Cannot assign null to property P::$p of type int\nstatic unbound Cannot assign null to property P::$s of type int\nnullable ok ok\nstring Cannot assign null to property P::$str of type string\nfloat Cannot assign null to property P::$f of type float\narray Cannot assign null to property P::$arr of type array\n44\nint value ok ok\n"
    );
}

/// The same rule through the other store forms: `[$o->p] = ...`, a `foreach` target, a promoted constructor parameter and a `clone(..., [..])` override raise php's TypeError for null; compound assignment, `++` and an array-dim write on an array property are legal; a float with an integral value still coerces to an `int` property in weak mode.
#[test]
fn test_null_through_every_store_form_of_a_declared_property() {
    let source = r####"<?php
class P {
    public int $p = 0;
    public static int $s = 0;
    public ?int $np = 1;
    public array $arr = [];
    public function __construct(public int $promoted = 1) {}
}
function go(string $label, callable $f): void {
    try { $f(); echo $label, " ok\n"; } catch (TypeError $e) { echo $label, " ", explode(", called in", $e->getMessage())[0], "\n"; }
}
$c = $argc > 5;
$null = $c ? 1 : null;
go("compound", function () use ($null) { $o = new P; $o->p += $null; });
go("static compound", function () use ($null) { P::$s += $null; });
go("increment", function () { $o = new P; $o->np = null; $o->p++; });
go("array dim", function () use ($null) { $o = new P; $o->arr[0] = $null; });
go("list", function () use ($null) { $o = new P; [$o->p] = [$null]; });
go("foreach target", function () use ($null) { $o = new P; foreach ([$null] as $o->p) { } });
go("promotion", function () use ($null) { new P($null); });
go("clone-with", function () use ($null) { $o = new P; $q = clone($o, ["p" => $null]); });
go("float to int", function () { $o = new P; $o->p = 3.0; echo $o->p, "\n"; });"####;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "compound ok\nstatic compound ok\nincrement ok\narray dim ok\nlist Cannot assign null to property P::$p of type int\nforeach target Cannot assign null to property P::$p of type int\npromotion P::__construct(): Argument #1 ($promoted) must be of type int, null given\nclone-with Cannot assign null to property P::$p of type int\n3\nfloat to int ok\n"
    );
}

/// In weak mode every store form into a typed property decides on the VALUE: "7" coerces, "abc" and a null raise php's catchable TypeError, an `int|null` source compiles into a `string` slot, a scalar into an array slot is a run-time TypeError, and a `?int` slot coerces "5" (`php -n`).
#[test]
fn test_weak_mode_property_stores_coerce_or_throw_on_the_value_for_every_store_form() {
    let source = r####"<?php
class P { public int $p = 0; public string $str = ""; public float $f = 0.0; public bool $b = false; public ?int $n = null; public array $a = []; }
function t($f) { try { $f(); } catch (TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
function iOrNull($x) { return $x > 5 ? 3 : null; }
function mixedv($x) { return $x; }
$o = new P;
$v = iOrNull($argc);
t(function () use ($o) { $o->p = "7"; var_dump($o->p); });
t(function () use ($o) { $o->p = "abc"; });
t(function () use ($o) { $o->p = 7.0; var_dump($o->p); });
t(function () use ($o) { $o->p = true; var_dump($o->p); });
t(function () use ($o) { $o->p = null; });
t(function () use ($o, $v) { $o->str = $v; });
t(function () use ($o) { $o->str = 12; var_dump($o->str); });
t(function () use ($o) { $o->str = 1.5; var_dump($o->str); });
t(function () use ($o) { $o->f = "3.5"; var_dump($o->f); });
t(function () use ($o) { $o->f = 3; var_dump($o->f); });
t(function () use ($o) { $o->b = "x"; var_dump($o->b); });
t(function () use ($o) { $o->b = 0; var_dump($o->b); });
t(function () use ($o) { $o->p = mixedv("9"); var_dump($o->p); });
t(function () use ($o) { $o->p = mixedv([]); });
t(function () use ($o) { $o->a = "x"; });
t(function () use ($o) { $o->n = "5"; var_dump($o->n); });
t(function () use ($o) { $o->n = "q"; });
t(function () use ($o) { $o->n = null; var_dump($o->n); });
t(function () use ($o) { $o->p .= "1"; var_dump($o->p); });
t(function () use ($o) { $o->str .= 1; var_dump($o->str); });
t(function () use ($o) { [$o->p] = ["12"]; var_dump($o->p); });
t(function () use ($o) { [$o->p] = ["zz"]; });
t(function () use ($o) { foreach (["5"] as $o->p) {} var_dump($o->p); });
t(function () use ($o) { foreach (["zz"] as $o->p) {} });
t(function () use ($o, $v) { $o->p = $v; });
t(function () use ($o, $v) { $o->n = $v; var_dump($o->n); });
"####;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    let expected = r####"int(7)
TypeError: Cannot assign string to property P::$p of type int
int(7)
int(1)
TypeError: Cannot assign null to property P::$p of type int
TypeError: Cannot assign null to property P::$str of type string
string(2) "12"
string(3) "1.5"
float(3.5)
float(3)
bool(true)
bool(false)
int(9)
TypeError: Cannot assign array to property P::$p of type int
TypeError: Cannot assign string to property P::$a of type array
int(5)
TypeError: Cannot assign string to property P::$n of type ?int
NULL
int(91)
string(4) "1.51"
int(12)
TypeError: Cannot assign string to property P::$p of type int
int(5)
TypeError: Cannot assign string to property P::$p of type int
TypeError: Cannot assign null to property P::$p of type int
NULL
"####;
    assert_eq!(out.stdout.trim_end(), expected.trim_end());
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Under declare(strict_types=1) a string, float, bool or int of another kind stored into a declared scalar property raises php's catchable TypeError at run time, for a literal, an int|null and a mixed source alike; an int widens into a float slot; the checker no longer refuses these stores (`php -n`).
#[test]
fn test_strict_types_property_stores_throw_on_a_kind_the_slot_does_not_hold() {
    let source = r####"<?php
declare(strict_types=1);
class P { public int $p = 0; public string $str = ""; public float $f = 0.0; public bool $b = false; public ?int $n = null; public ?string $ns = null; }
function t($f) { try { $f(); } catch (TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
function iOrNull($x) { return $x > 5 ? 3 : null; }
function mixedv($x) { return $x; }
$o = new P;
$v = iOrNull($argc);
t(function () use ($o) { $o->p = "7"; });
t(function () use ($o) { $o->p = 7.0; });
t(function () use ($o) { $o->p = true; });
t(function () use ($o) { $o->p = 8; var_dump($o->p); });
t(function () use ($o) { $o->str = 12; });
t(function () use ($o) { $o->str = "ok"; var_dump($o->str); });
t(function () use ($o) { $o->f = 3; var_dump($o->f); });
t(function () use ($o) { $o->f = "3"; });
t(function () use ($o) { $o->f = 2.5; var_dump($o->f); });
t(function () use ($o) { $o->b = 0; });
t(function () use ($o) { $o->b = "x"; });
t(function () use ($o) { $o->b = true; var_dump($o->b); });
t(function () use ($o, $v) { $o->str = $v; });
t(function () use ($o, $v) { $o->p = $v; });
t(function () use ($o, $v) { $o->n = $v; var_dump($o->n); });
t(function () use ($o) { $o->n = "5"; });
t(function () use ($o) { $o->ns = 5; });
t(function () use ($o) { $o->ns = null; var_dump($o->ns); });
t(function () use ($o) { $o->p = mixedv("9"); });
t(function () use ($o) { $o->p = mixedv(9); var_dump($o->p); });
t(function () use ($o) { $o->f = mixedv(4); var_dump($o->f); });
t(function () use ($o) { $o->b = mixedv(1); });
t(function () use ($o) { $o->p = null; });
"####;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    let expected = r####"TypeError: Cannot assign string to property P::$p of type int
TypeError: Cannot assign float to property P::$p of type int
TypeError: Cannot assign true to property P::$p of type int
int(8)
TypeError: Cannot assign int to property P::$str of type string
string(2) "ok"
float(3)
TypeError: Cannot assign string to property P::$f of type float
float(2.5)
TypeError: Cannot assign int to property P::$b of type bool
TypeError: Cannot assign string to property P::$b of type bool
bool(true)
TypeError: Cannot assign null to property P::$str of type string
TypeError: Cannot assign null to property P::$p of type int
NULL
TypeError: Cannot assign string to property P::$n of type ?int
TypeError: Cannot assign int to property P::$ns of type ?string
NULL
TypeError: Cannot assign string to property P::$p of type int
int(9)
float(4)
TypeError: Cannot assign int to property P::$b of type bool
TypeError: Cannot assign null to property P::$p of type int
"####;
    assert_eq!(out.stdout.trim_end(), expected.trim_end());
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}



