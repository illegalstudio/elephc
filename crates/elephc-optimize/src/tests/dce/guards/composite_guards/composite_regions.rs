//! Purpose:
//! Regression tests for optimizer dce guards composite_guards composite_regions behavior over parser AST fixtures.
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

/// Verifies DCE prunes the inner if region when the outer guard is a negated conjunction
/// and the inner guard is the De Morgan equivalent (a OR b becomes !a AND !b).
/// The nested if with `echo 8` should be eliminated; `echo 7` in then-body and `echo 9` in else-body must remain.
#[test]
fn test_eliminate_dead_code_prunes_nested_if_region_from_demorgan_equivalent_guard() {
    let conjunction = Expr::binop(Expr::var("a"), BinOp::And, Expr::var("b"));
    let negated_conjunction = Expr::new(ExprKind::Not(Box::new(conjunction)), Span::dummy());
    let demorgan = Expr::binop(
        Expr::new(ExprKind::Not(Box::new(Expr::var("a"))), Span::dummy()),
        BinOp::Or,
        Expr::new(ExprKind::Not(Box::new(Expr::var("b"))), Span::dummy()),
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
            body: vec![Stmt::new(
                StmtKind::If {
                    condition: negated_conjunction,
                    then_body: vec![Stmt::new(
                        StmtKind::If {
                            condition: demorgan,
                            then_body: vec![Stmt::echo(Expr::int_lit(7))],
                            elseif_clauses: Vec::new(),
                            else_body: Some(vec![Stmt::echo(Expr::int_lit(8))]),
                        },
                        Span::dummy(),
                    )],
                    elseif_clauses: Vec::new(),
                    else_body: Some(vec![Stmt::echo(Expr::int_lit(9))]),
                },
                Span::dummy(),
            )],
        },
        Span::dummy(),
    )];

    let eliminated = eliminate_dead_code(program);

    let StmtKind::FunctionDecl { body, .. } = &eliminated[0].kind else {
        panic!("expected function");
    };
    let StmtKind::If { then_body, else_body, .. } = &body[0].kind else {
        panic!("expected if");
    };
    assert_eq!(then_body, &vec![Stmt::echo(Expr::int_lit(7))]);
    assert_eq!(else_body, &Some(vec![Stmt::echo(Expr::int_lit(9))]));
}

/// Builds complementary nested comparison guards and returns the optimized inner region.
fn optimized_nested_comparison_body(equal: BinOp, unequal: BinOp) -> Vec<Stmt> {
    let equal_condition = Expr::binop(Expr::var("value"), equal, Expr::int_lit(0));
    let unequal_condition = Expr::binop(Expr::var("value"), unequal, Expr::int_lit(0));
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
            body: vec![Stmt::new(
                StmtKind::If {
                    condition: equal_condition,
                    then_body: vec![Stmt::new(
                        StmtKind::If {
                            condition: unequal_condition,
                            then_body: vec![Stmt::echo(Expr::int_lit(8))],
                            elseif_clauses: Vec::new(),
                            else_body: Some(vec![Stmt::echo(Expr::int_lit(7))]),
                        },
                        Span::dummy(),
                    )],
                    elseif_clauses: Vec::new(),
                    else_body: Some(vec![Stmt::echo(Expr::int_lit(9))]),
                },
                Span::dummy(),
            )],
        },
        Span::dummy(),
    )];

    let eliminated = eliminate_dead_code(program);

    let StmtKind::FunctionDecl { body, .. } = &eliminated[0].kind else {
        panic!("expected function");
    };
    let StmtKind::If { then_body, .. } = &body[0].kind else {
        panic!("expected if");
    };
    then_body.clone()
}

/// A loose comparison can invoke a handler that changes the value before the inner guard.
#[test]
fn test_eliminate_dead_code_keeps_nested_loose_comparison_warning_boundary() {
    let body = optimized_nested_comparison_body(BinOp::Eq, BinOp::NotEq);
    assert_eq!(
        body,
        vec![Stmt::new(
            StmtKind::If {
                condition: Expr::binop(Expr::var("value"), BinOp::NotEq, Expr::int_lit(0)),
                then_body: vec![Stmt::echo(Expr::int_lit(8))],
                elseif_clauses: Vec::new(),
                else_body: Some(vec![Stmt::echo(Expr::int_lit(7))]),
            },
            Span::dummy(),
        )]
    );
}

/// Strict comparison cannot warn, so its complementary inner branch still folds away.
#[test]
fn test_eliminate_dead_code_prunes_nested_if_region_from_strict_comparison_guard() {
    let body = optimized_nested_comparison_body(BinOp::StrictEq, BinOp::StrictNotEq);
    assert_eq!(body, vec![Stmt::echo(Expr::int_lit(7))]);
}

/// Verifies DCE prunes the inner if region when the outer guard is a strict greater-than (value > 10)
/// and the inner guard is a less-than-or-equal (value <= 10), which is always false inside the outer true-branch.
/// The nested if with `echo 8` and `echo 7` should collapse to `echo 7` in the outer then-body.
#[test]
fn test_eliminate_dead_code_prunes_nested_if_region_from_relational_guard() {
    let greater_than = Expr::binop(Expr::var("value"), BinOp::Gt, Expr::int_lit(10));
    let less_equal = Expr::binop(Expr::var("value"), BinOp::LtEq, Expr::int_lit(10));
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
            body: vec![Stmt::new(
                StmtKind::If {
                    condition: greater_than,
                    then_body: vec![Stmt::new(
                        StmtKind::If {
                            condition: less_equal,
                            then_body: vec![Stmt::echo(Expr::int_lit(8))],
                            elseif_clauses: Vec::new(),
                            else_body: Some(vec![Stmt::echo(Expr::int_lit(7))]),
                        },
                        Span::dummy(),
                    )],
                    elseif_clauses: Vec::new(),
                    else_body: Some(vec![Stmt::echo(Expr::int_lit(9))]),
                },
                Span::dummy(),
            )],
        },
        Span::dummy(),
    )];

    let eliminated = eliminate_dead_code(program);

    let StmtKind::FunctionDecl { body, .. } = &eliminated[0].kind else {
        panic!("expected function");
    };
    let StmtKind::If { then_body, .. } = &body[0].kind else {
        panic!("expected if");
    };
    assert_eq!(then_body, &vec![Stmt::echo(Expr::int_lit(7))]);
}

