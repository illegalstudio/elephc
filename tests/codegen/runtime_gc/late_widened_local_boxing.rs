//! Purpose:
//! Regressions for a string or callable local that is boxed before a later branch widens its
//! frame slot to Mixed: the boxed read is then an owned unbox, which nothing released.
//!
//! Called from:
//! - Focused `codegen_tests_runtime` runtime ownership regression runs.
//!
//! Key details:
//! - The tail after an `if` is copied into both arms, so the string arm lowers `return $o` while
//!   the slot still looks concrete; only the other arm's store makes it Mixed.
//! - Both optimizer modes must finish with a clean heap, whichever arm runs.
//! - A slot that stays concrete keeps its owner, so its boxed read must not release anything.

use crate::support::{compile_and_run_with_heap_debug, without_ir_opt};

/// Runs `source` with EIR optimization on and off, asserting its output and a clean heap.
fn assert_clean_in_both_modes(source: &str, expected: &str) {
    for optimize in [true, false] {
        let out = if optimize {
            compile_and_run_with_heap_debug(source)
        } else {
            without_ir_opt(|| compile_and_run_with_heap_debug(source))
        };
        assert!(out.success, "ir_opt={optimize}: {}", out.stderr);
        assert_eq!(out.stdout, expected, "ir_opt={optimize}: {}", out.stderr);
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "ir_opt={optimize}: {}",
            out.stderr
        );
    }
}

/// Verifies the string arm of a Mixed local releases the copy its boxed return read. Before the
/// fix one 24-byte string block stayed live per call that took this arm.
#[test]
fn test_string_arm_boxed_return_releases_the_unboxed_copy() {
    assert_clean_in_both_modes(
        r#"<?php
function f($q, mixed $z) { $n = $z; if ($q) { $n = "local"; } $o = $n; return $o; }
echo f(1, "a");
"#,
        "local",
    );
}

/// Verifies `unset()` before the string store leaves the same boxed return balanced.
#[test]
fn test_string_arm_boxed_return_after_unset_releases_the_unboxed_copy() {
    assert_clean_in_both_modes(
        r#"<?php
function f($q, mixed $z) { $n = $z; if ($q) { unset($n); $n = "local"; } $o = $n; return $o; }
echo f(1, "a");
"#,
        "local",
    );
}

/// Verifies both arms over repeated calls, with heap-built strings and an array payload.
#[test]
fn test_both_arms_of_a_late_widened_local_stay_balanced() {
    assert_clean_in_both_modes(
        r#"<?php
function f($q, mixed $z) { $n = $z; if ($q) { $n = "local" . $q; } $o = $n; return $o; }
for ($i = 0; $i < 4; $i++) {
    echo f($i % 2, "a" . $i), ",";
}
echo count(f(0, [1, 2])), f(3, [1, 2]);
"#,
        "a0,local1,a2,local1,2local3",
    );
}

/// Verifies a closure held by a late-widened local survives its boxed return and is released.
#[test]
fn test_callable_arm_boxed_return_releases_the_unboxed_descriptor() {
    assert_clean_in_both_modes(
        r#"<?php
function f($q, mixed $z) {
    $n = $z;
    if ($q) { $n = function () use ($q) { return "called" . $q; }; }
    $o = $n;
    return $o;
}
$g = f(1, "a");
echo $g(), $g(), f(0, "a");
"#,
        "called1called1a",
    );
}

/// Verifies a local that stays a string keeps its owner when a `mixed` return boxes it.
#[test]
fn test_concrete_string_local_boxed_return_keeps_its_owner() {
    assert_clean_in_both_modes(
        r#"<?php
function f(int $q): mixed { $o = "local" . $q; $p = [$o]; if ($q > 1) { return $o; } return $p; }
echo f(2), f(1)[0];
"#,
        "local2local1",
    );
}
