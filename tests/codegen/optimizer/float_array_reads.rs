//! Purpose:
//! Checks `float` array element reads and writes against PHP semantics.
//!
//! Called from:
//! - The focused optimizer codegen integration suite.
//!
//! Key details:
//! - Sizes come from `$argc` so no loop or read is folded away before EIR.

use super::*;

/// A float array that may skip a slot is hash storage at run time: its copies, whole-value
/// reads and missing keys must still follow PHP.
#[test]
fn test_skipping_float_array_copies_and_misses_match_php() {
    let source = r#"<?php
function run(int $n): void {
    $y = [1.5];
    for ($i = 3; $i < $n + 3; $i += 2) { $y[$i] = 2.5; }
    echo json_encode($y), "\n";
    $c = $y;
    echo json_encode($c), "\n";
    $c[] = 1.0;
    echo json_encode($c), "\n", $y[$n + 9] * 1.0, "\n";
}
run($argc + 3);
"#;
    let out = compile_and_run_capture(source);
    assert!(out.success, "{}", out.stderr);
    assert!(out.stdout.contains(r#"{"0":1.5,"3":2.5,"5":2.5}
{"0":1.5,"3":2.5,"5":2.5}
{"0":1.5,"3":2.5,"5":2.5,"6":1}
"#), "{}", out.stdout);
    assert!(format!("{}{}", out.stdout, out.stderr).contains("Undefined array key 13"), "{}{}", out.stdout, out.stderr);
}
