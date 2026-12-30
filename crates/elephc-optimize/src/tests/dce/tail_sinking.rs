//! Purpose:
//! Regression tests for optimizer dce tail_sinking behavior over parser AST fixtures.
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

/// Verifies that when an if/elseif/else chain has identical effectful bodies (both calling
/// pure builtins), the elseif collapses into a negated condition on the first branch,
/// eliminating the second effectful call and reducing the chain to a single conditional check.
/// The elseif condition `tap()` is preserved as the else-branch body, and `touch()` becomes
/// the negated condition of the outer if.
#[test]
fn test_eliminate_dead_code_reduces_empty_if_chain_to_needed_condition_checks() {
    let touch = Expr::new(
        ExprKind::FunctionCall {
            name: Name::unqualified("touch"),
            args: Vec::new(),
        },
        Span::dummy(),
    );
    let tap = Expr::new(
        ExprKind::FunctionCall {
            name: Name::unqualified("tap"),
            args: Vec::new(),
        },
        Span::dummy(),
    );
    let pure_builtin = Expr::new(
        ExprKind::FunctionCall {
            name: Name::unqualified("strlen"),
            args: vec![Expr::string_lit("abc")],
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
            body: vec![Stmt::new(
                StmtKind::If {
                    condition: touch.clone(),
                    then_body: vec![Stmt::new(StmtKind::ExprStmt(pure_builtin.clone()), Span::dummy())],
                    elseif_clauses: vec![(
                        tap.clone(),
                        vec![Stmt::new(StmtKind::ExprStmt(pure_builtin), Span::dummy())],
                    )],
                    else_body: None,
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
    assert_eq!(
        body,
        &vec![Stmt::new(
            StmtKind::If {
                condition: Expr::new(ExprKind::Not(Box::new(touch)), Span::dummy()),
                then_body: vec![Stmt::new(StmtKind::ExprStmt(tap), Span::dummy())],
                elseif_clauses: Vec::new(),
                else_body: None,
            },
            Span::dummy(),
        )]
    );
}

/// Verifies that when an if statement with an explicit else is followed by a statement
/// (`echo 9`), that trailing statement sinks into the else branch (since the if then-branch
/// terminates with return). The else body becomes `[echo 8, echo 9]`.
#[test]
fn test_eliminate_dead_code_sinks_tail_into_if_fallthrough_branch() {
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
                    StmtKind::If {
                        condition: Expr::var("flag"),
                        then_body: vec![Stmt::new(
                            StmtKind::Return(Some(Expr::int_lit(7))),
                            Span::dummy(),
                        )],
                        elseif_clauses: Vec::new(),
                        else_body: Some(vec![Stmt::echo(Expr::int_lit(8))]),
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
            StmtKind::If {
                condition: Expr::var("flag"),
                then_body: vec![Stmt::new(
                    StmtKind::Return(Some(Expr::int_lit(7))),
                    Span::dummy(),
                )],
                elseif_clauses: Vec::new(),
                else_body: Some(vec![Stmt::echo(Expr::int_lit(8)), Stmt::echo(Expr::int_lit(9))]),
            },
            Span::dummy(),
        )]
    );
}

/// Verifies that when an if without an else is followed by a statement (`echo 9`), and the
/// then-branch terminates with return, the trailing statement sinks into a synthesized else
/// branch. The result is an if with `else_body: Some([echo 9])`.
#[test]
fn test_eliminate_dead_code_sinks_tail_into_implicit_else_path() {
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
                    StmtKind::If {
                        condition: Expr::var("flag"),
                        then_body: vec![Stmt::new(
                            StmtKind::Return(Some(Expr::int_lit(7))),
                            Span::dummy(),
                        )],
                        elseif_clauses: Vec::new(),
                        else_body: None,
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
            StmtKind::If {
                condition: Expr::var("flag"),
                then_body: vec![Stmt::new(
                    StmtKind::Return(Some(Expr::int_lit(7))),
                    Span::dummy(),
                )],
                elseif_clauses: Vec::new(),
                else_body: Some(vec![Stmt::echo(Expr::int_lit(9))]),
            },
            Span::dummy(),
        )]
    );
}

/// Verifies that when an IfDef with a return in the else branch is followed by a statement
/// (`echo 9`), that trailing statement sinks into the then branch of the IfDef (since the
/// else branch terminates with return). The then_body becomes `[echo 7, echo 9]` and the
/// else branch remains `[return 8]`.
#[test]
fn test_eliminate_dead_code_sinks_tail_into_ifdef_fallthrough_paths() {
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
                    StmtKind::IfDef {
                        symbol: "DEBUG".into(),
                        then_body: vec![Stmt::echo(Expr::int_lit(7))],
                        else_body: Some(vec![Stmt::new(
                            StmtKind::Return(Some(Expr::int_lit(8))),
                            Span::dummy(),
                        )]),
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
            StmtKind::IfDef {
                symbol: "DEBUG".into(),
                then_body: vec![Stmt::echo(Expr::int_lit(7)), Stmt::echo(Expr::int_lit(9))],
                else_body: Some(vec![Stmt::new(
                    StmtKind::Return(Some(Expr::int_lit(8))),
                    Span::dummy(),
                )]),
            },
            Span::dummy(),
        )]
    );
}

