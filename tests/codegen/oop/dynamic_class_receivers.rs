//! Purpose:
//! End-to-end regressions for a class chosen at run time: `$c::$prop` (read), `$c::CONST`,
//! `$c::method()`, `new $c`, `$obj::class`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The class name comes from an `$argc` ternary so no pass can fold it to a named receiver.
//! - Expected output was taken from `php -n`.
//! - Writes, compound assignment and `++` through a run-time class are not covered: they never
//!   compiled, before or after the rebase.

use super::*;

const DYN_CLASSES: &str = r#"<?php
class A { public static $p = 1; const K = 'ka'; public $v = 'obj';
    public static function m($x) { return "m$x"; } }
class B extends A { public static $q = 2; const K = 'kb'; public static function m($x) { return "mb$x"; } }
class C { public static $p = 'c'; const K = 'kc'; }
$c = $argc > 0 ? 'A' : 'B';
$d = $argc > 5 ? 'A' : 'C';
"#;

/// Compiles the shared class fixture followed by `body` and returns stdout.
fn run_dyn(body: &str) -> String {
    compile_and_run(&format!("{DYN_CLASSES}{body}"))
}

/// A static property read through a runtime class name.
#[test]
fn test_dynamic_class_static_property_read() {
    assert_eq!(run_dyn("echo $c::$p, '|', $d::$p, \"\\n\";"), "1|c\n");
}

/// A static property read through an object receiver answers the object's runtime class.
#[test]
fn test_dynamic_class_static_property_read_through_object() {
    assert_eq!(run_dyn("$o = new B; echo $o::$p, '|', $o::$q, \"\\n\";"), "1|2\n");
}

/// A class constant read through a runtime class name.
#[test]
fn test_dynamic_class_constant() {
    assert_eq!(run_dyn("echo $c::K, '|', $d::K, \"\\n\";"), "ka|kc\n");
}

/// A static method call through a runtime class name.
#[test]
fn test_dynamic_class_static_method() {
    assert_eq!(run_dyn("echo $c::m(3), \"\\n\";"), "m3\n");
}

/// `new $c` instantiates the runtime class.
#[test]
fn test_dynamic_class_new() {
    assert_eq!(run_dyn("$o = new $c; echo get_class($o), $o->v, \"\\n\";"), "Aobj\n");
}

/// `$object::class` names the runtime class of the object.
#[test]
fn test_dynamic_class_class_name() {
    assert_eq!(run_dyn("$o = new B; echo $o::class, \"\\n\";"), "B\n");
}

const DYN_STATICS: &str = r#"<?php
class A { public static $p = 1; public static $arr = [1]; protected static $prot = 'pr'; private static $priv = 'pv';
    public static function t($c) { $c::$prot = 'x'; return $c::$prot . $c::$priv; } }
class B extends A { public static $q = 2; }
class C { public static $p = 'c'; }
$c = $argc > 0 ? 'A' : 'B';
$d = $argc > 5 ? 'A' : 'C';
"#;

/// Compiles the static-property fixture followed by `body` and returns stdout.
fn run_statics(body: &str) -> String {
    compile_and_run(&format!("{DYN_STATICS}{body}"))
}

/// A write through a run-time class lands in the named class's slot (expected from `php -n`).
#[test]
fn test_dynamic_class_static_property_write() {
    assert_eq!(run_statics("$c::$p = 5; $d::$p = 'z'; echo A::$p, C::$p, \"\\n\";"), "5z\n");
}

/// Compound assignment through a run-time class, `??=` included.
#[test]
fn test_dynamic_class_static_property_compound_assignment() {
    assert_eq!(
        run_statics("$c::$p += 3; $d::$p .= 'x'; $c::$p ??= 9; echo A::$p, C::$p, \"\\n\";"),
        "4cx\n"
    );
}

