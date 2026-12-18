//! Purpose:
//! Regressions for single-dimension element writes into a receiver that holds a
//! scalar or `false` at run time (#2777).
//!
//! Called from:
//! - `cargo test --test codegen_tests_data arrays::mixed_scalar_receiver_writes`.
//!
//! Key details:
//! - PHP throws the catchable `Cannot use a scalar value as an array` for int,
//!   float and `true` receivers, and converts `false` to an array after the
//!   `Automatic conversion of false to array` deprecation.
//! - The runtime setter ignores non-array payloads, so elephc used to drop the
//!   write and keep the scalar. The fixtures cover locals, `mixed` and `int`
//!   parameters, `mixed` properties, appends, compound updates and references.

use crate::support::compile_and_run_with_heap_debug;

/// Every write shape rejects int, float and `true`, and converts `false`.
#[test]
fn test_element_writes_into_scalar_mixed_receiver_follow_php() {
    let out = compile_and_run_with_heap_debug(r#"<?php
set_error_handler(function(int $level, string $message) { echo $level, ':', $message, '|'; return true; });
function key_set(mixed $m) { $m["a"] = 5; return $m; }
function int_set(mixed $m) { $m[0] = 5; return $m; }
function append(mixed $m) { $m[] = 5; return $m; }
function compound(mixed $m) { $m["a"] += 5; return $m; }
function coalesce(mixed $m) { $m["a"] ??= 5; return $m; }
function increment(mixed $m) { $m["a"]++; return $m; }
function reference(mixed $m) { $r = &$m["a"]; $r = 5; return $m; }
foreach (['key_set', 'int_set', 'append', 'compound', 'coalesce', 'increment', 'reference'] as $f) {
    foreach ([42, 1.5, true, false] as $v) {
        try { echo $f, ':', json_encode($f($v)), ';'; }
        catch (Error $e) { echo $e->getMessage(), ';'; }
    }
    echo "\n";
}
restore_error_handler();
"#);
    assert!(out.success, "{}", out.stderr);
    let scalar = "Cannot use a scalar value as an array;";
    let deprecated = "8192:Automatic conversion of false to array is deprecated|";
    let missing = "2:Undefined array key \"a\"|";
    let expected: String = [
        ("key_set", "", "{\"a\":5}"),
        ("int_set", "", "[5]"),
        ("append", "", "[5]"),
        ("compound", missing, "{\"a\":5}"),
        ("coalesce", "", "{\"a\":5}"),
        ("increment", missing, "{\"a\":1}"),
        ("reference", "", "{\"a\":5}"),
    ]
    .iter()
    .map(|(f, warn, json)| {
        format!("{f}:{scalar}{f}:{scalar}{f}:{scalar}{f}:{deprecated}{warn}{json};\n")
    })
    .collect();
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Typed `int` parameters, scalar locals and `mixed` properties reject the write too.
#[test]
fn test_element_writes_into_typed_scalar_receivers_follow_php() {
    let out = compile_and_run_with_heap_debug(r#"<?php
set_error_handler(function(int $level, string $message) { echo $level, ':', $message, '|'; return true; });
class P { public mixed $p = 42; public mixed $f = false; }
function typed(int $m) { $m["a"] = 5; return $m; }
function local() { $x = 42; $x["a"] = 5; return $x; }
try { typed(42); } catch (Error $e) { echo $e->getMessage(), ';'; }
try { local(); } catch (Error $e) { echo $e->getMessage(), ';'; }
$o = new P();
try { $o->p["a"] = 5; } catch (Error $e) { echo $e->getMessage(), ';'; }
try { $o->p[] = 5; } catch (Error $e) { echo $e->getMessage(), ';'; }
echo json_encode($o->p), ';';
$o->f["a"] = 5;
$o->f[] = 6;
echo json_encode($o->f);
restore_error_handler();
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "Cannot use a scalar value as an array;Cannot use a scalar value as an array;\
Cannot use a scalar value as an array;Cannot use a scalar value as an array;42;\
8192:Automatic conversion of false to array is deprecated|{\"a\":5,\"0\":6}"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
