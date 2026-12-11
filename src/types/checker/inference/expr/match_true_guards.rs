//! Purpose:
//! Narrows guarded bindings in the arms of a `match (true)`.
//!
//! Called from:
//! - `match` inference, with and without assignment effects.
//!
//! Key details:
//! - An arm runs when every earlier label failed and one of its own matched, so its guard is the
//!   condition `!a && !b && (c || d)`. `Checker::guard_narrowings` then joins the labels' facts
//!   and drops the ones a later label may have overwritten, as it does for an `if`.
//! - `match` compares strictly. A label that is not a `bool` can be truthy without matching, so
//!   it takes part as `label === true`: it proves nothing, but its effects still count.

use super::*;
use crate::parser::ast::BinOp;

/// The labels of one `match (true)` checked so far. Records nothing for another subject.
pub(super) struct MatchTrueGuards {
    active: bool,
    labels: Vec<Expr>,
}

impl MatchTrueGuards {
    /// Starts the record for a `match` over `subject`.
    pub(super) fn new(subject: &Expr) -> Self {
        Self { active: matches!(subject.kind, ExprKind::BoolLiteral(true)), labels: Vec::new() }
    }

    /// Records one label and the type its condition was inferred to have.
    pub(super) fn label(&mut self, condition: &Expr, ty: &PhpType) {
        if !self.active {
            return;
        }
        self.labels.push(if matches!(ty, PhpType::Bool | PhpType::False) {
            condition.clone()
        } else {
            let matched = Expr::new(ExprKind::BoolLiteral(true), condition.span);
            binary(condition.clone(), BinOp::StrictEq, matched)
        });
    }

    /// Returns the condition under which the arm owning the last `own` labels runs. The default
    /// arm owns none.
    pub(super) fn arm(&self, own: usize) -> Option<Expr> {
        let (earlier, own) = self.labels.split_at(self.labels.len().saturating_sub(own));
        let matched = own.iter().cloned().reduce(|left, right| binary(left, BinOp::Or, right));
        earlier
            .iter()
            .map(|label| Expr::new(ExprKind::Not(Box::new(label.clone())), label.span))
            .chain(matched)
            .reduce(|left, right| binary(left, BinOp::And, right))
    }
}

/// Builds a boolean operator over two conditions at the left one's position.
fn binary(left: Expr, op: BinOp, right: Expr) -> Expr {
    let span = left.span;
    Expr::new(ExprKind::BinaryOp { left: Box::new(left), op, right: Box::new(right) }, span)
}

impl Checker {
    /// Checks one arm body under the facts its guard proves.
    pub(super) fn with_match_true_guard<T>(
        &mut self,
        guard: Option<&Expr>,
        env: &mut TypeEnv,
        body: impl FnOnce(&mut Self, &mut TypeEnv) -> Result<T, CompileError>,
    ) -> Result<T, CompileError> {
        let guards = match guard {
            Some(guard) => self.guard_narrowings(guard, env)?,
            None => Vec::new(),
        };
        self.with_flow_narrowings(&guards, true, env, body)
    }

    /// Types one arm result under its guard, without assignment effects.
    pub(super) fn match_true_arm_result_type(
        &mut self,
        guard: Option<&Expr>,
        result: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        if guard.is_none() {
            return self.match_arm_result_type(result, env);
        }
        let mut arm_env = env.clone();
        self.with_preserved_binding_flow(|checker| {
            checker.with_match_true_guard(guard, &mut arm_env, |checker, env| {
                checker.match_arm_result_type(result, env)
            })
        })
    }
}
