//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of array regressions,
//! including array push metadata, associative append keys, and bounds behavior.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// Verifies that the builtin `array_push` function is recognized by `function_exists`.
/// Fixture: simple `function_exists("array_push")` call.
#[test]
fn test_function_exists_builtin_array_push() {
    let out = compile_and_run(r#"<?php echo function_exists("array_push") ? "yes" : "no";"#);
    assert_eq!(out, "yes");
}

// --- Issue #12: preg_split with \s shorthand ---

/// Verifies that a negative integer array index returns null instead of corrupt data.
/// Fixture: 3-element array accessed at index `-1`.
#[test]
fn test_negative_array_index_returns_null() {
    let out = compile_and_run(
        r#"<?php
$a = [10, 20, 30];
$v = $a[-1];
if (is_null($v)) { echo "null"; } else { echo "not null"; }
"#,
    );
    assert_eq!(out, "null");
}

/// Verifies that an out-of-bounds integer array index returns null.
/// Fixture: 3-element array accessed at index `5`.
#[test]
fn test_array_out_of_bounds_returns_null() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [10, 20, 30];
$v = $a[5];
if (is_null($v)) { echo "null"; } else { echo "not null"; }
"#,
    );
    assert!(out.success);
    assert_eq!(out.stdout, "null");
    assert!(out.stderr.contains("Warning: Undefined array key 5"));
}

/// Verifies missing indexed-array reads emit PHP's undefined-key warning.
/// Issue #293: the nested receiver expression must still run exactly once.
#[test]
fn test_array_out_of_bounds_warns_and_preserves_index_side_effects() {
    let out = compile_and_run_capture(
        r#"<?php
function bump(&$i) { $i++; return $i - 1; }
$arr = [["ok"], []];
$i = 0;
var_dump($arr[bump($i)][1]);
echo "i=$i\n";
"#,
    );
    assert!(out.success);
    assert_eq!(out.stdout, "NULL\ni=1\n");
    assert!(out.stderr.contains("Warning: Undefined array key 1"));
}

/// Verifies that valid integer indices still work correctly after the null-bounds check.
/// Fixture: 3-element array accessed at indices `0`, `1`, and `2`.
#[test]
fn test_array_valid_index_still_works() {
    let out = compile_and_run(
        r#"<?php
$a = [10, 20, 30];
echo $a[0] . "|" . $a[1] . "|" . $a[2];
"#,
    );
    assert_eq!(out, "10|20|30");
}

/// Verifies that float indexed-array keys are truncated to PHP integer keys on write and read.
/// Issue #302: float keys must not use stale integer registers and grow the array until heap exhaustion.
#[test]
fn test_float_array_key_assignment_and_read_truncate_to_int() {
    let out = compile_and_run(
        r#"<?php
$a = [];
$a[1.9] = 3;
$b = [10, 20];
echo $a[1] . "|" . $a[1.2] . "|" . $b[1.9];
"#,
    );
    assert_eq!(out, "3|3|20");
}

/// Verifies that multiple float keys that truncate to the same integer key update one slot.
/// Issue #302: repeated float-key writes should replace the integer slot instead of crashing.
#[test]
fn test_float_array_key_collisions_replace_integer_slot() {
    let out = compile_and_run(
        r#"<?php
$a = [];
$a[1.2] = "x";
$a[1.8] = "y";
foreach ($a as $k => $v) {
    echo $k, ":", $v, "\n";
}
"#,
    );
    assert_eq!(out, "1:y\n");
}

// -- Issue #20: assoc array missing key should return null, not garbage --

/// Verifies that accessing a missing key in an associative array returns null (not garbage).
/// Issue #20: assoc array missing key should return null, not garbage.
/// Fixture: assoc array `["a" => 1]` accessed at key `"missing"`.
#[test]
fn test_assoc_array_missing_key_returns_null() {
    let out = compile_and_run(
        r#"<?php
$m = ["a" => 1];
echo $m["missing"];
"#,
    );
    assert_eq!(out, "");
}

// -- Issue #28: array_map should handle string return values from callbacks --

/// Verifies that `array_map` correctly handles string return values from callbacks.
/// Issue #28: array_map should handle string return values from callbacks.
/// Fixture: `array_map(fn($x) => "v" . $x, [1, 2, 3])`, checks first element.
#[test]
fn test_array_map_str_callback() {
    let out = compile_and_run(
        r#"<?php
$r = array_map(fn($x) => "v" . $x, [1, 2, 3]);
echo $r[0];
"#,
    );
    assert_eq!(out, "v1");
}

/// Verifies that `array_map` with string callback returns all elements correctly.
/// Fixture: `array_map(fn($x) => "item" . $x, [1, 2, 3])`, checks all three elements.
#[test]
fn test_array_map_str_callback_all_elements() {
    let out = compile_and_run(
        r#"<?php
$r = array_map(fn($x) => "item" . $x, [1, 2, 3]);
echo $r[0] . "|" . $r[1] . "|" . $r[2];
"#,
    );
    assert_eq!(out, "item1|item2|item3");
}

// -- Issue #13: empty array literal should be accepted by type checker --

/// Verifies that an empty array literal `[]` is accepted by the type checker and can be grown.
/// Issue #13: empty array literal should be accepted by type checker.
/// Fixture: `$a = []; $a[] = 1; count($a)`.
#[test]
fn test_empty_array_literal() {
    let out = compile_and_run(
        r#"<?php
$a = [];
$a[] = 1;
echo count($a);
"#,
    );
    assert_eq!(out, "1");
}

/// Verifies that an empty array literal can be passed to `json_encode`.
/// Fixture: `json_encode([])` returns `"[]"`.
#[test]
fn test_empty_array_json_encode() {
    let out = compile_and_run(
        r#"<?php
echo json_encode([]);
"#,
    );
    assert_eq!(out, "[]");
}

// -- Issue #16: Spread operator unpacking into named parameters --

/// Verifies that chained array builtin calls (implode + array_reverse) produce correct output.
/// Fixture: `implode(",", array_reverse([3, 1, 2]))` returns `"2,1,3"`.
#[test]
fn test_implode_chained_array_builtins() {
    let out = compile_and_run(
        r#"<?php
echo implode(",", array_reverse([3, 1, 2]));
"#,
    );
    assert_eq!(out, "2,1,3");
}

/// Verifies that appending a string to an empty array via `$arr[]` works.
/// Fixture: `$a = []; $a[] = "hello"; echo $a[0]`.
#[test]
fn test_array_push_string_to_empty() {
    let out = compile_and_run(
        r#"<?php
$a = [];
$a[] = "hello";
echo $a[0];
"#,
    );
    assert_eq!(out, "hello");
}

/// Verifies that appending a concatenated expression to an array via `$arr[]` works.
/// Fixture: `$tokens = []; $word = "42"; $tokens[] = "NUM:" . $word;`.
#[test]
fn test_array_push_concat_expr() {
    let out = compile_and_run(
        r#"<?php
$tokens = [];
$word = "42";
$tokens[] = "NUM:" . $word;
echo $tokens[0];
"#,
    );
    assert_eq!(out, "NUM:42");
}

/// Verifies that pass-by-reference array mutation via index assignment works.
/// Issue #32: pass-by-reference array mutation via index assignment.
/// Fixture: `swap(&$a)` exchanges `$a[0]` and `$a[1]` in place.
#[test]
fn test_ref_array_assign() {
    // Issue #32: pass-by-reference array mutation via index assignment
    let out = compile_and_run(
        r#"<?php
function swap(&$a) {
    $t = $a[0];
    $a[0] = $a[1];
    $a[1] = $t;
}
$x = [1, 2];
swap($x);
echo $x[0];
echo $x[1];
"#,
    );
    assert_eq!(out, "21");
}

/// Verifies that pass-by-reference array mutation via `$arr[]` push works.
/// Issue #32: pass-by-reference array mutation via push.
/// Fixture: `append(&$arr, $val)` appends via `$arr[]`.
#[test]
fn test_ref_array_push() {
    // Issue #32: pass-by-reference array mutation via push
    let out = compile_and_run(
        r#"<?php
function append(&$arr, $val) {
    $arr[] = $val;
}
$x = [10, 20];
append($x, 30);
echo count($x);
echo $x[2];
"#,
    );
    assert_eq!(out, "330");
}

/// Verifies the checked-in large-arity by-ref array mutation stress example keeps
/// the late by-reference array parameter connected to the caller's storage.
#[test]
fn test_large_arity_by_ref_array_mutation_example() {
    let out = compile_and_run(include_str!(
        "../../../examples/large-by-ref-array-mutation/main.php"
    ));
    assert_eq!(out, "41|42\n");
}

/// Verifies that appending after a negative integer key uses the next PHP auto key.
/// Issue #305: appending after `$a[-2] = ...` should insert at key `-1`, not drop the value.
#[test]
fn test_append_after_negative_assoc_key_preserves_next_key() {
    let out = compile_and_run(
        r#"<?php
$a = [];
$a[-2] = 10;
$a[] = 20;
foreach ($a as $k => $v) {
    echo $k, ":", $v, "\n";
}
"#,
    );
    assert_eq!(out, "-2:10\n-1:20\n");
}

/// Verifies that appending to a string-key-only associative array starts at integer key zero.
/// Fixture: `["name" => 10]` followed by `$a[] = 20` should preserve both entries.
#[test]
fn test_append_to_string_key_assoc_array_starts_at_zero() {
    let out = compile_and_run(
        r#"<?php
$a = ["name" => 10];
$a[] = 20;
foreach ($a as $k => $v) {
    echo $k, ":", $v, "\n";
}
"#,
    );
    assert_eq!(out, "name:10\n0:20\n");
}

/// Verifies that writing to two different computed indices of a by-ref array does not corrupt values.
/// Fixture: `write_two(&$arr, $base, $val1, $val2)` writes at `$arr[$base]` and `$arr[$base+1]`
/// with computed indices, called twice with different bases.
#[test]
fn test_ref_array_multi_index_write() {
    // Writing to two different computed indices of a by-ref array must not corrupt values
    let out = compile_and_run(
        r#"<?php
function write_two(&$arr, int $base, int $val1, int $val2): void {
    $arr[$base] = $val1;
    int $idx = $base + 1;
    $arr[$idx] = $val2;
}

$data = [0, 0, 0, 0, 0, 0];
write_two($data, 0, 42, 99);
echo $data[0] . "\n";
echo $data[1] . "\n";
write_two($data, 3, 77, 88);
echo $data[3] . "\n";
echo $data[4] . "\n";
"#,
    );
    assert_eq!(out, "42\n99\n77\n88\n");
}

/// Verifies that looping over a stride-3 packed array with read+write does not corrupt data.
/// Reproduces DOOM showcase bug: loop over stride-3 packed array with read+write.
/// Fixture: `process(&$data, 4)` iterates stride-3 records, conditionally rewriting
/// `$data[$base]` and `$data[$base+1]`.
#[test]
fn test_ref_array_stride_loop_multi_write() {
    // Reproduces DOOM showcase bug: loop over stride-3 packed array with read+write
    let out = compile_and_run(
        r#"<?php
function process(&$data, int $width): void {
    int $col = 0;
    while ($col < $width) {
        int $base = $col * 3;
        int $depthVal = $data[$base];
        if ($depthVal > 100) {
            $data[$base] = 50;
            int $idx1 = $base + 1;
            $data[$idx1] = 999;
        }
        $col += 1;
    }
}

$data = [];
int $i = 0;
while ($i < 4) {
    $data[] = 2147483647;
    $data[] = 0;
    $data[] = 599;
    $i += 1;
}
process($data, 4);
echo $data[0] . "\n";
echo $data[1] . "\n";
echo $data[2] . "\n";
echo $data[3] . "\n";
echo $data[4] . "\n";
echo $data[5] . "\n";
"#,
    );
    assert_eq!(out, "50\n999\n599\n50\n999\n599\n");
}

/// Verifies no register corruption when a by-ref param lives at a stack offset > 255.
/// Regression: load_at_offset used x9 as scratch at grow_ready, clobbering the
/// array index register when the by-ref param lived at stack offset > 255.
/// Fixture: 32 integer params followed by a by-ref array `$arr`, writes at
/// computed offset `$p1 * 3`, then sums and echoes all params to force many stack slots.
#[test]
fn test_ref_array_large_offset_multi_write() {
    // Regression: load_at_offset used x9 as scratch at grow_ready, clobbering the
    // array index register when the by-ref param lived at stack offset > 255.
    let out = compile_and_run(
        r#"<?php
function big(
    int $p1, int $p2, int $p3, int $p4, int $p5,
    int $p6, int $p7, int $p8, int $p9, int $p10,
    int $p11, int $p12, int $p13, int $p14, int $p15,
    int $p16, int $p17, int $p18, int $p19, int $p20,
    int $p21, int $p22, int $p23, int $p24, int $p25,
    int $p26, int $p27, int $p28, int $p29, int $p30,
    int $p31, int $p32,
    &$arr
): void {
    int $base = $p1 * 3;
    $arr[$base] = 50;
    int $idx = $base + 1;
    $arr[$idx] = 999;
    echo $p2 + $p3 + $p4 + $p5 + $p6 + $p7 + $p8 + $p9 + $p10;
    echo $p11 + $p12 + $p13 + $p14 + $p15 + $p16 + $p17 + $p18 + $p19 + $p20;
    echo $p21 + $p22 + $p23 + $p24 + $p25 + $p26 + $p27 + $p28 + $p29 + $p30;
    echo $p31 + $p32;
}
$data = [0, 0, 0, 0, 0, 0];
big(0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,$data);
echo "\n" . $data[0] . "\n" . $data[1] . "\n";
"#,
    );
    assert_eq!(out, "0000\n50\n999\n");
}

/// Verifies that `array_column` on arrays of assoc arrays with string values works with `implode`.
/// Issue #33: array_column on arrays of assoc arrays with string values + implode.
/// Fixture: `$s = [["n" => "Alice"], ["n" => "Bob"]]; array_column($s, "n")`.
#[test]
fn test_array_column_string_implode() {
    // Issue #33: array_column on arrays of assoc arrays with string values + implode
    let out = compile_and_run(
        r#"<?php
$s = [["n" => "Alice"], ["n" => "Bob"]];
$names = array_column($s, "n");
echo implode(",", $names);
"#,
    );
    assert_eq!(out, "Alice,Bob");
}

/// Verifies that hash keys survive concat_buf reset (persisted to heap).
/// Tests that computed string keys in associative arrays remain valid after
/// concat_buf is reused during a loop.
/// Fixture: `$h = ["init" => 0];` then loop appending `$h["k" . $i] = $i` for 10 iterations.
#[test]
fn test_hash_table_computed_keys_loop() {
    // Tests that hash keys survive concat_buf reset (persisted to heap)
    let out = compile_and_run(
        r#"<?php
$h = ["init" => 0];
for ($i = 0; $i < 10; $i++) {
    $h["k" . $i] = $i;
}
echo $h["k9"];
"#,
    );
    assert_eq!(out, "9");
}

/// Verifies that an integer array grows beyond initial capacity via reallocation.
/// Fixture: start with 3 elements, append 97 more via `$arr[]`, verify count and endpoints.
#[test]
fn test_array_dynamic_growth_int() {
    // Array grows beyond initial capacity via reallocation
    let out = compile_and_run(
        r#"<?php
$arr = [1, 2, 3];
for ($i = 4; $i <= 100; $i++) {
    $arr[] = $i;
}
echo count($arr) . "|" . $arr[0] . "|" . $arr[99];
"#,
    );
    assert_eq!(out, "100|1|100");
}

/// Verifies that a string array grows beyond initial capacity via reallocation.
/// Fixture: start with 1 string element, append 50 more via `$arr[]`, verify count and endpoints.
#[test]
fn test_array_dynamic_growth_str() {
    // String array grows beyond initial capacity
    let out = compile_and_run(
        r#"<?php
$arr = ["first"];
for ($i = 0; $i < 50; $i++) {
    $arr[] = "item" . $i;
}
echo count($arr) . "|" . $arr[0] . "|" . $arr[50];
"#,
    );
    assert_eq!(out, "51|first|item49");
}

/// Verifies that direct growth via `$arr[3] = 40` on an indexed array preserves existing int slots.
/// Fixture: `$arr = [10, 20, 30]; $arr[3] = 40;` check all 4 elements and count.
#[test]
fn test_indexed_array_direct_growth_preserves_int_slots() {
    let out = compile_and_run(
        r#"<?php
$arr = [10, 20, 30];
$arr[3] = 40;
echo count($arr) . "|" . $arr[0] . "|" . $arr[1] . "|" . $arr[2] . "|" . $arr[3];
"#,
    );
    assert_eq!(out, "4|10|20|30|40");
}

/// Verifies that direct growth via `$arr[2] = "c"` on an indexed array preserves existing string slots.
/// Fixture: `$arr = ["a", "b"]; $arr[2] = "c";` check all 3 elements and count.
#[test]
fn test_indexed_array_direct_growth_preserves_string_slots() {
    let out = compile_and_run(
        r#"<?php
$arr = ["a", "b"];
$arr[2] = "c";
echo count($arr) . "|" . $arr[0] . "|" . $arr[1] . "|" . $arr[2];
"#,
    );
    assert_eq!(out, "3|a|b|c");
}

/// Verifies that `array_push()` triggers array growth correctly.
/// Fixture: `$arr = [10];` loop 20 times with `array_push($arr, $i * 10)`, verify count and last element.
#[test]
fn test_array_push_function_growth() {
    // array_push() triggers growth
    let out = compile_and_run(
        r#"<?php
$arr = [10];
for ($i = 0; $i < 20; $i++) {
    array_push($arr, $i * 10);
}
echo count($arr) . "|" . $arr[20];
"#,
    );
    assert_eq!(out, "21|190");
}

