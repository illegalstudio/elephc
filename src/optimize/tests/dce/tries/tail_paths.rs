//! Purpose:
//! Regression tests for optimizer dce tries tail_paths behavior over parser AST fixtures.
//! Documents the pass contracts that must survive control-flow, effect, and scalar rewrites.
//!
//! Called from:
//! - `crate::optimize::tests` through Rust's test harness
//!
//! Key details:
//! - Fixtures are intentionally small and structural; expected AST equality captures observable optimizer semantics.

use super::*;

/// Verifies that DCE does not eliminate statements that follow a `try` block when the
/// try has no强制性 finally body and control can fall through past it. Statements
/// after a fallthrough try must be preserved because execution reaches them unconditionally.
#[test]
fn test_eliminate_dead_code_keeps_statements_after_fallthrough_try() {
    let program = vec![Stmt::new(
        StmtKind::FunctionDecl {
            name: "answer".into(),
            type_params: Vec::new(),
            params: Vec::new(),
            param_attributes: Vec::new(),
            variadic: None,
            variadic_by_ref: false,
            variadic_type: None,
            return_type: None,
            by_ref_return: false,
            body: vec![
                Stmt::new(
                    StmtKind::Try {
                        try_body: vec![Stmt::echo(Expr::int_lit(7))],
                        catches: vec![crate::parser::ast::CatchClause {
                            exception_type_args: Vec::new(),
                            exception_types: vec!["Exception".into()],
                            variable: Some("e".into()),
                            body: vec![Stmt::new(
                                StmtKind::Return(Some(Expr::int_lit(8))),
                                Span::dummy(),
                            )],
                        }],
                        finally_body: None,
                    },
                    Span::dummy(),
                ),
                Stmt::echo(Expr::int_lit(9)),
            ],
        },
        Span::dummy(),
    )];

    let eliminated = eliminate_dead_code(program);

    let StmtKind::FunctionDecl { body, .. } = &eliminated[0].kind else {
        panic!("expected function");
    };
    assert_eq!(body.len(), 2);
    assert_eq!(body[1], Stmt::echo(Expr::int_lit(9)));
}

/// Verifies that DCE sinks a tail statement (echo) into the try body when the try has no catch
/// that can interrupt control flow. A call that may throw followed by a fallthrough statement
/// means the tail can be reached via the non-exception path, so DCE rewrites the try to include
/// the tail as a sinked statement while the potentially-throwing call remains in the try body.
#[test]
fn test_eliminate_dead_code_sinks_tail_into_try_fallthrough_paths() {
    let may_throw = Expr::new(
        ExprKind::FunctionCall {
            name: Name::unqualified("may_throw"),
            args: Vec::new(),
        },
        Span::dummy(),
    );
    let program = vec![Stmt::new(
        StmtKind::FunctionDecl {
            name: "main".into(),
            type_params: Vec::new(),
            params: Vec::new(),
            param_attributes: Vec::new(),
            variadic: None,
            variadic_by_ref: false,
            variadic_type: None,
            return_type: None,
            by_ref_return: false,
            body: vec![
                Stmt::new(
                    StmtKind::Try {
                        try_body: vec![
                            Stmt::new(StmtKind::ExprStmt(may_throw), Span::dummy()),
                            Stmt::echo(Expr::int_lit(7)),
                        ],
                        catches: vec![crate::parser::ast::CatchClause {
                            exception_type_args: Vec::new(),
                            exception_types: vec!["Exception".into()],
                            variable: Some("e".into()),
                            body: vec![Stmt::new(
                                StmtKind::Return(Some(Expr::int_lit(8))),
                                Span::dummy(),
                            )],
                        }],
                        finally_body: None,
                    },
                    Span::dummy(),
                ),
                Stmt::echo(Expr::int_lit(9)),
            ],
        },
        Span::dummy(),
    )];

    let eliminated = eliminate_dead_code(program);

    let StmtKind::FunctionDecl { body, .. } = &eliminated[0].kind else {
        panic!("expected function");
    };
    assert_eq!(
        body,
        &vec![Stmt::new(
            StmtKind::Try {
                try_body: vec![
                    Stmt::new(
                        StmtKind::ExprStmt(Expr::new(
                            ExprKind::FunctionCall {
                                name: Name::unqualified("may_throw"),
                                args: Vec::new(),
                            },
                            Span::dummy(),
                        )),
                        Span::dummy(),
                    ),
                    Stmt::echo(Expr::int_lit(7)),
                    Stmt::echo(Expr::int_lit(9)),
                ],
                catches: vec![crate::parser::ast::CatchClause {
                    exception_type_args: Vec::new(),
                    exception_types: vec!["Exception".into()],
                    variable: Some("e".into()),
                    body: vec![Stmt::new(
                        StmtKind::Return(Some(Expr::int_lit(8))),
                        Span::dummy(),
                    )],
                }],
                finally_body: None,
            },
            Span::dummy(),
        )]
    );
}

/// Runs DCE over `source` and returns the body of its last function declaration.
fn dce_last_function_body(source: &str) -> Vec<Stmt> {
    let tokens = crate::lexer::tokenize(source).expect("tokenize try-tail fixture");
    let program = crate::parser::parse(&tokens).expect("parse try-tail fixture");
    let mut eliminated = eliminate_dead_code(program);
    let StmtKind::FunctionDecl { body, .. } = eliminated.pop().expect("function fixture").kind else {
        panic!("expected function");
    };
    body
}

/// A tail that may throw stays after the `try`, because the catches do not guard it.
#[test]
fn test_eliminate_dead_code_keeps_throwing_tail_outside_try_body() {
    let body = dce_last_function_body(
        "<?php function main() { try { may_throw(); } catch (Exception $e) { return; } may_throw(); }",
    );

    assert_eq!(body.len(), 2);
    let StmtKind::Try { try_body, .. } = &body[0].kind else {
        panic!("expected try");
    };
    assert_eq!(try_body.len(), 1);
    assert!(matches!(body[1].kind, StmtKind::ExprStmt(_)));
}

/// A tail after a `switch` stays there when a case ends in a `try` that cannot take it: a
/// throwing tail would meet the wrong catches, and any tail would run before the `finally`.
#[test]
fn test_eliminate_dead_code_keeps_switch_tail_outside_case_try() {
    for (handler, tail, kept) in [
        ("catch (Exception $e) { break; }", "may_throw();", 2),
        ("catch (Exception $e) { break; } finally { echo 'f'; }", "echo 't';", 2),
        ("catch (Exception $e) { break; }", "echo 't';", 1),
    ] {
        let body = dce_last_function_body(&format!(
            "<?php function main($k) {{ switch ($k) {{ case 1: try {{ may_throw(); break; }} {handler} default: echo 'd'; }} {tail} }}",
        ));
        assert_eq!(body.len(), kept, "{handler} {tail}");
    }
}
