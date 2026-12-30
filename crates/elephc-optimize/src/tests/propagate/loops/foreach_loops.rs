//! Purpose:
//! Regression tests for optimizer propagate loops foreach_loops behavior over parser AST fixtures.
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

/// Tests that constant propagation preserves a scalar variable whose value is
/// set before a foreach loop and used after it, when the variable is not
/// modified inside the loop.
///
/// After the optimizer runs, `$base = 2` followed by a foreach over `[1, 2, 3]`
/// and `echo $base ** 3` should reduce to `echo 8` since `$base` is never
/// reassigned in the loop body.
#[test]
fn test_propagate_constants_preserves_unmodified_scalar_across_foreach_loop() {
    let program = vec![
        Stmt::assign("base", Expr::int_lit(2)),
        Stmt::new(
            StmtKind::Foreach {
                array: Expr::new(
                    ExprKind::ArrayLiteral(vec![
                        Expr::int_lit(1),
                        Expr::int_lit(2),
                        Expr::int_lit(3),
                    ]),
                    Span::dummy(),
                ),
                key_var: Some("k".to_string()),
                value_var: "value".to_string(),
                value_by_ref: false,
                body: vec![Stmt::echo(Expr::var("value"))],
            },
            Span::dummy(),
        ),
        Stmt::echo(Expr::binop(Expr::var("base"), BinOp::Pow, Expr::int_lit(3))),
    ];

    let propagated = propagate_constants(program);

    assert_eq!(
        propagated[2],
        Stmt::echo(Expr::int_lit(8))
    );
}
