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
//! - The bindings elephc deliberately refuses (lossy or non-numeric conversions, which PHP
//!   signals with a runtime `Deprecated:` notice or `TypeError`) are pinned in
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

/// A scalar the checker accepts for a declared scalar variadic is stored converted, on the first
/// call, on a later call, on a method, and once a first-class callable has moved the collector to
/// boxed storage. `float ...$xs` used to hold the raw bits of an `int` (`fs(1)` read `4.9E-324`).
#[test]
fn test_declared_scalar_variadic_converts_accepted_scalars() {
    let out = compile_and_run(
        r#"<?php
        function fs(float ...$xs) { foreach ($xs as $x) { var_dump($x); } }
        function is(int ...$xs) { foreach ($xs as $x) { var_dump($x); } }
        function bs(bool ...$xs) { foreach ($xs as $x) { var_dump($x); } }
        class C { function m(float ...$xs) { foreach ($xs as $x) { var_dump($x); } } }
        fs(1, 2.5, true, $argc, $argc + 1);
        fs($argc > 0);
        is(3, $argc > 0);
        bs(7, 0, false);
        (new C)->m(4, $argc);
        "#,
    );
    assert_eq!(
        out,
        "float(1)\nfloat(2.5)\nfloat(1)\nfloat(1)\nfloat(2)\nfloat(1)\n\
         int(3)\nint(1)\nbool(true)\nbool(false)\nbool(false)\nfloat(4)\nfloat(1)\n"
    );
}

/// The same conversions when the collector is stored as `array<mixed>` for a descriptor call.
#[test]
fn test_declared_scalar_variadic_converts_in_descriptor_storage() {
    let out = compile_and_run(
        r#"<?php
        function fs(float ...$xs) { foreach ($xs as $x) { var_dump($x); } }
        function is(int ...$xs) { foreach ($xs as $x) { var_dump($x); } }
        function bs(bool ...$xs) { foreach ($xs as $x) { var_dump($x); } }
        $f = fs(...); $f(1.5);
        $i = is(...); $i(2);
        $b = bs(...); $b(true);
        fs($argc, true);
        is($argc > 0, false);
        bs($argc, 0);
        "#,
    );
    assert_eq!(
        out,
        "float(1.5)\nint(2)\nbool(true)\nfloat(1)\nfloat(1)\nint(1)\nint(0)\nbool(true)\nbool(false)\n"
    );
}

/// Calls inferred speculatively still get their real return type once their body checks: a
/// variadic helper reached from a loop, and a function whose body only fails for the `int`
/// placeholder a `function_exists()` probe passes.
#[test]
fn test_speculatively_inferred_calls_keep_real_return_types() {
    let out = compile_and_run(
        r#"<?php
        function ns(string ...$r) { return json_encode($r); }
        function go() { return ns("a", "5"); }
        foreach ([1] as $x) { echo go(), "\n"; }
        if (function_exists('head')) {
            foreach ([["x"], ["y"]] as $row) { echo head($row), "\n"; }
        }
        function head($row) { return $row[0]; }
        "#,
    );
    assert_eq!(out, "[\"a\",\"5\"]\nx\ny\n");
}

/// A `mixed` value collected by a declared scalar variadic is converted to the element type, and
/// the strings the conversion allocates are released.
#[test]
fn test_declared_scalar_variadic_converts_mixed_values() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
        function pick(int $i): mixed { return [7, "qq" . $i, 2.5][$i]; }
        function ns(string ...$r) { return json_encode($r); }
        function fs(float ...$r) { return json_encode($r); }
        for ($i = 0; $i < 3; $i++) { echo ns("a", pick($i)), fs(pick(0), pick(2)), "\n"; }
        "#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "[\"a\",\"7\"][7,2.5]\n[\"a\",\"qq1\"][7,2.5]\n[\"a\",\"2.5\"][7,2.5]\n"
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// A function that replaces a guarded `false` by a string is valid PHP. The checker refuses the
/// store in a direct call, but a call from a loop compiled and must keep compiling correctly.
#[test]
fn test_guarded_false_replacement_in_function_called_from_loop() {
    let out = compile_and_run(
        r#"<?php
        function find(int $n): array|false { return $n > 5 ? false : ["a"]; }
        function show($r) { if ($r === false) { $r = "none"; } return $r; }
        function label($r) { if ($r === false) { $r = "none"; } return "abc"; }
        foreach ([1, 9] as $n) {
            $r = find($n);
            echo json_encode(show($r)), label($r), strlen(label($r)), "\n";
        }
        "#,
    );
    assert_eq!(out, "[\"a\"]abc3\n\"none\"abc3\n");
}
