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
/// syntactic `int` placeholder of a body-less method. A function body checked before method
/// inference reads the untyped slot as `mixed`, never as that placeholder.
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
    assert_eq!(checked.functions["f"].return_type, PhpType::Mixed);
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

/// Union returns that list the same members in another order (`int|string` under
/// `string|int`, `Kind|null` under `?UnitEnum`) share one representation and do not widen.
#[test]
fn reordered_union_overrides_do_not_widen() {
    let checked = check(
        "<?php
enum Kind { case A; }
abstract class U { abstract public function make(): ?UnitEnum; }
class UK extends U { public function make(): Kind|null { return Kind::A; } }
class S0 { function v(): string|int { return \"s\"; } }
class S1 extends S0 { function v(): int|string { return 3; } }
",
    );
    assert_ne!(method_return(&checked, "S0", "v"), PhpType::Mixed);
    assert_ne!(method_return(&checked, "S1", "v"), PhpType::Mixed);
    assert_ne!(method_return(&checked, "UK", "make"), PhpType::Mixed);
    assert!(checked.classes["S1"].override_return_guards.is_empty());
}

/// Sibling `return $this` overrides give the untyped abstract declaration their common class
/// instead of boxing the slot.
#[test]
fn sibling_object_overrides_type_the_abstract_with_their_common_class() {
    let checked = check(
        "<?php
abstract class B { abstract function bump(); }
class C extends B { function bump() { return $this; } }
class D extends B { function bump() { return $this; } }
",
    );
    assert_eq!(method_return(&checked, "B", "bump"), PhpType::Object("B".into()));
    assert_eq!(method_return(&checked, "C", "bump"), PhpType::Object("C".into()));
    assert_eq!(method_return(&checked, "D", "bump"), PhpType::Object("D".into()));
}

/// A slot constrained by a declared interface method or a late-static return keeps each
/// member's own type: interface wrappers and `static` rebinding read that type, not the slot's.
#[test]
fn interface_typed_and_late_static_slots_are_left_alone() {
    let checked = check(
        "<?php
interface J { function w(): int; }
class E { function w() { return \"e\"; } }
class F extends E implements J { function w(): int { return 7; } }
class P0 { function make() { return 1; } }
class P1 extends P0 { function make(): static { return $this; } }
",
    );
    assert_eq!(method_return(&checked, "F", "w"), PhpType::Int);
    assert_eq!(method_return(&checked, "E", "w"), PhpType::Str);
    assert_eq!(method_return(&checked, "P0", "make"), PhpType::Int);
    assert_eq!(method_return(&checked, "P1", "make"), PhpType::Object("P1".into()));
}
