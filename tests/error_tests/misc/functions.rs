//! Purpose:
//! Integration or regression tests for diagnostic coverage of misc functions, including variadic missing variable, variadic not last, and first class callable method requires object receiver.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Invalid PHP snippets are checked through shared diagnostic helpers for messages, spans, and recovery behavior.

use super::*;

/// Verifies that a variadic parameter `...` without a following variable name produces the
/// expected error message.
#[test]
fn test_error_variadic_missing_variable() {
    expect_error(
        "<?php function foo(... ) {}",
        "Expected variable after '...'",
    );
}

/// Verifies that a variadic parameter cannot be followed by another regular parameter.
#[test]
fn test_error_variadic_not_last() {
    expect_error(
        "<?php function foo(...$a, $b) {}",
        "Variadic parameter must be the last parameter",
    );
}

/// Verifies that a first-class callable using an object property (non-object receiver)
/// for a method call produces the expected error.
#[test]
fn test_error_first_class_callable_method_requires_object_receiver() {
    expect_error(
        "<?php $u = 1; $f = $u->greet(...);",
        "First-class method callable requires an object receiver",
    );
}

/// Verifies that first-class callable syntax is rejected for builtins that are not yet
/// supported (e.g., `isset`).
#[test]
fn test_error_first_class_callable_rejects_unsupported_builtin() {
    expect_error(
        "<?php $f = isset(...);",
        "does not support builtin 'isset' yet",
    );
}

/// Verifies `eval` remains a language construct and is rejected as a first-class callable.
#[test]
fn test_error_eval_first_class_callable_is_rejected() {
    expect_error(
        "<?php $f = eval(...);",
        "does not support builtin 'eval' yet",
    );
}

/// Verifies that a by-reference parameter on a first-class callable must be passed a
/// variable at the call site; passing a literal produces an error.
#[test]
fn test_error_first_class_callable_ref_param_requires_variable() {
    expect_error(
        "<?php function bump(&$n) { $n = $n + 1; } $f = bump(...); $f(1);",
        "parameter $n must be passed a variable",
    );
}

/// Verifies that a by-reference parameter on a closure must be passed a variable at
/// the call site; passing a literal produces an error.
#[test]
fn test_error_closure_ref_param_requires_variable() {
    expect_error(
        "<?php $f = function (&$x) { $x = $x + 1; }; $f(1);",
        "parameter $x must be passed a variable",
    );
}

/// Verifies that a typed parameter rejects a mismatched argument type at the call site.
#[test]
fn test_error_function_typed_param_rejects_wrong_argument() {
    expect_error(
        "<?php function foo(int $x) { echo $x; } foo(\"hello\");",
        "Function 'foo' parameter $x expects int, got string — PHP throws `TypeError` for the non-numeric string \"hello\" at an `int` parameter",
    );
}

/// Verifies the generic `object` parameter type rejects integer arguments.
#[test]
fn test_error_generic_object_parameter_rejects_int() {
    expect_error(
        "<?php function require_object(object $value): void {} require_object(1);",
        "Function 'require_object' parameter $value expects object, got int",
    );
}

/// Verifies the generic `object` parameter type rejects string arguments.
#[test]
fn test_error_generic_object_parameter_rejects_string() {
    expect_error(
        "<?php function require_object(object $value): void {} require_object(\"no\");",
        "Function 'require_object' parameter $value expects object, got string",
    );
}

/// Verifies the generic `object` parameter type rejects array arguments.
#[test]
fn test_error_generic_object_parameter_rejects_array() {
    expect_error(
        "<?php function require_object(object $value): void {} require_object([]);",
        "Function 'require_object' parameter $value expects object, got array<never>",
    );
}

/// Verifies an unqualified `Closure` hint inside a namespace remains namespace-relative
/// instead of silently referring to PHP's global `\Closure` class.
#[test]
fn test_error_namespaced_unqualified_closure_does_not_resolve_globally() {
    expect_error(
        "<?php namespace App; function consume(Closure $callback): void {}",
        "Unknown type: App\\Closure",
    );
}

/// Verifies a variadic type hint referencing a genuinely-undefined class still errors:
/// resolving the hint through the namespace (the fix for `Unknown type` on defined
/// classes) must not over-accept a name no declaration provides. The reported name is the
/// resolved fully-qualified form, matching how PHP names the missing class at runtime.
#[test]
fn test_error_variadic_type_hint_undefined_class_still_errors() {
    expect_error(
        "<?php namespace App; function take(NonExistent ...$items): array { return $items; }",
        "Unknown type: App\\NonExistent",
    );
}

