//! Purpose:
//! Integration tests for `static` locals, whose storage every later call re-enters holding what
//! the previous call stored (issues #562, #2147, #2761 and #2780).
//!
//! Called from:
//! - `cargo test` through Rust's test harness (`codegen_tests_core`).
//!
//! Key details:
//! - Every expected output was produced by `php` for the same fixture.
//! - The heap-debug fixture stays on its own, because a bundle cannot assert heap statistics.

use std::fs;

use crate::support::*;

/// Static locals keep every value the body stores across calls: `null` initializers that later
/// hold a scalar, string, array or object, scalars and arrays reset to `null`, caches keyed by
/// string or integer, associative literals whose values widen, and types that change per call.
#[test]
fn test_static_local_reentry_storage_bundle() {
    let cases = [
        BundleCase {
            name: "static_array_reset_to_null",
            source: r#"<?php
function reentry_array_reset(bool $reset) {
    static $c = [];
    if ($reset) { $c = null; return; }
    $c[] = 1;
    echo count($c), "\n";
}
reentry_array_reset(false); reentry_array_reset(false); reentry_array_reset(true); reentry_array_reset(false);
function reentry_list_reset() { static $c = [1]; var_dump($c); $c = null; }
reentry_list_reset(); reentry_list_reset();"#,
            expected: r#"1
2
1
array(1) {
  [0]=>
  int(1)
}
NULL
"#,
        },
        BundleCase {
            name: "static_assoc_value_widens",
            source: r#"<?php
function reentry_assoc(int $v): string {
    static $m = ["a" => "x"];
    $m["k"] = $v;
    return json_encode($m) . "|" . gettype($m["k"]);
}
echo reentry_assoc(5), "\n", reentry_assoc(7), "\n";"#,
            expected: r#"{"a":"x","k":5}|integer
{"a":"x","k":7}|integer
"#,
        },
        BundleCase {
            name: "static_controls_keep_behavior",
            source: r#"<?php
function reentry_int_counter() { static $n = 0; $n++; return $n; }
reentry_int_counter(); reentry_int_counter(); echo reentry_int_counter(), "\n";
function reentry_never_assigned() { static $x = null; var_dump($x); }
reentry_never_assigned(); reentry_never_assigned();
function reentry_float_sum(float $x) { static $t = 0; $t = $t + $x; return $t; }
reentry_float_sum(1.5); var_dump(reentry_float_sum(1.5));"#,
            expected: r#"3
NULL
NULL
float(3)
"#,
        },
        BundleCase {
            name: "static_in_closure",
            source: r#"<?php
$reentry_closure = function () { static $n = null; $n = ($n ?? 0) + 10; return $n; };
$reentry_closure();
echo $reentry_closure(), "\n";"#,
            expected: r#"20
"#,
        },
        BundleCase {
            name: "static_memo_cache_string_and_int_keys",
            source: r#"<?php
function reentry_cached($k) {
    static $memo = [];
    if (!isset($memo[$k])) { $memo[$k] = strlen($k); }
    return $memo[$k];
}
var_dump(reentry_cached("abc"), reentry_cached("abc"), reentry_cached("de"));
function reentry_cached_int($k) {
    static $memo = [];
    if (!isset($memo[$k])) { $memo[$k] = $k * 10; }
    return $memo[$k];
}
var_dump(reentry_cached_int(3), reentry_cached_int(3));
function reentry_cached_typed(string $k): string {
    static $memo = [];
    if (!array_key_exists($k, $memo)) { $memo[$k] = strtoupper($k); }
    return $memo[$k];
}
echo reentry_cached_typed("a"), reentry_cached_typed("a"), reentry_cached_typed("b"), "\n";"#,
            expected: r#"int(3)
int(3)
int(2)
int(30)
int(30)
AAB
"#,
        },
        BundleCase {
            name: "static_null_then_value_straight_line",
            source: r#"<?php
function reentry_probe() { static $x = null; var_dump($x); $x = 5; }
reentry_probe(); reentry_probe();"#,
            expected: r#"NULL
int(5)
"#,
        },
        BundleCase {
            name: "static_null_to_int_counter",
            source: r#"<?php
function reentry_counter() { static $n = null; if ($n === null) { $n = 0; } $n++; echo $n; }
reentry_counter(); reentry_counter(); reentry_counter(); echo "\n";"#,
            expected: r#"123
"#,
        },
        BundleCase {
            name: "static_null_to_object_singleton",
            source: r#"<?php
interface ReentryQueueInterface {}
class ReentryQueue implements ReentryQueueInterface {}
function reentry_queue(?ReentryQueueInterface $assign = null): ?ReentryQueueInterface {
    static $queue = null;
    if ($assign) { $queue = $assign; }
    return $queue;
}
var_dump(reentry_queue());
reentry_queue(new ReentryQueue());
echo get_class(reentry_queue()), "\n";"#,
            expected: r#"NULL
ReentryQueue
"#,
        },
        BundleCase {
            name: "static_null_to_string_and_array",
            source: r#"<?php
function reentry_to_string() { static $x = null; var_dump(isset($x), empty($x)); $x = "s"; }
reentry_to_string(); reentry_to_string();
function reentry_to_array() { static $x = null; var_dump($x); $x = [1, 2]; }
reentry_to_array(); reentry_to_array();"#,
            expected: r#"bool(false)
bool(true)
bool(true)
bool(false)
NULL
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
"#,
        },
        BundleCase {
            name: "static_scalar_reset_to_null",
            source: r#"<?php
function reentry_float_reset() { static $c = 1.5; var_dump($c); $c = null; }
reentry_float_reset(); reentry_float_reset();
function reentry_int_reset() { static $c = 1; var_dump($c); $c = null; }
reentry_int_reset(); reentry_int_reset();
function reentry_bool_reset() { static $c = true; var_dump($c); $c = null; }
reentry_bool_reset(); reentry_bool_reset();
function reentry_string_reset() { static $c = "x"; var_dump($c); $c = null; }
reentry_string_reset(); reentry_string_reset();
function reentry_nullable_store(?int $v) { static $c = 1; var_dump($c); $c = $v; }
reentry_nullable_store(null); reentry_nullable_store(5); reentry_nullable_store(7);"#,
            expected: r#"float(1.5)
NULL
int(1)
NULL
bool(true)
NULL
string(1) "x"
NULL
int(1)
NULL
int(5)
"#,
        },
        BundleCase {
            name: "static_type_changes_each_call",
            source: r#"<?php
function reentry_swap() { static $v = 1; var_dump($v); $v = "str"; }
reentry_swap(); reentry_swap(); reentry_swap();
function reentry_cycle() {
    static $v = 1;
    $v = $v === 1 ? [2] : (is_array($v) ? "s" . count($v) : null);
    var_dump($v);
}
reentry_cycle(); reentry_cycle(); reentry_cycle(); reentry_cycle();"#,
            expected: r#"int(1)
string(3) "str"
string(3) "str"
array(1) {
  [0]=>
  int(2)
}
string(2) "s1"
NULL
NULL
"#,
        },
        BundleCase {
            name: "static_int_counter_arithmetic_and_mixed_stores",
            source: r#"<?php
function reentry_mixed_into_int(array $a) { static $n = 0; var_dump($n); $n = $a[0]; }
reentry_mixed_into_int(["x"]); reentry_mixed_into_int([2.5]); reentry_mixed_into_int([null]);
function reentry_overflowing_counter() { static $n = PHP_INT_MAX - 1; $n = $n + 1; return $n; }
reentry_overflowing_counter(); var_dump(reentry_overflowing_counter());
function reentry_checked_counter() { static $n = 0; $n = $n + 1; return $n; }
reentry_checked_counter(); var_dump(reentry_checked_counter());"#,
            expected: r#"int(0)
string(1) "x"
float(2.5)
float(9.223372036854776E+18)
int(2)
"#,
        },
        BundleCase {
            name: "static_array_in_array_contexts_and_union_store",
            source: r#"<?php
function reentry_typed_array_return(): array { static $a = []; $a[] = 1; return $a; }
reentry_typed_array_return(); echo count(reentry_typed_array_return()), "\n";
function reentry_keyed_nullable_return(string $k): ?array { static $a = []; $a[$k] = 1; return $a; }
reentry_keyed_nullable_return("x"); echo count(reentry_keyed_nullable_return("y")), "\n";
function reentry_merge_static() { static $a = []; $a = array_merge($a, [1]); return count($a); }
reentry_merge_static(); echo reentry_merge_static(), "\n";
function reentry_union_into_int(int|float $x) { static $n = 0; var_dump($n); $n = $x; }
reentry_union_into_int(1.5); reentry_union_into_int(1); reentry_union_into_int(1);"#,
            expected: r#"2
2
2
int(0)
float(1.5)
int(1)
"#,
        },
        BundleCase {
            name: "static_int_plus_reassigned_float_operand",
            source: r#"<?php
function reentry_avg_halves(int $x) { static $n = 0; $x = $x / 2; $n = $n + $x; return $n; }
reentry_avg_halves(3); var_dump(reentry_avg_halves(3));"#,
            expected: "float(3)\n",
        },
        BundleCase {
            name: "static_null_then_pointer_reads_back_null",
            source: r#"<?php
function reentry_null_pointer() { static $p = null; if ($p === null) { $p = ptr_null(); } return $p; }
var_dump(reentry_null_pointer() === null); var_dump(reentry_null_pointer() === null);"#,
            expected: "bool(true)\nbool(true)\n",
        },
        BundleCase {
            name: "static_string_increment",
            source: r#"<?php
function reentry_string_increment(): string { static $s = "aa"; $s++; return $s; }
echo reentry_string_increment(), reentry_string_increment(), "\n";"#,
            expected: "abac\n",
        },
    ];
    assert_bundle(&cases);
    without_ir_opt(|| assert_bundle(&cases));
}

