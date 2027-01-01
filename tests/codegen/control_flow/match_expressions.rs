//! Purpose:
//! Integration and regression tests for match expressions, including builtin
//! error references and heterogeneous or homogeneous arm result types.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Regression coverage for issue #488: heterogeneous match arms must merge
//!   to a Mixed hidden temp (boxed per arm) instead of coercing every arm to
//!   one scalar-biased unified type, which fatally cast object arms to string.
//! - Regression coverage for issue #549: match arms producing indexed or
//!   associative arrays with mismatched element types must widen the merged
//!   temp to array-of-boxed-Mixed elements instead of letting the last arm's
//!   element type relabel every other arm's runtime array.
//! - `gettype` probes assert PHP's per-arm type preservation across arms.
//! - A merge boxed into a `mixed` temp and returned through a declared container type must
//!   release that temp once the return boundary has unboxed it.
//! - A subject no arm matches throws `UnhandledMatchError` with php-src's message and line; the
//!   expected texts come from `php -n` (its default string length of 15 bytes).

use super::*;

/// Verifies the builtin `UnhandledMatchError` class can be constructed in a
/// match default arm, thrown, caught by its fully-qualified name, and queried
/// through the `getMessage()` method inherited from `Error`.
#[test]
fn test_unhandled_match_error_throw_and_catch() {
    let out = compile_and_run(
        r#"<?php
function classify(int $n): string {
    return match (true) {
        $n < 0 => "negative",
        $n === 0 => "zero",
        default => throw new UnhandledMatchError("no arm for " . $n),
    };
}

try {
    classify(5);
} catch (\UnhandledMatchError $e) {
    echo $e->getMessage();
}
"#,
    );
    assert_eq!(out, "no arm for 5");
}

/// Regression test for issue #488: a match whose arms produce an object, an
/// array, and a string must preserve each arm's value instead of fatally
/// coercing the object arm to string.
#[test]
fn test_match_heterogeneous_object_array_string_arms() {
    let out = compile_and_run(
        r#"<?php
function pick(int $n): mixed {
    return match($n % 3) {
        0 => new stdClass(),
        1 => [1, 2],
        default => "s",
    };
}
$count = 0;
for ($i = 0; $i < 40; $i++) {
    $v = pick($i);
    $count++;
}
echo $count;
"#,
    );
    assert_eq!(out, "40");
}

/// Tests that object and string match arms each keep their own runtime type
/// (PHP prints "object|string"), in both arm orders.
#[test]
fn test_match_object_and_string_arms_preserve_types() {
    let out = compile_and_run(
        r#"<?php
function pick(int $n): mixed {
    return match($n) {
        0 => new stdClass(),
        default => "s",
    };
}
echo gettype(pick(0)), "|", gettype(pick(1));
"#,
    );
    assert_eq!(out, "object|string");
    let out = compile_and_run(
        r#"<?php
function pick(int $n): mixed {
    return match($n) {
        0 => "s",
        default => new stdClass(),
    };
}
echo gettype(pick(0)), "|", gettype(pick(1));
"#,
    );
    assert_eq!(out, "string|object");
}

/// Tests that object and array match arms are not silently unified: PHP
/// reports "object|array" for the two reached arms.
#[test]
fn test_match_object_and_array_arms_preserve_types() {
    let out = compile_and_run(
        r#"<?php
function pick(int $n): mixed {
    return match($n) {
        0 => new stdClass(),
        default => [1, 2],
    };
}
echo gettype(pick(0)), "|", gettype(pick(1));
"#,
    );
    assert_eq!(out, "object|array");
}

/// Tests that an object arm mixed with an int arm compiles and preserves both
/// runtime types (previously failed with an unsupported object-to-int cast).
#[test]
fn test_match_object_and_int_arms_preserve_types() {
    let out = compile_and_run(
        r#"<?php
function pick(int $n): mixed {
    return match($n) {
        0 => new stdClass(),
        default => 7,
    };
}
echo gettype(pick(0)), "|", gettype(pick(1));
"#,
    );
    assert_eq!(out, "object|integer");
}

/// Tests that array and int match arms keep their own types instead of the
/// int arm silently absorbing the array arm (or vice versa by arm order).
#[test]
fn test_match_array_and_int_arms_preserve_types() {
    let out = compile_and_run(
        r#"<?php
function pick(int $n): mixed {
    return match($n) {
        0 => [1, 2],
        default => 7,
    };
}
echo gettype(pick(0)), "|", gettype(pick(1));
"#,
    );
    assert_eq!(out, "array|integer");
}