/// Verifies a closure's variadic type hint referencing a genuinely-undefined class still
/// errors, for the same reason as the top-level function case above.
#[test]
fn test_error_closure_variadic_type_hint_undefined_class_still_errors() {
    expect_error(
        "<?php namespace App; $f = static function (NonExistent ...$items): array { return $items; };",
        "Unknown type: App\\NonExistent",
    );
}

/// Verifies that declaring two functions with names differing only by case produces a
/// duplicate declaration error (functions are case-sensitive in PHP).
#[test]
fn test_error_duplicate_functions_differing_only_by_case() {
    expect_error(
        "<?php function Foo() { return 1; } function foo() { return 2; }",
        "Duplicate function declaration: foo",
    );
}

/// Verifies that a user-defined function cannot shadow a builtin function even when
/// the case differs (e.g., `STRLEN` vs `strlen`).
#[test]
fn test_error_cannot_redeclare_builtin_function_differing_only_by_case() {
    expect_error(
        "<?php function STRLEN(string $value): int { return 0; }",
        "Cannot redeclare built-in function: strlen",
    );
}

/// Verifies that a user-defined function cannot shadow a filesystem builtin function
/// (e.g., `touch`) even when the signature differs.
#[test]
fn test_error_cannot_redeclare_filesystem_builtin_function() {
    expect_error(
        "<?php function touch(string $path): bool { return true; }",
        "Cannot redeclare built-in function: touch",
    );
}

/// Verifies that accessing a user-defined constant with incorrect casing produces
/// an undefined constant error (constants are case-sensitive in PHP).
#[test]
fn test_error_user_constants_are_case_sensitive() {
    expect_error(
        "<?php const MyConst = 1; echo myconst;",
        "Undefined constant: myconst",
    );
}

/// Verifies that a typed parameter with a default value that does not match the
/// declared type produces a type mismatch error at declaration time.
#[test]
fn test_error_typed_default_parameter_rejects_mismatched_default() {
    expect_error(
        "<?php function foo(int $x = \"hello\") { echo $x; }",
        "Function 'foo' parameter $x expects int, got string",
    );
}

/// Verifies that passing a named argument that does not match any parameter name
/// produces an error.
#[test]
fn test_error_named_arguments_reject_unknown_parameter() {
    expect_error(
        "<?php function greet($name) { echo $name; } greet(age: 30);",
        "Function 'greet' has no parameter $age",
    );
}

/// Verifies an unknown string-literal callback passed to `call_user_func_array` with a
/// runtime-opaque (non-array-literal) second argument is rejected as an undefined function,
/// instead of being accepted and deferring to a mangle panic / dangling symbol at codegen.
#[test]
fn test_error_call_user_func_array_unknown_string_callback() {
    expect_error(
        "<?php $args = [1, 2]; call_user_func_array(\"does_not_exist\", $args);",
        "Undefined function: does_not_exist",
    );
}

/// Verifies that positional arguments cannot follow named arguments in a call.
#[test]
fn test_error_named_arguments_reject_positional_after_named() {
    expect_error(
        "<?php function greet($name, $age) { echo $name; } greet(name: \"Alice\", 30);",
        "Function 'greet' cannot use positional arguments after named arguments",
    );
}

/// Verifies that a parameter cannot be assigned twice via named arguments.
#[test]
fn test_error_named_arguments_reject_duplicate_assignment() {
    expect_error(
        "<?php function greet($name) { echo $name; } greet(\"Alice\", name: \"Bob\");",
        "Function 'greet' parameter $name is already assigned",
    );
}

/// CUF forwards target names but still rejects assigning its callback parameter twice.
#[test]
fn test_error_named_arguments_cuf_rejects_duplicate_callback() {
    expect_error(
        "<?php call_user_func('strlen', callback: 'strlen', string: 'value');",
        "Builtin 'call_user_func' parameter $callback is already assigned",
    );
}

/// Verifies that spread arguments from associative arrays are subject to the same
/// unknown-parameter checks as regular named arguments.
#[test]
fn test_error_named_arguments_reject_unknown_assoc_spread_literal_parameter() {
    expect_error(
        "<?php function greet($name) { echo $name; } greet(...[\"age\" => 30]);",
        "Function 'greet' has no parameter $age",
    );
}

