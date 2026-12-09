//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of array suites, including array basic, array integer values, and array assign.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use crate::support::*;

/// A reference created in the loop can advance the counter through another local.
#[test]
fn test_reference_counter_alias_inside_loop_takes_hash_storage() {
    let source = r#"<?php
$a = [];
for ($i = 0; $i < 4; $i++) {
    $r = &$i;
    $r += 2;
    $a[$i] = $i;
}
echo json_encode($a);
"#;
    assert_eq!(compile_and_run(source), "{\"2\":2,\"5\":5}");
}

/// References established before the loop invalidate the counter's packed-storage proof.
#[test]
fn test_reference_counter_alias_before_loop_takes_hash_storage() {
    let source = r#"<?php
$i = 0;
$r = &$i;
$a = [];
for ($i = 0; $i < 4; $i++) {
    $r += 2;
    $a[$i] = $i;
}
echo json_encode($a);
"#;
    assert_eq!(compile_and_run(source), "{\"2\":2,\"5\":5}");
}

/// Foreach key and value variables can each overwrite the surrounding loop's counter.
#[test]
fn test_foreach_counter_rebinding_takes_hash_storage() {
    let source = r#"<?php
$a = [];
for ($i = 0; $i < 3; $i++) {
    foreach ([7] as $i) {}
    $a[$i] = $i;
}
$b = [];
for ($j = 0; $j < 3; $j++) {
    foreach ([7 => 1] as $j => $value) {}
    $b[$j] = $j;
}
echo json_encode($a), "|", json_encode($b);
"#;
    assert_eq!(compile_and_run(source), "{\"7\":7}|{\"7\":7}");
}

// --- Phase 12: v0.6 — Associative arrays, switch, match ---

/// Verifies assigning PHP null to an already typed associative entry preserves a readable null.
#[test]
fn test_hash_set_accepts_null_after_concrete_value() {
    let out = compile_and_run(
        r#"<?php
$values = ["name" => "elephc"];
$values["name"] = null;
var_dump($values["name"]);
"#,
    );
    assert_eq!(out, "NULL\n");
}

/// Verifies an explicit string cast of a Stringable object can index an associative array.
#[test]
fn test_hash_key_accepts_explicitly_cast_stringable_object() {
    let out = compile_and_run(
        r#"<?php
final class AliasKey {
    public function __toString(): string {
        return "service.alias";
    }
}
$values = ["service.alias" => 7];
$key = new AliasKey();
echo $values[(string) $key];
"#,
    );
    assert_eq!(out, "7");
}

/// Verifies a short-circuited nested key probe remains lowerable when flow typing models the
/// unreachable second array operand as null.
#[test]
fn test_array_key_exists_unreachable_null_operand_is_lowerable() {
    let out = compile_and_run(
        r#"<?php
$rows = [];
if (isset($rows["missing"]) && array_key_exists("child", $rows["missing"])) {
    echo "bad";
}
echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Compiles a PHP script with two static string-keyed entries and verifies the first value is echoed.
#[test]
fn test_assoc_array_basic() {
    let out = compile_and_run(
        r#"<?php
$m = ["name" => "Alice", "city" => "NYC"];
echo $m["name"];
"#,
    );
    assert_eq!(out, "Alice");
}

/// Compiles a PHP script with three static string keys mapping to integer values and verifies addition.
#[test]
fn test_assoc_array_int_values() {
    let out = compile_and_run(
        r#"<?php
$m = ["a" => 1, "b" => 2, "c" => 3];
echo $m["a"] + $m["b"] + $m["c"];
"#,
    );
    assert_eq!(out, "6");
}

/// Verifies nullable integer keys preserve their inline tag: integers stay integer keys and
/// PHP null normalizes to the empty-string key rather than being rejected by hash lowering.
#[test]
fn test_assoc_array_nullable_integer_tagged_scalar_keys() {
    let out = compile_and_run(
        r#"<?php
function nullable_key(bool $useNull): ?int {
    return $useNull ? null : 7;
}
$values = ["seed" => 0];
unset($values["seed"]);
$values[nullable_key(false)] = 11;
$values[nullable_key(true)] = 22;
foreach ($values as $key => $value) {
    echo "[", $key, ":", $value, "]";
}
echo "|", $values[null];
"#,
    );
    assert_eq!(out, "[7:11][:22]|22");
}

/// Verifies an associative literal stores the declared object result of a method call instead of
/// stamping the hash value layout from the syntactic integer fallback.
#[test]
fn test_assoc_array_literal_property_receiver_method_element_typed_by_return() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
final class Link { public function __construct(public string $label) {} }
final class Factory { public function link(string $label): Link { return new Link($label); } }
final class LinkCollection {
    public function __construct(private Factory $factory) {}
    public function links(): array { return ['view' => $this->factory->link('View')]; }
}
$links = (new LinkCollection(new Factory()))->links();
echo $links['view']->label;
"#,
    );
    assert_eq!(out, "View");
}

/// Compiles a PHP script that creates an assoc array with one entry then appends a second key and verifies both values are summed.
#[test]
fn test_assoc_array_assign() {
    let out = compile_and_run(
        r#"<?php
$m = ["x" => 10];
$m["y"] = 20;
echo $m["x"] + $m["y"];
"#,
    );
    assert_eq!(out, "30");
}

/// Verifies an append dynamically dispatches after a Mixed-key write promotes indexed storage.
#[test]
fn test_array_append_after_dynamic_string_key_promotion() {
    let out = compile_and_run(
        r#"<?php
$source = [2 => "first", "named" => "second", 5 => "third"];
$result = [];
foreach ($source as $key => $value) {
    if (is_string($key)) {
        $result[$key] = $value;
    } else {
        $result[] = $value;
    }
}
foreach ($result as $key => $value) {
    echo $key, "=>", $value, "|";
}
"#,
    );
    assert_eq!(out, "0=>first|named=>second|1=>third|");
}

/// Compiles a PHP script that creates an assoc array, overwrites its sole key, and verifies the new value is returned.
#[test]
fn test_assoc_array_update() {
    let out = compile_and_run(
        r#"<?php
$m = ["key" => "old"];
$m["key"] = "new";
echo $m["key"];
"#,
    );
    assert_eq!(out, "new");
}

/// Compiles a PHP script that populates an assoc array using a loop with dynamic concatenated keys ("k" . $i) and verifies count and boundary access.
#[test]
fn test_assoc_array_dynamic_string_key_assignment_loop_counts() {
    let out = compile_and_run(
        r#"<?php
$a = [];
for ($i = 0; $i < 5; $i++) {
    $a["k" . $i] = $i;
}
echo count($a) . ":" . $a["k0"] . ":" . $a["k4"];
"#,
    );
    assert_eq!(out, "5:0:4");
}

/// Compiles a PHP script that assigns both string and integer values to an assoc array and verifies both scalar payloads are preserved and concatenated.
#[test]
fn test_assoc_array_mixed_assignment_access_preserves_scalar_payloads() {
    let out = compile_and_run(
        r#"<?php
$a = [];
$a["Host"] = "example.com";
$a["Port"] = 80;
echo $a["Host"] . "|" . $a["Port"];
"#,
    );
    assert_eq!(out, "example.com|80");
}

/// Compiles a PHP script with a function that builds an assoc array using dynamic string keys in a loop, returns it, and verifies count and boundary access from the caller.
#[test]
fn test_assoc_array_dynamic_string_key_assignment_inside_function() {
    let out = compile_and_run(
        r#"<?php
function build_map(int $n): array {
    $a = [];
    for ($i = 0; $i < $n; $i++) {
        $a["k" . $i] = $i;
    }
    return $a;
}
$a = build_map(5);
echo count($a) . ":" . $a["k0"] . ":" . $a["k4"];
"#,
    );
    assert_eq!(out, "5:0:4");
}

