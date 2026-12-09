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
///
/// `instanceof $c` is not covered here: a program using it currently asks for the managed pcre2
/// package (reported separately), which this suite cannot assume.
#[test]
fn test_dynamic_class_class_name() {
    assert_eq!(run_dyn("$o = new B; echo $o::class, \"\\n\";"), "B\n");
}
