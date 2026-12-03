//! Purpose:
//! Unit tests for the inferred return type of functions and methods without a declared
//! return type.
//!
//! Called from:
//! - The `functions::returns` unit test module.
//!
//! Key details:
//! - A `string` beside another return widens to `Mixed` instead of absorbing it; `int` beside
//!   `float` keeps the unboxed `float` fold.
//! - A body that read an in-flight function's provisional `int` return, and a method sharing a
//!   vtable slot with an override, keep the coercing fold (`string`/`float` absorb).

use crate::types::{CheckResult, PhpType};

/// Parses and type-checks `source`, panicking with the checker error when it is rejected.
fn checked(source: &str) -> CheckResult {
    let tokens = crate::lexer::tokenize(source).expect("tokenize fixture");
    let program = crate::parser::parse(&tokens).expect("parse fixture");
    match crate::types::check(&program) {
        Ok(result) => result,
        Err(error) => panic!("fixture must type-check: {}", error.message),
    }
}

/// Unhinted functions returning a string beside another scalar are `mixed`; `int` beside
/// `float` stays `float`; one scalar stays itself.
#[test]
fn unhinted_function_returns_keep_each_scalar_type() {
    let result = checked(
        r#"<?php
function int_or_string($x) { if ($x) { return 1; } return "a"; }
function int_or_float($x) { if ($x) { return 1; } return 2.5; }
function float_or_string($x) { if ($x) { return 1.5; } return "b"; }
function only_ints($x) { if ($x) { return 1; } return 2; }
function string_or_array($x) { if ($x) { return "s"; } return [1]; }
function string_or_false($x) { if ($x) { return "s"; } return false; }
int_or_string(true); int_or_float(true); float_or_string(true); only_ints(true);
string_or_array(true); string_or_false(true);
"#,
    );
    let ret = |name: &str| result.functions[name].return_type.clone();
    assert_eq!(ret("int_or_string"), PhpType::Mixed);
    assert_eq!(ret("int_or_float"), PhpType::Float);
    assert_eq!(ret("float_or_string"), PhpType::Mixed);
    assert_eq!(ret("only_ints"), PhpType::Int);
    assert_eq!(ret("string_or_array"), PhpType::Mixed);
    assert_eq!(ret("string_or_false"), PhpType::Union(vec![PhpType::Str, PhpType::False]));
}

/// The provisional `int` return of an in-flight function must not widen a `string` function,
/// whether it reaches `return` directly, through a local, or through a ternary.
#[test]
fn recursive_provisional_return_does_not_widen_unhinted_return() {
    let result = checked(
        r#"<?php
function countdown($n) { if ($n <= 0) { return "done"; } return countdown($n - 1); }
function via_local($n) { if ($n <= 0) { return "x"; } $r = via_local($n - 1); return $r; }
function via_ternary($n) { if ($n <= 0) { return "y"; } return $n > 5 ? via_ternary($n - 1) : via_ternary($n - 2); }
countdown(3); via_local(3); via_ternary(3);
"#,
    );
    let ret = |name: &str| result.functions[name].return_type.clone();
    assert_eq!(ret("countdown"), PhpType::Str);
    assert_eq!(ret("via_local"), PhpType::Str);
    assert_eq!(ret("via_ternary"), PhpType::Str);
}

/// Standalone methods use the same fold as functions; methods sharing a vtable slot with an
/// override keep the coercing fold, so the parent and the child agree on one type.
#[test]
fn unhinted_method_returns_follow_their_vtable_slot() {
    let result = checked(
        r#"<?php
class Box {
    public function pick($x) { if ($x) { return 1; } return "a"; }
    public static function make($x) { if ($x) { return 2; } return 2.5; }
}
class Pa { public function m($x) { return "p"; } }
class Ch extends Pa { public function m($x) { if ($x) { return 1; } return "c"; } }
$b = new Box(); $b->pick(true); Box::make(true);
(new Pa())->m(1); (new Ch())->m(1);
"#,
    );
    let class = |name: &str| &result.classes[name];
    assert_eq!(class("Box").methods["pick"].return_type, PhpType::Mixed);
    assert_eq!(class("Box").static_methods["make"].return_type, PhpType::Float);
    assert_eq!(class("Pa").methods["m"].return_type, PhpType::Str);
    assert_eq!(class("Ch").methods["m"].return_type, PhpType::Str);
}

/// A recursive call whose result is discarded reaches no `return`, so its provisional `int`
/// return does not switch the function to the coercing fold.
#[test]
fn discarded_recursive_call_does_not_force_coercing_fold() {
    let result = checked(
        r#"<?php
function walk($n) { if ($n > 0) { walk($n - 1); } if ($n % 2) { return 1; } return "even"; }
function used($n) { if ($n > 0) { $r = used($n - 1); } if ($n % 2) { return 1; } return "even"; }
walk(1); used(1);
"#,
    );
    let ret = |name: &str| result.functions[name].return_type.clone();
    assert_eq!(ret("walk"), PhpType::Mixed);
    assert_eq!(ret("used"), PhpType::Str);
}