/// Compiles a PHP script that initializes an indexed array then adds a dynamic string-keyed entry alongside numeric indices, verifying the integer keys are preserved.
#[test]
fn test_assoc_array_dynamic_string_key_after_indexed_literal_preserves_int_keys() {
    let out = compile_and_run(
        r#"<?php
$a = [10, 20];
$a["k" . 2] = 30;
echo count($a) . ":" . $a[0] . ":" . $a[1] . ":" . $a["k2"];
"#,
    );
    assert_eq!(out, "3:10:20:30");
}

/// Compiles a PHP script with assoc keys using integer, numeric string, and leading-zero string forms and verifies PHP's key normalization and lookup behavior.
#[test]
fn test_assoc_array_integer_and_numeric_string_keys() {
    let out = compile_and_run(
        r#"<?php
$m = [1 => "one", "2" => "two", "01" => "leading"];
echo $m[1] . "|" . $m["1"] . "|" . $m[2] . "|" . $m["01"];
"#,
    );
    assert_eq!(out, "one|one|two|leading");
}

/// Compiles a PHP script exercising boundary cases for numeric string keys: "0", "00", "-1", "-0", PHP_INT_MAX, PHP_INT_MAX+1, PHP_INT_MIN, PHP_INT_MIN-1. Verifies key normalization and overflow/underflow behavior.
#[test]
fn test_assoc_array_numeric_string_key_boundaries() {
    let out = compile_and_run(
        r#"<?php
$m = [
    "0" => "zero",
    "00" => "double-zero",
    "-1" => "negative",
    "-0" => "negative-zero",
    "9223372036854775807" => "max",
    "9223372036854775808" => "overflow",
    "-9223372036854775808" => "min",
    "-9223372036854775809" => "underflow",
];
echo $m[0] . "|" . $m["00"] . "|" . $m[-1] . "|" . $m["-0"] . "|";
echo $m[PHP_INT_MAX] . "|" . $m["9223372036854775808"] . "|";
echo $m[PHP_INT_MIN] . "|" . $m["-9223372036854775809"];
"#,
    );
    assert_eq!(
        out,
        "zero|double-zero|negative|negative-zero|max|overflow|min|underflow"
    );
}

/// Compiles a PHP script that assigns via integer key, then updates via numeric string keys ("1", "01") and verifies count and lookup behavior reflects PHP's key normalization.
#[test]
fn test_assoc_array_numeric_string_assignment_updates_integer_key() {
    let out = compile_and_run(
        r#"<?php
$m = [1 => "left"];
$m["1"] = "right";
$m["01"] = "leading";
echo count($m) . ":" . $m[1] . ":" . $m["01"];
"#,
    );
    assert_eq!(out, "2:right:leading");
}

/// Compiles a PHP script that sparsely populates an array with non-contiguous integer keys and verifies iteration produces only the assigned integer keys.
#[test]
fn test_sparse_integer_key_assignment_uses_php_array_keys() {
    let out = compile_and_run(
        r#"<?php
$a = [];
$a[3] = "x";
$a[5] = "y";
echo count($a) . "|";
foreach ($a as $k => $v) {
    echo $k . "=" . $v . ";";
}
"#,
    );
    assert_eq!(out, "2|3=x;5=y;");
}

/// Verifies `+` on two values whose static type is the gradual `array<mixed>` reads their
/// RUNTIME storage kind instead of assuming indexed.
///
/// A declared `array` parameter carries `array<mixed>`, which promises nothing about keys: it
/// holds string keys perfectly happily. Picking the union helper from that static type alone ran
/// the indexed walk over hash storage, which returned a short array — `count()` said 1 where php
/// says 2 — and left it malformed enough that iterating it afterwards exhausted the heap. The
/// literal-operand tests above never caught it because their refined types really are indexed.
///
/// Symfony reaches this through `Config\Definition\Processor::process()`, which accumulates with
/// `$currentConfig = $configTree->merge($currentConfig, $config);`.
#[test]
fn test_array_union_of_two_gradual_array_parameters_dispatches_on_runtime_storage() {
    let out = compile_and_run(
        r#"<?php
function u(array $left, array $right): string {
    $out = $left + $right;
    return count($out) . ":" . implode(",", array_keys($out));
}
echo u(["a" => 1], ["b" => 2]), "|";
echo u([1, 2], [3]), "|";
echo u(["a" => 1], [7]), "|";
echo u([1], ["b" => 2]);
"#,
    );
    assert_eq!(out, "2:a,b|2:0,1|2:a,0|2:0,b");
}

/// Verifies the MIXED union arms read the gradual side's runtime storage too.
///
/// `$gradual + ['b' => 2]` and `['a' => 1] + $gradual` each pair one `array<mixed>` operand with
/// a refined literal. Assuming the gradual side is indexed did not shorten the result here — it
/// RENUMBERED a string key, which is quieter: `count()` still said 2 while `array_keys()` said
/// `0,b` where php says `a,b`.
#[test]
fn test_array_union_mixed_arms_read_the_gradual_operand_storage() {
    let out = compile_and_run(
        r#"<?php
function leftGradual(array $left): string {
    $out = $left + ["b" => 2];
    return count($out) . ":" . implode(",", array_keys($out));
}
function rightGradual(array $right): string {
    $out = ["a" => 1] + $right;
    return count($out) . ":" . implode(",", array_keys($out));
}
echo leftGradual(["a" => 1]), "|", leftGradual([7]), "|";
echo rightGradual(["b" => 2]), "|", rightGradual([7]);
"#,
    );
    assert_eq!(out, "2:a,b|2:0,b|2:a,b|2:a,0");
}

/// Verifies the same union survives the accumulator shape that found it: a local reassigned in a
/// loop from a call that receives it, reached through an interface so the callee is not known
/// statically.
#[test]
fn test_array_union_accumulator_through_interface_dispatch() {
    let out = compile_and_run(
        r#"<?php
interface NodeInterface {
    public function merge(array $left, array $right): array;
}
class Node implements NodeInterface {
    public function merge(array $left, array $right): array {
        if (!$right) {
            return $left;
        }
        return $left + $right;
    }
}
function process(NodeInterface $tree, array $configs): array {
    $current = [];
    foreach ($configs as $config) {
        $current = $tree->merge($current, $config);
    }
    return $current;
}
$out = process(new Node(), [["a" => 1], [], ["b" => 2], []]);
echo count($out), ":", implode(",", array_keys($out));
"#,
    );
    assert_eq!(out, "2:a,b");
}

/// Sparse writes to an already non-empty packed array preserve PHP keys instead of filling
/// holes, for both literal and runtime integer keys, and keep the next append/insertion order.
#[test]
fn test_sparse_integer_keys_after_a_contiguous_prefix() {
    let out = compile_and_run(
        r#"<?php
$a = [];
$a[0] = 1;
$a[5] = 2;
echo count($a), "|", isset($a[1]) ? "y" : "n", "|", implode(",", array_keys($a)), "|";
foreach ($a as $k => $v) { echo $k, "=", $v, ","; }
$a[] = 3;
$a[1] = 4;
echo "|", implode(",", array_keys($a)), "|", implode(",", $a), "\n";
$b = [0];
$i = $argc > 0 ? 5 : 1;
$b[$i] = 2;
echo count($b), "|", isset($b[1]) ? "y" : "n", "|", implode(",", array_keys($b)), "\n";
"#,
    );
    assert_eq!(
        out,
        "2|n|0,5|0=1,5=2,|0,5,6,1|1,2,3,4\n2|n|0,5\n"
    );
}