/// Verifies that arrays returned from a function can be grown and reassigned multiple times.
/// Fixture: `grow($arr)` pushes 32 elements and returns the array; call it 20 times in a loop,
/// then verify final count > 100.
#[test]
fn test_array_reassign_after_function_growth() {
    let out = compile_and_run(
        r#"<?php
function grow($arr) {
    for ($i = 0; $i < 32; $i++) {
        array_push($arr, $i);
    }
    return $arr;
}

$arr = [100];
for ($j = 0; $j < 20; $j++) {
    $arr = grow($arr);
}
echo count($arr) > 100 ? "ok" : "bad";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies that `array_push()` can push float values.
/// Fixture: `$arr = [1.1]; array_push($arr, 2.2);` check count and second element.
#[test]
fn test_array_push_float() {
    let out = compile_and_run(
        r#"<?php
$arr = [1.1];
array_push($arr, 2.2);
echo count($arr) . "|" . $arr[1];
"#,
    );
    assert_eq!(out, "2|2.2");
}

/// Verifies that `array_push()` can push boolean values.
/// Fixture: `$arr = [true]; array_push($arr, false);` check count is 2.
#[test]
fn test_array_push_bool() {
    let out = compile_and_run(
        r#"<?php
$arr = [true];
array_push($arr, false);
echo count($arr);
"#,
    );
    assert_eq!(out, "2");
}

/// Verifies that `array_push()` can push object values and read back a property.
/// Fixture: `$items = [new Item("a")]; array_push($items, new Item("b"));`.
#[test]
fn test_array_push_object() {
    let out = compile_and_run(
        r#"<?php
class Item { public $name;
    public function __construct($n) { $this->name = $n; }
}
$items = [new Item("a")];
array_push($items, new Item("b"));
echo count($items) . "|" . $items[1]->name;
"#,
    );
    assert_eq!(out, "2|b");
}

/// Verifies that appending float values via `$arr[] = float` syntax works.
/// Fixture: `$arr = [1.0]; $arr[] = 2.5; $arr[] = 3.7;` check count and last element.
#[test]
fn test_array_push_syntax_float() {
    // $arr[] = float syntax
    let out = compile_and_run(
        r#"<?php
$arr = [1.0];
$arr[] = 2.5;
$arr[] = 3.7;
echo count($arr) . "|" . $arr[2];
"#,
    );
    assert_eq!(out, "3|3.7");
}

/// Verifies `array_fill` with a non-zero start index produces keys `start..start+count-1`
/// (a keyed array) instead of ignoring the start, and that a string fill value works (the
/// scalar indexed path could not store a pointer+length). Covers int, string, float, and a
/// negative start. Before the fix non-zero start gave keys 0,1,.. and string values crashed.
#[test]
fn test_array_fill_nonzero_start_and_string_value() {
    let out = compile_and_run(
        r#"<?php
foreach (array_fill(5, 3, "x") as $k => $v) { echo "$k=$v,"; }
echo "|";
foreach (array_fill(0, 2, "s") as $k => $v) { echo "$k=$v,"; }
echo "|";
foreach (array_fill(-2, 2, 7) as $k => $v) { echo "$k=$v,"; }
echo "|";
foreach (array_fill(3, 2, 1.5) as $k => $v) { echo "$k=$v,"; }
"#,
    );
    assert_eq!(out, "5=x,6=x,7=x,|0=s,1=s,|-2=7,-1=7,|3=1.5,4=1.5,");
}

/// Verifies `array_fill(0, n, scalar)` still builds a plain 0-based indexed array (the fast,
/// unchanged path) and that its values and count are correct.
#[test]
fn test_array_fill_zero_start_scalar_stays_indexed() {
    let out = compile_and_run(
        r#"<?php $a = array_fill(0, 3, 9); echo count($a), ":", $a[0], $a[1], $a[2];"#,
    );
    assert_eq!(out, "3:999");
}

/// Verifies an un-annotated method returning an array can be stored in a local and indexed.
/// Regression: the initial type-checking pass mis-typed the method's return before method
/// signatures stabilized, and the stale "Cannot index non-array" diagnostic survived because the
/// erroring statement (`echo $r[0]`) structurally contained only an array access, not the method
/// call. The final fixpoint pass types `$r` correctly, so the stale error must be suppressed.
#[test]
fn test_untyped_method_return_array_indexed_via_local() {
    let out = compile_and_run(
        r#"<?php
class C {
    private $row;
    public function set() { $this->row = [10, 20, 30]; }
    public function get() { return $this->row; }
}
$c = new C();
$c->set();
$r = $c->get();
echo $r[0] . "," . $r[1] . "," . $r[2];
"#,
    );
    assert_eq!(out, "10,20,30");
}

/// Verifies an un-annotated method returning an assoc array survives a local round-trip and keying.
/// Regression companion to the indexed case: the result of a `mixed`-returning method stored in a
/// local and keyed by string must not raise the stale "Cannot index non-array" diagnostic.
#[test]
fn test_untyped_method_return_assoc_indexed_via_local() {
    let out = compile_and_run(
        r#"<?php
class C {
    private $row;
    public function fetch(): mixed { $a = []; $a["x"] = 10; $a["y"] = 20; return $a; }
    public function load(): void { $this->row = $this->fetch(); }
    public function current(): mixed { return $this->row; }
}
$c = new C();
$c->load();
$r = $c->current();
echo $r["x"] . "," . $r["y"];
"#,
    );
    assert_eq!(out, "10,20");
}

/// Verifies an associative map returned as `array` survives union, iteration, and property storage.
#[test]
fn test_typed_assoc_method_result_populates_array_parameter_property() {
    let out = compile_and_run(
        r#"<?php
class KernelValues {
    public function parameters(): array {
        $known = array_flip([]);
        if (!$known) {
            foreach ([
                'Services' => ['all' => true],
                'Framework' => ['all' => true],
            ] as $envs) {
                $known += $envs;
            }
            $known += ['dev' => true];
            unset($known['all']);
        }

        return [
            'kernel.debug' => true,
            'kernel.bundles' => ['Framework' => 'FrameworkBundle'],
            '.container.known_envs' => array_keys($known),
        ] + ['kernel.logs_dir' => '/tmp/log'];
    }
}

class Bag {
    private array $parameters = [];

    public function add(array $parameters): void {
        foreach ($parameters as $key => $value) {
            $this->parameters[$key] = $value;
        }
    }

    public function get(string $name): mixed {
        return $this->parameters[$name] ?? null;
    }
}

$bag = new Bag();
$bag->add((new KernelValues())->parameters());
echo ($bag->get('kernel.debug') ? 'debug' : 'missing') . ':' . $bag->get('kernel.logs_dir') . ':' . $bag->get('.container.known_envs')[0];
"#,
    );
    assert_eq!(out, "debug:/tmp/log:dev");
}

/// Verifies a nested associative write survives a bare `array` method return.
///
/// Regression: return lowering retyped the associative pointer to the declared generic array
/// contract, but the epilogue still released the hash local. The caller then observed a dangling
/// array and every key lookup produced null.
#[test]
fn test_typed_array_method_return_preserves_associative_map_owner() {
    let out = compile_and_run(
        r#"<?php
class ParameterSource {
    public function values(): array {
        return [
            'kernel.debug' => true,
            'kernel.bundles_metadata' => ['Framework' => ['path' => '/vendor/framework']],
        ];
    }

    public function completedValues(): array {
        $parameters = $this->values();
        $parameters['kernel.bundles_metadata']['Framework']['namespace'] = 'Fixture';

        return $parameters;
    }
}

$parameters = (new ParameterSource())->completedValues();
echo ($parameters['kernel.debug'] ? 'debug' : 'missing')
    . ':' . ($parameters['kernel.bundles_metadata']['Framework']['path'] ?? 'missing')
    . ':' . ($parameters['kernel.bundles_metadata']['Framework']['namespace'] ?? 'missing')
    . ':' . (array_key_exists('kernel.debug', $parameters) ? 'present' : 'absent');
"#,
    );
    assert_eq!(out, "debug:/vendor/framework:Fixture:present");
}

/// Verifies a large heterogeneous associative method result survives an array-typed handoff.
#[test]
fn test_large_typed_assoc_method_result_populates_parameter_map() {
    let out = compile_and_run(
        r#"<?php
class BundlePath {
    public function __construct(private string $path) {}
    public function getPath(): string { return $this->path; }
}

class KernelValues {
    private bool $debug = true;
    private string $environment = 'dev';
    private array $bundles;

    public function __construct() {
        $this->bundles = [];
        foreach ([
            'Services' => '/vendor/services',
            'Console' => '/vendor/console',
            'Framework' => '/vendor/framework',
        ] as $name => $path) {
            $this->bundles[$name] = new BundlePath($path);
        }
    }

    public function metadata(): array {
        $metadata = [];
        foreach ($this->bundles as $name => $bundle) {
            $metadata[$name] = ['path' => $bundle->getPath()];
        }

        return $metadata;
    }

    public function parameters(): array {
        $bundles = [];
        $metadata = [];
        foreach ($this->bundles as $name => $bundle) {
            $bundles[$name] = $bundle::class;
            $metadata[$name] = ['path' => $bundle->getPath()];
        }

        $known = array_flip(['prod', 'dev', 'test']);
        return [
            'kernel.project_dir' => '/project',
            'kernel.environment' => $this->environment,
            'kernel.runtime_environment' => '%env(default:kernel.environment:APP_RUNTIME_ENV)%',
            'kernel.runtime_mode' => '%env(query_string:default:container.runtime_mode:APP_RUNTIME_MODE)%',
            'kernel.runtime_mode.web' => '%env(bool:default::key:web:default:kernel.runtime_mode:)%',
            'kernel.runtime_mode.cli' => '%env(not:default:kernel.runtime_mode.web:)%',
            'kernel.runtime_mode.worker' => '%env(int:default::key:worker:default:kernel.runtime_mode:)%',
            'kernel.debug' => $this->debug,
            'kernel.build_dir' => '/cache',
            'kernel.cache_dir' => '/cache',
            'kernel.bundles' => $bundles,
            'kernel.bundles_metadata' => $metadata,
            'kernel.container_class' => 'GeneratedContainer',
            '.kernel.config_dir' => '/project/config',
            '.kernel.bundles_definition' => ['Services' => ['all' => true]],
            '.container.known_envs' => array_keys($known),
        ] + ['kernel.logs_dir' => '/project/log'];
    }

    public function completedParameters(): array {
        $parameters = $this->parameters();
        $parameters['kernel.charset'] = 'UTF-8';
        foreach ($this->bundles as $name => $bundle) {
            $parameters['kernel.bundles_metadata'][$name]['namespace'] = 'Fixture';
        }

        return $parameters;
    }

    public function completedSingleParameters(): array {
        $parameters = $this->parameters();
        $parameters['kernel.bundles_metadata']['Framework']['namespace'] = 'Fixture';

        return $parameters;
    }

    public function completedSingleDebug(): string {
        $parameters = $this->parameters();
        $parameters['kernel.bundles_metadata']['Framework']['namespace'] = 'Fixture';

        return $parameters['kernel.debug'] ? 'debug' : 'missing';
    }
}

class Bag {
    private array $parameters = [];

    public function add(array $parameters): void {
        foreach ($parameters as $key => $value) {
            $this->parameters[$key] = $value;
        }
    }

    public function get(string $name): mixed {
        return $this->parameters[$name] ?? null;
    }
}

$kernel = new KernelValues();
$metadata = $kernel->metadata()['Framework']['path'] ?? 'missing';
$insideDebug = $kernel->completedSingleDebug();
$single = $kernel->completedSingleParameters();
$singleDebug = $single['kernel.debug'] ? 'debug' : 'missing';
$singleMetadata = $single['kernel.bundles_metadata']['Framework']['path'] ?? 'missing';
$parameters = $kernel->completedParameters();
$direct = $parameters['kernel.bundles_metadata']['Framework']['path'] ?? 'missing';
$bag = new Bag();
$bag->add($parameters);
$stored = $bag->get('kernel.bundles_metadata')['Framework']['path'] ?? 'missing';
echo $insideDebug . ':' . $singleDebug . ':' . $singleMetadata . ':' . ($bag->get('kernel.debug') ? 'debug' : 'missing') . ':' . $metadata . ':' . $direct . ':' . $stored . ':' . $bag->get('.container.known_envs')[1];
"#,
    );
    assert_eq!(out, "debug:debug:/vendor/framework:debug:/vendor/framework:/vendor/framework:/vendor/framework:dev");
}

/// Verifies an `[]`-initialized property whose whole value is reassigned widens its element type.
/// Regression: `private $row = [];` types the property as `Array(Never)`, and a later
/// `$this->row = [10, 20, 30]` left the element type pinned at `Never`, so reading the returned
/// array produced empty output. The first concrete array assignment must fix the element type.
#[test]
fn test_empty_array_init_property_reassigned_then_indexed() {
    let out = compile_and_run(
        r#"<?php
class C {
    private $row = [];
    public function set() { $this->row = [10, 20, 30]; }
    public function get() { return $this->row; }
}
$c = new C();
$c->set();
$r = $c->get();
echo $r[0] . "," . $r[1] . "," . $r[2];
"#,
    );
    assert_eq!(out, "10,20,30");
}

/// Verifies an `[]`-initialized property reassigned then indexed inside the same method.
/// Regression: the stale `Array(Never)` element type made the method's return type collapse to
/// `Never`, raising "A never-returning function must not implicitly return".
#[test]
fn test_empty_array_init_property_reassigned_indexed_in_method() {
    let out = compile_and_run(
        r#"<?php
class C {
    private $row = [];
    public function go() { $this->row = [10, 20, 30]; return $this->row[0]; }
}
$c = new C();
echo $c->go();
"#,
    );
    assert_eq!(out, "10");
}

/// Verifies an `[]`-initialized property that receives only string-keyed writes survives being
/// returned whole from a method and re-indexed through a local.
/// Regression: the `[]` default was emitted as indexed-list storage even though the property's
/// refined type is associative, so after the array crossed the method-return boundary the hash
/// lookup missed every key and decoded to the null sentinel (9223372036854775806). The default
/// must be stored as an empty hash to match the property's associative storage.
#[test]
fn test_empty_array_init_property_string_keyed_then_returned() {
    let out = compile_and_run(
        r#"<?php
class C {
    private $row = [];
    public function set() { $this->row["a"] = 10; $this->row["b"] = 20; }
    public function get() { return $this->row; }
}
$c = new C();
$c->set();
$r = $c->get();
echo $r["a"] . "," . $r["b"];
"#,
    );
    assert_eq!(out, "10,20");
}

/// Regression for issue #1245: a child object uses the same inherited untyped array slot
/// as the parent's method, even after a string-keyed write changes its storage shape.
#[test]
fn test_inherited_empty_array_property_accepts_associative_write() {
    let out = compile_and_run(
        r#"<?php
class Container {
    protected $instances = [];
    public function instance(mixed $abstract, mixed $instance) {
        $this->instances[$abstract] = $instance;
    }
    public function get(mixed $abstract): mixed { return $this->instances[$abstract]; }
}
class Application extends Container {}
$app = new Application();
$app->instance('service', 7);
echo $app->get('service');
"#,
    );
    assert_eq!(out, "7");
}

/// A child private property with the same name has its own slot; the inherited private slot
/// still needs the parent's refined associative storage when a parent method writes through it.
#[test]
fn test_inherited_private_empty_array_property_with_child_shadow() {
    let out = compile_and_run(
        r#"<?php
class ParentStore {
    private $instances = [];
    public function put($key) { $this->instances[$key] = 7; }
    public function parentValue($key) { return $this->instances[$key]; }
}
class ChildStore extends ParentStore {
    private $instances = [11];
    public function childValue() { return $this->instances[0]; }
}
$store = new ChildStore();
$store->put('service');
echo $store->parentValue('service') . ',' . $store->childValue();
"#,
    );
    assert_eq!(out, "7,11");
}

/// A whole-array replacement must refine the shared inherited slot on every sibling layout.
#[test]
fn test_inherited_empty_array_property_replacement_reaches_siblings() {
    let out = compile_and_run(
        r#"<?php
class SharedStore {
    protected $items = [];
    public function fill(mixed $value) { $this->items = ['key' => $value]; }
    public function value(): mixed { return $this->items['key']; }
}
class FirstStore extends SharedStore {}
class SecondStore extends SharedStore {}
$first = new FirstStore();
$second = new SecondStore();
$first->fill(3);
$second->fill(4);
echo $first->value() . ',' . $second->value();
"#,
    );
    assert_eq!(out, "3,4");
}

/// A child's protected redeclaration replaces the parent's physical slot, so an inherited
/// method must use the child's associative storage after a string-keyed write.
#[test]
fn test_redeclared_protected_empty_array_property_in_parent_method() {
    let out = compile_and_run(
        r#"<?php
class ParentStore {
    protected $items = [];
    public function put() { $this->items['key'] = 1; }
    public function value() { return $this->items['key']; }
}
class ChildStore extends ParentStore { protected $items = []; }
$store = new ChildStore();
$store->put();
echo $store->value();
"#,
    );
    assert_eq!(out, "1");
}

/// A populated protected redeclaration keeps its indexed default when an inherited method
/// changes the shared physical slot to associative storage.
#[test]
fn test_redeclared_protected_populated_array_property_in_parent_method() {
    let out = compile_and_run(
        r#"<?php
class ParentStore {
    protected $items = [];
    public function put() { $this->items['key'] = 1; }
    public function values() { return $this->items[0] . ',' . $this->items['key']; }
}
class ChildStore extends ParentStore { protected $items = [9]; }
$store = new ChildStore();
$store->put();
echo $store->values();
"#,
    );
    assert_eq!(out, "9,1");
}

/// A parent's hash default also determines storage for a child list redeclaration, even when
/// the inherited write does not change the parent's inferred property type.
#[test]
fn test_redeclared_protected_list_over_parent_associative_default() {
    let out = compile_and_run(
        r#"<?php
class ParentStore {
    protected $items = ['start' => 0];
    public function put() { $this->items['key'] = 1; }
    public function values() { return $this->items[0] . ',' . $this->items['key']; }
}
class ChildStore extends ParentStore { protected $items = [9]; }
$store = new ChildStore();
$store->put();
echo $store->values();
"#,
    );
    assert_eq!(out, "9,1");
}

/// Sibling redeclarations with different element types must use one hash payload type after
/// the parent writes through the shared slot.
#[test]
fn test_redeclared_protected_array_property_sibling_value_types() {
    let out = compile_and_run(
        r#"<?php
class ParentStore {
    protected $items = [];
    public function put() { $this->items['key'] = 1; }
    public function values() { return $this->items[0] . ',' . $this->items['key']; }
}
class IntStore extends ParentStore { protected $items = [9]; }
class StringStore extends ParentStore { protected $items = ['nine']; }
$int = new IntStore();
$string = new StringStore();
$int->put();
$string->put();
echo $int->values() . ';' . $string->values();
"#,
    );
    assert_eq!(out, "9,1;nine,1");
}

/// A write in the redeclaring child must also update the slot type seen by an inherited
/// parent reader, since both methods access the same physical property.
#[test]
fn test_redeclared_protected_empty_array_property_in_child_method() {
    let out = compile_and_run(
        r#"<?php
class ParentStore {
    protected $items = [];
    public function value() { return $this->items['key']; }
}
class ChildStore extends ParentStore {
    protected $items = [];
    public function put() { $this->items['key'] = 2; }
}
$store = new ChildStore();
$store->put();
echo $store->value();
"#,
    );
    assert_eq!(out, "2");
}

/// An inherited method returning an element of a declared array must keep the inferred boxed
/// return ABI on an otherwise empty subclass after a string-keyed write.
#[test]
fn test_inherited_declared_array_property_string_keyed_write() {
    let out = compile_and_run(
        r#"<?php
class ParentStore {
    protected array $items = [];
    public function put() { $this->items['key'] = 4; }
    public function value() { return $this->items['key']; }
}
class ChildStore extends ParentStore {}
$parent = new ParentStore();
$parent->put();
$child = new ChildStore();
$child->put();
echo $parent->value() . ',' . $child->value();
"#,
    );
    assert_eq!(out, "4,4");
}

/// Verifies a positional-literal default (`[1, 2, 3]`) on a property later given string keys is
/// stored associatively, so the whole array survives a cross-method return and string re-indexing.
/// Regression companion: the positional default must also be rewritten to hash storage when the
/// property's refined type is associative, not left as an indexed-list array.
#[test]
fn test_positional_array_init_property_string_keyed_then_returned() {
    let out = compile_and_run(
        r#"<?php
class C {
    private $row = [1, 2, 3];
    public function set() { $this->row["a"] = 10; }
    public function get() { return $this->row; }
}
$c = new C();
$c->set();
$r = $c->get();
echo $r["a"];
"#,
    );
    assert_eq!(out, "10");
}

/// Regression: `array_chunk()` with a non-positive `$length` must raise PHP's catchable
/// `ValueError` instead of looping until the heap is exhausted.
///
/// The chunk helpers advance their cursor by `$length`, so `0` never reached the end of the
/// source array and kept allocating empty chunks, and a negative length walked the cursor
/// backwards.
#[test]
fn test_array_chunk_non_positive_length_is_a_catchable_value_error() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2, 3, 4];
foreach ([0, -1] as $len) {
    try {
        var_dump(array_chunk($a, $len));
    } catch (ValueError $e) {
        echo get_class($e), "|", $e->getMessage(), "\n";
    }
}
echo count(array_chunk($a, 2)), "\n";
"#,
    );
    assert_eq!(
        out,
        "ValueError|array_chunk(): Argument #2 ($length) must be greater than 0\n\
         ValueError|array_chunk(): Argument #2 ($length) must be greater than 0\n\
         2\n"
    );
}

