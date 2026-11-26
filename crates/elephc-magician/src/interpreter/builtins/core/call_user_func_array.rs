//! Purpose:
//! Eval registry entry and wrapper implementation for `call_user_func_array`.
//!
//! Called from:
//! - `crate::interpreter::builtins::core`.
//!
//! Key details:
//! - Callable normalization and invocation stay in `registry::callable` because
//!   the callable engine is shared beyond this builtin.

use super::super::super::*;
use super::super::registry::{
    eval_call_user_func_array_values_as, eval_call_user_func_array_with_values_from_scope,
};
use super::func_args::eval_literal_func_args_callback;
use crate::runtime_hooks::owner_frames::{RuntimeOwnerSlot, with_runtime_owners};

eval_builtin! {
    contract: "call_user_func_array",
    area: Core,
    source_arguments: true,
    direct: Core,
    values: Core,
}

/// Evaluates `call_user_func_array($name, $args)` inside a runtime eval fragment.
pub(in crate::interpreter) fn eval_builtin_call_user_func_array(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_call_user_func_array_as("call_user_func_array", args, context, scope, values)
}

/// Evaluates `call_user_func_array()` or `forward_static_call_array()`, as `function_name`
/// says, inside a runtime eval fragment.
pub(in crate::interpreter) fn eval_builtin_call_user_func_array_as(
    function_name: &str,
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [callback, arg_array] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    // php-src compiles a literal `call_user_func_array('func_*', [...])` into the direct call,
    // but not `forward_static_call_array()`, whose callback is a dynamic call that the general
    // path refuses. That path also binds a builtin callback from `forward_static_call_array()`'s
    // internal frame, never strictly.
    let forwarding = function_name == "forward_static_call_array";
    if let Some(name) = eval_literal_func_args_callback(callback).filter(|_| !forwarding) {
        return eval_literal_func_args_array_call(name, arg_array, context, scope, values);
    }
    let callback = RuntimeOwnerSlot::new(eval_owned_expr(callback, context, scope, values)?);
    let callback_name = with_runtime_owners(&callback, || {
        eval_owned_argument_callback_name(callback.borrowed(), context, Some(scope), values)
    })?;
    if let Some(name) = callback_name {
        if eval_builtin_uses_owned_arguments(&name) {
            let result = with_runtime_owners(&callback, || {
                eval_builtin_call_array_expr(&name, arg_array, context, scope, values)
            });
            return finish_eval_argument_values(result, [callback.take()], context, values);
        }
    }
    let result = with_runtime_owners(&callback, || {
        with_eval_operands(&[arg_array], context, scope, values, |args, context, scope, values| {
            eval_call_user_func_array_with_values_from_scope(
                callback.borrowed(), args[0], Some(scope), context, values,
            )
        })
    });
    finish_eval_argument_values(result, [callback.take()], context, values)
}

/// Invokes a literal `func_*` callback using one runtime `call_user_func_array` argument list.
fn eval_literal_func_args_array_call(
    name: &str,
    arg_array: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    with_eval_operands(&[arg_array], context, scope, values, |args, context, _, values| {
        let arg_array = args[0];
        if !values.is_array_like(arg_array)? {
            return Err(EvalStatus::RuntimeFatal);
        }
        with_eval_array_call_arguments(arg_array, context, values, |arguments, context, values| {
            if arguments.iter().any(|arg| {
                arg.name.as_deref()
                    .is_some_and(|argument| name != "func_get_arg" || argument != "position")
            }) {
                return Err(EvalStatus::RuntimeFatal);
            }
            let evaluated_values = arguments.iter().map(|arg| arg.value).collect::<Vec<_>>();
            match name {
                "func_get_arg" => eval_func_get_arg_values_result(&evaluated_values, context, values),
                "func_get_args" => eval_func_get_args_values_result(&evaluated_values, context, values),
                "func_num_args" => eval_func_num_args_values_result(&evaluated_values, context, values),
                _ => unreachable!("literal func-args callback was canonicalized"),
            }
        })
    })
}

/// Dispatches `call_user_func_array` after callback and array arguments are evaluated.
pub(in crate::interpreter) fn eval_call_user_func_array_with_values(
    callback: RuntimeCellHandle,
    arg_array: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_call_user_func_array_with_values_from_scope(callback, arg_array, None, context, values)
}
