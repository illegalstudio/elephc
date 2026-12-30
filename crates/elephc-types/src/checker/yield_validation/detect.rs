//! Purpose:
//! Top-level yield discovery for the type checker. Walks function bodies
//! looking for `yield` or `yield from`, returning `true` as soon as one is
//! found at the same generator scope (closures form a fresh scope and are
//! skipped).
//!
//! Called from:
//!  - `super::body_contains_yield` re-export consumers across the codebase.
//!
//! Key details:
//!  - The walker visits every statement and expression that can contain a
//!    yield in v1's grammar. Anything inside a `Closure` expression belongs
//!    to a different generator, so we deliberately do not peek through it.






#[cfg(test)]
mod tests {
    use elephc_core::ast_probe::body_contains_yield;
    use elephc_chopper::syntax::parser::ast::{CallableTarget, Expr, ExprKind, Stmt, StmtKind};
    use elephc_chopper::syntax::span::Span;

    /// Constructs a `Yield { key: None, value: Some(value) }` expression for testing.
    fn yield_expr(value: i64) -> Expr {
        Expr::new(
            ExprKind::Yield {
                key: None,
                value: Some(Box::new(Expr::int_lit(value))),
            },
            Span::dummy(),
        )
    }

    /// Constructs a `Pipe { value, callable }` expression wrapped in an `ExprStmt` for testing.
    fn pipe_expr(value: Expr, callable: Expr) -> Stmt {
        Stmt::new(
            StmtKind::ExprStmt(Expr::new(
                ExprKind::Pipe {
                    value: Box::new(value),
                    callable: Box::new(callable),
                },
                Span::dummy(),
            )),
            Span::dummy(),
        )
    }

    /// Constructs a first-class callable expression `id` for testing.
    fn callable_expr() -> Expr {
        Expr::new(
            ExprKind::FirstClassCallable(CallableTarget::Function("id".into())),
            Span::dummy(),
        )
    }

    #[test]
    /// Verifies that a yield appearing in the value position of a Pipe expression is detected.
    fn detects_yield_in_pipe_value() {
        let stmt = pipe_expr(yield_expr(1), callable_expr());

        assert!(body_contains_yield(&[stmt]));
    }

    #[test]
    /// Verifies that a yield appearing in the callable position of a Pipe expression is detected.
    fn detects_yield_in_pipe_callable() {
        let stmt = pipe_expr(Expr::int_lit(1), yield_expr(2));

        assert!(body_contains_yield(&[stmt]));
    }
}
