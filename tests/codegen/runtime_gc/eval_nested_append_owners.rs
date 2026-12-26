//! Purpose:
//! Heap-debug regression for a nested append on an array local that a later `eval()` shares
//! through a reference cell, in a frame that also has an exception handler.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The handler makes the slot's representation depend on run time, and the boxed array it
//!   held before the append must still be released while the slot is not yet a cell.

use crate::support::compile_and_run_with_heap_debug;

/// A nested append before `eval()`, after a `try`, releases the box it replaces.
#[test]
fn test_nested_append_after_try_releases_the_replaced_box() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
try { $n = 1; } catch (ValueError) {}
$parts = [[1]];
$parts[0][] = 2;
eval($argc > 0 ? "" : " ");
echo json_encode($parts), "\n";
"#,
    );
    assert_eq!(out.stdout, "[[1,2]]\n", "stderr: {}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Two-array builtins take a local that `eval()` widened to `mixed`, and free what they convert.
#[test]
fn test_two_array_builtins_accept_eval_widened_locals() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function replaceAfterEval(int $n): void {
    eval($n > 0 ? "" : " ");
    $vars = ["a" => $n, "b" => 2];
    $list = [7, 8];
    echo json_encode(array_replace($vars, ["b" => 3])), json_encode(array_replace($list, $list)), "\n";
}
replaceAfterEval($argc);
"#,
    );
    assert_eq!(out.stdout, "{\"a\":1,\"b\":3}[7,8]\n", "stderr: {}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A `mixed` value passed for an `int` parameter is released even when the string result aliases
/// another argument, as `substr()`'s may.
#[test]
fn test_mixed_value_for_an_int_builtin_parameter_is_released() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function offset(int $n): mixed { return $n; }
for ($i = 0; $i < 4; $i++) { echo substr("HELLO", offset($i), 8192), ';'; }
"#,
    );
    assert_eq!(out.stdout, "HELLO;ELLO;LLO;LO;", "stderr: {}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