/// Compiles a PHP script that performs array union (+) with two assoc arrays sharing a key "a" and verifies the left operand's value is retained for the duplicate key.
#[test]
fn test_assoc_array_union_keeps_left_duplicate_keys() {
    let out = compile_and_run(
        r#"<?php
$left = ["a" => "left", "b" => "keep"];
$right = ["a" => "right", "c" => "new"];
$result = $left + $right;
echo count($result) . ":";
foreach ($result as $k => $v) {
    echo $k . "=" . $v . " ";
}
"#,
    );
    assert_eq!(out, "3:a=left b=keep c=new ");
}

/// Compiles a PHP script that performs array union with integer key on the left and numeric string key on the right that refer to the same PHP key, and verifies normalization keeps left value.
#[test]
fn test_assoc_array_union_normalizes_numeric_string_duplicates() {
    let out = compile_and_run(
        r#"<?php
$left = [1 => "left"];
$right = ["1" => "right", 2 => "new"];
$result = $left + $right;
echo count($result) . ":" . $result[1] . ":" . $result[2];
"#,
    );
    assert_eq!(out, "2:left:new");
}

/// Compiles a PHP script that performs array union with string-keyed assoc arrays containing integer values and verifies the sum of retained values.
#[test]
fn test_assoc_array_union_int_values() {
    let out = compile_and_run(
        r#"<?php
$left = ["a" => 1, "b" => 2];
$right = ["b" => 99, "c" => 3];
$result = $left + $right;
echo $result["a"] + $result["b"] + $result["c"];
"#,
    );
    assert_eq!(out, "6");
}

/// Compiles a PHP script that performs array union where both operands are assoc builtins (array_fill_keys, array_combine) and verifies the sum of retained values.
#[test]
fn test_assoc_array_union_with_assoc_builtin_operands() {
    let out = compile_and_run(
        r#"<?php
$left = array_fill_keys(["a", "b"], 1);
$right = array_combine(["b", "c"], [99, 3]);
$result = $left + $right;
echo $result["a"] + $result["b"] + $result["c"];
"#,
    );
    assert_eq!(out, "5");
}

/// Compiles a PHP script that performs array union where the left operand is the result of array_diff_key and verifies the sum of retained values.
#[test]
fn test_assoc_array_union_with_key_filter_builtin_operand() {
    let out = compile_and_run(
        r#"<?php
$left = array_diff_key(["a" => 1, "b" => 2], ["a" => 0]);
$right = ["b" => 99, "c" => 3];
$result = $left + $right;
echo $result["b"] + $result["c"];
"#,
    );
    assert_eq!(out, "5");
}

/// Compiles a PHP script that performs array union with a left indexed array and right assoc array sharing integer and string keys, verifying the shared key space produces the expected count and iteration order.
#[test]
fn test_indexed_plus_assoc_array_union_uses_shared_key_space() {
    let out = compile_and_run(
        r#"<?php
$left = ["zero", "one"];
$right = [0 => "skip-zero", "1" => "skip-one", "01" => "leading", 2 => "two", "name" => "alice"];
$result = $left + $right;
echo count($result) . ":";
foreach ($result as $k => $v) {
    echo $k . "=" . $v . ";";
}
echo "|" . $result[0] . "|" . $result[1] . "|" . $result["01"] . "|" . $result[2] . "|" . $result["name"];
"#,
    );
    assert_eq!(
        out,
        "5:0=zero;1=one;01=leading;2=two;name=alice;|zero|one|leading|two|alice"
    );
}

/// Compiles a PHP script that performs array union with a left assoc array (string and "0"/"01" keys) and a right indexed array, verifying the shared key space produces the expected count and iteration order.
#[test]
fn test_assoc_plus_indexed_array_union_uses_shared_key_space() {
    let out = compile_and_run(
        r#"<?php
$left = ["0" => "zero-left", "01" => "leading-left", "name" => "left"];
$right = ["zero-right", "one-right", "two-right"];
$result = $left + $right;
echo count($result) . ":";
foreach ($result as $k => $v) {
    echo $k . "=" . $v . ";";
}
echo "|" . $result[0] . "|" . $result[1] . "|" . $result["01"] . "|" . $result[2];
"#,
    );
    assert_eq!(
        out,
        "5:0=zero-left;01=leading-left;name=left;1=one-right;2=two-right;|zero-left|one-right|leading-left|two-right"
    );
}

/// Verifies compound array union accepts an array stored in a boxed Mixed associative slot.
#[test]
fn test_mixed_slot_compound_array_union() {
    let out = compile_and_run(
        r#"<?php
$state = [
    "options" => ["left" => "keep"],
    "marker" => 1,
];
$result = $state["options"] += ["right" => "add", "left" => "replace"];
echo $state["options"]["left"] . ":" . $state["options"]["right"] . ":" . $result["right"];
"#,
    );
    assert_eq!(out, "keep:add:add");
}

/// Compiles a PHP script that performs array union with mixed indexed and assoc arrays containing nested arrays, then unsets the operands and verifies the result retains nested values.
#[test]
fn test_mixed_representation_array_union_retains_nested_values() {
    let out = compile_and_run(
        r#"<?php
$left = [[10], [20]];
$right = ["meta" => [30], 0 => [99]];
$result = $left + $right;
unset($left);
unset($right);
echo $result[0][0] . "|" . $result[1][0] . "|" . $result["meta"][0];
"#,
    );
    assert_eq!(out, "10|20|30");
}

/// Verifies boxed union operands dispatch `+` between PHP array union and numeric addition.
#[test]
fn test_gradual_add_dispatches_array_union_and_numeric_paths() {
    let out = compile_and_run(
        r#"<?php
function gradual_array(bool $array, string $key): array|false {
    return $array ? [$key => $key] : false;
}

$union = gradual_array(true, 'left') + gradual_array(true, 'right');
foreach ($union as $key => $value) {
    echo $key . '=' . $value . ';';
}
echo gradual_array(false, 'left') + gradual_array(false, 'right');
try {
    gradual_array(true, 'left') + gradual_array(false, 'right');
} catch (TypeError $error) {
    echo '|type-error';
}
"#,
    );
    assert_eq!(out, "left=left;right=right;0|type-error");
}

/// Compiles a PHP script that performs array union inside a function with indexed left and assoc right, then iterates via foreach, verifying key/value preservation.
#[test]
fn test_indexed_plus_assoc_array_union_inside_function_foreach() {
    let out = compile_and_run(
        r#"<?php
function render(): void {
    $left = ["zero", "one"];
    $right = [0 => "skip", "name" => "alice"];
    $result = $left + $right;
    foreach ($result as $k => $v) {
        echo $k . "=" . $v . ";";
    }
}
render();
"#,
    );
    assert_eq!(out, "0=zero;1=one;name=alice;");
}

/// Compiles a PHP script that performs array union inside a function with assoc left and indexed right, then iterates via foreach, verifying key/value preservation.
#[test]
fn test_assoc_plus_indexed_array_union_inside_function_foreach() {
    let out = compile_and_run(
        r#"<?php
function render(): void {
    $left = ["0" => "zero-left", "name" => "left"];
    $right = ["zero-right", "one-right"];
    $result = $left + $right;
    foreach ($result as $k => $v) {
        echo $k . "=" . $v . ";";
    }
}
render();
"#,
    );
    assert_eq!(out, "0=zero-left;name=left;1=one-right;");
}

/// Compiles a PHP script that iterates an assoc array using key=>value foreach syntax and verifies both key and value are emitted correctly.
#[test]
fn test_assoc_foreach_key_value() {
    let out = compile_and_run(
        r#"<?php
$m = ["a" => "1", "b" => "2"];
foreach ($m as $k => $v) {
    echo $k . "=" . $v . " ";
}
"#,
    );
    assert_eq!(out, "a=1 b=2 ");
}