/// Regression: an uncaught non-positive `array_chunk()` length reports PHP's uncaught-`ValueError`
/// fatal instead of `Fatal error: heap memory exhausted`.
#[test]
fn test_array_chunk_zero_length_uncaught_reports_value_error_fatal() {
    let err = compile_and_run_expect_failure(r#"<?php var_dump(array_chunk([1, 2], 0));"#);
    assert!(err.contains(
        "Fatal error: Uncaught ValueError: array_chunk(): Argument #2 ($length) must be greater than 0"
    ));
}

/// Regression: `array_fill()` with a negative count must raise PHP's catchable `ValueError`
/// instead of building an array whose header claims a negative length.
///
/// The ARM64 string-value path once used an unsigned `cbz` loop guard, so a negative count
/// looped until heap exhaustion; the signed guard that replaced it still wrote `-1` into the
/// array header, which made `count()` answer `-1`. The count is now screened at the call site,
/// and `@` does not suppress the resulting exception in PHP either.
#[test]
fn test_array_fill_negative_count_string_value() {
    let out = compile_and_run(
        r#"<?php
try {
    $r = @array_fill(0, -1, "x");
    echo "no-throw";
} catch (ValueError $e) {
    echo get_class($e), "|", $e->getMessage();
}
$ok = array_fill(0, 3, "ab");
echo "|", count($ok), ":", $ok[0], $ok[2];
"#,
    );
    assert_eq!(
        out,
        "ValueError|array_fill(): Argument #2 ($count) must be greater than or equal to 0|3:abab"
    );
}

/// Regression (issue #407): reading a typed `array` property by a *variable* string key must
/// type-check and run. The declared `array` hint stored the property as an int-keyed `Array`, so
/// `$this->data[$key]` was rejected with "Array index must be integer"; an associative literal
/// default must refine the property to associative (hash) storage so string keys are accepted.
#[test]
fn test_typed_array_property_assoc_default_variable_key() {
    let out = compile_and_run(
        r#"<?php
class Bag {
    public array $data = ['a' => 1];
    public function get(string $key): int {
        return $this->data[$key] ?? 0;
    }
}
$b = new Bag();
echo $b->get('a');
"#,
    );
    assert_eq!(out, "1");
}

/// Regression (issue #407 companion): the same typed `array` property must also accept a *literal*
/// string key both from inside a method and through direct external property access. The issue
/// claimed literal keys already worked, but on 0.25.x they failed identically until the associative
/// literal default refined the property type.
#[test]
fn test_typed_array_property_assoc_default_literal_key() {
    let out = compile_and_run(
        r#"<?php
class Bag {
    public array $data = ['a' => 1, 'b' => 2];
    public function get(): int { return $this->data['a']; }
}
$b = new Bag();
echo $b->get(), $b->data['b'];
"#,
    );
    assert_eq!(out, "12");
}

/// Regression: an *untyped* property initialized with an associative literal default
/// (`public $data = ['a' => 1]`) must lower its default through the EIR backend. Previously the
/// associative literal (`ExprKind::ArrayLiteralAssoc`) was not handled by the property-default
/// emitter, failing with "unsupported EIR backend feature: object_new for default value".
#[test]
fn test_untyped_property_assoc_literal_default() {
    let out = compile_and_run(
        r#"<?php
class Bag {
    public $data = ['a' => 1, 'b' => 2];
    public function get(string $key): int { return $this->data[$key] ?? 0; }
}
$b = new Bag();
echo $b->get('a'), $b->get('b'), $b->get('missing');
"#,
    );
    assert_eq!(out, "120");
}

/// Regression: an associative literal property default with string keys and string values must
/// round-trip its keys and values, exercising the string-keyed hash-insert path of the EIR
/// property-default emitter (key normalization plus persistent string values).
#[test]
fn test_typed_array_property_assoc_default_string_values() {
    let out = compile_and_run(
        r#"<?php
class Req {
    public array $headers = ['Host' => 'example.com', 'Accept' => 'text/html'];
    public function header(string $name): string { return $this->headers[$name] ?? ''; }
}
$r = new Req();
echo $r->header('Host'), "|", $r->header('Accept');
"#,
    );
    assert_eq!(out, "example.com|text/html");
}

/// Regression: a child may redeclare an inherited `array` property whose associative literal
/// default has a different element/value shape than the parent's. Both denote the same PHP `array`
/// hint, so refining each to its own associative storage type must not trip property-type
/// invariance (which would spuriously report "must be AssocArray<int>, not AssocArray<string>").
#[test]
fn test_redeclared_array_property_assoc_default_different_value_shape() {
    let out = compile_and_run(
        r#"<?php
class Base { public array $data = ['a' => 1]; }
class Child extends Base { public array $data = ['a' => 'x', 'b' => 'y']; }
$c = new Child();
echo $c->data['a'], $c->data['b'];
"#,
    );
    assert_eq!(out, "xy");
}

/// Regression: a static property with an associative literal default must lower through the same
/// EIR static-property initialization path, so string-key reads work on static array properties.
#[test]
fn test_static_array_property_assoc_literal_default() {
    let out = compile_and_run(
        r#"<?php
class Config {
    public static array $map = ['debug' => 1, 'verbose' => 0];
}
echo Config::$map['debug'], Config::$map['verbose'];
"#,
    );
    assert_eq!(out, "10");
}

/// Regression for issue #413: associative property defaults with heterogeneous value types must
/// infer a Mixed-valued slot for typed and untyped properties instead of rejecting prop_set.
#[test]
fn test_array_property_assoc_literal_default_heterogeneous_values() {
    let out = compile_and_run(
        r#"<?php
class TypedBag {
    public array $data = ['n' => 1, 's' => 'hi'];
    public function line(): string { return $this->data['n'] . "|" . $this->data['s']; }
}
class UntypedBag {
    public $data = ['n' => 1, 's' => 'hi'];
    public function line(): string { return $this->data['n'] . "|" . $this->data['s']; }
}
class ThreeWayBag {
    public array $data = ['a' => 1, 'b' => 'x', 'c' => 1.5];
    public function line(): string { return $this->data['a'] . "|" . $this->data['b'] . "|" . $this->data['c']; }
}
$typed = new TypedBag();
$untyped = new UntypedBag();
$three = new ThreeWayBag();
echo $typed->line(), "\n", $untyped->line(), "\n", $three->line();
"#,
    );
    assert_eq!(out, "1|hi\n1|hi\n1|x|1.5");
}

/// Regression for issue #360: indexed array elements are valid PHP l-values for
/// by-reference parameters, and mutations must write back into the array slot.
#[test]
fn test_array_element_can_be_passed_by_reference() {
    let out = compile_and_run(
        r#"<?php
function bump(&$x) { $x++; }
$a = [5];
bump($a[0]);
echo $a[0];
"#,
    );
    assert_eq!(out, "6");
}

/// Regression for issue #360: taking an array-element reference must split
/// copy-on-write storage before the callee mutates the element.
#[test]
fn test_array_element_by_reference_splits_copy_on_write_storage() {
    let out = compile_and_run(
        r#"<?php
function bump(&$x) { $x++; }
$a = [5];
$b = $a;
bump($b[0]);
echo $a[0], ":", $b[0];
"#,
    );
    assert_eq!(out, "5:6");
}

/// x86_64-only regression pin for `__rt_array_get_mixed_key`'s hash-storage branch
/// (`src/codegen_support/runtime/arrays/array_get_mixed_key.rs`,
/// `__rt_array_get_mixed_key_hash`). Mixing an int and a string value gives `$a` a
/// statically Mixed element type, and the string-keyed write promotes its runtime
/// storage from indexed (kind 2) to hash (kind 3) via `__rt_array_set_mixed_key`.
/// Reading it back through a non-literal string key routes through
/// `Op::ArrayGetMixedKey`, whose x86_64 hash branch previously read `__rt_hash_get`'s
/// real return registers (`rax`=found, `rdi`=value_lo, `rsi`=value_hi, `rcx`=value_tag)
/// as if they mirrored the ARM64 convention (`rsi`=value_lo, `rdx`=value_hi,
/// `rcx`=value_tag) — `rdx` was never set by `__rt_hash_get`, so a garbage pointer got
/// boxed into the returned `Mixed` cell and SIGSEGV'd on first deref. The ARM64 branch
/// was always correct, so this test is only meaningful — and only regresses — on
/// x86_64.
#[test]
fn test_array_get_mixed_key_hash_storage_string_key_roundtrip() {
    let out = compile_and_run(
        r#"<?php
$a = [];
$a[0] = 1;
$a["greeting"] = "hello world";
$key = "greeting";
echo $a[$key];
"#,
    );
    assert_eq!(out, "hello world");
}

// --- isset()/array_key_exists() on an `Array(_)`-typed receiver with a Str/Mixed key ---
//
// `isset($arr[$strKey])` and `array_key_exists($strKey, $arr)` used to fail (or, for
// `isset`, silently miscompile — see below) whenever `$arr` was still statically an
// indexed array type, which is the normal state for a membership probe done before the
// array's first string-keyed write. The checker only promotes an array's *static* type
// to `PhpType::AssocArray` at a provably string-keyed write
// (`src/types/checker/stmt_check/assignments/arrays.rs`), so a probe beforehand — or an
// array that only ever gets a *dynamic* (Mixed-typed key) write, which the checker can't
// prove is string-keyed — keeps the `Array(_)` type through to codegen.
//
// All of these fixtures route the key through a helper function parameter (not a local
// reassigned from a literal in the same straight-line block) because `elephc`'s AST-level
// constant-propagation pass (`src/optimize/propagate`) folds a straight-line
// `$k = "foo"; ...$arr[$k]...` back into a literal `$arr["foo"]` — which already worked
// before this fix, since `normalized_array_key_type` special-cases literal expressions.
// Routing through a function parameter is what actually exercises a *non-literal* Str/
// Mixed key and would have hit the bugs below without it.

/// Verifies `isset($arr[$k])` and `array_key_exists($k, $arr)` compile and both answer
/// `false` for a non-literal string key probed on a plain indexed array *before* any
/// string-keyed write ever happened — the original failing shape (A1/A3). Before the
/// fix, `array_key_exists` hit a loud compile error ("array_key_exists key PHP type
/// Str") from `require_indexed_key_type` in
/// `src/codegen/lower_inst/builtins/arrays/key_exists.rs`, and `isset` — once its
/// receiver-type gate was already permissive enough to reach
/// `lower_native_isset_offset_probe_from_value` — silently miscompiled: `index_expr_key_type`
/// (`src/ir_lower/expr/mod.rs`) derived the key's type from `infer_expr_type_syntactic`,
/// which has no `ExprKind::Variable` arm and defaults to `PhpType::Int`, so the string key
/// got `str_to_i`-coerced (`"foo"` → `0`) and probed integer index 0 instead.
#[test]
fn test_indexed_array_string_key_probe_before_any_hash_write() {
    let out = compile_and_run(
        r#"<?php
function isset_of(array $arr, string $k): bool {
    return isset($arr[$k]);
}
function key_exists_of(array $arr, string $k): bool {
    return array_key_exists($k, $arr);
}
$arr = [10, 20, 30];
echo isset_of($arr, "foo") ? "yes" : "no";
echo ":";
echo key_exists_of($arr, "foo") ? "yes" : "no";
"#,
    );
    assert_eq!(out, "no:no");
}

/// Verifies a packed/indexed array (never promoted to hash storage) probed with a
/// non-literal string key returns `false` for both constructs without crashing, and
/// without corrupting the result the way the pre-fix `index_expr_key_type` default did
/// (`str_to_i("bogus")` → `0`, which is in-bounds on a 2-element array and would have
/// wrongly reported both constructs as `true`).
#[test]
fn test_packed_indexed_array_string_key_probe_no_hash_promotion() {
    let out = compile_and_run_capture(
        r#"<?php
function isset_of(array $arr, string $k): bool {
    return isset($arr[$k]);
}
function key_exists_of(array $arr, string $k): bool {
    return array_key_exists($k, $arr);
}
$arr = ["a", "b"];
var_dump(isset_of($arr, "bogus"));
var_dump(key_exists_of($arr, "bogus"));
"#,
    );
    assert!(out.success);
    assert_eq!(out.stdout, "bool(false)\nbool(false)\n");
}

/// Verifies `isset($arr[$k])` answers `true` for a present, non-null value and `false`
/// for an absent key, once `$arr` has been promoted to runtime hash storage via a
/// dynamic (Mixed-typed key) write that the checker cannot statically prove is
/// string-keyed — so `$arr` stays `Array(Mixed)`, not `AssocArray`, and the probe must
/// go through `__rt_array_get_mixed_key`'s runtime storage-kind dispatch.
#[test]
fn test_indexed_array_mixed_key_write_then_isset_present_and_absent() {
    let out = compile_and_run_capture(
        r#"<?php
function set_key(array $arr, mixed $k, mixed $v): array {
    $arr[$k] = $v;
    return $arr;
}
function isset_of(array $arr, string $k): bool {
    return isset($arr[$k]);
}
$a = set_key([], "present", "value");
var_dump(isset_of($a, "present"));
var_dump(isset_of($a, "absent"));
"#,
    );
    assert!(out.success);
    assert_eq!(out.stdout, "bool(true)\nbool(false)\n");
}

/// The distinguishing semantic pair (per PHP): `array_key_exists()` is `true` for a key
/// whose stored value is `null`, while `isset()` is `false` for that same key (isset
/// requires present *and* non-null). This is why `array_key_exists`'s mixed-key runtime
/// path is a dedicated presence-only helper (`__rt_array_key_exists_mixed_key`,
/// `src/codegen_support/runtime/arrays/array_key_exists_mixed_key.rs`) rather than a
/// reuse of `__rt_array_get_mixed_key` plus an is-null check (which is exactly how
/// `isset`'s own probe is built, and exactly why it must answer differently here) — a
/// design that answers `array_key_exists` from `is_null` would get this pair backwards.
#[test]
fn test_indexed_array_mixed_key_null_value_distinguishes_key_exists_from_isset() {
    let out = compile_and_run_capture(
        r#"<?php
function set_key(array $arr, mixed $k, mixed $v): array {
    $arr[$k] = $v;
    return $arr;
}
function isset_of(array $arr, string $k): bool {
    return isset($arr[$k]);
}
function key_exists_of(array $arr, string $k): bool {
    return array_key_exists($k, $arr);
}
$a = set_key([], "k", null);
var_dump(key_exists_of($a, "k"));
var_dump(isset_of($a, "k"));
"#,
    );
    assert!(out.success);
    assert_eq!(out.stdout, "bool(true)\nbool(false)\n");
}

/// Verifies an `isset()` probe over a temporary array receiver normalizes a boxed runtime key
/// instead of treating the Mixed-cell pointer itself as a packed-array integer offset.
#[test]
fn test_temporary_indexed_array_isset_accepts_runtime_mixed_key() {
    let out = compile_and_run_capture(
        r#"<?php
function values(): array {
    return ["zero", "one"];
}
function probe(mixed $key): bool {
    return isset(values()[$key]);
}
var_dump(probe(1));
var_dump(probe("1"));
var_dump(probe("missing"));
"#,
    );
    assert!(out.success);
    assert_eq!(out.stdout, "bool(true)\nbool(true)\nbool(false)\n");
}

/// Verifies that `isset` keeps dynamic iteration and string keys on the generic PHP array-key
/// path instead of requiring the backend's packed-array integer probe.
#[test]
fn test_isset_array_offset_accepts_dynamic_iteration_and_string_keys() {
    let out = compile_and_run_capture(
        r#"<?php
function table_probe(array $headers, array $rows): bool {
    foreach ($headers as $i => $header) {
        foreach ($rows as $row) {
            if (isset($row[$i])) {
                return true;
            }
        }
    }
    return false;
}
function path_probe(string $id, array $path): bool {
    return isset($path[$id]);
}
function config_probe(string $key, array $config): bool {
    return isset($config[$key]);
}
var_dump(table_probe(["header"], [["value"]]));
var_dump(path_probe("id", ["id" => true]));
var_dump(config_probe("missing", []));
"#,
    );
    assert!(out.success);
    assert_eq!(out.stdout, "bool(true)\nbool(true)\nbool(false)\n");
}

/// Verifies `array_key_exists($k, $arr)` answers `true`/`false` correctly for a
/// non-literal string key once `$arr` has been promoted to runtime hash storage via a
/// dynamic mixed-key write, while `$arr` stays statically `Array(Mixed)` (not
/// `AssocArray`) — the gap this test targets in
/// `src/codegen/lower_inst/builtins/arrays/key_exists.rs::lower_indexed_array_key_exists`.
#[test]
fn test_indexed_array_mixed_key_write_then_key_exists_present_and_absent() {
    let out = compile_and_run_capture(
        r#"<?php
function set_key(array $arr, mixed $k, mixed $v): array {
    $arr[$k] = $v;
    return $arr;
}
function key_exists_of(array $arr, string $k): bool {
    return array_key_exists($k, $arr);
}
$a = set_key([], "present", 1);
var_dump(key_exists_of($a, "present"));
var_dump(key_exists_of($a, "absent"));
"#,
    );
    assert!(out.success);
    assert_eq!(out.stdout, "bool(true)\nbool(false)\n");
}

/// Verifies `isset($arr[$intKey])` and `array_key_exists($intKey, $arr)` stay correct once
/// `$arr` has been promoted to runtime *hash* storage by a mixed-key write, while its static
/// type remains an indexed `Array(Mixed)`.
///
/// The mixed-key probes dispatch on the runtime storage kind, but the integer-key probes used
/// to be storage-kind-blind: they bounds-checked the index against the array header's first
/// word — which on hash storage is the live-entry COUNT, not a length — and then read
/// `[array + 24 + 8 * idx]` as if it were a packed element. On a hash header offset 24 holds
/// `head`, an insertion-order slot index, so `isset($a[0])` on a one-entry hash both passed the
/// bounds check and dereferenced that integer as a boxed `Mixed` pointer (SIGSEGV whenever
/// `head != 0`), and `array_key_exists(0, $a)` answered `true` for a key that does not exist.
#[test]
fn test_indexed_array_int_key_probe_after_runtime_hash_promotion() {
    let out = compile_and_run_capture(
        r#"<?php
function set_key(array $arr, mixed $k, mixed $v): array {
    $arr[$k] = $v;
    return $arr;
}
function isset_of(array $arr, int $k): bool {
    return isset($arr[$k]);
}
function key_exists_of(array $arr, int $k): bool {
    return array_key_exists($k, $arr);
}
$a = set_key([], "present", "value");
var_dump(isset_of($a, 0));
var_dump(key_exists_of($a, 0));
$b = set_key([], 7, "seven");
var_dump(isset_of($b, 7));
var_dump(key_exists_of($b, 7));
var_dump(isset_of($b, 0));
var_dump(key_exists_of($b, 0));
"#,
    );
    assert!(out.success);
    assert_eq!(
        out.stdout,
        "bool(false)\nbool(false)\nbool(true)\nbool(true)\nbool(false)\nbool(false)\n"
    );
}

/// Verifies PHP's numeric-string array-key coercion holds through the mixed-key probes on
/// packed storage: `"1"` is the *integer* key 1 (present), while `"0123"`, `"-1"`, `"3"` and
/// `"foo"` are all absent — `"0123"` because a leading zero makes it a genuine string key,
/// `"-1"` and `"3"` because they coerce to out-of-range integer keys.
///
/// This is the only test that reaches the new helper's packed-storage *found* branch: every
/// other packed probe in this file asserts absence, so a helper that always answered
/// "not found" on kind-2 storage would otherwise still be green.
#[test]
fn test_packed_indexed_array_numeric_string_key_probes_coerce_like_php() {
    let out = compile_and_run_capture(
        r#"<?php
function isset_of(array $arr, string $k): bool {
    return isset($arr[$k]);
}
function key_exists_of(array $arr, string $k): bool {
    return array_key_exists($k, $arr);
}
$p = [10, 20, 30];
foreach (["1", "0123", "-1", "3", "foo"] as $k) {
    echo $k, "=", isset_of($p, $k) ? "1" : "0", key_exists_of($p, $k) ? "1" : "0", "\n";
}
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1=11\n0123=00\n-1=00\n3=00\nfoo=00\n");
}

/// Verifies a `Mixed`-typed key that holds a runtime *float* truncates toward zero into an
/// integer key, exactly as PHP casts a float array key — `isset($a[2.7])` finds key 2.
///
/// `materialize_mixed_hash_key_{aarch64,x86_64}` had no float arm, so tag 2 fell into the
/// "unsupported tag" fallback and normalized to integer key **0**, silently probing the
/// wrong slot. The same test also pins a `Mixed` key holding a runtime *string*, which is
/// the case the isset probe's `Mixed`/`Union` widening exists for in the first place.
#[test]
fn test_mixed_key_holding_float_truncates_and_holding_string_resolves() {
    let out = compile_and_run_capture(
        r#"<?php
function set_key(array $arr, mixed $k, mixed $v): array {
    $arr[$k] = $v;
    return $arr;
}
function isset_m(array $arr, mixed $k): bool {
    return isset($arr[$k]);
}
function key_exists_m(array $arr, mixed $k): bool {
    return array_key_exists($k, $arr);
}
$a = set_key([], 2, "two");
var_dump(isset_m($a, 2.7));
$b = set_key([], "s", "v");
var_dump(isset_m($b, "s"));
var_dump(isset_m($b, "nope"));
var_dump(key_exists_m($b, "s"));
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "bool(true)\nbool(true)\nbool(false)\nbool(true)\n"
    );
}

/// Verifies the `array_key_exists`-vs-`isset` split for a null *element of packed storage*.
///
/// The sibling test above pins this on hash storage, which takes `__rt_hash_get`'s found
/// flag; packed storage takes a completely different branch (a bounds check plus an element
/// null probe), so it needs its own coverage: a null element is **present** for
/// `array_key_exists` and **absent** for `isset`.
#[test]
fn test_packed_indexed_array_null_element_distinguishes_key_exists_from_isset() {
    let out = compile_and_run_capture(
        r#"<?php
function isset_i(array $arr, int $k): bool {
    return isset($arr[$k]);
}
function key_exists_i(array $arr, int $k): bool {
    return array_key_exists($k, $arr);
}
$p = [1, null, 3];
var_dump(key_exists_i($p, 1));
var_dump(isset_i($p, 1));
var_dump(key_exists_i($p, 9));
var_dump(isset_i($p, 9));
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "bool(true)\nbool(false)\nbool(false)\nbool(false)\n"
    );
}

/// Verifies `isset()` stays silent on a missing mixed key while a plain read of the same
/// missing key still warns — the two probes deliberately lower to different ops
/// (`Op::ArrayGetMixedKeySilent` vs `Op::ArrayGetMixedKey`), and nothing else pins that
/// split, so a future refactor that unified them would go unnoticed.
#[test]
fn test_isset_mixed_key_is_silent_while_read_of_missing_key_warns() {
    let quiet = compile_and_run_capture(
        r#"<?php
function set_key(array $arr, mixed $k, mixed $v): array {
    $arr[$k] = $v;
    return $arr;
}
function isset_of(array $arr, string $k): bool {
    return isset($arr[$k]);
}
$a = set_key([], "present", "value");
var_dump(isset_of($a, "absent"));
"#,
    );
    assert!(quiet.success, "program failed: {}", quiet.stderr);
    assert_eq!(quiet.stdout, "bool(false)\n");
    assert!(
        !quiet.stderr.contains("Undefined array key"),
        "isset() must never emit an undefined-array-key warning, got: {}",
        quiet.stderr
    );

    let noisy = compile_and_run_capture(
        r#"<?php
function set_key(array $arr, mixed $k, mixed $v): array {
    $arr[$k] = $v;
    return $arr;
}
function read_of(array $arr, string $k): mixed {
    return $arr[$k];
}
$a = set_key([], "present", "value");
var_dump(read_of($a, "absent"));
"#,
    );
    assert!(noisy.success, "program failed: {}", noisy.stderr);
    assert!(
        noisy.stderr.contains("Undefined array key"),
        "a plain read of a missing key must still warn, got: {}",
        noisy.stderr
    );
}

/// Nullable integer keys preserve their integer payload or normalize null to the empty string.
/// TaggedScalar storage must be decoded as an inline pair, never as a Mixed cell pointer.
#[test]
fn test_isset_with_nullable_int_key_stays_on_the_integer_path() {
    let out = compile_and_run_capture(
        r#"<?php
function isset_of(array $arr, ?int $k): bool {
    return isset($arr[$k]);
}
$p = [10, 20, 30];
var_dump(isset_of($p, 1));
var_dump(isset_of($p, 7));
var_dump(isset_of($p, null));
$map = ['' => 9, 0 => 10, 1 => null];
var_dump(isset_of($map, null));
var_dump(isset_of($map, 0));
var_dump(isset_of($map, 1));
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "bool(true)\nbool(false)\nbool(false)\nbool(true)\nbool(true)\nbool(false)\n");
}

/// Reads, writes and unset share nullable key normalization without conflating null with zero.
#[test]
fn test_nullable_int_hash_key_read_write_and_unset() {
    let source = r#"<?php
function useNullableKey(array $items, ?int $key): void {
    echo $items[$key], ':';
    $items[$key] = 'changed';
    echo $items[$key], ':';
    unset($items[$key]);
    echo isset($items[$key]) ? 'bad' : 'gone';
    echo '|';
}
$items = ['' => 'empty', 0 => 'zero', -2 => 'negative'];
useNullableKey($items, null);
useNullableKey($items, 0);
useNullableKey($items, -2);
echo $items[''], ':', $items[0], ':', $items[-2];
unset($items);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "empty:changed:gone|zero:changed:gone|negative:changed:gone|empty:zero:negative");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies the mixed-key probes and reads do not leak *per evaluation*.
///
/// `__rt_array_get_mixed_key` hands back an *owned* Mixed cell (it boxes the element into a
/// fresh cell — even a miss returns a boxed null — or increfs an already-boxed one), so both
/// the `isset` probe and a plain `$arr[$key]` read own a reference. Neither op was classified
/// as an owning container read, and the probe stored its cell nowhere, so every evaluation
/// leaked one cell.
///
/// The assertion is deliberately a *scaling* one rather than `leak summary: clean`: the
/// mixed-key **write** that builds the fixture (`$arr[$k] = $v`) has its own pre-existing
/// per-call leak, which a clean-heap assertion would trip over and which would mask this
/// test's actual subject. Running the identical program at two loop counts holds that
/// constant baseline fixed, so any residual growth is attributable to the probes and reads
/// alone — a per-evaluation leak shows up as a difference proportional to the extra
/// iterations, and nothing else can.
#[test]
fn test_mixed_key_probe_and_read_do_not_leak_per_evaluation() {
    /// Compiles the requested mixed-key workload and reads its remaining live-block counter.
    fn live_blocks(iterations: usize) -> u64 {
        let source = format!(
            r#"<?php
function set_key(array $arr, mixed $k, mixed $v): array {{
    $arr[$k] = $v;
    return $arr;
}}
function isset_of(array $arr, string $k): bool {{
    return isset($arr[$k]);
}}
function read_of(array $arr, string $k): mixed {{
    return $arr[$k];
}}
$a = set_key([], "present", "value");
$hits = 0;
for ($i = 0; $i < {}; $i++) {{
    if (isset_of($a, "present")) {{
        $hits++;
    }}
    if (isset_of($a, "absent")) {{
        $hits++;
    }}
    $v = read_of($a, "present");
}}
echo $hits;
"#,
            iterations
        );
        let out = compile_and_run_with_heap_debug(&source);
        assert!(out.success, "program failed: {}", out.stderr);
        assert_eq!(out.stdout, iterations.to_string());
        let summary = out
            .stderr
            .lines()
            .find(|line| line.contains("leak summary"))
            .unwrap_or_else(|| panic!("no heap-debug leak summary in: {}", out.stderr))
            .to_string();
        if summary.contains("clean") {
            return 0;
        }
        summary
            .split("live_blocks=")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|count| count.parse().ok())
            .unwrap_or_else(|| panic!("unparsable heap-debug leak summary: {}", summary))
    }

    let few = live_blocks(8);
    let many = live_blocks(256);
    assert_eq!(
        few, many,
        "mixed-key probes/reads leak per evaluation: 8 iterations left {} live blocks and \
         256 iterations left {} — the growth scales with the loop, so each probe or read is \
         leaking the boxed Mixed cell it owns",
        few, many
    );
}

/// Verifies a nested append through a *static property* actually appends.
///
/// `self::$b[$k][] = $v` was a silent miscompile: the append was dropped and the bucket was
/// OVERWRITTEN with the single value, i.e. it compiled as `self::$b[$k] = $v`. A statement
/// whose LHS contains `::` is claimed by `try_parse_scoped_property_assignment`, which strips
/// the trailing `[]` before parsing the target — so the parsed target is an `ExprKind::ArrayAccess`
/// and the `if is_append` guard, which sits only on the bare `StaticPropertyAccess` arm
/// (handling `self::$b[] = $v`), can never match it. The plain `ArrayAccess` arm that caught it
/// instead ignored `is_append` entirely. Nothing downstream recovered the append, and no test
/// covered the shape.
#[test]
fn test_static_property_nested_append_actually_appends() {
    let out = compile_and_run_capture(
        r#"<?php
class Bag {
    public static array $b = [];

    public static function add(int $v): void {
        self::$b[0][] = $v;
    }
}
Bag::$b[0] = [];
Bag::add(1);
Bag::add(2);
Bag::add(3);
echo count(Bag::$b[0]), ":", Bag::$b[0][0], Bag::$b[0][1], Bag::$b[0][2], "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "3:123\n");
}

/// Verifies PHP's auto-vivification of a nested append into a key that does not exist yet.
///
/// `$g = []; $g["k"][] = 1;` used to print `count() == 0`: the parser desugars every nested
/// append into a read/push/write-back triple, and nothing created the missing inner array the
/// way PHP does. The read of a missing key came back as a boxed null, and the append then
/// silently DROPPED the value. This is the single most common grouping idiom in PHP, and it
/// lost every row of every new bucket.
#[test]
fn test_nested_append_auto_vivifies_a_missing_bucket() {
    let out = compile_and_run_capture(
        r#"<?php
$g = [];
$g["k"][] = 1;
$g["k"][] = 2;
$g["j"][] = 9;
echo count($g), "|", count($g["k"]), "|", $g["k"][0], $g["k"][1], "|", count($g["j"]), "|", $g["j"][0], "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "2|2|12|1|9\n");
}

/// Verifies an initially empty indexed outer array is inferred as an array of
/// arrays when PHP auto-vivifies an integer-keyed nested append.
#[test]
fn test_indexed_nested_append_auto_vivifies_empty_outer_array() {
    let out = compile_and_run_capture(
        r#"<?php
$groups = [];
$groups[0][] = 1;
$groups[0][] = 2;
echo count($groups[0]), ":", $groups[0][0], $groups[0][1], "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "2:12\n");
}

/// Verifies a stabilized dynamic integer key uses the same indexed
/// auto-vivification path and is evaluated once.
#[test]
fn test_indexed_nested_append_auto_vivifies_dynamic_key() {
    let out = compile_and_run_capture(
        r#"<?php
$groups = [];
$key = 1;
$groups[$key][] = 7;
$groups[$key][] = 8;
echo count($groups[1]), ":", $groups[1][0], $groups[1][1], "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "2:78\n");
}

/// Verifies nested append probing preserves a runtime Mixed key on an indexed outer array before
/// auto-vivifying the missing bucket.
#[test]
fn test_indexed_nested_append_auto_vivifies_runtime_mixed_key() {
    let out = compile_and_run_capture(
        r#"<?php
function append_value(array $groups, mixed $key, int $value): array {
    $groups[$key][] = $value;
    return $groups;
}
$groups = append_value([], "alpha", 7);
$groups = append_value($groups, "alpha", 8);
echo count($groups["alpha"]), ":", $groups["alpha"][0], $groups["alpha"][1], "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "2:78\n");
}

/// Negative control for the nested-append fusion: copy-on-write must still fire when the bucket
/// is genuinely shared.
///
/// The fusion makes the append mutate the bucket *in place* by nulling the container slot between
/// the read and the push, so the bucket's refcount drops to one. That is only sound because a
/// bucket the user also holds a reference to still has a count above one, and copy-on-write still
/// splits it. If this test ever prints `2:2` instead of `1:2`, the fusion has silently broken PHP
/// value semantics — which no amount of speed would justify.
#[test]
fn test_nested_append_still_copies_a_shared_bucket() {
    let out = compile_and_run_capture(
        r#"<?php
$a = ["k" => [1]];
$c = $a["k"];
$a["k"][] = 2;
echo count($c), ":", count($a["k"]), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1:2\n");
}

/// Verifies the same nested-append COW hand-off for an integer-keyed outer array.
///
/// Indexed and associative containers share PHP value semantics: detaching the outer slot may
/// make an unaliased bucket unique, but an independently held bucket value must still force the
/// append to split. This pins the indexed `SlotDetach` path specifically.
#[test]
fn test_indexed_nested_append_still_copies_a_shared_bucket() {
    let out = compile_and_run_capture(
        r#"<?php
$groups = [];
$groups[0][] = 1;
$copy = $groups[0];
$groups[0][] = 2;
echo count($copy), ":", count($groups[0]), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1:2\n");
}

/// Verifies an indexed-array bucket read creates an independent PHP array owner.
///
/// This is the primitive COW contract used by nested append: appending through the copied local
/// must split it from the bucket still stored in the outer array.
#[test]
fn test_indexed_bucket_read_still_copies_before_direct_append() {
    let out = compile_and_run_capture(
        r#"<?php
$groups = [[1]];
$copy = $groups[0];
$copy[] = 2;
echo count($groups[0]), ":", count($copy), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1:2\n");
}

/// Complexity gate: appending into one bucket must allocate a number of blocks that grows
/// *linearly* with the number of rows.
///
/// Before the fusion, the read left the bucket owned twice (the container slot and the append
/// temporary), so every push copy-on-write cloned the whole bucket — O(length) per push, O(n^2)
/// overall. The assertion is deliberately a ratio rather than an absolute bound: one allocation
/// per push is inherent (each value is boxed into the bucket's Mixed storage), so any fixed
/// ceiling would fail on a correct build. Quadratic growth would show up as roughly a 16x
/// increase for 4x the rows; linear growth stays near 4x.
#[test]
fn test_nested_append_into_one_bucket_is_linear_not_quadratic() {
    /// Compiles the requested nested-append workload and reads its allocation counter.
    fn allocs(rows: usize) -> u64 {
        let source = format!(
            r#"<?php
$g = [];
for ($i = 0; $i < {}; $i++) {{
    $g["k"][] = $i;
}}
echo count($g["k"]);
"#,
            rows
        );
        let out = compile_and_run_with_gc_stats(&source);
        assert!(out.success, "program failed: {}", out.stderr);
        assert_eq!(out.stdout, rows.to_string());
        let (allocs, frees) = parse_gc_stats(&out.stderr);
        assert_eq!(
            allocs, frees,
            "nested append leaks: {} allocs vs {} frees at {} rows",
            allocs, frees, rows
        );
        allocs
    }

    let small = allocs(250);
    let large = allocs(1000);
    assert!(
        large < small * 5,
        "nested append is super-linear: 250 rows allocated {} blocks, 1000 rows allocated {} \
         (a linear build lands near 4x; a copy-on-write clone per push lands near 16x)",
        small,
        large
    );
}

/// Verifies a mixed-key write into a still-typed indexed array does not destroy the array.
///
/// `$a[$k] = $v` with a `mixed` key routes to `__rt_array_set_mixed_key`. For an in-bounds
/// integer key that lands on packed storage, it called `__rt_array_set_mixed`, which re-stamps the
/// destination's `value_type` to 7 (boxed Mixed) and its slot width to 8 — but never converted the
/// slots ALREADY in the array. So `[1, 2, 3]` came back with slot 0 holding a real Mixed cell and
/// slots 1 and 2 still holding the raw integers 2 and 3, behind a header claiming all three were
/// cell pointers. Reading `$a[1]` dereferenced the integer `2` as an address and **segfaulted**;
/// only the element just written could be read back.
///
/// The key's static type is the whole trigger: a `mixed` key corrupts, an `int` key does not. The
/// fix widens the destination through `__rt_array_to_mixed` before the write, exactly as the
/// Mixed-append lowering already did.
#[test]
fn test_mixed_key_write_into_typed_indexed_array_preserves_the_other_elements() {
    let out = compile_and_run_capture(
        r#"<?php
function set_at(array $a, mixed $k, mixed $v): array {
    $a[$k] = $v;
    return $a;
}
function set_at_str(array $a, mixed $k, mixed $v): array {
    $a[$k] = $v;
    return $a;
}
$ints = set_at([1, 2, 3], 0, 99);
echo $ints[0], ",", $ints[1], ",", $ints[2], "\n";

$strs = set_at_str(["a", "b", "c"], 0, "z");
echo $strs[0], ",", $strs[1], ",", $strs[2], "\n";

$mid = set_at([1, 2, 3, 4, 5], 2, 77);
echo $mid[0], ",", $mid[1], ",", $mid[2], ",", $mid[3], ",", $mid[4], "\n";

$appended = set_at([1, 2], 2, 3);
echo count($appended), ":", $appended[0], $appended[1], $appended[2], "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "99,2,3\nz,b,c\n1,2,77,4,5\n3:123\n"
    );
}

/// Negative control for the widening fix above: the caller's array must not be mutated.
///
/// A mixed-key write into an array the caller still holds has to copy-on-write split it, exactly
/// as PHP's by-value array semantics require. Widening the destination to boxed Mixed slots must
/// not turn that split into an in-place rewrite of the caller's own storage.
#[test]
fn test_mixed_key_write_still_copies_an_aliased_source_array() {
    let out = compile_and_run_capture(
        r#"<?php
function set_at(array $a, mixed $k, mixed $v): array {
    $a[$k] = $v;
    return $a;
}
$src = [1, 2, 3];
$copy = set_at($src, 0, 99);
echo $src[0], $src[1], $src[2], ":", $copy[0], $copy[1], $copy[2], "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "123:9923\n");
}

/// Verifies hash storage hidden behind a static `Array(Mixed)` type is released by runtime kind.
///
/// A boxed string key promotes indexed storage to a hash without changing the EIR result type.
/// Releasing that value through the indexed deep-free walker stranded the hash plus its key/value
/// children at refcount zero, leaking three blocks per rebuild cycle.
#[test]
fn test_mixed_key_write_promotion_keeps_the_refcount_ledger_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function write_key(array $array, mixed $key, mixed $value): array {
    $array[$key] = $value;
    return $array;
}
$result = [];
for ($i = 0; $i < 64; $i++) {
    $result = write_key([], "name", $i);
    $result = write_key($result, 0, $i);
}
echo $result["name"], ":", $result[0];
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "63:63");
}

// --- Issue #526: chained subscript read with a miss on the FIRST index ---

/// Regression for issue #526: a chained subscript read whose FIRST index misses
/// must warn and propagate null instead of dereferencing the scalar null
/// sentinel as an array pointer (historical SIGSEGV in the outer length load).
#[test]
fn test_chained_read_first_index_miss_warns_and_yields_null() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [];
for ($i = 0; $i < 3; $i++) { $a[] = ['kw', 'word' . $i]; }
$x = (string) $a[7][1];
echo 'x=' . $x . "\n";
echo 'done' . "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "x=\ndone\n");
    assert!(out.stderr.contains("Warning: Undefined array key 7"));
}

/// Guard for issue #526: the already-working second-index-miss path keeps its
/// behavior — one warning, empty result, exit 0.
#[test]
fn test_chained_read_second_index_miss_still_warns_and_yields_null() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [];
for ($i = 0; $i < 3; $i++) { $a[] = ['kw', 'word' . $i]; }
$x = (string) $a[1][7];
echo 'x=' . $x . "\n";
echo 'done' . "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "x=\ndone\n");
    assert!(out.stderr.contains("Warning: Undefined array key 7"));
}

/// Regression for issue #526: the crashing chained miss must leave the heap
/// clean — the sentinel-null container must not enter refcount traffic.
#[test]
fn test_chained_read_first_index_miss_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$a = [];
for ($i = 0; $i < 3; $i++) { $a[] = ['kw', 'word' . $i]; }
$x = (string) $a[7][1];
echo 'x=' . $x . "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "x=\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// Verifies PHP's by-value array parameter semantics: mutating an `array` parameter must NOT
/// mutate the caller's array.
///
/// elephc passed array arguments as a `+0` BORROW: the parameter slot held the caller's pointer
/// without ever incrementing its refcount, so `__rt_array_ensure_unique` — which only splits at
/// refcount >= 2 — stayed inert and every write in the callee landed straight in the CALLER's
/// storage. `function f(array $a) { $a[] = 1; }` modified the caller's array, on all three write
/// paths (mixed key, int key, append).
///
/// Each caller-side assertion below LAUNDERS its read through a function call. That is not
/// stylistic: a direct `$src[0]` after the call is CONSTANT-FOLDED — the optimizer folds the
/// literal, correctly assuming by-value semantics — so it prints the right answer while the
/// runtime mutates underneath. A test written with direct reads passes against the bug.
#[test]
fn test_array_parameters_are_passed_by_value() {
    let out = compile_and_run_capture(
        r#"<?php
function set_mixed(array $a, mixed $k, mixed $v): array {
    $a[$k] = $v;
    return $a;
}
function set_int(array $a, int $k, int $v): array {
    $a[$k] = $v;
    return $a;
}
function push_it(array $a, int $v): array {
    $a[] = $v;
    return $a;
}
function first_of(array $a): int {
    return $a[0];
}
function len_of(array $a): int {
    return count($a);
}

$m = [1, 2, 3];
$rm = set_mixed($m, 0, 99);
echo first_of($m), ":", first_of($rm), "\n";

$i = [1, 2, 3];
$ri = set_int($i, 0, 99);
echo first_of($i), ":", first_of($ri), "\n";

$p = [1, 2, 3];
$rp = push_it($p, 4);
echo len_of($p), ":", len_of($rp), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1:99\n1:99\n3:4\n");
}

/// Verifies the by-value parameter privatization keeps the refcount ledger balanced.
///
/// The privatized shadow slot holds a genuine `+1`, consumed either by the copy-on-write split's
/// raw decrement or by the epilogue release — never both, never neither. Two shapes used to die
/// outright with `heap debug detected bad refcount` (a use-after-free): a parameter merely READ in
/// a loop (an inliner bug — its cleanup exclusion was a no-op, so the host released a borrow it
/// never acquired), and a parameter mutated and returned.
#[test]
fn test_array_parameter_passing_keeps_the_refcount_ledger_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function read_only(array $a): int {
    return count($a);
}
function mutate_and_return(array $a): array {
    $a[] = 9;
    return $a;
}
function mutate_and_discard(array $a): int {
    $a[] = 9;
    return count($a);
}
$src = [1, 2, 3];
$total = 0;
for ($i = 0; $i < 8; $i++) {
    $total += read_only($src);
    $kept = mutate_and_return($src);
    $total += mutate_and_discard($src);
    $fresh = mutate_and_return([7, 8]);
    $total += count($kept) + count($fresh);
}
echo $total, ":", count($src);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "112:3");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// Verifies a generic `array` parameter hint joins over ALL its call sites, not just the first.
///
/// A bare `array` hint resolves to `Array(Mixed)` and is then specialized to the first call site's
/// concrete element type. That narrowing was never joined with later calls, and the widening
/// machinery that exists for exactly this (`union_param_type`) was gated on `!declared_params[i]`
/// — which excludes `array`, because `array` is, technically, declared. So `first_of` pinned to
/// `Array(Int)` on its first call, its body was code-generated for raw integer slots, and a later
/// `Array(Mixed)` argument (whose slots hold boxed cell POINTERS) was accepted silently and read
/// back as a raw scalar: it printed a pointer.
///
/// The tell was order-dependence — calling `first_of($mixed)` FIRST made both calls correct. This
/// test pins the buggy order.
#[test]
fn test_generic_array_param_widens_across_call_sites() {
    let out = compile_and_run_capture(
        r#"<?php
function widen(array $a, mixed $k, mixed $v): array {
    $b = $a;
    $b[$k] = $v;
    return $b;
}
function first_of(array $a): int {
    return $a[0];
}
$ints = [1, 2, 3];
$mixed = widen($ints, 0, 99);
echo first_of($ints), ":", first_of($mixed), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1:99\n");
}

/// Verifies a plain read `$a[$k]` on an `Array(_)` receiver promoted to hash storage does not
/// crash.
///
/// `Op::ArrayGet`'s codegen walked the packed payload unconditionally. An `Array(_)`-typed local
/// can be HASH-backed at runtime — a mixed-key write promotes the storage kind while the checker
/// only promotes the static type to `AssocArray` at a provably string-keyed write — so the read
/// bounds-checked the index against the hash header's live-entry COUNT and then read the header's
/// own fields as if they were elements. It SEGFAULTED. `Op::ArrayIsset` and `array_key_exists`
/// were given a storage-kind dispatch; `Op::ArrayGet` was not, and it is the one shape that
/// actually crashes.
#[test]
fn test_array_read_on_a_hash_promoted_receiver_does_not_crash() {
    let out = compile_and_run_capture(
        r#"<?php
function set_key(array $a, mixed $k, mixed $v): array {
    $a[$k] = $v;
    return $a;
}
function read_at(array $a, mixed $k): mixed {
    return $a[$k];
}
$promoted = set_key([], "foo", 42);
var_dump(read_at($promoted, 0));
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "NULL\n");
}

/// Verifies a `Mixed`-typed key reads the RIGHT element, on both storage kinds.
///
/// `$a[$k]` with a `mixed` key used to `str_to_i`-coerce the key before the read: `"foo"` became
/// `0` and the read silently returned element 0. The obvious fix — routing such a key to the
/// mixed-key op — was NOT taken, because that op retypes the read's RESULT to a boxed `Mixed`,
/// which breaks a downstream typed assignment like `Iterator $it = $this->iterators[$i]`. And that
/// is not a corner case: `$i++` lowers to `Op::IChecked*`, whose PHP result type is `Mixed`, so
/// EVERY incremented loop counter is statically `Mixed` from its second use on. (Widening it
/// naively regressed four `MultipleIterator` tests.)
///
/// Instead the key keeps `Op::ArrayGet` — whose result stays the array's element type — and is
/// simply no longer coerced; the codegen materializes it on both storage kinds. PHP's
/// numeric-string key rule then comes for free from `materialize_hash_key`: `"1"` IS the integer
/// key 1, while `"foo"` is a genuine string key, which never exists in packed storage.
#[test]
fn test_mixed_typed_key_reads_the_right_element() {
    let out = compile_and_run_capture(
        r#"<?php
function set_key(array $a, mixed $k, mixed $v): array {
    $a[$k] = $v;
    return $a;
}
function read_at(array $a, mixed $k): mixed {
    return $a[$k];
}
$promoted = set_key([], "foo", 42);
var_dump(read_at($promoted, "foo"));

$packed = [10, 20, 30];
var_dump(read_at($packed, "1"));
var_dump(read_at($packed, 2));
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "int(42)\nint(20)\nint(30)\n");
}

/// Verifies nested append auto-vivifies on an OBJECT-PROPERTY base, not just a local.
///
/// `$this->b[$k][] = $v` desugars to the same read/push/write-back triple as a local base, and hit
/// the same defect: nothing created the missing inner array, so the first push into every bucket
/// read back a boxed null and silently DROPPED the value. `count()` returned 0.
///
/// The fusion vivifies through the ordinary `PropertyArrayAssign` lowering — the very one the
/// group's own write-back uses — because the append temporary's checker type is the container's
/// VALUE type (typically `Mixed`), so assigning a bare `Array(Never)` literal into it would bypass
/// the boxing the storage expects and the bucket would segfault the moment it outgrew its initial
/// capacity. The growth case below pins exactly that.
///
/// A property base deliberately does NOT get `Op::SlotDetach`: that op republishes the possibly
/// rehashed container pointer through a LOCAL slot, and on a property the new pointer would never
/// reach the property. So the property base is correct but still quadratic.
#[test]
fn test_nested_append_vivifies_on_a_property_base() {
    let out = compile_and_run_capture(
        r#"<?php
class Bag {
    public array $b = [];

    public function add(string $k, int $v): void {
        $this->b[$k][] = $v;
    }
}
$bag = new Bag();
$bag->add("a", 1);
$bag->add("b", 2);
$bag->add("a", 3);
echo count($bag->b), ":", count($bag->b["a"]), ":", count($bag->b["b"]), "\n";

$grow = new Bag();
for ($i = 0; $i < 12; $i++) {
    $grow->add("k", $i);
}
echo count($grow->b["k"]), ":", $grow->b["k"][11], "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "2:2:1\n12:11\n");
}

/// Verifies nested append auto-vivifies every missing property-backed parent.
///
/// The additional subscript matters: `$this->listeners[$event][$priority][] = $listener`
/// first needs a bucket for `$event`, then one for `$priority`. A read/push/write-back
/// desugaring must not perform its initial read through the ordinary warning-producing array
/// access path, otherwise each first listener is both diagnosed as a missing key and appended to
/// a detached temporary. This is a general PHP array-write rule; listener registries are merely a
/// compact representative shape. Scalar payloads keep this regression focused on array-write
/// semantics; callable dispatch has independent coverage.
#[test]
fn test_nested_append_vivifies_multiple_property_backed_parents_without_warnings() {
    let out = compile_and_run_capture(
        r#"<?php
class ListenerRegistry {
    private array $listeners = [];

    public function add(string $event, string $payload, int $priority = 0): void {
        $this->listeners[$event][$priority][] = $payload;
    }

    public function render(string $event): string {
        $output = "";
        foreach ($this->listeners[$event] ?? [] as $listeners) {
            foreach ($listeners as $payload) {
                $output .= $payload;
            }
        }

        return $output;
    }
}

$registry = new ListenerRegistry();
$registry->add("request", "low", -10);
$registry->add("request", "high", 10);
$registry->add("request", "second", 10);
echo $registry->render("request");
"#,
    );

    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "lowhighsecond");
    assert!(
        !out.stderr.contains("Undefined array key"),
        "nested append must not read missing write parents: {}",
        out.stderr
    );
}

/// Verifies a nested property registry survives reverse key sorting.
///
/// This is the next generic operation after nested autovivification in a priority registry:
/// integer priorities are deliberately sparse and include both signs, so the outer bucket must
/// retain associative-array storage through `krsort()` rather than being traversed as a dense
/// indexed array.
#[test]
fn test_nested_property_priority_buckets_sort_without_missing_index_warnings() {
    let out = compile_and_run_capture(
        r#"<?php
class PriorityRegistry {
    private array $listeners = [];

    public function add(string $event, string $payload, int $priority): void {
        $this->listeners[$event][$priority][] = $payload;
    }

    public function render(string $event): string {
        krsort($this->listeners[$event]);
        $output = "";
        foreach ($this->listeners[$event] as $listeners) {
            foreach ($listeners as $payload) {
                $output .= $payload;
            }
        }

        return $output;
    }
}

$registry = new PriorityRegistry();
$registry->add("request", "low", -200);
$registry->add("request", "middle", 0);
$registry->add("request", "high", 200);
echo $registry->render("request");
"#,
    );

    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "highmiddlelow");
    assert!(
        !out.stderr.contains("Undefined array key"),
        "sorting sparse priority buckets must not scan missing indexes: {}",
        out.stderr
    );
}

/// Verifies a sorted nested registry can append through a by-reference bucket alias.
///
/// The shape is intentionally generic: priority buckets hold callback-shaped array values, are
/// traversed by reference, then copied into a second property through `$property[$key][]` by
/// reference. It protects the array layout and reference path independently of any framework.
#[test]
fn test_sorted_nested_property_registry_preserves_reference_appends() {
    let out = compile_and_run_capture(
        r#"<?php
class PriorityRegistry {
    private array $listeners = [];
    private array $optimized = [];

    public function add(string $event, callable|array $listener, int $priority): void {
        $this->listeners[$event][$priority][] = $listener;
    }

    public function optimize(string $event): int {
        krsort($this->listeners[$event]);
        $this->optimized[$event] = [];
        foreach ($this->listeners[$event] as &$listeners) {
            foreach ($listeners as &$listener) {
                $closure = &$this->optimized[$event][];
                $closure = $listener;
            }
        }

        return count($this->optimized[$event]);
    }
}

$registry = new PriorityRegistry();
$registry->add("request", ["first"], -200);
$registry->add("request", ["second"], 0);
$registry->add("request", ["third"], 200);
echo $registry->optimize("request");
"#,
    );

    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "3");
    assert!(
        !out.stderr.contains("Undefined array key"),
        "reference appends must not scan missing indexes: {}",
        out.stderr
    );
}

/// Verifies first-class callables retain sparse priority-bucket structure.
///
/// `$listener(...)` is PHP's first-class callable syntax. The registry is entered through the
/// dynamic execution boundary, then runs its compiled methods; converting callback-shaped array
/// values after sorting must not reinterpret the surrounding priority map as a dense array or
/// retain a detached append target.
#[test]
fn test_sorted_priority_buckets_survive_first_class_callable_conversion() {
    let _eval = with_eval();
    let out = compile_and_run_capture(
        r#"<?php
$opaque = $argc > 99 ? 'return null;' : '';
eval($opaque);

class CallbackTarget {
    public static int $calls = 0;

    public function handle(): void {
        self::$calls++;
    }
}

class PriorityRegistry {
    private array $listeners = [];
    private array $optimized = [];

    public function add(string $event, callable|array $listener, int $priority): void {
        $this->listeners[$event][$priority][] = $listener;
    }

    public function dispatch(string $event): string {
        krsort($this->listeners[$event]);
        $this->optimized[$event] = [];
        foreach ($this->listeners[$event] as &$listeners) {
            foreach ($listeners as &$listener) {
                $closure = &$this->optimized[$event][];
                if (is_array($listener) && isset($listener[0]) && $listener[0] instanceof Closure && 2 >= count($listener)) {
                    $closure = static function (...$args) use (&$listener, &$closure) {
                        if ($listener[0] instanceof Closure) {
                            $listener[0] = $listener[0]();
                            $listener[1] ??= "__invoke";
                        }
                        $closure = $listener(...);
                        $closure(...$args);
                    };
                } else {
                    $closure = $listener(...);
                }
            }
        }

        foreach ($this->optimized[$event] as $closure) {
            $closure();
        }

        return count($this->optimized[$event]).":".CallbackTarget::$calls;
    }
}

$registry = new PriorityRegistry();
echo eval('$registry->add("request", [static fn (): object => new CallbackTarget(), "handle"], -200);
    $registry->add("request", [static fn (): object => new CallbackTarget(), "handle"], 0);
    $registry->add("request", [static fn (): object => new CallbackTarget(), "handle"], 200);
    return $registry->dispatch("request");');
"#,
    );

    assert!(
        out.success,
        "program failed: stdout={:?}, stderr={}",
        out.stdout,
        out.stderr
    );
    assert_eq!(out.stdout, "3:3");
    assert!(
        !out.stderr.contains("Undefined array key"),
        "callable conversion must not scan missing indexes: {}",
        out.stderr
    );
}

/// Verifies a nested append that falls open to the read/push/write-back desugar (a property the
/// lowering sees as `Mixed`) vivifies its bucket silently, as PHP does: no "Undefined array key"
/// warning for the first write into a bucket.
#[test]
fn test_nested_append_fallback_vivifies_without_a_warning() {
    let out = compile_and_run_capture(
        r#"<?php
final class Tags {
    private array $tags = [];

    public function tag(string $type, string $id): void {
        $this->tags[$type][] = $id;
    }

    public function names(string $type): string {
        return implode(",", $this->tags[$type] ?? []);
    }
}
$tags = new Tags();
$tags->tag("greeter", "english");
$tags->tag("greeter", "spanish");
$tags->tag("logger", "stderr");
echo $tags->names("greeter"), "|", $tags->names("logger"), "|", $tags->names("none"), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "english,spanish|stderr|\n");
    assert!(!out.stderr.contains("Undefined array key"), "unexpected warning: {}", out.stderr);
}

/// Verifies the fallen-open nested append silences only its bucket fetch: an undefined key read
/// inside the bucket's key still warns, and before the right-hand side runs, as in PHP.
#[test]
fn test_nested_append_fallback_warns_for_a_read_in_its_key() {
    let out = compile_and_run_capture(
        r#"<?php
final class Tags {
    private array $tags = [];

    public function tag(array $keys, int $i): void {
        $this->tags[$keys[$i] . "k"][] = $this->value();
    }

    private function value(): string {
        echo "rhs\n";
        return "v";
    }

    public function count(): int {
        return count($this->tags["k"] ?? []);
    }
}
set_error_handler(function (int $no, string $message): bool {
    echo "warn: ", $message, "\n";
    return true;
});
$tags = new Tags();
$tags->tag(["a"], 5);
echo $tags->count(), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "warn: Undefined array key 5\nrhs\n1\n");
}

/// Verifies a nested append on a local evaluates a key that reads an element once: one warning
/// for the missing key, before the right-hand side, where the key's replay warned five times.
#[test]
fn test_nested_append_on_a_local_evaluates_an_element_read_key_once() {
    let out = compile_and_run_capture(
        r#"<?php
set_error_handler(function (int $no, string $message): bool {
    echo "warn: ", $message, "\n";
    return true;
});
function rhs(): int {
    echo "rhs\n";
    return 1;
}
$keys = ["a"];
$t = [];
$t[$keys[5] . "k"][] = rhs();
$t[$keys[5] . "k"][] = rhs();
echo count($t["k"]), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "warn: Undefined array key 5\nrhs\nwarn: Undefined array key 5\nrhs\n2\n");
}

/// Verifies nested append auto-vivifies on a STATIC-property base.
///
/// This shape needed two separate fixes. The parser was dropping the append outright —
/// `self::$b[$k][] = $v` compiled as `self::$b[$k] = $v`, overwriting the bucket — and once that
/// was routed through the desugar it inherited the missing auto-vivification and lost the first
/// row of every bucket instead. Both are fixed; this pins the pair.
#[test]
fn test_nested_append_vivifies_on_a_static_property_base() {
    let out = compile_and_run_capture(
        r#"<?php
class Registry {
    public static array $b = [];

    public static function add(int $k, int $v): void {
        self::$b[$k][] = $v;
    }
}
Registry::add(0, 1);
Registry::add(0, 2);
Registry::add(1, 9);
echo count(Registry::$b), ":", count(Registry::$b[0]), ":", count(Registry::$b[1]), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "2:2:1\n");
}

/// Negative control: a nested append on a property base must still copy-on-write a shared bucket.
#[test]
fn test_nested_append_on_a_property_base_still_copies_a_shared_bucket() {
    let out = compile_and_run_capture(
        r#"<?php
class Bag {
    public array $b = [];
}
$bag = new Bag();
$bag->b["k"] = [1];
$snapshot = $bag->b["k"];
$bag->b["k"][] = 2;
echo count($snapshot), ":", count($bag->b["k"]), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1:2\n");
}

/// Verifies a store into a `Mixed`-typed property BOXES its value.
///
/// An UNTYPED property becomes `Mixed` as soon as two different types are assigned to it (here
/// `$this->pos = 0` and `$this->pos = $this->pos + 1`). A `Mixed` slot holds a boxed cell — but
/// `Op::PropSet` was handed the value exactly as lowered, so `$this->pos = 0` wrote a RAW integer
/// into it, and reading it back dereferenced that integer as a cell pointer. `var_dump($this->pos)`
/// printed **NULL** right after assigning `0` to it.
///
/// This bug survived because ANOTHER bug masked it perfectly: the array-read path used to coerce a
/// `Mixed` key with `__rt_mixed_cast_int`, and casting that null cell gives `0` — so `$names[$this->pos]`
/// read element 0 and returned the right answer, by accident. Reading the key correctly is what
/// exposed it. Two bugs propping each other up.
#[test]
fn test_store_into_a_mixed_typed_property_is_boxed() {
    let out = compile_and_run_capture(
        r#"<?php
class Cursor {
    public $pos = 0;

    public function reset(): void {
        $this->pos = 0;
    }

    public function bump(): void {
        $this->pos = $this->pos + 1;
    }
}
$c = new Cursor();
var_dump($c->pos);
$c->reset();
var_dump($c->pos);
$c->bump();
var_dump($c->pos);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "int(0)\nint(0)\nint(1)\n");
}

/// The end-to-end shape the two bugs above conspired to hide: an untyped cursor property used as an
/// array index, advanced across calls. It is exactly `dir_readdir()`'s body in a stream wrapper.
#[test]
fn test_untyped_cursor_property_indexes_an_array_across_calls() {
    let out = compile_and_run_capture(
        r#"<?php
class Reader {
    public $pos = 0;

    public function next(): string {
        $names = ["a.txt", "b.txt"];
        if ($this->pos >= 2) {
            return "";
        }
        $n = $names[$this->pos];
        $this->pos = $this->pos + 1;
        return $n;
    }
}
$r = new Reader();
echo $r->next(), "|", $r->next(), "|", $r->next(), "|\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "a.txt|b.txt||\n");
}

/// A nullable-int array element (`?int` — `TaggedScalar`) has NO hash representation: neither
/// `hash_get` nor `hash_set` can materialize one. The storage-kind dispatch added to `ArrayGet`
/// emits its promoted-hash branch *speculatively* (an `Array(_)` local may be hash-backed at
/// runtime), and emitting it for such an element type does not sit unreached — it fails the whole
/// compilation with `unsupported EIR backend feature: hash_get value PHP type TaggedScalar`.
///
/// This shape lives in `ir_backend_smoke_test`, a binary the codegen suite does not cover, so it
/// went unseen until the x86_64 run. Anchor it here, in the suite that is actually run.
#[test]
fn test_nullable_int_array_elements_still_compile_after_kind_dispatch() {
    let out = compile_and_run_capture(
        r#"<?php
function maybe_int(int $x): ?int {
    if ($x) {
        return 7;
    }
    return null;
}
$a = [maybe_int(1), maybe_int(0)];
var_dump($a[0]);
var_dump($a[1]);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "int(7)\nNULL\n");
}

/// A loop body is lowered ONCE, against the local types that hold at loop ENTRY. An element write
/// whose value type does not fit the array's element type re-types the local to `Array(Mixed)` and
/// emits `Op::ArrayToMixed`, which at runtime REPLACES every element slot with a boxed Mixed cell.
/// Every op lowered ABOVE that write in the same body was therefore compiled against the OLD, raw
/// representation — right on iteration 1, reading a Mixed cell pointer as a raw value from
/// iteration 2 on. It is a back-edge-only bug: straight-line code and `if` branches are correct.
///
/// Here the inner array's push widens `$m` (element `Array(Int)` -> `Array(Mixed)`), so from the
/// second iteration `count($m[0])` read a boxed cell as an array header: `1 5 5 5` instead of
/// `1 2 3 4`. The loop lowerings now pre-widen loop-carried arrays in the preheader and re-lower
/// the body against the widened environment (`stmt::lower_loop_at_type_fixpoint`).
#[test]
fn test_loop_body_nested_push_widening_is_prewidened_in_preheader() {
    let out = compile_and_run_capture(
        r#"<?php $m = [[]]; for ($i = 0; $i < 4; $i++) { $m[0][] = $i; echo count($m[0]), " "; }
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1 2 3 4 ");
}

/// The same back-edge miscompile through a READ lowered above the widening point: `$b = $m[0]`
/// is compiled against `Array(Array(Int))`, but the `$m[1] = "s"` below it converts `$m`'s slots to
/// boxed Mixed cells. From iteration 2 the read handed `count()` a Mixed cell instead of the inner
/// array, so the count drifted (`3 4 4` instead of `3 3 3`).
#[test]
fn test_loop_body_read_above_widening_point_sees_widened_array() {
    let out = compile_and_run_capture(
        r#"<?php $m = [[1,2,3]]; for ($i = 0; $i < 3; $i++) { $b = $m[0]; echo count($b), " "; $m[1] = "s"; }
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "3 3 3 ");
}

/// The write-side of the same bug, and its worst outcome: `$m[0] = 9` is lowered as a raw int store
/// into an `Array(Int)` slot, but `$m[1] = "s"` below it re-typed `$m` to `Array(Mixed)`. From
/// iteration 2 the int store overwrote a live Mixed cell POINTER with the scalar 9, and the trailing
/// `var_dump($m[0])` dereferenced it — SIGSEGV (exit 139), not merely a wrong value.
#[test]
fn test_loop_body_scalar_write_above_widening_point_does_not_segfault() {
    let out = compile_and_run_capture(
        r#"<?php $m = [1,2,3]; for ($i = 0; $i < 3; $i++) { $m[0] = 9; $m[1] = "s"; } var_dump($m[0]);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "int(9)\n");
}

/// The fixed point must hold for every loop lowering, not just `for`, and the preheader conversion
/// must be idempotent: an inner loop's preheader re-runs on every outer iteration, and
/// `__rt_array_to_mixed` re-stamps an already-Mixed array without re-boxing its slots. The zero-trip
/// case is covered too: code after the loop is compiled against `Array(Mixed)` whether or not the
/// body ever ran, so the array has to be converted even when the loop does not execute.
#[test]
fn test_loop_array_prewidening_covers_while_do_foreach_nested_and_zero_trip() {
    let out = compile_and_run_capture(
        r#"<?php
$m = [1,2,3];
for ($i = 0; $i < 3; $i++) {
    for ($j = 0; $j < 2; $j++) { $m[0] = $i; $m[1] = "s$j"; }
    echo $m[0], "|", $m[1], " ";
}
echo "\n";
$z = [1,2,3];
for ($i = 0; $i < 0; $i++) { $z[1] = "s"; }
var_dump($z[0]);
$w = [1,2,3];
$k = 0;
while ($k < 3) { echo $w[0], " "; $w[0] = "x"; $k++; }
echo "\n";
$d = [1,2,3];
$n = 0;
do { echo $d[1], " "; $d[1] = "y"; $n++; } while ($n < 3);
echo "\n";
$f = [1,2,3];
foreach ([0,1] as $ignored) { echo $f[0], " "; $f[0] = "z"; }
echo "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "0|s1 1|s1 2|s1 \nint(1)\n1 x x \n2 y y \n1 z \n"
    );
}

// --- `if` arm-exit type join: an element write widens an array on ONE arm only ---
//
// Every array below is built from a PARAMETER on purpose. An array built from a plain literal is
// const-folded — `echo $m[0]` lowers to `const_i64 1` — so a literal-only fixture would pass
// VACUOUSLY without ever exercising the widened representation. A helper returning `array` is the
// other trap: it yields `Array(Mixed)`, which is already boxed and hides the bug too.

/// A bare `if` with NO else, and a read after it. The then-arm's element write re-types `$m` to
/// `Array(Mixed)` — which at runtime replaces every element slot with a boxed cell pointer — and
/// that type fact used to leak straight past the arm split into the implicit else and into the
/// code after the `if` (the tail-sinking pass copies it into every fall-through arm). On the
/// `f(0)` call the array is still raw, so the boxed read dereferenced a raw integer: the second
/// line of output was silently lost.
#[test]
fn test_if_then_arm_array_widening_does_not_leak_into_implicit_else() {
    let out = compile_and_run_capture(
        r#"<?php
function f(int $c): void {
    $m = [$c, 2, 3];
    if ($c > 0) { $m[1] = "s"; }
    echo $m[0], "\n";
}
f(1);
f(0);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1\n0\n");
}

/// The else arm REBUILDS the array, so no conversion placed in a dominator of the `if` could ever
/// fix it: whatever the preheader (or the block before the `if`) converts, `$m = [...]` overwrites
/// with a fresh, concretely-typed array. The conversion has to live on the arm's own exit edge.
#[test]
fn test_if_else_arm_rebuilt_array_is_converted_on_its_own_exit_edge() {
    let out = compile_and_run_capture(
        r#"<?php
function f(int $c): void {
    $m = [$c, 2, 3];
    if ($c > 0) { $m[1] = "s"; } else { $m = [$c + 7, $c + 8, $c + 9]; }
    echo $m[0], "|", $m[1], "\n";
}
f(1);
f(0);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1|s\n7|8\n");
}

/// The same defect through an `elseif` chain. Every arm of the chain branches to ONE merge, so the
/// join has to be computed across all of them at once — a pairwise join per recursion level would
/// reconcile the wrong pairs. This used to lose most of the program's output.
#[test]
fn test_if_elseif_chain_joins_every_arm_against_one_merge() {
    let out = compile_and_run_capture(
        r#"<?php
function g(int $c): void {
    $m = [$c, 2, 3];
    if ($c === 1) { $m[1] = "one"; }
    elseif ($c === 2) { $m[1] = "two"; }
    else { $m[1] = "other"; }
    echo $m[0], " ", $m[1], "\n";
}
g(0);
g(1);
g(2);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "0 other\n1 one\n2 two\n");
}

/// A widening `if` inside a loop body needs BOTH halves of the fix: the loop preheader converts the
/// array once, so the read above the `if` (compiled against the widened type on every iteration)
/// sees boxed slots; and the arm join converts the array the else arm REBUILDS, so the back edge
/// does not carry a raw array into a header compiled for a boxed one.
#[test]
fn test_loop_body_if_arm_rebuilds_array_and_back_edge_stays_boxed() {
    let out = compile_and_run_capture(
        r#"<?php
function h(int $c): void {
    $m = [$c, 2, 3];
    for ($i = 0; $i < 3; $i++) {
        echo $m[0], " ";
        if ($i == 0) { $m[1] = "s"; } else { $m = [7, 8, 9]; }
    }
    echo "\n";
    $w = [$c, 2, 3];
    $k = 0;
    while ($k < 3) {
        echo $w[0], " ";
        if ($k == 0) { $w[1] = "s"; } else { $w = [7, 8, 9]; }
        $k++;
    }
    echo "\n";
}
h(1);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1 1 7 \n1 1 7 \n");
}

/// The widening arm `continue`s, so it is TERMINATED: it contributes no edge to the merge and its
/// type fact is rolled back at the arm split. The loop's pre-widening discovery therefore cannot
/// read the widening off the body's exit environment — it has to read the sticky record every
/// element widening leaves behind (`LoweringContext::widened_indexed_arrays`). Without that record
/// the preheader conversion is skipped while the body is still lowered against the widened array.
#[test]
fn test_loop_widening_arm_that_continues_is_still_pre_widened() {
    let out = compile_and_run_capture(
        r#"<?php
function c(int $n): void {
    $m = [$n, 2, 3];
    for ($i = 0; $i < 4; $i++) {
        if ($i == 1) { $m[1] = "s"; continue; }
        echo $m[0], " ";
    }
    echo "\n";
    echo $m[1], "\n";
}
c(4);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "4 4 4 \ns\n");
}

/// The same, for a widening arm that `break`s out of the loop: the array is read after the loop,
/// where it is typed `Array(Mixed)`, so it must actually have been converted on that path.
#[test]
fn test_loop_widening_arm_that_breaks_is_still_pre_widened() {
    let out = compile_and_run_capture(
        r#"<?php
function b(int $n): void {
    $m = [$n, 2, 3];
    for ($i = 0; $i < 4; $i++) {
        if ($i == 2) { $m[1] = "s"; break; }
        echo $m[0], " ";
    }
    echo "\n";
    echo $m[0], " ", $m[1], "\n";
}
b(4);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "4 4 \n4 s\n");
}

/// Both arms start from an EMPTY literal, whose element type is the `Never`/`Void` placeholder, and
/// each appends a different concrete type. The join must not let either arm silently adopt the
/// other's element type: it widens to `Array(Mixed)` and converts both arms. Converting a
/// zero-length array is O(1), so paying for it is cheaper than depending on what an empty literal
/// stamps into the array header.
#[test]
fn test_if_arms_appending_different_types_to_an_empty_array_join_to_mixed() {
    let out = compile_and_run_capture(
        r#"<?php
function e(int $c): void {
    $m = [];
    if ($c > 0) { $m[] = $c; } else { $m[] = "s"; }
    echo $m[0], "\n";
}
e(1);
e(0);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1\ns\n");
}

/// `switch` case bodies share ONE forward-leaking environment and PHP fall-through gives each case
/// head two predecessors, so no exit-edge join can reconcile them. The statement-level fixed point
/// does: the whole `switch` is one region, its conversion is hoisted to the statement's entry (which
/// dominates and precedes every case), and the bodies are re-lowered against the converted array.
#[test]
fn test_switch_case_array_widening_does_not_leak_into_later_cases() {
    let out = compile_and_run_capture(
        r#"<?php
function s(int $c): void {
    $m = [$c, 2, 3];
    switch ($c) {
        case 1: $m[1] = "s"; break;
        default: break;
    }
    echo $m[0], "\n";
}
s(1);
s(0);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1\n0\n");
}

/// A widening case that FALLS THROUGH into the next one: the fall-through case body was lowered
/// against the boxed representation the previous body left in the environment, but on its own `case`
/// edge the array was never converted, so `$m[1]` dereferenced a raw integer as a cell pointer and
/// the program died with SIGSEGV on `p(2)`.
#[test]
fn test_switch_fallthrough_case_reads_array_at_one_representation() {
    let out = compile_and_run_capture(
        r#"<?php
function p(int $c): void {
    $m = [$c, 20, 30];
    switch ($c) {
        case 1: $m[0] = "widened"; echo "case1 ", $m[1], "\n";
        case 2: echo "case2 ", $m[1], "\n"; break;
        default: echo "def ", $m[1], "\n";
    }
    echo "after ", $m[1], "\n";
}
p(1);
p(2);
p(9);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "case1 20\ncase2 20\nafter 20\ncase2 20\nafter 20\ndef 20\nafter 20\n"
    );
}

/// The OTHER conversion axis, and the one that fails silently: a string-keyed write promotes the
/// packed array to a HASH (`Op::ArrayToHash`). Every read lowered against the packed layout then
/// looks up a hash table as if it were a vector — and a hash miss returns nothing instead of
/// faulting, so the values simply VANISHED and the program still exited 0.
///
/// The region entry must therefore emit the conversion the region actually performs: hoisting
/// `Op::ArrayToMixed` here would box the slots of an array the rest of the region reads as a hash.
#[test]
fn test_switch_case_string_key_promotion_does_not_lose_the_other_cases_values() {
    let out = compile_and_run_capture(
        r#"<?php
function a1(int $c): void {
    $m = [$c, 20, 30];
    switch ($c) {
        case 1: $m["k"] = 5; echo "one\n"; break;
        case 2: echo "two ", $m[1], "\n"; break;
        default: echo "def ", $m[1], "\n";
    }
    echo "after ", $m[1], "\n";
}
a1(2);
a1(1);
a1(9);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "two 20\nafter 20\none\nafter 20\ndef 20\nafter 20\n"
    );
}

/// `try`/`catch`: the handler is lowered against the try body's EXIT environment, but it is
/// reachable from EVERY point inside the try — including from ABOVE the widening write — so no
/// exit-edge join can fix it. Only converting at the statement's entry can.
#[test]
fn test_try_body_array_widening_does_not_leak_into_the_catch_handler() {
    let out = compile_and_run_capture(
        r#"<?php
function t(int $c): void {
    $m = [$c, 2, 3];
    try {
        if ($c > 0) { throw new Exception("x"); }
        $m[1] = "s";
    } catch (Exception $e) {
        echo $m[0], "\n";
    }
    echo $m[0], "\n";
}
t(1);
t(0);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1\n1\n0\n");
}

/// A ternary — no loop, no `if`, no `switch`, no `match`. The then-arm's element write re-typed `$m`
/// for everything lowered after it, but at runtime the conversion only ran when the condition was
/// true, so `t(0)` read raw slots through boxed loads and produced NO OUTPUT AT ALL (exit 0).
///
/// The conversion cannot be hoisted to the ternary's own entry — a sibling operand of the enclosing
/// expression would already hold the array pointer — so it is hoisted to the STATEMENT's entry,
/// where nothing has been emitted yet.
#[test]
fn test_ternary_arm_array_widening_runs_on_every_path() {
    let out = compile_and_run_capture(
        r#"<?php
function t(int $c): void {
    $m = [$c, 2, 3];
    $x = ($c === 1) ? ($m[0] = "s") : "n";
    echo $m[1], "|", $x, "\n";
}
t(0);
t(1);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "2|n\n2|s\n");
}

/// The same defect behind a short-circuit `&&`: the right operand is only evaluated when the left is
/// true, so its element write is exactly as conditional as a ternary arm's — and it used to SIGSEGV.
#[test]
fn test_short_circuit_operand_array_widening_runs_on_every_path() {
    let out = compile_and_run_capture(
        r#"<?php
function u(int $c): void {
    $m = [$c, 2, 3];
    $b = ($c === 1) && (($m[0] = "s") === "s");
    echo $m[1], "|", $b ? "y" : "n", "\n";
}
u(0);
u(1);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "2|n\n2|y\n");
}

/// A `match` arm is a conditionally-evaluated expression like a ternary arm, and fails the same way.
#[test]
fn test_match_arm_array_widening_runs_on_every_path() {
    let out = compile_and_run_capture(
        r#"<?php
function mm(int $c): void {
    $m = [$c, 2, 3];
    $r = match ($c) {
        1 => $m[0] = "s",
        default => "d",
    };
    echo $m[1], "|", $r, "\n";
}
mm(0);
mm(1);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "2|d\n2|s\n");
}

/// ANTI-REGRESSION for the fix itself, and the reason the region is the STATEMENT and not the
/// construct. Argument 0 is emitted BEFORE `match` is lowered and holds the array pointer with no
/// refcount protection, and `__rt_array_to_mixed` rewrites the slots IN PLACE at refcount 1 — so
/// converting at the MATCH's entry would run the conversion on the `default` path (where it does not
/// run today) and corrupt an argument that is already correct. `g(0)` is right before the fix and
/// must stay right after it.
///
/// Hoisting to the statement's entry keeps it right because argument 0 is then RE-LOWERED against
/// the converted array — and the checker follows the same conversion predicate, so the callee is
/// specialized for `array<mixed>` instead of being handed boxed slots it would read as scalars.
#[test]
fn test_call_argument_beside_a_widening_match_arm_stays_correct() {
    let out = compile_and_run_capture(
        r#"<?php
function h(array $a, string $s): void { echo $a[0], "/", $a[1], "/", $s, "\n"; }
function g(int $c): void {
    $m = [$c, 2, 3];
    h($m, match ($c) { 1 => $m[0] = "s", default => "d" });
}
g(0);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "0/2/d\n");
}

/// A loop with a STRAIGHT-LINE body — no `if`, no inner branching — that reads the array ABOVE the
/// widening write. The read (`echo $a[0]`) is compiled once, at loop entry, against `Array(Int)`;
/// on iteration 2 the write has already re-boxed every slot, so without pre-widening in the
/// preheader the read dereferences a boxed cell pointer as a raw integer. The compile-time gate that
/// skips straight-line STATEMENTS must NOT skip a loop body, whose back edge is itself the hazard.
#[test]
fn test_loop_with_straight_line_widening_body_pre_widens_in_preheader() {
    let out = compile_and_run_capture(
        r#"<?php
function w(int $c): void {
    $a = [$c, 2, 3];
    $i = 0;
    while ($i < 3) { echo $a[0], " "; $a[0] = "s"; $i++; }
    echo "\n";
    $b = [$c, 2, 3];
    foreach ([0, 1, 2] as $k) { echo $b[0], " "; $b[0] = "t"; }
    echo "\n";
}
w(1);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1 s s \n1 t t \n");
}

/// The array is created in the `for` INIT and widened by a STRAIGHT-LINE body. At the `for`
/// statement's entry the local does not exist yet, so it cannot be pre-widened there; the conversion
/// has to be hoisted into the preheader BELOW the init (`lower_for_body_at_type_fixpoint`). With the
/// body straight-line, the region still needs the fixpoint because a loop body is a hiding context.
#[test]
fn test_for_init_created_array_with_straight_line_widening_body() {
    let out = compile_and_run_capture(
        r#"<?php
function f(int $c): void {
    $i = 0;
    for ($a = [$c, 2, 3]; $i < 3; $i++) { echo $a[0], " "; $a[0] = "s"; }
    echo "\n";
}
f(1);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1 s s \n");
}

/// Verifies `array_key_exists()` dispatches a boxed Mixed receiver to packed or
/// associative storage and still distinguishes a present null value from a missing key.
#[test]
fn test_array_key_exists_on_mixed_array_receiver() {
    let out = compile_and_run(
        r#"<?php
function dynamicArray(bool $assoc): mixed {
    if ($assoc) { return ["k" => null]; }
    return [null];
}
$packed = dynamicArray(false);
$hash = dynamicArray(true);
if (is_array($packed)) {
    echo (array_key_exists(0, $packed) ? "p1" : "p0") . "|";
    echo (array_key_exists(1, $packed) ? "p1" : "p0") . "|";
}
if (is_array($hash)) {
    echo (array_key_exists("k", $hash) ? "h1" : "h0") . "|";
    echo (array_key_exists("missing", $hash) ? "h1" : "h0");
}
"#,
    );
    assert_eq!(out, "p1|p0|h1|h0");
}

/// Regression for issue #526: `isset()` over a chained subscript whose first
/// index misses is false, silent, and must not crash.
#[test]
fn test_chained_isset_first_index_miss_is_false_and_silent() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [['kw', 'w0']];
echo isset($a[7][1]) ? 'yes' : 'no';
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "no");
    assert_eq!(out.stderr, "");
}

/// Regression for issue #526: `??` over a chained subscript whose first index
/// misses stays silent across the whole chain and must not crash.
#[test]
fn test_chained_coalesce_first_index_miss_is_silent() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [['kw', 'w0']];
echo 'A' . ($a[7][1] ?? '') . 'B';
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "AB");
    assert_eq!(out.stderr, "");
}

/// Regression for issue #526: a string-keyed chained miss on an assoc-of-assoc
/// yields null instead of dereferencing the sentinel as a hash table.
#[test]
fn test_chained_string_key_first_miss_yields_null() {
    let out = compile_and_run_capture(
        r#"<?php
$m = ['a' => ['x' => 1, 'y' => 2], 'b' => ['x' => 3]];
$v = $m['nope']['x'];
echo is_null($v) ? 'null' : 'notnull';
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "null");
}

/// Regression for issue #526: a three-level chain with a miss at each level
/// yields null at every level without crashing.
#[test]
fn test_three_level_chain_miss_at_each_level_yields_null() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [[[5]]];
echo is_null($a[9][0][0]) ? 'n' : 'v';
echo is_null($a[0][9][0]) ? 'n' : 'v';
echo is_null($a[0][0][9]) ? 'n' : 'v';
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "nnn");
    assert!(out.stderr.contains("Warning: Undefined array key 9"));
}

/// Regression for issue #526: foreach over a missed element with a `?? []`
/// default iterates the default silently instead of crashing.
#[test]
fn test_foreach_over_first_index_miss_coalesce_default() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [['kw', 'w0']];
foreach ($a[7] ?? [] as $v) { echo 'v=' . $v; }
echo 'done';
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "done");
    assert_eq!(out.stderr, "");
}

/// Regression for issue #526: foreach directly over a missed element warns for
/// the miss and skips the loop body instead of crashing on the sentinel.
#[test]
fn test_foreach_over_first_index_miss_skips_loop() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [['kw', 'w0']];
foreach ($a[7] as $v) { echo 'v=' . $v; }
echo 'done';
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "done");
    assert!(out.stderr.contains("Warning: Undefined array key 7"));
}

/// Guard for issue #526: heterogeneous (Mixed-element) arrays already routed
/// misses through boxed Mixed nulls; the fixed path keeps that behavior.
#[test]
fn test_chained_read_first_index_miss_mixed_elements() {
    let out = compile_and_run_capture(
        r#"<?php
$h = [[1, 'a'], 'str', 42];
$x = $h[7][1];
echo is_null($x) ? 'null' : 'notnull';
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "null");
    assert!(out.stderr.contains("Warning: Undefined array key 7"));
}

/// Regression for issue #526: header-reading predicates handle a null-container
/// miss without dereferencing it; direct reads warn while `empty()` stays silent.
#[test]
fn test_array_miss_truthiness_bool_cast_and_empty_are_null_safe() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [[1]];
echo $a[7] ? "bad" : "false";
echo ":" . ((bool) $a[7] ? "bad" : "false");
echo ":" . (empty($a[7]) ? "empty" : "bad");
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "false:false:empty");
    assert_eq!(out.stderr.matches("Warning: Undefined array key 7").count(), 2);
}

/// Regression for issue #526: `count()` and array spread turn a missed nested
/// array into catchable PHP errors instead of reading its null sentinel header.
#[test]
fn test_array_miss_count_and_spread_throw_catchable_errors() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [[1]];
try { count($a[7]); } catch (TypeError $e) { echo $e->getMessage() . "\n"; }
try { $copy = [...$a[7]]; } catch (Error $e) { echo $e->getMessage() . "\n"; }
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "count(): Argument #1 ($value) must be of type Countable|array, null given\n\
Only arrays and Traversables can be unpacked, null given\n"
    );
    assert_eq!(out.stderr.matches("Warning: Undefined array key 7").count(), 2);
}

/// Regression for issue #526: property and method consumers recognize the raw
/// object null sentinel produced by a missed object-array read.
#[test]
fn test_array_miss_object_property_warns_and_method_throws() {
    let out = compile_and_run_capture(
        r#"<?php
class MissBox {
    public int $value = 1;
    public function take(int $value): int { return $value; }
}
class MagicMissBox {
    public function __get(string $name): mixed { echo "bad"; return $name; }
}
function should_not_run(): int { echo "bad"; return 9; }
$objects = [new MissBox()];
var_dump($objects[7]->value);
$std = new stdClass();
$std->value = 1;
$stdObjects = [$std];
var_dump($stdObjects[7]->value);
$magicObjects = [new MagicMissBox()];
var_dump($magicObjects[7]->value);
$property = "value";
var_dump($objects[7]->{$property});
try { $objects[7]->take(should_not_run()); }
catch (Error $e) { echo $e->getMessage(); }
$method = "take";
try { $objects[7]->{$method}(should_not_run()); }
catch (Error $e) { echo ":" . $e->getMessage(); }
$miss = $objects[7];
try { $miss->{$method}(should_not_run()); }
catch (Error $e) { echo ":" . $e->getMessage(); }
echo ":" . $objects[0]->{$method}(3);
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "NULL\nNULL\nNULL\nNULL\nCall to a member function take() on null:\
Call to a member function take() on null:\
Call to a member function take() on null:3"
    );
    assert_eq!(out.stderr.matches("Warning: Undefined array key 7").count(), 7);
    assert_eq!(
        out.stderr
            .matches("Warning: Attempt to read property \"value\" on null")
            .count(),
        4
    );
}

/// A missed object-array read is PHP null, so the method call fatals before its arguments run.
///
/// `is_object()` must inspect the raw object word (a missed read answers the in-band null
/// sentinel, not a live pointer); PHP evaluates the receiver, reports the null call, and never
/// runs the argument expression.
#[test]
fn test_array_miss_method_receiver_fatals_before_argument_evaluation() {
    let out = compile_and_run_capture(
        r#"<?php
class MissArgBox { public function take(int $value): int { return $value; } }
function miss_argument_side_effect(): int { echo "argument"; return 1; }
$boxes = [new MissArgBox()];
var_dump(is_object($boxes[7]));
try { $boxes[7]->take(miss_argument_side_effect()); }
catch (Error $error) { echo $error->getMessage(); }
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "bool(false)\nCall to a member function take() on null"
    );
    assert_eq!(out.stderr.matches("Warning: Undefined array key 7").count(), 2);
}

/// Regression for issue #526: direct associative misses emit both PHP warnings,
/// while the same chained lookup under null coalescing remains silent.
#[test]
fn test_array_miss_assoc_chained_warns_directly_and_is_silent_under_coalesce() {
    let out = compile_and_run_capture(
        r#"<?php
$map = ["present" => ["leaf" => 1]];
var_dump($map["missing"]["leaf"]);
echo $map["missing"]["leaf"] ?? 42;
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "NULL\n42");
    assert_eq!(
        out.stderr
            .matches("Warning: Undefined array key \"missing\"")
            .count(),
        1
    );
    assert_eq!(
        out.stderr
            .matches("Warning: Trying to access array offset on null")
            .count(),
        1
    );
}

/// Regression for issue #554: a missing string-valued chained read retains its
/// null marker through ownership stabilization, while real empty strings do not.
#[test]
fn test_array_miss_string_coalesces_but_real_empty_strings_do_not() {
    let out = compile_and_run_capture(
        r#"<?php
$nested = [["present"]];
$empty = [""];
echo "[" . ($nested[7][0] ?? "fallback") . "]";
echo "[" . ($empty[0] ?? "bad") . "]";
echo "[" . (str_repeat("x", 0) ?? "bad") . "]";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "[fallback][][]");
    assert_eq!(out.stderr, "");
}

// --- Issue #556: by-reference foreach over a missing array element ---

/// Regression for issue #556: a by-reference foreach directly over a missed
/// element warns for the miss and skips the loop body instead of handing the
/// null-container sentinel to the copy-on-write helper.
#[test]
fn test_byref_foreach_over_first_index_miss_skips_loop() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [['x', 'y']];
foreach ($a[7] as &$v) { $v = 'changed'; }
echo 'done';
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "done");
    assert!(out.stderr.contains("Warning: Undefined array key 7"));
}

/// Guard for issue #556: the `?? []` by-reference form iterates the empty
/// default silently — the coalesce materializes a real empty array, so the
/// sentinel never reaches the iterator; this locks that behavior in place.
#[test]
fn test_byref_foreach_over_first_index_miss_coalesce_default() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [['x', 'y']];
foreach ($a[7] ?? [] as &$v) { $v = 'changed'; }
echo 'done';
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "done");
    assert_eq!(out.stderr, "");
}

