//! Purpose:
//! Checks the checker's binding decisions for `for` initializers and reused numeric counters.
//!
//! Called from:
//! - The diagnostic integration test root.
//!
//! Key details:
//! - A `for` initializer runs unconditionally, so it binds at the statement's depth.
//! - A compatible reassignment between two different numeric types re-binds silently, for
//!   storage only, and only when the assigned value cannot borrow the old binding's cell.

use super::*;

/// Returns the local names re-bound at any recorded retype site of `result`.
fn rebound_names(result: &elephc::types::CheckResult) -> Vec<String> {
    let mut names: Vec<String> = result
        .local_retype_sites
        .values()
        .flat_map(|names| names.iter().cloned())
        .collect();
    names.sort();
    names
}

/// A `for` counter retyped after its loop warns like the same assignment written before it.
///
/// The initializer used to be checked at the loop body's conditional depth, so this valid PHP
/// failed with `cannot reassign $i from int|float to string` while the hoisted form compiled.
#[test]
fn test_for_initializer_counter_retypes_after_the_loop() {
    expect_warning(
        "<?php for ($i = 0; $i < $argc; $i++) {} $i = \"done\"; echo $i;",
        "changes type from int|float to string",
    );
}

/// A straight-line `unset` after the loop now ends the counter binding the initializer created.
#[test]
fn test_for_initializer_counter_is_killed_by_a_later_unset() {
    let result = check_source_full(
        "<?php for ($i = 0; $i < $argc; $i++) {} unset($i); $i = \"fresh\"; echo $i;",
    )
    .expect("a killed counter re-binds at any type");
    assert_eq!(result.local_bind_kill_sites.len(), 1, "{:?}", result.local_bind_kill_sites);
    assert!(
        !result.warnings.iter().any(|warning| warning.message.contains("changes type")),
        "the binding after a kill is fresh, not a retype: {:?}",
        result.warnings
    );
}

/// A counter reused by a later loop with a checked `int - int` seed gets its own binding there.
#[test]
fn test_reused_numeric_counter_records_a_silent_storage_rebind() {
    let result = check_source_full(
        "<?php function f(int $n): int { $s = 0; \
         for ($i = 0; $i < $n; $i++) { $s += 1; } \
         for ($i = $n - 1; $i >= 0; $i--) { $s += 1; } \
         return $s; } echo f($argc);",
    )
    .expect("reused counter must type-check");
    assert_eq!(rebound_names(&result), vec!["i".to_string()]);
    assert!(
        !result.warnings.iter().any(|warning| {
            warning.message.contains("changes type")
                || warning.message.contains("incompatible types")
        }),
        "a storage-only re-bind files no binding diagnostic: {:?}",
        result.warnings
    );
}

/// The storage-only re-bind is not a retype, so `--strict-locals` accepts it.
#[test]
fn test_reused_numeric_counter_compiles_under_strict_locals() {
    expect_no_error_strict(
        "<?php function f(int $n): int { $s = 0; \
         for ($i = 0; $i < $n; $i++) { $s += 1; } \
         for ($i = $n - 1; $i >= 0; $i--) { $s += 1; } \
         return $s; } echo f($argc);",
    );
}

/// No re-bind where the value may still borrow the old cell, where both bindings are already
/// boxed, where a conditional binding remains live at the join, or for a parameter, whose argument value
/// backtrace frames read from its first slot.
#[test]
fn test_numeric_storage_rebind_preserves_incoming_and_live_bindings() {
    for source in [
        // A parameter keeps one slot, so `debug_backtrace()` reports its current value.
        "<?php function f(int $n): int { $n = $n - 1; return (int) $n; } echo f($argc);",
        // A ternary may evaluate to the old binding itself.
        "<?php function f(int $n): int { for ($i = 0; $i < $n; $i++) {} \
         $i = $n > 3 ? $i : $n - 1; return (int) $i; } echo f($argc);",
        // Both bindings are `mixed`: they share a representation anyway.
        "<?php function f(int $n): int { for ($i = $n - 1; $i >= 0; $i--) {} \
         for ($i = $n - 2; $i >= 0; $i--) {} return (int) $i; } echo f($argc);",
        // A read after the conditional keeps both loop bindings shared at the join.
        "<?php function f(int $n): int { if ($n > 0) { for ($i = 0; $i < $n; $i++) {} \
         for ($i = $n - 1; $i >= 0; $i--) {} } return (int) $i; } echo f($argc);",
    ] {
        let result = check_source_full(source)
            .unwrap_or_else(|error| panic!("fixture must type-check: {}\n{source}", error.message));
        assert!(
            result.local_retype_sites.is_empty(),
            "no re-bind may be recorded: {:?} for {source}",
            result.local_retype_sites
        );
    }
}

