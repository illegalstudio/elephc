//! Purpose:
//! Bounds integer arithmetic whose result provably fits an `int`, so a keyed element write of
//! it keeps `array<int>` storage. Without a bound, `+`, `-` and `*` may promote to float and
//! the write widens the container to `mixed` elements.
//!
//! Called from:
//! - Keyed array write checking (`Checker::keyed_element_storage_type`) and the view it
//!   publishes for lowering (`Checker::element_value_is_proven`).
//! - `stabilize_loop_storage`, which hands the loop-storage fixed point the writes that stay
//!   integers (`bounded_element_writes`).
//! - `for` statement checking, which records the range of the counter (`for_counter_range`).
//!
//! Key details:
//! - Bounds come from the expression's shape and from enclosing `for` counters only, never from
//!   flow facts, so every write the fixed point keeps `int` is `int` in the body check too. The
//!   fixed point may miss a write (a nested loop's variable bound), which only widens earlier.
//! - A checked `int` type alone is no bound for arithmetic: a plain local has none.
//! - Every intermediate must fit: `$x % 10 * PHP_INT_MAX` promotes and is rejected.
//! - A counter is bounded only when the body and the condition cannot write, alias or unbind
//!   it, and when its step past the last iteration cannot overflow.

use std::collections::HashSet;

use crate::names::php_symbol_key;
use crate::parser::ast::{BinOp, CastType, Expr, ExprKind, Stmt, StmtKind, TypeExpr};
use crate::types::{PhpType, TypeEnv};

use super::functions::array_push_values::{integer_binary, negate_range};
use super::integer_locals::{call_declares_int_return, visit_nested_stmts};
use super::loop_storage::{
    collect_value_assignment_stmt, collect_value_assignments_from_expr, LoopWrites,
};
use super::Checker;

/// Inclusive bounds of an integer value.
pub(super) type IntegerRange = (i64, i64);

/// Every `int`.
const FULL_RANGE: IntegerRange = (i64::MIN, i64::MAX);

/// No string is longer than this on a 64-bit target, whose address space is far smaller.
const MAX_STRING_LENGTH: i64 = i64::MAX / 2;

impl Checker {
    /// Returns whether `value` is integer arithmetic that provably never promotes to float.
    pub(super) fn is_bounded_integer(&self, value: &Expr) -> bool {
        self.bounded_integer_range(value).is_some()
    }

    /// Returns the type a keyed write's value contributes to its container's element storage.
    ///
    /// Arithmetic is typed `mixed` (a counter `int|float`) for the float its overflow promotes
    /// to. When the value is bounded it is always an `int`; otherwise the element must be able
    /// to hold that float, and `Checker::element_storage_type` decides.
    pub(super) fn keyed_element_storage_type(&self, value: &Expr, ty: PhpType) -> PhpType {
        if (ty == PhpType::Mixed || ty.is_int_float_union()) && self.is_bounded_integer(value) {
            return PhpType::Int;
        }
        self.element_storage_type(value, ty)
    }