/// Verifies that a parameter cannot be assigned twice even when one assignment comes
/// from a spread associative literal and another from a named argument.
#[test]
fn test_error_named_arguments_reject_duplicate_assoc_spread_literal_assignment() {
    expect_error(
        "<?php function greet($name) { echo $name; } greet(...[\"name\" => \"Alice\"], name: \"Bob\");",
        "Function 'greet' parameter $name is already assigned",
    );
}

/// Verifies that named arguments targeting a builtin function with an unknown
/// parameter name (e.g., `strlen(value: ...)` instead of `strlen(value:)`)
/// produce an error.
#[test]
fn test_error_named_arguments_reject_unknown_builtin_parameter() {
    expect_error(
        "<?php strlen(value: \"hello\");",
        "Builtin 'strlen' has no parameter $value",
    );
}

/// Verifies that builtin variadic parameters cannot be addressed by name when the
/// builtin does not declare that parameter (e.g., `printf(values: ...)` where
/// `printf` has a variadic `format` and no `values` parameter).
#[test]
fn test_error_named_arguments_reject_builtin_variadic_named_parameter() {
    expect_error(
        "<?php printf(format: \"%s\", values: \"hello\");",
        "Builtin 'printf' has no parameter $values",
    );
}

/// Verifies that positional arguments cannot follow spread arguments in a call.
#[test]
fn test_error_named_arguments_reject_positional_after_spread() {
    expect_error(
        "<?php function greet($name, $age) { echo $name; } $args = [\"Alice\"]; greet(...$args, 30);",
        "Function 'greet' cannot use positional arguments after spread arguments",
    );
}

/// Verifies a property with PHP's unrestricted `array` declaration remains a valid spread
/// source after the checker preserves its indexed-or-associative storage contract.
#[test]
fn test_declared_array_property_is_valid_spread_source() {
    expect_no_error(
        r#"<?php
function collect_args(...$args): void {}
class SpreadTarget { public function __construct(...$args) {} }
class SpreadHolder {
    public array $args = [];
    public function run(): void {
        collect_args(...$this->args);
        $class = SpreadTarget::class;
        new $class(...$this->args);
    }
}
"#,
    );
}

/// Verifies that spread arguments cannot follow named arguments in a call.
#[test]
fn test_error_named_arguments_reject_spread_after_named() {
    expect_error(
        "<?php function greet($name, $age) { echo $name; } $args = [30]; greet(name: \"Alice\", ...$args);",
        "Function 'greet' cannot use argument unpacking after named arguments",
    );
}

/// Verifies that a *static string-keyed* unpack after a named argument is
/// rejected as well. PHP raises "Cannot use argument unpacking after named
/// arguments" while compiling the call, so the shape is illegal even though the
/// unpacked keys are statically known and would otherwise be rewritten into
/// named arguments before planning.
#[test]
fn test_error_named_arguments_reject_static_assoc_spread_after_named() {
    expect_error(
        "<?php function greet($name, $age = 0) { echo $name; } greet(name: \"Alice\", ...[\"age\" => 30]);",
        "Function 'greet' cannot use argument unpacking after named arguments",
    );
}

/// Verifies that the unpack-after-named rule reaches instance method calls.
#[test]
fn test_error_named_arguments_reject_spread_after_named_on_method() {
    expect_error(
        "<?php class C { function m($a, $b = 0) { echo $a; } } (new C)->m(a: 1, ...[\"b\" => 2]);",
        "Method C::m cannot use argument unpacking after named arguments",
    );
}

/// Verifies that the unpack-after-named rule reaches static method calls.
#[test]
fn test_error_named_arguments_reject_spread_after_named_on_static_method() {
    expect_error(
        "<?php class C { static function m($a, $b = 0) { echo $a; } } C::m(a: 1, ...[\"b\" => 2]);",
        "Static method C::m cannot use argument unpacking after named arguments",
    );
}

/// Verifies that the unpack-after-named rule reaches constructor calls.
#[test]
fn test_error_named_arguments_reject_spread_after_named_on_constructor() {
    expect_error(
        "<?php class C { function __construct($a, $b = 0) { echo $a; } } new C(a: 1, ...[\"b\" => 2]);",
        "Constructor 'C::__construct' cannot use argument unpacking after named arguments",
    );
}

/// Verifies that the unpack-after-named rule reaches builtin calls.
#[test]
fn test_error_named_arguments_reject_spread_after_named_on_builtin() {
    expect_error(
        "<?php echo str_pad(string: \"x\", ...[\"length\" => 3]);",
        "Builtin 'str_pad' cannot use argument unpacking after named arguments",
    );
}

