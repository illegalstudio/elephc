//! Purpose:
//! Regression tests for optimizer effects callable_aliases path_merges behavior over parser AST fixtures.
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

/// Verifies that an immediately-invoked closure expression (IIFE) that calls `strlen` is
/// classified as pure, non-throwing, and non-observable when used as a callee in an ExprCall.
/// The closure body calls a builtin function but produces no observable side effects.
#[test]
fn test_effect_analysis_tracks_pure_iife_expr_calls() {
    let expr = Expr::new(
        ExprKind::ExprCall {
            callee: Box::new(Expr::new(
                ExprKind::Closure {
                    params: Vec::new(),
                    param_attributes: Vec::new(),
                    variadic: None,
                    variadic_by_ref: false,
                    variadic_type: None,
                    return_type: None,
                    by_ref_return: false,
                    body: vec![Stmt::new(
                        StmtKind::Return(Some(Expr::new(
                            ExprKind::FunctionCall {
                                name: Name::from("strlen"),
                                args: vec![Expr::string_lit("abc")],
                            },
                            Span::dummy(),
                        ))),
                        Span::dummy(),
                    )],
                        is_arrow: false,
                        is_static: false,
                        captures: Vec::new(),
                        capture_refs: Vec::new(),
                    },
                Span::dummy(),
            )),
            args: Vec::new(),
        },
        Span::dummy(),
    );

    assert!(!expr_has_side_effects(&expr));
    assert!(!expr_effect(&expr).may_throw);
    assert!(!expr_is_observable(&expr));
}

/// Verifies that a direct ExprCall on a FirstClassCallable targeting `strlen` is classified
/// as pure, non-throwing, and non-observable. The callable wraps a named function reference
/// and is invoked immediately with a string argument.
#[test]
fn test_effect_analysis_tracks_named_first_class_callable_expr_calls() {
    let expr = Expr::new(
        ExprKind::ExprCall {
            callee: Box::new(Expr::new(
                ExprKind::FirstClassCallable(CallableTarget::Function(Name::from("strlen"))),
                Span::dummy(),
            )),
            args: vec![Expr::string_lit("abc")],
        },
        Span::dummy(),
    );

    assert!(!expr_has_side_effects(&expr));
    assert!(!expr_effect(&expr).may_throw);
    assert!(!expr_is_observable(&expr));
}

/// Verifies that callable aliases assigned in both branches of an if/else are merged.
/// `$flag ? $g = strlen : $g = strlen` assigns the same callable target in both paths;
/// the merged effect after the if statement must reflect `strlen` reachability through `$g`.
#[test]
fn test_program_function_effects_merge_callable_aliases_across_if_paths() {
    let program = vec![Stmt::new(
        StmtKind::FunctionDecl {
            name: "relay".to_string(),
            type_params: Vec::new(),
            params: vec![("flag".to_string(), None, None, false)],
            param_attributes: Vec::new(),
            variadic: None,
            variadic_by_ref: false,
            variadic_type: None,
            return_type: None,
            by_ref_return: false,
            body: vec![
                Stmt::new(
                    StmtKind::If {
                        condition: Expr::var("flag"),
                        then_body: vec![Stmt::new(
                            StmtKind::Assign {
                                name: "g".to_string(),
                                value: Expr::new(
                                    ExprKind::FirstClassCallable(CallableTarget::Function(
                                        Name::from("strlen"),
                                    )),
                                    Span::dummy(),
                                ),
                            },
                            Span::dummy(),
                        )],
                        elseif_clauses: Vec::new(),
                        else_body: Some(vec![Stmt::new(
                            StmtKind::Assign {
                                name: "g".to_string(),
                                value: Expr::new(
                                    ExprKind::FirstClassCallable(CallableTarget::Function(
                                        Name::from("strlen"),
                                    )),
                                    Span::dummy(),
                                ),
                            },
                            Span::dummy(),
                        )]),
                    },
                    Span::dummy(),
                ),
                Stmt::new(
                    StmtKind::Return(Some(Expr::new(
                        ExprKind::ClosureCall {
                            var: "g".to_string(),
                            args: vec![Expr::string_lit("abc")],
                        },
                        Span::dummy(),
                    ))),
                    Span::dummy(),
                ),
            ],
        },
        Span::dummy(),
    )];

    let (function_effects, _, _) = compute_program_callable_effects(&program);

    assert_eq!(
        function_effects.get("relay"),
        Some(&Effect::PURE.with_side_effects())
    );
}