/// Increment and decrement, prefix and postfix, through a run-time class.
#[test]
fn test_dynamic_class_static_property_incdec() {
    assert_eq!(
        run_statics("$c::$p++; ++$c::$p; echo A::$p, \"\\n\"; $x = $c::$p--; --$c::$p; echo $x, A::$p, \"\\n\";"),
        "3\n31\n"
    );
}

/// `isset`, `??` and `empty` through a run-time class: an undeclared property is simply absent.
#[test]
fn test_dynamic_class_static_property_isset_empty_coalesce() {
    assert_eq!(
        run_statics("var_dump(isset($c::$p), isset($c::$zz), $c::$zz ?? 'dflt', empty($c::$p), isset($d::$p));"),
        "bool(true)\nbool(false)\nstring(4) \"dflt\"\nbool(false)\nbool(true)\n"
    );
}

/// References: `=&`, a by-reference argument, and a by-reference `foreach` over the property.
#[test]
fn test_dynamic_class_static_property_references() {
    assert_eq!(
        run_statics("$r = &$c::$arr; $r[] = 5; echo json_encode(A::$arr), \"\\n\"; function bump(&$v) { $v++; } $c::$p = 100; bump($c::$p); echo A::$p, \"\\n\"; foreach ($c::$arr as &$v) { $v = 9; } unset($v); echo json_encode(A::$arr), \"\\n\";"),
        "[1,5]\n101\n[9,9]\n"
    );
}

/// Element operations on a static array property reached through a run-time class.
#[test]
fn test_dynamic_class_static_property_array_elements() {
    assert_eq!(
        run_statics("$c::$arr[] = 2; $c::$arr['k'] = 3; unset($c::$arr['k']); echo json_encode(A::$arr), \"\\n\";"),
        "[1,2]\n"
    );
}

/// Protected and private statics are reachable through `$c::` from inside the class.
#[test]
fn test_dynamic_class_static_property_inside_class_scope() {
    assert_eq!(run_statics("echo A::t('A'), \"\\n\";"), "xpv\n");
}

/// php's `Error` messages for undeclared, inaccessible and missing-class receivers.
#[test]
fn test_dynamic_class_static_property_errors() {
    assert_eq!(
        run_statics("$n = $argc > 0 ? 'Nope' : 'A'; try { echo $c::$zz; } catch (Error $e) { echo $e->getMessage(), \"\\n\"; } try { echo $c::$prot; } catch (Error $e) { echo $e->getMessage(), \"\\n\"; } try { echo $n::$p; } catch (Error $e) { echo $e->getMessage(), \"\\n\"; } try { $n::$p = 1; } catch (Error $e) { echo $e->getMessage(), \"\\n\"; }"),
        "Access to undeclared static property A::$zz\nCannot access protected property A::$prot\nClass \"Nope\" not found\nClass \"Nope\" not found\n"
    );
}

/// An object receiver (inherited and own statics), and `instanceof` with a class-string or
/// object target, which no longer asks for the pcre2 package.
#[test]
fn test_dynamic_class_object_receiver_and_instanceof() {
    assert_eq!(
        run_statics("$o = new B; echo $o::$p, $o::$q, \"\\n\"; $o::$q = 7; echo B::$q, \"\\n\"; var_dump($o instanceof $c, $o instanceof $d, $o instanceof $o);"),
        "12\n7\nbool(true)\nbool(false)\nbool(true)\n"
    );
}

const DYN_PER_PROPERTY: &str = r#"<?php
class A { public static $p = 1; public static int $n = 2; public static $arr = [1];
    public static function t($c) { return $c::$p; } }
class B extends A { public static $q = 2; }
class C { public static $p = 'c'; }
$c = $argc > 0 ? 'A' : 'B';
"#;

/// Compiles the per-property fixture followed by `body` and returns stdout.
fn run_per_property(body: &str) -> String {
    compile_and_run(&format!("{DYN_PER_PROPERTY}{body}"))
}

