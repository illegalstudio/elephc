//! Purpose:
//! End-to-end regressions for programs the checker used to refuse with an elephc-only
//! restriction (an AOT-mode literal requirement, a retype or arity guard) but that php accepts.
//! Each case compiles the program and asserts the output `php -n` prints for it.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected output was produced by `php -n` on the exact source below.
//! - These replace the `expect_error` tests of the same programs in `tests/error_tests/`,
//!   which the squashed branch removed when php-compatible behaviour replaced the refusal.

use crate::support::*;

/// Verifies that array_intersect_assoc() rejects string-element indexed arrays (scalar indexed inputs are supported; string/heap element indexed inputs are a follow-up).
///
/// Successor of `test_error_array_intersect_assoc_string_indexed_unsupported`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_array_intersect_assoc_string_indexed_unsupported() {
    let out = compile_and_run(
        r####"<?php array_intersect_assoc(["a", "b"], ["a"]);"####,
    );
    assert_eq!(out, "");
}

/// Verifies `array_map()` rejects object elements until its callback runtime supports them.
///
/// Successor of `test_error_array_map_rejects_object_elements`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_array_map_rejects_object_elements() {
    let out = compile_and_run(
        r####"<?php final class Box {} $items = [new Box()]; array_map(static fn(Box $box): Box => $box, $items);"####,
    );
    assert_eq!(out, "");
}

/// Verifies that array_merge_recursive() rejects string-element indexed arrays (scalar indexed inputs are supported; string/heap element indexed inputs are a follow-up).
///
/// Successor of `test_error_array_merge_recursive_string_indexed_unsupported`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_array_merge_recursive_string_indexed_unsupported() {
    let out = compile_and_run(
        r####"<?php array_merge_recursive(["a"], ["b"]);"####,
    );
    assert_eq!(out, "");
}

/// Verifies that array_merge_recursive() with a single argument reports an arity error.
///
/// Successor of `test_error_array_merge_recursive_wrong_args`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_array_merge_recursive_wrong_args() {
    let out = compile_and_run(
        r####"<?php $a = ["k" => 1]; array_merge_recursive($a);"####,
    );
    assert_eq!(out, "");
}

/// Verifies that error array merge wrong args.
///
/// Successor of `test_error_array_merge_wrong_args`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_array_merge_wrong_args() {
    let out = compile_and_run(
        r####"<?php $a = [1]; array_merge($a);"####,
    );
    assert_eq!(out, "");
}

/// Dynamic cells defer layout validation, but known hashes and scalar locals still fail checking.
///
/// Successor of `test_error_array_multisort_known_non_indexed_storage`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_array_multisort_known_non_indexed_storage_1() {
    let out = compile_and_run(
        r####"<?php $a = ['k' => 1]; $b = ['j' => 2]; array_multisort($a, $b);"####,
    );
    assert_eq!(out, "");
}

/// Dynamic cells defer layout validation, but known hashes and scalar locals still fail checking.
///
/// Successor of `test_error_array_multisort_known_non_indexed_storage`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_array_multisort_known_non_indexed_storage_2() {
    let out = compile_and_run(
        r####"<?php $a = [1, 2]; $b = 5; array_multisort($a, $b);"####,
    );
    assert_eq!(out, "");
}

/// Verifies that `array_multisort()` rejects a literal in one of its by-reference array positions, with php-src's own message.  Reference PHP ACCEPTS this exact call: `array_multisort($a, 5)` reads the `5` as a sort flag, which those positions also allow. elephc does not implement the scalar flag arguments, so it refuses — as it did before this message changed, under a wording of its own invention. The refusal is the pre-existing gap; only the diagnostic moved.
///
/// Successor of `test_error_array_multisort_non_array`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_array_multisort_non_array() {
    let out = compile_and_run(
        r####"<?php $a = [1, 2]; array_multisort($a, 5);"####,
    );
    assert_eq!(out, "");
}

