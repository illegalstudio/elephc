//! Purpose:
//! Integration tests for an untyped instance property that a subclass redeclares with a
//! default of another type, read through the parent's type (issue #2882).
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The parent and the subclass share one physical slot, so reads through either type must
//!   decode the value the object actually holds.

use super::*;

/// A parent method and a parent-typed parameter read the subclass's int default.
#[test]
fn test_redeclared_untyped_property_read_through_parent_type() {
    let out = compile_and_run(r#"<?php
class RedeclP { public $p = "A"; function g() { return $this->p; } }
class RedeclD extends RedeclP { public $p = 5; }
function redecl_read(RedeclP $o) { return $o->p; }
var_dump((new RedeclP)->g(), (new RedeclD)->g(), redecl_read(new RedeclD), (new RedeclD)->p);
"#);
    assert_eq!(out, "string(1) \"A\"\nint(5)\nint(5)\nint(5)\n");
}

/// An array parent default and a float subclass default no longer crash the parent read.
#[test]
fn test_redeclared_untyped_array_property_read_as_float_through_parent() {
    let out = compile_and_run(r#"<?php
class RedeclArrP { public $p = [1]; function g() { return $this->p; } }
class RedeclArrD extends RedeclArrP { public $p = 2.5; }
var_dump((new RedeclArrP)->g(), (new RedeclArrD)->g());
"#);
    assert_eq!(out, "array(1) {\n  [0]=>\n  int(1)\n}\nfloat(2.5)\n");
}

/// Element types, a null default, a middle class and later parent writes share one slot.
#[test]
fn test_redeclared_untyped_property_family_shares_slot_storage() {
    let out = compile_and_run(r#"<?php
class RedeclFamP {
    public $q = [1]; public $s; public $t = "s";
    function g() { var_dump($this->q, $this->s, $this->t); }
    function set() { $this->t = [1]; }
}
class RedeclFamM extends RedeclFamP {}
class RedeclFamD extends RedeclFamM { public $q = ["x"]; public $s = 4; public $t = 3; }
$d = new RedeclFamD; $d->g(); $d->set(); var_dump($d->t);
$m = new RedeclFamM; var_dump($m->t);
"#);
    assert_eq!(
        out,
        "array(1) {\n  [0]=>\n  string(1) \"x\"\n}\nint(4)\nint(3)\narray(1) {\n  [0]=>\n  int(1)\n}\nstring(1) \"s\"\n"
    );
}

/// An element of a slot widened by a redeclaration still binds a by-reference parameter.
#[test]
fn test_redeclared_untyped_slot_element_binds_by_reference() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class RedeclRefP { public $p = [1, 5]; function bump() { redecl_change($this->p[1]); } }
class RedeclRefD extends RedeclRefP { public $p = 2.5; }
function redecl_change(&$v) { $v += 10; }
$o = new RedeclRefP;
$copy = $o->p;
redecl_change($o->p[0]);
$o->bump();
echo json_encode($o->p), json_encode($copy), json_encode((new RedeclRefD)->p), "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[11,15][1,5]2.5\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An empty-array default in the middle class does not hide two different element types.
#[test]
fn test_redeclared_untyped_slot_compares_types_across_empty_array() {
    let out = compile_and_run(r#"<?php
class RedeclGapP { public $p = [1]; function first() { return $this->p[0]; } }
class RedeclGapM extends RedeclGapP { public $p = []; }
class RedeclGapD extends RedeclGapM { public $p = ["x"]; }
var_dump((new RedeclGapP)->first(), (new RedeclGapD)->first(), (new RedeclGapM)->p);
"#);
    assert_eq!(out, "int(1)\nstring(1) \"x\"\narray(0) {\n}\n");
}
