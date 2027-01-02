//! Purpose:
//! Evaluates the other arguments of a by-reference array builtin before its array is read.
//!
//! Called from:
//! - `function_calls::lower_function_call_unviewed`, before any array builtin path runs.
//! - `array_builtin_args::lower_static_array_push`, when a value boxed the receiver.
//!
//! Key details:
//! - PHP binds the array as a reference and reads it once every argument ran, so a later
//!   argument may replace it: `ksort($a, f())` sorts what `f()` left in `$a`. Loading the array
//!   first would keep a borrowed pointer to storage `f()` released.
//! - All arguments run in source order. A property receiver selects its object at its own turn,
//!   so `ksort($o->list, f())` keeps sorting the list of the object `$o` held before `f()`.
//! - Evaluated values live in synthetic locals owned by the call's argument scope, and the call
//!   is lowered again against them. That second lowering sees no argument left to evaluate.
//! - Only arguments that can run user code need this, so `ksort($a, SORT_STRING)` is unchanged.

use super::*;
use super::array_push_spread::{finish_scope, stage_lowered_value, stage_value};

/// Lowers a by-reference array builtin whose later arguments can run user code.
///
/// Returns `None`, leaving the call to the ordinary lowering, for every other call.
pub(super) fn lower_call(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let canonical = php_symbol_key(name.trim_start_matches('\\'));
    let builtin = crate::builtins::registry::lookup(&canonical)?;
    if builtin.spec.area != elephc_builtin_contract::Area::Array
        || ctx.functions.contains_key(name)
        || ctx.extern_functions.contains_key(name)
    {
        return None;
    }
    let sig = call_signature(ctx, &canonical, false)?;
    // A second reference, as in `array_multisort($a, $b)`, must keep its own place.
    if !sig.ref_params.first().copied().unwrap_or(false)
        || sig.ref_params.iter().skip(1).any(|by_ref| *by_ref)
    {
        return None;
    }
    let receiver_name = &sig.params.first()?.0;
    let receiver = args.iter().enumerate().position(|(index, arg)| match &arg.kind {
        ExprKind::NamedArg { name, .. } => name == receiver_name,
        ExprKind::Spread(_) => false,
        _ => index == 0,
    })?;
    if !args[receiver + 1..].iter().any(|arg| calls_user_code(argument_value(arg))) {
        return None;
    }
    let before = match &argument_value(&args[receiver]).kind {
        ExprKind::Variable(local) => Some(ctx.local_type(local).codegen_repr()),
        ExprKind::PropertyAccess { .. } | ExprKind::StaticPropertyAccess { .. } => None,
        // Reading a container element first binds it, which the place lowering does not model.
        _ => return None,
    };
    // The inline append already evaluates its values first.
    if canonical == "array_push" && matches!(before, Some(PhpType::Array(_))) {
        return None;
    }
    begin_call_argument_evaluation(ctx);
    let mut evaluated = args.to_vec();
    for (index, arg) in evaluated.iter_mut().enumerate() {
        let value = argument_value_mut(arg);
        // The array's turn selects the object whose property is bound; its value is read last.
        let value = if index != receiver {
            value
        } else if let ExprKind::PropertyAccess { object, .. } = &mut value.kind {
            object.as_mut()
        } else {
            continue;
        };
        if matches!(
            value.kind,
            ExprKind::StringLiteral(_) | ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_)
                | ExprKind::BoolLiteral(_) | ExprKind::Null | ExprKind::ConstRef(_) | ExprKind::This
                | ExprKind::Closure { .. } | ExprKind::FirstClassCallable(_)
        ) {
            continue;
        }
        let local = stage_value(ctx, value);
        *value = Expr::new(ExprKind::Variable(local), value.span);
    }
    let place = argument_value(&evaluated[receiver]);
    let boxed = matches!(&place.kind, ExprKind::Variable(local)
        if ctx.local_type(local).codegen_repr() == PhpType::Mixed);
    // An argument that took a known array by reference left it in a boxed cell, whose layout
    // `array_splice()` has to test at run time.
    let was_array = matches!(before, Some(PhpType::Array(_) | PhpType::AssocArray { .. }));
    let spliced = (canonical == "array_splice" && boxed && was_array
        && !args.iter().any(is_spread_arg))
        .then(|| exact_array_builtins::lower_splice(ctx, place, receiver, &evaluated, expr))
        .flatten();
    let result = match spliced {
        Some(result) => result,
        None => lower_function_call(ctx, &Name::from(name), &evaluated, expr),
    };
    Some(finish_scope(ctx, result))
}

/// Lowers a positional call again with its already evaluated `values` after the receiver.
pub(super) fn call_with_values(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    values: Vec<LoweredValue>,
    expr: &Expr,
) -> LoweredValue {
    begin_call_argument_evaluation(ctx);
    let mut evaluated = args.to_vec();
    for (arg, value) in evaluated[1..].iter_mut().zip(values) {
        let local = stage_lowered_value(ctx, value, arg.span);
        *arg = Expr::new(ExprKind::Variable(local), arg.span);
    }
    let result = lower_function_call(ctx, &Name::from(name), &evaluated, expr);
    finish_scope(ctx, result)
}

/// Returns the expression an argument passes, without its name or unpacking marker.
fn argument_value(arg: &Expr) -> &Expr {
    match &arg.kind {
        ExprKind::NamedArg { value, .. } | ExprKind::Spread(value) => value,
        _ => arg,
    }
}

/// Returns the expression `argument_value` does, for replacement.
fn argument_value_mut(arg: &mut Expr) -> &mut Expr {
    if matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_)) {
        return match &mut arg.kind {
            ExprKind::NamedArg { value, .. } | ExprKind::Spread(value) => value,
            _ => unreachable!("the argument was just matched as a named or unpacked one"),
        };
    }
    arg
}

/// Returns whether evaluating `expr` can replace an array bound by reference: it runs a call or
/// writes a variable, at any depth. Implicit calls (`__get`, `__toString`, destructors) are the
/// limit `docs/php/types.md` states.
pub(super) fn calls_user_code(expr: &Expr) -> bool {
    crate::ir_lower::stmt::evaluation_calls_or_writes(expr)
}
