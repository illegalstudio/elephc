//! Purpose:
//! Declarative eval registry entry for `hash_copy`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Direct and evaluated-argument dispatch stay in this leaf.
//! - Hash context resources are owned by the eval context stream table.

eval_builtin! {
    contract: "hash_copy",
    area: String,
    direct: HashContext,
    values: HashContext,
}

use super::super::super::*;

/// Evaluates PHP `hash_copy($context)` over one eval expression.
pub(in crate::interpreter) fn eval_builtin_hash_copy(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [hash_context] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    with_eval_operands(&[hash_context], context, scope, values, |arguments, context, _, values| {
        eval_hash_copy_result(arguments[0], context, values)
    })
}

/// Clones a materialized incremental hash context into a new resource.
///
/// The clone is boxed the same inert way as `hash_init()`'s original: PHP's
/// `hash_copy()` returns another `HashContext` OBJECT, so it consumes no PHP resource
/// id either. Using `values.resource()` here leaked one id per copy.
pub(in crate::interpreter) fn eval_hash_copy_result(
    hash_context: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let id =
        super::hash_support::eval_hash_live_context("hash_copy", hash_context, context, values)?;
    let copy = context
        .resource_context(id)
        .stream_resources()
        .clone_hash_context(id)
        .ok_or(EvalStatus::RuntimeFatal)?;
    let copy_id = context.stream_resources_mut().insert_hash_context(copy);
    super::hash_init::box_eval_hash_context(copy_id, context, values)
}

/// Dispatches evaluated `hash_copy()` calls through the builtin leaf.
pub(in crate::interpreter) fn eval_hash_copy_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [hash_context] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    eval_hash_copy_result(*hash_context, context, values)
}
