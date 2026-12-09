//! Purpose:
//! Eval registry entry and implementation for `header`.
//!
//! Called from:
//! - `crate::interpreter::builtins::time` direct and by-value dispatch.
//!
//! Key details:
//! - A compiled program answers through `RuntimeBuiltinId::Header`, the same `__rt_header` its own
//!   `header()` calls, so an interpreted call edits the response head and is refused after output
//!   like a compiled one. Only embeddings with no runtime fall back to the eval-local model.

use super::super::super::*;
use super::super::*;
use elephc_builtin_contract::RuntimeBuiltinId;

eval_builtin! {
    contract: "header",
    area: Time,
    direct: Time,
    values: Time,
}

/// Evaluates PHP `header($header, $replace = true, $response_code = 0)`.
pub(in crate::interpreter) fn eval_builtin_header(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match args {
        [line] => {
            let line = eval_expr(line, context, scope, values)?;
            eval_header_result(line, None, None, context, values)
        }
        [line, replace] => {
            let line = eval_expr(line, context, scope, values)?;
            let replace = eval_expr(replace, context, scope, values)?;
            eval_header_result(line, Some(replace), None, context, values)
        }
        [line, replace, response_code] => {
            let line = eval_expr(line, context, scope, values)?;
            let replace = eval_expr(replace, context, scope, values)?;
            let response_code = eval_expr(response_code, context, scope, values)?;
            eval_header_result(line, Some(replace), Some(response_code), context, values)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Applies eval-local `header()` side effects that are observable without a web bridge.
pub(in crate::interpreter) fn eval_header_result(
    line: RuntimeCellHandle,
    replace: Option<RuntimeCellHandle>,
    response_code: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut forwarded = vec![line];
    forwarded.extend(replace);
    if replace.is_some() {
        forwarded.extend(response_code);
    }
    if let Some(result) = values.runtime_builtin_call(RuntimeBuiltinId::Header, &forwarded)? {
        return Ok(result);
    }
    let _ = values.string_bytes(line)?;
    if let Some(replace) = replace {
        let _ = values.truthy(replace)?;
    }
    if let Some(response_code) = response_code {
        let response_code = eval_int_value(response_code, values)?;
        let _ = context.replace_http_response_code(response_code);
    }
    values.null()
}
