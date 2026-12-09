//! Purpose:
//! Declarative eval registry entry for `stream_context_set_default`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Installs the options on the host's shared default context and returns that resource.

eval_builtin! {
    contract: "stream_context_set_default",
    area: Filesystem,
    direct: Filesystem,
    values: Filesystem,
}

use super::super::super::*;

/// Evaluates `stream_context_set_default($options)`.
pub(in crate::interpreter) fn eval_stream_context_set_default_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [options] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let options = eval_expr(options, context, scope, values)?;
    eval_stream_context_set_default_declared_values_result(&[options], context, values)
}

/// Installs the options on the host's default context and returns it.
pub(in crate::interpreter) fn eval_stream_context_set_default_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [options] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    super::stream_context_get_default::eval_default_context_install_options(*options, values)?;
    super::stream_context_get_default::eval_stream_context_get_default_result(context, values)
}
