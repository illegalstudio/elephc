//! Purpose:
//! Checks typed `string` property writes whose value is parent-typed when an eval-declared
//! subclass adds `__toString()`.
//!
//! Called from:
//! - Codegen CI through the eval test module.
//!
//! Key details:
//! - The checker defers to the runtime weak-mode property guard only when the program links
//!   the eval bridge; without `eval()` the same write stays a compile-time rejection.

use crate::support::*;

/// An eval subclass of the value's parent adds `__toString()`, so the write converts at runtime.
#[test]
fn test_eval_subclass_to_string_converts_parent_typed_property_write() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Plain {}
class Holder { public string $s = ""; }
$r = eval('class P6 extends Plain { public function __toString(): string { return "p6"; } } return new P6();');
function store(Holder $h, Plain $v): void { $h->s = $v; }
$h = new Holder(); store($h, $r); echo $h->s, "\n";
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "p6\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A nullable `string` destination takes the same eval-deferred path.
#[test]
fn test_eval_subclass_to_string_converts_nullable_string_property_write() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Plain {}
class Holder { public ?string $s = null; }
$r = eval('class P7 extends Plain { public function __toString(): string { return "p7"; } } return new P7();');
function store(Holder $h, Plain $v): void { $h->s = $v; }
$h = new Holder(); store($h, $r); var_dump($h->s);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "string(2) \"p7\"\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// With the eval bridge linked but the runtime value a genuine `Plain`, the write raises PHP's
/// catchable TypeError at run time instead of being rejected at compile time.
#[test]
fn test_eval_linked_plain_value_still_throws_type_error_at_runtime() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Plain {}
class Holder { public string $s = ""; }
eval('class P6 extends Plain { public function __toString(): string { return "p6"; } }');
function store(Holder $h, Plain $v): void { $h->s = $v; }
try { store(new Holder(), new Plain()); echo "no-throw\n"; }
catch (TypeError $e) { echo "TypeError: ", $e->getMessage(), "\n"; }
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "TypeError: Cannot assign Plain to property Holder::$s of type string\n"
    );
}

