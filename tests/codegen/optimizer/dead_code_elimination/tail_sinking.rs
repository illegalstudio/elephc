//! Purpose:
//! Integration or regression tests for optimizer-sensitive codegen coverage of optimizer, dead-code elimination tail sinking, including dead code elimination preserves effectful empty if condition, dead code elimination reduces empty if chain to needed condition checks, and dead code elimination sinks tail into if fallthrough branch.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled and run so folding, propagation, or pruning stays behavior-preserving.

use super::*;

/// Verifies that effectful (observable side-effect) calls in an empty `if` condition
/// are preserved and executed. Confirms "t!".
#[test]
fn test_dead_code_elimination_preserves_effectful_empty_if_condition() {
    let out = compile_and_run(
        r#"<?php
function poke() {
    echo "t";
    return true;
}
if (poke()) {
}
echo "!";
"#,
    );

    assert_eq!(out, "t!");
}

/// Verifies that an empty `if/elseif` chain where both branches are pruned still executes
/// the condition effects. Confirms "ab!" where both `poke()` and `tap()` run.
#[test]
fn test_dead_code_elimination_reduces_empty_if_chain_to_needed_condition_checks() {
    let out = compile_and_run(
        r#"<?php
function poke() {
    echo "a";
    return false;
}

function tap() {
    echo "b";
    return false;
}

if (poke()) {
    strlen("abc");
} elseif (tap()) {
    strlen("def");
}

echo "!";
"#,
    );

    assert_eq!(out, "ab!");
}

/// Verifies that code after an `if/else` with a `return` in one branch sinks into the
/// fallthrough branch. Confirms "abc!" (true→"a" return; false→"b" fallthrough + "c").
#[test]
fn test_dead_code_elimination_sinks_tail_into_if_fallthrough_branch() {
    let out = compile_and_run(
        r#"<?php
function run(bool $flag) {
    if ($flag) {
        echo "a";
        return;
    } else {
        echo "b";
    }
    echo "c";
}

run(true);
run(false);
echo "!";
"#,
    );

    assert_eq!(out, "abc!");
}

/// Verifies that equivalent `if/else` bodies joined by short-circuit guards are merged and
/// dead branches dropped. Confirms "aX|cdY" where both paths with `true` guards produce "X".
#[test]
fn test_dead_code_elimination_merges_identical_if_chain_tail_with_short_circuit() {
    let out = compile_and_run(
        r#"<?php
function step($label, $ret) {
    echo $label;
    return $ret;
}
if (step("a", true)) {
    echo "X";
} else {
    if (step("b", true)) {
        echo "Y";
    } else {
        echo "X";
    }
}
echo "|";
if (step("c", false)) {
    echo "X";
} else {
    if (step("d", true)) {
        echo "Y";
    } else {
        echo "X";
    }
}
"#,
    );

    assert_eq!(out, "aX|cdY");
}

/// Regression: tail-sinking must NOT duplicate a hoisted declaration that follows
/// an `if`. A `function` declaration is position-independent and emits a global
/// symbol; sinking it into every branch (here 2^2 copies for two runtime-`if`s)
/// previously produced duplicate `_fn_c` symbols and failed the assembler.
/// `$argc`-conditioned `if`s keep the branches runtime-live so they reach DCE.
#[test]
fn test_dead_code_elimination_does_not_duplicate_function_after_if() {
    let out = compile_and_run(
        r#"<?php
if ($argc > 100) { echo "x"; }
if ($argc > 200) { echo "y"; }
function c() { return 7; }
echo c();
"#,
    );

    assert_eq!(out, "7");
}

/// Regression: tail-sinking must NOT sink a tail that itself contains control
/// flow (`if`/`switch`/`try`/loops) into the branches of a preceding `if`.
/// `stmts_contain_control_flow` (`src/optimize/control/dce.rs`) disables
/// tail-sinking in that case; sinking a `for` loop into every branch of two
/// sequential runtime-live `if`s would duplicate the loop repeatedly (the same
/// exponential-growth shape that the sibling declaration-duplication test
/// above guards for hoisted declarations) instead of leaving it to run once
/// after the `if` chain falls through. `$argc`-conditioned `if`s keep both
/// branches runtime-live so they reach DCE without being constant-folded away.
#[test]
fn test_dead_code_elimination_does_not_sink_control_flow_tail_into_if_branches() {
    let out = compile_and_run(
        r#"<?php
if ($argc > 100) { echo "x"; }
if ($argc > 200) { echo "y"; }
for ($i = 0; $i < 3; $i++) {
    echo "L";
}
echo "!";
"#,
    );

    assert_eq!(out, "LLL!");
}

/// Regression: tail-sinking must NOT sink a property read on a nullable receiver into the
/// branch arms. The read was checked against the joined `C|null` type, but the arm that set
/// the local to `null` holds a `Void` receiver, which property lowering cannot read
/// (`prop_get for receiver PHP type Void`); the `nullable_property_read_sites` veto
/// (`CheckResult::nullable_property_read_sites`, the fourth `eliminate_dead_code` argument,
/// documented in `docs/internals/the-optimizer.md`) keeps the tail after the branch so the
/// read observes the joined `C|null` and matches PHP (#2699, both the original shape and the
/// mirror where a branch nulls an object). Function parameters keep both branches
/// runtime-live so the tail reaches DCE without being constant-folded away. Confirms
/// "1||NULL\nint(1)\n": the object path reads the property, the null path yields null.
#[test]
fn test_dead_code_elimination_keeps_nullable_property_read_after_the_branch() {
    let out = compile_and_run(
        r#"<?php
class TailProp { public int $n = 1; }

function read_after_if(bool $flag): void {
    $c = null;
    if ($flag) {
        $c = new TailProp();
    }
    echo $c->n;
}

function read_nulled_after_if(bool $flag): void {
    $c = new TailProp();
    if ($flag) {
        $c = null;
    }
    var_dump($c->n);
}

read_after_if(true);
echo "|";
read_after_if(false);
echo "|";
read_nulled_after_if(true);
read_nulled_after_if(false);
"#,
    );

    assert_eq!(out, "1||NULL\nint(1)\n");
}
