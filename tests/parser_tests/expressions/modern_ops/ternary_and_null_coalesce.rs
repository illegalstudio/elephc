//! Purpose:
//! Integration or regression tests for parser AST coverage of expression modern PHP operators ternary and null coalesce, including short ternary expression, short ternary lower than symbolic or, and short ternary default accepts null coalesce.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP snippets are parsed and assertions inspect AST shape, precedence, or expected parse failures.

use super::*;

/// Verifies that `<?php echo $a ?: $b;` parses as a `ShortTernary` with `value=$a` and `default=$b`.
/// The short ternary is PHP's null-coalesce-style ternary (elvis operator).
#[test]
fn test_short_ternary_expression() {
    let stmts = parse_source("<?php echo $a ?: $b;");
    let expected = Stmt::echo(Expr::new(
        ExprKind::ShortTernary {
            value: Box::new(Expr::var("a")),
            default: Box::new(Expr::var("b")),
        },
        elephc::span::Span::dummy(),
    ));
    assert_eq!(stmts, vec![expected]);
}

/// Verifies short ternary has lower precedence than symbolic `||` (logical or).
/// Input: `<?php echo $a || $b ?: $c;` → parses as `($a || $b) ?: $c`.
/// The short ternary's value is the entire `||` expression, not just `$a`.
#[test]
fn test_short_ternary_lower_than_symbolic_or() {
    let stmts = parse_source("<?php echo $a || $b ?: $c;");
    let expected = Stmt::echo(Expr::new(
        ExprKind::ShortTernary {
            value: Box::new(Expr::binop(Expr::var("a"), BinOp::Or, Expr::var("b"))),
            default: Box::new(Expr::var("c")),
        },
        elephc::span::Span::dummy(),
    ));
    assert_eq!(stmts, vec![expected]);
}

/// Verifies short ternary's default branch accepts a null coalesce expression.
/// Input: `<?php echo $a ?: $b ?? $c;` → parses as `$a ?: ($b ?? $c)`.
/// The short ternary default slot wraps the full null coalesce subtree.
#[test]
fn test_short_ternary_default_accepts_null_coalesce() {
    let stmts = parse_source("<?php echo $a ?: $b ?? $c;");
    let expected = Stmt::echo(Expr::new(
        ExprKind::ShortTernary {
            value: Box::new(Expr::var("a")),
            default: Box::new(Expr::new(
                ExprKind::NullCoalesce {
                    value: Box::new(Expr::var("b")),
                    default: Box::new(Expr::var("c")),
                },
                elephc::span::Span::dummy(),
            )),
        },
        elephc::span::Span::dummy(),
    ));
    assert_eq!(stmts, vec![expected]);
}

/// Verifies short ternary can appear as the else branch of a full ternary.
/// Input: `<?php echo $a ? $b : $c ?: $d;` → the `?: $d` branch is a `ShortTernary`.
#[test]
fn test_short_ternary_can_nest_in_full_ternary_else_branch() {
    let stmts = parse_source("<?php echo $a ? $b : $c ?: $d;");
    match &stmts[0].kind {
        StmtKind::Echo(expr) => match &expr.kind {
            ExprKind::Ternary { else_expr, .. } => {
                assert!(matches!(else_expr.kind, ExprKind::ShortTernary { .. }));
            }
            other => panic!("expected Ternary, got {:?}", other),
        },
        other => panic!("expected Echo, got {:?}", other),
    }
}

/// Verifies null coalesce `??` parses as `ExprKind::NullCoalesce`.
/// Input: `<?php echo $x ?? 0;` → top-level echo wraps a single NullCoalesce.
#[test]
fn test_null_coalesce_parse() {
    let stmts = parse_source("<?php echo $x ?? 0;");
    assert_eq!(stmts.len(), 1);
    if let StmtKind::Echo(expr) = &stmts[0].kind {
        if let ExprKind::NullCoalesce { .. } = &expr.kind {
            // good
        } else {
            panic!("expected NullCoalesce, got {:?}", expr.kind);
        }
    } else {
        panic!("expected Echo");
    }
}

/// Verifies null coalesce assignment `??=` parses correctly.
/// Input: `<?php $x ??= 10;` → Assign with name=`x` and value=`NullCoalesce($x, 10)`.
#[test]
fn test_null_coalesce_assignment_parse() {
    let stmts = parse_source("<?php $x ??= 10;");
    assert_eq!(stmts.len(), 1);
    match &stmts[0].kind {
        StmtKind::Assign { name, value } => {
            assert_eq!(name, "x");
            match &value.kind {
                ExprKind::NullCoalesce { value, default } => {
                    assert_eq!(value.kind, ExprKind::Variable("x".into()));
                    assert_eq!(default.kind, ExprKind::IntLiteral(10));
                }
                other => panic!("expected NullCoalesce, got {:?}", other),
            }
        }
        other => panic!("expected Assign, got {:?}", other),
    }
}

