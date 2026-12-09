//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of types type annotations, including example union types compiles and runs, typed array parameter, and typed callable parameter.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Uses checked-in example PHP fixtures through include_str! in addition to inline native-output assertions.

use super::*;

/// Verifies a wider boxed union is checked by active tag at a nullable-string parameter.
#[test]
fn test_gradual_union_parameter_accepts_active_string_and_rejects_active_array() {
    let out = compile_and_run(
        r#"<?php
function nullable_text(?string $value): string {
    return $value ?? "null";
}
function text_or_array(bool $array): string|array {
    return $array ? ["wrong"] : "right";
}
echo nullable_text(text_or_array(false)), ":";
try {
    nullable_text(text_or_array(true));
} catch (TypeError $error) {
    echo "caught";
}
"#,
    );
    assert_eq!(out, "right:caught");
}

/// Compiles and runs the checked-in `examples/union-types/main.php` fixture, covering typed
/// locals, an `int|false` return, and a `string|null` return. Asserts the full stdout.
#[test]
fn test_example_union_types_compiles_and_runs() {
    let out = compile_and_run(include_str!("../../../examples/union-types/main.php"));
    assert_eq!(out, "41:string:ready:3:hi:none\n");
}

/// Verifies a function with a typed `array` parameter accepts an array literal and `count()` works at runtime.
#[test]
fn test_typed_array_parameter() {
    let out = compile_and_run(
        "<?php
        function total(array $values) {
            echo count($values);
        }
        total([1, 2, 3]);
        ",
    );
    assert_eq!(out, "3");
}

/// Verifies a function with a typed `callable` parameter accepts a first-class callable
/// and invokes it with an integer argument, returning the incremented result.
#[test]
fn test_typed_callable_parameter() {
    let out = compile_and_run(
        "<?php
        function apply(callable $fn) {
            echo $fn(1);
        }
        function plus_one($x) {
            return $x + 1;
        }
        apply(plus_one(...));
        ",
    );
    assert_eq!(out, "2");
}

/// Verifies an unqualified global `Closure` class hint maps to callable storage for both
/// parameters and return values.
#[test]
fn test_global_closure_parameter_and_return_type_hints() {
    let out = compile_and_run(
        r#"<?php
function preserve_closure(Closure $callback): Closure {
    return $callback;
}

$callback = preserve_closure(function (string $value): string {
    return $value . "!";
});
echo $callback("ok");
"#,
    );
    assert_eq!(out, "ok!");
}

/// Verifies `use Closure` and fully-qualified `\Closure` hints resolve to the global Closure
/// class inside a namespace for parameters, return values, and property declarations.
#[test]
fn test_namespaced_imported_and_fully_qualified_closure_type_hints() {
    let out = compile_and_run(
        r#"<?php
namespace App;

use Closure;

class ClosureHolder {
    public Closure $plain;
    public ?\Closure $nullable;
    public Closure|null $union;
}

function preserve_imported_closure(Closure $callback): Closure {
    return $callback;
}

function preserve_global_closure(\Closure $callback): \Closure {
    return $callback;
}

$holder = new ClosureHolder();
$holder->plain = preserve_imported_closure(function (): string { return "plain"; });
$holder->nullable = null;
$holder->union = preserve_global_closure(function (): string { return "union"; });

$plain = $holder->plain;
echo $plain() . "|";
echo is_null($holder->nullable) ? "null|" : "bad|";
echo isset($holder->union) ? "union" : "bad";
"#,
    );
    assert_eq!(out, "plain|null|union");
}

/// Verifies a function with a typed `int &$x` by-ref parameter mutates the caller's variable
/// and the new value is observable after the call.
#[test]
fn test_typed_by_ref_parameter() {
    let out = compile_and_run(
        "<?php
        function bump(int &$x) {
            $x = $x + 1;
        }
        $value = 4;
        bump($value);
        echo $value;
        ",
    );
    assert_eq!(out, "5");
}

/// Verifies a method with a typed `array` parameter is callable on an instance and `count()` returns the expected value.
#[test]
fn test_typed_method_parameter() {
    let out = compile_and_run(
        "<?php
        class Box {
            public function size(array $items) {
                echo count($items);
            }
        }
        $box = new Box();
        $box->size([1, 2]);
        ",
    );
    assert_eq!(out, "2");
}

