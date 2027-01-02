//! Purpose:
//! Diagnostics for override and interface shapes that only look like optional-parameter
//! widening: PHP rejects each of them, and so must elephc.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Appending trailing optional parameters and making a required parameter optional are
//!   accepted (see the codegen suite `oop/optional_parameter_widening.rs`); an inherited
//!   optional parameter must stay optional.
//! - Static overrides and appended variadics stay rejected: elephc does not bridge them yet.

use super::*;

/// Removing an inherited parameter is still an incompatible override.
#[test]
fn test_error_widening_override_cannot_remove_a_parameter() {
    expect_error(
        "<?php class P { public function f($a, $b) {} } class C extends P { public function f($a) {} }",
        "Cannot change parameter count when overriding method: C::f",
    );
}

/// Appending a REQUIRED parameter is not a widening: a caller through the parent omits it.
#[test]
fn test_error_widening_override_cannot_append_a_required_parameter() {
    expect_error(
        "<?php class P { public function f($a) {} } class C extends P { public function f($a, $b) {} }",
        "Cannot change parameter count when overriding method: C::f",
    );
}

/// Making an inherited optional parameter required is rejected even with an appended tail.
#[test]
fn test_error_widening_override_cannot_make_an_optional_parameter_required() {
    expect_error(
        "<?php class P { public function f($a = 1) {} } class C extends P { public function f($a, $b = 2) {} }",
        "Cannot change optional parameter layout when overriding method: C::f",
    );
}

/// Changing an inherited parameter's by-reference mode is rejected in both directions.
#[test]
fn test_error_widening_override_cannot_change_by_reference_mode() {
    expect_error(
        "<?php class P { public function f($a) {} } class C extends P { public function f(&$a, $b = 1) {} }",
        "Cannot change pass-by-reference parameters when overriding method: C::f",
    );
    expect_error(
        "<?php class P { public function f(&$a) {} } class C extends P { public function f($a, $b = 1) {} }",
        "Cannot change pass-by-reference parameters when overriding method: C::f",
    );
}

/// The appended tail does not relax the inherited parameters' type checks.
#[test]
fn test_error_widening_override_cannot_narrow_an_inherited_untyped_parameter() {
    expect_error(
        "<?php class P { public function f($a) {} } class C extends P { public function f(int $a, $b = 1) {} }",
        "Cannot narrow untyped parameter $a when overriding method: C::f",
    );
}

/// Interface implementations and redeclarations follow the same rules.
#[test]
fn test_error_widening_interface_shapes_stay_strict() {
    expect_error(
        "<?php interface I { public function f($a); } class C implements I { public function f($a, $b) {} }",
        "Cannot change parameter count when implementing interface method: C::f",
    );
    expect_error(
        "<?php interface I { public function f($a); } interface J extends I { public function f(&$a, $b = 2); }",
        "Cannot change pass-by-reference parameters when redeclaring interface method: J::f",
    );
}

/// PHP checks a later interface parent against the earlier one, so the narrower parent may not
/// come first (`K extends I, J` where `J` widens `I::f`), nor may a parent drop a parameter.
#[test]
fn test_error_widening_combined_interface_parent_order() {
    expect_error(
        "<?php interface I { public function f(); } interface J extends I { public function f($x = 1); } interface K extends I, J {}",
        "Cannot change parameter count when combining interface parent method: K::f",
    );
    expect_error(
        "<?php interface I { public function f(); } interface J { public function f($x); } interface K extends J, I {}",
        "Cannot change parameter count when combining interface parent method: K::f",
    );
}

/// A narrow caller fills its own omitted defaults before the adapter forwards them, so a
/// widened body using `func_num_args()` behind an optional inherited prefix would count those
/// defaults as passed; it keeps the exact-shape `func_args` diagnostic instead.
#[test]
fn test_error_widening_counting_override_behind_optional_prefix() {
    expect_error(
        "<?php class P { public function f($a = 1) {} } class C extends P { public function f($a = 1, $b = 2) { return func_num_args(); } }",
        "func_num_args()/func_get_args()/func_get_arg() are not supported in C::f when overriding method",
    );
    expect_error(
        "<?php interface I { public function f($a = 1); } class C implements I { public function f($a = 1, $b = 2) { return func_num_args(); } }",
        "func_num_args()/func_get_args()/func_get_arg() are not supported in C::f when implementing interface method",
    );
}

/// Static overrides keep their exact shape: late static binding has no adapter slot yet.
#[test]
fn test_error_widening_static_override_is_not_supported() {
    expect_error(
        "<?php class P { public static function f($a) {} } class C extends P { public static function f($a, $b = 1) {} }",
        "Cannot change parameter count when overriding static method: C::f",
    );
}