/// Compiles a PHP script that iterates an assoc array by reference, mutating each value in-place, then iterates again by value to verify mutations were applied.
#[test]
fn test_assoc_foreach_value_by_reference_mutates_values() {
    let out = compile_and_run(
        r#"<?php
$m = ["a" => 1, "b" => 2];
foreach ($m as $k => &$v) {
    $v += 10;
}
foreach ($m as $k => $x) {
    echo $k . "=" . $x . ";";
}
"#,
    );
    assert_eq!(out, "a=11;b=12;");
}

/// Compiles a PHP script that iterates an assoc array by reference, then reuses the same variable name `$v` in a second loop by value, verifying the reference loop's effect is not carried over.
#[test]
fn test_assoc_foreach_value_by_reference_reuse_value_name_in_next_loop() {
    let out = compile_and_run(
        r#"<?php
$m = ["a" => 1, "b" => 2];
foreach ($m as $k => &$v) {
    $v += 10;
}
foreach ($m as $k => $v) {
    echo $k . "=" . $v . ";";
}
"#,
    );
    assert_eq!(out, "a=11;b=11;");
}

/// Compiles a PHP script that iterates an assoc array by reference, then assigns to the reference variable after the loop and verifies the last element is mutated while the reference variable holds the assigned value.
#[test]
fn test_assoc_foreach_value_by_reference_post_assignment_mutates_last_element() {
    let out = compile_and_run(
        r#"<?php
$m = ["a" => 1, "b" => 2];
foreach ($m as &$v) {
    $v += 10;
}
$v = 99;
foreach ($m as $k => $x) {
    echo $k . "=" . $x . ";";
}
echo "|" . $v;
"#,
    );
    assert_eq!(out, "a=11;b=99;|99");
}

/// Compiles a PHP script that iterates an assoc array with mixed integer and string keys (including leading zeros) and verifies the key type is preserved as written.
#[test]
fn test_assoc_foreach_mixed_integer_and_string_keys() {
    let out = compile_and_run(
        r#"<?php
$m = [1 => "a", "02" => "b"];
foreach ($m as $k => $v) {
    echo $k . "=" . $v . ";";
}
"#,
    );
    assert_eq!(out, "1=a;02=b;");
}

/// Compiles a PHP script that overwrites an existing key in an assoc array and verifies iteration order is preserved (original key order maintained with updated value).
#[test]
fn test_assoc_foreach_preserves_order_after_overwrite() {
    let out = compile_and_run(
        r#"<?php
$m = ["a" => "1", "b" => "2"];
$m["a"] = "3";
foreach ($m as $k => $v) {
    echo $k . "=" . $v . " ";
}
"#,
    );
    assert_eq!(out, "a=3 b=2 ");
}

/// Compiles a PHP script that grows an assoc array from 1 to 13 entries and verifies iteration order is preserved across growth.
#[test]
fn test_assoc_foreach_preserves_order_after_growth() {
    let out = compile_and_run(
        r#"<?php
$m = ["k0" => "0"];
$m["k1"] = "1";
$m["k2"] = "2";
$m["k3"] = "3";
$m["k4"] = "4";
$m["k5"] = "5";
$m["k6"] = "6";
$m["k7"] = "7";
$m["k8"] = "8";
$m["k9"] = "9";
$m["k10"] = "10";
$m["k11"] = "11";
$m["k12"] = "12";
foreach ($m as $k => $v) {
    echo $k . "=" . $v . " ";
}
"#,
    );
    assert_eq!(
        out,
        "k0=0 k1=1 k2=2 k3=3 k4=4 k5=5 k6=6 k7=7 k8=8 k9=9 k10=10 k11=11 k12=12 "
    );
}

/// Compiles a PHP script that iterates a plain indexed array using key=>value foreach syntax and verifies the auto-incremented integer keys are emitted correctly.
#[test]
fn test_indexed_foreach_key_value() {
    let out = compile_and_run(
        r#"<?php
$arr = [10, 20, 30];
foreach ($arr as $i => $v) {
    echo $i . ":" . $v . " ";
}
"#,
    );
    assert_eq!(out, "0:10 1:20 2:30 ");
}

/// Compiles a PHP switch statement with integer case values and verifies the correct branch is selected and "two" is echoed.
#[test]
fn test_switch_basic() {
    let out = compile_and_run(
        r#"<?php
$x = 2;
switch ($x) {
    case 1:
        echo "one";
        break;
    case 2:
        echo "two";
        break;
    case 3:
        echo "three";
        break;
}
"#,
    );
    assert_eq!(out, "two");
}

/// Compiles a PHP switch statement with a default branch and verifies "other" is echoed when no case matches.
#[test]
fn test_switch_default() {
    let out = compile_and_run(
        r#"<?php
$x = 99;
switch ($x) {
    case 1:
        echo "one";
        break;
    default:
        echo "other";
        break;
}
"#,
    );
    assert_eq!(out, "other");
}

/// Compiles a PHP switch statement with a fallthrough case (case 1 falls through to case 2) and verifies both branches execute producing "ab".
#[test]
fn test_switch_fallthrough() {
    let out = compile_and_run(
        r#"<?php
$x = 1;
switch ($x) {
    case 1:
        echo "a";
    case 2:
        echo "b";
        break;
    case 3:
        echo "c";
        break;
}
"#,
    );
    assert_eq!(out, "ab");
}

/// Compiles a PHP switch statement with string case values and verifies the correct branch is selected.
#[test]
fn test_switch_string() {
    let out = compile_and_run(
        r#"<?php
$s = "hello";
switch ($s) {
    case "hi":
        echo "A";
        break;
    case "hello":
        echo "B";
        break;
    default:
        echo "C";
        break;
}
"#,
    );
    assert_eq!(out, "B");
}

/// Compiles a PHP match expression with integer arms and verifies the correct arm is returned.
#[test]
fn test_match_basic() {
    let out = compile_and_run(
        r#"<?php
$x = 2;
$result = match($x) {
    1 => "one",
    2 => "two",
    3 => "three",
    default => "other",
};
echo $result;
"#,
    );
    assert_eq!(out, "two");
}

/// Compiles a PHP match expression where no arm matches and verifies the default arm is returned.
#[test]
fn test_match_default() {
    let out = compile_and_run(
        r#"<?php
$x = 99;
echo match($x) {
    1 => "one",
    default => "unknown",
};
"#,
    );
    assert_eq!(out, "unknown");
}

/// Compiles a standalone match expression statement and verifies following statements still run.
#[test]
fn test_standalone_match_expression_statement() {
    let out = compile_and_run(
        r#"<?php
match (1) {
    1 => 2,
};
echo 3;
"#,
    );
    assert_eq!(out, "3");
}

/// Regression for #357: a null array key after a float key normalizes to the empty
/// string "" (PHP behavior), not a huge integer sentinel.
#[test]
fn test_null_key_after_float_key() {
    let out = compile_and_run(
        r#"<?php
$a = [];
$a[1.9] = 1;
$a[null] = 2;
foreach ($a as $k => $v) { echo '[' . $k . ':' . $v . ']'; }
"#,
    );
    assert_eq!(out, "[1:1][:2]");
}

/// Regression for #357: a null array key before a float key normalizes to the empty
/// string "" (PHP behavior), preserving insertion order.
#[test]
fn test_null_key_before_float_key() {
    let out = compile_and_run(
        r#"<?php
$a = [];
$a[null] = 1;
$a[1.9] = 2;
foreach ($a as $k => $v) { echo '[' . $k . ':' . $v . ']'; }
"#,
    );
    assert_eq!(out, "[:1][1:2]");
}

/// Regression for #357: a null key in an array literal normalizes to the empty string.
#[test]
fn test_null_key_in_array_literal() {
    let out = compile_and_run(
        r#"<?php
$a = [null => "first", "x" => "second", 5 => "third"];
foreach ($a as $k => $v) { echo '[' . $k . ':' . $v . ']'; }
"#,
    );
    assert_eq!(out, "[:first][x:second][5:third]");
}

