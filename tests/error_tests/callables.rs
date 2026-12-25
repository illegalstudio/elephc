//! Purpose:
//! Integration or regression tests for diagnostic coverage of callables, including call user func wrong args, function exists wrong args, and call non callable variable.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Invalid PHP snippets are checked through shared diagnostic helpers for messages, spans, and recovery behavior.

use super::*;

/// Verifies first-class builtin calls keep the compile-time literal rule of their contract.
///
/// Each argument below decides what the backend emits, so every spelling of the call needs it at
/// compile time; the direct call's diagnostic is reported instead of a backend failure or a
/// silently ignored flag (issue #1346).
/// Verifies `forward_static_call()` refuses a named argument other than `callback:`, written or
/// statically unpacked, as php-src does with `ArgumentCountError` (compiled code reports it at
/// compile time, like other builtins); `call_user_func()` still passes names to its callback.
#[test]
fn test_error_forward_static_call_refuses_unknown_named_arguments() {
    let class = "class A { public static function who(...$a) { return static::class; } } \
                 class B extends A { public static function run() { ";
    for call in [
        "forward_static_call(['A', 'who'], 1, x: 2);",
        "forward_static_call(callback: ['A', 'who'], x: 2);",
        "forward_static_call(['A', 'who'], ...['x' => 2]);",
    ] {
        expect_error(
            &format!("<?php {class}{call} }} }} B::run();"),
            "Builtin 'forward_static_call' has no parameter $x",
        );
    }
    expect_no_error(&format!("<?php {class}call_user_func(['A', 'who'], 1, x: 2); }} }} B::run();"));
}

#[test]
fn test_error_first_class_builtin_non_literal_arguments() {
    expect_error(
        "<?php $t = $argc > 0; $f = array_reverse(...); $f([1, 2], $t);",
        "array_reverse() preserve_keys argument must be a literal bool in AOT mode",
    );
    expect_error(
        "<?php $m = $argc > 5 ? 1 : 0; $f = str_word_count(...); $f('a b', $m);",
        "str_word_count() format argument must be an integer literal in AOT mode",
    );
}

/// An unsupported fourth replacement argument stays rejected through callable syntax.
#[test]
fn test_error_capped_string_replace_callable_rejects_fourth_argument() {
    for name in ["str_replace", "str_ireplace"] {
        expect_error(
            &format!("<?php {name}('a', 'b', 'aAa', 0);"),
            "3 arguments",
        );
        expect_error(
            &format!("<?php $callback = {name}(...); $callback('a', 'b', 'aAa', 0);"),
            "3 arguments",
        );
    }
}

/// Final-pass callable argument errors remain fatal even beside calls whose metadata stabilized.
#[test]
fn test_error_callable_property_metadata_does_not_hide_invalid_arguments() {
    for source in [
        r#"<?php
class CallableParameterGuard {
    public $callback;
    public function install(): void { $this->callback = static fn(): int => 1; }
    public function accept(callable $callback): void {}
}
$guard = new CallableParameterGuard();
$guard->install();
$guard->accept($guard->callback);
$guard->accept(null);
"#,
        r#"<?php
class CallableParameterGuard {
    public $callback;
    public function accept(callable $callback): void {}
}
$guard = new CallableParameterGuard();
$guard->accept($guard->callback);
"#,
    ] {
        expect_error(source, "parameter $callback expects callable, got null");
    }
}

/// Declaration defaults do not permit explicit literal arguments to bind by reference.
#[test]
fn test_error_named_reference_defaults_still_reject_supplied_literals() {
    for source in [
        "<?php function f(int &$out = 7, int $value = 0): void {} f(value: 1, out: 7);",
        "<?php function f(array &$out = [10], int $value = 0): void {} f(value: 1, out: [10]);",
        "<?php function f(array &$out = [10], int $value = 0): void {} $f = f(...); $f(value: 1, out: [10]);",
        "<?php class C { public function f(array &$out = [10], int $value = 0): void {} } $c = new C(); $c->f(value: 1, out: [10]);",
        "<?php class C { public static function f(array &$out = [10], int $value = 0): void {} } C::f(value: 1, out: [10]);",
        "<?php class C { public function __construct(array &$out = [10], int $value = 0) {} } new C(value: 1, out: [10]);",
    ] {
        expect_error(source, "parameter $out must be passed a variable");
    }
}

/// Runtime unpack support does not relax the arity of concrete introspection calls.
#[test]
fn test_error_core_introspection_concrete_arity() {
    for name in ["get_class_vars", "get_class_methods"] {
        expect_error(
            &format!("<?php {name}();"),
            &format!("{name}() takes exactly 1 argument"),
        );
        expect_error(
            &format!("<?php {name}('stdClass', 'stdClass');"),
            &format!("{name}() takes exactly 1 argument"),
        );
    }
}

/// Shared introspection validators still reject concrete invalid positional and named values.
#[test]
fn test_error_core_introspection_concrete_argument_types() {
    for (name, parameter, expected) in [
        ("get_class_vars", "class", "get_class_vars() argument must be a string in AOT mode"),
        ("get_class_methods", "object_or_class", "get_class_methods() argument must be an object or string in AOT mode"),
    ] {
        expect_error(&format!("<?php {name}(false);"), expected);
        expect_error(&format!("<?php {name}({parameter}: false);"), expected);
    }
}

/// Verifies that error call user func wrong args.
#[test]
fn test_error_call_user_func_wrong_args() {
    // Verifies `call_user_func()` with no arguments produces a diagnostic about
    // requiring at least 1 argument.
    expect_error(
        r#"<?php call_user_func();"#,
        "call_user_func() takes at least 1 argument",
    );
}

/// Verifies `forward_static_call()` without a callback and `forward_static_call_array()`
/// without its argument array are rejected like their `call_user_func*()` counterparts.
#[test]
fn test_error_forward_static_call_wrong_args() {
    expect_error(
        r#"<?php forward_static_call();"#,
        "forward_static_call() takes at least 1 argument",
    );
    expect_error(
        r#"<?php forward_static_call_array("strlen");"#,
        "forward_static_call_array() takes exactly 2 arguments",
    );
}

/// Verifies the compile-time callback diagnostics of `forward_static_call*()` name the builtin
/// that was called, not the `call_user_func*()` checks they share.
#[test]
fn test_error_forward_static_call_diagnostics_name_the_called_builtin() {
    expect_error(
        r#"<?php class A { public static function run() { forward_static_call(1); } }"#,
        "forward_static_call() callback must be callable",
    );
    expect_error(
        r#"<?php class A { public static function run() { forward_static_call_array(1, []); } }"#,
        "forward_static_call_array() callback must be callable",
    );
    expect_error(
        r#"<?php function take(int $n) {} class A { public static function run() { forward_static_call('take', 'x'); } }"#,
        "forward_static_call() callback parameter $n expects int, got string",
    );
    expect_error(
        r#"<?php class A { public static function run() { call_user_func(1); } }"#,
        "call_user_func() callback must be callable",
    );
}

/// Verifies a literal `func_*()` callback of `forward_static_call*()` is refused as the dynamic
/// call php-src makes of it, unlike the literal `call_user_func*()` forms.
#[test]
fn test_error_forward_static_call_refuses_func_args_callbacks() {
    expect_error(
        r#"<?php class A { public static function run($x) { forward_static_call('func_num_args'); } }"#,
        "Cannot call func_num_args() dynamically",
    );
    expect_error(
        r#"<?php class A { public static function run($x) { forward_static_call_array('FUNC_GET_ARGS', []); } }"#,
        "Cannot call func_get_args() dynamically",
    );
    expect_error(
        r#"<?php class A { public static function run($x) { forward_static_call('func_get_arg', 0); } }"#,
        "Cannot call func_get_arg() dynamically",
    );
    expect_error(
        r#"<?php class A { public static function run($x) { forward_static_call('\func_num_args'); } }"#,
        "Cannot call func_num_args() dynamically",
    );
    expect_error(
        r#"<?php class A { public static function run($x) { $f = function () { forward_static_call(callback: 'func_num_args'); }; } }"#,
        "Cannot call func_num_args() dynamically",
    );
    expect_error(
        r#"<?php forward_static_call_array(args: [], callback: 'func_get_args');"#,
        "Cannot call func_get_args() dynamically",
    );
    expect_error(
        r#"<?php function f(array $a) { forward_static_call_array('func_get_args', $a); }"#,
        "Cannot call func_get_args() dynamically",
    );
}

