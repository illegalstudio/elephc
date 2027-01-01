//! Purpose:
//! Eval registry entry and implementation for `gettype`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - Runtime tags are mapped to PHP's historical `gettype()` names.

use super::super::super::*;

eval_builtin! {
    contract: "gettype",
    area: Types,
    direct: Gettype,
    values: Gettype,
}

/// Evaluates PHP `gettype()` over one eval expression.
pub(in crate::interpreter) fn eval_builtin_gettype(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [value] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let value = eval_expr(value, context, scope, values)?;
    eval_gettype_result(value, values)
}

/// Converts one boxed runtime tag into PHP's `gettype()` spelling.
pub(in crate::interpreter) fn eval_gettype_result(
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let tag = values.type_tag(value)?;
    if tag == EVAL_TAG_RESOURCE && (values.raw_value_word(value)? as i64) < 0 {
        return values.string("resource (closed)");
    }
    // A compiled closure arrives as a callable descriptor; only a real Closure has a handle.
    if tag == EVAL_TAG_CALLABLE && values.php_object_handle(value).is_ok() {
        return values.string("object");
    }
    values.string(eval_gettype_name(tag))
}
