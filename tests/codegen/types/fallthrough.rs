//! Purpose:
//! Regression tests for typed return fallthrough: PHP compiles the program and raises a
//! catchable `TypeError` only when execution reaches the end of the body.
//!
//! Called from:
//! - `cargo test` through the codegen integration harness.
//!
//! Key details:
//! - The message names the callable and the declared type, with `none returned` as PHP's
//!   value description. `never` has its own wording.

use super::*;

/// Verifies an empty function body with a `mixed` return type throws PHP's `TypeError`.
#[test]
fn test_typed_function_mixed_fallthrough_throws_type_error() {
    let out = compile_and_run(
        r#"<?php
function f(): mixed {}
try { f(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "f(): Return value must be of type mixed, none returned\n");
}

/// Verifies a standalone `null` return type compiles and throws PHP's `TypeError` on a
/// fallthrough instead of returning a silent void.
#[test]
fn test_typed_function_null_fallthrough_throws_type_error() {
    let out = compile_and_run(
        r#"<?php
function a(): null {}
try { a(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "a(): Return value must be of type null, none returned\n");
}

/// Verifies a nullable return type keeps PHP's `?T` spelling and a partial branch still
/// throws only when that branch is taken.
#[test]
fn test_typed_function_partial_fallthrough_throws_type_error() {
    let out = compile_and_run(
        r#"<?php
function g(): ?string {}
function h(bool $ok): int { if ($ok) { return 1; } }
try { g(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { h(false); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { h(true); } catch (TypeError $e) { echo "unexpected\n"; }
"#,
    );
    assert_eq!(
        out,
        "g(): Return value must be of type ?string, none returned\nh(): Return value must be of type int, none returned\n"
    );
}

/// Verifies a switch `break` path that reaches the end of the body also throws.
#[test]
fn test_typed_function_switch_break_fallthrough_throws_type_error() {
    let out = compile_and_run(
        r#"<?php
function s(int $x): int {
    switch ($x) {
        case 1:
            if ($x > 0) { break; }
            return 1;
        default:
            return 2;
    }
}
try { s(1); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "s(): Return value must be of type int, none returned\n");
}

/// Verifies a method names its class and method in the runtime `TypeError`.
#[test]
fn test_typed_method_fallthrough_throws_type_error() {
    let out = compile_and_run(
        r#"<?php
class Box { public function value(): int {} }
try { (new Box())->value(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "Box::value(): Return value must be of type int, none returned\n");
}

/// Verifies a closure falls through at runtime and reports the declared type.
#[test]
fn test_typed_closure_fallthrough_throws_type_error() {
    let out = compile_and_run(
        r#"<?php
$f = function(): int {};
try { $f(); } catch (TypeError $e) {
    echo str_contains($e->getMessage(), "Return value must be of type int, none returned") ? "yes\n" : $e->getMessage();
}
"#,
    );
    assert_eq!(out, "yes\n");
}

/// Verifies a `never` function that reaches the end throws PHP's `TypeError`, not a fatal
/// terminator.
#[test]
fn test_never_function_fallthrough_throws_type_error() {
    let out = compile_and_run(
        r#"<?php
function n(): never {}
try { n(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "n(): never-returning function must not implicitly return\n");
}
