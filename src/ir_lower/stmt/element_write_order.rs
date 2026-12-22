//! Purpose:
//! Decides when an element write must fetch its receiver AFTER lowering the key and the value.
//!
//! Called from:
//! - `crate::ir_lower::stmt::array_write_core::lower_array_assign_selected()`.
//!
//! Key details:
//! - PHP evaluates `$a[k] = v` as: the key expression, the value, then a fetch of `$a` for
//!   writing. elephc fetches the receiver first, which is only observable when the key or the
//!   value writes the receiver variable: `$m["k"] = ($m["x"] = 5)`, `$m[f($m)] = 1` with a
//!   by-reference `f`, a call that resets a global receiver. The early fetch then holds the
//!   array that the operand replaced, and the write is lost or lands in freed memory.
//! - The early fetch is kept everywhere else, deliberately. A `Mixed` receiver is detached
//!   (`MixedClone`) and stored back when it is fetched for writing. A value that borrows from
//!   the receiver (`$m["c"] = $m["a"]`) is safe only if it is read from the detached copy, so
//!   moving every fetch later would trade this bug for a use-after-free in the common case.
//! - The rule: the receiver is fetched late when a key or value expression may write the
//!   receiver local. It names the local as a write target (assignment, list, compound,
//!   increment), passes it where a callee can take it by reference, or captures it by
//!   reference (`expr_writes_local`); it assigns an element of it; it calls `eval()`,
//!   `extract()` or `parse_str()`; the receiver is reachable other than by its name (a
//!   reference-bound, global or static local) and the expression contains an explicit call,
//!   `new`, `clone`, `include` or `yield`; or the receiver is reference-bound and the
//!   expression writes any variable (which may be one of its aliases).
//! - A magic method reached implicitly (`__get`, `offsetGet`, `__toString`) or a destructor
//!   run by an overwrite inside the operand does not count for an aliased receiver: counting
//!   them would move ordinary top-level code such as `$m["c"] = $m["a"]` onto the late path.
//!   Such a hook that writes the receiver through `global`, `$GLOBALS` or a reference still
//!   sees the early fetch; `docs/php/types.md` lists it.
//! - Property element writes (`$o->arr[k] = v`) and static-property element writes do not use
//!   this module; they keep their own receiver machinery.

use crate::ir::LocalKind;
use crate::parser::ast::{CallableTarget, Expr, ExprKind, InstanceOfTarget};

use super::*;

/// Returns true when any of `operands` (the key and value of an element write) may write the
/// receiver local `receiver`, so the receiver must be fetched after they are lowered.
pub(super) fn element_write_operands_may_write_receiver(
    ctx: &LoweringContext<'_, '_>,
    receiver: &str,
    operands: &[&Expr],
) -> bool {
    let aliased = receiver_is_aliased(ctx, receiver);
    operands.iter().any(|operand| {
        crate::ir_lower::expr::expr_writes_local(operand, receiver)
            || expr_assigns_through_local(operand, receiver)
            || crate::ir_lower::expr::expr_contains_eval_call(operand)
            || calls_a_local_scope_writer(operand)
            || (aliased && expr_contains_call(operand))
            || (ctx.is_ref_bound_local(receiver) && expr_writes_any_variable(operand))
    })
}

/// Returns true when evaluating `expr` may write the plain (not aliased) local `name`: by name,
/// through one of its offsets, by a scope writer such as `eval()` or `extract()`, or from an
/// included file, which runs in the caller's scope.
pub(crate) fn expr_may_write_local(expr: &Expr, name: &str) -> bool {
    crate::ir_lower::expr::expr_writes_local(expr, name)
        || expr_assigns_through_local(expr, name)
        || crate::ir_lower::expr::expr_contains_eval_call(expr)
        || calls_a_local_scope_writer(expr)
        || expr_any(expr, &|node| {
            matches!(node.kind, ExprKind::IncludeValue { .. })
                || assignment_prelude_is_opaque(node)
        })
}

/// Returns true when `expr` reads `name` anywhere outside a closure body, or may write it.
pub(super) fn expr_mentions_or_writes_local(expr: &Expr, name: &str) -> bool {
    expr_any(expr, &|node| matches!(&node.kind, ExprKind::Variable(variable) if variable == name))
        || expr_may_write_local(expr, name)
}

/// Returns true when `expr` assigns, increments or decrements the variable `name` itself.
pub(crate) fn expr_assigns_variable(expr: &Expr, name: &str) -> bool {
    expr_any(expr, &|node| match &node.kind {
        ExprKind::Assignment { target, .. } => {
            matches!(&target.kind, ExprKind::Variable(variable) if variable == name)
        }
        ExprKind::PreIncrement(target)
        | ExprKind::PostIncrement(target)
        | ExprKind::PreDecrement(target)
        | ExprKind::PostDecrement(target) => target == name,
        _ => false,
    })
}