/// Dead numeric regions inside a conditional may use separate storage without escaping the join.
#[test]
fn test_numeric_storage_rebind_accepts_dead_conditional_regions() {
    let result = check_source_full(
        "<?php function f(int $n): int { if ($n > 0) { for ($i = 0; $i < $n; $i++) {} \
         for ($i = $n - 1; $i >= 0; $i--) {} } return 0; } echo f($argc);",
    ).expect("dead conditional regions must type-check");
    assert_eq!(rebound_names(&result), vec!["i".to_owned()]);
}

/// A counter re-seeded from a packed field after an intervening conditional stays compatible.
///
/// The field read was not a non-null store proof, so the store kept the counter's missing-binding
/// null and failed with `cannot reassign $row from int|float to int|null`. Covers buffer element,
/// `ptr<T>` and embedded record receivers plus a narrow integer width.
#[test]
fn test_packed_field_counter_reinitializes_after_a_conditional() {
    for seed in ["$cells[$box]->first", "$p->first", "$cells[$box]->span->lo", "$cells[$box]->small"] {
        let source = format!(
            "<?php packed class Span {{ public int $lo; }} \
             packed class Cell {{ public int $first; public int $last; public u16 $small; public Span $span; }} \
             function probe(int $count, bool $flag): void {{ \
             $cells = buffer_new<Cell>(1); $p = ptr_cast<Cell>(ptr_null()); \
             for ($box = 0; $box < $count; $box++) {{ \
             for ($row = {seed}; $row <= $cells[$box]->last; $row++) {{}} }} \
             if ($flag) {{ echo \"\"; }} \
             for ($box = $count - 1; $box >= 0; $box--) {{ \
             for ($row = {seed}; $row <= $cells[$box]->last; $row++) {{}} }} \
             buffer_free($cells); }} probe(1, true);"
        );
        check_source(&source).unwrap_or_else(|error| panic!("{source}: {error}"));
    }
}

/// A finished `int|float` counter given a string at a site that could take a fresh binding is a
/// retype: the default warns and re-binds, and `--strict-locals` keeps the hard error rather
/// than widening the local to `mixed` silently.
#[test]
fn test_counter_retyped_to_string_stays_an_error_under_strict_locals() {
    let source = "<?php for ($i = 0; $i < $argc; $i++) {} $i = \"done\"; echo $i;";
    expect_warning(source, "changes type from int|float to string");
    expect_error_strict(source, "cannot reassign $i from int|float to string");
}

/// A declared local binds like a parameter, so a loop store of another kind is still refused
/// rather than widening its storage: `int $x` given a float, and `int|float $x` given a
/// string. The loop widening contract and the `int|float` to `mixed` retype both skip it.
#[test]
fn test_declared_local_loop_store_of_another_kind_stays_an_error() {
    expect_error(
        "<?php function f(int $n) { int $x = 1; for ($i = 0; $i < $n; $i++) { $x += 1.5; } \
         return $x; } echo f($argc);",
        "cannot reassign $x from int to float; a typed local binds like a parameter",
    );
    expect_error(
        "<?php function f(int $n) { int|float $x = 1; for ($i = 0; $i < $n; $i++) { $x = \"s\"; } \
         return $x; } echo f($argc);",
        "cannot reassign $x from int|float to string",
    );
}
