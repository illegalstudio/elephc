//! Purpose:
//! Regressions for storing a runtime-shaped `mixed` value into a declared `string` static
//! property: weak-mode typing must coerce scalars and stringable objects and throw the same
//! `TypeError` an instance typed property throws for null, arrays, resources, closures and
//! non-stringable objects, instead of silently stringifying them.
//!
//! Called from:
//! - The OOP codegen integration harness.
//!
//! Key details:
//! - A rejected store leaves the previous slot value intact, exactly like php-src.
//! - Eval-declared classes are decided through the eval bridge: `__toString()` converts,
//!   anything else throws naming the eval class.

use crate::support::*;

/// A non-stringable object is rejected and the previous value survives the failed store.
#[test]
fn mixed_non_stringable_object_rejected_and_previous_value_kept() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class C { public static string $s = "init"; }
class NoToString {}
function store(mixed $v) { C::$s = $v; }
try { store(new NoToString()); echo "reached"; }
catch (TypeError $e) { echo "T:", $e->getMessage(), "|"; }
echo C::$s, "\n";
"#);
    assert!(out.success, "{}\n{}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "T:Cannot assign NoToString to property C::$s of type string|init\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Every runtime tag is classified the way php-src classifies it for a `string` slot.
#[test]
fn mixed_tag_dispatch_matches_host_for_string_static_property() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class C { public static string $s = "init"; }
class W { public function __toString(): string { return "conv"; } }
function store(mixed $v) { C::$s = $v; }
foreach ([null, [1], 42, "str", 2.5, true, new W(), fopen("php://memory", "r"), function () {}] as $i => $v) {
    try { store($v); echo $i, ":ok=", C::$s, "|"; }
    catch (TypeError $e) { echo $i, ":T:", $e->getMessage(), "|"; }
}
echo "\n";
"#);
    assert!(out.success, "{}\n{}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "0:T:Cannot assign null to property C::$s of type string|\
         1:T:Cannot assign array to property C::$s of type string|\
         2:ok=42|3:ok=str|4:ok=2.5|5:ok=1|6:ok=conv|\
         7:T:Cannot assign resource to property C::$s of type string|\
         8:T:Cannot assign Closure to property C::$s of type string|\n"
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// An eval-declared class with `__toString()` converts; one without is rejected by name.
#[test]
fn eval_declared_classes_decided_through_the_bridge() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class C { public static string $s = "init"; }
eval('class EW { public function __toString(): string { return "eval-conv"; } } class EN {}');
function store(mixed $v) { C::$s = $v; }
store(new EW()); echo C::$s, "|";
try { store(new EN()); echo "reached"; }
catch (TypeError $e) { echo "T:", $e->getMessage(); }
echo "\n";
"#);
    assert!(out.success, "{}\n{}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "eval-conv|T:Cannot assign EN to property C::$s of type string\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// An uncaught rejection surfaces as the same fatal TypeError the host raises.
#[test]
fn uncaught_mixed_object_store_is_a_type_error_fatal() {
    let out = compile_and_run_capture(r#"<?php
class C { public static string $s = "init"; }
class NoToString {}
function store(mixed $v) { C::$s = $v; }
store(new NoToString());
echo "reached\n";
"#);
    assert!(!out.success, "{}\n{}", out.stdout, out.stderr);
    assert!(out.stderr.contains("TypeError: Cannot assign NoToString to property C::$s of type string"), "{}\n{}", out.stdout, out.stderr);
    assert!(!out.stdout.contains("reached"), "{}", out.stdout);
}