/// Verifies a constructor with a typed `int $id` parameter stores the value in a public property
/// accessible after object construction.
#[test]
fn test_typed_constructor_parameter() {
    let out = compile_and_run(
        "<?php
        class User {
            public $id;
            public function __construct(int $id) {
                $this->id = $id;
            }
        }
        $user = new User(42);
        echo $user->id;
        ",
    );
    assert_eq!(out, "42");
}

/// Verifies an `int|null` value is checked when it crosses a declared `int` call boundary,
/// preserving the integer payload and raising a catchable `TypeError` for null.
#[test]
fn test_nullable_int_runtime_parameter_boundary() {
    let out = compile_and_run(
        r#"<?php
function consumeRequiredInt(int $value): string {
    return (string) $value;
}

function forwardNullableInt(?int $value): string {
    return consumeRequiredInt($value);
}

echo forwardNullableInt(7);
try {
    forwardNullableInt(null);
} catch (TypeError) {
    echo '|caught';
}
"#,
    );
    assert_eq!(out, "7|caught");
}

/// Verifies `is_array()` narrows a gradual local inside a ternary before a by-reference array
/// builtin mutates it, while the non-array branch remains throwable.
#[test]
fn test_is_array_ternary_narrows_gradual_by_ref_argument() {
    let out = compile_and_run(
        r#"<?php
function shuffleGuardedValue(mixed $value): mixed {
    is_array($value) ? shuffle($value) : throw new RuntimeException('not array');

    return $value;
}

$result = shuffleGuardedValue([7]);
echo is_array($result) ? $result[0] : 'bad';
$assocResult = shuffleGuardedValue(['named' => 9]);
echo is_array($assocResult) ? '|' . $assocResult[0] : '|bad';
try {
    shuffleGuardedValue('no');
} catch (RuntimeException) {
    echo '|caught';
}
"#,
    );
    assert_eq!(out, "7|9|caught");
}

/// Verifies a typed parameter with a default value uses that default when the argument is omitted.
#[test]
fn test_typed_default_parameter_uses_default() {
    let out = compile_and_run(
        "<?php
        function add_ten(int $value = 10): int {
            return $value + 10;
        }
        echo add_ten();
        ",
    );
    assert_eq!(out, "20");
}

/// Verifies a typed parameter with a default value is overridden when an explicit argument is passed.
#[test]
fn test_typed_default_parameter_override() {
    let out = compile_and_run(
        "<?php
        function add_ten(int $value = 10): int {
            return $value + 10;
        }
        echo add_ten(5);
        ",
    );
    assert_eq!(out, "15");
}

/// Verifies a closure with a typed parameter with a default value uses the default when called
/// without arguments and overrides when an argument is passed.
#[test]
fn test_typed_closure_default_parameter() {
    let out = compile_and_run(
        "<?php
        $f = function (int $value = 10) {
            return $value + 1;
        };
        echo $f();
        echo \"|\";
        echo $f(4);
        ",
    );
    assert_eq!(out, "11|5");
}

/// Verifies a first-class callable created from a typed-parameter function works with the
/// default value when called without arguments and overrides when arguments are passed.
#[test]
fn test_typed_first_class_callable_default_parameter() {
    let out = compile_and_run(
        "<?php
        function add_ten(int $value = 10): int {
            return $value + 10;
        }
        $f = add_ten(...);
        echo $f();
        echo \"|\";
        echo $f(7);
        ",
    );
    assert_eq!(out, "20|17");
}

