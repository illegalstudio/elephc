//! Purpose:
//! Regression tests for optimizer normalize try_and_empty behavior over parser AST fixtures.
//! Documents the pass contracts that must survive control-flow, effect, and scalar rewrites.
//!
//! Called from:
//! - `crate::tests` through Rust's test harness
//!
//! Key details:
//! - Fixtures are intentionally small and structural; expected AST equality captures observable optimizer semantics.

#[allow(unused_imports)]

#[allow(unused_imports)]

use super::*;

/// Converts an empty then-body into an ExprStmt of the condition when the
/// condition contains a side-effecting call, preserving observable semantics.
#[test]
fn test_normalize_control_flow_replaces_empty_if_with_effectful_condition_eval() {
    let call = Expr::new(
        ExprKind::FunctionCall {
            name: Name::unqualified("touch"),
            args: Vec::new(),
        },
        Span::dummy(),
    );
    let program = vec![Stmt::new(
        StmtKind::If {
            condition: call.clone(),
            then_body: Vec::new(),
            elseif_clauses: Vec::new(),
            else_body: None,
        },
        Span::dummy(),
    )];

    let pruned = normalize_control_flow(program);

    assert_eq!(
        pruned,
        vec![Stmt::new(StmtKind::ExprStmt(call), Span::dummy())]
    );
}

/// Eliminates an IfDef with both branches empty, yielding zero statements.
#[test]
fn test_normalize_control_flow_drops_empty_ifdef_shell() {
    let program = vec![Stmt::new(
        StmtKind::IfDef {
            symbol: "DEBUG".into(),
            then_body: Vec::new(),
            else_body: Some(Vec::new()),
        },
        Span::dummy(),
    )];

    let pruned = normalize_control_flow(program);

    assert!(pruned.is_empty());
}

/// Converts an empty switch to an ExprStmt of the subject when the
/// subject contains a side-effecting call, preserving observable semantics.
#[test]
fn test_normalize_control_flow_replaces_empty_switch_with_subject_eval() {
    let call = Expr::new(
        ExprKind::FunctionCall {
            name: Name::unqualified("touch"),
            args: Vec::new(),
        },
        Span::dummy(),
    );
    let program = vec![Stmt::new(
        StmtKind::Switch {
            subject: call.clone(),
            cases: Vec::new(),
            default: None,
        },
        Span::dummy(),
    )];

    let pruned = normalize_control_flow(program);

    assert_eq!(
        pruned,
        vec![Stmt::new(StmtKind::ExprStmt(call), Span::dummy())]
    );
}

/// Inlines the finally body when a try has an empty body and a finally clause,
/// dropping the try wrapper entirely.
#[test]
fn test_normalize_control_flow_inlines_empty_try_finally_body() {
    let program = vec![Stmt::new(
        StmtKind::Try {
            try_body: Vec::new(),
            catches: vec![elephc_chopper::syntax::parser::ast::CatchClause {
                exception_type_args: Vec::new(),
                exception_types: vec![Name::unqualified("Exception")],
                variable: Some("e".into()),
                body: vec![Stmt::echo(Expr::int_lit(7))],
            }],
            finally_body: Some(vec![Stmt::echo(Expr::int_lit(9))]),
        },
        Span::dummy(),
    )];

    let pruned = normalize_control_flow(program);

    assert_eq!(pruned, vec![Stmt::echo(Expr::int_lit(9))]);
}

/// Inlines the default body when a switch has no cases and a default clause,
/// dropping the switch wrapper entirely.
#[test]
fn test_normalize_control_flow_inlines_default_only_switch() {
    let program = vec![Stmt::new(
        StmtKind::Switch {
            subject: Expr::var("flag"),
            cases: Vec::new(),
            default: Some(vec![Stmt::echo(Expr::int_lit(9))]),
        },
        Span::dummy(),
    )];

    let pruned = normalize_control_flow(program);

    assert_eq!(pruned, vec![Stmt::echo(Expr::int_lit(9))]);
}