/// A reference taken through a run-time class stores any type into the untyped slot (`php -n`).
#[test]
fn test_dynamic_class_static_property_cross_type_reference() {
    assert_eq!(
        run_per_property("$r = &$c::$p; $r = 'str'; var_dump(A::$p); $r = [1, 2]; echo count(A::$p), \"\\n\";"),
        "string(3) \"str\"\n2\n"
    );
}

/// The strings `self`, `static` and `parent` are class names like any other, so php does not
/// resolve them (`php -n`: `Class "self" not found`).
#[test]
fn test_dynamic_class_static_property_scope_keyword_strings() {
    assert_eq!(
        run_per_property("foreach (['self', 'static', 'parent'] as $s) { try { echo $s::$p; } catch (Error $e) { echo $e->getMessage(), \"|\"; } } try { echo A::t('self'); } catch (Error $e) { echo $e->getMessage(), \"|\"; }"),
        "Class \"self\" not found|Class \"static\" not found|Class \"parent\" not found|Class \"self\" not found|"
    );
}

/// A declared-typed static coerces a convertible value through a run-time class (`php -n`).
#[test]
fn test_dynamic_class_static_property_typed_coercion() {
    assert_eq!(
        run_per_property("$c::$n = '7'; var_dump(A::$n); $c::$n = 4.0; var_dump(A::$n); $c::$n++; echo A::$n, \"\\n\";"),
        "int(7)\nint(4)\n5\n"
    );
}

/// php throws TypeError for a non-numeric string stored into a declared `int` static through a
/// run-time class, and coerces a numeric one (`php -n`). The static store runs the instance-property
/// weak-mode guard (`objects::emit_static_slot_weak_guard`).
#[test]
fn test_dynamic_class_static_property_typed_type_error() {
    assert_eq!(
        run_per_property("try { $c::$n = 'zz'; } catch (TypeError $e) { echo $e->getMessage(), \"\\n\"; } var_dump(A::$n);"),
        "Cannot assign string to property A::$n of type int\nint(2)\n"
    );
}

/// The same store by name, from a value only known as a boxed `mixed`: coerces `'7'`, refuses
/// `'zz'` and `null`, and leaves the slot intact on a refusal (`php -n`).
#[test]
fn test_static_property_typed_store_from_mixed_value_by_name() {
    assert_eq!(
        run_per_property("$s = $argc > 0 ? '7' : 1; A::$n = $s; var_dump(A::$n); $z = $argc > 0 ? 'zz' : 1; try { A::$n = $z; } catch (TypeError $e) { echo $e->getMessage(), \"\\n\"; } $u = $argc > 0 ? null : 1; try { A::$n = $u; } catch (TypeError $e) { echo $e->getMessage(), \"\\n\"; } $f = $argc > 0 ? 2.0 : 1; A::$n = $f; var_dump(A::$n);"),
        "int(7)\nCannot assign string to property A::$n of type int\nCannot assign null to property A::$n of type int\nint(2)\n"
    );
}

/// The receiver and the value are evaluated before the lookup throws, except that a missing
/// class is diagnosed before the value (`php -n`).
#[test]
fn test_dynamic_class_static_property_side_effect_order_when_lookup_throws() {
    assert_eq!(
        run_per_property("$t = []; function f($m) { global $t; $t[] = $m; return 'A'; } try { f('r')::$zz = f('v'); } catch (Error $e) { echo $e->getMessage(), json_encode($t), \"|\"; } $t = []; $nf = 'Nope'; try { $nf::$p = f('val'); } catch (Error $e) { echo $e->getMessage(), json_encode($t), \"|\"; } $t = []; try { echo $nf::$p; } catch (Error $e) { echo $e->getMessage(), json_encode($t), \"|\"; }"),
        "Access to undeclared static property A::$zz[\"r\",\"v\"]|Class \"Nope\" not found[]|Class \"Nope\" not found[]|"
    );
}