/// Regression for issue #556: a string-keyed miss feeding a by-reference foreach
/// takes the same null-source path as the indexed form.
#[test]
fn test_byref_foreach_over_assoc_key_miss_skips_loop() {
    let out = compile_and_run_capture(
        r#"<?php
$h = ['k' => ['q' => 1]];
foreach ($h['nope'] as &$v) { $v = 2; }
echo 'done';
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "done");
    assert!(out.stderr.contains("Warning: Undefined array key \"nope\""));
}

/// Control for issue #556: the null-source guards must not disturb ordinary
/// by-reference mutation and aliasing over a real array.
#[test]
fn test_byref_foreach_over_present_source_still_mutates() {
    let out = compile_and_run_capture(
        r#"<?php
$ok = ['a', 'b'];
foreach ($ok as &$v) { $v = strtoupper($v); }
unset($v);
echo implode(',', $ok);
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "A,B");
    assert_eq!(out.stderr, "");
}

/// Regression for issue #556: the skipped by-reference loop must leave the heap
/// clean — the sentinel source must never enter refcount or copy-on-write traffic.
#[test]
fn test_byref_foreach_over_first_index_miss_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$a = [['x', 'y']];
foreach ($a[7] as &$v) { $v = 'changed'; }
echo "done\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "done\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}
/// Regression for issue #556: the null-container sentinel must be recognized before any
/// array-header load on the by-reference foreach path, on every supported target.
/// The guard placement follows the #533 convention: the sentinel check lives inside the
/// copy-on-write runtime helpers (like `__rt_hash_iter_next`), `IterStart` folds a
/// sentinel source to the canonical zero pointer in the iterator's private slot, and the
/// per-iteration `IterNext` live-length read needs only the cheap zero check.
/// Run under `ELEPHC_TEST_TARGET` to cover the non-host architectures.
#[test]
fn test_byref_foreach_missing_source_emits_null_container_guards() {
    let dir = make_cli_test_dir("elephc_byref_foreach_null_guards");
    let (user_asm, runtime_asm, _libs) = compile_source_to_asm_with_options(
        r#"<?php
$a = [['x', 'y']];
foreach ($a[7] as &$v) { $v = 'changed'; }
echo 'done';
"#,
        &dir,
        8_388_608,
        false,
        false,
    );

    // -- runtime: both COW helpers bail on the sentinel before the refcount load --
    for helper in ["array_ensure_unique", "hash_ensure_unique"] {
        let start = runtime_asm
            .find(&format!("runtime: {helper}"))
            .unwrap_or_else(|| panic!("missing {helper} runtime section"));
        let section = &runtime_asm[start..];
        let end = section[10..]
            .find("--- runtime:")
            .map(|pos| pos + 10)
            .unwrap_or(section.len());
        let section = &section[..end];
        // Internal labels are `L`-prefixed on macOS only, so the bail branch is
        // matched as branch mnemonic + label suffix on one line instead of verbatim.
        let (sentinel_cmp, bail_branch, refcount_load) = match target().arch {
            Arch::AArch64 => ("cmp x0, x9", "b.eq", "[x0, #-12]"),
            Arch::X86_64 => ("cmp rdi, r10", "je", "[rdi - 12]"),
        };
        let done_label = format!("__rt_{helper}_done");
        let cmp_pos = section
            .find(sentinel_cmp)
            .unwrap_or_else(|| panic!("{helper}: missing sentinel compare:\n{section}"));
        // Scan for the bail line only after the sentinel compare: the plain null
        // check earlier in the helper branches to the same done label (on x86_64
        // with the same `je` mnemonic).
        let after_cmp = &section[cmp_pos..];
        let bail_pos = {
            let mut offset = cmp_pos;
            let mut found = None;
            for line in after_cmp.lines() {
                if line.contains(bail_branch) && line.contains(&done_label) {
                    found = Some(offset);
                    break;
                }
                offset += line.len() + 1;
            }
            found.unwrap_or_else(|| panic!("{helper}: missing sentinel bail branch:\n{section}"))
        };
        let refcount_pos = section
            .find(refcount_load)
            .unwrap_or_else(|| panic!("{helper}: missing refcount load:\n{section}"));
        assert!(
            cmp_pos < bail_pos && bail_pos < refcount_pos,
            "{helper}: sentinel guard must precede the refcount load:\n{section}"
        );
    }

    // -- IterStart: the sentinel is recognized before any array header is read --
    // A statically shaped source folds the sentinel to zero in the iterator slot. A source
    // reached through a reference cell is a boxed Mixed value instead, and `__rt_mixed_unbox`
    // normalizes a sentinel payload to the null tag before the shape dispatch that would touch
    // storage — so either recognition satisfies the guarantee, and one of them must be there.
    let normalize = match target().arch {
        Arch::AArch64 => "csel x0, xzr, x0, eq",
        Arch::X86_64 => "cmove rax, r10",
    };
    assert!(
        user_asm.contains(normalize) || user_asm.contains("__rt_mixed_unbox"),
        "missing iter_start null-container recognition:\n{user_asm}"
    );

    // -- IterNext: the by-reference live-length read keeps its zero-source guard --
    // Look for the label *definition* (a line ending with ':'), not the branch operand.
    assert!(
        user_asm
            .lines()
            .any(|line| line.trim_end().ends_with(':') && line.contains("iter_len_null_source")),
        "missing iter_next zero-length guard label:\n{user_asm}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Regression for issue #556: a missed read assigned to a local and then iterated
/// by reference exercises the ensure-unique store-back path; the loop is skipped
/// and the origin local still carries its null marker afterwards (a botched fix
/// that normalized the local itself would make `??` keep an empty array instead).
#[test]
fn test_byref_foreach_over_missing_local_source_keeps_local_null() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [['x', 'y']];
$arr = $a[7];
foreach ($arr as &$v) { $v = 'changed'; }
$probe = $arr ?? 'was-null';
echo is_array($probe) ? 'kept-array' : $probe;
echo '|done';
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "was-null|done");
    assert!(out.stderr.contains("Warning: Undefined array key 7"));
}

