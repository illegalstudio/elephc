//! Purpose:
//! Eval registry entry and wrapper implementation for `call_user_func`.
//!
//! Called from:
//! - `crate::interpreter::builtins::core`.
//!
//! Key details:
//! - Callable normalization and invocation stay in `registry::callable` because
//!   those helpers are shared by ordinary dynamic calls, arrays, reflection, and
//!   `call_user_func_array`.

use super::super::super::*;
use super::super::registry::{eval_call_user_func_values_as, eval_call_user_func_with_values_from_scope};
use super::func_args::eval_literal_func_args_callback;
use crate::runtime_hooks::owner_frames::{RuntimeOwnerSlot, with_runtime_owners};

eval_builtin! {
    contract: "call_user_func",
    area: Core,
    source_arguments: true,
    direct: Core,
    values: Core,
}

/// Evaluates `call_user_func($name, ...$args)` inside a runtime eval fragment.
pub(in crate::interpreter) fn eval_builtin_call_user_func(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_call_user_func_as("call_user_func", args, context, scope, values)
}

/// Evaluates `call_user_func()` or `forward_static_call()`, as `function_name` says, inside a
/// runtime eval fragment.
pub(in crate::interpreter) fn eval_builtin_call_user_func_as(
    function_name: &str,
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if args.is_empty() {
        return Err(EvalStatus::RuntimeFatal);
    }
    // php-src compiles a literal `call_user_func('func_*', ...)` into the direct call. It does
    // not for `forward_static_call()`, whose callback is a dynamic call: the general path
    // throws `Cannot call func_*() dynamically` for it (or the class-scope `Error` first).
    let forwarding = function_name == "forward_static_call";
    if let Some(name) = eval_literal_func_args_callback(&args[0]).filter(|_| !forwarding) {
        return match name {
            "func_get_arg" => eval_builtin_func_get_arg(&args[1..], context, scope, values),
            "func_get_args" => eval_builtin_func_get_args(&args[1..], context, scope, values),
            "func_num_args" => eval_builtin_func_num_args(&args[1..], context, values),
            _ => unreachable!("literal func-args callback was canonicalized"),
        };
    }
    with_eval_callback_operand(&args[0], context, scope, values, |name, callback, context, scope, values| {
        // Forwarding binds from an internal frame and must also check class scope.
        if let Some(name) = name.filter(|_| !forwarding) {
            let arguments = args[1..].iter().cloned().map(EvalCallArg::positional).collect::<Vec<_>>();
            return with_runtime_owners(callback, || {
                eval_builtin_call_by_value(name, &arguments, context, scope, values)
            });
        }
        with_eval_operand_iter(Some(callback.take()), args[1..].iter(), context, scope, values,
            |operands, context, scope, values| {
                let borrowed = operands.iter().copied().map(RuntimeCellHandle::borrowed).collect();
                eval_call_user_func_values_as(function_name, borrowed, Some(scope), context, values)
            },
        )
    })
}

/// Keeps the callback lease through the preflight probe and retires it unless dispatch transfers it.
pub(super) fn with_eval_callback_operand<V: RuntimeValueOps>(
    callback: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut V,
    dispatch: impl FnOnce(
        Option<&str>, &RuntimeOwnerSlot, &mut ElephcEvalContext, &mut ElephcEvalScope, &mut V,
    ) -> Result<RuntimeCellHandle, EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let callback = RuntimeOwnerSlot::new(eval_owned_expr(callback, context, scope, values)?);
    let name = with_runtime_owners(&callback, || {
        eval_owned_argument_callback_name(callback.borrowed(), context, Some(scope), values)
    });
    let result = name.and_then(|name| dispatch(name.as_deref(), &callback, context, scope, values));
    match callback.take_optional() {
        Some(callback) => finish_eval_argument_values(result, [callback], context, values),
        None => result,
    }
}

/// Dispatches `call_user_func` after its callback and arguments are already evaluated.
pub(in crate::interpreter) fn eval_call_user_func_with_values(
    evaluated_args: Vec<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_call_user_func_with_values_from_scope(evaluated_args, None, context, values)
}