/// Tests that string and int match arms keep their own types instead of the
/// string arm absorbing the int arm into a unified string temp.
#[test]
fn test_match_string_and_int_arms_preserve_types() {
    let out = compile_and_run(
        r#"<?php
function pick(int $n): mixed {
    return match($n) {
        0 => "s",
        default => 7,
    };
}
echo gettype(pick(0)), "|", gettype(pick(1));
"#,
    );
    assert_eq!(out, "string|integer");
}

/// Tests that object and null match arms preserve both results: PHP reports
/// "object|NULL" instead of coercing the null arm into an object.
#[test]
fn test_match_object_and_null_arms_preserve_types() {
    let out = compile_and_run(
        r#"<?php
function pick(int $n): mixed {
    return match($n) {
        0 => new stdClass(),
        default => null,
    };
}
echo gettype(pick(0)), "|", gettype(pick(1));
"#,
    );
    assert_eq!(out, "object|NULL");
}

/// Tests a heterogeneous match consumed at the top level (no enclosing
/// function or declared return type): the fatal object-to-string cast
/// happened inside the match arm itself, before any return coercion.
#[test]
fn test_match_heterogeneous_arms_top_level() {
    let out = compile_and_run(
        r#"<?php
$n = 0;
$v = match($n) {
    0 => new stdClass(),
    default => "s",
};
echo gettype($v);
"#,
    );
    assert_eq!(out, "object");
}

/// Tests a heterogeneous match returned from a function with no declared
/// return type: the checker's inferred match type must agree with the
/// lowered Mixed merge instead of erroring on an unsupported cast.
#[test]
fn test_match_heterogeneous_arms_inferred_return_type() {
    let out = compile_and_run(
        r#"<?php
function pick(int $n) {
    return match($n) {
        0 => new stdClass(),
        default => "s",
    };
}
echo gettype(pick(0)), "|", gettype(pick(1));
"#,
    );
    assert_eq!(out, "object|string");
}

/// Regression for the assignment-effects Match path: assigning a heterogeneous
/// match to a local and returning that local through an inferred return type
/// must keep per-arm types (`object|string`), not reintroduce the Str-absorbing
/// syntactic join that coerced both arms to string.
#[test]
fn test_match_heterogeneous_assign_inferred_return_preserves_types() {
    let out = compile_and_run(
        r#"<?php
function pick(int $n) {
    $v = match($n) {
        0 => new stdClass(),
        default => "s",
    };
    return $v;
}
echo gettype(pick(0)), "|", gettype(pick(1));
"#,
    );
    assert_eq!(out, "object|string");
}

/// Regression for issue #494: object/null match arms must keep the inferred
/// return nullable both directly and after assignment to a local.
#[test]
fn test_match_object_null_inferred_returns_keep_null() {
    let out = compile_and_run(
        r#"<?php
function direct(int $n) {
    return match($n) {
        0 => new stdClass(),
        default => null,
    };
}
function assigned(int $n) {
    $value = match($n) {
        0 => new stdClass(),
        default => null,
    };
    return $value;
}
echo gettype(direct(0)), "|", gettype(direct(1)), "|";
echo gettype(assigned(0)), "|", gettype(assigned(1));
"#,
    );
    assert_eq!(out, "object|NULL|object|NULL");
}

/// Tests that homogeneous string arms keep working (the merged temp stays a
/// plain string, no boxing regression for same-typed arms).
#[test]
fn test_match_homogeneous_string_arms() {
    let out = compile_and_run(
        r#"<?php
$n = 1;
echo match($n) {
    0 => "zero",
    1 => "one",
    default => "many",
};
"#,
    );
    assert_eq!(out, "one");
}

/// Tests that a throw-only default arm does not widen the merged match type:
/// the value arms stay strings and the non-throw path prints normally.
#[test]
fn test_match_throw_default_arm_keeps_value_arm_type() {
    let out = compile_and_run(
        r#"<?php
function pick(int $n): string {
    return match($n) {
        0 => "zero",
        1 => "one",
        default => throw new Exception("nope"),
    };
}
echo pick(0), "|", pick(1);
"#,
    );
    assert_eq!(out, "zero|one");
}

