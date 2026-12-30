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

use elephc_core::magic_constants::walker::{walk_program, Pass};
use elephc_chopper::syntax::names::{Name, NameKind};
use elephc_chopper::syntax::parser::ast::{Expr, ExprKind, MagicConstant, Program};
use elephc_chopper::syntax::span::Span;

/// Rewrites every direct `assert()` call of `program` for the startup `zend.assertions`.
pub fn apply(program: Program) -> Program {
    let startup = elephc_core::compilation_context::startup_assertion_values()[0];
    let mut pass = AssertionGuard { compiled_out: startup < 0 };
    walk_program(program, &mut pass)
}

/// The walker pass that guards or removes direct `assert()` calls.
pub struct AssertionGuard {
    /// `zend.assertions` starts below 0: php generates no code for the calls at all.
    pub compiled_out: bool,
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
            return Expr { kind: ExprKind::BoolLiteral(true), span };
        }
        let guard = ExprKind::FunctionCall {
            name: Name::from_parts(NameKind::FullyQualified, vec!["__elephc_assertions_enabled".to_string()]),
            args: Vec::new(),
        };
        Expr {
            kind: ExprKind::Ternary {
                condition: Box::new(Expr { kind: guard, span }),
                then_expr: Box::new(expr),
                else_expr: Box::new(Expr { kind: ExprKind::BoolLiteral(true), span }),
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

