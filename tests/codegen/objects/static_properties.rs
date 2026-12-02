//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of object static properties, including class static method string param, class static and instance, and static property read write.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures compile to native binaries while malformed or fatal cases assert captured failures.

use super::*;

/// Checks a result-bearing update through a statically inferred false parent.
fn verify_inferred_false_update_result(operation: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(&format!(r#"<?php
$items = [false];
set_error_handler(function(int $level, string $message): bool {{ echo $level, ','; return true; }});
$result = {operation};
echo json_encode($result), ':', json_encode($items);
restore_error_handler(); unset($result, $items);
"#));
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Prefix expressions bind their generated result local when a false parent autovivifies.
#[test]
fn test_static_prefix_greptile_inferred_false_result_prefix() {
    verify_inferred_false_update_result("++$items[0][1]", "8192,2,1:[{\"1\":1}]");
}

/// Postfix expressions keep their old null capture and bind the independent working local.
#[test]
fn test_static_prefix_greptile_inferred_false_result_postfix() {
    verify_inferred_false_update_result("$items[0][1]++", "8192,2,null:[{\"1\":1}]");
}

/// Inferred-parent capture types do not depend on EIR optimization.
#[test]
fn test_static_prefix_greptile_inferred_false_result_without_ir_opt() {
    crate::support::without_ir_opt(|| {
        test_static_prefix_greptile_inferred_false_result_prefix();
        test_static_prefix_greptile_inferred_false_result_postfix();
    });
}

/// Generic instance-property nested postfix updates return the unmodified captured value.
#[test]
fn test_static_prefix_greptile_instance_nested_postfix() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Bag { public array $items = [[5, 9]]; }
$bag = new Bag();
echo $bag->items[0][0]++, '|', $bag->items[0][1]--, '|', json_encode($bag->items);
unset($bag);
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "5|9|[[6,8]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Generic property postfix captures remain separate when EIR optimizations are disabled.
#[test]
fn test_static_prefix_greptile_instance_nested_postfix_no_ir_opt() {
    crate::support::without_ir_opt(test_static_prefix_greptile_instance_nested_postfix);
}

/// Static WeakMap incdec expressions update the live entry alias and evaluate keys once.
#[test]
fn test_static_prefix_main_weakmap_expression_alias() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Holder { public static WeakMap $map; }
function weakKey(object $key): object { echo 'K'; return $key; }
Holder::$map = new WeakMap();
$key = new stdClass(); Holder::$map[$key] = 5;
$reference = &Holder::$map[$key];
echo Holder::$map[weakKey($key)]++, ':', $reference, ':', Holder::$map[$key], '|';
echo ++Holder::$map[weakKey($key)], ':', $reference, '|';
echo Holder::$map[weakKey($key)]--, ':', $reference, '|';
echo --Holder::$map[weakKey($key)], ':', $reference;
unset($reference, $key);
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "K5:6:6|K7:7|K7:6|K5:5", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Entry-reference update semantics do not depend on EIR optimization.
#[test]
fn test_static_prefix_main_weakmap_expression_alias_no_ir_opt() {
    crate::support::without_ir_opt(test_static_prefix_main_weakmap_expression_alias);
}

/// False parent promotion is attached before the deprecation and preserves the ordinary leaf warning.
#[test]
fn test_static_prefix_ninth_review_false_parent() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class C { public static array $items = [[false]]; }
set_error_handler(function(int $level, string $message): bool {
    echo $level, ':', json_encode(C::$items), '|'; return true;
});
$result = ++C::$items[0][0][1];
echo $result, ':', json_encode(C::$items);
restore_error_handler(); C::$items = [];
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "8192:[[[]]]|2:[[[]]]|1:[[{\"1\":1}]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A throwing conversion handler leaves the attached array empty without starting the update.
#[test]
fn test_static_prefix_ninth_review_false_handler_throw() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class C { public static array $items = [[false]]; }
set_error_handler(function(int $level, string $message): bool {
    echo $level, ':', json_encode(C::$items), '|'; throw new Error('handler');
});
try { ++C::$items[0][0][1]; } catch (Error $e) { echo $e->getMessage(), ':', json_encode(C::$items); }
restore_error_handler(); C::$items = [];
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "8192:[[[]]]|handler:[[[]]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Postfix and compound writes preserve null results, associative keys and independent COW copies.
#[test]
fn test_static_prefix_ninth_review_false_cow_updates() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class C { public static array $items = [[false]]; }
$copy = C::$items;
set_error_handler(function(int $level, string $message): bool { echo $level, '|'; return true; });
$old = C::$items[0][0][1]++;
echo json_encode($old), ':', json_encode(C::$items), ':', json_encode($copy), '|';
C::$items = ['parent' => false];
C::$items['parent']['leaf'] += 4;
echo json_encode(C::$items);
restore_error_handler(); C::$items = []; unset($copy);
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "8192|2|null:[[{\"1\":1}]]:[[false]]|8192|2|{\"parent\":{\"leaf\":4}}", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Every computed dimension is evaluated once before promotion and missing-key diagnostics.
#[test]
fn test_static_prefix_ninth_review_false_computed_keys() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class C { public static array $items = [false]; }
function outer(): int { echo 'P'; return 0; }
function middle(): int { echo 'M'; return 0; }
function leaf(): int { echo 'L'; return 1; }
set_error_handler(function(int $level, string $message): bool { echo $level, '|'; return true; });
$result = ++C::$items[outer()][middle()][leaf()];
echo $result, ':', json_encode(C::$items);
restore_error_handler(); C::$items = [];
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "PML8192|2|2|1:[[{\"1\":1}]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// False-parent write contexts and handler cleanup have the same behavior with IR passes disabled.
#[test]
fn test_static_prefix_ninth_review_false_without_ir_opt() {
    crate::support::without_ir_opt(|| {
        test_static_prefix_ninth_review_false_parent();
        test_static_prefix_ninth_review_false_handler_throw();
        test_static_prefix_ninth_review_false_cow_updates();
        test_static_prefix_ninth_review_false_computed_keys();
    });
}

/// Verifies a nested static update reads its intermediate ArrayAccess offset exactly once.
fn verify_static_arrayaccess_update(operation: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(&format!(r#"<?php
class Box implements ArrayAccess {{
    public ArrayObject $child; public int $reads = 0;
    public function __construct() {{ $this->child = new ArrayObject([1]); }}
    public function offsetExists(mixed $key): bool {{ return true; }}
    public function offsetGet(mixed $key): mixed {{ echo 'G'; $this->reads++; return $this->child; }}
    public function offsetSet(mixed $key, mixed $value): void {{}}
    public function offsetUnset(mixed $key): void {{}}
}}
class C {{ public static array $items = []; }}
function parentKey(): int {{ echo 'P'; return 0; }}
function childKey(): string {{ echo 'M'; return 'child'; }}
function leafKey(): int {{ echo 'L'; return 0; }}
C::$items = [new Box()];
$result = ({operation});
echo ':', $result, ':', C::$items[0]->reads, ':', C::$items[0]->child[0];
C::$items = [];
"#));
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A prefix update through an object-returning offset getter preserves one read and its writeback.
#[test]
fn test_static_prefix_eighth_review_arrayaccess_literal() {
    verify_static_arrayaccess_update("++C::$items[0]['child'][0]", "G:2:1:2");
}

/// All computed dimensions precede the single intermediate offset read in PHP source order.
#[test]
fn test_static_prefix_eighth_review_arrayaccess_computed() {
    verify_static_arrayaccess_update("++C::$items[parentKey()][childKey()][leafKey()]", "PMLG:2:1:2");
}

/// Postfix captures the old value without repeating an intermediate object read.
#[test]
fn test_static_prefix_eighth_review_arrayaccess_postfix() {
    verify_static_arrayaccess_update("C::$items[parentKey()][childKey()][leafKey()]++", "PMLG:1:1:2");
}

/// A getter choosing a different child object on each call must update the first selection.
#[test]
fn test_static_prefix_eighth_review_arrayaccess_switching() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ParentBox implements ArrayAccess {
    public int $reads = 0; public ArrayObject $first; public ArrayObject $second;
    public function __construct() { $this->first = new ArrayObject([10]); $this->second = new ArrayObject([20]); }
    public function offsetExists(mixed $key): bool { return true; }
    public function offsetGet(mixed $key): mixed {
        echo 'G'; $this->reads++;
        if ($this->reads === 1) { return $this->first; } return $this->second;
    }
    public function offsetSet(mixed $key, mixed $value): void {}
    public function offsetUnset(mixed $key): void {}
}
class C { public static array $items = []; }
C::$items = [new ParentBox()];
$result = ++C::$items[0]['child'][0];
echo ':', $result, ':', C::$items[0]->reads, ':', C::$items[0]->first[0], ':', C::$items[0]->second[0];
C::$items = [];
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "G:11:1:11:20", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A fresh getter-produced child stays alive until its update and is then released exactly once.
#[test]
fn test_static_prefix_eighth_review_arrayaccess_fresh_child() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Child extends ArrayObject { public function __destruct() { echo 'D'; } }
class ParentBox implements ArrayAccess {
    public int $reads = 0;
    public function offsetExists(mixed $key): bool { return true; }
    public function offsetGet(mixed $key): mixed { echo 'G'; $this->reads++; return new Child([1]); }
    public function offsetSet(mixed $key, mixed $value): void {}
    public function offsetUnset(mixed $key): void {}
}
class C { public static array $items = []; }
C::$items = [new ParentBox()];
$result = ++C::$items[0]['child'][0];
echo ':', $result, ':', C::$items[0]->reads;
C::$items = [];
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "GD:2:1", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A throwing getter does not leak the retained static receiver or continue the update.
#[test]
fn test_static_prefix_eighth_review_arrayaccess_throwing() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ParentBox implements ArrayAccess {
    public function offsetExists(mixed $key): bool { return true; }
    public function offsetGet(mixed $key): mixed { echo 'G'; throw new Error('stop'); }
    public function offsetSet(mixed $key, mixed $value): void { echo 'S'; }
    public function offsetUnset(mixed $key): void {}
}
class C { public static array $items = []; }
C::$items = [new ParentBox()];
try { ++C::$items[0]['child'][0]; } catch (Error $e) { echo ':', $e->getMessage(); }
C::$items = [];
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "G:stop", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A replaced parent throwing from its destructor still retires its first selected child.
#[test]
fn test_static_prefix_eighth_review_arrayaccess_parent_destructor() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Child extends ArrayObject { public function __destruct() { echo 'D'; } }
class ParentBox implements ArrayAccess {
    public function offsetExists(mixed $key): bool { return true; }
    public function offsetGet(mixed $key): mixed { echo 'G'; C::$items = []; return new Child([1]); }
    public function offsetSet(mixed $key, mixed $value): void {}
    public function offsetUnset(mixed $key): void {}
    public function __destruct() { echo 'B'; throw new Error('stop'); }
}
class C { public static array $items = []; }
C::$items = [new ParentBox()];
try { $result = ++C::$items[0]['child'][0]; } catch (Error $e) { echo ':', $e->getMessage(); }
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "GBD:stop", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Intermediate object read counts, child identity and ownership do not depend on IR passes.
#[test]
fn test_static_prefix_eighth_review_arrayaccess_without_ir_opt() {
    crate::support::without_ir_opt(|| {
        test_static_prefix_eighth_review_arrayaccess_literal();
        test_static_prefix_eighth_review_arrayaccess_computed();
        test_static_prefix_eighth_review_arrayaccess_postfix();
        test_static_prefix_eighth_review_arrayaccess_switching();
        test_static_prefix_eighth_review_arrayaccess_fresh_child();
        test_static_prefix_eighth_review_arrayaccess_throwing();
        test_static_prefix_eighth_review_arrayaccess_parent_destructor();
    });
}

/// Checks one rejected string-parent update without mutating or retaining its static storage.
fn verify_static_string_parent_error(operation: &str, effects: &str, message: &str) {
    let out = compile_and_run_with_heap_debug(&format!(r#"<?php
class T {{ public static array $items = ['ab', 10]; }}
function keyA(): int {{ echo 'a'; return 0; }}
function keyB(): int {{ echo 'b'; return 1; }}
try {{ {operation}; }}
catch (Error $e) {{ echo $e->getMessage(), '|', json_encode(T::$items); }}
"#));
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, format!("{effects}{message}|[\"ab\",10]"), "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A compound operation on a string offset uses the assign-op diagnostic.
#[test]
fn test_static_prefix_seventh_review_string_compound_leaf() {
    verify_static_string_parent_error("T::$items[0][0] += 1", "",
        "Cannot use assign-op operators with string offsets");
}

/// A string used as an intermediate increment dimension is not a direct offset increment.
#[test]
fn test_static_prefix_seventh_review_string_intermediate_incdec() {
    verify_static_string_parent_error("++T::$items[0][0][1]", "",
        "Cannot use string offset as an array");
}

/// A deeper compound target also rejects the intermediate string as an array.
#[test]
fn test_static_prefix_seventh_review_string_intermediate_compound() {
    verify_static_string_parent_error("T::$items[0][0][1] += 1", "",
        "Cannot use string offset as an array");
}

/// Every computed dimension is evaluated before an intermediate string-parent error.
#[test]
fn test_static_prefix_seventh_review_string_intermediate_key_effects() {
    verify_static_string_parent_error("++T::$items[0][keyA()][keyB()]", "ab",
        "Cannot use string offset as an array");
}

/// Postfix reads create null parents before invoking the undefined-leaf warning handler.
#[test]
fn test_static_prefix_latest_review_postfix_autovivification() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class T { public static array $items = [[null]]; }
set_error_handler(function(int $level, string $message) { throw new Error($message); });
try { $old = T::$items[0][0][1]++; }
catch (Error $e) { echo $e->getMessage(), '|', json_encode(T::$items); }
restore_error_handler();
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "Undefined array key 1|[[[]]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A nested postfix result does not repeat the converted parent's key warning.
#[test]
fn test_static_prefix_latest_review_postfix_fractional_key() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array $items = [[1], [2]]; }
set_error_handler(function($level, $message) {
    if ($level === E_DEPRECATED) { echo 'W'; }
    return true;
});
echo H::$items[1.5][0]++, '|', json_encode(H::$items);
restore_error_handler();
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "W2|[[1],[3]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Captured string, null, and integer postfix results remain independent of their updates.
#[test]
fn test_static_prefix_latest_review_postfix_old_values() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class P { public static array $items = [['az', null, 9]]; }
set_error_handler(function($level, $message) { return true; });
$s = P::$items[0][0]++; $n = P::$items[0][1]++; $d = P::$items[0][2]--;
restore_error_handler();
echo json_encode([$s, $n, $d]), '|', json_encode(P::$items);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[\"az\",null,9]|[[\"ba\",1,8]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// String offset incdec errors differ from integer-parent errors and leave storage unchanged.
#[test]
fn test_static_prefix_latest_review_string_offset_errors() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class T { public static array $items = ['ab', 10]; }
try { ++T::$items[0][0]; }
catch (Error $e) { echo $e->getMessage(), '|', json_encode(T::$items), '|'; }
try { --T::$items[1][0]; }
catch (Error $e) { echo $e->getMessage(), '|', json_encode(T::$items); }
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout,
        "Cannot increment/decrement string offsets|[\"ab\",10]|Cannot use a scalar value as an array|[\"ab\",10]",
        "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Literal null promotion remains writable by later null and numeric keys without breaking COW.
#[test]
fn test_static_prefix_fifth_review_repeated_literal_null() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array<mixed> $items = [[5], [7]]; }
$alias = H::$items;
set_error_handler(function($level, $message) { return true; });
++H::$items[null][0]; ++H::$items[null][0];
++H::$items[0][0]; ++H::$items['1'][0];
restore_error_handler();
echo json_encode(H::$items), '|', json_encode($alias);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "{\"0\":[6],\"1\":[8],\"\":[2]}|[[5],[7]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A static promoted in another statement keeps its hash protocol for typed integer calls.
#[test]
fn test_static_prefix_fifth_review_integer_after_promotion() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array<mixed> $items = [[5], [7]]; }
function bump(int $key): void { ++H::$items[$key][0]; }
$alias = H::$items;
set_error_handler(function($level, $message) { return true; });
++H::$items['k'][0]; bump(0); bump(1);
restore_error_handler();
echo json_encode(H::$items), '|', json_encode($alias);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "{\"0\":[6],\"1\":[8],\"k\":[1]}|[[5],[7]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Flat declared indexed and associative mixed statics accept literal string and null keys.
#[test]
fn test_static_prefix_fifth_review_flat_literal_and_assoc_keys() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H {
    public static array<mixed> $flat = [5, 7];
    public static array<string, mixed> $assoc = ['k' => 5];
}
function bump(string $key): void { ++H::$assoc[$key]; }
$flat = H::$flat; $assoc = H::$assoc;
set_error_handler(function($level, $message) { return true; });
++H::$flat['k']; ++H::$flat[null]; ++H::$flat[0];
++H::$assoc['k']; bump('k'); ++H::$assoc[null];
restore_error_handler();
echo json_encode(H::$flat), '|', json_encode(H::$assoc), '|', json_encode($flat), '|', json_encode($assoc);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "{\"0\":6,\"1\":7,\"k\":1,\"\":1}|{\"k\":7,\"\":1}|[5,7]|{\"k\":5}", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Nested prefix expression results reuse each fractional dimension's single diagnosis.
#[test]
fn test_static_prefix_fifth_review_nested_expression_float_warning() {
    let out = compile_and_run(r#"<?php
class H { public static array $items = [[10]]; }
set_error_handler(function($level, $message) { if ($level === E_DEPRECATED) { echo 'W'; } return true; });
echo ++H::$items[1.5][0], '|', json_encode(H::$items);
restore_error_handler();
"#);
    assert_eq!(out, "W1|[[10],[1]]");
}

/// Prefix results keep the pending value when a warning handler replaces the stored parent.
#[test]
fn test_static_prefix_fifth_review_nested_expression_handler_result() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class T { public static array $items = [[null]]; }
set_error_handler(function($level, $message) {
    echo json_encode(T::$items), ':', $message, '|';
    T::$items[0][0]['extra'] = 9;
    return true;
});
echo ++T::$items[0][0][1], '|';
restore_error_handler();
echo json_encode(T::$items);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[[[]]]:Undefined array key 1|1|[[{\"extra\":9}]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Numeric-only writes preserve list shape and subsequent concrete array consumers.
#[test]
fn test_static_prefix_fifth_review_numeric_list_consumers() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array<mixed> $items = [1, 2]; }
++H::$items[0];
echo json_encode(H::$items), '|', json_encode(array_values(H::$items)), '|';
echo json_encode(array_keys(H::$items)), '|', array_is_list(H::$items) ? 'L' : 'N', '|';
$sum = 0;
foreach (H::$items as $value) { $sum += $value; }
echo $sum;
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[2,2]|[2,2]|[0,1]|L|4", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Nullable integer parents preserve null's empty key and the original COW sibling.
#[test]
fn test_static_prefix_fourth_review_nested_nullable_int() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array<mixed> $items = [[5], [7]]; }
function bump(?int $key): void { ++H::$items[$key][0]; }
$alias = H::$items;
set_error_handler(function($level, $message) {
    if ($level === E_WARNING) { echo 'W:', $message, '|'; }
    return true;
});
bump(1); echo json_encode(H::$items), '|';
bump(null); bump(null); restore_error_handler();
echo json_encode(H::$items), '|', json_encode($alias);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[[5],[8]]|W:Undefined array key \"\"|W:Undefined array key 0|{\"0\":[5],\"1\":[8],\"\":[2]}|[[5],[7]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Nullable integer and boolean flat keys insert an empty key instead of updating zero.
#[test]
fn test_static_prefix_fourth_review_flat_nullable_scalars() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H {
    public static array<mixed> $flat = [5, 7];
    public static array<mixed> $flags = [5, 7];
}
function bump(?int $key): void { ++H::$flat[$key]; }
function flag(?bool $key): void { ++H::$flags[$key]; }
$flat = H::$flat; $flags = H::$flags;
set_error_handler(function($level, $message) {
    if ($level === E_WARNING) { echo 'W:', $message, '|'; }
    return true;
});
bump(1); echo json_encode(H::$flat), '|';
bump(null); bump(null); echo json_encode(H::$flat), '|';
flag(false); flag(null); restore_error_handler();
echo json_encode(H::$flags), '|', json_encode($flat), '|', json_encode($flags);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[5,8]|W:Undefined array key \"\"|{\"0\":5,\"1\":8,\"\":2}|W:Undefined array key \"\"|{\"0\":6,\"1\":7,\"\":1}|[5,7]|[5,7]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Nested mixed dimensions promote the static root without changing its indexed alias.
#[test]
fn test_static_prefix_third_review_nested_mixed() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array<mixed> $items = [[5], [7]]; }
function bump(mixed $key): void { ++H::$items[$key][0]; }
$alias = H::$items;
set_error_handler(function($level, $message) { echo 'W:', $message, '|'; return true; });
bump('k'); restore_error_handler();
echo json_encode(H::$items), '|', json_encode($alias);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "W:Undefined array key \"k\"|W:Undefined array key 0|{\"0\":[5],\"1\":[7],\"k\":[1]}|[[5],[7]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// One-level String dimensions insert their actual key in a declared mixed static array.
#[test]
fn test_static_prefix_third_review_flat_string() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array<mixed> $flat = [5, 7]; }
function bump(string $key): void { ++H::$flat[$key]; }
$alias = H::$flat;
set_error_handler(function($level, $message) { echo 'W:', $message, '|'; return true; });
bump('k'); restore_error_handler();
echo json_encode(H::$flat), '|', json_encode($alias);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "W:Undefined array key \"k\"|{\"0\":5,\"1\":7,\"k\":1}|[5,7]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// One-level Mixed dimensions preserve the original static elements and by-value alias.
#[test]
fn test_static_prefix_third_review_flat_mixed() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array<mixed> $flat = [5, 7]; }
function bump(mixed $key): void { ++H::$flat[$key]; }
$alias = H::$flat;
set_error_handler(function($level, $message) { echo 'W:', $message, '|'; return true; });
bump('k'); restore_error_handler();
echo json_encode(H::$flat), '|', json_encode($alias);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "W:Undefined array key \"k\"|{\"0\":5,\"1\":7,\"k\":1}|[5,7]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An associative static parent reuses its first fractional-key diagnosis during writeback.
#[test]
fn test_static_prefix_third_review_assoc_float() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array<string, mixed> $items = ['k' => [5]]; }
function bump(float $key): void { ++H::$items[$key][0]; }
$alias = H::$items;
set_error_handler(function($level, $message) { echo 'W:', $message, '|'; return true; });
bump(1.5); restore_error_handler();
echo json_encode(H::$items), '|', json_encode($alias);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "W:Implicit conversion from float 1.5 to int loses precision|W:Undefined array key 1|W:Undefined array key 0|{\"k\":[5],\"1\":[1]}|{\"k\":[5]}", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}


/// Mixed numeric keys retain list semantics and flat writes read bare keys after their RHS.
#[test]
fn test_static_prefix_third_review_numeric_and_store_order() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array<mixed> $nested = [[5], [7]]; public static array<mixed> $flat = [5, 7]; }
function nested(mixed $key): void { ++H::$nested[$key][0]; }
function flat(mixed $key): void { ++H::$flat[$key]; }
function write(string $key): void { H::$flat[$key] = ($key = 'late'); }
$n = H::$nested; $f = H::$flat;
set_error_handler(function($level, $message) { echo 'W:', $message, '|'; return true; });
nested(0); nested('1'); flat(0); flat('1'); flat(1.5);
restore_error_handler();
echo json_encode(H::$nested), '|', json_encode(H::$flat), '|', json_encode($n), '|', json_encode($f), '|';
write('early'); echo json_encode(H::$flat);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "W:Implicit conversion from float 1.5 to int loses precision|[[6],[8]]|[6,9]|[[5],[7]]|[5,7]|{\"0\":6,\"1\":9,\"late\":\"late\"}", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Captured variable string keys release each projected string on parent and leaf updates.
#[test]
fn test_static_prefix_second_review_variable_string_key_owners() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array $items = ['k' => [5]]; }
$key = 'k';
++H::$items[$key][0];
echo json_encode(H::$items);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "{\"k\":[6]}", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Declared mixed-valued hash roots publish nested incdec and plain stores with COW.
#[test]
fn test_static_prefix_second_review_declared_assoc_writeback() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array<string, mixed> $items = ['k' => [5]]; }
$alias = H::$items;
++H::$items['k'][0]; echo json_encode(H::$items), '|';
H::$items['k'][0] = 9;
echo json_encode(H::$items), '|', json_encode($alias);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "{\"k\":[6]}|{\"k\":[9]}|{\"k\":[5]}", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// String variable dimensions on declared mixed arrays promote storage instead of selecting zero.
#[test]
fn test_static_prefix_second_review_declared_mixed_string_key() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array<mixed> $items = [[5], [7]]; }
$alias = H::$items; $key = 'k';
set_error_handler(function($level, $message) { echo 'W:', $message, '|'; return true; });
++H::$items[$key][0];
restore_error_handler();
echo json_encode(H::$items), '|', json_encode($alias);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "W:Undefined array key \"k\"|W:Undefined array key 0|{\"0\":[5],\"1\":[7],\"k\":[1]}|[[5],[7]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// All direct static incdec expression forms evaluate and diagnose their float key once.
#[test]
fn test_static_prefix_ci_float_expression_forms() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array $items = [null, 10, 20, 30, 40]; }
function dimensionKey(float $value): float { echo 'K'; return $value; }
set_error_handler(function($level, $message) { echo 'W'; return true; });
echo ++H::$items[dimensionKey(1.5)], '|';
echo H::$items[dimensionKey(2.5)]++, '|';
echo --H::$items[dimensionKey(3.5)], '|';
echo H::$items[dimensionKey(4.5)]--, '|';
echo json_encode(H::$items);
restore_error_handler();
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "KW11|KW20|KW29|KW40|[null,11,21,29,39]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Explicit mixed-element static roots keep nested writes attached without mutating aliases.
#[test]
fn test_static_prefix_oct9_declared_mixed_nested_writeback() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array<mixed> $items = [1, [5]]; }
$alias = H::$items;
echo json_encode($alias), '|';
++H::$items[1][0];
echo json_encode(H::$items), '|', json_encode($alias);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[1,[5]]|[1,[6]]|[1,[5]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Concrete roots evaluate and diagnose a fractional computed parent dimension once.
#[test]
fn test_static_prefix_oct9_declared_mixed_float_dimension() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array<mixed> $items = [1, [5]]; }
function dimensionKey(): float { echo 'K'; return 1.5; }
set_error_handler(function($level, $message) { echo 'W'; return true; });
++H::$items[dimensionKey()][0];
echo '|', json_encode(H::$items);
restore_error_handler();
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "KW|[1,[6]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Prefix and postfix expression forms use the same PHP incdec semantics as statements.
#[test]
fn test_static_prefix_oct9_expression_string_null() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array $items = ['az', 'az', null, '9', 'zz', null]; }
echo ++H::$items[0], '|', --H::$items[1], '|', is_null(--H::$items[2]) ? 'null' : 'bad', '|';
echo H::$items[3]++, ':', H::$items[3], '|', H::$items[4]++, ':', H::$items[4], '|';
echo is_null(H::$items[5]++) ? 'null' : 'bad', ':', H::$items[5], '|', json_encode(H::$items);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "ba|az|null|9:10|zz:aaa|null:1|[\"ba\",\"az\",null,10,\"aaa\",1]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Inferred concrete and homogeneous static roots keep nested mutations attached with COW.
#[test]
fn test_static_prefix_followup_concrete_nested_writeback() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static $items = [1, [5]]; }
class N { public static $items = [[5], [6]]; }
$alias = H::$items;
++H::$items[1][0];
++N::$items[0][0];
--N::$items[1][0];
echo json_encode(H::$items), '|', json_encode(N::$items), '|', json_encode($alias);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[1,[6]]|[[6],[5]]|[1,[5]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Direct static elements use PHP string, null, float and numeric-string incdec semantics.
#[test]
fn test_static_prefix_followup_string_null() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array $items = ['az', 'az', null, '9', 1.5]; }
++H::$items[0];
--H::$items[1];
--H::$items[2];
++H::$items[3];
++H::$items[4];
echo json_encode(H::$items);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[\"ba\",\"az\",null,10,2.5]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Nested static element updates share the same non-numeric incdec kernel.
#[test]
fn test_static_prefix_followup_nested_string_null() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array $items = [['az', null]]; }
++H::$items[0][0];
--H::$items[0][1];
echo json_encode(H::$items);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[[\"ba\",null]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A scalar parent throws only after the final computed key runs, without a spurious warning.
#[test]
fn test_static_prefix_followup_scalar_parent_error_order() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H {
    public static array $items = [[1 => 10, 2 => 20]];
    public static function bump(): int { echo 'b'; return 1; }
    public static function last(): int { echo 'f'; return 1; }
}
set_error_handler(function($level, $message) { echo 'warning:', $message; return true; });
$key = 0;
try { ++H::$items[$key][H::bump()][H::last()]; echo 'bad'; }
catch (Error $error) { echo ':', $error->getMessage(), '|'; }
restore_error_handler();
echo json_encode(H::$items);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "bf:Cannot use a scalar value as an array|[{\"1\":10,\"2\":20}]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A throwing final key takes precedence over the scalar-parent Error and unwinds the parent.
#[test]
fn test_static_prefix_followup_scalar_parent_throwing_key() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class H { public static array $items = [[10]]; }
function fail(): int { echo 'f'; throw new Error('key'); }
try { ++H::$items[0][0][fail()]; echo 'bad'; }
catch (Error $error) { echo ':', $error->getMessage(); }
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "f:key", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Captured incdec reads resolve namespace imports before matching their stored target.
#[test]
fn test_static_prefix_followup_namespaced_capture() {
    let out = compile_and_run_with_heap_debug(r#"<?php
namespace Storage { class H { public static $items = [[5]]; } }
namespace Consumer {
    use Storage\H as Box;
    function key(): int { echo 'k'; return 0; }
    ++Box::$items[key()][0];
    echo json_encode(Box::$items);
}
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "k[[6]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A throwing warning handler releases the pending nested update's retained parents.
#[test]
fn test_static_prefix_review_throwing_handler_is_heap_clean() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class T { public static array $items = [[null]]; }
set_error_handler(function($level, $message) { throw new Error("stop"); });
try { ++T::$items[0][0][1]; } catch (Error $e) { echo "caught:"; }
restore_error_handler();
echo json_encode(T::$items);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "caught:[[[]]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A throwing compound RHS releases the write-context parent without changing the leaf.
#[test]
fn test_static_prefix_review_throwing_rhs_is_heap_clean() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class T { public static array $items = [[7]]; }
function fail(): int { throw new Error("stop"); }
try { T::$items[0][0] += fail(); } catch (Error $e) { echo "caught:"; }
echo json_encode(T::$items);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "caught:[[7]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A null intermediate becomes an array before the leaf warning handler runs.
#[test]
fn test_static_prefix_review_autovivifies_null_before_handler() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class T { public static array $items = [[null]]; }
set_error_handler(function($level, $message) {
    echo json_encode(T::$items), ":", $message, "|";
    T::$items[0][0]["extra"] = 9;
    return true;
});
++T::$items[0][0][1];
restore_error_handler();
echo json_encode(T::$items);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[[[]]]:Undefined array key 1|[[{\"extra\":9}]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A handler's replacement of an autovivified parent is not overwritten by the pending update.
#[test]
fn test_static_prefix_review_missing_parent_preserves_handler_write() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class T { public static array $items = [[1 => 10]]; }
set_error_handler(function($level, $message) {
    echo json_encode(T::$items), ":", $message, "|";
    T::$items[1]["seen"] = 1;
    return true;
});
++T::$items[1][1];
restore_error_handler();
echo json_encode(T::$items);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[{\"1\":10}]:Undefined array key 1|[{\"1\":10},{\"seen\":1}]:Undefined array key 1|[{\"1\":10},{\"seen\":1}]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A literal string key used by both halves of a nested update leaves no heap owners behind.
#[test]
fn test_static_prefix_review_literal_string_key_is_heap_clean() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class T { public static array $missing = [[]]; }
set_error_handler(function($level, $message) { return true; });
++T::$missing[0]["before"];
restore_error_handler();
echo json_encode(T::$missing);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[{\"before\":1}]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A later effectful dimension cannot change an earlier mutable static-property key.
#[test]
fn test_static_property_array_prefix_update_nested_effectful_key_order() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class NestedPrefixEffectful {
    public static array $items = [[1 => 10, 2 => 20]];
    public static int $key = 0;
    public static function bump(): int { self::$key = 1; echo "f"; return 1; }
}
++NestedPrefixEffectful::$items[NestedPrefixEffectful::$key][NestedPrefixEffectful::bump()];
echo json_encode(NestedPrefixEffectful::$items);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "f[{\"1\":11,\"2\":20}]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Bare variable dimensions keep PHP's deferred lookup even beside an effectful key.
#[test]
fn test_static_property_array_prefix_update_nested_bare_variable_key_is_deferred() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class NestedPrefixVariable {
    public static array $items = [[1 => 10]];
    public static function bump(): int { global $key; $key = 1; echo "f"; return 1; }
}
$key = 0;
set_error_handler(function($level, $message) { return true; });
++NestedPrefixVariable::$items[$key][NestedPrefixVariable::bump()];
restore_error_handler();
echo json_encode(NestedPrefixVariable::$items);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "f[{\"1\":10},{\"1\":1}]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Prefix static-array updates preserve scoped receivers and evaluate effectful indices once.
#[test]
fn test_static_property_array_prefix_updates() {
    let out = compile_and_run(r#"<?php
class PrefixStaticBase {
    public static array $items = [10, 20];
    public static function key(): int { echo "k"; return 0; }
    public static function update(): void {
        ++self::$items[0];
        --static::$items[1];
    }
}
class PrefixStaticChild extends PrefixStaticBase {
    public function updateParent(): void {
        ++parent::$items[0];
        --parent::$items[1];
    }
}
++PrefixStaticBase::$items[PrefixStaticBase::key()];
--PrefixStaticBase::$items[PrefixStaticBase::key()];
++PrefixStaticBase::$items[0];
--PrefixStaticBase::$items[1];
PrefixStaticBase::update();
(new PrefixStaticChild())->updateParent();
echo "|", PrefixStaticBase::$items[0], "|", PrefixStaticBase::$items[1];
"#);
    assert_eq!(out, "kk|13|17");
}

/// A key changed by a float-key warning handler cannot redirect the update's write half.
#[test]
fn test_static_property_array_prefix_update_snapshots_warning_index() {
    let out = compile_and_run(r#"<?php
class PrefixStaticSnapshot { public static array $items = [10, 20]; }
$key = 0.5;
set_error_handler(function($level, $message) use (&$key) { $key = 1.0; return true; });
++PrefixStaticSnapshot::$items[$key];
restore_error_handler();
echo PrefixStaticSnapshot::$items[0], "|", PrefixStaticSnapshot::$items[1], "|", $key;
"#);
    assert_eq!(out, "11|20|1");
}

/// A nested update keeps the original leaf key when its warning handler mutates that key.
#[test]
fn test_static_property_array_prefix_update_nested_warning_index() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class NestedPrefixSnapshot { public static array $items = [[1 => 10, 2 => 20]]; }
$key = 1.9;
$warnings = 0;
set_error_handler(function($level, $message) use (&$key, &$warnings) { $key = 2.9; ++$warnings; return true; });
++NestedPrefixSnapshot::$items[0][$key];
restore_error_handler();
echo json_encode(NestedPrefixSnapshot::$items), "|", $warnings, "|", $key;
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[{\"1\":11,\"2\":20}]|1|2.9", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Literal nested float keys are diagnosed once and an undefined leaf keeps its original key.
#[test]
fn test_static_property_array_prefix_update_nested_literal_and_missing_keys() {
    let out = compile_and_run(r#"<?php
class NestedPrefixKeys { public static array $literal = [[1 => 10]]; public static array $missing = [[]]; }
$warnings = 0;
set_error_handler(function($level, $message) use (&$warnings) { ++$warnings; return true; });
++NestedPrefixKeys::$literal[0][1.9];
restore_error_handler();
echo json_encode(NestedPrefixKeys::$literal), "|", $warnings, "|";
$key = 5;
set_error_handler(function($level, $message) use (&$key) { $key = 6; return true; });
++NestedPrefixKeys::$missing[0][$key];
restore_error_handler();
echo json_encode(NestedPrefixKeys::$missing);
"#);
    assert_eq!(out, "[{\"1\":11}]|1|[{\"5\":1}]");
}

/// An outer-key handler runs before the inner key is captured, and is not called again on write.
#[test]
fn test_static_property_array_prefix_update_nested_key_capture_order() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class NestedPrefixOrder { public static array $items = [[1 => 10, 2 => 20]]; }
$row = 0.5;
$key = 1.9;
$warnings = 0;
set_error_handler(function($level, $message) use (&$key, &$warnings) { $key = 2.0; ++$warnings; return true; });
++NestedPrefixOrder::$items[$row][$key];
restore_error_handler();
echo json_encode(NestedPrefixOrder::$items), "|", $warnings;
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[{\"1\":10,\"2\":21}]|1", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Captured nested update keys preserve detached aliases and release string-key snapshots.
#[test]
fn test_static_property_array_prefix_update_nested_cow_and_string_key() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class NestedPrefixCow { public static array $items = [[1 => 10]]; public static array $missing = [[]]; }
$alias = NestedPrefixCow::$items;
++NestedPrefixCow::$items[0][1];
echo json_encode($alias), "|", json_encode(NestedPrefixCow::$items), "|";
$key = "before";
set_error_handler(function($level, $message) use (&$key) { $key = "after"; return true; });
++NestedPrefixCow::$missing[0][$key];
restore_error_handler();
echo json_encode(NestedPrefixCow::$missing), "|", $key;
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[{\"1\":10}]|[{\"1\":11}]|[{\"before\":1}]|after", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Nullable interface receivers throw after the RHS without losing boxed dispatch.
#[test]
fn test_static_receiver_oct9_nullable_interface_write() {
    let out = compile_and_run_with_heap_debug(r#"<?php
interface Store { public function get(): int; }
class Item implements Store { public int $x = 0; public function get(): int { return $this->x; } }
class C { public static ?Item $value = null; }
try { C::$value->x = (print 'rhs'); echo 'bad'; }
catch (Error $error) { echo ':', $error->getMessage(); }
echo '|after';
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "rhs:Attempt to assign property \"x\" on null|after", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Nullable interface guards retire fresh RHS owners and preserve successful boxed dispatch.
#[test]
fn test_static_receiver_oct9_interface_rhs_ownership() {
    let out = compile_and_run_with_heap_debug(r#"<?php
interface Store { public function get(): int; }
class Item implements Store { public string $x = ''; public function get(): int { return strlen($this->x); } }
class C { public static ?Item $value = null; }
for ($i = 0; $i < 8; $i++) {
    try { C::$value->x = str_repeat('x', 24); echo 'bad'; }
    catch (Error $error) { echo 'c'; }
}
C::$value = new Item();
C::$value->x = str_repeat('x', 24);
echo '|', C::$value->get();
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "cccccccc|24", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Element stores, compound stores and coalescing stores use the post-RHS static array.
#[test]
fn test_static_receiver_oct9_array_rhs_replacement() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class C { public static array $items = [1]; }
function replace(): int { echo 'R'; C::$items = [7]; return 9; }
C::$items[0] = replace(); echo json_encode(C::$items), '|';
C::$items = [1]; C::$items[0] += replace(); echo json_encode(C::$items), '|';
C::$items = [null]; C::$items[0] ??= replace(); echo json_encode(C::$items);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "R[9]|R[16]|R[9]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A nested element assignment follows an RHS replacement of the static root.
#[test]
fn test_static_receiver_oct9_nested_array_rhs_replacement() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class C { public static array $items = [[1]]; }
function replace(): int { echo 'R'; C::$items = [[7]]; return 9; }
C::$items[0][0] = replace(); echo json_encode(C::$items);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "R[[9]]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A compound write guards null after the RHS but before reading the property.
#[test]
fn test_static_receiver_oct9_compound_null_no_read_warning() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class O { public int $v = 1; }
class C { public static ?O $o = null; }
set_error_handler(function($level, $message) { echo 'warning|'; return true; });
try { C::$o->v += (print 'rhs'); echo 'bad'; }
catch (Error $error) { echo ':', $error->getMessage(); }
restore_error_handler();
echo '|after';
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "rhs:Attempt to assign property \"v\" on null|after", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Static properties can be object receivers for property writes, reads and method calls.
#[test]
fn test_static_property_object_receiver_reads_and_writes() {
    let out = compile_and_run(r#"<?php
class StoredObject { public int $v = 1; public function value(): int { return $this->v; } }
class ObjectHolder { public static ?StoredObject $o = null; }
ObjectHolder::$o = new StoredObject();
ObjectHolder::$o->v = 9;
echo ObjectHolder::$o->v, "|", ObjectHolder::$o->value();
"#);
    assert_eq!(out, "9|9");
}

/// Lexical and late-static receivers use the same complex property assignment path.
#[test]
fn test_static_property_object_receiver_lexical_assignments() {
    let out = compile_and_run(r#"<?php
class StoredObject { public int $v = 1; }
class ObjectHolder { public static ?StoredObject $o = null; }
class ChildHolder extends ObjectHolder {
    public static function update(): void {
        self::$o->v = 2;
        static::$o->v += 3;
        parent::$o->v += 4;
        echo self::$o->v, "|", static::$o->v, "|", parent::$o->v;
    }
}
ObjectHolder::$o = new StoredObject();
ChildHolder::update();
"#);
    assert_eq!(out, "9|9|9");
}

/// A static receiver fetch is delayed until after an RHS that replaces its slot, as in PHP.
#[test]
fn test_static_property_object_receiver_survives_rhs_replacement() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ReviewReceiverObject { public int $v = 1; }
class ReviewReceiverHolder { public static ?ReviewReceiverObject $o = null; }
function replaceReviewReceiver(): int {
    ReviewReceiverHolder::$o = new ReviewReceiverObject();
    ReviewReceiverHolder::$o->v = 7;
    return 9;
}
$original = new ReviewReceiverObject();
ReviewReceiverHolder::$o = $original;
ReviewReceiverHolder::$o->v = replaceReviewReceiver();
echo $original->v, "|", ReviewReceiverHolder::$o->v;
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "1|9", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An instance-array property reached through a static object supports indexed and compound writes.
#[test]
fn test_static_property_object_receiver_indexed_writes() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ReviewArrayObject { public array $items = [1, 2]; }
class ReviewArrayHolder { public static ReviewArrayObject $o; }
ReviewArrayHolder::$o = new ReviewArrayObject();
ReviewArrayHolder::$o->items[0] = 9;
ReviewArrayHolder::$o->items[1] += 3;
ReviewArrayHolder::$o->items[] = 6;
echo json_encode(ReviewArrayHolder::$o->items);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[9,5,6]", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Statement-position prefix operators can traverse named, lexical and late-static object receivers.
#[test]
fn test_static_property_object_receiver_prefix_statements() {
    let out = compile_and_run(r#"<?php
class ReviewPrefixObject { public int $v = 1; }
class ReviewPrefixHolder { public static ?ReviewPrefixObject $o = null; }
class ReviewPrefixChild extends ReviewPrefixHolder {
    public static function update(): void {
        ++self::$o->v;
        ++static::$o->v;
        --parent::$o->v;
    }
}
ReviewPrefixHolder::$o = new ReviewPrefixObject();
++ReviewPrefixHolder::$o->v;
ReviewPrefixChild::update();
echo ReviewPrefixHolder::$o->v;
"#);
    assert_eq!(out, "3");
}

/// Shutdown frees inherited static strings, containers, objects, and captured callbacks exactly once.
#[test]
fn test_class_static_properties_release_last_owners_at_shutdown() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ShutdownStaticPayload { public function __destruct() { echo "D"; } }
class ShutdownStaticOwner {
    public static string $text = "";
    public static string $uninitialized;
    public static mixed $list = null;
    public static mixed $map = null;
    public static mixed $object = null;
    public static mixed $callback = null;
}
class ShutdownStaticChild extends ShutdownStaticOwner {}
ShutdownStaticChild::$text = str_repeat("s", 32);
ShutdownStaticChild::$list = [str_repeat("l", 32)];
ShutdownStaticChild::$map = ["key" => str_repeat("m", 32)];
ShutdownStaticChild::$object = new ShutdownStaticPayload();
$capture = str_repeat("c", 32);
ShutdownStaticChild::$callback = static function () use ($capture): void { echo $capture; };
unset($capture);
echo isset(ShutdownStaticChild::$uninitialized) ? "bad" : "ready";
"#);
    assert!(out.success, "stdout: {} stderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "readyD", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Checked increments of a typed static integer retire every intermediate Mixed cell.
#[test]
fn test_static_integer_increment_releases_checked_boxes() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class StaticIncrementOwner {
    public static int $count = 0;
    public static function bump(): void { self::$count++; }
}
for ($i = 0; $i < 20; $i = (int)($i + 1)) { StaticIncrementOwner::bump(); }
echo StaticIncrementOwner::$count;
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "20", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Borrowed boxed scalar conversions neither leak a retain nor consume the caller's source.
#[test]
fn test_static_scalar_stores_release_only_owned_source_boxes() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class StaticScalarOwner {
    public static int $integer = 0;
    public static bool $flag = false;
    public static float $fraction = 0.0;
    public static string $text = "";
}
function storeStaticScalars(mixed $value): void {
    StaticScalarOwner::$integer = $value;
    StaticScalarOwner::$flag = $value;
    StaticScalarOwner::$fraction = $value;
    StaticScalarOwner::$text = $value;
    echo StaticScalarOwner::$integer, ":", StaticScalarOwner::$flag ? "1" : "0",
        ":", StaticScalarOwner::$fraction, ":", StaticScalarOwner::$text, ":", $value, "|";
}
storeStaticScalars($argc);
storeStaticScalars(3);
StaticScalarOwner::$text = "";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "1:1:1:1:1|3:1:3:3:3|", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Persisting boxed string payloads creates exactly one static owner and leaves the source usable.
#[test]
fn test_static_string_stores_persist_boxed_payload_once() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class StaticStringOwner { public static string $text = ""; }
function storeStaticString(mixed $value): void {
    StaticStringOwner::$text = $value;
    echo strlen(StaticStringOwner::$text), ":", $value, "|";
}
$text = str_repeat("x", 24);
for ($i = 0; $i < 4; $i = (int)($i + 1)) { storeStaticString($text); }
unset($text);
echo strlen(StaticStringOwner::$text);
StaticStringOwner::$text = "";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, format!("{}24", "24:xxxxxxxxxxxxxxxxxxxxxxxx|".repeat(4)), "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies a declared static object property releases the Mixed box it was handed ownership of.
///
/// A runtime-shaped write to a static object slot unboxes the payload and retains the OBJECT on
/// its own, so the cell EIR expects this consumer to adopt keeps no owner afterwards. Without that
/// release the slot leaked one boxed cell and one payload reference per accepted write, which is
/// why the loop repeats the write instead of storing once.
///
/// The write goes through `ReflectionProperty::setValue()` because a direct `Class::$prop = <mixed>`
/// assignment into a declared OBJECT static property is refused by the type checker: Mixed is only
/// statically compatible with the scalar targets that have boxed cast funnels. Reflection is the
/// PHP-visible route that reaches this lowering with a boxed source, and the reflector is built
/// inline at each write because a static-property `setValue()` requires an inline known slot.
///
/// That route is also why the run cannot assert `HEAP DEBUG: leak summary: clean`: the inline
/// reflectors leave Reflection allocations of their own live at exit, unrelated to the store under
/// test, which would swamp the one-cell-per-write signal. The emitted store sequence carries the
/// evidence instead. Only this lowering emits a `prop_store_mixed_value_done` label, and no other
/// write in the fixture reaches it, so each occurrence marks one static Mixed-to-object store and
/// the needles around it are local to the changed code: `__rt_mixed_unbox` feeding the store just
/// above the label, the independent object `__rt_incref` right at it, then `__rt_decref_mixed`
/// retiring the adopted cell. Deleting the release deletes that last call and fails the test.
#[test]
fn test_static_object_property_releases_adopted_mixed_box() {
    let (out, assembly) = compile_and_run_with_heap_debug_and_asm(r#"<?php
class StaticAnimal {
    public string $name = "animal";
}
class StaticDog extends StaticAnimal {
    public string $name = "dog";
}
class StaticPen {
    public static StaticAnimal $pet;
}

function pickStaticPet(mixed $value): mixed { return $value; }

for ($i = 0; $i < 40; $i++) {
    (new ReflectionProperty(StaticPen::class, "pet"))->setValue(null, pickStaticPet(new StaticAnimal()));
    (new ReflectionProperty(StaticPen::class, "pet"))->setValue(null, pickStaticPet(new StaticDog()));
}
echo StaticPen::$pet->name, "|", $i;
"#);
    assert!(out.success, "stdout: {} stderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "dog|40", "{}", out.stderr);

    let lines: Vec<&str> = assembly.lines().collect();
    // The label also closes INSTANCE property stores (`ReflectionProperty::setValue`'s dynamic
    // property write, which borrows the box its caller releases); only the stores that land in a
    // `_static_prop_` symbol are the ones this test pins.
    let stores: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(index, line)| {
            line.contains("prop_store_mixed_value_done")
                && line.trim_end().ends_with(':')
                && lines[*index + 1..(*index + 25).min(lines.len())]
                    .iter()
                    .any(|line| line.contains("_static_prop_"))
        })
        .map(|(index, _)| index)
        .collect();
    assert!(
        stores.len() >= 2,
        "expected one Mixed-to-object static store per write, found {}\n{assembly}",
        stores.len()
    );
    for store in stores {
        assert!(
            lines[store.saturating_sub(16)..store]
                .iter()
                .any(|line| line.contains("__rt_mixed_unbox")),
            "static object store at line {store} is not fed by a Mixed unbox\n{assembly}"
        );
        let tail = &lines[store + 1..(store + 25).min(lines.len())];
        let retain = tail
            .iter()
            .position(|line| line.contains("__rt_incref"))
            .unwrap_or_else(|| {
                panic!("static object store at line {store} never retains the object\n{assembly}")
            });
        let release = tail
            .iter()
            .position(|line| line.contains("__rt_decref_mixed"))
            .unwrap_or_else(|| {
                panic!("static object store at line {store} never releases the adopted Mixed box\n{assembly}")
            });
        assert!(
            retain < release,
            "static object store at line {store} releases the adopted Mixed box before retaining the object\n{assembly}"
        );
    }
}

/// Tests calling a class static method with a string parameter and concatenating the result.
#[test]
fn test_class_static_method_string_param() {
    let out = compile_and_run(
        r#"<?php
class Utils {
    public static function greet($name) { return "Hello " . $name; }
}
echo Utils::greet("World");
"#,
    );
    assert_eq!(out, "Hello World");
}

/// Verifies runtime static-property names select the correct declared read slot.
#[test]
fn test_dynamic_static_property_read_named_receiver() {
    let out = compile_and_run(
        r#"<?php
class DynamicStaticReadConfig {
    public static int $retries = 5;
    public static string $name = "prod";
}
$key = 'retries';
echo DynamicStaticReadConfig::${$key};
echo "|";
$key = 'name';
echo DynamicStaticReadConfig::${$key};
"#,
    );
    assert_eq!(out, "5|prod");
}

/// Verifies direct writes dispatch to the runtime-selected static-property slot.
#[test]
fn test_dynamic_static_property_write() {
    let out = compile_and_run(
        r#"<?php
class DynamicStaticWriteConfig {
    public static int $x = 0;
    public static int $y = 0;
}
$name = 'x';
DynamicStaticWriteConfig::${$name} = 5;
$name = 'y';
DynamicStaticWriteConfig::${$name} = 9;
echo DynamicStaticWriteConfig::$x;
echo "|";
echo DynamicStaticWriteConfig::$y;
"#,
    );
    assert_eq!(out, "5|9");
}

/// Verifies indexed writes mutate and persist the runtime-selected static array.
#[test]
fn test_dynamic_static_property_array_element_write() {
    let out = compile_and_run(
        r#"<?php
class DynamicStaticArrayStore {
    public static array $cache = [];
    public static array $other = [];
}
$name = 'cache';
DynamicStaticArrayStore::${$name}[0] = 'v';
DynamicStaticArrayStore::${$name}[1] = 'x';
$name = 'other';
DynamicStaticArrayStore::${$name}[0] = 'w';
echo DynamicStaticArrayStore::$cache[0];
echo DynamicStaticArrayStore::$cache[1];
echo "|";
echo DynamicStaticArrayStore::$other[0];
"#,
    );
    assert_eq!(out, "vx|w");
}

/// Tests calling a class static method that returns a new instance via `new`, then
/// invoking an instance method on the returned object.
#[test]
fn test_class_static_and_instance() {
    let out = compile_and_run(
        r#"<?php
class Counter {
    public $n;
    public function __construct($n) { $this->n = $n; }
    public function next() { return $this->n + 1; }
    public static function make($n) { return new Counter($n); }
}
$c = Counter::make(4);
echo $c->next();
"#,
    );
    assert_eq!(out, "5");
}

// === Nested array access tests ===

/// Tests static property read of an `int` typed static, followed by a write, then another read.
#[test]
fn test_static_property_read_write() {
    let out = compile_and_run(
        r#"<?php
class Counter {
    public static int $count = 1;
}
echo Counter::$count;
Counter::$count = 5;
echo Counter::$count;
"#,
    );
    assert_eq!(out, "15");
}

/// Tests `self::$prop` access and mutation of an `int` typed static within a static method.
/// Verifies that `self::` resolves to the declaring class, not the called class.
#[test]
fn test_static_property_self_access_in_static_method() {
    let out = compile_and_run(
        r#"<?php
class Counter {
    public static int $count = 1;
    public static function bump() {
        self::$count = self::$count + 1;
        return self::$count;
    }
}
echo Counter::bump();
echo Counter::bump();
"#,
    );
    assert_eq!(out, "23");
}

/// Tests `parent::$prop` access to a `protected` static property from a child class.
#[test]
fn test_static_property_parent_access_in_static_method() {
    let out = compile_and_run(
        r#"<?php
class Base {
    protected static int $seed = 4;
}
class Child extends Base {
    public static function read() {
        return parent::$seed;
    }
}
echo Child::read();
"#,
    );
    assert_eq!(out, "4");
}

/// Tests that a non-redeclared static property has a single shared slot across inheritance
/// when accessed via `static::$prop` from a parent class method.
#[test]
fn test_static_property_inherited_storage_is_shared() {
    let out = compile_and_run(
        r#"<?php
class Base {
    public static int $count = 2;
    public static function set($value) {
        static::$count = $value;
    }
}
class Child extends Base {}
Child::set(9);
echo Base::$count;
echo Child::$count;
"#,
    );
    assert_eq!(out, "99");
}

/// Tests that a redeclared static property creates a separate storage slot per class,
/// and that `static::$prop` and `$obj::$prop` both dispatch to the late-bound class's slot.
#[test]
fn test_static_property_redeclaration_uses_child_storage() {
    let out = compile_and_run(
        r#"<?php
class Base {
    public static int $count = 1;
    public static function get() {
        return static::$count;
    }
    public static function set($value) {
        static::$count = $value;
    }
}
class Child extends Base {
    public static int $count = 2;
}
echo Base::get() . ":" . Child::get() . ":";
Child::set(9);
echo Base::$count . ":" . Child::$count;
"#,
    );
    assert_eq!(out, "1:2:1:9");
}

/// Tests appending to and updating a static `array` property directly via `$Class::$prop[idx]`.
#[test]
fn test_static_property_direct_array_writes() {
    let out = compile_and_run(
        r#"<?php
class Registry {
    public static array $items = [];
}
Registry::$items[] = 4;
Registry::$items[] = 5;
Registry::$items[1] = 8;
echo Registry::$items[0] . ":" . Registry::$items[1];
"#,
    );
    assert_eq!(out, "4:8");
}

/// Verifies that assigning `[]` to an associative static property preserves hash storage.
#[test]
fn test_empty_array_resets_associative_static_property() {
    let out = compile_and_run(
        r#"<?php
class Registry {
    public static array $items = ['seed' => 1];

    public static function reset(): void {
        self::$items = [];
    }
}
Registry::reset();
Registry::$items['next'] = 2;
echo count(Registry::$items), ':', Registry::$items['next'];
"#,
    );
    assert_eq!(out, "1:2");
}

/// Verifies that a boxed gradual array is copied into associative static-property storage.
#[test]
fn test_mixed_array_replaces_associative_static_property() {
    let out = compile_and_run(
        r#"<?php
function boxed(mixed $value): mixed { return $value; }
class Registry {
    public static array $items = ['seed' => 1];

    public static function replace(mixed $items): void {
        self::$items = $items;
    }
}
Registry::replace(boxed(['next' => 2]));
echo count(Registry::$items), ':', Registry::$items['next'];
"#,
    );
    assert_eq!(out, "1:2");
}

/// Tests that a `Mixed` value assigned to an UNTYPED static property widens its slot.
///
/// The sibling test above covers the DECLARED `array` case. This is the untyped one, and it is a
/// different code path: the initializer alone typed the slot `array<string>`, and the store of a
/// value the checker only knows as `Mixed` used to be refused outright
/// (`store_static_property assigning PHP type Mixed to ... with PHP type Array(Str)`).
#[test]
fn test_mixed_value_widens_untyped_list_static_property() {
    let out = compile_and_run(
        r#"<?php
function boxed(mixed $value): mixed { return $value; }
class Encodings {
    private static $list = ['ASCII', 'UTF-8'];

    public static function set(mixed $value): void {
        self::$list = $value;
    }

    public static function get() {
        return self::$list;
    }
}
echo implode('|', Encodings::get());
Encodings::set(boxed(['A', 'B']));
echo ',', implode('|', Encodings::get());
"#,
    );
    assert_eq!(out, "ASCII|UTF-8,A|B");
}

/// Tests that widening an untyped array-initialized static property does not impose array-ness.
///
/// This is what decided the widening target. An untyped property has no `array` contract, so PHP
/// accepts a scalar in a slot whose initializer was a list; resolving to a hash the way the
/// DECLARED path does would raise a `TypeError` PHP never raises. `Mixed` keeps both observable.
///
/// The getter declares `: mixed` so the assertion does not ride on an unrelated, pre-existing
/// refusal: `count()` on the result of an UNTYPED getter that returns a static property is
/// rejected by the checker whether or not the property was ever widened.
#[test]
fn test_untyped_array_static_property_still_accepts_a_scalar() {
    let out = compile_and_run(
        r#"<?php
function boxed(mixed $value): mixed { return $value; }
class Slot {
    private static $held = ['a' => 1, 'b' => 2];

    public static function set(mixed $value): void {
        self::$held = $value;
    }

    public static function get(): mixed {
        return self::$held;
    }
}
echo count(Slot::get());
Slot::set(boxed(42));
echo ',', Slot::get();
Slot::set(boxed(['c' => 3]));
echo ',', count(Slot::get());
"#,
    );
    assert_eq!(out, "2,42,1");
}

/// Tests `+=` and `*=` compound assignment on an `int` typed static property.
#[test]
fn test_static_property_compound_assign() {
    let out = compile_and_run(
        r#"<?php
class Counter {
    public static int $count = 4;
}
Counter::$count += 6;
Counter::$count *= 2;
echo Counter::$count;
"#,
    );
    assert_eq!(out, "20");
}

/// Tests `+=` and `-=` compound assignment on individual elements of a static `array` property.
#[test]
fn test_static_property_array_compound_assign() {
    let out = compile_and_run(
        r#"<?php
class Registry {
    public static $items = [3, 5, 7];
}
Registry::$items[0] += 9;
Registry::$items[2] -= 4;
echo Registry::$items[0] . ":" . Registry::$items[2];
"#,
    );
    assert_eq!(out, "12:3");
}

/// Verifies an untyped static property widened to `mixed` can retain its literal array default
/// and later accept another array through a dynamically typed parameter.
#[test]
fn test_mixed_static_property_materializes_literal_array_default() {
    let out = compile_and_run(
        r#"<?php
class EncodingRegistry {
    private static mixed $encodingList = ['ASCII', 'UTF-8'];

    public static function replace($encodingList) {
        self::$encodingList = $encodingList;
    }

    public static function dump() {
        echo implode(',', self::$encodingList);
    }
}

EncodingRegistry::dump();
EncodingRegistry::replace(['ISO-8859-1']);
echo ':';
EncodingRegistry::dump();
"#,
    );
    assert_eq!(out, "ASCII,UTF-8:ISO-8859-1");
}

/// Verifies Mixed values are checked and widened before entering declared static array storage.
#[test]
fn test_mixed_array_values_replace_declared_static_properties() {
    let out = compile_and_run(
        r#"<?php
class RuntimeStaticArrayHolder {
    public static array $generic = [];
    public static array $associative = ['seed' => 0];

    public static function replaceGeneric(mixed $value): void {
        self::$generic = $value;
    }

    public static function replaceAssociative(mixed $value): void {
        self::$associative = $value;
    }
}

RuntimeStaticArrayHolder::replaceGeneric([1, 'two']);
RuntimeStaticArrayHolder::replaceAssociative(['name' => 'value', 'count' => 2]);
echo RuntimeStaticArrayHolder::$generic[0], ':', RuntimeStaticArrayHolder::$generic[1], '|';
echo RuntimeStaticArrayHolder::$associative['name'], ':', RuntimeStaticArrayHolder::$associative['count'];
"#,
    );
    assert_eq!(out, "1:two|value:2");
}

/// Tests that the index expression in `Registry::$items[idx()] += 6` is evaluated exactly once.
/// The side-effect function `idx()` echoes "i" and the result proves no double-evaluation.
#[test]
fn test_static_property_array_compound_assign_evaluates_index_once() {
    let out = compile_and_run(
        r#"<?php
class Registry {
    public static $items = [3, 5, 7];
}

function idx() {
    echo "i";
    return 1;
}

Registry::$items[idx()] += 6;
echo ":" . Registry::$items[1];
"#,
    );
    assert_eq!(out, "i:11");
}

/// Tests that `static::$items[]` and `static::$items[0]` in a parent method write to the
/// late-bound class's redeclared static array, not the parent's, when called on a child.
#[test]
fn test_static_property_redeclared_array_writes_are_late_bound() {
    let out = compile_and_run(
        r#"<?php
class BaseBag {
    public static array $items = [];
    public static function add($value) {
        static::$items[] = $value;
    }
    public static function replaceFirst($value) {
        static::$items[0] = $value;
    }
    public static function first() {
        return static::$items[0];
    }
}
class ChildBag extends BaseBag {
    public static array $items = [];
}
BaseBag::add(1);
ChildBag::add(2);
ChildBag::replaceFirst(7);
echo BaseBag::first() . ":" . ChildBag::first();
"#,
    );
    assert_eq!(out, "1:7");
}

/// Tests that `static::$count` inside a parent static method causes a fatal error when
/// the calling class has a private redeclaration of the same static property.
#[test]
fn test_static_property_late_bound_private_redeclaration_read_is_fatal() {
    let err = compile_and_run_expect_failure(
        r#"<?php
class Base {
    private static int $count = 1;
    public static function read() {
        echo static::$count;
    }
}
class Child extends Base {
    private static int $count = 2;
}
Child::read();
"#,
    );
    assert!(
        err.contains("Cannot access private static property"),
        "{err}"
    );
}

/// Tests that `static::$count` inside a parent static method causes a fatal error when
/// the calling class has a private redeclaration and the property is being written.
#[test]
fn test_static_property_late_bound_private_redeclaration_write_is_fatal() {
    let err = compile_and_run_expect_failure(
        r#"<?php
class Base {
    private static int $count = 1;
    public static function write() {
        static::$count = 3;
    }
}
class Child extends Base {
    private static int $count = 2;
}
Child::write();
"#,
    );
    assert!(
        err.contains("Cannot access private static property"),
        "{err}"
    );
}

/// Tests typed `string` static property read and write.
#[test]
fn test_static_string_property_assignment() {
    let out = compile_and_run(
        r#"<?php
class Labels {
    public static string $name = "a";
}
echo Labels::$name;
Labels::$name = "bc";
echo Labels::$name;
"#,
    );
    assert_eq!(out, "abc");
}

/// Tests post-increment `A::$x++` on a static property (regression for #372).
#[test]
fn test_static_property_post_increment() {
    let out = compile_and_run(
        r#"<?php
class A { public static $x = 0; }
A::$x++;
echo A::$x;
"#,
    );
    assert_eq!(out, "1");
}

/// Tests pre-increment `++A::$x` on a static property (regression for #372).
#[test]
fn test_static_property_pre_increment() {
    let out = compile_and_run(
        r#"<?php
class A { public static $x = 0; }
++A::$x;
echo A::$x;
"#,
    );
    assert_eq!(out, "1");
}

/// Tests that a static-property pre-increment yields its updated value inside an expression.
#[test]
fn test_static_property_pre_increment_expression_value() {
    let out = compile_and_run(
        r#"<?php
class A { public static $x = 99; }
if (100 < ++A::$x) { echo 'too-high'; } else { echo A::$x; }
"#,
    );
    assert_eq!(out, "100");
}

/// Tests post-decrement and pre-decrement `--A::$x` / `A::$x--` on a static property.
#[test]
fn test_static_property_decrement() {
    let out = compile_and_run(
        r#"<?php
class A { public static $x = 5; }
A::$x--;
echo A::$x;
echo "\n";
--A::$x;
echo A::$x;
"#,
    );
    assert_eq!(out, "4\n3");
}

/// Tests `self::$x++` and `++self::$x` inside a static method.
#[test]
fn test_static_property_self_increment_in_method() {
    let out = compile_and_run(
        r#"<?php
class A {
    public static $x = 0;
    public static function inc(): void {
        self::$x++;
        ++self::$x;
    }
}
A::inc();
echo A::$x;
"#,
    );
    assert_eq!(out, "2");
}

/// Tests `static::$x++` and `++static::$x` inside a static method use late-static storage.
#[test]
fn test_static_property_static_increment_in_method() {
    let out = compile_and_run(
        r#"<?php
class A {
    public static $x = 0;
    public static function inc(): void {
        static::$x++;
        ++static::$x;
    }
}
A::inc();
echo A::$x;
"#,
    );
    assert_eq!(out, "2");
}

/// Tests `parent::$x++` and `++parent::$x` inside a child static method.
#[test]
fn test_static_property_parent_increment_in_method() {
    let out = compile_and_run(
        r#"<?php
class A { public static $x = 0; }
class B extends A {
    public static function inc(): void {
        parent::$x++;
        ++parent::$x;
    }
}
B::inc();
echo A::$x;
"#,
    );
    assert_eq!(out, "2");
}

/// Regression: storing a *borrowed* object (an interface-typed parameter) into a
/// `static` class property, then reading it back in a different scope and
/// dispatching methods on it must work. The store consumes (moves) its operand,
/// so a borrowed value must be acquired first; without the acquire the property
/// dangled once the caller released the borrow, and the later dispatch crashed
/// with a fatal "Call to a member function ... on null". Also exercises multiple
/// method calls plus a cross-interface `instanceof` downcast to confirm the
/// class tag survives every load (not just the first).
#[test]
fn test_static_property_holds_borrowed_object_for_later_dispatch() {
    let out = compile_and_run(
        r#"<?php
interface Store { public function get(): string; }
interface Named { public function name(): string; }
class Holder { public static ?Store $s = null; }
class Impl implements Store, Named {
    public function get(): string { return "V"; }
    public function name(): string { return "N"; }
}
function register(?Store $x): void { Holder::$s = $x; }
register(new Impl());
$o = Holder::$s;
if ($o !== null) {
    echo $o->get();
    echo $o->get();
    if ($o instanceof Named) { echo $o->name(); }
    echo $o->get();
}
"#,
    );
    assert_eq!(out, "VVNV");
}

/// Mixed static appends preserve arrays, copies and ArrayAccess callbacks without XML enabled.
#[test]
fn test_mixed_static_property_append_array_and_object() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class MixedStaticAppend { public static mixed $items = []; }
class MixedStaticAppendAccess implements ArrayAccess {
    public array $items = [];
    public function offsetSet(mixed $key, mixed $value): void { $this->items[] = $value; }
    public function offsetGet(mixed $key): mixed { return null; }
    public function offsetExists(mixed $key): bool { return false; }
    public function offsetUnset(mixed $key): void {}
}
$copy = MixedStaticAppend::$items;
MixedStaticAppend::$items[] = str_repeat('a', 4);
echo count($copy), ':', implode(',', MixedStaticAppend::$items), '|';
$object = new MixedStaticAppendAccess();
MixedStaticAppend::$items = $object;
MixedStaticAppend::$items[] = str_repeat('b', 4);
echo implode(',', $object->items);
MixedStaticAppend::$items = null;
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "0:aaaa|bbbb");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Boxed static appends pass null to ArrayAccess and retire arguments after a callback throws.
#[test]
fn test_mixed_static_append_null_offset_and_throw_owners() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ThrowingStaticAppend implements ArrayAccess {
    public function offsetSet(mixed $offset, mixed $value): void {
        echo $offset === null ? 'append|' : 'wrong|';
        throw new RuntimeException('caught');
    }
    public function offsetExists(mixed $offset): bool { return false; }
    public function offsetGet(mixed $offset): mixed { return null; }
    public function offsetUnset(mixed $offset): void {}
}
class StaticAppendTarget { public static mixed $value = null; }
StaticAppendTarget::$value = new ThrowingStaticAppend();
try { StaticAppendTarget::$value[] = str_repeat('x', 40); }
catch (RuntimeException $error) { echo $error->getMessage(), '|'; }
StaticAppendTarget::$value = new SplDoublyLinkedList();
StaticAppendTarget::$value[] = 'list';
echo StaticAppendTarget::$value[0];
StaticAppendTarget::$value = null;
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "append|caught|list");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A static-property element write whose value reassigns the property lands in the array the
/// property holds afterwards, like the instance form (#1950).
#[test]
fn test_static_property_element_write_after_value_reassigns_it() {
    let out = compile_and_run(
        r#"<?php
class C { public static $m = ["a" => "x"]; }
function f(): string {
    C::$m["k"] = (C::$m = ["y" => "z"]) ? "p" : "q";
    return json_encode(C::$m);
}
echo f(), "\n";
"#,
    );
    assert_eq!(out, "{\"y\":\"z\",\"k\":\"p\"}\n");
}

/// Verifies an untyped static property can own, replace, reload, and invoke callable values.
#[test]
fn test_static_property_replaces_and_invokes_callable_values() {
    let out = compile_and_run(
        r#"<?php
class CallableHolder { public static $callback; }

CallableHolder::$callback = static fn(int $value): int => $value + 1;
$first = CallableHolder::$callback;
echo $first(40), "|";

CallableHolder::$callback = static fn(int $value): int => $value * 2;
$second = CallableHolder::$callback;
echo $second(21);
"#,
    );
    assert_eq!(out, "41|42");
}

/// Verifies `self::$closure ??= self::method(...)` reaches a `\Closure`-typed static property.
///
/// `??=` reads the property and evaluates the default in two branches that have to meet at one
/// value, so BOTH sides are boxed into a `Mixed` cell and that cell is what the assignment writes
/// back. The store had no way to put a boxed value into a descriptor slot and refused, which is
/// how `Symfony\Component\DependencyInjection\Container::get()` — written exactly this way —
/// stopped the whole compile. The instance-property form is the same store on the other property
/// path and is covered here too. Calling twice proves the descriptor SURVIVES the store: the
/// second call reads the property instead of re-creating it.
#[test]
fn test_coalescing_assign_of_a_first_class_callable_into_a_closure_typed_property() {
    let out = compile_and_run(
        r#"<?php
class Registry {
    private static \Closure $make;
    private \Closure $format;

    public function get(string $id): string {
        return (self::$make ??= self::make(...))($id);
    }

    public function formatted(string $id): string {
        $this->format ??= strtoupper(...);
        return ($this->format)($id);
    }

    private static function make(string $id): string {
        return "made:" . $id;
    }
}
$r = new Registry();
echo $r->get('x'), "\n";
echo $r->get('y'), "\n";
echo $r->formatted('ab'), "\n";
echo $r->formatted('cd'), "\n";
"#,
    );
    assert_eq!(out, "made:x\nmade:y\nAB\nCD\n");
}

/// Verifies an accessor that returns a static property hands the caller an owned reference.
///
/// Symfony's `Request::getTrustedProxies()` is `return self::$trustedProxies;` over an
/// `array`-defaulted private static, and `ValidateRequestListener::onKernelRequest` calls it as
/// `if ($request::getTrustedProxies())`. The caller releases a call result once it has consumed
/// it, so a returned borrow left the property pointing at reclaimed storage and the arena handed
/// the same address to the next allocation. Reading it inside the class (`(bool) self::$p`)
/// never reproduces it: nothing escapes, so nothing releases.
#[test]
fn test_returning_a_static_property_hands_the_caller_its_own_reference() {
    let out = compile_and_run(
        r#"<?php
final class Request {
    private static array $trustedProxies = [];

    public static function setTrustedProxies(array $proxies): void {
        self::$trustedProxies = $proxies;
    }

    public static function getTrustedProxies(): array {
        return self::$trustedProxies;
    }
}

final class ValidateRequestListener {
    public function onKernelRequest(Request $request): string {
        if ($request::getTrustedProxies()) {
            return 'trusted';
        }

        return 'none';
    }
}

$request = new Request();
$listener = new ValidateRequestListener();
echo $listener->onKernelRequest($request);
echo '|', count(Request::getTrustedProxies());
Request::setTrustedProxies(['10.0.0.1', '10.0.0.2']);
echo '|', $listener->onKernelRequest($request);
echo '|', count(Request::getTrustedProxies());
echo '|', implode(',', Request::getTrustedProxies());
echo '|', $listener->onKernelRequest($request);
"#,
    );
    assert_eq!(out, "none|0|trusted|2|10.0.0.1,10.0.0.2|trusted");
}

/// Verifies a static property keeps its own reference to a stored by-value array parameter.
///
/// The parameter is borrowed from the caller and rebinds to a copy-on-write shadow local, which
/// stays an owner and is released by the frame epilogue. Moving that reference into the property
/// instead of retaining left both believing they owned the one reference the shadow held, so the
/// epilogue took it back and the caller's own release then freed the array under the property.
#[test]
fn test_storing_a_borrowed_array_parameter_into_a_static_property_keeps_it_alive() {
    let out = compile_and_run(
        r#"<?php
final class R {
    private static array $p = [];

    public static function set(array $x): void {
        self::$p = $x;
    }

    public static function dump(): string {
        return implode(',', self::$p) . '#' . count(self::$p);
    }
}

echo R::dump();
R::set(['a', 'b']);
echo '|', R::dump();
R::set(['c']);
echo '|', R::dump();
"#,
    );
    assert_eq!(out, "#0|a,b#2|c#1");
}

/// Verifies a boxed NON-callable assigned to a `\Closure`-typed static property is a catchable
/// `TypeError`, exactly as in PHP — not a silently stored null.
#[test]
fn test_assigning_a_boxed_non_callable_to_a_closure_typed_property_throws() {
    let out = compile_and_run(
        r#"<?php
class C {
    private static \Closure $make;

    public function set(mixed $v): void {
        self::$make = $v;
    }
}
$c = new C();
try {
    $c->set(5);
    echo "no error\n";
} catch (\TypeError $e) {
    echo "TypeError caught\n";
}
"#,
    );
    assert_eq!(out, "TypeError caught\n");
}

/// `Class::$p[] = $v` appends at the next integer key once a keyed write made the slot a hash,
/// for untyped and `array`-typed static properties, and on a slot holding a boxed array.
#[test]
fn test_static_property_push_onto_keyed_and_boxed_arrays() {
    let out = compile_and_run(
        r#"<?php
class Reg {
    protected static $adapters = [];
    public static $names = [];
    public static array $typed = [];
    public static $boxed;
    public static function extend(Closure $callback, $name = null) {
        if (!is_null($name)) { static::$adapters[$name] = $callback; } else { static::$adapters[] = $callback; }
    }
    public static function run() {
        $out = [];
        foreach (static::$adapters as $k => $adapter) { $out[] = $k . '=' . $adapter(); }
        return implode(',', $out);
    }
    public static function add($k, string $v) {
        if ($k !== null) { self::$names[$k] = $v; } else { self::$names[] = $v; }
        self::$typed['x' . $v] = strlen($v);
        self::$typed[] = $v . '!';
    }
}
Reg::extend(fn () => 'a', 'first');
Reg::extend(fn () => 'b');
Reg::extend(fn () => 'c');
echo Reg::run(), "\n";
Reg::add('a', 'one');
Reg::add(null, 'two');
Reg::add(5, 'three');
Reg::add(null, 'four');
Reg::$boxed = $argc > 5 ? 'str' : [1];
Reg::$boxed[] = 2;
echo json_encode(Reg::$names), "\n", json_encode(Reg::$typed), "\n", json_encode(Reg::$boxed), "\n";
"#,
    );
    assert_eq!(
        out,
        "first=a,0=b,1=c\n{\"a\":\"one\",\"0\":\"two\",\"5\":\"three\",\"6\":\"four\"}\n{\"xone\":3,\"0\":\"one!\",\"xtwo\":3,\"1\":\"two!\",\"xthree\":5,\"2\":\"three!\",\"xfour\":4,\"3\":\"four!\"}\n[1,2]\n"
    );
}

/// An untyped static array property defaulted to a non-empty list and later reset to `[]` keeps
/// storage its default fits in.
///
/// The `[]` write carries no element evidence, yet it specialized the slot to `array<never>`, and
/// the `[1, 2]` default could then not be stored: the build failed with "static property
/// initializer ... with PHP type Void". A cache flushed by `static::$cache = []` is the shape.
///
/// Oracle: `php 8.5.10`.
#[test]
fn test_static_array_reset_to_empty_keeps_its_default() {
    let out = compile_and_run(
        r#"<?php
class Cache {
    protected static $entries = [1, 2];
    public static function flush() { static::$entries = []; }
    public static function dump() { return json_encode(static::$entries); }
}
echo Cache::dump(), "\n";
Cache::flush();
echo Cache::dump(), "\n";
"#,
    );
    assert_eq!(out, "[1,2]\n[]\n");
}

/// A default built with `+` over array constants is folded once, as php does when the class is
/// linked, including a constant the class only inherits from an interface. Symfony's
/// `CurlHttpClient::$emptyDefaults = self::OPTIONS_DEFAULTS + [...]` was refused before.
#[test]
fn test_array_union_default_over_an_interface_constant() {
    let out = compile_and_run(
        r#"<?php
interface Opts { const DEFAULTS = ['a' => null, 'b' => 1, '8' => 'x']; }
class C implements Opts {
    private static array $empty = self::DEFAULTS + ['b' => 2, 'c' => true, 8 => 'y'];
    public array $inst = [1, 2] + [5, 6, 7];
    public static function get(): array { return self::$empty; }
}
final class D implements Opts {
    public const DEFAULTS = Opts::DEFAULTS + ['d' => 4];
    private static array $empty = self::DEFAULTS + ['a' => 0, 'e' => 5];
    public static function get(): array { return self::$empty; }
}
echo json_encode(C::get()), "\n";
echo json_encode((new C)->inst), "\n";
echo json_encode(D::get()), "\n";
"#,
    );
    assert_eq!(
        out,
        "{\"a\":null,\"b\":1,\"8\":\"x\",\"c\":true}\n[1,2,7]\n{\"a\":null,\"b\":1,\"8\":\"x\",\"d\":4,\"e\":5}\n"
    );
}

/// A static `array` slot an append compound types as `array<mixed, mixed>` takes its own
/// reference on every store: codegen normalizes a hash value and retains it, and copies a list
/// into fresh hash storage. Lowering treated both as moves, so `Box::$items = []` leaked one hash
/// per assignment and a local source was retained twice. The expected output is php 8.5's own.
#[test]
fn test_static_hash_slot_reassignments_are_heap_clean() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Box { public static array $items = []; }
function mk(int $n): array { return ['k' . $n => $n]; }
@(Box::$items[] += 1);
Box::$items = [];
Box::$items = [];
$h = ['a' => 1, 'b' => [2]];
Box::$items = $h;
Box::$items = $h;
$h['c'] = 3;
echo json_encode(Box::$items), json_encode($h), "\n";
$l = [1, 2, 3];
Box::$items = $l;
$l[] = 4;
echo json_encode(Box::$items), json_encode($l), "\n";
for ($i = 0; $i < 5; $i++) { Box::$items = [$i, 'x' . $i]; }
echo json_encode(Box::$items), "\n";
for ($i = 0; $i < 5; $i++) { Box::$items = mk($i); }
echo json_encode(Box::$items), "\n";
unset($h, $l);
"#);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "{\"a\":1,\"b\":[2]}{\"a\":1,\"b\":[2],\"c\":3}\n[1,2,3][1,2,3,4]\n[4,\"x4\"]\n{\"k4\":4}\n"
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "static hash-slot stores leaked: {}",
        out.stderr
    );
}

/// Verifies a runtime-named static write of a borrowed parameter keeps its own reference.
#[test]
fn test_dynamic_static_property_write_acquires_borrowed_value() {
    let out = compile_and_run(
        r#"<?php
class DynStaticOwn { public static $a; public static $b; }
function put(string $n, $v) { DynStaticOwn::${$n} = $v; }
function mk() { return [1, 2, 3]; }
put('a', mk());
$junk = [str_repeat('x', 40), str_repeat('y', 40)];
echo count(DynStaticOwn::$a), "|", DynStaticOwn::$a[2];
"#,
    );
    assert_eq!(out, "3|3");
}

/// Verifies the value of a runtime-named element write settles before the container loads.
#[test]
fn test_dynamic_static_property_element_write_value_first() {
    let out = compile_and_run(
        r#"<?php
class DynStaticOrder { public static array $a = []; }
function grow() { for ($i = 0; $i < 50; $i++) { DynStaticOrder::$a[] = $i; } return 'v'; }
$n = 'a';
DynStaticOrder::${$n}[0] = grow();
echo count(DynStaticOrder::$a), "|", DynStaticOrder::$a[0];
"#,
    );
    assert_eq!(out, "50|v");
}

/// A string-key write on an untyped `[]` static property stores a hash, like the instance form,
/// for int, string and `int|null` values written from a method, a function and the top level.
/// The slot used to stay indexed, so `C::$ints['k'] = 6` printed `[6]` and an `int|null` value
/// failed in the backend (`array_set value PHP type TaggedScalar`).
#[test]
fn test_static_property_string_key_write_promotes_untyped_slot() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class C {
    public static $ints = [];
    public static $strs = [];
    public static $nul = [];
    public static function put(int $n): void { self::$ints['k'] = $n + 1; static::$strs['a'] = "x" . $n; }
}
function nul(?int $n): void { C::$nul['k'] = $n ?? null; }
C::put(5);
C::$ints['j'] = 7;
C::$strs['b'] = "y";
nul(3);
nul(null);
C::$nul['z'] = 4;
C::$ints['k'] += 10;
C::$strs['a'] .= "!";
C::$ints['m'] ??= 3;
echo json_encode(C::$ints), "\n", json_encode(C::$strs), "\n", json_encode(C::$nul), "\n";
foreach (C::$ints as $k => $v) { echo "$k=$v "; }
echo count(C::$strs), " ", C::$strs['b'], " ", isset(C::$ints['zz']) ? "y" : "n", "\n";
"#,
    );
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "{\"k\":16,\"j\":7,\"m\":3}\n{\"a\":\"x5!\",\"b\":\"y\"}\n{\"k\":null,\"z\":4}\nk=16 j=7 m=3 2 y n\n",
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A non-sequential literal key on an empty static array and a string key on a static property
/// with no default both store a hash, as PHP keeps the written key.
#[test]
fn test_static_property_keyed_write_on_empty_or_null_slot_keeps_key() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class C { public static $sparse = []; public static $bare; }
C::$sparse[5] = 1;
C::$bare['q'] = 9;
echo json_encode(C::$sparse), json_encode(C::$bare), "\n";
"#,
    );
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "{\"5\":1}{\"q\":9}\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An `int|string` key written through an instance and a static property inside a function
/// keeps every key: the union key is the boxed key the hash store converts, and its refusal
/// used to be dropped with the stale initial errors so the write lost the string keys.
#[test]
fn test_property_write_with_int_string_union_key_keeps_keys() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class O { public $m = []; }
class C { public static $m = []; }
function keyed(O $o, int|string $k, int $v): void { $o->m[$k] = $v; C::$m[$k] = $v * 10; }
$o = new O;
keyed($o, 'a', 1);
keyed($o, 2, 2);
keyed($o, '7', 3);
echo json_encode($o->m), json_encode(C::$m), "\n";
"#,
    );
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "{\"a\":1,\"2\":2,\"7\":3}{\"a\":10,\"2\":20,\"7\":30}\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `?int` and `?bool` keys written through an untyped static and instance property inside a
/// function promote the slot to hash storage and convert the key like PHP: null becomes `""`
/// and `true` becomes `1`, instead of a refusal or an indexed write that coerced null to `0`.
#[test]
fn test_property_write_with_nullable_scalar_key_promotes_to_hash() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class C { public static $map = []; }
class O { public $m = []; }
function put(?int $k, ?bool $b): void {
    C::$map[$k] = 1;
    C::$map[$b] = 2;
    $o = new O;
    $o->m[$k] = 3;
    echo json_encode(C::$map), json_encode($o->m), "\n";
}
put(null, true);
"#,
    );
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "{\"\":1,\"1\":2}{\"\":3}\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
