//! Purpose:
//! Lowers a call naming a parameter its callee does not declare into php's run-time behaviour:
//! evaluate the receiver and the arguments up to the offending one, then throw
//! `Error: Unknown named parameter $x`.
//!
//! Called from:
//! - `crate::ir_lower::expr::lower_expr_inner`
//!
//! Key details:
//! - The checker records `ThrowAccessKind::UnknownNamedParameter` on the call expression instead
//!   of refusing the program: php binds named arguments when the call RUNS, so the build stands.
//! - php sends arguments in order and raises at the unknown one, so later arguments are never
//!   evaluated, while earlier ones and the offending value itself are.
//! - Constructors are handled where `new` is lowered; this covers every other call form.

use super::*;

/// Lowers `expr` when the checker deferred an unknown named argument on it, else `None`.
pub(super) fn lower_unknown_named_argument(
    ctx: &mut LoweringContext<'_, '_>,
    expr: &Expr,
) -> Option<LoweredValue> {
    if ctx.throw_access_sites.is_empty() {
        return None;
    }
    let (receiver, args): (Option<&Expr>, &[Expr]) = match &expr.kind {
        ExprKind::FunctionCall { args, .. }
        | ExprKind::ClosureCall { args, .. }
        | ExprKind::StaticMethodCall { args, .. } => (None, args),
        ExprKind::ExprCall { callee, args } => (Some(callee), args),
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => (Some(object), args),
        _ => return None,
    };
    let message = match ctx.throw_access_site(expr.span).map(|info| &info.kind) {
        Some(crate::types::ThrowAccessKind::UnknownNamedParameter { message }) => message.clone(),
        _ => return None,
    };
    // A variadic internal function's wording names no parameter: its offender is the last named
    // argument, which is where the rejection can first be certain.
    let unknown = message.rsplit_once('$').map(|(_, name)| name);
    let last = args
        .iter()
        .position(|arg| match (&arg.kind, unknown) {
            (ExprKind::NamedArg { name, .. }, Some(unknown)) => name == unknown,
            _ => false,
        })
        .or_else(|| args.iter().rposition(|arg| matches!(arg.kind, ExprKind::NamedArg { .. })))
        .unwrap_or(args.len().saturating_sub(1));
    if let Some(receiver) = receiver {
        let value = lower_expr(ctx, receiver);
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(receiver.span));
    }
    let evaluated = &args[..args.len().min(last + 1)];
    let operands = call_arg_coercion::lower_args_with_signature(ctx, None, evaluated);
    nullable_method_calls::release_owned_call_arg_temporaries(
        ctx,
        &operands,
        None,
        &ReturnArgAlias::None,
        expr.span,
    );
    // php's variadic internal functions raise `ArgumentCountError`; every other callee `Error`.
    let class = if message.ends_with("does not accept unknown named parameters") {
        "ArgumentCountError"
    } else {
        "Error"
    };
    Some(crate::ir_lower::stmt::lower_throw_access_class_expr(ctx, class, &message, expr.span))
}
