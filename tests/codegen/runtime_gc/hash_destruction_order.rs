//! Purpose:
//! Checks that freeing an associative array destructs its elements in insertion order, as php does.
//!
//! Called from:
//! - The `codegen_tests` runtime GC suite.
//!
//! Key details:
//! - Expected output was produced by `php -n` for the same programs.
//! - Slot (hash bucket) order is not insertion order, so a bucket walk reversed or shuffled it.
//! - Removed keys are skipped and a key re-added after removal destructs at its new position.

use crate::support::*;

/// String keys, integer keys, nested hashes and removed keys all destruct in insertion order.
#[test]
fn hash_elements_destruct_in_insertion_order() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class V { public function __construct(public string $n) {} public function __destruct() { echo "drop:", $this->n, "|"; } }
function a() {
    $x = ['a' => new V("one"), 'b' => new V("two"), 'c' => new V("three")];
    $x = null; echo "a\n";
}
a();
function b() {
    $x = [1 => new V("one"), 2 => new V("two"), 3 => new V("three")];
    $x = null; echo "b\n";
}
b();
function c() {
    $x = ['p' => ['q1' => new V("pq1"), 'q2' => new V("pq2")], 'r' => new V("r"), 's' => [new V("s0"), new V("s1")], 't' => new V("t")];
    $x = null; echo "c\n";
}
c();
function d() {
    $x = ['a' => new V("a"), 'b' => new V("b"), 'c' => new V("c"), 'd' => new V("d")];
    unset($x['b']); echo "mid|";
    $x['e'] = new V("e"); echo "add|";
    unset($x); echo "d\n";
}
d();
function e() {
    $x = [5 => new V("five"), 3 => new V("three"), 9 => new V("nine")];
    unset($x[3]); $x[3] = new V("three2");
    $x = null; echo "e\n";
}
e();
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "drop:one|drop:two|drop:three|a\n\
         drop:one|drop:two|drop:three|b\n\
         drop:pq1|drop:pq2|drop:r|drop:s0|drop:s1|drop:t|c\n\
         drop:b|mid|add|drop:a|drop:c|drop:d|drop:e|d\n\
         drop:three|drop:five|drop:nine|drop:three2|e\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An object cast, stdClass and a user class free dynamic properties first, in insertion order.
#[test]
fn object_dynamic_properties_destruct_immediately_and_before_declared_ones() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class V { public function __construct(public string $n) {} public function __destruct() { echo "drop:", $this->n, "|"; } }
#[AllowDynamicProperties]
class D { public $x; public $y; }
function a() { $o = (object)['a' => new V("oa"), 'b' => new V("ob")]; $o = null; echo "a\n"; }
a();
function b() { $arr = ['a' => new V("ba"), 'b' => new V("bb")]; $o = (object)$arr; $o = null; echo "b-o|"; $arr = null; echo "b\n"; }
b();
function c() { $o = new stdClass; $o->a = new V("ca"); $o->b = new V("cb"); $o = null; echo "c\n"; }
c();
function d() { $o = new D; $o->x = new V("dx"); $o->dyn1 = new V("d1"); $o->y = new V("dy"); $o->dyn2 = new V("d2"); $o = null; echo "d\n"; }
d();
function e() { $o = new D; $o->dyn1 = new V("e1"); $o->y = new V("ey"); $o->x = new V("ex"); unset($o->dyn1); echo "e-un|"; $o->dyn1 = new V("e1b"); $o = null; echo "e\n"; }
e();
function f() { $o = (object)['p' => 1]; $o->q = new V("fq"); $o->r = new V("fr"); $o = null; echo "f\n"; }
f();
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "drop:oa|drop:ob|a\n\
         b-o|drop:ba|drop:bb|b\n\
         drop:ca|drop:cb|c\n\
         drop:d1|drop:d2|drop:dx|drop:dy|d\n\
         drop:e1|e-un|drop:e1b|drop:ex|drop:ey|e\n\
         drop:fq|drop:fr|f\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