/// Verifies that the unpack-after-named rule reaches closure calls.
#[test]
fn test_error_named_arguments_reject_spread_after_named_on_closure() {
    expect_error(
        "<?php $f = function ($a, $b = 0) { echo $a; }; $f(a: 1, ...[\"b\" => 2]);",
        "callable $f cannot use argument unpacking after named arguments",
    );
}

/// Verifies that the unpack-after-named rule reaches first-class callables.
#[test]
fn test_error_named_arguments_reject_spread_after_named_on_first_class_callable() {
    expect_error(
        "<?php function f($a, $b = 0) { echo $a; } $c = f(...); $c(a: 1, ...[\"b\" => 2]);",
        "first-class callable cannot use argument unpacking after named arguments",
    );
}

/// Verifies that the unpack-after-named rule still applies when the callee is a
/// string callable resolved at run time, where no signature is available to plan
/// against. PHP rejects the shape syntactically, so the callee being unknown is
/// not an excuse to accept it.
#[test]
fn test_error_named_arguments_reject_spread_after_named_on_string_callable() {
    expect_error(
        "<?php function f($a, $b = 0) { echo $a; } $c = \"f\"; $c(a: 1, ...[\"b\" => 2]);",
        "callable $c cannot use argument unpacking after named arguments",
    );
}

/// Verifies that the unpack-after-named rule still applies to `new $class(...)`,
/// where the constructor is not resolvable at compile time.
#[test]
fn test_error_named_arguments_reject_spread_after_named_on_dynamic_constructor() {
    expect_error(
        "<?php class C { function __construct($a, $b = 0) { echo $a; } } $k = \"C\"; new $k(a: 1, ...[\"b\" => 2]);",
        "Dynamic constructor cannot use argument unpacking after named arguments",
    );
}

/// Verifies that even when a spread provides positional arguments, named arguments
/// are still processed, and a missing required parameter is still reported.
#[test]
fn test_error_named_arguments_after_positional_spread_still_rejects_missing_required_param() {
    expect_error(
        r#"<?php
function sum3($a, $b, $c) {
    return $a + $b + $c;
}
$args = [10];
echo sum3(...$args, a: 1, b: 20);
"#,
        "Function 'sum3' missing required parameter $c",
    );
}

/// Verifies that extern functions (FFI) reject named arguments with unknown
/// parameter names.
#[test]
fn test_error_named_arguments_reject_unknown_extern_parameter() {
    expect_error(
        "<?php extern function abs(int $n): int; abs(value: -1);",
        "Extern function 'abs' has no parameter $value",
    );
}

/// Verifies that a function with a declared return type that returns a mismatched
/// type (without being called) produces a return type mismatch error.
#[test]
fn test_error_function_declared_return_type_rejects_mismatch_without_call() {
    expect_error(
        "<?php function foo(): string { return 1; }",
        "Function 'foo' return type expects string, got int",
    );
}

/// Verifies that a function with a declared return type that is violated when
/// invoked via first-class callable syntax produces the expected error.
#[test]
fn test_error_function_declared_return_type_rejects_mismatch_via_first_class_callable() {
    expect_error(
        "<?php function foo(): string { return 1; } $f = foo(...);",
        "Function 'foo' return type expects string, got int",
    );
}

/// Verifies that a bare `return;` inside a function with a non-void return type
/// produces an error.
#[test]
fn test_error_function_declared_return_type_rejects_bare_return() {
    expect_error(
        "<?php function foo(): ?int { return; }",
        "Function 'foo' return type must return a value of type",
    );
}

/// Verifies that a typed closure parameter rejects a mismatched argument type
/// at the call site.
#[test]
fn test_error_typed_closure_param_rejects_wrong_argument() {
    expect_error(
        "<?php $f = function (int $x) { echo $x; }; $f(\"hello\");",
        "callable $f parameter $x expects int, got string",
    );
}

/// Verifies that a first-class callable capturing a typed function rejects a
/// mismatched argument type at the call site.
#[test]
fn test_error_typed_first_class_callable_rejects_wrong_argument() {
    expect_error(
        "<?php function foo(int $x) { echo $x; } $f = foo(...); $f(\"hello\");",
        "callable $f parameter $x expects int, got string",
    );
}

