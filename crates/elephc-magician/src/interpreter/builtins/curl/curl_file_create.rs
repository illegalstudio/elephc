//! Purpose:
//! Binds `curl_file_create()` to the compiled cURL prelude.
//!
//! Called from:
//! - Magician's cURL registry dispatch.
//!
//! Key details:
//! - The prelude constructs the same `CURLFile` object in compiled code and eval.

use super::*;

eval_builtin! {
    contract: "curl_file_create",
    area: Curl,
    direct: Curl,
    values: Curl,
}

/// Forwards a positional source call through the host's native function binder.
pub(in crate::interpreter) fn eval_builtin_curl_file_create(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(function) = context.native_function("curl_file_create") else {
        return eval_throw_error("Call to undefined function curl_file_create()", context, values);
    };
    let args = args.iter().cloned().map(EvalCallArg::positional).collect::<Vec<_>>();
    eval_native_function("curl_file_create", function, &args, context, scope, values)
}

/// Forwards already-bound builtin arguments to the compiled constructor alias.
pub(in crate::interpreter) fn eval_curl_file_create_values_result(
    args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(function) = context.native_function("curl_file_create") else {
        return eval_throw_error("Call to undefined function curl_file_create()", context, values);
    };
    let bound = bind_evaluated_native_function_args(
        &function, positional_args(args.to_vec()), context, values,
    )?;
    eval_native_function_with_values(function, bound, context, values)
}
