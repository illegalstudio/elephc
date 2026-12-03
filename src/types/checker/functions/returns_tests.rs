//! Purpose:
//! Unit tests for the inferred return type of functions, methods and closures without a
//! declared return type.
//!
//! Called from:
//! - The `functions::returns` unit test module.
//!
//! Key details:
//! - Different scalar returns are kept side by side (`int|string`, `int|float`) instead of one
//!   scalar absorbing the other; a recursive `return f(...)` does not add its placeholder type.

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

/// Unhinted functions keep each scalar they return, as a declared union would.
#[test]
fn unhinted_function_returns_keep_each_scalar_type() {
    let result = checked(
        r#"<?php
function int_or_string($x) { if ($x) { return 1; } return "a"; }
function int_or_float($x) { if ($x) { return 1; } return 2.5; }
function float_or_string($x) { if ($x) { return 1.5; } return "b"; }
function only_ints($x) { if ($x) { return 1; } return 2; }
function string_or_array($x) { if ($x) { return "s"; } return [1]; }
int_or_string(true); int_or_float(true); float_or_string(true); only_ints(true);
string_or_array(true);
"#,
    );
    let ret = |name: &str| result.functions[name].return_type.clone();
    assert_eq!(ret("int_or_string"), PhpType::Union(vec![PhpType::Int, PhpType::Str]));
    assert_eq!(ret("int_or_float"), PhpType::Union(vec![PhpType::Int, PhpType::Float]));
    assert_eq!(ret("float_or_string"), PhpType::Union(vec![PhpType::Float, PhpType::Str]));
    assert_eq!(ret("only_ints"), PhpType::Int);
    assert_eq!(ret("string_or_array"), PhpType::Mixed);
}

/// A `return f(...)` of the function being resolved carries only the provisional `Int`
/// placeholder, so it must not widen a `string` base case to `int|string`.
#[test]
fn recursive_tail_call_does_not_widen_unhinted_return() {
    let result = checked(
        r#"<?php
function countdown($n) { if ($n <= 0) { return "done"; } return countdown($n - 1); }
function label($n) { if ($n <= 0) { return "zero"; } if ($n == 1) { return 1; } return label($n - 1); }
countdown(3); label(3);
"#,
    );
    assert_eq!(result.functions["countdown"].return_type, PhpType::Str);
    assert_eq!(
        result.functions["label"].return_type,
        PhpType::Union(vec![PhpType::Str, PhpType::Int])
    );
}

/// Instance and static methods use the same fold as functions.
#[test]
fn unhinted_method_returns_keep_each_scalar_type() {
    let result = checked(
        r#"<?php
class Box {
    public function pick($x) { if ($x) { return 1; } return "a"; }
    public static function make($x) { if ($x) { return 2; } return 2.5; }
}
$b = new Box(); $b->pick(true); Box::make(true);
"#,
    );
    let class = &result.classes["Box"];
    assert_eq!(
        class.methods["pick"].return_type,
        PhpType::Union(vec![PhpType::Int, PhpType::Str])
    );
    assert_eq!(
        class.static_methods["make"].return_type,
        PhpType::Union(vec![PhpType::Int, PhpType::Float])
    );
}
