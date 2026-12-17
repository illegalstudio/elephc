//! Purpose:
//! End-to-end coverage for PHP's coercive parameter binding on declared user-defined
//! parameters: scalars widening into `string`/`bool` parameters, and compile-time-constant
//! numeric arguments binding to `int`/`float` parameters.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected value is verbatim `LC_ALL=C php` 8.4.20 stdout.
//! - `$argc` keeps an argument runtime-valued so the binding is exercised on a real value
//!   rather than being decided by AST constant folding.
//! - A runtime string or float bound to `int`/`float` is boxed and converted by the call
//!   boundary's scalar guard, which raises PHP's `Deprecated:` notice or `TypeError`.
//! - The literal bindings elephc refuses (lossy or non-numeric constants, which PHP signals
//!   with a runtime `Deprecated:` notice or `TypeError`) are pinned in
//!   `tests/error_tests/type_system.rs`.

use crate::support::*;

/// Verifies the parameter-typing audit repro: a float and a numeric string binding to `int`,
/// and an int binding to `string`.
#[test]
fn test_coercive_binding_audit_repro() {
    let out = compile_and_run(
        r#"<?php
        function takesInt(int $i) { return $i; }
        function takesString(string $s) { return $s; }
        echo takesInt(5.0), " ", takesInt("42"), " ", takesString(42);
        "#,
    );
    assert_eq!(out, "5 42 42");
}

/// Verifies every scalar binds to a `string` parameter exactly as PHP's `(string)` cast does,
/// including `false` becoming the empty string and `1.0` losing its fractional part.
#[test]
fn test_scalars_bind_to_string_parameter() {
    let out = compile_and_run(
        r#"<?php
        function fmt(string $s) { return "[" . $s . "]"; }
        echo fmt(42), fmt(4.5), fmt(true), fmt(false), fmt(1.0);
        "#,
    );
    assert_eq!(out, "[42][4.5][1][][1]");
}

/// Verifies every scalar binds to a `bool` parameter using PHP's truthiness, including the
/// `"0"` and `0.0` falsy cases.
#[test]
fn test_scalars_bind_to_bool_parameter() {
    let out = compile_and_run(
        r#"<?php
        function flag(bool $b) { return $b ? "T" : "F"; }
        echo flag(1), flag(0), flag("a"), flag(""), flag("0"), flag(0.0), flag(-0.5);
        "#,
    );
    assert_eq!(out, "TFTFFFT");
}

/// Verifies the `string` binding also fires for runtime values, not only literals. `$argc`
/// keeps each argument opaque to constant folding.
#[test]
fn test_runtime_scalars_bind_to_string_parameter() {
    let out = compile_and_run(
        r#"<?php
        function fmt(string $s) { return "[" . $s . "]"; }
        $n = 40 + $argc;
        $f = 4.5 + $argc;
        $b = $argc > 0;
        echo fmt($n), fmt($f), fmt($b);
        "#,
    );
    assert_eq!(out, "[41][5.5][1]");
}

/// Verifies numeric-string constants bind to `int` and `float` parameters, covering PHP's
/// surrounding-whitespace allowance, exponent spelling, and a negative value.
#[test]
fn test_numeric_string_constants_bind_to_numeric_parameters() {
    let out = compile_and_run(
        r#"<?php
        function takesInt(int $i) { return $i; }
        function takesFloat(float $f) { return $f; }
        echo takesInt(" 42 "), " ", takesFloat("4.5"), " ", takesFloat("1e3"), " ", takesInt("-7");
        "#,
    );
    assert_eq!(out, "42 4.5 1000 -7");
}

/// Verifies the binding covers declared parameters on constructors, instance methods, and
/// static methods, not just plain functions.
#[test]
fn test_coercive_binding_applies_to_methods_and_constructors() {
    let out = compile_and_run(
        r#"<?php
        class Box {
            public function __construct(public string $label) {}
            public function tag(string $s): string { return $this->label . ":" . $s; }
            public static function of(int $n): string { return "n=" . $n; }
        }
        echo (new Box(1.5))->tag(42), " ", Box::of(7.0);
        "#,
    );
    assert_eq!(out, "1.5:42 n=7");
}

