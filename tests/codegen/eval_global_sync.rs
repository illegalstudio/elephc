//! Purpose:
//! Regression tests for globals shared between a running `eval()` and the compiled functions it
//! calls.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - The source is chosen at runtime so the fragment runs in the interpreter.

use crate::support::compile_and_run_with_heap_debug;

/// A compiled function reads what the running eval wrote to a global, and the eval reads what the
/// function writes, without leaking a cell.
#[test]
fn test_eval_and_compiled_functions_see_each_others_global_writes() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function h() { global $s; $s = "a"; }
function r() { global $t; echo $t, "\n"; }
function show() { global $u; echo $u, "\n"; }
function hset() { global $u; $u = "h"; }
$s = "z";
$t = "old";
eval($argc > 0 ? 'h(); echo $s, "\n"; $t = "new"; r(); $t = str_repeat("n", 3); r();' : '');
function w() {
    $code = $GLOBALS["argc"] > 0 ? 'global $u; $u = "e"; show(); hset(); echo $u, "\n";' : '';
    eval($code);
}
w();
echo $s, $t, $u, "\n";
"#,
    );
    assert!(out.success, "{}\n{}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "a\nnew\nnnn\ne\nh\nannnh\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
