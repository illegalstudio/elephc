//! Purpose:
//! Eval registry entry for `forward_static_call`.
//!
//! Called from:
//! - `crate::interpreter::builtins::core`.
//!
//! Key details:
//! - Runs the `call_user_func()` paths under its own name: callback errors name
//!   `forward_static_call()`, and `registry::callable::forward_static_call` gives a static
//!   method callback the frame's called class.

use super::super::super::*;
use super::call_user_func::eval_builtin_call_user_func_as;

eval_builtin! {
    contract: "forward_static_call",
    area: Core,
    source_arguments: true,
    direct: Core,
    values: Core,
}

/// Evaluates `forward_static_call($callback, ...$args)` inside a runtime eval fragment.
pub(in crate::interpreter) fn eval_builtin_forward_static_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_call_user_func_as("forward_static_call", args, context, scope, values)
}