/// Verifies a `func_*()` callback whose argument count PHP's signature refuses is reported
/// with php-src's `ArgumentCountError` message, which it throws before the dynamic-call check.
#[test]
fn test_error_forward_static_call_func_args_callback_arity() {
    expect_error(
        r#"<?php class A { public static function run($x) { forward_static_call('func_num_args', 1); } }"#,
        "func_num_args() expects exactly 0 arguments, 1 given",
    );
    expect_error(
        r#"<?php trait T { public function run() { forward_static_call('func_get_arg'); } }"#,
        "func_get_arg() expects exactly 1 argument, 0 given",
    );
    expect_error(
        r#"<?php forward_static_call_array('\FUNC_GET_ARGS', [1]);"#,
        "func_get_args() expects exactly 0 arguments, 1 given",
    );
}

/// Verifies a `forward_static_call*()` call php-src refuses for its own parameters keeps the
/// wrapper's diagnostic even when its callback names a `func_*()` construct.
#[test]
fn test_error_forward_static_call_func_args_callback_keeps_wrapper_errors() {
    let in_class = |call: &str| format!("<?php class A {{ public static function run($x) {{ {call} }} }}");
    for (call, message) in [
        ("forward_static_call('func_num_args', extra: 1);", "Builtin 'forward_static_call' has no parameter $extra"),
        ("forward_static_call('func_num_args', callback: 'strlen');", "Builtin 'forward_static_call' parameter $callback is already assigned"),
        ("forward_static_call(callback: 'func_num_args', 1);", "Builtin 'forward_static_call' cannot use positional arguments after named arguments"),
        ("forward_static_call('func_num_args', ...[1], 2);", "Builtin 'forward_static_call' cannot use positional arguments after spread arguments"),
        ("forward_static_call_array('func_get_args');", "forward_static_call_array() takes exactly 2 arguments"),
        ("forward_static_call_array('func_num_args', [], 9);", "forward_static_call_array() takes exactly 2 arguments"),
        ("forward_static_call_array('func_get_args', extra: 1);", "Builtin 'forward_static_call_array' has no parameter $extra"),
        ("forward_static_call_array('func_get_args', 1);", "forward_static_call_array() second argument must be an array"),
        ("forward_static_call_array(callback: 'func_get_args', args: 1);", "forward_static_call_array() second argument must be an array"),
    ] {
        expect_error(&in_class(call), message);
    }
}

/// Verifies an explicit `\forward_static_call()` in a namespace that declares its own
/// `forward_static_call()` is still the builtin, which refuses a `func_*()` callback.
#[test]
fn test_error_forward_static_call_func_args_callback_beside_a_user_forwarder() {
    expect_error(
        r#"<?php
namespace Foo {
    function forward_static_call($c) { echo "user:$c\n"; }
    class A { public static function m() { \forward_static_call('func_num_args'); } }
}
namespace { Foo\A::m(); }
"#,
        "Cannot call func_num_args() dynamically",
    );
}

/// Verifies a `forward_static_call*()` declaration that name resolution does not bind, nested in
/// a function body or a loop, leaves the builtin refusing a `func_*()` callback.
#[test]
fn test_error_forward_static_call_func_args_callback_beside_an_unbound_forwarder() {
    expect_error(
        r#"<?php
function define_later() {
    function forward_static_call_array($callback, $args) {}
}
forward_static_call_array('func_get_args', []);
"#,
        "Cannot call func_get_args() dynamically",
    );
    expect_error(
        r#"<?php
while (false) {
    function forward_static_call($callback) {}
}
class A { public static function m() { forward_static_call('func_num_args'); } }
A::m();
"#,
        "Cannot call func_num_args() dynamically",
    );
}

/// Verifies that error function exists wrong args.
#[test]
fn test_error_function_exists_wrong_args() {
    // Verifies `function_exists()` with no arguments produces a diagnostic about
    // requiring exactly 1 argument.
    expect_error(
        r#"<?php function_exists();"#,
        "function_exists() takes exactly 1 argument",
    );
}

/// Verifies that error class exists requires literal name.
#[test]
fn test_error_class_exists_requires_literal_name() {
    // Verifies `class_exists()` with a runtime variable as the first argument
    // produces a diagnostic because AOT mode requires a string literal.
    expect_error(
        r#"<?php $name = "DateTime"; class_exists($name);"#,
        "class_exists() first argument must be a string literal in AOT mode",
    );
}

// NOTE: class_exists() (and the other class-like existence probes) accept a
// dynamic autoload flag: it never contributes an AOT autoload demand and
// existence still folds from the literal class name. Only the class-relation
// builtins (class_implements/class_parents/class_uses) keep the literal
// autoload requirement, covered below.

/// Verifies that error interface exists wrong args.
#[test]
fn test_error_interface_exists_wrong_args() {
    // Verifies `interface_exists()` with no arguments produces a diagnostic about
    // requiring 1 or 2 arguments.
    expect_error(
        r#"<?php interface_exists();"#,
        "interface_exists() takes 1 or 2 arguments",
    );
}

/// Verifies that error trait exists wrong args.
#[test]
fn test_error_trait_exists_wrong_args() {
    // Verifies `trait_exists()` with no arguments produces a diagnostic about
    // requiring 1 or 2 arguments.
    expect_error(
        r#"<?php trait_exists();"#,
        "trait_exists() takes 1 or 2 arguments",
    );
}

/// Verifies that error enum exists wrong args.
#[test]
fn test_error_enum_exists_wrong_args() {
    // Verifies `enum_exists()` with no arguments produces a diagnostic about
    // requiring 1 or 2 arguments.
    expect_error(
        r#"<?php enum_exists();"#,
        "enum_exists() takes 1 or 2 arguments",
    );
}

/// Verifies that error class implements wrong args.
#[test]
fn test_error_class_implements_wrong_args() {
    expect_error(
        r#"<?php class_implements();"#,
        "class_implements() takes 1 or 2 arguments",
    );
}

/// Verifies that error class implements requires literal or object.
#[test]
fn test_error_class_implements_requires_literal_or_object() {
    expect_error(
        r#"<?php $name = "DateTime"; class_implements($name);"#,
        "class_implements() first argument must be an object or string literal in AOT mode",
    );
}

/// Verifies that error class parents requires literal autoload flag.
#[test]
fn test_error_class_parents_requires_literal_autoload_flag() {
    expect_error(
        r#"<?php $autoload = true; class_parents("DateTime", $autoload);"#,
        "class_parents() autoload argument must be a literal bool or int in AOT mode",
    );
}

/// Verifies that error class uses wrong args.
#[test]
fn test_error_class_uses_wrong_args() {
    expect_error(
        r#"<?php class_uses("DateTime", true, false);"#,
        "class_uses() takes 1 or 2 arguments",
    );
}

/// Verifies that error get class wrong args.
#[test]
fn test_error_get_class_wrong_args() {
    // Verifies `get_class()` with a second argument produces a diagnostic about
    // accepting at most 1 argument.
    expect_error(
        r#"<?php class Box {} $box = new Box(); get_class($box, $box);"#,
        "get_class() takes at most 1 argument",
    );
}

