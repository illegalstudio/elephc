//! Purpose:
//! Declarative eval registry entry for `hash_init`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Direct and evaluated-argument dispatch stay in this leaf.
//! - Runtime resources are stored in the eval context stream table.
//! - `HASH_HMAC` in `$flags` opens an HMAC context keyed by `$key`; otherwise `$options`
//!   may carry the `seed` / `secret` of MurmurHash3 and xxHash. Checks and messages
//!   follow php-src's `hash_init()`.

eval_builtin! {
    contract: "hash_init",
    area: String,
    direct: HashContext,
    values: HashContext,
}

use super::super::super::*;

/// Bit of `$flags` that selects an HMAC context (`HASH_HMAC`).
const HASH_HMAC: i64 = 1;

/// Evaluates PHP `hash_init($algo, $flags = 0, $key = "", $options = [])` over eval
/// expressions.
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
/// `fopen()`, inside the same `eval()` and in the host program around it, which share
/// one counter. See `elephc::codegen_support::runtime::arrays::mixed_from_value`.
pub(in crate::interpreter) fn eval_hash_init_result(
    algo: RuntimeCellHandle,
    flags: i64,
    key: Option<RuntimeCellHandle>,
    options: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    super::hash_support::eval_hash_options_type("hash_init", 4, options, context, values)?;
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
    if !(1..=4).contains(&evaluated_args.len()) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let flags = match evaluated_args.get(1) {
        Some(flags) => eval_int_value(*flags, values)?,
        None => 0,
    };
    eval_hash_init_result(
        evaluated_args[0],
        flags,
        evaluated_args.get(2).copied(),
        evaluated_args.get(3).copied(),
        context,
        values,
    )
}

/// Resolves the resource payload used as the eval hash table key.
pub(in crate::interpreter) fn eval_hash_context_resource_id(
    hash_context: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    eval_resource_payload(hash_context, values)
}