/// Verifies the binding fires for named arguments, which reach EIR through the reordered
/// named-argument path rather than the positional one.
#[test]
fn test_coercive_binding_applies_to_named_arguments() {
    let out = compile_and_run(
        r#"<?php
        function pair(string $a, string $b) { return $a . "|" . $b; }
        echo pair(b: 7, a: 4.5);
        "#,
    );
    assert_eq!(out, "4.5|7");
}

/// PHP's union coercion prefers `int` over `string`, regardless of declaration order.
#[test]
fn test_union_scalar_coercion_prefers_php_order() {
    let out = compile_and_run(
        r#"<?php
        function describe(int|string $value): string {
            return gettype($value) . ":" . $value;
        }
        echo describe(true), "\n";
        echo describe(1.0), "\n";
        "#,
    );
    assert_eq!(out, "integer:1\ninteger:1\n");
}

/// A strict call accepts a union-valued argument when one member can bind, and raises PHP's
/// `TypeError` only when the rejected member actually arrives at runtime.
#[test]
fn test_strict_union_argument_raises_type_error_at_runtime() {
    let out = compile_and_run(
        r#"<?php
        declare(strict_types=1);
        function want(string $value): string { return $value; }
        function maybe(bool $ok): string|false { return $ok ? "ok" : false; }
        echo want(maybe(true)), "\n";
        try {
            want(maybe(false));
        } catch (TypeError $error) {
            echo str_contains($error->getMessage(), "must be of type string, false given")
                ? "TypeError\n" : $error->getMessage();
        }
        "#,
    );
    assert_eq!(out, "ok\nTypeError\n");
}

/// A discarded strict-union call is still observable: the parameter guard throws, so dead-code
/// elimination must keep both the call and its catch.
#[test]
fn test_strict_union_argument_statement_keeps_guard() {
    let out = compile_and_run(
        r#"<?php
        declare(strict_types=1);
        function want(string $value): string { return $value; }
        function maybe(bool $ok): string|false { return $ok ? "ok" : false; }
        try {
            want(maybe(false));
        } catch (TypeError $error) {
            echo "TypeError\n";
        }
        "#,
    );
    assert_eq!(out, "TypeError\n");
}

/// Verifies a runtime numeric string or float binds to `int`/`float` parameters of functions,
/// methods, named arguments and `call_user_func*()` callbacks in coercive mode (issue #2819).
#[test]
fn test_runtime_numeric_scalars_bind_to_numeric_parameters() {
    let out = compile_and_run(
        r#"<?php
        function take(int $n): string { return "take " . $n; }
        function tf(float $f) { return $f; }
        class C {
            public function m(int $i) { return $i * 2; }
            public static function s(float $f) { return $f; }
        }
        $s = "4" . ($argc - 1);
        $g = 3.0 * $argc;
        echo take($s), " ", tf($s), " ", take($g), " ", take(n: $s), "\n";
        echo (new C)->m($s), " ", C::s($s), "\n";
        echo call_user_func('take', true), "\n";
        echo call_user_func('take', 2.0), "\n";
        $t = '3';
        echo call_user_func('take', $t), "\n";
        echo call_user_func_array('take', ['5']), "\n";
        echo call_user_func(function (int $n) { return "closure " . $n; }, '3'), "\n";
        echo call_user_func([new C, 'm'], $s), "\n";
        "#,
    );
    assert_eq!(
        out,
        "take 40 40 take 3 take 40\n80 40\ntake 1\ntake 2\ntake 3\ntake 5\nclosure 3\n80\n"
    );
}

/// Verifies a runtime non-numeric string at an `int` parameter throws PHP's `TypeError`, and a
/// fractional runtime float binds after PHP's precision deprecation.
#[test]
fn test_runtime_numeric_binding_raises_type_error_and_deprecation() {
    let out = compile_and_run_capture(
        r#"<?php
        function ti(int $i) { return $i; }
        $bad = "x" . $argc;
        try { ti($bad); } catch (TypeError $e) { echo get_class($e), "\n"; }
        try { call_user_func('ti', $bad); } catch (TypeError $e) { echo get_class($e), "\n"; }
        $f = 5.5 * $argc;
        echo ti($f), "\n";
        "#,
    );
    assert_eq!(out.stdout, "TypeError\nTypeError\n5\n");
    assert!(
        out.stderr.contains("Deprecated: Implicit conversion from float 5.5 to int loses precision"),
        "{}",
        out.stderr
    );
}