/// Verifies that `void` cannot be used as a parameter type in a user-defined function.
#[test]
fn test_error_void_parameter_type_is_rejected() {
    expect_error(
        "<?php function foo(void $x) { }",
        "Function 'foo' parameter $x cannot use type void",
    );
}

/// Verifies that a variadic parameter with an explicit type annotation (e.g., `int ...$xs`)
/// is accepted and type-checks without error.
#[test]
fn test_typed_variadic_parameter_is_accepted() {
    assert!(check_source("<?php function foo(int ...$xs): int { return array_sum($xs); } foo(1, 2, 3);").is_ok());
}

/// Verifies that the declared element type of a typed variadic is enforced against each argument:
/// passing a string to `int ...$xs` is rejected. Regression test — the hint was previously dropped.
#[test]
fn test_error_typed_variadic_rejects_wrong_argument_type() {
    expect_error(
        "<?php function sum(int ...$nums): int { return array_sum($nums); } sum(\"a\", \"b\");",
        "Function 'sum' variadic parameter $nums expects int, got string",
    );
}

/// Verifies that the declared element type of a typed variadic method parameter is enforced.
#[test]
fn test_error_typed_variadic_method_rejects_wrong_argument_type() {
    expect_error(
        "<?php class C { public function add(int ...$n): int { return count($n); } } $c = new C(); $c->add(\"x\");",
        "Method C::add variadic parameter $n expects int, got string",
    );
}

/// Verifies that an *untyped* variadic still accepts heterogeneous arguments (no enforcement).
#[test]
fn test_untyped_variadic_accepts_mixed_arguments() {
    assert!(check_source(
        "<?php function f(...$xs): int { return count($xs); } f(1, \"a\", 2.5);"
    )
    .is_ok());
}

/// Verifies that a dynamic method call with named arguments is rejected with a clear diagnostic
/// (the target method name is a runtime value, so parameter names are unknown at compile time).
/// The internal `call_user_func` desugaring must not leak into the message.
#[test]
fn test_error_dynamic_method_call_rejects_named_arguments() {
    expect_error(
        "<?php class C { public function op(int $a, int $b): int { return $a - $b; } } $c = new C(); $m = \"op\"; $c->$m(b: 3, a: 10);",
        "Named arguments are not supported in dynamic calls",
    );
}

/// Verifies that a nullable by-reference parameter (e.g., `?int &$x`) refuses argument
/// storage whose current value PHP itself rejects at the bind: an array or an object cannot
/// be coerced to `?int`, so the call raises `TypeError` before the callee runs. A concrete
/// int local binds instead; the EIR promotion widens its slot to the parameter's tagged cell.
#[test]
fn test_error_nullable_by_ref_parameter_rejects_incompatible_storage() {
    for local in ["$value = [];", "$value = new stdClass();"] {
        expect_error(
            &format!(
                "<?php function out(?int &$slot): void {{ $slot = 7; }} {local} out($value);"
            ),
            "needs a variable holding an int or null",
        );
    }
}

/// A concrete local read earlier in the same loop as the `?int &$v` call is refused: that read
/// is lowered with the pre-call int type but executes again after the callee's write-back, so it
/// would print the tagged cell's payload instead of the callee's null (and loop conditions like
/// `$x !== null` would never see it). Reading only after the call compiles.
#[test]
fn test_error_nullable_by_ref_in_loop_refuses_earlier_read() {
    for body in [
        "for ($i = 0; $i < 2; $i++) { var_dump($x); clear($x); }",
        "while ($x !== null && $n < 5) { $n++; clear($x); }",
        "do { var_dump($x); clear($x); } while (false);",
    ] {
        let source = format!(
            "<?php function clear(?int &$v): void {{ $v = null; }} \
             function run(): void {{ $x = 1; $n = 0; {body} }}"
        );
        expect_error(&source, "read earlier in the same loop");
    }
    // The read after the call in each iteration is lowered with the post-call `?int` type.
    assert!(check_source(
        "<?php function clear(?int &$v): void { $v = null; } \
         function run(): void { $x = 1; for ($i = 0; $i < 2; $i++) { clear($x); var_dump($x); } }"
    )
    .is_ok());
}

/// A `foreach` key is a boxed `Mixed` cell at runtime regardless of the source array's key type,
/// so it can never be the inline tagged cell a `?int &$v` parameter reads: the binding is refused
/// at compile time instead of letting the callee write a tagged pair over a box pointer.
#[test]
fn test_error_nullable_by_ref_refuses_foreach_key() {
    expect_error(
        "<?php function set(?int &$v): void { $v = 3; } \
         foreach ([1, 2] as $k => $v) { set($k); var_dump($k); }",
        "needs a variable holding an int or null",
    );
}

