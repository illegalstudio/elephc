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
//! - A match that no arm and no default answers THROWS `UnhandledMatchError`, catchably, the way
//!   php does; it used to end the process with a fatal terminator, so the `catch` never ran.

use super::*;

/// An unanswered `match` throws php's `UnhandledMatchError`, and spells the subject as php does.
///
/// MEASURED on `php -n` 8.5.6 — one row per value kind, because the wording differs per kind and
/// only the four scalars follow one rule:
///
/// ```text
///  99          Unhandled match case 99
/// -7           Unhandled match case -7
/// "x"          Unhandled match case 'x'
/// "it's"       Unhandled match case 'it's'          NOT escaped
/// 40 z's       Unhandled match case 'zzzzzzzzzzzzzzz...'   cut at 15, ellipsis inside the quotes
/// true/false   Unhandled match case true / false
/// null         Unhandled match case NULL
/// 1.5          Unhandled match case 1.5
/// 1.0          Unhandled match case 1.0             the `.0` a string cast drops
/// [1, 2]       Unhandled match case of type array
/// stdClass     Unhandled match case of type stdClass
/// STDIN        Unhandled match case of type resource
/// ```
///
/// It was a `Terminator::Fatal` before: the program died at the match, so the `catch` below never
/// ran and everything after it was lost. The class is `Error`-descended and code 0, both asserted,
/// because a `catch (Error)` has to see it.
#[test]
fn test_an_unanswered_match_throws_phps_unhandled_match_error() {
    let out = compile_and_run(
        r#"<?php
function say(callable $f): void {
    try { $f(); }
    catch (Throwable $e) {
        echo get_class($e), "|", $e->getMessage(), "|", $e->getCode(), "|", get_parent_class($e), "\n";
    }
}
say(fn() => match (99) { 1 => "a" });
say(fn() => match (-7) { 1 => "a" });
say(fn() => match ("x") { 1 => "a" });
say(fn() => match ("it's") { 1 => "a" });
say(fn() => match (str_repeat("z", 40)) { 1 => "a" });
say(fn() => match (true) { 1 => "a" });
say(fn() => match (false) { 1 => "a" });
say(fn() => match (null) { 1 => "a" });
say(fn() => match (1.5) { 1 => "a" });
say(fn() => match (1.0) { 1 => "a" });
say(fn() => match ([1, 2]) { 1 => "a" });
say(fn() => match (new stdClass()) { 1 => "a" });
say(fn() => match (STDIN) { 1 => "a" });
echo "after\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "UnhandledMatchError|Unhandled match case 99|0|Error\n",
            "UnhandledMatchError|Unhandled match case -7|0|Error\n",
            "UnhandledMatchError|Unhandled match case 'x'|0|Error\n",
            "UnhandledMatchError|Unhandled match case 'it's'|0|Error\n",
            "UnhandledMatchError|Unhandled match case 'zzzzzzzzzzzzzzz...'|0|Error\n",
            "UnhandledMatchError|Unhandled match case true|0|Error\n",
            "UnhandledMatchError|Unhandled match case false|0|Error\n",
            "UnhandledMatchError|Unhandled match case NULL|0|Error\n",
            "UnhandledMatchError|Unhandled match case 1.5|0|Error\n",
            "UnhandledMatchError|Unhandled match case 1.0|0|Error\n",
            "UnhandledMatchError|Unhandled match case of type array|0|Error\n",
            "UnhandledMatchError|Unhandled match case of type stdClass|0|Error\n",
            "UnhandledMatchError|Unhandled match case of type resource|0|Error\n",
            "after\n",
        )
    );
}

/// `int|null` is a two-word tagged scalar, not a plain `int`.
///
/// The unanswered-match label ladder tests `is_string($v)` and then calls `strlen($v)`; that
/// builtin refuses the tagged representation (`strlen cannot lower checked operand type
/// TaggedScalar`), so a `?int` subject PANICKED the compiler instead of throwing. Both runtime
/// kinds must spell like php: an int as itself, null as `NULL`.
#[test]
fn test_an_unanswered_match_on_a_nullable_int_spells_both_kinds() {
    let out = compile_and_run(
        r#"<?php
function classify(int $n): void {
    $v = ($n > 2 ? 1 : null);
    try { match ($v) { 'abc' => 1 }; }
    catch (Throwable $e) { echo $e->getMessage(), "
"; }
}
classify(1);
classify(3);
"#,
    );
    assert_eq!(out, "Unhandled match case NULL
Unhandled match case 1
");
}

/// The throw survives STATEMENT position, where the match's value is discarded.
///
/// A match with no default was classified `Effect::PURE` for its missing default arm — the very
/// arm whose absence is what throws — so a pure expression statement was pruned whole and
/// `match (99) { 1 => "a" };` did nothing at all. php throws there, and so does a discarded
/// dynamic subject.
#[test]
fn test_an_unanswered_match_throws_from_statement_position_too() {
    let out = compile_and_run(
        r#"<?php
try { match (99) { 1 => "a" }; echo "no throw\n"; }
catch (Throwable $e) { echo $e->getMessage(), "\n"; }
function pick(): mixed { return 99; }
try { match (pick()) { "never" => 1 }; echo "no throw (dynamic)\n"; }
catch (Throwable $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "Unhandled match case 99
Unhandled match case 99
"
    );
}

/// The same throw from a match whose subject is only known at RUN time.
///
/// The label is chosen by the subject's static type wherever there is one, because a ternary
/// ladder is lowered whole and `strlen($v)` on an `int` subject is refused outright. A `mixed`
/// subject has no static answer, so it takes the run-time ladder — a different path through the
/// same wording, and the one a real program with a computed subject uses.
#[test]
fn test_an_unanswered_match_spells_a_dynamic_subject_the_same_way() {
    let out = compile_and_run(
        r#"<?php
function pick(int $which): mixed {
    return match ($which) { 0 => 99, 1 => "it's", 2 => true, 3 => null, 4 => 1.0, 5 => [1], default => new stdClass() };
}
for ($i = 0; $i <= 6; $i++) {
    try { echo match (pick($i)) { "never" => 1 }; }
    catch (Throwable $e) { echo $e->getMessage(), "\n"; }
}
"#,
    );
    assert_eq!(
        out,
        concat!(
            "Unhandled match case 99\n",
            "Unhandled match case 'it's'\n",
            "Unhandled match case true\n",
            "Unhandled match case NULL\n",
            "Unhandled match case 1.0\n",
            "Unhandled match case of type array\n",
            "Unhandled match case of type stdClass\n",
        )
    );
}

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
