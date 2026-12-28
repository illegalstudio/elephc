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
use crate::runtime_hooks::owner_frames::with_runtime_owners;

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
    if context.semantic_profile().contains(elephc_semantics::StrictFeature::Mixed) {
        let arguments = args.iter().cloned().map(EvalCallArg::positional).collect::<Vec<_>>();
        return eval_owned_builtin_call("call_user_func", &arguments, false, context, scope, values);
    }
    let callback = eval_owned_expr(&args[0], context, scope, values)?;
    if let Some(name) = eval_owned_argument_callback_name(callback, context, Some(scope), values)? {
        // `forward_static_call()` binds its callback from an internal frame, never strictly,
        // and refuses a frame without a class scope even for a builtin callback: the general
        // path below does both once the arguments are evaluated in the caller's own mode.
        if eval_builtin_uses_owned_arguments(&name) && !forwarding {
            let arguments = args[1..].iter().cloned().map(EvalCallArg::positional).collect::<Vec<_>>();
            let result = with_runtime_owners(&callback, ||
                eval_builtin_call_by_value(&name, &arguments, context, scope, values));
            return finish_eval_argument_values(result, [callback], context, values);
        }
    }
    let mut operands = vec![callback];
    for argument in &args[1..] {
        match with_runtime_owners(&operands, || eval_owned_expr(argument, context, scope, values)) {
            Ok(value) => operands.push(value),
            Err(status) => return finish_eval_argument_values(Err(status), operands, context, values),
        }
    }
    let borrowed = operands.iter().copied().map(RuntimeCellHandle::borrowed).collect();
    let result = with_runtime_owners(&operands, ||
        eval_call_user_func_values_as(function_name, borrowed, Some(scope), context, values));
    finish_eval_argument_values(result, operands, context, values)
}

/// Dispatches `call_user_func` after its callback and arguments are already evaluated.
pub(in crate::interpreter) fn eval_call_user_func_with_values(
    evaluated_args: Vec<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_call_user_func_with_values_from_scope(evaluated_args, None, context, values)
}