/// Returns true when the local can be written other than through its own name: a reference
/// binding, program-global storage (reached by `global` and `$GLOBALS` from any function), or a
/// function-static slot (reached by a recursive call).
fn receiver_is_aliased(ctx: &LoweringContext<'_, '_>, receiver: &str) -> bool {
    ctx.is_ref_bound_local(receiver)
        || ctx.local_uses_global_storage(receiver)
        || ctx.local_kinds.get(receiver) == Some(&LocalKind::StaticLocal)
}

/// Returns true when `expr` calls `extract()` or `parse_str()`, which write caller locals by
/// name, directly or through a callable string (`call_user_func("extract", ...)`), which counts
/// as a match wherever the name appears as a string literal. `eval()` is checked separately.
fn calls_a_local_scope_writer(expr: &Expr) -> bool {
    let is_writer = |name: &str| {
        let name = name.trim_start_matches('\\');
        name.eq_ignore_ascii_case("extract") || name.eq_ignore_ascii_case("parse_str")
    };
    expr_any(expr, &|node| match &node.kind {
        ExprKind::FunctionCall { name, .. } => name.last_segment().is_some_and(is_writer),
        ExprKind::StringLiteral(value) => is_writer(value),
        _ => false,
    })
}

/// Returns true when `expr` assigns a place rooted at the local `receiver` other than the local
/// itself: an element, a nested element or a destructured element of it (`$m["b"] = 5`,
/// `$m[1] += 5`, `[$m[1]] = [9]`). `expr_writes_local` covers writes to the local by name.
fn expr_assigns_through_local(expr: &Expr, receiver: &str) -> bool {
    expr_any(expr, &|node| {
        matches!(&node.kind, ExprKind::Assignment { target, .. }
            if place_root_is(target, receiver))
    })
}

/// Returns true when evaluating `expr` makes an explicit call into code that can reach an
/// aliased local: a function, method, static or closure call, `new` (a constructor), `clone`
/// (`__clone`), a pipe, `include`, a `yield` (the generator's consumer runs while it is
/// suspended), or syntax retained for the interpreter. A closure DEFINITION calls nothing.
fn expr_contains_call(expr: &Expr) -> bool {
    expr_any(expr, &|node| {
        matches!(
            node.kind,
            ExprKind::FunctionCall { .. }
                | ExprKind::MethodCall { .. }
                | ExprKind::NullsafeMethodCall { .. }
                | ExprKind::NullsafeDynamicMethodCall { .. }
                | ExprKind::StaticMethodCall { .. }
                | ExprKind::ClosureCall { .. }
                | ExprKind::ExprCall { .. }
                | ExprKind::NewObject { .. }
                | ExprKind::NewGeneric { .. }
                | ExprKind::NewScopedObject { .. }
                | ExprKind::NewDynamic { .. }
                | ExprKind::NewDynamicObject { .. }
                | ExprKind::Clone(_)
                | ExprKind::Pipe { .. }
                | ExprKind::IncludeValue { .. }
                | ExprKind::Yield { .. }
                | ExprKind::YieldFrom(_)
                | ExprKind::Runtime(_)
        ) || assignment_prelude_is_opaque(node)
    })
}

/// Returns true when `expr` writes any variable: an assignment (list and compound forms
/// included, since the parser lowers them to assignments) or an increment or decrement.
fn expr_writes_any_variable(expr: &Expr) -> bool {
    expr_any(expr, &|node| {
        matches!(
            node.kind,
            ExprKind::Assignment { .. }
                | ExprKind::PreIncrement(_)
                | ExprKind::PostIncrement(_)
                | ExprKind::PreDecrement(_)
                | ExprKind::PostDecrement(_)
        )
    })
}

/// Returns true when the place `target` (an assignment target) is, or indexes into, the
/// variable `receiver`, looking through the elements of a destructuring pattern.
fn place_root_is(target: &Expr, receiver: &str) -> bool {
    match &target.kind {
        ExprKind::Variable(name) => name == receiver,
        ExprKind::ArrayAccess { array, .. } => place_root_is(array, receiver),
        ExprKind::ArrayLiteral(items) => items.iter().any(|item| place_root_is(item, receiver)),
        ExprKind::ArrayLiteralAssoc(entries) => {
            entries.iter().any(|(_, item)| place_root_is(item, receiver))
        }
        _ => false,
    }
}

/// Returns true for an assignment whose statement prelude this walk cannot see into; it is
/// counted as a match so the caller stays conservative.
fn assignment_prelude_is_opaque(node: &Expr) -> bool {
    matches!(&node.kind, ExprKind::Assignment { prelude, .. } if !prelude.is_empty())
}