/// Verifies that error get parent class wrong args.
#[test]
fn test_error_get_parent_class_wrong_args() {
    // Verifies `get_parent_class()` with a second argument produces a diagnostic
    // about accepting at most 1 argument.
    expect_error(
        r#"<?php class Box {} $box = new Box(); get_parent_class($box, $box);"#,
        "get_parent_class() takes at most 1 argument",
    );
}

/// Verifies that error is subclass of wrong args.
#[test]
fn test_error_is_subclass_of_wrong_args() {
    // Verifies `is_subclass_of()` with only 1 argument produces a diagnostic
    // about requiring 2 or 3 arguments.
    expect_error(
        r#"<?php is_subclass_of("Child");"#,
        "is_subclass_of() takes 2 or 3 arguments",
    );
}

/// Verifies that error is a wrong args.
#[test]
fn test_error_is_a_wrong_args() {
    // Verifies `is_a()` with only 1 argument produces a diagnostic about
    // requiring 2 or 3 arguments.
    expect_error(
        r#"<?php is_a("Child");"#,
        "is_a() takes 2 or 3 arguments",
    );
}

/// Verifies that error get declared classes wrong args.
#[test]
fn test_error_get_declared_classes_wrong_args() {
    // Verifies `get_declared_classes()` with an extra argument produces a
    // diagnostic about accepting no arguments.
    expect_error(
        r#"<?php get_declared_classes("extra");"#,
        "get_declared_classes() takes no arguments",
    );
}

/// Verifies that error get declared interfaces wrong args.
#[test]
fn test_error_get_declared_interfaces_wrong_args() {
    // Verifies `get_declared_interfaces()` with an extra argument produces a
    // diagnostic about accepting no arguments.
    expect_error(
        r#"<?php get_declared_interfaces("extra");"#,
        "get_declared_interfaces() takes no arguments",
    );
}

/// Verifies that error get declared traits wrong args.
#[test]
fn test_error_get_declared_traits_wrong_args() {
    // Verifies `get_declared_traits()` with an extra argument produces a
    // diagnostic about accepting no arguments.
    expect_error(
        r#"<?php get_declared_traits("extra");"#,
        "get_declared_traits() takes no arguments",
    );
}

/// Verifies that error class alias rejects runtime call shape.
#[test]
fn test_error_class_alias_rejects_runtime_call_shape() {
    // Verifies `class_alias()` with a runtime variable as the second argument
    // produces a diagnostic because only top-level statements with
    // compile-time-constant class names are supported in AOT mode.
    expect_error(
        r#"<?php class Original {} $alias = "Alias"; class_alias("Original", $alias);"#,
        "class_alias() is only supported as a top-level statement with compile-time-constant class names (string literals, Name::class, or a concatenation of them)",
    );
}

/// Explicitly disabled alias autoload has a flag diagnostic, not a class-name shape error.
#[test]
fn test_error_class_alias_disabled_autoload_diagnostic() {
    for flag in ["false", "0", "0.0", "''", "'0'", "null"] {
        expect_error(
            &format!("<?php class Original {{}} class_alias(Original::class, 'Alias', {flag});"),
            "class_alias() does not support autoload=false in AOT mode; omit autoload or pass true",
        );
    }
}

/// Named calls retain their unsupported shape even when their autoload flag is false.
#[test]
fn test_error_class_alias_named_disabled_autoload_diagnostic() {
    expect_error(
        "<?php class Original {} class_alias(autoload: false, alias: 'Alias', class: Original::class);",
        "class_alias() is only supported as a top-level statement with compile-time-constant class names",
    );
}

/// Changing autoload cannot make function-body, conditional, named, or dynamic-name calls valid.
#[test]
fn test_error_class_alias_autoload_diagnostic_requires_collectible_shape() {
    for flag in ["false", "true", "0", "0.0", "''", "'0'", "null"] {
        for source in [
            format!("<?php class Original {{}} function make() {{ class_alias(Original::class, 'Alias', {flag}); }} make();"),
            format!("<?php class Original {{}} $alias = 'Alias'; class_alias(Original::class, $alias, {flag});"),
            format!("<?php class Original {{}} class_alias(class: Original::class, alias: 'Alias', autoload: {flag});"),
            format!("<?php class Original {{}} class_alias(Original::class, 'Alias', autoload: {flag});"),
            format!("<?php class Original {{}} if ($argc > 0) {{ class_alias(Original::class, 'Alias', {flag}); }}"),
            format!("<?php class Original {{}} $result = class_alias(Original::class, 'Alias', {flag});"),
        ] {
            expect_error(&source, "class_alias() is only supported as a top-level statement with compile-time-constant class names");
        }
    }
}

/// Named constants remain unsupported source forms regardless of the autoload flag.
#[test]
fn test_error_class_alias_named_constants_keep_source_shape_diagnostic() {
    for flag in ["false", "true", "0", "0.0", "''", "'0'", "null"] {
        for declarations in [
            "const SOURCE = 'Original'; const ALIAS = 'Alias';",
            "class Names { const SOURCE = 'Original'; const ALIAS = 'Alias'; }",
        ] {
            let (source, alias) = if declarations.starts_with("const") {
                ("SOURCE", "ALIAS")
            } else {
                ("Names::SOURCE", "Names::ALIAS")
            };
            for names in [format!("{source}, 'Alias'"), format!("Original::class, {alias}"), format!("{source}, {alias}")] {
                expect_error(
                    &format!("<?php class Original {{}} {declarations} class_alias({names}, {flag});"),
                    "class_alias() is only supported as a top-level statement with compile-time-constant class names",
                );
            }
        }
    }
}

/// Ternary and cast folding cannot make an originally unsupported alias call collectible.
#[test]
fn test_error_class_alias_folded_names_keep_source_shape_diagnostic() {
    for flag in ["false", "true", "0", "0.0", "''", "'0'", "null"] {
        for names in [
            "false ? 'Nope' : 'Original', 'Alias'",
            "(string)'Original', 'Alias'",
            "Original::class, false ? 'Nope' : 'Alias'",
            "Original::class, (string)'Alias'",
        ] {
            expect_error(
                &format!("<?php class Original {{}} class_alias({names}, {flag});"),
                "class_alias() is only supported as a top-level statement with compile-time-constant class names",
            );
        }
    }
}

/// Every false literal on otherwise collectible constant-name forms gets the actionable flag error.
#[test]
fn test_error_class_alias_autoload_diagnostic_accepts_constant_name_forms() {
    for flag in ["false", "0", "0.0", "''", "'0'", "null"] {
        expect_error(
            &format!("<?php namespace App; class Original {{}} class_alias(Original::class, 'App' . '\\\\Alias', {flag});"),
            "class_alias() does not support autoload=false in AOT mode; omit autoload or pass true",
        );
    }
    expect_no_error("<?php class Original {} class_alias(Original::class, 'Alias', true);");
    expect_no_error("<?php class Original {} class_alias(Original::class, 'Alias');");
}

/// Verifies `class_alias()` still refuses a class name only known at run time even though
/// `Name::class` constants are accepted (issue #849): `$object::class` names the runtime class
/// of an object, and a call inside a function body is not a top-level declaration.
#[test]
fn test_error_class_alias_rejects_runtime_class_name_shapes() {
    expect_error(
        r#"<?php class Original {} $o = new Original(); class_alias($o::class, "Alias");"#,
        "class_alias() is only supported as a top-level statement with compile-time-constant class names (string literals, Name::class, or a concatenation of them)",
    );
    expect_error(
        r#"<?php class Original {} function make() { class_alias(Original::class, "Alias"); } make();"#,
        "class_alias() is only supported as a top-level statement with compile-time-constant class names (string literals, Name::class, or a concatenation of them)",
    );
}