/// Regression test for the gettype() dispatch on a match-produced nullable
/// int: the hidden temp is an inline tagged scalar (`null|int`), which the
/// gettype() emitter previously unboxed as a boxed Mixed cell and crashed.
#[test]
fn test_match_int_and_null_arms_gettype() {
    let out = compile_and_run(
        r#"<?php
$v = match($argc) {
    1 => 1,
    default => null,
};
echo gettype($v), "|";
$w = match($argc) {
    99 => 1,
    default => null,
};
echo gettype($w);
"#,
    );
    assert_eq!(out, "integer|NULL");
}

/// Tests that a null arm survives a return with an inferred type: the checker
/// must infer a nullable merge (like the lowered temp) instead of dropping the
/// null arm and coercing its value to the other arm's type.
#[test]
fn test_match_null_and_string_arms_inferred_return_keeps_null() {
    let out = compile_and_run(
        r#"<?php
function pick(int $n) {
    return match($n) {
        0 => null,
        default => "s",
    };
}
echo gettype(pick(0)), "|", gettype(pick(1));
"#,
    );
    assert_eq!(out, "NULL|string");
}

/// Tests the mirror arm order with an int value arm: the inferred return type
/// must stay nullable so the null default is not coerced to int 0.
#[test]
fn test_match_int_and_null_default_inferred_return_keeps_null() {
    let out = compile_and_run(
        r#"<?php
function pick(int $n) {
    return match($n) {
        0 => 7,
        default => null,
    };
}
echo gettype(pick(0)), "|", gettype(pick(1));
"#,
    );
    assert_eq!(out, "integer|NULL");
}

/// Tests that heterogeneous arm values survive being consumed (not just type
/// probed): a corrupted boxed payload with a correct tag would pass the
/// gettype tests but fail here.
#[test]
fn test_match_heterogeneous_arm_values_consumed() {
    let out = compile_and_run(
        r#"<?php
function pick(int $n): mixed {
    return match($n) {
        0 => "s",
        default => 7,
    };
}
echo pick(0), "|", pick(1);
"#,
    );
    assert_eq!(out, "s|7");
}

/// Tests that float and int match arms keep their own types and values: the
/// (Int, Float) pair must widen to Mixed, not unify to float.
#[test]
fn test_match_float_and_int_arms_preserve_types_and_values() {
    let out = compile_and_run(
        r#"<?php
function pick(int $n) {
    return match($n) {
        0 => 6.5,
        default => 8,
    };
}
echo gettype(pick(0)), "|", gettype(pick(1)), "|", pick(0), "|", pick(1);
"#,
    );
    assert_eq!(out, "double|integer|6.5|8");
}

/// Tests a heterogeneous match nested as another match's arm result: the
/// inner match must contribute its merged (Mixed) type to the outer merge
/// instead of a scalar-biased syntactic fallback re-introducing the #488
/// fatal cast for nested arms.
#[test]
fn test_match_nested_heterogeneous_match_arm() {
    let out = compile_and_run(
        r#"<?php
function pick(int $n): mixed {
    return match($n) {
        0 => match(0) {
            0 => new stdClass(),
            default => 1,
        },
        default => "s",
    };
}
echo gettype(pick(0)), "|", gettype(pick(1));
"#,
    );
    assert_eq!(out, "object|string");
}

/// Verifies an int arm and a bool arm of `match` keep their own PHP types, as in PHP: the merge
/// boxes them instead of collapsing both into one boolean representation.
#[test]
fn test_match_int_and_bool_arms_keep_their_types() {
    let out = compile_and_run(
        r#"<?php
$r = match($argc) {
    1 => 42,
    default => true,
};
$w = match($argc) {
    99 => 42,
    default => true,
};
echo gettype($r), "|", gettype($w);
"#,
    );
    assert_eq!(out, "integer|boolean");
}

/// Tests that heterogeneous scalar match arms stay heap-balanced: the boxed
/// per-arm values and the hidden Mixed temp must release cleanly.
#[test]
fn test_match_heterogeneous_scalar_arms_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function pick(int $n): mixed {
    return match($n % 2) {
        0 => "s",
        default => 7,
    };
}
$count = 0;
for ($i = 0; $i < 20; $i++) {
    $v = pick($i);
    $count++;
}
echo $count;
"#,
    );
    assert_eq!(out.stdout, "20");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap summary, got: {}",
        out.stderr
    );
}

