//! Purpose:
//! Rejects a builtin's callback that names an abstract static method, with php-src's catchable
//! `TypeError`.
//!
//! Called from:
//! - `crate::ir_lower::expr::function_calls::lower_function_call_unviewed()`, before every
//!   lowering of the listed builtins.
//! - `crate::ir_lower::expr::closure_calls::lower_closure_call()` for `$callable(...)`.
//! - `crate::ir_lower::expr::descriptor_calls` for the `[static::class, 'm']` shape.
//!
//! Key details:
//! - Covers callbacks whose method is known here: `[X::class, 'm']`, `['X', 'm']`, `'X::m'`, and
//!   a local that holds one of them. `[static::class, 'm']` is checked per called class.
//! - Any other variable is compared at run time with each abstract static method of the
//!   program, as `[$class, $method]` or `"class::method"`. The names decide, so an eval-declared
//!   class never matches. A program without such methods gets no check.
//! - `call_user_func*()` validates its callback before evaluating the other arguments, because
//!   php-src compiles it to a call of the callback; every other builtin validates it after. The
//!   callbacks covered have no side effects, so the check runs first either way and the throwing
//!   path evaluates the arguments itself.

use super::abstract_late_static_calls::{
    abstract_bound_method_message, declared_class_abstract_methods, emit_abstract_late_static_throws, AbstractMethodUse,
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
    let callback = argument_value(&args[position]);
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
    let mut reject = |ctx: &mut LoweringContext<'_, '_>, reason: &str| {
        evaluate_arguments(ctx);
        crate::ir_lower::stmt::lower_throw_access_exception(
            ctx, "TypeError", &format!("{prefix}{reason}"), span,
        );
    };
    let method_use = AbstractMethodUse::Callback;
    let Some((receiver, method)) = static_method_callback(ctx, callback) else {
        if let ExprKind::Variable(name) = &callback.kind {
            emit_stored_callback_throws(ctx, name, method_use, span, &mut reject);
        }
        return None;
    };
    if let Some(reason) = abstract_bound_method_message(ctx, &receiver, &method, method_use) {
        evaluate_arguments(ctx);
        let result_type = ctx.builtin_call_types.get(&span).cloned().unwrap_or(PhpType::Mixed);
        return Some(crate::ir_lower::stmt::lower_throw_access_exception_expr_as(
            ctx, "TypeError", &format!("{prefix}{reason}"), span, result_type,
        ));
    }
    emit_abstract_late_static_throws(ctx, &receiver, &method, method_use, span, reject);
    None
}

/// Throws php-src's "Cannot call abstract method" `Error` when `$name(...)` is about to call an
/// abstract static method, before its arguments are evaluated.
pub(super) fn emit_stored_callable_call_guard(ctx: &mut LoweringContext<'_, '_>, name: &str, span: Span) {
    emit_stored_callback_throws(ctx, name, AbstractMethodUse::Call, span, &mut |ctx, message| {
        crate::ir_lower::stmt::lower_throw_access_error(ctx, message, span);
    });
}

/// Compares the callable held by variable `name` with every abstract static method, with `throw`
/// lowering the rejection of a match. Lowering continues in the block every other value reaches.
fn emit_stored_callback_throws(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    method_use: AbstractMethodUse,
    span: Span,
    throw: &mut dyn FnMut(&mut LoweringContext<'_, '_>, &str),
) {
    use crate::synthetic_class::{e_binop, e_call, e_index, e_int, e_str, e_var};
    let (may_be_array, may_be_string) = match ctx.local_type(name).codegen_repr() {
        PhpType::Mixed | PhpType::Union(_) => (true, true),
        PhpType::Str => (false, true),
        PhpType::Array(element) => {
            (matches!(element.codegen_repr(), PhpType::Str | PhpType::Mixed), false)
        }
        _ => (false, false),
    };
    if !may_be_array && !may_be_string {
        return;
    }
    let methods = declared_class_abstract_methods(ctx, method_use);
    if methods.is_empty() {
        return;
    }
    let value = || e_var(name);
    let and = |left, right| e_binop(left, BinOp::And, right);
    // A leading `\\` is part of the spelling PHP accepts for a class name.
    let same_name = |actual: Expr, expected: &str| {
        let actual = e_call("ltrim", vec![actual, e_str("\\")]);
        e_binop(e_call("strcasecmp", vec![actual, e_str(expected)]), BinOp::StrictEq, e_int(0))
    };
    let mut arms = Vec::new();
    if may_be_array {
        let member = |index| e_index(value(), e_int(index));
        let has = |index| e_call("array_key_exists", vec![e_int(index), value()]);
        let pair = and(
            and(e_call("is_array", vec![value()]), e_binop(e_call("count", vec![value()]), BinOp::StrictEq, e_int(2))),
            and(
                and(has(0), has(1)),
                and(e_call("is_string", vec![member(0)]), e_call("is_string", vec![member(1)])),
            ),
        );
        let matches = methods.iter().map(|(class, method, message)| {
            let method = e_binop(e_call("strcasecmp", vec![member(1), e_str(method)]), BinOp::StrictEq, e_int(0));
            (and(method, same_name(member(0), class)), message.clone())
        });
        emit_shape_checks(ctx, pair, matches.collect(), span, &mut arms);
    }
    if may_be_string {
        let matches = methods.iter().map(|(class, method, message)| {
            (same_name(value(), &format!("{class}::{method}")), message.clone())
        });
        emit_shape_checks(ctx, e_call("is_string", vec![value()]), matches.collect(), span, &mut arms);
    }
    let initialized = ctx.initialized_slots_snapshot();
    let resume = ctx.builder.create_named_block("abstract_callback.resume", Vec::new());
    branch_to(ctx, resume);
    for (block, message) in arms {
        ctx.builder.position_at_end(block);
        ctx.restore_initialized_slots(initialized.clone());
        throw(ctx, &message);
    }
    ctx.builder.position_at_end(resume);
    ctx.restore_initialized_slots(initialized);
}

/// Tests `matches` in order when `shape` holds, adding one block per match to `arms`. Lowering
/// continues in the block reached when nothing matches.
fn emit_shape_checks(
    ctx: &mut LoweringContext<'_, '_>,
    shape: Expr,
    matches: Vec<(Expr, String)>,
    span: Span,
    arms: &mut Vec<(BlockId, String)>,
) {
    let candidate = ctx.builder.create_named_block("abstract_callback.candidate", Vec::new());
    let done = ctx.builder.create_named_block("abstract_callback.done", Vec::new());
    branch_on(ctx, &shape, candidate, done, span);
    ctx.builder.position_at_end(candidate);
    for (condition, message) in matches {
        let throw = ctx.builder.create_named_block("abstract_callback.throw", Vec::new());
        let next = ctx.builder.create_named_block("abstract_callback.next", Vec::new());
        branch_on(ctx, &condition, throw, next, span);
        arms.push((throw, message));
        ctx.builder.position_at_end(next);
    }
    branch_to(ctx, done);
    ctx.builder.position_at_end(done);
}

/// Evaluates a boolean condition and branches on it.
fn branch_on(ctx: &mut LoweringContext<'_, '_>, condition: &Expr, then_target: BlockId, else_target: BlockId, span: Span) {
    let value = lower_expr(ctx, condition);
    debug_assert_eq!(ctx.builder.value_php_type(value.value).codegen_repr(), PhpType::Bool, "at {span:?}");
    ctx.builder.terminate(Terminator::CondBr {
        cond: value.value,
        then_target,
        then_args: Vec::new(),
        else_target,
        else_args: Vec::new(),
    });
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
