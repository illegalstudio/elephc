//! Purpose:
//! Eval home for `curl_copy_handle(CurlHandle $handle): CurlHandle`.
//!
//! Called from:
//! - `crate::interpreter::builtins::curl` dispatch.
//!
//! Key details:
//! - Active callbacks are re-registered onto the copy rather than inherited, so their
//!   slots point at the copied eval handle; all callables are retained independently.

use crate::curl_ffi as ffi;

eval_builtin! {
    contract: "curl_copy_handle",
    area: Curl,
    direct: Curl,
    values: Curl,
}

use super::*;
use crate::interpreter::builtins::collection_builder::with_collection_result;

/// Evaluates `curl_copy_handle($handle)` over one eval expression.
pub(in crate::interpreter) fn eval_builtin_curl_copy_handle(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [handle] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    with_eval_operands(&[handle], context, scope, values, |arguments, context, _, values| {
        eval_curl_copy_handle_result(arguments[0], context, values)
    })
}

/// Dispatches evaluated `curl_copy_handle()` calls through the builtin leaf.
pub(in crate::interpreter) fn eval_curl_copy_handle_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [handle] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    eval_curl_copy_handle_result(*handle, context, values)
}

/// Duplicates both layers: `elephc_curl_easy_duphandle` copies libcurl's own options, and
/// this copies the PHP-layer mirror fields — mirrors
/// `crate::curl_prelude::curl_copy_handle`'s own two-layer argument.
///
/// Allocation failure throws a catchable `\RuntimeException` with AOT's exact message
/// (`"curl_copy_handle(): libcurl could not duplicate the easy handle"`), the same
/// `eval_throw_runtime_exception` mechanism `curl_init()`'s own allocation-failure path
/// uses (WP-B item 8, curl punch list) — this used to hard-fault instead.
fn eval_curl_copy_handle_result(
    handle: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (table_id, raw) = eval_curl_easy_handle("curl_copy_handle", handle, context, values)?;
    let (return_transfer, write_user, private_value) = context
        .stream_resources()
        .curl_easy_mirror(table_id)
        .ok_or(EvalStatus::RuntimeFatal)?;
    let Some(new_raw) = ffi::easy_duphandle(raw) else {
        return eval_throw_runtime_exception(
            "curl_copy_handle(): libcurl could not duplicate the easy handle",
            context,
            values,
        );
    };
    let new_table_id = context.stream_resources_mut().adopt_curl_easy_handle(
        new_raw,
        return_transfer,
        write_user,
        private_value,
        values,
    ).inspect_err(|_| ffi::easy_free(new_raw))?;
    // CALLBACKS ARE RE-REGISTERED ONTO THE COPY, NEVER INHERITED — see
    // `eval_curl_copy_callbacks`'s own doc for why libcurl's `dupset` cannot be trusted here
    // and why the write slot's re-registration is decided by the ACTIVE-MODE mirror.
    let cell = box_new_curl_handle(new_table_id, context, values)?;
    with_collection_result(values, |values, result| {
        result.publish(cell);
        eval_curl_copy_callbacks(
            table_id,
            new_table_id,
            new_raw,
            write_user,
            context,
            values,
        )
    })
}