/// When the initial then-body is empty, inverts the condition and nests
/// the elseif chain plus else body inside the new then-body.
#[test]
fn test_normalize_control_flow_nests_elseif_chain_after_empty_head() {
    let program = vec![Stmt::new(
        StmtKind::If {
            condition: Expr::var("a"),
            then_body: Vec::new(),
            elseif_clauses: vec![(
                Expr::var("b"),
                vec![Stmt::echo(Expr::int_lit(7))],
            )],
            else_body: Some(vec![Stmt::echo(Expr::int_lit(9))]),
        },
        Span::dummy(),
    )];

    let pruned = normalize_control_flow(program);

    assert_eq!(
        pruned,
        vec![Stmt::new(
            StmtKind::If {
                condition: Expr::new(
                    ExprKind::Not(Box::new(Expr::var("a"))),
                    Span::dummy(),
                ),
                then_body: vec![Stmt::new(
                    StmtKind::If {
                        condition: Expr::var("b"),
                        then_body: vec![Stmt::echo(Expr::int_lit(7))],
                        elseif_clauses: Vec::new(),
                        else_body: Some(vec![Stmt::echo(Expr::int_lit(9))]),
                    },
                    Span::dummy(),
                )],
                elseif_clauses: Vec::new(),
                else_body: None,
            },
            Span::dummy(),
        )]
    );
}

/// Drops the catch clause when the try body is proven non-throwing,
/// emitting only the try body statements.
#[test]
fn test_normalize_control_flow_inlines_non_throwing_try_catch() {
    let program = vec![Stmt::new(
        StmtKind::Try {
            try_body: vec![Stmt::echo(Expr::int_lit(7))],
            catches: vec![elephc_chopper::syntax::parser::ast::CatchClause {
                exception_type_args: Vec::new(),
                exception_types: vec![Name::unqualified("Exception")],
                variable: Some("e".into()),
                body: vec![Stmt::echo(Expr::int_lit(9))],
            }],
            finally_body: None,
        },
        Span::dummy(),
    )];

    let pruned = normalize_control_flow(program);

    assert_eq!(pruned, vec![Stmt::echo(Expr::int_lit(7))]);
}

/// Emits try body followed by finally body when the try is non-throwing
/// and a finally clause exists, preserving execution order.
#[test]
fn test_normalize_control_flow_inlines_non_throwing_try_finally_fallthrough() {
    let value = Stmt::assign("value", Expr::int_lit(7));
    let program = vec![Stmt::new(
        StmtKind::Try {
            try_body: vec![value.clone()],
            catches: Vec::new(),
            finally_body: Some(vec![Stmt::echo(Expr::int_lit(9))]),
        },
        Span::dummy(),
    )];

    let pruned = normalize_control_flow(program);

    assert_eq!(pruned, vec![value, Stmt::echo(Expr::int_lit(9))]);
}

/// Preserves the full try/finally structure when the try body contains
/// a return, since the finally must still execute on the return path.
#[test]
fn test_normalize_control_flow_keeps_non_throwing_try_finally_with_return() {
    let program = vec![Stmt::new(
        StmtKind::Try {
            try_body: vec![Stmt::new(
                StmtKind::Return(Some(Expr::int_lit(7))),
                Span::dummy(),
            )],
            catches: Vec::new(),
            finally_body: Some(vec![Stmt::echo(Expr::int_lit(9))]),
        },
        Span::dummy(),
    )];

    let pruned = normalize_control_flow(program);

    assert_eq!(pruned.len(), 1);
    assert!(matches!(pruned[0].kind, StmtKind::Try { .. }));
}