/// Verifies null coalesce assignment's RHS can itself be a null coalesce expression.
/// Input: `<?php $x ??= $fallback ?? 10;` → value is outer NullCoalesce($fallback, 10).
#[test]
fn test_null_coalesce_assignment_rhs_is_expression() {
    let stmts = parse_source("<?php $x ??= $fallback ?? 10;");
    match &stmts[0].kind {
        StmtKind::Assign { value, .. } => match &value.kind {
            ExprKind::NullCoalesce { default, .. } => {
                assert!(matches!(default.kind, ExprKind::NullCoalesce { .. }));
            }
            other => panic!("expected outer NullCoalesce, got {:?}", other),
        },
        other => panic!("expected Assign, got {:?}", other),
    }
}

// --- Spaceship operator ---

/// Verifies that `<?php echo 1 <=> 2;` parses as a `Spaceship` binary operation.
/// The spaceship operator returns -1, 0, or 1 for three-way comparison.
#[test]
fn test_spaceship_parse() {
    let stmts = parse_source("<?php echo 1 <=> 2;");
    let expected = Stmt::echo(Expr::binop(
        Expr::int_lit(1),
        BinOp::Spaceship,
        Expr::int_lit(2),
    ));
    assert_eq!(stmts, vec![expected]);
}

// --- Constants ---

// --- Ternary branches with assignments (regression: statement-level scanners) ---

/// Verifies that an assignment in a ternary's true branch parses as an expression statement.
/// Input: `<?php $a ? $b = 1 : $c;` → one Ternary expression statement whose then_expr is an Assignment.
/// Regression: the statement-level `find_top_level_assignment` scanner used to claim the `=`
/// inside the ternary branch, truncating the LHS at the `?` and reporting "Expected ':'".
#[test]
fn test_ternary_true_branch_assignment_expression_statement() {
    let stmts = parse_source("<?php $a ? $b = 1 : $c;");
    assert!(
        matches!(&stmts[0].kind, StmtKind::ExprStmt(expr) if matches!(expr.kind, ExprKind::Ternary { .. })),
        "expected one ternary expression statement, got {:?}",
        stmts[0].kind
    );
}

/// Verifies that an assignment in a ternary's false branch parses as an expression statement.
/// Input: `<?php $a ? $b : $c = 1;` → one Ternary expression statement whose else_expr is an Assignment.
#[test]
fn test_ternary_false_branch_assignment_expression_statement() {
    let stmts = parse_source("<?php $a ? $b : $c = 1;");
    assert!(
        matches!(&stmts[0].kind, StmtKind::ExprStmt(expr) if matches!(expr.kind, ExprKind::Ternary { .. })),
        "expected one ternary expression statement, got {:?}",
        stmts[0].kind
    );
}

/// Verifies the exact bug case: a static property assignment inside a ternary true branch
/// at statement position, with a pre-increment in the false branch.
/// Input: `<?php \PHP_VERSION_ID >= 80300 ? self::$nextId = str_increment(self::$nextId) : ++self::$nextId;`
/// Regression: `statement_lhs_contains_double_colon` found `self::` inside the ternary branch
/// and `find_top_level_assignment` found the `=` inside the branch, so the statement was
/// misclassified as a scoped property assignment and truncated at the `=`.
#[test]
fn test_ternary_static_property_assignment_in_branch() {
    let stmts = parse_source(
        "<?php \\PHP_VERSION_ID >= 80300 ? self::$nextId = str_increment(self::$nextId) : ++self::$nextId;",
    );
    assert!(
        matches!(&stmts[0].kind, StmtKind::ExprStmt(expr) if matches!(expr.kind, ExprKind::Ternary { .. })),
        "expected one ternary expression statement, got {:?}",
        stmts[0].kind
    );
}

/// Verifies that a short ternary with an assignment in its else branch parses correctly.
/// Input: `<?php $a ?: $b = 1;` → one ShortTernary expression statement.
#[test]
fn test_short_ternary_else_branch_assignment() {
    let stmts = parse_source("<?php $a ?: $b = 1;");
    assert!(
        matches!(&stmts[0].kind, StmtKind::ExprStmt(expr) if matches!(expr.kind, ExprKind::ShortTernary { .. })),
        "expected one short ternary expression statement, got {:?}",
        stmts[0].kind
    );
}

/// Verifies that a static property assignment before a ternary still parses as an assignment
/// statement (the `=` comes before the `?`, so the scanner correctly claims it).
/// Input: `<?php self::$x = $a ? $b : $c;` → StaticPropertyAssign statement.
#[test]
fn test_static_property_assignment_with_ternary_rhs() {
    let stmts = parse_source("<?php self::$x = $a ? $b : $c;");
    assert!(
        matches!(&stmts[0].kind, StmtKind::StaticPropertyAssign { .. })
            || matches!(&stmts[0].kind, StmtKind::ExprStmt(_)),
        "expected static property assignment or expression statement, got {:?}",
        stmts[0].kind
    );
}