/// Static locals whose re-entry storage is boxed `mixed` own each value they are given, with a
/// clean heap.
#[test]
fn test_reentry_storage_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function reentry_heap_cache($k) {
    static $memo = [];
    if (!isset($memo[$k])) { $memo[$k] = str_repeat("x", strlen($k)); }
    return $memo[$k];
}
echo reentry_heap_cache("abc"), reentry_heap_cache("abc"), reentry_heap_cache("de"), "\n";
function reentry_heap_reset(bool $reset) {
    static $c = [];
    if ($reset) { $c = null; return; }
    $c[] = str_repeat("y", 3);
    echo count($c);
}
reentry_heap_reset(false); reentry_heap_reset(false); reentry_heap_reset(true); reentry_heap_reset(false);
echo "\n";
function reentry_heap_cycle() {
    static $v = 1;
    $v = $v === 1 ? [str_repeat("a", 2)] : (is_array($v) ? "s" . count($v) : null);
    echo gettype($v), ",";
}
reentry_heap_cycle(); reentry_heap_cycle(); reentry_heap_cycle(); reentry_heap_cycle();
echo "\n";
"#,
    );
    assert_eq!(out.stdout, r#"xxxxxxxx
121
array,string,NULL,NULL,
"#);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap summary, got: {}",
        out.stderr
    );
}

