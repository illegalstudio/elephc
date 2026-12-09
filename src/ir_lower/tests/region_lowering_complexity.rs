//! Purpose:
//! Counter-based complexity test for the array-representation fixed point of EIR lowering.
//!
//! Called from:
//! - The AST-to-EIR unit test module.
//!
//! Key details:
//! - Counts region lowerings (`repr_fixpoint::region_lowerings`) instead of timing them, so the
//!   assertion is deterministic.
//! - A closure body is lowered in a fresh context; inside a speculative discovery pass it must
//!   inherit the speculation, or each nesting level doubles the work of the level above.

use crate::ir_lower::stmt::repr_fixpoint::region_lowerings;

/// Builds a function whose body nests `depth` closures, each owning a widening array local.
fn nested_closure_source(depth: usize) -> String {
    fn level(n: usize, depth: usize) -> String {
        let a = format!("$a{n}");
        let inner = if n < depth { level(n + 1, depth) } else { "return 1;".to_string() };
        // The `if` is one region that converts `{a}` AND holds the next closure, so the closure
        // body is lowered inside the region's speculative pass and again in its real pass.
        format!(
            "{a} = [1, 2]; if ($argc > 0) {{ {a}[0] = \"s\"; $f{n} = function () use ($argc) {{ {inner} }}; $f{n}(); }} return count({a});"
        )
    }
    format!("<?php function outer($argc) {{ {} }} echo outer($argc);", level(0, depth))
}

/// Returns the region lowerings spent lowering a program that nests `depth` closures.
fn lowerings_for(depth: usize) -> usize {
    let before = region_lowerings();
    let _ = super::lower_source(&nested_closure_source(depth));
    region_lowerings() - before
}

/// Region lowerings grow linearly, not exponentially, with closure nesting depth.
#[test]
fn closure_nesting_does_not_multiply_region_lowerings() {
    let counts: Vec<usize> = (1..=6).map(lowerings_for).collect();
    eprintln!("region lowerings by depth: {counts:?}");
    // Each level is lowered once per enclosing fixed point (quadratic in the worst case), so the
    // per-level increment grows by a constant. Doubling work per level made it double instead.
    let deltas: Vec<usize> = counts.windows(2).map(|window| window[1] - window[0]).collect();
    for pair in deltas.windows(2) {
        assert!(
            pair[1] * 3 <= pair[0] * 4,
            "region lowerings grow exponentially with closure depth: {counts:?}"
        );
    }
}

/// Builds a program with `classes` unrelated classes and `calls` guarded calls of one method.
fn guarded_call_source(classes: usize, calls: usize) -> String {
    let mut source = String::from("<?php class Base { public function m(int $x): int { return $x; } }\n");
    for index in 0..classes {
        source.push_str(&format!("class Other{index} {{ public function n(int $x): int {{ return $x; }} }}\n"));
    }
    source.push_str("function run(mixed $v) { $o = new Base; $t = 0;\n");
    for _ in 0..calls {
        source.push_str("$t += $o->m($v);\n");
    }
    source.push_str("return $t; }\necho run($argc);\n");
    source
}

/// The override check behind a guarded scalar parameter scans the class table once per declaring
/// class, not once per call argument.
#[test]
fn guarded_scalar_param_override_scan_is_shared_by_calls() {
    use crate::ir_lower::module_index::CLASS_SCAN_PROBES as RELATED_CLASS_PROBES;
    let probes_for = |calls: usize| {
        let before = RELATED_CLASS_PROBES.with(|probes| probes.get());
        let _ = super::lower_source(&guarded_call_source(40, calls));
        RELATED_CLASS_PROBES.with(|probes| probes.get()) - before
    };
    let few = probes_for(2);
    let many = probes_for(40);
    eprintln!("override scan probes: 2 calls {few}, 40 calls {many}");
    assert!(few > 0, "the guarded call must reach the override check");
    assert_eq!(few, many, "the class table is rescanned per call instead of per declaring class");
}

/// Builds a function with `locals` live locals and `ternaries` ternary expressions.
fn ternary_source(locals: usize, ternaries: usize) -> String {
    let mut source = String::from("<?php function run(int $v) {\n");
    for index in 0..locals {
        source.push_str(&format!("$v{index} = $v + {index};\n"));
    }
    for index in 0..ternaries {
        source.push_str(&format!("$t{index} = $v > {index} ? $v1 : $v2;\n"));
    }
    source.push_str("return $v0; }\necho run($argc);\n");
    source
}

/// A branch snapshot of the local types is a counted reference: a ternary copies the table at
/// most for its own arm writes, not once per snapshot it takes (split, arm entry, arm exit).
#[test]
fn ternary_branch_snapshots_do_not_copy_the_local_type_table_each() {
    use crate::ir_lower::context::LOCAL_TYPE_ENTRIES_COPIED;
    let copied_for = |ternaries: usize| {
        let before = LOCAL_TYPE_ENTRIES_COPIED.with(|copied| copied.get());
        let _ = super::lower_source(&ternary_source(60, ternaries));
        LOCAL_TYPE_ENTRIES_COPIED.with(|copied| copied.get()) - before
    };
    let none = copied_for(0);
    let many = copied_for(40);
    eprintln!("local type entries copied: 0 ternaries {none}, 40 ternaries {many}");
    // Measured: 87 entries with no ternary and 8167 with 40 when each arm rewrote the hidden
    // temporary's unchanged type (two copies of a ~100 entry table per ternary); an unchanged
    // type is no longer rewritten, so the ternaries add no copy at all. The slack allows a few.
    assert!(
        many - none <= 2 * 100,
        "branch snapshots deep-copy the type table: {none} vs {many}"
    );
}