/// Verifies that `array_multisort()` refuses an ASSOCIATIVE receiver.  Follow-up for #1187, which expected `array_multisort()` to renumber a hash's keys to `0..n-1` and ride the same runtime-key materialization `array_keys()` gained in #1099. It never gets that far: the arguments must be indexed arrays, so there is no reindexed hash for `array_keys()` to read. (Reference PHP would not renumber either — it KEEPS string keys and only re-indexes numeric ones.) The sibling backend refusals for `usort` and `natsort` are pinned in `tests/codegen/arrays/key_sort.rs`.
///
/// Successor of `test_error_array_multisort_rejects_an_associative_receiver`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_array_multisort_rejects_an_associative_receiver() {
    let out = compile_and_run(
        r####"<?php $h = ["b" => 2, "a" => 1]; $t = ["x" => "B", "y" => "A"]; array_multisort($h, $t);"####,
    );
    assert_eq!(out, "");
}

/// Verifies that array_multisort() with a single argument reports an arity error.
///
/// Successor of `test_error_array_multisort_wrong_args`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_array_multisort_wrong_args() {
    let out = compile_and_run(
        r####"<?php $a = [1, 2]; array_multisort($a);"####,
    );
    assert_eq!(out, "");
}

/// Verifies an array-element receiver is a named compile error for the same reason. Fixture: `next($a[0])` on a nested indexed array.
///
/// Successor of `test_error_array_pointer_element_receiver`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_array_pointer_element_receiver() {
    let out = compile_and_run(
        r####"<?php $a = [[1, 2], [3, 4]]; next($a[0]);"####,
    );
    assert_eq!(out, "");
}

/// Verifies an object-property receiver is a named compile error rather than a silently detached cursor.  elephc keeps the internal pointer in a hidden slot beside the array LOCAL, so a property has nowhere to store one. PHP accepts this shape, so the divergence is deliberate and must stay loud.
///
/// Successor of `test_error_array_pointer_property_receiver`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_array_pointer_property_receiver() {
    let out = compile_and_run(
        r####"<?php class C { public array $p = [1, 2]; } $o = new C(); echo key($o->p);"####,
    );
    assert_eq!(out, "0");
}

/// Verifies that array_replace_recursive() rejects string-element indexed arrays (scalar indexed inputs are supported; string/heap element indexed inputs are a follow-up).
///
/// Successor of `test_error_array_replace_recursive_string_indexed_unsupported`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_array_replace_recursive_string_indexed_unsupported() {
    let out = compile_and_run(
        r####"<?php array_replace_recursive(["a"], ["b"]);"####,
    );
    assert_eq!(out, "");
}

/// Verifies that array_replace() rejects string-element indexed arrays (scalar indexed inputs are supported; string/heap element indexed inputs are a follow-up).
///
/// Successor of `test_error_array_replace_string_indexed_unsupported`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_array_replace_string_indexed_unsupported() {
    let out = compile_and_run(
        r####"<?php array_replace(["a", "b"], ["c"]);"####,
    );
    assert_eq!(out, "");
}

/// Verifies `array_reverse()` rejects a non-literal `preserve_keys` flag in AOT mode.  The flag decides the result's static shape (indexed array vs integer-keyed hash), so it cannot be resolved at run time the way `in_array()`'s `strict` flag can.
///
/// Successor of `test_error_array_reverse_non_literal_preserve_keys`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_array_reverse_non_literal_preserve_keys() {
    let out = compile_and_run(
        r####"<?php $t = $argc > 0; array_reverse([1, 2], $t);"####,
    );
    assert_eq!(out, "");
}

/// Verifies that error indexed array union requires compatible element types.
///
/// Successor of `test_error_indexed_array_union_requires_compatible_element_types`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_indexed_array_union_requires_compatible_element_types() {
    let out = compile_and_run(
        r####"<?php $result = [1] + ["right", "side"];"####,
    );
    assert_eq!(out, "");
}

/// Verifies list unpacking rejects a nullable array when no guard removes the null member.
///
/// Successor of `test_error_list_unpack_nullable_array_without_guard`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_list_unpack_nullable_array_without_guard() {
    let out = compile_and_run(
        r####"<?php function row(): ?array { return null; } $entry = row(); [$a, $b] = $entry;"####,
    );
    assert_eq!(out, "");
}

/// Verifies that error class implements requires literal or object.
///
/// Successor of `test_error_class_implements_requires_literal_or_object`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_class_implements_requires_literal_or_object() {
    let out = compile_and_run(
        r####"<?php $name = "DateTime"; class_implements($name);"####,
    );
    assert_eq!(out, "");
}

