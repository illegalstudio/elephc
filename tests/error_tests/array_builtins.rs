//! Purpose:
//! Integration or regression tests for diagnostic coverage of array builtins, including array mixed type checks, array union operand checks, and indexed array union compatible element types.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Invalid PHP snippets are checked through shared diagnostic helpers for messages, spans, and recovery behavior.

use super::*;

/// Splice return typing must not accept a non-array receiver or arbitrary Mixed array returns.
#[test]
fn test_error_declared_array_splice_keeps_non_array_boundaries_checked() {
    expect_error(
        "<?php $values = 7; array_splice($values, 0, 1);",
        "array_splice() first argument must be array",
    );
    expect_error(
        "<?php function notAnArray(mixed $value): array { return $value; } notAnArray(7);",
        "return type expects",
    );
}

/// A boxed PHP array operand must not hide an invalid first or second merge argument.
#[test]
fn test_error_php_array_merge_rejects_non_array_operands() {
    expect_error(
        "<?php function bad(array $items): array { return array_merge($items, 7); } bad([1]);",
        "array_merge() second argument must be array",
    );
    expect_error(
        "<?php function bad(array $items): array { return array_merge(7, $items); } bad([1]);",
        "array_merge() first argument must be array",
    );
}

// Verifies that a heterogeneous associative array with string and integer values widens to `mixed` without error.
/// Verifies that assoc array mixed type checks.
#[test]
fn test_assoc_array_mixed_type_checks() {
    assert!(
        check_source(r#"<?php $a = ["name" => "Alice", "age" => 30];"#).is_ok(),
        "heterogeneous associative-array values should widen to mixed",
    );
}

/// Verifies a negative literal `array_fill()` count stays a runtime `ValueError`, not a diagnostic.
///
/// PHP reports it as a catchable `ValueError` at run time, so the checker must keep accepting the
/// call; the codegen guard covered by `test_array_fill_negative_count_string_value` owns the
/// rejection.
#[test]
fn test_array_fill_negative_count_is_not_a_compile_error() {
    assert!(
        check_source(r#"<?php $a = array_fill(0, -1, "x");"#).is_ok(),
        "array_fill() with a negative count must type-check and fail at run time",
    );
}

// Regression test: array union with a non-array right operand produces a type error.
/// Verifies that error array union requires array operands.
#[test]
fn test_error_array_union_requires_array_operands() {
    expect_error(
        r#"<?php $result = [1, 2] + 3;"#,
        "Array union requires both operands to be arrays",
    );
}

// Regression test: indexed array union with mismatched element types (int vs string) produces a type error.
/// Verifies that error indexed array union requires compatible element types.
#[test]
fn test_error_indexed_array_union_requires_compatible_element_types() {
    expect_error(
        r#"<?php $result = [1] + ["right", "side"];"#,
        "Array union requires compatible indexed array element types",
    );
}

// --- v0.6: array function argument errors ---

/// Verifies that error array reverse wrong args.
///
/// PHP's signature is `array_reverse(array $array, bool $preserve_keys = false)`, so a no-argument
/// call is short by one and a three-argument call is one too many.
#[test]
fn test_error_array_reverse_wrong_args() {
    expect_error(
        "<?php array_reverse();",
        "array_reverse() takes 1 or 2 arguments",
    );
    expect_error(
        "<?php array_reverse([1], true, 1);",
        "array_reverse() takes 1 or 2 arguments",
    );
}

/// Verifies `array_reverse()` rejects a non-literal `preserve_keys` flag in AOT mode.
///
/// The flag decides the result's static shape (indexed array vs integer-keyed hash), so it
/// cannot be resolved at run time the way `in_array()`'s `strict` flag can.
#[test]
fn test_error_array_reverse_non_literal_preserve_keys() {
    expect_error(
        "<?php $t = $argc > 0; array_reverse([1, 2], $t);",
        "array_reverse() preserve_keys argument must be a literal bool in AOT mode",
    );
}

/// Verifies `array_chunk()` rejects a non-literal `preserve_keys` flag in AOT mode.
///
/// The flag decides whether each chunk is a renumbered indexed array or an integer-keyed hash,
/// so it cannot be resolved at run time.
#[test]
fn test_error_array_chunk_non_literal_preserve_keys() {
    expect_error(
        "<?php $t = $argc > 0; array_chunk([1, 2], 1, $t);",
        "array_chunk() preserve_keys argument must be a literal bool in AOT mode",
    );
}

/// Verifies `array_chunk()` still rejects a NON-array receiver at compile time.
///
/// The accepted receiver set was widened to include associative arrays, so the arm that refuses
/// everything else is the one thing left guarding the builtin's contract. Pinning it here keeps
/// a later widening from quietly turning a scalar receiver into a runtime surprise.
#[test]
fn test_error_array_chunk_non_array_receiver() {
    expect_error(
        "<?php array_chunk(\"nope\", 2);",
        "array_chunk() first argument must be array",
    );
    expect_error(
        "<?php array_chunk(5, 2);",
        "array_chunk() first argument must be array",
    );
}

/// Verifies `array_chunk()` reports PHP's full 2-to-3 argument range.
#[test]
fn test_error_array_chunk_wrong_args() {
    expect_error(
        "<?php array_chunk([1]);",
        "array_chunk() takes 2 or 3 arguments",
    );
    expect_error(
        "<?php array_chunk([1], 1, true, 5);",
        "array_chunk() takes 2 or 3 arguments",
    );
}

/// Verifies `array_slice()` reports PHP's full 2-to-4 argument range.
#[test]
fn test_error_array_slice_wrong_args() {
    expect_error(
        "<?php array_slice([1]);",
        "array_slice() takes 2 to 4 arguments",
    );
    expect_error(
        "<?php array_slice([1], 1, 2, true, 5);",
        "array_slice() takes 2 to 4 arguments",
    );
}

/// Verifies `array_slice()` rejects a non-literal `preserve_keys` flag in AOT mode.
///
/// The flag decides the result's static shape (renumbered indexed array vs integer-keyed hash),
/// exactly like `array_reverse()`'s flag, so it cannot be resolved at run time.
#[test]
fn test_error_array_slice_non_literal_preserve_keys() {
    expect_error(
        "<?php $t = $argc > 0; array_slice([1, 2], 0, 1, $t);",
        "array_slice() preserve_keys argument must be a literal bool in AOT mode",
    );
}

/// Verifies every first-class spelling of `array_slice()` reports the direct call's diagnostic
/// for a non-literal `preserve_keys` flag (issue #1346).
///
/// The checker used to discard the contract's rejection at these sites, so the program reached
/// the backend and died there with an internal "not a compile-time literal" error.
#[test]
fn test_error_first_class_array_slice_non_literal_preserve_keys() {
    for call in [
        "$f = array_slice(...); $f([1, 2], 0, 1, $t);",
        "call_user_func(array_slice(...), [1, 2], 0, 1, $t);",
        "$f = array_slice(...); call_user_func($f, [1, 2], 0, 1, $t);",
        "call_user_func_array(array_slice(...), [[1, 2], 0, 1, $t]);",
        "$f = array_slice(...); for ($i = 0; $i < 2; $i++) { $f([1, 2], 0, 1, $t); }",
    ] {
        expect_error(
            &format!("<?php $t = $argc > 0; {call}"),
            "array_slice() preserve_keys argument must be a literal bool in AOT mode",
        );
    }
}

/// Verifies a key-preserving `array_slice()` of a boxed array is rejected, not miscompiled.
///
/// The key-preserving helper copies the source header's `value_type` into the result hash, so
/// the element layout has to be known statically.
#[test]
fn test_error_array_slice_preserve_keys_boxed_source() {
    expect_error(
        r#"<?php $m = json_decode("[1,2,3]"); array_slice($m, 1, 2, true);"#,
        "array_slice() preserve_keys requires a statically known array type",
    );
}

/// Verifies that error array merge wrong args.
#[test]
fn test_error_array_merge_wrong_args() {
    expect_error(
        "<?php $a = [1]; array_merge($a);",
        "array_merge() takes exactly 2 arguments",
    );
}

/// Verifies that error array sum wrong args.
#[test]
fn test_error_array_sum_wrong_args() {
    expect_error("<?php array_sum();", "array_sum() takes exactly 1 argument");
}

/// Boxed aggregate support retains static diagnostics for definite non-array arguments.
#[test]
fn test_error_numeric_array_aggregates_reject_known_scalar_arguments() {
    expect_error("<?php array_sum(42);", "array_sum() argument must be array");
    expect_error("<?php array_product(\"invalid\");", "array_product() argument must be array");
}

/// Verifies that error array search wrong args.
///
/// PHP's signature is `array_search(mixed $needle, array $haystack, bool $strict = false)`, so a
/// one-argument call is short by one and a four-argument call is one too many.
#[test]
fn test_error_array_search_wrong_args() {
    expect_error(
        "<?php $a = [1]; array_search($a);",
        "array_search() takes 2 or 3 arguments",
    );
    expect_error(
        "<?php $a = [1]; array_search(1, $a, true, 1);",
        "array_search() takes 2 or 3 arguments",
    );
}

/// Verifies that error array key exists wrong args.
#[test]
fn test_error_array_key_exists_wrong_args() {
    expect_error(
        "<?php array_key_exists(1);",
        "array_key_exists() takes exactly 2 arguments",
    );
}

/// Verifies that error array slice wrong args.
#[test]
fn test_error_array_slice_too_few_args() {
    expect_error(
        "<?php $a = [1]; array_slice($a);",
        "array_slice() takes 2 to 4 arguments",
    );
}

/// Verifies that error array combine wrong args.
#[test]
fn test_error_array_combine_wrong_args() {
    expect_error(
        "<?php $a = [1]; array_combine($a);",
        "array_combine() takes exactly 2 arguments",
    );
}

/// Verifies that error range wrong args.
///
/// PHP's signature is `range($start, $end, int|float $step = 1)`, so a one-argument call is short
/// by one and a four-argument call is one too many.
#[test]
fn test_error_range_wrong_args() {
    expect_error("<?php range(1);", "range() takes 2 or 3 arguments");
    expect_error("<?php range(1, 5, 2, 3);", "range() takes 2 or 3 arguments");
}

/// Verifies that error shuffle wrong args.
#[test]
fn test_error_shuffle_wrong_args() {
    expect_error("<?php shuffle();", "shuffle() takes exactly 1 argument");
}

/// Verifies that error array fill wrong args.
#[test]
fn test_error_array_fill_wrong_args() {
    expect_error(
        "<?php array_fill(0, 5);",
        "array_fill() takes exactly 3 arguments",
    );
}

/// Verifies `array_push()` still requires its receiver.
///
/// The MAXIMUM went away with issue #677 — PHP's signature is
/// `array_push(array &$array, mixed ...$values)`, so `array_push($a, 3, 4)` is ordinary code —
/// but the receiver is still mandatory, and host PHP agrees: `array_push() expects at least 1
/// argument, 0 given`.
#[test]
fn test_error_array_push_wrong_args() {
    expect_error(
        "<?php array_push();",
        "array_push() takes at least 1 argument",
    );
}

/// Verifies that error array pop wrong args.
#[test]
fn test_error_array_pop_wrong_args() {
    expect_error("<?php array_pop();", "array_pop() takes exactly 1 argument");
}

/// Verifies that error in array wrong args.
#[test]
fn test_error_in_array_wrong_args() {
    expect_error("<?php in_array(1);", "in_array() takes 2 or 3 arguments");
}

/// Verifies that error array keys wrong args.
#[test]
fn test_error_array_keys_wrong_args() {
    expect_error(
        "<?php array_keys();",
        "array_keys() takes exactly 1 argument",
    );
}

/// Verifies that error array values wrong args.
#[test]
fn test_error_array_values_wrong_args() {
    expect_error(
        "<?php array_values();",
        "array_values() takes exactly 1 argument",
    );
}

/// Accepting a `mixed` receiver (issue #630) must not open the door to a statically known
/// non-array: a scalar, or a union with no array member, can never succeed and stays a compile
/// error for `array_values()`, `array_flip()` and `in_array()`.
#[test]
fn test_error_mixed_receiver_array_builtins_still_reject_non_arrays() {
    expect_error(
        "<?php array_values(42);",
        "array_values() argument must be array",
    );
    expect_error(
        "<?php array_flip(\"s\");",
        "array_flip() argument must be array",
    );
    expect_error(
        "<?php in_array(1, 5);",
        "in_array() second argument must be array",
    );
    expect_error(
        "<?php function pick(int|string $v): void { array_values($v); } pick(1);",
        "array_values() argument must be array",
    );
}

/// Verifies that error sort wrong args.
#[test]
fn test_error_sort_wrong_args() {
    expect_error("<?php sort();", "sort() takes exactly 1 argument");
}

/// Verifies that error rsort wrong args.
#[test]
fn test_error_rsort_wrong_args() {
    expect_error("<?php rsort();", "rsort() takes exactly 1 argument");
}

/// Verifies that error isset wrong args.
#[test]
fn test_error_isset_wrong_args() {
    expect_error("<?php isset();", "isset() takes at least 1 argument");
}

/// Verifies a builtin's by-reference parameter refuses an argument with no storage.
///
/// `array_walk([1,2], "f")` RAN here — printing `1 2 reached`, exit 0 — where reference PHP
/// raises `Error: array_walk(): Argument #1 ($array) could not be passed by reference`. There
/// is nowhere to write the modified array back to. The guard is one authority over every
/// builtin that declares a by-reference parameter, not a per-builtin check: several builtins
/// hand-rolled it, and the ones nobody wrote it for accepted silently.
#[test]
fn test_error_by_ref_builtin_parameter_refuses_a_value_with_no_storage() {
    for (source, message) in [
        (
            r#"<?php function f($v) {} array_walk([1, 2], "f");"#,
            "array_walk(): Argument #1 ($array) could not be passed by reference",
        ),
        (
            r#"<?php function f($v) {} array_walk(["key" => 1], "f");"#,
            "array_walk(): Argument #1 ($array) could not be passed by reference",
        ),
        (
            r#"<?php function f($v) {} array_walk(callback: "f", array: [1, 2]);"#,
            "array_walk(): Argument #1 ($array) could not be passed by reference",
        ),
        (
            r#"<?php function make_array(): array { return [1]; } function f($v) {} array_walk(make_array(), "f");"#,
            "array_walk(): Argument #1 ($array) could not be passed by reference",
        ),
        (
            r#"<?php function f($v) {} array_walk_recursive([[1]], "f");"#,
            "array_walk_recursive(): Argument #1 ($array) could not be passed by reference",
        ),
        (
            "<?php sort([3, 1, 2]);",
            "sort(): Argument #1 ($array) could not be passed by reference",
        ),
        (
            "<?php array_push([1], 2);",
            "array_push(): Argument #1 ($array) could not be passed by reference",
        ),
    ] {
        expect_error(source, message);
    }
}

/// Verifies that error array unique wrong args.
#[test]
fn test_error_array_unique_wrong_args() {
    expect_error(
        "<?php array_unique();",
        "array_unique() takes exactly 1 argument",
    );
}

/// Verifies that error array product wrong args.
#[test]
fn test_error_array_product_wrong_args() {
    expect_error(
        "<?php array_product();",
        "array_product() takes exactly 1 argument",
    );
}

/// Verifies that error array shift wrong args.
#[test]
fn test_error_array_shift_wrong_args() {
    expect_error(
        "<?php array_shift();",
        "array_shift() takes exactly 1 argument",
    );
}

/// Verifies that error array unshift wrong args.
///
/// `array_unshift(array &$array, mixed ...$values)` is variadic, so PHP's own minimum is one
/// argument (`ArgumentCountError: array_unshift() expects at least 1 argument, 0 given`).
#[test]
fn test_error_array_unshift_wrong_args() {
    expect_error(
        "<?php array_unshift();",
        "array_unshift() takes at least 1 argument",
    );
}

/// Verifies `array_splice()` rejects both ends of its PHP 8.4 arity range: `$array`/`$offset`
/// are required and `$replacement` is the last accepted argument.
#[test]
fn test_error_array_splice_wrong_args() {
    expect_error(
        "<?php array_splice();",
        "array_splice() takes 2 to 4 arguments",
    );
    expect_error(
        "<?php $a = [1]; array_splice($a, 0, 0, [], 5);",
        "array_splice() takes 2 to 4 arguments",
    );
}

/// Verifies that error array flip wrong args.
#[test]
fn test_error_array_flip_wrong_args() {
    expect_error(
        "<?php array_flip();",
        "array_flip() takes exactly 1 argument",
    );
}

/// Verifies that error array chunk wrong args.
#[test]
fn test_error_array_chunk_no_args() {
    expect_error(
        "<?php array_chunk();",
        "array_chunk() takes 2 or 3 arguments",
    );
}

/// Verifies that error array pad wrong args.
#[test]
fn test_error_array_pad_wrong_args() {
    expect_error(
        "<?php array_pad();",
        "array_pad() takes exactly 3 arguments",
    );
}

/// Verifies that error array fill keys wrong args.
#[test]
fn test_error_array_fill_keys_wrong_args() {
    expect_error(
        "<?php array_fill_keys();",
        "array_fill_keys() takes exactly 2 arguments",
    );
}

/// Verifies that `count()` with no argument is rejected, naming the arity it now
/// accepts: PHP's optional `$mode` (`COUNT_RECURSIVE`) makes the second argument
/// legal, so the diagnostic reads "1 or 2" rather than "exactly 1".
#[test]
fn test_error_count_wrong_args() {
    expect_error("<?php count();", "count() takes 1 or 2 arguments");
}

/// Verifies PHP's `sizeof()` alias exposes the same one-required, one-optional arity as `count()`.
#[test]
fn test_error_sizeof_wrong_args() {
    expect_error("<?php sizeof();", "sizeof() takes 1 or 2 arguments");
}

/// Verifies that error array diff wrong args.
#[test]
fn test_error_array_diff_wrong_args() {
    expect_error(
        "<?php array_diff();",
        "array_diff() takes exactly 2 arguments",
    );
}

/// Verifies that error array intersect wrong args.
#[test]
fn test_error_array_intersect_wrong_args() {
    expect_error(
        "<?php array_intersect();",
        "array_intersect() takes exactly 2 arguments",
    );
}

/// Verifies that error array diff key wrong args.
#[test]
fn test_error_array_diff_key_wrong_args() {
    expect_error(
        "<?php array_diff_key();",
        "array_diff_key() takes exactly 2 arguments",
    );
}

/// Verifies that error array intersect key wrong args.
#[test]
fn test_error_array_intersect_key_wrong_args() {
    expect_error(
        "<?php array_intersect_key();",
        "array_intersect_key() takes exactly 2 arguments",
    );
}

/// Verifies that error array rand wrong args.
#[test]
fn test_error_array_rand_wrong_args() {
    // The multi-key form widened the registry signature to `array_rand($array, $num = 1)`,
    // so the arity diagnostic names the range the builtin accepts.
    expect_error(
        "<?php array_rand();",
        "array_rand() takes 1 or 2 arguments",
    );
}

/// Verifies that error asort wrong args.
#[test]
fn test_error_asort_wrong_args() {
    expect_error("<?php asort();", "asort() takes exactly 1 argument");
}

/// Verifies that error arsort wrong args.
#[test]
fn test_error_arsort_wrong_args() {
    expect_error("<?php arsort();", "arsort() takes exactly 1 argument");
}

/// Verifies that error ksort wrong args.
#[test]
fn test_error_ksort_wrong_args() {
    expect_error("<?php ksort();", "ksort() takes 1 or 2 arguments");
}

/// Verifies that error krsort wrong args.
#[test]
fn test_error_krsort_wrong_args() {
    expect_error("<?php krsort();", "krsort() takes 1 or 2 arguments");
}

/// Verifies the key sorts reject a third argument, so `$flags` did not open the arity up.
#[test]
fn test_error_key_sort_rejects_third_argument() {
    expect_error(
        "<?php $a = ['b' => 1]; ksort($a, SORT_STRING, 1);",
        "ksort() takes 1 or 2 arguments",
    );
    expect_error(
        "<?php $a = ['b' => 1]; krsort($a, SORT_STRING, 1);",
        "krsort() takes 1 or 2 arguments",
    );
}

/// Verifies the key sorts reject a `$flags` argument bound under the wrong parameter name.
#[test]
fn test_error_key_sort_rejects_unknown_named_argument() {
    expect_error(
        "<?php $a = ['b' => 1]; ksort($a, sort_flags: SORT_STRING);",
        "sort_flags",
    );
}

/// Boxed PHP array support does not relax the receiver contract for scalar locals.
#[test]
fn test_error_key_sort_scalar_receiver() {
    for name in ["ksort", "krsort"] {
        expect_error(
            &format!("<?php $value = 7; {name}($value);"),
            &format!("{name}() argument must be array"),
        );
    }
}

/// Verifies that error natsort wrong args.
#[test]
fn test_error_natsort_wrong_args() {
    expect_error("<?php natsort();", "natsort() takes exactly 1 argument");
}

/// Verifies that error natcasesort wrong args.
#[test]
fn test_error_natcasesort_wrong_args() {
    expect_error(
        "<?php natcasesort();",
        "natcasesort() takes exactly 1 argument",
    );
}

/// Verifies that error array column wrong args.
#[test]
fn test_error_array_column_wrong_args() {
    expect_error(
        r#"<?php array_column([]);"#,
        "array_column() takes exactly 2 arguments",
    );
}

/// Proven array support does not authorize scalar receivers or unrestricted Mixed values.
#[test]
fn test_error_array_column_rejects_unproven_array_receivers() {
    for source in [
        "<?php array_column(42, 'id');",
        "<?php function readColumn(mixed $value): array { return array_column($value, 'id'); } readColumn(42);",
    ] {
        expect_error(source, "array_column() first argument must be array");
    }
}

/// Verifies that error array map wrong args.
#[test]
fn test_error_array_map_wrong_args() {
    expect_error(
        r#"<?php array_map("fn");"#,
        "array_map() takes exactly 2 arguments",
    );
}

/// Filtering accepts one to three arguments, including an omitted callback.
#[test]
fn test_error_array_filter_wrong_args() {
    for source in ["<?php array_filter();", "<?php array_filter([], null, 0, 1);"] {
        expect_error(source, "array_filter() takes 1 to 3 arguments");
    }
}

/// Reduction requires a callback but its initial value is optional.
#[test]
fn test_error_array_reduce_wrong_args() {
    expect_error(
        r#"<?php array_reduce([]);"#,
        "array_reduce() takes 2 or 3 arguments",
    );
    expect_error(
        r#"<?php array_reduce([], "fn", null, 1);"#,
        "array_reduce() takes 2 or 3 arguments",
    );
}

/// Verifies that error array walk wrong args.
#[test]
fn test_error_array_walk_wrong_args() {
    expect_error(
        r#"<?php array_walk([]);"#,
        "array_walk() takes exactly 2 arguments",
    );
}

/// Verifies that error usort wrong args.
#[test]
fn test_error_usort_wrong_args() {
    expect_error(r#"<?php usort([]);"#, "usort() takes exactly 2 arguments");
}

/// Verifies that error uksort wrong args.
#[test]
fn test_error_uksort_wrong_args() {
    expect_error(r#"<?php uksort([]);"#, "uksort() takes exactly 2 arguments");
}

/// Verifies that error uasort wrong args.
#[test]
fn test_error_uasort_wrong_args() {
    expect_error(r#"<?php uasort([]);"#, "uasort() takes exactly 2 arguments");
}

/// Verifies that error usort first class callable wrong arity.
#[test]
fn test_error_usort_first_class_callable_wrong_arity() {
    expect_error(
        r#"<?php
class BadComparator {
    public function cmp($a) {
        return 0;
    }
}

$bad = new BadComparator();
$values = [2, 1];
usort($values, $bad->cmp(...));
"#,
        "Method BadComparator::cmp expects 1 arguments, got 2",
    );
}

/// Verifies that error list unpack non array.
#[test]
fn test_error_list_unpack_non_array() {
    expect_error("<?php [$a, $b] = 42;", "List unpacking requires an array");
}

/// Verifies list unpacking rejects a nullable array when no guard removes the null member.
#[test]
fn test_error_list_unpack_nullable_array_without_guard() {
    expect_error(
        "<?php function row(): ?array { return null; } $entry = row(); [$a, $b] = $entry;",
        "List unpacking requires an array",
    );
}

// --- call_user_func_array errors ---

/// Verifies that error call user func array wrong args.
#[test]
fn test_error_call_user_func_array_wrong_args() {
    expect_error(
        "<?php call_user_func_array(\"foo\");",
        "call_user_func_array() takes exactly 2 arguments",
    );
}

// --- v0.8 system function errors ---

/// Verifies that error spread non array.
#[test]
fn test_error_spread_non_array() {
    expect_error(
        "<?php $x = 5; $y = [...$x];",
        "Spread operator requires an array",
    );
}

/// Verifies that an object the checker can PROVE is not Traversable stays rejected statically.
///
/// Lowering does carry a runtime guard for this case, but a program whose source says the value
/// can never be unpacked is refused at compile time, exactly like the scalar case below. The
/// runtime guard is still covered where it belongs, through a `mixed` source
/// (`tests/codegen/runtime_gc/descriptor_unpack_keys.rs`).
#[test]
fn test_spread_still_rejects_a_proven_non_traversable_object() {
    expect_error(
        "<?php class Plain { public int $value = 1; } function add(int $first, int $second): int { return $first + $second; } echo add(...new Plain());",
        "Spread operator requires an array",
    );
}

/// Verifies the narrowness of that widening: a scalar source stays rejected, so accepting
/// Traversable did not turn the spread check into a no-op.
#[test]
fn test_spread_still_rejects_a_scalar_source() {
    expect_error(
        "<?php function add(int $first, int $second): int { return $first + $second; } $n = 5; echo add(...$n);",
        "Spread operator requires an array",
    );
}

/// Verifies that error static property array push requires array.
#[test]
fn test_error_static_property_array_push_requires_array() {
    expect_error(
        "<?php class Box { public static int $items = 1; } Box::$items[] = 2;",
        "Array push requires an array static property, got int",
    );
}

/// Verifies that indexed array unrelated object values widen to mixed.
#[test]
fn test_indexed_array_unrelated_object_values_widen_to_mixed() {
    assert!(
        check_source("<?php class Dog {} class Car {} $items = [new Dog(), new Car()];").is_ok(),
        "heterogeneous indexed-array values should widen to mixed",
    );
}

/// Verifies `array_map()` accepts a list of objects: it maps through the boxed-array path.
#[test]
fn test_array_map_accepts_object_elements() {
    assert!(
        check_source(
            "<?php final class Box {} $items = [new Box()]; array_map(static fn(Box $box): Box => $box, $items);"
        )
        .is_ok(),
        "array_map() over a list of objects should type-check",
    );
}

/// Verifies contextual callback checking still rejects declarations incompatible with known elements.
#[test]
fn test_error_array_callback_rejects_known_element_mismatch() {
    expect_error(
        "<?php array_map(static fn(string $value): string => $value, [1, 2]);",
        "array_map() callback parameter $value expects string, got int",
    );
}

/// Verifies that error call user func array ref callback param requires variable.
#[test]
fn test_error_call_user_func_array_ref_callback_param_requires_variable() {
    expect_error(
        "<?php function bump(&$n) { $n = $n + 1; } call_user_func_array(\"bump\", [1]);",
        "parameter $n must be passed a variable",
    );
}

/// Verifies that array_is_list() with no arguments reports an arity error.
#[test]
fn test_error_array_is_list_wrong_args() {
    expect_error(
        "<?php array_is_list();",
        "array_is_list() takes exactly 1 argument",
    );
}

/// Verifies that array_is_list() rejects a non-array argument.
#[test]
fn test_error_array_is_list_non_array() {
    expect_error(
        "<?php array_is_list(5);",
        "array_is_list() argument must be array",
    );
}

/// Verifies that array_key_first() with no arguments reports an arity error.
#[test]
fn test_error_array_key_first_wrong_args() {
    expect_error(
        "<?php array_key_first();",
        "array_key_first() takes exactly 1 argument",
    );
}

/// Verifies that array_key_last() rejects a non-array argument.
#[test]
fn test_error_array_key_last_non_array() {
    expect_error(
        "<?php array_key_last(\"x\");",
        "array_key_last() argument must be array",
    );
}

/// Verifies that array_first() with no arguments reports an arity error.
#[test]
fn test_error_array_first_wrong_args() {
    expect_error(
        "<?php array_first();",
        "array_first() takes exactly 1 argument",
    );
}

/// Verifies that array_last() with two arguments reports an arity error.
#[test]
fn test_error_array_last_wrong_args() {
    expect_error(
        "<?php array_last([1], [2]);",
        "array_last() takes exactly 1 argument",
    );
}

/// Verifies that array_first() rejects a non-array argument.
#[test]
fn test_error_array_first_non_array() {
    expect_error(
        "<?php array_first(5);",
        "array_first() argument must be array",
    );
}

/// Verifies that array_last() rejects a non-array argument.
#[test]
fn test_error_array_last_non_array() {
    expect_error(
        "<?php array_last(\"x\");",
        "array_last() argument must be array",
    );
}

/// Verifies that array_replace() with a single argument reports an arity error.
#[test]
fn test_error_array_replace_wrong_args() {
    expect_error(
        "<?php $a = [\"k\" => 1]; array_replace($a);",
        "array_replace() takes exactly 2 arguments",
    );
}

/// Verifies that array_replace() rejects string-element indexed arrays (scalar indexed inputs
/// are supported; string/heap element indexed inputs are a follow-up).
#[test]
fn test_error_array_replace_string_indexed_unsupported() {
    expect_error(
        "<?php array_replace([\"a\", \"b\"], [\"c\"]);",
        "array_replace() arguments must be associative arrays or indexed arrays of scalars",
    );
}

/// Verifies that array_replace_recursive() with a single argument reports an arity error.
#[test]
fn test_error_array_replace_recursive_wrong_args() {
    expect_error(
        "<?php $a = [\"k\" => 1]; array_replace_recursive($a);",
        "array_replace_recursive() takes exactly 2 arguments",
    );
}

/// Verifies that array_replace_recursive() rejects string-element indexed arrays (scalar indexed
/// inputs are supported; string/heap element indexed inputs are a follow-up).
#[test]
fn test_error_array_replace_recursive_string_indexed_unsupported() {
    expect_error(
        "<?php array_replace_recursive([\"a\"], [\"b\"]);",
        "array_replace_recursive() arguments must be associative arrays or indexed arrays of scalars",
    );
}

/// Verifies that array_diff_assoc() with a single argument reports an arity error.
#[test]
fn test_error_array_diff_assoc_wrong_args() {
    expect_error(
        "<?php $a = [\"k\" => 1]; array_diff_assoc($a);",
        "array_diff_assoc() takes exactly 2 arguments",
    );
}

/// Verifies that array_intersect_assoc() rejects string-element indexed arrays (scalar indexed
/// inputs are supported; string/heap element indexed inputs are a follow-up).
#[test]
fn test_error_array_intersect_assoc_string_indexed_unsupported() {
    expect_error(
        "<?php array_intersect_assoc([\"a\", \"b\"], [\"a\"]);",
        "array_intersect_assoc() arguments must be associative arrays or indexed arrays of scalars",
    );
}

/// Verifies that array_merge_recursive() with a single argument reports an arity error.
#[test]
fn test_error_array_merge_recursive_wrong_args() {
    expect_error(
        "<?php $a = [\"k\" => 1]; array_merge_recursive($a);",
        "array_merge_recursive() takes exactly 2 arguments",
    );
}

/// Verifies that array_merge_recursive() rejects string-element indexed arrays (scalar indexed
/// inputs are supported; string/heap element indexed inputs are a follow-up).
#[test]
fn test_error_array_merge_recursive_string_indexed_unsupported() {
    expect_error(
        "<?php array_merge_recursive([\"a\"], [\"b\"]);",
        "array_merge_recursive() arguments must be associative arrays or indexed arrays of scalars",
    );
}

/// Verifies that array_find() with a single argument reports an arity error.
#[test]
fn test_error_array_find_wrong_args() {
    expect_error(
        "<?php function f($x) { return true; } array_find([1, 2]);",
        "array_find() takes exactly 2 arguments",
    );
}

/// Verifies that array_find_key() with a single argument reports an arity error.
#[test]
fn test_error_array_find_key_wrong_args() {
    expect_error(
        "<?php array_find_key([1, 2]);",
        "array_find_key() takes exactly 2 arguments",
    );
}

/// Verifies that array_find_key() rejects a non-array first argument, naming itself.
#[test]
fn test_error_array_find_key_first_argument_must_be_array() {
    expect_error(
        "<?php array_find_key(5, fn($v) => true);",
        "array_find_key() first argument must be array",
    );
}

/// Verifies that array_change_key_case() and http_build_query() reject an argument whose
/// static type can hold neither an array nor (for the second) an object.
#[test]
fn test_error_standard_container_arguments_must_be_containers() {
    expect_error(
        "<?php array_change_key_case(\"x\");",
        "array_change_key_case() argument #1 must be array",
    );
    expect_error(
        "<?php http_build_query(5);",
        "http_build_query() argument #1 ($data) must be an array or an object",
    );
    expect_error(
        "<?php http_build_query(data: \"a=1\");",
        "http_build_query() argument #1 ($data) must be an array or an object",
    );
}

/// Verifies that array_any() with a single argument reports an arity error.
#[test]
fn test_error_array_any_wrong_args() {
    expect_error(
        "<?php function f($x) { return true; } array_any([1, 2]);",
        "array_any() takes exactly 2 arguments",
    );
}

/// Verifies that array_all() rejects a non-array first argument.
#[test]
fn test_error_array_all_non_array() {
    expect_error(
        "<?php function f($x) { return true; } array_all(5, \"f\");",
        "array_all() first argument must be array",
    );
}

/// Verifies that array_walk_recursive() with a single argument reports an arity error.
#[test]
fn test_error_array_walk_recursive_wrong_args() {
    expect_error(
        "<?php function f($x) {} $a = [[1]]; array_walk_recursive($a);",
        "array_walk_recursive() takes exactly 2 arguments",
    );
}

/// Verifies that array_udiff() with two arguments reports an arity error.
#[test]
fn test_error_array_udiff_wrong_args() {
    expect_error(
        "<?php function c($a, $b) { return 0; } array_udiff([1], [2]);",
        "array_udiff() takes exactly 3 arguments",
    );
}

/// Verifies that array_uintersect() rejects a non-array first argument.
#[test]
fn test_error_array_uintersect_non_array() {
    expect_error(
        "<?php function c($a, $b) { return 0; } array_uintersect(5, [2], \"c\");",
        "array_uintersect() argument #1 must be array",
    );
}

/// Comparator set operations identify whichever array operand is invalid.
#[test]
fn test_error_array_set_comparators_non_array_operand_positions() {
    for builtin in ["array_udiff", "array_uintersect"] {
        for (arguments, position) in [("5, [2]", 1), ("[1], 5", 2)] {
            expect_error(
                &format!("<?php function c($a, $b) {{ return 0; }} {builtin}({arguments}, \"c\");"),
                &format!("{builtin}() argument #{position} must be array"),
            );
        }
    }
}

/// Verifies that array_multisort() with no arguments reports php-src's arity error.
///
/// A single array argument is VALID php-src (`array_multisort(array &$array, mixed ...$rest)`
/// takes at least one argument) and sorts in place; only the zero-argument call is refused.
#[test]
fn test_error_array_multisort_wrong_args() {
    expect_error(
        "<?php array_multisort();",
        "array_multisort() expects at least 1 argument, 0 given",
    );
}

/// Verifies that `array_multisort()` rejects a non-array, non-flag literal in a variadic
/// position with php-src's own message.
///
/// Reference PHP raises this as a catchable run-time TypeError with the same wording; elephc
/// reports it at check time for a statically known literal. Integer literals are sort flags
/// rather than array positions under the variadic grammar, so the fixture uses a string.
#[test]
fn test_error_array_multisort_non_array() {
    expect_error(
        "<?php $a = [1, 2]; array_multisort($a, \"x\");",
        "array_multisort(): Argument #2 must be an array or a sort flag",
    );
}

/// Dynamic cells defer layout validation, but known hashes still fail checking.
///
/// A statically integer local in a variadic position is a sort flag whose value PHP reads at
/// run time; elephc accepts the call here and the backend refuses the non-constant flag (pinned
/// in the codegen multisort suite), so only the hash case is a checking error.
#[test]
fn test_error_array_multisort_known_non_indexed_storage() {
    expect_error(
        "<?php $a = ['k' => 1]; $b = ['j' => 2]; array_multisort($a, $b);",
        "array_multisort() arguments must be indexed arrays",
    );
}

/// Verifies that `array_multisort()` refuses an ASSOCIATIVE receiver.
///
/// Follow-up for #1187, which expected `array_multisort()` to renumber a hash's keys to
/// `0..n-1` and ride the same runtime-key materialization `array_keys()` gained in #1099. It
/// never gets that far: the arguments must be indexed arrays, so there is no reindexed hash
/// for `array_keys()` to read. (Reference PHP would not renumber either — it KEEPS string
/// keys and only re-indexes numeric ones.) The sibling backend refusals for `usort` and
/// `natsort` are pinned in `tests/codegen/arrays/key_sort.rs`.
#[test]
fn test_error_array_multisort_rejects_an_associative_receiver() {
    expect_error(
        r#"<?php $h = ["b" => 2, "a" => 1]; $t = ["x" => "B", "y" => "A"]; array_multisort($h, $t);"#,
        "array_multisort() arguments must be indexed arrays",
    );
}

/// Verifies that every `array_multisort()` spread form is refused at check time.
///
/// A dynamic `...$args` reaches the backend as one opaque operand. A literal `...[$a, $b]` is
/// flattened into direct arguments before the hook runs, but PHP unpacks those elements as
/// VALUES: reference PHP leaves `$a` and `$b` untouched by `array_multisort(...[$a, $b])`
/// because the by-reference sort mutates the unpacked copies, while the flattened lowering
/// would mutate the sources themselves. Both forms are refused loudly until the shared
/// planner gives unpacked elements PHP's copy semantics.
#[test]
fn test_error_array_multisort_refuses_spread_arguments() {
    for source in [
        r#"<?php $a = [1, 2]; $args = [$a]; array_multisort(...$args);"#,
        r#"<?php $a = [1, 2]; $b = [3, 4]; array_multisort(...[$a, $b]);"#,
    ] {
        expect_error(source, "array_multisort() with a spread argument");
    }
}

/// Verifies that an untyped closure/arrow-function parameter passed as an array builtin's
/// callback inherits the array's ELEMENT type instead of staying `Mixed`, so a string-only
/// builtin call in the body type-checks. Covers every builtin that types its callback
/// contextually; runtime behavior is covered by codegen tests where the backend supports it.
#[test]
fn test_array_callback_untyped_parameters_inherit_element_type() {
    expect_no_error(
        r#"<?php
$w = ["banana", "apple"];
usort($w, fn($a, $b) => strlen($a) <=> strlen($b));
"#,
    );
    expect_no_error(
        r#"<?php
$w = ["k" => "banana", "j" => "apple"];
uasort($w, fn($a, $b) => strlen($a) <=> strlen($b));
"#,
    );
    expect_no_error(
        r#"<?php
$w = ["banana", "apple"];
$r = array_filter($w, fn($v) => strlen($v) > 3);
"#,
    );
    expect_no_error(
        r#"<?php
$w = ["banana", "apple"];
$r = array_map(fn($v) => strtoupper($v), $w);
"#,
    );
    expect_no_error(
        r#"<?php
$w = ["banana", "apple"];
array_walk($w, function ($v) { echo strlen($v); });
"#,
    );
    expect_no_error(
        r#"<?php
$w = ["banana", "apple"];
$r = array_reduce($w, fn($c, $v) => $c + strlen($v), 0);
"#,
    );
}

/// Verifies that `uksort()` types its comparator parameters from the array's KEY type, so a
/// string-keyed array gives an untyped comparator two `string` parameters instead of `int`.
#[test]
fn test_uksort_untyped_parameters_inherit_key_type() {
    expect_no_error(
        r#"<?php
$w = ["banana" => 1, "fig" => 2];
uksort($w, fn($a, $b) => strlen($a) <=> strlen($b));
"#,
    );
}

/// Verifies that `array_walk()` also types the optional second callback parameter from the
/// array's key type, while a single-parameter callback still passes arity validation.
#[test]
fn test_array_walk_callback_second_parameter_inherits_key_type() {
    expect_no_error(
        r#"<?php
$w = ["banana" => 1, "fig" => 2];
array_walk($w, function ($v, $k) { echo strlen($k), $v; });
"#,
    );
    expect_no_error(
        r#"<?php
$w = ["banana", "apple"];
array_walk($w, function ($v) { echo strlen($v); });
"#,
    );
}

/// Verifies contextual callback typing does not silence real errors: an integer element type
/// still rejects an array-only builtin applied to the inherited parameter. `strlen` is not used
/// here because PHP coerces an int argument to string, so `strlen($intElement)` is valid.
#[test]
fn test_array_callback_contextual_typing_still_rejects_wrong_element_use() {
    expect_error(
        r#"<?php
$w = [3, 1, 2];
usort($w, fn($a, $b) => array_sum($a) <=> array_sum($b));
"#,
        "array_sum() argument must be array",
    );
}

/// Verifies `array_count_values()` rejects a missing argument.
#[test]
fn test_error_array_count_values_wrong_args() {
    expect_error(
        "<?php array_count_values();",
        "array_count_values() takes exactly 1 argument",
    );
}

/// Verifies `array_count_values()` rejects excess positional arguments.
#[test]
fn test_error_array_count_values_too_many_args() {
    expect_error(
        "<?php echo array_count_values([1], [2]);",
        "array_count_values() takes exactly 1 argument",
    );
}

/// Verifies `array_count_values()` rejects a non-array argument.
#[test]
fn test_error_array_count_values_wrong_type() {
    expect_error(
        "<?php echo array_count_values(\"x\");",
        "array_count_values() argument must be array",
    );
}

// --- internal array pointer family (key/current/next/prev/reset/end) ---

/// Verifies each internal-array-pointer builtin reports PHP's exact-one-argument arity.
///
/// PHP raises `ArgumentCountError` at run time; elephc is ahead of the program and
/// rejects the call at compile time with the registry's shared arity phrasing.
#[test]
fn test_error_array_pointer_wrong_arg_count() {
    for name in ["key", "current", "next", "prev", "reset", "end"] {
        expect_error(
            &format!("<?php {}();", name),
            &format!("{}() takes exactly 1 argument", name),
        );
        expect_error(
            &format!("<?php $a = [1, 2]; {}($a, 1);", name),
            &format!("{}() takes exactly 1 argument", name),
        );
    }
}

/// Verifies a non-array receiver is rejected, mirroring PHP's `TypeError`.
/// Fixture: a string local passed to each member of the family.
#[test]
fn test_error_array_pointer_non_array_receiver() {
    for name in ["key", "current", "next", "prev", "reset", "end"] {
        expect_error(
            &format!("<?php $s = \"str\"; {}($s);", name),
            &format!("{}() argument must be array", name),
        );
    }
}

/// Verifies an object-property receiver is a named compile error rather than a silently
/// detached cursor.
///
/// elephc keeps the internal pointer in a hidden slot beside the array LOCAL, so a
/// property has nowhere to store one. PHP accepts this shape, so the divergence is
/// deliberate and must stay loud.
#[test]
fn test_error_array_pointer_property_receiver() {
    expect_error(
        r#"<?php class C { public array $p = [1, 2]; } $o = new C(); echo key($o->p);"#,
        "key() argument must be an array variable",
    );
}

/// Verifies an array-element receiver is a named compile error for the same reason.
/// Fixture: `next($a[0])` on a nested indexed array.
#[test]
fn test_error_array_pointer_element_receiver() {
    expect_error(
        r#"<?php $a = [[1, 2], [3, 4]]; next($a[0]);"#,
        "next() argument must be an array variable",
    );
}

/// Verifies a call-result receiver is accepted: its temporary owns no caller-visible pointer.
/// Fixture: `current(f())` where `f()` returns a fresh array.
#[test]
fn test_array_pointer_call_result_receiver_is_accepted() {
    expect_no_error(r#"<?php function f(): array { return [1, 2]; } echo current(f());"#);
}

/// Verifies an array literal receiver is a named compile error for the same reason.
/// Fixture: `reset([1, 2, 3])`, which PHP itself also rejects for the by-reference members.
#[test]
fn test_error_array_pointer_literal_receiver() {
    expect_error(
        r#"<?php reset([1, 2, 3]);"#,
        "reset(): Argument #1 ($array) could not be passed by reference",
    );
}

/// Associative receiver support must continue to reject scalar variables, including named calls.
#[test]
fn test_error_associative_push_rejects_non_array_receiver() {
    for source in [
        "<?php $h = 1; array_push($h, 2);",
        "<?php $h = 'text'; ARRAY_PUSH(array: $h);",
    ] {
        expect_error(source, "array_push() first argument must be array");
    }
}

/// Literal unpack entries have their own storage and cannot masquerade as the original receiver.
#[test]
fn test_error_array_push_unpack_cannot_supply_receiver_storage() {
    for source in [
        r#"<?php $h = ["a" => 1, "b" => "x"]; array_push(...["array" => $h]);"#,
        r#"<?php $h = ["a" => 1, "b" => "x"]; array_push(...["array" => $h], ...[2, 3]);"#,
        r#"<?php $h = [1]; array_push(...[$h]);"#,
        r#"<?php $h = [1]; array_push(...[$h], ...[2, 3]);"#,
        r#"<?php $h = [1]; array_push(...[0 => $h], ...[2, 3]);"#,
        r#"<?php $h = [1]; array_push(...[], array: $h);"#,
        r#"<?php $h = [1]; $empty = []; array_push(...$empty, array: $h);"#,
    ] {
        expect_error(source, "array_push() receiver must be supplied directly before unpacked arguments");
    }
}

/// Dynamic property reads do not expose the writable binding required by array_push.
#[test]
fn test_error_array_push_dynamic_property_requires_supported_binding() {
    for source in [
        r#"<?php
class DynamicIndexedPushBox { public array<int> $items = [1]; }
$box = new DynamicIndexedPushBox(); array_push($box->{"items"}, 2);
"#,
        r#"<?php
class DynamicAssocPushBox { public array<string, int> $items = ["a" => 1]; }
$box = new DynamicAssocPushBox(); array_push($box->{"items"}, 2);
"#,
        r#"<?php
class DynamicBoxedPushBox { public array $items = [1]; }
$box = new DynamicBoxedPushBox(); $name = "items"; array_push($box->{$name}, 2);
"#,
        r#"<?php
class DynamicNestedPushBox { public array<array<int>> $items = [[1]]; }
$box = new DynamicNestedPushBox(); array_push($box->{"items"}[0], 2);
"#,
    ] {
        expect_error(source, "array_push() dynamic property receivers are not supported");
    }
}

/// Nullsafe selection cannot bind a reference, including when a final member or index is ordinary.
#[test]
fn test_error_array_push_nullsafe_receiver_cannot_bind_reference() {
    for source in [
        r#"<?php
class NullsafePushBox { public array<int> $items = [1]; }
$box = new NullsafePushBox(); array_push($box?->items, 2);
"#,
        r#"<?php
class NullsafeDynamicPushBox { public array<int> $items = [1]; }
$box = new NullsafeDynamicPushBox(); array_push($box?->{"items"}, 2);
"#,
        r#"<?php
class NullsafeNestedPushBox { public array<array<int>> $items = [[1]]; }
$box = new NullsafeNestedPushBox(); array_push($box?->items[0], 2);
"#,
        r#"<?php
class NullsafeInnerPushBox { public array<int> $items = [1]; }
class NullsafeOuterPushBox {
    public NullsafeInnerPushBox $child;
    public function __construct() { $this->child = new NullsafeInnerPushBox(); }
}
$box = new NullsafeOuterPushBox(); array_push($box?->child->items, 2);
"#,
    ] {
        expect_error(source, "array_push(): Argument #1 ($array) could not be passed by reference");
    }
}

/// Temporary hash and boxed receivers need an addressable parent to publish mutations.
#[test]
fn test_error_array_push_temporary_hash_receiver_requires_local_parent() {
    for source in [
        r#"<?php
function temporaryHashPushRows(): array<array<string, int>> { return [["a" => 1]]; }
array_push(temporaryHashPushRows()[0], 2);
"#,
        r#"<?php array_push([["a" => 1]][0], 2);"#,
        r#"<?php
function temporaryBoxedPushRows(): array<array> { return [[1]]; }
array_push(temporaryBoxedPushRows()[0], 2);
"#,
    ] {
        expect_error(source, "array_push() temporary associative or declared-array receivers require a local parent variable");
    }
}

/// Buffer factories that can reach caller state cannot bypass native place selection safeguards.
#[test]
fn test_error_array_push_buffer_factories_cannot_access_caller_storage() {
    for source in [
        r#"<?php
class InputBufferPushPool { public array<buffer<int> > $pages = []; }
function inputPushPage(InputBufferPushPool $pool): buffer<int> {
    $pool->pages = []; return buffer_new<int>(1);
}
$pool = new InputBufferPushPool(); array_push($pool->pages, inputPushPage($pool));
"#,
        r#"<?php
class GlobalBufferPushPool { public array<buffer<int> > $pages = []; }
function globalPushPage(): buffer<int> {
    global $pool; $pool->pages = []; return buffer_new<int>(1);
}
$pool = new GlobalBufferPushPool(); array_push($pool->pages, globalPushPage());
"#,
        r#"<?php
class CalledBufferPushPool { public array<buffer<int> > $pages = []; }
function resetPushPages(): void { global $pool; $pool->pages = []; }
function calledPushPage(): buffer<int> { resetPushPages(); return buffer_new<int>(1); }
$pool = new CalledBufferPushPool(); array_push($pool->pages, calledPushPage());
"#,
        r#"<?php
class ReferenceBufferPushPool { public array<buffer<int> > $pages = []; }
function referencePushPage(int &$value): buffer<int> { $value = 3; return buffer_new<int>(1); }
$pool = new ReferenceBufferPushPool(); $value = 1;
array_push($pool->pages, referencePushPage($value));
"#,
    ] {
        expect_error(source, "array_push() native receiver places require literal or local values");
    }
}

/// A scalar-looking cast must not hide an object method that can alter receiver storage.
#[test]
fn test_error_array_push_computed_values_cannot_invoke_php_methods() {
    expect_error(r#"<?php
class NumericPushBox { public $items = ["a" => 1, "s" => "s"]; }
class StringPushValue { public function __toString(): string { echo "callback"; return "s"; } }
$box = new NumericPushBox(); $value = new StringPushValue();
array_push($box->items, (string) $value);
"#, "array_push() native receiver places require literal or local values");
}

/// Float coercions and overflowing arithmetic must not hide entry into PHP warning handlers.
#[test]
fn test_error_array_push_numeric_values_cannot_invoke_warning_handlers() {
    for value in ["(int) $value", "(bool) $value", "!$value", "(int) ($integer * $integer)"] {
        let source = format!(r#"<?php
class WarningPushBox {{ public $items = ["a" => 1, "s" => "s"]; }}
function appendWarningPushValue(float $value, int $integer): void {{
    $box = new WarningPushBox();
    array_push($box->items, {value});
}}
appendWarningPushValue(1e309, 9000000000000000000);
"#);
        expect_error(&source, "array_push() native receiver places require literal or local values");
    }
}

/// Native copy/write-back cannot keep a selected root or property across arbitrary PHP effects.
#[test]
fn test_error_array_push_native_place_rejects_effectful_values() {
    for source in [
        r#"<?php
$rows = [["a" => 1, "s" => "s"]];
$alias =& $rows;
array_push($rows[0], (function () use (&$rows) {
    $rows = [["b" => 9, "s" => "s"]];
    return 2;
})());
"#,
        r#"<?php
class FallbackMixedBox { public $items = ["a" => 1, "s" => "s"]; }
$box = new FallbackMixedBox();
$held = $box;
array_push($box->items, (function () use (&$box) {
    $box = new FallbackMixedBox();
    return 2;
})());
"#,
        r#"<?php
$rows = [["a" => 1, "s" => "s"], ["b" => 9, "s" => "s"]];
$alias =& $rows;
$key = 0;
array_push($rows[$key], (function () use (&$key) { $key = 1; return 2; })());
"#,
    ] {
        expect_error(source, "array_push() native receiver places require literal or local values");
    }
    expect_error(r#"<?php
$rows = [["a" => 1, "s" => "s"]];
$alias =& $rows;
array_push($rows[(function () use (&$rows) {
    $rows = [["b" => 9, "s" => "s"]];
    return 0;
})()], 2);
"#, "array_push() native receiver places require literal or local indexes");
}

/// Typed associative storage rejects every pushed value whose representation cannot fit.
#[test]
fn test_error_associative_push_typed_entries_reject_mismatched_values() {
    for source in [
        r#"<?php
$rows = ["row" => ["value" => 1]];
$alias =& $rows;
array_push($rows["row"], 2);
array_push($rows["row"], "wrong");
"#,
        r#"<?php
function generatedPushValues(): Generator { yield 1; yield 2; }
$values = ["a" => 1];
array_push($values, ...generatedPushValues());
"#,
        r#"<?php
$values = ["a" => 1];
function boxedPushTail(): array { return [1, 2]; }
$tail = boxedPushTail();
array_push($values, ...$tail);
"#,
        r#"<?php
$values = ["a" => 1];
array_push($values, "wrong");
"#,
        r#"<?php
$value = 2;
function pushGlobalValue(): void {
    global $value;
    $values = ["a" => 1];
    array_push($values, $value);
}
pushGlobalValue();
"#,
        r#"<?php
$tail = [2, 3];
function pushGlobalTail(): void {
    global $tail;
    $values = ["a" => 1];
    array_push($values, ...$tail);
}
pushGlobalTail();
"#,
    ] {
        expect_error(
            source,
            "array_push() values must match the associative receiver entry type",
        );
    }
}

/// Runtime spreads reject receivers whose live representation can change through an alias.
#[test]
fn test_error_array_push_runtime_spread_rejects_unstable_receivers() {
    for source in [
        r#"<?php
function generatedAliasValues(): Generator { yield 5; yield 7; }
$values = ["s"];
$alias =& $values;
array_push($alias, ...generatedAliasValues());
"#,
        r#"<?php
$values = [1];
$alias =& $values;
$tail = [$argc + 1];
array_push($values, ...$tail);
"#,
        r#"<?php
$values = [1, "s"];
$alias =& $values;
$tail = [$argc + 1];
array_push($values, ...$tail);
"#,
        r#"<?php
$values = [1];
$tail = [$argc + 4];
$iteration = 0;
while ($iteration < 2) {
    if ($iteration === 1) { $alias =& $values; }
    array_push($values, ...$tail);
    $iteration++;
}
"#,
        r#"<?php
class RuntimePushBox { public $items = [1]; }
function runtimePropertyTail(int $value) { return [$value]; }
$box = new RuntimePushBox();
array_push($box->items, ...runtimePropertyTail(2));
"#,
        r#"<?php
class RuntimeAssocPushBox { public $items = ["a" => 1]; }
function runtimeAssocPropertyTail(int $value) { return [$value]; }
$box = new RuntimeAssocPushBox();
array_push($box->items, ...runtimeAssocPropertyTail(2));
"#,
        r#"<?php
class RuntimeStaticPushBox { public static $items = [1]; }
function runtimeStaticTail(int $value) { return [$value]; }
array_push(RuntimeStaticPushBox::$items, ...runtimeStaticTail(2));
"#,
        r#"<?php
$rows = [["a" => 1]];
$alias =& $rows;
$tail = [2];
array_push($rows[0], ...$tail);
"#,
    ] {
        expect_error(
            source,
            "array_push() runtime spreads require stable non-aliased receiver storage",
        );
    }
}

/// Incompatible object specializations cannot leave a concrete property layout behind.
#[test]
fn test_error_array_push_rejects_ambiguous_property_layouts() {
    for calls in ["pushPlan($a); pushPlan($b);", "pushPlan($b); pushPlan($a);"] {
        let source = format!(r#"<?php
class PushPlanA {{ public array $items = []; }}
class PushPlanB {{ public int $pad = 7; public string $text = "s"; public array $items = []; }}
function pushPlan($box) {{ return array_push($box->items, 1); }}
$a = new PushPlanA(); $b = new PushPlanB();
{calls}
"#);
        expect_error(&source, "array_push() property reference has ambiguous receiver classes");
    }
}

/// Unsupported static and global-nested storage is diagnosed before backend emission.
#[test]
fn test_error_array_push_rejects_unsupported_static_and_global_places() {
    expect_error(r#"<?php
function staticHashPush() { static $items = ["a" => 1, "b" => "s"]; return array_push($items, 5); }
staticHashPush();
"#, "array_push() does not support associative static-local receivers");
    for source in [
        r#"<?php
function staticSpreadValues(): Generator { yield 3; }
function staticListPush() { static $items = [1, 2]; return array_push($items, ...staticSpreadValues()); }
staticListPush();
"#,
        r#"<?php
$rows = [[1]];
function globalSpreadValues(): Generator { yield 3; }
function globalNestedPush() { global $rows; return array_push($rows[0], ...globalSpreadValues()); }
globalNestedPush();
"#,
    ] {
        expect_error(source, "array_push() runtime spreads require stable non-aliased receiver storage");
    }
}

/// Boxed untyped parameters produce a source diagnostic when typed hash storage cannot accept them.
#[test]
fn test_error_array_push_boxed_parameters_have_source_diagnostics() {
    for source in [
        r#"<?php
function pushUntypedInt($value) { $items = ["a" => 1]; return array_push($items, $value); }
pushUntypedInt(5);
"#,
        r#"<?php
function pushUntypedString($value) { $items = ["a" => "x"]; return array_push($items, $value); }
pushUntypedString("y");
"#,
        r#"<?php
class UntypedPushMethod {
    public function push($value) { $items = ["a" => 1]; return array_push($items, $value); }
}
$pusher = new UntypedPushMethod(); $pusher->push(5);
"#,
        r#"<?php
$push = function ($value) { $items = ["a" => 1]; return array_push($items, $value); };
$push(5);
"#,
        r#"<?php
function pushCopiedUntyped($value) { $copy = $value; $items = ["a" => 1]; return array_push($items, $copy); }
pushCopiedUntyped(5);
"#,
    ] {
        expect_error(source, "array_push() values must match the associative receiver entry type");
    }
}

/// Nested parameter storage and its boxed local copies fail before unsupported backend lowering.
#[test]
fn test_error_array_push_nested_parameter_storage_has_source_diagnostics() {
    for source in [
        r#"<?php
function parameterPush($rows) { array_push($rows[0], 2); return $rows; }
echo json_encode(parameterPush([[1]]));
"#,
        r#"<?php
function copiedParameterPush($rows) { $copy = $rows; array_push($copy[0], 2); return $copy; }
echo json_encode(copiedParameterPush([[1]]));
"#,
        r#"<?php
$push = function (array $rows) { array_push($rows[0], 2); return $rows; };
echo json_encode($push([[1]]));
"#,
        r#"<?php
class ParameterPusher { public function push(array $rows) { array_push($rows[0], 2); return $rows; } }
$pusher = new ParameterPusher(); echo json_encode($pusher->push([[1]]));
"#,
    ] {
        expect_error(source, "array_push() nested parameter storage is not supported");
    }
}

/// Reference-aliased indexed receivers reject a plain value that would retype one alias slot.
#[test]
fn test_error_array_push_reference_alias_rejects_incompatible_plain_value() {
    for source in [
        r#"<?php
$rows = [[1]];
$push = function () use (&$rows) { array_push($rows[0], "x"); };
$push(); echo $rows[0][1];
"#,
        r#"<?php
$rows = [[[1]]];
$push = function () use (&$rows) { array_push($rows[0][0], "x"); };
$push(); echo $rows[0][0][1];
"#,
        r#"<?php
$values = [1];
$alias =& $values;
array_push($alias, "wrong");
"#,
        r#"<?php
$values = [1];
$show = function () use (&$values) { return json_encode($values); };
array_push($values, "wrong");
echo $show();
"#,
        r#"<?php
$values = [1];
$alias =& $values;
$push = function () use (&$values) { array_push($values, "wrong"); };
$push();
"#,
    ] {
        expect_error(source, "array_push() cannot widen a reference-aliased indexed receiver");
    }
}
