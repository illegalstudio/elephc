//! Purpose:
//! Eval home for `curl_multi_close(CurlMultiHandle $multi_handle): void`.
//!
//! Called from:
//! - `crate::interpreter::builtins::curl` dispatch.
//!
//! Key details:
//! - PHP detaches each easy handle and leaves the multi handle available for reuse.
//! - Detached PHP owners are retired after the bridge and table stop referencing them.

eval_builtin! {
    contract: "curl_multi_close",
    area: Curl,
    direct: Curl,
    values: Curl,
}

use super::*;
use crate::curl_ffi as ffi;
use elephc_memoir::runtime_owners::{CleanupErrorPolicy, ReleaseOrder, RuntimeOwnerBatch};

/// Evaluates `curl_multi_close($multi_handle)` over one eval expression.
pub(in crate::interpreter) fn eval_builtin_curl_multi_close(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [multi_handle] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    with_eval_operands(&[multi_handle], context, scope, values, |arguments, context, _, values| {
        eval_curl_multi_close_result(arguments[0], context, values)
    })
}

/// Dispatches evaluated `curl_multi_close()` calls through the builtin leaf.
pub(in crate::interpreter) fn eval_curl_multi_close_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [multi_handle] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    eval_curl_multi_close_result(*multi_handle, context, values)
}

/// Detaches each registered easy owner before any of their destructors can run.
fn eval_curl_multi_close_result(
    multi_handle: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (multi_id, multi_raw) = eval_curl_multi_handle("curl_multi_close", multi_handle, context, values)?;
    let attached = context.stream_resources().curl_multi_attached(multi_id).unwrap_or_default();
    let mut owners = RuntimeOwnerBatch::empty();
    for easy_id in attached {
        let Some(easy_raw) = context.resource_context(easy_id).stream_resources().curl_easy_raw(easy_id) else { continue; };
        if ffi::multi_detach_for_close(multi_raw, easy_raw) == 0 {
            owners.extend(context.stream_resources_mut().detach_curl_multi_easy(multi_id, easy_id));
        }
    }
    crate::interpreter::scope_cells::retire_eval_owner_batch(
        owners, ReleaseOrder::Forward, CleanupErrorPolicy::First, context, values,
    )?;
    values.null()
}