/// Regression test for issue #549: match arms producing indexed arrays with
/// different element types (array<int> vs array<string>) must widen the merged
/// result to array-of-Mixed instead of letting the last arm's element type
/// win. `$argc` is 1 under the test runner, so the int arm is selected; before
/// the fix the merged temp was typed array<string> and reading the int arm's
/// 8-byte scalar slots as 16-byte string descriptors segfaulted (the issue's
/// exact repro).
#[test]
fn test_match_array_int_and_array_string_arms_selects_int_arm() {
    let out = compile_and_run(
        r#"<?php
$r = match($argc) {
    1 => [1, 2],
    default => ["a", "b"],
};
echo $r[0], "\n";
echo $r[1], "\n";
"#,
    );
    assert_eq!(out, "1\n2\n");
}

/// End-to-end regression for issue #587: after the checker keeps a
/// heterogeneous branch result array-shaped, by-reference parameters, array
/// builtins, and spread must all consume the #549 widened runtime storage.
#[test]
fn test_match_heterogeneous_array_result_supports_array_operations() {
    let out = compile_and_run(
        r#"<?php
function append_five(array &$items): void {
    $items[] = 5;
}
$r = match($argc) {
    1 => [1, 2],
    default => ["a", "b"],
};
append_five($r);
$spread = [...$r];
echo array_sum($r), "|", in_array(2, $r), "|", count($spread);
"#,
    );
    assert_eq!(out, "8|1|3");
}

/// Reverse arm order for issue #549: the string arm is selected at runtime
/// while the int arm folds last into the merge; before the fix the temp kept
/// array<int> and the string arm's 16-byte slots were read back as raw heap
/// pointers (silent garbage instead of "a"/"b").
#[test]
fn test_match_array_string_and_array_int_arms_selects_string_arm() {
    let out = compile_and_run(
        r#"<?php
$r = match($argc) {
    1 => ["a", "b"],
    default => [1, 2],
};
echo $r[0], "\n", $r[1], "\n", gettype($r[0]), "\n";
"#,
    );
    assert_eq!(out, "a\nb\nstring\n");
}

/// Associative variant of issue #549: assoc arms with mismatched value types
/// must widen the merged value dimension to boxed Mixed. Before the fix the
/// temp kept the default arm's string value type and the int-valued entries
/// read back as empty strings.
#[test]
fn test_match_assoc_arms_with_mismatched_value_types() {
    let out = compile_and_run(
        r#"<?php
$r = match($argc) {
    1 => ["k" => 1, "n" => 2],
    default => ["k" => "x", "n" => "y"],
};
echo $r["k"], "\n", $r["n"], "\n";
"#,
    );
    assert_eq!(out, "1\n2\n");
}

/// Verifies that the associative-array half of issue #587 remains usable by
/// array builtins after heterogeneous match arms widen value slots to Mixed.
#[test]
fn test_match_heterogeneous_assoc_result_supports_array_sum() {
    let out = compile_and_run(
        r#"<?php
$r = match($argc) {
    1 => ["k" => 1, "n" => 2],
    default => ["k" => "x", "n" => "y"],
};
echo array_sum($r);
"#,
    );
    assert_eq!(out, "3");
}

/// Distinguishes an empty array's `Never` placeholder from a materialized null
/// element: null/int alternatives require boxed Mixed slots at runtime.
#[test]
fn test_match_heterogeneous_null_and_int_array_elements_use_mixed_slots() {
    let out = compile_and_run(
        r#"<?php
$r = match($argc) {
    1 => [null],
    default => [1],
};
echo gettype($r[0]);
"#,
    );
    assert_eq!(out, "NULL");
}

/// Empty-arm variant of issue #549: an `[]` arm (array<never>) must not win
/// the merge wholesale. Before the fix the temp was typed array<never> and
/// every element read of the populated arm returned the null sentinel,
/// printing blank lines instead of the ints.
#[test]
fn test_match_array_arm_with_empty_array_arm() {
    let out = compile_and_run(
        r#"<?php
$r = match($argc) {
    1 => [1, 2],
    default => [],
};
echo $r[0], "\n", $r[1], "\n";
"#,
    );
    assert_eq!(out, "1\n2\n");
}

