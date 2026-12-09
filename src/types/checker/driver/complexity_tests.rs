//! Purpose:
//! Counter-based complexity gates for the type checker driver and its dynamic-property recording.
//!
//! Called from:
//! - The `driver` unit test module through `cargo test`.
//!
//! Key details:
//! - Counters are thread-local, so parallel tests do not disturb each other.
//! - Each gate compares a small and a large program and fails when the work grows with the size
//!   of the program instead of staying bounded by the number of checker passes or scopes.

use crate::codegen_support::platform::{Arch, Platform, Target};

/// Type-checks `source` on the macOS target and returns whether it passed.
fn check(source: &str) -> bool {
    let tokens = crate::lexer::tokenize(source).expect("tokenize fixture");
    let program = crate::parser::parse(&tokens).expect("parse fixture");
    crate::types::checker::check_types(&program, Target::new(Platform::MacOS, Arch::AArch64)).is_ok()
}

/// `count` classes and `count` runtime-name writes (`$o->{$k} = v`) through a `mixed` receiver.
fn runtime_name_writes(count: usize) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..count {
        source.push_str(&format!("class R{index} {{ public $v = {index}; }}\n"));
    }
    source.push_str("function put(mixed $o, string $k): void {\n");
    for index in 0..count {
        source.push_str(&format!("    $o->{{$k}} = {index};\n"));
    }
    source.push_str("}\nput(new R0(), 'v');\n");
    source
}

/// Whole-table scans made by runtime-name writes while checking `source`.
fn mixed_receiver_scans(source: &str) -> u64 {
    crate::types::checker::MIXED_RECEIVER_MUTATION_SCANS.with(|count| count.set(0));
    assert!(check(source), "fixture must type-check");
    crate::types::checker::MIXED_RECEIVER_MUTATION_SCANS.with(|count| count.get())
}

/// Every runtime-name write through a boxed receiver recorded the whole class table again; the
/// recorded sites depend only on the scope and the table, so the scan runs once per scope.
#[test]
fn runtime_name_mixed_receiver_writes_scan_once_per_scope() {
    let small = mixed_receiver_scans(&runtime_name_writes(30));
    let large = mixed_receiver_scans(&runtime_name_writes(120));
    assert!(small > 0, "the fixture no longer reaches the runtime-name mutation scan");
    assert!(
        large <= small * 2,
        "runtime-name scans grew with the writes: {small} for 30 writes, {large} for 120"
    );
}

/// `count` functions each guarding a scalar parameter inside a `try`.
fn guarded_calls(count: usize) -> String {
    let mut source = String::from("<?php\nfunction sink(int $x): int { return $x; }\n");
    for index in 0..count {
        source.push_str(&format!(
            "function w{index}(mixed $m): int {{ try {{ return sink($m); }} catch (TypeError $e) {{ return {index}; }} }}\n"
        ));
    }
    source.push_str("echo w0(1);\n");
    source
}

/// Exception summaries are built once per checker pass, never per function or per body, so the
/// number of builds is bounded by the restart rounds and independent of the program size.
#[test]
fn exception_analysis_builds_do_not_grow_with_the_program() {
    let builds = |source: &str| {
        crate::optimize::CHECKER_EXCEPTION_ANALYSIS_BUILDS.with(|count| count.set(0));
        assert!(check(source), "fixture must type-check");
        crate::optimize::CHECKER_EXCEPTION_ANALYSIS_BUILDS.with(|count| count.get())
    };
    let small = builds(&guarded_calls(5));
    let large = builds(&guarded_calls(40));
    assert!(small >= 1, "the fixture no longer builds exception summaries");
    assert!(small <= 3, "restart rounds are bounded by the guarded-site fixed point: {small}");
    assert_eq!(small, large, "exception summary builds grew with the program: {small} vs {large}");
}

/// With the gate requested, the checker runs the reference full restart next to the active
/// strategy and compares the two complete results; today both are the full restart.
#[test]
fn identity_gate_compares_the_active_strategy_with_the_full_restart() {
    crate::types::checker::force_on_this_thread();
    crate::types::checker::GATE_COMPARISONS.with(|count| count.set(0));
    assert!(check(&guarded_calls(3)), "fixture must type-check");
    let comparisons = crate::types::checker::GATE_COMPARISONS.with(|count| count.get());
    assert_eq!(comparisons, 1, "the gate must compare once per check");
}

/// The guard query log records the spans a call-argument probe examines (named-argument values
/// included) and is empty again once taken, so a restart can tell which answers it consumed.
#[test]
fn guard_query_log_records_the_probed_argument_spans() {
    let tokens = crate::lexer::tokenize("<?php f($a, name: $b);").expect("tokenize fixture");
    let program = crate::parser::parse(&tokens).expect("parse fixture");
    let crate::parser::ast::StmtKind::ExprStmt(call) = &program[0].kind else { panic!("expected a call statement") };
    let crate::parser::ast::ExprKind::FunctionCall { args, .. } = &call.kind else { panic!("expected a call") };
    crate::optimize::start_guard_query_log();
    assert!(!crate::optimize::call_has_scalar_guard_arg(args), "nothing is installed");
    let log = crate::optimize::take_guard_query_log();
    assert!(args.iter().all(|arg| log.contains(&arg.span)), "every argument span is probed");
    assert!(crate::optimize::take_guard_query_log().is_empty(), "taking the log empties it");
}
