//! Purpose:
//! Unit tests for the vtable-slot return unification of `override_returns`.
//!
//! Called from:
//! - `cargo test --lib override_returns` through Rust's test harness.
//!
//! Key details:
//! - Fixtures are type-checked from source; assertions read the published class signatures.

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

/// Overrides that infer `int` and `string` widen the untyped abstract declaration and both
/// bodies to `mixed`; an untyped concrete parent widens the same way.
#[test]
fn diverging_overrides_widen_every_slot_member_to_mixed() {
    let checked = check(
        "<?php
abstract class B { abstract function v(); }
class D extends B { function v() { return \"s\"; } }
class C extends B { function v() { return 42; } }
class P0 { function z() { return 1; } }
class P1 extends P0 { function z() { return \"z\"; } }
class P2 extends P1 {}
",
    );
    for (class, key) in [("B", "v"), ("C", "v"), ("D", "v"), ("P0", "z"), ("P1", "z"), ("P2", "z")] {
        assert_eq!(method_return(&checked, class, key), PhpType::Mixed, "{class}::{key}");
    }
}

/// Overrides that agree give the untyped abstract declaration their type instead of the
/// syntactic `int` placeholder of a body-less method, already for the function bodies the
/// checker walks before method inference.
#[test]
fn agreeing_overrides_type_the_abstract_declaration() {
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
    assert_eq!(checked.functions["f"].return_type, PhpType::Str);
}

/// Object returns that narrow to a subclass, and private methods sharing a name, are not
/// widened: their callers already read each member correctly.
#[test]
fn narrowing_objects_and_private_methods_keep_their_types() {
    let checked = check(
        "<?php
class P { function set() { return $this; } private function p() { return 1; } }
class C extends P { function set() { return $this; } private function p() { return \"s\"; } }
",
    );
    assert_eq!(method_return(&checked, "P", "set"), PhpType::Object("P".into()));
    assert_eq!(method_return(&checked, "C", "set"), PhpType::Object("C".into()));
    assert_eq!(method_return(&checked, "P", "p"), PhpType::Int);
    assert_eq!(method_return(&checked, "C", "p"), PhpType::Str);
}

/// A declared override in a widened slot publishes the shared `mixed` return and keeps its
/// declared `string` as the guard EIR lowering verifies first.
#[test]
fn declared_override_in_widened_slot_keeps_its_guard() {
    let checked = check(
        "<?php
class N0 { function v() { return 1; } }
class N1 extends N0 { function v(): string { return \"n1\"; } }
",
    );
    assert_eq!(method_return(&checked, "N0", "v"), PhpType::Mixed);
    let n1 = &checked.classes["N1"];
    assert_eq!(n1.methods["v"].return_type, PhpType::Mixed);
    assert!(n1.methods["v"].declared_return);
    assert_eq!(n1.override_return_guards.get(&("v".to_string(), false)), Some(&PhpType::Str));
    assert!(checked.classes["N0"].override_return_guards.is_empty());
}
