//! Purpose:
//! Declarative eval registry entry for `stream_context_get_options`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Returns persisted context options or an empty associative array.

eval_builtin! {
    contract: "stream_context_get_options",
    area: Filesystem,
    direct: Filesystem,
    values: Filesystem,
}

use super::super::super::*;

/// Evaluates `stream_context_get_options($context)`.
pub(in crate::interpreter) fn eval_stream_context_get_options_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [stream_context] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let stream_context = eval_expr(stream_context, context, scope, values)?;
    eval_stream_context_get_options_result(stream_context, context, values)
}

/// Returns options for an already evaluated stream context resource.
pub(in crate::interpreter) fn eval_stream_context_get_options_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [stream_context] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    eval_stream_context_get_options_result(*stream_context, context, values)
}

/// Returns persisted stream context options or an empty associative array.
pub(in crate::interpreter) fn eval_stream_context_get_options_result(
    stream_context: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let id = super::stream_context_set_option::eval_stream_context_resource_id(stream_context, values)?;
    match eval_context_options(id, context, values)? {
        Some(options) => Ok(options),
        None => values.assoc_new(0),
    }
}

/// Whether a context payload lives in the compiled program: its default context or one of its
/// `stream_context_create()` records (heap addresses, below `1 << 48`). Eval-created contexts
/// carry ids at `1 << 62` and above and keep their options in eval's own table.
fn is_host_context(id: i64) -> bool {
    id == crate::stream_resources::EVAL_DEFAULT_CONTEXT_PAYLOAD || (0x10000..(1i64 << 48)).contains(&id)
}

/// The options of one context: the host's contexts keep them in the compiled runtime, every
/// other context in eval's own table.
pub(in crate::interpreter) fn eval_context_options(
    id: i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if is_host_context(id) {
        return values.runtime_context_options(id);
    }
    Ok(context.stream_resources().stream_context_options(id))
}

/// Stores the options of one context, routing the host's contexts to the compiled runtime.
pub(in crate::interpreter) fn eval_store_context_options(
    id: i64,
    options: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if is_host_context(id) {
        let options = match options {
            Some(options) => options,
            None => values.assoc_new(0)?,
        };
        return values.runtime_set_context_options(id, options);
    }
    Ok(context.stream_resources_mut().set_stream_context_options(id, options))
}