/// An optional parameter may not become required, in every place a signature is compared.
#[test]
fn test_error_optional_parameter_cannot_become_required() {
    expect_error(
        "<?php class P { public function f($a = 1) {} } class C extends P { public function f($a) {} }",
        "Cannot change optional parameter layout when overriding method: C::f",
    );
    expect_error(
        "<?php class P { public static function f(int $a = 1) {} } class C extends P { public static function f(int $a) {} }",
        "Cannot change optional parameter layout when overriding static method: C::f",
    );
    expect_error(
        "<?php interface I { public function f(int $a = 1); } class C implements I { public function f(int $a) {} }",
        "Cannot change optional parameter layout when implementing interface method: C::f",
    );
    expect_error(
        "<?php interface I { public function f(int $a = 1); } interface J extends I { public function f(int $a); }",
        "Cannot change optional parameter layout when redeclaring interface method: J::f",
    );
    expect_error(
        "<?php interface I { public function f(int $a); } interface J { public function f(int $a = 1); } interface K extends I, J {}",
        "Cannot change optional parameter layout when combining interface parent method: K::f",
    );
}

/// Gaining one default does not excuse losing another.
#[test]
fn test_error_mixed_optional_changes_are_rejected() {
    expect_error(
        "<?php class P { public function f($a, $b = 1) {} } class C extends P { public function f($a = 1, $b) {} }",
        "Cannot change optional parameter layout when overriding method: C::f",
    );
}

/// A newly optional scalar must still accept the parameter type it replaces.
#[test]
fn test_error_newly_optional_parameter_cannot_narrow_its_type() {
    expect_error(
        "<?php class P { public function f(string $a) {} } class C extends P { public function f(int $a = 3) {} }",
        "Cannot narrow parameter $a from string to int when overriding method: C::f",
    );
    expect_error(
        "<?php interface I { public function f(?int $a); } class C implements I { public function f(int $a = 3) {} }",
        "Cannot narrow parameter $a from int|null to int when implementing interface method: C::f",
    );
}

/// The same holds for a union, whose boxed storage alone would look compatible.
#[test]
fn test_error_newly_optional_union_cannot_narrow_its_type() {
    for (parent, child) in [
        ("mixed", "int|string $a = 3"), ("int|string|null", "int|string $a = 3"),
        ("array", "?string $a = null"), ("mixed", "?int $a = null"),
    ] {
        expect_error(
            &format!("<?php class P {{ public function f({parent} $a) {{}} }} class C extends P {{ public function f({child}) {{}} }}"),
            "Cannot narrow parameter $a from",
        );
    }
}

/// A static method has no adapter, so a newly optional parameter must keep its storage.
#[test]
fn test_error_static_optional_parameter_cannot_change_storage() {
    expect_error(
        "<?php class P { public static function f(int $a) {} } class C extends P { public static function f(?int $a = null) {} }",
        "Cannot change optional parameter layout when overriding static method: C::f",
    );
}

/// A newly optional `iterable` may not narrow to `array`, nor `object` to a concrete class:
/// PHP refuses both declarations (issue #3293).
#[test]
fn test_error_newly_optional_parameter_cannot_narrow_iterable_or_object() {
    expect_error(
        "<?php interface I { public function f(iterable $a): int; } class C implements I { public function f(array $a = []): int { return 0; } }",
        "Cannot narrow parameter $a from",
    );
    expect_error(
        "<?php interface I { public function f(object $a): int; } class C implements I { public function f(stdClass $a = new stdClass): int { return 0; } }",
        "Cannot narrow parameter $a from",
    );
}

/// Keeping the declared type, widening `array` to `iterable`, or spelling `iterable` as
/// `array|Traversable` on a newly optional parameter stays accepted.
#[test]
fn test_newly_optional_parameter_keeps_iterable_and_object_shapes() {
    expect_no_error(
        "<?php interface I { public function f(iterable $a): int; } class C implements I { public function f(iterable $a = []): int { return 0; } }",
    );
    expect_no_error(
        "<?php interface I { public function f(array $a): int; } class C implements I { public function f(iterable $a = []): int { return 0; } }",
    );
    expect_no_error(
        "<?php interface I { public function f(iterable $a): int; } class C implements I { public function f(array|Traversable $a = []): int { return 0; } }",
    );
    expect_no_error(
        "<?php interface I { public function f(object $a): int; } class C implements I { public function f(object $a = new stdClass): int { return 0; } }",
    );
}