/// Borrowed-source variant of issue #549: when an arm forwards a live local
/// array, widening must copy-on-write instead of boxing the local's slots in
/// place, so the source variable keeps its typed layout after the match.
#[test]
fn test_match_variable_array_arm_preserves_source_array() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2];
$r = match($argc) {
    1 => $a,
    default => ["x", "y"],
};
echo $r[0], "\n", $r[1], "\n";
echo $a[0], "\n", $a[1], "\n";
"#,
    );
    assert_eq!(out, "1\n2\n1\n2\n");
}

/// Nested-array variant of issue #549: arms of array<array<int>> vs
/// array<array<string>> widen the outer element to Mixed; inner reads must
/// unbox the nested array pointer and still address 8-byte int slots.
#[test]
fn test_match_nested_array_arms_widen_inner_elements() {
    let out = compile_and_run(
        r#"<?php
$r = match($argc) {
    1 => [[1, 2]],
    default => [["a", "b"]],
};
echo $r[0][0], "\n", $r[0][1], "\n";
"#,
    );
    assert_eq!(out, "1\n2\n");
}

/// Heap balance for issue #549: the per-arm array-to-Mixed widening transfers
/// slot ownership into the boxed cells, so repeated match merges and element
/// reads must release cleanly (no leak from the conversion or the hidden
/// temp protocol).
#[test]
fn test_match_mismatched_array_arms_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$count = 0;
for ($i = 0; $i < 20; $i++) {
    $r = match($i % 2) {
        0 => [1, 2],
        default => ["a", "b"],
    };
    $count = $count + count($r);
    $probe = $r[0];
}
echo $count;
"#,
    );
    assert_eq!(out.stdout, "40");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap summary, got: {}",
        out.stderr
    );
}

/// Sentinel-arm guard for issue #549: a missed indexed read forwarded by a
/// match arm materializes the in-band null-container sentinel; the merge's
/// array-to-Mixed widening must pass it through instead of dereferencing it
/// as an array header (this segfaulted while the fix was unguarded).
#[test]
fn test_match_missed_indexed_read_arm_passes_sentinel_through() {
    let out = compile_and_run(
        r#"<?php
$rows = [[1, 2]];
$r = match($argc) {
    1 => $rows[5],
    default => ["a", "b"],
};
echo $r[0] ?? "none", "\n";
echo "done", "\n";
"#,
    );
    assert_eq!(out, "none\ndone\n");
}

/// Associative sentinel-arm guard for issue #549: a missed hash read
/// forwarded by a match arm must pass the null-container sentinel through the
/// hash-to-Mixed widening instead of iterating its entries.
#[test]
fn test_match_missed_hash_read_arm_passes_sentinel_through() {
    let out = compile_and_run(
        r#"<?php
$maps = [["k" => 1]];
$r = match($argc) {
    1 => $maps[5],
    default => ["k" => "x"],
};
echo $r["k"] ?? "none", "\n";
echo "done", "\n";
"#,
    );
    assert_eq!(out, "none\ndone\n");
}

/// Heap balance for the borrowed-source widening of issue #549: a live local
/// forwarded by an arm reports as a *provisional* owner during lowering, so
/// the conversion must retain it for real before the copy-on-write split;
/// getting that wrong either boxed the local in place or double-released the
/// shared array (heap debug flagged a bad refcount at exit).
#[test]
fn test_match_borrowed_array_arm_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$a = [1, 2];
$count = 0;
for ($i = 0; $i < 20; $i++) {
    $r = match($i % 2) {
        0 => $a,
        default => ["a", "b"],
    };
    $count = $count + count($r);
    $probe = $r[0];
}
echo $count, "|", $a[0], "|", $a[1];
"#,
    );
    assert_eq!(out.stdout, "40|1|2");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap summary, got: {}",
        out.stderr
    );
}