/// Folds outer finally into inner try when the inner try body throws
/// and is caught locally, eliminating the outer try wrapper.
#[test]
fn test_normalize_control_flow_folds_outer_finally_into_single_inner_try() {
    let program = vec![Stmt::new(
        StmtKind::Try {
            try_body: vec![Stmt::new(
                StmtKind::Try {
                    try_body: vec![Stmt::new(
                        StmtKind::ExprStmt(Expr::new(
                            ExprKind::Throw(Box::new(Expr::new(
                                ExprKind::NewObject {
                                    class_name: Name::unqualified("A"),
                                    args: Vec::new(),
                                },
                                Span::dummy(),
                            ))),
                            Span::dummy(),
                        )),
                        Span::dummy(),
                    )],
                    catches: vec![elephc_chopper::syntax::parser::ast::CatchClause {
                        exception_type_args: Vec::new(),
                        exception_types: vec![Name::unqualified("A")],
                        variable: Some("e".into()),
                        body: vec![Stmt::echo(Expr::int_lit(7))],
                    }],
                    finally_body: None,
                },
                Span::dummy(),
            )],
            catches: Vec::new(),
            finally_body: Some(vec![Stmt::echo(Expr::int_lit(9))]),
        },
        Span::dummy(),
    )];

    let pruned = normalize_control_flow(program);

    assert_eq!(pruned.len(), 1);
    let StmtKind::Try {
        try_body,
        catches,
        finally_body,
    } = &pruned[0].kind
    else {
        panic!("expected normalized try");
    };
    assert_eq!(
        try_body,
        &vec![Stmt::new(
            StmtKind::ExprStmt(Expr::new(
                ExprKind::Throw(Box::new(Expr::new(
                    ExprKind::NewObject {
                        class_name: Name::unqualified("A"),
                        args: Vec::new(),
                    },
                    Span::dummy(),
                ))),
                Span::dummy(),
            )),
            Span::dummy(),
        )]
    );
    assert_eq!(catches.len(), 1);
    assert_eq!(
        catches[0].exception_types,
        vec![Name::unqualified("A")]
    );
    assert_eq!(catches[0].variable.as_deref(), Some("e"));
    assert_eq!(catches[0].body, vec![Stmt::echo(Expr::int_lit(7))]);
    assert_eq!(finally_body, &Some(vec![Stmt::echo(Expr::int_lit(9))]));
}

/// Hoists non-throwing statements that precede a throwing statement
/// out of the try body, emitting them before the try structure.
#[test]
fn test_normalize_control_flow_hoists_non_throwing_try_prefix() {
    let value = Stmt::assign("value", Expr::int_lit(7));
    let program = vec![Stmt::new(
        StmtKind::Try {
            try_body: vec![
                value.clone(),
                Stmt::new(StmtKind::Throw(Expr::var("boom")), Span::dummy()),
            ],
            catches: vec![elephc_chopper::syntax::parser::ast::CatchClause {
                exception_type_args: Vec::new(),
                exception_types: vec![Name::unqualified("Exception")],
                variable: Some("e".into()),
                body: vec![Stmt::echo(Expr::int_lit(9))],
            }],
            finally_body: None,
        },
        Span::dummy(),
    )];

    let pruned = normalize_control_flow(program);

    assert_eq!(pruned.len(), 2);
    assert_eq!(pruned[0], value);
    assert!(matches!(pruned[1].kind, StmtKind::Try { .. }));
}

/// Hosted echo and print can throw, so each must remain inside its protected region.
#[test]
fn test_normalize_control_flow_keeps_output_inside_try() {
    let print = Stmt::new(
        StmtKind::ExprStmt(Expr::new(
            ExprKind::Print(Box::new(Expr::int_lit(7))),
            Span::dummy(),
        )),
        Span::dummy(),
    );
    for output in [Stmt::echo(Expr::int_lit(7)), print] {
        let program = vec![Stmt::new(
            StmtKind::Try {
                try_body: vec![
                    output.clone(),
                    Stmt::new(StmtKind::Throw(Expr::var("boom")), Span::dummy()),
                ],
                catches: Vec::new(),
                finally_body: Some(vec![Stmt::echo(Expr::int_lit(9))]),
            },
            Span::dummy(),
        )];

        // This fixture declares no native output callback. Preserve the existing profile
        // approximation without claiming that chunked ob_start callbacks cannot throw.
        let native = normalize_control_flow(program.clone());
        assert_eq!(native.len(), 2, "standalone profile retains its existing prefix approximation");
        assert_eq!(native[0], output);
        let pruned = with_hosted_output(true, || normalize_control_flow(program));

        assert_eq!(pruned.len(), 1);
        let StmtKind::Try { try_body, .. } = &pruned[0].kind else {
            panic!("expected protected output");
        };
        assert_eq!(try_body.first(), Some(&output));
    }
}

