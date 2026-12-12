//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of array literals, indexing, and string offsets, including literal and count, access, and access variable index.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use crate::support::*;

// --- Arrays ---

/// Compiles `[1, 2, 3]` and verifies `count()` returns the array length.
#[test]
fn test_array_literal_and_count() {
    let out = compile_and_run("<?php $a = [1, 2, 3]; echo count($a);");
    assert_eq!(out, "3");
}

/// Verifies `sizeof()` is PHP's `count()` alias, including case-insensitive and named `$mode`.
#[test]
fn test_sizeof_alias_of_count() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2, 3, 4, 5, 6];
echo sizeof($a), "|", SIZEOF($a, mode: COUNT_NORMAL), "|", \sizeof($a, COUNT_RECURSIVE);
"#,
    );
    assert_eq!(out, "6|6|6");
}

/// Compiles `[10, 20, 30]` and accesses elements at literal indices 0, 1, 2.
#[test]
fn test_array_access() {
    let out =
        compile_and_run("<?php $a = [10, 20, 30]; echo $a[0] . \" \" . $a[1] . \" \" . $a[2];");
    assert_eq!(out, "10 20 30");
}

/// Verifies array access variable index.
#[test]
fn test_array_access_variable_index() {
    let out = compile_and_run("<?php $a = [10, 20, 30]; $i = 2; echo $a[$i];");
    assert_eq!(out, "30");
}

