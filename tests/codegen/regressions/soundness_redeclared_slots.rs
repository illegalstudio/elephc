//! Purpose:
//! Integration tests for properties and constants a subclass redeclares. A child redeclaring an
//! untyped property reuses the ancestor's physical slot, and `static::` reads the member of the
//! class the call was made on, so code compiled for the ancestor read the child's value through
//! the ancestor's type (a string pointer printed as an integer, a float's bits as an int).
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected values are real `php` 8.5 output for the same fixtures.
//! - Runtime values come from `$argc`, so constant folding cannot hollow a probe.
//! - The last tests pin the other direction: redeclarations that agree keep the typed slot, and
//!   the ones that disagree store the slot as boxed `mixed` in every class that shares it.

use crate::support::*;

/// Emits the optimized EIR module text of `source`.
fn emitted_ir(source: &str) -> String {
    let dir = make_cli_test_dir("elephc_soundness_redeclared_slots_ir");
    let path = dir.join("main.php");
    std::fs::write(&path, source).unwrap();
    let output = elephc_cli_command(&dir).arg("--emit-ir").arg(&path).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    std::fs::remove_dir_all(dir).unwrap();
    String::from_utf8(output.stdout).unwrap()
}

/// Returns the printed EIR line of the first instruction containing `needle` inside the
/// function whose header starts with `header` (for example `function rd(`).
fn instruction_line(ir: &str, header: &str, needle: &str) -> String {
    ir.split(header)
        .nth(1)
        .unwrap_or_else(|| panic!("missing {header} in:\n{ir}"))
        .split("\n  function ")
        .next()
        .unwrap()
        .lines()
        .find(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("no `{needle}` in {header}:\n{ir}"))
        .trim()
        .to_string()
}

/// A child redeclaring an untyped property with another type is read through the parent's code and a deeper subclass.
#[test]
fn test_redeclared_untyped_property_is_read_with_the_runtime_value() {
    let out = compile_and_run(
        r#"<?php
class PB { public $p = 1; function dump() { var_dump($this->p); } function get() { return $this->p; } }
class PC extends PB { public $p = "str"; }
class PD extends PB { public $p = 2.5; }
($argc > 5 ? new PB : new PC)->dump();
($argc > 5 ? new PC : new PB)->dump();
($argc > 5 ? new PC : new PD)->dump();
var_dump((new PB)->get(), (new PC)->get(), (new PD)->get());
class GB { public $g = 1; }
class GC extends GB { public $g = 2.5; }
class GD extends GC { }
function rg(GB $b) { return $b->g; }
var_dump(rg($argc > 5 ? new GB : new GD));
var_dump(rg($argc > 5 ? new GD : new GB));
class AB { public $a = [1, 2]; function dump() { var_dump($this->a[0]); } }
class AC extends AB { public $a = ["x", "y"]; }
(new AC)->dump();
(new AB)->dump();
class NB { public $n; function put() { return $this->n; } }
class NC extends NB { public $n = "set"; }
var_dump((new NB)->put(), (new NC)->put());
"#,
    );
    assert_eq!(
        out,
        r#"string(3) "str"
int(1)
float(2.5)
int(1)
string(3) "str"
float(2.5)
float(2.5)
int(1)
string(1) "x"
int(1)
NULL
string(3) "set"
"#
    );
}

/// A child redeclaring a static property: static:: reads the called class's value, self:: the lexical one.
#[test]
fn test_redeclared_static_property_is_read_through_late_static_binding() {
    let out = compile_and_run(
        r#"<?php
class SB { public static $s = 1; static function v() { return static::$s; } static function e() { echo static::$s, "\n"; } static function own() { return self::$s; } }
class SC extends SB { public static $s = "sstr"; }
class SD extends SB { }
var_dump(SB::v(), SC::v(), SD::v());
SB::e(); SC::e(); SD::e();
var_dump(SB::own(), SC::own());
SC::$s = "changed";
var_dump(SC::v(), SB::v());
"#,
    );
    assert_eq!(
        out,
        r#"int(1)
string(4) "sstr"
int(1)
1
sstr
1
int(1)
int(1)
string(7) "changed"
int(1)
"#
    );
}

/// static::NAME with a child constant of another type.
#[test]
fn test_overridden_class_constant_is_read_through_late_static_binding() {
    let out = compile_and_run(
        r#"<?php
class KB { const V = 1; static function v() { return static::V; } function w() { $x = static::V; return $x; } static function n() { return static::V . "!"; } static function own() { return self::V; } }
class KC extends KB { const V = "kc"; }
class KD extends KB { const V = 2.5; }
class KE extends KC { }
var_dump(KB::v(), KC::v(), KD::v(), KE::v());
var_dump((new KB)->w(), (new KC)->w(), (new KD)->w());
var_dump(KB::n(), KC::n(), KD::n());
var_dump(KB::own(), KC::own());
class QB { const W = 5; static function w() { return static::W + 1; } }
class QC extends QB { const W = 7; }
var_dump(QB::w(), QC::w());
"#,
    );
    assert_eq!(
        out,
        r#"int(1)
string(2) "kc"
float(2.5)
string(2) "kc"
int(1)
string(2) "kc"
float(2.5)
string(2) "1!"
string(3) "kc!"
string(4) "2.5!"
int(1)
int(1)
int(6)
int(8)
"#
    );
}