// --- Closure / arrow function errors ---

/// Verifies that error call non callable variable.
#[test]
fn test_error_call_non_callable_variable() {
    // Verifies invoking a non-callable variable (integer) produces a "not a callable"
    // diagnostic at runtime.
    expect_error(r#"<?php $x = 5; $x(1);"#, "not a callable");
}

/// `$this(...)` in a class without `__invoke` is refused even when the class defines `__call`:
/// PHP never routes an object invocation through `__call`.
#[test]
fn test_error_invoke_this_without_invoke_ignores_call() {
    expect_error(
        r#"<?php
class B {
    public function __call($m, $a) { return $m; }
    public function run() { return $this(1); }
}
echo (new B())->run();
"#,
        "not a callable",
    );
}

/// Boxed runtime dispatch still rejects unpacking after an explicit named argument.
#[test]
fn test_error_boxed_direct_callable_spread_after_named_argument() {
    for call in ["$callback(value: 1, ...[2]);", "$callbacks[0](value: 1, ...[2]);"] {
        expect_error(
            &format!("<?php function targets(): array {{ return [fn(int $value): int => $value]; }} $callbacks = targets(); $callback = $callbacks[0]; {call}"),
            "cannot use argument unpacking after named arguments",
        );
    }
}

/// Suppression produces a value expression and cannot turn an XML selection into an lvalue.
#[test]
fn test_error_suppressed_xml_selection_is_not_a_reference_argument() {
    for call in ["acceptSuppressedXml(@$xml->missing);",
        "$callback = acceptSuppressedXml(...); $callback(@$xml->missing);"]
    {
        expect_error(&format!("<?php function acceptSuppressedXml(&$value): void {{}} \
            $xml = new SimpleXMLElement('<r/>'); {call}"), "must be passed a variable");
    }
}

/// Unresolved callees obey PHP's positional ordering before runtime signature lookup.
#[test]
fn test_error_unresolved_call_positional_argument_order() {
    for call in ["$callback(...[], 1);", "$callback(value: 1, 2);"] {
        let detail = if call.contains("...") { "spread" } else { "named" };
        for parameter_type in ["mixed", "string", "callable"] {
            expect_error(&format!("<?php function invoke({parameter_type} $callback): void {{ {call} }}"),
                &format!("cannot use positional arguments after {detail} arguments"));
        }
    }
    expect_error("<?php function invoke(array $callbacks): void { ($callbacks[0])(...[], 1); }",
        "cannot use positional arguments after spread arguments");
    expect_error("<?php function construct(string $class): void { new $class(...[], 1); }",
        "cannot use positional arguments after spread arguments");
}

/// Runtime callable arrays, method receivers and eval declarations share ordering errors.
#[test]
fn test_error_unresolved_member_and_expression_call_argument_order() {
    let calls = [
        "function invoke(array $callbacks): void { ($callbacks[0])(ARGS); }",
        "function invoke(array $callback): void { $callback(ARGS); }",
        "function invoke(mixed $receiver): void { $receiver->run(ARGS); }",
        "function invoke(callable $callback): void { $callback->call(ARGS); }",
        "function invoke(?stdClass $receiver): void { $receiver?->run(ARGS); }",
        "function invoke(?stdClass $receiver, string $method): void { $receiver?->$method(ARGS); }",
        "eval('return null;'); UnresolvedAfterEval::run(ARGS);",
        "eval('return null;'); unresolvedAfterEval(ARGS);",
        "eval('return null;'); declaredAfterEval(ARGS); function declaredAfterEval(int $value): void {}",
        "class OrderedMagicBox { public function __call(string $name, array $args): void {} } function invoke(OrderedMagicBox $box): void { ([$box, 'missing'])(ARGS); }",
        "class OrderedPrivateBox { private function hidden(int $value): void {} } function invoke(OrderedPrivateBox $box): void { ([$box, 'hidden'])(ARGS); }",
        "class OrderedPrivateInvoker { private function __invoke(int $value): void {} } function invoke(OrderedPrivateInvoker $box): void { $box(ARGS); }",
    ];
    for call in calls {
        for (args, detail) in [
            ("...[], 1", "positional arguments after spread arguments"),
            ("value: 1, 2", "positional arguments after named arguments"),
            ("...[\"value\" => 1, 0 => 2]", "positional argument after named argument during unpacking"),
        ] {
            expect_error(&format!("<?php {}", call.replace("ARGS", args)),
                &format!("cannot use {detail}"));
        }
    }
}

/// Named arguments after unpacking remain legal when the selected signature is unknown.
#[test]
fn test_unresolved_call_named_argument_after_spread_is_allowed() {
    for parameter_type in ["mixed", "string", "callable"] {
        expect_no_error(&format!("<?php function invoke({parameter_type} $callback): void {{ $callback(...[], value: 1); }}"));
    }
    for call in [
        "function invoke(array $callback): void { $callback(...[], value: 1); }",
        "function invoke(mixed $receiver): void { $receiver->run(...[], value: 1); }",
        "function invoke(callable $callback): void { $callback->call(new stdClass(), ...[], value: 1); }",
        "eval('return null;'); UnresolvedAfterEval::run(...[], value: 1);",
        "eval('return null;'); unresolvedAfterEval(...[], value: 1);",
    ] {
        expect_no_error(&format!("<?php {call}"));
    }
}

/// Verifies that error call user func ref param requires variable.
#[test]
fn test_error_call_user_func_ref_param_requires_variable() {
    // Verifies `call_user_func()` with a closure that has a by-reference
    // parameter and a non-variable argument produces a diagnostic requiring
    // a variable to be passed.
    expect_error(
        "<?php function bump(&$n) { $n = $n + 1; } $f = bump(...); call_user_func($f, 1);",
        "parameter $n must be passed a variable",
    );
}

/// An instance-method first-class callable uses descriptor dispatch and applies the same guard.
#[test]
fn test_error_instance_method_fcc_ref_param_rejects_array_element() {
    expect_error(
        "<?php class Writer { public function write(mixed &$value): void {} } $writer = new Writer(); $a = [\"k\" => 1]; ($writer->write(...))($a[\"k\"]);",
        "cannot bind an array element by reference through callable descriptor dispatch",
    );
}

/// Branch-selected callable descriptors cannot serialize an array-element reference as a value.
#[test]
fn test_error_branch_selected_descriptor_ref_param_rejects_array_element() {
    expect_error(
        "<?php class Writer { public function write(mixed &$value): void {} } $left = new Writer(); $right = new Writer(); $a = [\"k\" => 1]; ($argc > 1 ? $left->write(...) : $right->write(...))($a[\"k\"]);",
        "cannot bind an array element by reference through callable descriptor dispatch",
    );
}

/// Array-loaded callable descriptors apply the same by-reference element restriction.
#[test]
fn test_error_array_loaded_descriptor_ref_param_rejects_array_element() {
    expect_error(
        "<?php class Writer { public function write(mixed &$value): void {} } $writer = new Writer(); $callbacks = [$writer->write(...)]; $a = [\"k\" => 1]; $callbacks[0]($a[\"k\"]);",
        "cannot bind an array element by reference through callable descriptor dispatch",
    );
}

/// A CUFA array literal contains values, so an ArrayAccess item cannot promise a live alias.
#[test]
fn test_error_call_user_func_array_ref_param_rejects_array_element_value() {
    expect_error(
        "<?php function write(mixed &$value): void {} $a = [\"k\" => 1]; call_user_func_array(write(...), [$a[\"k\"]]);",
        "cannot bind an array element by reference through callable descriptor dispatch",
    );
}

/// Verifies that error closure return type rejects mismatch.
#[test]
fn test_error_closure_return_type_rejects_mismatch() {
    // Verifies a closure with an explicit return type that returns a mismatched
    // type produces a diagnostic showing the expected and actual types.
    expect_error(
        "<?php $f = function(): string { return 1; };",
        "Closure return type expects string, got int",
    );
}

/// Verifies that error arrow return type rejects mismatch.
#[test]
fn test_error_arrow_return_type_rejects_mismatch() {
    // Verifies an arrow function with an explicit return type that returns a
    // mismatched type produces a diagnostic showing the expected and actual types.
    expect_error(
        "<?php $f = fn(): int => \"nope\";",
        "Closure return type expects int, got string",
    );
}

/// Verifies that error closure return type rejects bare return.
#[test]
fn test_error_closure_return_type_rejects_bare_return() {
    // Verifies a closure with `mixed` return type and a bare `return;` (no value)
    // produces a diagnostic about needing to return a value of the specified type.
    expect_error(
        "<?php $f = function(): mixed { return; };",
        "Closure return type must return a value of type",
    );
}

/// Verifies that error closure void return type rejects value.
#[test]
fn test_error_closure_void_return_type_rejects_value() {
    // Verifies a closure with `void` return type that returns a value produces
    // a diagnostic about not returning a value.
    expect_error(
        "<?php $f = function(): void { return 1; };",
        "Closure return type must not return a value",
    );
}

/// Verifies `new FiberError(...)` is refused, as reference PHP refuses it.
///
/// PHP reserves the class for internal use and gives it no user-callable constructor, so
/// `new FiberError("boom")` raises an `Error` there; here it produced a working object. The
/// engine still RAISES a `FiberError` of its own and user code still catches it by name —
/// `test_fiber_error_is_still_raised_and_catchable` is the other half, and without it a guard
/// that simply removed the class would look correct here.
#[test]
fn test_error_fiber_error_is_reserved_for_internal_use() {
    expect_error(
        r#"<?php $e = new FiberError("boom");"#,
        "The \"FiberError\" class is reserved for internal use and cannot be manually instantiated",
    );
}

/// Verifies that error fiber callback rejects too many start args.
#[test]
fn test_error_fiber_callback_rejects_too_many_start_args() {
    // Verifies a `Fiber` with a callback accepting 8 start arguments produces
    // a diagnostic because Fibers support at most 7 start arguments.
    expect_error(
        "<?php $fiber = new Fiber(function($a, $b, $c, $d, $e, $f, $g, $h): void {});",
        "Fiber callbacks support at most 7 start arguments, got 8",
    );
}

/// Verifies that error fiber callback rejects by ref start arg.
#[test]
fn test_error_fiber_callback_rejects_by_ref_start_arg() {
    // Verifies a `Fiber` with a callback that receives a start argument
    // by reference produces a diagnostic because by-reference start args
    // are not supported.
    expect_error(
        "<?php $fiber = new Fiber(function(&$value): void {});",
        "Fiber callbacks cannot receive start arguments by reference",
    );
}

// --- PHP 8.5 pipe operator ---

/// Verifies that error pipe rhs integer not callable.
#[test]
fn test_error_pipe_rhs_int_not_callable() {
    // Verifies the pipe operator (`|>`) with a plain integer on the right-hand
    // side produces a "must be a callable" diagnostic.
    expect_error(
        "<?php $r = 5 |> 42;",
        "must be a callable",
    );
}

/// Verifies that error pipe rhs string literal not callable.
#[test]
fn test_error_pipe_rhs_string_literal_not_callable() {
    // Verifies the pipe operator (`|>`) with a bare string literal on the RHS
    // produces a "must be a callable" diagnostic because string literals are
    // treated as `Str`, not `Callable`, at compile time.
    expect_error(
        "<?php $r = 5 |> \"strlen\";",
        "must be a callable",
    );
}

/// Verifies that error pipe rejects by ref parameter.
#[test]
fn test_error_pipe_rejects_by_ref_parameter() {
    // Verifies the pipe operator (`|>`) with a function that has by-reference
    // parameters produces a diagnostic because by-reference parameters are not
    // supported with the pipe operator.
    expect_error(
        "<?php function bump(int &$n): int { return ++$n; } $r = 1 |> bump(...);",
        "by-reference parameters",
    );
}

/// Verifies that error pipe target requires more than one required arg.
#[test]
fn test_error_pipe_target_requires_more_than_one_required_arg() {
    // Verifies the pipe operator (`|>`) with a callable that requires more than
    // one argument and is called without sufficient arguments produces a diagnostic
    // showing the expected vs received argument count.
    expect_error(
        "<?php function pair(int $a, int $b): int { return $a + $b; } $r = 1 |> pair(...);",
        "expects 2 arguments, got 1",
    );
}

/// Verifies that error pipe closure literal requires two args.
#[test]
fn test_error_pipe_closure_literal_requires_two_args() {
    // Verifies the pipe operator (`|>`) with a closure literal that expects two
    // arguments but receives only one (via the pipe's left-hand side) produces
    // a diagnostic showing the expected vs received argument count.
    expect_error(
        "<?php $r = 1 |> (function(int $a, int $b): int { return $a + $b; });",
        "pipe target expects 2 arguments, got 1",
    );
}

/// Verifies that error pipe closure literal rejects by ref parameter.
#[test]
fn test_error_pipe_closure_literal_rejects_by_ref_parameter() {
    // Verifies the pipe operator (`|>`) with a closure literal containing a
    // by-reference parameter produces a diagnostic because by-reference
    // parameters are not supported with the pipe operator.
    expect_error(
        "<?php $r = 1 |> (function(&$n): int { return $n; });",
        "Pipe operator does not support by-reference parameters",
    );
}

/// Verifies that error pipe closure literal typed parameter mismatch.
#[test]
fn test_error_pipe_closure_literal_typed_parameter_mismatch() {
    // Verifies the pipe operator (`|>`) with a closure literal that has a typed
    // parameter where the piped value's type does not match produces a diagnostic
    // showing the expected vs actual parameter type.
    expect_error(
        r#"<?php $r = "nope" |> (function(int $n): int { $copy = $n; return $copy; });"#,
        "pipe target parameter $n expects int, got string",
    );
}

// --- Argument introspection (`func_num_args` / `func_get_args` / `func_get_arg`) ---

/// Verifies that calling an argument-introspection construct outside any function reports
/// PHP's "must be called from a function context" error instead of an undefined function.
#[test]
fn test_error_func_num_args_outside_function() {
    expect_error(
        "<?php echo func_num_args();",
        "func_num_args() must be called from a function context",
    );
}

/// Verifies php-src's rule that these constructs cannot be called dynamically, here through
/// first-class callable syntax.
#[test]
fn test_error_func_num_args_first_class_callable() {
    expect_error(
        "<?php function f() { $g = func_num_args(...); return $g(); } echo f(1);",
        "Cannot call func_num_args() dynamically",
    );
}

/// Verifies the arity check: `func_num_args()` takes no arguments.
#[test]
fn test_error_func_num_args_rejects_arguments() {
    expect_error(
        "<?php function f() { return func_num_args(1); } echo f();",
        "func_num_args() expects 0 arguments, got 1",
    );
}

/// Verifies the arity check: `func_get_arg()` requires its `$position` argument.
#[test]
fn test_error_func_get_arg_requires_position() {
    expect_error(
        "<?php function f() { return func_get_arg(); } echo f(1);",
        "func_get_arg() expects 1 arguments, got 0",
    );
}

/// Verifies that surplus *named* arguments stay rejected for a function that only carries
/// the hidden argument-collection parameter: PHP accepts extra positional arguments there
/// but still rejects an unknown named one.
#[test]
fn test_error_surplus_named_argument_to_introspecting_function() {
    expect_error(
        "<?php function f($a) { return func_num_args(); } echo f(1, c: 3);",
        "has no parameter $c",
    );
}

/// Verifies that a method using the constructs while implementing an interface method is
/// rejected with a targeted message: the inherited signature has no slot for the collected
/// surplus arguments.
#[test]
fn test_error_func_get_args_in_interface_implementation() {
    expect_error(
        "<?php interface I { public function q(); } class C implements I { public function q() { return func_num_args(); } }",
        "the inherited signature cannot be widened to collect surplus arguments",
    );
}

/// Verifies a callable string that names nothing is rejected at compile time with the reason
/// spelled out. PHP throws `TypeError` when the call runs; elephc resolves callables
/// statically, so the same program cannot be built.
#[test]
fn test_error_callable_parameter_rejects_unknown_name_string() {
    expect_error(
        "<?php function apply(callable $f, string $s) { return $f($s); } echo apply(\"nosuchfn\", \"a\");",
        "Undefined function for first-class callable: nosuchfn",
    );
}

/// An eval barrier permits only the runtime function-table form of a literal CUF callback.
#[test]
fn test_eval_barrier_allows_a_runtime_declared_call_user_func_name() {
    for source in [
        "<?php eval('function dyn_eval_cuf($value) { return $value + 1; }'); echo call_user_func('dyn_eval_cuf', 4);",
        r#"<?php eval('namespace EvalInnerNs; function dyn_eval_inner_ns() { return 7; }'); echo call_user_func("EvalInnerNs\\dyn_eval_inner_ns");"#,
    ] {
        expect_no_error(source);
    }
}

/// Without an eval barrier, an unknown literal CUF callback remains a compile-time error.
#[test]
fn test_error_call_user_func_rejects_an_unknown_literal_without_eval() {
    expect_error(
        "<?php echo call_user_func('never_declared', 1);",
        "Undefined function for first-class callable: never_declared",
    );
}

/// Verifies that a callable ARRAY local satisfies a declared `callable` parameter.
///
/// `[$object, "method"]` keeps ordinary two-element array storage, so its inferred type is not
/// `Callable`; the only record that it names a method is the target metadata captured at the
/// assignment. Requiring a `Callable` storage type here rejected a PHP-valid program the callee
/// then invokes through exactly that metadata.
#[test]
fn test_callable_parameter_accepts_a_callable_array_local() {
    expect_no_error(
        "<?php class Joiner { public function join(string $left, string $right): string { return $left . $right; } } function apply(callable $f, string $a, string $b): string { return $f($a, $b); } $callback = [new Joiner(), \"join\"]; echo apply($callback, \"x\", \"y\");",
    );
}

/// Identical static callable targets remain proven across every reachable branch.
#[test]
fn test_callable_array_target_is_retained_when_branches_agree() {
    expect_no_error(
        "<?php class BranchCallable { public static function hit(): int { return 1; } } function consume(callable $callback): int { return $callback(); } function choose(int $value): int { if ($value > 0) { $callback = [BranchCallable::class, 'hit']; } else { $callback = [BranchCallable::class, 'hit']; } return consume($callback); } echo choose($argc);",
    );
}

/// An instance target captured before a split remains valid when neither arm rewrites it.
#[test]
fn test_preexisting_instance_callable_array_survives_an_untouched_join() {
    expect_no_error(
        "<?php class BranchInstanceCallable { public function hit(): int { return 1; } } function consume(callable $callback): int { return $callback(); } function choose(int $value): int { $callback = [new BranchInstanceCallable(), 'hit']; if ($value > 0) { $marker = 1; } else { $marker = 2; } return consume($callback) + $marker; } echo choose($argc);",
    );
}

/// Both arms may copy the same pre-captured receiver without creating separate captures.
#[test]
fn test_branch_copies_of_one_instance_callable_array_can_join() {
    expect_no_error(
        "<?php class BranchInstanceCallable { public function hit(): int { return 1; } } function consume(callable $callback): int { return $callback(); } function choose(int $value): int { $source = [new BranchInstanceCallable(), 'hit']; if ($value > 0) { $callback = $source; } else { $callback = $source; } return consume($callback); } echo choose($argc);",
    );
}

/// Dynamic unpacking keeps working when the source already stores descriptor values.
#[test]
fn test_callable_parameter_spread_accepts_descriptor_elements() {
    expect_no_error(
        "<?php class SpreadCallable { public static function hit(): int { return 1; } } function consume(callable $callback): int { return $callback(); } $callbacks = [SpreadCallable::hit(...)]; echo consume(...$callbacks);",
    );
}

/// A spread cannot synthesize the lvalue identity required by a by-reference Callable parameter.
#[test]
fn test_error_callable_parameter_by_ref_spread_stays_rejected() {
    expect_error(
        "<?php class ByRefSpreadTarget { public static function hit(): int { return 1; } } function consume(callable &$callback, int $count): int { return $callback() + $count; } function forward(array $callbacks): int { return consume(...$callbacks, count: 1); } echo forward([ByRefSpreadTarget::hit(...)]);",
        "cannot be invoked with spread arguments when it has pass-by-reference parameters",
    );
}

/// Descriptor calls may walk Traversable spreads for untyped string and callable-array targets.
#[test]
fn test_untyped_call_user_func_targets_accept_traversable_spreads() {
    expect_no_error(
        "<?php class DescriptorValues implements IteratorAggregate { public function getIterator(): Traversable { yield 5; } } function descriptorFunction($value): int { return $value; } class DescriptorMethods { public function instanceValue($value): int { return $value; } public static function staticValue($value): int { return $value; } } $values = new DescriptorValues(); $methods = new DescriptorMethods(); echo call_user_func('descriptorFunction', ...$values); echo call_user_func([$methods, 'instanceValue'], ...$values); echo call_user_func([DescriptorMethods::class, 'staticValue'], ...$values);",
    );
}

/// Traversable unpack remains limited to descriptor invokers until direct-call lowering owns
/// the same runtime iterator walk. Scalar sources remain invalid on the descriptor surface.
#[test]
fn test_descriptor_traversable_spread_does_not_weaken_other_unpack_surfaces() {
    expect_error(
        "<?php class DescriptorValues implements IteratorAggregate { public function getIterator(): Traversable { yield 5; } } function direct($value): int { return $value; } $values = new DescriptorValues(); echo direct(...$values);",
        "Spread operator requires an array",
    );
    expect_error(
        "<?php function descriptorFunction($value): int { return $value; } echo call_user_func('descriptorFunction', ...1);",
        "Spread operator requires an array",
    );
}

/// Verifies that implementing a BUILTIN interface stays valid when the program's `eval()` gives
/// every frame the hidden argument collector.
///
/// A compiler-injected interface signature is synthesized after the `func_args` pass, so it can
/// never carry the collector. Comparing its absence against the implementing method reported a
/// widening the source never wrote, and refused a PHP-valid class.
#[test]
fn test_builtin_interface_implementation_accepts_the_generated_collector() {
    expect_no_error(
        "<?php class Counter implements Iterator { private int $i = 0; public function current(): mixed { return $this->i; } public function key(): mixed { return $this->i; } public function next(): void { $this->i++; } public function rewind(): void { $this->i = 0; } public function valid(): bool { return $this->i < 2; } } eval('return null;'); foreach (new Counter() as $value) { echo $value; }",
    );
}

/// Verifies that overriding a BUILTIN class method stays valid under the same whole-program
/// capture, for the inheritance half of the rule.
#[test]
fn test_builtin_class_override_accepts_the_generated_collector() {
    expect_no_error(
        "<?php class AppDate extends DateTime { public function format(string $format): string { return $format; } } eval('return null;'); echo AppDate::class;",
    );
}

/// Verifies that the origin follows the inherited method, not merely the immediate source parent.
/// `MiddleDate` does not redeclare `format()`, so the contract still originates in the injected
/// `DateTime` schema and has no generated collector to compare with the child method.
#[test]
fn test_transitive_builtin_class_override_accepts_the_generated_collector() {
    expect_no_error(
        "<?php class MiddleDate extends DateTime {} class AppDate extends MiddleDate { public function format(string $format): string { return $format; } } eval('return null;'); echo AppDate::class;",
    );
}

/// Verifies the same per-method origin rule through a source interface that only inherits its
/// method contracts from the compiler-injected `Iterator` interface.
#[test]
fn test_transitive_builtin_interface_contract_accepts_the_generated_collector() {
    expect_no_error(
        "<?php interface AppIterator extends Iterator {} class Counter implements AppIterator { private int $i = 0; public function current(): mixed { return $this->i; } public function key(): mixed { return $this->i; } public function next(): void { $this->i++; } public function rewind(): void { $this->i = 0; } public function valid(): bool { return $this->i < 2; } } eval('return null;'); foreach (new Counter() as $value) { echo $value; }",
    );
}

/// CUFA literal elements cannot manufacture the alias required by a mutating builtin.
#[test]
fn test_error_cufa_builtin_ref_argument_rejects_array_access_value() {
    expect_error(
        "<?php $outer = ['k' => [2, 1]]; call_user_func_array('sort', [$outer['k']]);",
        "cannot bind an array element by reference through callable descriptor dispatch",
    );
}

/// A stored instance FCC with a runtime named spread takes the descriptor path too.
#[test]
fn test_error_instance_fcc_runtime_spread_rejects_array_access_ref_argument() {
    expect_error(
        "<?php class FccSpreadWriter { public function write(mixed &$value, mixed $tail): void {} } $writer = new FccSpreadWriter(); $callback = $writer->write(...); $values = ['k' => 1]; $tail = ['tail' => 2]; $callback($values['k'], ...$tail);",
        "cannot bind an array element by reference through callable descriptor dispatch",
    );
}

/// Returned callable descriptors cannot manufacture array-element reference markers.
#[test]
fn test_error_returned_callable_ref_argument_rejects_array_access_value() {
    for source in [
        "<?php function target(&$value): void {} function make(): callable { return target(...); } $callback = make(); $items = ['k' => 1]; $callback($items['k']);",
        "<?php class ReturnedCallable { public function target(&$value): void {} public function make(): callable { return $this->target(...); } } $factory = new ReturnedCallable(); $callback = $factory->make(); $items = ['k' => 1]; $callback($items['k']);",
    ] {
        expect_error(
            source,
            "cannot bind an array element by reference through callable descriptor dispatch",
        );
    }
}

/// Closures whose captures require stable cells also invoke through descriptor storage.
#[test]
fn test_error_ref_cell_capturing_closure_rejects_array_access_ref_argument() {
    for source in [
        "<?php $state = 0; $callback = function (&$value) use (&$state): void {}; $items = ['k' => 1]; $callback($items['k']);",
        "<?php $state = 0; $alias =& $state; $callback = function (&$value) use ($state): void {}; $items = ['k' => 1]; $callback($items['k']);",
        "<?php $state = 0; $items = ['k' => 1]; (function (&$value) use (&$state): void {})($items['k']);",
        "<?php $state = 0; $items = ['k' => 1]; ($callback = function (&$value) use (&$state): void {})($items['k']);",
    ] {
        expect_error(
            source,
            "cannot bind an array element by reference through callable descriptor dispatch",
        );
    }
}

/// By-reference variadic tails require storage and do not copy array elements into aliases.
#[test]
fn test_error_by_ref_variadic_arguments_require_supported_lvalues() {
    expect_error(
        "<?php function gather(&...$values): void {} gather(1);",
        "variadic parameter $values must be passed a variable",
    );
    expect_error(
        "<?php function gather(&...$values): void {} $items = ['k' => 1]; gather($items['k']);",
        "cannot bind an array element by reference for a by-reference variadic call",
    );
    expect_error(
        "<?php function gather(&...$values): void {} $callback = gather(...); $items = ['k' => 1]; call_user_func_array($callback, [$items['k']]);",
        "cannot bind an array element by reference for a by-reference variadic call",
    );
    expect_error(
        "<?php function gather(&...$values): void {} $first = 1; gather($first); gather(2);",
        "variadic parameter $values must be passed a variable",
    );
    expect_error(
        "<?php function gather(&...$values): void {} $callback = gather(...); $callback(1);",
        "variadic parameter $values must be passed a variable",
    );
    expect_error(
        "<?php function gather(&...$values): void { func_num_args(); } gather(1);",
        "variadic parameter $values must be passed a variable",
    );
}

/// Hidden actual-count storage is a real ABI difference between source declarations. A source
/// variadic that uses `func_num_args()` receives that extra slot, so an override whose parent does
/// not capture the count must remain rejected.
#[test]
fn test_source_variadic_override_rejects_hidden_argc_abi_mismatch() {
    expect_error(
        "<?php class Base { public function countIt(int $first = 0, ...$rest): int { return count($rest); } } class Child extends Base { public function countIt(int $first = 0, ...$rest): int { return func_num_args(); } } echo (new Child())->countIt();",
        "the inherited signature cannot be widened to collect surplus arguments",
    );
}

/// Callable-array facts from different reachable branches must not leak past the join.
/// The fixture declares `Closure`, which keeps the descriptor boundary these flow facts feed; a
/// declared `callable` keeps the PHP value and checks it at run time instead.
#[test]
fn test_error_callable_array_target_is_cleared_when_branches_disagree() {
    expect_error(
        "<?php class BranchCallable { public static function left(): int { return 1; } public static function right(): int { return 2; } } function consume(Closure $callback): int { return $callback(); } function choose(int $value): int { if ($value > 0) { $callback = [BranchCallable::class, 'left']; } else { $callback = [BranchCallable::class, 'right']; } return consume($callback); } echo choose($argc);",
        "expects callable",
    );
}

/// An elseif path starts from the prior condition's false-path facts, not its true body.
/// The fixture declares `Closure`, which keeps the descriptor boundary these flow facts feed; a
/// declared `callable` keeps the PHP value and checks it at run time instead.
#[test]
fn test_error_elseif_does_not_inherit_callable_target_from_prior_body() {
    expect_error(
        "<?php class ElseifCallable { public static function base(): int { return 0; } public static function changed(): int { return 1; } } function consume(Closure $callback): int { return $callback(); } function choose(int $value): int { $callback = [ElseifCallable::class, 'base']; if ($value === 1) { $callback = [ElseifCallable::class, 'changed']; } elseif ($value === 2) { $marker = 2; } else { $marker = 3; } return consume($callback); } echo choose($argc);",
        "expects callable",
    );
}

/// Equal instance-target syntax in separate arms does not identify one captured receiver.
/// The fixture declares `Closure`, which keeps the descriptor boundary these flow facts feed; a
/// declared `callable` keeps the PHP value and checks it at run time instead.
#[test]
fn test_error_branch_local_instance_callable_arrays_do_not_merge_by_syntax() {
    expect_error(
        "<?php class BranchInstanceCallable { public function hit(): int { return 1; } } function consume(Closure $callback): int { return $callback(); } function choose(int $value): int { $receiver = new BranchInstanceCallable(); if ($value > 0) { $receiver = new BranchInstanceCallable(); $callback = [$receiver, 'hit']; } else { $receiver = new BranchInstanceCallable(); $callback = [$receiver, 'hit']; } return consume($callback); } echo choose($argc);",
        "expects callable",
    );
}

/// Dynamic unpacking cannot turn nested PHP callable arrays into descriptor values.
/// The fixture declares `Closure`, which keeps the descriptor boundary these flow facts feed; a
/// declared `callable` keeps the PHP value and checks it at run time instead.
#[test]
fn test_error_callable_parameter_spread_rejects_callable_array_elements() {
    expect_error(
        "<?php class SpreadCallable { public static function hit(): int { return 1; } } function consume(Closure $callback): int { return $callback(); } $callbacks = [[SpreadCallable::class, 'hit']]; echo consume(...$callbacks);",
        "must contain Callable descriptors",
    );
}

/// A Mixed argument of a call made through a closure value is not a descriptor projection and
/// stays outside Callable unboxing: that call names no function whose lowering checks it. A
/// direct call checks it at run time (`codegen::types::closure_boundaries`).
#[test]
fn test_error_mixed_argument_through_closure_value_does_not_gain_descriptor_unboxing() {
    expect_error(
        "<?php function consume(Closure $callback): int { return $callback(); } function forward(Closure $dispatch, mixed $value): int { return $dispatch($value); } echo forward(consume(...), null);",
        "parameter $callback expects callable, got mixed",
    );
}

/// PHP converts no callable name or callable array to a `Closure`, so a direct argument of
/// either kind always throws and is refused at compile time.
#[test]
fn test_error_closure_parameter_rejects_callable_literals() {
    for argument in ["'strtoupper'", "[Target::class, 'hit']"] {
        expect_error(
            &format!("<?php class Target {{ public static function hit(): int {{ return 1; }} }} function consume(Closure $callback): void {{}} consume({argument});"),
            "PHP converts no callable name or array to a Closure",
        );
    }
}

/// A union of `callable` with a coercible scalar keeps the descriptor rules: a string that is
/// not callable, or an array, does not bind to `int|callable`, as a parameter or a return.
/// PHP raises `must be of type callable|int, string given` at run time for the same calls.
#[test]
fn test_error_scalar_callable_union_rejects_non_callables() {
    for (source, expected) in [
        (
            "<?php function u(int|callable $v): string { return gettype($v); } echo u(\"not_a_function\");",
            "expects int|callable, got string",
        ),
        (
            "<?php function u(int|callable $v): string { return gettype($v); } echo u([1, 2]);",
            "expects int|callable, got array",
        ),
        (
            "<?php function u(): int|callable { return \"not_a_function\"; } echo gettype(u());",
            "int|callable",
        ),
    ] {
        expect_error(source, expected);
    }
}

/// Verifies a literal name that names nothing is a compile error for an element of a declared
/// `callable ...$fs` variadic too, positional or named, as it is for a regular `callable`
/// parameter, also when the callee's signature was resolved before the call. A name inside a
/// spread binds to a parameter only at run time, so it stays PHP's runtime `TypeError`.
#[test]
fn test_error_declared_callable_variadic_rejects_unknown_literal_name() {
    expect_error(
        r#"<?php
function every(callable ...$fs): int { return count($fs); }
echo every("strlen");
echo every("no_such_function");
"#,
        "Undefined function for first-class callable: no_such_function",
    );
    expect_error(
        r#"<?php
function every(callable ...$fs): int { return 1; }
echo every(foo: "no_such_function");
"#,
        "Undefined function for first-class callable: no_such_function",
    );
    expect_error(
        r#"<?php
$apply = function (callable $f) { return 1; };
echo $apply("no_such_function");
"#,
        "Undefined function for first-class callable: no_such_function",
    );
    expect_error(
        r#"<?php
function apply(callable $f): int { return 1; }
echo apply($argc > 0 ? "strlen" : "no_such_function");
"#,
        "Undefined function for first-class callable: no_such_function",
    );
}

/// The explicit Closure factory rejects names outside its shared visible signature.
#[test]
fn test_issue_828_dynamic_first_class_callable_factory_unknown_named_argument() {
    expect_error(
        "<?php $name = 'strtoupper'; Closure::fromCallable(nope: $name);",
        "has no parameter $nope",
    );
}

/// A property whose declared type is incompatible with a concretely typed by-reference
/// parameter is a legal PLACE: PHP binds the reference and raises its call-site `TypeError` at
/// runtime, which `codegen::references` pins. This includes static-method receivers and array
/// properties, not only scalar instance slots.
#[test]
fn test_property_ref_argument_to_incompatible_typed_parameter_is_a_runtime_error() {
    for source in [
        "<?php class C { public string $s = '5'; } function inc(int &$n): void { $n++; } $c = new C(); inc($c->s);",
        "<?php class C { public int $n = 1; } function set(string &$s): void { $s = 'x'; } $c = new C(); set($c->n);",
    ] {
        expect_no_error(source);
    }
    expect_no_error(
        "<?php class C { public array $a = []; public static function set(int &$n): void {} } $c = new C(); C::set($c->a);",
    );
}

/// Returns that all share one closure signature still type the call of the result.
#[test]
fn test_error_agreeing_callable_returns_type_the_result_call() {
    expect_error(
        "<?php function same(bool $b): Closure { if ($b) { return fn(int $x): int => $x + 1; } return fn(int $x): int => $x + 2; } echo same(true)(\"b\");",
        "parameter $x expects int, got string",
    );
}

/// A nullable callable is refused at a class method's `Closure` parameter that an override widens:
/// the raw slot would reach the override unadapted.
#[test]
fn test_error_nullable_callable_to_an_overridden_closure_parameter() {
    expect_error(
        "<?php class A { function on(Closure $f) {} } class B extends A { function on(?callable $f) {} } function go(A $a, ?callable $c): void { $a->on($c); } go(new B, null);",
        "Method A::on parameter $f expects callable, got callable|null",
    );
}

/// Expects `source` to be refused at `A::on($f)` declared `named` when a subclass declares
/// `selected`, for an instance, an abstract and a `static::` call.
fn expect_unmodelled_override_error(named: &str, selected: &str, source: &str, got: &str) {
    let instance = format!("function go(A $a, {source} $c): void {{ $a->on($c); }}");
    for (class, body, modifier, caller) in [
        ("class A", "{}", "", instance.as_str()),
        ("abstract class A", ";", "abstract", instance.as_str()),
        ("class A", "{}", "static", ""),
    ] {
        let late = if modifier == "static" {
            format!("static function go({source} $c): void {{ static::on($c); }}")
        } else {
            String::new()
        };
        let own = if modifier == "static" { "static" } else { "" };
        expect_error(
            &format!("<?php {class} {{ {modifier} function on({named} $f) {body} {late} }} \
                class B extends A {{ {own} function on({selected} $f) {{}} }} {caller}"),
            &format!("ethod A::on parameter $f expects {got}"),
        );
    }
}

/// A `?callable` that may be `null` is refused where an override declares `Closure|array|string`.
#[test]
fn test_error_nullable_callable_to_an_unmodelled_array_string_override() {
    expect_unmodelled_override_error("Closure|array", "Closure|array|string", "?callable",
        "callable|array<mixed>|array<mixed, mixed>, got callable|null");
}

/// A `callable|int` is refused where an override declares `Closure|array|string`: PHP converts
/// the integer to a string there.
#[test]
fn test_error_callable_union_to_an_unmodelled_array_string_override() {
    expect_unmodelled_override_error("Closure|array", "Closure|array|string", "callable|int",
        "callable|array<mixed>|array<mixed, mixed>, got callable|int");
}

/// A `callable|int` is refused where an override declares `Closure|string|null`: PHP refuses a
/// callable array there and converts an integer.
#[test]
fn test_error_callable_union_to_an_unmodelled_nullable_string_override() {
    expect_unmodelled_override_error("?Closure", "Closure|string|null", "callable|int",
        "callable|null, got callable|int");
}