/// Heap balance for a merge returned through a declared container type: a call arm beside a
/// by-value parameter arm merges into a boxed `mixed` temp, and the return boundary unboxes that
/// cell with a reference of its own. The cell was never released, so every call leaked it with
/// the array it held. Covers typed and `mixed` indexed and associative returns, a ternary, and the
/// caller's arrays staying intact after the parameter arm shared them.
#[test]
fn test_match_call_and_parameter_arms_returned_as_containers_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function ib() { $a = [1]; return $a; }
function hb() { $h = ["k" => 1]; return $h; }
function mi(int $i, array<int> $is): array<int> {
    return match ($i) { 0 => ib(), default => $is };
}
function ti(bool $b, array<int> $is): array<int> {
    return $b ? ib() : $is;
}
function ma(int $i, array $a): array {
    return match ($i) { 0 => ib(), default => $a };
}
function mh(int $i, array<string, int> $h): array<string, int> {
    return match ($i) { 0 => hb(), default => $h };
}
function mhm(int $i, array<string, mixed> $h): array<string, mixed> {
    return match ($i) { 0 => hb(), default => $h };
}
$is = [5];
$a = [6, "x"];
$h = ["k" => 7];
$s = "";
for ($n = 0; $n < 3; $n++) {
    foreach ([0, 1] as $i) {
        $r1 = mi($i, $is);
        $r2 = ti($i === 0, $is);
        $r3 = ma($i, $a);
        $r4 = mh($i, $h);
        $r5 = mhm($i, $h);
        $s .= $r1[0] . $r2[0] . $r3[0] . $r4["k"] . $r5["k"] . ",";
    }
}
echo $s, $is[0], $a[1], $h["k"], "\n";
"#,
    );
    assert_eq!(out.stdout, "11111,55677,11111,55677,11111,55677,5x7\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap summary, got: {}",
        out.stderr
    );
}

/// Regression test for #2283: a trailing comma after a multi-line condition list
/// (`'task', 'round', => …`), after a single condition (`'c', => …`) and after `default`
/// (`default, => …`) compiles and dispatches every arm, as PHP 8 does.
#[test]
fn test_match_arm_condition_list_trailing_comma() {
    let out = compile_and_run(
        r#"<?php
function shape(string $s): string {
    return match ($s) {
        'task',
        'round',
            => 'rect',
        'c', => 'circle',
        default, => 'none',
    };
}
echo shape('task'), '|', shape('round'), '|', shape('c'), '|', shape('z');
"#,
    );
    assert_eq!(out, "rect|rect|circle|none");
}

/// Runs `body` and compares its output with PHP's, requiring a clean heap.
fn assert_match_output(body: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(&format!("<?php\n{body}"));
    assert_eq!(out.stdout, expected, "{body}\n{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{body}\n{}", out.stderr);
}

/// Verifies: The message writes scalars out like a stack trace and names other values by type.
#[test]
fn test_unhandled_match_message_spells_every_type() {
    assert_match_output(
        r#"function c($f) { try { echo json_encode($f()), "\n"; } catch (\UnhandledMatchError $e) { echo $e->getMessage(), ":", $e->getLine(), "\n"; } }
class D { public $n; function __construct($n) { $this->n = $n; } function __destruct() { echo "~", $this->n, "\n"; } }
class Foo {}
function m($v) { return match($v) { 99999 => 1, "zz" => 2 }; }
foreach ([1, -5, 1.5, 1.0, 1e100, -0.0, NAN, INF, "", "it's", "a\nb\t\\\x01\x80\r\v\f\e\x7f", "123456789012345", "1234567890123456", true, false, null, [1], ["a" => 1], new Foo, new class {}, fn() => 1, fopen("php://memory", "r")] as $v) c(fn() => m($v));
"#,
        "\
         Unhandled match case 1:5\n\
         Unhandled match case -5:5\n\
         Unhandled match case 1.5:5\n\
         Unhandled match case 1.0:5\n\
         Unhandled match case 1.0E+100:5\n\
         Unhandled match case -0.0:5\n\
         Unhandled match case NAN:5\n\
         Unhandled match case INF:5\n\
         Unhandled match case '':5\n\
         Unhandled match case 'it's':5\n\
         Unhandled match case 'a\\nb\\t\\\\\\x01\\x80\\r\\v\\f\\e\\x7F':5\n\
         Unhandled match case '123456789012345':5\n\
         Unhandled match case '123456789012345...':5\n\
         Unhandled match case true:5\n\
         Unhandled match case false:5\n\
         Unhandled match case NULL:5\n\
         Unhandled match case of type array:5\n\
         Unhandled match case of type array:5\n\
         Unhandled match case of type Foo:5\n\
         Unhandled match case of type class@anonymous:5\n\
         Unhandled match case of type Closure:5\n\
         Unhandled match case of type resource:5\n\
         ",
    );
}

