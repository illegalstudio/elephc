//! Purpose:
//! Integration or regression tests for optimizer-sensitive codegen coverage of optimizer, dead-code elimination, tries tail paths, including dead code elimination sinks tail into try fallthrough paths, and dead code elimination sinks tail into try catch only fallthrough paths.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled and run so folding, propagation, or pruning stays behavior-preserving.

use super::*;

/// Verifies that code after a `try/catch` fallthrough sinks correctly. Confirms "ab!".
#[test]
fn test_dead_code_elimination_sinks_tail_into_try_fallthrough_paths() {
    let out = compile_and_run(
        r#"<?php
function run(bool $flag) {
    try {
        if ($flag) {
            throw new Exception("boom");
        }
        echo "a";
    } catch (Exception $e) {
        return;
    }
    echo "b";
}

run(false);
run(true);
echo "!";
"#,
    );

    assert_eq!(out, "ab!");
}

/// Verifies that code after a catch-only fallthrough (no try fallthrough) sinks correctly.
/// Confirms "ab!".
#[test]
fn test_dead_code_elimination_sinks_tail_into_try_catch_only_fallthrough_paths() {
    let out = compile_and_run(
        r#"<?php
function run(bool $flag) {
    try {
        if ($flag) {
            throw new Exception("boom");
        }
        return;
    } catch (Exception $e) {
        echo "a";
    }
    echo "b";
}

run(true);
run(false);
echo "!";
"#,
    );

    assert_eq!(out, "ab!");
}

/// A statement after a `try` whose catches all exit runs outside the `try`, so an exception it
/// raises skips those catches and reaches the enclosing handler, for call, `throw`, and `return` tails.
#[test]
fn test_dead_code_elimination_throwing_tail_stays_outside_try_when_catches_exit() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function thrower(int $n): void { if ($n > 0) { throw new Exception("T" . $n); } echo "ok"; }
function giver(int $n): string { thrower($n); return "g" . $n; }
function call_tail(int $i, int $y): void {
    try {
        try { thrower($i); } catch (Exception $e) { echo "inner"; return; }
        thrower($y);
    } catch (Exception $e) { echo "outer:", $e->getMessage(); }
}
function throw_tail(int $i): void {
    try {
        try { thrower($i); } catch (Exception $e) { echo "inner"; return; }
        throw new Exception("direct" . $i);
    } catch (Exception $e) { echo "outer:", $e->getMessage(); }
}
function return_tail(int $i, int $y): string {
    try { thrower($i); } catch (Exception $e) { return "inner"; }
    return giver($y);
}
function loop_tail(int $y): void {
    foreach ([0, 1] as $i) {
        try { thrower($i); } catch (Exception $e) { echo "inner"; continue; }
        thrower($y);
    }
}
$zero = 0 * $argc;
call_tail($zero, $argc); echo "|";
call_tail($argc, $argc); echo "|";
call_tail($zero, $zero); echo "|";
throw_tail($zero); echo "|";
echo return_tail($zero, $zero), "|";
try { echo return_tail($zero, $argc); } catch (Exception $e) { echo "outer:", $e->getMessage(); }
echo "|";
try { loop_tail($argc); } catch (Exception $e) { echo "outer:", $e->getMessage(); }
echo "|";
loop_tail($zero);
"#,
    );

    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "okouter:T1|inner|okok|okouter:direct0|okokg0|okouter:T1|okouter:T1|okokinner"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A throwing tail reached only from a catch body is not guarded by that `try`, so moving it there
/// keeps the enclosing handler.
#[test]
fn test_dead_code_elimination_throwing_tail_sinks_into_only_falling_catch() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function thrower(int $n): void { if ($n > 0) { throw new Exception("T" . $n); } echo "ok"; }
function run(int $i, int $y): void {
    try {
        try { thrower($i); return; } catch (Exception $e) { echo "inner;"; }
        thrower($y);
    } catch (Exception $e) { echo "outer:", $e->getMessage(); }
}
run($argc, $argc); echo "|";
run($argc, 0 * $argc); echo "|";
run(0 * $argc, $argc);
"#,
    );

    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "inner;outer:T1|inner;ok|ok"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A throwing statement after a `switch` is not moved into a `try` that ends a case or the
/// `default`, including a `try` nested in an `if`.
#[test]
fn test_dead_code_elimination_throwing_tail_after_switch_stays_outside_case_try() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function thrower(int $n): void { if ($n > 0) { throw new Exception("T" . $n); } echo "ok"; }
function breaking(int $k, int $i, int $y): void {
    try {
        switch ($k) {
            case 1:
                try { thrower($i); break; } catch (Exception $e) { echo "inner"; break; }
            case 2:
                if ($i > 0) { echo "if"; break; } else {
                    try { thrower($i); break; } catch (Exception $e) { echo "inner"; break; }
                }
            default:
                echo "d";
        }
        thrower($y);
    } catch (Exception $e) { echo "outer:", $e->getMessage(); }
}
function falling(int $k, int $i, int $y): void {
    try {
        switch ($k) {
            case 1:
                echo "one";
                break;
            default:
                try { thrower($i); } catch (Exception $e) { echo "inner"; return; }
        }
        thrower($y);
    } catch (Exception $e) { echo "outer:", $e->getMessage(); }
}
$zero = 0 * $argc;
foreach ([1, 2, 3] as $k) {
    breaking($k, $zero, $argc); echo "|";
    breaking($k, $argc, $argc); echo "|";
    breaking($k, $zero, $zero); echo "|";
    falling($k, $zero, $argc); echo "|";
    falling($k, $argc, $argc); echo "|";
    falling($k, $zero, $zero); echo "|";
}
"#,
    );

    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "okouter:T1|innerouter:T1|okok|oneouter:T1|oneouter:T1|oneok|okouter:T1|ifouter:T1|okok|okouter:T1|inner|okok|douter:T1|douter:T1|dok|okouter:T1|inner|okok|"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