/// A bool local is not promoted into the `?int` cell: PHP coerces it at the bind, but the
/// promotion does not convert the value, so a callee that never writes would leave the variable
/// a bool where PHP reports int. Refused with the satisfiable recoveries instead.
#[test]
fn test_error_nullable_by_ref_refuses_bool_local() {
    expect_error(
        "<?php function nop(?int &$v): void {} $b = true; nop($b); var_dump($b);",
        "needs a variable holding an int or null",
    );
    // An int-valued bool (`$b = false` would still be a bool) is refused the same way; an int
    // local binds.
    assert!(check_source(
        "<?php function nop(?int &$v): void {} $i = 0; nop($i); var_dump($i);"
    )
    .is_ok());
}

/// `call_user_func_array('set', [&$a])` dispatches through a runtime descriptor: there is no
/// call boundary at which the caller's slot could be widened to the `?int` cell, so the binding
/// is refused at compile time instead of fataling at run time.
#[test]
fn test_error_nullable_by_ref_through_call_user_func_array_refused() {
    expect_error(
        "<?php function set(?int &$v): void { $v = 3; } $a = 1; call_user_func_array('set', [&$a]);",
        "cannot bind $a through callable descriptor dispatch",
    );
    // A variable already holding the tagged cell needs no promotion and still works.
    assert!(check_source(
        "<?php function set(?int &$v): void { $v = 3; } ?int $a = null; call_user_func_array('set', [&$a]);"
    )
    .is_ok());
}

/// A declared `array<?int>` local has no by-reference writeback conversion for its tagged
/// nullable-int slots, so binding it to `?array &$a` is a clean compile error (it used to
/// crash the compiler while lowering the writeback).
#[test]
fn test_error_declared_nullable_int_array_by_ref_requires_boxed_storage() {
    expect_error(
        "<?php function keep(?array &$a): void {} function run(): void { array<?int> $vals = [1, null]; keep($vals); } run();",
        "requires a variable with mixed/union/nullable storage when passed by reference",
    );
}

/// A declared array of typed hashes (`array<array<string, Item>>`) cannot keep its typed slot
/// across `?array &$a`: the writeback does not check hash values, so a callee could leave an
/// object of another class there. The binding is the ordinary compile error instead.
#[test]
fn test_error_declared_typed_hash_array_by_ref_requires_boxed_storage() {
    expect_error(
        "<?php class Item { public int $id = 1; } function keep(?array &$a): void {} function run(): void { array<array<string, Item>> $rows = [[\"k\" => new Item()]]; keep($rows); } run();",
        "requires a variable with mixed/union/nullable storage when passed by reference",
    );
}

/// A declared-type local passed by reference both to a nullable parameter (through a boxed
/// writeback cell) and to a typed parameter (by its direct address) in one call cannot share
/// one reference, so the call is rejected instead of silently losing a write.
#[test]
fn test_error_declared_local_split_across_nullable_and_typed_by_ref_params() {
    expect_error(
        "<?php function f(?float &$a, float &$b): void { $a = 2.0; $b = 3.0; } function run(): void { float $v = 1.0; f($v, $v); echo $v; } run();",
        "is passed by reference to a nullable parameter and to a typed parameter of the same call",
    );
}

/// The same split through an element: a declared array passed whole to a nullable
/// by-reference parameter (boxed writeback cell) and one of its elements to another
/// by-reference parameter (bound in place) of the same call, in either order, is rejected
/// instead of letting the writeback overwrite the element write.
#[test]
fn test_error_declared_array_split_across_nullable_whole_and_element_by_ref_params() {
    for (decl, call) in [
        ("function f(?array &$whole, int &$element): void { if ($whole !== null) { $whole[0] = 2; $element = 3; } }", "f($a, $a[0]);"),
        ("function f(int &$element, ?array &$whole): void { $element = 3; }", "f($a[0], $a);"),
        ("function f(?array &$whole, int &$element): void {}", "f($a, $a[0][0]);"),
    ] {
        let local = if call.contains("[0][0]") { "array<array<int>> $a = [[1]];" } else { "array<int> $a = [1];" };
        expect_error(
            &format!("<?php {decl} function run(): void {{ {local} {call} echo json_encode($a); }} run();"),
            "is passed by reference to a nullable parameter and to a typed parameter of the same call",
        );
    }
}

