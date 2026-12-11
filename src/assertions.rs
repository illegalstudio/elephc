//! Purpose:
//! Applies `zend.assertions` to the program's `assert()` calls, as php-src's
//! `zend_compile_assert()` does: `-1` compiles every call to `true`, and any other startup value
//! guards each call so that a run-time `0` skips it together with its arguments.
//!
//! Called from:
//! - `crate::pipeline::compile()`, after the `func_args` desugaring and before the AST
//!   optimizer and the checker.
//!
//! Key details:
//! - A direct call is `assert(...)` or `\assert(...)` in any namespace. php-src refuses to
//!   declare a function of that name anywhere, so after name resolution such a call is the
//!   global `assert` or a namespaced name whose function fallback is `assert`; an explicitly
//!   qualified `Ns\assert(...)` is an ordinary call. The parser already gave a one-argument
//!   call its generated description.
//! - The guard is `__elephc_assertions_enabled() ? assert(...) : true`, built after the call's
//!   arguments were walked, so it is never wrapped twice.
//! - Dynamic calls (`call_user_func('assert', ...)`, a callable string, eval) keep php's
//!   dynamic semantics: the runtime answers `true` while `zend.assertions` is not above 0, after
//!   their arguments were evaluated.

use crate::magic_constants::walker::{walk_program, Pass};
use crate::names::{Name, NameKind};
use crate::parser::ast::{Expr, ExprKind, MagicConstant, Program};
use crate::span::Span;

/// Rewrites every direct `assert()` call of `program` for the startup `zend.assertions`.
pub fn apply(program: Program) -> Program {
    let startup = crate::codegen_support::startup_assertion_values()[0];
    let mut pass = AssertionGuard { compiled_out: startup < 0 };
    walk_program(program, &mut pass)
}

/// The walker pass that guards or removes direct `assert()` calls.
struct AssertionGuard {
    /// `zend.assertions` starts below 0: php generates no code for the calls at all.
    compiled_out: bool,
}

impl Pass for AssertionGuard {
    /// Leaves magic constants to their own passes.
    fn transform_magic(&self, _span: Span, constant: MagicConstant) -> ExprKind {
        ExprKind::MagicConstant(constant)
    }

    /// Replaces a direct `assert()` call by `true` or by its run-time guard.
    fn transform_expr(&self, expr: Expr) -> Expr {
        let ExprKind::FunctionCall { name, .. } = &expr.kind else {
            return expr;
        };
        if !names_assert(name) {
            return expr;
        }
        let span = expr.span;
        if self.compiled_out {
            return expr.with_kind(ExprKind::BoolLiteral(true));
        }
        let guard = ExprKind::FunctionCall {
            name: Name::from_parts(NameKind::FullyQualified, vec!["__elephc_assertions_enabled".to_string()]),
            args: Vec::new(),
        };
        let condition = Box::new(expr.with_kind(guard));
        let else_expr = Box::new(expr.with_kind(ExprKind::BoolLiteral(true)));
        Expr {
            source_profile: expr.source_profile,
            producer_binding: expr.producer_binding,
            kind: ExprKind::Ternary {
                condition,
                then_expr: Box::new(expr),
                else_expr,
            },
            span,
        }
    }
}

/// Returns whether a resolved call name is php's `assert`: the global function, or a
/// namespaced unqualified call whose global fallback is `assert`.
fn names_assert(name: &Name) -> bool {
    name.as_str().trim_start_matches('\\').eq_ignore_ascii_case("assert")
        || name.function_fallback().is_some_and(|fallback| fallback.eq_ignore_ascii_case("assert"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::ast::{Stmt, StmtKind};

    /// Parses `source`, resolves its names and applies the pass with `zend.assertions` at
    /// `startup`.
    fn rewrite(source: &str, compiled_out: bool) -> Program {
        let tokens = crate::lexer::tokenize(source).expect("tokens");
        let program = crate::parser::parse(&tokens).expect("program");
        let program = crate::name_resolver::resolve(program).expect("resolved names");
        walk_program(program, &mut AssertionGuard { compiled_out })
    }

    /// Returns the expression of the `index`-th expression statement, looking inside a
    /// braced namespace.
    fn statement_expr(program: &[Stmt], index: usize) -> &Expr {
        let statements: Vec<&Stmt> = program
            .iter()
            .flat_map(|stmt| match &stmt.kind {
                StmtKind::NamespaceBlock { body, .. } => body.iter().collect::<Vec<_>>(),
                _ => vec![stmt],
            })
            .filter(|stmt| matches!(stmt.kind, StmtKind::ExprStmt(_)))
            .collect();
        match &statements[index].kind {
            StmtKind::ExprStmt(expr) => expr,
            _ => unreachable!(),
        }
    }

    /// A direct call, qualified or not, gets the run-time guard around the original call.
    #[test]
    fn direct_calls_are_guarded() {
        let program = rewrite("<?php\nassert($a);\n\\assert($b, 'm');\n", false);
        for index in 0..2 {
            let ExprKind::Ternary { condition, then_expr, else_expr } = &statement_expr(&program, index).kind else {
                panic!("statement {index} is not guarded");
            };
            assert!(matches!(&condition.kind, ExprKind::FunctionCall { name, args }
                if name.as_str() == "__elephc_assertions_enabled" && args.is_empty()));
            assert!(matches!(&then_expr.kind, ExprKind::FunctionCall { args, .. } if args.len() == 2));
            assert!(matches!(else_expr.kind, ExprKind::BoolLiteral(true)));
        }
    }

    /// `zend.assertions=-1` leaves `true` in place of the call and its arguments.
    #[test]
    fn negative_startup_compiles_calls_away() {
        let program = rewrite("<?php\nassert(f());\n", true);
        assert!(matches!(statement_expr(&program, 0).kind, ExprKind::BoolLiteral(true)));
    }

    /// An unqualified call in a namespace is php's `assert`; an explicitly qualified one is not.
    #[test]
    fn namespaced_calls_follow_php() {
        let program = rewrite("<?php\nnamespace App {\nassert($a);\nOther\\assert($b);\n}\n", false);
        assert!(matches!(statement_expr(&program, 0).kind, ExprKind::Ternary { .. }));
        assert!(matches!(statement_expr(&program, 1).kind, ExprKind::FunctionCall { .. }));
    }
}
