//! Purpose:
//! Regression tests for a by-reference function returning a static property: the caller must
//! alias the static slot, not a copy of it.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected output was taken from `php -n`.
//! - A function returning static slots of two classes with different inferred types (declared
//!   result Mixed) still gets a copy: sharing needs untyped statics stored as boxed Mixed
//!   slots, which is the next step.

use super::*;

/// `$r = &f()` over `return A::$p` writes through to the static property.
#[test]
fn test_by_ref_function_returning_static_property_aliases_the_slot() {
    let out = compile_and_run(
        "<?php class A { public static $p = 1; }\n\
         function &sp() { return A::$p; }\n\
         $r = &sp(); $r = 5; echo A::$p, \"\\n\";",
    );
    assert_eq!(out, "5\n");
}

/// A by-reference argument fed by such a function mutates the slot, with no notice.
#[test]
fn test_by_ref_function_returning_static_property_feeds_by_ref_argument() {
    let out = compile_and_run(
        "<?php class A { public static $p = 1; }\n\
         function &sp() { return A::$p; }\n\
         function bump(&$x) { $x++; }\n\
         bump(sp()); bump(sp()); echo A::$p, \"\\n\";",
    );
    assert_eq!(out, "3\n");
}

/// `f(g($z))` with `g` returning its by-reference parameter writes through to `$z`, with no notice.
#[test]
fn test_by_ref_call_result_passed_to_by_ref_parameter_aliases_storage() {
    let out = compile_and_run(
        "<?php function &g(&$v) { return $v; }\n\
         function bump(&$x) { $x++; }\n\
         $z = 1; bump(g($z)); bump(g($z)); echo $z, \"\\n\";\n\
         $m = $argc > 5 ? 'a' : 1; bump(g($m)); echo $m, \"\\n\";",
    );
    assert_eq!(out, "3\n2\n");
}

/// A by-reference method returning `self::$items` lets the caller append to the static array.
#[test]
fn test_by_ref_method_returning_static_array_aliases_the_slot() {
    let out = compile_and_run(
        "<?php class Reg { public static $items = [1];\n\
         public static function &all() { return self::$items; } }\n\
         $a = &Reg::all(); $a[] = 2; echo count(Reg::$items), \"\\n\";",
    );
    assert_eq!(out, "2\n");
}

/// A reference to an untyped static property accepts a store of another type, like php.
#[test]
fn test_reference_to_untyped_static_accepts_another_type() {
    let out = compile_and_run(
        "<?php class A { public static $p = 1; }\n\
         $r = &A::$p; $r = 'x'; var_dump(A::$p);\n\
         $r = [1]; echo count(A::$p), \"\\n\";",
    );
    assert_eq!(out, "string(1) \"x\"\n1\n");
}

/// An untyped static passed to a by-reference parameter takes a value of another type.
#[test]
fn test_untyped_static_passed_by_reference_takes_another_type() {
    let out = compile_and_run(
        "<?php class A { public static $p = 1; }\n\
         function f(&$x) { $x = [1, 2]; }\n\
         f(A::$p); echo count(A::$p), \"\\n\";",
    );
    assert_eq!(out, "2\n");
}

/// The `$n = &static::$names; $n[$k] = $v;` pattern (psysh's `ConsoleTput`) and string and int
/// defaults updated through references.
#[test]
fn test_reference_to_late_static_array_and_scalar_defaults() {
    let out = compile_and_run(
        "<?php class Tput { protected static $names = [];\n\
         public static function add($k, $v) { $n = &static::$names; $n[$k] = $v; return count(static::$names); } }\n\
         echo Tput::add('a', 1), Tput::add('b', 'x'), \"\\n\";\n\
         class B { public static $q = 'str'; public static $r = 3; }\n\
         $x = &B::$q; $x .= '!'; $y = &B::$r; $y += 4; echo B::$q, B::$r, \"\\n\";",
    );
    assert_eq!(out, "12\nstr!7\n");
}

/// One by-reference function returning the slots of two classes whose defaults have different
/// types writes through to the slot it returned.
#[test]
fn test_by_ref_function_returning_untyped_statics_of_two_types() {
    let out = compile_and_run(
        "<?php class A { public static $p = 1; } class C { public static $p = 'c'; }\n\
         function &sp($c) { if ($c === 'A') return A::$p; return C::$p; }\n\
         $r = &sp('A'); $r = 5; echo A::$p, C::$p, \"\\n\";\n\
         $s = &sp('C'); $s = 'z'; echo A::$p, C::$p, \"\\n\";",
    );
    assert_eq!(out, "5c\n5z\n");
}
