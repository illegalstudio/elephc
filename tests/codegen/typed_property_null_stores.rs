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