/// Verifies string indexing returns single character.
#[test]
fn test_string_indexing_returns_single_character() {
    let out = compile_and_run(r#"<?php $s = "hello"; echo $s[1];"#);
    assert_eq!(out, "e");
}

/// Verifies string indexing out of bounds returns empty string.
#[test]
fn test_string_indexing_out_of_bounds_returns_empty_string() {
    let out = compile_and_run(r#"<?php $s = "hello"; echo "[" . $s[99] . "]";"#);
    assert_eq!(out, "[]");
}

/// Verifies string indexing negative offset counts from end.
#[test]
fn test_string_indexing_negative_offset_counts_from_end() {
    let out = compile_and_run(r#"<?php $s = "hello"; echo $s[-1];"#);
    assert_eq!(out, "o");
}

/// Verifies string indexing with variable offset.
#[test]
fn test_string_indexing_with_variable_offset() {
    let out = compile_and_run(r#"<?php $s = "hello"; $i = 3; echo $s[$i];"#);
    assert_eq!(out, "l");
}

/// Verifies string indexing accepts numeric string offsets.
#[test]
fn test_string_indexing_accepts_numeric_string_offsets() {
    let out = compile_and_run(
        r#"<?php $s = "abcd"; echo $s["0"]; echo $s["01"]; echo $s["+2"]; echo $s[" -1 "]; echo "\n"; echo isset($s["3"]) ? "y" : "n"; echo isset($s["4"]) ? "y\n" : "n\n";"#,
    );
    assert_eq!(out, "abcd\nyn\n");
}

/// Verifies string indexing empty string returns empty string.
#[test]
fn test_string_indexing_empty_string_returns_empty_string() {
    let out = compile_and_run(r#"<?php $s = ""; $i = 0; echo "[" . $s[$i] . "]";"#);
    assert_eq!(out, "[]");
}

/// Verifies string indexing negative beyond length returns empty.
#[test]
fn test_string_indexing_negative_beyond_length_returns_empty() {
    let out = compile_and_run(r#"<?php $s = "hi"; echo "[" . $s[-10] . "]";"#);
    assert_eq!(out, "[]");
}

/// Verifies string indexing exactly negative length returns first.
#[test]
fn test_string_indexing_exactly_negative_length_returns_first() {
    let out = compile_and_run(r#"<?php $s = "abc"; echo $s[-3];"#);
    assert_eq!(out, "a");
}

/// Verifies string indexing at length returns empty.
#[test]
fn test_string_indexing_at_length_returns_empty() {
    let out = compile_and_run(r#"<?php $s = "ab"; echo "[" . $s[2] . "]";"#);
    assert_eq!(out, "[]");
}

/// Verifies string indexing last valid index.
#[test]
fn test_string_indexing_last_valid_index() {
    let out = compile_and_run(r#"<?php $s = "abc"; echo $s[2];"#);
    assert_eq!(out, "c");
}

/// Verifies array assign.
#[test]
fn test_array_assign() {
    let out = compile_and_run("<?php $a = [1, 2, 3]; $a[1] = 99; echo $a[1];");
    assert_eq!(out, "99");
}

/// Verifies array compound assign.
#[test]
fn test_array_compound_assign() {
    let out = compile_and_run("<?php $a = [1, 2, 3]; $a[1] += 40; $a[2] *= 10; echo $a[1] . \"|\" . $a[2];");
    assert_eq!(out, "42|30");
}

/// Verifies array compound assign evaluates index once.
#[test]
fn test_array_compound_assign_evaluates_index_once() {
    let out = compile_and_run(
        r#"<?php
function idx() {
    echo "i";
    return 1;
}

$a = [10, 20, 30];
$a[idx()] += 5;
echo ":" . $a[1];
"#,
    );
    assert_eq!(out, "i:25");
}

/// Verifies array compound assign effectful index all operator families.
#[test]
fn test_array_compound_assign_effectful_index_all_operator_families() {
    let out = compile_and_run(
        r#"<?php
function idx() {
    echo ".";
    return 0;
}

$num = [2];
$num[idx()] **= 3;
echo ":" . $num[0];

$bits = [8];
$bits[idx()] >>= 1;
echo ":" . $bits[0];

$text = ["a"];
$text[idx()] .= "b";
echo ":" . $text[0];

$fallback = [null];
$fallback[idx()] ??= 7;
echo ":" . $fallback[0];
"#,
    );
    assert_eq!(out, ".:8.:4.:ab.:7");
}

/// Verifies array assign into empty array updates length.
#[test]
fn test_array_assign_into_empty_array_updates_length() {
    let out = compile_and_run(r#"<?php $a = []; $a[0] = 7; echo count($a) . "|" . $a[0];"#);
    assert_eq!(out, "1|7");
}

/// Verifies array push.
#[test]
fn test_array_push() {
    let out = compile_and_run("<?php $a = [1, 2]; $a[] = 3; echo count($a) . \" \" . $a[2];");
    assert_eq!(out, "3 3");
}

/// Verifies array push builtin.
#[test]
fn test_array_push_builtin() {
    let out =
        compile_and_run("<?php $a = [10]; array_push($a, 20); echo count($a) . \" \" . $a[1];");
    assert_eq!(out, "2 20");
}

/// Regression: appending strings into an empty `[]` literal past its initial capacity must
/// not corrupt the first element. An empty literal is typed `array<never>`; `array_new`
/// previously sized its slots at 8 bytes, but the first string append specializes the header
/// to 16-byte `{ptr,len}` slots in place without reallocating, overflowing the undersized
/// backing store. Growth then copied the overflowed bytes and the first element came out
/// garbled. Pushing 8 strings forces at least one grow from the initial 4-element capacity.
#[test]
fn test_empty_array_string_append_grows() {
    let out = compile_and_run(
        r#"<?php
$a = [];
for ($i = 0; $i < 8; $i++) { $a[] = "x"; }
echo implode(",", $a);
"#,
    );
    assert_eq!(out, "x,x,x,x,x,x,x,x");
}

/// Regression: same empty-array grow corruption, exercised with distinct interpolated strings
/// so a mis-sized first slot is caught by value (not just by a repeated character). Verifies
/// the first element survives the grow and every appended string round-trips.
#[test]
fn test_empty_array_interpolated_string_append_grows() {
    let out = compile_and_run(
        r#"<?php
$a = [];
for ($i = 0; $i < 10; $i++) { $a[] = "item$i"; }
echo implode("|", $a);
"#,
    );
    assert_eq!(out, "item0|item1|item2|item3|item4|item5|item6|item7|item8|item9");
}

/// Regression guard: an empty `[]` literal that first receives refcounted (object) elements must
/// also survive growth. Object slots are 8-byte pointers, so the empty `array<never>` buffer is
/// already the right size and only the string-append path needs the capacity rescale — this test
/// confirms the fix left the pointer-slot grow path untouched. Pushing 6 objects forces a grow
/// from the initial 4-element capacity.
#[test]
fn test_empty_array_object_append_grows() {
    let out = compile_and_run(
        r#"<?php
class P { public function __construct(public string $n) {} }
$a = [];
for ($i = 0; $i < 6; $i++) { $a[] = new P("p$i"); }
echo $a[0]->n . "|" . $a[5]->n . "|" . count($a);
"#,
    );
    assert_eq!(out, "p0|p5|6");
}

/// Regression for #452: pushing heterogeneous scalars (int then float) into an empty array
/// inside a loop promotes the array to mixed-element storage on iteration 1, but the earlier
/// push site was lowered against the stale pre-promotion type and wrote an unboxed scalar
/// into the mixed array on iteration 2. Reading that element then dereferenced the raw
/// scalar as a boxed cell pointer and crashed. The loop body must see the fixed-point
/// (back-edge) element type so every push site boxes correctly.
#[test]
fn test_loop_grown_mixed_array_element_read() {
    let out = compile_and_run(
        r#"<?php
$vals = [];
for ($i = 0; $i < 2; $i++) { $vals[] = 1; $vals[] = 2.0; }
echo $vals[2];
"#,
    );
    assert_eq!(out, "1");
}

/// Regression for #452: consuming every element of a loop-grown mixed array (foreach with
/// arithmetic) must see each value correctly instead of crashing on the element written by
/// the stale-typed push site.
#[test]
fn test_loop_grown_mixed_array_foreach_sum() {
    let out = compile_and_run(
        r#"<?php
$vals = [];
for ($i = 0; $i < 2; $i++) { $vals[] = 1; $vals[] = 2.0; }
$sum = 0;
foreach ($vals as $v) { $sum += intval($v); }
echo $sum;
"#,
    );
    assert_eq!(out, "6");
}

/// Regression for #452: the int + string flavour of the same loop-grown promotion. Before
/// the fix the raw int push into the mixed array happened to survive reads (the payload was
/// misread as a pointer that pointed at a valid persistent string) but corrupted values and
/// leaked; the fixed-point loop typing must produce the correct elements.
#[test]
fn test_loop_grown_mixed_array_int_string_elements() {
    let out = compile_and_run(
        r#"<?php
$vals = [];
for ($i = 0; $i < 2; $i++) { $vals[] = 1; $vals[] = "x"; }
echo $vals[0], $vals[1], $vals[2], $vals[3];
"#,
    );
    assert_eq!(out, "1x1x");
}

/// Regression for #452: float-first ordering inside the loop (the promotion happens at the
/// first site, the second site pushes the int raw) must also produce a sound mixed array.
#[test]
fn test_loop_grown_mixed_array_float_first() {
    let out = compile_and_run(
        r#"<?php
$vals = [];
for ($i = 0; $i < 2; $i++) { $vals[] = 2.0; $vals[] = 1; }
$sum = 0;
foreach ($vals as $v) { $sum += intval($v); }
echo $sum;
"#,
    );
    assert_eq!(out, "6");
}

/// Regression for #452: the widening prescan must find push sites nested inside an `if`
/// within the loop body, so a conditionally-executed heterogeneous push still fixes the
/// array's element type before the loop.
#[test]
fn test_loop_grown_mixed_array_push_under_if() {
    let out = compile_and_run(
        r#"<?php
$vals = [];
for ($i = 0; $i < 4; $i++) {
    if ($i % 2 == 0) {
        $vals[] = 1;
    } else {
        $vals[] = 2.0;
    }
}
$sum = 0;
foreach ($vals as $v) { $sum += intval($v); }
echo $sum, "|", intval($vals[2]);
"#,
    );
    assert_eq!(out, "6|1");
}

/// Regression for #452: the same loop-grown promotion through a `while` loop (the widening
/// runs on every loop kind, not just `for`).
#[test]
fn test_loop_grown_mixed_array_while_loop() {
    let out = compile_and_run(
        r#"<?php
$vals = [];
$i = 0;
while ($i < 2) {
    $vals[] = 1;
    $vals[] = 2.0;
    $i++;
}
$sum = 0;
foreach ($vals as $v) { $sum += intval($v); }
echo $sum;
"#,
    );
    assert_eq!(out, "6");
}

/// Regression for #594: reassigning an array local to a literal built from its own current
/// element (`$r = [$r[0] - 1, 0]`) inside a `for` loop. The rebuilt literal is `array<mixed>`
/// (the `$r[0] - 1` overflow-checked subtraction boxes), but a read of `$r[0]` at the top of the
/// single-pass loop body was still typed against the entry `array<int>`, so from iteration 2 on
/// it read the boxed cell as a raw int and printed heap addresses. The loop-entry widening must
/// promote `$r` to `array<mixed>` so every read uses the boxed element representation.
#[test]
fn test_loop_reassigned_self_ref_literal_decrement_for() {
    let out = compile_and_run(
        r#"<?php
$r = [3, 0];
$out = "";
for ($k = 0; $k < 6; $k++) {
    $out = $out . $r[0] . ",";
    $r = [$r[0] - 1, 0];
}
echo $out;
"#,
    );
    assert_eq!(out, "3,2,1,0,-1,-2,");
}

/// Regression for #594: the same self-referential rebind in a `while` condition. Before the fix
/// the corrupted `$r[0]` read was a heap address (always truthy), so the loop never terminated;
/// the guard here caps it at 10 to keep the test finite. With the fix the loop terminates after
/// exactly 3 iterations, matching PHP.
#[test]
fn test_loop_reassigned_self_ref_literal_while_terminates() {
    let out = compile_and_run(
        r#"<?php
$count = 0;
$r = [3, 0];
$guard = 0;
while ($r[0] && $guard < 10) {
    $count++;
    $guard++;
    $r = [$r[0] - 1, 0];
}
echo $count;
"#,
    );
    assert_eq!(out, "3");
}

/// Regression for #594: a pure self-referential swap `$r = [$r[1], $r[0]]`. Each array read is
/// typed `int|null` (the inline tagged-scalar representation), so the rebuilt literal changes
/// element shape versus the entry `array<int>` even though no arithmetic is involved. The same
/// loop-entry widening must promote `$r` so both elements read back correctly each iteration.
#[test]
fn test_loop_reassigned_self_ref_literal_swap() {
    let out = compile_and_run(
        r#"<?php
$r = [1, 2];
$out = "";
for ($k = 0; $k < 4; $k++) {
    $out = $out . $r[0] . "-" . $r[1] . ",";
    $r = [$r[1], $r[0]];
}
echo $out;
"#,
    );
    assert_eq!(out, "1-2,2-1,1-2,2-1,");
}

/// Regression for #594: the float flavour of the self-referential rebind, confirming the
/// promotion is representation-general (float element boxed into the mixed cell), not int-only.
#[test]
fn test_loop_reassigned_self_ref_literal_float() {
    let out = compile_and_run(
        r#"<?php
$r = [1.5, 0.0];
$out = "";
for ($k = 0; $k < 3; $k++) {
    $out = $out . $r[0] . ",";
    $r = [$r[0] - 1, 0.0];
}
echo $out;
"#,
    );
    assert_eq!(out, "1.5,0.5,-0.5,");
}

/// Regression guard for #594: seeding the initializer with a runtime value (`[$argc + 2, 0]`)
/// already produced correct output before the fix, because the entry array is `array<mixed>`
/// from the start. This must stay correct so the widening does not depend on a constant-literal
/// initializer.
#[test]
fn test_loop_reassigned_self_ref_literal_runtime_seeded_control() {
    let out = compile_and_run(
        r#"<?php
$r = [$argc + 2, 0];
$out = "";
for ($k = 0; $k < 6; $k++) {
    $out = $out . $r[0] . ",";
    $r = [$r[0] - 1, 0];
}
echo $out;
"#,
    );
    assert_eq!(out, "3,2,1,0,-1,-2,");
}

/// Regression guard for #594: a self-referential rebind whose element stays a raw `int`
/// (`$r = [count($r), 0]`, still `array<int>`) must NOT be widened — the entry representation is
/// unchanged, so promoting it would waste a conversion and change nothing. Verifies the widening
/// triggers on the element-representation change, not on self-reference alone.
#[test]
fn test_loop_reassigned_self_ref_same_repr_not_widened() {
    let out = compile_and_run(
        r#"<?php
$r = [3, 0];
$out = "";
for ($k = 0; $k < 3; $k++) {
    $out = $out . $r[0] . ",";
    $r = [count($r), 0];
}
echo $out;
"#,
    );
    assert_eq!(out, "3,2,2,");
}

/// Regression for #594: the promotion must not leak or double-free the previous array. The
/// widening converts the entry array in place and each rebind releases the prior array before
/// storing the new one; a `for` loop over the self-referential rebind must end with a clean heap
/// (allocations == deallocations).
#[test]
fn test_loop_reassigned_self_ref_literal_heap_clean() {
    let out = compile_and_run_with_gc_stats(
        r#"<?php
$r = [50, 0];
for ($k = 0; $k < 50; $k++) {
    $r = [$r[0] - 1, 0];
}
echo $r[0];
"#,
    );
    assert_eq!(out.stdout, "0");
    let (allocs, frees) = parse_gc_stats(&out.stderr);
    assert_eq!(allocs, frees, "expected clean heap, got: {}", out.stderr);
}

/// Regression for #607: loop storage inference must iterate when an external scalar widens
/// before feeding an array rebind. A one-shot scan sees `$v` as the entry `int` and misses that
/// checked subtraction makes it `mixed`, leaving the next iteration's `$r[0]` read raw.
#[test]
fn test_loop_reassigned_array_cascading_fixed_point() {
    let out = compile_and_run(
        r#"<?php
$r = [3, 0];
$out = "";
$v = 3;
for ($k = 0; $k < 4; $k++) {
    $out = $out . $r[0] . ",";
    $v = $v - 1;
    $r = [$v, 0];
}
echo $out;
"#,
    );
    assert_eq!(out, "3,2,1,0,");
}

/// Regression for #608: two different raw array element layouts must join to boxed `mixed`
/// storage at the loop header. Otherwise the single lowered string read interprets later raw
/// integers as `{pointer, length}` string descriptors and silently emits empty output.
#[test]
fn test_loop_reassigned_array_raw_to_raw_representation_join() {
    let out = compile_and_run(
        r#"<?php
$r = ["x", "y"];
$out = "";
for ($k = 0; $k < 3; $k++) {
    $out = $out . $r[0] . ",";
    $r = [$k, $k];
}
echo $out;
"#,
    );
    assert_eq!(out, "x,0,1,");
}

/// Verifies loop storage inference follows a non-literal RHS through another local instead of
/// relying on array-literal-only inference in EIR lowering.
#[test]
fn test_loop_reassigned_array_non_literal_rhs_fixed_point() {
    let out = compile_and_run(
        r#"<?php
$r = [3, 0];
$next = $r;
$out = "";
for ($k = 0; $k < 4; $k++) {
    $out = $out . $r[0] . ",";
    $next = [$r[0] - 1, 0];
    $r = $next;
}
echo $out;
"#,
    );
    assert_eq!(out, "3,2,1,0,");
}

/// Verifies a call-produced array rebind consumes the same checker storage contract as literals
/// and local aliases; EIR must not need to recognize the RHS expression shape independently.
#[test]
fn test_loop_reassigned_array_call_rhs_fixed_point() {
    let out = compile_and_run(
        r#"<?php
function makeRow(int $value): array {
    return [$value, $value];
}
$r = ["x", "y"];
$out = "";
for ($k = 0; $k < 3; $k++) {
    $out = $out . $r[0] . ",";
    $r = makeRow($k);
}
echo $out;
"#,
    );
    assert_eq!(out, "x,0,1,");
}

/// Verifies the checker-recorded fixed-point contract reaches function EIR lowering rather than
/// depending on main's final top-level environment.
#[test]
fn test_loop_reassigned_array_fixed_point_inside_function() {
    let out = compile_and_run(
        r#"<?php
function countdown(array $row): string {
    $out = "";
    for ($k = 0; $k < 4; $k++) {
        $out = $out . $row[0] . ",";
        $row = [$row[0] - 1, 0];
    }
    return $out;
}
echo countdown([3, 0]);
"#,
    );
    assert_eq!(out, "3,2,1,0,");
}

/// Verifies nested closure scope keys carry the checker contract into the generated closure EIR
/// function without colliding with loops at the same line/column in other function-like bodies.
#[test]
fn test_loop_reassigned_array_fixed_point_inside_closure() {
    let out = compile_and_run(
        r#"<?php
$countdown = function(array $row): string {
    $out = "";
    for ($k = 0; $k < 4; $k++) {
        $out = $out . $row[0] . ",";
        $row = [$row[0] - 1, 0];
    }
    return $out;
};
echo $countdown([3, 0]);
"#,
    );
    assert_eq!(out, "3,2,1,0,");
}

/// Verifies the fixed-point storage join covers associative-array values and materializes
/// `HashToMixed` before a raw string payload is rebound to raw integers.
#[test]
fn test_loop_reassigned_assoc_array_raw_to_raw_representation_join() {
    let out = compile_and_run_with_gc_stats(
        r#"<?php
$row = ["value" => "x"];
$out = "";
for ($k = 0; $k < 3; $k++) {
    $out = $out . $row["value"] . ",";
    $row = ["value" => $k];
}
echo $out;
"#,
    );
    assert_eq!(out.stdout, "x,0,1,");
    let (allocs, frees) = parse_gc_stats(&out.stderr);
    assert_eq!(allocs, frees, "expected clean heap, got: {}", out.stderr);
}

/// Verifies array access on function call result.
#[test]
fn test_array_access_on_function_call_result() {
    let out = compile_and_run(
        r#"<?php
function getColor() {
    return [255, 128, 0];
}
echo getColor()[1];
"#,
    );
    assert_eq!(out, "128");
}

/// Verifies foreach int.
#[test]
fn test_foreach_int() {
    let out = compile_and_run("<?php $a = [1, 2, 3]; foreach ($a as $v) { echo $v; }");
    assert_eq!(out, "123");
}

/// Verifies foreach value by reference mutates indexed array.
#[test]
fn test_foreach_value_by_reference_mutates_indexed_array() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2, 3];
foreach ($a as &$v) {
    $v *= 2;
}
foreach ($a as $x) {
    echo $x;
}
"#,
    );
    assert_eq!(out, "246");
}

/// Verifies foreach value by reference reuse value name in next loop.
#[test]
fn test_foreach_value_by_reference_reuse_value_name_in_next_loop() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2, 3];
foreach ($a as $k => &$v) {
    $v *= 2;
}
foreach ($a as $k => $v) {
    echo $k . "=" . $v . ";";
}
"#,
    );
    assert_eq!(out, "0=2;1=4;2=4;");
}

/// Verifies foreach value by reference post assignment mutates last element.
#[test]
fn test_foreach_value_by_reference_post_assignment_mutates_last_element() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2, 3];
foreach ($a as &$v) {
    $v += 10;
}
$v = 99;
foreach ($a as $x) {
    echo $x;
}
echo "|" . $v;
"#,
    );
    assert_eq!(out, "111299|99");
}

/// Verifies foreach value by reference empty loop preserves existing value.
#[test]
fn test_foreach_value_by_reference_empty_loop_preserves_existing_value() {
    let out = compile_and_run(
        r#"<?php
$v = 7;
$a = [1];
array_pop($a);
foreach ($a as &$v) {
    $v = 9;
}
echo $v;
"#,
    );
    assert_eq!(out, "7");
}

/// Verifies foreach value by reference rebinds existing reference param.
#[test]
fn test_foreach_value_by_reference_rebinds_existing_reference_param() {
    let out = compile_and_run(
        r#"<?php
function update(&$v) {
    $a = [1];
    foreach ($a as &$v) {
        $v = 2;
    }
    $v = 9;
    echo $a[0] . "|" . $v;
}

$x = 5;
update($x);
echo "|" . $x;
"#,
    );
    assert_eq!(out, "9|9|5");
}

/// Verifies foreach value by reference splits COW indexed array.
#[test]
fn test_foreach_value_by_reference_splits_cow_indexed_array() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2];
$b = $a;
foreach ($b as &$v) {
    $v *= 3;
}
foreach ($a as $x) {
    echo $x;
}
echo "|";
foreach ($b as $x) {
    echo $x;
}
"#,
    );
    assert_eq!(out, "12|36");
}

