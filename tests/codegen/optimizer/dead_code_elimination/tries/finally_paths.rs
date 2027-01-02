//! Purpose:
//! Integration or regression tests for optimizer-sensitive codegen coverage of optimizer, dead-code elimination, tries finally paths, including dead code elimination prunes after try finally exit, dead code elimination invalidates outer guard before finally body, and dead code elimination preserves outer guard for finally when only other locals change.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled and run so folding, propagation, or pruning stays behavior-preserving.

use super::*;

/// Verifies that code after a `try/finally` with a return in the try is pruned.
/// Confirms "17" and that `pow` does not appear in user assembly.
#[test]
fn test_dead_code_elimination_prunes_after_try_finally_exit() {
    let dir = make_cli_test_dir("elephc_dead_code_elimination_try_finally");
    let (user_asm, _runtime_asm, required_libraries) = compile_source_to_asm_with_options(
        r#"<?php
function answer() {
    try {
        return 7;
    } finally {
        echo 1;
    }
    echo 2 ** 8;
}
echo answer();
"#,
        &dir,
        8_388_608,
        false,
        false,
    );

    assert!(
        !user_asm.contains("pow"),
        "dead statements after try/finally exit should not remain in user assembly:\n{}",
        user_asm
    );

    let out = assemble_and_run(
        &user_asm,
        get_runtime_obj(),
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );
    assert_eq!(out, "17");
}

/// Verifies that a guard invalidated before a finally block is reflected inside the finally.
/// Confirms "a".
#[test]
fn test_dead_code_elimination_invalidates_outer_guard_before_finally_body() {
    let out = compile_and_run(
        r#"<?php
function run($flag) {
    if ($flag) {
        try {
            $flag = false;
        } finally {
            if ($flag) {
                echo "bad";
            } else {
                echo "a";
            }
        }
    }
}

run(true);
"#,
    );

    assert_eq!(out, "a");
}

/// Verifies that a guard is preserved when only other locals change inside the try body.
/// Confirms "a".
#[test]
fn test_dead_code_elimination_preserves_outer_guard_for_finally_when_only_other_locals_change() {
    let out = compile_and_run(
        r#"<?php
function run($flag) {
    if ($flag) {
        try {
            $other = 1;
        } finally {
            if ($flag) {
                echo "a";
            } else {
                echo "bad";
            }
        }
    }
}

run(true);
"#,
    );

    assert_eq!(out, "a");
}

/// Verifies that code after a `try/finally` fallthrough sinks correctly. Confirms "abc".
#[test]
fn test_dead_code_elimination_sinks_tail_into_safe_finally_path() {
    let out = compile_and_run(
        r#"<?php
try {
    echo "a";
} finally {
    echo "b";
}
echo "c";
"#,
    );

    assert_eq!(out, "abc");
}

/// Verifies that an empty `try/finally` inlines to just the finally body. Confirms "f!".
#[test]
fn test_dead_code_elimination_inlines_empty_try_finally() {
    let out = compile_and_run(
        r#"<?php
try {
} finally {
    echo "f";
}
echo "!";
"#,
    );

    assert_eq!(out, "f!");
}

/// Verifies that a nested try/catch inside a finally collapses to just the catch body with
/// finally appended. Confirms "79".
#[test]
fn test_dead_code_elimination_folds_outer_finally_into_single_inner_try() {
    let out = compile_and_run(
        r#"<?php
class A extends Exception {}
function boom() {
    throw new A("a");
}
try {
    try {
        boom();
    } catch (A $e) {
        echo 7;
    }
} finally {
    echo 9;
}
"#,
    );

    assert_eq!(out, "79");
}

/// Verifies that a non-throwing try/finally fallthrough inlines correctly. Confirms "ab".
#[test]
fn test_dead_code_elimination_inlines_non_throwing_try_finally_fallthrough() {
    let out = compile_and_run(
        r#"<?php
try {
    echo "a";
} finally {
    echo "b";
}
"#,
    );

    assert_eq!(out, "ab");
}

/// Verifies a guard write on an `exit`-only branch does not invalidate the guard seen by
/// `finally`, because PHP does not execute finally blocks during process exit. Confirms "a".
#[test]
fn test_dead_code_elimination_ignores_exit_only_writes_before_finally() {
    let dir = make_cli_test_dir("elephc_dead_code_elimination_finally_exit_path_guards");
    let (user_asm, _runtime_asm, required_libraries) = compile_source_to_asm_with_options(
        r#"<?php
function run(bool $flag, bool $quit): void {
    if ($flag) {
        try {
            if ($quit) {
                $flag = false;
                exit();
            }
        } finally {
            if ($flag) {
                echo "a";
            } else {
                echo "dead-finally-guard";
            }
        }
    }
}
run(true, false);
"#,
        &dir,
        8_388_608,
        false,
        false,
    );

    assert!(
        !asm_without_embedded_script_path(&user_asm).contains("dead-finally-guard"),
        "writes on exit-only paths should not invalidate finally guards:\n{}",
        user_asm
    );
    let out = assemble_and_run(
        &user_asm,
        get_runtime_obj(),
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );
    assert_eq!(out, "a");
}

