//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of callables expr calls, including expr call returns string, expr call returns float, and expr call returns integer.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.
//! - The trailing group pins the result storage of a builtin reached through a callable
//!   binding: every dispatch form must agree with the direct call, because a mislabelled
//!   result silently boxed a raw scalar or array return.

use crate::support::*;

/// Builtin callable wrappers pass only the arity supported by the typed backend.
#[test]
fn test_capped_string_replace_callable_arity_matches_direct_calls() {
    let out = compile_and_run(r#"<?php
$replace = str_replace(...);
$insensitive = str_ireplace(...);
echo $replace('a', 'b', 'aAa'), '|', $insensitive('a', 'b', 'aAa'), '|';
echo call_user_func('str_replace', 'a', 'b', 'aAa'), '|';
echo call_user_func('str_ireplace', 'a', 'b', 'aAa');
"#);
    assert_eq!(out, "bAb|bbb|bAb|bbb");
}

/// Returns true when assembly contains a valid invokable object dispatch path.
fn asm_has_invokable_object_call(user_asm: &str, class_name: &str) -> bool {
    let eir_method = elephc::names::method_symbol(class_name, "__invoke");
    (user_asm.contains("callable_instance_method") && user_asm.contains("callable_invoker"))
        || user_asm.contains(&eir_method)
}

/// Counts callable entry points without treating their GC visitor/cleanup callbacks as invokers.
fn global_callable_artifact_count(user_asm: &str, kind: &str) -> usize {
    user_asm
        .lines()
        .filter(|line| line.starts_with(".globl ") && line.contains(kind))
        .filter(|line| !line.ends_with("__gc_argument_owners")
            && !line.ends_with("__gc_argument_owners_cleanup"))
        .count()
}

/// Verifies that expr call returns string.
#[test]
fn test_expr_call_returns_string() {
    // Verifies that a callable variable returning a string compiles and runs correctly.
    // Fixture: anonymous function taking $name, returning `"Hello " . $name`.
    let out = compile_and_run(
        r#"<?php
$greet = function($name) { return "Hello " . $name; };
echo $greet("World");
"#,
    );
    assert_eq!(out, "Hello World");
}

/// Verifies that expr call returns float.
#[test]
fn test_expr_call_returns_float() {
    // Verifies that a callable variable returning a float compiles and runs correctly.
    // Fixture: anonymous function returning `$x * 3.14`, called with `2.0`.
    let out = compile_and_run(
        r#"<?php
$calc = function($x) { return $x * 3.14; };
echo $calc(2.0);
"#,
    );
    assert_eq!(out, "6.28");
}

/// Verifies that expr call returns integer.
#[test]
fn test_expr_call_returns_int() {
    // Verifies that a callable variable returning an integer compiles and runs correctly.
    // Fixture: anonymous function returning `$x * 2`, called with `21`.
    let out = compile_and_run(
        r#"<?php
$double = function($x) { return $x * 2; };
echo $double(21);
"#,
    );
    assert_eq!(out, "42");
}

/// Verifies that expr call string in concat.
#[test]
fn test_expr_call_string_in_concat() {
    // Verifies that a callable variable returning a string can be used in concatenation.
    // Fixture: lambda returning `"<b>" . $s . "</b>"`, result prepended with `"Result: "`.
    let out = compile_and_run(
        r#"<?php
$tag = function($s) { return "<b>" . $s . "</b>"; };
echo "Result: " . $tag("hello");
"#,
    );
    assert_eq!(out, "Result: <b>hello</b>");
}

/// Verifies that closure call returns string.
#[test]
fn test_closure_call_returns_string() {
    // Verifies that a closure stored in a variable can be called and returns a string.
    // Fixture: `$fn = function() { return "test"; };` called as `$fn()`.
    let out = compile_and_run(
        r#"<?php
$fn = function() { return "test"; };
$result = $fn();
echo $result;
"#,
    );
    assert_eq!(out, "test");
}

/// Verifies that closure via array element local preserves signature.
#[test]
fn test_closure_via_array_element_local_preserves_signature() {
    // Verifies that a closure fetched from an array element and stored in a local
    // preserves its call signature and returns the expected value.
    // Fixture: closure stored in `$arr[0]`, fetched into `$f`, called with `"2"`.
    let out = compile_and_run(
        r#"<?php
$arr = [];
$arr[] = function($n) { return "v" . $n; };
$f = $arr[0];
echo $f("2");
"#,
    );
    assert_eq!(out, "v2");
}

/// Verifies pushed runtime callable descriptors keep their descriptor invocation marker.
#[test]
fn test_pushed_runtime_callable_array_element_uses_descriptor_invoker() {
    let out = compile_and_run(
        r#"<?php
function make(string $prefix): callable {
    return function(string $name) use ($prefix): string {
        return $prefix . $name;
    };
}

$cb = make("old");
$items = [];
$items[] = $cb;
$from_array = $items[0];
echo $from_array("Ada");
"#,
    );
    assert_eq!(out, "oldAda");
}

/// Verifies indexed runtime callable assignments keep their descriptor invocation marker.
#[test]
fn test_index_assigned_runtime_callable_array_element_uses_descriptor_invoker() {
    let out = compile_and_run(
        r#"<?php
function make(string $prefix): callable {
    return function(string $name) use ($prefix): string {
        return $prefix . $name;
    };
}

$cb = make("old");
$items = [];
$items[] = function(string $name): string {
    return "new" . $name;
};
$items[0] = $cb;
$from_array = $items[0];
echo $from_array("Ada");
"#,
    );
    assert_eq!(out, "oldAda");
}

/// Verifies associative runtime callable assignments keep their descriptor invocation marker.
#[test]
fn test_assoc_assigned_runtime_callable_array_element_uses_descriptor_invoker() {
    let out = compile_and_run(
        r#"<?php
function make(string $prefix): callable {
    return function(string $name) use ($prefix): string {
        return $prefix . $name;
    };
}

$cb = make("old");
$items = ["name" => function(string $name): string {
    return "new" . $name;
}];
$items["name"] = $cb;
$from_array = $items["name"];
echo $from_array("Ada");
"#,
    );
    assert_eq!(out, "oldAda");
}

/// Verifies list-unpacked runtime callables keep descriptor env for callback builtins.
#[test]
fn test_list_unpacked_runtime_callable_array_map_uses_descriptor_env() {
    let out = compile_and_run(
        r#"<?php
function make(string $prefix): callable {
    return function(string $name) use ($prefix): string {
        return $prefix . $name;
    };
}

$cb = make("old");
$items = [];
$items[] = $cb;
list($from_array) = $items;
$out = array_map($from_array, ["Ada"]);
echo $out[0];
"#,
    );
    assert_eq!(out, "oldAda");
}

/// Verifies foreach-bound runtime callables keep descriptor env for callback builtins.
#[test]
fn test_foreach_bound_runtime_callable_array_map_uses_descriptor_env() {
    let out = compile_and_run(
        r#"<?php
function make(string $prefix): callable {
    return function(string $name) use ($prefix): string {
        return $prefix . $name;
    };
}

$cb = make("old");
$items = [];
$items[] = $cb;
foreach ($items as $from_array) {
    $out = array_map($from_array, ["Ada"]);
    echo $out[0];
}
"#,
    );
    assert_eq!(out, "oldAda");
}

/// Verifies function-returned runtime callable arrays keep descriptor env metadata.
#[test]
fn test_returned_runtime_callable_array_map_uses_descriptor_env() {
    let out = compile_and_run(
        r#"<?php
function make(string $prefix): callable {
    return function(string $name) use ($prefix): string {
        return $prefix . $name;
    };
}

function callbacks(): array {
    $cb = make("old");
    return [$cb];
}

$items = callbacks();
$from_array = $items[0];
$out = array_map($from_array, ["Ada"]);
echo $out[0];
"#,
    );
    assert_eq!(out, "oldAda");
}

/// Verifies callable arrays passed to functions keep descriptor env metadata.
#[test]
fn test_array_param_runtime_callable_array_map_uses_descriptor_env() {
    let out = compile_and_run(
        r#"<?php
function make(string $prefix): callable {
    return function(string $name) use ($prefix): string {
        return $prefix . $name;
    };
}

function run($items): void {
    $from_array = $items[0];
    $out = array_map($from_array, ["Ada"]);
    echo $out[0];
}

$cb = make("old");
$items = [];
$items[] = $cb;
run($items);
"#,
    );
    assert_eq!(out, "oldAda");
}

/// Verifies instance-method-returned callables keep descriptor env metadata.
#[test]
fn test_method_returned_runtime_callable_array_map_uses_descriptor_env() {
    let out = compile_and_run(
        r#"<?php
class RuntimeCallableMethodFactory {
    public function make(string $prefix): callable {
        return function(string $name) use ($prefix): string {
            return $prefix . $name;
        };
    }
}

$factory = new RuntimeCallableMethodFactory();
$cb = $factory->make("old");
$out = array_map($cb, ["Ada"]);
echo $out[0];
"#,
    );
    assert_eq!(out, "oldAda");
}

/// Verifies static-method-returned callable arrays keep descriptor env metadata.
#[test]
fn test_static_method_returned_runtime_callable_array_map_uses_descriptor_env() {
    let out = compile_and_run(
        r#"<?php
class RuntimeCallableStaticArrayBase {
    public static function prefix(): string {
        return "base";
    }

    public static function wrap(string $name): string {
        return static::prefix() . $name;
    }

    public static function callbacks(): array {
        $cb = static::wrap(...);
        return [$cb];
    }
}

class RuntimeCallableStaticArrayChild extends RuntimeCallableStaticArrayBase {
    public static function prefix(): string {
        return "child";
    }
}

$items = RuntimeCallableStaticArrayChild::callbacks();
$from_array = $items[0];
$out = array_map($from_array, ["Ada"]);
echo $out[0];
"#,
    );
    assert_eq!(out, "childAda");
}

/// Verifies that an array-stored closure call reads by-value captures from the descriptor.
#[test]
fn test_expr_call_array_element_uses_descriptor_capture_snapshot() {
    let out = compile_and_run(
        r#"<?php
$factor = 2;
$arr = [];
$arr[] = function($n) use ($factor) { return $n * $factor; };
$factor = 10;
echo $arr[0](5);
"#,
    );
    assert_eq!(out, "10");
}

/// Verifies that parenthesized callable expression calls read captures from the descriptor.
#[test]
fn test_expr_call_parenthesized_variable_uses_descriptor_capture_snapshot() {
    let out = compile_and_run(
        r#"<?php
$suffix = "old";
$fn = function($value) use ($suffix) { return $value . ":" . $suffix; };
$suffix = "new";
echo ($fn)("id");
"#,
    );
    assert_eq!(out, "id:old");
}

/// Verifies a string variable can be invoked directly as a PHP runtime function callback.
#[test]
fn test_direct_dynamic_string_user_callback() {
    let out = compile_and_run(
        r#"<?php
function add_pair($left, $right): int {
    return $left + $right;
}
$callback = "ADD_PAIR";
echo $callback(2, 5);
"#,
    );
    assert_eq!(out, "7");
}

/// Verifies direct string-variable calls can dispatch to builtin descriptors.
#[test]
fn test_direct_dynamic_string_builtin_callback() {
    let out = compile_and_run(
        r#"<?php
$callback = "STRLEN";
echo $callback("hello");
"#,
    );
    assert_eq!(out, "5");
}

/// Verifies parenthesized string call expressions use runtime string descriptor dispatch.
#[test]
fn test_parenthesized_dynamic_string_callback_expr_call() {
    let out = compile_and_run(
        r#"<?php
$callback = "strtoupper";
echo ($callback)("ready");
"#,
    );
    assert_eq!(out, "READY");
}

/// Verifies literal callback sites exclude unreachable builtins and share compatible ABI invokers.
#[test]
fn test_dynamic_string_callable_literal_targets_are_reachability_limited() {
    let source = r#"<?php
function map_upper(string $value): string {
    return strtoupper($value);
}
function map_lower(string $value): string {
    return strtolower($value);
}
$items = ["MiXeD"];
$upper = array_map("map_upper", $items);
$lower = array_map("map_lower", $items);
echo $upper[0] . ":" . $lower[0];
"#;
    assert_eq!(compile_and_run(source), "MIXED:mixed");

    let dir = make_cli_test_dir("elephc_callable_reachable_builtin_set");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert_eq!(
        global_callable_artifact_count(&user_asm, "callable_builtin"),
        0,
        "known user callbacks must not materialize unrelated builtin wrappers:\n{}",
        user_asm
    );
    assert_eq!(
        global_callable_artifact_count(&user_asm, "callable_invoker"),
        1,
        "signature-compatible user descriptors should share one invoker:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies an unconstrained string parameter retains the complete runtime builtin fallback.
#[test]
fn test_dynamic_string_callable_unknown_input_keeps_open_builtin_fallback() {
    let source = r#"<?php
function invoke_named(string $callback): mixed {
    return $callback("MiXeD");
}
echo invoke_named("strtoupper");
"#;
    assert_eq!(compile_and_run(source), "MIXED");

    let dir = make_cli_test_dir("elephc_callable_open_builtin_set");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        global_callable_artifact_count(&user_asm, "callable_builtin") > 2,
        "an open runtime string must preserve the broad builtin fallback:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies direct string-variable calls can resolve public static method callback names.
#[test]
fn test_direct_dynamic_string_static_method_callback() {
    let out = compile_and_run(
        r#"<?php
class Formatter {
    public static function wrap(string $value): string {
        return "[" . $value . "]";
    }
}
$callback = "Formatter::wrap";
echo $callback("ok");
"#,
    );
    assert_eq!(out, "[ok]");
}

/// Verifies runtime string direct calls preserve source variables for by-reference parameters.
#[test]
fn test_direct_dynamic_string_callback_preserves_by_ref_argument() {
    let out = compile_and_run(
        r#"<?php
function bump(&$value) {
    $value = $value + 1;
}
$callback = "BUMP";
$value = 10;
$callback($value);
echo $value;
"#,
    );
    assert_eq!(out, "11");
}

/// Verifies direct runtime string calls apply descriptor names and defaults at invocation time.
#[test]
fn test_direct_dynamic_string_callback_named_args_use_descriptor_metadata() {
    let out = compile_and_run(
        r#"<?php
function stamp($prefix = "id", $value = 1): string {
    return $prefix . ":" . $value;
}
$callback = "STAMP";
echo $callback(value: 7);
"#,
    );
    assert_eq!(out, "id:7");
}

/// Verifies call_user_func() keeps unknown callable-parameter results boxed as Mixed.
#[test]
fn test_call_user_func_callable_param_string_result_remains_mixed() {
    let out = compile_and_run(
        r#"<?php
function run(callable $cb): void {
    $value = call_user_func($cb, "Ada");
    echo $value;
}
run(function(string $name): string {
    return "Hi " . $name;
});
"#,
    );
    assert_eq!(out, "Hi Ada");
}

/// Verifies direct static-method callable arrays invoke through descriptor metadata.
#[test]
fn test_direct_callable_array_static_method_named_args_use_descriptor_invoker() {
    let source = r#"<?php
class Formatter {
    public static function stamp($prefix = "id", $value = 1, $suffix = "!"): string {
        return $prefix . ":" . $value . $suffix;
    }
}
$callback = [Formatter::class, "stamp"];
echo $callback(value: 7);
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "id:7!");

    let dir = make_cli_test_dir("elephc_direct_static_callable_array_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("descriptor_invoker_ready"),
        "direct static-method callable arrays should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies direct instance-method callable arrays read the receiver stored in the array.
#[test]
fn test_direct_callable_array_instance_method_preserves_stored_receiver() {
    let out = compile_and_run(
        r#"<?php
class Prefixer {
    public string $prefix = "";

    public function wrap(string $value = "Ada", string $suffix = "!"): string {
        return $this->prefix . $value . $suffix;
    }
}
$first = new Prefixer();
$first->prefix = "old:";
$callback = [$first, "wrap"];
$first = new Prefixer();
$first->prefix = "new:";
echo $callback(suffix: "?");
"#,
    );
    assert_eq!(out, "old:Ada?");
}

/// Verifies assigned instance-method callable arrays remain PHP array values.
#[test]
fn test_callable_array_instance_method_assignment_remains_array_value() {
    let out = compile_and_run(
        r#"<?php
class InspectableMethod {
    public function call(): string {
        return "called";
    }
}
$target = new InspectableMethod();
$callback = [$target, "call"];
echo $callback[1];
"#,
    );
    assert_eq!(out, "call");
}

/// Verifies direct instance-method callable arrays preserve by-reference arguments.
#[test]
fn test_direct_callable_array_instance_method_preserves_by_ref_argument() {
    let out = compile_and_run(
        r#"<?php
class Mutator {
    public function bump(&$value): void {
        $value = $value + 1;
    }
}
$mutator = new Mutator();
$callback = [$mutator, "bump"];
$value = 4;
$callback($value);
echo $value;
"#,
    );
    assert_eq!(out, "5");
}

/// Verifies runtime-selected instance callable arrays use descriptor metadata.
#[test]
fn test_runtime_callable_array_instance_method_named_args_use_descriptor_invoker() {
    let source = r#"<?php
class RuntimeFormatter {
    public function wrap(string $value = "fallback", string $suffix = "!"): string {
        return "<" . $value . $suffix . ">";
    }
}
function choose_runtime_method(string $name): string {
    return $name;
}
$formatter = new RuntimeFormatter();
$method = choose_runtime_method("WRAP");
$callback = [$formatter, $method];
echo $callback(suffix: "?");
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "<fallback?>");

    let dir = make_cli_test_dir("elephc_runtime_instance_callable_array_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_array_runtime_done") && user_asm.contains("callable_invoker"),
        "runtime-selected instance callable arrays should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies runtime-selected static callable arrays accept class and method strings.
#[test]
fn test_runtime_callable_array_static_method_parenthesized_call() {
    let out = compile_and_run(
        r#"<?php
class RuntimeLabeler {
    public static function stamp(string $prefix = "id", int $value = 1): string {
        return $prefix . ":" . $value;
    }
}
function choose_runtime_string(string $value): string {
    return $value;
}
$class = choose_runtime_string(RuntimeLabeler::class);
$method = choose_runtime_string("STAMP");
$callback = [$class, $method];
echo ($callback)(value: 9);
"#,
    );
    assert_eq!(out, "id:9");
}

/// Verifies runtime-selected instance callable arrays preserve by-reference arguments.
#[test]
fn test_runtime_callable_array_instance_method_preserves_by_ref_argument() {
    let out = compile_and_run(
        r#"<?php
class RuntimeMutator {
    public function bump(&$value): void {
        $value = $value + 1;
    }
}
function choose_runtime_method(string $name): string {
    return $name;
}
$mutator = new RuntimeMutator();
$method = choose_runtime_method("bump");
$callback = [$mutator, $method];
$value = 4;
$callback($value);
echo $value;
"#,
    );
    assert_eq!(out, "5");
}

/// Verifies runtime-selected literal instance callable arrays use descriptor metadata.
#[test]
fn test_runtime_literal_callable_array_instance_method_named_args_use_descriptor_invoker() {
    let source = r#"<?php
class RuntimeLiteralFormatter {
    public function wrap(string $value = "fallback", string $suffix = "!"): string {
        return "<" . $value . $suffix . ">";
    }
}
function choose_runtime_literal_method(string $name): string {
    return $name;
}
$formatter = new RuntimeLiteralFormatter();
echo ([$formatter, choose_runtime_literal_method("WRAP")])(suffix: "?");
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "<fallback?>");

    let dir = make_cli_test_dir("elephc_runtime_literal_instance_callable_array_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        // The literal may reach the selector through a temporary, which reads it as an ordinary
        // `array<mixed>`; either selector dispatches through the descriptor invoker.
        (user_asm.contains("runtime callable-array literal mixed selector")
            || user_asm.contains("runtime callable-array mixed selector"))
            && user_asm.contains("callable_invoker"),
        "runtime-selected literal instance callable arrays should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies runtime-selected literal static callable arrays accept class and method strings.
#[test]
fn test_runtime_literal_callable_array_static_method_parenthesized_call() {
    let out = compile_and_run(
        r#"<?php
class RuntimeLiteralLabeler {
    public static function stamp(string $prefix = "id", int $value = 1): string {
        return $prefix . ":" . $value;
    }
}
function choose_runtime_literal_string(string $value): string {
    return $value;
}
echo ([choose_runtime_literal_string(RuntimeLiteralLabeler::class), choose_runtime_literal_string("STAMP")])(value: 9);
"#,
    );
    assert_eq!(out, "id:9");
}

/// Verifies a literal static callable array can be invoked without grouping parentheses.
#[test]
fn test_literal_callable_array_static_method_direct_call() {
    let out = compile_and_run(
        r#"<?php
final class LiteralSubscriber {
    public static function getSubscribedEvents(): array {
        return ["event" => "ready"];
    }
}
$subscriber = LiteralSubscriber::class;
$events = [$subscriber, "getSubscribedEvents"]();
echo $events["event"];
"#,
    );
    assert_eq!(out, "ready");
}

/// Verifies first-class callable syntax normalizes an object-method callable array value.
#[test]
fn test_first_class_callable_from_runtime_array_value() {
    let out = compile_and_run(
        r#"<?php
final class ArrayCallableReceiver {
    public function render(string $value): string { return "<" . $value . ">"; }
}
$listener = [new ArrayCallableReceiver(), "render"];
$copy = $listener(...);
echo $copy("ready");
"#,
    );
    assert_eq!(out, "<ready>");
}

/// Verifies callable normalization dispatches to an invokable runtime subclass.
#[test]
fn test_first_class_callable_from_non_invokable_base_typed_receiver() {
    let out = compile_and_run(
        r#"<?php
class CallableBase {}
final class CallableChild extends CallableBase {
    public function __invoke(string $value): string { return "child:" . $value; }
}
function copyCallable(CallableBase $value): callable {
    if (is_callable($value)) {
        return $value(...);
    }
    return static fn (string $arg): string => "fallback:" . $arg;
}
echo copyCallable(new CallableChild())("ready");
"#,
    );
    assert_eq!(out, "child:ready");
}

/// Verifies an object universe without an invokable candidate fails at runtime, not compilation.
#[test]
fn test_first_class_callable_from_non_invokable_object_is_runtime_fatal() {
    let out = compile_and_run_capture(
        r#"<?php
final class PlainCallableCandidate {}
$value = new PlainCallableCandidate();
$copy = $value(...);
echo "unreachable";
"#,
    );
    assert!(!out.success, "non-invokable callable creation must fail");
    assert_eq!(out.stdout, "");
}

/// Verifies a runtime string callback can select the standard object class-name operation.
#[test]
fn test_array_map_runtime_get_class_callback() {
    let out = compile_and_run(
        r#"<?php
final class RuntimeClassNameA {}
final class RuntimeClassNameB {}
$callback = "get_class";
echo implode("|", array_map($callback, [new RuntimeClassNameA(), new RuntimeClassNameB()]));
"#,
    );
    assert_eq!(out, "RuntimeClassNameA|RuntimeClassNameB");
}

/// Verifies runtime-selected literal instance callable arrays preserve by-reference arguments.
#[test]
fn test_runtime_literal_callable_array_instance_method_preserves_by_ref_argument() {
    let out = compile_and_run(
        r#"<?php
class RuntimeLiteralMutator {
    public function bump(&$value): int {
        $value = $value + 1;
        return $value;
    }
}
function choose_runtime_literal_method(string $name): string {
    return $name;
}
$mutator = new RuntimeLiteralMutator();
$value = 4;
echo ([$mutator, choose_runtime_literal_method("bump")])($value);
echo ":";
echo $value;
"#,
    );
    assert_eq!(out, "5:5");
}

/// Verifies runtime-selected literal callable arrays evaluate receiver slots once before call args.
#[test]
fn test_runtime_literal_callable_array_instance_method_preserves_receiver_evaluation_order() {
    let out = compile_and_run(
        r#"<?php
class RuntimeLiteralPrefixer {
    public string $prefix = "";

    public function wrap(string $value = "Ada", string $suffix = "!"): string {
        return $this->prefix . $value . $suffix;
    }
}
function make_runtime_literal_prefixer(): RuntimeLiteralPrefixer {
    echo "make|";
    $prefixer = new RuntimeLiteralPrefixer();
    $prefixer->prefix = "old:";
    return $prefixer;
}
function choose_runtime_literal_method_order(string $name): string {
    echo "method|";
    return $name;
}
function runtime_literal_suffix(): string {
    echo "arg|";
    return "?";
}
echo ([make_runtime_literal_prefixer(), choose_runtime_literal_method_order("wrap")])(suffix: runtime_literal_suffix());
"#,
    );
    assert_eq!(out, "make|method|arg|old:Ada?");
}

/// Verifies parenthesized callable-array variables use the same descriptor invoker path.
#[test]
fn test_parenthesized_callable_array_static_method_expr_call() {
    let out = compile_and_run(
        r#"<?php
class Formatter {
    public static function wrap(string $value): string {
        return "[" . $value . "]";
    }
}
$callback = [Formatter::class, "wrap"];
echo ($callback)("ok");
"#,
    );
    assert_eq!(out, "[ok]");
}

/// Verifies literal static-method callable arrays invoke through descriptor metadata.
#[test]
fn test_literal_callable_array_static_method_named_args_use_descriptor_invoker() {
    let source = r#"<?php
class Formatter {
    public static function stamp($prefix = "id", $value = 1, $suffix = "!"): string {
        return $prefix . ":" . $value . $suffix;
    }
}
echo ([Formatter::class, "stamp"])(value: 7);
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "id:7!");

    let dir = make_cli_test_dir("elephc_literal_static_callable_array_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("descriptor_invoker_ready"),
        "literal static-method callable arrays should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies literal instance-method callable arrays evaluate the receiver before call arguments.
#[test]
fn test_literal_callable_array_instance_method_preserves_receiver_evaluation_order() {
    let out = compile_and_run(
        r#"<?php
class Prefixer {
    public string $prefix = "";

    public function wrap(string $value = "Ada", string $suffix = "!"): string {
        return $this->prefix . $value . $suffix;
    }
}
function replace_prefixer(&$target): string {
    $target = new Prefixer();
    $target->prefix = "new:";
    return "?";
}
$first = new Prefixer();
$first->prefix = "old:";
echo ([$first, "wrap"])(suffix: replace_prefixer($first));
"#,
    );
    assert_eq!(out, "old:Ada?");
}

/// Verifies literal instance-method callable arrays preserve by-reference arguments.
#[test]
fn test_literal_callable_array_instance_method_preserves_by_ref_argument() {
    let out = compile_and_run(
        r#"<?php
class Mutator {
    public function bump(&$value): int {
        $value = $value + 1;
        return $value;
    }
}
$mutator = new Mutator();
$value = 4;
echo ([$mutator, "bump"])($value);
echo ":";
echo $value;
"#,
    );
    assert_eq!(out, "5:5");
}

/// Verifies direct invokable object variables invoke through a valid dispatch path.
#[test]
fn test_direct_invokable_object_variable_named_args_use_descriptor_invoker() {
    let source = r#"<?php
class Runner {
    public function __invoke(string $value = "fallback", string $suffix = "!"): string {
        return $value . $suffix;
    }
}
$runner = new Runner();
echo $runner(suffix: "?");
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "fallback?");

    let dir = make_cli_test_dir("elephc_direct_invokable_object_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        asm_has_invokable_object_call(&user_asm, "Runner"),
        "direct invokable object variables should route through an invokable dispatch path:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies parenthesized invokable object variables use a valid dispatch path.
#[test]
fn test_parenthesized_invokable_object_variable_named_args_use_descriptor_invoker() {
    let source = r#"<?php
class Runner {
    public function __invoke(string $value = "fallback", string $suffix = "!"): string {
        return $value . $suffix;
    }
}
$runner = new Runner();
echo ($runner)(suffix: "?");
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "fallback?");

    let dir = make_cli_test_dir("elephc_parenthesized_invokable_object_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        asm_has_invokable_object_call(&user_asm, "Runner"),
        "parenthesized invokable object variables should route through an invokable dispatch path:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies loaded invokable object expressions invoke through a valid dispatch path.
#[test]
fn test_loaded_invokable_object_expr_named_args_use_descriptor_invoker() {
    let source = r#"<?php
class LoadedRunner {
    public function __invoke(string $value = "fallback", string $suffix = "!"): string {
        return $value . $suffix;
    }
}
echo (new LoadedRunner())(suffix: "?");
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "fallback?");

    let dir = make_cli_test_dir("elephc_loaded_invokable_object_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        asm_has_invokable_object_call(&user_asm, "LoadedRunner"),
        "loaded invokable object expressions should route through an invokable dispatch path:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies loaded invokable object descriptor calls preserve by-reference arguments.
#[test]
fn test_loaded_invokable_object_expr_preserves_by_ref_argument() {
    let out = compile_and_run(
        r#"<?php
class LoadedMutator {
    public function __invoke(int &$value): int {
        $value = $value + 2;
        return $value;
    }
}
$value = 3;
echo (new LoadedMutator())($value);
echo ":";
echo $value;
"#,
    );
    assert_eq!(out, "5:5");
}

/// Verifies loaded invokable object descriptor calls evaluate receiver before arguments.
#[test]
fn test_loaded_invokable_object_expr_preserves_receiver_evaluation_order() {
    let out = compile_and_run(
        r#"<?php
class LoadedOrderRunner {
    public string $prefix = "";

    public function __invoke(string $value = "Ada", string $suffix = "!"): string {
        return $this->prefix . $value . $suffix;
    }
}
function make_loaded_order_runner(): LoadedOrderRunner {
    echo "make|";
    $runner = new LoadedOrderRunner();
    $runner->prefix = "old:";
    return $runner;
}
function loaded_order_suffix(): string {
    echo "arg|";
    return "?";
}
echo (make_loaded_order_runner())(suffix: loaded_order_suffix());
"#,
    );
    assert_eq!(out, "make|arg|old:Ada?");
}

/// Verifies direct invokable object variables preserve by-reference arguments.
#[test]
fn test_direct_invokable_object_variable_preserves_by_ref_argument() {
    let out = compile_and_run(
        r#"<?php
class Mutator {
    public function __invoke(int &$value): int {
        $value = $value + 2;
        return $value;
    }
}
$mutator = new Mutator();
$value = 3;
echo $mutator($value);
echo ":";
echo $value;
"#,
    );
    assert_eq!(out, "5:5");
}

/// Verifies that callable by ref parameter dereferences descriptor before call.
#[test]
fn test_callable_by_ref_parameter_dereferences_descriptor_before_call() {
    let out = compile_and_run(
        r#"<?php
function run(callable &$cb) {
    echo $cb(4);
}
$cb = function($n) { return $n + 3; };
run($cb);
"#,
    );
    assert_eq!(out, "7");
}

/// Verifies that closure via function parameter preserves signature.
#[test]
fn test_closure_via_function_parameter_preserves_signature() {
    // Verifies that a closure passed as a function argument can be called inside
    // that function and returns the correct value.
    // Fixture: closure captured by `$ok`, passed to `call_it()`, invoked with `"4"`.
    let out = compile_and_run(
        r#"<?php
$ok = function($n) { return "v" . $n; };
function call_it($fn) { return $fn("4"); }
echo call_it($ok);
"#,
    );
    assert_eq!(out, "v4");
}

// --- First-class callable variable short-circuit (PHP 8.5 pipe opt) ---

/// Verifies that fcc variable function target direct call.
#[test]
fn test_fcc_variable_function_target_direct_call() {
    // Verifies that a user-defined function used as FCC target calls correctly via direct call syntax.
    // Fixture: `function triple(int $n): int { return $n * 3; }` called as `$cb(14)` where `$cb = triple(...)`.
    let out = compile_and_run(
        r#"<?php
function triple(int $n): int { return $n * 3; }
$cb = triple(...);
echo $cb(14);
"#,
    );
    assert_eq!(out, "42");
}

/// Verifies that first-class callable syntax can copy an existing callable descriptor.
#[test]
fn test_first_class_callable_from_callable_variable() {
    let out = compile_and_run(
        r#"<?php
function triple_copy(int $n): int { return $n * 3; }
$original = triple_copy(...);
$copy = $original(...);
echo $copy(14);
"#,
    );
    assert_eq!(out, "42");
}

/// Verifies first-class callable syntax applies to a CALL RESULT, not just a name or a variable:
/// `$obj->method()(...)` and `f()(...)` take the Closure out of whatever the call returned.
/// Symfony's `ErrorListener::onControllerArguments()` reaches `ReflectionFunction` through
/// `$event->getController()(...)`, which used to fail to parse with "Unexpected token: RParen".
/// PHP outputs "8|15".
#[test]
fn test_first_class_callable_from_call_result() {
    let out = compile_and_run(
        r#"<?php
class Holder {
    public function get(): callable { return static fn (int $n): int => $n * 2; }
}
function factory(): callable { return static fn (int $n): int => $n * 3; }

$holder = new Holder();
$fromMethod = $holder->get()(...);
$fromFunction = factory()(...);
echo $fromMethod(4), "|", $fromFunction(5);
"#,
    );
    assert_eq!(out, "8|15");
}

/// Verifies a callable-typed constructor parameter can copy an incoming closure descriptor.
#[test]
fn test_first_class_callable_from_callable_parameter_closure() {
    let out = compile_and_run(
        r#"<?php
final class CallableParameterCopy {
    private \Closure $copy;

    public function __construct(callable $source) {
        $this->copy = $source(...);
    }

    public function run(): string {
        $copy = $this->copy;
        return $copy();
    }
}

$copy = new CallableParameterCopy(static fn (): string => "ready");
echo $copy->run();
"#,
    );
    assert_eq!(out, "ready");
}

/// Verifies a runtime builtin name accepts arguments forwarded from a mixed variadic parameter.
#[test]
fn test_dynamic_string_builtin_from_mixed_variadic_forwarding() {
    let out = compile_and_run(
        r#"<?php
function invoke_runtime_builtin(string $name, mixed ...$args): mixed {
    return $name(...$args);
}

$created = invoke_runtime_builtin("mkdir", "runtime-dir", 0777, true);
invoke_runtime_builtin("file_put_contents", "runtime-dir/source.txt", "payload");
$content = invoke_runtime_builtin("file_get_contents", "runtime-dir/source.txt");
$perms = invoke_runtime_builtin("fileperms", "runtime-dir/source.txt");
$touched = invoke_runtime_builtin("touch", "runtime-dir/source.txt");
$chmod = invoke_runtime_builtin("chmod", "runtime-dir/source.txt", 0644);
$renamed = invoke_runtime_builtin("rename", "runtime-dir/source.txt", "runtime-dir/renamed.txt");
$handle = invoke_runtime_builtin("fopen", "runtime-dir/renamed.txt", "r");
$closed = invoke_runtime_builtin("fclose", $handle);
$unlinked = invoke_runtime_builtin("unlink", "runtime-dir/renamed.txt");
$removed = invoke_runtime_builtin("rmdir", "runtime-dir");
$temporary = invoke_runtime_builtin("tempnam", sys_get_temp_dir(), "elephc-callable-");
$temporaryRemoved = invoke_runtime_builtin("unlink", $temporary);

echo $created
    && "payload" === $content
    && is_int($perms)
    && $touched
    && $chmod
    && $renamed
    && is_resource($handle)
    && $closed
    && $unlinked
    && $removed
    && is_string($temporary)
    && $temporaryRemoved
    ? "ready"
    : "bad";
"#,
    );
    assert_eq!(out, "ready");
}

/// Verifies that `$this(...)` dispatches `__invoke` supplied by a runtime subclass.
#[test]
fn test_first_class_callable_this_uses_runtime_subclass_invoke() {
    let out = compile_and_run(
        r#"<?php
class CallableBase {
    public function closure(): callable { return $this(...); }
}
class CallableChild extends CallableBase {
    public function __invoke(int $n): int { return $n + 2; }
}
$instance = new CallableChild();
$callback = $instance->closure();
echo $callback(40);
"#,
    );
    assert_eq!(out, "42");
}

/// Verifies that fcc variable builtin function target direct call.
#[test]
fn test_fcc_variable_builtin_function_target_direct_call() {
    // Verifies that a builtin function used as FCC target calls correctly via direct call syntax.
    // Fixture: `$cb = strtoupper(...)`, invoked with `"hello"`.
    let out = compile_and_run(
        r#"<?php
$cb = strtoupper(...);
echo $cb("hello");
"#,
    );
    assert_eq!(out, "HELLO");
}

/// Verifies that fcc variable reassignment clears target.
#[test]
fn test_fcc_variable_reassignment_clears_target() {
    // Verifies that reassigning an FCC variable to a regular closure causes subsequent
    // calls to use the closure wrapper path, not the stale Function short-circuit.
    // Fixture: `$cb` first bound to `double(...)`, then rebound to an anonymous function;
    // final call `$cb(5)` returns `5 + 100 = 105`.
    let out = compile_and_run(
        r#"<?php
function double(int $n): int { return $n * 2; }
$cb = double(...);
$cb = function (int $n): int { return $n + 100; };
echo $cb(5);
"#,
    );
    assert_eq!(out, "105");
}

/// Verifies that fcc variable via pipe short circuits.
#[test]
fn test_fcc_variable_via_pipe_short_circuits() {
    // Verifies that an FCC variable can be called via the pipe operator with correct short-circuit behavior.
    // Fixture: `$cb = quad(...)` (function returning `$n * 4`), called as `6 |> $cb`.
    let out = compile_and_run(
        r#"<?php
function quad(int $n): int { return $n * 4; }
$cb = quad(...);
echo 6 |> $cb;
"#,
    );
    assert_eq!(out, "24");
}

/// Verifies that fcc variable instance method target direct call.
#[test]
fn test_fcc_variable_instance_method_target_direct_call() {
    // Verifies that an instance method FCC target calls correctly via direct call syntax.
    // Fixture: `$b = new Bumper(10)`, `$cb = $b->apply(...)`, `$cb(5)` returns `5 + 10`.
    let out = compile_and_run(
        r#"<?php
class Bumper {
    private int $bump;
    public function __construct(int $bump) { $this->bump = $bump; }
    public function apply(int $n): int { return $n + $this->bump; }
}
$b = new Bumper(10);
$cb = $b->apply(...);
echo $cb(5);
"#,
    );
    assert_eq!(out, "15");
}

/// Verifies that fcc variable instance method via pipe short circuits.
#[test]
fn test_fcc_variable_instance_method_via_pipe_short_circuits() {
    // Verifies that an instance method FCC variable can be called via the pipe operator with correct short-circuit.
    // Fixture: `$m = new Multiplier(7)`, `$cb = $m->times(...)`, `6 |> $cb` returns `42`.
    let out = compile_and_run(
        r#"<?php
class Multiplier {
    public function __construct(private int $factor) {}
    public function times(int $n): int { return $n * $this->factor; }
}
$m = new Multiplier(7);
$cb = $m->times(...);
echo 6 |> $cb;
"#,
    );
    assert_eq!(out, "42");
}

/// Verifies that fcc variable static method named target direct call.
#[test]
fn test_fcc_variable_static_method_named_target_direct_call() {
    // Verifies that a statically-namespaced method FCC target (Class::method(...)) calls correctly.
    // Fixture: `$cb = Calc::quad(...)`, `$cb(5)` returns `20`.
    let out = compile_and_run(
        r#"<?php
class Calc {
    public static function quad(int $n): int { return $n * 4; }
}
$cb = Calc::quad(...);
echo $cb(5);
"#,
    );
    assert_eq!(out, "20");
}

/// Verifies that fcc variable static method via pipe short circuits.
#[test]
fn test_fcc_variable_static_method_via_pipe_short_circuits() {
    // Verifies that a statically-namespaced method FCC target can be called via the pipe operator.
    // Fixture: `$cb = Calc::add10(...)`, `7 |> $cb` returns `17`.
    let out = compile_and_run(
        r#"<?php
class Calc {
    public static function add10(int $n): int { return $n + 10; }
}
$cb = Calc::add10(...);
echo 7 |> $cb;
"#,
    );
    assert_eq!(out, "17");
}

/// Verifies that fcc variable self static method target short circuits.
#[test]
fn test_fcc_variable_self_static_method_target_short_circuits() {
    // Verifies that `self::method(...)` FCC short-circuits to the lexically enclosing class method.
    // Fixture: `Marker::wrap()` creates `$cb = self::tag(...)`, calls `$cb("ok")` → `"[ok]"`.
    let out = compile_and_run(
        r#"<?php
class Marker {
    public static function tag(string $s): string { return "[" . $s . "]"; }
    public static function wrap(string $s): string {
        $cb = self::tag(...);
        return $cb($s);
    }
}
echo Marker::wrap("ok");
"#,
    );
    assert_eq!(out, "[ok]");
}

/// Verifies that fcc variable parent static method target short circuits.
#[test]
fn test_fcc_variable_parent_static_method_target_short_circuits() {
    // Verifies that `parent::method(...)` FCC short-circuits to the parent class method.
    // Fixture: `Child::viaParent()` creates `$cb = parent::name(...)`, calls `$cb()` → `"Base"`.
    let out = compile_and_run(
        r#"<?php
class Base {
    public static function name(): string { return "Base"; }
}
class Child extends Base {
    public static function name(): string { return "Child"; }
    public static function viaParent(): string {
        $cb = parent::name(...);
        return $cb();
    }
}
echo Child::viaParent();
"#,
    );
    assert_eq!(out, "Base");
}

/// Verifies that fcc variable static receiver short circuits with late static binding.
#[test]
fn test_fcc_variable_static_receiver_short_circuits_with_late_static_binding() {
    // Verifies that `static::method(...)` FCC preserves late static binding via the called-class chain
    // (reuses `__elephc_called_class_id` without a closure trampoline). Fixture: `B::describe()` calls
    // `static::name()` through an FCC; B's override is selected, returning `"B"`.
    let out = compile_and_run(
        r#"<?php
class A {
    public static function name(): string { return "A"; }
    public static function describe(): string {
        $cb = static::name(...);
        return $cb();
    }
}
class B extends A {
    public static function name(): string { return "B"; }
}
echo B::describe();
"#,
    );
    assert_eq!(out, "B");
}

/// Verifies that fcc variable static receiver in instance method resolves via this.
#[test]
fn test_fcc_variable_static_receiver_in_instance_method_resolves_via_this() {
    // Verifies that `static::method(...)` FCC created inside an instance method resolves via `$this`
    // at runtime (falls through `__elephc_fcc_called_class_id` → `__elephc_called_class_id` →
    // `__elephc_fcc_this` → `this`). Fixture: `B::describe()` returns `"B"` via late static binding.
    let out = compile_and_run(
        r#"<?php
class A {
    public static function name(): string { return "A"; }
    public function describe(): string {
        $cb = static::name(...);
        return $cb();
    }
}
class B extends A {
    public static function name(): string { return "B"; }
}
$obj = new B();
echo $obj->describe();
"#,
    );
    assert_eq!(out, "B");
}

/// Verifies that fcc variable static receiver chained pipe.
#[test]
fn test_fcc_variable_static_receiver_chained_pipe() {
    // Verifies that `static::method(...)` FCC combined with the pipe operator works correctly.
    // Fixture: `Caps::go("ok")` creates `$cb = static::shout(...)`, pipes `$s |> $cb` → `"OK"`.
    let out = compile_and_run(
        r#"<?php
class Caps {
    public static function shout(string $s): string { return strtoupper($s); }
    public static function go(string $s): string {
        $cb = static::shout(...);
        return $s |> $cb;
    }
}
echo Caps::go("ok");
"#,
    );
    assert_eq!(out, "OK");
}

// --- Defensive: FCC stored outside a local (array/property) ---
// The optimisation only tracks FCC targets for direct local assignments. When the
// callable is materialised in an array element or an object property, retrieving
// it back into a local goes through the closure wrapper path (the assignment
// `$cb = $arr[0]` resets `first_class_callable_targets[$cb]` because the RHS is
// `ExprKind::ArrayAccess`, not a `FirstClassCallable` or callable `Variable`).
// These tests pin the runtime behaviour so a future refinement that extends the
// tracking to those storages cannot accidentally regress the fallback semantics.

/// Verifies that fcc indirect via array element through local runs.
#[test]
fn test_fcc_indirect_via_array_element_through_local_runs() {
    // Verifies that an FCC stored in an array element and fetched back into a local
    // still calls correctly (goes through the closure wrapper fallback path).
    // Fixture: `tripler(...)` stored in `$arr[0]`, fetched into `$cb`, called with `7`.
    let out = compile_and_run(
        r#"<?php
function tripler(int $n): int { return $n * 3; }
$arr = [tripler(...)];
$cb = $arr[0];
echo $cb(7);
"#,
    );
    assert_eq!(out, "21");
}

/// Verifies method FCC descriptors invoked directly from array elements preserve captured receivers.
#[test]
fn test_fcc_method_direct_array_element_preserves_captured_receiver() {
    let source = r#"<?php
class FccArrayPrefixer {
    public string $prefix = "";

    public function wrap(string $name): string {
        return $this->prefix . $name;
    }
}

$first = new FccArrayPrefixer();
$first->prefix = "first:";
$second = new FccArrayPrefixer();
$second->prefix = "second:";
$callbacks = [$first->wrap(...)];
$first = $second;
echo $callbacks[0]("Ada");
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "first:Ada");
}

/// Verifies static FCC descriptors invoked directly from array elements preserve late-static binding.
#[test]
fn test_fcc_static_direct_array_element_preserves_late_static_binding() {
    let source = r#"<?php
class FccArrayBase {
    public static function name(): string {
        return "base";
    }

    public static function make(): callable {
        $callbacks = [static::name(...)];
        return $callbacks[0];
    }
}

class FccArrayChild extends FccArrayBase {
    public static function name(): string {
        return "child";
    }
}

$callback = FccArrayChild::make();
echo $callback();
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "child");
}

/// Verifies returned method FCC descriptors preserve captured receivers on immediate calls.
#[test]
fn test_returned_method_fcc_immediate_call_preserves_captured_receiver() {
    let source = r#"<?php
class ReturnedFccPrefixer {
    public string $prefix = "";

    public function wrap(string $name): string {
        return $this->prefix . $name;
    }
}

function make_returned_fcc(): callable {
    $first = new ReturnedFccPrefixer();
    $first->prefix = "first:";
    $second = new ReturnedFccPrefixer();
    $second->prefix = "second:";
    $callback = $first->wrap(...);
    $first = $second;
    return $callback;
}

echo make_returned_fcc()("Ada");
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "first:Ada");

    let dir = make_cli_test_dir("elephc_returned_method_fcc_immediate_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_invoker"),
        "returned callable descriptors should route immediate calls through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies that fcc method complex receiver via local workaround runs.
#[test]
fn test_fcc_method_complex_receiver_via_local_workaround_runs() {
    // Verifies the documented workaround for complex receiver FCC: copy the chained receiver to a
    // local first, then create the FCC against that local. Fixture: `$inner = $o->inner`,
    // `$cb = $inner->apply(...)`, piped call `7 |> $cb` returns `17`.
    let out = compile_and_run(
        r#"<?php
class Inner {
    public function __construct(private int $bump) {}
    public function apply(int $n): int { return $n + $this->bump; }
}
class Outer {
    public Inner $inner;
    public function __construct(int $bump) { $this->inner = new Inner($bump); }
}
$o = new Outer(10);
$inner = $o->inner;
$cb = $inner->apply(...);
echo 7 |> $cb;
"#,
    );
    assert_eq!(out, "17");
}

/// Verifies that fcc indirect via assoc array value through local runs.
#[test]
fn test_fcc_indirect_via_assoc_array_value_through_local_runs() {
    // Verifies that an FCC stored in an associative-array value and fetched back into a local
    // calls correctly (closure wrapper fallback path). Fixture: `doubler(...)` stored as
    // `["double" => doubler(...)]`, fetched via `$reg["double"]`, called with `9`.
    let out = compile_and_run(
        r#"<?php
function doubler(int $n): int { return $n * 2; }
$reg = ["double" => doubler(...)];
$cb = $reg["double"];
echo $cb(9);
"#,
    );
    assert_eq!(out, "18");
}

/// Verifies that closure fetched from object property through method runs.
#[test]
fn test_closure_fetched_from_object_property_through_method_runs() {
    // Verifies that a closure stored in an object property and fetched via a method call
    // can still be invoked correctly. Fixture: `Box` holds `$cb`; `fetch()` returns it;
    // `invoke($b->fetch(), 5)` returns `5 + 7 = 12`.
    let out = compile_and_run(
        r#"<?php
class Box {
    public $cb;

    public function __construct($cb) {
        $this->cb = $cb;
    }

    public function fetch() {
        return $this->cb;
    }
}

function invoke($cb, $x) {
    return $cb($x);
}

$b = new Box(function($x) { return $x + 7; });
echo invoke($b->fetch(), 5);
"#,
    );
    assert_eq!(out, "12");
}

/// Verifies that fcc variable static method named target preserves late static binding.
#[test]
fn test_fcc_variable_static_method_named_target_preserves_late_static_binding() {
    // Verifies that a Named static-method FCC target (B::describe(...)) preserves late static
    // binding when the FCC is called. Fixture: `B::describe()` calls `static::name()` returning `"B"`.
    let out = compile_and_run(
        r#"<?php
class A {
    public static function name(): string { return "A"; }
    public static function describe(): string { return static::name(); }
}
class B extends A {
    public static function name(): string { return "B"; }
}
$cb = B::describe(...);
echo $cb();
"#,
    );
    assert_eq!(out, "B");
}

/// Regression for #487: a value the register allocator parks in a callee-saved register
/// across an indirect callable invoke (here the loaded LHS of `$acc += $f()`) must survive
/// the call. The generated descriptor-invoker trampoline used callee-saved registers as
/// scratch without saving them, so the accumulator read back as the trampoline's leftover
/// (the empty args-array length, 0) and only the last call's value survived.
#[test]
fn test_compound_assign_closure_call_rhs_accumulates() {
    let out = compile_and_run(
        r#"<?php
$f = function (): int { return 4; };
$acc = 0;
for ($n = 0; $n < 20; $n++) { $acc += $f(); }
echo $acc;
"#,
    );
    assert_eq!(out, "80");
}

/// Regression for #487: same defect through a callable string and a first-class callable,
/// with subtraction and multiplication (any operator whose LHS lives across the invoke).
#[test]
fn test_compound_assign_indirect_call_rhs_operators() {
    let out = compile_and_run(
        r#"<?php
function four(): int { return 4; }
$byName = 'four';
$fcc = four(...);
$a = 100;
for ($n = 0; $n < 20; $n++) { $a -= $byName(); }
$m = 1;
for ($n = 0; $n < 5; $n++) { $m *= $fcc(); }
echo $a, "|", $m;
"#,
    );
    assert_eq!(out, "20|1024");
}

/// Regression for #487: the non-compound spelling and a property target exercise the same
/// live-across-invoke registers.
#[test]
fn test_value_live_across_closure_invoke_survives() {
    let out = compile_and_run(
        r#"<?php
class Box { public int $p = 0; }
$f = function (): int { return 4; };
$acc = 0;
$b = new Box();
for ($n = 0; $n < 20; $n++) {
    $acc = $acc + $f();
    $b->p += $f();
}
echo $acc, "|", $b->p;
"#,
    );
    assert_eq!(out, "80|80");
}

/// Verifies that indirect calls with float overflow arguments use only volatile FP scratch state.
#[test]
fn test_indirect_float_overflow_uses_volatile_scratch() {
    let dir = make_cli_test_dir("elephc_indirect_float_overflow_volatile_scratch");
    let (user_asm, _runtime_asm, required_libraries) = compile_source_to_asm_with_options(
        r#"<?php
$sum = function(
    float $a, float $b, float $c, float $d, float $e,
    float $f, float $g, float $h, float $i
): float {
    return $a + $b + $c + $d + $e + $f + $g + $h + $i;
};
echo $sum(1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0);
"#,
        &dir,
        8_388_608,
        false,
        false,
    );

    match target().arch {
        Arch::AArch64 => {
            assert!(
                user_asm.contains("d31"),
                "AArch64 float overflow should exercise d31 staging:\n{}",
                user_asm
            );
            assert!(
                !user_asm.contains("d15"),
                "AArch64 call lowering must preserve callee-saved d15:\n{}",
                user_asm
            );
        }
        Arch::X86_64 => assert!(
            user_asm.contains("xmm15"),
            "x86_64 float overflow should exercise xmm15 staging:\n{}",
            user_asm
        ),
    }

    let out = assemble_and_run(
        &user_asm,
        get_runtime_obj(),
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );
    assert_eq!(out, "45");

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies that `call_user_func` dispatches a boxed-Mixed callback by runtime tag.
///
/// A callable stored in a `mixed` property is read back boxed, so the checker sees
/// a Mixed callback and the backend routes it through `callable_descriptor_invoke`,
/// which unboxes and dispatches on the runtime tag: a string function name (tag 1)
/// through the per-candidate function lookup, and a closure descriptor (tag 10)
/// directly. This is the mechanism the legacy 6-callable `session_set_save_handler`
/// form relies on. Fixture registers one of each kind and expects both to invoke.
#[test]
fn test_call_user_func_dispatches_boxed_mixed_string_and_closure_callback() {
    let out = compile_and_run(
        r#"<?php
function ext_reader(string $id): string { return "S:" . $id; }
class Adapter {
    public mixed $cb;
    public function __construct(mixed $cb) { $this->cb = $cb; }
    public function run(string $id): string { return (string)call_user_func($this->cb, $id); }
}
function make(mixed $cb): string {
    $a = new Adapter($cb);
    return $a->run("id");
}
echo make('ext_reader');
echo make(function (string $id): string { return "C:" . $id; });
"#,
    );
    assert_eq!(out, "S:idC:id");
}

/// Verifies that `call_user_func` dispatches a boxed-Mixed `[$obj, "method"]` callback.
///
/// An `[$obj, "method"]` array stored in a `mixed` property boxes to a runtime Mixed
/// cell (indexed-array tag 4), so the checker sees a Mixed callback and the backend
/// routes it through `callable_descriptor_invoke`. Regression: the boxed-array tag
/// used to fall through to the "not callable" fatal; it now re-unboxes the array,
/// fills the receiver/method selector slots, and dispatches the matching public
/// instance method by runtime class-id — the form PHP session save handlers use.
#[test]
fn test_call_user_func_dispatches_boxed_mixed_instance_method_array_callback() {
    let out = compile_and_run(
        r#"<?php
class Handler {
    public function greet(string $id): string { return "H:" . $id; }
}
class Adapter {
    public mixed $cb;
    public function __construct(mixed $cb) { $this->cb = $cb; }
    public function run(string $id): string { return (string)call_user_func($this->cb, $id); }
}
function make(mixed $cb): string {
    $a = new Adapter($cb);
    return $a->run("id");
}
$h = new Handler();
echo make([$h, 'greet']);
"#,
    );
    assert_eq!(out, "H:id");
}

/// Verifies boxed-Mixed callbacks dispatch invokable objects and static method
/// arrays instead of treating those valid PHP callable forms as non-callable.
#[test]
fn test_call_user_func_dispatches_boxed_mixed_invokable_and_static_callbacks() {
    let out = compile_and_run_capture(
        r#"<?php
class Handler {
    public function __invoke(string $id): string { return "I:" . $id; }
    public static function greet(string $id): string { return "S:" . $id; }
}
class Adapter {
    public mixed $cb;
    public function __construct(mixed $cb) { $this->cb = $cb; }
    public function run(string $id): string { return (string)call_user_func($this->cb, $id); }
}
function dispatch(mixed $cb): string {
    $adapter = new Adapter($cb);
    return $adapter->run("id");
}
echo dispatch(new Handler());
echo dispatch(["Handler", "greet"]);
"#,
    );
    assert!(
        out.success,
        "callable dispatch failed: stdout={:?} stderr={:?}",
        out.stdout,
        out.stderr
    );
    assert_eq!(out.stdout, "I:idS:id");
}

/// Verifies linear composite tables resolve instance, static, and invokable callbacks.
#[test]
fn test_open_mixed_callable_shapes_use_linear_composite_lookup() {
    let mut source = "<?php\n".to_string();
    for index in 0..10 {
        source.push_str(&format!(
            "class Lookup{index} {{\n\
             public function run(string $id): string {{ return \"I{index}:\" . $id; }}\n\
             public static function stat(string $id): string {{ return \"S{index}:\" . $id; }}\n\
             public function __invoke(string $id): string {{ return \"V{index}:\" . $id; }}\n\
             }}\n"
        ));
    }
    source.push_str(
        r#"
function dispatch_lookup(mixed $callback): string {
    return (string)call_user_func($callback, "id");
}
$receiver = new Lookup9();
echo dispatch_lookup([$receiver, "RUN"]);
echo "|";
echo dispatch_lookup(["\\LOOKUP8", "STAT"]);
echo "|";
echo dispatch_lookup(new Lookup7());
"#,
    );
    let out = compile_and_run_capture(&source);
    assert!(
        out.success,
        "composite callable lookup failed: stdout={:?} stderr={:?}",
        out.stdout,
        out.stderr
    );
    assert_eq!(out.stdout, "I9:id|S8:id|V7:id");
}

/// Verifies an invokable universe above 256 entries executes through the hash resolver.
#[test]
fn test_open_mixed_invokable_shape_uses_hashed_composite_lookup() {
    let mut source = r#"<?php
class HashLookupBase {
    public function __invoke(string $id): string { return "H:" . $id; }
}
"#
    .to_string();
    for index in 0..257 {
        source.push_str(&format!(
            "class HashLookup{index} extends HashLookupBase {{}}\n"
        ));
    }
    source.push_str("function make_hash_lookup(int $index): mixed {\n");
    for index in 0..256 {
        source.push_str(&format!(
            "if ($index === {index}) {{ return new HashLookup{index}(); }}\n"
        ));
    }
    source.push_str("return new HashLookup256();\n}\n");
    source.push_str(
        r#"
function dispatch_hash_lookup(mixed $callback): string {
    return (string)call_user_func($callback, "id");
}
echo dispatch_hash_lookup(make_hash_lookup($argc));
"#,
    );
    let out = compile_and_run_capture(&source);
    assert!(
        out.success,
        "hashed invokable lookup failed: stdout={:?} stderr={:?}",
        out.stdout,
        out.stderr
    );
    assert_eq!(out.stdout, "H:id");
}

/// Regression: a boxed callable array shorter than two elements must take a
/// catchable TypeError path before reading receiver/method slots out of bounds.
#[test]
fn test_call_user_func_rejects_short_boxed_mixed_callable_array_without_oob() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Handler {
    public function greet(string $id): string { return $id; }
}
class Adapter {
    public mixed $cb;
    public function __construct(mixed $cb) { $this->cb = $cb; }
    public function run(): string { return (string)call_user_func($this->cb, "id"); }
}
$handler = new Handler();
$adapter = new Adapter([$handler]);
try { echo $adapter->run(); }
catch (TypeError $error) { echo 'caught:', get_class($error), '|'; }
unset($adapter, $handler, $error);
"#,
    );

    assert!(out.success, "short callable array error was not caught: stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "caught:TypeError|");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "short callable array must retire its temporary owners: {}",
        out.stderr
    );
}

/// Regression: a builtin reached through `call_user_func()` must be typed from its own
/// descriptor, not from the checker's result type for the `call_user_func()` call itself.
///
/// The checker cannot resolve a callback held in a variable, so it types the call
/// runtime-opaque `mixed`; constant propagation then turns the variable into a literal and
/// lowering *does* resolve it. Reading the checker's per-span type back for the resolved
/// builtin labelled `array_reverse`'s raw array pointer as a boxed Mixed cell, and
/// `var_dump()` printed `bool(true)`. Expected output is verbatim `LC_ALL=C php` 8.4.20.
#[test]
fn test_call_user_func_variable_builtin_name_keeps_array_result_layout() {
    let out = compile_and_run(
        r#"<?php
$g = "array_reverse";
var_dump(call_user_func($g, [1, 2, 3]));
"#,
    );
    assert_eq!(
        out,
        "array(3) {\n  [0]=>\n  int(3)\n  [1]=>\n  int(2)\n  [2]=>\n  int(1)\n}\n"
    );
}

/// Regression: every `array_slice()` dispatch form agrees on the result layout.
///
/// A variable-held callback previously reached the backend typed `mixed` and aborted with
/// `unsupported EIR backend feature: array_slice result PHP type Mixed`, while the direct,
/// value-call and literal-callback forms compiled. Expected output is verbatim
/// `LC_ALL=C php` 8.4.20.
#[test]
fn test_array_slice_dispatch_forms_agree_on_result_layout() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2, 3, 4];
$f = "array_slice";
echo implode(",", array_slice($a, 1, 2)), ":";
echo implode(",", $f($a, 1, 2)), ":";
echo implode(",", call_user_func("array_slice", $a, 1, 2)), ":";
echo implode(",", call_user_func($f, $a, 1, 2)), ":";
echo implode(",", call_user_func_array($f, [$a, 1, 2]));
"#,
    );
    assert_eq!(out, "2,3:2,3:2,3:2,3:2,3");
}

/// Verifies the same dispatch agreement for an ASSOCIATIVE source, whose slice keeps its keys.
///
/// `array_slice()`'s result depends on what it was given: an associative source yields an
/// associative slice, an indexed one an indexed slice. The registry DECLARES `array` for both,
/// and a first-class or `call_user_func` call site took that declaration instead of the
/// contract's answer — so lowering saw an associative source arriving at a result typed
/// `array<mixed>` and refused the call outright, `array_slice of an associative array into
/// result PHP type Array(Mixed)` (issue #1092). The direct call had been fixed already, which
/// is what made the forms disagree.
///
/// Keys rather than values are compared, because the keys are the whole difference between the
/// two result shapes: `preserve_keys` renumbers integer keys and leaves string keys alone, so
/// the int-keyed source is included in both modes to pin that the mode reaches the helper.
///
/// Expected output is verbatim `LC_ALL=C php` 8.5.10.
#[test]
fn test_array_slice_dispatch_forms_agree_on_an_associative_source() {
    let out = compile_and_run(
        r#"<?php
$h = ["a" => 1, "b" => 2, "c" => 3];
$fn = array_slice(...);
echo implode(",", array_keys(array_slice($h, 1, 2))), ":";
echo implode(",", array_keys($fn($h, 1, 2))), ":";
echo implode(",", array_keys(call_user_func("array_slice", $h, 1, 2))), ":";
echo implode(",", array_keys($fn($h, 1, 2, true))), ":";
$ints = [5 => "x", 9 => "y", 12 => "z"];
echo implode(",", array_keys($fn($ints, 1, 2))), ":";
echo implode(",", array_keys($fn($ints, 1, 2, true))), "\n";
"#,
    );
    assert_eq!(out, "b,c:b,c:b,c:b,c:0,1:9,12\n");
}

/// Pins the two `call_user_func()` callback spellings that the first fix for #1092 missed.
///
/// The literal-name spelling recorded the contract's answer for lowering; the first-class
/// callable node and the local bound to one did not, so `call_user_func(array_slice(...),
/// $assoc, 1, 2)` kept the original refusal while `call_user_func("array_slice", $assoc, 1, 2)`
/// worked. Both are as resolved as the literal — the checker and lowering read the same
/// syntax — so both now ask the contract.
///
/// Expected output is verbatim `LC_ALL=C php` 8.5.10.
#[test]
fn test_call_user_func_resolved_callbacks_slice_an_associative_source() {
    let out = compile_and_run(
        r#"<?php
$h = ["a" => 1, "b" => 2, "c" => 3];
$fn = array_slice(...);
echo implode(",", array_keys(call_user_func(array_slice(...), $h, 1, 2))), ":";
echo implode(",", array_keys(call_user_func($fn, $h, 1, 2))), ":";
echo implode(",", array_keys(call_user_func($fn, $h, 1, 2, true))), "\n";
"#,
    );
    assert_eq!(out, "b,c:b,c:b,c\n");
}

/// A string-literal callable local naming `array_slice()` keeps an associative slice (#1347).
///
/// The checker does not resolve `$fn = "array_slice"`, so no checked type reaches this call, and
/// lowering fell back to the indexed `array<mixed>` layout: the hash source was refused with
/// `array_slice of an associative array into result PHP type Array(Mixed)`. The fallback now keeps
/// a hash source's own layout. Expected output is verbatim PHP 8.5.10.
#[test]
fn test_string_callable_array_slice_keeps_an_associative_layout() {
    let out = compile_and_run(
        r#"<?php
$h = ["a" => 1, "b" => 2, "c" => 3];
$fn = "array_slice";
var_dump($fn($h, 1, 2));
var_dump($fn($h, 1, 1, true));
$m = [5 => "x", 7 => "y", 9 => "z"];
var_dump($fn($m, 1));
"#,
    );
    assert_eq!(
        out,
        concat!(
            "array(2) {\n  [\"b\"]=>\n  int(2)\n  [\"c\"]=>\n  int(3)\n}\n",
            "array(1) {\n  [\"b\"]=>\n  int(2)\n}\n",
            "array(2) {\n  [0]=>\n  string(1) \"y\"\n  [1]=>\n  string(1) \"z\"\n}\n",
        )
    );
}

/// Callable dispatch of `array_slice()` over a boxed hash keeps its string keys (#1348).
///
/// A string callable given a `mixed` source, and a first-class callable invoked inside a loop
/// (which goes through the descriptor wrapper with boxed arguments), both reach the boxed-source
/// slice, which answered an empty array for a hash payload. Expected output is verbatim
/// PHP 8.5.10.
#[test]
fn test_callable_array_slice_of_a_boxed_hash_keeps_string_keys() {
    let out = compile_and_run(
        r#"<?php
function pick(mixed $v): mixed { return $v; }
$fn = "array_slice";
echo json_encode($fn(pick(["a" => 1, "b" => 2, "c" => 3]), 1)), "|";
$g = array_slice(...);
for ($i = 0; $i < 2; $i++) {
    echo json_encode($g(pick(["x" => $i, "y" => 2, 4 => 5]), 1)), "|";
}
"#,
    );
    assert_eq!(out, r#"{"b":2,"c":3}|{"y":2,"0":5}|{"y":2,"0":5}|"#);
}

/// A first-class callable keeps accepting arguments its direct call's contract refuses by TYPE.
///
/// Only a compile-time literal requirement is reported at a first-class call site (#1346).
/// `array_reverse($mixed)` is refused as a direct call, but the callable ABI takes the boxed
/// argument and reverses it at run time, so this spelling must keep compiling.
#[test]
fn test_first_class_array_reverse_still_accepts_a_boxed_argument() {
    let out = compile_and_run(
        r#"<?php
function pick(): mixed { return [3, 1, 2]; }
$f = array_reverse(...);
var_dump($f(pick()));
"#,
    );
    assert_eq!(
        out,
        "array(3) {\n  [0]=>\n  int(2)\n  [1]=>\n  int(1)\n  [2]=>\n  int(3)\n}\n"
    );
}

/// A callable `array_slice()` honors a `$preserve_keys` flag the checker cannot see.
///
/// `call_user_func_array($f, $args)` hands its arguments over at run time, so the builtin's
/// callable wrapper receives the flag as a runtime parameter. The wrapper used to drop it and
/// always renumbered integer keys: `[5 => "x", 9 => "y"]` sliced at 1 with `true` answered
/// `[0 => "y"]` instead of `[9 => "y"]`. Hashes with string keys, lists, truthy and falsy
/// non-bool flags, an omitted flag, and a callable held in an array all keep PHP's keys.
/// Expected output is verbatim PHP 8.5.10.
#[test]
fn test_callable_array_slice_honors_a_runtime_preserve_keys_flag() {
    let out = compile_and_run(
        r#"<?php
$f = array_slice(...);
$args = [[5 => "x", 9 => "y"], 1, 1, true];
echo json_encode(call_user_func_array($f, $args)), "|";
$args[3] = false;
echo json_encode(call_user_func_array($f, $args)), "|";
$args = [["a" => 1, 5 => 2, 9 => 3], 1, null, "1"];
echo json_encode(call_user_func_array($f, $args)), "|";
$args[3] = 0;
echo json_encode(call_user_func_array($f, $args)), "|";
$args = [[10, 20, 30, 40], 1, 2, true];
echo json_encode(call_user_func_array($f, $args)), "|";
$args = [[10, 20, 30, 40], -2];
echo json_encode(call_user_func_array($f, $args)), "|";
$fns = ["slice" => $f];
echo json_encode($fns["slice"]([5 => "x", 9 => "y"], 0, 1, true)), "\n";
"#,
    );
    assert_eq!(
        out,
        "{\"9\":\"y\"}|[\"y\"]|{\"5\":2,\"9\":3}|[2,3]|{\"1\":20,\"2\":30}|[30,40]|{\"5\":\"x\"}\n"
    );
}

/// A callable `array_reverse()` honors a `$preserve_keys` flag the checker cannot see.
///
/// Like `array_slice()`, its callable wrapper dropped the flag, so `call_user_func_array($r,
/// [[1, 2, 3], true])` through a runtime argument array answered `[3, 2, 1]` instead of keeping
/// the keys `2, 1, 0`. The boxed reversal already reads the flag at run time; the wrapper now
/// forwards it. Expected output is verbatim PHP 8.5.10.
#[test]
fn test_callable_array_reverse_honors_a_runtime_preserve_keys_flag() {
    let out = compile_and_run(
        r#"<?php
$r = array_reverse(...);
$args = [[1, 2, 3], true];
echo json_encode(call_user_func_array($r, $args)), "|";
$args[1] = false;
echo json_encode(call_user_func_array($r, $args)), "|";
$args = [["x" => 1, 5 => [2], 9 => "three"], "1"];
echo json_encode(call_user_func_array($r, $args)), "|";
$args[1] = 0;
echo json_encode(call_user_func_array($r, $args)), "|";
$fns = ["rev" => $r];
echo json_encode($fns["rev"]([7, 8], true)), "\n";
"#,
    );
    assert_eq!(
        out,
        "{\"2\":3,\"1\":2,\"0\":1}|[3,2,1]|{\"9\":\"three\",\"5\":[2],\"x\":1}|{\"0\":\"three\",\"1\":[2],\"x\":1}|{\"1\":8,\"0\":7}\n"
    );
}

/// A callable-builtin result map must keep same-coordinate included calls independent.
#[test]
fn test_first_class_builtin_result_types_do_not_collide_across_included_files() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire __DIR__ . '/int.php';\nrequire __DIR__ . '/assoc.php';\n$a = first_values();\n$b = second_values();\necho $a[0], $a[1], '|', implode(',', array_keys($b)), '|', $b['b'];\n",
            ),
            (
                "int.php",
                "<?php\nfunction first_values(): array {\n    $values = [1, 2, 3];\n    return call_user_func(array_slice(...), $values, 1, 2);\n}\n",
            ),
            (
                "assoc.php",
                "<?php\nfunction second_values(): array {\n    $values = ['a' => 1, 'b' => 2, 'c' => 3];\n    return call_user_func(array_slice(...), $values, 1, 2);\n}\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "23|b,c|2");
}

/// `call_user_func_array()` reaches the same lowering entry point as `call_user_func()`, so all
/// three of its resolved callback spellings need the same recording — the existing coverage
/// used an INDEXED source and a variable callee, which passes for two independent reasons and
/// masked the gap.
///
/// Only a LITERAL argument array is covered, because that is the only shape whose element
/// expressions lowering can hand to the builtin; a dynamic array keeps the declared type.
///
/// Expected output is verbatim `LC_ALL=C php` 8.5.10.
#[test]
fn test_call_user_func_array_callbacks_slice_an_associative_source() {
    let out = compile_and_run(
        r#"<?php
$h = ["a" => 1, "b" => 2, "c" => 3];
$fn = array_slice(...);
echo implode(",", array_keys(call_user_func_array("array_slice", [$h, 1, 2]))), ":";
echo implode(",", array_keys(call_user_func_array(array_slice(...), [$h, 1, 2]))), ":";
echo implode(",", array_keys(call_user_func_array($fn, [$h, 1, 2]))), ":";
echo implode(",", array_keys(call_user_func_array($fn, [$h, 1, 2, true]))), "\n";
"#,
    );
    assert_eq!(out, "b,c:b,c:b,c:b,c\n");
}

/// Regression: a `bool`-returning builtin dispatched through a variable-held callback name
/// must return a raw bool, not a boxed Mixed cell.
///
/// This is the shape that segfaulted — the `mixed` label made the consumer dereference the
/// raw bool as a heap pointer. `in_array()` carries a checker hook, so its registry result
/// type is `Checked` and it took the bad per-span lookup; `str_contains()` is `Declared` and
/// never did. Expected output is verbatim `LC_ALL=C php` 8.4.20.
#[test]
fn test_call_user_func_variable_builtin_name_keeps_bool_result_layout() {
    let out = compile_and_run(
        r#"<?php
$f = "in_array";
var_dump(call_user_func($f, 2, [1, 2, 3]));
var_dump(call_user_func($f, 9, [1, 2, 3]));
echo call_user_func($f, 2, [1, 2, 3]) ? "y" : "n";
"#,
    );
    assert_eq!(out, "bool(true)\nbool(false)\ny");
}

/// Regression: an `int`-returning builtin dispatched through a variable-held callback name
/// keeps its raw integer result instead of a boxed Mixed cell.
///
/// Same crash shape as the `bool` case, on the other scalar storage class. Expected output
/// is verbatim `LC_ALL=C php` 8.4.20.
#[test]
fn test_call_user_func_variable_builtin_name_keeps_int_result_layout() {
    let out = compile_and_run(
        r#"<?php
$f = "count";
var_dump(call_user_func($f, [1, 2, 3]));
echo call_user_func($f, [1, 2, 3]) + 1;
"#,
    );
    assert_eq!(out, "int(3)\n4");
}

/// Regression: a dynamic static call whose class expression is a property read leaves the
/// property's string intact. `$class->name::getSubscribedServices()` desugars to a callable
/// array whose receiver sat in a hidden temporary WITHOUT its own reference, so the frame's
/// cleanup freed the property's string -- Symfony's `ReflectionClassResource` then read freed
/// memory as the reflected class name on every `cache:clear`.
#[test]
fn test_dynamic_static_call_on_a_property_keeps_the_property_string() {
    let out = compile_and_run(
        r#"<?php
final class Holder { public string $name; public function __construct(string $n) { $this->name = $n; } }
final class Greeter { public static function hello(): string { return 'hi'; } }
function viaProperty(Holder $h): string { return $h->name::hello(); }
$h = new Holder(str_repeat('Greeter', 1));
echo viaProperty($h), viaProperty($h), "|";
str_repeat('x', 64);
echo $h->name;
"#,
    );
    assert_eq!(out, "hihi|Greeter");
}

/// `Name::{expr}(args)` names a static method at run time (Carbon's
/// `static::{'shouldOverflow'.$unit}()`), and the PHP 8.3 `Name::{expr}` reads a class constant;
/// both used to be parse errors.
#[test]
fn test_braced_dynamic_static_member_names() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class BraceA {
    const FOO = 'foo-a';
    public static function shouldOverflowYears(): bool { return true; }
    public static function hello(string $who): string { return static::class . " hi " . $who; }
    public function check(string $unit): bool { $u = ucfirst($unit) . 's'; return static::{'shouldOverflow' . $u}(); }
    public function greet(): string { return static::{'hel' . 'lo'}('x'); }
    public function constant(): string { return static::{'F' . 'OO'}; }
}
class BraceB extends BraceA { const FOO = 'foo-b'; }
var_dump((new BraceA)->check('year'));
echo (new BraceB)->greet(), "|", (new BraceB)->constant(), "|", BraceA::{'hello'}('y'), "|";
$c = 'FOO';
echo BraceB::{$c}, "\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "bool(true)\nBraceB hi x|foo-b|BraceA hi y|foo-b\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}


/// Verifies a spread of a STRING-KEYED array binds by name through a dynamic CONSTRUCTOR
/// (issue #685).
///
/// `new $class(...$named)` failed EIR validation:
///
///     OperandTypeMismatch { expected: "Heap(Array)", actual: Heap(Hash) }
///
/// The argument container was chosen from the SPELLING of the call — written-out named arguments
/// got the hash, everything else got the indexed array — so a spread, which is not syntactically
/// named, took the indexed container and the hash source had nowhere to go. The container now
/// follows what the invoker will find in it: a spread whose operand is an associative array needs
/// the hash, because those keys bind by name.
///
/// A literal `new $c(...["b" => 8])` escaped the bug because the spread is expanded into real
/// named arguments before lowering; a variable operand cannot be, which is why the fixture always
/// spreads a variable. The indexed rows are there to pin that the path which already worked still
/// takes its own route.
///
/// Every expected value is verbatim host PHP 8.5.10 output for the same fixture.
#[test]
fn test_keyed_spread_binds_by_name_through_a_dynamic_constructor() {
    let out = compile_and_run(
        r#"<?php
class P { public function __construct($a = 'x', $b = 'y') { echo "$a/$b|"; } }
$c = "P";
$one = ["b" => 8];
$both = ["a" => 1, "b" => 2];
$ints = [4, 5];
new $c(...$one);
new $c(...$both);
new $c(...$ints);
new $c(1, ...$one);
new $c(...["a" => 3], ...$one);
for ($i = 0; $i < 3; $i++) { new $c(...$one); }
echo "\n";
"#,
    );
    assert_eq!(out, "x/8|1/2|4/5|1/8|3/8|x/8|x/8|x/8|\n");
}

/// Verifies the same spread binds by name through a dynamic METHOD and a dynamic STATIC target.
///
/// Both desugar into a `call_user_func`, whose container was chosen the same way and failed the
/// same way. They are covered separately from the constructor because they reach a DIFFERENT
/// builder — the one that also places by-reference argument markers — so a fix to one does not
/// imply the other.
#[test]
fn test_keyed_spread_binds_by_name_through_a_dynamic_method_or_static() {
    let out = compile_and_run(
        r#"<?php
class P {
    public function m($a = 'x', $b = 'y') { echo "$a/$b|"; }
    public static function s($a = 'x', $b = 'y') { echo "$a/$b|"; }
}
$o = new P();
$m = "m";
$c = "P";
$one = ["b" => 8];
$both = ["a" => 1, "b" => 2];
$ints = [4, 5];
$o->$m(...$one);
$o->$m(...$both);
$o->$m(...$ints);
$o->$m(1, ...$one);
$c::s(...$one);
$c::s(...$both);
echo "\n";
"#,
    );
    assert_eq!(out, "x/8|1/2|4/5|1/8|x/8|1/2|\n");
}

/// Verifies the binding survives the parameter shapes that decide what the invoker coerces.
///
/// A spread that names only SOME parameters has to leave the rest on their defaults, a typed
/// parameter has to receive an int rather than the boxed cell the container carries, and a string
/// value has to arrive as a string.
#[test]
fn test_keyed_spread_through_a_dynamic_target_binds_partial_and_typed_parameters() {
    let out = compile_and_run(
        r#"<?php
class T { public function __construct($a = 'x', $b = 'y', $d = 'z') { echo "$a/$b/$d|"; } }
class L { public function __construct(int $a = 1, int $b = 2) { echo $a + $b, "|"; } }
$t = "T";
$l = "L";
$skip = ["d" => 3, "b" => 2];
$typed = ["b" => 40];
$strings = ["b" => "s"];
new $t(...$skip);
new $l(...$typed);
new $t(...$strings);
echo "\n";
"#,
    );
    assert_eq!(out, "x/2/3|41|x/s/z|\n");
}

/// Runs the unresolvable-callback fixture, with its trailing line replaced by `fragment`.
fn run_invalid_callbacks(fragment: &str) -> String {
    let source = include_str!("invalid_callbacks.php").replace("EVAL_LINE", fragment);
    compile_and_run(&source)
}

/// Every boxed callable that names no invokable target raises php's catchable error, never a
/// fatal exit, through `call_user_func`, `call_user_func_array`, `array_map` and a direct `$f()`:
/// a short, long, nested or non-string-method array, an unknown class or method, an abstract
/// method, a non-object first element, a class-string naming an instance method, an unknown
/// function name and a non-callable scalar.
///
/// Oracle: `php -n` printed `invalid_callbacks.expected.txt` for the same program. A callback a
/// builtin validates is a `TypeError` worded `<builtin>(): Argument #N ($callback) must be a
/// valid callback, <reason>`; a direct call is an `Error` with the capitalised reason.
#[test]
fn test_unresolvable_boxed_callables_raise_php_catchable_errors() {
    assert_eq!(run_invalid_callbacks(""), include_str!("invalid_callbacks.expected.txt"));
}

/// `strlen(...)` held as an opaque callable refuses a wrong argument count like php: an
/// `ArgumentCountError` "strlen() expects exactly 1 argument, N given" for a missing argument and,
/// because it is an internal function, for a surplus one, through `call_user_func`,
/// `call_user_func_array`, `array_map`, `usort` (a `mixed` callback) and `$f()`, from outside and
/// from a class scope. Oracle: `php -n` printed `internal_arity.expected.txt`.
#[test]
fn test_internal_function_callable_refuses_a_wrong_argument_count_like_php() {
    let source = include_str!("internal_arity.php").replace("EVAL_LINE", "");
    assert_eq!(compile_and_run(&source), include_str!("internal_arity.expected.txt"));
}

/// The same program with the eval bridge linked.
#[test]
fn test_internal_function_callable_refuses_a_wrong_argument_count_with_eval_linked() {
    let _eval = with_eval();
    let source = include_str!("internal_arity.php")
        .replace("EVAL_LINE", "$code = $argc > 9 ? 'return 1;' : ''; eval($code);");
    assert_eq!(compile_and_run(&source), include_str!("internal_arity.expected.txt"));
}

/// The same matrix in a program that links the eval bridge, where the module-wide callback
/// normalizer (not the scope-aware dispatcher) serves the unrestricted sites.
#[test]
fn test_unresolvable_boxed_callables_raise_php_catchable_errors_with_eval_linked() {
    let _eval = with_eval();
    let out = run_invalid_callbacks("$code = $argc > 9 ? 'return 1;' : ''; eval($code);");
    assert_eq!(out, include_str!("invalid_callbacks.expected.txt"));
}

/// A private or protected method named by an opaque callable (`[$h, 'priv']`, `['H', 'spriv']`,
/// `'H::sprot'`) from the global scope is refused with php's visibility wording through every
/// route: `cannot access private method H::spriv()` for a validating builtin and
/// `Call to private method H::spriv() from global scope` for `$f()`. Oracle: `php -n` printed
/// `callable_visibility.expected.txt`.
#[test]
fn test_inaccessible_boxed_callables_name_their_visibility_like_php() {
    let source = include_str!("callable_visibility.php").replace("EVAL_LINE", "");
    assert_eq!(compile_and_run(&source), include_str!("callable_visibility.expected.txt"));
}

/// The same matrix with the eval bridge linked, where the module-wide callback normalizer and
/// the eval fallbacks sit in front of the dispatchers.
#[test]
fn test_inaccessible_boxed_callables_name_their_visibility_with_eval_linked() {
    let _eval = with_eval();
    let source = include_str!("callable_visibility.php")
        .replace("EVAL_LINE", "$code = $argc > 9 ? 'return 1;' : ''; eval($code);");
    assert_eq!(compile_and_run(&source), include_str!("callable_visibility.expected.txt"));
}

/// `unset($h->item->value)` on a property declared with an interface type (`Root`) works on the
/// object's real class, also after the property was rewritten between its `instanceof` guard and
/// the unset (the guard then names no class): no "class that could not be loaded" fatal.
/// Oracle: `php -n` printed `unset_interface_receiver.expected.txt`.
#[test]
fn test_unset_on_an_interface_typed_property_receiver_uses_the_runtime_class() {
    assert_eq!(
        compile_and_run(include_str!("unset_interface_receiver.php")),
        include_str!("unset_interface_receiver.expected.txt")
    );
}

/// `iterator_apply()` with an opaque (`mixed`) callback resolves it when the call runs: a valid
/// name applies, a missing function or a non-callable raises php's `TypeError` with its reason.
/// Oracle: `php -n` printed `iterator_apply_mixed.expected.txt`.
#[test]
fn test_iterator_apply_accepts_a_mixed_callback_and_rejects_invalid_ones_like_php() {
    assert_eq!(
        compile_and_run(include_str!("iterator_apply_mixed.php")),
        include_str!("iterator_apply_mixed.expected.txt")
    );
}

/// The same matrix in a program that never asks a class about its methods by name, which keeps
/// the build without the interpreter small and so gets the helper's light form: an unknown class, an abstract
/// method and a non-static method called statically must read exactly as in the full form.
/// Oracle: the same `php -n` output.
#[test]
fn test_unresolvable_boxed_callables_keep_php_reasons_without_class_introspection() {
    let source = include_str!("invalid_callbacks.php")
        .replace("if ($argc > 99) { var_dump(method_exists(\"H\", \"greet\")); }", "")
        .replace("EVAL_LINE", "");
    assert!(!source.contains("method_exists"));
    assert_eq!(compile_and_run(&source), include_str!("invalid_callbacks.expected.txt"));
}