/// Verifies foreach string.
#[test]
fn test_foreach_string() {
    let out = compile_and_run(r#"<?php $a = ["a", "b", "c"]; foreach ($a as $v) { echo $v; }"#);
    assert_eq!(out, "abc");
}

/// Verifies foreach break.
#[test]
fn test_foreach_break() {
    let out = compile_and_run(
        "<?php $a = [1, 2, 3, 4, 5]; foreach ($a as $v) { if ($v == 3) { break; } echo $v; }",
    );
    assert_eq!(out, "12");
}

/// Verifies array in function.
#[test]
fn test_array_in_function() {
    let out = compile_and_run(
        r#"<?php
function sum($arr) {
    $total = 0;
    foreach ($arr as $v) {
        $total += $v;
    }
    return $total;
}
echo sum([1, 2, 3, 4, 5]);
"#,
    );
    assert_eq!(out, "15");
}

/// Verifies string array.
#[test]
fn test_string_array() {
    let out = compile_and_run(
        r#"<?php
$names = ["Alice", "Bob"];
$names[] = "Charlie";
echo count($names) . ": ";
foreach ($names as $n) { echo $n . " "; }
"#,
    );
    assert_eq!(out, "3: Alice Bob Charlie ");
}

// --- Array functions ---

/// Verifies array pop.
#[test]
fn test_array_pop() {
    let out =
        compile_and_run("<?php $a = [1, 2, 3]; $v = array_pop($a); echo $v . \" \" . count($a);");
    assert_eq!(out, "3 2");
}

/// Verifies array pop empty.
#[test]
fn test_array_pop_empty() {
    let out = compile_and_run("<?php $a = [1]; array_pop($a); echo array_pop($a);");
    assert_eq!(out, "");
}

/// Verifies in array found.
#[test]
fn test_in_array_found() {
    let out = compile_and_run("<?php $a = [10, 20, 30]; echo in_array(20, $a);");
    assert_eq!(out, "1");
}

/// Verifies in array not found. `in_array` returns bool, so `echo false` is the empty
/// string (not "0").
#[test]
fn test_in_array_not_found() {
    let out = compile_and_run("<?php $a = [10, 20, 30]; echo in_array(99, $a);");
    assert_eq!(out, "");
}

/// Verifies in array string found.
#[test]
fn test_in_array_string_found() {
    let out = compile_and_run(r#"<?php $a = ["a", "b", "c"]; echo in_array("b", $a);"#);
    assert_eq!(out, "1");
}

/// Verifies in array string not found. A false result echoes as the empty string.
#[test]
fn test_in_array_string_not_found() {
    let out = compile_and_run(r#"<?php $a = ["a", "b", "c"]; echo in_array("x", $a);"#);
    assert_eq!(out, "");
}

/// Verifies `in_array` returns a real `bool` (var_dump shows bool, not int), matching PHP.
/// Regression: previously typed `int`, so `var_dump` printed `int(1)`/`int(0)` and a false
/// result echoed as "0" instead of "".
#[test]
fn test_in_array_returns_bool() {
    let out = compile_and_run(
        r#"<?php
$a = [10, 20, 30];
var_dump(in_array(20, $a));
var_dump(in_array(99, $a));
var_dump(in_array(99, $a) === false);
"#,
    );
    assert_eq!(out, "bool(true)\nbool(false)\nbool(true)\n");
}

/// Verifies sort.
#[test]
fn test_sort() {
    let out =
        compile_and_run(r#"<?php $a = [5, 3, 1, 4, 2]; sort($a); foreach ($a as $v) { echo $v; }"#);
    assert_eq!(out, "12345");
}

/// Verifies rsort.
#[test]
fn test_rsort() {
    let out =
        compile_and_run(r#"<?php $a = [1, 3, 2]; rsort($a); foreach ($a as $v) { echo $v; }"#);
    assert_eq!(out, "321");
}

/// Verifies `sort()` orders an array of boxed `Mixed` elements the way php does.
///
/// This used to be a COMPILE error — `unsupported EIR backend feature: sort indexed-array element
/// PHP type Mixed` — on php that runs. The shape is ordinary: any loop appending a `string|false`
/// builtin result types the array as `array<Mixed>`.
///
/// The values are heterogeneous on purpose. An array typed Mixed whose values all happened to be
/// strings would come out ordered under a comparator that never looked past the first word, so
/// such a test would pass without the ordering being right.
#[test]
fn test_sort_orders_mixed_elements_like_php() {
    let out = compile_and_run(
        r#"<?php
$a = [];
$a[] = 10; $a[] = "banana"; $a[] = 2; $a[] = "apple"; $a[] = true; $a[] = null;
$b = $a;
sort($a);
echo json_encode($a), "\n";
rsort($b);
echo json_encode($b), "\n";
"#,
    );
    // php's ordering here is not the intuitive one — `true` sorts LAST ascending and `null`
    // last descending, because a bool operand converts both sides to bool before comparing.
    // Measured on `php -n` 8.5.6 rather than reasoned about.
    assert_eq!(
        out,
        "[null,2,10,\"apple\",\"banana\",true]\n[\"banana\",\"apple\",10,2,true,null]\n"
    );
}

/// Verifies a `Mixed` sort follows php's numeric-string ordering, not a byte ordering.
///
/// `"9"` sorts after `"100"` under a plain string comparison and before it under php's, which
/// compares two numeric strings as numbers. The comparator is `__rt_php_compare`, the same one
/// `<=>` uses, so this is the property that says the sort did not shortcut to `strcmp`.
#[test]
fn test_sort_mixed_uses_phps_numeric_string_ordering() {
    let out = compile_and_run(
        r#"<?php
$a = [];
$a[] = "10"; $a[] = "9"; $a[] = "100"; $a[] = 20;
sort($a);
echo json_encode($a), "\n";
"#,
    );
    assert_eq!(out, "[\"9\",\"10\",20,\"100\"]\n");
}

/// Verifies the shape that first reported this: a `readdir()` loop, sorted.
///
/// `readdir()` answers `string|false`, so the accumulator is typed `array<Mixed>` and `sort()`
/// refused to compile at all. The listing is what php answers, `.` and `..` included.
#[test]
fn test_sort_mixed_from_a_readdir_loop() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
mkdir("sd");
file_put_contents("sd/b.txt", "");
file_put_contents("sd/a.txt", "");
$h = opendir("sd");
$seen = [];
while (($e = readdir($h)) !== false) { $seen[] = $e; }
closedir($h);
sort($seen);
echo implode(",", $seen);
unlink("sd/a.txt");
unlink("sd/b.txt");
rmdir("sd");
"#,
    );
    assert_eq!(out, ".,..,a.txt,b.txt");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Verifies `array_filter()` preserves php's keys instead of renumbering the survivors.
///
/// `array_filter([0,1,2])` answered `[0=>1, 1=>2]` where php answers `[1=>1, 2=>2]` — a silent
/// wrong answer in every callback form, including no callback at all. The keys were wrong AS
/// KEYS, not merely in the rendering, which is what `isset` and `array_keys` pin here:
/// `json_encode` shows a list whenever the survivors happen to occupy 0..n-1, so an encoded
/// comparison alone would have passed on half the cases while still being wrong.
#[test]
fn test_array_filter_preserves_php_keys() {
    let out = compile_and_run(
        r#"<?php
$first = array_filter([0, 1, 2], fn($v) => (bool) $v);
echo implode(",", array_keys($first)), "|", count($first), "|",
     var_export(isset($first[0]), true), "\n";
foreach ($first as $k => $v) { echo "$k=$v,"; }
echo "\n";

// A survivor set that happens to start at zero still reads as a list, exactly as php's does.
echo json_encode(array_filter([1, 2, 0], fn($v) => (bool) $v)), "\n";
echo json_encode(array_filter([1, 0, 3], fn($v) => (bool) $v)), "\n";
echo json_encode(array_filter([1, 2, 3], fn($v) => true)), "\n";
echo json_encode(array_filter([0, 0], fn($v) => (bool) $v)), "\n";
echo json_encode(array_filter([0, 1, 2, 0, 3])), "\n";
"#,
    );
    assert_eq!(
        out,
        "1,2|2|false\n\
         1=1,2=2,\n\
         [1,2]\n\
         {\"0\":1,\"2\":3}\n\
         [1,2,3]\n\
         []\n\
         {\"1\":1,\"2\":2,\"4\":3}\n"
    );
}

/// Verifies `array_filter()` accepts an associative source, and keeps its keys.
///
/// It used to refuse one outright: `array_filter() first argument must be array`, a compile error
/// on php that runs. All three modes are exercised because each hands the callback a different
/// argument shape, and a hash key may be an integer or a string in any of them.
#[test]
fn test_array_filter_accepts_an_associative_source() {
    let out = compile_and_run(
        r#"<?php
echo json_encode(array_filter(["a" => 1, "b" => 0, "c" => 2])), "\n";
echo json_encode(array_filter(["a" => 1, "b" => 0], fn($v) => (bool) $v)), "\n";
echo json_encode(array_filter([1, 2, 3], fn($k) => $k > 0, ARRAY_FILTER_USE_KEY)), "\n";
echo json_encode(array_filter([1, 2, 3], fn($v, $k) => $k > 0, ARRAY_FILTER_USE_BOTH)), "\n";
echo json_encode(array_filter([0 => "a", "x" => "", 5 => "b"])), "\n";
"#,
    );
    assert_eq!(
        out,
        "{\"a\":1,\"c\":2}\n\
         {\"a\":1}\n\
         {\"1\":2,\"2\":3}\n\
         {\"1\":2,\"2\":3}\n\
         {\"0\":\"a\",\"5\":\"b\"}\n"
    );
}

/// Verifies `sort()` and `rsort()` over elements whose type is only known at run
/// time, which used to be a compile error.
///
/// `json_decode()` hands back values the checker can only call `mixed`, so each
/// appended element is a boxed cell rather than a typed slot, and the sort had no
/// helper for that: it refused with "sort indexed-array element PHP type Mixed".
///
/// The ordering comes from `__rt_php_compare`, the same table `<` and `<=>` use,
/// which is why the numbers sort NUMERICALLY — `10` after `3`, not between `1`
/// and `2` as a string sort would put it. That distinction is the reason not to
/// route these to the existing string sorter.
///
/// The mixed int-and-numeric-string case is asserted because PHP 8 changed how
/// those compare, and it is the case a hand-rolled comparator gets wrong.
#[test]
fn sort_orders_runtime_typed_elements_the_way_php_does() {
    let numbers = compile_and_run(
        r#"<?php
$m = json_decode("[3,1,2,10]");
$a = [];
foreach ($m as $v) { $a[] = $v; }
sort($a);
foreach ($a as $v) { echo $v, ","; }
rsort($a);
foreach ($a as $v) { echo $v, ","; }
"#,
    );
    assert_eq!(numbers, "1,2,3,10,10,3,2,1,");

    let strings = compile_and_run(
        r#"<?php
$m = json_decode('["pear","apple","fig"]');
$a = [];
foreach ($m as $v) { $a[] = $v; }
sort($a);
foreach ($a as $v) { echo $v, ","; }
"#,
    );
    assert_eq!(strings, "apple,fig,pear,");

    // An int beside a numeric string: PHP compares them numerically.
    let mixed = compile_and_run(
        r#"<?php
$m = json_decode('[10,"9",2]');
$a = [];
foreach ($m as $v) { $a[] = $v; }
sort($a);
foreach ($a as $v) { echo var_export($v, true), ","; }
"#,
    );
    assert_eq!(mixed, "2,'9',10,");
}

/// Verifies Mixed sorting rejects nested arrays instead of silently treating them as equal.
///
/// `__rt_php_compare` currently implements full PHP ordering only for scalars and
/// null. The sort guard must inspect the whole array before mutation so even a
/// single unsupported value produces an explicit runtime diagnostic.
#[test]
fn sort_rejects_runtime_typed_non_scalar_elements() {
    let error = compile_and_run_expect_failure(
        r#"<?php
$decoded = json_decode("[[2],[1],[]]", true);
$values = [];
foreach ($decoded as $value) {
    $values[] = $value;
}
sort($values);
"#,
    );
    assert!(
        error.contains("sorting Mixed arrays containing non-scalar values is not supported"),
        "unexpected runtime diagnostic: {error}"
    );
}

/// Verifies array keys.
#[test]
fn test_array_keys() {
    let out = compile_and_run(
        r#"<?php $a = [10, 20, 30]; $k = array_keys($a); foreach ($k as $v) { echo $v; }"#,
    );
    assert_eq!(out, "012");
}

/// `array_keys()` accepts a union such as `array|false` and defers the false arm to PHP's
/// runtime TypeError, instead of rejecting the call at compile time.
#[test]
fn test_array_keys_accepts_an_array_or_false_union() {
    let out = compile_and_run(
        r#"<?php
function maybe_array(bool $ok): array|false {
    return $ok ? ["a" => 1, "b" => 2] : false;
}
echo implode(",", array_keys(maybe_array(true))), "\n";
try {
    array_keys(maybe_array(false));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "a,b\narray_keys(): Argument #1 ($array) must be of type array, false given\n"
    );
}

/// Verifies isset.
#[test]
fn test_isset() {
    let out = compile_and_run("<?php $x = 42; echo isset($x);");
    assert_eq!(out, "1");
}

/// Verifies isset multiple arguments requires all non null.
#[test]
fn test_isset_multiple_arguments_requires_all_non_null() {
    let out = compile_and_run(
        r#"<?php
$a = 1;
$b = null;
echo isset($a, $b) ? "yes\n" : "no\n";
"#,
    );
    assert_eq!(out, "no\n");
}

/// Verifies isset multiple arguments short circuits.
#[test]
fn test_isset_multiple_arguments_short_circuits() {
    let out = compile_and_run(
        r#"<?php
function mark(): int {
    echo "bad";
    return 0;
}
$a = null;
$items = [1];
echo isset($a, $items[mark()]) ? "yes" : "no";
"#,
    );
    assert_eq!(out, "no");
}

/// Verifies isset array element empty string and missing key.
#[test]
fn test_isset_array_element_empty_string_and_missing_key() {
    let out = compile_and_run(
        r#"<?php
$items = [""];
echo isset($items[0]);
echo isset($items[1]);
$mixed = [null, 0];
echo isset($mixed[0]);
echo isset($mixed[1]);
$map = ["name" => ""];
echo isset($map["name"]);
echo isset($map["missing"]);
"#,
    );
    // `isset` is a bool: echoing `false` yields "" (not "0"), matching PHP.
    // Set/false sequence T,F,F,T,T,F renders as "1","","","1","1","" = "111".
    assert_eq!(out, "111");
}

/// Verifies unset multiple variables.
#[test]
fn test_unset_multiple_variables() {
    let out = compile_and_run(
        r#"<?php
$a = 1;
$b = 2;
unset($a, $b);
echo isset($a) ? "a\n" : "na\n";
echo isset($b) ? "b\n" : "nb\n";
"#,
    );
    assert_eq!(out, "na\nnb\n");
}

/// Verifies `unset($hash[$key])` removes a string-keyed associative-array entry, leaving the
/// remaining entries, their iteration order, and `count()`/`isset()` consistent with PHP.
#[test]
fn test_unset_assoc_string_key() {
    let out = compile_and_run(
        r#"<?php
$m = ['a' => 1, 'b' => 2, 'c' => 3];
unset($m['b']);
echo count($m), "\n";
foreach ($m as $k => $v) { echo "$k=$v\n"; }
echo isset($m['b']) ? "has-b\n" : "no-b\n";
echo isset($m['a']) ? "has-a\n" : "no-a\n";
"#,
    );
    assert_eq!(out, "2\na=1\nc=3\nno-b\nhas-a\n");
}

/// Verifies a removed entry leaves a tombstone that keeps probe chains intact: after removing
/// a key, later inserts still resolve, and re-adding the removed key appends it at the end in
/// PHP insertion order.
#[test]
fn test_unset_assoc_then_reinsert_preserves_order() {
    let out = compile_and_run(
        r#"<?php
$m = ['a' => 1, 'b' => 2, 'c' => 3];
unset($m['a']);
$m['d'] = 4;
$m['a'] = 99;
foreach ($m as $k => $v) { echo "$k=$v "; }
echo "\n", count($m), "\n";
echo $m['c'], "\n";
"#,
    );
    assert_eq!(out, "b=2 c=3 d=4 a=99 \n4\n3\n");
}

/// Verifies `unset()` on an integer-keyed associative array removes the matching entry.
#[test]
fn test_unset_assoc_int_key() {
    let out = compile_and_run(
        r#"<?php
$m = [0 => 'x', 1 => 'y', 2 => 'z'];
unset($m[1]);
foreach ($m as $k => $v) { echo "$k=$v "; }
echo "\n", count($m), "\n";
"#,
    );
    assert_eq!(out, "0=x 2=z \n2\n");
}

/// Verifies copy-on-write: removing a key from a copy of an associative array does not mutate
/// the shared original.
#[test]
fn test_unset_assoc_copy_on_write() {
    let out = compile_and_run(
        r#"<?php
$a = ['x' => 1, 'y' => 2, 'z' => 3];
$b = $a;
unset($b['x']);
echo "a:"; foreach ($a as $k => $v) { echo " $k=$v"; }
echo "\nb:"; foreach ($b as $k => $v) { echo " $k=$v"; }
echo "\n";
"#,
    );
    assert_eq!(out, "a: x=1 y=2 z=3\nb: y=2 z=3\n");
}

/// Verifies removing entries that own heap payloads (a string and a nested array) releases them
/// without corrupting the surviving entries.
#[test]
fn test_unset_assoc_releases_heap_values() {
    let out = compile_and_run(
        r#"<?php
$m = ['s' => 'hello world', 'arr' => [1, 2, 3], 'n' => 5];
unset($m['s']);
unset($m['arr']);
foreach ($m as $k => $v) { echo "$k=$v "; }
echo "\n", count($m), "\n";
"#,
    );
    assert_eq!(out, "n=5 \n1\n");
}

/// Verifies repeatedly setting and unsetting an associative-array key in a bounded heap does not
/// leak storage (the loop would exhaust the heap if the removed values were not released).
#[test]
fn test_unset_assoc_no_leak_under_churn() {
    let out = compile_and_run(
        r#"<?php
$m = [];
for ($i = 0; $i < 5000; $i++) {
    $m['key'] = "value-" . $i;
    unset($m['key']);
}
echo count($m), "\n";
echo "done\n";
"#,
    );
    assert_eq!(out, "0\ndone\n");
}

/// Verifies unsetting a key that is absent from an associative array is a no-op.
#[test]
fn test_unset_assoc_missing_key_is_noop() {
    let out = compile_and_run(
        r#"<?php
$m = ['a' => 1, 'b' => 2];
unset($m['zzz']);
echo count($m), "\n";
foreach ($m as $k => $v) { echo "$k=$v "; }
echo "\n";
"#,
    );
    assert_eq!(out, "2\na=1 b=2 \n");
}

/// Verifies `unset($arr[$key])` on a packed indexed array removes the element without renumbering
/// the survivors: PHP keeps the original keys (a hole), so the array becomes sparse/associative.
#[test]
fn test_unset_indexed_creates_hole() {
    let out = compile_and_run(
        r#"<?php
$arr = [1, 2, 3];
unset($arr[1]);
foreach ($arr as $k => $v) { echo "$k=$v "; }
echo "\n", count($arr), "\n";
echo isset($arr[1]) ? "has1\n" : "no1\n";
echo isset($arr[2]) ? "has2\n" : "no2\n";
"#,
    );
    assert_eq!(out, "0=1 2=3 \n2\nno1\nhas2\n");
}

/// Verifies that appending after an indexed unset continues at `max_key + 1`, matching PHP.
#[test]
fn test_unset_indexed_then_append_continues_max_key() {
    let out = compile_and_run(
        r#"<?php
$arr = [1, 2, 3];
unset($arr[1]);
$arr[] = 9;
foreach ($arr as $k => $v) { echo "$k=$v "; }
echo "\n";
"#,
    );
    assert_eq!(out, "0=1 2=3 3=9 \n");
}

/// Verifies indexed-array element unset inside a function local (the array is converted to a hash
/// at the unset site).
#[test]
fn test_unset_indexed_in_function_local() {
    let out = compile_and_run(
        r#"<?php
function dump(): void {
    $arr = [10, 20, 30, 40];
    unset($arr[1]);
    foreach ($arr as $k => $v) { echo "$k=$v "; }
    echo "\n";
}
dump();
"#,
    );
    assert_eq!(out, "0=10 2=30 3=40 \n");
}

/// Verifies indexed-array element unset on a by-value array parameter.
#[test]
fn test_unset_indexed_by_value_param() {
    let out = compile_and_run(
        r#"<?php
function strip(array $a): int {
    unset($a[1]);
    return count($a);
}
echo strip([1, 2, 3]), "\n";
"#,
    );
    assert_eq!(out, "2\n");
}

/// Verifies copy-on-write for the indexed-unset conversion path: removing an element from a copy
/// does not mutate the shared original packed array.
#[test]
fn test_unset_indexed_copy_on_write() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2, 3, 4];
$b = $a;
unset($b[1]);
echo "a:"; foreach ($a as $k => $v) { echo " $k=$v"; }
echo "\nb:"; foreach ($b as $k => $v) { echo " $k=$v"; }
echo "\n";
"#,
    );
    assert_eq!(out, "a: 0=1 1=2 2=3 3=4\nb: 0=1 2=3 3=4\n");
}

/// Verifies unsetting an element of an empty array is a no-op (the array stays empty and can still
/// be appended to afterwards).
#[test]
fn test_unset_indexed_empty_array_noop() {
    let out = compile_and_run(
        r#"<?php
$arr = [];
unset($arr[0]);
echo count($arr), "\n";
$arr[] = 5;
echo $arr[0], "\n";
"#,
    );
    assert_eq!(out, "0\n5\n");
}

/// Verifies isset string offset respects bounds.
#[test]
fn test_isset_string_offset_respects_bounds() {
    let out = compile_and_run(
        r#"<?php
$s = "abc";
echo isset($s[0]) ? "y\n" : "n\n";
echo isset($s[3]) ? "y\n" : "n\n";
echo isset($s[-1]) ? "y\n" : "n\n";
echo isset($s[-4]) ? "y\n" : "n\n";
"#,
    );
    assert_eq!(out, "y\nn\ny\nn\n");
}

/// Verifies isset array offset respects bounds for non scalar elements.
#[test]
fn test_isset_array_offset_respects_bounds_for_non_scalar_elements() {
    let out = compile_and_run(
        r#"<?php
$a = ["x"];
echo isset($a[0]) ? "y\n" : "n\n";
echo isset($a[1]) ? "y\n" : "n\n";
"#,
    );
    assert_eq!(out, "y\nn\n");
}

/// Verifies isset null variable is false.
#[test]
fn test_isset_null_variable_is_false() {
    // `isset` is a bool: `isset($x)` on null is `false`, which echoes as "" (not
    // "0") in PHP; `isset($y)` on 0 is `true`, echoing "1". So the result is "1".
    let out = compile_and_run("<?php $x = null; $y = 0; echo isset($x); echo isset($y);");
    assert_eq!(out, "1");
}

/// Verifies array values.
#[test]
fn test_array_values() {
    let out = compile_and_run(
        r#"<?php $a = [10, 20, 30]; $v = array_values($a); foreach ($v as $x) { echo $x; }"#,
    );
    assert_eq!(out, "102030");
}

/// Verifies die.
#[test]
fn test_die() {
    let out = compile_and_run("<?php echo \"before\"; die(); echo \"after\";");
    assert_eq!(out, "before");
}

/// `die("message")` prints the message and exits with status zero, like PHP.
#[test]
fn test_die_string_prints_message_and_exits_zero() {
    let output = compile_and_run_capture("<?php echo \"before\"; die(\"failed: reason\"); echo \"after\";");
    assert_eq!(output.stdout, "beforefailed: reason");
    assert!(output.success, "string die must exit successfully");
}

/// Weak scalar statuses follow PHP's bool/float/null coercion rules.
#[test]
fn test_exit_weak_scalar_statuses() {
    assert!(!compile_and_run_capture("<?php exit(true);").success, "true exits 1");
    assert!(compile_and_run_capture("<?php exit(false);").success, "false exits 0");
    let null = compile_and_run_capture("<?php exit(null);");
    assert!(null.success, "null exits 0");
    assert!(
        null.stderr.contains(
            "Deprecated: exit(): Passing null to parameter #1 ($status) of type string|int is deprecated"
        ),
        "null status keeps PHP's deprecation: {}",
        null.stderr
    );
    let fractional = compile_and_run_capture("<?php exit(1.5);");
    assert!(!fractional.success, "float truncates to 1");
    assert!(
        fractional
            .stderr
            .contains("Deprecated: Implicit conversion from float 1.5 to int loses precision"),
        "fractional status keeps PHP's precision deprecation: {}",
        fractional.stderr
    );
    let integral = compile_and_run_capture("<?php exit(1.0);");
    assert!(!integral.success, "integral float still selects its integer status");
    assert!(
        !integral.stderr.contains("Deprecated"),
        "an exact integral float stays silent: {}",
        integral.stderr
    );
}

/// A boxed `mixed` status dispatches on its runtime tag like PHP's weak coercion.
#[test]
fn test_exit_mixed_scalar_statuses() {
    let integer = compile_and_run_capture(
        r#"<?php
function stop(mixed $status): never { exit($status); }
stop(3);
"#,
    );
    assert_eq!(integer.status.code(), Some(3), "a boxed integer selects the exit code");

    let string = compile_and_run_capture(
        r#"<?php
function stop(mixed $status): never { exit($status); }
stop("bye");
"#,
    );
    assert_eq!(string.stdout, "bye");
    assert!(string.success);

    let null = compile_and_run_capture(
        r#"<?php
function stop(mixed $status): never { exit($status); }
stop(null);
"#,
    );
    assert!(null.success);
    assert!(
        null.stderr.contains("Passing null to parameter #1 ($status) of type string|int is deprecated"),
        "a boxed null keeps PHP's deprecation: {}",
        null.stderr
    );

    let fractional = compile_and_run_capture(
        r#"<?php
function stop(mixed $status): never { exit($status); }
stop(1.5);
"#,
    );
    assert_eq!(fractional.status.code(), Some(1), "a boxed float truncates to its integer status");
    assert!(
        fractional.stderr.contains("Implicit conversion from float 1.5 to int loses precision"),
        "a boxed fractional status keeps PHP's precision deprecation: {}",
        fractional.stderr
    );

    // The everyday shape: a heterogeneous hash element reaches exit() as a boxed Mixed cell.
    let hash_integer = compile_and_run_capture(
        r#"<?php
$values = ["code" => 3, "label" => "x"];
exit($values["code"]);
"#,
    );
    assert_eq!(hash_integer.status.code(), Some(3), "a boxed hash integer selects the exit code");

    let hash_string = compile_and_run_capture(
        r#"<?php
$values = ["code" => 3, "label" => "bye"];
exit($values["label"]);
"#,
    );
    assert_eq!(hash_string.stdout, "bye");
    assert!(hash_string.success);
}

/// A boxed non-scalar status raises PHP's catchable `TypeError` instead of terminating.
#[test]
fn test_exit_mixed_non_scalar_statuses_raise_type_error() {
    let out = compile_and_run_capture(
        r#"<?php
function stop(mixed $status): never { exit($status); }
try { stop([1, 2]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { stop(new stdClass()); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
echo "done";
"#,
    );
    assert_eq!(
        out.stdout,
        "exit(): Argument #1 ($status) must be of type string|int, array given\n\
exit(): Argument #1 ($status) must be of type string|int, stdClass given\n\
done"
    );
}

/// A call through a runtime callable keeps its boxed result inside an array literal. The
/// literal typer used to stamp such an element as `int`, casting (and releasing) the returned
/// string or array; both associative and indexed literals must preserve it.
#[test]
fn test_array_literal_keeps_runtime_callable_results() {
    let out = compile_and_run(
        r#"<?php
$string = fn() => "hello";
$array = fn() => ["x" => 1];
$filtered = fn() => filter_var("üso@example.com", FILTER_VALIDATE_EMAIL, FILTER_FLAG_EMAIL_UNICODE);
$assoc = ["s" => $string(), "a" => $array(), "f" => $filtered()];
$list = [$string(), $array(), $filtered()];
echo $assoc["s"], "|", $assoc["a"]["x"], "|", $assoc["f"], "
";
echo $list[0], "|", $list[1]["x"], "|", $list[2];
"#,
    );
    assert_eq!(out, "hello|1|üso@example.com
hello|1|üso@example.com");
}

/// Weak mode converts a stringable object through `__toString()` and exits successfully.
#[test]
fn test_exit_weak_stringable_object_prints_and_exits_zero() {
    let output = compile_and_run_capture(
        r#"<?php
function stop(mixed $status): never { exit($status); }
stop(new class { public function __toString(): string { return "bye"; } });
"#,
    );
    assert_eq!(output.stdout, "bye");
    assert!(output.success, "a stringable exit status must exit successfully");
}

/// A statically typed stringable object is converted in weak mode, exactly like a boxed one.
#[test]
fn test_exit_statically_typed_stringable_object_prints_and_exits_zero() {
    let output = compile_and_run_capture(
        r#"<?php
class ExitGreeter { public function __toString(): string { return "bye"; } }
exit(new ExitGreeter());
"#,
    );
    assert_eq!(output.stdout, "bye");
    assert!(output.success, "a stringable exit status must exit successfully");
}

/// A strict call site rejects a statically typed object before trying `__toString()`.
#[test]
fn test_exit_strict_statically_typed_object_raises_type_error() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
class ExitGreeter { public function __toString(): string { return "bye"; } }
try { exit(new ExitGreeter()); } catch (TypeError $e) { echo $e->getMessage(); }
"#,
    );
    assert_eq!(out, "exit(): Argument #1 ($status) must be of type string|int, ExitGreeter given");
}

/// An array status is PHP's catchable `TypeError`, not a compile-time rejection.
#[test]
fn test_exit_array_raises_type_error() {
    let out = compile_and_run(
        r#"<?php
try { exit([]); } catch (TypeError $e) { echo $e->getMessage(); }
"#,
    );
    assert_eq!(out, "exit(): Argument #1 ($status) must be of type string|int, array given");
}

/// A strict call site rejects a boxed status tag that is not `string|int`.
#[test]
fn test_exit_strict_mixed_statuses_raise_type_error() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
function stop(mixed $status): never { exit($status); }
try { stop(1.5); } catch (TypeError $e) { echo "float: ", $e->getMessage(), "\n"; }
try { stop(true); } catch (TypeError $e) { echo "true: ", $e->getMessage(), "\n"; }
try { stop(false); } catch (TypeError $e) { echo "false: ", $e->getMessage(), "\n"; }
try { stop(null); } catch (TypeError $e) { echo "null: ", $e->getMessage(), "\n"; }
stop("bye");
"#,
    );
    assert_eq!(
        out,
        "float: exit(): Argument #1 ($status) must be of type string|int, float given\n\
true: exit(): Argument #1 ($status) must be of type string|int, true given\n\
false: exit(): Argument #1 ($status) must be of type string|int, false given\n\
null: exit(): Argument #1 ($status) must be of type string|int, null given\n\
bye"
    );
}

/// A strict nullable integer status rejects `null` at the call rather than deprecating it.
#[test]
fn test_exit_strict_nullable_int_status_raises_type_error() {
    let out = compile_and_run_capture(
        r#"<?php
declare(strict_types=1);
function stop(?int $status): never { exit($status); }
try { stop(null); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
stop(4);
"#,
    );
    assert_eq!(
        out.stdout,
        "exit(): Argument #1 ($status) must be of type string|int, null given\n"
    );
    assert_eq!(out.status.code(), Some(4));
}

/// A nullable integer status is a tagged scalar: null deprecates, an integer selects the code.
#[test]
fn test_exit_nullable_int_status() {
    let integer = compile_and_run_capture(
        r#"<?php
function stop(?int $status): never { exit($status); }
stop(4);
"#,
    );
    assert_eq!(integer.status.code(), Some(4));

    let null = compile_and_run_capture(
        r#"<?php
function stop(?int $status): never { exit($status); }
stop(null);
"#,
    );
    assert!(null.success);
    assert!(
        null.stderr.contains("Passing null to parameter #1 ($status) of type string|int is deprecated"),
        "a nullable integer null keeps PHP's deprecation: {}",
        null.stderr
    );
}

/// Out-of-range and non-finite float statuses print their PHP string spelling instead of
/// coercing, matching the weak-mode `string|int` coercion PHP applies.
#[test]
fn test_exit_weak_float_statuses_print_as_strings() {
    for (source, expected) in [
        ("<?php exit(1e300);", "1.0E+300"),
        ("<?php exit(-1e300);", "-1.0E+300"),
        ("<?php exit(INF);", "INF"),
        ("<?php exit(-INF);", "-INF"),
    ] {
        let output = compile_and_run_capture(source);
        assert_eq!(output.stdout, expected, "{source}");
        assert!(output.success, "{source} exits 0 through the string path");
    }
    let nan = compile_and_run_capture("<?php exit(NAN);");
    assert_eq!(nan.stdout, "NAN");
    assert!(nan.success);
    assert!(
        nan.stderr.contains("Warning: unexpected NAN value was coerced to string"),
        "NaN keeps PHP's coercion warning: {}",
        nan.stderr
    );
}

/// Strict `exit()` enforces `string|int`: weak-only scalar statuses raise a catchable TypeError.
#[test]
fn test_exit_strict_scalar_statuses_raise_type_error() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
try { exit(true); } catch (TypeError $e) { echo "true: ", $e->getMessage(), "\n"; }
try { exit(false); } catch (TypeError $e) { echo "false: ", $e->getMessage(), "\n"; }
try { exit(1.5); } catch (TypeError $e) { echo "float: ", $e->getMessage(), "\n"; }
try { exit(null); } catch (TypeError $e) { echo "null: ", $e->getMessage(), "\n"; }
$flag = $argc > 0;
try { exit($flag); } catch (TypeError $e) { echo "var: ", $e->getMessage(), "\n"; }
$other = $argc > 1;
try { exit($other); } catch (TypeError $e) { echo "var-false: ", $e->getMessage(), "\n"; }
echo "done";
"#,
    );
    assert_eq!(
        out,
        "true: exit(): Argument #1 ($status) must be of type string|int, true given\n\
false: exit(): Argument #1 ($status) must be of type string|int, false given\n\
float: exit(): Argument #1 ($status) must be of type string|int, float given\n\
null: exit(): Argument #1 ($status) must be of type string|int, null given\n\
var: exit(): Argument #1 ($status) must be of type string|int, true given\n\
var-false: exit(): Argument #1 ($status) must be of type string|int, false given\n\
done"
    );
}

/// `exit("message")` flushes active output buffers before terminating.
#[test]
fn test_exit_string_flushes_output_buffers() {
    let output = compile_and_run_capture(
        "<?php ob_start(); echo \"buffered\"; exit(\" done\");",
    );
    assert_eq!(output.stdout, "buffered done");
    assert!(output.success, "string exit must exit successfully");
}

// --- Nested control flow ---

/// Verifies nested if.
#[test]
fn test_nested_if() {
    let out = compile_and_run(
        "<?php $x = 5; if ($x > 0) { if ($x > 3) { echo \"big\"; } else { echo \"small\"; } }",
    );
    assert_eq!(out, "big");
}

/// Verifies nested loops.
#[test]
fn test_nested_loops() {
    let out = compile_and_run(
        "<?php for ($i = 0; $i < 3; $i++) { for ($j = 0; $j < 2; $j++) { echo $i . $j . \" \"; } }",
    );
    assert_eq!(out, "00 01 10 11 20 21 ");
}

/// Verifies for continue.
#[test]
fn test_for_continue() {
    let out =
        compile_and_run("<?php for ($i = 0; $i < 5; $i++) { if ($i == 2) { continue; } echo $i; }");
    assert_eq!(out, "0134");
}

/// Verifies while with function.
#[test]
fn test_while_with_function() {
    let out = compile_and_run(
        r#"<?php
function sum_to($n) {
    $s = 0;
    $i = 1;
    while ($i <= $n) {
        $s = $s + $i;
        $i++;
    }
    return $s;
}
echo sum_to(10);
"#,
    );
    assert_eq!(out, "55");
}

/// Verifies function with if return.
#[test]
fn test_function_with_if_return() {
    let out = compile_and_run(
        r#"<?php
function abs_val($x) {
    if ($x < 0) {
        return -$x;
    }
    return $x;
}
echo abs_val(-5) . " " . abs_val(3);
"#,
    );
    assert_eq!(out, "5 3");
}

/// Verifies function calling function.
#[test]
fn test_function_calling_function() {
    let out = compile_and_run(
        r#"<?php
function square($x) { return $x * $x; }
function sum_of_squares($a, $b) { return square($a) + square($b); }
echo sum_of_squares(3, 4);
"#,
    );
    assert_eq!(out, "25");
}

/// Verifies multiple elseif.
#[test]
fn test_multiple_elseif() {
    let out = compile_and_run(
        r#"<?php
$x = 4;
if ($x == 1) { echo "one"; }
elseif ($x == 2) { echo "two"; }
elseif ($x == 3) { echo "three"; }
elseif ($x == 4) { echo "four"; }
else { echo "other"; }
"#,
    );
    assert_eq!(out, "four");
}

/// Verifies an `elseif` branch's ASSIGNMENT survives when the first condition folds to false.
///
/// The constant propagator selected the else environment for a statically false condition,
/// which is only right when nothing sits between it and the else. With `elseif` clauses in
/// between, the branch that actually runs had its assignments discarded: the store was still
/// emitted, and the later READ had already been rewritten to the pre-`if` constant. So
/// `$r` printed `?`, and with no `else` at all nothing appeared to have run.
///
/// `test_multiple_elseif` above could not see this: its branches `echo`, and branch SELECTION
/// was never wrong — only the environment merged after it. An assignment read after the `if` is
/// what exposes it, which is why this fixture assigns and then echoes. `else if` spelled as two
/// words is a nested `If` in the else body and was always correct, which made the defect look
/// like an `elseif` parsing problem instead of a merge one.
#[test]
fn test_elseif_assignment_survives_a_statically_false_first_condition() {
    let out = compile_and_run(
        r#"<?php
$n = 5;
$a = "?";
if ($n >= 10) { $a = "A"; } elseif ($n >= 3) { $a = "B"; }
echo $a, "|";
$b = "?";
if ($n >= 10) { $b = "A"; } elseif ($n >= 8) { $b = "B"; } elseif ($n >= 3) { $b = "C"; } else { $b = "F"; }
echo $b, "|";
$c = 0;
if ($n >= 10) { $c = 1; } elseif ($n >= 3) { $c = 2; }
echo $c, "|";
$d = "?";
if ($n >= 3) { $d = "A"; } elseif ($n >= 1) { $d = "B"; }
echo $d;
"#,
    );
    assert_eq!(out, "B|C|2|A");
}

/// Regression: `in_array()` with a string needle must work over an indexed `array<Mixed>`. A
/// function whose container return is built from an untyped parameter is lowered to `array<Mixed>`
/// (each element a boxed Mixed cell), as is a `foreach`-value collected into a fresh array. Before
/// the fix the backend rejected `in_array(Str, array<Mixed>)` with an "unsupported" error; the
/// scan now unboxes each cell and string-compares the string-tagged ones.
#[test]
fn test_in_array_string_needle_over_mixed_array() {
    let out = compile_and_run(
        r#"<?php
function collect($x) { $r = []; $r[] = $x; return $r; }
$a = collect("hello");
$names = [];
foreach (["alpha", "beta", "gamma"] as $n) { $names[] = $n; }
echo (in_array("hello", $a) ? "y" : "n"),
     (in_array("beta", $names) ? "y" : "n"),
     (in_array("missing", $names) ? "y" : "n");
"#,
    );
    assert_eq!(out, "yyn");
}

/// Regression: the loop-widening prescan must not treat a variable defined only inside
/// the loop from a non-literal source as `mixed` evidence. The compiler-synthesized
/// `MultipleIterator::detachIterator` body rebuilds an `array<Iterator>` through such a
/// variable; a spurious widen made its typed-property storeback fail to compile.
#[test]
fn test_loop_rebuild_of_typed_array_not_spuriously_widened() {
    let out = compile_and_run(
        r#"<?php
$multi = new MultipleIterator();
$it = new ArrayIterator([1]);
$multi->attachIterator($it);
$multi->detachIterator($it);
echo $multi->countIterators();
"#,
    );
    assert_eq!(out, "0");
}

/// Regression companion for #452: heterogeneous scalars carried through loop-defined
/// variables (literal assignments inside the body) must still widen the pushed array —
/// the literal-assignment scan supplies the evidence the loop-entry lookup lacks.
#[test]
fn test_loop_grown_mixed_array_via_local_literals() {
    let out = compile_and_run(
        r#"<?php
$vals = [];
for ($i = 0; $i < 2; $i++) {
    $a = 1;
    $vals[] = $a;
    $b = 2.0;
    $vals[] = $b;
}
$sum = 0;
foreach ($vals as $v) { $sum += intval($v); }
echo $sum;
"#,
    );
    assert_eq!(out, "6");
}

/// Regression for #452: a typed call assigned inside the loop must contribute its return
/// type before the pushed array's fixed-point element type is selected.
#[test]
fn test_loop_grown_mixed_array_via_typed_local() {
    let out = compile_and_run(
        r#"<?php
function get_int(): int { return 1; }
$vals = [];
for ($i = 0; $i < 2; $i++) {
    $x = get_int();
    $vals[] = $x;
    $vals[] = 2.0;
}
echo $vals[2];
"#,
    );
    assert_eq!(out, "1");
}

/// Regression for #452: two differently typed call results must widen the array before
/// either append is lowered; treating both calls as opaque left the first append raw and
/// corrupted mixed storage on the loop back edge.
#[test]
fn test_loop_grown_mixed_array_via_typed_calls() {
    let out = compile_and_run(
        r#"<?php
function get_int(): int { return 1; }
function get_float(): float { return 2.0; }
$vals = [];
for ($i = 0; $i < 2; $i++) {
    $vals[] = get_int();
    $vals[] = get_float();
}
echo $vals[2];
"#,
    );
    assert_eq!(out, "1");
}

/// Regression for #452: declared member and array-element types must reach the EIR
/// loop prescan, keeping its fixed-point decision aligned with the type checker.
#[test]
fn test_loop_grown_mixed_array_via_typed_member_and_element_reads() {
    let out = compile_and_run(
        r#"<?php
class Values {
    public int $intValue = 1;
    public float $floatValue = 2.0;
    public function getInt(): int { return 1; }
    public function getFloat(): float { return 2.0; }
    public static function staticInt(): int { return 1; }
    public static function staticFloat(): float { return 2.0; }
}

$source = new Values();
$methods = [];
$statics = [];
$properties = [];
$elements = [];
$ints = [1];
$floats = [2.0];
for ($i = 0; $i < 2; $i++) {
    $methods[] = $source->getInt();
    $methods[] = $source->getFloat();
    $statics[] = Values::staticInt();
    $statics[] = Values::staticFloat();
    $properties[] = $source->intValue;
    $properties[] = $source->floatValue;
    $elements[] = $ints[0];
    $elements[] = $floats[0];
}
echo $methods[2], $statics[2], $properties[2], $elements[2];
"#,
    );
    assert_eq!(out, "1111");
}

/// Regression for #452: an in-loop typed reassignment must override stale loop-entry
/// evidence when the assigned variable is appended to an array that later becomes mixed.
#[test]
fn test_loop_grown_mixed_array_via_reassigned_entry_local() {
    let out = compile_and_run(
        r#"<?php
function get_float(): float { return 2.0; }
$x = 0;
$vals = [];
for ($i = 0; $i < 2; $i++) {
    $x = get_float();
    $vals[] = $x;
    $vals[] = 1;
}
echo intval($vals[2]);
"#,
    );
    assert_eq!(out, "2");
}

/// Regression for #452: `array_push` is a growth site equivalent to `$a[] =` for the
/// loop-widening prescan; omitting it left the same raw-into-mixed corruption.
#[test]
fn test_loop_grown_mixed_array_via_array_push() {
    let out = compile_and_run(
        r#"<?php
$vals = [];
for ($i = 0; $i < 2; $i++) {
    array_push($vals, 1);
    array_push($vals, 2.0);
}
echo $vals[2];
"#,
    );
    assert_eq!(out, "1");
}

/// Regression for #452: indexed writes that grow the array (`$a[count($a)] =`) share the
/// same single-pass / back-edge representation bug as `$a[] =`.
#[test]
fn test_loop_grown_mixed_array_via_index_assign() {
    let out = compile_and_run(
        r#"<?php
$vals = [];
for ($i = 0; $i < 2; $i++) {
    $vals[count($vals)] = 1;
    $vals[count($vals)] = 2.0;
}
echo $vals[2];
"#,
    );
    assert_eq!(out, "1");
}

/// EC-2 (#485): verifies `in_array()` accepts the optional 3rd `strict` argument
/// and preserves exact membership for same-typed string and int arrays.
#[test]
fn test_in_array_strict_flag() {
    let out = compile_and_run(
        "<?php echo in_array('b', ['a','b','c'], true) ? '1' : '0'; echo in_array('x', ['a','b'], true) ? '1' : '0'; echo in_array(2, [1,2,3], true) ? '1' : '0'; echo in_array(9, [1,2], true) ? '1' : '0';",
    );
    assert_eq!(out, "1010");
}

/// Verifies loose `in_array()` parses a string needle as a PHP numeric string when
/// searching an integer array, while `strict=true` rejects the cross-type match.
#[test]
fn test_in_array_loose_numeric_string_needle_matches_int_array() {
    let out = compile_and_run(
        "<?php echo in_array('2', [1,2,3]) ? '1' : '0'; echo in_array('2', [1,2,3], true) ? '1' : '0'; echo in_array('2.0', [1,2,3]) ? '1' : '0'; echo in_array('2.5', [1,2,3]) ? '1' : '0'; echo in_array('foo', [0]) ? '1' : '0';",
    );
    assert_eq!(out, "10100");
}

/// Verifies loose `in_array()` parses string array elements as PHP numeric strings
/// when the needle is an integer, and keeps `strict=true` type-identical.
#[test]
fn test_in_array_loose_int_needle_matches_numeric_string_array() {
    let out = compile_and_run(
        "<?php echo in_array(2, ['1','02','3']) ? '1' : '0'; echo in_array(2, ['2.0']) ? '1' : '0'; echo in_array(2, ['2.5']) ? '1' : '0'; echo in_array(0, ['foo']) ? '1' : '0'; echo in_array(2, ['02'], true) ? '1' : '0';",
    );
    assert_eq!(out, "11000");
}

/// Verifies loose string-array membership uses PHP string `==` semantics, where
/// numeric strings compare by numeric value and non-numeric strings compare by bytes.
#[test]
fn test_in_array_loose_string_array_uses_string_loose_equality() {
    let out = compile_and_run(
        "<?php echo in_array('2', ['02']) ? '1' : '0'; echo in_array('2', ['02'], true) ? '1' : '0'; echo in_array('2a', ['2']) ? '1' : '0'; echo in_array('foo', ['foo']) ? '1' : '0';",
    );
    assert_eq!(out, "1001");
}

/// Verifies loose bool/int membership compares PHP truthiness, while `strict=true`
/// distinguishes booleans from integers.
#[test]
fn test_in_array_strict_distinguishes_bool_int_membership() {
    let out = compile_and_run(
        "<?php echo in_array(true, [2]) ? '1' : '0'; echo in_array(true, [2], true) ? '1' : '0'; echo in_array(false, [0]) ? '1' : '0'; echo in_array(false, [0], true) ? '1' : '0'; echo in_array(2, [true]) ? '1' : '0'; echo in_array(2, [true], true) ? '1' : '0';",
    );
    assert_eq!(out, "101010");
}

/// Verifies `unset()` on a never-declared variable is accepted and is a silent no-op, the way
/// PHP treats it — `unset()` exists to name storage that may not be there.
#[test]
fn test_unset_never_declared_variable_is_a_noop() {
    let out = compile_and_run(
        r#"<?php
unset($neverDeclared);
echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies every null probe answers for a never-declared variable the way PHP does, instead of
/// rejecting the program: `isset()` is `false`, `empty()` is `true`, `??` yields the default and
/// `??=` installs it. Output matches `php 8.4`.
#[test]
fn test_null_probes_on_never_declared_variable_match_php() {
    let out = compile_and_run(
        r#"<?php
var_dump(isset($neverA));
var_dump(empty($neverB));
var_dump($neverC ?? "dflt");
$neverD ??= 5;
var_dump($neverD);
"#,
    );
    assert_eq!(
        out,
        "bool(false)
bool(true)
string(4) \"dflt\"
int(5)
"
    );
}

/// Verifies `isset()` reaches through a never-declared variable's index without faulting, the
/// way PHP does — the whole chain simply answers `false`.
#[test]
fn test_isset_index_of_never_declared_variable_is_false() {
    let out = compile_and_run(
        r#"<?php
var_dump(isset($neverIndexed["k"]));
"#,
    );
    assert_eq!(out, "bool(false)\n");
}


/// Verifies a string-keyed array of resources stores resources, not integers.
///
/// `codegen_repr()` collapses `Resource` to `Int` — one machine word each — and the hash's value
/// TAG was chosen through that collapse, so `["a" => STDOUT]` became a table of integers.
///
/// The declared type covers it up on the read side: `$a["a"]` answered "resource" out of a table
/// holding an int. `var_dump()` and foreach read the STORED tag, so both are here. An INDEXED
/// array was never affected — it has its own `__rt_array_set_resource` path that stamps tag 9 —
/// which is why the list case is pinned beside the hash case.
#[test]
fn test_string_keyed_array_of_resources_stores_resources() {
    let out = compile_and_run(
        r####"<?php
$assoc = ["out" => STDOUT];
foreach ($assoc as $name => $handle) {
    echo $name, "=", gettype($handle), ",", var_export(is_resource($handle), true), "|";
}
$list = [STDOUT];
foreach ($list as $handle) {
    echo "list=", gettype($handle), "|";
}
var_dump(["out" => STDOUT]);
"####,
    );
    assert_eq!(
        out,
        "out=resource,true|list=resource|array(1) {\n  [\"out\"]=>\n  resource(2) of type (stream)\n}\n"
    );
}


/// Four string writes into an array that started empty must stay inside its own buffer.
///
/// `__rt_array_new` sizes an `array<never>` for EIGHT-byte slots, because the element type is
/// not known yet. The first string write widens the slot to SIXTEEN bytes in the header and used
/// to leave `capacity` behind at its old count, so the array claimed twice the buffer it owned
/// and the grow check did not fire until index 4. Index 3 therefore wrote 16 bytes past the end,
/// straight into the payload of the string allocated right after the array — slot 0's own value,
/// which read back as two garbage bytes while `strlen` still answered 2.
///
/// `__rt_array_push_str` already restated the capacity in the new unit; `__rt_array_set_str` did
/// not, which is why `$a[] = …` was correct and `$a[0] = …` was not.
#[test]
fn test_four_string_writes_into_an_empty_array_keep_slot_zero() {
    let out = compile_and_run(
        r#"<?php
$a = [];
$a[0] = "aa"; $a[1] = "bb"; $a[2] = "cc"; $a[3] = "dd";
echo $a[0], $a[1], $a[2], $a[3], "|", count($a);
"#,
    );
    assert_eq!(out, "aabbccdd|4");
}

/// The same write pattern across several growths, so the restated capacity is exercised by the
/// copy in `__rt_array_grow` and not just by the first widening.
#[test]
fn test_twenty_string_writes_into_an_empty_array_survive_growth() {
    let out = compile_and_run(
        r#"<?php
$a = [];
for ($i = 0; $i < 20; $i++) { $a[$i] = "v$i"; }
echo implode(",", $a), "|", count($a);
"#,
    );
    assert_eq!(
        out,
        "v0,v1,v2,v3,v4,v5,v6,v7,v8,v9,v10,v11,v12,v13,v14,v15,v16,v17,v18,v19|20"
    );
}


/// A declared-array local initialized from ANOTHER local must not rewrite that local's storage.
///
/// The storage conversion takes its operand as an owned reference and rewrites the array in place
/// when it is the only owner — which is what makes it free for a fresh literal. A declaration that
/// copies a local handed it a borrowed load, so it converted `$source` itself: the elements became
/// Mixed cells while the slot still read them as ints, and `echo $source[0]` printed a pointer.
///
/// All three shapes are pinned together because the fix has to distinguish them: the literal owns
/// itself and must still convert in place, and the declared-array PROPERTY contract was already
/// correct and must stay so.
#[test]
fn test_declared_array_local_copies_its_source_instead_of_converting_it() {
    let out = compile_and_run(
        r#"<?php
function make(int $n): array { return [$n, 22]; }
$source = make(11);
array $copy = $source;
$copy[0] = 99;
echo $source[0], ",", $copy[0], "|";

array $literal = [1, 2, 3];
$literal[0] = 9;
echo json_encode($literal), "|";

$base = [5, 6];
array $one = $base;
array $two = $base;
$one[0] = 1;
$two[0] = 2;
echo $base[0], ",", $one[0], ",", $two[0];
"#,
    );
    assert_eq!(out, "11,99|[9,2,3]|5,1,2");
}


/// A by-reference callback argument must not leak the cell it is marshalled through.
///
/// The invoker allocates a 16-byte heap cell per by-reference argument and retains the payload it
/// stores there. Neither was ever given back: measured as a slope against a matched by-value
/// control, an `int` parameter leaked one block per call (the cell, which has no heap header for
/// any typed decref to reclaim) and an `array` parameter two (the cell and the retained payload).
///
/// Releasing the stored pointer is correct rather than a guess: the cell is a throwaway —
/// `call_user_func_array` does not write a by-reference parameter back into the caller's array,
/// which php warns about and elephc matches — and the callee's write goes through
/// `store_value_to_ref_cell_as`, which stores raw and never decrefs what it replaces, so the
/// invoker's reference is still the invoker's to return.
///
/// Both payload kinds are measured, because they leak different numbers of blocks.
#[test]
fn test_by_reference_callback_argument_leaves_a_clean_heap() {
    let out = compile_and_run_with_gc_stats(
        r#"<?php
$f = function (array &$r) { return count($r); };
$t = 0;
for ($i = 0; $i < 50; $i++) {
    $args = [[1, 2, 3]];
    $t += call_user_func_array($f, $args);
}
echo $t;
"#,
    );
    assert_eq!(out.stdout, "150");
    let (allocs, frees) = parse_gc_stats(&out.stderr);
    assert_eq!(allocs, frees, "expected clean heap, got: {}", out.stderr);

    let scalar = compile_and_run_with_gc_stats(
        r#"<?php
$f = function (int &$x) { return $x; };
$t = 0;
for ($i = 0; $i < 50; $i++) {
    $args = [7];
    $t += call_user_func_array($f, $args);
}
echo $t;
"#,
    );
    assert_eq!(scalar.stdout, "350");
    let (allocs, frees) = parse_gc_stats(&scalar.stderr);
    assert_eq!(allocs, frees, "expected clean heap, got: {}", scalar.stderr);
}

/// The other by-reference branch, which must keep its hands off the caller's cell.
///
/// When the array element ALREADY holds a ref cell, that cell belongs to the array and the
/// invoker only borrows its address — so it records no slot and frees nothing. Getting this wrong
/// is not a leak but a free of live storage, which is why the two branches are pinned together.
#[test]
fn test_by_reference_callback_argument_does_not_write_back_to_the_caller() {
    let out = compile_and_run(
        r#"<?php
$f = function (array &$r) { $r[] = 9; return count($r); };
$args = [[1, 2, 3]];
$n = call_user_func_array($f, $args);
echo $n, "|", count($args[0]), "|", json_encode($args[0]), "|";
$g = function (int &$x) { $x = 42; return 1; };
$sargs = [7];
call_user_func_array($g, $sargs);
echo $sargs[0];
"#,
    );
    assert_eq!(out, "4|3|[1,2,3]|7");
}

/// Bug #45161: replacing a CALLABLE stored at a packed array element must release the
/// descriptor it replaces, and the array must release its own elements when the array dies.
/// The indexed setter used `__rt_array_set_int`, which overwrites the slot without releasing
/// the old value and stamps the storage scalar — so every replacement leaked one descriptor
/// and the array's death leaked the last one.
#[test]
fn test_replacing_a_packed_array_callable_element_is_heap_clean() {
    let out = compile_and_run_with_gc_stats(
        r#"<?php
$a = [];
for ($i = 0; $i < 500; $i++) {
    $a[0] = function () { return 1; };
}
echo count($a);
"#,
    );
    assert_eq!(out.stdout, "1");
    let (allocs, frees) = parse_gc_stats(&out.stderr);
    assert_eq!(allocs, frees, "expected clean heap, got: {}", out.stderr);
}

/// Bug #45161: a callable held at a packed element must be released when the ARRAY dies, not
/// only on replacement — the value_type stamp the setter writes decides what the array's
/// destructor releases.
#[test]
fn test_packed_array_callable_element_released_on_array_death() {
    let out = compile_and_run_with_gc_stats(
        r#"<?php
for ($i = 0; $i < 100; $i++) {
    $a = [function () { return 1; }];
}
echo "done";
"#,
    );
    assert_eq!(out.stdout, "done");
    let (allocs, frees) = parse_gc_stats(&out.stderr);
    assert_eq!(allocs, frees, "expected clean heap, got: {}", out.stderr);
}
