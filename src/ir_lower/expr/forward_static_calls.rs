//! Purpose:
//! Lowers `forward_static_call()` and `forward_static_call_array()`: `call_user_func*()` whose
//! static method callback keeps the caller's late static binding.
//!
//! Called from:
//! - `crate::ir_lower::expr::function_calls::lower_function_call_unviewed()`, before every
//!   `call_user_func*()` lowering.
//!
//! Key details:
//! - php-src resolves the callback like `call_user_func()` does, then runs a static method with
//!   the caller's called class when that class is the callback's class or one of its
//!   descendants (`ZEND_FUNCTION(forward_static_call)`). A callback resolved at compile time to
//!   a static method gets a `@forward@Class::method` descriptor whose operand is that called
//!   class; codegen binds `Class`'s own implementation, as `call_user_func()` would.
//! - The callback's class `X` and the lexical class `L` decide the called class: when `L` is
//!   `X` or extends it, every called class of this frame extends `X` too; when `X` extends `L`,
//!   only some do, and a compare chain over `X`'s family picks between the frame's called class
//!   and `X`; unrelated classes never forward.
//! - `forward_static_call()` outside a class scope throws `Error` once its arguments are
//!   evaluated; `forward_static_call_array()` has no such check and calls like
//!   `call_user_func_array()`.
//! - Any other callback (a function, a closure, an object method, or one known only at run
//!   time) is handed back to the `call_user_func*()` lowering, which calls it unchanged.

use super::*;

/// The outcome of the `forward_static_call*()` interception.
pub(super) enum ForwardStaticCall {
    /// The call is not `forward_static_call*()`.
    NotForwarding,
    /// The call is lowered completely.
    Lowered(LoweredValue),
    /// The callback never forwards the called class: lower it as this `call_user_func*()`.
    AsCallUserFunc(&'static str),
}

/// Intercepts `forward_static_call()` and `forward_static_call_array()` calls.
pub(super) fn lower_forward_static_call(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> ForwardStaticCall {
    let (array_form, equivalent) = match php_symbol_key(name.trim_start_matches('\\')).as_str() {
        "forward_static_call" => (false, "call_user_func"),
        "forward_static_call_array" => (true, "call_user_func_array"),
        _ => return ForwardStaticCall::NotForwarding,
    };
    if !array_form && ctx.current_class.is_none() {
        return ForwardStaticCall::Lowered(lower_without_class_scope(ctx, args, expr));
    }
    match lower_forwarded_static_method(ctx, array_form, args, expr) {
        Some(value) => ForwardStaticCall::Lowered(value),
        None => ForwardStaticCall::AsCallUserFunc(equivalent),
    }
}

/// Evaluates the arguments of a `forward_static_call()` made outside a class scope, then throws
/// the `Error` php-src raises before calling anything.
fn lower_without_class_scope(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
    for arg in args {
        let value_expr = match &arg.kind {
            ExprKind::NamedArg { value, .. } => value.as_ref(),
            ExprKind::Spread(inner) => inner.as_ref(),
            _ => arg,
        };
        let value = lower_expr(ctx, value_expr);
        release_discarded_branch_value(ctx, value, arg.span);
    }
    crate::ir_lower::stmt::lower_throw_access_exception_expr_as(
        ctx,
        "Error",
        "Cannot call forward_static_call() when no class scope is active",
        expr.span,
        fallback_expr_type(expr),
    )
}

/// Lowers the call through a forwarding descriptor when its callback is a static method that
/// this frame's called class may extend; `None` leaves it to `call_user_func*()`.
fn lower_forwarded_static_method(
    ctx: &mut LoweringContext<'_, '_>,
    array_form: bool,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let (callback_expr, rest) = args.split_first()?;
    if args.iter().any(|arg| matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_)) && array_form)
        || matches!(callback_expr.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_))
        || (array_form && rest.len() != 1)
    {
        return None;
    }
    let scope = ctx.current_class.clone()?;
    if !ctx.local_slots.contains_key(crate::names::CALLED_CLASS_ID_LOCAL) && !ctx.local_slots.contains_key("this") {
        return None;
    }
    // Every form `static_call_user_func_callback` resolves (a string or array literal, a
    // first-class callable, or a local holding one) evaluates without side effects, so the
    // descriptor built below replaces the callback's own evaluation.
    let binding = static_call_user_func_callback(ctx, callback_expr)?;
    let (receiver, method) = match &binding {
        StaticCallableBinding::StaticMethod { receiver, method }
        | StaticCallableBinding::StaticMethodDescriptor { receiver, method } => (receiver.clone(), method.clone()),
        _ => return None,
    };
    // `static::m` already runs with the frame's called class.
    if matches!(receiver, StaticReceiver::Static) {
        return None;
    }
    let class_name = static_receiver_class_name(ctx, &receiver)?;
    let signature = signature_for_static_callable_binding(ctx, binding)?;
    let called_class = if is_same_or_descendant_class(ctx, &scope, &class_name) {
        load_called_class_id(ctx, expr.span)
    } else if is_same_or_descendant_class(ctx, &class_name, &scope) {
        forwarded_called_class_of_descendant(ctx, &class_name, expr.span)?
    } else {
        return None;
    };
    let data = ctx.intern_string(&format!("@forward@{}::{}", class_name, method));
    let callback = ctx.emit_value(
        Op::CallableValueNew,
        vec![called_class.value],
        Some(Immediate::ProfiledData {
            data,
            strict_php: crate::strict_php::is_enabled(),
        }),
        PhpType::Callable,
        Op::CallableValueNew.default_effects(),
        Some(expr.span),
    );
    Some(if array_form {
        lower_call_user_func_array_from_lowered_callback(ctx, callback, &rest[0], Some(&signature), expr)
    } else {
        lower_call_user_func_from_lowered_callback(ctx, callback, rest, Some(&signature), expr)
    })
}

