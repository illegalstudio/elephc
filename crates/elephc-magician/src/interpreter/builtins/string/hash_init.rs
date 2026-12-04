//! Purpose:
//! Declarative eval registry entry for `hash_init`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Direct and evaluated-argument dispatch stay in this leaf.
//! - Runtime resources are stored in the eval context stream table.
//! - Optional HMAC parameters remain metadata-only for current eval behavior.

eval_builtin! {
    contract: "hash_init",
    area: String,
    direct: HashContext,
    values: HashContext,
}

use super::super::super::*;

/// Evaluates PHP `hash_init($algo)` over one eval expression.
pub(in crate::interpreter) fn eval_builtin_hash_init(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [algo] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    with_eval_operands(&[algo], context, scope, values, |arguments, context, _, values| {
        eval_hash_init_result(arguments[0], context, values)
    })
}

/// Opens an incremental hash context resource.
///
/// Boxes the table key through `values.hash_context()`, NOT `values.resource()`:
/// PHP 8's `hash_init()` returns a `HashContext` OBJECT and consumes nothing from the
/// per-request resource counter, so binding a PHP resource id here shifted every later
/// `fopen()` — inside the same `eval()` and in the host program around it, which share
/// one counter. See `elephc::codegen_support::runtime::arrays::mixed_from_value`.
pub(in crate::interpreter) fn eval_hash_init_result(
    algo: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let algo = values.string_bytes(algo)?;
    let id = context.stream_resources_mut().open_hash_context(&algo)
        .ok_or(EvalStatus::RuntimeFatal)?;
    box_eval_hash_context(id, context, values)
}

/// Transfers a new crypto record to its PHP cell or retires it if boxing fails.
pub(super) fn box_eval_hash_context(
    id: i64, context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let result = values.hash_context(id);
    if result.is_err() { context.stream_resources_mut().retire_hash_context(id); }
    result
}

/// Dispatches evaluated `hash_init()` calls through the builtin leaf.
pub(in crate::interpreter) fn eval_hash_init_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [algo] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    eval_hash_init_result(*algo, context, values)
}

/// Resolves the resource payload used as the eval hash table key.
pub(in crate::interpreter) fn eval_hash_context_resource_id(
    hash_context: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    eval_resource_payload(hash_context, values)
}