/// Verifies `call_user_func(add_ten(...))` uses the default value and `call_user_func("add_ten", 5)`
/// overrides it, matching PHP's behavior for first-class callable syntax.
#[test]
fn test_typed_call_user_func_default_parameter() {
    let out = compile_and_run(
        "<?php
        function add_ten(int $value = 10): int {
            return $value + 10;
        }
        echo call_user_func(add_ten(...));
        echo \"|\";
        echo call_user_func(\"add_ten\", 5);
        ",
    );
    assert_eq!(out, "20|15");
}

/// Verifies `call_user_func_array(add_ten(...), [])` uses the default value and
/// `call_user_func_array("add_ten", [5])` overrides it via the array argument.
#[test]
fn test_typed_call_user_func_array_default_parameter() {
    let out = compile_and_run(
        "<?php
        function add_ten(int $value = 10): int {
            return $value + 10;
        }
        echo call_user_func_array(add_ten(...), []);
        echo \"|\";
        echo call_user_func_array(\"add_ten\", [5]);
        ",
    );
    assert_eq!(out, "20|15");
}

/// A call by name refuses what php refuses for a declared `int`/`float` parameter: a string that
/// is not WHOLLY numeric (`"x"`, `"7x"`, `"0x1A"`) is a TypeError, a numeric one converts. The
/// invoker only cast, so `"x"` arrived as 0. The elements of a declared variadic collector are
/// checked the same way, each as the argument at its own position (php names no parameter for
/// them). Expected output is php 8.5's, up to the `, called in` suffix php appends.
#[test]
fn test_call_by_name_refuses_non_numeric_strings_for_numeric_parameters() {
    let out = compile_and_run(
        r#"<?php
function f(int $a) { return "f:" . $a; }
function g(float $a) { return "g:" . $a; }
function v(int ...$xs) { return "v:" . implode(",", $xs); }
$names = $argc > 5 ? ["x", "y", "z"] : ["f", "g", "v"];
foreach (["7", " 7 ", "1e2", "x", "7x", "0x1A"] as $value) {
    foreach ($names as $name) {
        try {
            echo call_user_func_array($name, $name === "v" ? [1, $value] : [$value]), "|";
        } catch (TypeError $e) {
            echo substr($e->getMessage(), 0, strpos($e->getMessage(), " given") + 6), "|";
        }
    }
    echo "\n";
}
"#,
    );
    assert_eq!(
        out,
        "f:7|g:7|v:1,7|\nf:7|g:7|v:1,7|\nf:100|g:100|v:1,100|\n\
         f(): Argument #1 ($a) must be of type int, string given|g(): Argument #1 ($a) must be of type float, string given|v(): Argument #2 must be of type int, string given|\n\
         f(): Argument #1 ($a) must be of type int, string given|g(): Argument #1 ($a) must be of type float, string given|v(): Argument #2 must be of type int, string given|\n\
         f(): Argument #1 ($a) must be of type int, string given|g(): Argument #1 ($a) must be of type float, string given|v(): Argument #2 must be of type int, string given|\n"
    );
}

/// Keeps a descriptor callback's missing required argument catchable at invocation time.
#[test]
fn test_call_user_func_array_missing_required_parameter_is_catchable() {
    let out = compile_and_run_with_heap_debug(
        "<?php
        function needs_two(array $value, string $extra): string {
            return $value[0] . $extra;
        }
        $arguments = [[\"unused\"]];
        try {
            call_user_func_array(needs_two(...), $arguments);
        } catch (Throwable $error) {
            echo get_class($error);
        }
        ",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "ArgumentCountError");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// Keeps a freshly constructed argument array guarded and releases it once a callback throws.
#[test]
fn test_call_user_func_array_missing_parameter_releases_temporary_arguments() {
    let out = compile_and_run_with_heap_debug(
        "<?php
        function needs_two_temporary(array $value, string $extra): string {
            return $value[0] . $extra;
        }
        function make_missing_arguments(): array {
            return [[\"unused\"]];
        }
        try {
            call_user_func_array(needs_two_temporary(...), make_missing_arguments());
        } catch (Throwable $error) {
            echo get_class($error);
        }
        ",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "ArgumentCountError");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// Verifies descriptor invokers unbox boxed array arguments before calling
/// callbacks with declared `array` parameters.
#[test]
fn test_call_user_func_array_array_typed_callback_unboxes_mixed_arg() {
    let out = compile_and_run(
        "<?php
        function item_count(array $items): int {
            return count($items);
        }
        echo call_user_func_array(item_count(...), [[1, 2, 3]]);
        ",
    );
    assert_eq!(out, "3");
}

/// Verifies a closure with a typed `int $x` parameter compiles, runs, and produces the expected output.
#[test]
fn test_typed_closure_parameter() {
    let out = compile_and_run(
        "<?php
        $f = function (int $x) {
            echo $x + 1;
        };
        $f(41);
        ",
    );
    assert_eq!(out, "42");
}

/// Verifies a function with a declared `string` return type returns the string correctly.
#[test]
fn test_typed_function_return_value() {
    let out = compile_and_run(
        "<?php
        function label(): string {
            return \"ok\";
        }
        echo label();
        ",
    );
    assert_eq!(out, "ok");
}

/// Verifies a nullable typed `?int` parameter accepts both `null` and an integer,
/// and `is_null()` distinguishes them correctly in the function body.
#[test]
fn test_nullable_typed_parameter_accepts_null_and_int() {
    let out = compile_and_run(
        "<?php
        function show(?int $value): string {
            return is_null($value) ? \"null\" : (string) $value;
        }
        echo show(null);
        echo \"|\";
        echo show(7);
        ",
    );
    assert_eq!(out, "null|7");
}

/// Regression: strict comparison of a nullable array parameter against null must
/// keep the null-default call out of the foreach branch, while still iterating arrays.
#[test]
fn test_nullable_array_parameter_strict_not_null_guards_foreach() {
    let out = compile_and_run(
        "<?php
        function show(?array $values = null): void {
            if ($values !== null) {
                foreach ($values as $value) {
                    echo $value;
                }
            }
            echo \"ok\";
        }
        show();
        echo \"|\";
        show([\"a\", \"b\"]);
        ",
    );
    assert_eq!(out, "ok|abok");
}

/// Verifies a union typed `int|string` parameter accepts both an integer and a string,
/// and `gettype()` reports the correct runtime type for each.
#[test]
fn test_union_typed_parameter_accepts_multiple_types() {
    let out = compile_and_run(
        "<?php
        function show(int|string $value): string {
            return gettype($value) . \":\" . $value;
        }
        echo show(1);
        echo \"|\";
        echo show(\"ok\");
        ",
    );
    assert_eq!(out, "integer:1|string:ok");
}

/// Verifies weak calls and returns select a union's sole string scalar arm.
#[test]
fn test_weak_scalar_coercion_into_string_unions() {
    let out = compile_and_run(
        r#"<?php
function stringify(string|array|null $value): string {
    return gettype($value) . ":" . $value;
}
function nullable_string(): ?string {
    return false;
}
function scalar_union(bool $asString): string|false {
    return $asString ? "kept" : false;
}
function nullable_from_union(bool $asString): ?string {
    return scalar_union($asString);
}
function nullable_int(bool $present): ?int {
    return $present ? 7 : null;
}
function nullable_from_int(bool $present): ?string {
    return nullable_int($present);
}
echo stringify(42) . "|" . stringify(false) . "|[" . nullable_string() . "]";
echo "|[" . nullable_from_union(false) . "]|[" . nullable_from_union(true) . "]";
echo "|" . stringify(nullable_int(false)) . "|" . stringify(nullable_int(true));
echo "|" . gettype(nullable_from_int(false)) . "|" . gettype(nullable_from_int(true));
"#,
    );
    assert_eq!(
        out,
        "string:42|string:|[]|[]|[kept]|NULL:|string:7|NULL|string"
    );
}

/// Regression: an untyped parameter called from distinct sites with incompatible types
/// (`int` then `string`) must be inferred as a union (`Mixed` at the ABI) so each argument
/// keeps its own runtime type. Before the fix `f(5)` reported "other" because the integer
/// argument was coerced to a string at the call site to match the last-seen parameter type.
#[test]
fn test_untyped_parameter_heterogeneous_calls_infer_union() {
    let out = compile_and_run(
        "<?php
        function f($x): string { return is_int($x) ? \"int\" : \"other\"; }
        echo f(5), \"|\", f(\"s\");
        ",
    );
    assert_eq!(out, "int|other");
}

/// Regression: each argument to a heterogeneously-called untyped parameter keeps its own
/// runtime type. `gettype` reports `integer` for the int call and `string` for the string call;
/// before the fix the integer argument was coerced to a string, so both reported `string`.
#[test]
fn test_untyped_parameter_heterogeneous_calls_keep_runtime_type() {
    let out = compile_and_run(
        "<?php
        function f($x): string { return gettype($x); }
        echo f(5), \"|\", f(\"hello\");
        ",
    );
    assert_eq!(out, "integer|string");
}

/// Regression: a `string` argument to a heterogeneously-called untyped parameter is still a
/// real string at runtime, so `is_string`/`strlen` see it correctly rather than a boxed int.
#[test]
fn test_untyped_parameter_heterogeneous_calls_preserve_string_value() {
    let out = compile_and_run(
        "<?php
        function f($x): int { return is_string($x) ? strlen($x) : -1; }
        echo f(\"abc\"), \"|\", f(5);
        ",
    );
    assert_eq!(out, "3|-1");
}

/// Regression: untyped parameters called only with integers keep the `Int` fallback rather
/// than widening to a union, so existing int-only inference (and `is_int`) is preserved.
#[test]
fn test_untyped_parameter_homogeneous_int_calls_stay_int() {
    let out = compile_and_run(
        "<?php
        function f($x): string { return is_int($x) ? \"i\" : \"n\"; }
        echo f(1), f(2), f(3);
        ",
    );
    assert_eq!(out, "iii");
}

/// Regression: the same heterogeneous-call union inference applies to instance method
/// parameters, so each argument to a method called with incompatible types keeps its runtime
/// type. Before the fix the method parameter was specialized to the last-seen type.
#[test]
fn test_untyped_method_parameter_heterogeneous_calls_keep_runtime_type() {
    let out = compile_and_run(
        "<?php
        class C { public function t($x): string { return gettype($x); } }
        $c = new C();
        echo $c->t(5), \"|\", $c->t(\"hello\");
        ",
    );
    assert_eq!(out, "integer|string");
}

/// Regression: heterogeneous-call union inference also applies to static method parameters.
#[test]
fn test_untyped_static_method_parameter_heterogeneous_calls_keep_runtime_type() {
    let out = compile_and_run(
        "<?php
        class C { public static function t($x): string { return gettype($x); } }
        echo C::t(5), \"|\", C::t(\"hello\");
        ",
    );
    assert_eq!(out, "integer|string");
}

/// Verifies a nullable return type `?int` boxes an integer result and a `null` result,
/// with `is_null()` correctly identifying the null case at runtime.
#[test]
fn test_nullable_return_type_boxes_results() {
    let out = compile_and_run(
        "<?php
        function maybe(bool $flag): ?int {
            if ($flag) {
                return 7;
            }
            return null;
        }
        echo is_null(maybe(false)) ? \"null\" : \"value\";
        echo \"|\";
        echo maybe(true);
        ",
    );
    assert_eq!(out, "null|7");
}

/// Verifies a function with a declared return type that only throws an exception compiles
/// and runs correctly, with the exception caught and its message echoed.
#[test]
fn test_declared_return_type_allows_throw_only_body() {
    let out = compile_and_run(
        "<?php
        function fail(): string {
            throw new \\Exception(\"boom\");
        }
        try {
            echo fail();
        } catch (\\Exception $e) {
            echo $e->getMessage();
        }
        ",
    );
    assert_eq!(out, "boom");
}

/// Verifies a function with a declared return type that calls `exit` compiles and runs
/// without producing output after the exit.
#[test]
fn test_declared_return_type_allows_exit_only_body() {
    let out = compile_and_run(
        "<?php
        function bail(): int {
            exit(0);
        }
        echo \"before\";
        bail();
        echo \"after\";
        ",
    );
    assert_eq!(out, "before");
}

/// Verifies a function with a declared return type whose body is an infinite loop (`while(true)`)
/// or (`for(;;)`) compiles and runs to completion without hanging the test.
#[test]
fn test_declared_return_type_allows_infinite_loop_body() {
    let out = compile_and_run(
        "<?php
        function spin(): int {
            while (true) {
                echo \"\";
            }
        }
        function spin_for(): int {
            for (;;) {
                echo \"\";
            }
        }
        echo \"ok\";
        ",
    );
    assert_eq!(out, "ok");
}

/// Verifies a declared value-returning function may terminate solely by calling a user function
/// declared `never`, including when the call is nested in exhaustive branches.
#[test]
fn test_declared_return_type_allows_nested_never_calls() {
    let out = compile_and_run(
        "<?php
        function fail(string $message): never {
            throw new \\Exception($message);
        }
        function value(bool $flag): int {
            if ($flag) {
                fail(\"left\");
            } else {
                fail(\"right\");
            }
        }
        try {
            echo value(true);
        } catch (\\Exception $e) {
            echo $e->getMessage();
        }
        ",
    );
    assert_eq!(out, "left");
}

/// Verifies a function with a declared return type whose body is an exhaustive `switch`
/// (all cases return) compiles and runs correctly for both case arms.
#[test]
fn test_declared_return_type_allows_exhaustive_switch_body() {
    let out = compile_and_run(
        "<?php
        function label(int $value): string {
            switch ($value) {
                case 1:
                    return \"one\";
                default:
                    return \"other\";
            }
        }
        echo label(1);
        echo \"|\";
        echo label(2);
        ",
    );
    assert_eq!(out, "one|other");
}

/// Verifies an arrow function with a nullable return type `?int` returns `null` or an integer
/// based on the boolean argument, and `is_null()` distinguishes them correctly.
#[test]
fn test_arrow_nullable_return_type_allows_null_value() {
    let out = compile_and_run(
        "<?php
        $maybe = fn(bool $ok): ?int => $ok ? 7 : null;
        echo is_null($maybe(false)) ? \"null\" : \"value\";
        echo \"|\";
        echo $maybe(true);
        ",
    );
    assert_eq!(out, "null|7");
}

/// Verifies a union return type `int|string` boxes results correctly: `gettype()` reports
/// `integer` for the int branch and the string branch is output as-is.
#[test]
fn test_union_return_type_boxes_results() {
    let out = compile_and_run(
        "<?php
        function choose(bool $flag): int|string {
            if ($flag) {
                return 7;
            }
            return \"ok\";
        }
        echo gettype(choose(true));
        echo \"|\";
        echo choose(false);
        ",
    );
    assert_eq!(out, "integer|ok");
}

/// Verifies a function with `mixed` parameter and return type accepts and returns any PHP value,
/// preserving type across the call.
#[test]
fn test_mixed_parameter_and_return_type() {
    let out = compile_and_run(
        "<?php
        function id(mixed $value): mixed {
            return $value;
        }
        echo gettype(id(\"ok\"));
        echo \"|\";
        echo id(7);
        ",
    );
    assert_eq!(out, "string|7");
}

/// Verifies `call_user_func_array` with a `?int` typed callback parameter accepts `null`
/// and an integer via spread array, confirming both paths work.
#[test]
fn test_call_user_func_array_with_nullable_callback_param() {
    let out = compile_and_run(
        "<?php
        function show(?int $value): string {
            return is_null($value) ? \"null\" : (string) $value;
        }
        echo call_user_func_array(show(...), [null]);
        echo \"|\";
        echo call_user_func_array(show(...), [7]);
        ",
    );
    assert_eq!(out, "null|7");
}

/// Verifies a nullable by-ref parameter `?int &$value` accepts a boxed typed local `?int`,
/// and assigning `null` inside the function clears the caller's variable.
#[test]
fn test_nullable_by_ref_parameter_accepts_boxed_typed_local() {
    let out = compile_and_run(
        "<?php
        function clear(?int &$value): void {
            $value = null;
        }
        ?int $value = 7;
        clear($value);
        echo is_null($value) ? \"null\" : \"value\";
        ",
    );
    assert_eq!(out, "null");
}

/// Verifies that a `T|null` return type accepts both a real value and `null` at runtime,
/// behaving exactly like the `?T` nullable shorthand it folds into.
#[test]
fn test_union_t_or_null_return() {
    let out = compile_and_run(
        "<?php
        function pick(bool $b): string|null { return $b ? \"x\" : null; }
        echo pick(true);
        var_dump(pick(false));
        ",
    );
    assert_eq!(out, "xNULL\n");
}

/// Verifies that an `int|false` return type (PHP's classic `strpos` shape) carries both a
/// real integer and a literal `false` through to the caller unchanged.
#[test]
fn test_union_int_or_false_return() {
    let out = compile_and_run(
        "<?php
        function at(string $h, string $n): int|false { return strpos($h, $n); }
        var_dump(at(\"abc\", \"b\"));
        var_dump(at(\"abc\", \"z\"));
        ",
    );
    assert_eq!(out, "int(1)\nbool(false)\n");
}

/// Verifies that a `string|false` parameter accepts both a string and the literal `false`
/// and that the callee can discriminate the two with a strict comparison.
#[test]
fn test_union_string_or_false_param() {
    let out = compile_and_run(
        "<?php
        function label(string|false $x): string { return $x === false ? \"F\" : $x; }
        $local = false;
        $box = new stdClass();
        $box->value = false;
        echo label(\"hi\"), label(false), label($local), label($box->value);
        ",
    );
    assert_eq!(out, "hiFFF");
}

/// Verifies that a `bool|true` return type widens to bool and returns a real boolean.
#[test]
fn test_union_bool_or_true_return() {
    let out = compile_and_run(
        "<?php
        function yes(): bool|true { return true; }
        var_dump(yes());
        ",
    );
    assert_eq!(out, "bool(true)\n");
}

/// Verifies that a `T|null` typed property accepts both a value and null and round-trips
/// the stored value, matching the `?T` property representation.
#[test]
fn test_union_t_or_null_property() {
    let out = compile_and_run(
        "<?php
        class Box { public string|null $v = null; }
        $b = new Box();
        echo $b->v === null ? \"n\" : \"?\";
        $b->v = \"set\";
        echo $b->v;
        ",
    );
    assert_eq!(out, "nset");
}

/// Verifies that a wider multi-member union containing `null` (`int|string|null`) still
/// carries a concrete value through without collapsing to a single non-null member.
#[test]
fn test_union_multi_member_with_null() {
    let out = compile_and_run(
        "<?php
        function pass(int $x): int|string|null { return $x; }
        var_dump(pass(7));
        ",
    );
    assert_eq!(out, "int(7)\n");
}

/// Regression: union return types containing the literal types `false`/`true`/`null` now parse
/// and compile. `int|false` returns the value, `int|null` returns null correctly, and a method
/// returning `A|null` (equivalent to `?A`) supports normal use of the returned object.
#[test]
fn test_union_return_types_with_literal_types() {
    let out = compile_and_run(
        r#"<?php
function pick(bool $b): int|false {
    return $b ? 42 : false;
}
function maybe(int $x): int|null {
    return $x > 0 ? $x : null;
}
class Box {
    public int $v = 9;
    function self_or_null(bool $b): Box|null {
        return $b ? $this : null;
    }
}
echo pick(true);
echo "|";
echo is_int(maybe(5)) ? "int" : "no";
echo "|";
echo is_null(maybe(-1)) ? "null" : "no";
echo "|";
$box = new Box();
echo $box->self_or_null(true)->v;
"#,
    );
    assert_eq!(out, "42|int|null|9");
}

/// `gettype()` and `get_debug_type()` name a closed stream's state, while
/// `get_resource_type()` keeps PHP's separate `"Unknown"` answer.
#[test]
fn closed_stream_type_names_round_trip() {
    let out = compile_and_run(
        r#"<?php
$h = fopen("php://temp", "w+");
echo gettype($h), "|", get_debug_type($h), "|";
fclose($h);
echo gettype($h), "|", get_debug_type($h), "|", get_resource_type($h), "|";
echo is_resource($h) ? "open" : "closed";
"#,
    );
    assert_eq!(
        out,
        "resource|resource (stream)|resource (closed)|resource (closed)|Unknown|closed"
    );
}

/// Verifies a declared `mixed` function may compile with a fallthrough path and
/// raises PHP's catchable `TypeError` only when that path executes.
#[test]
fn test_mixed_return_fallthrough_throws_runtime_type_error() {
    let out = compile_and_run(
        r#"<?php
function conditionalMixed(bool $returns): mixed {
    if ($returns) {
        return 7;
    }
}

echo conditionalMixed(true);
try {
    conditionalMixed(false);
} catch (TypeError $error) {
    echo ":type";
}
"#,
    );
    assert_eq!(out, "7:type");
}
