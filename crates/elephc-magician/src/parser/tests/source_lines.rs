//! Purpose:
//! Covers the source lines a parsed fragment carries for runtime diagnostics.
//!
//! Called from:
//! - `cargo test -p elephc-magician source_lines`.
//!
//! Key details:
//! - The other parser tests omit these markers to compare the shape of a program alone.

use crate::eval_ir::{EvalConst, EvalExpr, EvalStmt};
use crate::parser::parse_fragment;

/// Returns the statements of a fragment that must parse.
fn statements(source: &str) -> Vec<EvalStmt> {
    parse_fragment(source.as_bytes()).expect(source).statements().to_vec()
}

/// Builds the read of one variable.
fn load(name: &str) -> EvalExpr {
    EvalExpr::LoadVar(name.to_owned())
}

/// A fragment written on its first line carries no marker.
#[test]
fn single_line_fragments_carry_no_marker() {
    assert_eq!(statements("echo $a; echo $b;"), [EvalStmt::Echo(load("a")), EvalStmt::Echo(load("b"))]);
}

/// Every statement of a longer fragment follows its line, inside blocks as well.
#[test]
fn statements_follow_their_line() {
    let parsed = statements("\necho $a;\nif ($b) {\n  echo $c;\n}");
    let [EvalStmt::Line(2), EvalStmt::Echo(_), EvalStmt::Line(3), EvalStmt::If { condition, then_branch, .. }] =
        parsed.as_slice() else { panic!("{parsed:?}") };
    assert_eq!(*condition, load("b"));
    assert_eq!(*then_branch, [EvalStmt::Line(4), EvalStmt::Echo(load("c"))]);
}

/// An operand on another line keeps it for the operator, as `CG(zend_lineno)` does in PHP, and
/// a variable on the left is only read there.
#[test]
fn an_operand_on_another_line_leaves_it_current() {
    let parsed = statements("$x = $a .\n 'x';");
    let [EvalStmt::Line(1), EvalStmt::StoreVar { value, .. }] = parsed.as_slice() else { panic!("{parsed:?}") };
    let EvalExpr::Binary { left, right, .. } = value else { panic!("{value:?}") };
    assert_eq!(**left, EvalExpr::AtLine { line: 2, keep: false, value: Box::new(load("a")) });
    assert_eq!(**right, EvalExpr::AtLine {
        line: 2, keep: true, value: Box::new(EvalExpr::Const(EvalConst::String("x".to_owned()))),
    });
}

/// Call arguments keep their expression bare, so by-reference parameters still recognize it.
#[test]
fn call_arguments_carry_their_line_beside_the_expression() {
    let parsed = statements("foo($a,\n  $b,\n);");
    let [EvalStmt::Line(1), EvalStmt::Expr(EvalExpr::Call { args, .. })] = parsed.as_slice()
        else { panic!("{parsed:?}") };
    assert_eq!(args.iter().map(|arg| (arg.value().clone(), arg.line())).collect::<Vec<_>>(), [
        (load("a"), None), (load("b"), Some(2)),
    ]);
}

/// Each call of a chain names the line of its own arrow, and a condition its own line, since a
/// loop evaluates it again after the last line of its body.
#[test]
fn chained_calls_and_loop_conditions_name_their_line() {
    let parsed = statements("$a\n  ->b()\n  ->c();\nwhile ($d) {\n  $e();\n}");
    let [EvalStmt::Line(1), EvalStmt::Expr(EvalExpr::AtLine { line: 3, value, .. }), EvalStmt::Line(4),
        EvalStmt::While { condition, .. }] = parsed.as_slice() else { panic!("{parsed:?}") };
    let EvalExpr::MethodCall { object, .. } = value.as_ref() else { panic!("{value:?}") };
    assert!(matches!(object.as_ref(), EvalExpr::AtLine { line: 2, keep: false, .. }), "{object:?}");
    assert_eq!(*condition, EvalExpr::AtLine { line: 4, keep: true, value: Box::new(load("d")) });
}

/// Constant expressions are validated by shape, so they stay free of markers.
#[test]
fn constant_expressions_carry_no_marker() {
    let parsed = statements("const ITEMS = 1\n  + 2;\nclass K {\n  const A = [\n    1,\n    self::B,\n  ];\n}");
    assert!(!format!("{parsed:?}").contains("AtLine"), "{parsed:?}");
}