/// A static integer counter keeps its native integer entry: only stores the slot cannot hold
/// give a static boxed `mixed` storage.
#[test]
fn test_static_int_counter_keeps_integer_slot() {
    let ir = optimized_ir(
        r#"<?php
function reentry_native_counter() { static $n = 0; $n++; return $n; }
echo reentry_native_counter(), reentry_native_counter(), "\n";
"#,
    );
    let body = function_body(&ir, "reentry_native_counter");
    // The checked `++` may overflow to float, so the read after it is `mixed` here as before;
    // the declaration-point read and the initializer stay a raw integer.
    let first_load = body
        .lines()
        .find(|line| line.contains("= load_static_local"))
        .unwrap_or_else(|| panic!("no static load in:\n{body}"));
    assert!(first_load.contains("php=int"), "the counter must enter as a native int:\n{body}");
    assert!(!body.contains("mixed_box"), "the counter must not box its static:\n{body}");
}

/// A static initialized with an object and updated by `++` keeps its object slot, so the
/// object's own increment operator (GMP here) still applies instead of a boxed `mixed` one.
#[test]
fn test_static_object_increment_keeps_object_slot() {
    let ir = optimized_ir(
        r#"<?php
function reentry_gmp_counter() { static $g = gmp_init(1); $g++; return gmp_strval($g); }
echo reentry_gmp_counter(), reentry_gmp_counter(), "\n";
"#,
    );
    let body = function_body(&ir, "reentry_gmp_counter");
    let first_load = body
        .lines()
        .find(|line| line.contains("= load_static_local"))
        .unwrap_or_else(|| panic!("no static load in:\n{body}"));
    assert!(first_load.contains("php=GMP"), "the static must keep its GMP slot:\n{body}");
}

/// `array_push()` on a static initialized with an empty `[]` is refused, not miscompiled: codegen
/// cannot write a relocated array back into a static, and the loop and `return` once let the
/// analysis pick an unboxed slot that later calls read as `null`.
#[test]
fn test_static_empty_array_pushed_by_reference_is_refused() {
    let dir = make_cli_test_dir("elephc_reentry_storage_by_ref");
    let path = dir.join("main.php");
    fs::write(
        &path,
        r#"<?php
function reentry_push_and_read($v) {
    static $m = [];
    array_push($m, $v);
    foreach ($m as $x) { echo gettype($x), " "; }
    return $m;
}
reentry_push_and_read(1); reentry_push_and_read("a");
"#,
    )
    .unwrap();
    let output = elephc_cli_command(&dir).arg("--emit-asm").arg(&path).output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    fs::remove_dir_all(dir).unwrap();
    assert!(!output.status.success(), "the push must not compile");
    assert!(stderr.contains("array_push for a by-reference receiver"), "{stderr}");
}

/// Emits the optimized EIR module text of `source`.
fn optimized_ir(source: &str) -> String {
    let dir = make_cli_test_dir("elephc_reentry_storage_ir");
    let path = dir.join("main.php");
    fs::write(&path, source).unwrap();
    let output = elephc_cli_command(&dir).arg("--emit-ir").arg(&path).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    fs::remove_dir_all(dir).unwrap();
    String::from_utf8(output.stdout).unwrap()
}

/// Returns the printed EIR of one function of a module dump.
fn function_body<'a>(ir: &'a str, name: &str) -> &'a str {
    ir.split(&format!("function {name}("))
        .nth(1)
        .unwrap_or_else(|| panic!("missing function {name} in:\n{ir}"))
        .split("\n  function ")
        .next()
        .unwrap()
}