/// `phpinfo()` and `phpcredits()` print through output handlers that can throw, so a call
/// stays inside its protected region in every output profile.
#[test]
fn test_normalize_control_flow_keeps_info_output_builtins_inside_try() {
    for name in ["phpinfo", "phpcredits"] {
        let call = Stmt::new(
            StmtKind::ExprStmt(Expr::new(
                ExprKind::FunctionCall {
                    name: Name::unqualified(name),
                    args: vec![Expr::int_lit(1)],
                },
                Span::dummy(),
            )),
            Span::dummy(),
        );
        let program = vec![Stmt::new(
            StmtKind::Try {
                try_body: vec![
                    call.clone(),
                    Stmt::new(StmtKind::Throw(Expr::var("boom")), Span::dummy()),
                ],
                catches: Vec::new(),
                finally_body: Some(vec![Stmt::echo(Expr::int_lit(9))]),
            },
            Span::dummy(),
        )];

        for hosted in [false, true] {
            let pruned = with_hosted_output(hosted, || normalize_control_flow(program.clone()));
            assert_eq!(pruned.len(), 1, "{name} (hosted output: {hosted})");
            let StmtKind::Try { try_body, .. } = &pruned[0].kind else {
                panic!("expected protected {name}()");
            };
            assert_eq!(try_body.first(), Some(&call), "{name} (hosted output: {hosted})");
        }
    }
}

/// A `return` nested in a branch of a non-throwing `try` body still runs `finally` under PHP,
/// so `try { if ($a) { echo 1; return; } echo 2; } finally { echo 9; }` keeps its shell even
/// though the body as a whole falls through.
#[test]
fn test_normalize_control_flow_keeps_try_finally_with_nested_return() {
    let program = vec![Stmt::new(
        StmtKind::Try {
            try_body: vec![
                Stmt::new(
                    StmtKind::If {
                        condition: Expr::var("a"),
                        then_body: vec![
                            Stmt::echo(Expr::int_lit(1)),
                            Stmt::new(StmtKind::Return(None), Span::dummy()),
                        ],
                        elseif_clauses: Vec::new(),
                        else_body: None,
                    },
                    Span::dummy(),
                ),
                Stmt::echo(Expr::int_lit(2)),
            ],
            catches: Vec::new(),
            finally_body: Some(vec![Stmt::echo(Expr::int_lit(9))]),
        },
        Span::dummy(),
    )];

    let pruned = normalize_control_flow(program.clone());

    assert_eq!(pruned, program);
}

/// A `break` that leaves a non-throwing `try` body inside a loop also runs `finally`, so the
/// shell is kept; a `break` that only leaves a loop nested inside the body does not count.
#[test]
fn test_normalize_control_flow_keeps_try_finally_with_nested_loop_break() {
    let leaving_break = Stmt::new(
        StmtKind::If {
            condition: Expr::var("a"),
            then_body: vec![Stmt::new(StmtKind::Break(1), Span::dummy())],
            elseif_clauses: Vec::new(),
            else_body: None,
        },
        Span::dummy(),
    );
    let kept = vec![Stmt::new(
        StmtKind::While {
            condition: Expr::var("go"),
            body: vec![Stmt::new(
                StmtKind::Try {
                    try_body: vec![leaving_break.clone(), Stmt::echo(Expr::int_lit(2))],
                    catches: Vec::new(),
                    finally_body: Some(vec![Stmt::echo(Expr::int_lit(9))]),
                },
                Span::dummy(),
            )],
        },
        Span::dummy(),
    )];
    assert_eq!(normalize_control_flow(kept.clone()), kept);

    // The guard sits after another statement so the loop shell is kept exactly as written.
    let inner_loop = Stmt::new(
        StmtKind::While {
            condition: Expr::var("b"),
            body: vec![Stmt::echo(Expr::int_lit(3)), leaving_break],
        },
        Span::dummy(),
    );
    let flattened = vec![Stmt::new(
        StmtKind::Try {
            try_body: vec![inner_loop.clone(), Stmt::echo(Expr::int_lit(2))],
            catches: Vec::new(),
            finally_body: Some(vec![Stmt::echo(Expr::int_lit(9))]),
        },
        Span::dummy(),
    )];
    assert_eq!(
        normalize_control_flow(flattened),
        vec![inner_loop, Stmt::echo(Expr::int_lit(2)), Stmt::echo(Expr::int_lit(9))]
    );
}