/// Returns true when `pred` holds for any of `exprs` or anything nested in them.
fn any_of<'a>(exprs: impl IntoIterator<Item = &'a Expr>, pred: &dyn Fn(&Expr) -> bool) -> bool {
    exprs.into_iter().any(|expr| expr_any(expr, pred))
}

/// Returns true when `pred` holds for `expr` or any expression nested in it. A closure body is
/// not walked: defining a closure evaluates nothing inside it. The match is exhaustive so a new
/// expression kind has to decide here.
fn expr_any(expr: &Expr, pred: &dyn Fn(&Expr) -> bool) -> bool {
    if pred(expr) {
        return true;
    }
    match &expr.kind {
        ExprKind::FunctionCall { args, .. }
        | ExprKind::ClosureCall { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. }
        | ExprKind::NewScopedObject { args, .. } => any_of(args.iter(), pred),
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            expr_any(object, pred) || any_of(args.iter(), pred)
        }
        ExprKind::NullsafeDynamicMethodCall { object, method, args } => {
            expr_any(object, pred) || expr_any(method, pred) || any_of(args.iter(), pred)
        }
        ExprKind::ExprCall { callee, args } => expr_any(callee, pred) || any_of(args.iter(), pred),
        ExprKind::NewDynamic { name_expr, args } => {
            expr_any(name_expr, pred) || any_of(args.iter(), pred)
        }
        ExprKind::NewDynamicObject { class_name, args, .. } => {
            expr_any(class_name, pred) || any_of(args.iter(), pred)
        }
        ExprKind::Assignment { target, value, result_target, .. } => {
            expr_any(target, pred)
                || expr_any(value, pred)
                || result_target.as_ref().is_some_and(|target| expr_any(target, pred))
        }
        ExprKind::BinaryOp { left, right, .. } => expr_any(left, pred) || expr_any(right, pred),
        ExprKind::InstanceOf { value, target } => {
            // `$x instanceof (expr)` evaluates the target expression, so a call inside it runs
            // while the operand is evaluated and can write the receiver.
            expr_any(value, pred)
                || matches!(target, InstanceOfTarget::Expr(target) if expr_any(target, pred))
        }
        ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::Throw(inner)
        | ExprKind::Clone(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Print(inner)
        | ExprKind::Spread(inner)
        | ExprKind::Reference(inner)
        | ExprKind::YieldFrom(inner)
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::PtrCast { expr: inner, .. }
        | ExprKind::BufferNew { len: inner, .. }
        | ExprKind::ObjectClassName { object: inner }
        | ExprKind::NamedArg { value: inner, .. }
        | ExprKind::IncludeValue { path: inner, .. } => expr_any(inner, pred),
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default }
        | ExprKind::Pipe { value, callable: default }
        | ExprKind::ArrayAccess { array: value, index: default } => {
            expr_any(value, pred) || expr_any(default, pred)
        }
        ExprKind::ArrayLiteral(items) => any_of(items.iter(), pred),
        ExprKind::ArrayLiteralAssoc(entries) => {
            entries.iter().any(|(key, value)| expr_any(key, pred) || expr_any(value, pred))
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            any_of(entries.iter().flat_map(|entry| entry.exprs()), pred)
        }
        ExprKind::Runtime(runtime) => any_of(runtime.exprs(), pred),
        ExprKind::Match { subject, arms, default } => {
            expr_any(subject, pred)
                || arms.iter().any(|(patterns, value)| {
                    patterns.iter().any(|pattern| expr_any(pattern, pred)) || expr_any(value, pred)
                })
                || default.as_ref().is_some_and(|default| expr_any(default, pred))
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            expr_any(condition, pred) || expr_any(then_expr, pred) || expr_any(else_expr, pred)
        }
        ExprKind::PropertyAccess { object, .. } | ExprKind::NullsafePropertyAccess { object, .. } => {
            expr_any(object, pred)
        }
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            expr_any(object, pred) || expr_any(property, pred)
        }
        // `$obj->m(...)` creates a first-class callable: the method is not called, but the
        // object expression IS evaluated (a constructor or call there can write the receiver).
        ExprKind::FirstClassCallable(CallableTarget::Method { object, .. }) => expr_any(object, pred),
        ExprKind::FirstClassCallable(_) => false,
        ExprKind::Yield { key, value } => {
            key.as_ref().is_some_and(|key| expr_any(key, pred))
                || value.as_ref().is_some_and(|value| expr_any(value, pred))
        }
        ExprKind::Closure { .. }
        | ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::Variable(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::PreIncrement(_)
        | ExprKind::PostIncrement(_)
        | ExprKind::PreDecrement(_)
        | ExprKind::PostDecrement(_)
        | ExprKind::ConstRef(_)
        | ExprKind::StaticPropertyAccess { .. }
        | ExprKind::This
        | ExprKind::ClassConstant { .. }
        | ExprKind::ScopedConstantAccess { .. }
        | ExprKind::MagicConstant(_) => false,
    }
}