/// Element writes, and a static passed to a by-reference parameter of a function and of a method.
#[test]
fn test_dynamic_class_static_property_elements_and_by_reference_arguments() {
    assert_eq!(
        run_per_property("$c::$arr[] = 5; $c::$arr['k'] = 6; echo json_encode(A::$arr), \"\\n\"; function bump(&$x) { $x++; } A::$p = 10; bump($c::$p); echo A::$p, \"\\n\"; class H { function bm(&$x) { $x .= 'm'; } } (new H)->bm($c::$p); echo A::$p, \"\\n\";"),
        "{\"0\":1,\"1\":5,\"k\":6}\n11\n11m\n"
    );
}

/// Emits the EIR of `source` and returns its `main` function body.
fn main_eir(source: &str) -> String {
    let dir = make_cli_test_dir("elephc_dyn_static_size");
    let path = dir.join("main.php");
    std::fs::write(&path, source).expect("write size fixture");
    let output = elephc_cli_command(&dir).arg("--emit-ir").arg(&path).output().expect("emit EIR");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    std::fs::remove_dir_all(dir).expect("remove size fixture");
    let ir = String::from_utf8(output.stdout).expect("EIR is UTF-8");
    ir.split("\n  function {main}(")
        .nth(1)
        .expect("EIR has a main function")
        .split("\n  function ")
        .next()
        .expect("main body")
        .to_string()
}

/// The cost of a site must not grow with the number of classes declaring the property: the EIR
/// of `$c::$p = 1` in main is the same size with 2 and with 20 declaring classes.
#[test]
fn test_dynamic_class_static_property_site_size_is_independent_of_class_count() {
    // The lines the site adds to main: the program with it minus the same program without it,
    // so the per-class declaration code in main cancels out; `nop` markers (one pair per class
    // declaration statement) are not instructions and are not counted.
    let site_lines = |classes: usize| -> usize {
        let build = |site: &str| {
            let mut source = String::from("<?php\n");
            for index in 0..classes {
                source.push_str(&format!("class K{index} {{ public static $p = {index}; }}\n"));
            }
            source.push_str("$c = $argc > 0 ? 'K0' : 'K1';\n");
            source.push_str(site);
            main_eir(&source).lines().filter(|line| !line.trim_start().starts_with("nop ")).count()
        };
        build("$c::$p = 1;\n") - build("")
    };
    let (few, many) = (site_lines(2), site_lines(20));
    assert!(few > 0, "the site adds nothing to main: the measurement is broken");
    assert_eq!(few, many);
}

