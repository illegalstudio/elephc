//! Purpose:
//! Guards where EIR places the null check of array operations that are not one builtin call.
//!
//! Called from:
//! - The AST-to-EIR library regression suite.
//!
//! Key details:
//! - The check is lowered before any target-specific code, so it is counted on every target.
//! - A freshly allocated array needs no check.

use crate::ir::{Immediate, RuntimeCallTarget};

/// Every supported target: the check precedes any target-specific lowering.
const TARGETS: [&str; 5] = [
    "macos-aarch64",
    "ios-arm64",
    "ios-sim-arm64",
    "linux-aarch64",
    "linux-x86_64",
];

/// Lowers a function with an array parameter `$a` and counts its null checks on every target.
fn assert_checks(body: &str, expected: usize) {
    let source = format!("<?php function f(array $z, int $q) {{ $s = [[1, $q]]; $a = $s[$q]; {body} }} f([], $argc);");
    for target in TARGETS {
        let module = super::lower_source_at_for_target(
            &source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let function = module.functions.iter().find(|function| function.name == "f").unwrap();
        let checks = function
            .instructions
            .iter()
            .filter(|inst| {
                matches!(
                    inst.immediate,
                    Some(Immediate::RuntimeCall(RuntimeCallTarget::RequireArray { .. }))
                )
            })
            .count();
        assert_eq!(checks, expected, "{target}: {body}");
    }
}

/// Array `+`, inline `array_push()` and the array pointer builtins check the array they read.
#[test]
fn operations_outside_one_builtin_call_are_checked() {
    assert_checks("$r = $a + $a;", 2);
    assert_checks("array_push($a, 1, 2);", 1);
    assert_checks("echo end($a);", 1);
    assert_checks("$r = [$q, ...$a]; $r = ['k' => $q, ...$a];", 2);
}

/// A literal operand is a fresh allocation and is not checked.
#[test]
fn fresh_arrays_are_not_checked() {
    assert_checks("$r = [1, $q] + [2, $q];", 0);
    assert_checks("$r = $a + [2, $q];", 1);
}
