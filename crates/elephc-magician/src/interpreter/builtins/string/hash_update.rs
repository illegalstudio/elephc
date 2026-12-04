//! Purpose:
//! Declarative eval registry entry for `hash_update`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Direct and evaluated-argument dispatch stay in this leaf.
//! - Hash context resources are owned by the eval context stream table.

eval_builtin! {
    contract: "hash_update",
    area: String,
    direct: HashContext,
    values: HashContext,
}

use super::super::super::*;

/// Evaluates PHP `hash_update($context, $data)` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_hash_update(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [hash_context, data] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    with_eval_operands(&[hash_context, data], context, scope, values, |arguments, context, _, values| {
        eval_hash_update_result(arguments[0], arguments[1], context, values)
    })
}

/// Feeds data into a materialized incremental hash context.
pub(in crate::interpreter) fn eval_hash_update_result(
    hash_context: RuntimeCellHandle,
    data: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let id =
        super::hash_support::eval_hash_live_context("hash_update", hash_context, context, values)?;
    let data = values.string_bytes(data)?;
    values.bool_value(context.resource_context_mut(id).stream_resources_mut().update_hash_context(id, &data))
}

/// Dispatches evaluated `hash_update()` calls through the builtin leaf.
pub(in crate::interpreter) fn eval_hash_update_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [hash_context, data] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    eval_hash_update_result(*hash_context, *data, context, values)
}
