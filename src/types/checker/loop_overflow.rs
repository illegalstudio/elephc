//! Purpose:
//! Decides which raw integer locals a loop head must read as `int|float`, because integer
//! arithmetic in an earlier iteration may have overflowed to a float.
//!
//! Called from:
//! - `loop_mixed_entries`, which logs the direction in which each store may overflow.
//! - `stmt_check::loop_entry::stabilize_loop_storage()`, which types the loop head.
//!
//! Key details:
//! - Only the type of the reads changes. EIR lowering already keeps the overflowed value
//!   (`ir_lower::numeric_storage`), so a counting loop keeps its raw storage.
//! - A counter whose condition ends the loop as soon as it overflowed stays `int`: a sum past
//!   `PHP_INT_MAX` is a float of at least 2^63, and no integer is greater than that.
//! - A bound counts only when its own type at the loop head is an integer. That type covers the
//!   bound's value after every iteration too, so a `do … while` condition is judged the same way.

use crate::parser::ast::{BinOp, Expr, ExprKind};
use crate::types::{PhpType, TypeEnv};

use super::loop_storage::visit_child_expressions;

/// The ends of the integer range that arithmetic stored in a local may overflow past.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct OverflowDirections {
    /// Past `PHP_INT_MAX`.
    pub(super) up: bool,
    /// Past `PHP_INT_MIN`.
    pub(super) down: bool,
}

impl OverflowDirections {
    /// Arithmetic that may overflow either way.
    const BOTH: Self = Self { up: true, down: true };

    /// A step of the given sign.
    pub(super) fn step(up: bool) -> Self {
        Self { up, down: !up }
    }

    /// Adds the directions of another store.
    pub(super) fn add(&mut self, other: Self) {
        self.up |= other.up;
        self.down |= other.down;
    }

    /// Counts the directions, so that a walk that adds one is noticed.
    pub(super) fn count(self) -> usize {
        usize::from(self.up) + usize::from(self.down)
    }

    /// Returns where storing the integer arithmetic `value` in local `name` may overflow.
    ///
    /// Only a literal step of the local itself (`$i = $i + 2`, which `$i += 2` is parsed as) has
    /// one direction.
    pub(super) fn of_store(name: &str, value: Option<&Expr>) -> Self {
        let is_local = |expr: &Expr| matches!(&expr.kind, ExprKind::Variable(read) if read == name);
        let Some(ExprKind::BinaryOp { left, op, right }) = value.map(|value| &value.kind) else {
            return Self::BOTH;
        };
        let step = match op {
            BinOp::Add if is_local(left) => integer_literal(right),
            BinOp::Add if is_local(right) => integer_literal(left),
            BinOp::Sub if is_local(left) => integer_literal(right).and_then(i64::checked_neg),
            _ => None,
        };
        step.map_or(Self::BOTH, |step| Self::step(step >= 0))
    }
}

/// Returns the value of a literal integer, signed or not.
fn integer_literal(expr: &Expr) -> Option<i64> {
    match &expr.kind {
        ExprKind::IntLiteral(value) => Some(*value),
        ExprKind::Negate(inner) => integer_literal(inner)?.checked_neg(),
        _ => None,
    }
}

/// Returns the names in `overflows` that the loop head reads as `int|float`, given the loop's
/// `condition` and `env`, the types at its head with those names still `int`.
///
/// Every name starts out as `int|float`. One gets its `int` back once its bound is an integer
/// with the others typed as they are, so two counters that only bound each other both stay
/// `int|float`. `call_type` types a call or property read used as a bound.
pub(super) fn overflowed_reads(
    overflows: Vec<(String, OverflowDirections)>,
    condition: Option<&Expr>,
    env: &TypeEnv,
    call_type: &mut dyn FnMut(&Expr, &TypeEnv) -> Option<PhpType>,
) -> Vec<String> {
    let number = PhpType::Union(vec![PhpType::Int, PhpType::Float]);
    let mut head = env.clone();
    head.extend(overflows.iter().map(|(name, _)| (name.clone(), number.clone())));
    let mut open = overflows;
    loop {
        let before = open.len();
        open.retain(|(name, directions)| {
            let bounded = condition.is_some_and(|condition| {
                ends_after_overflow(condition, name, *directions, &head, call_type)
            });
            if bounded {
                head.insert(name.clone(), PhpType::Int);
            }
            !bounded
        });
        if open.len() == before {
            return open.into_iter().map(|(name, _)| name).collect();
        }
    }
}

