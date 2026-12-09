//! Purpose:
//! Regression tests for binding a never-assigned local as a reference alias after an eval.
//!
//! Called from:
//! - `cargo test --test codegen_tests` through Rust's test harness.
//!
//! Key details:
//! - A non-literal `eval` reloads every PHP local of the frame, giving a name no store has
//!   touched yet a null placeholder. `$t =& $x` then replaced that occupant without retiring it,
//!   leaking one boxed null per alias. A plain store already released it; the alias bind must too.

use crate::support::*;

/// Asserts the program printed `expected` and left a clean heap.
fn assert_clean(out: ProgramOutput, expected: &str) {
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap, got: {}",
        out.stderr
    );
}

/// Aliasing a plain local, an array element and an object property after an opaque eval is clean.
#[test]
fn test_reference_alias_of_a_fresh_name_after_opaque_eval_keeps_the_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Q { public int $value = 5; }
function run(): void {
    $a = 1;
    $list = [10];
    $o = new Q();
    $code = 'echo "e|";';
    eval($code);
    $t =& $a; $t = 2;
    $u =& $list[0]; $u = 11;
    $w =& $o->value; $w = 7;
    echo $a, '|', $list[0], '|', $o->value, "\n";
}
run();
"#,
    );
    assert_clean(out, "e|2|11|7\n");
}
