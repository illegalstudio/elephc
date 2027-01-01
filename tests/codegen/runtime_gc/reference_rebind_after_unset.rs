//! Purpose:
//! Verifies that binding a name to a reference retires the raw value its slot already owns.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - A loop back-edge or a conditional `unset()` makes the slot's representation a runtime fact:
//!   an owned raw value must be released, an alias of a shared cell must keep its payload.
//! - Expected outputs match PHP, including the point where a replaced object is destroyed.

use crate::support::*;

/// Runs one fixture under the heap verifier and the tagged null representation.
fn assert_clean_rebinding(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(compile_and_run_tagged(source), expected);
}

/// An int stored after `unset()` is boxed storage the next iteration's binding must release.
#[test]
fn test_reference_rebind_after_unset_releases_int() {
    assert_clean_rebinding(
        r#"<?php
function f() { $b = 1; for ($i = 0; $i < 3; $i++) { $r = &$b; unset($r); $r = $i; } return $b; }
echo f();
"#,
        "1",
    );
}

/// A string stored after `unset()` is released with its box on every iteration.
#[test]
fn test_reference_rebind_after_unset_releases_string() {
    assert_clean_rebinding(
        r#"<?php
function f(int $n) {
    $b = "b" . $n;
    for ($i = 0; $i < 3; $i++) { $r = &$b; unset($r); $r = "x" . $i; }
    return $b . $r;
}
echo f($argc);
"#,
        "b1x2",
    );
}

/// Indexed and associative arrays stored after `unset()` are released with their elements.
#[test]
fn test_reference_rebind_after_unset_releases_arrays() {
    assert_clean_rebinding(
        r#"<?php
function indexed(int $n) {
    $b = [$n];
    for ($i = 0; $i < 3; $i++) { $r = &$b; unset($r); $r = [$i, $i]; }
    return count($b);
}
function keyed(int $n) {
    $b = ["k" => "v" . $n];
    for ($i = 0; $i < 3; $i++) { $r = &$b; unset($r); $r = ["k" => "w" . $i]; }
    return $b["k"];
}
echo indexed($argc), "|", keyed($argc);
"#,
        "1|v1",
    );
}

/// A mixed local that changes type between iterations releases whichever payload it holds.
#[test]
fn test_reference_rebind_after_unset_releases_mixed() {
    assert_clean_rebinding(
        r#"<?php
function f(mixed $b) {
    for ($i = 0; $i < 4; $i++) {
        $r = &$b;
        unset($r);
        if ($i % 2) { $r = [$i, "z" . $i]; } else { $r = $i; }
    }
    return $b;
}
echo f("q" . $argc);
"#,
        "q1",
    );
}

/// The replaced object is destroyed by the rebinding itself, not at function exit.
#[test]
fn test_reference_rebind_after_unset_destroys_object_at_the_binding() {
    assert_clean_rebinding(
        r#"<?php
class ReboundPayload {
    public function __construct(public int $id) {}
    public function __destruct() { echo "d", $this->id, "|"; }
}
function f() {
    $b = new ReboundPayload(9);
    for ($i = 0; $i < 3; $i++) {
        echo "i", $i, "|";
        $r = &$b;
        echo "bound|";
        unset($r);
        $r = new ReboundPayload($i);
    }
    echo "end|";
    return $b->id;
}
echo f();
"#,
        "i0|bound|i1|d0|bound|i2|d1|bound|end|d9|d2|9",
    );
}

/// A destructor that throws while the rebinding retires its object leaves nothing behind.
#[test]
fn test_reference_rebind_after_unset_survives_a_throwing_destructor() {
    assert_clean_rebinding(
        r#"<?php
class ThrowingReboundPayload {
    public function __destruct() { throw new Exception("boom"); }
}
function f() {
    $b = null;
    for ($i = 0; $i < 3; $i++) { $r = &$b; unset($r); $r = new ThrowingReboundPayload(); }
}
try { f(); } catch (Exception $e) { echo $e->getMessage(); }
unset($e);
"#,
        "boom",
    );
}

/// `unset()` on one path only: the raw value is released and the alias path keeps its payload.
#[test]
fn test_reference_rebind_after_conditional_unset() {
    assert_clean_rebinding(
        r#"<?php
function looped(int $c) {
    $b = "b" . $c;
    for ($i = 0; $i < 4; $i++) {
        $r = &$b;
        if ($i % 2 != $c) { unset($r); $r = "x" . $i; } else { $r = "w" . $i; }
    }
    return $b;
}
function straight(int $c) {
    $b = "b" . $c;
    $q = "q" . $c;
    $r = &$b;
    if ($c) { unset($r); $r = "x" . $c; }
    $r = &$q;
    $r = "n" . $c;
    return $b . $q;
}
echo looped($argc), "|", straight($argc);
"#,
        "w3|b1n1",
    );
}

/// A name initialized before the loop holds an alias on later iterations: rebinding it must not
/// destroy the payload it shares.
#[test]
fn test_reference_rebind_of_initialized_local_keeps_the_shared_payload() {
    assert_clean_rebinding(
        r#"<?php
function text(int $n) {
    $b = "b" . $n;
    $r = "init" . $n;
    for ($i = 0; $i < 3; $i++) { $r = &$b; }
    return $b;
}
function items(int $n) {
    $b = [$n];
    $r = [$n, 2];
    for ($i = 0; $i < 3; $i++) { $r = &$b; $r[] = $i; }
    return count($b);
}
function parameter(string $p, int $n) {
    $b = "b" . $n;
    for ($i = 0; $i < 3; $i++) { $p = &$b; }
    return $b . $p;
}
$z = "in" . $argc;
echo text($argc), "|", items($argc), "|", parameter($z, $argc), "|", $z;
"#,
        "b1|4|b1b1|in1",
    );
}

/// Property, static property, element and returned references share the same retirement.
#[test]
fn test_reference_rebind_after_unset_from_other_reference_sources() {
    assert_clean_rebinding(
        r#"<?php
class ReboundSource {
    public string $v = "p";
    public static $s = "s";
    public function &get(): string { return $this->v; }
}
function property() {
    $p = new ReboundSource();
    for ($i = 0; $i < 3; $i++) { $r = &$p->v; unset($r); $r = "x" . $i; }
    return $p->v;
}
function staticProperty() {
    for ($i = 0; $i < 3; $i++) { $r = &ReboundSource::$s; unset($r); $r = "x" . $i; }
    return ReboundSource::$s;
}
function element(int $n) {
    $a = ["a" . $n, "b"];
    for ($i = 0; $i < 3; $i++) { $r = &$a[0]; unset($r); $r = "x" . $i; }
    return $a[0];
}
function returned() {
    $p = new ReboundSource();
    for ($i = 0; $i < 3; $i++) { $r = &$p->get(); unset($r); $r = "x" . $i; }
    return $p->v;
}
echo property(), "|", staticProperty(), "|", element($argc), "|", returned();
"#,
        "p|s|a1|p",
    );
}

/// A slot that only ever aliases has no raw owner, whatever its frame word held before.
#[test]
fn test_reference_rebind_ignores_a_slot_that_never_owns_a_value() {
    assert_clean_rebinding(
        r#"<?php
function dirty(int $n) { $q = [$n, 3]; return count($q) + 1; }
function f(int $n) {
    $b = [$n];
    for ($i = 0; $i < 3; $i++) { $r = &$b; $x = dirty($i); unset($r); }
    return count($b) + $x;
}
echo dirty($argc), "|", f($argc);
"#,
        "3|4",
    );
}