/// By-reference builtins and functions fed a typed static through a run-time class write back
/// through the typed guard, and a refused value throws php's typed-reference TypeError, as do
/// element writes and `=&` on a typed array static (expected from `php -n`).
#[test]
fn test_dynamic_class_typed_static_by_reference_arguments() {
    let out = compile_and_run(
        r#"<?php
class T { public static int $n = 1; public static array $sa = [3, 1, 2]; }
function bump(&$x) { $x++; }
function setz(&$x) { $x = 'zz'; }
$c = $argc > 0 ? 'T' : 'U';
sort($c::$sa); echo json_encode(T::$sa), "\n";
rsort($c::$sa); echo json_encode(T::$sa), "\n";
bump($c::$n); bump($c::$n); echo T::$n, "\n";
try { setz($c::$n); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump(T::$n);
$c::$sa[] = 9; $c::$sa['k'] = 8; echo json_encode(T::$sa), "\n";
$r = &$c::$sa; $r[] = 5; echo json_encode(T::$sa), "\n";
"#,
    );
    assert_eq!(
        out,
        "[1,2,3]\n[3,2,1]\n3\nCannot assign string to reference held by property T::$n of type int\nint(3)\n{\"0\":3,\"1\":2,\"2\":1,\"3\":9,\"k\":8}\n{\"0\":3,\"1\":2,\"2\":1,\"3\":9,\"k\":8,\"4\":5}\n"
    );
}

/// A by-reference method parameter widens the static passed through a receiver whose class is
/// named, not through any other class's method of the same name (expected from `php -n`).
#[test]
fn test_dynamic_class_static_by_reference_method_matches_receiver_class() {
    let out = compile_and_run(
        r#"<?php
class H { function bm(&$x) { $x .= 'm'; } }
class G { function bm($x) { return $x; } }
class A { public static $p = 'a'; }
$c = $argc > 0 ? 'A' : 'B';
(new H)->bm($c::$p); echo A::$p, "\n";
echo (new G)->bm($c::$p), "\n";
"#,
    );
    assert_eq!(out, "am\nam\n");
}

/// A reference to a typed static property, taken through a run-time class, carries the property's
/// type: a numeric string is coerced to the int and a non-numeric one throws php's typed-reference
/// TypeError (expected from `php -n`; this segfaulted before).
#[test]
fn test_dynamic_class_typed_static_reference_write_is_judged() {
    let out = compile_and_run(
        r#"<?php
class C { public static int $n = 1; }
function f(string $c) {
  $r = &$c::$n; $r = '12'; var_dump(C::$n);
  try { $r = 'zz'; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
  var_dump(C::$n);
}
f($argc > 0 ? 'C' : 'D');
"#,
    );
    assert_eq!(
        out,
        "int(12)\nCannot assign string to reference held by property C::$n of type int\nint(12)\n"
    );
}

/// The named form `$t = &T::$n` over a typed static slot coerces and throws like php instead of
/// being refused at compile time (expected from `php -n`).
#[test]
fn test_named_typed_static_reference_write_is_judged() {
    let out = compile_and_run(
        r#"<?php
class T { public static int $n = 1; }
$t = &T::$n; $t = '7'; var_dump(T::$n);
try { $t = 'zz'; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump(T::$n);
"#,
    );
    assert_eq!(
        out,
        "int(7)\nCannot assign string to reference held by property T::$n of type int\nint(7)\n"
    );
}

/// Array statics reached through a run-time class keep element writes through `=&`, `foreach (&)`
/// and direct pushes, and an instance property reference is judged by its own typed cell
/// (expected from `php -n`).
#[test]
fn test_dynamic_class_array_static_and_instance_typed_references() {
    let out = compile_and_run(
        r#"<?php
class A { public static array $sa = [1]; public static $u = [1]; }
class D { public static array $sa = [5]; }
class O { public int $p = 1; }
function f($c) { $r = &$c::$sa; $r[] = 9; echo count($c::$sa), "\n"; foreach ($c::$sa as &$v) { $v++; } unset($v); echo json_encode($c::$sa), "\n"; $c::$sa[] = 3; echo json_encode($c::$sa), "\n"; }
f($argc > 0 ? 'A' : 'D'); f($argc > 0 ? 'D' : 'A');
$o = new O; $r = &$o->p; $r = '5'; var_dump($o->p);
try { $r = 'zz'; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump($o->p);
"#,
    );
    assert_eq!(
        out,
        "2\n[2,10]\n[2,10,3]\n2\n[6,10]\n[6,10,3]\nint(5)\nCannot assign string to reference held by property O::$p of type int\nint(5)\n"
    );
}

/// A weak-mode write through a reference coerces to the property's declared type whether the slot
/// is stored raw or boxed by a heterogeneous reference population (int from '7', float from 9,
/// string from 5, bool from 1), for static and instance properties alike (expected from `php -n`).
#[test]
fn test_typed_reference_writes_coerce_weakly_for_static_and_instance_properties() {
    let out = compile_and_run(
        r#"<?php
class A { public static int $n = 1; public static float $f = 1.5; public static string $s = 'a'; public static bool $b = false; }
class B { public static $n = 5; public static $f = 5; public static $s = 5; public static $b = 5; }
function w($c) {
  $r = &$c::$n; $r = '7'; var_dump($c::$n);
  $r = &$c::$f; $r = 9; var_dump($c::$f);
  $r = &$c::$s; $r = 5; var_dump($c::$s);
  $r = &$c::$b; $r = 1; var_dump($c::$b);
}
w($argc > 0 ? 'A' : 'B'); w($argc > 0 ? 'B' : 'A');
class O { public int $i = 1; public float $f = 1.5; public string $s = 'a'; public bool $b = false; }
function o(O $o) { $r = &$o->i; $r = '7'; var_dump($o->i); }
function o2(O $o) { $r = &$o->f; $r = 9; var_dump($o->f); }
function o3(O $o) { $r = &$o->s; $r = 5; var_dump($o->s); }
function o4(O $o) { $r = &$o->b; $r = 1; var_dump($o->b); }
$x = new O; o($x); o2($x); o3($x); o4($x);
"#,
    );
    assert_eq!(
        out,
        "int(7)\nfloat(9)\nstring(1) \"5\"\nbool(true)\nstring(1) \"7\"\nint(9)\nint(5)\nint(1)\nint(7)\nfloat(9)\nstring(1) \"5\"\nbool(true)\n"
    );
}

/// Under `declare(strict_types=1)` a write through a reference to a typed property (static through
/// a run-time class, or instance) is judged without weak coercion: only the exact type and the
/// int-to-float widening pass, everything else raises php's reference TypeError (expected from
/// `php -n`).
#[test]
fn test_strict_types_reference_writes_to_typed_properties_throw() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
class A { public static int $n = 1; public static float $f = 1.5; public static string $s = "a"; public static bool $b = false; }
class B { public static $n = 5; public static $f = 5; public static $s = 5; public static $b = 5; }
class O { public int $i = 1; public float $f = 1.5; public string $s = "a"; public bool $b = false; }
function w($c) {
  $r = &$c::$n;
  try { $r = '7'; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
  try { $r = 1.5; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
  $r = 8; var_dump($c::$n);
  $r = &$c::$f; $r = 9; var_dump($c::$f);
  try { $r = '9'; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
  $r = &$c::$s;
  try { $r = 5; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
  $r = 'ok'; var_dump($c::$s);
  $r = &$c::$b;
  try { $r = 1; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
  $r = true; var_dump($c::$b);
}
w($argc > 0 ? 'A' : 'B');
$o = new O;
$q = &$o->i;
try { $q = '7'; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { $q = 2.0; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$q = 3; var_dump($o->i);
$q = &$o->f; $q = 4; var_dump($o->f);
try { $q = '4'; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$q = &$o->s;
try { $q = 5; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$q = &$o->b;
try { $q = 1; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump($o->i, $o->f, $o->s, $o->b);
"#,
    );
    assert_eq!(
        out,
        "Cannot assign string to reference held by property A::$n of type int\nCannot assign float to reference held by property A::$n of type int\nint(8)\nfloat(9)\nCannot assign string to reference held by property A::$f of type float\nCannot assign int to reference held by property A::$s of type string\nstring(2) \"ok\"\nCannot assign int to reference held by property A::$b of type bool\nbool(true)\nCannot assign string to reference held by property O::$i of type int\nCannot assign float to reference held by property O::$i of type int\nint(3)\nfloat(4)\nCannot assign string to reference held by property O::$f of type float\nCannot assign int to reference held by property O::$s of type string\nCannot assign int to reference held by property O::$b of type bool\nint(3)\nfloat(4)\nstring(1) \"a\"\nbool(false)\n"
    );
}

/// A reference to a property of an untyped receiver keeps the declared type of whichever class the
/// receiver turns out to be: the write is coerced weakly (int<-'7', float<-9, string<-5, bool<-1)
/// or refused with php's reference TypeError, while a class declaring the property untyped keeps
/// the value as written (expected from `php -n`).
#[test]
fn test_reference_to_property_of_untyped_receiver_keeps_the_declared_type() {
    let out = compile_and_run(
        r#"<?php
class A { public int $i = 1; public float $f = 1.5; public string $s = "a"; public bool $b = false; }
class B { public $i = 1; public $f = 1; public $s = 1; public $b = 1; }
function o($o) {
  $r = &$o->i; $r = '7';
  $r = &$o->f; $r = 9;
  $r = &$o->s; $r = 5;
  $r = &$o->b; $r = 1;
  var_dump($o->i, $o->f, $o->s, $o->b);
}
o(new A);
o($argc > 0 ? new B : new A);
function p($o) { $r = &$o->i; try { $r = [1]; } catch (TypeError $e) { echo $e->getMessage(), "\n"; } try { $r = 'zz'; } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
p(new A);
"#,
    );
    assert_eq!(
        out,
        "int(7)\nfloat(9)\nstring(1) \"5\"\nbool(true)\nstring(1) \"7\"\nint(9)\nint(5)\nint(1)\nCannot assign array to reference held by property A::$i of type int\nCannot assign string to reference held by property A::$i of type int\n"
    );
}

/// One local rebound to references of differently typed properties (int, float, string) used to
/// segfault: the alias kept the first cell's slot representation and read the float cell's bits as
/// a box. Each rebinding now moves the name to a slot of the new cell's representation (expected
/// from `php -n`).
#[test]
fn test_one_local_rebound_to_references_of_differently_typed_properties() {
    let out = compile_and_run(
        r#"<?php
class O { public int $i = 1; public float $f = 1.5; public string $s = "a"; }
function g(O $o, $c) {
  if ($c) { $r = &$o->i; } else { $r = &$o->f; }
  $r = 9;
  var_dump($o->i, $o->f);
}
$o = new O;
$r = &$o->i; $r = 7; var_dump($r);
$r = &$o->f; var_dump($r); $r = 9.5; var_dump($r);
$r = &$o->s; $r = 'zz'; var_dump($r);
for ($k = 0; $k < 2; $k++) { $r = &$o->i; $r = $r + 1; $r = &$o->f; $r = $r * 2; }
var_dump($o->i, $o->f, $o->s);
g(new O, $argc > 5);
g(new O, $argc > 0);
"#,
    );
    assert_eq!(
        out,
        "int(7)\nfloat(1.5)\nfloat(9.5)\nstring(2) \"zz\"\nint(9)\nfloat(38)\nstring(2) \"zz\"\nint(1)\nfloat(9)\nint(9)\nfloat(1.5)\n"
    );
}

/// A reference function over classes whose declarations disagree (int, untyped, float) returns the
/// real slot of each: writes through `=&` land, the type constraint of a boxed typed static still
/// throws php's reference TypeError, and a direct store keeps coercing to the declared type
/// (expected from `php -n`).
#[test]
fn test_dynamic_class_heterogeneous_static_references_write_through() {
    let out = compile_and_run(
        r#"<?php
class A { public static int $n = 1; }
class B { public static $n = 5; }
class E { public static float $n = 1.5; }
function w($c) { $r = &$c::$n; $r = 9; }
function w2($c) { foreach ([1] as $_) { $r = &$c::$n; $r = $r + 1; } }
function g($c) { $r = &$c::$n; try { $r = [1]; } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
w($argc > 0 ? 'A' : 'B'); w($argc > 0 ? 'B' : 'A'); w($argc > 0 ? 'E' : 'A');
echo A::$n, B::$n, E::$n, "\n";
w2($argc > 0 ? 'A' : 'B'); w2($argc > 0 ? 'B' : 'A'); w2($argc > 0 ? 'E' : 'A');
echo A::$n, B::$n, E::$n, "\n";
g($argc > 0 ? 'A' : 'B'); g($argc > 0 ? 'E' : 'A');
echo A::$n, "\n";
$m = json_decode('"zz"');
try { A::$n = $m; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$m = json_decode('"31"'); A::$n = $m; var_dump(A::$n);
$m = json_decode('7'); E::$n = $m; var_dump(E::$n);
$s = 'A'; var_dump($s::$n + 1);
"#,
    );
    assert_eq!(
        out,
        "999\n101010\nCannot assign array to reference held by property A::$n of type int\nCannot assign array to reference held by property E::$n of type float\n10\nCannot assign string to property A::$n of type int\nint(31)\nfloat(7)\nint(32)\n"
    );
}