/// Builds a program with `classes` unrelated classes and `writes` property assignments.
fn property_write_source(classes: usize, writes: usize) -> String {
    let mut source = String::from("<?php class Base { }\n");
    for index in 0..classes {
        source.push_str(&format!("class Other{index} {{ public int $n = 0; }}\n"));
    }
    source.push_str("function run(int $v) { $o = new Base; for ($i = 0; $i < $v; $i++) {\n");
    for index in 0..writes {
        source.push_str(&format!("$o->p{index} = $i; $k{index} = $i;\n"));
    }
    source.push_str("} return 1; }\necho run($argc);\n");
    source
}

/// Magic accessor lookups and loop-storage contract lookups read their module tables once, not
/// once per property write or assignment.
#[test]
fn accessor_and_loop_contract_lookups_share_one_module_index() {
    use crate::ir_lower::module_index::{CLASS_SCAN_PROBES, TABLE_ENTRIES_SCANNED};
    let measure = |writes: usize| {
        let classes = CLASS_SCAN_PROBES.with(|probes| probes.get());
        let tables = TABLE_ENTRIES_SCANNED.with(|count| count.get());
        let _ = super::lower_source(&property_write_source(40, writes));
        (
            CLASS_SCAN_PROBES.with(|probes| probes.get()) - classes,
            TABLE_ENTRIES_SCANNED.with(|count| count.get()) - tables,
        )
    };
    let (few_classes, few_tables) = measure(2);
    let (many_classes, many_tables) = measure(40);
    eprintln!("module index: 2 writes {few_classes}/{few_tables}, 40 writes {many_classes}/{many_tables}");
    assert!(few_classes > 0, "the property write must reach the accessor lookup");
    assert_eq!(few_classes, many_classes, "the class table is rescanned per property write");
    assert!(
        many_tables <= few_tables + 2 * 40 * 8,
        "loop-contract entries are read per assignment instead of once: {few_tables} vs {many_tables}"
    );
}

/// Builds a function with `locals` live locals and `joins` short-circuit operators over a narrowing.
fn short_circuit_source(locals: usize, joins: usize) -> String {
    let mut source = String::from("<?php class A { public int $n = 1; }\nfunction run(int $v, mixed $o) {\n");
    for index in 0..locals {
        source.push_str(&format!("$v{index} = $v + {index};\n"));
    }
    for index in 0..joins {
        source.push_str(&format!("$t{index} = $o instanceof A && $o->n > {index};\n"));
    }
    source.push_str("return $v0; }\necho run($argc, new A);\n");
    source
}

/// Joining the types after a `&&` / `||` operand looks only at the names the operand wrote, so
/// the work per operator does not grow with the number of locals in the function.
#[test]
fn short_circuit_join_does_not_scan_every_local() {
    use crate::ir_lower::context::LOCAL_TYPE_JOIN_SCANNED;
    let scanned_for = |locals: usize| {
        let before = LOCAL_TYPE_JOIN_SCANNED.with(|scanned| scanned.get());
        let _ = super::lower_source(&short_circuit_source(locals, 30));
        LOCAL_TYPE_JOIN_SCANNED.with(|scanned| scanned.get()) - before
    };
    let few = scanned_for(10);
    let many = scanned_for(400);
    eprintln!("short-circuit join entries examined: 10 locals {few}, 400 locals {many}");
    assert!(many <= few + 60, "the join scales with the local count: {few} vs {many}");
}

/// The runtime-feature scan builds one callable-reachability analysis per function that needs one,
/// not one per optional runtime family it asks about.
#[test]
fn runtime_feature_scan_shares_one_callable_analysis_per_function() {
    use crate::ir_lower::program::runtime_features::{scan_lowered_runtime_features, CALLABLE_ANALYSES_BUILT};
    let mut source = String::from("<?php\n");
    for index in 0..10 {
        source.push_str(&format!("function f{index}($cb) {{ return array_map($cb, [1, 2]); }}\n"));
    }
    source.push_str("echo count(f0($argc > 0 ? 'abs' : 'intval'));\n");
    let module = super::lower_source(&source);
    let before = CALLABLE_ANALYSES_BUILT.with(|built| built.get());
    let _ = scan_lowered_runtime_features(&module);
    let built = CALLABLE_ANALYSES_BUILT.with(|built| built.get()) - before;
    eprintln!("callable analyses built: {built} for 10 functions taking a callable");
    assert!(built > 0, "the fixture must reach the callable analysis");
    // Ten functions take a callable; asking each of the four optional families used to build the
    // analysis four times per function.
    assert!(built <= 11, "more than one callable analysis per function: {built}");
}