/// Regression for issue #556: the keyed by-reference form over a missed element
/// skips the loop without binding a key or crashing.
#[test]
fn test_byref_foreach_keyed_over_first_index_miss_skips_loop() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [['x', 'y']];
foreach ($a[7] as $k => &$v) { $v = 'changed'; echo 'k=' . $k; }
echo 'done';
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "done");
    assert!(out.stderr.contains("Warning: Undefined array key 7"));
}

/// Guard for issue #556: by-reference foreach still reads the live array length,
/// so elements appended during iteration are visited exactly like PHP.
#[test]
fn test_byref_foreach_still_visits_elements_appended_during_iteration() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [10, 20];
foreach ($a as &$v) {
    if (count($a) < 3) { $a[] = 30; }
    echo $v . ',';
}
echo 'done';
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "10,20,30,done");
    assert_eq!(out.stderr, "");
}

// --- Issue #585: missed array read forwarded through a ternary merge into the boxed
// Mixed array reader/writer (unguarded null-container sentinel) ---

/// Regression for issue #585: a missed indexed read (`$rows[5]`) forwarded as one
/// arm of a ternary whole-boxes into a Mixed whose payload pointer is the in-band
/// null-container sentinel. Reading `$r[0] ?? "none"` must warn for the miss and
/// yield the default instead of dereferencing the sentinel in `__rt_mixed_array_get`.
/// `$argc` keeps the ternary runtime-live so the nullable-union boxing path (which
/// bypasses `wider_type_for_merge`) is exercised instead of being constant-folded.
#[test]
fn test_ternary_missed_indexed_read_merge_read_yields_default() {
    let out = compile_and_run_capture(
        r#"<?php
$rows = [[1, 2]];
$r = $argc == 1 ? $rows[5] : ["a", "b"];
echo ($r[0] ?? "none"), "\n";
echo "done", "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "none\ndone\n");
    assert!(out.stderr.contains("Warning: Undefined array key 5"));
}

/// Guard for issue #585: the present ternary arm (taken when `$argc != 1` is false)
/// still whole-boxes into a Mixed indexed array and reads back through the same
/// guarded helper, so the sentinel guard does not regress valid boxed reads.
#[test]
fn test_ternary_indexed_merge_present_arm_reads_element() {
    let out = compile_and_run_capture(
        r#"<?php
$rows = [[1, 2]];
$r = $argc != 1 ? $rows[5] : ["a", "b"];
echo ($r[0] ?? "none"), "\n";
echo "done", "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "a\ndone\n");
    assert_eq!(out.stderr, "");
}

/// Ordinary reads from a valid indexed array boxed behind Mixed diagnose missing
/// integer and string keys, while the same keys under coalescing stay quiet.
#[test]
fn test_ternary_indexed_merge_present_arm_preserves_missing_key_warning_modes() {
    let out = compile_and_run_capture(
        r#"<?php
$rows = [[1, 2]];
$r = $argc != 1 ? $rows[5] : ["a", "b"];
var_dump($r[7]);
echo ($r[8] ?? "quiet-int"), "\n";
var_dump($r["missing"]);
echo ($r["quiet"] ?? "quiet-string"), "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "NULL\nquiet-int\nNULL\nquiet-string\n");
    assert_eq!(out.stderr.matches("Warning: Undefined array key 7").count(), 1);
    assert_eq!(
        out.stderr
            .matches("Warning: Undefined array key \"missing\"")
            .count(),
        1
    );
    assert!(!out.stderr.contains("Undefined array key 8"));
    assert!(!out.stderr.contains("Undefined array key \"quiet\""));
}

/// Regression for issue #585: the previously crashing read path must leave the heap
/// clean — the boxed Mixed carrying the sentinel container is released like any other
/// temporary rather than entering refcount traffic on a bogus pointer.
#[test]
fn test_ternary_missed_indexed_read_merge_is_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$rows = [[1, 2]];
$r = $argc == 1 ? $rows[5] : ["a", "b"];
echo ($r[0] ?? "none"), "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "none\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// Regression for issue #585 (sibling writer): an indexed write into the null
/// produced by the same ternary merge autovivifies an array, matching PHP instead
/// of dropping the write or dereferencing the legacy sentinel shape.
#[test]
fn test_ternary_missed_indexed_read_merge_write_autovivifies() {
    let out = compile_and_run_capture(
        r#"<?php
$rows = [[1, 2]];
$r = $argc == 1 ? $rows[5] : ["a", "b"];
$r[0] = "z";
echo ($r[0] ?? "none"), "\n";
echo "done", "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "z\ndone\n");
    assert!(out.stderr.contains("Warning: Undefined array key 5"));
}

/// Regression for issue #585 (sibling writer): the autovivified keyed write
/// transfers the boxed value into the fresh array and leaves ownership balanced.
#[test]
fn test_ternary_missed_indexed_read_merge_write_is_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$rows = [[1, 2]];
$r = $argc == 1 ? $rows[5] : ["a", "b"];
$r[0] = "z";
echo "done", "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "done\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The malformed container-shaped Mixed no longer escapes boxing: ordinary reads
/// see canonical PHP null (and warn), while coalescing reads stay quiet.
#[test]
fn test_ternary_missed_read_boxes_canonical_null_and_preserves_warning_mode() {
    let out = compile_and_run_capture(
        r#"<?php
$rows = [[1, 2]];
$r = $argc == 1 ? $rows[5] : ["a", "b"];
echo is_null($r) ? "null\n" : "not-null\n";
echo $r === null ? "strict-null\n" : "not-strict-null\n";
var_dump($r[0]);
echo ($r[0] ?? "quiet"), "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "null\nstrict-null\nNULL\nquiet\n");
    assert_eq!(
        out.stderr
            .matches("Warning: Trying to access array offset on null")
            .count(),
        1
    );
    assert_eq!(
        out.stderr.matches("Warning: Undefined array key 5").count(),
        1
    );
}

/// Sentinel-derived nulls stay canonical across non-indexing Mixed consumers:
/// count/casts/empty, JSON encoding, and serialization must not dereference a
/// container-shaped payload or observe it as an array.
///
/// `count()` asserted a quiet `0` here until it learned to raise PHP's TypeError. Reference
/// PHP fatals on this exact program, so the old assertion recorded the divergence; caught,
/// the message is a STRONGER witness for what this test is about than the zero was, because
/// `null given` names the observed type outright where `0` was equally consistent with an
/// empty container.
#[test]
fn test_ternary_missed_read_structural_mixed_consumers_observe_null() {
    let out = compile_and_run_capture(
        r#"<?php
$rows = [[1, 2]];
$r = $argc == 1 ? $rows[5] : ["fallback"];
try {
    echo count($r), "\n";
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
echo empty($r) ? "empty\n" : "not-empty\n";
echo (int) $r, "\n";
echo json_encode($r), "\n";
echo serialize($r), "\n";
echo zval_type(zval_pack($r)), "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "count(): Argument #1 ($value) must be of type Countable|array, null given\nempty\n0\n\
         null\nN;\n1\n"
    );
    assert_eq!(
        out.stderr.matches("Warning: Undefined array key 5").count(),
        1
    );
}

/// Nullable container elements can be retained inside typed indexed and
/// associative storage, whole-boxed, and read back as canonical nulls.
#[test]
fn test_ternary_missed_read_normalizes_sentinel_children_in_typed_containers() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$rows = [["present"]];
$typed = [$rows[5]];
$indexed = $argc == 1 ? $typed : [7];
$typed_map = ["missed" => $rows[6]];
$assoc = $argc == 1 ? $typed_map : ["missed" => 7];
$set = [["seed"]];
$set[0] = $rows[7];
$assigned = $argc == 1 ? $set : [7];
echo is_null($indexed[0]) && $indexed[0] === null ? "indexed-null\n" : "indexed-shape\n";
echo is_null($assoc["missed"]) && $assoc["missed"] === null ? "assoc-null\n" : "assoc-shape\n";
echo is_null($assigned[0]) && $assigned[0] === null ? "assigned-null\n" : "assigned-shape\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "indexed-null\nassoc-null\nassigned-null\n");
    assert_eq!(
        out.stderr.matches("Warning: Undefined array key 5").count(),
        1
    );
    assert_eq!(
        out.stderr.matches("Warning: Undefined array key 6").count(),
        1
    );
    assert_eq!(
        out.stderr.matches("Warning: Undefined array key 7").count(),
        1
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// Keyed writes on sentinel-derived nulls follow PHP for integer, negative, and
/// string keys; negative/string keys promote the fresh indexed array to hash storage.
#[test]
fn test_ternary_missed_read_keyed_writes_autovivify_all_key_shapes() {
    let out = compile_and_run_capture(
        r#"<?php
$rows = [[1, 2]];
$a = $argc == 1 ? $rows[5] : ["fallback"];
$a[0] = "zero";
$b = $argc == 1 ? $rows[5] : ["fallback"];
$b[-1] = "negative";
$c = $argc == 1 ? $rows[5] : ["fallback"];
$c["name"] = "string";
echo $a[0], "|", $b[-1], "|", $c["name"], "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "zero|negative|string\n");
    assert_eq!(
        out.stderr.matches("Warning: Undefined array key 5").count(),
        3
    );
}

/// Nested keyed writes autovivify the null root in place, so the child created
/// by fetch-for-write remains attached to the original Mixed local.
#[test]
fn test_ternary_missed_read_nested_write_autovivifies_root_in_place() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$rows = [[1, 2]];
$r = $argc == 1 ? $rows[5] : ["fallback"];
$r["outer"]["inner"] = "value";
echo $r["outer"]["inner"], "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "value\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

// --- Issue #581: var_dump() of a value carrying the null-container sentinel ---

/// Regression for issue #581: the exact repro. `$a[7]` misses, so the Array-typed
/// local `$arr` carries the in-band null-container sentinel. `var_dump($arr)` must
/// print `NULL` and keep running instead of walking the sentinel as an array header.
#[test]
fn test_var_dump_missed_indexed_read_prints_null() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [['x', 'y']];
$arr = $a[7];
var_dump($arr);
echo "done\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "NULL\ndone\n");
    assert!(out.stderr.contains("Warning: Undefined array key 7"));
}

/// Regression for issue #581: the same miss taken from a hash source, whose value
/// type is an indexed array, reaches the identical Array dump branch.
#[test]
fn test_var_dump_missed_hash_read_of_array_value_prints_null() {
    let out = compile_and_run_capture(
        r#"<?php
$a = ['k' => ['x', 'y']];
$arr = $a['zz'];
var_dump($arr);
echo "done\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "NULL\ndone\n");
    assert!(out.stderr.contains(r#"Warning: Undefined array key "zz""#));
}

/// Regression for issue #581: a hash source whose value type is itself a hash takes
/// the `AssocArray` dump branch, which shares the same unguarded header walk.
#[test]
fn test_var_dump_missed_hash_read_of_hash_value_prints_null() {
    let out = compile_and_run_capture(
        r#"<?php
$a = ['k' => ['x' => 1]];
$arr = $a['zz'];
var_dump($arr);
echo "done\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "NULL\ndone\n");
    assert!(out.stderr.contains(r#"Warning: Undefined array key "zz""#));
}

/// Regression for issue #581: a miss forwarded through `?? null` keeps the sentinel
/// payload while suppressing the warning; the dump must still print `NULL`.
#[test]
fn test_var_dump_missed_read_through_coalesce_null_prints_null() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [['x', 'y']];
$arr = $a[7] ?? null;
var_dump($arr);
echo "done\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "NULL\ndone\n");
    assert_eq!(out.stderr, "");
}

/// Guard for issue #581: a genuine null local and a present array keep their existing
/// renderings, so the added sentinel guard does not reroute live containers to `NULL`.
#[test]
fn test_var_dump_null_local_and_present_arrays_are_unchanged() {
    let out = compile_and_run_capture(
        r#"<?php
$n = null;
var_dump($n);
$a = [['x', 'y']];
var_dump($a[0]);
$h = ['k' => 'v'];
var_dump($h);
echo "done\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "NULL\narray(2) {\n  [0]=>\n  string(1) \"x\"\n  [1]=>\n  string(1) \"y\"\n}\n\
array(1) {\n  [\"k\"]=>\n  string(1) \"v\"\n}\ndone\n"
    );
    assert_eq!(out.stderr, "");
}

/// Regression for issue #581: the null-container sentinel must be recognized before the
/// array-header load on the `var_dump` array branch, on every supported target. The plain
/// zero check that used to guard this branch let the non-zero sentinel through, so the
/// assertion is on ordering: the sentinel comparison has to precede the header load inside
/// the array body. Run under `ELEPHC_TEST_TARGET` to cover the non-host architectures.
#[test]
fn test_var_dump_array_emits_null_container_guard_before_header_load() {
    let dir = make_cli_test_dir("elephc_var_dump_null_container_guard");
    let (user_asm, _runtime_asm, _libs) = compile_source_to_asm_with_options(
        r#"<?php
$a = [['x', 'y']];
$arr = $a[7];
var_dump($arr);
"#,
        &dir,
        8_388_608,
        false,
        false,
    );

    // The zero check branches to the null label first, so the label's first mention opens
    // the array body and its definition closes it; the guard and the walk sit in between.
    let body_start = user_asm
        .find("var_dump_array_null")
        .expect("missing var_dump array null branch");
    let body_end = user_asm
        .match_indices("var_dump_array_null")
        .map(|(pos, _)| pos)
        .find(|pos| user_asm[*pos..].lines().next().is_some_and(|l| l.ends_with(':')))
        .expect("missing var_dump array null label definition");
    let body = &user_asm[body_start..body_end];

    let (sentinel_cmp, header_load) = match target().arch {
        Arch::AArch64 => ("cmp x0, x10", "ldr x0, [x0]"),
        Arch::X86_64 => ("cmp rax, r10", "mov rax, QWORD PTR [rax]"),
    };
    let cmp_pos = body
        .find(sentinel_cmp)
        .unwrap_or_else(|| panic!("missing sentinel comparison `{sentinel_cmp}` in:\n{body}"));
    let load_pos = body
        .find(header_load)
        .unwrap_or_else(|| panic!("missing array header load `{header_load}` in:\n{body}"));
    assert!(
        cmp_pos < load_pos,
        "sentinel comparison must precede the array header load, got:\n{body}"
    );
}

// --- Issue #2278: var_dump() of a missed object-array read ---

/// Regression for issue #2278: a missed read of an object-typed indexed array carries the
/// in-band null-container sentinel while the checker keeps the `Object` type. `var_dump` must
/// print `NULL` for it (direct, through a local, and as a later variadic argument) instead of
/// handing the sentinel to the object renderer, and a present object still dumps normally.
#[test]
fn test_var_dump_missed_object_array_read_prints_null() {
    let out = compile_and_run_capture(
        r#"<?php
class MissBox { public int $value = 1; }
$objects = [new MissBox()];
var_dump($objects[7]);
$o = $objects[8];
var_dump($o);
var_dump(1, $objects[9], 2);
var_dump($objects[0]);
echo "done\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "NULL\nNULL\nint(1)\nNULL\nint(2)\n\
object(MissBox)#1 (1) {\n  [\"value\"]=>\n  int(1)\n}\ndone\n"
    );
    assert!(out.stderr.contains("Warning: Undefined array key 7"));
    assert!(out.stderr.contains("Warning: Undefined array key 8"));
    assert!(out.stderr.contains("Warning: Undefined array key 9"));
}

/// Verifies an all-null array returned without a precise return type keeps its null and widens on
/// append. The checker infers `[null]` as `array<void>`: the callee could not build a returned
/// literal against that `Void` element, and a caller typed `array<void>` took the boxed result
/// for the empty-array placeholder, so `$a[] = 1` stored a raw integer beside the boxed null.
/// Covers a returned literal, a returned local, a bare `array` return type and a hash, and a `??`
/// over the call assigned to a global alias, a reference-bound local and a static local (also
/// behind an element assignment), whose slots keep their own merge type.
#[test]
fn test_untyped_all_null_array_returns_keep_their_null_and_widen_on_append() {
    let out = compile_and_run(
        r#"<?php
function nulls() { return [null]; }
function local_nulls() { $a = [null]; return $a; }
function declared(): array { return [null]; }
function hash_nulls() { return ["k" => null]; }
function globaled() { global $q; $x = ($q = local_nulls()) ?? []; $x[] = 6; return json_encode($x); }
function aliased() { $a = [1, "a"]; $r = &$a; $x = ($a = local_nulls()) ?? []; $x[] = 7; return json_encode($x); }
function statics() { static $s = [1, "a"]; $x = ($s = local_nulls()) ?? []; $x[] = 8; return json_encode($x); }
function dimmed() { static $s = [1, "a"]; $d = []; $x = ($d[0] = ($s = local_nulls())) ?? []; $x[] = 9; return json_encode($x); }

$a = nulls();
echo count($a), json_encode($a), "|";
foreach ($a as $v) { echo $v === null ? "N" : "V"; }
$a[] = 1;
echo "|", json_encode($a);
foreach ($a as $v) { echo $v === null ? "N" : $v; }
$b = local_nulls();
$b[] = 2;
echo "|", json_encode($b);
$d = declared();
$d[] = 4;
echo "|", json_encode($d);
$h = hash_nulls();
$h["x"] = 5;
echo "|", json_encode($h), "|", globaled(), "|", aliased(), "|", statics(), "|", dimmed(), "\n";
"#,
    );
    assert_eq!(
        out,
        "1[null]|N|[null,1]N1|[null,2]|[null,4]|{\"k\":null,\"x\":5}|[null,6]|[null,7]|[null,8]|[null,9]\n"
    );
}

/// An `array<mixed>` promoted to hash storage at run time by a mixed-key write
/// (`$map[$k] = ...` with `$k` from a function returning `mixed`) keeps its
/// static indexed type. `var_dump`, `print_r`, `json_encode` and `serialize`
/// chose their walker from that type alone and read the hash as a list,
/// printing its header words as values (`[0 => 11, 1 => 3]`); their indexed
/// walkers now defer to the hash walker when the storage says hash.
#[test]
fn test_mixed_key_promoted_array_prints_as_a_hash() {
    let out = compile_and_run(
        r#"<?php
function key_of(int $i): mixed {
    return $i === 0 ? "alpha" : 7;
}
function build(): array {
    $map = [];
    for ($i = 0; $i < 2; $i++) {
        $map[key_of($i)] = $i === 0 ? "a" : "b";
    }
    return $map;
}
$m = build();
echo json_encode($m), "\n";
print_r($m);
var_dump($m);
echo json_encode([build(), [1, 2]]), "\n";
echo serialize($m), "\n";
"#,
    );
    assert_eq!(
        out,
        "{\"alpha\":\"a\",\"7\":\"b\"}\n\
         Array\n(\n    [alpha] => a\n    [7] => b\n)\n\
         array(2) {\n  [\"alpha\"]=>\n  string(1) \"a\"\n  [7]=>\n  string(1) \"b\"\n}\n\
         [{\"alpha\":\"a\",\"7\":\"b\"},[1,2]]\n\
         a:2:{s:5:\"alpha\";s:1:\"a\";i:7;s:1:\"b\";}\n"
    );
}

/// The same promoted array, returned from a function typed `mixed`, is boxed.
/// The box took its tag from the static type, 4 (indexed), so every consumer
/// of the Mixed value walked a hash as a list: `array_keys` answered `0,1`.
/// Boxing must tag promoted storage 5 (hash).
#[test]
fn test_boxed_mixed_key_promoted_array_keeps_its_keys() {
    let out = compile_and_run(
        r#"<?php
function key_of(int $i): mixed {
    return $i === 0 ? "alpha" : 7;
}
function build(): mixed {
    $map = [];
    for ($i = 0; $i < 2; $i++) {
        $map[key_of($i)] = $i === 0 ? "a" : "b";
    }
    return $map;
}
$m = build();
echo implode(",", array_keys($m)), "\n";
foreach ($m as $k => $v) {
    echo $k, "=", $v, " ";
}
echo "\n", json_encode(["wrapped" => $m]), "\n";
"#,
    );
    assert_eq!(out, "alpha,7\nalpha=a 7=b \n{\"wrapped\":{\"alpha\":\"a\",\"7\":\"b\"}}\n");
}

/// A write under a key a call returned as `mixed` never released the key cell (the
/// helper only borrows it) nor a Mixed value the backend retained for the write, so
/// `$map[key()] = value()` leaked both on every write. The output is PHP's: a shared
/// copy stays unchanged, and negative and sparse keys promote to a hash.
#[test]
fn test_mixed_key_writes_release_the_key_the_value_and_the_old_array() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function skey(int $i): mixed { return "k" . $i; }
function ikey(int $i): mixed { return $i; }
function marr(): mixed { return [1, "two"]; }
function tarr(): array { return [3, "four"]; }
function tobj(): stdClass { $o = new stdClass(); $o->a = 1; return $o; }
function indexed(): string {
    $map = [1, 2];
    $copy = $map;
    $map[ikey(2)] = marr();
    $map[skey(1)] = tarr();
    $map[ikey(-5)] = 7;
    return json_encode($copy) . json_encode($map);
}
function sparse(): string {
    $m = [];
    $m[ikey(3)] = 1;
    $m[ikey(0)] = 2;
    return json_encode($m);
}
function by_ref(array &$a): void {
    $a[ikey(count($a))] = "r";
    $a[skey(9)] = "s";
}
function mixed_slot(int $argc): string {
    $m = $argc > 50 ? "str" : [];
    $m[ikey(0)] = marr();
    $m[skey(1)] = tarr();
    $m[2] = tobj();
    $m["x"] = marr();
    return json_encode($m);
}
$out = "";
for ($k = 0; $k < 30; $k++) {
    $arr = ["x"];
    by_ref($arr);
    $out = indexed() . sparse() . json_encode($arr) . mixed_slot($argc);
}
echo $out, "\n";
"#,
    );
    assert!(out.success, "stderr: {}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "[1,2]{\"0\":1,\"1\":2,\"2\":[1,\"two\"],\"k1\":[3,\"four\"],\"-5\":7}",
            "{\"3\":1,\"0\":2}",
            "{\"0\":\"x\",\"1\":\"r\",\"k9\":\"s\"}",
            "{\"0\":[1,\"two\"],\"k1\":[3,\"four\"],\"2\":{\"a\":1},\"x\":[1,\"two\"]}\n",
        )
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}


/// `serialize` of a local the checker still types `array<mixed>` (indexed) after mixed-key
/// writes promoted it to hash storage. The indexed serializer must hand the hash to the hash
/// serializer before it appends anything, or the `"alpha"` and `7` entries are read from the
/// hash header as packed slots and never emitted.
#[test]
fn test_serialize_of_a_mixed_key_promoted_local_emits_its_keys() {
    let out = compile_and_run(
        r#"<?php
function key_of(int $i): mixed {
    return $i === 0 ? "alpha" : 7;
}
$map = [];
for ($i = 0; $i < 2; $i++) {
    $map[key_of($i)] = $i === 0 ? "a" : "b";
}
echo serialize($map), "\n";
"#,
    );
    assert_eq!(out, "a:2:{s:5:\"alpha\";s:1:\"a\";i:7;s:1:\"b\";}\n");
}

/// A recursive function filling a map from its own calls (`$map[$key] = walk($d - 1)`) builds the
/// nested arrays PHP does. A merge released the call result twice after the mixed-key write, so
/// the freed block was reused by the next level and the map ended up containing itself.
#[test]
fn test_recursive_mixed_key_map_writes_keep_each_level() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function walk(int $depth): mixed {
    if ($depth === 0) {
        return 42;
    }
    $map = [];
    for ($i = 0; $i < 3; $i++) {
        $key = $i === 0 ? "list" : ($i === 1 ? "object" : 7);
        $map[$key] = walk($depth - 1);
    }
    return $map;
}
echo json_encode(walk(2)), "\n";
"#,
    );
    let inner = r#"{"list":42,"object":42,"7":42}"#;
    assert_eq!(out.stdout, format!("{{\"list\":{inner},\"object\":{inner},\"7\":{inner}}}\n"));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A key returned by a call (`$map[key_of($i)] = 1`) and a computed key (`$map[$i + 100]`) are
/// released after the mixed-key write, exactly once.
#[test]
fn test_mixed_key_writes_release_call_keys_once() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function key_of(int $i): mixed { return $i % 2 ? "k" . $i : $i; }
function value_of(int $i): mixed { return str_repeat("v", $i + 1); }
$map = [];
for ($i = 0; $i < 6; $i++) {
    $map[key_of($i)] = 1;
    $map[$i + 100] = value_of($i);
}
echo count($map), "\n";
"#,
    );
    assert_eq!(out.stdout, "12\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies an associative-array literal can be materialized directly into a `Mixed` slot.
#[test]
fn test_assoc_literal_materialized_as_mixed() {
    let output = compile_and_run(
        r#"<?php
function replace(mixed $value): mixed {
    $value = ["name" => "elephc", "count" => 2];
    return $value;
}
$result = replace(null);
echo $result["name"].":".$result["count"];
"#,
    );
    assert_eq!(output, "elephc:2");
}

/// Verifies a declared `array` property with a homogeneous associative default still accepts
/// heterogeneous keys and values in later whole-array assignments, including static storage.
#[test]
fn test_typed_array_property_assoc_default_keeps_generic_storage() {
    let out = compile_and_run(
        r#"<?php
class GenericArrayProperties {
    private array $styles = ['default' => 'plain'];
    private static array $casters = ['Initial' => ['Caster', 'cast']];

    public function merge(array $styles): void {
        $this->styles = $styles + $this->styles;
    }

    public static function add(array $casters): void {
        self::$casters = [...self::$casters, ...$casters];
    }

    public function value(int|string $key): mixed {
        return $this->styles[$key];
    }

    public static function caster(string $key): mixed {
        return self::$casters[$key];
    }
}

$properties = new GenericArrayProperties();
$properties->merge([7 => new stdClass(), 'accent' => 42]);
GenericArrayProperties::add(['Later' => 9]);
echo get_debug_type($properties->value(7)), ':', $properties->value('accent'), ':';
echo GenericArrayProperties::caster('Later');
"#,
    );
    assert_eq!(out, "stdClass:42:9");
}

/// Verifies strict equality compares string-array contents and ordered positions rather than heap pointers.
#[test]
fn test_strict_equality_compares_indexed_string_array_values() {
    let out = compile_and_run(
        r#"<?php
$left = ['Reflector', 'Type'];
$same = ['Reflector', 'Type'];
$reordered = ['Type', 'Reflector'];
echo ($left === $same ? 'same' : 'bad'), ':', ($left === $reordered ? 'bad' : 'order');
"#,
    );
    assert_eq!(out, "same:order");
}

/// Verifies boxed Mixed arrays recurse into nested indexed arrays for both `===` and `!==`.
#[test]
fn test_strict_equality_recurses_through_mixed_indexed_arrays() {
    let out = compile_and_run(
        r#"<?php
$left = [1, 'x', [2, 'y']];
$same = [1, 'x', [2, 'y']];
$different = [1, 'x', [2, 'z']];
echo ($left === $same ? 'same' : 'bad'), ':', ($left !== $different ? 'different' : 'bad');
"#,
    );
    assert_eq!(out, "same:different");
}


/// An array element write through an UNTYPED parameter holding an object must persist.
///
/// A boxed gradual receiver is not `PhpType::Object`, so the write fell through to the runtime
/// fallback, whose `__rt_mixed_property_get` only understands stdClass and answers null for every
/// other class. `__rt_mixed_array_set` then wrote into that null and the element was SILENTLY
/// DISCARDED, while a SCALAR write to the same property through the same receiver persisted --
/// that one already went through the declared-property class-id ladder.
///
/// Symfony's generated DI container is written entirely against this shape:
/// `getXService($container, $lazyLoad = true)` storing into `$container->services[$id]`, so every
/// service it built was rebuilt on the next `get()`.
///
/// Oracle: `php -n` prints the asserted line.
#[test]
fn test_array_element_write_through_an_untyped_object_parameter_persists() {
    let out = compile_and_run(
        r#"<?php
class Bag {
    public array $services = [];
    public array $list = [];
    public string $marker = 'init';
}
function writeUntyped($c): void {
    $c->marker = 'written';
    $c->services['k'] = 'assoc';
    $c->list[] = 'pushed';
}
function writeTyped(Bag $c): void {
    $c->services['t'] = 'typed';
}
$b = new Bag();
writeUntyped($b);
writeTyped($b);
echo $b->marker, '|', $b->services['k'] ?? 'MISSING', '|', $b->services['t'] ?? 'MISSING',
     '|', $b->list[0] ?? 'MISSING', '|', count($b->services);
"#,
    );
    assert_eq!(out, "written|assoc|typed|pushed|2");
}

/// A container-shaped `get()` must return the SAME instance on a second call.
///
/// The end-to-end shape the write-back fix exists for: a static factory stores the new service
/// into the container's array property through an untyped parameter, and the cached read on the
/// next call has to find it.
///
/// Oracle: `php -n` prints the asserted line.
#[test]
fn test_container_style_service_cache_returns_the_same_instance() {
    let out = compile_and_run(
        r#"<?php
class Svc { public function __construct(public string $name) {} }
class Cnt {
    protected array $services = [];
    protected array $methodMap = [];
    public function __construct() { $this->methodMap['svc'] = 'getSvcService'; }
    public function get(string $id): ?object {
        return $this->services[$id] ?? $this->{$this->methodMap[$id]}($this);
    }
    protected static function getSvcService($container) {
        return $container->services['svc'] = new Svc('built');
    }
}
$c = new Cnt();
$first = $c->get('svc');
$second = $c->get('svc');
echo $first->name, '|', $second->name, '|', var_export($first === $second, true);
"#,
    );
    assert_eq!(out, "built|built|true");
}

/// Indexing a callable descriptor must answer BOTH slots of PHP's `[$object, 'method']` array.
///
/// A `callable` slot holds a descriptor, not the array the caller wrote. Index 0 (the bound
/// receiver) was already rebuilt from the descriptor's first runtime capture, but index 1 fell
/// through to the boxed-array reader, which answers null for the callable descriptor tag -- so
/// `$c[1]` read back EMPTY while `is_array($c)` on the same value answered true.
///
/// Symfony's `ControllerEvent::getAttributes` needs both halves: it reaches
/// `method_exists($this->controller[0], $this->controller[1])` under an `is_array` guard, and with
/// an empty second argument no `match` arm matched and the request died on `unhandled match case`.
///
/// Oracle: `php -n` prints the asserted line.
#[test]
fn test_callable_array_descriptor_indexes_both_slots_through_a_property() {
    let out = compile_and_run(
        r#"<?php
class Target { public function preview(): string { return 'ok'; } }
function makeCallable(): callable { return [new Target(), 'preview']; }
final class Holder {
    private string|array|object $c;
    public function set(callable $c): void { $this->c = $c; }
    public function probe(): string {
        if (!\is_array($this->c)) {
            return 'NOT-ARRAY';
        }
        return get_class($this->c[0]).'|'.$this->c[1].'|'
            .var_export(method_exists($this->c[0], $this->c[1]), true);
    }
}
$h = new Holder();
$h->set(makeCallable());
echo $h->probe();
"#,
    );
    assert_eq!(out, "Target|preview|true");
}


/// An array write that CREATES its local must have storage before the loop that performs it.
///
/// PHP auto-vivifies on `$keys[] = $k` when nothing assigned `$keys` yet -- the write makes the
/// array. elephc refused it as `Undefined variable`, and where an error-suppression rule swallowed
/// that diagnostic the program compiled with the local still NULL, so the read below the loop died
/// with "implode(): Argument #2 ($array) must be of type ?array, null given".
///
/// `crate::append_vivify` now decides which names those are, and BOTH the checker's scope entry
/// environment and EIR lowering's entry block seed them from that one scan. Seeding at the write
/// instead would reset the array on every iteration.
///
/// `Symfony\Component\VarDumper\Caster\StubCaster::castStub` is the shape.
///
/// Oracle: `php -n` prints the asserted line.
#[test]
fn test_array_append_creates_its_local_before_the_loop_that_fills_it() {
    let out = compile_and_run(
        r#"<?php
function collect(array $src): string {
    foreach (array_keys($src) as $k) {
        $keys[] = 'p'.$k;
    }
    return implode(',', $keys);
}
function byKey(array $src): string {
    foreach ($src as $v) {
        $map['k'.$v] = $v * 2;
    }
    return implode(',', array_keys($map)).'|'.implode(',', $map);
}
echo collect(['a' => 1, 'b' => 2]), '/', byKey([3, 4]);
"#,
    );
    assert_eq!(out, "pa,pb/k3,k4|6,8");
}

/// A `foreach` whose by-REFERENCE target names its own source must not follow the rebound name.
///
/// `foreach ($v as $k => &$v)` is legal PHP: the loop walks the array it already holds, so
/// rebinding `$v` to element after element leaves the walk alone. elephc re-read the source out of
/// the slot each iteration and followed an element reference as if it were the array, which
/// segfaulted on the second one. The parser now binds a hidden local to the source first.
///
/// `Symfony\Component\VarDumper\Caster\ReflectionCaster::castFunctionAbstract` is the shape.
///
/// Oracle: `php -n` prints the asserted line.
#[test]
fn test_by_ref_foreach_target_naming_its_own_source_walks_every_element() {
    let out = compile_and_run(
        r#"<?php
function shadow(array $src): string {
    $v = $src;
    $out = [];
    foreach ($v as $k => &$v) {
        $out[] = $k.'='.$v;
    }
    unset($v);
    return implode(',', $out);
}
echo shadow([10, 20, 30]);
"#,
    );
    assert_eq!(out, "0=10,1=20,2=30");
}

/// The same self-naming `foreach` over a by-reference parameter mutates the caller's array.
///
/// The hidden source is bound by reference, so the array stays reachable through the caller's
/// name, as in php.
///
/// Oracle: `php -n` prints the asserted line.
#[test]
fn test_by_ref_foreach_naming_its_own_source_writes_through_a_reference_parameter() {
    let out = compile_and_run(
        r#"<?php
function f(array &$v) { foreach ($v as $k => &$v) { $v = $v * 10; } }
$a = [1, 2, 3];
f($a);
echo json_encode($a);
"#,
    );
    assert_eq!(out, "[10,20,30]");
}


/// An untyped property accepts `[]=` and auto-vivifies, as it does in PHP.
///
/// `updated_array_property_assign_type` already had a `PhpType::Mixed` arm -- the boxed storage
/// type is preserved and the runtime writer does the mutation and the auto-vivification -- but the
/// PUSH sibling `updated_array_property_push_type` did not, so `$this->brackets[] = $x` against
/// `private $brackets;` was refused with `Array push requires an array property, got mixed` while
/// `$this->brackets[$k] = $x` was accepted. Twig's `Lexer` writes the push form five times.
///
/// `$this->states` is never assigned before its first push, so this also covers vivification from
/// an uninitialized untyped property, not just from one an earlier `= []` had already made array.
///
/// Oracle: `php -n` prints the asserted line.
#[test]
fn test_untyped_property_accepts_an_array_push_and_vivifies() {
    let out = compile_and_run(
        r#"<?php
class Lex {
    private $brackets;
    private $states;
    public function run(): string {
        $this->brackets = [];
        $this->brackets[] = ['"', 1];
        $this->brackets[] = ['{', 2];
        $this->states[] = 'first';
        $this->states[] = 'second';
        $out = '';
        foreach ($this->brackets as $b) { $out .= $b[0] . $b[1] . ','; }
        return $out . '|' . implode('/', $this->states) . '|' . count($this->brackets);
    }
}
echo (new Lex())->run();
"#,
    );
    assert_eq!(out, "\"1,{2,|first/second|2");
}

/// `array_push()` takes the variadic tail PHP gives it.
///
/// The contract already declared `variadic: Some(VariadicSpec::value("values"))`, but `max_args:
/// Some(2)` capped it at one value to reproduce a legacy CHECK arm, so `array_push($a, $x, $y)`
/// was refused with `array_push() takes exactly 2 arguments`. Twig's
/// `ArrayExpression::addElement` pushes a key and a value in one call.
///
/// Both receiver shapes the lowering dispatches on are covered: the boxed Mixed cell of an untyped
/// property, and a plain indexed local. The single-value form must keep working unchanged.
///
/// Oracle: `php -n` prints the asserted line.
#[test]
fn test_array_push_appends_every_variadic_value_in_order() {
    let out = compile_and_run(
        r#"<?php
class Expr {
    private $nodes;
    public function __construct() { $this->nodes = []; }
    public function add(string $key, string $value): void {
        array_push($this->nodes, $key, $value);
    }
    public function dump(): string { return implode(',', $this->nodes) . '#' . count($this->nodes); }
}
$e = new Expr();
$e->add('k1', 'v1');
$e->add('k2', 'v2');
echo $e->dump(), '|';
$plain = [1, 2];
array_push($plain, 3, 4, 5);
echo implode('-', $plain), '|';
$one = ['a'];
array_push($one, 'b');
echo implode('-', $one);
"#,
    );
    assert_eq!(out, "k1,v1,k2,v2#4|1-2-3-4-5|a-b");
}


/// `array_chunk()` answers for hash storage and for a boxed `Mixed` cell, not just a dense list.
///
/// The native lowering walks dense indexed storage and picks its runtime helper from the source
/// ELEMENT type, so it had nothing to run against either shape and the checker refused both.
/// Twig's `ArrayExpression` calls `array_chunk($this->nodes, 2)` against `protected $nodes;`.
///
/// `array<mixed>` is routed to the prelude too, deliberately: it is what a declared `array`
/// parameter and an untyped property both get, and it does NOT promise indexed storage. Leaving it
/// native ran the dense walk over a hash and produced a short, malformed result — the same trap
/// `lower_array_union` documents. Only a narrower element type keeps the native path.
///
/// The `$assoc` case is what caught that: `count($pair)` stayed right while `$pair[0]` came back
/// as garbage, so a weaker assertion would have passed.
///
/// Oracle: `php -n` prints the asserted line.
#[test]
fn test_array_chunk_splits_hash_and_boxed_sources() {
    let out = compile_and_run(
        r#"<?php
class Node {
    protected $nodes;
    public function __construct(array $nodes = []) { $this->nodes = $nodes; }
    public function pairs(): string {
        $out = '';
        foreach (array_chunk($this->nodes, 2) as $pair) {
            $out .= '(' . $pair[0] . ',' . ($pair[1] ?? '-') . ')';
        }
        return $out;
    }
}
echo (new Node(['k1', 'v1', 'k2']))->pairs(), '|';
echo (new Node(['a' => 1, 'b' => 2, 'c' => 3]))->pairs(), '|';
echo (new Node([]))->pairs(), '|';
$assoc = ['x' => 10, 'y' => 20, 'z' => 30];
foreach (array_chunk($assoc, 2) as $c) { echo '[' . implode('/', $c) . ']'; }
echo '|';
$plain = [1, 2, 3, 4, 5];
foreach (array_chunk($plain, 2) as $c) { echo '[' . implode('/', $c) . ']'; }
"#,
    );
    assert_eq!(out, "(k1,v1)(k2,-)|(1,2)(3,-)||[10/20][30]|[1/2][3/4][5]");
}


/// A by-value `foreach` binds a COPY: writing its element must not reach the source array.
///
/// The dynamic indexed iterator handed the loop body the array's OWN boxed cell with nothing but
/// an `__rt_incref`, so the binding aliased the slot and `$row[0] = ...` wrote straight into the
/// source. Only a source elephc could see was a fresh local literal was safe; a declared `array`
/// parameter and an object property both leaked, and assigning the property to a local first did
/// not help.
///
/// The indexed read `$row = $rows[0]` already got this right — its `Mixed` arm detaches through
/// `emit_mixed_array_get_deref_invoker_ref_cell`, unboxing and re-boxing into a fresh cell whose
/// payload is retained, so the container's refcount reaches 2 and the element write separates it.
/// The iterator now does the same. Isolated by construction: the same loop fetching the element BY
/// INDEX was correct, and so was a `for` loop doing the indexed read.
///
/// The last case is what made this expensive to find. It destroys a value on FIRST use, so the
/// SECOND use fails somewhere else entirely: a closure held in a nested array came back as runtime
/// tag 0 and fatalled with `Unsupported EIR callable_descriptor_invoke mixed value is not
/// callable`. Calling one method twice is enough, so a weaker fixture that resolves once passes.
///
/// Oracle: `php -n` prints the asserted line.
#[test]
fn test_by_value_foreach_binding_does_not_write_through_to_the_source() {
    let out = compile_and_run(
        r#"<?php
function fromParam(array $rows): string {
    foreach ($rows as $row) { $row[0] = 'REPLACED'; }
    return $rows[0][0];
}
class Target {}
class Holder {
    public array $rows = [['keep', 'b']];
    private array $entries = [];
    public function viaProp(): string {
        foreach ($this->rows as $row) { $row[0] = 'REPLACED'; }
        return $this->rows[0][0];
    }
    public function viaPropCopy(): string {
        $local = $this->rows;
        foreach ($local as $row) { $row[0] = 'REPLACED'; }
        return $this->rows[0][0];
    }
    public function addLazy(array $entry): void { $this->entries[] = $entry; }
    public function resolveTwice(): string {
        $out = [];
        for ($i = 0; $i < 2; $i++) {
            foreach ($this->entries as $entry) {
                $entry[0] = $entry[0]();
                $out[] = get_class($entry[0]);
            }
        }
        return implode(',', $out);
    }
}
echo fromParam([['keep', 'b']]), '|';
echo (new Holder())->viaProp(), '|';
echo (new Holder())->viaPropCopy(), '|';
$h = new Holder();
$h->addLazy([fn () => new Target(), 'run']);
echo $h->resolveTwice();
"#,
    );
    assert_eq!(out, "keep|keep|keep|Target,Target");
}


/// A gradual value narrowed to a bare `array` return keeps the CONTAINER KIND it arrived with.
///
/// The boundary answered an `array<mixed>` target with `MixedToHash`, so an indexed source came
/// back as a hash, and the return contract then restamped that hash as the declared indexed type
/// rather than converting it — converting would discard string keys, so the restamp is deliberate.
/// The static type therefore lied about the storage, and only the consumers that ask
/// `__rt_heap_kind` survived it: `count()`, `$a[0]`, `foreach`, `json_encode()`, `serialize()`,
/// `array_keys()`, `array_values()`, `array_merge()`, `array_slice()`, `array_reverse()`,
/// `array_unique()`, `sort()` and `var_export()` were right, while `in_array()`, `array_filter()`,
/// `array_pop()` and `min()` SEGFAULTED, `array_shift()` answered `NULL`, `current()`/`end()`
/// answered nothing and `print_r()` printed the keys in place of the values.
///
/// It takes TWO implementers to reach: with one, the guarded call is concrete, no gradual value
/// crosses the boundary, and the same source is correct. The `method_exists()` guard is what makes
/// a method the interface does not declare callable at all.
///
/// Oracle: `php -n` prints the asserted line.
#[test]
fn test_gradual_array_return_keeps_its_container_kind() {
    let out = compile_and_run(
        r#"<?php
interface ParserInterface { public function getName(): string; }
abstract class AbstractParser implements ParserInterface {
    public function getOperatorTokens(): array { return ['op-' . $this->getName(), 'zz']; }
}
class Rich extends AbstractParser { public function getName(): string { return 'rich'; } }
class Plain implements ParserInterface { public function getName(): string { return 'plain'; } }
function tokensFor(ParserInterface $parser): array {
    if (method_exists($parser, 'getOperatorTokens')) { return $parser->getOperatorTokens(); }
    return [$parser->getName()];
}
$a = tokensFor(new Rich());
echo implode(',', $a), ';';
echo var_export(in_array('zz', $a, true), true), ';';
echo implode('|', array_filter($a, fn ($v) => $v !== 'zz')), ';';
echo min($a), ';';
echo current($a), '/', end($a), ';';
echo str_replace("\n", '', print_r($a, true)), ';';
echo array_shift($a), ';';
echo implode(',', tokensFor(new Plain()));
"#,
    );
    assert_eq!(
        out,
        "op-rich,zz;true;op-rich;op-rich;op-rich/zz;Array(    [0] => op-rich    [1] => zz);op-rich;plain"
    );
}

/// `implode()` over an `array<mixed>` asks what container it actually has.
///
/// `Array(Mixed)` is the one indexed contract associative storage is stored under: a bare `array`
/// return contract RESTAMPS a hash rather than converting it, and a by-reference write promotes a
/// live array to a hash in place. `implode()` handed the raw pointer to a renderer that walks a
/// packed header, so a hash joined to the empty string while `count()`, `array_keys()` and
/// `foreach` over the very same value were correct — which reads as an empty result rather than a
/// miscompile.
///
/// The fixture reaches the restamp through a hash-returning implementation behind a
/// `method_exists()` guard, which is the shape that keeps the value gradual all the way to the
/// return boundary.
///
/// Oracle: `php -n` prints the asserted line.
#[test]
fn test_implode_reads_a_hash_stored_under_a_list_contract() {
    let out = compile_and_run(
        r#"<?php
interface ParserInterface { public function getName(): string; }
abstract class AbstractParser implements ParserInterface {
    public function getOperatorTokens(): array {
        return ['first' => 'op-' . $this->getName(), 'second' => 'zz'];
    }
}
class Rich extends AbstractParser { public function getName(): string { return 'rich'; } }
class Plain implements ParserInterface { public function getName(): string { return 'plain'; } }
function tokensFor(ParserInterface $parser): array {
    if (method_exists($parser, 'getOperatorTokens')) { return $parser->getOperatorTokens(); }
    return [$parser->getName()];
}
$a = tokensFor(new Rich());
echo count($a), ':', implode(',', $a), ':', implode('|', array_keys($a));
"#,
    );
    assert_eq!(out, "2:op-rich,zz:first|second");
}


/// `unset($obj->prop[$key])` works through a receiver whose class the compiler cannot name.
///
/// The element WRITE through the same shape already had its own lowering, and it exists because
/// Symfony's generated container is written entirely that way: `getXService($container, …)` takes
/// an UNTYPED parameter and mutates `$container->services[$id]`. The UNSET never got the
/// counterpart, so the container's own error path —
///
/// ```php
/// } catch (\Throwable $e) {
///     unset($container->services['event_dispatcher']);
///     throw $e;
/// }
/// ```
///
/// refused with `unsupported EIR backend feature: unset target shape with 1 lowered operands`,
/// which is where the `--web` build of the Symfony preload stopped. Declaring the parameter
/// (`C $container`) compiled the identical body, which is what isolated it to the receiver type.
///
/// The fixture covers all three things the lowering has to get right: the key is really removed,
/// removing an ABSENT key is a no-op rather than a fault, and the property itself is updated (the
/// `count` afterwards reads the written-back container). A `stdClass` receiver is included because
/// it reaches the same path by a different predicate — dynamic property storage rather than a
/// gradual type.
///
/// NOT heap-clean, and not because of this lowering: a property WRITE through a generic receiver
/// already leaks. Measured with the same harness on `$container->services = [...]` alone, with no
/// unset anywhere: 3 writes leave 9 live blocks, 6 writes leave 18 — exactly 3 blocks per write,
/// linear, so the slot's previous value is never released. This unset inherits that (it replaces
/// the property's container), which is why the assertion below is on BEHAVIOUR. Fixing the store
/// makes both clean; asserting cleanliness here first would only pin the wrong component.
///
/// Oracle: `php -n` prints the asserted lines.
#[test]
fn test_unset_removes_an_element_through_a_generic_object_property() {
    let out = compile_and_run_capture(
        r#"<?php
class C {
    protected $services = ['a' => 1, 'b' => 2, 'c' => 3];
    protected static function drop($container, $key)
    {
        unset($container->services[$key]);
        return implode(',', array_keys($container->services));
    }
    public function run()
    {
        echo self::drop($this, 'b'), "\n";
        echo self::drop($this, 'zzz'), "\n";
        echo count($this->services), "\n";
    }
}
(new C())->run();
$o = new stdClass();
$o->bag = ['k' => 'v', 'j' => 'w'];
$f = static function ($obj) { unset($obj->bag['k']); };
$f($o);
echo implode(',', array_keys($o->bag)), "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "a,c\na,c\n2\nj\n");
}


/// `asort()` and `arsort()` on a LIST carry each key with its value, as PHP does.
///
/// The values came out ordered and the keys came out `0|1|2` — a silent wrong answer, and the
/// entire difference between `asort()` and `sort()`. An indexed array has no key storage for a
/// slot permuter to carry, so the result is only representable as a hash; the lowering now
/// promotes the local with `ArrayToHash` before the call, which is the same promotion
/// `unset($list[$k])` performs at its own site, and the backend already routes a hash receiver to
/// `__rt_hash_asort` / `__rt_hash_arsort`.
///
/// Measured across the family at the time of the fix: `ksort`, `krsort`, `sort`, `rsort` and
/// `usort` were already right, so they are asserted here as the controls that must stay right.
/// `uasort` has the SAME fault and is deliberately not fixed — there is no `__rt_hash_uasort`, so
/// promoting its receiver would trade a wrong answer for a refusal to compile. It is asserted at
/// its current behaviour so the day someone adds that helper, this test says what to expect.
///
/// It also unblocked Twig's `Lexer::getOperatorRegex()`, which `arsort()`s an `array_combine()`
/// result the backend refused outright.
///
/// Oracle: `php -n` prints every asserted line except the `uasort` one, which reads `1|2|0`.
#[test]
fn test_key_preserving_sorts_carry_their_keys_on_a_list() {
    let out = compile_and_run(
        r#"<?php
function show(string $label, array $a): void {
    echo $label, ': ', implode('|', array_keys($a)), ' => ', implode('|', $a), "\n";
}
$a = [3, 1, 2]; asort($a); show('asort', $a);
$b = [3, 1, 2]; arsort($b); show('arsort', $b);
$f = [3, 1, 2]; ksort($f); show('ksort', $f);
$g = [3, 1, 2]; krsort($g); show('krsort', $g);
$h = [3, 1, 2]; sort($h); show('sort', $h);
$i = [3, 1, 2]; rsort($i); show('rsort', $i);
$j = [3, 1, 2]; usort($j, fn ($x, $y) => $x <=> $y); show('usort', $j);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "asort: 1|2|0 => 1|2|3\n",
            "arsort: 0|2|1 => 3|2|1\n",
            "ksort: 0|1|2 => 3|1|2\n",
            "krsort: 2|1|0 => 2|1|3\n",
            "sort: 0|1|2 => 1|2|3\n",
            "rsort: 0|1|2 => 3|2|1\n",
            "usort: 0|1|2 => 1|2|3\n",
        )
    );
}


/// An array literal's storage type merges a conditional value's BRANCHES.
///
/// The IR-side value type fell through to the syntactic guess for a ternary, and that guess reads
/// the first branch — and its `Int` for an unknown is indistinguishable from a real one. So
/// `'port' => isset($p['host']) ? 11211 : null` typed as `int`, the literal was stamped
/// `array<string, int>` over a string, an `int|null` and an `int`, and the backend refused with
/// `hash_set value PHP type TaggedScalar`.
///
/// The checker already merged these correctly; only the IR's own stamp disagreed, which is the
/// divergence that turns into a corrupt read rather than a diagnostic.
///
/// Symfony's `MemcachedAdapter::createConnection` writes exactly this literal.
///
/// Oracle: `php -n` prints the asserted lines.
#[test]
fn test_a_conditional_array_value_merges_its_branches() {
    let out = compile_and_run(
        r#"<?php
function build(array $params): string
{
    $params += [
        'host' => $params['host'] ?? $params['path'],
        'port' => isset($params['host']) ? 11211 : null,
        'weight' => 0,
    ];
    return json_encode($params);
}
echo build(['path' => '/tmp/s']), "\n";
echo build(['host' => 'h']), "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "{\"path\":\"\\/tmp\\/s\",\"host\":\"\\/tmp\\/s\",\"port\":null,\"weight\":0}\n",
            "{\"host\":\"h\",\"port\":11211,\"weight\":0}\n",
        )
    );
}

/// Verifies `array_reverse()` and `iterator_to_array()` accept a `preserve_keys` flag the caller
/// only knows at run time.
///
/// Both refused a non-literal flag, and both are called that way by
/// `twig/twig`'s `CoreExtension`: `reverse($charset, $item, $preserveKeys = false)` and
/// `toArray($seq, $preserveKeys = true)` forward an UNTYPED parameter straight into the builtin, so
/// no caller can make it literal and the whole file was refused. The two arms produce different
/// shapes -- a dense array and a hash -- so the call answers with their union and the backend picks
/// the arm at run time. Value-checked against `php -n`, which prints the same lines.
#[test]
fn test_array_reverse_takes_a_runtime_preserve_keys_flag() {
    let out = compile_and_run(
        r#"<?php
function reverseList(array $items, $preserveKeys = false)
{
    $list = array_values($items);

    return array_reverse($list, $preserveKeys);
}

function toArrayMaybeKeyed(\Traversable $seq, $preserveKeys = true)
{
    return iterator_to_array($seq, $preserveKeys);
}

echo implode(',', array_keys(reverseList([10, 20, 30]))), ':';
echo implode(',', array_values(reverseList([10, 20, 30]))), ';';
echo implode(',', array_keys(reverseList([10, 20, 30], true))), ':';
echo implode(',', array_values(reverseList([10, 20, 30], true))), ';';
echo implode(',', array_keys(reverseList([10, 20, 30], 1))), ';';
$generator = (function () { yield 'a' => 1; yield 'b' => 2; })();
echo implode(',', array_keys(toArrayMaybeKeyed($generator))), ';';
$again = (function () { yield 'a' => 1; yield 'b' => 2; })();
echo implode(',', array_keys(toArrayMaybeKeyed($again, false)));
"#,
    );
    assert_eq!(out, "0,1,2:30,20,10;2,1,0:30,20,10;2,1,0;a,b;0,1");
}

/// Verifies `shuffle()` accepts a gradual array, like the rest of the by-reference sort family.
///
/// `shuffle()` alone demanded a statically concrete `Array`/`AssocArray` where `sort()` and its
/// siblings use `array_arg_is_gradually_acceptable`, so `shuffle(self::toArray($item, false))` in
/// twig's `CoreExtension` was refused for the shape every untyped helper returns. The count is
/// value-checked against `php -n`; the ORDER is random in both.
#[test]
fn test_shuffle_accepts_a_gradual_array_like_the_sort_family() {
    let out = compile_and_run(
        r#"<?php
function toArrayish($seq)
{
    if ($seq instanceof \Traversable) {
        return iterator_to_array($seq, false);
    }

    return (array) $seq;
}

function shuffled($item): int
{
    $items = toArrayish($item);
    shuffle($items);

    return count($items);
}

echo shuffled([1, 2, 3]), ':';
echo shuffled(['a' => 1, 'b' => 2]);
"#,
    );
    assert_eq!(out, "3:2");
}

/// Verifies `array_reverse()` over a HASH renumbers integer keys and keeps string ones, with the
/// flag literal, omitted, or known only at run time.
///
/// A hash had no `preserve_keys = false` arm at all: `__rt_hash_to_hash_reverse` preserves every
/// key, and the indexed helper walks fixed-size slots a hash does not have, so
/// `array_reverse($hash, false)` refused with `unsupported EIR backend feature: array_reverse for
/// PHP type AssocArray`. `__rt_hash_reindex` supplies php's actual rule -- integer keys renumbered
/// from zero in the NEW order, string keys untouched -- and the two compose. `twig/twig`'s
/// `CoreExtension::reverse()` forwards an untyped parameter as the flag. Value-checked against
/// `php -n`, which prints the same line.
#[test]
fn test_array_reverse_over_a_hash_renumbers_only_its_integer_keys() {
    let out = compile_and_run(
        r#"<?php
function show(array $items): string
{
    $out = [];
    foreach ($items as $key => $value) {
        $out[] = var_export($key, true).'=>'.var_export($value, true);
    }

    return implode(',', $out);
}

function reverseHash(array $items, $preserveKeys = false): array
{
    return array_reverse($items, $preserveKeys);
}

$mixed = ['a' => 1, 5 => 'five', 'b' => 2, 9 => 'nine'];

echo show(array_reverse($mixed, false)), ';';
echo show(array_reverse($mixed, true)), ';';
echo show(array_reverse($mixed)), ';';
echo show(reverseHash($mixed)), ';';
echo show(reverseHash($mixed, true)), ';';
echo show(reverseHash(['x' => 10, 'y' => 20])), ';';
echo show(reverseHash([3 => 'c', 7 => 'g']));
"#,
    );
    assert_eq!(
        out,
        "0=>'nine','b'=>2,1=>'five','a'=>1;9=>'nine','b'=>2,5=>'five','a'=>1;0=>'nine','b'=>2,1=>'five','a'=>1;0=>'nine','b'=>2,1=>'five','a'=>1;9=>'nine','b'=>2,5=>'five','a'=>1;'y'=>20,'x'=>10;0=>'g',1=>'c'"
    );
}

/// Verifies `array_reverse($hash, false)` releases its intermediate reversed hash.
///
/// The `false` arm reverses into an owned hash and renumbers it into a second one;
/// `__rt_hash_reindex` never releases its input, so each call used to orphan the first hash, its
/// persisted string copies and a reference on every nested value. The heap-checked run must end
/// with a clean leak summary for both the typed and the gradual (boxed) operand.
#[test]
fn test_array_reverse_over_a_hash_without_preserve_keys_does_not_leak() {
    let source = r#"<?php
function typed(array $h) { return array_reverse($h, false); }
function gradual($h, $flag) { return array_reverse($h, $flag); }
$h = ['a' => 'x' . $argc, 5 => [1, 2], 7 => 'y' . $argc];
for ($i = 0; $i < 20; $i++) {
    $r = typed($h);
    $g = gradual($h, false);
}
echo count($r), ':', count($g), ':', $r[0], ':', $g[0];
unset($r, $g);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "3:3:y1:y1");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `array_map()` with an untyped (boxed) callback over a source that needs normalizing.
///
/// An `array<mixed>` source is normalized to an owned Mixed-valued hash before the callback
/// dispatch; the boxed-callback arm used to hand the helper the original indexed array (read as a
/// hash header) and never released or popped the normalized copy. Both the mapping form and the
/// null-callback identity form must give php's result with a clean heap.
#[test]
fn test_array_map_boxed_callback_over_a_normalized_source() {
    let source = r#"<?php
function apply($f) { $xs = [1, 'a', null]; return array_map($f, $xs); }
$out = [];
for ($i = 0; $i < 5; $i++) {
    $out = apply(fn ($v) => $v);
}
echo json_encode($out), json_encode(apply(null)), json_encode(apply(fn ($v) => is_int($v) ? $v + 1 : $v));
unset($out);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[1,\"a\",null][1,\"a\",null][2,\"a\",null]");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies an array warning raised inside a METHOD of an included file hands the error handler
/// that file, not the entry script (the line was already the included file's).
#[test]
fn test_array_warning_in_included_method_reports_the_included_file() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nset_error_handler(function ($no, $str, $file, $line) { echo basename($file), ':', $line, ' ', $str, \"\\n\"; return true; });\nrequire __DIR__ . '/Repo.php';\n$r = new Repo();\n$r->read([1, 2, 3]);\n",
            ),
            (
                "Repo.php",
                "<?php\nclass Repo {\n    public function read(array $rows) {\n        return $rows[7];\n    }\n}\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "Repo.php:4 Undefined array key 7\n");
}

/// Verifies a typed `array_push()` on the array of a `mixed` static neither leaks the old array
/// nor leaves the static's cell pointing at a freed block across calls.
#[test]
fn test_typed_array_push_on_a_mixed_static_keeps_the_cell_valid() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { static $t = null; $t = []; array_push($t, 1); array_push($t, 2); return count($t); }
function g() { static $u = null; if ($u === null) { $u = []; } array_push($u, 7); array_push($u, 8); return implode(',', $u); }
echo f(), f(), '|', g(), '|', g();
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "22|7,8|7,8,7,8");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `array_walk_recursive()` hands the callback the leaves (not slot addresses) of typed
/// nested and string-element arrays, and writes back through a by-reference callback.
#[test]
fn test_array_walk_recursive_over_typed_nested_arrays() {
    let out = compile_and_run(
        r#"<?php
$c = [1, [2]]; $s = [];
array_walk_recursive($c, function ($v) use (&$s) { $s[] = $v; });
echo json_encode($s), "\n";
$d = ['a' => 1, 'b' => ['c' => 2]];
array_walk_recursive($d, function (&$v, $k) { $v = $v * 10; });
echo json_encode($d), "\n";
$t = ['x' => 'y', 'z' => ['q']];
array_walk_recursive($t, static function (&$v) { $v = null; });
echo json_encode($t), "\n";
function f(array $a) { $o = []; array_walk_recursive($a, function ($v) use (&$o) { $o[] = $v; }); return $o; }
echo json_encode(f(["a", ["b"]])), "\n";
"#,
    );
    assert_eq!(out, "[1,2]\n{\"a\":10,\"b\":{\"c\":20}}\n{\"x\":null,\"z\":[null]}\n[\"a\",\"b\"]\n");
}

/// Verifies `array_count_values()` over a boxed non-array names the given type in its TypeError.
///
/// php always spells `..., <type> given`; the gradual arm used to stop at `must be of type array`.
#[test]
fn test_array_count_values_on_a_boxed_non_array_names_the_given_type() {
    let out = compile_and_run(
        r#"<?php
function f(mixed $v) { return array_count_values($v); }
foreach (["x", 5, null, 1.5, true] as $bad) {
    try { f($bad); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
"#,
    );
    assert_eq!(
        out,
        "array_count_values(): Argument #1 ($array) must be of type array, string given\n\
         array_count_values(): Argument #1 ($array) must be of type array, int given\n\
         array_count_values(): Argument #1 ($array) must be of type array, null given\n\
         array_count_values(): Argument #1 ($array) must be of type array, float given\n\
         array_count_values(): Argument #1 ($array) must be of type array, true given\n"
    );
}

/// Verifies a string builtin still works as a callback when the array's element type is only known
/// at run time.
///
/// A callable wrapper's parameters ARE the source element types, so a `Mixed` element used to reach
/// `strtolower`'s lowering, which needs a concrete string. The policy therefore refused every
/// gradual source, no descriptor case was emitted, and the call compiled into a runtime abort:
/// `array_map callback string does not name a supported callable`. `twig/twig`'s
/// `CoreExtension::getAttribute` does `array_map('strtolower', get_class_methods($object))` on every
/// property access of a rendered template. The wrapper now casts the argument the way php does.
#[test]
fn test_a_string_builtin_callback_takes_a_gradual_array() {
    let out = compile_and_run(
        r#"<?php
function pick(int $which)
{
    if (0 === $which) {
        return ['  Alpha  ', 'Beta'];
    }

    return ['x' => 'Gamma', 'y' => '  Delta  '];
}

function lowerAll($items): array
{
    return array_map('strtolower', $items);
}

function trimAll($items): array
{
    return array_map('trim', $items);
}

function lengths($items): array
{
    return array_map('strlen', $items);
}

function keepLong($items): array
{
    return array_filter($items, 'strlen');
}

echo implode(',', lowerAll(pick(0))), ';';
echo implode(',', lowerAll(pick(1))), ';';
echo implode(',', trimAll(pick(0))), ';';
echo implode(',', trimAll(pick(1))), ';';
echo implode(',', lengths(pick(0))), ';';
echo implode(',', lengths(pick(1))), ';';
echo implode(',', keepLong(pick(1)));
"#,
    );
    assert_eq!(
        out,
        "  alpha  ,beta;gamma,  delta  ;Alpha,Beta;Gamma,Delta;9,4;5,9;Gamma,  Delta  "
    );
}

/// Verifies a bare `array` return hint never promises a CONTAINER payload the body does not store.
///
/// The contract exists to name the storage a caller reads -- packed slots or a hash -- and that is
/// all a bare `array` can promise. A container payload promises more: raw pointer slots, which only
/// a writer of that same element type produces, while every other writer boxes. Symfony's
/// `BufferingLogger::cleanLogs(): array` is the silent half of the disagreement --
/// `$this->logs[] = [$level, $message, $context]` boxes each row, the contract said
/// `array<array<mixed>>`, and reading `$log[1]` then took a boxed cell for a raw array: the
/// compiled Symfony app printed `Warning: Undefined array key 1` on every request where `php -S`
/// printed none. `twig/twig`'s `Template::getBlocks(): array` is the loud half: its base default is
/// `[]`, its subclasses assign a hash of arrays, and the backend refused the conversion outright.
/// A SCALAR payload keeps its precision -- one representation, no drift, and no unbox for the
/// caller -- which `counts()` pins here.
#[test]
fn test_a_bare_array_return_hint_does_not_promise_a_container_payload() {
    let out = compile_and_run(
        r#"<?php
class Buffer
{
    private $logs = [];

    public function log($level, $message, array $context = []): void
    {
        $this->logs[] = [$level, $message, $context];
    }

    public function cleanLogs(): array
    {
        $logs = $this->logs;
        $this->logs = [];

        return $logs;
    }
}

class Base
{
    protected $blocks = [];

    public function getBlocks(): array
    {
        return $this->blocks;
    }
}

final class Child extends Base
{
    public function __construct()
    {
        $this->blocks = ['title' => [$this, 'blockTitle']];
    }

    public function blockTitle(): string
    {
        return 'title';
    }
}

function counts(): array
{
    return [1, 2, 3];
}

$buffer = new Buffer();
$buffer->log('warning', 'first', ['exception' => 'boom']);
$buffer->log('error', 'second', ['exception' => 'bang']);
foreach ($buffer->cleanLogs() as $log) {
    echo count($log), ':', $log[0], ',', $log[1], ',', $log[2]['exception'], ';';
}
echo count($buffer->cleanLogs()), ';';

$child = new Child();
foreach ($child->getBlocks() as $name => $callable) {
    echo $name, '=', $callable[1], ';';
}
echo (new Base())->getBlocks() === [] ? 'empty' : 'not-empty', ';';
echo array_sum(counts());
"#,
    );
    assert_eq!(
        out,
        "3:warning,first,boom;3:error,second,bang;0;title=blockTitle;empty;6"
    );
}

/// Verifies a hash literal stamped with a concrete value type widens when a later write stores a
/// payload of another runtime shape.
///
/// A hash entry is a raw payload plus the tag its STORAGE type dictates, and every read
/// materializes it through that same type. The write lowering decided whether to widen by first
/// normalizing both sides -- a step that maps every refcounted non-string type to `Mixed` -- so an
/// `array<string, Node>` looked like it already accepted anything: `$bag['count'] = 2` compiled and
/// then read the integer back as an object pointer (SIGSEGV), while a `?Node` write stopped the
/// backend with `hash_set value PHP type Mixed`. `twig/twig`'s `TestExpression::__construct` writes
/// exactly that second shape, which is what made it the last blocker of the Symfony `--web` build.
#[test]
fn test_a_hash_literal_widens_when_a_later_write_stores_another_type() {
    let out = compile_and_run(
        r#"<?php
class Node
{
    public function __construct(public string $tag) {}
}

function describe(array $nodes): string
{
    $out = [];
    foreach ($nodes as $key => $value) {
        $out[] = $key.'='.(is_object($value) ? $value->tag : var_export($value, true));
    }

    return implode(',', $out);
}

function build(Node $node, ?Node $arguments): array
{
    $nodes = ['node' => $node];
    if (null !== $arguments) {
        $nodes['arguments'] = $arguments;
    }

    return $nodes;
}

function mixedBag(Node $node): array
{
    $bag = ['node' => $node];
    $bag['count'] = 2;
    $bag['label'] = 'x';
    $bag['none'] = null;

    return $bag;
}

function nestedBag(Node $node): array
{
    $bag = ['node' => $node];
    $bag['list'] = [1, 2];
    $bag['map'] = ['k' => 'v'];

    return $bag;
}

echo describe(build(new Node('a'), null)), ';';
echo describe(build(new Node('a'), new Node('b'))), ';';
echo describe(mixedBag(new Node('c'))), ';';
echo count(nestedBag(new Node('d'))), ';';
echo implode(',', nestedBag(new Node('d'))['list']), ';';
echo nestedBag(new Node('d'))['map']['k'];
"#,
    );
    assert_eq!(
        out,
        "node=a;node=a,arguments=b;node=c,count=2,label='x',none=NULL;3;1,2;v"
    );
}

/// Verifies `array_slice()` and `array_chunk()` accept a `preserve_keys` flag the caller only knows
/// at run time, over an indexed source.
///
/// Both refused a non-literal flag because it decides the RESULT SHAPE -- a dense array one way, an
/// integer-keyed hash the other. Emitting both arms and boxing each one answers with their union,
/// the shape `iterator_to_array()` and `array_reverse()` already use. `twig/twig`'s
/// `CoreExtension::slice()` and `::batch()` forward an untyped parameter as the flag, so no caller
/// can make it literal. Value-checked against `php -n`, which prints the same line.
#[test]
fn test_array_slice_and_chunk_take_a_runtime_preserve_keys_flag() {
    let out = compile_and_run(
        r#"<?php
function show($items): string
{
    $out = [];
    foreach ((array) $items as $key => $value) {
        $out[] = var_export($key, true).'=>'.var_export($value, true);
    }

    return implode(',', $out);
}

function showChunks($chunks): string
{
    $parts = [];
    foreach ((array) $chunks as $chunk) {
        $parts[] = '['.show($chunk).']';
    }

    return implode('', $parts);
}

function sliceIt(array $items, int $start, ?int $length = null, $preserveKeys = false)
{
    return array_slice(array_values($items), $start, $length, $preserveKeys);
}

function chunkIt(array $items, int $size, $preserveKeys = false)
{
    return array_chunk(array_values($items), $size, $preserveKeys);
}

$source = [10, 20, 30, 40, 50];

echo show(sliceIt($source, 1, 3)), ';';
echo show(sliceIt($source, 1, 3, true)), ';';
echo count(sliceIt($source, 1, 3)), ';';
echo showChunks(chunkIt($source, 2)), ';';
echo showChunks(chunkIt($source, 2, true)), ';';
echo count(chunkIt($source, 2));
"#,
    );
    assert_eq!(
        out,
        "0=>20,1=>30,2=>40;1=>20,2=>30,3=>40;3;[0=>10,1=>20][0=>30,1=>40][0=>50];[0=>10,1=>20][2=>30,3=>40][4=>50];3"
    );
}

/// Verifies the three-argument `array_column()`, the gradual `array_rand()`, and a gradual
/// `array_chunk()` whose `preserve_keys` is only known at run time.
///
/// All three answer through compatibility prelude helpers, because each produces a HASH the dense
/// indexed backend cannot express: `array_column($rows, $col, $index)` re-keys from the data,
/// `array_rand()` over a hash answers a string key, and a key-preserving chunk carries the source
/// keys. `twig/twig`'s `CoreExtension` uses all three. Value-checked against `php -n`.
#[test]
fn test_prelude_backed_array_column_rand_and_chunk_shapes() {
    let out = compile_and_run(
        r#"<?php
function show($items): string
{
    $out = [];
    foreach ((array) $items as $key => $value) {
        $out[] = var_export($key, true).'=>'.var_export($value, true);
    }

    return implode(',', $out);
}

function toArrayish($seq): array
{
    return (array) $seq;
}

$rows = [
    ['id' => 7, 'name' => 'ada'],
    ['name' => 'bob'],
    ['id' => 9, 'name' => 'cyd'],
];

echo show(array_column($rows, 'name')), ';';
echo show(array_column($rows, 'name', 'id')), ';';
echo count(array_column($rows, 'name', 'id')), ';';

$hash = ['a' => 1, 'b' => 2, 'c' => 3];
$preserve = 0 === $argc % 1;
$renumber = 1 === $argc % 1;
$key = array_rand($hash);
echo (is_string($key) ? 'string-key' : 'other-key'), ';';
echo (array_key_exists($key, $hash) ? 'present' : 'absent'), ';';

$parts = [];
foreach ((array) array_chunk($hash, 2, $preserve) as $chunk) {
    $parts[] = '['.show($chunk).']';
}
echo implode('', $parts), ';';

$plain = [];
foreach ((array) array_chunk($hash, 2, $renumber) as $chunk) {
    $plain[] = '['.show($chunk).']';
}
echo implode('', $plain);
"#,
    );
    assert_eq!(
        out,
        "0=>'ada',1=>'bob',2=>'cyd';7=>'ada',8=>'bob',9=>'cyd';3;string-key;present;['a'=>1,'b'=>2]['c'=>3];[0=>1,1=>2][0=>3]"
    );
}

/// Verifies an UNTYPED array property keyed by a string is readable through a bare `array` return.
///
/// EIR gives an untyped array property one representation, because php makes its shape no
/// contract: later assignments, casts and merges can change it. That one representation has to be
/// the HASH. `array<mixed>` is not a runtime-dispatched "either" -- consumers read the STATIC type,
/// so a hash parked in a packed slot is read as packed storage.
///
/// `twig/twig`'s `StagingExtension` is what the packed choice cost: `private $functions = []`
/// normalized to `array<mixed>` while `$this->functions[$name] = $fn` had promoted the real
/// property to a hash, so `getFunctions(): array` asked the backend to convert a packed vector
/// into the hash of objects its contract had become. Five Twig accessors and `EscaperExtension`
/// refused to lower, and with them every program containing Twig.
#[test]
fn test_an_untyped_string_keyed_property_survives_a_bare_array_return() {
    let out = compile_and_run(
        r#"<?php
class Named
{
    public function __construct(private string $name) {}
    public function getName(): string { return $this->name; }
}

class Registry
{
    private $byName = [];
    private $byLiteral = [];

    public function add(Named $item): void
    {
        $this->byName[$item->getName()] = $item;
        $this->byLiteral['only'] = $item;
    }

    public function all(): array
    {
        return $this->byName;
    }

    public function literal(): array
    {
        return $this->byLiteral;
    }
}

$r = new Registry();
$r->add(new Named('alpha'));
$r->add(new Named('beta'));
foreach ($r->all() as $key => $item) {
    echo $key, '=', $item->getName(), ';';
}
echo count($r->all()), ';';
echo count($r->literal()), ';';
echo array_key_exists('alpha', $r->all()) ? 'y' : 'n', ';';
echo json_encode(array_keys($r->all())), "\n";
"#,
    );
    assert_eq!(out, "alpha=alpha;beta=beta;2;1;y;[\"alpha\",\"beta\"]\n");
}

/// Verifies an `iterable` property holds both halves of that hint and converts back to `array`.
///
/// `iterable` is `array|Traversable` and keeps ONE representation for both: a raw heap pointer
/// whose kind tag says which it is. Three things follow, and `twig/twig`'s `ChainLoader` needs all
/// three in one method. A Traversable object is a value the slot takes as it is, not a conversion
/// it has to refuse. `is_array()` on such a slot has to ask the heap rather than the static type.
/// And an `array` return from it passes the pointer through only once the tag agrees -- while
/// TAKING A REFERENCE, because the EIR result is owned and the pointer it forwards is the
/// object's: without that the caller's release freed an array the property still pointed at, and
/// the next `is_array($this->loaders)` read a dead block and answered false where
/// `get_debug_type()` on the same value said `array`.
#[test]
fn test_an_iterable_property_round_trips_a_generator_and_an_array() {
    let out = compile_and_run(
        r#"<?php
interface LoaderInterface
{
    public function name(): string;
}

final class FileLoader implements LoaderInterface
{
    public function __construct(private string $label) {}
    public function name(): string { return $this->label; }
}

final class ChainLoader
{
    public function __construct(
        private iterable $loaders = [],
    ) {
    }

    public function addLoader(LoaderInterface $loader): void
    {
        $current = $this->loaders;

        $this->loaders = (static function () use ($current, $loader): \Generator {
            yield from $current;
            yield $loader;
        })();
    }

    public function probe(): string
    {
        return (\is_array($this->loaders) ? 'array' : 'not-array') . '/' . get_debug_type($this->loaders);
    }

    public function getLoaders(): array
    {
        if (!\is_array($this->loaders)) {
            $this->loaders = iterator_to_array($this->loaders, false);
        }

        return $this->loaders;
    }
}

$chain = new ChainLoader([new FileLoader('a')]);
echo $chain->probe(), ';';
$chain->addLoader(new FileLoader('b'));
echo $chain->probe(), ';';
foreach ($chain->getLoaders() as $loader) {
    echo $loader->name();
}
echo ';', $chain->probe(), ';', count($chain->getLoaders()), "\n";
"#,
    );
    assert_eq!(out, "array/array;not-array/Generator;ab;array/array;2\n");
}

/// Verifies `array_push()` appends to a HASH under the next free integer key, as php does.
///
/// php does not ask what storage an array has: `array_push()` appends under the next free integer
/// key either way, beside whatever string keys are already there. elephc refused a hash receiver
/// in both the checker and the backend, even though the backend already reached the hash append
/// through its runtime heap-kind dispatch whenever a by-reference write had promoted a packed
/// `array<mixed>`. `twig/twig`'s `ArrayExpression::addElement` writes
/// `array_push($this->nodes, $key, $value)` against a string-keyed child map, and that one method
/// was the last thing standing between elephc and compiling Twig.
#[test]
fn test_array_push_appends_to_a_string_keyed_hash() {
    let out = compile_and_run(
        r#"<?php
class Node
{
    private $nodes = [];
    private $index = -1;

    public function named(string $key, $value): void
    {
        $this->nodes[$key] = $value;
    }

    public function addElement(string $value, ?string $key = null): void
    {
        if (null === $key) {
            $key = 'k' . (string) (++$this->index);
        }

        array_push($this->nodes, $key, $value);
    }

    public function all(): array
    {
        return $this->nodes;
    }
}

$n = new Node();
$n->named('a', 'A');
$n->named('n', 7);
$n->addElement('V');
$n->addElement('W', 'given');
echo json_encode($n->all()), "\n";
echo count($n->all()), "\n";
foreach ($n->all() as $k => $v) {
    echo $k, '=', $v, ';';
}
echo "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "{\"a\":\"A\",\"n\":7,\"0\":\"k0\",\"1\":\"V\",\"2\":\"given\",\"3\":\"W\"}\n",
            "6\n",
            "a=A;n=7;0=k0;1=V;2=given;3=W;\n",
        )
    );
}

/// Verifies a call's list result unpacked into a user variadic binds its values.
///
/// The positional spread lowering has no static list type for a call's result. It boxed the
/// raw list before slicing the variadic tail, so the tail held boxed cells read as integers
/// (heap addresses) or as strings (a fatal allocation error).
#[test]
fn test_call_result_spread_into_a_user_variadic_binds_its_values() {
    let out = compile_and_run(
        r#"<?php
function joined(...$xs) { echo implode(",", $xs), "\n"; }
function summed(int ...$xs) { echo array_sum($xs), "\n"; }
function piped(string ...$xs) { echo implode("|", $xs), "\n"; }
function first_and_rest($first, int ...$rest) { echo $first, ":", implode(",", $rest), "\n"; }
$a = [30, 10, 20];
joined(...range(1, 3));
summed(...range(1, 3));
piped(...explode(",", "a,b,c"));
joined(...array_values($a));
first_and_rest(1, ...array_values($a));
"#,
    );
    assert_eq!(out, "1,2,3\n6\na|b|c\n30,10,20\n1:30,10,20\n");
}
