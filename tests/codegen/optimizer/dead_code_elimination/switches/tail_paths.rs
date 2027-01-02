//! Purpose:
//! Integration or regression tests for optimizer-sensitive codegen coverage of optimizer, dead-code elimination, switches tail paths, including dead code elimination collapses empty switch shell after branch dce, dead code elimination sinks tail into switch exit paths, and dead code elimination sinks tail into switch break paths.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled and run so folding, propagation, or pruning stays behavior-preserving.

use super::*;

/// Verifies that an empty switch shell (all branches dead after DCE) does not emit `switch_end`
/// in user assembly. Confirms "s!".
#[test]
fn test_dead_code_elimination_collapses_empty_switch_shell_after_branch_dce() {
    let dir = make_cli_test_dir("elephc_dead_code_elimination_empty_switch_shell");
    let (user_asm, _runtime_asm, required_libraries) = compile_source_to_asm_with_options(
        r#"<?php
function poke() {
    echo "s";
    return 1;
}

switch (poke()) {
    case 1:
        strlen("abc");
        break;
}

echo "!";
"#,
        &dir,
        8_388_608,
        false,
        false,
    );

    assert!(
        !user_asm.contains("switch_end"),
        "empty switch shells should not survive user assembly after DCE:\n{}",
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
    assert_eq!(out, "s!");
}

/// Verifies that tail code after a switch statement sinks correctly through all exit paths
/// when cases fall through to each other. Tests switch with three cases (1, 2, default)
/// where no branch has a break, so execution falls through: case 1 → case 2 → default.
/// Expected output: case 1 emits "abc", case 2 emits "bc", default emits "c", each followed by "!".
#[test]
fn test_dead_code_elimination_sinks_tail_into_switch_exit_paths() {
    let out = compile_and_run(
        r#"<?php
function run(int $flag) {
    switch ($flag) {
        case 1:
            echo "a";
        case 2:
            echo "b";
        default:
            echo "c";
    }
    echo "!";
}

run(1);
run(2);
run(3);
"#,
    );

    assert_eq!(out, "abc!bc!c!");
}

/// Verifies that code after a switch with a break in one case and fallthrough in another sinks
/// correctly. Confirms "a!bc!c!".
#[test]
fn test_dead_code_elimination_sinks_tail_into_switch_break_paths() {
    let out = compile_and_run(
        r#"<?php
function run(int $flag) {
    switch ($flag) {
        case 1:
            echo "a";
            break;
        case 2:
            echo "b";
        default:
            echo "c";
    }
    echo "!";
}

run(1);
run(2);
run(3);
"#,
    );

    assert_eq!(out, "a!bc!c!");
}

/// A `switch` without `default` still runs the code after it when no case matches. The tail is
/// sunk into every `break` path, and the no-match path (and the last case falling off the
/// switch) must reach it as well; before the fix both lost the tail, so `run(3)` printed nothing
/// (issue #877).
#[test]
fn test_dead_code_elimination_keeps_tail_on_switch_no_match_path_without_default() {
    let out = compile_and_run(
        r#"<?php
function run(int $flag) {
    switch ($flag) {
        case 1:
            echo "a";
            break;
        case 2:
            echo "b";
            break;
    }
    echo "!";
}
function fall(int $flag) {
    switch ($flag) {
        case 1:
            echo "a";
            break;
        case 2:
            echo "b";
    }
    echo "!";
}
$x = $argc + 2;
switch ($x) {
    case 1:
        echo "a";
        break;
    case 2:
        echo "b";
        break;
}
echo "|";
run(1);
run(2);
run(3);
echo "|";
fall(1);
fall(2);
fall(3);
"#,
    );

    assert_eq!(out, "|a!b!!|a!b!!");
}

/// A loop `break` / `continue` that follows a `switch` must keep targeting the loop: sunk into
/// a case body it would target the switch instead. The first loop exits after one iteration,
/// the second skips its echo only on the first iteration.
#[test]
fn test_dead_code_elimination_keeps_loop_exit_tail_outside_switch() {
    let out = compile_and_run(
        r#"<?php
$i = 0;
while ($i < 3) {
    $i++;
    switch ($argc) {
        case 1: echo "a"; break;
    }
    break;
}
echo "|", $i, "|";
$j = 0;
while ($j < 3) {
    $j++;
    switch ($argc) {
        case 1: echo "b"; break;
        default: echo "e"; break;
    }
    if ($j == 1) { continue; }
    echo $j;
}
echo "|", $j;
"#,
    );

    assert_eq!(out, "a|1|bb2b3|3");
}

/// A `default` written between cases that falls through must continue into the next case, and
/// the code after the switch must run only once control leaves it: for `$x = 3` PHP prints `db|`.
/// Before the fix the optimizer sank the tail into the default's fallthrough path and printed
/// `d|b|` (issue #881).
#[test]
fn test_dead_code_elimination_keeps_middle_default_fallthrough_into_next_case() {
    let out = compile_and_run(
        r#"<?php
function f($x) {
    switch ($x) {
        case 1: echo "a"; break;
        default: echo "d";
        case 2: echo "b"; break;
    }
    echo "|";
}
function g($x) {
    switch ($x) {
        case 1:
        default: echo "d";
        case 2: echo "b";
    }
    echo "|";
}
f($argc); f($argc + 1); f($argc + 2);
g($argc); g($argc + 1); g($argc + 2);
"#,
    );

    assert_eq!(out, "a|b|db|db|b|db|");
}

/// An empty `default:` written before another case falls through into that case for any
/// unmatched subject, exactly like PHP: `f(3)` prints `b|`. Before the fix the empty default had
/// no position, was placed last, and an unmatched subject left the switch (issue #881).
#[test]
fn test_dead_code_elimination_keeps_empty_middle_default_fallthrough_into_next_case() {
    let out = compile_and_run(
        r#"<?php
function f($x) {
    switch ($x) {
        case 1: echo "a"; break;
        default:
        case 2: echo "b"; break;
    }
    echo "|";
}
f($argc); f($argc + 1); f($argc + 2);
"#,
    );

    assert_eq!(out, "a|b|b|");
}

/// Asserts the output of a program and that it releases every heap block.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "wrong output for: {source}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "leaked for: {source}\n{}",
        out.stderr
    );
}