/// Verifies: A subject with a declared type is boxed for the message without losing its value.
#[test]
fn test_unhandled_match_on_typed_subjects() {
    assert_match_output(
        r#"function c($f) { try { echo json_encode($f()), "\n"; } catch (\UnhandledMatchError $e) { echo $e->getMessage(), ":", $e->getLine(), "\n"; } }
class D { public $n; function __construct($n) { $this->n = $n; } function __destruct() { echo "~", $this->n, "\n"; } }
function i(int $v) { return match($v) { 1 => "a", 2 => "b" }; }
function f(float $v) { return match($v) { 1.5 => "a", 2.5 => "b" }; }
function s(string $v) { return match($v) { "a" => 1, "b" => 2 }; }
function b(bool $v) { return match($v) { true => 1 }; }
function a(array $v) { return match($v) { [] => 1 }; }
function n(?int $v) { return match($v) { 1 => 1 }; }
function u(int|string $v) { return match($v) { 1 => 1 }; }
c(fn() => i(1)); c(fn() => i(3)); c(fn() => f(3)); c(fn() => s("longer than fifteen")); c(fn() => b(false));
c(fn() => a([])); c(fn() => a([1])); c(fn() => n(null)); c(fn() => n(7)); c(fn() => u("x")); c(fn() => u(4));
"#,
        "\
         \"a\"\n\
         Unhandled match case 3:4\n\
         Unhandled match case 3.0:5\n\
         Unhandled match case 'longer than fif...':6\n\
         Unhandled match case false:7\n\
         1\n\
         Unhandled match case of type array:8\n\
         Unhandled match case NULL:9\n\
         Unhandled match case 7:9\n\
         Unhandled match case 'x':10\n\
         Unhandled match case 4:10\n\
         ",
    );
}

/// Verifies: The optimizer neither drops an unused `match` that throws nor the `catch` around it.
#[test]
fn test_unhandled_match_on_literals_survives_folding() {
    assert_match_output(
        r#"try { echo match(5) { 1 => 2 }; } catch (\UnhandledMatchError $e) { echo $e->getMessage(), "\n"; }
try { match(5) { 1 => 2 }; echo "no"; } catch (\Error $e) { echo $e->getMessage(), "\n"; }
try { $x = match(5) {}; echo "no"; } catch (\Throwable $e) { echo get_class($e), $e->getLine(), "\n"; }
try { $x = match(true) { $argc > 5 => 1, $argc > 6 => 2 }; echo "no"; } catch (\Error $e) { echo $e->getMessage(), "\n"; }
try { try { match(1) { 2 => 3 }; } catch (TypeError $e) { echo "no"; } } catch (Error $e) { echo "yes\n"; }
$a = [1, 2]; echo match(5) { 5 => $a[1] }, json_encode(match(5) { 5 => @$a[9] });
"#,
        "\
         Unhandled match case 5\n\
         Unhandled match case 5\n\
         UnhandledMatchError4\n\
         Unhandled match case true\n\
         yes\n\
         2null\
         ",
    );
}

/// Verifies: The subject, the locals of unwound frames and the temporaries of a loop are released.
#[test]
fn test_unhandled_match_releases_subject_and_locals() {
    assert_match_output(
        r#"function c($f) { try { echo json_encode($f()), "\n"; } catch (\UnhandledMatchError $e) { echo $e->getMessage(), ":", $e->getLine(), "\n"; } }
class D { public $n; function __construct($n) { $this->n = $n; } function __destruct() { echo "~", $this->n, "\n"; } }
function h() { try { return match(new D("subject")) { 1 => 2 }; } finally { echo "finally\n"; } }
try { h(); } catch (Error $e) { echo $e->getMessage(), "\n"; }
function g($k) { $l = new D("local$k"); $r = match($k . "x") { "1x" => [1], "2x" => new D("arm") }; return $r; }
for ($i = 1; $i < 4; $i++) { try { var_dump(g($i) instanceof D); } catch (Error $e) { echo $e->getMessage(), "\n"; } }
for ($i = 0; $i < 2000; $i++) { try { match(str_repeat("ab", $i % 20) . $i) { "a" => 1 }; } catch (Error $e) { if ($i % 500 == 0) echo $e->getMessage(), "\n"; } }
foreach ([1, 2] as $q) { try { foreach ([new D("it")] as $o) { echo match($q) { 1 => "one\n" }; } } catch (Error $e) { echo "caught\n"; } unset($o); }
"#,
        "\
         ~subject\n\
         finally\n\
         Unhandled match case of type D\n\
         ~local1\n\
         bool(false)\n\
         ~local2\n\
         ~arm\n\
         bool(true)\n\
         ~local3\n\
         Unhandled match case '3x'\n\
         Unhandled match case '0'\n\
         Unhandled match case '500'\n\
         Unhandled match case '1000'\n\
         Unhandled match case '1500'\n\
         one\n\
         ~it\n\
         caught\n\
         ~it\n\
         ",
    );
}