    /// Bounds an integer expression, or returns `None` when it may be anything but an `int`.
    fn bounded_integer_range(&self, value: &Expr) -> Option<IntegerRange> {
        match &value.kind {
            ExprKind::IntLiteral(value) => Some((*value, *value)),
            // The innermost loop that owns the name is the one whose body is being checked.
            ExprKind::Variable(name) => self.for_counter_ranges.iter().rev()
                .find(|(counter, _)| counter == name).map(|(_, range)| *range),
            ExprKind::Cast { target: CastType::Int, .. } => Some(FULL_RANGE),
            ExprKind::ErrorSuppress(inner) => self.bounded_integer_range(inner),
            ExprKind::Negate(inner) => negate_range(self.bounded_integer_range(inner)?),
            ExprKind::Ternary { then_expr, else_expr, .. } => {
                let (left, right) =
                    (self.bounded_integer_range(then_expr)?, self.bounded_integer_range(else_expr)?);
                Some((left.0.min(right.0), left.1.max(right.1)))
            }
            ExprKind::BinaryOp { left, op: op @ (BinOp::Add | BinOp::Sub | BinOp::Mul), right } => {
                integer_binary(self.bounded_integer_range(left)?, op, self.bounded_integer_range(right)?)
            }
            ExprKind::BinaryOp { left, op, right } => self.bounded_integer_operator(left, op, right),
            ExprKind::FunctionCall { name, .. } => {
                match php_symbol_key(name.trim_start_matches('\\')).as_str() {
                    "strlen" => Some((0, MAX_STRING_LENGTH)),
                    "ord" => Some((0, 255)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Bounds `%`, `&` and `>>` by a literal operand; they convert the other operand to `int`.
    fn bounded_integer_operator(&self, left: &Expr, op: &BinOp, right: &Expr) -> Option<IntegerRange> {
        let literal = |expr: &Expr| match expr.kind {
            ExprKind::IntLiteral(value) => Some(value),
            _ => None,
        };
        let is_int_operand =
            |expr: &Expr| self.appended_value_is_integer_arithmetic(expr) || !self.has_operator_classes();
        match op {
            BinOp::Mod if is_int_operand(left) => {
                // `|c| - 1` always fits, also for `c == PHP_INT_MIN`.
                let largest = i64::try_from(literal(right)?.unsigned_abs().checked_sub(1)?).ok()?;
                let non_negative = self.bounded_integer_range(left).is_some_and(|range| range.0 >= 0);
                Some((if non_negative { 0 } else { -largest }, largest))
            }
            BinOp::BitAnd => {
                let (mask, operand) = literal(right).map(|mask| (mask, left))
                    .or_else(|| literal(left).map(|mask| (mask, right)))?;
                (mask >= 0 && is_int_operand(operand)).then_some((0, mask))
            }
            BinOp::ShiftRight if is_int_operand(left) => {
                let bits = literal(right).filter(|bits| (0..64).contains(bits))?;
                let (low, high) = self.bounded_integer_range(left).unwrap_or(FULL_RANGE);
                Some((low >> bits, high >> bits))
            }
            _ => None,
        }
    }

    /// Returns whether the program has a class whose objects overload arithmetic (`GMP`), for
    /// which `%` and the bitwise operators produce an object instead of an `int`.
    fn has_operator_classes(&self) -> bool {
        self.classes.keys().any(|name| elephc_builtin_contract::lookup_class(name)
            .is_some_and(|class| class.operators.is_some()))
    }
}

/// Returns the counter of a `for` loop and the values it holds while the body runs.
///
/// The loop counts from an int literal by a literal step towards a bound: up with `<`/`<=` or
/// down with `>`/`>=`. A strict upper bound may be any `int`, which leaves the counter below
/// `PHP_INT_MAX`; every other bound must be a literal. `entry` types a variable bound and is
/// `None` where the loop is judged before its own position is reached, which refuses one.
pub(super) fn for_counter_range(
    checker: &Checker,
    init: Option<&Stmt>,
    condition: Option<&Expr>,
    update: Option<&Stmt>,
    body: &[Stmt],
    entry: Option<&TypeEnv>,
) -> Option<(String, IntegerRange)> {
    let condition = condition?;
    let (name, start) = match &init?.kind {
        StmtKind::Assign { name, value } => (name, int_literal(value)?),
        StmtKind::TypedAssign { name, value, type_expr: TypeExpr::Int } => (name, int_literal(value)?),
        _ => return None,
    };
    let step = counter_step(update?, name)?;
    let mut writes = LoopWrites::default();
    collect_value_assignments_from_expr(condition, &mut writes);
    // The condition also runs once with the value that ends the loop, which is out of range.
    if !writes.values.is_empty() || !writes.containers.is_empty()
        || !checker.local_binding_is_unaliased(name)
    {
        return None;
    }
    for stmt in body {
        collect_value_assignment_stmt(stmt, &mut writes);
    }
    let mut call_writes = HashSet::new();
    for call in &writes.calls {
        call_writes.extend(checker.boolean_operand_local_writes(call)?);
    }
    let preserved = |local: &str| {
        !writes.unbind_all && !writes.runtime_include
            && !writes.values.iter().any(|(written, _)| *written == local)
            && !writes.references.contains(&local)
            && !writes.taken_references.contains(&local)
            && !writes.containers.contains(&local)
            && !writes.unbound.contains(local)
            && !writes.shared_bindings.contains(local)
            && !call_writes.contains(local)
    };
    if !preserved(name) {
        return None;
    }
    let is_int_bound = |bound: &Expr| match &bound.kind {
        ExprKind::Cast { target: CastType::Int, .. } => true,
        ExprKind::FunctionCall { name, .. } => call_declares_int_return(checker, name.as_str()),
        // A `null` hidden behind the checked `int` compares below every counter.
        ExprKind::Variable(bound) => checker.local_flow_read_is_stable(bound) && preserved(bound)
            && entry.is_some_and(|env| env.get(bound) == Some(&PhpType::Int)),
        _ => false,
    };
    let range = counter_bound(condition, name, step > 0, &is_int_bound)
        .map(|bound| if step > 0 { (start, bound.max(start)) } else { (bound.min(start), start) })?;
    // The step after the last iteration must stay an `int`, or the counter turns into a float.
    let last = if step > 0 { range.1 } else { range.0 };
    // A variable bound admits `PHP_INT_MAX - 1`, which only a step of one leaves in range.
    last.checked_add(step)?;
    Some((name.clone(), range))
}

/// Returns the value of an int literal, with an optional minus sign.
fn int_literal(expr: &Expr) -> Option<i64> {
    match &expr.kind {
        ExprKind::IntLiteral(value) => Some(*value),
        ExprKind::Negate(inner) => int_literal(inner)?.checked_neg(),
        _ => None,
    }
}

/// Returns the nonzero literal a `for` update adds to `counter`, if that is all it does.
fn counter_step(update: &Stmt, counter: &str) -> Option<i64> {
    let stepped = |value: &Expr| {
        let ExprKind::BinaryOp { left, op, right } = &value.kind else { return None; };
        if !matches!(&left.kind, ExprKind::Variable(name) if name == counter) {
            return None;
        }
        let step = int_literal(right).filter(|step| *step > 0)?;
        match op {
            BinOp::Add => Some(step),
            BinOp::Sub => Some(-step),
            _ => None,
        }
    };
    match &update.kind {
        StmtKind::Assign { name, value } if name == counter => stepped(value),
        StmtKind::ExprStmt(expr) => match &expr.kind {
            ExprKind::PostIncrement(name) | ExprKind::PreIncrement(name) if name == counter => Some(1),
            ExprKind::PostDecrement(name) | ExprKind::PreDecrement(name) if name == counter => Some(-1),
            ExprKind::Assignment { target, value, result_target: None, prelude, .. }
                if prelude.is_empty()
                    && matches!(&target.kind, ExprKind::Variable(name) if name == counter) =>
            {
                stepped(value)
            }
            _ => None,
        },
        _ => None,
    }
}

/// Returns the last value `counter` can hold in the body, from a comparison the condition
/// requires (the whole condition or one operand of its `&&` chain).
fn counter_bound(
    condition: &Expr,
    counter: &str,
    upwards: bool,
    is_int_bound: &dyn Fn(&Expr) -> bool,
) -> Option<i64> {
    let ExprKind::BinaryOp { left, op, right } = &condition.kind else { return None; };
    if *op == BinOp::And {
        return counter_bound(left, counter, upwards, is_int_bound)
            .or_else(|| counter_bound(right, counter, upwards, is_int_bound));
    }
    if !matches!(&left.kind, ExprKind::Variable(name) if name == counter) {
        return None;
    }
    match (op, int_literal(right)) {
        (BinOp::Lt, Some(bound)) if upwards => bound.checked_sub(1),
        (BinOp::LtEq, Some(bound)) if upwards => Some(bound),
        (BinOp::Gt, Some(bound)) if !upwards => bound.checked_add(1),
        (BinOp::GtEq, Some(bound)) if !upwards => Some(bound),
        (BinOp::Lt, None) if upwards && is_int_bound(right) => Some(i64::MAX - 1),
        _ => None,
    }
}

/// Finds the keyed writes of a loop body whose value the body check stores as an `int`.
///
/// The loop-storage fixed point runs before the body is checked and keeps `int` elements for
/// exactly these values. The enclosing counters are already recorded; the counters of loops
/// nested in `body` are bounded here without a type environment, so a nested loop with a
/// variable bound contributes nothing and its writes widen the contract as before.
///
/// A nested counter `body` aliases anywhere is refused: the alias may precede the nested loop,
/// where only the body check would see it.
pub(super) fn bounded_element_writes(checker: &mut Checker, body: &[Stmt]) -> HashSet<*const Expr> {
    let mut effects = LoopWrites::default();
    for stmt in body {
        collect_value_assignment_stmt(stmt, &mut effects);
    }
    let mut writes = HashSet::new();
    if effects.unbind_all || effects.runtime_include {
        return writes;
    }
    let aliased = effects.references.iter().chain(&effects.taken_references)
        .chain(&effects.shared_bindings).copied().collect();
    collect_bounded_writes(checker, body, &aliased, &mut writes);
    writes
}

/// Adds the bounded keyed writes of `body`, entering a nested `for` with its own counter.
fn collect_bounded_writes(
    checker: &mut Checker, body: &[Stmt], aliased: &HashSet<&str>, out: &mut HashSet<*const Expr>,
) {
    let mut loops = Vec::new();
    // A write inside a nested loop is seen here first with the enclosing counters only. That
    // proof stays valid there: a nested loop that reuses a counter's name writes it, and such
    // a counter has no range.
    visit_nested_stmts(body, &mut |stmt| match &stmt.kind {
        StmtKind::ArrayAssign { value, .. } if checker.is_bounded_integer(value) => {
            out.insert(value as *const Expr);
        }
        StmtKind::For { init, condition, update, body } => {
            if let Some(range) = for_counter_range(
                checker, init.as_deref(), condition.as_ref(), update.as_deref(), body, None,
            ).filter(|(counter, _)| !aliased.contains(counter.as_str())) {
                loops.push((range, body));
            }
        }
        _ => {}
    });
    for (range, body) in loops {
        checker.for_counter_ranges.push(range);
        collect_bounded_writes(checker, body, aliased, out);
        checker.for_counter_ranges.pop();
    }
}
