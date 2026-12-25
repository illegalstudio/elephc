//! Purpose:
//! Regression tests for issue #2219: a plain integer loop counter stays a native integer whether
//! it is stepped by `++$i` or by a constant `$i += c` / `$i -= c`, and under a large bound.
//!
//! Called from:
//! - The focused optimizer codegen integration suite.
//!
//! Key details:
//! - Each fixture is checked twice: its output, and its optimized EIR `{main}` body, which must
//!   hold the step as an `integer_range` add/sub with no boxed `mixed` counter.

use super::*;

/// Returns the optimized EIR text of `{main}` for `source`.
fn optimized_main_ir(source: &str) -> String {
    let dir = make_cli_test_dir("elephc_integer_counter_steps");
    let path = dir.join("main.php");
    fs::write(&path, source).unwrap();
    let output = elephc_cli_command(&dir).arg("--emit-ir").arg(&path).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let ir = String::from_utf8(output.stdout).unwrap();
    ir.split("function {main}(")
        .nth(1)
        .expect("EIR has a {main} function")
        .split("\n  }")
        .next()
        .unwrap()
        .to_string()
}

/// Asserts that `body` steps its counter natively and boxes nothing.
fn assert_native_counter(body: &str, step: &str) {
    for boxed in ["mixed_box", "mixed_numeric_binop", "ichecked_add", "ichecked_sub", "Heap(Mixed)"] {
        assert!(!body.contains(boxed), "unexpected `{boxed}` in:\n{body}");
    }
    assert!(
        body.lines().any(|line| line.contains(step) && line.contains("origin: integer_range")),
        "expected an integer_range `{step}` in:\n{body}"
    );
}

/// `$i += 1` in a `while` loop gets the same integer-range proof as `++$i` (#2219, case 1).
#[test]
fn test_counter_compound_add_step_stays_native() {
    let source = "<?php\n$out = \"\";\n$i = 0;\nwhile ($i < 5000) { $out = $out . \"abc\"; $i += 1; }\necho strlen($out) . \"\\n\";\n";
    assert_eq!(compile_and_run(source), "15000\n");
    assert_native_counter(&optimized_main_ir(source), "iadd");
}

/// A large bound far from `PHP_INT_MAX` keeps `++$i` native (#2219, case 2).
#[test]
fn test_counter_large_bound_stays_native() {
    let source = "<?php\n$i = 0;\nwhile ($i < 200000000) { ++$i; }\necho $i . \"\\n\";\n";
    assert_native_counter(&optimized_main_ir(source), "iadd");
}

/// A constant `$i -= c` step down to a bound is native too.
#[test]
fn test_counter_compound_sub_step_stays_native() {
    let source = "<?php\n$j = 1000;\nwhile ($j > 0) { $j -= 3; }\necho $j . \"\\n\";\n";
    assert_eq!(compile_and_run(source), "-2\n");
    assert_native_counter(&optimized_main_ir(source), "isub");
}