/// Verifies: An object, string or array built by an arm condition is released after its comparison.
#[test]
fn test_match_releases_condition_temporaries() {
    assert_match_output(
        r#"function c($f) { try { echo json_encode($f()), "\n"; } catch (\UnhandledMatchError $e) { echo $e->getMessage(), ":", $e->getLine(), "\n"; } }
class D { public $n; function __construct($n) { $this->n = $n; } function __destruct() { echo "~", $this->n, "\n"; } }
function o($v) { return match($v) { new D("one") => 1, new D("two") => 2, default => 3 }; }
function s($v) { return match($v) { strrev("ba") => 1, strrev("dc") => 2, default => 3 }; }
function a($v) { return match($v) { [1, $v] => 1, [2] => 2, default => 3 }; }
echo o("x"), s("cd"), s("x"), a([2]), a(5);
"#,
        "\
         ~one\n\
         ~two\n\
         32323\
         ",
    );
}

/// Verifies: The line is the last condition's, or the subject's when php-src uses a jump table.
#[test]
fn test_unhandled_match_line_follows_the_conditions() {
    assert_match_output(
        r#"$w = (int) $argc + 6; $v = 9.5;
function l($f) { try { $f(); } catch (Error $e) { echo $e->getLine(), " "; } }
l(function() use ($v) { return match(
  $v
) { 1
  => 2, 3
  => 4 }; });
l(function() use ($v, $w) { return match($v) {
  1 => 2,
  $w
   + 1 => 4,
}; });
l(function() use ($v) { return match(
  $v) {
  1
  => 2 }; });
l(function() use ($w) { return match(true) {
  $w > 10 => 2,
  strlen("abc") > $w => 4,
}; });
l(function() use ($v) { return match($v) {
  1 => 2,
  null => 3,
}; });
"#,
        "\
         5 12 16 20 22 \
         ",
    );
}

/// Verifies: `eval()` code throws the same error, and lets the surrounding program catch it.
#[test]
fn test_unhandled_match_in_eval() {
    assert_match_output(
        r#"$c = $argc > 0 ? 'class EF {} function em($v) { try { return match($v) { 99999 => 1 }; } catch (\UnhandledMatchError $e) { return $e->getMessage() . "\n"; } }
foreach ([7, 1.0, 1.5, NAN, "a\nb", "1234567890123456", true, null, [1], new EF, function() {}] as $v) echo em($v); unset($v); echo em(99999), "\n";' : '';
eval($c);
$d = $argc > 0 ? 'echo match("out") { 1 => 2 };' : '';
try { eval($d); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(); }
"#,
        "\
         Unhandled match case 7\n\
         Unhandled match case 1.0\n\
         Unhandled match case 1.5\n\
         Unhandled match case NAN\n\
         Unhandled match case 'a\\nb'\n\
         Unhandled match case '123456789012345...'\n\
         Unhandled match case true\n\
         Unhandled match case NULL\n\
         Unhandled match case of type array\n\
         Unhandled match case of type EF\n\
         Unhandled match case of type Closure\n\
         1\n\
         UnhandledMatchError: Unhandled match case 'out'\
         ",
    );
}

/// Verifies: An enum case is named by its enum. Enum cases live until the program ends, so this
/// checks the output only.
#[test]
fn test_unhandled_match_on_enum_case() {
    let out = compile_and_run(
        r#"<?php
enum Su { case A; case B; }
enum Level: int { case Low = 1; }
function e(Su|Level $v) { return match($v) { Su::A => 1 }; }
foreach ([Su::A, Su::B, Level::Low] as $v) {
    try { echo e($v), "\n"; } catch (UnhandledMatchError $e) { echo $e->getMessage(), "\n"; }
}
"#,
    );
    assert_eq!(out, "1\nUnhandled match case of type Su\nUnhandled match case of type Level\n");
}