/// Private shadowing, typed redeclarations, a middle class that does not redeclare, promoted constructor properties, arrays, hashes and null defaults.
#[test]
fn test_redeclaration_neighbours_private_typed_promoted_array_and_null() {
    let out = compile_and_run(
        r#"<?php
class PrivBase { private $x = 1; function px() { return $this->x; } }
class PrivKid extends PrivBase { private $x = "kid"; function kx() { return $this->x; } }
$k = new PrivKid;
var_dump($k->px(), $k->kx());
class Typed { public int $t = 1; function get() { return $this->t; } }
class TypedKid extends Typed { public int $t = 5; }
var_dump((new TypedKid)->get(), (new Typed)->get());
class Mid { public $v = 1; function get() { return $this->v; } }
class Mid2 extends Mid { }
class Mid3 extends Mid2 { public $v = "deep"; }
var_dump((new Mid)->get(), (new Mid2)->get(), (new Mid3)->get());
class Ctor { function __construct(public $c = 1) {} function get() { return $this->c; } }
class CtorKid extends Ctor { public $c = "kid"; }
var_dump((new Ctor)->get(), (new CtorKid)->get());
class St1 { public static $n = 1; static function get() { return static::$n; } }
class St2 extends St1 { }
class St3 extends St2 { public static $n = "three"; }
var_dump(St1::get(), St2::get(), St3::get());
St1::$n = 10;
var_dump(St2::get(), St3::get());
interface HasK { const K = 1; }
class IK implements HasK { static function k() { return static::K; } }
class IK2 extends IK { const K = "two"; }
var_dump(IK::k(), IK2::k());
class Arr1 { public $list = [1, 2]; function first() { return $this->list[0]; } function all() { return $this->list; } }
class Arr2 extends Arr1 { public $list = [1.5, 2.5]; }
var_dump((new Arr1)->first(), (new Arr2)->first(), (new Arr2)->all());
class Hash1 { public $h = ["a" => 1]; function a() { return $this->h["a"]; } }
class Hash2 extends Hash1 { public $h = ["a" => "x", "b" => 2]; }
var_dump((new Hash1)->a(), (new Hash2)->a());
class Nu { public $n = null; function get() { return $this->n; } }
class Nu2 extends Nu { public $n = 5; }
var_dump((new Nu)->get(), (new Nu2)->get());
"#,
    );
    assert_eq!(
        out,
        r#"int(1)
string(3) "kid"
int(5)
int(1)
int(1)
int(1)
string(4) "deep"
int(1)
int(1)
int(1)
int(1)
string(5) "three"
int(10)
string(5) "three"
int(1)
string(3) "two"
int(1)
float(1.5)
array(2) {
  [0]=>
  float(1.5)
  [1]=>
  float(2.5)
}
int(1)
string(1) "x"
NULL
int(5)
"#
    );
}

/// Redeclarations that agree keep typed reads of the instance and static property.
#[test]
fn test_redeclarations_that_agree_keep_typed_slots() {
    let ir = emitted_ir(
        r#"<?php
class PB { public $p = 1; }
class PC extends PB { public $p = 2; }
function rd(PB $b) { return $b->p + 1; }
class SB { public static $s = 1; static function v() { return static::$s + 1; } }
class SC extends SB { public static $s = 2; }
echo rd(new PC), SB::v(), SC::v(), "\n";
"#,
    );
    let read = instruction_line(&ir, "function rd(", "= prop_get ");
    assert!(read.contains(": I64 php=int = prop_get "), "{read}");
    let static_read = instruction_line(&ir, "function SB::v(", "= load_static_property ");
    assert!(static_read.contains(": I64 php=int = load_static_property "), "{static_read}");
}

/// Redeclarations that disagree read the slot boxed, in the ancestor's code and everywhere else.
#[test]
fn test_redeclarations_that_disagree_read_the_slot_boxed() {
    let ir = emitted_ir(
        r#"<?php
class PB { public $p = 1; }
class PC extends PB { public $p = "str"; }
function rd(PB $b) { return $b->p; }
class SB { public static $s = 1; static function v() { return static::$s; } }
class SC extends SB { public static $s = "sstr"; }
echo rd($argc > 5 ? new PB : new PC), SB::v(), SC::v(), "\n";
"#,
    );
    let read = instruction_line(&ir, "function rd(", "= prop_get ");
    assert!(read.contains("php=mixed") && read.contains("= prop_get "), "{read}");
    let static_read = instruction_line(&ir, "function SB::v(", "= load_static_property ");
    assert!(static_read.contains("php=mixed"), "{static_read}");
}