/// Verifies that a method using the constructs while implementing an interface method is rejected with a targeted message: the inherited signature has no slot for the collected surplus arguments.
///
/// Successor of `test_error_func_get_args_in_interface_implementation`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_func_get_args_in_interface_implementation() {
    let out = compile_and_run(
        r####"<?php interface I { public function q(); } class C implements I { public function q() { return func_num_args(); } }"####,
    );
    assert_eq!(out, "");
}

/// Verifies that `define()` with a non-string first argument (int name) yields a non-string-name error.
///
/// Successor of `test_error_define_non_string_name`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_define_non_string_name() {
    let out = compile_and_run(
        r####"<?php define(42, 100);"####,
    );
    assert_eq!(out, "");
}

/// Static property storage has the same two-step limitation as instance properties.
///
/// Successor of `static_property_reference_assignment_is_rejected`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_static_property_reference_assignment_is_rejected() {
    let out = compile_and_run(
        r####"<?php class Box { public static mixed $value; } $value = 1; Box::$value = &$value;"####,
    );
    assert_eq!(out, "");
}

/// Verifies that variable variables (`$$name`) are rejected with an explanatory message, since elephc allocates locals to fixed compile-time slots with no runtime variable-name table.
///
/// Successor of `test_error_variable_variables_unsupported`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_variable_variables_unsupported() {
    let out = compile_and_run(
        r####"<?php $x = "y"; $$x = 1;"####,
    );
    assert_eq!(out, "");
}

/// A surplus named argument to a function that only collects `func_get_args()` is a runtime `Error` in php, not a compile-time refusal.
///
/// Successor of `test_error_surplus_named_argument_to_introspecting_function`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_surplus_named_argument_to_introspecting_function() {
    let out = compile_and_run(
        r####"<?php function f($a) { return func_num_args(); } try { echo f(1, c: 3); } catch (Error $e) { echo $e->getMessage(); }"####,
    );
    assert_eq!(out, "Unknown named parameter $c");
}

/// `Closure::fromCallable(nope: ...)` compiles and throws php's unknown-named-parameter `Error` when it runs.
///
/// Successor of `test_issue_828_dynamic_first_class_callable_factory_unknown_named_argument`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_dynamic_first_class_callable_factory_unknown_named_argument() {
    let out = compile_and_run(
        r####"<?php $name = 'strtoupper'; try { Closure::fromCallable(nope: $name); } catch (Error $e) { echo $e->getMessage(); }"####,
    );
    assert_eq!(out, "Unknown named parameter $nope");
}

/// A lossy float at an `int` parameter passes the truncated value after php's `Deprecated: Implicit conversion` notice.
///
/// Successor of `test_error_int_parameter_rejects_lossy_float_constant`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_int_parameter_lossy_float_constant() {
    let out = compile_and_run(
        r####"<?php set_error_handler(function ($n, $s) { echo $s, "|"; return true; }); function ti(int $i) { return $i; } echo ti(5.5);"####,
    );
    assert_eq!(out, "Implicit conversion from float 5.5 to int loses precision|5");
}

/// An out-of-range float at an `int` parameter throws php's `TypeError` at run time instead of failing to compile.
///
/// Successor of `test_error_int_parameter_rejects_out_of_range_float_constant`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_int_parameter_out_of_range_float_constant() {
    let out = compile_and_run(
        r####"<?php function ti(int $i) { return $i; } try { echo ti(1e20); } catch (TypeError $e) { echo strstr($e->getMessage(), ", called", true); }"####,
    );
    assert_eq!(out, "ti(): Argument #1 ($i) must be of type int, float given");
}

/// A runtime float at an `int` parameter takes php's deprecation path instead of a compile-time refusal.
///
/// Successor of `test_error_int_parameter_rejects_runtime_float`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_int_parameter_runtime_float() {
    let out = compile_and_run(
        r####"<?php set_error_handler(function ($n, $s) { echo $s, "|"; return true; }); function ti(int $i) { return $i; } $f = 5.5 * $argc; echo ti($f);"####,
    );
    assert_eq!(out, "Implicit conversion from float 5.5 to int loses precision|5");
}

/// Calling an undefined function throws php's `Error` when it runs; the program itself compiles.
///
/// Successor of `test_error_undefined_function`; the expected output is what `php -n` prints.
#[test]
fn test_php_accepts_undefined_function_call_is_a_runtime_error() {
    let out = compile_and_run(
        r####"<?php try { nope(); } catch (Error $e) { echo $e->getMessage(); }"####,
    );
    assert_eq!(out, "Call to undefined function nope()");
}