/// Returns whether `condition` is false for every float that local `name` can overflow to.
///
/// A part of an `&&` before the comparison must not read the local, because it runs first.
fn ends_after_overflow(
    condition: &Expr,
    name: &str,
    directions: OverflowDirections,
    head: &TypeEnv,
    call_type: &mut dyn FnMut(&Expr, &TypeEnv) -> Option<PhpType>,
) -> bool {
    let ExprKind::BinaryOp { left, op, right } = &condition.kind else {
        return false;
    };
    if *op == BinOp::And {
        return ends_after_overflow(left, name, directions, head, call_type)
            || (!mentions(left, name)
                && ends_after_overflow(right, name, directions, head, call_type));
    }
    let is_local = |expr: &Expr| matches!(&expr.kind, ExprKind::Variable(read) if read == name);
    // Read `5 > $i` as `$i < 5`.
    let (bound, op) = if is_local(left) {
        (right, op.clone())
    } else if is_local(right) {
        let mirrored = match op {
            BinOp::Lt => BinOp::Gt,
            BinOp::LtEq => BinOp::GtEq,
            BinOp::Gt => BinOp::Lt,
            BinOp::GtEq => BinOp::LtEq,
            _ => return false,
        };
        (left, mirrored)
    } else {
        return false;
    };
    if mentions(bound, name) {
        return false;
    }
    match op {
        BinOp::Lt => !directions.down && is_integer_bound(bound, head, call_type),
        BinOp::Gt => !directions.up && is_integer_bound(bound, head, call_type),
        // `2^63 <= PHP_INT_MAX` holds, as PHP compares both as floats: only a literal well inside
        // the range ends the loop.
        BinOp::LtEq => !directions.down && integer_literal(bound).is_some_and(|limit| limit < 1 << 62),
        BinOp::GtEq => !directions.up && integer_literal(bound).is_some_and(|limit| limit > -(1 << 62)),
        _ => false,
    }
}

/// Returns whether `bound` is an integer whenever the condition reads it.
fn is_integer_bound(
    bound: &Expr,
    head: &TypeEnv,
    call_type: &mut dyn FnMut(&Expr, &TypeEnv) -> Option<PhpType>,
) -> bool {
    match &bound.kind {
        ExprKind::Variable(name) => head.get(name) == Some(&PhpType::Int),
        ExprKind::ConstRef(_) | ExprKind::PropertyAccess { .. } => {
            call_type(bound, head) == Some(PhpType::Int)
        }
        ExprKind::FunctionCall { args, .. } => {
            args.iter().all(|arg| {
                matches!(arg.kind, ExprKind::Variable(_) | ExprKind::PropertyAccess { .. })
            }) && call_type(bound, head) == Some(PhpType::Int)
        }
        _ => integer_literal(bound).is_some(),
    }
}

/// Returns whether `expr` reads or writes local `name`. A closure may capture any local.
fn mentions(expr: &Expr, name: &str) -> bool {
    match &expr.kind {
        ExprKind::Variable(read) | ExprKind::PreIncrement(read) | ExprKind::PostIncrement(read)
        | ExprKind::PreDecrement(read) | ExprKind::PostDecrement(read) => read == name,
        ExprKind::Closure { .. } | ExprKind::ClosureCall { .. } => true,
        _ => {
            let mut found = false;
            visit_child_expressions(expr, &mut |child| found |= mentions(child, name));
            found
        }
    }
}
