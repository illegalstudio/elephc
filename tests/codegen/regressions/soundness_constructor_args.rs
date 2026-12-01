//! Purpose:
//! Integration tests for the type of an untyped constructor parameter, and of the promoted
//! property built from it. The parameter is one storage every `new` site writes, but the type
//! of the last call used to stand for all of them: `new P($argc)` then `new P("s", 2.5)` read the
//! first object's integer back as a string and its default `0` as a float, and a `null` argument
//! failed to compile.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected values are real `php` 8.5 output for the same fixtures.
//! - Runtime values come from `$argc`, so constant folding cannot hollow a probe.
//! - The last tests pin the other directions: constructors with callers the checker cannot see
//!   are `mixed`, and call sites that agree keep the typed property.

use crate::support::*;

/// Emits the optimized EIR module text of `source`.
fn emitted_ir(source: &str) -> String {
    let dir = make_cli_test_dir("elephc_soundness_constructor_args_ir");
    let path = dir.join("main.php");
    std::fs::write(&path, source).unwrap();
    let output = elephc_cli_command(&dir).arg("--emit-ir").arg(&path).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    std::fs::remove_dir_all(dir).unwrap();
    String::from_utf8(output.stdout).unwrap()
}

/// A promoted untyped property joins the arguments of every `new` site.
#[test]
fn test_promoted_property_joins_every_call_site() {
    let out = compile_and_run(
        r#"<?php
class P { function __construct(public $a, public $b = 0) {} }
$x = new P($argc); $y = new P("s", 2.5);
var_dump($x->a, $x->b, $y->a, $y->b);
"#,
    );
    assert_eq!(out, "int(1)\nint(0)\nstring(1) \"s\"\nfloat(2.5)\n");
}

/// A `null` argument and an array argument join the others instead of failing or being read back
/// with another call's type.
#[test]
fn test_null_and_array_arguments_join_the_other_call_sites() {
    let out = compile_and_run(
        r#"<?php
class P { function __construct(public $a, public $b = "d", public $c = null) {} }
$x = new P($argc); $y = new P("s", 2.5, [1, 2]); $z = new P(null);
var_dump($x->a, $x->b, $x->c, $y->a, $y->b, $y->c, $z->a, $z->b);
"#,
    );
    assert_eq!(
        out,
        "int(1)\nstring(1) \"d\"\nNULL\nstring(1) \"s\"\nfloat(2.5)\narray(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\n\
         NULL\nstring(1) \"d\"\n"
    );
}

/// An inherited constructor, named arguments and omitted defaults share one storage too.
#[test]
fn test_inherited_constructor_named_arguments_and_defaults() {
    let out = compile_and_run(
        r#"<?php
class P { function __construct(public $a, public $b = "d") {} }
class R extends P {}
$p = new P($argc); $r1 = new R($argc); $r2 = new R(1.5, 7);
var_dump($p->a, $p->b, $r1->a, $r1->b, $r2->a, $r2->b);
class T { function __construct(public $a, public $b = 0) {} }
$t = new T(b: "named", a: 1.5); $t2 = new T(2);
var_dump($t->a, $t->b, $t2->a, $t2->b);
"#,
    );
    assert_eq!(
        out,
        "int(1)\nstring(1) \"d\"\nint(1)\nstring(1) \"d\"\nfloat(1.5)\nint(7)\n\
         float(1.5)\nstring(5) \"named\"\nint(2)\nint(0)\n"
    );
}

/// A property assigned from a constructor parameter, objects, arrays and `parent::__construct`.
#[test]
fn test_assigned_properties_objects_arrays_and_parent_constructor_calls() {
    let out = compile_and_run(
        r#"<?php
class Q { public $a; public $b; function __construct($a, $b = 0) { $this->a = $a; $this->b = $b; } }
$q1 = new Q($argc); $q2 = new Q("s", 2.5);
var_dump($q1->a, $q1->b, $q2->a, $q2->b);
class Box { function __construct(public $item) {} }
class A1 { function name() { return "a1"; } } class A2 extends A1 { function name() { return "a2"; } }
$b1 = new Box(new A1); $b2 = new Box(new A2);
echo $b1->item->name(), $b2->item->name(), "\n";
$b3 = new Box([1, 2]); $b4 = new Box(["k" => "v"]);
var_dump($b3->item, $b4->item);
class Base { function __construct(public $v) {} }
class Kid extends Base { function __construct($x) { parent::__construct($x); } }
$k1 = new Kid(5); $k2 = new Kid("five"); $b9 = new Base(1.5);
var_dump($k1->v, $k2->v, $b9->v);
"#,
    );
    assert_eq!(
        out,
        "int(1)\nint(0)\nstring(1) \"s\"\nfloat(2.5)\na1a2\n\
         array(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\narray(1) {\n  [\"k\"]=>\n  string(1) \"v\"\n}\n\
         int(5)\nstring(4) \"five\"\nfloat(1.5)\n"
    );
}

/// A constructor reached from `new $class`, `new static` or Reflection has callers the checker
/// cannot see, so its untyped parameters are `mixed`.
#[test]
fn test_constructor_with_unseen_callers_is_mixed() {
    let out = compile_and_run(
        r#"<?php
class P { function __construct(public $a, public $b = 0) {} }
function make(string $cls) { return new $cls("dyn", true); }
$x = new P($argc);
$d = make('P');
var_dump($x->a, $x->b, $d->a, $d->b);
class U { function __construct(public $a) {} static function make($v) { return new static($v); } }
$u1 = U::make(5); $u2 = U::make("five");
var_dump($u1->a, $u2->a);
$ref = new ReflectionClass('P');
$r = $ref->newInstanceArgs([3.5, "z"]);
var_dump($r->a, $r->b);
"#,
    );
    assert_eq!(
        out,
        "int(1)\nint(0)\nstring(3) \"dyn\"\nbool(true)\nint(5)\nstring(4) \"five\"\nfloat(3.5)\nstring(1) \"z\"\n"
    );
}

/// Call sites that agree keep the typed property.
#[test]
fn test_constructor_call_sites_that_agree_keep_the_property_typed() {
    let source = r#"<?php
class D { function __construct(public $name, public $count = 0) {} }
$d1 = new D("a"); $d2 = new D("b", 5);
var_dump($d1->name . $d2->name, $d1->count + $d2->count);
"#;
    assert_eq!(compile_and_run(source), "string(2) \"ab\"\nint(5)\n");
    let ir = emitted_ir(source);
    let reads: Vec<&str> = ir
        .lines()
        .filter(|line| line.contains("= prop_get") && line.contains("span: 4:"))
        .collect();
    assert!(reads.iter().any(|line| line.contains("php=string")), "{reads:?}");
    assert!(reads.iter().any(|line| line.contains("php=int")), "{reads:?}");
    assert!(!reads.iter().any(|line| line.contains("php=mixed")), "{reads:?}");
}