/// Loads the frame's called class id.
fn load_called_class_id(ctx: &mut LoweringContext<'_, '_>, span: Span) -> LoweredValue {
    ctx.emit_value(
        Op::LoadCalledClassId,
        Vec::new(),
        None,
        PhpType::Int,
        Op::LoadCalledClassId.default_effects(),
        Some(span),
    )
}

/// Picks the called class for a callback class that extends the lexical class: the frame's
/// called class when it is `class_name` or one of its descendants, `class_name` otherwise.
fn forwarded_called_class_of_descendant(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    span: Span,
) -> Option<LoweredValue> {
    let own_id = ctx.classes.get(class_name)?.class_id;
    let mut family = ctx
        .classes
        .iter()
        .filter(|(name, _)| is_same_or_descendant_class(ctx, name, class_name))
        .map(|(_, info)| info.class_id)
        .collect::<Vec<_>>();
    family.sort_unstable();
    let called_class = load_called_class_id(ctx, span);
    let merge = ctx
        .builder
        .create_named_block("forward_static.class", vec![(IrType::I64, PhpType::Int)]);
    for class_id in family {
        let class_id_value = const_class_id(ctx, class_id, span);
        let is_member = ctx.emit_value(
            Op::ICmp,
            vec![called_class.value, class_id_value.value],
            Some(Immediate::CmpPredicate(CmpPredicate::Eq)),
            PhpType::Bool,
            Op::ICmp.default_effects(),
            Some(span),
        );
        let next = ctx.builder.create_named_block("forward_static.next", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: is_member.value,
            then_target: merge,
            then_args: vec![called_class.value],
            else_target: next,
            else_args: Vec::new(),
        });
        ctx.builder.position_at_end(next);
    }
    let own_id_value = const_class_id(ctx, own_id, span);
    ctx.builder.terminate(Terminator::Br {
        target: merge,
        args: vec![own_id_value.value],
    });
    ctx.builder.position_at_end(merge);
    Some(LoweredValue { value: ctx.builder.block_param(merge, 0), ir_type: IrType::I64 })
}

/// Emits a class id constant.
fn const_class_id(ctx: &mut LoweringContext<'_, '_>, class_id: u64, span: Span) -> LoweredValue {
    ctx.emit_value(
        Op::ConstI64,
        Vec::new(),
        Some(Immediate::I64(class_id as i64)),
        PhpType::Int,
        Op::ConstI64.default_effects(),
        Some(span),
    )
}
