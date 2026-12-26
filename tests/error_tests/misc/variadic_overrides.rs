//! Purpose:
//! Diagnostics for overrides and interface methods that change an inherited variadic parameter
//! in more than its name.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Renaming the collector and widening its element type are accepted (see the codegen suite
//!   `oop/renamed_variadics.rs`); PHP rejects every shape here.

use super::*;

/// Replacing a variadic by a regular parameter, or dropping it, changes the shape.
#[test]
fn test_error_override_cannot_drop_variadic() {
    expect_error(
        "<?php class M { function m(int ...$r) {} } class M2 extends M { function m(int $q) {} }",
        "Cannot change variadic parameter shape when overriding method: M2::m",
    );
    expect_error(
        "<?php interface I { function m(int ...$r); } class C implements I { function m(int $q = 1) {} }",
        "when implementing interface method: C::m",
    );
    expect_error(
        "<?php class M { function m(int ...$r) {} } class M2 extends M { function m() {} }",
        "Cannot change parameter count when overriding method: M2::m",
    );
}

/// A renamed collector must keep the inherited by-reference mode.
#[test]
fn test_error_override_cannot_change_variadic_reference_mode() {
    expect_error(
        "<?php class M { function m(int ...$r) {} } class M2 extends M { function m(int &...$q) {} }",
        "Cannot change pass-by-reference parameters when overriding method: M2::m",
    );
}

/// An override's element type must accept every inherited element, whatever the collector's name.
#[test]
fn test_error_override_cannot_narrow_variadic_element() {
    for (parent, child) in [
        ("int ...$r", "string ...$q"),
        ("int ...$r", "string ...$r"),
        ("?int ...$r", "int ...$q"),
        ("mixed ...$r", "int ...$q"),
        ("int &...$r", "string &...$q"),
        ("M ...$r", "M2 ...$q"),
        ("callable ...$r", "Closure ...$q"),
        ("object ...$r", "Closure ...$r"),
        ("callable ...$r", "object ...$r"),
        ("Closure ...$r", "M ...$r"),
    ] {
        expect_error(
            &format!(
                "<?php class M {{ function m({parent}) {{}} }} class M2 extends M {{ function m({child}) {{}} }}"
            ),
            "Cannot change variadic parameter shape when overriding method: M2::m",
        );
    }
    expect_error(
        "<?php class M { function m(...$r) {} } class M2 extends M { function m(int ...$q) {} }",
        "Cannot narrow untyped parameter $q when overriding method: M2::m",
    );
    expect_error(
        "<?php class M { static function m(int ...$r) {} } class M2 extends M { static function m(string ...$q) {} }",
        "Cannot change variadic parameter shape when overriding static method: M2::m",
    );
}

/// Implementations (direct, inherited or from a trait) and interface redeclarations follow the
/// same element rule.
#[test]
fn test_error_interface_variadic_element_cannot_narrow() {
    for tail in [
        "class C implements I { function m(string ...$q) {} }",
        "class B { function m(string ...$q) {} } class C extends B implements I {}",
        "trait T { function m(string ...$q) {} } class C implements I { use T; }",
    ] {
        expect_error(
            &format!("<?php interface I {{ function m(int ...$r); }} {tail}"),
            "Cannot change variadic parameter shape when implementing interface method: C::m",
        );
    }
    expect_error(
        "<?php interface I { function m(int ...$r); } interface J extends I { function m(string ...$q); }",
        "Cannot change variadic parameter shape when redeclaring interface method: J::m",
    );
    expect_error(
        "<?php interface I { function m(int ...$r); } interface J { function m(string ...$q); } interface K extends I, J {}",
        "Cannot change variadic parameter shape when combining interface parent method: K::m",
    );
}
