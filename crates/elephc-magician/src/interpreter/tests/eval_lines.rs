//! Purpose:
//! Tests the eval source-line plumbing: the `EvalStmt::Line` markers the production entry
//! inserts, their execution, and the save/restore of the native diagnostic site.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.
//!
//! Key details:
//! - The tests read the thread-local stand-in for the native site words (`crate::diag_site`).
//! - `parse_fragment` stays marker-free: exact-statement parser tests depend on it.

use super::super::*;
use super::support::*;
use crate::eval_ir::EvalStmt;

/// The production parse inserts one marker per executable statement line; the plain parse none.
#[test]
fn line_markers_are_inserted_only_by_the_production_parse() {
    let source = b"$a = 1;\n$b = 2; $c = 3;\n\necho $a;\n";
    let plain = crate::parser::parse_fragment(source).expect("parse");
    assert!(!plain.statements().iter().any(|stmt| matches!(stmt, EvalStmt::Line(_))));
    let marked = crate::parser::parse_fragment_with_lines(source).expect("parse");
    let lines: Vec<u32> = marked.statements().iter().filter_map(|stmt| match stmt {
        EvalStmt::Line(line) => Some(*line),
        _ => None,
    }).collect();
    assert_eq!(lines, [1, 2, 4], "two statements on one line share one marker");
}

/// Declarations carry no marker: they run no code at their own line.
#[test]
fn declarations_are_not_marked() {
    let marked = crate::parser::parse_fragment_with_lines(b"function f() { return 1; }\n$a = f();\n")
        .expect("parse");
    let markers = marked.statements().iter().filter(|stmt| matches!(stmt, EvalStmt::Line(_))).count();
    assert_eq!(markers, 1);
}

/// Running the markers publishes each statement's line, and the fragment's own file when set.
#[test]
fn executing_markers_publishes_the_line_and_the_run_restores_the_caller_site() {
    let program = crate::parser::parse_fragment_with_lines(b"$a = 1;\n\n$b = 2;\n").expect("parse");
    let mut context = ElephcEvalContext::new();
    context.set_call_site("/tmp/outer.php", "/tmp", 9);
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    let before = crate::diag_site::site_for("/tmp/caller.php", 9);
    crate::diag_site::publish(before);

    let result = context.with_eval_site(|context| {
        let site = crate::diag_site::current();
        assert_eq!(site.line, 9, "entry keeps the call-site line until the first marker");
        let outcome = execute_program_with_context(context, &program, &mut scope, &mut values);
        let after = crate::diag_site::current();
        assert_eq!(after.line, 3, "the last marker's line stays published");
        assert_eq!(
            context.diagnostic_location(),
            ("/tmp/outer.php(9) : eval()'d code".to_string(), 3)
        );
        outcome
    });
    result.expect("execute");
    assert_eq!(crate::diag_site::current(), before, "the caller's site returns on exit");
}

/// An error return inside the run still restores the caller's site.
#[test]
fn the_site_is_restored_when_the_run_fails() {
    let mut context = ElephcEvalContext::new();
    context.set_call_site("/tmp/outer.php", "/tmp", 4);
    let before = crate::diag_site::site_for("/tmp/caller.php", 4);
    crate::diag_site::publish(before);
    let result: Result<(), EvalStatus> = context.with_eval_site(|context| {
        context.publish_site_line(8);
        Err(EvalStatus::RuntimeFatal)
    });
    assert!(result.is_err());
    assert_eq!(crate::diag_site::current(), before);
}