/// Verifies that when both branches of an if statement have identical pure effectful bodies
/// (same `strlen` call), the if collapses to just the condition expression (`touch()`),
/// dropping both branches entirely. Pure calls with no side effects are dead code.
#[test]
fn test_eliminate_dead_code_reduces_empty_if_to_effectful_condition_eval() {
    let touch = Expr::new(
        ExprKind::FunctionCall {
            name: Name::unqualified("touch"),
            args: Vec::new(),
        },
        Span::dummy(),
    );
    let pure_builtin = Expr::new(
        ExprKind::FunctionCall {
            name: Name::unqualified("strlen"),
            args: vec![Expr::string_lit("abc")],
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
            body: vec![Stmt::new(
                StmtKind::If {
                    condition: touch.clone(),
                    then_body: vec![Stmt::new(StmtKind::ExprStmt(pure_builtin.clone()), Span::dummy())],
                    elseif_clauses: Vec::new(),
                    else_body: Some(vec![Stmt::new(StmtKind::ExprStmt(pure_builtin), Span::dummy())]),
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
    assert_eq!(body.len(), 1);
    assert_eq!(
        body[0],
        Stmt::new(StmtKind::ExprStmt(touch), Span::dummy()),
    );
}

/// A branch that boxes a local on one of its paths only receives no tail
/// (`CheckResult::branch_boxed_store_sites`). The local is `mixed` after the join and the tail
/// was checked against that, so a copy in the path that skips the store would be lowered
/// against the concrete value that path still holds. Without the site the same tail is sunk,
/// which is what tells the two outcomes apart.
#[test]
fn test_tail_stays_out_of_a_branch_that_boxes_a_local_on_one_path() {
    let source = "<?php function f($c, $m) { if ($c) { $m = 'x'; } return strlen($m); }";
    let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("fixture must tokenize");
    let program = elephc_chopper::syntax::parser::parse(&tokens).expect("fixture must parse");
    let StmtKind::FunctionDecl { body, .. } = &program[0].kind else {
        panic!("the fixture declares one function");
    };
    let StmtKind::If { then_body, .. } = &body[0].kind else {
        panic!("the function starts with the branch");
    };
    let store = then_body[0].span;
    let body_len = |eliminated: &Program| match &eliminated[0].kind {
        StmtKind::FunctionDecl { body, .. } => body.len(),
        other => panic!("expected the function, got {other:?}"),
    };

    let decisions = HashSet::from([store]);
    let sunk = crate::eliminate_dead_code(program.clone(), decisions.clone(), HashSet::new(), HashSet::new());
    assert_eq!(body_len(&sunk), 1, "a store that is boxed on every path lets the tail sink");

    let kept = crate::eliminate_dead_code(program, decisions.clone(), decisions, HashSet::new());
    assert_eq!(body_len(&kept), 2, "the tail must stay after the branch");
}

/// Verifies that a tail containing a nullable property read stays after the branch. Sinking it
/// into the arm that skips the assignment would lower the read against a `Void` receiver
/// (`CheckResult::nullable_property_read_sites`, #2699).
#[test]
fn test_eliminate_dead_code_keeps_nullable_property_read_after_the_branch() {
    let read_span = Span::new(4, 1);
    let read = Expr::new(
        ExprKind::PropertyAccess {
            object: Box::new(Expr::var("c")),
            property: "n".to_string(),
        },
        read_span,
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
                    StmtKind::If {
                        condition: Expr::var("flag"),
                        then_body: vec![Stmt::new(
                            StmtKind::Assign {
                                name: "c".into(),
                                value: Expr::int_lit(1),
                            },
                            Span::new(2, 1),
                        )],
                        elseif_clauses: Vec::new(),
                        else_body: None,
                    },
                    Span::new(2, 1),
                ),
                Stmt::new(StmtKind::Echo(read), Span::new(3, 1)),
            ],
        },
        Span::dummy(),
    )];

    let sites = HashSet::from([read_span]);
    let kept = crate::eliminate_dead_code(
        program.clone(),
        HashSet::new(),
        HashSet::new(),
        sites,
    );
    let StmtKind::FunctionDecl { body, .. } = &kept[0].kind else {
        panic!("expected function");
    };
    assert_eq!(body.len(), 2, "the nullable read must stay after the if: {kept:?}");

    let sunk = crate::eliminate_dead_code(
        program,
        HashSet::new(),
        HashSet::new(),
        HashSet::new(),
    );
    let StmtKind::FunctionDecl { body, .. } = &sunk[0].kind else {
        panic!("expected function");
    };
    assert_eq!(body.len(), 1, "without the site the tail sinks into the branch: {sunk:?}");
}