/// Regression for #357: a null foreach key rebuilt into a destination array keeps the
/// empty-string key instead of collapsing to a huge integer sentinel.
#[test]
fn test_null_foreach_key_rebuild() {
    let out = compile_and_run(
        r#"<?php
$src = [null => 1, "x" => 2];
$dst = [];
foreach ($src as $k => $v) { $dst[$k] = $v; }
foreach ($dst as $k => $v) { echo '[' . $k . ':' . $v . ']'; }
"#,
    );
    assert_eq!(out, "[:1][x:2]");
}

/// Regression for #357: array_key_exists with a null key matches the empty-string slot.
#[test]
fn test_array_key_exists_null_key() {
    let out = compile_and_run(
        r#"<?php
$a = ["" => "empty"];
echo isset($a[null]) ? "set" : "unset";
echo "|";
echo array_key_exists(null, $a) ? "yes" : "no";
"#,
    );
    assert_eq!(out, "set|yes");
}

/// Regression for #357: a null key read on an associative array misses unless the empty
/// string slot exists, matching PHP's null-to-empty-string normalization.
#[test]
fn test_null_key_read_miss() {
    let out = compile_and_run(
        r#"<?php
$a = ["x" => 1, "y" => 2];
echo $a[null] ?? "miss";
"#,
    );
    assert_eq!(out, "miss");
}

/// Verifies a write finds its key past a tombstone instead of inserting a duplicate.
///
/// Regression: the hash insert claimed the first tombstone on the probe path, so once an unset
/// left one ahead of a live key, writing that key stored it a second time. `count()` then saw
/// both copies and `array_keys()` listed the key twice. The keys are driven by an LCG so the
/// unsets land between live keys' home slots; the expected answer is php's.
#[test]
fn test_hash_write_after_unset_updates_the_key_past_a_tombstone() {
    let out = compile_and_run(
        r#"<?php
$seed = 12345;
$strs = [];
for ($round = 0; $round < 800; $round++) {
    $seed = ($seed * 1103515245 + 12345) % 2147483648;
    $slot = $seed % 97;
    if (intdiv($seed, 97) % 7 < 2) {
        $strs[$slot] = str_repeat('a', intdiv($seed, 679) % 700 * 2);
    } else {
        unset($strs[$slot]);
    }
}
ksort($strs);
echo count($strs), ":", implode(",", array_keys($strs));
"#,
    );
    assert_eq!(
        out,
        "32:2,3,5,7,10,12,19,20,25,26,27,32,35,39,41,48,49,50,52,54,56,57,58,61,63,65,74,75,83,86,91,92"
    );
}


/// Verifies `array_slice()` on an ASSOCIATIVE receiver, in both `preserve_keys` modes
/// (issue #683).
///
/// Every associative receiver was refused at compile time — string-keyed and integer-keyed
/// alike, with and without the flag — behind two different messages: `array_slice preserve_keys
/// for PHP type AssocArray {…}` and `array_slice for PHP type AssocArray {…}`. The indexed
/// receiver was fully supported in both modes, so the gap was the receiver being a hash, not the
/// element type.
///
/// `preserve_keys` is NOT "keep all keys" versus "drop all keys", which is the rule the fixture
/// exists to pin: php-src only ever renumbers INTEGER keys, and a string key survives either
/// way. The third and fourth rows show an integer-keyed source renumbering, and the fifth and
/// sixth show a MIXED source where only the integer entries move.
///
/// `$offset` and `$length` count positions in insertion order rather than keys, so the rest of
/// the matrix walks the window arithmetic: an omitted length, a negative offset, a negative
/// length, an offset past the end, an offset before the start, a zero length, an over-long
/// length, and an empty source. Then the value kinds the copy has to own correctly — strings,
/// floats, bools, nested arrays — and a check that the source is untouched.
///
/// Every expected value is verbatim host PHP 8.5.10 output for the same fixture.
#[test]
fn test_array_slice_on_an_associative_receiver_matches_php() {
    let out = compile_and_run(
        r#"<?php
function show(array $a): void {
    $parts = [];
    foreach ($a as $k => $v) { $parts[] = var_export($k, true) . "=>" . var_export($v, true); }
    echo "[", implode(", ", $parts), "]\n";
}
show(array_slice(["x" => 1, "y" => 2, "z" => 3], 1, 2));
show(array_slice(["x" => 1, "y" => 2, "z" => 3], 1, 2, true));
show(array_slice([5 => 1, 9 => 2, 12 => 3], 1, 2));
show(array_slice([5 => 1, 9 => 2, 12 => 3], 1, 2, true));
show(array_slice([5 => "a", "k" => "b", 9 => "c"], 0, 3));
show(array_slice([5 => "a", "k" => "b", 9 => "c"], 0, 3, true));
show(array_slice(["a" => 1, "b" => 2, "c" => 3], 1));
show(array_slice(["a" => 1, "b" => 2, "c" => 3], 1, null, true));
show(array_slice(["a" => 1, "b" => 2, "c" => 3], -2));
show(array_slice(["a" => 1, "b" => 2, "c" => 3], -2, 1, true));
show(array_slice(["a" => 1, "b" => 2, "c" => 3, "d" => 4], 1, -1));
show(array_slice(["a" => 1, "b" => 2], 10, 2));
show(array_slice(["a" => 1, "b" => 2], -10, 1));
show(array_slice(["a" => 1, "b" => 2], 0, 0));
show(array_slice(["a" => 1, "b" => 2], 1, 100));
show(array_slice([], 0, 1));
show(array_slice(["x" => "aa", "y" => "bb", "z" => "cc"], 1, 2));
show(array_slice(["x" => "aa", "y" => "bb", "z" => "cc"], 1, 2, true));
show(array_slice(["x" => 1.5, "y" => 2.5], 1, 1));
show(array_slice(["x" => true, "y" => false], 0, 2));
$nested = array_slice(["x" => [1, 2], "y" => [3, 4]], 1, 1);
echo count($nested), ",", $nested["y"][0], ",", $nested["y"][1], "\n";
$src = ["a" => 1, "b" => 2, "c" => 3];
$cut = array_slice($src, 1, 1);
echo count($src), ",", count($cut), "\n";
show(array_slice([10, 20, 30], 1, 2));
show(array_slice([10, 20, 30], 1, 2, true));
"#,
    );
    assert_eq!(
        out,
        concat!(
            "['y'=>2, 'z'=>3]\n",
            "['y'=>2, 'z'=>3]\n",
            "[0=>2, 1=>3]\n",
            "[9=>2, 12=>3]\n",
            "[0=>'a', 'k'=>'b', 1=>'c']\n",
            "[5=>'a', 'k'=>'b', 9=>'c']\n",
            "['b'=>2, 'c'=>3]\n",
            "['b'=>2, 'c'=>3]\n",
            "['b'=>2, 'c'=>3]\n",
            "['b'=>2]\n",
            "['b'=>2, 'c'=>3]\n",
            "[]\n",
            "['a'=>1]\n",
            "[]\n",
            "['b'=>2]\n",
            "[]\n",
            "['y'=>'bb', 'z'=>'cc']\n",
            "['y'=>'bb', 'z'=>'cc']\n",
            "['y'=>2.5]\n",
            "['x'=>true, 'y'=>false]\n",
            "1,3,4\n",
            "3,1\n",
            "[0=>20, 1=>30]\n",
            "[1=>20, 2=>30]\n",
        )
    );
}