/// Verifies DCE refines composite guards across a chain of nested ifs, eliminating unreachable elseif branches
/// and dead code paths when the guard can be strengthened through the control-flow context.
/// Here the innermost if has an always-true elseif that gets pruned, leaving only `echo 7` and `echo 9`.
#[test]
fn test_eliminate_dead_code_prunes_nested_elseif_from_composite_guard_refinement() {
    let left = Expr::binop(Expr::var("a"), BinOp::And, Expr::var("b"));
    let outer = Expr::binop(left.clone(), BinOp::Or, Expr::var("c"));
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
            body: vec![Stmt::new(
                StmtKind::If {
                    condition: outer,
                    then_body: vec![Stmt::new(
                        StmtKind::If {
                            condition: Expr::new(ExprKind::Not(Box::new(Expr::var("c"))), Span::dummy()),
                            then_body: vec![Stmt::new(
                                StmtKind::If {
                                    condition: left,
                                    then_body: vec![Stmt::echo(Expr::int_lit(7))],
                                    elseif_clauses: vec![(
                                        Expr::new(ExprKind::BoolLiteral(true), Span::dummy()),
                                        vec![Stmt::echo(Expr::int_lit(8))],
                                    )],
                                    else_body: None,
                                },
                                Span::dummy(),
                            )],
                            elseif_clauses: Vec::new(),
                            else_body: Some(vec![Stmt::echo(Expr::int_lit(9))]),
                        },
                        Span::dummy(),
                    )],
                    elseif_clauses: Vec::new(),
                    else_body: Some(vec![Stmt::echo(Expr::int_lit(10))]),
                },
                Span::dummy(),
            )],
        },
        Span::dummy(),
    )];

    let eliminated = eliminate_dead_code(program);

    let StmtKind::FunctionDecl { body, .. } = &eliminated[0].kind else {
        panic!("expected function");
    };
    let StmtKind::If { then_body, .. } = &body[0].kind else {
        panic!("expected outer if");
    };
    let StmtKind::If { then_body, else_body, .. } = &then_body[0].kind else {
        panic!("expected nested if");
    };
    assert_eq!(then_body, &vec![Stmt::echo(Expr::int_lit(7))]);
    assert_eq!(else_body, &Some(vec![Stmt::echo(Expr::int_lit(9))]));
}

/// Verifies DCE propagates composite guard refinement through multiple nesting levels,
/// pruning inner subexpressions and dead branches as the guard context is accumulated
/// through the control-flow hierarchy (outer → !c → inner ab → final echo 7).
#[test]
fn test_eliminate_dead_code_prunes_nested_subexpr_from_composite_guard_refinement() {
    let ab = Expr::binop(Expr::var("a"), BinOp::And, Expr::var("b"));
    let left = Expr::binop(ab.clone(), BinOp::Or, Expr::var("c"));
    let outer = Expr::binop(left, BinOp::And, Expr::var("d"));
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
            body: vec![Stmt::new(
                StmtKind::If {
                    condition: outer,
                    then_body: vec![Stmt::new(
                        StmtKind::If {
                            condition: Expr::var("d"),
                            then_body: vec![Stmt::new(
                                StmtKind::If {
                                    condition: Expr::new(
                                        ExprKind::Not(Box::new(Expr::var("c"))),
                                        Span::dummy(),
                                    ),
                                    then_body: vec![Stmt::new(
                                        StmtKind::If {
                                            condition: ab,
                                            then_body: vec![Stmt::echo(Expr::int_lit(7))],
                                            elseif_clauses: vec![(
                                                Expr::new(ExprKind::BoolLiteral(true), Span::dummy()),
                                                vec![Stmt::echo(Expr::int_lit(8))],
                                            )],
                                            else_body: None,
                                        },
                                        Span::dummy(),
                                    )],
                                    elseif_clauses: Vec::new(),
                                    else_body: Some(vec![Stmt::echo(Expr::int_lit(9))]),
                                },
                                Span::dummy(),
                            )],
                            elseif_clauses: Vec::new(),
                            else_body: Some(vec![Stmt::echo(Expr::int_lit(10))]),
                        },
                        Span::dummy(),
                    )],
                    elseif_clauses: Vec::new(),
                    else_body: Some(vec![Stmt::echo(Expr::int_lit(11))]),
                },
                Span::dummy(),
            )],
        },
        Span::dummy(),
    )];

    let eliminated = eliminate_dead_code(program);

    let StmtKind::FunctionDecl { body, .. } = &eliminated[0].kind else {
        panic!("expected function");
    };
    let StmtKind::If { then_body, else_body, .. } = &body[0].kind else {
        panic!("expected outer if");
    };
    let StmtKind::If { then_body, else_body: c_else, .. } = &then_body[0].kind else {
        panic!("expected !c if");
    };
    assert_eq!(then_body, &vec![Stmt::echo(Expr::int_lit(7))]);
    assert_eq!(c_else, &Some(vec![Stmt::echo(Expr::int_lit(9))]));
    assert_eq!(else_body, &Some(vec![Stmt::echo(Expr::int_lit(11))]));
}
