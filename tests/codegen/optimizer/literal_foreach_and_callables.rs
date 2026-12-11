//! Purpose:
//! Regression coverage for literal-foreach unrolling and the callable/reflection lowering it
//! feeds: PHP array-key normalization, nested key/value substitution, by-reference rejection,
//! user-callable arity, and reflection argument evaluation order.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core optimizer::literal_foreach_and_callables`.
//!
//! Key details:
//! - Expected output is the verbatim stdout of PHP 8.5.10 for the same fixture.
//! - The unroller only activates when the body names a Reflection constructor through the loop
//!   value, so these fixtures are the shapes that reach it.

use super::*;

/// Verifies a literal loop carrying both a key and a value keeps the value substitution alive
/// while the key substitution is nested around each statement.
#[test]
fn test_literal_foreach_key_and_value_substitutions_compose() {
    let out = compile_and_run(
        r#"<?php
foreach (['first' => 'ReflectionFunction', 'second' => 'ReflectionClass'] as $k => $v) {
    echo $k, ':';
    echo (new ReflectionClass($v))->getName(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "first:ReflectionFunction\nsecond:ReflectionClass\n"
    );
}

/// Verifies the unroller uses PHP's next auto index, including the negative maximum PHP 8.3+
/// allows, instead of restarting at zero.
#[test]
fn test_literal_foreach_negative_and_float_keys_match_php() {
    let out = compile_and_run(
        r#"<?php
foreach ([-5 => 'ReflectionFunction', 'ReflectionClass'] as $k => $v) {
    echo $k, ':', (new ReflectionClass($v))->getName(), "\n";
}
foreach ([1.0 => 'ReflectionFunction', 'ReflectionClass'] as $k => $v) {
    echo $k, ':', (new ReflectionClass($v))->getName(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "-5:ReflectionFunction\n-4:ReflectionClass\n1:ReflectionFunction\n2:ReflectionClass\n"
    );
}

/// Verifies bool keys become integers, integer-valued strings become integers while `"08"`
/// stays a string, and duplicate keys keep the first position with the last value.
#[test]
fn test_literal_foreach_key_normalization_and_duplicate_collapse() {
    let out = compile_and_run(
        r#"<?php
foreach ([true => 'ReflectionFunction', 'ReflectionClass'] as $k => $v) {
    echo $k, ':', (new ReflectionClass($v))->getName(), "\n";
}
foreach ([1 => 'ReflectionFunction', 1 => 'ReflectionClass'] as $k => $v) {
    echo $k, ':', (new ReflectionClass($v))->getName(), "\n";
}
foreach (['08' => 'ReflectionFunction', '8' => 'ReflectionClass'] as $k => $v) {
    echo $k, ':', (new ReflectionClass($v))->getName(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "1:ReflectionFunction\n2:ReflectionClass\n1:ReflectionClass\n08:ReflectionFunction\n8:ReflectionClass\n"
    );
}

/// Verifies a body that mutates the loop variable through a by-reference parameter is left as
/// a runtime loop instead of substituting a stale literal.
///
/// The rejected loop then reaches the checker's existing refusal of a dynamically named
/// Reflection constructor, so the fixture asserts that compile-time diagnostic. The important
/// part is that the compiler no longer accepts the program and silently prints a stale value.
#[test]
fn test_literal_foreach_by_reference_mutation_is_not_unrolled() {
    let result = std::panic::catch_unwind(|| {
        compile_and_run(
            r#"<?php
function mutate(&$value) { $value = 'ReflectionClass'; }
foreach (['ReflectionFunction'] as $value) {
    mutate($value);
    echo $value, ':', (new ReflectionClass($value))->getName(), "\n";
}
"#,
        );
    });
    let payload = result.expect_err("a loop variable written by reference must not be unrolled");
    let message = payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|text| text.to_string()))
        .unwrap_or_else(|| "<non-string panic>".to_string());
    assert!(
        message.contains("ReflectionClass::__construct()")
            && (message.contains("string literal class name")
                || message.contains("must be a string class name")),
        "got: {message}"
    );
}

/// Verifies a user function reached through a dynamic callable accepts surplus positional
/// arguments, which PHP exposes through `func_get_args()` instead of rejecting.
#[test]
fn test_dynamic_user_callable_accepts_surplus_arguments() {
    let out = compile_and_run(
        r#"<?php
function collect($first) { echo func_num_args(), ':', implode(',', func_get_args()), "\n"; }
function ignore($first) { echo $first, "\n"; }
$collect = 'collect';
$collect(1, 2, 3);
$ignore = 'ignore';
$ignore('kept', 'dropped');
"#,
    );
    assert_eq!(out, "3:1,2,3\nkept\n");
}

/// Verifies a user callable missing a required argument uses php-src's user-function wording,
/// including the `at least` bound when optional parameters follow.
#[test]
fn test_dynamic_user_callable_missing_arguments_match_php() {
    let out = compile_and_run(
        r#"<?php
function exactlyOne($first) {}
function atLeastOne($first, $second = 2) {}
$exactly = 'exactlyOne';
try { $exactly(); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
$atLeast = 'atLeastOne';
try { $atLeast(); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    let mut lines = out.lines();
    let exactly = lines.next().unwrap_or_default();
    let at_least = lines.next().unwrap_or_default();
    assert!(
        exactly.starts_with("Too few arguments to function exactlyOne(), 0 passed in "),
        "got: {exactly}"
    );
    assert!(
        exactly.ends_with(" and exactly 1 expected"),
        "got: {exactly}"
    );
    assert!(
        at_least.starts_with("Too few arguments to function atLeastOne(), 0 passed in "),
        "got: {at_least}"
    );
    assert!(
        at_least.ends_with(" and at least 1 expected"),
        "got: {at_least}"
    );
    assert!(lines.next().is_none(), "unexpected extra output: {out}");
}

/// Verifies a reflected non-public constructor evaluates every argument expression for its
/// observable side effects before it raises the visibility error, for both `newInstance()` and
/// `newInstanceArgs()`.
#[test]
fn test_reflection_new_instance_evaluates_arguments_before_visibility_error() {
    let out = compile_and_run(
        r#"<?php
class PrivateCtor { private function __construct() {} }
function side(string $label) { echo "side:", $label, "\n"; return 1; }
$reflection = new ReflectionClass('PrivateCtor');
try { $reflection->newInstance(side('direct')); }
catch (Throwable $error) { echo get_class($error), ': ', $error->getMessage(), "\n"; }
try { $reflection->newInstanceArgs([side('args')]); }
catch (Throwable $error) { echo get_class($error), ': ', $error->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "side:direct\nReflectionException: Access to non-public constructor of class PrivateCtor\n\
         side:args\nReflectionException: Access to non-public constructor of class PrivateCtor\n"
    );
}