/// Verifies that callable aliases assigned in try and catch blocks are merged.
/// `$g = strlen` appears in both the try body and the catch clause;
/// the merged effect after the try/catch must reflect `strlen` reachability through `$g`.
#[test]
fn test_program_function_effects_merge_callable_aliases_across_try_paths() {
    let program = vec![Stmt::new(
        StmtKind::FunctionDecl {
            name: "relay".to_string(),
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
                        try_body: vec![Stmt::new(
                            StmtKind::Assign {
                                name: "g".to_string(),
                                value: Expr::new(
                                    ExprKind::FirstClassCallable(CallableTarget::Function(
                                        Name::from("strlen"),
                                    )),
                                    Span::dummy(),
                                ),
                            },
                            Span::dummy(),
                        )],
                        catches: vec![elephc_chopper::syntax::parser::ast::CatchClause {
                            exception_type_args: Vec::new(),
                            exception_types: vec![Name::from("Exception")],
                            variable: Some("e".to_string()),
                            body: vec![Stmt::new(
                                StmtKind::Assign {
                                    name: "g".to_string(),
                                    value: Expr::new(
                                        ExprKind::FirstClassCallable(CallableTarget::Function(
                                            Name::from("strlen"),
                                        )),
                                        Span::dummy(),
                                    ),
                                },
                                Span::dummy(),
                            )],
                        }],
                        finally_body: Some(vec![Stmt::new(
                            StmtKind::ExprStmt(Expr::string_lit("done")),
                            Span::dummy(),
                        )]),
                    },
                    Span::dummy(),
                ),
                Stmt::new(
                    StmtKind::Return(Some(Expr::new(
                        ExprKind::ClosureCall {
                            var: "g".to_string(),
                            args: vec![Expr::string_lit("abc")],
                        },
                        Span::dummy(),
                    ))),
                    Span::dummy(),
                ),
            ],
        },
        Span::dummy(),
    )];

    let (function_effects, _, _) = compute_program_callable_effects(&program);

    assert_eq!(
        function_effects.get("relay"),
        Some(&Effect::PURE.with_side_effects())
    );
}

/// Pure callable aliases do not hide the loose switch comparison warning boundary.
/// The cases merge the same strlen target, while the switch can invoke a handler,
/// mutate globals, or throw before the callable is reached.
#[test]
fn test_program_function_effects_merge_callable_aliases_across_switch_paths() {
    let program = vec![Stmt::new(
        StmtKind::FunctionDecl {
            name: "relay".to_string(),
            type_params: Vec::new(),
            params: vec![("flag".to_string(), None, None, false)],
            param_attributes: Vec::new(),
            variadic: None,
            variadic_by_ref: false,
            variadic_type: None,
            return_type: None,
            by_ref_return: false,
            body: vec![
                Stmt::new(
                    StmtKind::Switch {
                        subject: Expr::var("flag"),
                        cases: vec![
                            (
                                vec![Expr::int_lit(1)],
                                vec![
                                    Stmt::new(
                                        StmtKind::Assign {
                                            name: "g".to_string(),
                                            value: Expr::new(
                                                ExprKind::FirstClassCallable(
                                                    CallableTarget::Function(Name::from("strlen")),
                                                ),
                                                Span::dummy(),
                                            ),
                                        },
                                        Span::dummy(),
                                    ),
                                    Stmt::new(StmtKind::Break(1), Span::dummy()),
                                ],
                            ),
                            (vec![Expr::int_lit(2)], Vec::new()),
                        ],
                        default: Some(vec![Stmt::new(
                            StmtKind::Assign {
                                name: "g".to_string(),
                                value: Expr::new(
                                    ExprKind::FirstClassCallable(CallableTarget::Function(
                                        Name::from("strlen"),
                                    )),
                                    Span::dummy(),
                                ),
                            },
                            Span::dummy(),
                        )]),
                    },
                    Span::dummy(),
                ),
                Stmt::new(
                    StmtKind::Return(Some(Expr::new(
                        ExprKind::ClosureCall {
                            var: "g".to_string(),
                            args: vec![Expr::string_lit("abc")],
                        },
                        Span::dummy(),
                    ))),
                    Span::dummy(),
                ),
            ],
        },
        Span::dummy(),
    )];

    let (function_effects, _, _) = compute_program_callable_effects(&program);

    assert_eq!(
        function_effects.get("relay"),
        Some(
            &Effect::PURE
                .with_side_effects()
                .with_may_throw()
                .with_writes_globals()
        )
    );
}