/// Mixed-local widening does not relabel an existing concrete reference set.
#[test]
fn test_error_mixed_by_ref_shared_scalar_cell_still_requires_boxed_storage() {
    for call in ["replaceScalar($value);", "replaceScalar(slot: $value);"] {
        expect_error(
            &format!("<?php function replaceScalar(mixed &$slot): void {{ $slot = 'changed'; }} $value = 1; $alias =& $value; {call}"),
            "requires a variable with mixed/union/nullable storage when passed by reference",
        );
    }
}

/// An untyped reference parameter also uses canonical Mixed storage and cannot relabel aliases.
#[test]
fn test_error_untyped_by_ref_shared_scalar_cell_still_requires_boxed_storage() {
    for call in ["replaceScalar($value);", "replaceScalar(slot: $value);"] {
        expect_error(
            &format!("<?php function replaceScalar(&$slot): void {{ $slot = 'changed'; }} $value = 1; $alias =& $value; {call}"),
            "requires a variable with mixed/union/nullable storage when passed by reference",
        );
    }
}

/// Rebinding a managed-entry alias to a concrete scalar cell clears the old boxed provenance.
#[test]
fn test_error_mixed_by_ref_rebound_scalar_alias_still_requires_boxed_storage() {
    expect_error(
        "<?php function replaceScalar(mixed &$slot): void { $slot = 'changed'; } $items = ['k' => new stdClass()]; $alias =& $items['k']; $scalar = 1; $alias =& $scalar; replaceScalar($alias);",
        "requires a variable with mixed/union/nullable storage when passed by reference",
    );
}

/// Managed provenance created on only one control-flow path cannot authorize the join binding.
#[test]
fn test_error_conditional_managed_alias_does_not_relabel_scalar_reference_cell() {
    for source in [
        "<?php function replaceScalar(mixed &$slot): void { $slot = 'changed'; } $scalar = 1; $alias =& $scalar; if ($argc > 1) { $items = ['k' => new stdClass()]; $alias =& $items['k']; } replaceScalar($alias);",
        "<?php function replaceScalar(mixed &$slot): void { $slot = 'changed'; } $items = ['k' => new stdClass()]; $alias =& $items['k']; if ($argc > 1) { $scalar = 1; $alias =& $scalar; } replaceScalar($alias);",
        "<?php function replaceScalar(mixed &$slot): void { $slot = 'changed'; } $items = ['k' => new stdClass()]; $alias =& $items['k']; for ($i = 0; $i < 2; $i++) { replaceScalar($alias); $scalar = 1; $alias =& $scalar; }",
    ] {
        expect_error(
            source,
            "requires a variable with mixed/union/nullable storage when passed by reference",
        );
    }
}

// -- Include/require path expression errors --

/// Verifies that a static closure cannot capture `$this` from the enclosing scope.
#[test]
fn test_error_static_closure_uses_this() {
    expect_error(
        "<?php class C { public int $count = 5; public function bad() { $f = static function() { return $this->count; }; return $f; } }",
        "Cannot use $this inside a static closure",
    );
}

/// Verifies that `$this` in a multi-operand `echo` is rejected in a static closure, like the
/// single-operand form.
#[test]
fn test_error_static_closure_uses_this_in_multi_operand_echo() {
    expect_error(
        "<?php class C { public int $count = 5; public function bad() { $f = static function() { echo $this->count, \"x\"; }; return $f; } }",
        "Cannot use $this inside a static closure",
    );
}

/// Verifies that a static closure rejects `$this` in every expression shape that makes a
/// non-static closure capture it.
#[test]
fn test_error_static_closure_uses_this_in_nested_expression_shapes() {
    for body in [
        "$c = clone $this;",
        "$x = &$this->count;",
        "yield $this->count;",
        "yield $this->count => 1;",
        "yield from [$this->count];",
        "$a = $b = $this->count;",
        "echo $this->count = 1;",
        "echo $this::class;",
        "echo $this::$shared;",
        "echo $this::LIMIT;",
        "$n = 'C'; $o = new $n($this);",
        "echo \"<$this->count>\";",
        "return function () { return clone $this; };",
    ] {
        expect_error(
            &format!("<?php class C {{ const LIMIT = 1; public static $shared = 1; public int $count = 5; public function bad() {{ $f = static function() {{ {body} }}; return $f; }} }}"),
            "Cannot use $this inside a static closure",
        );
    }
}

