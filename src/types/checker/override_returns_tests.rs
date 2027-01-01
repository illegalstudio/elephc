//! Purpose:
//! Unit tests for the override-family return types of `override_returns`.
//!
//! Called from:
//! - `cargo test --lib override_returns` through Rust's test harness.
//!
//! Key details:
//! - Fixtures are type-checked from source; assertions read the published signatures.

use crate::types::{CheckResult, PhpType};

/// Type-checks `source` and returns the checker's result.
fn check(source: &str) -> CheckResult {
    let tokens = crate::lexer::tokenize(source).expect("tokenize fixture");
    let program = crate::parser::parse(&tokens).expect("parse fixture");
    crate::types::check(&program).expect("fixture type-checks")
}

/// Returns the published return type of instance method `key` on `class`.
fn method_return(checked: &CheckResult, class: &str, key: &str) -> PhpType {
    checked.classes[class].methods[key].return_type.clone()
}

/// Overrides that agree give an untyped abstract method their type. A function, checked before
/// they are inferred, reads `mixed` and never the body-less method's syntactic `int`.
#[test]
fn agreeing_overrides_type_the_abstract_method() {
    let checked = check(
        "<?php
abstract class B { abstract function v(); }
class D extends B { function v() { return \"d\"; } }
class C extends B { function v() { return \"c\"; } }
function f(B $b) { return $b->v(); }
echo f(new C);
",
    );
    for class in ["B", "C", "D"] {
        assert_eq!(method_return(&checked, class, "v"), PhpType::Str, "{class}::v");
    }
    assert_eq!(checked.functions["f"].return_type, PhpType::Mixed);
}

/// A family whose bodies return only literals of one shape is not a guess, so functions keep
/// reading its unboxed type.
#[test]
fn literal_returns_of_one_shape_stay_typed_in_functions() {
    let checked = check(
        "<?php
class P { function n() { return 1; } }
class Q extends P { function n() { return 2; } }
function f(P $p) { return $p->n(); }
echo f(new Q);
",
    );
    assert_eq!(checked.functions["f"].return_type, PhpType::Int);
}

/// Sibling `return $this` overrides give the abstract method their nearest common class, and
/// unrelated classes give it a plain `object`.
#[test]
fn object_overrides_type_the_abstract_with_their_common_class() {
    let checked = check(
        "<?php
class X {} class Y {}
abstract class B { abstract function bump(); abstract function make(); }
class C extends B { function bump() { return $this; } function make() { return new X; } }
class D extends B { function bump() { return $this; } function make() { return new Y; } }
",
    );
    assert_eq!(method_return(&checked, "B", "bump"), PhpType::Object("B".into()));
    assert_eq!(method_return(&checked, "C", "bump"), PhpType::Object("C".into()));
    assert_eq!(method_return(&checked, "B", "make"), PhpType::Object(String::new()));
}

/// Overrides that share the boxed layout but not a type (`?string` beside `string|int`) give the
/// abstract method `mixed`, not the first override's type.
#[test]
fn boxed_overrides_of_different_types_make_the_abstract_mixed() {
    let checked = check(
        "<?php
abstract class B { abstract function v(); }
class C extends B { function v(): ?string { return null; } }
class D extends B { function v(): string|int { return 5; } }
",
    );
    assert_eq!(method_return(&checked, "B", "v"), PhpType::Mixed);
}

/// Static families widen like instance ones: a declared member keeps its type and is read through
/// the static slot's adapter. Private methods are never a family.
#[test]
fn static_families_widen_around_a_declared_member() {
    let checked = check(
        "<?php
class S0 { static function mk() { return 1; } private static function p() { return 1; } }
class S1 extends S0 { static function mk() { return \"s\"; } private static function p() { return \"s\"; } }
class T0 { static function mk() { return 1; } }
class T1 extends T0 { static function mk(): string { return \"t\"; } }
",
    );
    let returns = |class: &str, key: &str| {
        checked.classes[class].static_methods[key].return_type.clone()
    };
    assert_eq!((returns("S0", "mk"), returns("S1", "mk")), (PhpType::Mixed, PhpType::Mixed));
    assert_eq!((returns("S0", "p"), returns("S1", "p")), (PhpType::Int, PhpType::Str));
    assert_eq!((returns("T0", "mk"), returns("T1", "mk")), (PhpType::Mixed, PhpType::Str));
}

/// An abstract child whose own overrides agree still has the representation of the whole family,
/// because calls through the root reach them too. It keeps a narrower class of the same shape.
#[test]
fn abstract_children_share_the_representation_of_their_family() {
    let checked = check(
        "<?php
class X {} class Y {}
abstract class B { abstract function v(); abstract function make(); }
class C extends B { function v(): string { return \"c\"; } function make() { return new Y; } }
abstract class M extends B {}
class D extends M { function v(): int { return 1; } function make() { return new X; } }
",
    );
    assert_eq!(method_return(&checked, "M", "v"), PhpType::Mixed);
    assert_eq!(method_return(&checked, "M", "make"), PhpType::Object("X".into()));
    assert_eq!(method_return(&checked, "B", "make"), PhpType::Object(String::new()));
}