/// A conditional `break` in a switch inside a loop still runs the statement after the switch.
#[test]
fn test_dead_code_elimination_keeps_tail_after_conditional_switch_break_in_loop() {
    assert_clean(
        r#"<?php
function h(int $n, ?int $y) { $x = 5; for ($i = 0; $i < $n; $i++) { switch ($i) { case 0: if ($y === null) { break; } default: echo "k"; } $x = $y; } return $x; }
var_dump(h($argc, null), h($argc, 3));
"#,
        "kNULL\nint(3)\n",
    );
}

/// Each `break` that does not end its body reaches the tail: in a falling-through case, before
/// more statements, in the default, and next to a branch that returns.
#[test]
fn test_dead_code_elimination_keeps_tail_for_every_switch_break_position() {
    assert_clean(
        r#"<?php
function a(int $i, int $y): void { switch ($i) { case 0: if ($y === 1) { break; } default: echo "k"; } echo "T"; }
function b(int $i, int $y): void { switch ($i) { case 0: if ($y === 1) { break; } if ($y === 2) { echo "b"; } echo "a"; break; default: echo "k"; } echo "T"; }
function c(int $i, int $y): void { switch ($i) { case 0: echo "a"; break; default: if ($y === 1) { break; } echo "k"; } echo "T"; }
function d(int $i, int $y): void { switch ($i) { case 0: if ($y === 1) { echo "p"; break; } elseif ($y === 2) { return; } default: echo "k"; } echo "T"; }
function e(int $i, int $y): void { switch ($i) { case 0: if ($y === 1) { break; } return; default: echo "k"; } echo "T"; }
foreach ([0, 1] as $i) {
    foreach ([0, 1, 2] as $y) {
        a($i, $y); echo " "; b($i, $y); echo " "; c($i, $y); echo " "; d($i, $y); echo " "; e($i, $y); echo "\n";
    }
}
"#,
        "kT aT aT kT \nT T aT pT T\nkT baT aT  \nkT kT kT kT kT\nkT kT T kT kT\nkT kT kT kT kT\n",
    );
}

/// The tail of a switch runs after the `finally` body its `break` leaves through, and outside
/// the `catch` of the `try` holding that `break`.
#[test]
fn test_dead_code_elimination_keeps_tail_outside_try_in_switch() {
    assert_clean(
        r#"<?php
function thrower(int $n): void { if ($n > 0) { throw new Exception("T"); } echo "ok"; }
function a(int $i): void { switch ($i) { case 1: try { echo "a"; break; } finally { echo "f"; } default: echo "k"; } echo "T"; }
function b(int $i, int $y): void { switch ($i) { case 1: try { thrower($y); break; } catch (Exception $e) { echo "c"; } default: echo "k"; } echo "T"; }
function c(int $i, int $y): void { try { switch ($i) { case 1: try { thrower(0); break; } catch (Exception $e) { echo "inner"; break; } default: echo "k"; } thrower($y); } catch (Exception $e) { echo "outer"; } }
a($argc); a($argc + 1); echo " "; b($argc, 0); b($argc, 1); echo " "; c($argc, 0); c($argc, 1);
"#,
        "afTkT okTckT okokokouter",
    );
}

/// A `switch` reduced to its `default` still catches a conditional `break`, inside a loop too.
#[test]
fn test_dead_code_elimination_keeps_lone_default_with_conditional_break() {
    assert_clean(
        r#"<?php
function plain(int $i, int $y): void { switch ($i) { default: if ($y === 1) { break; } echo "k"; } echo "T"; }
function looped(int $n, int $y): void { for ($i = 0; $i < $n; $i++) { switch ($i) { default: if ($y === 1) { break; } echo "k"; } echo "T"; } echo "E"; }
plain($argc, 1); plain($argc, 0); echo " "; looped($argc + 1, 1); looped($argc + 1, 0);
"#,
        "TkT TTEkTkTE",
    );
}
