//! Purpose:
//! Verifies temporary operand ownership for writes through boxed PHP arrays.
//!
//! Called from:
//! - The runtime GC codegen suite on every executable target.
//!
//! Key details:
//! - Declared array returns keep writes on the boxed runtime path.
//! - Value aliases survive replacement and computed keys survive exceptional RHS evaluation.

use crate::support::*;

/// A float-key diagnostic throw retires the staged replacement for boxed and packed writes.
#[test]
fn test_mixed_key_float_warning_releases_prepared_write_values() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function writeBoxedAt(array $array, mixed $key): array {
    $array[$key] = str_repeat("boxed-", 12);
    return $array;
}
function writePackedAt(mixed $key): int {
    $array = [];
    $array[$key] = str_repeat("packed-", 12);
    return count($array);
}
function writeByReference(array &$array, mixed $key): void {
    $array[$key] = str_repeat("reference-", 12);
}
function rejectFractionalKey(int $_level, string $_message): bool {
    throw new RuntimeException("float key rejected");
}
function tryKeyWrites(array &$source): int {
    $caught = 0;
    try { writeBoxedAt($source, 1.5); } catch (RuntimeException $error) {
        if ($error->getMessage() === "float key rejected") { $caught++; }
    }
    try { writePackedAt(0.5); } catch (RuntimeException $error) {
        if ($error->getMessage() === "float key rejected") { $caught++; }
    }
    try { writeByReference($source, 1.5); } catch (RuntimeException $error) {
        if ($error->getMessage() === "float key rejected") { $caught++; }
    }
    return $caught;
}
$source = [str_repeat("first-", 12), str_repeat("second-", 12)];
set_error_handler('rejectFractionalKey');
echo tryKeyWrites($source), "|";
$live = memory_get_allocations() - memory_get_frees();
$caught = 0;
for ($i = 0; $i < 20; $i++) { $caught += tryKeyWrites($source); }
echo $caught, "|";
unset($caught);
echo memory_get_allocations() - memory_get_frees() - $live, "|", count($source), "|";
echo writePackedAt(0.0), "|", strlen(writeBoxedAt($source, 1.0)[1]), "|";
restore_error_handler();
echo strlen($source[1]);
"#);
    assert!(out.success, "stdout={:?} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "3|60|0|2|1|72|84", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The concrete static hash path shares key cleanup with ordinary local hash stores.
#[test]
fn test_static_hash_writes_retire_owned_mixed_keys() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class StaticHashKeyOwners { public static $items = ['seed' => 0, 'text' => 'x']; }
function staticHashOwnedKey(): mixed { return str_repeat('static', 2); }
function storeStaticHashOwnedKey(): void { StaticHashKeyOwners::$items[staticHashOwnedKey()] = 7; }
for ($i = 0; $i < 3; $i++) {
    storeStaticHashOwnedKey(); echo json_encode(StaticHashKeyOwners::$items), '|';
    StaticHashKeyOwners::$items = ['seed' => 0, 'text' => 'x'];
}
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "{\"seed\":0,\"text\":\"x\",\"staticstatic\":7}|".repeat(3));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Concrete hash stores retire fresh boxed keys while preserving borrowed keys and moved values.
#[test]
fn test_concrete_hash_writes_retire_owned_mixed_keys() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function hashWriteOwnedKey(): mixed { return str_repeat('owned', 2); }
$keys = ['first', 7];
for ($pass = 0; $pass < 3; $pass++) {
    $out = ['seed' => 0];
    for ($i = 0; $i < 2; $i++) { $out[$keys[$i]] = $i + 1; }
    $out[hashWriteOwnedKey()] = 3;
    $borrowed = hashWriteOwnedKey(); $out[$borrowed] = 4;
    echo json_encode($out), '|', $borrowed, '|';
    unset($out, $borrowed);
}
unset($keys);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "{\"seed\":0,\"first\":1,\"7\":2,\"ownedowned\":4}|ownedowned|".repeat(3));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A nested append probe must not retire the concrete array still stored in a property.
#[test]
fn test_static_receiver_grok_concrete_property_append_probe() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Box { public array $items = [[1]]; }
$box = new Box();
$box->items[0][] = 2;
echo $box->items[0][0], ',', $box->items[0][1];
unset($box);
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "1,2", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Probe ownership does not depend on EIR optimization.
#[test]
fn test_static_receiver_grok_concrete_property_append_probe_no_ir_opt() {
    without_ir_opt(test_static_receiver_grok_concrete_property_append_probe);
}

/// A fallback ArrayAccess probe does not consume the object stored in its property.
#[test]
fn test_static_receiver_grok_object_property_append_probe() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Box {
    public ArrayObject $items;
    public function __construct() { $this->items = new ArrayObject([[1]]); }
}
$box = new Box();
$box->items[0][] = 2;
echo json_encode($box->items[0]);
unset($box);
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "[1,2]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Fallback property probes preserve ownership without EIR optimization.
#[test]
fn test_static_receiver_grok_property_append_probe_without_ir_opt() {
    without_ir_opt(|| {
        test_static_receiver_grok_object_property_append_probe();
    });
}