/// Verifies an exception thrown while evaluating an `exit` argument still enters `finally`
/// with by-reference argument writes reflected in its guard state. Confirms "fc".
#[test]
fn test_dead_code_elimination_preserves_throwing_exit_argument_path_to_finally() {
    let out = compile_and_run(
        r#"<?php
class Boom extends Exception {}
function mutate_then_throw(bool &$flag): int {
    $flag = false;
    throw new Boom("boom");
}
function run(bool $flag): void {
    if ($flag) {
        try {
            exit(mutate_then_throw($flag));
        } finally {
            if ($flag) {
                echo "stale";
            } else {
                echo "f";
            }
        }
    }
}
try {
    run(true);
} catch (Boom $e) {
    echo "c";
}
"#,
    );

    assert_eq!(out, "fc");
}

/// A `return` nested in a branch of a non-throwing `try` body must still run `finally`, and
/// code after the `try` must not be sunk into that `finally` (it would then run on the return
/// path too). Before the fix the `try` was flattened and `report(3)` skipped the separator
/// (issue #878).
#[test]
fn test_dead_code_elimination_keeps_finally_for_nested_return_in_non_throwing_try() {
    let out = compile_and_run(
        r#"<?php
function report(int $count): void {
    try {
        if ($count > 1) { echo $count . " items"; return; }
        echo "1 item";
    } finally {
        echo "|";
    }
    echo "after;";
}
function scan(array $items): int {
    $seen = 0;
    foreach ($items as $item) {
        try {
            if ($item < 0) { break; }
            $seen++;
        } finally {
            echo "f";
        }
        echo $item;
    }
    return $seen;
}
report($argc);
report($argc + 2);
echo scan([1, 2, -1, 3]);
"#,
    );

    assert_eq!(out, "1 item|after;3 items|f1f2f2");
}

/// A throwing tail after a `try` with `finally` runs after the `finally` and outside the inner
/// catches, whether or not the `try` has catches and whether or not its body can throw.
#[test]
fn test_dead_code_elimination_throwing_tail_after_try_with_finally() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function thrower(int $n): void { if ($n > 0) { throw new Exception("T" . $n); } echo "ok"; }
function caught(int $i, int $y): void {
    try {
        try { thrower($i); } catch (Exception $e) { echo "inner;"; return; } finally { echo "f;"; }
        thrower($y);
    } catch (Exception $e) { echo "outer:", $e->getMessage(); }
}
function uncaught(int $i, int $y): void {
    try {
        try { thrower($i); } finally { echo "f;"; }
        thrower($y);
    } catch (Exception $e) { echo "outer:", $e->getMessage(); }
}
function safe_body(int $y): void {
    try {
        try { echo "a;"; } finally { echo "f;"; }
        thrower($y);
    } catch (Exception $e) { echo "outer:", $e->getMessage(); }
}
function outer_finally(int $i, int $y): void {
    try {
        try { thrower($i); } catch (Exception $e) { echo "inner;"; return; }
        thrower($y);
    } finally { echo "f;"; }
}
$zero = 0 * $argc;
foreach ([$zero, $argc] as $i) {
    foreach ([$zero, $argc] as $y) {
        caught($i, $y); echo "|";
        uncaught($i, $y); echo "|";
        safe_body($y); echo "|";
        try { outer_finally($i, $y); } catch (Exception $e) { echo "main:", $e->getMessage(); }
        echo "|";
    }
}
"#,
    );

    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "okf;ok|okf;ok|a;f;ok|okokf;|okf;outer:T1|okf;outer:T1|a;f;outer:T1|okf;main:T1|inner;f;|f;outer:T1|a;f;ok|inner;f;|inner;f;|f;outer:T1|a;f;outer:T1|inner;f;|"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A statement after a `switch` runs after the `finally` of a `try` that ends a case or the
/// `default`, on the normal path and on the caught path.
#[test]
fn test_dead_code_elimination_switch_tail_runs_after_case_finally() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function thrower(int $n): void { if ($n > 0) { throw new Exception("T" . $n); } echo "ok"; }
function breaking(int $k, int $i): void {
    switch ($k) {
        case 1:
            try { thrower($i); break; } catch (Exception $e) { echo "c;"; break; } finally { echo "f;"; }
        default:
            echo "d;";
    }
    echo "tail";
}
function falling(int $k, int $i): void {
    switch ($k) {
        case 1:
            echo "one;";
            break;
        default:
            try { thrower($i); } catch (Exception $e) { echo "c;"; } finally { echo "f;"; }
    }
    echo "tail";
}
$zero = 0 * $argc;
foreach ([1, 2] as $k) {
    foreach ([$zero, $argc] as $i) {
        breaking($k, $i); echo "|";
        falling($k, $i); echo "|";
    }
}
"#,
    );

    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "okf;tail|one;tail|c;f;tail|one;tail|d;tail|okf;tail|d;tail|c;f;tail|"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