/// Verifies the associative `array_slice()` copy owns what it holds, and nothing more.
///
/// `__rt_hash_slice` retains the string keys and the refcounted values it carries over, and
/// re-persists string values, exactly as `__rt_hash_clone_shallow` does. A missing retain frees
/// storage the source still references; a missing release accumulates per call. The loop makes
/// either visible instead of hiding it in a single-iteration total.
#[test]
fn test_array_slice_on_an_associative_receiver_is_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
for ($i = 0; $i < 32; $i++) {
    $a = array_slice(["x" => 1, "y" => 2, "z" => 3], 1, 2);
    $b = array_slice(["x" => 1, "y" => 2, "z" => 3], 1, 2, true);
    $c = array_slice(["x" => "aa", "y" => "bb", "z" => "cc"], 1, 2);
    $d = array_slice(["x" => [1, 2], "y" => [3, 4]], 1, 1);
    $e = array_slice([5 => 1, 9 => 2, 12 => 3], 1, 2);
}

echo count($a), count($b), count($c), count($d), count($e), "\n";
"#,
    );
    assert_eq!(out.stdout, "22212\n", "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "associative array_slice leaked: {}",
        out.stderr
    );
}

// --- Issue #1049: a spread beside an explicit key ---

/// Verifies every order of spread and explicit key keeps BOTH, in PHP's order.
///
/// A literal that mixes the two fits neither single-shape AST node -- `ArrayLiteral` has no
/// place for a key, `ArrayLiteralAssoc` no place for a keyless spread -- and the parser resolved
/// that by dropping whichever did not fit. All five mixed shapes lost entries silently: no
/// warning, no error, just a shorter array (issue #1049).
///
/// The ORDER is the point. A spread's elements take the next free INTEGER key at the position
/// the spread occupies, so the same parts in a different order produce different keys, and a fix
/// that appended the spread at one end would still pass a single-order test.
///
/// Each case gets its OWN source array on purpose. Spreading one indexed array and then reading
/// it again is a separate, pre-existing defect -- the promotion corrupts the source's length --
/// and sharing a source here would measure that instead of what this fixture is for.
#[test]
fn test_spread_beside_an_explicit_key_keeps_both() {
    let out = compile_and_run(
        r#"<?php
$i1 = [3, 4];
$i2 = [3, 4];
$i3 = [3, 4];
$i4 = [3, 4];
$i5 = [3, 4];
$as = ["x" => 1, "y" => 2];

$c1 = [...$i1, "c" => 8];
$c2 = ["c" => 8, ...$i2];
$c3 = [...$as, "c" => 8];
$c4 = [...$i3, 7 => 8];
$c5 = ["a" => 1, ...$i4, "b" => 2];
$c6 = [...$i5, 5];

foreach ([$c1, $c2, $c3, $c4, $c5, $c6] as $case) {
    foreach ($case as $k => $v) { echo $k, "=", $v, ","; }
    echo "|";
}
"#,
    );
    assert_eq!(
        out,
        "0=3,1=4,c=8,|c=8,0=3,1=4,|x=1,y=2,c=8,|0=3,1=4,7=8,|a=1,0=3,1=4,b=2,|0=3,1=4,2=5,|"
    );
}

/// Verifies a mixed literal evaluates each part once, in source order.
///
/// Every entry is lowered where it appears, so a side-effecting spread source or value has to
/// run exactly once and in the written order. A fix that re-read an entry in order to give it a
/// key would show up here as a repeated letter, and one that hoisted the spread would reorder
/// them.
#[test]
fn test_a_mixed_literal_evaluates_each_entry_once_in_order() {
    let out = compile_and_run(
        r#"<?php
function t(string $tag, int $value): int { echo $tag; return $value; }
function ta(string $tag, array $value): array { echo $tag; return $value; }
$a = ["k" => t("a", 1), ...ta("b", [7, 8]), t("c", 9), "j" => t("d", 2)];
echo "|";
foreach ($a as $k => $v) { echo $k, "=", $v, ","; }
"#,
    );
    assert_eq!(out, "abcd|k=1,0=7,1=8,2=9,j=2,");
}

/// Verifies the tree walkers reach INSIDE a mixed literal's entries.
///
/// The new node is not a compile error for every pass: the walkers that end in a catch-all --
/// name resolution, autoload reference collection, include resolution, the loop-storage and
/// array-pointer scans -- would return it unchanged with its children unvisited. That failure is
/// silent, because a class name inside the literal simply never gets resolved. This fixture puts
/// a namespaced constant and a `new` where only those walkers can reach them.
#[test]
fn test_name_resolution_reaches_inside_a_mixed_literal() {
    let out = compile_and_run(
        r#"<?php
namespace App;

class Config {
    const HOST = "localhost";
    public int $port = 0;
}

function build(array $extra): array {
    return [...$extra, "host" => Config::HOST, "obj" => new Config()];
}

$out = build([1, 2]);
echo implode(",", array_keys($out)), "|", $out["host"], "|", get_class($out["obj"]);
"#,
    );
    assert_eq!(out, "0,1,host,obj|localhost|App\\Config");
}

/// Verifies the automatic integer key is the RUNTIME's to assign, not the parser's.
///
/// An explicit integer key moves the cursor for everything after it, and a spread consumes
/// however many slots its source turns out to have. Neither is a compile-time fact once a
/// spread is in the literal, so the lowering must leave both to the runtime -- a parser that
/// numbered the entries itself would get every one of these wrong.
///
/// Covers a high key before a spread, a negative key (PHP 8.3 continues from it), a key between
/// two spreads, an empty spread, and a string-key collision where the later operand wins.
#[test]
fn test_a_mixed_literal_leaves_automatic_keys_to_the_runtime() {
    let out = compile_and_run(
        r#"<?php
$i = [3, 4];

function show(string $label, array $case): void {
    echo $label, ":";
    foreach ($case as $k => $v) { echo $k, "=", $v, ","; }
    echo "|";
}

show("a", [...$i, 7 => 8, 9]);
show("b", [...$i, 9, 7 => 8]);
show("c", [20 => 1, ...$i]);
show("d", [-5 => 1, ...$i]);
show("e", [...$i, "m" => 0, ...$i]);
show("f", [...[], "only" => 1]);
show("g", ["c" => 1, ...["c" => 2]]);
"#,
    );
    assert_eq!(
        out,
        "a:0=3,1=4,7=8,8=9,|b:0=3,1=4,2=9,7=8,|c:20=1,21=3,22=4,|d:-5=1,-4=3,-3=4,|e:0=3,1=4,m=0,2=3,3=4,|f:only=1,|g:c=2,|"
    );
}

/// Verifies `yield from` accepts a mixed literal, as PHP does.
///
/// The `yield from` operand list is an ALLOWLIST, so the failure mode of a node missing from it
/// is the opposite of a walker's: valid PHP is refused rather than silently under-analysed. It
/// named the two older literal nodes, so `yield from [...$items, "k" => 1]` was rejected with
/// "expects an array literal or Generator" even though the lowering handles the resulting
/// `AssocArray` exactly as it handles a keyed literal.
#[test]
fn test_yield_from_accepts_a_mixed_literal() {
    let out = compile_and_run(
        r#"<?php
function g(array $items) {
    yield from [...$items, "k" => 1];
}
foreach (g([7, 8]) as $k => $v) { echo $k, "=", $v, ","; }
"#,
    );
    assert_eq!(out, "0=7,1=8,k=1,");
}

/// Included files can have calls at the same coordinates but different checked result types.
#[test]
fn test_array_slice_builtin_types_do_not_collide_across_included_files() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire __DIR__ . '/int.php';\nrequire __DIR__ . '/bool.php';\n$a = first_values();\n$b = second_values();\necho $a[0][0], $a[0][1], '|', $b[0][0] ? 't' : 'f', $b[0][1] ? 't' : 'f';\n",
            ),
            (
                "int.php",
                "<?php\nfunction first_values(): array {\n    $values = [1, 2, 3];\n    return [array_slice($values, 0, 2)];\n}\n",
            ),
            (
                "bool.php",
                "<?php\nfunction second_values(): array {\n    $values = [true, false, true];\n    return [array_slice($values, 0, 2)];\n}\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "12|tf");
}

