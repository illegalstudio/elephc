//! Purpose:
//! Rejects a builtin's callback that names an abstract static method, with php-src's catchable
//! `TypeError`.
//!
//! Called from:
//! - `crate::ir_lower::expr::function_calls::lower_function_call_unviewed()`, before every
//!   lowering of the listed builtins.
//! - `crate::ir_lower::expr::descriptor_calls` for the `[static::class, 'm']` shape.
//!
//! Key details:
//! - Covers callbacks whose method is known here: `[X::class, 'm']`, `['X', 'm']`, `'X::m'`, and
//!   a local that holds one of them. `[static::class, 'm']` is checked per called class.
//! - `call_user_func*()` validates its callback before evaluating the other arguments, because
//!   php-src compiles it to a call of the callback; every other builtin validates it after. The
//!   callbacks covered have no side effects, so the check runs first either way and the throwing
//!   path evaluates the arguments itself.

use super::abstract_late_static_calls::{
    abstract_bound_method_message, emit_abstract_late_static_throws, AbstractMethodUse,
};
use super::*;

/// How a builtin reports an invalid callback.
struct CallbackParameter {
    /// Zero-based position of `$callback`.
    index: usize,
    /// The parameter also accepts `null`, which php-src's message mentions.
    nullable: bool,
    /// The other arguments are evaluated before the callback is validated.
    arguments_first: bool,
}

/// Returns the callback parameter of a builtin this check covers.
fn callback_parameter(function: &str) -> Option<CallbackParameter> {
    let (index, nullable, arguments_first) = match function {
        "call_user_func" | "call_user_func_array" => (0, false, false),
        "forward_static_call" | "forward_static_call_array" => (0, false, true),
        "array_map" => (0, true, true),
        "array_filter" => (1, true, true),
        "array_reduce" | "array_walk" | "array_walk_recursive" | "usort" | "uasort" | "uksort" => {
            (1, false, true)
        }
        _ => return None,
    };
    Some(CallbackParameter { index, nullable, arguments_first })
}

/// Throws php-src's invalid-callback `TypeError` when `name`'s callback is an abstract static
/// method.
///
/// Returns the placeholder result when the callback is always abstract. For `static::class` it
/// emits the called-class check and returns `None`: the caller lowers the call as usual in the
/// block that every other called class reaches.
pub(super) fn lower_abstract_static_callback(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let function = php_symbol_key(name.trim_start_matches('\\'));
    let parameter = callback_parameter(&function)?;
    if ctx.functions.contains_key(name) {
        return None;
    }
    let position = callback_position(args, parameter.index)?;
    let (receiver, method) = static_method_callback(ctx, argument_value(&args[position]))?;
    let span = expr.span;
    let prefix = format!(
        "{function}(): Argument #{} ($callback) must be a valid callback{}, ",
        parameter.index + 1,
        if parameter.nullable { " or null" } else { "" },
    );
    let evaluate_arguments = |ctx: &mut LoweringContext<'_, '_>| {
        if !parameter.arguments_first {
            return;
        }
        for (index, arg) in args.iter().enumerate() {
            if index != position {
                let value = lower_expr(ctx, argument_value(arg));
                crate::ir_lower::ownership::release_if_owned(ctx, value, Some(arg.span));
            }
        }
    };
    let method_use = AbstractMethodUse::Callback;
    if let Some(reason) = abstract_bound_method_message(ctx, &receiver, &method, method_use) {
        evaluate_arguments(ctx);
        let result_type = ctx.builtin_call_types.get(&span).cloned().unwrap_or(PhpType::Mixed);
        return Some(crate::ir_lower::stmt::lower_throw_access_exception_expr_as(
            ctx, "TypeError", &format!("{prefix}{reason}"), span, result_type,
        ));
    }
    emit_abstract_late_static_throws(ctx, &receiver, &method, method_use, span, |ctx, reason| {
        evaluate_arguments(ctx);
        crate::ir_lower::stmt::lower_throw_access_exception(
            ctx, "TypeError", &format!("{prefix}{reason}"), span,
        );
    });
    None
}

/// Returns the receiver and method of a literal `[static::class, 'method']` callback.
pub(super) fn static_class_callback(items: &[Expr]) -> Option<(&StaticReceiver, &str)> {
    match items {
        [Expr { kind: ExprKind::ClassConstant { receiver: receiver @ StaticReceiver::Static }, .. },
         Expr { kind: ExprKind::StringLiteral(method), .. }] => Some((receiver, method)),
        _ => None,
    }
}

/// Finds the source argument bound to the callback parameter, or `None` when a spread may
/// supply it.
fn callback_position(args: &[Expr], parameter_index: usize) -> Option<usize> {
    let named = args.iter().position(|arg| {
        matches!(&arg.kind, ExprKind::NamedArg { name, .. } if name == "callback")
    });
    if named.is_some() {
        return named;
    }
    args.iter()
        .take(parameter_index + 1)
        .all(|arg| !matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_)))
        .then_some(parameter_index)
        .filter(|index| *index < args.len())
}

/// Returns the expression an argument evaluates, without its name or spread marker.
fn argument_value(arg: &Expr) -> &Expr {
    match &arg.kind {
        ExprKind::NamedArg { value, .. } => value,
        ExprKind::Spread(inner) => inner,
        _ => arg,
    }
}

/// Resolves a callback expression to the static method it names, when that is known here.
fn static_method_callback(
    ctx: &LoweringContext<'_, '_>,
    callback: &Expr,
) -> Option<(StaticReceiver, String)> {
    if let ExprKind::ArrayLiteral(items) = &callback.kind {
        if let Some((receiver, method)) = static_class_callback(items) {
            return Some((receiver.clone(), method.to_string()));
        }
    }
    // `X::m(...)` raises its own `Error` when the callable is created.
    if matches!(callback.kind, ExprKind::FirstClassCallable(_)) {
        return None;
    }
    match static_callable_binding_for_expr(ctx, callback)? {
        StaticCallableBinding::StaticMethod { receiver, method }
        | StaticCallableBinding::StaticMethodDescriptor { receiver, method } => Some((receiver, method)),
        _ => None,
    }
}