/// Replacing a callable in a boxed COW array retires the producer without losing either array owner.
#[test]
fn test_core_boxed_array_callable_replacement_retires_temporary() {
    let (out, assembly) = compile_and_run_with_heap_debug_and_asm(r#"<?php
class BoxedWriteCallback {
    public static function original(int $value): int { return $value + 1; }
    public static function replacement(int $value): int { return $value + 2; }
    public static function callbacks(): array { return [self::original(...)]; }
}
for ($i = 0; $i < 3; $i++) {
    $items = BoxedWriteCallback::callbacks();
    $copy = $items;
    $copy[0] = BoxedWriteCallback::replacement(...);
    $original = $items[0];
    $replacement = $copy[0];
    unset($items, $copy);
    echo $original(5), ":", $replacement(5), "|";
    unset($original, $replacement);
}
"#);
    assert!(out.success, "stdout={:?}\nstderr={}\n{assembly}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "6:7|6:7|6:7|", "{}\n{assembly}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}\n{assembly}", out.stderr);
}

/// Boxed writes retain borrowed values and retire fresh object, array, string and Mixed operands.
#[test]
fn test_core_boxed_array_writes_balance_fresh_and_borrowed_payloads() {
    let (out, assembly) = compile_and_run_with_heap_debug_and_asm(r#"<?php
class BoxedWriteObject { public int $value = 17; }
function boxedWriteItems(): array { return []; }
function boxedWriteValue(): mixed { return new BoxedWriteObject(); }
for ($i = 0; $i < 3; $i++) {
    $items = boxedWriteItems();
    $borrowed = new BoxedWriteObject();
    $items[0] = $borrowed;
    $items[0] = new BoxedWriteObject();
    $items[1] = [str_repeat("a", 12)];
    $items[2] = boxedWriteValue();
    $items[str_repeat("k", 8)] = str_repeat("v", 8);
    echo count($items), ":", $borrowed->value, "|";
    unset($items, $borrowed);
}
"#);
    assert!(out.success, "stdout={:?}\nstderr={}\n{assembly}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "4:17|4:17|4:17|", "{}\n{assembly}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}\n{assembly}", out.stderr);
}

/// A same-frame catch retires the computed key when the assignment RHS throws before the write.
#[test]
fn test_core_boxed_array_write_key_retires_on_rhs_throw() {
    let (out, assembly) = compile_and_run_with_heap_debug_and_asm(r#"<?php
function emptyBoxedWrite(): array { return []; }
function failedBoxedWriteValue(): mixed { throw new RuntimeException("write"); }
function catchBoxedWrite(): void {
    $items = emptyBoxedWrite();
    try { $items[str_repeat("k", 8)] = failedBoxedWriteValue(); }
    catch (RuntimeException $error) { echo count($items), "|"; unset($error); }
    unset($items);
}
for ($i = 0; $i < 3; $i++) { catchBoxedWrite(); }
"#);
    assert!(out.success, "stdout={:?}\nstderr={}\n{assembly}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "0|0|0|", "{}\n{assembly}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}\n{assembly}", out.stderr);
}

/// Taking a reference to a MISSING key of a Mixed-widened local inserts the entry instead of
/// writing into freed storage.
///
/// `$a` is promoted to a hash by its first string-key write, so its slot is boxed Mixed. The
/// missing-key path of `LoadArrayElemRefCell` publishes the receiver after `__rt_hash_to_mixed`
/// and then prepared it a second time before `__rt_hash_set`; on this slot the publish had moved
/// the load's owner into the new box, so the second prepare freed the table under the insert
/// (`requested array size exceeds the maximum allowed array size`). The second prepare now takes
/// the owner back before dropping the box. Output only: the element-reference path on this slot
/// shape still leaks its table (tracked separately), so the heap is not asserted clean here.
/// Reviewed on #893.
#[test]
fn test_boxed_hash_missing_key_reference_on_a_mixed_widened_local_inserts_the_entry() {
    let out = compile_and_run(r#"<?php
$t = "";
for ($i = 0; $i < 20; $i++) {
    $a = [];
    $a["x"] = 1;
    $r = &$a["k"];
    $r = 5;
    $t = ($a["k"] + count($a)) . ":" . implode(",", array_keys($a));
    unset($r);
}
echo $t, "|";
eval('echo "e";');
"#);
    assert_eq!(out, "7:x,k|e");
}

/// Repeated string-key promotion of a Mixed-widened local drops the slot's box exactly once.
///
/// `$a = []; $a["x"] = 1;` inside a loop of a program that also calls `eval()`: from the second
/// iteration on, the slot holds a Mixed box and the first write promotes the list to a hash.
/// Lowering used to release that box before `array_to_hash` while the backend releases it again
/// (`release_mutated_source_local_owner`, which also covers a slot that only widens later). The
/// second release freed the box a second time — silently on x86_64, whose heap-debug Mixed
/// release does not check liveness, and as `heap debug detected bad refcount` on aarch64, which
/// is where CI caught it. Lowering now leaves the drop to the backend for that conversion.
#[test]
fn test_boxed_string_key_promotion_in_a_loop_drops_the_previous_box_once() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$t = 0;
for ($i = 0; $i < 3; $i++) {
    $a = [];
    $a["x"] = 1;
    $a["y"] = 2;
    $t = count($a);
}
echo $t, "|";
eval('echo "e";');
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "2|e", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}


/// A first offset write whose value rebinds the destination keeps the assigned array entries
/// and releases the discarded auto-vivified container.
#[test]
fn test_first_array_write_receiver_reassignment_is_leak_free() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
for ($i = 0; $i < 3; $i++) {
    $a[0] = count($a = [10, 20]);
    echo $a[0], "|", $a[1], "|";
}
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "2|20|2|20|2|20|");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}

/// A killed binding rebound to a packed array by the value expression releases the stale
/// auto-vivified hash and keeps the assignment leak-free.
#[test]
fn test_killed_binding_reassignment_is_leak_free() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
for ($i = 0; $i < 3; $i++) {
    $a = null;
    $a[0] = count($a = [10, 20]);
    echo $a[0], "|", $a[1], "|";
}
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "2|20|2|20|2|20|");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}