/// A variable index into a still-empty array makes it a hash, exactly as php does.
///
/// Packed storage has no keys — slot `n` IS key `n` — so writing slot 205 into an array of
/// length 2 used to zero-fill 203 slots and answer `count($rows) === 206`. php promotes the
/// array to a hash the moment an integer key skips, and answers 3.
#[test]
fn test_gapped_variable_index_counts_entries_not_slots() {
    let out = compile_and_run(
        r#"<?php
$rows = [];
foreach ([101, 102, 205] as $id) { $rows[$id] = "row$id"; }
echo count($rows), "|";
foreach ($rows as $k => $v) { echo $k, "=", $v, ","; }
echo json_encode($rows);
"#,
    );
    assert_eq!(
        out,
        "3|101=row101,102=row102,205=row205,{\"101\":\"row101\",\"102\":\"row102\",\"205\":\"row205\"}"
    );
}

/// The counter of the enclosing `for` loop is the one index that keeps packed storage.
///
/// It is `0` at the first write into the empty array and advances one slot per iteration, so it
/// can never run ahead of the length and no gap is reachable. `array_filter` is in here on
/// purpose: it is one of the 25 array builtins that accept only an indexed array, so the program
/// stops compiling altogether if the loop leaves packed storage.
///
/// Three elements, not five: a FOURTH string write into an array that started empty frees slot
/// 0's payload. That reproduces on committed `main` with no loop in sight, and is a separate
/// defect from anything this test is about.
#[test]
fn test_for_counter_index_keeps_packed_storage() {
    let out = compile_and_run(
        r#"<?php
$a = [];
for ($i = 0; $i < 3; $i++) { $a[$i] = "v$i"; }
echo implode(",", $a), "|", count($a), "|", json_encode($a), "|";
echo count(array_filter($a, fn($x) => $x !== "v2"));
"#,
    );
    assert_eq!(out, "v0,v1,v2|3|[\"v0\",\"v1\",\"v2\"]|2");
}

/// A write the loop can SKIP is not covered by the counter exception, because a skipped
/// iteration is exactly how a gap appears.
///
/// php keys this array 0, 2, 4 and counts 3; packed storage would have zero-filled slots 1 and 3
/// and counted 5.
#[test]
fn test_conditional_write_under_a_for_counter_still_uses_hash() {
    let out = compile_and_run(
        r#"<?php
$a = [];
for ($i = 0; $i < 5; $i++) { if ($i % 2 === 0) { $a[$i] = $i; } }
echo count($a), "|", json_encode($a);
"#,
    );
    assert_eq!(out, "3|{\"0\":0,\"2\":2,\"4\":4}");
}

/// A `continue` can skip the write just as an `if` can, so the counter exception drops there too.
#[test]
fn test_continue_in_a_for_body_still_uses_hash() {
    let out = compile_and_run(
        r#"<?php
$a = [];
for ($i = 0; $i < 5; $i++) { if ($i === 2) { continue; } $a[$i] = $i; }
echo count($a), "|", json_encode($a);
"#,
    );
    assert_eq!(out, "4|{\"0\":0,\"1\":1,\"3\":3,\"4\":4}");
}


/// A `for` counter the loop CONDITION rewrites is not a counter that tracks the array's length.
///
/// `packed_for_counter` was never given the condition, on the reasoning that a condition can only
/// stop the loop earlier. It can also assign: `($i = 3) < 4` puts the counter at 3 before the
/// first write, and packed storage has no keys, so the write zero-filled slots 0..2 and invented
/// three entries php never has.
#[test]
fn test_a_for_condition_that_writes_the_counter_takes_hash_storage() {
    let out = compile_and_run(
        r#"<?php
$a = [];
for ($i = 0; ($i = 3) < 4; $i++) {
    $a[$i] = 9;
    break;
}
echo count($a), ":", json_encode($a);
"#,
    );
    assert_eq!(out, "1:{\"3\":9}");
}

/// The same write, one level down: a counter advanced inside a larger expression.
///
/// `$z = $i++;` binds `$z`, so the statement's own shape says nothing about the counter — the
/// increment is buried in its value, where a check that matched only the outermost node never
/// looked. php promotes to a hash and keeps two entries; packed storage gapped to three.
#[test]
fn test_a_counter_advanced_inside_an_assigned_expression_takes_hash_storage() {
    let out = compile_and_run(
        r#"<?php
$a = [];
for ($i = 0; $i < 4; $i++) {
    $a[$i] = 1;
    $z = $i++;
}
echo count($a), ":", json_encode($a);
"#,
    );
    assert_eq!(out, "2:{\"0\":1,\"2\":1}");
}

/// The counter exception itself, which must survive both of the above: a plain `for` that grows
/// an array one slot at a time still keeps PACKED storage, which `json_encode` shows as a list
/// rather than an object.
#[test]
fn test_a_plain_for_counter_still_keeps_packed_storage() {
    let out = compile_and_run(
        r#"<?php
$src = [10, 20, 30];
$b = [];
for ($j = 0; $j < count($src); $j++) {
    $b[$j] = $src[$j] * 2;
}
echo json_encode($b), "|";
$limit = 3;
$c = [];
for ($k = 0; $k < $limit; $k++) {
    $c[$k] = $k;
}
echo json_encode($c);
"#,
    );
    assert_eq!(out, "[20,40,60]|[0,1,2]");
}

/// A call can advance the counter through a reference without an assignment at the call site.
#[test]
fn test_by_ref_counter_function_calls_take_hash_storage() {
    for call in ["bump($i)", "bump(value: $i)"] {
        let source = format!(
            r#"<?php
function bump(&$value) {{ $value += 2; }}
$a = [];
for ($i = 0; $i < 4; $i++) {{
    {call};
    $a[$i] = $i;
}}
echo count($a), ":", json_encode($a);
"#,
        );
        assert_eq!(compile_and_run(&source), "2:{\"2\":2,\"5\":5}", "{call}");
    }
}

/// Instance, static and closure calls can all bind the counter to a reference parameter.
#[test]
fn test_by_ref_counter_method_and_closure_calls_take_hash_storage() {
    for call in ["$b->bump($i)", "Bump::advance($i)", "$f($i)"] {
        let source = format!(
            r#"<?php
class Bump {{
    public function bump(&$value): void {{ $value += 2; }}
    public static function advance(&$value): void {{ $value += 2; }}
}}
$b = new Bump();
$f = function (&$value): void {{ $value += 2; }};
$a = [];
for ($i = 0; $i < 4; $i++) {{
    {call};
    $a[$i] = $i;
}}
echo json_encode($a);
"#,
        );
        assert_eq!(compile_and_run(&source), "{\"2\":2,\"5\":5}", "{call}");
    }
}

/// A reference mutation in the condition runs before the first indexed write too.
#[test]
fn test_by_ref_counter_condition_call_takes_hash_storage() {
    let out = compile_and_run(
        r#"<?php
function advance(&$value): bool { $value += 2; return $value < 7; }
$a = [];
for ($i = 0; advance($i); $i++) { $a[$i] = $i; }
echo json_encode($a);
"#,
    );
    assert_eq!(out, "{\"2\":2,\"5\":5}");
}

/// A reference alias can advance the counter with nothing in the body naming it.
///
/// `$r = &$i` inside the body and the same alias made before the loop both let `$r += 2` skip
/// slots; the proof only saw assignments to `$i`, kept packed storage, and zero-filled the gaps.
#[test]
fn test_reference_aliased_counter_takes_hash_storage() {
    for (setup, step) in [("", "$r = &$i; $r += 2;"), ("$i = 0; $r = &$i;", "$r += 2;")] {
        let source = format!(
            r#"<?php
$a = [];
{setup}
for ($i = 0; $i < 4; $i++) {{
    {step}
    $a[$i] = $i;
}}
echo json_encode($a);
"#,
        );
        assert_eq!(compile_and_run(&source), "{\"2\":2,\"5\":5}", "{setup} {step}");
    }
}

