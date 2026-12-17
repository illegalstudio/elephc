//! Purpose:
//! Eval registry entry for `forward_static_call_array`.
//!
//! Called from:
//! - `crate::interpreter::builtins::core`.
//!
//! Key details:
//! - Runs the `call_user_func_array()` paths under its own name: callback errors name
//!   `forward_static_call_array()`, and `registry::callable::forward_static_call` gives a
//!   static method callback the frame's called class.

use super::super::super::*;
use super::call_user_func_array::eval_builtin_call_user_func_array_as;

eval_builtin! {
    contract: "forward_static_call_array",
    area: Core,
    source_arguments: true,
    direct: Core,
    values: Core,
}

/// Evaluates `forward_static_call_array($callback, $args)` inside a runtime eval fragment.
pub(in crate::interpreter) fn eval_builtin_forward_static_call_array(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_call_user_func_array_as("forward_static_call_array", args, context, scope, values)
}