/// Verifies that a static arrow function (`static fn()`) cannot capture `$this`
/// from the enclosing scope.
#[test]
fn test_error_static_arrow_closure_uses_this() {
    expect_error(
        "<?php class C { public int $count = 5; public function bad() { $f = static fn() => $this->count; return $f; } }",
        "Cannot use $this inside a static closure",
    );
}

/// Verifies that `isset($this->prop)` in a static closure is still rejected
/// because `$this->prop` is a real property access, not a bare existence probe
/// (issue #359 regression guard).
#[test]
fn test_error_static_closure_isset_this_property_still_rejected() {
    expect_error(
        "<?php $f = static function(): bool { return isset($this->prop); };",
        "Cannot use $this inside a static closure",
    );
}

/// Verifies that a by-value self-capture (`use($f)`) is still rejected as
/// undefined because the variable is not yet assigned (issue #382 guard).
#[test]
fn test_error_by_value_self_capture_still_undefined() {
    expect_error(
        "<?php $f = function() use($f) { return $f; };",
        "Undefined variable in use()",
    );
}

/// Verifies that a by-ref capture of a variable that is NOT the assignment
/// target is still rejected as undefined (issue #382 guard).
#[test]
fn test_error_by_ref_capture_not_assignment_target_still_undefined() {
    expect_error(
        "<?php $g = function() use(&$h) { return $h; };",
        "Undefined variable in use()",
    );
}

/// Issue #892: the MIRROR of the test above — a NON-nullable by-reference parameter handed
/// a variable that holds `null`.
///
/// This one had no diagnostic at all. `types_compatible` accepts `Void` for `Int`, `Float`
/// and `Bool`, which is right for a by-VALUE parameter (PHP coerces null to `0`/`0.0`/
/// `false` there) and wrong for a by-reference one: nothing coerces the caller's slot, so
/// the call was admitted with the local still typed `Void`, the callee wrote an int through
/// the reference, and the first thing the caller did with the local reached EIR lowering as
/// an operation on a null. The reported shape produced a positionless
/// `unsupported EIR backend feature: icmp for PHP type Void`.
///
/// php-src agrees with the rejection: measured on 8.5.10,
/// `function out(int &$s) {} $x = null; out($x);` throws
/// `TypeError: out(): Argument #1 ($s) must be of type int, null given`.
#[test]
fn test_error_non_nullable_by_ref_parameter_rejects_a_null_variable() {
    // `string` is in the list even though `types_compatible` never accepted `Void` for it:
    // it used to reach the generic "expects Str, got Void" mismatch further down, and this
    // pins that the by-reference position now answers with the recovery instead.
    for declared in ["int", "float", "bool", "string"] {
        expect_error(
            &format!(
                "<?php function out({declared} &$slot) {{ }} $value = null; out($value); \
                 echo $value;"
            ),
            "a by-reference parameter writes back through the caller's variable",
        );
    }
}

/// The recovery the diagnostic above prints has to work, on both of its branches: seeding
/// the variable with a value of the declared type, or declaring the parameter nullable and
/// giving the variable nullable storage.
#[test]
fn test_by_ref_null_recovery_compiles() {
    // Recovery 1: initialize the variable with a value of the declared type.
    assert!(check_source(
        "<?php function out(int &$slot) { $slot = 7; } $value = 0; out($value); echo $value;"
    )
    .is_ok());

    // Recovery 2: make BOTH the parameter and the variable nullable. A concrete int local
    // also binds now (`?int &$slot` takes it with the parameter's tagged cell), but a local
    // that only ever holds `null` is given boxed `mixed` storage by the pre-scan (so a callee
    // can write any value through it), and a boxed cell cannot be the tagged cell a `?int`
    // parameter reads. That is why the diagnostic names the variable in this branch too; the
    // first version of the message said "declare the parameter nullable" and that advice did
    // not compile for a bare `null` local.
    assert!(check_source(
        "<?php function out(?int &$slot) { $slot = 7; } ?int $value = null; out($value); echo $value;"
    )
    .is_ok());
    assert!(check_source(
        "<?php function out(?int &$slot) { $slot = 7; } $value = 1; out($value); echo $value;"
    )
    .is_ok());
    assert!(check_source(
        "<?php function out(?int &$slot) { $slot = 7; } $value = null; out($value);"
    )
    .is_err());
}