/// A `foreach` value is any element of its iterable, so indexing a still-empty array by it inside
/// a loop takes hash storage, whether or not it rebinds the `for` counter.
#[test]
fn test_foreach_value_index_inside_a_loop_takes_hash_storage() {
    let out = compile_and_run(
        r#"<?php
$a = [];
for ($i = 0; $i < 3; $i++) { foreach ([7] as $i) {} $a[$i] = $i; }
$b = [];
$n = 0;
while ($n < 1) { foreach ([7] as $k) {} $b[$k] = $k; $n++; }
echo json_encode($a), "|", json_encode($b);
"#,
    );
    assert_eq!(out, "{\"7\":7}|{\"7\":7}");
}

/// A `foreach` value written inside the `foreach` body takes hash storage too.
///
/// That write is marked skippable, and the skippable writes were exempt from the unbounded-key
/// rule, so `foreach ([7] as $k) { $a[$k] = $k; }` inside a `for` or `while` built a packed array
/// zero-filled up to 7.
#[test]
fn test_foreach_value_written_in_the_foreach_body_takes_hash_storage() {
    let out = compile_and_run(
        r#"<?php
$a = [];
for ($i = 0; $i < 1; $i++) { foreach ([7] as $k) { $a[$k] = $k; } }
$b = [];
$n = 0;
while ($n < 1) { foreach ([7] as $k) { $b[$k] = $k; } $n++; }
echo json_encode($a), "|", json_encode($b);
"#,
    );
    assert_eq!(out, "{\"7\":7}|{\"7\":7}");
}

/// A runtime value written into a hash whose value stamp came from a literal widens the
/// storage instead of casting the value into the stamp. PHP's untyped arrays keep the value
/// (#1951).
#[test]
fn test_hash_literal_stamp_widens_for_a_runtime_value() {
    let out = compile_and_run(
        r#"<?php
function h(int $v): string {
    $m = ["a" => "x"];
    $m["k"] = $v;
    return json_encode($m) . "|" . gettype($m["k"]);
}
echo h(5), "\n";
"#,
    );
    assert_eq!(out, "{\"a\":\"x\",\"k\":5}|integer\n");
}

/// The widening covers both directions, null/array values and the append form; a hash stamped
/// by a literal keeps PHP's runtime values instead of casting them (#1951).
#[test]
fn test_hash_literal_stamp_widening_covers_values_and_append() {
    let out = compile_and_run(
        r#"<?php
function a(string $v): string { $m = ["a" => 1]; $m["k"] = $v; return json_encode($m); }
function b(): string { $m = ["a" => 1]; $m["k"] = null; return json_encode($m); }
function c(): string { $m = ["a" => 1]; $m["k"] = [1, 2]; return json_encode($m); }
function d(string $v): string { $m = ["a" => 1]; $m[] = $v; return json_encode($m); }
echo a("s"), "|", b(), "|", c(), "|", d("s"), "\n";
"#,
    );
    assert_eq!(out, "{\"a\":1,\"k\":\"s\"}|{\"a\":1,\"k\":null}|{\"a\":1,\"k\":[1,2]}|{\"a\":1,\"0\":\"s\"}\n");
}

/// A reference-bound local widens through its alias: `HashToMixed` gets its own owner before
/// consuming it, so the write through the alias lands in the widened storage (#1951).
#[test]
fn test_hash_literal_stamp_widens_through_a_reference_alias() {
    let out = compile_and_run(
        r#"<?php
function f(int $v): string { $m = ["a" => "x"]; $r = &$m; $r["k"] = $v; return json_encode($m); }
function g(string $v): string { $m = ["a" => 1]; $r = &$m; $r[] = $v; return json_encode($m); }
echo f(5), "|", g("s"), "\n";
"#,
    );
    assert_eq!(out, "{\"a\":\"x\",\"k\":5}|{\"a\":1,\"0\":\"s\"}\n");
}

/// Verifies string-key churn neither duplicates keys nor resurrects unset entries.
///
/// Regression: a write that met a tombstone before its live key inserted a second copy, so
/// `count()` and iteration saw too many entries and `unset()` of a key left the stale copy
/// visible to `isset()`. The expected output is php's.
#[test]
fn test_hash_string_key_churn_has_no_duplicates_or_resurrected_keys() {
    let out = compile_and_run(
        r#"<?php
$n=5000; $a=[]; $x=12345;
for($i=0;$i<$n;$i++){ $x=($x*1103515245+12345)%2147483648; $k="k".($x%97); $op=intdiv($x,97)%3; if($op===0){ unset($a[$k]); } else { $a[$k]=$i; } }
echo count($a),"\n"; $c=0; foreach($a as $k=>$v){ $c++; } echo $c,"\n";
$d=0; for($j=0;$j<97;$j++){ if(isset($a["k".$j])){ $d++; unset($a["k".$j]); } }
$r=0; for($j=0;$j<97;$j++){ if(isset($a["k".$j])){ $r++; } } echo $d,":",count($a),":resurrected=",$r,"\n";
"#,
    );
    assert_eq!(out, "64\n64\n64:0:resurrected=0\n");
}

/// Verifies a queue-shaped churn (append at the tail, unset at the head) stays linear.
///
/// Regression guard for tombstone saturation: with a steady live count the table never grows,
/// so without compaction every miss walks the whole table of tombstones and a million
/// operations take many seconds instead of a fraction of one. The expected output is php's.
#[test]
fn test_hash_queue_churn_compacts_tombstones() {
    let out = compile_and_run(
        r#"<?php
$q = []; $h = 0;
for ($i = 0; $i < 1000000; $i++) { $q[$i] = $i; if ($i >= 100) { unset($q[$h]); $h++; } }
echo count($q), "\n";
"#,
    );
    assert_eq!(out, "100\n");
}

/// Verifies string-key cache churn keeps php's count and insertion order across compactions.
///
/// About two thousand keys stay live while 300000 LCG-driven inserts and deletes leave
/// tombstones everywhere; the checksum walks the entries in insertion order, so a compaction
/// that lost or reordered an entry changes it. The expected output is php's.
#[test]
fn test_hash_string_key_cache_churn_keeps_count_and_order() {
    let out = compile_and_run(
        r#"<?php
$a = [];
$x = 1;
for ($i = 0; $i < 300000; $i++) {
    $x = ($x * 1103515245 + 12345) % 2147483648;
    $k = "key" . ($x % 4000);
    if (($x >> 8) & 1) {
        unset($a[$k]);
    } else {
        $a[$k] = $i;
    }
}
$s = 0;
foreach ($a as $k => $v) {
    $s = ($s * 31 + $v + strlen($k)) % 1000003;
}
echo count($a), ":", $s, "\n";
"#,
    );
    assert_eq!(out, "2024:439085\n");
}

/// A Mixed hash value read tests the boxed entry pointer for null before loading its tag word:
/// a zero entry clones as a boxed null instead of dereferencing address 0. The guard existed on
/// main and was lost when the marker checks were inlined.
#[test]
fn test_mixed_hash_read_guards_a_null_boxed_entry_before_its_tag() {
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(
        r#"<?php
$h = ['a' => 1, 'b' => 'two', 'c' => [3]];
$k = $argc > 0 ? 'b' : 'a';
var_dump($h[$k]);
"#,
    );
    assert_eq!(out.stdout, "string(3) \"two\"\n", "stderr: {}", out.stderr);
    let guarded = asm.lines().map(str::trim).any(|line| {
        (line.starts_with("cbz x0, ") || line.starts_with("jz "))
            && line.contains("hash_get_mixed_clone")
    });
    assert!(guarded, "the Mixed hash read must skip the tag load for a null entry");
}
